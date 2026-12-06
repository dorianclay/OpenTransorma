// What the Crate says about linking Songs as the same Recording (#119), where the user
// decides: accurate to `recordings::link` / `unlink` / `undo`, the Song page and Swap in.

// What the Crate says about version links (#129), in the same style: accurate to
// `versions::link` / `unlink` / `undo` and the Song page's Other versions.

export const VERSION_INTRO =
  'Each pair looks like a Song and another version of it: a remix, edit, extended mix, live or acoustic take. Accept link if it is; Reject link if it isn’t.'

export const VERSION_EXPLAINED = [
  'Accept link marks one Song as a version of the other. They stay two different Recordings: nothing in either file changes, and both Albums stay as they are.',
  'Each Song’s page then lists the other under “Other versions”, with its label and Album, both ways. Versions linked to the same Song are listed on each other’s pages too.',
  'Plays, Swap in and Recording grouping are unaffected: Plays stay with the Song that was played, a version is never swapped in for a Missing Song, and “Same Recording?” still treats them as different music.',
  'Reject link marks them as not versions of each other. This pair isn’t suggested again, even if their Tags still match.',
  'Changed your mind? Undo, on the message that appears after either choice, puts everything back as it was and the pair is suggested again. Later, a Song page’s Unlink removes a version, and its Link a version… links one by hand.',
]

export const LINK_INTRO =
  "Each pair looks like the same music in two files. Accept link if they're the same Recording; Reject link if they aren't."

export const LINK_EXPLAINED = [
  'Accept link marks the two Songs as copies of the same Recording. Nothing in either file changes, and both Albums stay as they are.',
  'Each Song’s page then lists the other under “Other copies of this Recording”, and the other’s Album under “Appears on”.',
  'If one copy goes Missing, the Crate offers to swap in the other: the Missing copy’s Playlist entries and Plays move to it, and the Missing copy leaves the Library.',
  'If either Song already has other copies, they all become one Recording.',
  'Reject link marks them as different Recordings. This pair isn’t suggested again, even if their Tags still match.',
  'Changed your mind? Undo, on the message that appears after either choice, puts everything back as it was and the pair is suggested again. Later, Unlink beside a copy under “Other copies of this Recording” on a Song page separates it again.',
]
