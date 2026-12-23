// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Behaviour of the tree cover reader.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

#[path = "common/sparse.rs"]
mod sparse;

use std::io::Cursor;
use std::path::PathBuf;

use naves_core::landcover::GeoWindow;
use naves_core::project::TreeCoverFile;
use naves_core::treecover::{Measurement, TreeCover, TreeCoverError};
use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::Tag;

/// A power of two, so that every pixel edge is exact in floating point.
const PIXEL: f64 = 1.0 / 1024.0;
const WEST: f64 = 11.0;
const NORTH: f64 = 48.0;
const SIDE: u32 = 64;
/// The longitude in the middle of a test file.
const MIDDLE: f64 = WEST + 32.0 * PIXEL;

/// An 8-bit EPSG:4326 GeoTIFF of 64 x 64 pixels; `f(col)` is the value of a column.
fn geotiff(f: impl Fn(u32) -> u8) -> Vec<u8> {
    geotiff_at(WEST, f)
}

/// Like [`geotiff`] with its western edge at `west`.
fn geotiff_at(west: f64, f: impl Fn(u32) -> u8) -> Vec<u8> {
    let data: Vec<u8> = (0..SIDE * SIDE).map(|i| f(i % SIDE)).collect();
    let mut cur = Cursor::new(Vec::new());
    {
        let mut enc = TiffEncoder::new(&mut cur).unwrap();
        let mut img = enc.new_image::<colortype::Gray8>(SIDE, SIDE).unwrap();
        let scale = [PIXEL, PIXEL, 0.0];
        let tie = [0.0, 0.0, 0.0, west, NORTH, 0.0];
        let keys: [u16; 16] = [1, 1, 0, 3, 1024, 0, 1, 2, 1025, 0, 1, 1, 2048, 0, 1, 4326];
        img.encoder()
            .write_tag(Tag::ModelPixelScaleTag, &scale[..])
            .unwrap();
        img.encoder()
            .write_tag(Tag::ModelTiepointTag, &tie[..])
            .unwrap();
        img.encoder()
            .write_tag(Tag::GeoKeyDirectoryTag, &keys[..])
            .unwrap();
        img.write_data(&data).unwrap();
    }
    cur.into_inner()
}

fn window() -> GeoWindow {
    GeoWindow {
        south: NORTH - f64::from(SIDE) * PIXEL,
        west: WEST,
        north: NORTH,
        east: WEST + f64::from(SIDE) * PIXEL,
    }
}

fn listed(path: &str, low_growth: bool) -> TreeCoverFile {
    TreeCoverFile {
        path: PathBuf::from(path),
        attribution: "A".into(),
        licence: "CC BY 4.0".into(),
        non_commercial: false,
        low_growth,
    }
}

/// Writes the files into a project folder and opens them.
fn open(files: &[(&str, bool, Vec<u8>)]) -> TreeCover {
    let dir = tempfile::tempdir().unwrap();
    let list: Vec<TreeCoverFile> = files
        .iter()
        .map(|(name, low, bytes)| {
            std::fs::write(dir.path().join(name), bytes).unwrap();
            listed(name, *low)
        })
        .collect();
    TreeCover::open(dir.path(), &list, window()).unwrap()
}

/// A place in the middle row, `col` pixels east of the western edge.
fn place(col: u32) -> (f64, f64) {
    (NORTH - 32.5 * PIXEL, WEST + (f64::from(col) + 0.5) * PIXEL)
}

#[test]
fn zero_is_a_measurement() {
    let values = [0, 100, 101, 255];
    let cover = open(&[(
        "a.tif",
        false,
        geotiff(|col| values[usize::try_from(col / 16).unwrap()]),
    )]);
    let at = |col| {
        let (lat, lon) = place(col);
        cover.at(lat, lon).map(|m| m.percent)
    };
    assert_eq!(at(8), Some(0));
    assert_eq!(at(24), Some(100));
    assert_eq!(at(40), None);
    assert_eq!(at(56), None);
}

#[test]
fn the_first_file_with_a_measurement_wins() {
    let cover = open(&[
        (
            "a.tif",
            false,
            geotiff(|col| if col < 32 { 255 } else { 40 }),
        ),
        ("b.tif", false, geotiff(|_| 70)),
    ]);
    let (lat, west) = place(8);
    let (_, east) = place(48);
    assert_eq!(
        cover.at(lat, west),
        Some(Measurement {
            percent: 70,
            file: 1
        })
    );
    assert_eq!(
        cover.at(lat, east),
        Some(Measurement {
            percent: 40,
            file: 0
        })
    );
    assert_eq!(cover.highest_at(lat, east), Some(70));
    assert_eq!(cover.highest_at(lat, west), Some(70));
}

