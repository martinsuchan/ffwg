//! Port of `StateKeyCodec.cs`: the compact, bit-packed state key. Since
//! solver/docs/047 the bytes are Rust's own (C# keeps the docs/027 layout);
//! the keys never leave the process, so only the states they tell apart
//! matter, and those are the same.

use std::sync::Arc;

use ff_physics::{Dir, Level, ModelState};

use crate::item_symmetry::ItemSymmetry;
use crate::position_table::{PositionTable, position_tables};

/// The wide flags byte's used bits.
const FLAG_BITS: u32 = 7;
const IS_LEFT: u8 = 1;
const IS_ALIVE: u8 = 2;
const IS_OUT: u8 = 4;
const IS_LOST: u8 = 8;
const CAPACITY: u8 = 0x60;
const NO_CODE: u8 = 0xFF;

/// Packs `Room::write_state_key`'s wide key (5 bytes per mobile model) into the
/// compact, bit-packed form the solver's state table stores, and back.
///
/// Each slot is one number (solver/docs/047):
/// - **in the room**: `place << flag_bits | flags`, where `place` is the
///   anchor's index in the model's [`PositionTable`] (the places it can ever
///   occupy, against static walls) and `flags` packs only the flag bits that
///   can vary for this model: facing and life for a fish, the capacity for
///   windoze's plug, nothing for an item (out and lost are always clear in
///   the room, busy is never set in Rust);
/// - **gone** (x = y = -1000, lost): `places << flag_bits` + the gone flags'
///   index (out, facing, life for a fish).
///
/// Just wide enough for those values; the slots are written back to back as a
/// bit string, LSB first.
///
/// The invariants are checked on every encode and violations panic (C# throws):
/// a silently wrong key would merge distinct states. `encode` and `decode` keep
/// no state, so the parallel workers share one codec (`&StateKeyCodec`).
#[derive(Clone)]
pub struct StateKeyCodec {
    level_name: String,
    models: Vec<usize>,
    /// The model kinds by slot, for the invariant messages only.
    kinds: Vec<String>,
    classes: Vec<Vec<usize>>,
    slots: Vec<Slot>,
    /// Where each slot's 5 bytes sit in the wide key (identity, unless the
    /// codec covers a subset of a wider key: `subset`).
    wide_slot: Vec<usize>,
    /// The wide key's least length.
    wide_len: usize,
    compact_size: usize,
    canonical: bool,
}

/// What `field` needs about a slot, in one place.
#[derive(Clone)]
struct Slot {
    table: Arc<PositionTable>,
    /// Flag bits that vary in the room / gone, and the values of the others.
    vary_in: u8,
    fixed_in: u8,
    vary_gone: u8,
    fixed_gone: u8,
    /// Wide flags byte (0..128) -> its index among the room's / gone flags.
    in_code: Box<[u8; 128]>,
    gone_code: Box<[u8; 128]>,
    in_flags: Box<[u8]>,
    gone_flags: Box<[u8]>,
    /// Bits of the in-room flags index (their count is a power of two).
    flag_bits: u32,
    /// The first gone value: `places << flag_bits`.
    gone_base: u64,
    field_bits: u32,
    /// Where the slot starts in the key, in bits.
    bit_offset: u32,
    /// Member of a class of interchangeable items (sorted when canonical).
    in_class: bool,
    /// The docs/027 layout instead (`StateKeyCodec::legacy`).
    legacy: Option<Legacy>,
}

/// docs/027's slot, C#'s to this day: 0 for gone, else 1 + the anchor's index
/// in the box; a fish or plug adds the 7 flag bits above the position.
#[derive(Clone, Copy)]
struct Legacy {
    position_bits: u32,
    full: bool,
    item_flags: u8,
}

