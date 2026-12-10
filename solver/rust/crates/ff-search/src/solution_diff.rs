//! Port of `SolutionDiff.cs`: two solutions lined up by the states they pass through.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

use ff_physics::Level;

use crate::solution_trace::{SolutionError, SolutionTrace};

/// One place where two solutions differ: from a state both pass through, the
/// current solution plays moves `[start, end)` and the reference
/// `[ref_start, ref_end)` to the next state both share. `closed` is false for a
/// tail whose final states differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DiffSite {
    pub start: usize,
    pub end: usize,
    pub ref_start: usize,
    pub ref_end: usize,
    pub closed: bool,
}

impl DiffSite {
    pub fn new(start: usize, end: usize, ref_start: usize, ref_end: usize, closed: bool) -> DiffSite {
        DiffSite { start, end, ref_start, ref_end, closed }
    }

    /// Current moves minus reference moves in this site (negative: the current one is shorter here).
    pub fn length_delta(&self) -> isize {
        (self.end - self.start) as isize - (self.ref_end - self.ref_start) as isize
    }
}

impl std::fmt::Display for DiffSite {
    /// C#'s record `ToString()`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "DiffSite {{ Start = {}, End = {}, RefStart = {}, RefEnd = {}, Closed = {}, LengthDelta = {} }}",
            self.start,
            self.end,
            self.ref_start,
            self.ref_end,
            if self.closed { "True" } else { "False" },
            self.length_delta()
        )
    }
}

/// Lines two solutions of one level up by the **states** they pass through, not by
/// their move strings - the solver's twin of the web compare view
/// (web/src/game/SolutionDiff.ts, root docs/086). A longest common subsequence of
/// the two state-key traces ([`SolutionTrace`]) gives the states both pass through,
/// in order; between two consecutive ones either both play the same single move or
/// they differ. Each difference is a site: a window from one shared state to
/// another, in the current solution's coordinates - exactly what a window
/// `[start, end]` means to the window optimiser (states[start] to states[end]).
/// Where the reference is longer, the shorter current stretch is the one a deeper
/// window search around it may still shorten.
pub struct SolutionDiff;

impl SolutionDiff {
    /// The sites where `current` differs from `reference`, both solutions of
    /// `level`, sorted and non-overlapping, in current coordinates.
    pub fn sites(level: &Arc<Level>, current: &str, reference: &str) -> Result<Vec<(usize, usize)>, SolutionError> {
        Ok(project(&Self::diff(level, current, reference)?))
    }

    /// As [`Self::sites`], on precomputed state-key traces (n+1 and m+1 keys).
    pub fn sites_of_keys<K: Eq + Hash>(current_keys: &[K], reference_keys: &[K]) -> Vec<(usize, usize)> {
        project(&Self::diff_keys(current_keys, reference_keys))
    }

    /// The sites with both solutions' spans. `Err` (C# `ArgumentException`) unless both solve the level.
    pub fn diff(level: &Arc<Level>, current: &str, reference: &str) -> Result<Vec<DiffSite>, SolutionError> {
        let mut trace = SolutionTrace::new(level)?;
        if !trace.solves(current) {
            return Err(SolutionError::Argument {
                message: "the current solution does not solve the level",
                param: "current",
            });
        }

        if !trace.solves(reference) {
            return Err(SolutionError::Argument {
                message: "the reference does not solve the level",
                param: "reference",
            });
        }

        // Both solve, so every move is possible.
        let a = trace.trace(current).expect("a solving move string replays");
        let b = trace.trace(reference).expect("a solving move string replays");
        Ok(Self::diff_keys(&a, &b))
    }

