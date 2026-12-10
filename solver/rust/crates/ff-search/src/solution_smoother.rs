//! Port of `SolutionSmoother.cs` (solver/docs/031): reorders a solution's moves,
//! never longer, so that it reads like one a person played. The output must be
//! byte-identical to C#'s: smoothed solutions get committed to legacy/solution.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use ff_physics::{Level, RoomSnapshot};

use crate::solution_trace::{SolutionError, SolutionTrace, TraceKey};

/// What [`SolutionSmoother::smooth`] did to one solution.
#[derive(Clone, Debug, PartialEq)]
pub struct SmoothResult {
    /// The smoothed solution: never longer than the input, and it solves the level.
    pub moves: String,
    pub input_length: usize,
    pub switches_before: usize,
    pub switches_after: usize,
    /// Moves of the input that a reference segment already accounts for.
    pub reference_moves_before: usize,
    /// The same for the output: moves taken over from the reference.
    pub reference_moves_after: usize,
    /// States of the input's trace that the reference's trace also passes through.
    pub shared_states_before: usize,
    pub shared_states_after: usize,
    /// Reorderings accepted in step 2.
    pub accepted: usize,
    pub seconds: f64,
    /// The output differs from the input.
    pub changed: bool,
}

/// Shorter first, then more reference moves, then fewer moves changed.
#[derive(Clone, Copy, Debug)]
struct Cost {
    length: usize,
    reference: usize,
    changed: usize,
}

impl Cost {
    fn better_than(&self, o: &Cost) -> bool {
        if self.length != o.length {
            self.length < o.length
        } else if self.reference != o.reference {
            self.reference > o.reference
        } else {
            self.changed < o.changed
        }
    }
}

/// Step 1's DP table: the best way to reach each position, and how.
struct AlignDp {
    best: Vec<Option<Cost>>,
    /// Previous position on the best path.
    from: Vec<usize>,
    /// Reference start, or -1 for the solution's own move.
    ref_from: Vec<isize>,
    ref_to: Vec<usize>,
}

impl AlignDp {
    fn relax(&mut self, to: usize, cost: Cost, prev: usize, j1: isize, j2: usize) {
        if let Some(old) = &self.best[to]
            && !cost.better_than(old)
        {
            return;
        }

        self.best[to] = Some(cost);
        self.from[to] = prev;
        self.ref_from[to] = j1;
        self.ref_to[to] = j2;
    }
}

/// Reorders the moves of a solution without making it longer, so that it reads like
/// one a person played (solver/docs/031):
///
/// 1. Where the solution and a reference (the game's original) pass through the
///    same two states, and the reference gets from one to the other in no more
///    moves, the reference's moves are used. Those stretches are then locked.
/// 2. In the stretches left, moves are reordered greedily: a run of one fish swaps
///    with the next run of the other, or one move shifts by up to [`Self::MAX_SHIFT`]
///    places. A change is kept only when it makes the trace pass through more of
///    the reference's states, or, with that equal, switches fish less often.
///
/// Both steps repeat until neither changes anything.
///
/// Sound for the same reason as the window optimiser's splice: two settled states
/// with equal state keys are interchangeable, so a segment from X to Y can stand in
/// for any other from X to Y. The keys here also merge identical items that traded
/// places (ItemSymmetry), as the A* search does: the physics cannot tell such states
/// apart either. Each change is checked by replaying only the changed segment from
/// its saved start state and comparing the key at its end. No search: the work is
/// polynomial in the length.
pub struct SolutionSmoother {
    // The room and the twin-canonical state keys (identical items merged, as A*
    // does: ItemSymmetry, docs/022).
    trace: SolutionTrace,

    // The current solution and its trace: keys[i] / snaps[i] = the state before
    // move i (so after move i-1); keys[n] = the final state.
    moves: Vec<char>,
    keys: Vec<TraceKey>,
    snaps: Vec<RoomSnapshot>,
    locked: Vec<bool>,

    // The reference trace: key -> every position it occurs at.
    ref_positions: HashMap<TraceKey, Vec<usize>>,
    reference: Vec<char>,

    seg_keys: Vec<TraceKey>,
}

impl SolutionSmoother {
    /// The longest segment a step-2 change rewrites.
    pub const MAX_SEGMENT: usize = 48;

    /// How far one move may shift in a single step-2 change.
    pub const MAX_SHIFT: usize = 8;

    /// Step 1 looks this many matched positions ahead for a reference segment.
    const MAX_REACH: usize = 8;