/// Every flags byte matching `fixed` outside `vary`, in increasing order, and
/// the reverse map.
fn flag_codes(vary: u8, fixed: u8) -> (Box<[u8; 128]>, Box<[u8]>) {
    let mut code = Box::new([NO_CODE; 128]);
    let mut flags = Vec::new();
    for f in 0..128u8 {
        if f & !vary == fixed {
            code[f as usize] = flags.len() as u8;
            flags.push(f);
        }
    }

    (code, flags.into_boxed_slice())
}

fn bits_for(values: u64) -> u32 {
    if values <= 1 { 0 } else { 64 - (values - 1).leading_zeros() }
}

impl StateKeyCodec {
    pub fn new(level: &Level, mobile_models: &[usize]) -> StateKeyCodec {
        let identity: Vec<usize> = (0..mobile_models.len()).collect();
        Self::subset(level, mobile_models, mobile_models, &identity)
    }

    /// The docs/027 layout, byte for byte C#'s: every cell of the box, the 7
    /// flag bits whole. The window optimiser keeps it, so window identities
    /// (built from these keys, kept in `--state` files C# shares) and its
    /// memory limits stay as they were (solver/docs/047).
    pub fn legacy(level: &Level, mobile_models: &[usize]) -> StateKeyCodec {
        let mut slots = Vec::with_capacity(mobile_models.len());
        let mut bits: usize = 0;
        for &model in mobile_models {
            let def = &level.models[model];
            let full = def.is_alive || def.out_dir != Dir::No;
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
            let bit_offset = bits as u32;
            bits += field_bits as usize;
            let table =
                Arc::new(PositionTable { x_min, y_min, columns, rows, code_of: Box::new([]), place: Box::new([]) });
            let (in_code, in_flags) = flag_codes(0, 0);
            let (gone_code, gone_flags) = flag_codes(0, 0);
            slots.push(Slot {
                table,
                vary_in: 0,
                fixed_in: 0,
                vary_gone: 0,
                fixed_gone: 0,
                in_code,
                gone_code,
                in_flags,
                gone_flags,
                flag_bits: 0,
                gone_base: 0,
                field_bits,
                bit_offset,
                in_class: false,
                legacy: Some(Legacy { position_bits, full, item_flags: u8::from(def.is_left) }),
            });
        }

        let classes = ItemSymmetry::classes(level, mobile_models);
        for &n in classes.iter().flatten() {
            slots[n].in_class = true;
        }

        StateKeyCodec {
            level_name: level.name.clone(),
            models: mobile_models.to_vec(),
            kinds: mobile_models.iter().map(|&m| level.models[m].kind.clone()).collect(),
            classes,
            slots,
            wide_slot: (0..mobile_models.len()).collect(),
            wide_len: mobile_models.len() * 5,
            compact_size: bits.div_ceil(8),
            canonical: false,
        }
    }

