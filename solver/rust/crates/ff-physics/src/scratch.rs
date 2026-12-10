//! Port of `Scratch.cs`: the allocation-free scratch structures the rules use
//! for their "who resists me" lists.
//!
//! C# hands out `ResistArena.Frame` as a `ref struct` disposed by `using`, so a
//! frame is popped on every exit from its scope. Rust cannot hold a guard that
//! borrows the arena while the rules recurse through `&mut Room`, so a frame is
//! a plain `Copy` token here: [`ResistArena::open`] pushes it and the caller
//! pops it with [`ResistArena::close`] on every exit path (including early
//! returns and `break`s), which keeps the C# LIFO discipline exactly. A panic
//! inside the rules leaves the arena unbalanced, but a panic is a bug that
//! abandons the room anyway, as an exception does in C#.

/// A stack arena for the deduplicated "who resists me" lists the rules ask for
/// constantly. The browser port returns a fresh array from every
/// MarkMask.getResist() call (allocating, plus a Set for dedup) - here every
/// list is a frame pushed onto one preallocated buffer and popped when the
/// caller's scope ends, so the whole simulation runs without allocating.
///
/// Frames nest: the rules recurse (canMoveOthers -> canDir -> canMoveOthers,
/// isOnCond down a stack, whoIsFalling up one) while iterating an outer list, so
/// LIFO discipline is required - always [`close`](ResistArena::close) a frame
/// before the scope that opened it ends, and only after every frame opened
/// inside it is closed.
///
/// Deduplication uses a rolling stamp per model instead of a hash set: O(1) per
/// candidate, no clearing between frames.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct ResistArena {
    buffer: Box<[usize]>,
    stamp: Box<[i32]>,
    top: usize,
    generation: i32,
}

/// One deduplicated resist list: the token [`ResistArena::open`] returns. Its
/// items are `buffer[start..top]` for as long as it is the innermost open frame
/// (or every frame opened after it has been closed again).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub start: usize,
    generation: i32,
}

impl ResistArena {
    /// `slots`: number of model slots, including the border. `max_depth`:
    /// recursion bound. Support chains are strictly vertical and push chains
    /// strictly horizontal, so no chain can be longer than the room's larger
    /// dimension; the buffer is sized for the worst case of every frame holding
    /// every model at every depth, and overflow therefore means a genuine bug
    /// (a cycle) rather than a big level.
    pub fn new(slots: usize, max_depth: usize) -> ResistArena {
        // C# `checked(slots * (maxDepth + 8) + 256)`.
        let size = slots
            .checked_mul(max_depth + 8)
            .and_then(|n| n.checked_add(256))
            .filter(|&n| n <= i32::MAX as usize)
            .expect("arithmetic overflow sizing the resist arena");
        ResistArena {
            buffer: vec![0; size].into_boxed_slice(),
            stamp: vec![0; slots].into_boxed_slice(),
            top: 0,
            generation: 0,
        }
    }

    /// Opens a frame; every [`push`](ResistArena::push) with it until it is
    /// closed belongs to it.
    #[inline(always)]
    pub fn open(&mut self) -> Frame {
        self.generation += 1;
        if self.generation == i32::MAX {
            self.stamp.fill(0);
            self.generation = 1;
        }

        Frame { start: self.top, generation: self.generation }
    }

    /// Adds `model` to `frame` unless it is already in it.
    #[inline(always)]
    pub fn push(&mut self, frame: Frame, model: usize) {
        let stamp = &mut self.stamp[model];
        if *stamp == frame.generation {
            return; // already in this frame
        }

        *stamp = frame.generation;
        if self.top == self.buffer.len() {
            panic!("resist arena overflow - a support or push chain recursed deeper than the room can be");
        }

        self.buffer[self.top] = model;
        self.top += 1;
    }

    /// The end of the innermost frame's items (exclusive): capture it before
    /// iterating `start..end` while recursing, as C# captures `Items`.
    #[inline(always)]
    pub fn top(&self) -> usize {
        self.top
    }

    /// The item at buffer position `index` (`frame.start <= index < end`).
    #[inline(always)]
    pub fn at(&self, index: usize) -> usize {
        self.buffer[index]
    }

    /// C# `Frame.Items`: the frame's items, valid while it is innermost.
    #[inline(always)]
    pub fn items(&self, frame: Frame) -> &[usize] {
        &self.buffer[frame.start..self.top]
    }

    /// C# `Frame.Dispose()`: pops the frame; the enclosing frame's contents are
    /// untouched.
    #[inline(always)]
    pub fn close(&mut self, frame: Frame) {
        self.top = frame.start;
    }
}

/// A flat, deduplicated result list for the three rules that accumulate across
/// their own recursion while an outer resist frame is still open (getPads,
/// whoIsFalling, whoIsHeavier). Those can't share [`ResistArena`], whose LIFO
/// discipline they'd violate; only one is ever live at a time, but each gets
/// its own instance so that stays true by construction.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct ModelCollector {
    items: Box<[usize]>,
    stamp: Box<[i32]>,
    count: usize,
    generation: i32,
}

impl ModelCollector {
    pub fn new(slots: usize) -> ModelCollector {
        ModelCollector {
            items: vec![0; slots].into_boxed_slice(),
            stamp: vec![0; slots].into_boxed_slice(),
            count: 0,
            generation: 0,
        }
    }

    #[inline(always)]
    pub fn count(&self) -> usize {
        self.count
    }

    #[inline(always)]
    pub fn items(&self) -> &[usize] {
        &self.items[..self.count]
    }

    /// The `index`-th collected model (`index < count()`).
    #[inline(always)]
    pub fn at(&self, index: usize) -> usize {
        self.items[index]
    }

    pub fn reset(&mut self) {
        self.count = 0;
        self.generation += 1;
        if self.generation == i32::MAX {
            self.stamp.fill(0);
            self.generation = 1;
        }
    }

    #[inline(always)]
    pub fn add(&mut self, model: usize) {
        let stamp = &mut self.stamp[model];
        if *stamp == self.generation {
            return;
        }

        *stamp = self.generation;
        self.items[self.count] = model;
        self.count += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_nest_and_dedup() {
        let mut arena = ResistArena::new(4, 2);
        let outer = arena.open();
        arena.push(outer, 1);
        arena.push(outer, 2);
        arena.push(outer, 1);
        assert_eq!(arena.items(outer), &[1, 2]);
        let inner = arena.open();
        arena.push(inner, 1);
        assert_eq!(arena.items(inner), &[1]);
        arena.close(inner);
        assert_eq!(arena.items(outer), &[1, 2]);
        arena.close(outer);
        assert_eq!(arena.top(), 0);

        let mut c = ModelCollector::new(4);
        c.reset();
        c.add(3);
        c.add(3);
        c.add(0);
        assert_eq!(c.items(), &[3, 0]);
        c.reset();
        assert_eq!(c.count(), 0);
    }
}
