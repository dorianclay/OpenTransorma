# Waveform in the player bar

An optional overview of the whole playing Song, coloured by frequency, in place of the plain seek bar. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). How such a waveform can be computed, and what it costs, is in the [analysis findings](https://github.com/dorianclay/OpenTransorma/blob/research/waveform-analysis/docs/research/waveform-analysis.md). The look was chosen from a throwaway prototype (#180, branch `prototype/waveform-play-bar`).

A zoomed waveform scrolling around the playhead is out of scope. When waveforms are computed, where they are kept, and what shows while one isn't ready are still to be decided (#185).

## In the player bar

- **Off by default.** Off, the player bar is exactly as in [Queue and playback](queue-and-playback.md#the-player-bar).
- **On, it takes the seek bar's place:** under the buttons, with the elapsed and total time either side, up to 820 px wide. Nothing else in the player bar moves.
- **The bar's height** stays 84 px with a short or medium waveform, and grows by a few pixels for a tall one.
- **What has been played** is in full colour and the rest is the same waveform faded (32% opacity), with a thin line at the playhead. This isn't a choice.
- **Stretched to the Song's own loudest point,** which fills the height, so a quiet Song is as easy to seek in as a loud one. It is done when drawing; stored levels stay as measured.

## Seeking

- **Pointing** shows a thin line and the time there, in a small label above the waveform.
- **Click or drag** to seek. As with the plain seek bar, a drag moves the played part and seeks on release.
- **Keyboard:** the arrow keys move 5 s, Page Up and Page Down 30 s, Home and End to either end. Quick presses add up. The focus ring shows around the waveform.
- It is a slider to screen readers, which hear "1:05 of 3:20" as they do now.
- It can't seek when the plain seek bar can't: a Queue reopened paused, until it resumes.

## The user's choices

In Settings → **Appearance** → **Play bar**, below the switch **Show the song's waveform**. They show only while it is on, and apply at once.

| Choice | Options | Default |
|---|---|---|
| **Colours** | Warm blend, DJ blend, Three layers, One colour | Warm blend |
| **Shape** | Bars, Filled | Bars |
| **Sides** | One-sided, Mirrored | One-sided |
| **Height** | Short (20 px), Medium (24 px), Tall (36 px) | Medium |

- **Reset to defaults** puts these four back at once, without asking. The waveform stays on. The button is disabled while all four are at their defaults.
- **Per device**, with the switch, in `device.json`.

### Colours

Low, mid and high levels are kept for each point and coloured when drawing, so changing the colours or the theme needs no new analysis.

- **Warm blend** and **DJ blend** mix a colour per band by how strong each band is. The strongest band clearly leads and the mix is brought back to full brightness, or most Songs turn a muddy brown.
- **Three layers** draws low, mid and high over one another in the warm colours, each at its own height, high in front.
- **One colour** is the accent colour; only the height changes.

| | Low | Mid | High |
|---|---|---|---|
| Warm, light theme | `#b04a26` | `#d19a2e` | `#2f8a94` |
| Warm, dark theme | `#e8683c` | `#efbf55` | `#74cdd6` |
| DJ, light theme | `#d32f3f` | `#3a9a4a` | `#2b6fd6` |
| DJ, dark theme | `#ff4d5e` | `#4fd06a` | `#5aa2ff` |

The colours are decoration: nothing is said by colour alone.