    /// A codec of `models`, a subset of the key's model set `mobile` (which
    /// decides what is static for the position tables), reading and writing
    /// slot n at `wide_slot[n]` of `mobile`'s wide key (solver/docs/047: the
    /// items and the fish of the A* key apart).
    pub fn subset(level: &Level, mobile_models: &[usize], mobile: &[usize], wide_slot: &[usize]) -> StateKeyCodec {
        assert_eq!(mobile_models.len(), wide_slot.len(), "one wide slot per model");
        let tables = position_tables(level, mobile_models, mobile);
        let mut slots = Vec::with_capacity(mobile_models.len());
        let mut bits: usize = 0;
        for (n, &model) in mobile_models.iter().enumerate() {
            let def = &level.models[model];
            let fish = def.is_alive;
            let plug = def.out_dir != Dir::No;
            let left = u8::from(def.is_left);
            // In the room: a fish turns and dies, a plug spends its capacity.
            let vary_in = if fish { IS_LEFT | IS_ALIVE } else { 0 } | if plug { CAPACITY } else { 0 };
            let fixed_in = (if fish { 0 } else { left }) | if plug { 0 } else { ((def.out_capacity as u8) & 3) << 5 };
            // Gone: lost; a fish may also have gone out (or just been removed).
            let vary_gone = vary_in | if fish { IS_OUT } else { 0 };
            let fixed_gone = fixed_in | IS_LOST | if fish { 0 } else { IS_OUT };
            let (in_code, in_flags) = flag_codes(vary_in, fixed_in);
            let (gone_code, gone_flags) = flag_codes(vary_gone, fixed_gone);
            let flag_bits = bits_for(in_flags.len() as u64);
            debug_assert_eq!(1usize << flag_bits, in_flags.len());
            let table = Arc::clone(&tables[n]);
            let gone_base = (table.count() as u64) << flag_bits;
            let field_bits = bits_for(gone_base + gone_flags.len() as u64);
            let bit_offset = bits as u32;
            bits += field_bits as usize;
            slots.push(Slot {
                table,
                vary_in,
                fixed_in,
                vary_gone,
                fixed_gone,
                in_code,
                gone_code,
                in_flags,
                gone_flags,
                flag_bits,
                gone_base,
                field_bits,
                bit_offset,
                in_class: false,
                legacy: None,
            });
        }

        let classes = ItemSymmetry::classes(level, mobile_models);
        for &n in classes.iter().flatten() {
            slots[n].in_class = true;
        }

        StateKeyCodec {
            level_name: level.name.clone(),
            models: mobile_models.to_vec(),
            kinds: mobile_models.iter().map(|&m| level.models[m].kind.clone()).collect(),
            classes,
            slots,
            wide_slot: wide_slot.to_vec(),
            wide_len: wide_slot.iter().map(|&w| w * 5 + 5).max().unwrap_or(0),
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
        if wide.len() < self.wide_len {
            panic!("key buffer too small");
        }

        self.encode_from(compact, |n| {
            // C# reads through Unsafe.Add: the length was checked above.
            let at = self.wide_slot[n] * 5;
            debug_assert!(at + 5 <= wide.len());
            // SAFETY: wide_slot[n] * 5 + 5 <= wide_len <= wide.len() (checked above).
            unsafe {
                let record = wide.as_ptr().add(at);
                let x = i16::from_le_bytes([*record, *record.add(1)]) as i32;
                let y = i16::from_le_bytes([*record.add(2), *record.add(3)]) as i32;
                (x, y, *record.add(4))
            }
        });
    }

    /// [`encode`](Self::encode) straight from a room's model states (indexed by
    /// model, as `Room::models`), without the wide key in between: the same
    /// bytes as encoding `Room::write_state_key_for` of the codec's models.
    pub fn encode_models(&self, models: &[ModelState], compact: &mut [u8]) {
        self.encode_from(compact, |n| {
            let m = &models[self.models[n]];
            (m.x as i32, m.y as i32, m.key_flags())
        });
    }

    /// Rewrites slot `n` of `compact`, the key of a state that differs from
    /// `models` only in slot n's model (a fish's fast move: a turn, or a step
    /// into open water), so that it becomes the key [`encode_models`] gives
    /// for `models`, without re-encoding the other slots (solver/docs/046).
    /// Returns false, writing nothing, for a slot inside the canonical sort,
    /// which one slot cannot redo.
    ///
    /// [`encode_models`]: Self::encode_models
    pub fn patch_model(&self, models: &[ModelState], n: usize, compact: &mut [u8]) -> bool {
        let slot = &self.slots[n];
        if self.canonical && slot.in_class {
            return false;
        }

        let m = &models[self.models[n]];
        let field = self.field(n, m.x as i32, m.y as i32, m.key_flags());
        let first = (slot.bit_offset >> 3) as usize;
        let shift = slot.bit_offset & 7;
        // At most 39 bits after a shift of at most 7: six bytes.
        let span = ((shift + slot.field_bits).div_ceil(8)) as usize;
        let bytes = &mut compact[first..first + span];
        let mut word = 0u64;
        for (i, &b) in bytes.iter().enumerate() {
            word |= (b as u64) << (8 * i);
        }

        let mask = ((1u64 << slot.field_bits) - 1) << shift;
        word = (word & !mask) | (field << shift);
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (word >> (8 * i)) as u8;
        }

        true
    }

