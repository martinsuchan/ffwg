//! Port of `StateKeyCodec.cs`: the compact, bit-packed state key.

use ff_physics::{Dir, Level};

use crate::item_symmetry::ItemSymmetry;

const FLAG_BITS: u32 = 7;

/// Packs `Room::write_state_key`'s wide key (5 bytes per mobile model) into the
/// compact, bit-packed form the solver's state table stores, and back.
///
/// Each slot is:
/// - **position**: one number, 0 for "left the room", otherwise 1 + the anchor's
///   index in a box one shape larger than the room on every side (anchors can
///   sit a little left of or above the room, since shapes may start with blank
///   cells). Just wide enough for that box: 9 bits on society (24x14);
/// - **fish, or windoze's output plug**: the position plus the wide flags
///   byte's 7 used bits.
///
/// The slots are written back to back as a bit string, LSB first.
///
/// The invariants are checked on every encode and violations panic (C# throws):
/// a silently wrong key would merge distinct states. `encode` and `decode` keep
/// no state, so the parallel workers share one codec (`&StateKeyCodec`).
pub struct StateKeyCodec {
    level_name: String,
    models: Vec<usize>,
    /// The model kinds by slot, for the invariant messages only.
    kinds: Vec<String>,
    classes: Vec<Vec<usize>>,
    slots: Vec<Slot>,
    compact_size: usize,
    canonical: bool,
}

/// What `field` needs about a slot, in one place.
#[derive(Clone, Copy)]
struct Slot {
    x_min: i32,
    y_min: i32,
    columns: i32,
    rows: i32,
    position_bits: u32,
    item_flags: u8,
    full: bool,
    /// `u64::MAX / columns + 1`
    reciprocal: u64,
    field_bits: u32,
}

impl StateKeyCodec {
    /// Panics (C# `InvalidOperationException`) when a room is too large for a
    /// 32-bit position.
    pub fn new(level: &Level, mobile_models: &[usize]) -> StateKeyCodec {
        let mut slots = Vec::with_capacity(mobile_models.len());
        let mut bits: usize = 0;
        for &model in mobile_models {
            let def = &level.models[model];
            let full = def.is_alive || def.out_dir != Dir::No;
            let item_flags = u8::from(def.is_left);
            let x_min = -def.shape.w - 1;
            let y_min = -def.shape.h - 1;
            let columns = level.width + 1 - x_min + 1;
            let rows = level.height + 1 - y_min + 1;
            let values = (columns as i64 * rows as i64) + 1;
            let position_bits = 64 - ((values - 1) as u64).leading_zeros();
            if position_bits > 32 {
                panic!("{}: room too large for the compact key", level.name);
            }

            let field_bits = position_bits + if full { FLAG_BITS } else { 0 };
            bits += field_bits as usize;
            slots.push(Slot {
                x_min,
                y_min,
                columns,
                rows,
                position_bits,
                item_flags,
                full,
                reciprocal: (u64::MAX / columns as u64).wrapping_add(1),
                field_bits,
            });
        }

        StateKeyCodec {
            level_name: level.name.clone(),
            models: mobile_models.to_vec(),
            kinds: mobile_models.iter().map(|&m| level.models[m].kind.clone()).collect(),
            classes: ItemSymmetry::classes(level, mobile_models),
            slots,
            compact_size: bits.div_ceil(8),
            canonical: false,
        }
    }

    pub fn compact_size(&self) -> usize {
        self.compact_size
    }

    /// Whether `encode` sorts the positions within each class of interchangeable
    /// items, so that states differing only in which identical item stands where
    /// get the same key (docs/022). Decoding such a key hands the positions out
    /// in sorted order: a room with identities swapped, the same room to the physics.
    pub fn canonical(&self) -> bool {
        self.canonical
    }

    pub fn set_canonical(&mut self, canonical: bool) {
        self.canonical = canonical;
    }

    /// Whether this level has any interchangeable items at all.
    pub fn has_symmetry(&self) -> bool {
        !self.classes.is_empty()
    }

    pub fn wide_size(&self) -> usize {
        self.models.len() * 5
    }

