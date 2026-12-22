// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The random stream of a fill and the hash that seeds it.
//!
//! The same `(seed, parts, tile)` gives the same stream on every platform and in every build: the generator is
//! `rand_pcg`'s PCG-64 (a fixed, documented algorithm; the crate promises value stability), and the per-tile seed
//! comes from the hash below, written here because `std`'s `DefaultHasher` is not stable across releases.

use rand_core::SeedableRng;
use rand_pcg::Pcg64;

/// The generator of a fill. A type alias, so that a fill does not name the crate behind it.
pub type FillRng = Pcg64;

/// FNV-1a 64-bit offset basis and prime.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn absorb(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// The `SplitMix64` finaliser: spreads every input bit over the whole word.
fn finish(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The start of [`hash_of`] for one seed and its names: many hashes that differ only in the tile and the counter
/// absorb the seed and the names once.
#[derive(Clone, Copy)]
pub(crate) struct HashPrefix(u64);

impl HashPrefix {
    pub(crate) fn new(seed: u64, parts: &[&str]) -> HashPrefix {
        let mut h = absorb(FNV_OFFSET, &seed.to_le_bytes());
        for part in parts {
            h = absorb(h, &(part.len() as u64).to_le_bytes());
            h = absorb(h, part.as_bytes());
        }
        HashPrefix(h)
    }

    /// [`hash_of`] of the seed and names of this prefix, for a tile and a counter.
    pub(crate) fn hash(self, tile: (i32, i32), n: u32) -> u64 {
        let mut h = absorb(self.0, &tile.0.to_le_bytes());
        h = absorb(h, &tile.1.to_le_bytes());
        h = absorb(h, &n.to_le_bytes());
        finish(h)
    }
}

/// A stable 64-bit hash of a seed, the names of a fill, a tile and a counter.
///
/// `parts` are length-prefixed, so that `["ab", "c"]` and `["a", "bc"]` differ. The value of a given input never
/// changes; a change of it changes every map built with the same seed.
#[must_use]
pub fn hash_of(seed: u64, parts: &[&str], tile: (i32, i32), n: u32) -> u64 {
    HashPrefix::new(seed, parts).hash(tile, n)
}

/// The generator of one fill (`parts`, such as `["forest"]`) in one tile, for `seed`.
#[must_use]
pub fn rng_for(seed: u64, parts: &[&str], tile: (i32, i32)) -> FillRng {
    let mut bytes = Vec::with_capacity(32);
    for n in 0..4 {
        bytes.extend_from_slice(&hash_of(seed, parts, tile, n).to_le_bytes());
    }
    let mut seed_bytes = <FillRng as SeedableRng>::Seed::default();
    seed_bytes.as_mut().copy_from_slice(&bytes);
    FillRng::from_seed(seed_bytes)
}
