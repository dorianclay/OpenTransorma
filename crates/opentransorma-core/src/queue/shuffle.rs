//! Shuffle order: random, but avoiding two Songs by the same Artist back to back where
//! it can (docs/spec/queue-and-playback.md, "Shuffle and repeat").

use std::collections::hash_map::RandomState;
use std::collections::{BTreeSet, HashMap};
use std::hash::BuildHasher;
use std::time::{SystemTime, UNIX_EPOCH};

/// The random numbers behind shuffle. Seed it in tests to get the same order every run.
#[derive(Debug, Clone)]
pub struct ShuffleRng(u64);

impl ShuffleRng {
    /// Always produces the same sequence for the same seed.
    pub fn seeded(seed: u64) -> Self {
        Self(seed)
    }

    /// A different sequence each time.
    pub fn from_entropy() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        Self(RandomState::new().hash_one(nanos))
    }

    /// SplitMix64.
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..n`. `n` must not be 0.
    pub(crate) fn below(&mut self, n: usize) -> usize {
        // The modulo bias is irrelevant at Queue sizes.
        (self.next_u64() % n as u64) as usize
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

/// Two Songs clash when both have an Artist and it's the same one.
fn clash(a: Option<&str>, b: Option<&str>) -> bool {
    a.is_some() && a == b
}

/// A random order for Songs by `artists` (one per Song; `None` when unknown), played
/// after a Song by `previous`. Returns indexes into `artists`.
///
/// No two neighbours share an Artist whenever such an order exists. When one Artist
/// has too many Songs for that, their Songs are spread as far apart as the rest allow.
pub(crate) fn spread_order(
    artists: &[Option<&str>],
    previous: Option<&str>,
    rng: &mut ShuffleRng,
) -> Vec<usize> {
    // Picking from a shuffled list keeps every choice below random.
    let mut remaining: Vec<usize> = (0..artists.len()).collect();
    rng.shuffle(&mut remaining);

    let mut counts: HashMap<&str, usize> = HashMap::new();
    for artist in artists.iter().flatten() {
        *counts.entry(artist).or_default() += 1;
    }
    let mut by_count: BTreeSet<(usize, &str)> = counts.iter().map(|(a, c)| (*c, *a)).collect();

    let mut previous = previous;
    let mut order = Vec::with_capacity(artists.len());
    while !remaining.is_empty() {
        let left = remaining.len();
        // With `left` places to fill, an Artist with more than half of them must go
        // next, or two of their Songs will end up together.
        let crowded = by_count
            .iter()
            .rev()
            .find(|(_, a)| Some(*a) != previous)
            .filter(|(c, _)| *c > left / 2)
            .map(|(_, a)| *a);
        let pos = match crowded {
            Some(artist) => remaining.iter().rposition(|&i| artists[i] == Some(artist)),
            None => remaining
                .iter()
                .rposition(|&i| !clash(artists[i], previous)),
        }
        // Only the previous Artist is left: nothing to spread.
        .unwrap_or(remaining.len() - 1);
        let picked = remaining.swap_remove(pos);
        if let Some(artist) = artists[picked] {
            let count = counts.get_mut(artist).expect("counted above");
            by_count.remove(&(*count, artist));
            *count -= 1;
            if *count > 0 {
                by_count.insert((*count, artist));
            }
        }
        previous = artists[picked];
        order.push(picked);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clashes(order: &[usize], artists: &[Option<&str>], previous: Option<&str>) -> usize {
        let mut prev = previous;
        let mut n = 0;
        for &i in order {
            if clash(artists[i], prev) {
                n += 1;
            }
            prev = artists[i];
        }
        n
    }

    fn is_permutation(order: &[usize], n: usize) -> bool {
        let mut sorted = order.to_vec();
        sorted.sort_unstable();
        sorted == (0..n).collect::<Vec<_>>()
    }

    #[test]
    fn the_same_seed_gives_the_same_order() {
        let artists: Vec<Option<&str>> = (0..20).map(|_| None).collect();
        let a = spread_order(&artists, None, &mut ShuffleRng::seeded(7));
        let b = spread_order(&artists, None, &mut ShuffleRng::seeded(7));
        let c = spread_order(&artists, None, &mut ShuffleRng::seeded(8));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(is_permutation(&a, 20));
    }

    #[test]
    fn no_artist_plays_twice_in_a_row_when_that_can_be_avoided() {
        // 5 by A, 4 by B, 3 by C, 2 unknown: an order without clashes exists.
        let mut artists = vec![Some("a"); 5];
        artists.extend([Some("b"); 4]);
        artists.extend([Some("c"); 3]);
        artists.extend([None, None]);
        for seed in 0..500 {
            let order = spread_order(&artists, None, &mut ShuffleRng::seeded(seed));
            assert!(is_permutation(&order, artists.len()));
            assert_eq!(clashes(&order, &artists, None), 0, "seed {seed}: {order:?}");
        }
    }

    #[test]
    fn the_song_playing_now_counts_as_the_previous_artist() {
        // A, A, B after an A: only "A B A" avoids a clash.
        let artists = [Some("a"), Some("a"), Some("b")];
        for seed in 0..100 {
            let order = spread_order(&artists, Some("b"), &mut ShuffleRng::seeded(seed));
            assert_eq!(clashes(&order, &artists, Some("b")), 0, "seed {seed}");
        }
    }

    #[test]
    fn a_dominant_artist_is_spread_as_far_as_possible() {
        // 6 by A and 2 by B: the best is A B A B A A A A (or similar), with 3 clashes.
        let mut artists = vec![Some("a"); 6];
        artists.extend([Some("b"); 2]);
        for seed in 0..100 {
            let order = spread_order(&artists, None, &mut ShuffleRng::seeded(seed));
            assert!(is_permutation(&order, artists.len()));
            assert_eq!(clashes(&order, &artists, None), 3, "seed {seed}");
        }
    }

    #[test]
    fn songs_without_an_artist_never_clash() {
        let artists = [None, None, None];
        let order = spread_order(&artists, None, &mut ShuffleRng::seeded(1));
        assert_eq!(clashes(&order, &artists, None), 0);
    }

    #[test]
    fn large_queues_shuffle_quickly() {
        let names: Vec<String> = (0..500).map(|i| format!("artist {i}")).collect();
        let artists: Vec<Option<&str>> = (0..50_000)
            .map(|i| Some(names[i % names.len()].as_str()))
            .collect();
        let order = spread_order(&artists, None, &mut ShuffleRng::seeded(3));
        assert_eq!(clashes(&order, &artists, None), 0);
    }
}
