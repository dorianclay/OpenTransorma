# What Last.fm's API allows and requires

Research for issue #178, on map #177. It feeds #181 (whose API key), #182 (which
Plays are sent, and when) and #184 (connecting, status and errors). It reports
facts and trade-offs and decides nothing.

Status: read on 2026-12-26. Last.fm changed its rules on 2026-12-01, so older
write-ups are out of date. The API itself was never called. Labels used below:

- **Docs**: Last.fm's API documentation or terms.
- **Staff**: a Last.fm staff or moderator post on the official support forum.
- **Observed**: another project's source code or issue tracker, or user reports.

## Summary

1. **Creating an API key now needs a paid Last.fm Pro account.** Once made, a key
   can keep scrobbling after Pro ends, says staff. The methods this feature needs
   are exempt from Pro. People who use the app don't need Pro.
2. **The terms cap requests at 50,000 a month per developer**, across all their keys
   and apps, and an average of 2 a second. Whether scrobbles count towards the cap is
   unanswered. If they do, one shared project key serves only a few dozen daily
   listeners (section 3).
3. **Sign-in happens in the browser; the app never needs the password.** There are two
   ways back to the app: poll with a token (its how-to page is now marked deprecated,
   but the method works and is widely used) or a callback URL. Sessions don't expire;
   the user can revoke them on Last.fm's site.
4. **The terms never mention the shared secret** or forbid shipping it. Most
   scrobblers checked ship it, some in their public source; two make users bring their own.
   It can't really be protected in an app, and replacing a key breaks every older version.
5. **Our Play rule matches Last.fm's.** Up to 50 Plays go in one request, with artist,
   title and start time required. Plays older than about 14 days are refused (staff,
   not in the docs).
6. **Errors:** retry 11 and 16; sign in again on 9; the docs say give up on everything
   else. Taken literally that would lose Plays on 8, 10, 26 and 29 (section 5).
7. **UI:** the credit, logo and link rules are tied to showing Last.fm's data. How they
   apply to an app that only sends isn't spelled out.

## 1. Signing in