    /// How many values slot `n` can take (solver/docs/050: the layer search numbers
    /// a fish's states itself).
    pub(crate) fn slot_values(&self, n: usize) -> u64 {
        self.slots[n].gone_base + self.slots[n].gone_flags.len() as u64
    }

    /// Slot `n`'s value for its model's state, below [`slot_values`](Self::slot_values).
    #[inline]
    pub(crate) fn slot_field(&self, n: usize, m: &ModelState) -> u64 {
        self.field(n, m.x as i32, m.y as i32, m.key_flags())
    }

    /// The x, y and wide flags byte that a value of slot `n` stands for.
    pub(crate) fn slot_state(&self, n: usize, field: u64) -> (i16, i16, u8) {
        let slot = &self.slots[n];
        if field >= slot.gone_base {
            return (-1000, -1000, slot.gone_flags[(field - slot.gone_base) as usize]);
        }

        let (x, y) = slot.table.place[(field >> slot.flag_bits) as usize];
        (x, y, slot.in_flags[(field & ((1u64 << slot.flag_bits) - 1)) as usize])
    }

    #[inline(always)]
    fn encode_from(&self, compact: &mut [u8], read: impl Fn(usize) -> (i32, i32, u8)) {
        if compact.len() < self.compact_size {
            panic!("key buffer too small");
        }

        // Packed into a scratch copy with 8 bytes of slack, so every field can be
        // stored as one unaligned 64-bit write with no loop. C# stackallocs it
        // (zeroed); here a zeroed stack array of the smallest fitting tier.
        let need = self.compact_size + 8;
        if need <= 32 {
            self.encode_via(&read, compact, &mut [0u8; 32]);
        } else if need <= 128 {
            self.encode_via(&read, compact, &mut [0u8; 128]);
        } else if need <= 512 {
            self.encode_via(&read, compact, &mut [0u8; 512]);
        } else {
            self.encode_via(&read, compact, &mut vec![0u8; need]);
        }
    }

    #[inline(always)]
    fn encode_via(&self, read: &impl Fn(usize) -> (i32, i32, u8), compact: &mut [u8], packed: &mut [u8]) {
        debug_assert!(packed.len() >= self.compact_size + 8);
        let slots = self.models.len();
        let output = packed.as_mut_ptr();
        let mut buffer: u64 = 0;
        let mut pending: u32 = 0;
        let mut c: usize = 0;
        if self.canonical && !self.classes.is_empty() {
            // The classes are sorted on the numbers, so collect them first, in
            // a zeroed stack array of the smallest fitting tier (zeroing 2 KB
            // per key was a tenth of the encode, solver/docs/046).
            let mut small = [0u64; 32];
            let mut medium;
            let mut large;
            let fields: &mut [u64] = if slots <= 32 {
                &mut small[..slots]
            } else if slots <= 256 {
                medium = [0u64; 256];
                &mut medium[..slots]
            } else {
                large = vec![0u64; slots];
                &mut large
            };
            for n in 0..slots {
                let (x, y, flags) = read(n);
                fields[n] = self.field(n, x, y, flags);
            }

            self.canonicalize(fields);
            for n in 0..slots {
                // SAFETY: c + 8 <= compact_size + 8 <= packed.len() (see `put`).
                unsafe { put(output, &mut buffer, &mut pending, &mut c, fields[n], self.slots[n].field_bits) };
            }
        } else {
            for n in 0..slots {
                let (x, y, flags) = read(n);
                let field = self.field(n, x, y, flags);
                // SAFETY: as above.
                unsafe { put(output, &mut buffer, &mut pending, &mut c, field, self.slots[n].field_bits) };
            }
        }

        compact[..self.compact_size].copy_from_slice(&packed[..self.compact_size]);
    }

