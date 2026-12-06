// The right sidebar's tabs (#130): Details (the Song playing now) and the Queue.

export type RightTab = 'details' | 'queue'

export const isRightTab = (v: unknown): v is RightTab => v === 'details' || v === 'queue'

/** The Queue tab's label: "Queue: 12 songs", "Queue: 1 song", or just "Queue" when it's empty. */
export function queueTabLabel(count: number): string {
  if (count === 0) return 'Queue'
  return `Queue: ${count.toLocaleString('en-US')} ${count === 1 ? 'song' : 'songs'}`
}
