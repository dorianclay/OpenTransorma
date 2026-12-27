# Last.fm

Sending Plays from OpenTransorma to the user's Last.fm account. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md); what Last.fm allows and requires is in the [API findings](https://github.com/dorianclay/OpenTransorma/blob/research/lastfm-api/docs/research/lastfm-api.md).

It goes one way, from the app to Last.fm. Loved tracks, importing Last.fm history and recommendations are out of scope.

## The API key

**Each user enters their own Last.fm API key and secret.** The app ships none, so release builds and builds from source behave the same, and Last.fm's limits apply to each user separately. Creating a key has needed a paid Last.fm Pro account since 2026-12-01, and its secret is shown only once; Settings says so. The key and secret are kept per device and treated like the Discogs token: never in the Library Database, never sent back to the UI, never logged ([Looking up missing Tags and covers online](metadata-lookup.md)).

## Connecting

Settings has a **Last.fm** section of its own.

1. It explains where to create a key (a link to Last.fm's page), that a new one needs Last.fm Pro, and that the secret is shown only once, so it should be saved.
2. The user pastes the key and secret and chooses **Connect**. A key or secret Last.fm refuses is said so there and then.
3. The browser opens Last.fm, where the user allows access. The app never sees their password. It opens only Last.fm's own pages, by fixed `https://www.last.fm` addresses, in the default browser (`app/src-tauri/src/reveal.rs`).
4. The app asks Last.fm every 5 seconds whether access was allowed (less often while it can't be reached), and then shows the account as connected. **Cancel** stops asking, and so does the request running out after 60 minutes. Giving up halfway leaves nothing behind but the key and secret, saved once Last.fm has accepted the key. If access was allowed for **another account** than the one Plays are waiting for, the app says how many would be dropped and asks before connecting it.

The session Last.fm gives back is kept with the key and secret, per device and under the same rules. It doesn't expire; the user can end it on Last.fm's site.

**Settings says what is sent:** "When Last.fm is connected, OpenTransorma sends it the artist, title, album, album artist, length and start time of the songs you play on this computer, and they appear on your Last.fm profile. No audio, file names or anything else about you or your files is sent. Your API key, secret and sign-in stay on this computer and are never saved in the library."

### Once connected

- **A short status:** the account name, when a Play was last sent, and how many are waiting ("Connected as dorian. Last play sent 5 minutes ago. 3 waiting."). When Last.fm can't be reached it says it will try again later; that isn't treated as a problem.
- **Send plays,** on once connected. While it is off, nothing is sent, "now playing" included, and Plays made then are **never** sent, so it works as a private mode. They still count in Listening History. Plays already waiting stay waiting, and go out when it is turned on again.
- **Show what's playing now,** off by default ([Now playing](#now-playing)).
- **Disconnect** forgets the session and drops the waiting Plays, saying first how many there are. The key and secret are kept, so connecting again takes one click and allowing access in the browser.
- **Remove key** disconnects too, and deletes the key and secret. It warns first that Last.fm won't show the secret again.

### When something needs the user

When Last.fm refuses the session, the key or the secret, or has suspended the key, sending stops and Plays wait. The app then shows:

- **a toast** in plain words with a link to Settings, once when it happens and once each time the app starts until it is fixed;
- **a badge on the Settings button** in the top bar until it is fixed, which screen readers hear as part of the button's name;
- **what is wrong and how to fix it** in the Last.fm section: connect again, or correct the key.

## Which Plays are sent

- **From connecting on.** Plays from before the account was connected are neither sent nor offered. A Play belongs to the time it **started**: one already under way when the account was connected isn't sent.
- **Decided when the Play is made,** which is when the listening ends: it is sent if an account is connected and **Send plays** is on at that moment. Turning it on later never picks up earlier Plays, nor a Song already under way that was started while it was off. While something needs the user the account still counts as connected, so Plays wait.
- **Each device sends only its own Plays.** Every device connects separately; one that isn't connected sends nothing, even if another device sharing the Library is. A Play made in a read-only Library is sent too, since it is this device's.
- **When:** once the Play is recorded, which is when the listening ends ([What counts as a Play](queue-and-playback.md#what-counts-as-a-play)). The rule is the same as Last.fm's.
- **Not without a Title and an Artist.** Last.fm requires both and forbids taking them from file names. The Play stays in Listening History.
- **The names are the Play's own copy,** as they were at play time, so later tag edits don't change what is sent.

### Artists

Last.fm takes one Artist per Play, and its naming guidelines credit the most prominent one unless a joint name has a full release of its own. So the **first Artist** is sent, split the way the Library splits them. With `, ` as a Separator, `Charli xcx, Billie Eilish` is sent as `Charli xcx`, while a name on the Split Exceptions list, such as `Tyler, The Creator`, stays whole.

A Play stores its Artists as one text, which can't be split reliably later, and also **separately**, in the event files and the `play` table (`artists`, [Library Database](library-database.md)). Older Plays have only the text, and don't need more, because they are never sent.

The Album is sent when there is one, and the Album Artist when it differs from the Artist sent.

## Waiting and sending again

- **Unsent Plays wait on the device,** across restarts, and go out oldest first, up to 50 at a time. They are in `<app-data>/lastfm/waiting.db` (SQLite), one list for every Library. A Play joins it just before it is written to Listening History, so a crash in between can't lose it, and carries the connection it was made for: only that connection's Plays are ever sent.
- **After 14 days** a waiting Play is given up, since Last.fm refuses it. It stays in Listening History.
- **When the connection drops mid-send,** the Plays are sent again. Last.fm may then show one twice, which the user can delete there; a lost Play couldn't be put back.
- **Disconnecting, or connecting another account,** drops the waiting Plays, after saying how many there are and asking. One account's Plays never go to another. Connecting the **same** account again, after its session was refused, keeps them.
- **Two copies of the app** open on one device (one Library each) take turns, so no Play is sent by both.

What Last.fm's answers mean for a waiting Play:

| Answer | What happens |
|---|---|
| Accepted, or ignored because of its names or age | Done; not sent again |
| Ignored for the daily limit | Waits, and is tried again the next day |
| 8, 11, 16, 29, or no answer | Waits; tried again after a growing delay |
| 9 (session refused), 10, 13 or 26 (key or secret refused) | Everything waits until the user reconnects or corrects the key ([When something needs the user](#when-something-needs-the-user)) |
| 6 or 7 (something wrong with a Play) | The batch is sent again one Play at a time, and only the bad one is given up |
| Anything else | Waits; tried again after a growing delay, until it is 14 days old |

- **The growing delay** starts at 30 seconds and doubles up to 30 minutes, or is as long as Last.fm asks for if that is longer. A new Play doesn't cut it short; a restart, reconnecting or turning **Send plays** on does.
- **"The next day"** is 24 hours later, since Last.fm doesn't say when its day ends. Nothing is sent meanwhile.
- **"Its names or age"** are Last.fm's ignored codes 1 to 4. A code it adds later counts as "anything else", for that Play alone.
- **"Anything else" may be about one Play,** which must not hold up the rest for 14 days: each try holds half as many Plays, until the one at fault is alone. It is then put off by itself, and only sent alone, after the others.
- **Sending has a thread of its own** (`app/src-tauri/src/lastfm.rs`), so it delays neither playback, closing a Library nor quitting, which waits for no answer.
- An answer is read whatever its HTTP status: a 200 can be a failure, and a refused session arrives as a 403.

## Now playing

**Off by default, with its own switch**, separate from sending Plays. When on, the Song is sent when it starts, on each pass of repeat-one, and when playback resumes after a long pause, which is **5 minutes** or more; not on a seek. Turning the switch on shows the next Song to start, not the one already playing. A failed "now playing" is never sent again. It follows the same rules for names as a Play.