    /// A safety cap on step 1 + step 2 rounds (each round strictly improves; a few are typical).
    const MAX_ROUNDS: usize = 1000;

    pub fn new(level: &Arc<Level>) -> ff_physics::Result<SolutionSmoother> {
        Ok(SolutionSmoother {
            trace: SolutionTrace::new(level)?,
            moves: Vec::new(),
            keys: Vec::new(),
            snaps: Vec::new(),
            locked: Vec::new(),
            ref_positions: HashMap::new(),
            reference: Vec::new(),
            seg_keys: vec![TraceKey::default(); Self::MAX_SEGMENT + 1],
        })
    }

    /// Fish switches: places where two consecutive moves belong to different fish.
    pub fn switches(moves: &str) -> usize {
        let chars: Vec<char> = moves.chars().collect();
        switches_of(&chars)
    }

    /// Smooths `moves`, which must solve the level. With a `reference` (a solution
    /// of the same level, usually the game's original), step 1 takes over its moves
    /// where it can; without one only step 2 runs, against fish switches alone.
    /// `Err` (C# `ArgumentException`) when `moves` or `reference` does not solve it.
    pub fn smooth(&mut self, moves: &str, reference: Option<&str>) -> Result<SmoothResult, SolutionError> {
        let sw = Instant::now();
        if !self.trace.solves(moves) {
            return Err(SolutionError::Argument {
                message: "the solution to smooth does not solve the level",
                param: "moves",
            });
        }

        self.reference = reference.unwrap_or("").chars().collect();
        self.ref_positions = HashMap::new();
        if let Some(reference) = reference {
            if !self.trace.solves(reference) {
                return Err(SolutionError::Argument {
                    message: "the reference does not solve the level",
                    param: "reference",
                });
            }

            let ref_keys = self.trace.trace(reference).expect("a solving move string replays");
            for (j, key) in ref_keys.into_iter().enumerate() {
                self.ref_positions.entry(key).or_default().push(j);
            }
        }

        let input: Vec<char> = moves.chars().collect();
        self.load(input);
        let switches_before = switches_of(&self.moves);
        let shared_before = self.shared_states();
        let ref_before = if reference.is_none() { 0 } else { self.align_with_reference(false) };

        let mut accepted = 0;
        for _ in 0..Self::MAX_ROUNDS {
            let mut changed = false;
            if reference.is_some() {
                let before = self.moves.clone();
                self.align_with_reference(true);
                changed |= before != self.moves;
            }

            let n = self.reorder();
            accepted += n;
            if !changed && n == 0 {
                break;
            }
        }

        let result: String = self.moves.iter().collect();
        if !self.trace.solves(&result) {
            // Every change was checked locally, so this would be a bug, not bad input.
            panic!("the smoothed solution no longer solves the level");
        }

        let changed = result != moves;
        Ok(SmoothResult {
            input_length: input_len(moves),
            switches_before,
            switches_after: switches_of(&self.moves),
            reference_moves_before: ref_before,
            reference_moves_after: self.locked.iter().filter(|&&l| l).count(),
            shared_states_before: shared_before,
            shared_states_after: self.shared_states(),
            accepted,
            seconds: sw.elapsed().as_secs_f64(),
            moves: result,
            changed,
        })
    }

    // ------------------------------------------------------------ the trace --

    fn key(&mut self) -> TraceKey {
        self.trace.key()
    }

    fn load(&mut self, moves: Vec<char>) {
        let n = moves.len();
        self.moves = moves;
        self.keys = Vec::with_capacity(n + 1);
        self.snaps = Vec::with_capacity(n + 1);
        self.locked = vec![false; n];
        self.trace.room_mut().reset();
        let key = self.key();
        self.keys.push(key);
        self.snaps.push(self.trace.room().capture());
        for i in 0..n {
            let symbol = self.moves[i];
            if !self.trace.room_mut().apply_move(symbol) {
                panic!("move {i} ('{symbol}') is not possible");
            }

            let key = self.key();
            self.keys.push(key);
            self.snaps.push(self.trace.room().capture());
        }
    }

    fn is_shared(&self, key: &[u8]) -> bool {
        self.ref_positions.contains_key(key)
    }

    fn shared_states(&self) -> usize {
        self.keys.iter().filter(|k| self.is_shared(k)).count()
    }

    // --------------------------------------------- step 1: the reference --