    /// The sites between two state-key traces (keys[i] = the state before move i,
    /// keys[last] = the final state). Diffs that meet in one shared state are merged
    /// into one: a lone coinciding state inside a replaced stretch is a sync point,
    /// not a stretch both play alike (as the web view). Unmatched final states give
    /// an open last site. Panics on an empty trace (C# `ArgumentOutOfRangeException`).
    pub fn diff_keys<K: Eq + Hash>(current_keys: &[K], reference_keys: &[K]) -> Vec<DiffSite> {
        assert!(!current_keys.is_empty(), "currentKeys ('0') must be a non-zero value.");
        assert!(!reference_keys.is_empty(), "referenceKeys ('0') must be a non-zero value.");
        let (n, m) = (current_keys.len() - 1, reference_keys.len() - 1);
        let matches = Self::common_states(current_keys, reference_keys);

        let mut sites: Vec<DiffSite> = Vec::new();
        let push = |sites: &mut Vec<DiffSite>, a0: usize, a1: usize, b0: usize, b1: usize, closed: bool| {
            if let Some(last) = sites.last_mut()
                && last.end == a0
                && last.ref_end == b0
            {
                last.end = a1;
                last.ref_end = b1;
                last.closed = closed;
            } else {
                sites.push(DiffSite::new(a0, a1, b0, b1, closed));
            }
        };

        // Both start in the level's initial state, so (0, 0) should match; if not,
        // everything up to the first shared state differs.
        let (mut pi, mut pj) = matches.first().copied().unwrap_or((0, 0));
        if pi != 0 || pj != 0 {
            sites.push(DiffSite::new(0, pi, 0, pj, true));
        }

        for &(i, j) in matches.iter().skip(1) {
            if i != pi + 1 || j != pj + 1 {
                push(&mut sites, pi, i, pj, j, true);
            }

            (pi, pj) = (i, j);
        }

        if pi < n || pj < m {
            push(&mut sites, pi, n, pj, m, false);
        }

        sites
    }

    /// Index pairs (i, j) with a[i] == b[j] forming a longest common subsequence,
    /// ascending in both. The common prefix and suffix are trimmed first (for an
    /// optimised solution that is most of it); the middle is a plain O(n·m) DP over
    /// interned keys with a one-byte direction table - map's 2001×2127 is 4 MB.
    #[doc(hidden)]
    pub fn common_states<'k, K: Eq + Hash>(a: &'k [K], b: &'k [K]) -> Vec<(usize, usize)> {
        let mut ids: HashMap<&'k K, u32> = HashMap::new();
        let x = intern(&mut ids, a);
        let y = intern(&mut ids, b);

        let mut lo = 0usize;
        let (mut a_hi, mut b_hi) = (x.len(), y.len());
        let mut head: Vec<(usize, usize)> = Vec::new();
        while lo < a_hi && lo < b_hi && x[lo] == y[lo] {
            head.push((lo, lo));
            lo += 1;
        }

        let mut tail: Vec<(usize, usize)> = Vec::new();
        while a_hi > lo && b_hi > lo && x[a_hi - 1] == y[b_hi - 1] {
            a_hi -= 1;
            b_hi -= 1;
            tail.push((a_hi, b_hi));
        }

        // Middle: L(i, j) = LCS of x[i..a_hi) and y[j..b_hi), filled from the back so
        // the walk can run forward. Taking a match whenever the keys agree is always
        // optimal; otherwise the direction table says which side to skip.
        let (rows, cols) = (a_hi - lo, b_hi - lo);
        let mut dir = vec![0u8; rows * cols]; // 0 = match, 1 = skip a's, 2 = skip b's
        let mut next = vec![0i32; cols + 1];
        let mut cur = vec![0i32; cols + 1];
        for i in (0..rows).rev() {
            for j in (0..cols).rev() {
                let cell = i * cols + j;
                if x[lo + i] == y[lo + j] {
                    cur[j] = next[j + 1] + 1;
                    dir[cell] = 0;
                } else if next[j] >= cur[j + 1] {
                    cur[j] = next[j];
                    dir[cell] = 1;
                } else {
                    cur[j] = cur[j + 1];
                    dir[cell] = 2;
                }
            }

            std::mem::swap(&mut next, &mut cur);
        }

        let mut result = head;
        let (mut i, mut j) = (0usize, 0usize);
        while i < rows && j < cols {
            match dir[i * cols + j] {
                0 => {
                    result.push((lo + i, lo + j));
                    i += 1;
                    j += 1;
                }
                1 => i += 1,
                _ => j += 1,
            }
        }

        tail.reverse();
        result.extend(tail);
        result
    }
}

/// Maps each key to a small id, first come first numbered (C#'s local `Intern`).
fn intern<'k, K: Eq + Hash>(ids: &mut HashMap<&'k K, u32>, keys: &'k [K]) -> Vec<u32> {
    keys.iter()
        .map(|k| {
            let next = ids.len() as u32;
            *ids.entry(k).or_insert(next)
        })
        .collect()
}

fn project(sites: &[DiffSite]) -> Vec<(usize, usize)> {
    sites.iter().map(|s| (s.start, s.end)).collect()
}
