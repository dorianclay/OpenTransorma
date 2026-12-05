// Why a file can't be imported, in plain words, and what the user can do
// (docs/spec/housekeeping-crate.md, "Unimportable files"). The reader's own message is
// kept under Details (UnimportableReason.tsx).
import type { UnimportableCause } from './api'

export type Explanation = { why: string; todo: string }

/** What each cause means for the user. */
export const EXPLANATIONS: Record<UnimportableCause, Explanation> = {
  not_audio: {
    why: "This file isn't audio OpenTransorma recognises.",
    todo: 'It may be a document or picture with an audio file’s name. Look at it in Files, then replace it with the real audio or delete it.',
  },
  empty: {
    why: 'The file is empty (0 bytes).',
    todo: 'Copy or download it again from where it came from.',
  },
  damaged: {
    why: 'The file is damaged.',
    todo: 'Re-download or re-rip it. If it plays in other apps, saving its tags again with another tag editor may repair it.',
  },
  unsupported: {
    why: "This format isn't supported.",
    todo: 'Convert it to MP3, AAC, ALAC, FLAC, Ogg Vorbis, Opus, WAV or AIFF to add it to the Library.',
  },
  protected: {
    why: 'The file is copy-protected (DRM).',
    todo: 'Protected files only play in the store’s own app. Get a DRM-free copy (for example by downloading it again from the store), then delete this one.',
  },
}

/** For a Song found Unimportable before reasons were kept. */
export const UNKNOWN: Explanation = {
  why: "This file couldn't be imported.",
  todo: 'It is checked again at the next scan, which says why.',
}

export function explain(cause: UnimportableCause | null): Explanation {
  return cause ? (EXPLANATIONS[cause] ?? UNKNOWN) : UNKNOWN
}
