// What the Crate says about linking Songs as the same Recording (#119), where the user
// decides: accurate to `recordings::link` / `unlink` / `undo`, the Song page and Swap in.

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
