# Last.fm

Sending Plays from OpenTransorma to the user's Last.fm account. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md); what Last.fm allows and requires is in the [API findings](https://github.com/dorianclay/OpenTransorma/blob/research/lastfm-api/docs/research/lastfm-api.md). Not built yet; how the user connects, and how status and errors are shown, is still to be decided ([#184](https://github.com/dorianclay/OpenTransorma/issues/184)).

It goes one way, from the app to Last.fm. Loved tracks, importing Last.fm history and recommendations are out of scope.

## The API key

**Each user enters their own Last.fm API key and secret.** The app ships none, so release builds and builds from source behave the same, and Last.fm's limits apply to each user separately. Creating a key has needed a paid Last.fm Pro account since 2026-12-01, and its secret is shown only once; Settings says so. The key and secret are kept per device and treated like the Discogs token: never in the Library Database, never sent back to the UI, never logged ([Looking up missing Tags and covers online](metadata-lookup.md)).

## Which Plays are sent

- **From connecting on.** Plays from before the account was connected are neither sent nor offered.
- **Each device sends only its own Plays.** Every device connects separately; one that isn't connected sends nothing, even if another device sharing the Library is. A Play made in a read-only Library is sent too, since it is this device's.
- **When:** once the Play is recorded, which is when the listening ends ([What counts as a Play](queue-and-playback.md#what-counts-as-a-play)). The rule is the same as Last.fm's.
- **Not without a Title and an Artist.** Last.fm requires both and forbids taking them from file names. The Play stays in Listening History.
- **The names are the Play's own copy,** as they were at play time, so later tag edits don't change what is sent.

### Artists

Last.fm takes one Artist per Play, and its naming guidelines credit the most prominent one unless a joint name has a full release of its own. So the **first Artist** is sent, split the way the Library splits them. With `, ` as a Separator, `Charli xcx, Billie Eilish` is sent as `Charli xcx`, while a name on the Split Exceptions list, such as `Tyler, The Creator`, stays whole.

A Play stores its Artists as one text today, which can't be split reliably later. Plays must also store them **separately** from now on, in the event files and the `play` table. Older Plays don't need it, because they are never sent.

The Album is sent when there is one, and the Album Artist when it differs from the Artist sent.

## Waiting and sending again

- **Unsent Plays wait on the device,** across restarts, and go out oldest first, up to 50 at a time.
- **After 14 days** a waiting Play is given up, since Last.fm refuses it. It stays in Listening History.
- **When the connection drops mid-send,** the Plays are sent again. Last.fm may then show one twice, which the user can delete there; a lost Play couldn't be put back.
- **Disconnecting, or connecting another account,** drops the waiting Plays, after saying how many there are and asking. One account's Plays never go to another.

What Last.fm's answers mean for a waiting Play:

| Answer | What happens |
|---|---|
| Accepted, or ignored because of its names or age | Done; not sent again |
| Ignored for the daily limit | Waits, and is tried again the next day |
| 8, 11, 16, 29, or no answer | Waits; tried again after a growing delay |
| 9 (session refused), 10, 13 or 26 (key or secret refused) | Everything waits until the user reconnects or corrects the key |
| 6 or 7 (something wrong with a Play) | The batch is sent again one Play at a time, and only the bad one is given up |
| Anything else | Waits; tried again after a growing delay, until it is 14 days old |

## Now playing

**Off by default, with its own switch**, separate from sending Plays. When on, the Song is sent when it starts, on each pass of repeat-one, and when playback resumes after a long pause; not on a seek. A failed "now playing" is never sent again. It follows the same rules for names as a Play.
