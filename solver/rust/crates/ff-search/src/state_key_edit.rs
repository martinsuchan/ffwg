//! Port of `StateKeyEdit.cs`.

/// Edits of `Room::write_state_key`'s wide key (5 bytes per mobile model: x
/// low/high, y low/high, flags with bit 0 = facing left) that do not need a room.
pub struct StateKeyEdit;

impl StateKeyEdit {
    /// Bytes one model takes in the wide key.
    pub const SLOT_SIZE: usize = 5;

    /// Puts the model in `slot` at (x, y) with the given facing; every other bit is kept.
    pub fn set_placement(key: &mut [u8], slot: usize, x: i32, y: i32, is_left: bool) {
        let offset = slot * Self::SLOT_SIZE;
        key[offset] = x as u8;
        key[offset + 1] = (x >> 8) as u8;
        key[offset + 2] = y as u8;
        key[offset + 3] = (y >> 8) as u8;
        key[offset + 4] = (key[offset + 4] & !1) | u8::from(is_left);
    }

    /// Where the model in `slot` is, as stored in the key: (x, y, is_left).
    pub fn get_placement(key: &[u8], slot: usize) -> (i32, i32, bool) {
        let offset = slot * Self::SLOT_SIZE;
        let x = i16::from_le_bytes([key[offset], key[offset + 1]]) as i32;
        let y = i16::from_le_bytes([key[offset + 2], key[offset + 3]]) as i32;
        (x, y, (key[offset + 4] & 1) != 0)
    }
}
