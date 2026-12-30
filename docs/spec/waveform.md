# Waveform in the player bar

An optional overview of the whole playing Song, colored by frequency, in place of the plain seek bar. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). How such a waveform can be computed, and what it costs, is in the [analysis findings](https://github.com/dorianclay/OpenTransorma/blob/research/waveform-analysis/docs/research/waveform-analysis.md). The look was chosen from a throwaway prototype (#180, branch `prototype/waveform-play-bar`).

A zoomed waveform scrolling around the playhead is out of scope.

## In the player bar

- **Off by default.** Off, the player bar is exactly as in [Queue and playback](queue-and-playback.md#the-player-bar).
- **On, it takes the seek bar's place:** under the buttons, with the elapsed and total time either side, up to 820 px wide. Nothing else in the player bar moves.
- **The bar's height** stays 84 px with a short or medium waveform, and grows by a few pixels for a tall one. While the option is on it has that height whether or not a waveform shows.
- **What has been played** is in full color and the rest is the same waveform faded (32% opacity), with a thin line at the playhead. This isn't a choice.
- **As high as the Song is loud there,** by the average level of what each bar covers, not its highest sample. In most modern music that sample is at the maximum nearly all the time, so the waveform would be a solid block.
- **Stretched to the Song's own loudest part,** which fills the height, so a quiet Song is as easy to seek in as a loud one. It is done when drawing; stored levels stay as measured. A Song that never gets above -60 dB counts as silent, and silence is a thin line.

## Seeking

- **Pointing** shows a thin line and the time there, in a small label above the waveform.
- **Click or drag** to seek. As with the plain seek bar, a drag moves the played part and seeks on release.
- **Keyboard:** the arrow keys move 5 s, Page Up and Page Down 30 s, Home to the start and End to the last second, so it doesn't start the next Song. Quick presses add up. The focus ring shows around the waveform.
- It is a slider to screen readers, which hear "1:05 of 3:20" as they do now.
- It can't seek when the plain seek bar can't: a Queue reopened paused, until it resumes, or a Song of unknown length. The waveform still shows.
- A drag is given up if the Song ends meanwhile, so it never seeks in the next one.

## Computing waveforms

- **Only while the option is on,** for the playing Song and the next one in the Queue. Turning it on starts with the playing Song at once. The rest of the Library is never analysed ahead: a 4-minute Song took under a second.
- **Off the playback and UI threads,** one Song at a time, at normal priority, the playing Song first. When a Song is no longer playing or next, its analysis is dropped; so is the next Song's when another starts playing that has no waveform yet.
- **In a decode of its own,** apart from the loudness measurement, which runs in the background and skips many Songs.
- **What is kept:** 1,440 points over the whole Song, each with its peak and its low, mid and high levels, a byte each (5,760 bytes). Bands split at 200 Hz and 2 kHz, over every channel, so sound that is opposite in two channels doesn't vanish. The peak is the highest sample (kept, but not drawn), a band's level its RMS, both against full scale. A byte holds the square root of the level, so a quiet Song still has enough steps to be stretched.
- **Spread over the length the player goes by:** the one in the file's header, so a point is where seeking lands; the decoded length where the header has none. Where a file ends before its header says, the rest is silent. A very short Song fills all the points too.
- **Cloud-only Songs are never downloaded for a waveform.** Once the app has downloaded one to play it, it is analysed like any other.
- **Files are only read,** never written.

### Until it is ready

The plain seek bar shows, in the space the waveform will take, so nothing moves when it appears and seeking always works. It stays for a Song that can't be analysed, without a message; that is tried again the next time the Song plays. While the user holds one of the two sliders, the other doesn't take its place.

### The cache

- **On this device,** in `<app-data>/OpenTransorma/waveforms/`, for every Library on it, and never in the Library Database: waveforms would make that 7 to 8 times as large, and the whole file is copied at every publish. Each device computes its own. A read-only Library gets waveforms too.
- **At most 10 MB** (10,000,000 bytes) on disk with all that SQLite adds, about 1,550 Songs. Over that, the ones played longest ago go first; they are computed again when next played.
- **Found by the audio, not the file:** by the Song's audio key ([Scanning](scanning.md)), so editing Tags, renaming or moving a file keeps its waveform, and changed audio gets a new one. The key is computed from the file each time (it takes about a millisecond), not read from the Library Database, where it may be missing or older than the file. A file no audio key can be found for is analysed, but its waveform isn't kept.
- **A version number** for the analysis: after a change to how it is computed, older waveforms count as missing.
- **It can be deleted at any time.** A damaged cache is started again, never reported as an error. Turning the option off keeps it.

## The user's choices

In Settings → **Appearance** → **Play bar**, below the switch **Show the song's waveform**. They show only while it is on, and apply at once.

| Choice | Options | Default |
|---|---|---|
| **Colors** | Warm blend, DJ blend, Three layers, One color | Warm blend |
| **Shape** | Bars, Filled | Bars |
| **Sides** | One-sided, Mirrored | One-sided |
| **Height** | Short (20 px), Medium (24 px), Tall (36 px) | Medium |

- **Reset to defaults** puts these four back at once, without asking. The waveform stays on. The button is disabled while all four are at their defaults.
- **Per device**, with the switch, in `device.json`.

### Colors

Low, mid and high levels are kept for each point and colored when drawing, so changing the colors or the theme needs no new analysis.

- **Warm blend** and **DJ blend** mix a color per band by how strong each band is. The strongest band clearly leads and the mix is brought back to full brightness, or most Songs turn a muddy brown.
- **Three layers** draws low, mid and high over one another in the warm colors, each at its own height, high in front, stretched together so the strongest fills the height.
- **One color** is the accent color; only the height changes.

| | Low | Mid | High |
|---|---|---|---|
| Warm, light theme | `#b04a26` | `#d19a2e` | `#2f8a94` |
| Warm, dark theme | `#e8683c` | `#efbf55` | `#74cdd6` |
| DJ, light theme | `#d32f3f` | `#3a9a4a` | `#2b6fd6` |
| DJ, dark theme | `#ff4d5e` | `#4fd06a` | `#5aa2ff` |

The colors are decoration: nothing is said by color alone.
