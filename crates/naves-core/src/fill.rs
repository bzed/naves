// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The seeded, tile-local fills of the vegetation: every random choice comes from [`rng_for`].

pub mod rng;

pub use rng::{FillRng, hash_of, rng_for};
