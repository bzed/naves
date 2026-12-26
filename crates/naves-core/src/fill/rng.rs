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

/// `FNV_PRIME` to the power of the index (wrapping): what absorbing that many zero bytes multiplies the hash by.
const PRIME_POWERS: [u64; 9] = {
    let mut powers = [1_u64; 9];
    let mut i = 1;
    #[expect(
        clippy::indexing_slicing,
        reason = "evaluated by the compiler, which refuses an index out of bounds"
    )]
    while i < powers.len() {
        powers[i] = powers[i - 1].wrapping_mul(FNV_PRIME);
        i += 1;
    }
    powers
};

/// [`absorb`] of the `N` low bytes of `v`, lowest first (`N` is 4 or 8). The zero bytes at the end, most of a small
/// number, take one multiplication together.
fn absorb_number<const N: usize>(mut h: u64, mut v: u64) -> u64 {
    let mut left = N;
    while v != 0 && left > 0 {
        h = (h ^ (v & 0xff)).wrapping_mul(FNV_PRIME);
        v >>= 8;
        left -= 1;
    }
    h.wrapping_mul(PRIME_POWERS.get(left).copied().unwrap_or(1))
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
        let mut h = absorb_number::<8>(FNV_OFFSET, seed);
        for part in parts {
            h = absorb_number::<8>(h, part.len() as u64);
            h = absorb(h, part.as_bytes());
        }
        HashPrefix(h)
    }

    /// [`hash_of`] of the seed and names of this prefix, for a tile and a counter.
    pub(crate) fn hash(self, tile: (i32, i32), n: u32) -> u64 {
        let mut h = absorb_number::<4>(self.0, u64::from(tile.0.cast_unsigned()));
        h = absorb_number::<4>(h, u64::from(tile.1.cast_unsigned()));
        h = absorb_number::<4>(h, u64::from(n));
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

#[cfg(test)]
mod tests {
    use super::{FNV_OFFSET, absorb, absorb_number, finish, hash_of};

    #[test]
    fn numbers_are_absorbed_byte_by_byte() {
        let shifted = (0..64).flat_map(|bits| [1_u64 << bits, u64::MAX >> bits, 0xa5 << bits]);
        for v in shifted.chain([0, 0x0100, 0x00ff_00ff, 0x1234_5678_9abc_def0]) {
            let eight = absorb(FNV_OFFSET, &v.to_le_bytes());
            assert_eq!(absorb_number::<8>(FNV_OFFSET, v), eight, "{v:#x}");
            if let Ok(small) = u32::try_from(v) {
                let four = absorb(FNV_OFFSET, &small.to_le_bytes());
                assert_eq!(absorb_number::<4>(FNV_OFFSET, v), four, "{v:#x}");
            }
        }
    }

    #[test]
    fn the_hash_is_fnv_of_the_bytes() {
        for tile in [(0, 0), (3, 700), (-1, i32::MIN), (i32::MAX, -300)] {
            for n in [0, 7, 65_536, u32::MAX] {
                let mut bytes = 9_u64.to_le_bytes().to_vec();
                bytes.extend(6_u64.to_le_bytes());
                bytes.extend(b"forest");
                bytes.extend(tile.0.to_le_bytes());
                bytes.extend(tile.1.to_le_bytes());
                bytes.extend(n.to_le_bytes());
                assert_eq!(
                    hash_of(9, &["forest"], tile, n),
                    finish(absorb(FNV_OFFSET, &bytes))
                );
            }
        }
    }
}