**Token flow** (Docs, [auth spec §4](https://www.last.fm/api/authspec)):

1. The app calls `auth.getToken`, signed, and gets a token.
2. It opens `https://www.last.fm/api/auth/?api_key=…&token=…` in the browser. The user
   logs in if needed and sees the app's name, description and logo.
3. The user allows access, then is told to close the browser and return to the app.
4. The app calls `auth.getSession`, signed, with the token. It returns the user name and
   session key ([method page](https://www.last.fm/api/show/auth.getSession)).

**Callback flow** (Docs, [web how-to](https://www.last.fm/api/webauth)): skip step 1 and open
the page with only the API key. Last.fm then redirects to the key's callback URL with
`?token=…`. A `cb` parameter can give a different callback URL.

| | Token flow | Callback flow |
|---|---|---|
| Knowing the user finished | Nothing tells the app: it polls, or has an "I've allowed it" button | The redirect tells it |
| Needs | Nothing extra | A small local web server while connecting |
| Docs status | The [desktop how-to](https://www.last.fm/api/desktopauth) says "DEPRECATED. This functionality is no longer supported. Please use Web Auth." The [auth spec](https://www.last.fm/api/authspec) and [`auth.getToken`](https://www.last.fm/api/show/auth.getToken) carry no such label | Current. A `localhost` callback is neither allowed nor forbidden in the docs |
| Used by (Observed) | [Pano Scrobbler](https://github.com/kawaiiDango/pano-scrobbler/blob/9b17d8d849270f0196a819f609fb3e8e68e3fa39/composeApp/src/commonMain/kotlin/com/arn/scrobble/onboarding/OobLoginScreens.kt), [Web Scrobbler](https://github.com/web-scrobbler/web-scrobbler/blob/5cc40eb5dac1b2ed448ab3cde561a3d77de0f03e/src/core/scrobbler/audio-scrobbler/audio-scrobbler.ts), [Audacious](https://github.com/audacious-media-player/audacious-plugins/blob/b732da7cdb474c85e9e32d7dcf6446709e22c168/src/scrobbler2/config_window.cc#L47-L48), Last.fm's own [desktop app source](https://github.com/lastfm/lastfm-desktop/blob/f5962d15dd306e588da0e18182f174fa1142e3db/lib/unicorn/LoginProcess.cpp) (last commit 2020) | [Strawberry](https://github.com/strawberrymusicplayer/strawberry/blob/2bc1a0c9403271bfde380847dfe4634443634fe3/src/scrobbler/lastfmscrobbler.cpp#L194-L213), with a local server and `cb` |

Staff listed `auth.getToken` on 2026-11-26 among the methods that stay free
([announcement](https://support.last.fm/t/api-update-pro-will-not-be-required-to-use-scrobbling-methods/121188)),
so it isn't being switched off now. The terms let Last.fm drop any method without
notice ([§4.6](https://www.last.fm/api/tos)).

- **Token:** valid for 60 minutes and usable once
  ([auth spec §6.1](https://www.last.fm/api/authspec)). While waiting, `auth.getSession` answers
  14 (not authorized yet), 15 (expired) or 4 (invalid)
  ([method page](https://www.last.fm/api/show/auth.getSession)). Giving up halfway needs no clean-up
  call: the token just expires.
- **Session:** "infinite lifetime by default". Users revoke it in their Last.fm settings, and
  Last.fm recommends storing it securely ([auth spec §6.2](https://www.last.fm/api/authspec)).
- **Disconnecting:** the [API's method list](https://www.last.fm/api) has no method to end a session. The app can only
  forget its key; the user removes the app at
  [last.fm/settings/applications](https://www.last.fm/settings/applications) (linked from the docs; not
  opened, it needs a login).
- **Password sign-in** (`auth.getMobileSession`) exists, but its
  [how-to](https://www.last.fm/api/mobileauth) is deprecated too. The terms allow collecting passwords
  only through methods Last.fm provides, and only as far as necessary ([§2.8(d)](https://www.last.fm/api/tos)).
- **Account name:** keep the one `auth.getSession` returns. `user.getInfo` isn't on the free list;
  [Tonearm](https://codeberg.org/dergs/Tonearm/issues/322) broke on it in December (Observed).

## 2. The API key and shared secret

- **Key:** identifies the app on every call. It is visible to anyone who connects, because it is
  in the browser address.
- **Secret:** signs calls. The signature is the MD5 of the sorted parameters followed by the secret
  ([auth spec §8](https://www.last.fm/api/authspec)). Sending a Play takes the key, a signature
  and the user's session key, so a leaked secret alone gives no access to anyone's account
  (inference from [§7](https://www.last.fm/api/authspec)). It does let others act as the app and use up its limits.

### What the terms say

All from the [API terms](https://www.last.fm/api/tos):

- **Nothing about the shared secret,** or about publishing keys or putting them in distributed apps.
- **Pro:** the opening line requires Pro for uses "other than for scrobbling", but §2.2 requires it
  for any use. Staff's later post is the clearer one: existing keys keep scrobbling, creating a key
  needs Pro, and "once created, your API key can be freely used for scrobbling even after your Pro
  subscription ends"
  ([2026-11-26](https://support.last.fm/t/api-update-pro-will-not-be-required-to-use-scrobbling-methods/121188)).
- **Free methods** (same post): `track.scrobble`, `track.updateNowPlaying`, `track.removeNowPlaying`,
  `auth.getSession`, `auth.getToken`, `auth.getMobileSession`. Others return error 33 without Pro.
- **Scope:** "small, non-commercial, personal projects only". Commercial use needs consent first.
- **At most 3 active keys** per person, across all their accounts (§2.4).
- **The key holder** accepts the agreement, including an indemnity (§5.3), and must keep their
  registration details accurate (§2.4).
- **Last.fm can end access** at any time, with or without cause (§9.2).

The secret is **shown only once**, when the key is created. A lost secret means a new key
(Staff, [2026-12-07](https://support.last.fm/t/lost-api-key-and-shared-secret/121394)).

### What other projects do (Observed)

| Project | Where the key and secret are |
|---|---|
| [Web Scrobbler](https://github.com/web-scrobbler/web-scrobbler/blob/5cc40eb5dac1b2ed448ab3cde561a3d77de0f03e/src/core/scrobbler/lastfm/lastfm-scrobbler.ts#L22-L29), [Audacious](https://github.com/audacious-media-player/audacious-plugins/blob/b732da7cdb474c85e9e32d7dcf6446709e22c168/src/scrobbler2/scrobbler.h#L27-L28), [Rhythmbox](https://github.com/GNOME/rhythmbox/blob/2a5eb8b2f74248cdec762b68ccb7693fe4464d5d/plugins/audioscrobbler/rb-audioscrobbler-service.c#L41-L42) | In the public source |
| [mpris-scrobbler](https://github.com/mariusor/mpris-scrobbler/blob/b5a0d4e7626392835c317580b4f8f6ac6e10b9e3/meson_options.txt) | Defaults in the public build options, replaceable when building |
| [Strawberry](https://github.com/strawberrymusicplayer/strawberry/blob/2bc1a0c9403271bfde380847dfe4634443634fe3/cmake/ApiCredentials.cmake) | [CI secrets](https://github.com/strawberrymusicplayer/strawberry/blob/2bc1a0c9403271bfde380847dfe4634443634fe3/.github/workflows/build.yaml#L121-L126) added at build time, encrypted with a passphrase that ships beside them (so obfuscated). A build without them can't connect: "Missing Last.fm API key and/or API secret" |
| [Pano Scrobbler](https://github.com/kawaiiDango/pano-scrobbler/blob/9b17d8d849270f0196a819f609fb3e8e68e3fa39/composeApp/build.gradle.kts#L190-L210) | An untracked local file, obfuscated into the build. Building without it fails; [builders supply their own](https://github.com/kawaiiDango/pano-scrobbler/blob/9b17d8d849270f0196a819f609fb3e8e68e3fa39/instructions.md) |
| [Rescrobbled](https://github.com/InputUsername/rescrobbled/blob/2c5d69c16cc2bc097d31ba408bf300e5088a1a8e/README.md), [Navidrome](https://github.com/navidrome/navidrome/blob/d375150f9a89d800058686249c1ce5779708776f/conf/configuration.go#L1232-L1233) | None shipped: each user or server owner enters their own |

**What replacing a key costs.** Strawberry had its key in the public source until it
[removed it on 2026-08-31](https://github.com/strawberrymusicplayer/strawberry/commit/4542378961). On
2026-10-03 the maintainer [deactivated the old key](https://github.com/strawberrymusicplayer/strawberry/issues/2358).
Every older version stopped with error 26, including distribution packages and versions on systems the new
release doesn't support, and he [couldn't turn it back on](https://github.com/strawberrymusicplayer/strawberry/issues/2365).
A Flathub build was reported as shipping without a key. He gave no reason when asked.

### Trade-offs for #181

| | Project key, added to release builds | Each user's own key |
|---|---|---|
| User effort | Connect in the browser | Register an API account, paste a key and secret, then connect |
| Cost | Pro for one maintainer, at least when creating the key | **Pro for every user without an older key** |
| Request cap | Shared by everyone | One each |
| If misused or revoked | Everyone stops until they update | Only that user |
| Source and development builds | Need their own key, or Last.fm is unavailable | Same as releases |

The two combine: a project key in releases, replaceable by a user's own. The comparison with the
Discogs token breaks down on cost, because a Last.fm key now needs Pro.

## 3. Limits

**On requests** (Docs, [terms §4.4](https://www.last.fm/api/tos)):

- An average of 2 a second over any 5 minutes, **and 50,000 a calendar month**, "each aggregated
  across all API keys, accounts and applications owned or controlled by you". More needs written agreement.
- Clients must back off after errors and rate-limit answers.

**What 50,000 means for a shared key** (own arithmetic). Someone who plays 30 Songs a day makes about
1,800 requests a month with one "now playing" and one scrobble per Song: about **27 such users**. Without
"now playing", and sending Plays 10 at a time, it is about 90 requests a month: about 550 users.

**Not known:** whether scrobbles and sign-ins count, whether the cap is enforced or only contractual, and what
happens when it is reached. A developer [asked exactly this](https://support.last.fm/t/api-key-security-usage-limits-and-developer-concerns/121521)
on 2026-12-16 and had no answer when read. Staff asks makers of scrobblers to write to
partners@last.fm ([2026-11-18](https://support.last.fm/t/api-keys-will-require-pro-from-1st-december/121030)).

**On Plays, per Last.fm user:**

- There is a daily limit: ignored code 5, "Max daily scrobbles exceeded"
  ([docs](https://www.last.fm/api/scrobbling)).
- It was lowered in June 2026. Staff won't publish the number, says normal listening stays below it, and that
  importing thousands will hit it
  ([2026-06-24](https://support.last.fm/t/what-were-working-on/119032)). It "should reset overnight" (same
  thread, 2026-06-26). A user [reports 750](https://support.last.fm/t/121217) (unconfirmed).

**User-Agent:** Last.fm asks for an identifiable one on every request, to reduce the risk of a ban
([introduction](https://www.last.fm/api/intro)). The app's existing one fits.

## 4. Sending Plays and "now playing"

**What counts** ([docs](https://www.last.fm/api/scrobbling)): the track is longer than 30 seconds and was played for
at least half its length or 4 minutes, whichever is earlier. This is the rule in our
[Queue and playback](https://github.com/dorianclay/OpenTransorma/blob/main/docs/spec/queue-and-playback.md) spec. It can be
sent any time after that.

**Requests** are POSTs to `ws.audioscrobbler.com/2.0/`, form-encoded in UTF-8, signed, with
`format=json` for JSON answers ([REST docs](https://www.last.fm/api/rest)). The docs write the address with `http`;
Web Scrobbler and Navidrome use `https` (Observed).

| Field | [`track.scrobble`](https://www.last.fm/api/show/track.scrobble) | [`track.updateNowPlaying`](https://www.last.fm/api/show/track.updateNowPlaying) | In our Play? |
|---|---|---|---|
| `artist`, `track` | Required | Required | Yes, but either can be empty |
| `timestamp` | Required: when it **started**, Unix seconds, UTC | Not used | Yes, in milliseconds |
| `album`, `albumArtist` | Optional | Optional | Yes |
| `duration` (seconds) | Optional | Optional | Yes; stored as 0 when unknown |
| `trackNumber`, `mbid` | Optional | Optional | No |
| `chosenByUser` | Optional; 1 is assumed | Not used | Not needed for a user's own music |
| `api_key`, `api_sig`, `sk` | Required | Required | |

- **`albumArtist`** is for when it differs from the track artist (same pages).
- **Batches:** up to 50 Plays per scrobble request, as `artist[0]`, `artist[1]`… For the signature, names are sorted
  in ASCII order, so `artist[10]` comes before `artist[1]`
  ([docs](https://www.last.fm/api/show/track.scrobble)).
- **Order:** keep unsent Plays across restarts and send older ones first
  ([docs](https://www.last.fm/api/scrobbling)).
- **Never take names from the file name,** only from tags ([docs](https://www.last.fm/api/scrobbling)).
- **Corrections** Last.fm returns must not be applied without the user's approval, and most clients ignore them
  (same page).
- **Several Artists:** the API takes one string. Its docs give no rule for joining names. Staff's
  [naming guidelines](https://support.last.fm/t/what-are-the-guidelines-for-correcting-artist-and-track-names/197) (2019, about
  the catalogue, not the API) keep joint names only where a full release exists under them, and otherwise prefer the
  more prominent artist. Observed: Navidrome sends the display name, with an
  [option for the first Artist only](https://github.com/navidrome/navidrome/blob/d375150f9a89d800058686249c1ce5779708776f/adapters/lastfm/agent.go#L357-L362).
  Our Play stores the Artists already joined with `", "`, so "first Artist only" can't be worked out reliably from a stored Play.

**How old a Play may be.** The docs only say code 3 means "too far in the past". The number comes from moderators:
"it is not possible to submit scrobbles older than 14 days"
([2020](https://support.last.fm/t/all-scrobbles-ignored-with-code-1-artist-ignored-why/6754)). Pano Scrobbler
[uses 14 days too](https://github.com/kawaiiDango/pano-scrobbler/blob/9b17d8d849270f0196a819f609fb3e8e68e3fa39/composeApp/src/commonMain/kotlin/com/arn/scrobble/utils/Stuff.kt#L81).
In that thread Plays that were too old came back with code **1** (artist ignored), not 3, which a moderator called a bug.
Import tools get round the limit by using the current time, which falsifies the history (same thread).

**Duplicates.** The docs say nothing about how a repeated Play is handled, and there is no field for our Play's UUID.
Users report duplicates with the same timestamp ([2025](https://support.last.fm/t/114758),
[2026](https://support.last.fm/t/119760)), so Last.fm can't be relied on to drop them. The awkward case is a request that
timed out after Last.fm stored it: sending again may double it, and not sending may lose it.

**"Now playing"** ([docs](https://www.last.fm/api/scrobbling)):

- Optional but recommended. Send it when the user starts listening. It doesn't affect charts.
- **Don't retry it** when it fails.
- The docs say nothing about pause, resume, seeking, repeat, or how long it stays shown.
- Staff's free list names `track.removeNowPlaying`, but it has no documentation: it isn't in the
  [method list](https://www.last.fm/api) and [its page](https://www.last.fm/api/show/track.removeNowPlaying) is a 404.

## 5. Errors and ignored Plays

Read the answer's body whatever the HTTP status: a 200 can still be a failure
([docs](https://www.last.fm/api/scrobbling)). For a scrobble the docs give three outcomes:

| Outcome | Codes |
|---|---|
| Send again later | **11** service offline, **16** temporarily unavailable. Also no answer at all |
| Sign in again, then send | **9** invalid session key |
| Don't send again | "All other error codes" |

Some of the "other" codes aren't about the Play, so dropping it would lose it for no reason
([error list](https://www.last.fm/api/errorcodes)):

| Code | Meaning | Note |
|---|---|---|
| 8 | Operation failed | The error list itself says "Please try again" |
| 10, 13 | Invalid API key; bad signature | The app or its key is at fault. Every Play would fail |
| 26 | API key suspended | What Strawberry users saw. Signing in again doesn't help; updating the app does |
| 29 | Rate limit exceeded | The terms require backing off, which implies trying later. One user [got it for over a day](https://support.last.fm/t/119760) after many duplicates, so it may also signal the daily limit (Observed) |
| 33 | Key owner needs Pro | Shouldn't occur on the free methods |
| 6, 7 | Missing or invalid parameter | The Play is at fault. One bad Play can fail its whole batch (Observed, below) |

**Observed handling:**

- Strawberry got stuck resending a batch with one bad Play; it now
  [resends them one by one](https://github.com/strawberrymusicplayer/strawberry/pull/2756) on 6 and 7 and keeps the Plays
  on other errors.
- A revoked session arrives as HTTP 403 with error 9. Strawberry missed that and
  [showed an error every 30 seconds](https://github.com/strawberrymusicplayer/strawberry/pull/2635).
- Navidrome [notes](https://github.com/navidrome/navidrome/blob/d375150f9a89d800058686249c1ce5779708776f/adapters/lastfm/client.go#L24-L29)
  that 29 arrives with HTTP 200 and no `Retry-After`. It waits
  [5 seconds, doubling to 4 minutes](https://github.com/navidrome/navidrome/blob/d375150f9a89d800058686249c1ce5779708776f/core/scrobbler/buffered_scrobbler.go#L15-L20),
  and forgets the session on 9.

**Ignored Plays** are not errors: the answer is "ok", with a code for each Play, and the others in the batch are still
accepted ([docs](https://www.last.fm/api/scrobbling)).

| Code | Why | Worth sending again? (inference) |
|---|---|---|
| 1, 2 | Artist or track filtered, such as "Unknown Artist" | No |
| 3 | Too old | No |
| 4 | Too far in the future | Not unless the computer's clock was wrong |
| 5 | Daily limit | Possibly the next day; the docs don't say |

More codes may be added (same page), so unknown ones need a default.

## 6. What the terms require in the UI

All from the [API terms](https://www.last.fm/api/tos) unless linked otherwise.

- **Credit and logo:** §2.5 says to use a "powered by AudioScrobbler and Last.fm" logo linking to Last.fm. The summary and
  §4.2.2 tie the credit to *using or publishing Last.fm Data*, meaning data received from the API. An app that only sends
  Plays shows almost none. Whether §2.5 still applies isn't stated.
- **Logos need written approval** (§7.1), and must not suggest that Last.fm endorses the app.
- **Links:** a link to Last.fm from a page with a user's profile information should go to `https://www.last.fm/user/<name>` (§2.5).
- **"Public access to pages"** using the API needs prior written approval (§2.5). It reads as being about websites. A
  moderator asked about in-app screens [sent the developer to staff](https://support.last.fm/t/121470).
- **Publicity** about using Last.fm Data needs prior written consent (§8.2). Whether a release note counts isn't stated.
- **Privacy:** handling of Last.fm Data must be at least as strict as Last.fm's privacy policy (§2.6). No wording for the
  app is prescribed.
- **Useful for what Settings says:** Last.fm uses scrobbles for recommendations and charts, and its
  [privacy policy](https://www.last.fm/legal/privacy) (2026-05-26) describes sharing information about users' interests with
  advertisers. "Now playing" appears on the user's
  [profile page](https://www.last.fm/api/scrobbling).

## 7. Not confirmed

- Whether scrobbling counts towards 50,000 requests a month, and how that is enforced.
- Whether shipping the secret in a public app is acceptable to Last.fm. The terms are silent, and no staff statement was found.
- How long the token flow will last, and whether a `localhost` callback is officially fine.
- The exact age limit today (14 days is from moderators, in 2020) and the daily limit.
- How repeated Plays are treated, and how long "now playing" stays visible.
- Whether an app that only sends Plays must show the logo.

Nothing here was tested against the live API. Some last.fm pages first refused automated requests (HTTP 406) and loaded on a
later try. All the pages cited as Docs were read in full, except the privacy policy and terms of use, which were searched for the relevant parts.

## 8. Questions this raises

1. Is someone willing to pay for Pro, at least once, to create the project's key? Or does a maintainer already have a key
   from before 2026-12-01 that could be used?
2. Should the project write to partners@last.fm before 0.2.0 about the monthly cap and a key in an open-source app?
3. If the cap applies, should "now playing" be off by default or left out? It is about half the requests or more.
4. Should Plays keep their Artists as separate values from now on, so #182 can choose how to send them? That would change the
   Play event format.
