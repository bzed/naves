// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// One case of the `fit_cache_read` fuzz target, shared (with `include!`) by the target and by the seed test in
// `crates/naves-export/tests/fuzz_seeds.rs`, so that the two cannot drift apart.
//
// The input is the content of one file of the fits kept between builds: the cache file of a fixed key. The case
// writes it there and reads it back, so the bytes go through the size check, the JSON reader and
// `naves_core::roadfit::check_fit`.

mod fit_cache_read_case {
    use std::sync::OnceLock;

    use naves_core::catalog::{Family, PieceKind, Port, RoadPiece};
    use naves_core::roadfit::{FitKey, FitStore, check_fit};
    use naves_export::fitcache::FitCache;

    /// The key every case is written for.
    fn key() -> FitKey {
        FitKey([7; 32])
    }

    /// The pieces the fits of a case have to be made of: one straight of 25 m.
    fn pieces() -> Vec<RoadPiece> {
        vec![RoadPiece {
            model: "a.p3d".to_string(),
            family: Family::Asf3,
            kind: PieceKind::Straight,
            width: 7.0,
            start: Port {
                x: 0.0,
                z: -12.5,
                heading: 0.0,
            },
            end: Port {
                x: 0.0,
                z: 12.5,
                heading: 0.0,
            },
        }]
    }

    /// The cache folder of the target, made once so that a fuzz run does not make a folder per input.
    fn cache() -> Option<&'static FitCache> {
        static CACHE: OnceLock<Option<(tempfile::TempDir, FitCache)>> = OnceLock::new();
        CACHE
            .get_or_init(|| {
                let dir = tempfile::tempdir().ok()?;
                let cache = FitCache::open(dir.path());
                Some((dir, cache))
            })
            .as_ref()
            .map(|(_, cache)| cache)
    }

    /// `None` if the case cannot be set up; otherwise whether the store read a fit from `data` that
    /// [`check_fit`] accepts (a fit it may use).
    pub fn run(data: &[u8]) -> Option<bool> {
        let cache = cache()?;
        let path = cache.path(&key());
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, data).ok()?;
        Some(cache.get(&key()).is_some_and(|fit| check_fit(&fit, &pieces())))
    }
}
