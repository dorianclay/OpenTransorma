//! macOS: MediaPlayer's `MPNowPlayingInfoCenter` (Now Playing in Control Center and the
//! menu bar) and `MPRemoteCommandCenter` (media keys, headphones, Control Center's
//! buttons and scrubber).
//!
//! The app is the "now playing" app while it has a `nowPlayingInfo`, its `playbackState`
//! is playing or paused, and it handles the remote commands; its audio plays through its
//! own CoreAudio output. Everything here runs on the main thread, where MediaPlayer
//! expects it. Commands are only passed on to the `media-controls` thread, so the main
//! thread never waits on the Queue.
//!
//! This uses MediaPlayer directly rather than `souvlaki`, whose macOS backend is built on
//! the old `objc` crate, reads the seek position from a private ivar, sets no playback
//! rate, and loads artwork only from a URL.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::time::Duration;

use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_app_kit::NSImage;
use objc2_foundation::{NSData, NSMutableDictionary, NSNumber, NSSize, NSString};
use objc2_media_player::{
    MPChangePlaybackPositionCommandEvent, MPMediaItemArtwork, MPMediaItemPropertyAlbumTitle,
    MPMediaItemPropertyArtist, MPMediaItemPropertyArtwork, MPMediaItemPropertyPlaybackDuration,
    MPMediaItemPropertyTitle, MPNowPlayingInfoCenter, MPNowPlayingInfoMediaType,
    MPNowPlayingInfoPropertyDefaultPlaybackRate, MPNowPlayingInfoPropertyElapsedPlaybackTime,
    MPNowPlayingInfoPropertyMediaType, MPNowPlayingInfoPropertyPlaybackRate,
    MPNowPlayingPlaybackState, MPRemoteCommand, MPRemoteCommandCenter, MPRemoteCommandEvent,
    MPRemoteCommandHandlerStatus,
};
use tauri::AppHandle;

use super::{Backend, Command, Commands, Cover, Playback, State, Track, Update};

pub struct NowPlaying {
    app: AppHandle,
    /// The Track last sent: every update sends all of `nowPlayingInfo` again.
    track: Option<Track>,
}

impl NowPlaying {
    pub fn open(app: &AppHandle, commands: Commands) -> Self {
        let registered = app.run_on_main_thread(move || {
            // SAFETY: on the main thread; the handlers' blocks are retained by the
            // commands, and only send to a channel.
            autoreleasepool(|_| unsafe { register(&commands) });
        });
        if let Err(e) = registered {
            log::warn!("couldn't take the OS media commands: {e}");
        }
        Self {
            app: app.clone(),
            track: None,
        }
    }
}

impl Backend for NowPlaying {
    fn show(&mut self, update: &Update) {
        let shown = match update {
            Update::Show { track, playback } => {
                if let Some(track) = track {
                    self.track = Some(track.clone());
                }
                self.track.clone().map(|t| (t, *playback))
            }
            Update::Clear => {
                self.track = None;
                None
            }
        };
        let sent = self.app.run_on_main_thread(move || {
            // SAFETY: on the main thread.
            autoreleasepool(|_| unsafe { show(shown) });
        });
        if let Err(e) = sent {
            log::warn!("couldn't update Now Playing: {e}");
        }
    }
}

/// Handles the remote commands the app supports. The rest stay disabled.
unsafe fn register(commands: &Commands) {
    // SAFETY (all): MediaPlayer calls on the main thread.
    unsafe {
        let center = MPRemoteCommandCenter::sharedCommandCenter();
        let simple = [
            (center.togglePlayPauseCommand(), Command::Toggle),
            (center.playCommand(), Command::Play),
            (center.pauseCommand(), Command::Pause),
            (center.stopCommand(), Command::Stop),
            (center.nextTrackCommand(), Command::Next),
            (center.previousTrackCommand(), Command::Previous),
        ];
        for (command, sent) in simple {
            on(&command, commands, move |_| Some(sent));
        }
        on(&center.changePlaybackPositionCommand(), commands, |event| {
            let event = event.downcast_ref::<MPChangePlaybackPositionCommandEvent>()?;
            let secs = event.positionTime();
            (secs.is_finite() && secs >= 0.0)
                .then(|| Command::SeekTo(Duration::from_secs_f64(secs)))
        });
    }
}

