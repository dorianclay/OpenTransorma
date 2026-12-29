//! Sending the waiting Plays, one request at a time ([`Sender::step`]): what each of
//! Last.fm's answers means for them (docs/spec/lastfm.md, "Waiting and sending again").

use std::fs::{File, TryLockError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::api::{ApiError, Client, MAX_BATCH};
use super::waiting::{Waiting, WaitingPlay, folder};
use super::{LastfmError, LastfmSettings, note_problem};
use crate::app_data::AppData;
use crate::plays::Moment;

/// The first wait after a failure; it doubles up to [`MAX_BACKOFF`].
pub const FIRST_BACKOFF: Duration = Duration::from_secs(30);
pub const MAX_BACKOFF: Duration = Duration::from_secs(30 * 60);

/// How long the daily limit holds everything back: long enough to be the next day
/// wherever Last.fm counts its days from.
pub const DAILY_LIMIT_HOLD: Duration = Duration::from_secs(24 * 60 * 60);

/// How long to leave the sending to another copy of the app on this device.
const OTHER_APP_WAIT: Duration = Duration::from_secs(60);

/// What to do after a [`Sender::step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing to send until something changes (a Play, a setting).
    Idle,
    /// Step again after this long.
    Wait(Duration),
    /// Step again: there may be more to send.
    Again,
}

pub struct Sender {
    client: Arc<Client>,
    /// The wait after the last failure, until something succeeds.
    backoff: Option<Duration>,
    /// Nothing is sent before this.
    retry_at: Option<Instant>,
    /// How many Plays the next request may hold.
    batch: usize,
    /// How many Plays to send one at a time, after the batch they were in was refused.
    alone: usize,
    /// Plays Last.fm has, that couldn't be taken off the list yet: sending them again
    /// would show them twice.
    unremoved: Vec<Uuid>,
}

impl Sender {
    pub fn new(client: Arc<Client>) -> Self {
        Self {
            client,
            backoff: None,
            retry_at: None,
            batch: MAX_BATCH,
            alone: 0,
            unremoved: Vec::new(),
        }
    }

    /// Whether the last attempt failed and is to be tried again later.
    pub fn is_retrying(&self) -> bool {
        self.retry_at.is_some()
    }

    /// Tries again at the next step, however long was left to wait: the user changed
    /// something.
    pub fn retry_now(&mut self) {
        self.backoff = None;
        self.retry_at = None;
    }

    /// Sends the next Plays, if any may be sent now: at most one request.
    pub fn step(&mut self, app: &AppData, now: Moment) -> Step {
        match self.try_step(app, now) {
            Ok(step) => step,
            Err(e) => {
                log::warn!("couldn't send Plays to Last.fm: {e}");
                self.back_off(now, None)
            }
        }
    }

