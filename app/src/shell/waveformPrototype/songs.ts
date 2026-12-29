// PROTOTYPE (#180): made-up Songs and made-up waveforms, no audio anywhere.
import type { SongRow } from '../../api'

/** Low, mid, high and overall level (0 to 1) at each point of a Song. */
export type Wave = { low: Float32Array; mid: Float32Array; high: Float32Array; peak: Float32Array }
type Section = [length: number, low: number, mid: number, high: number]
type Made = { title: string; artist: string; album: string; seconds: number; beat: number; swell: number; sections: Section[] }

const MADE: Made[] = [
  { title: 'Night Drive (dance: intro, two drops)', artist: 'Test Signal', album: 'Made-up Waveforms', seconds: 252, beat: 0.45, swell: 0.05,
    sections: [[8, 0.1, 0.15, 0.4], [8, 0.65, 0.2, 0.45], [10, 0.7, 0.5, 0.5], [6, 0.08, 0.5, 0.35], [3, 0.1, 0.6, 0.8], [18, 1, 0.65, 0.7], [10, 0.12, 0.55, 0.25], [4, 0.15, 0.6, 0.85], [18, 1, 0.75, 0.75], [9, 0.65, 0.2, 0.4], [6, 0.08, 0.1, 0.25]] },
  { title: 'Porch Light (acoustic, soft)', artist: 'Two Chairs', album: 'Made-up Waveforms', seconds: 184, beat: 0.25, swell: 0.35,
    sections: [[8, 0.2, 0.35, 0.12], [16, 0.25, 0.5, 0.18], [12, 0.35, 0.65, 0.3], [16, 0.25, 0.5, 0.18], [12, 0.4, 0.75, 0.35], [10, 0.15, 0.4, 0.12], [14, 0.4, 0.8, 0.4], [8, 0.15, 0.25, 0.08]] },
  { title: 'Wall of Sound (loud all the way)', artist: 'The Limiters', album: 'Made-up Waveforms', seconds: 218, beat: 0.08, swell: 0.04,
    sections: [[4, 0.6, 0.8, 0.6], [20, 0.85, 0.95, 0.7], [16, 0.9, 1, 0.85], [20, 0.85, 0.95, 0.7], [16, 0.9, 1, 0.85], [8, 0.6, 0.85, 0.5], [18, 0.95, 1, 0.9]] },
  { title: 'Slow Water (piano, very quiet)', artist: 'M. Example', album: 'Made-up Waveforms', seconds: 410, beat: 0.1, swell: 0.6,
    sections: [[14, 0.08, 0.15, 0.03], [20, 0.12, 0.25, 0.05], [16, 0.25, 0.45, 0.12], [8, 0.4, 0.7, 0.25], [20, 0.1, 0.2, 0.05], [22, 0.06, 0.12, 0.03]] },
  { title: 'Warehouse Mix (an hour long)', artist: 'Test Signal', album: 'Made-up Waveforms', seconds: 3720, beat: 0.35, swell: 0.1,
    sections: Array.from({ length: 24 }, (_, i): Section => i % 4 === 3 ? [2, 0.15, 0.5, 0.4] : [5 + (i % 3), 0.8 + (i % 2) * 0.2, 0.35 + (i % 5) * 0.12, 0.4 + (i % 3) * 0.17]) },
  { title: 'Interlude (24 seconds)', artist: 'Two Chairs', album: 'Made-up Waveforms', seconds: 24, beat: 0.2, swell: 0.3,
    sections: [[4, 0.1, 0.4, 0.3], [6, 0.3, 0.6, 0.5], [3, 0.1, 0.3, 0.6]] },
]

export const SONGS: SongRow[] = MADE.map((m, i) => ({
  id: `song-${i}`, relPath: `${m.title}.flac`, title: m.title, artist: m.artist, album: m.album,
  durationMs: m.seconds * 1000, status: 'present', cloudOnly: false, tagsState: 'read',
}))

const POINTS = 1440
function make(m: Made, seed: number): Wave {
  let s = seed * 7919 + 17
  const random = () => ((s = (s * 48271) % 2147483647) / 2147483647)
  const wave: Wave = { low: new Float32Array(POINTS), mid: new Float32Array(POINTS), high: new Float32Array(POINTS), peak: new Float32Array(POINTS) }
  const total = m.sections.reduce((n, [length]) => n + length, 0)
  let from = 0
  for (const [length, low, mid, high] of m.sections) {
    const to = Math.min(POINTS, from + (length / total) * POINTS)
    for (let i = Math.floor(from); i < to; i++) {
      const swell = 1 - m.swell * (0.5 + 0.5 * Math.sin(i / 11 + seed)) * (0.6 + 0.4 * random())
      const hit = () => 1 - m.beat * random()
      wave.low[i] = low * swell * hit()
      wave.mid[i] = mid * swell * (1 - 0.35 * random())
      wave.high[i] = high * swell * (1 - 0.5 * random())
      wave.peak[i] = Math.min(1, Math.max(wave.low[i], wave.mid[i] * 0.9, wave.high[i] * 0.7) + 0.02)
    }
    from = to
  }
  return wave
}
const WAVES = new Map(MADE.map((m, i) => [`song-${i}`, make(m, i + 1)]))
export const waveOf = (song: string | undefined) => (song ? WAVES.get(song) : undefined)