    pub fn encode(&self, wide: &[u8], compact: &mut [u8]) {
        let slots = self.models.len();
        if wide.len() < slots * 5 || compact.len() < self.compact_size {
            panic!("key buffer too small");
        }

        // Packed into a scratch copy with 8 bytes of slack, so every field can be
        // stored as one unaligned 64-bit write with no loop. C# stackallocs it
        // (zeroed); here a zeroed stack array of the smallest fitting tier.
        let need = self.compact_size + 8;
        if need <= 32 {
            self.encode_via(wide, compact, &mut [0u8; 32]);
        } else if need <= 128 {
            self.encode_via(wide, compact, &mut [0u8; 128]);
        } else if need <= 512 {
            self.encode_via(wide, compact, &mut [0u8; 512]);
        } else {
            self.encode_via(wide, compact, &mut vec![0u8; need]);
        }
    }

    #[inline(always)]
    fn encode_via(&self, wide: &[u8], compact: &mut [u8], packed: &mut [u8]) {
        debug_assert!(packed.len() >= self.compact_size + 8);
        let slots = self.models.len();
        let output = packed.as_mut_ptr();
        let mut buffer: u64 = 0;
        let mut pending: u32 = 0;
        let mut c: usize = 0;
        if self.canonical && !self.classes.is_empty() {
            // The classes are sorted on the numbers, so collect them first.
            let mut small = [0u64; 256];
            let mut large = Vec::new();
            let fields: &mut [u64] = if slots <= 256 {
                &mut small[..slots]
            } else {
                large.resize(slots, 0);
                &mut large
            };
            for n in 0..slots {
                fields[n] = self.field(wide, n);
            }

            self.canonicalize(fields);
            for n in 0..slots {
                // SAFETY: c + 8 <= compact_size + 8 <= packed.len() (see `put`).
                unsafe { put(output, &mut buffer, &mut pending, &mut c, fields[n], self.slots[n].field_bits) };
            }
        } else {
            for n in 0..slots {
                let field = self.field(wide, n);
                // SAFETY: as above.
                unsafe { put(output, &mut buffer, &mut pending, &mut c, field, self.slots[n].field_bits) };
            }
        }

        compact[..self.compact_size].copy_from_slice(&packed[..self.compact_size]);
    }

    /// One slot's number: the position, with a fish's or plug's flags above it.
    #[inline(always)]
    fn field(&self, wide: &[u8], n: usize) -> u64 {
        let slot = &self.slots[n];
        // C# reads through Unsafe.Add: the caller checked wide.len() >= slots * 5.
        debug_assert!(n * 5 + 5 <= wide.len());
        // SAFETY: n < slots and wide.len() >= slots * 5 (checked in `encode`).
        let (x, y, flags) = unsafe {
            let record = wide.as_ptr().add(n * 5);
            let x = i16::from_le_bytes([*record, *record.add(1)]) as i32;
            let y = i16::from_le_bytes([*record.add(2), *record.add(3)]) as i32;
            (x, y, *record.add(4))
        };
        let gone = x == -1000 && y == -1000;

        let mut position: u32 = 0;
        if !gone {
            let dx = x - slot.x_min;
            let dy = y - slot.y_min;
            if dx as u32 >= slot.columns as u32 || dy as u32 >= slot.rows as u32 {
                self.throw_out_of_range(n, x, y);
            }

            position = ((dy * slot.columns) + dx + 1) as u32;
        }

        if slot.full {
            if flags >= 1 << FLAG_BITS {
                self.throw_bad_flags(n, flags, -1);
            }

            return position as u64 | ((flags as u64) << slot.position_bits);
        }

        // In the room: exactly the declared facing and nothing else.
        // Gone: out and lost on top of it (goal_out is the only way).
        let expected = slot.item_flags | if gone { 4 | 8 } else { 0 };
        if flags != expected {
            self.throw_bad_flags(n, flags, expected as i32);
        }

        position as u64
    }

    /// Sorts each class's positions (gone, 0, first) in place: one pass checks,
    /// and only an unsorted class is insertion-sorted.
    fn canonicalize(&self, positions: &mut [u64]) {
        for members in &self.classes {
            let mut previous = positions[members[0]];
            let mut i = 1;
            while i < members.len() {
                let v = positions[members[i]];
                if v < previous {
                    break;
                }

                previous = v;
                i += 1;
            }

            // members[i] is the first out of order; insert it and the rest.
            while i < members.len() {
                let v = positions[members[i]];
                let mut j = i as isize - 1;
                while j >= 0 && positions[members[j as usize]] > v {
                    positions[members[j as usize + 1]] = positions[members[j as usize]];
                    j -= 1;
                }

                positions[members[(j + 1) as usize]] = v;
                i += 1;
            }
        }
    }