    fn try_step(&mut self, app: &AppData, now: Moment) -> Result<Step, LastfmError> {
        let settings = LastfmSettings::load(app)?;
        let connection = settings.connection.as_ref().map(|c| c.id);
        // Left over if dropping another connection's Plays was interrupted.
        Waiting::keep_only(app, connection)?;
        let Some(connection) = connection else {
            self.retry_now();
            return Ok(Step::Idle);
        };
        let mut waiting = Waiting::open(app)?;
        waiting.expire(now.utc_ms)?;
        if !self.unremoved.is_empty() {
            waiting.done(connection, &self.unremoved, Some(now.utc_ms))?;
            self.unremoved.clear();
        }
        let Some((key, account)) = settings.sending() else {
            self.retry_now();
            return Ok(Step::Idle);
        };
        if let Some(at) = self.retry_at.filter(|at| now.instant < *at) {
            return Ok(Step::Wait(at - now.instant));
        }
        if let Some(until) = waiting.hold_until(connection)? {
            let left = ms(until - now.utc_ms);
            // A longer hold than was ever set: the clock was changed.
            if !left.is_zero() && left <= DAILY_LIMIT_HOLD {
                return Ok(Step::Wait(left));
            }
        }
        // Two copies of the app can run on one device, with a Library each: only one
        // sends at a time, so no Play is sent by both.
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder(app).join("sending.lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(Step::Wait(OTHER_APP_WAIT)),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }

        let limit = if self.alone > 0 { 1 } else { self.batch };
        let plays = waiting.due(connection, now.utc_ms, limit)?;
        if plays.is_empty() {
            self.alone = 0;
            self.retry_now();
            return Ok(match waiting.next_due(connection)? {
                Some(at) => Step::Wait(ms(at - now.utc_ms).max(Duration::from_secs(1))),
                None => Step::Idle,
            });
        }
        let answer = self.client.scrobble(key, &account.session, &plays);
        self.alone = self.alone.saturating_sub(1);
        match answer {
            Ok(codes) => {
                self.answered(&mut waiting, connection, &plays, &codes, now)?;
                Ok(Step::Again)
            }
            Err(e) => {
                if let Some(problem) = e.problem() {
                    note_problem(app, key, account, problem)?;
                    self.retry_now();
                    return Ok(Step::Idle);
                }
                self.failed(&mut waiting, connection, &plays, &e, now)
            }
        }
    }

    /// Last.fm took the request: each Play was accepted, or ignored for a reason.
    fn answered(
        &mut self,
        waiting: &mut Waiting,
        connection: Uuid,
        plays: &[WaitingPlay],
        codes: &[i64],
        now: Moment,
    ) -> Result<(), LastfmError> {
        self.retry_now();
        self.batch = MAX_BATCH;
        let mut done = Vec::new();
        let mut accepted = 0;
        for (play, code) in plays.iter().zip(codes) {
            match code {
                0 => {
                    accepted += 1;
                    done.push(play.id);
                }
                // Its names (1, 2) or its age (3, 4): sending it again changes nothing.
                1..=4 => {
                    log::info!("Last.fm ignored a Play (code {code})");
                    done.push(play.id);
                }
                5 => {}
                _ => {
                    log::info!("Last.fm ignored a Play (code {code}); trying it again later");
                    put_off(waiting, play, now)?;
                }
            }
        }
        if codes.contains(&5) {
            log::info!("reached Last.fm's daily limit; sending the rest tomorrow");
            let until = now.utc_ms + DAILY_LIMIT_HOLD.as_millis() as i64;
            waiting.hold(connection, until)?;
        }
        let sent_at = (accepted > 0).then_some(now.utc_ms);
        if let Err(e) = waiting.done(connection, &done, sent_at) {
            self.unremoved = done;
            return Err(e);
        }
        Ok(())
    }

    /// No Play of the request was taken, and nothing says the user must act.
    fn failed(
        &mut self,
        waiting: &mut Waiting,
        connection: Uuid,
        plays: &[WaitingPlay],
        error: &ApiError,
        now: Moment,
    ) -> Result<Step, LastfmError> {
        if matches!(error.code(), Some(6 | 7)) {
            // Something is wrong with a Play: find out which by sending each alone.
            self.retry_now();
            if let [bad] = plays {
                log::warn!("gave up a Play Last.fm can't take: {error}");
                waiting.done(connection, &[bad.id], None)?;
            } else {
                self.alone = plays.len();
            }
            return Ok(Step::Again);
        }
        // An answer that isn't about the service itself may be about one Play, which must
        // not hold up the rest for its 14 days: try fewer each time, then put it aside.
        if !error.is_passing() {
            match plays {
                [one] => put_off(waiting, one, now)?,
                several => self.batch = several.len() / 2,
            }
        }
        let step = self.back_off(now, error.retry_after());
        log::info!("sending Plays to Last.fm paused: {error}");
        Ok(step)
    }

    fn back_off(&mut self, now: Moment, asked: Option<Duration>) -> Step {
        let delay = self
            .backoff
            .map_or(FIRST_BACKOFF, |d| (d * 2).min(MAX_BACKOFF));
        self.backoff = Some(delay);
        let pause = delay.max(asked.unwrap_or_default().min(DAILY_LIMIT_HOLD));
        self.retry_at = Some(now.instant + pause);
        Step::Wait(pause)
    }
}

/// Puts one Play aside, longer each time.
fn put_off(waiting: &Waiting, play: &WaitingPlay, now: Moment) -> Result<(), LastfmError> {
    let delay = (FIRST_BACKOFF * 2u32.pow(play.tries.min(10))).min(MAX_BACKOFF);
    waiting.put_off(play.id, now.utc_ms + delay.as_millis() as i64)
}

fn ms(ms: i64) -> Duration {
    Duration::from_millis(ms.max(0) as u64)
}