    /// One slot's number: the position, with a fish's or plug's flags above it.
    #[inline(always)]
    fn field(&self, n: usize, x: i32, y: i32, flags: u8) -> u64 {
        let slot = &self.slots[n];
        if let Some(legacy) = slot.legacy {
            return self.legacy_field(n, &legacy, x, y, flags);
        }

        if flags >= 1 << FLAG_BITS {
            self.throw_bad_flags(n, flags, -1);
        }

        if x == -1000 && y == -1000 {
            let code = slot.gone_code[flags as usize];
            if code == NO_CODE {
                self.throw_bad_flags(n, flags, ((flags & slot.vary_gone) | slot.fixed_gone) as i32);
            }

            return slot.gone_base + code as u64;
        }

        let table = &*slot.table;
        let dx = x - table.x_min;
        let dy = y - table.y_min;
        if dx as u32 >= table.columns as u32 || dy as u32 >= table.rows as u32 {
            self.throw_out_of_range(n, x, y);
        }

        // SAFETY: 0 <= dx < columns and 0 <= dy < rows (tested above), and
        // code_of holds columns * rows entries.
        let place = unsafe { *table.code_of.get_unchecked((dy * table.columns + dx) as usize) };
        if place == 0 {
            self.throw_out_of_range(n, x, y);
        }

        let code = slot.in_code[flags as usize];
        if code == NO_CODE {
            self.throw_bad_flags(n, flags, ((flags & slot.vary_in) | slot.fixed_in) as i32);
        }

        (((place - 1) as u64) << slot.flag_bits) | code as u64
    }

    #[cold]
    fn legacy_field(&self, n: usize, legacy: &Legacy, x: i32, y: i32, flags: u8) -> u64 {
        let table = &*self.slots[n].table;
        let gone = x == -1000 && y == -1000;
        let mut position: u32 = 0;
        if !gone {
            let dx = x - table.x_min;
            let dy = y - table.y_min;
            if dx as u32 >= table.columns as u32 || dy as u32 >= table.rows as u32 {
                self.throw_out_of_range(n, x, y);
            }

            position = ((dy * table.columns) + dx + 1) as u32;
        }

        if legacy.full {
            if flags >= 1 << FLAG_BITS {
                self.throw_bad_flags(n, flags, -1);
            }

            return position as u64 | ((flags as u64) << legacy.position_bits);
        }

        let expected = legacy.item_flags | if gone { IS_OUT | IS_LOST } else { 0 };
        if flags != expected {
            self.throw_bad_flags(n, flags, expected as i32);
        }

        position as u64
    }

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
        if wide.len() < self.wide_len || compact.len() < self.compact_size {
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

            let (x, y, flags) = if let Some(legacy) = slot.legacy {
                let position = (field & ((1u64 << legacy.position_bits) - 1)) as i32;
                let table = &*slot.table;
                let (x, y) = if position == 0 {
                    (-1000, -1000)
                } else {
                    ((position - 1) % table.columns + table.x_min, (position - 1) / table.columns + table.y_min)
                };
                let flags = if legacy.full {
                    (field >> legacy.position_bits) as u8
                } else {
                    legacy.item_flags | if position == 0 { IS_OUT | IS_LOST } else { 0 }
                };
                (x, y, flags)
            } else if field >= slot.gone_base {
                (-1000i32, -1000i32, slot.gone_flags[(field - slot.gone_base) as usize])
            } else {
                let (x, y) = slot.table.place[(field >> slot.flag_bits) as usize];
                (x as i32, y as i32, slot.in_flags[(field & ((1u64 << slot.flag_bits) - 1)) as usize])
            };
            let xb = (x as i16).to_le_bytes();
            let yb = (y as i16).to_le_bytes();
            // SAFETY: wide_slot[n] * 5 + 5 <= wide_len <= wide.len() (checked in `decode`).
            unsafe {
                let record = target.add(self.wide_slot[n] * 5);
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
