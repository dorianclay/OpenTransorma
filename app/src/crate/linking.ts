// What the Crate says about linking Songs as the same Recording (#119), where the user
// decides: accurate to `recordings::link` / `unlink` / `undo`, the Song page and Swap in.

// What the Crate says about version links (#129), in the same style: accurate to
// `versions::link` / `unlink` / `undo` and the Song page's Other versions.

export const VERSION_INTRO =
  'Each pair looks like a song and another version of it: a remix, edit, extended mix, live or acoustic take. Accept link if it is; Reject link if it isn’t.'

export const VERSION_EXPLAINED = [
  'Accept link marks one song as a version of the other. They stay two different recordings: nothing in either file changes, and both albums stay as they are.',
  'Each song’s page then lists the other under “Other versions”, with its label and album, both ways. Versions linked to the same song are listed on each other’s pages too.',
  'Plays, Swap in and recording grouping are unaffected: plays stay with the song that was played, a version is never swapped in for a missing song, and “Same recording?” still treats them as different music.',
  'Reject link marks them as not versions of each other. This pair isn’t suggested again, even if their tags still match.',
  'Changed your mind? Undo, on the message that appears after either choice, puts everything back as it was and the pair is suggested again. Later, a song page’s Unlink removes a version, and its Link a version… links one by hand.',
]

export const LINK_INTRO =
  "Each pair looks like the same music in two files. Accept link if they're the same recording; Reject link if they aren't."

export const LINK_EXPLAINED = [
  'Accept link marks the two songs as copies of the same recording. Nothing in either file changes, and both albums stay as they are.',
  'Each song’s page then lists the other under “Other copies of this recording”, and the other’s album under “Appears on”.',
  'If one copy goes missing, the crate offers to swap in the other: the missing copy’s playlist entries and plays move to it, and the missing copy leaves the library.',
  'If either song already has other copies, they all become one recording.',
  'Reject link marks them as different recordings. This pair isn’t suggested again, even if their tags still match.',
  'Changed your mind? Undo, on the message that appears after either choice, puts everything back as it was and the pair is suggested again. Later, Unlink beside a copy under “Other copies of this recording” on a song page separates it again.',
]
