//! Union-find over Songs that refuses to join two groups an unlink keeps apart.

/// Songs (by index) joined into groups. Each group root carries the Songs its members
/// were unlinked from; a join that would put an unlinked pair together is refused.
pub(super) struct Groups {
    parent: Vec<usize>,
    /// Per root: Songs some member of the group is unlinked from.
    unlinked: Vec<Vec<usize>>,
}

impl Groups {
    /// `n` Songs, each its own group, with these pairs never to be grouped.
    pub(super) fn new(n: usize, unlinks: &[(usize, usize)]) -> Self {
        let mut unlinked = vec![Vec::new(); n];
        for &(a, b) in unlinks {
            unlinked[a].push(b);
            unlinked[b].push(a);
        }
        Self {
            parent: (0..n).collect(),
            unlinked,
        }
    }

    /// The root of `x`'s group.
    pub(super) fn root(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    /// Joins the groups of `a` and `b`, unless some member of one is unlinked from some
    /// member of the other. Returns whether they are now one group.
    pub(super) fn join(&mut self, a: usize, b: usize) -> bool {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra == rb {
            return true;
        }
        // Unlinks are recorded on both sides, so checking one group's list is enough.
        let (small, large) = if self.unlinked[ra].len() <= self.unlinked[rb].len() {
            (ra, rb)
        } else {
            (rb, ra)
        };
        for i in 0..self.unlinked[small].len() {
            let other = self.unlinked[small][i];
            if self.root(other) == large {
                return false;
            }
        }
        let moved = std::mem::take(&mut self.unlinked[small]);
        self.unlinked[large].extend(moved);
        self.parent[small] = large;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unlink_keeps_two_groups_apart_whoever_joins_them() {
        // 0-1 unlinked. 0 joins 2, 1 joins 3; joining 2 and 3 would put 0 with 1.
        let mut g = Groups::new(4, &[(0, 1)]);
        assert!(g.join(0, 2));
        assert!(g.join(1, 3));
        assert!(!g.join(2, 3));
        assert!(!g.join(3, 0));
        assert_ne!(g.root(0), g.root(1));
        assert_eq!(g.root(0), g.root(2));
        assert_eq!(g.root(1), g.root(3));
    }
}