#[test]
fn low_growth_is_asked_apart() {
    let cover = open(&[
        ("a.tif", true, geotiff(|_| 30)),
        ("b.tif", false, geotiff(|_| 80)),
        ("c.tif", true, geotiff(|_| 50)),
    ]);
    let (lat, lon) = place(8);
    assert_eq!(cover.low_growth_at(lat, lon), Some(50));
    assert_eq!(cover.tall_only_at(lat, lon), Some(80));

    let tall = open(&[("a.tif", false, geotiff(|_| 0))]);
    assert_eq!(tall.low_growth_at(lat, lon), None);
    assert_eq!(tall.tall_only_at(lat, lon), Some(0));
}

#[test]
fn outside_every_file_is_none() {
    let cover = open(&[("a.tif", false, geotiff(|_| 40))]);
    for (lat, lon) in [
        (NORTH + PIXEL, MIDDLE),
        (NORTH - PIXEL, WEST - PIXEL),
        (f64::NAN, MIDDLE),
    ] {
        assert_eq!(cover.at(lat, lon), None);
        assert_eq!(cover.highest_at(lat, lon), None);
        assert_eq!(cover.low_growth_at(lat, lon), None);
        assert_eq!(cover.tall_only_at(lat, lon), None);
    }
    let none = TreeCover::open(std::path::Path::new("."), &[], window()).unwrap();
    assert_eq!(none.at(NORTH - PIXEL, MIDDLE), None);
}

#[test]
fn a_file_beside_the_map_keeps_the_numbers_of_the_others() {
    let cover = open(&[
        ("a.tif", false, geotiff_at(WEST - 1.0, |_| 90)),
        ("b.tif", false, geotiff(|_| 40)),
    ]);
    let (lat, lon) = place(8);
    assert_eq!(
        cover.at(lat, lon),
        Some(Measurement {
            percent: 40,
            file: 1
        })
    );
}

#[test]
fn synthetic_cover_behaves_like_files() {
    let cover = TreeCover::from_fns(
        vec![
            (false, Box::new(|_, _| 255)),
            (true, Box::new(|lat, _| if lat > 47.96 { 10 } else { 20 })),
        ],
        window(),
        PIXEL,
    );
    let (lat, lon) = place(8);
    assert_eq!(
        cover.at(lat, lon),
        Some(Measurement {
            percent: 10,
            file: 1
        })
    );
    assert_eq!(cover.low_growth_at(47.95, lon), Some(20));
    assert_eq!(cover.tall_only_at(lat, lon), None);
}

#[test]
fn a_file_that_is_not_there_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let error = TreeCover::open(dir.path(), &[listed("gone.tif", false)], window()).unwrap_err();
    let text = error.to_string();
    let path = dir.path().join("gone.tif").display().to_string();
    assert!(
        text.starts_with(&format!("{path}: cannot read the file")),
        "{text}"
    );
    assert!(!text.contains("decode"), "{text}");
}

#[test]
fn a_damaged_file_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = geotiff(|_| 40);
    bytes.truncate(bytes.len() / 2);
    let path = dir.path().join("broken.tif");
    std::fs::write(&path, bytes).unwrap();
    let error = TreeCover::open(dir.path(), &[listed("broken.tif", false)], window()).unwrap_err();
    assert!(matches!(error, TreeCoverError::File { .. }), "{error:?}");
    assert!(
        error.to_string().contains(&path.display().to_string()),
        "{error}"
    );
}

#[test]
fn a_sparse_file_is_refused_and_named() {
    for tiled in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sparse.tif");
        std::fs::write(
            &path,
            sparse::geotiff((WEST, NORTH), PIXEL, 30, tiled, Some(1)),
        )
        .unwrap();
        std::fs::write(dir.path().join("b.tif"), geotiff(|_| 70)).unwrap();
        let files = [listed("sparse.tif", false), listed("b.tif", false)];
        let error = TreeCover::open(dir.path(), &files, window()).unwrap_err();
        let text = error.to_string();
        assert!(text.contains(&path.display().to_string()), "{text}");
        assert!(text.contains("sparse"), "{text}");
        assert!(text.contains("SPARSE_OK=FALSE"), "{text}");

        // the same file with every block stored is read
        let full = sparse::geotiff((WEST, NORTH), PIXEL, 30, tiled, None);
        std::fs::write(&path, full).unwrap();
        let cover = TreeCover::open(dir.path(), &files, window()).unwrap();
        let (lat, lon) = place(48);
        assert_eq!(cover.at(lat, lon).map(|m| m.percent), Some(30));
    }
}