    /// DP over the positions of the current solution: the best way to reach each
    /// one is either the solution's own move from the position before, or a
    /// reference segment from an earlier position whose state the reference also
    /// passes through, no longer than the stretch it replaces. With `apply`,
    /// rewrites the solution along the best path and locks the reference segments;
    /// returns the number of reference moves on it.
    fn align_with_reference(&mut self, apply: bool) -> usize {
        let n = self.moves.len();
        let mut dp =
            AlignDp { best: vec![None; n + 1], from: vec![0; n + 1], ref_from: vec![0; n + 1], ref_to: vec![0; n + 1] };
        dp.best[0] = Some(Cost { length: 0, reference: 0, changed: 0 });

        // Positions that the reference passes through, in order: only these can
        // start or end a reference segment.
        let matched: Vec<usize> = (0..=n).filter(|&i| self.ref_positions.contains_key(&self.keys[i])).collect();

        for i in 0..=n {
            let Some(c) = dp.best[i] else {
                continue;
            };

            if i < n {
                dp.relax(i + 1, Cost { length: c.length + 1, ..c }, i, -1, 0);
            }

            let Some(starts) = self.ref_positions.get(&self.keys[i]) else {
                continue;
            };

            // Only the next few matched positions: a longer reference segment is the
            // same as a chain of shorter ones through the matches in between, unless
            // a state repeats - a handful covers that and keeps this O(n).
            let k0 = matched.binary_search(&i).expect("a shared position is matched");
            let mut k = k0 + 1;
            while k < matched.len() && k <= k0 + Self::MAX_REACH {
                let i2 = matched[k];
                for &j1 in starts {
                    for &j2 in &self.ref_positions[&self.keys[i2]] {
                        if j2 <= j1 || j2 - j1 > i2 - i {
                            continue;
                        }

                        let len = j2 - j1;
                        let changed = if len < i2 - i { len } else { self.hamming(i, j1, len) };
                        dp.relax(
                            i2,
                            Cost { length: c.length + len, reference: c.reference + len, changed: c.changed + changed },
                            i,
                            j1 as isize,
                            j2,
                        );
                    }
                }

                k += 1;
            }
        }

        let Some(fin) = dp.best[n] else {
            panic!("no path through the solution's own positions");
        };

        if !apply {
            return fin.reference;
        }

        // Walk the best path back and rebuild the solution front to back.
        let mut pieces: Vec<(&[char], bool)> = Vec::new();
        let mut i = n;
        while i > 0 {
            let prev = dp.from[i];
            pieces.push(if dp.ref_from[i] < 0 {
                (&self.moves[prev..prev + 1], false)
            } else {
                (&self.reference[dp.ref_from[i] as usize..dp.ref_to[i]], true)
            });
            i = prev;
        }

        pieces.reverse();
        let mut rebuilt: Vec<char> = Vec::with_capacity(n);
        let mut locked: Vec<bool> = Vec::with_capacity(n);
        for (m, l) in pieces {
            rebuilt.extend_from_slice(m);
            locked.extend(std::iter::repeat_n(l, m.len()));
        }

        if rebuilt != self.moves {
            self.load(rebuilt);
        }

        self.locked = locked;
        fin.reference
    }

    fn hamming(&self, i: usize, j: usize, len: usize) -> usize {
        (0..len).filter(|&t| self.moves[i + t] != self.reference[j + t]).count()
    }

    // ------------------------------------------------- step 2: reordering --

    /// Greedy passes over the unlocked stretches until one changes nothing; returns
    /// the number of changes kept.
    fn reorder(&mut self) -> usize {
        let mut accepted = 0;
        let mut seg = [char::default(); Self::MAX_SEGMENT];
        loop {
            let mut any = false;
            let mut p = 0;
            while p < self.moves.len() {
                if self.locked[p] {
                    p += 1;
                    continue;
                }

                let mut span_end = p;
                while span_end < self.moves.len() && !self.locked[span_end] {
                    span_end += 1;
                }

                if self.try_at(p, span_end, &mut seg) {
                    accepted += 1;
                    any = true;
                    // A segment starting a little earlier may improve now: look again
                    // from as far back as a segment ending here could start.
                    p = p.saturating_sub(Self::MAX_SEGMENT);
                    continue;
                }

                p += 1;
            }

            if !any {
                break;
            }
        }

        accepted
    }

