// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The seeded random stream of the vegetation fills.

use naves_core::fill::{hash_of, rng_for};
use rand_core::Rng;

#[test]
fn rng_for_is_stable() {
    // Pinned: a change of these values changes every forest of every map built with the same seed.
    let mut rng = rng_for(7, &["forest"], (3, -2));
    let first: Vec<u64> = (0..4).map(|_| rng.next_u64()).collect();
    assert_eq!(
        first,
        [
            8_741_107_916_571_374_383,
            11_964_063_293_390_594_223,
            1_069_598_714_709_646_979,
            1_094_349_559_829_761_036
        ]
    );
}

#[test]
fn rng_for_differs_by_tile_and_part() {
    let draw = |seed, parts: &[&str], tile| rng_for(seed, parts, tile).next_u64();
    let base = draw(7, &["forest"], (3, -2));
    assert_eq!(base, draw(7, &["forest"], (3, -2)));
    assert_ne!(base, draw(7, &["forest"], (3, -1)));
    assert_ne!(base, draw(7, &["forest"], (-2, 3)));
    assert_ne!(base, draw(7, &["scrub"], (3, -2)));
    assert_ne!(base, draw(8, &["forest"], (3, -2)));
    // Parts are separated: ["ab", "c"] is not ["a", "bc"].
    assert_ne!(draw(7, &["ab", "c"], (0, 0)), draw(7, &["a", "bc"], (0, 0)));
}

#[test]
fn hash_of_depends_on_every_input() {
    let h = hash_of(1, &["x"], (0, 0), 0);
    assert_eq!(h, hash_of(1, &["x"], (0, 0), 0));
    assert_ne!(h, hash_of(1, &["x"], (0, 0), 1));
    assert_ne!(h, hash_of(2, &["x"], (0, 0), 0));
    assert_ne!(h, hash_of(1, &["y"], (0, 0), 0));
    assert_ne!(h, hash_of(1, &["x"], (1, 0), 0));
}
