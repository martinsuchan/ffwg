//! Layouts near a known path. A search that keeps only these repeats the plan of the path but
//! is free in how the critters carry it out, and may leave the plan for a few item moves.

use crate::codec::{Codec, hash_bytes};
use crate::physics::State;
use std::collections::HashMap;
use std::sync::Mutex;

const SHARDS: usize = 64;

/// How many layout changes each layout is from the path, for those within `depth`. Stars do not
/// count: they may be taken in any order.
pub struct Near {
    depth: u8,
    star_bits: u32,
    shards: Vec<Mutex<HashMap<Box<[u8]>, u8>>>,
}

impl Near {
    pub fn new(codec: &Codec, depth: u8, path: &[State]) -> Near {
        let near = Near {
            depth,
            star_bits: codec.star_bits,
            shards: (0..SHARDS).map(|_| Mutex::default()).collect(),
        };
        let (mut bytes, mut plain) = (Vec::new(), Vec::new());
        for s in path {
            codec.layout(s, &mut bytes);
            near.strip(&bytes, &mut plain);
            near.shard(&plain)
                .lock()
                .unwrap()
                .insert(plain.as_slice().into(), 0);
        }
        near
    }

    /// The layout without its stars, which fill the first bits.
    fn strip(&self, bytes: &[u8], out: &mut Vec<u8>) {
        out.clear();
        out.extend_from_slice(bytes);
        let mut bits = self.star_bits;
        for b in out {
            if bits >= 8 {
                *b = 0;
                bits -= 8;
            } else {
                *b &= !0 << bits;
                break;
            }
        }
    }

    fn shard(&self, plain: &[u8]) -> &Mutex<HashMap<Box<[u8]>, u8>> {
        &self.shards[hash_bytes(plain) as usize % SHARDS]
    }

    /// Distance of a layout that was let in before.
    pub fn of(&self, bytes: &[u8], plain: &mut Vec<u8>) -> u8 {
        self.strip(bytes, plain);
        let shard = self.shard(plain).lock().unwrap();
        shard.get(plain.as_slice()).copied().unwrap_or(self.depth)
    }

    /// Lets in a layout reached from one at distance `from`, if it is near enough.
    pub fn admit(&self, bytes: &[u8], from: u8, plain: &mut Vec<u8>) -> bool {
        self.strip(bytes, plain);
        let mut shard = self.shard(plain).lock().unwrap();
        if let Some(d) = shard.get_mut(plain.as_slice()) {
            *d = (*d).min(from + 1);
            return true;
        }
        if from >= self.depth {
            return false;
        }
        shard.insert(plain.as_slice().into(), from + 1);
        true
    }
}