/// Enables `command`, handing it to `commands` as `to` maps it.
unsafe fn on(
    command: &MPRemoteCommand,
    commands: &Commands,
    to: impl Fn(&AnyObject) -> Option<Command> + 'static,
) {
    let commands = commands.clone();
    let handler = RcBlock::new(move |event: NonNull<MPRemoteCommandEvent>| {
        // SAFETY: MediaPlayer passes a valid event for the call.
        let event: &MPRemoteCommandEvent = unsafe { event.as_ref() };
        match to(event) {
            Some(command) => {
                commands.send(command);
                MPRemoteCommandHandlerStatus::Success
            }
            None => MPRemoteCommandHandlerStatus::CommandFailed,
        }
    });
    // SAFETY: on the main thread; the command retains the handler.
    unsafe {
        command.setEnabled(true);
        let _target = command.addTargetWithHandler(&handler);
    }
}

thread_local! {
    /// The artwork last made, by its [`Cover::hash`], so playback updates reuse it.
    static ARTWORK: RefCell<Option<(u64, Retained<MPMediaItemArtwork>)>> =
        const { RefCell::new(None) };
}

/// Sets `nowPlayingInfo` and `playbackState`; `None` clears them.
unsafe fn show(shown: Option<(Track, Playback)>) {
    // SAFETY (all): MediaPlayer calls on the main thread, with the keys it documents.
    unsafe {
        let center = MPNowPlayingInfoCenter::defaultCenter();
        let Some((track, playback)) = shown else {
            center.setNowPlayingInfo(None);
            center.setPlaybackState(MPNowPlayingPlaybackState::Stopped);
            ARTWORK.with_borrow_mut(|a| *a = None);
            return;
        };
        let info = NSMutableDictionary::<NSString, AnyObject>::new();
        let put = |key: &NSString, value: &AnyObject| info.insert(key, value);
        put(MPMediaItemPropertyTitle, &NSString::from_str(&track.title));
        if let Some(artist) = &track.artist {
            put(MPMediaItemPropertyArtist, &NSString::from_str(artist));
        }
        if let Some(album) = &track.album {
            put(MPMediaItemPropertyAlbumTitle, &NSString::from_str(album));
        }
        if let Some(duration) = track.duration {
            put(
                MPMediaItemPropertyPlaybackDuration,
                &NSNumber::new_f64(duration.as_secs_f64()),
            );
        }
        put(
            MPNowPlayingInfoPropertyMediaType,
            &NSNumber::new_usize(MPNowPlayingInfoMediaType::Audio.0),
        );
        put(
            MPNowPlayingInfoPropertyElapsedPlaybackTime,
            &NSNumber::new_f64(playback.position.as_secs_f64()),
        );
        let rate = match playback.state {
            State::Playing => 1.0,
            State::Paused => 0.0,
        };
        put(
            MPNowPlayingInfoPropertyPlaybackRate,
            &NSNumber::new_f64(rate),
        );
        put(
            MPNowPlayingInfoPropertyDefaultPlaybackRate,
            &NSNumber::new_f64(1.0),
        );
        if let Some(artwork) = track.cover.as_deref().and_then(artwork) {
            put(MPMediaItemPropertyArtwork, &artwork);
        }
        center.setNowPlayingInfo(Some(&info));
        center.setPlaybackState(match playback.state {
            State::Playing => MPNowPlayingPlaybackState::Playing,
            State::Paused => MPNowPlayingPlaybackState::Paused,
        });
    }
}

/// The cover as `MPMediaItemArtwork`, made once per cover.
fn artwork(cover: &Cover) -> Option<Retained<MPMediaItemArtwork>> {
    if let Some(artwork) = ARTWORK.with_borrow(|a| {
        a.as_ref()
            .filter(|(hash, _)| *hash == cover.hash)
            .map(|(_, artwork)| artwork.clone())
    }) {
        return Some(artwork);
    }
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&cover.data))?;
    let size: NSSize = image.size();
    // The image is the same at any size asked for: the system scales it.
    let handler = RcBlock::new(move |_: NSSize| NonNull::from(&*image));
    // SAFETY: the handler returns the image it keeps alive.
    let artwork = unsafe {
        MPMediaItemArtwork::initWithBoundsSize_requestHandler(
            MPMediaItemArtwork::alloc(),
            size,
            &handler,
        )
    };
    ARTWORK.with_borrow_mut(|a| *a = Some((cover.hash, artwork.clone())));
    Some(artwork)
}