    pub fn decode(&self, compact: &[u8], wide: &mut [u8]) {
        let slots = self.models.len();
        if wide.len() < slots * 5 || compact.len() < self.compact_size {
            panic!("key buffer too small");
        }

        // A copy with 8 bytes of slack, so each field is one unaligned 64-bit
        // load and a shift, with no data-dependent loop.
        let need = self.compact_size + 8;
        if need <= 32 {
            self.decode_via(compact, wide, &mut [0u8; 32]);
        } else if need <= 128 {
            self.decode_via(compact, wide, &mut [0u8; 128]);
        } else if need <= 512 {
            self.decode_via(compact, wide, &mut [0u8; 512]);
        } else {
            self.decode_via(compact, wide, &mut vec![0u8; need]);
        }
    }

    #[inline(always)]
    fn decode_via(&self, compact: &[u8], wide: &mut [u8], packed: &mut [u8]) {
        let size = self.compact_size;
        packed[..size].copy_from_slice(&compact[..size]);
        let source = packed.as_ptr();
        let target = wide.as_mut_ptr();
        let mut bit: usize = 0;
        for (n, slot) in self.slots.iter().enumerate() {
            // SAFETY: bit >> 3 < size, and packed has 8 bytes of slack past it.
            let word = unsafe { u64::from_le(std::ptr::read_unaligned(source.add(bit >> 3) as *const u64)) };
            let field = (word >> (bit & 7)) & ((1u64 << slot.field_bits) - 1);
            bit += slot.field_bits as usize;

            let position = (field & ((1u64 << slot.position_bits) - 1)) as u32;
            let gone = position == 0;
            let mut x = -1000i32;
            let mut y = -1000i32;
            if !gone {
                let cell = position - 1;
                // cell / columns as a multiply (Lemire's exact 32-bit fastdiv).
                let dy = ((slot.reciprocal as u128 * cell as u128) >> 64) as i32;
                x = cell as i32 - (dy * slot.columns) + slot.x_min;
                y = dy + slot.y_min;
            }

            let flags = if slot.full {
                (field >> slot.position_bits) as u8
            } else {
                slot.item_flags | if gone { 4 | 8 } else { 0 }
            };
            let xb = (x as i16).to_le_bytes();
            let yb = (y as i16).to_le_bytes();
            // SAFETY: n < slots and wide.len() >= slots * 5 (checked in `decode`).
            unsafe {
                let record = target.add(n * 5);
                *record = xb[0];
                *record.add(1) = xb[1];
                *record.add(2) = yb[0];
                *record.add(3) = yb[1];
                *record.add(4) = flags;
            }
        }
    }

    // Kept out of line, as in C#: the message formatting must not bloat the hot method.
    #[cold]
    #[inline(never)]
    fn throw_out_of_range(&self, slot: usize, x: i32, y: i32) -> ! {
        self.broken(slot, &format!("position ({x},{y}) outside the compact range"))
    }

    #[cold]
    #[inline(never)]
    fn throw_bad_flags(&self, slot: usize, flags: u8, expected: i32) -> ! {
        let what = if expected < 0 {
            format!("flags 0x{flags:02X} use more than {FLAG_BITS} bits")
        } else {
            format!("flags 0x{flags:02X}, expected 0x{expected:02X}")
        };
        self.broken(slot, &what)
    }

    fn broken(&self, slot: usize, what: &str) -> ! {
        panic!(
            "{}: model {} ({}) breaks a compact-key invariant: {what}",
            self.level_name, self.models[slot], self.kinds[slot]
        )
    }
}

/// Appends a field. On entry fewer than 8 bits are pending and a field is at
/// most 39 bits, so the 64-bit buffer cannot overflow; whole bytes are then
/// committed and the rest (still written, as zero-padded high bits) carries over.
///
/// # Safety
/// `output + c .. output + c + 8` must be writable: `c` never passes the
/// compact size, and the buffer has 8 bytes of slack past it.
#[inline(always)]
unsafe fn put(output: *mut u8, buffer: &mut u64, pending: &mut u32, c: &mut usize, field: u64, bits: u32) {
    *buffer |= field << *pending;
    *pending += bits;
    // SAFETY: per the contract above.
    unsafe { std::ptr::write_unaligned(output.add(*c) as *mut u64, buffer.to_le()) };
    let whole = *pending >> 3;
    *c += whole as usize;
    // whole <= 5 here (pending < 8 + 39), so the shift is below 64.
    *buffer >>= whole << 3;
    *pending &= 7;
}