    /// Tries the step-2 changes whose segment starts at `a`, in a fixed order; keeps the first that improves.
    fn try_at(&mut self, a: usize, span_end: usize, seg: &mut [char; Self::MAX_SEGMENT]) -> bool {
        // 1. Swap the run starting at a (or its tail, at a span's start) with the
        //    next run, of the other fish.
        {
            let r1 = self.run_end(a, span_end);
            if r1 < span_end {
                let r2 = self.run_end(r1, span_end);
                let b = r2;
                if b - a <= Self::MAX_SEGMENT {
                    let mut len = 0;
                    for t in r1..r2 {
                        seg[len] = self.moves[t];
                        len += 1;
                    }

                    for t in a..r1 {
                        seg[len] = self.moves[t];
                        len += 1;
                    }

                    if self.try_replace(a, b, &seg[..len]) {
                        return true;
                    }
                }
            }
        }

        // 2. Shift one move by 1..MAX_SHIFT places: the move at a+k forward to a,
        //    or the move at a back to a+k. k = 1 is a plain swap of two moves.
        let mut k = 1;
        while k <= Self::MAX_SHIFT && a + k < span_end {
            let b = a + k + 1;
            seg[0] = self.moves[a + k];
            seg[1..k + 1].copy_from_slice(&self.moves[a..a + k]);

            if self.try_replace(a, b, &seg[..k + 1]) {
                return true;
            }

            if k > 1 {
                seg[..k].copy_from_slice(&self.moves[a + 1..a + 1 + k]);
                seg[k] = self.moves[a];
                if self.try_replace(a, b, &seg[..k + 1]) {
                    return true;
                }
            }

            k += 1;
        }

        false
    }

    fn run_end(&self, start: usize, span_end: usize) -> usize {
        let upper = is_upper(self.moves[start]);
        let mut e = start + 1;
        while e < span_end && is_upper(self.moves[e]) == upper {
            e += 1;
        }

        e
    }

    /// Replaces moves [a, b) with `seg` (same length) if every move is possible
    /// from the saved state at a, the state at b comes out the same, and the
    /// objective improves. Updates the trace on success.
    fn try_replace(&mut self, a: usize, b: usize, seg: &[char]) -> bool {
        if seg == &self.moves[a..b] {
            return false;
        }

        // Objective delta first (cheap on fish switches; shared states need the replay).
        let lo = a.saturating_sub(1);
        let hi = self.moves.len().min(b + 1);
        let old_switches = switches_of(&self.moves[lo..hi]);
        let mut probe = [char::default(); Self::MAX_SEGMENT + 2];
        let probe = &mut probe[..hi - lo];
        probe.copy_from_slice(&self.moves[lo..hi]);
        probe[a - lo..a - lo + seg.len()].copy_from_slice(seg);
        let new_switches = switches_of(probe);

        let use_shared = !self.ref_positions.is_empty();
        if !use_shared && new_switches >= old_switches {
            return false;
        }

        self.trace.room_mut().restore_from(&self.snaps[a]);
        let len = seg.len();
        for t in 0..len {
            if !self.trace.room_mut().apply_move(seg[t]) {
                return false;
            }

            self.seg_keys[t + 1] = self.key();
        }

        if self.seg_keys[len] != self.keys[b] {
            return false;
        }

        if use_shared {
            let (mut old_shared, mut new_shared) = (0, 0);
            for t in 1..len {
                if self.is_shared(&self.keys[a + t]) {
                    old_shared += 1;
                }

                if self.is_shared(&self.seg_keys[t]) {
                    new_shared += 1;
                }
            }

            if new_shared < old_shared || (new_shared == old_shared && new_switches >= old_switches) {
                return false;
            }
        }

        // Accept: rewrite the moves and the trace inside [a, b]; past b nothing changed.
        self.moves[a..a + len].copy_from_slice(seg);
        self.trace.room_mut().restore_from(&self.snaps[a]);
        for t in 0..len - 1 {
            self.trace.room_mut().apply_move(seg[t]);
            self.keys[a + t + 1] = std::mem::take(&mut self.seg_keys[t + 1]);
            self.trace.room().capture_to(&mut self.snaps[a + t + 1]);
        }

        true
    }
}

/// C# `char.IsUpper` on a move symbol (all ASCII letters).
fn is_upper(c: char) -> bool {
    c.is_uppercase()
}

/// [`SolutionSmoother::switches`] on a char slice.
fn switches_of(moves: &[char]) -> usize {
    moves.windows(2).filter(|w| is_upper(w[0]) != is_upper(w[1])).count()
}

/// C# `string.Length` (UTF-16 units; move strings are ASCII, so = chars).
fn input_len(moves: &str) -> usize {
    moves.chars().count()
}
