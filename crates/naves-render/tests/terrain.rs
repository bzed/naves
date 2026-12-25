// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Terrain tiles, levels of detail and culling on synthetic heightmaps.

use std::sync::Arc;

use glam::DVec3;
use naves_core::heightmap::Heightmap;
use naves_render::{Camera, Ground, Ray, Terrain};

/// A map whose height is a smooth function of the vertex, so that every vertex differs.
fn hilly(size: u32, cell_m: f32) -> Arc<Heightmap> {
    let mut h = Vec::new();
    for row in 0..size {
        for col in 0..size {
            #[expect(clippy::cast_precision_loss, reason = "small test values")]
            let v = (col as f32 * 0.37).sin() * 20.0 + (row as f32 * 0.11).cos() * 15.0 + 100.0;
            h.push(v);
        }
    }
    Arc::new(Heightmap { size, cell_m, h })
}

fn camera(eye: DVec3, yaw_deg: f64, pitch_deg: f64) -> Camera {
    Camera {
        eye,
        yaw: yaw_deg.to_radians(),
        pitch: pitch_deg.to_radians(),
        ..Camera::default()
    }
}

#[test]
fn vertex_heights_match_the_heightmap() {
    let hm = hilly(129, 2.0);
    let terrain = Terrain::new(hm.clone());
    let mesh = terrain.mesh((1, 0), 0);
    // Tile (1, 0) starts at vertex column 64, row 0; its lattice vertices come first.
    let mut found = 0;
    for p in &mesh.positions {
        let (cx, cy) = (p[0] / 2.0, p[1] / 2.0);
        if cx.fract() == 0.0 && cy.fract() == 0.0 && p[2] > 50.0 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "test"
            )]
            let (col, row) = (64 + cx as u32, cy as u32);
            #[expect(clippy::float_cmp, reason = "same value copied")]
            let same = hm.at(col, row) == p[2];
            // Skirt vertices sit 10 m lower at the same x, y; they are another lattice point's height - 10.
            assert!(same || (hm.at(col, row) - 10.0 - p[2]).abs() < 1e-3);
            found += 1;
        }
    }
    assert!(found >= 65 * 65, "found {found}");
    assert_eq!(mesh.positions.len(), mesh.normals.len());
    assert_eq!(mesh.positions.len(), mesh.uv.len());
    assert!(mesh.indices.len().is_multiple_of(3));
    let vertex_count = u32::try_from(mesh.positions.len()).unwrap();
    assert!(mesh.indices.iter().all(|&i| i < vertex_count));
    // uv is map-wide: the east edge of tile 1 is the east edge of the map.
    let max_u = mesh.uv.iter().map(|t| t[0]).fold(0.0_f32, f32::max);
    assert!((max_u - 1.0).abs() < 1e-6);
}

#[test]
fn lod_drops_with_distance() {
    let terrain = Terrain::new(hilly(513, 1.0));
    let near = camera(DVec3::new(256.0, 256.0, 300.0), 0.0, -89.0);
    let far = camera(DVec3::new(256.0, 256.0, 6000.0), 0.0, -89.0);
    let lod_at = |c: &Camera| {
        terrain
            .select(c, 16.0 / 9.0)
            .iter()
            .find(|d| d.tile == (4, 4))
            .map(|d| d.lod)
            .unwrap()
    };
    assert_eq!(lod_at(&near), 0);
    assert_eq!(lod_at(&far), 4);
    // Selection is deterministic.
    assert_eq!(terrain.select(&far, 1.5), terrain.select(&far, 1.5));
}

#[test]
fn tiles_outside_the_frustum_are_culled() {
    let terrain = Terrain::new(hilly(513, 1.0));
    // Standing at the south-west corner, looking north-east: nothing behind the camera is drawn.
    let cam = camera(DVec3::new(100.0, 100.0, 200.0), 0.0, -20.0);
    let drawn = terrain.select(&cam, 16.0 / 9.0);
    assert!(drawn.len() > 1);
    assert!(drawn.len() < 64, "{} of 64 tiles", drawn.len());
    // Tiles in the row south of the eye are behind a north-looking camera.
    for gone in [(0, 0), (7, 0)] {
        assert!(
            !drawn.iter().any(|d| d.tile == gone),
            "{gone:?} is behind the camera"
        );
    }
    assert!(drawn.iter().any(|d| d.tile == (4, 6)));
    // Looking up at the sky draws nothing.
    let sky = camera(DVec3::new(256.0, 256.0, 500.0), 0.0, 60.0);
    assert_eq!(terrain.select(&sky, 1.0).len(), 0);
}

#[test]
fn skirts_hang_below_every_edge() {
    let hm = hilly(65, 1.0);
    let terrain = Terrain::new(hm.clone());
    for lod in 0..=4 {
        let mesh = terrain.mesh((0, 0), lod);
        let on_edge = |p: &[f32; 3]| {
            p[0] == 0.0 || p[1] == 0.0 || (p[0] - 64.0).abs() < 1e-4 || (p[1] - 64.0).abs() < 1e-4
        };
        let top: Vec<_> = mesh
            .positions
            .iter()
            .filter(|p| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "test"
                )]
                let (col, row) = (p[0] as u32, p[1] as u32);
                #[expect(clippy::float_cmp, reason = "same value copied")]
                let on_surface = hm.at(col, row) == p[2];
                on_edge(p) && on_surface
            })
            .collect();
        assert!(top.len() > 4);
        for p in top {
            assert!(
                mesh.positions.iter().any(|q| (q[0] - p[0]).abs() < 1e-4
                    && (q[1] - p[1]).abs() < 1e-4
                    && (q[2] - (p[2] - 10.0)).abs() < 1e-3),
                "no skirt under {p:?} at lod {lod}"
            );
        }
    }
}

#[test]
fn replace_names_only_the_touched_tiles() {
    let hm = hilly(513, 1.0);
    let mut terrain = Terrain::new(hm.clone());
    let mut changed = (*hm).clone();
    changed.h[(224 * 513 + 224) as usize] += 5.0;
    // Vertex (224, 224) is inside tile (3, 3) (cells 192..256), far from its edges.
    let touched = terrain.replace(Arc::new(changed.clone()), Some((224..225, 224..225)));
    assert_eq!(touched, vec![(3, 3)]);
    // A change on a tile edge also names the neighbour.
    let touched = terrain.replace(Arc::new(changed.clone()), Some((256..257, 224..225)));
    assert_eq!(touched, vec![(3, 3), (4, 3)]);
    // No change range: everything; another size: everything.
    assert_eq!(terrain.replace(Arc::new(changed), None).len(), 64);
    assert_eq!(
        terrain.replace(hilly(257, 1.0), Some((0..1, 0..1))).len(),
        16
    );
    // The new heights are in use.
    assert!((terrain.height(0.0, 0.0) - f64::from(hilly(257, 1.0).at(0, 0))).abs() < 1e-4);
}

#[test]
fn a_4097_map_builds_tiles_in_bounded_memory() {
    let terrain = Terrain::new(hilly(4097, 1.0));
    let cam = camera(DVec3::new(2048.0, 2048.0, 40_000.0), 0.0, -90.0);
    let drawn = terrain.select(&cam, 16.0 / 9.0);
    assert_eq!(drawn.len(), 64 * 64);
    assert!(drawn.iter().all(|d| d.lod == 4));
    let bytes: usize = drawn
        .iter()
        .map(|d| terrain.mesh(d.tile, d.lod).vertex_bytes())
        .sum();
    assert!(bytes < 64 * 1024 * 1024, "{bytes} bytes");
}

#[test]
fn bad_heights_do_not_poison_bounds_or_panic() {
    let mut hm = (*hilly(129, 1.0)).clone();
    hm.h[10] = f32::NAN;
    hm.h[11] = f32::INFINITY;
    for v in hm.h.iter_mut().skip(64 * 129).take(129 * 64) {
        *v = f32::NAN;
    }
    let terrain = Terrain::new(Arc::new(hm));
    let cam = camera(DVec3::new(64.0, 64.0, 300.0), 0.0, -89.0);
    let drawn = terrain.select(&cam, 1.0);
    assert!(drawn.len() > 1);
    for d in &drawn {
        let mesh = terrain.mesh(d.tile, d.lod);
        assert!(mesh.positions.iter().flatten().all(|v| v.is_finite()));
        assert!(mesh.normals.iter().flatten().all(|v| v.is_finite()));
    }
    assert!(terrain.height(5.0, 5.0).is_finite());
    assert!(terrain.height(f64::NAN, 5.0).is_finite());
    // A truncated height vector and a tiny map do not panic either.
    let short = Heightmap {
        size: 200,
        cell_m: 1.0,
        h: vec![1.0; 10],
    };
    let t = Terrain::new(Arc::new(short));
    let _ = t.select(&cam, 1.0);
    let _ = Terrain::new(Arc::new(Heightmap {
        size: 1,
        cell_m: 1.0,
        h: vec![0.0],
    }))
    .select(&cam, 1.0);
}

#[test]
fn a_map_that_is_not_a_whole_number_of_tiles_ends_at_its_edge() {
    let terrain = Terrain::new(hilly(100, 3.0));
    let cam = camera(DVec3::new(150.0, 150.0, 2000.0), 0.0, -90.0);
    assert_eq!(terrain.select(&cam, 1.0).len(), 4);
    let mesh = terrain.mesh((1, 1), 3);
    let max_x = mesh.positions.iter().map(|p| p[0]).fold(0.0_f32, f32::max);
    // Cells 64 to 99 of the last tile: 35 cells of 3 m, though the step of 8 does not divide 35.
    assert!((max_x - 105.0).abs() < 1e-4);
    assert!((terrain.height(297.0, 297.0) - f64::from(hilly(100, 3.0).at(99, 99))).abs() < 1e-4);
    assert_eq!(terrain.mesh((2, 0), 0), naves_render::TileMesh::default());
}

fn grid(size: u16, cell_m: f32, f: impl Fn(u16, u16) -> f32) -> Arc<Heightmap> {
    let h = (0..size)
        .flat_map(|row| (0..size).map(move |col| (col, row)))
        .map(|(col, row)| f(col, row))
        .collect();
    Arc::new(Heightmap {
        size: u32::from(size),
        cell_m,
        h,
    })
}

fn ray(origin: DVec3, dir: DVec3) -> Ray {
    Ray {
        origin,
        dir: dir.normalize(),
    }
}

#[test]
fn a_ray_hits_the_terrain_where_it_crosses() {
    // z = 100 + 0.1 x + 0.05 y on a 2 m grid (exact in both triangles of a cell).
    let hm = grid(65, 2.0, |c, r| {
        100.0 + 0.1 * (f32::from(c) * 2.0) + 0.05 * (f32::from(r) * 2.0)
    });
    let terrain = Terrain::new(hm);
    let (o, d) = (
        DVec3::new(30.3, 20.7, 300.0),
        DVec3::new(50.0, 70.0, -250.0).normalize(),
    );
    let t = (100.0 + 0.1 * o.x + 0.05 * o.y - o.z) / (d.z - 0.1 * d.x - 0.05 * d.y);
    let want = o + d * t;
    let hit = terrain.pick(&Ray { origin: o, dir: d }).expect("hit");
    assert!((hit - want).length() < 0.01, "{hit} vs {want}");
    // Straight down.
    let hit = terrain
        .pick(&ray(
            DVec3::new(51.3, 33.1, 500.0),
            DVec3::new(0.0, 0.0, -1.0),
        ))
        .expect("hit");
    assert!((hit.z - (100.0 + 5.13 + 1.655)).abs() < 0.01, "{hit}");
}

#[test]
fn a_grazing_ray_hits_the_ridge_first() {
    // A ridge of 50 m along column 20 (x = 40 m), flat 0 m elsewhere; the ray falls from 60 m at x = 0 to the
    // valley floor far beyond the ridge, so a march that only looks for the last crossing would miss the flank.
    let hm = grid(129, 2.0, |c, _| if c == 20 { 50.0 } else { 0.0 });
    let terrain = Terrain::new(hm);
    let hit = terrain
        .pick(&ray(
            DVec3::new(0.0, 100.0, 60.0),
            DVec3::new(100.0, 0.0, -60.0),
        ))
        .expect("hit");
    // West flank (x = 38 to 40 m): z = 25 (x - 38) meets z = 60 - 0.6 x at x = 39.453.
    let want_x = (60.0 + 950.0) / 25.6;
    assert!((hit.x - want_x).abs() < 0.01, "{hit}");
    assert!((hit.z - (60.0 - 0.6 * hit.x)).abs() < 0.01);
    // The same ray skimming exactly over the flank's foot and into a pit behind the ridge still stops at the ridge.
    let hit = terrain
        .pick(&ray(
            DVec3::new(0.0, 100.0, 49.0),
            DVec3::new(1.0, 0.0, -0.001),
        ))
        .expect("hit");
    assert!(hit.x < 40.0, "{hit}");
}

#[test]
fn a_ray_over_the_horizon_hits_nothing() {
    let hm = grid(65, 2.0, |c, _| f32::from(c));
    let terrain = Terrain::new(hm);
    // Up, level above the highest point, away from the map, and leaving at the far edge.
    for (o, d) in [
        (DVec3::new(60.0, 60.0, 80.0), DVec3::new(0.0, 0.0, 1.0)),
        (DVec3::new(0.0, 60.0, 80.0), DVec3::new(1.0, 0.0, 0.0)),
        (DVec3::new(60.0, 60.0, 80.0), DVec3::new(1.0, 1.0, -0.001)),
        (DVec3::new(-500.0, 60.0, 90.0), DVec3::new(-1.0, 0.0, -0.1)),
        (DVec3::new(60.0, 60.0, 80.0), DVec3::new(0.0, 0.0, 0.0)),
        (
            DVec3::new(60.0, 60.0, 80.0),
            DVec3::new(f64::NAN, 0.0, -1.0),
        ),
        (
            DVec3::new(f64::INFINITY, 0.0, 80.0),
            DVec3::new(0.0, 0.0, -1.0),
        ),
        (DVec3::new(1e300, 0.0, 80.0), DVec3::new(-1.0, 0.0, -1.0)),
    ] {
        let r = Ray { origin: o, dir: d };
        assert_eq!(terrain.pick(&r), None, "{o} {d}");
    }
    // A ray from outside the map that comes down onto it does hit.
    let hit = terrain
        .pick(&ray(
            DVec3::new(-100.0, 60.0, 200.0),
            DVec3::new(1.0, 0.0, -1.0),
        ))
        .expect("hit");
    assert!((hit.z - (hit.x / 2.0)).abs() < 0.01, "{hit}");
    // No tiles, no hit.
    let empty = Terrain::new(Arc::new(Heightmap {
        size: 4,
        cell_m: 1.0,
        h: Vec::new(),
    }));
    assert_eq!(
        empty.pick(&ray(DVec3::new(1.0, 1.0, 9.0), DVec3::new(0.0, 0.0, -1.0))),
        None
    );
}

#[test]
fn a_ray_from_under_the_ground_hits_nothing() {
    let hm = grid(65, 2.0, |_, _| 100.0);
    let terrain = Terrain::new(hm);
    assert_eq!(
        terrain.pick(&ray(
            DVec3::new(50.0, 50.0, 90.0),
            DVec3::new(0.0, 0.0, 1.0)
        )),
        None
    );
    assert_eq!(
        terrain.pick(&ray(
            DVec3::new(50.0, 50.0, 90.0),
            DVec3::new(1.0, 0.0, 0.0)
        )),
        None
    );
}

#[test]
fn a_replaced_tile_gets_a_new_revision() {
    let mut terrain = Terrain::new(hilly(129, 2.0));
    let before = (terrain.revision((0, 0)), terrain.revision((1, 1)));
    assert_eq!(terrain.revision((9, 9)), 0);
    let mut hm = (*hilly(129, 2.0)).clone();
    hm.h[0] += 1.0;
    let touched = terrain.replace(Arc::new(hm), Some((0..1, 0..1)));
    assert_eq!(touched, vec![(0, 0)]);
    assert_ne!(terrain.revision((0, 0)), before.0);
    assert_eq!(terrain.revision((1, 1)), before.1);
}

#[test]
fn the_extent_and_tile_origins_are_in_metres() {
    let terrain = Terrain::new(hilly(129, 2.0));
    assert!((terrain.extent_m() - 256.0).abs() < 1e-9);
    let o = terrain.tile_origin((1, 0));
    assert!((o.x - 128.0).abs() < 1e-9 && o.y.abs() < 1e-9);
}

#[test]
fn the_camera_and_the_pick_agree_with_the_drawn_surface_on_a_saddle() {
    use naves_render::CameraInput;
    // One saddle cell in flat ground: the bilinear middle is 5 m, the two drawn triangles meet at 10 m there
    let mut h = vec![0.0_f32; 65 * 65];
    h[0] = 0.0; // south-west
    h[1] = 10.0; // south-east
    h[65] = 10.0; // north-west
    h[66] = 0.0; // north-east
    let terrain = Terrain::new(Arc::new(Heightmap {
        size: 65,
        cell_m: 10.0,
        h,
    }));
    let drawn = terrain
        .pick(&Ray {
            origin: DVec3::new(5.0, 5.0, 100.0),
            dir: DVec3::NEG_Z,
        })
        .expect("the ray from above hits")
        .z;
    assert!((drawn - 10.0).abs() < 1e-6, "{drawn}");
    assert!(
        (terrain.height(5.0, 5.0) - drawn).abs() < 1e-6,
        "the height says {} m, the surface is at {drawn} m",
        terrain.height(5.0, 5.0)
    );
    let mut cam = camera(DVec3::new(5.0, 5.0, 0.0), 0.0, -45.0);
    cam.apply(
        CameraInput::Fly {
            forward: 0.0,
            right: 0.0,
            up: 0.0,
            dt: 0.0,
            speed: 1.0,
        },
        &terrain,
    );
    assert!(
        cam.eye.z >= drawn + 1.5 - 1e-9,
        "the eye is at {}",
        cam.eye.z
    );
    let below = Ray {
        origin: cam.eye,
        dir: DVec3::NEG_Z,
    };
    assert!(terrain.pick(&below).is_some(), "a click from there misses");
}

#[test]
fn a_camera_that_is_not_a_number_sees_no_tiles() {
    let terrain = Terrain::new(hilly(129, 2.0));
    let mut bad = camera(DVec3::new(100.0, 100.0, 300.0), 0.0, -45.0);
    assert_ne!(terrain.select(&bad, 1.0).len(), 0);
    bad.eye = DVec3::new(f64::NAN, 0.0, 300.0);
    assert_eq!(terrain.select(&bad, 1.0).len(), 0);
    let mut flat = camera(DVec3::new(100.0, 100.0, 300.0), 0.0, -45.0);
    flat.fov_y = 0.0;
    assert_eq!(terrain.select(&flat, 1.0).len(), 0);
    flat.fov_y = f64::NAN;
    assert_eq!(terrain.select(&flat, 1.0).len(), 0);
}

#[test]
fn an_aspect_that_is_not_usable_counts_as_square() {
    let terrain = Terrain::new(hilly(129, 2.0));
    let cam = camera(DVec3::new(100.0, 100.0, 300.0), 0.0, -45.0);
    let square = terrain.select(&cam, 1.0);
    assert_eq!(terrain.select(&cam, f64::NAN), square);
    assert_eq!(terrain.select(&cam, -2.0), square);
}

#[test]
fn a_cell_size_that_is_no_length_counts_as_one_metre() {
    let hm = Heightmap {
        size: 65,
        cell_m: 0.0,
        h: vec![1.0; 65 * 65],
    };
    assert!((Terrain::new(Arc::new(hm)).extent_m() - 64.0).abs() < 1e-9);
}

#[test]
fn an_empty_changed_range_touches_no_tile() {
    let mut terrain = Terrain::new(hilly(129, 2.0));
    let touched = terrain.replace(hilly(129, 2.0), Some((10..10, 0..5)));
    assert_eq!(touched.len(), 0);
}

/// The height at (`x`, `y`) of the triangles of tile (0, 0) at `lod`, skirts left out; every one of them faces up.
#[expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::many_single_char_names,
    reason = "test helper on a mesh of its own making"
)]
fn mesh_height(terrain: &Terrain, lod: u8, x: f64, y: f64) -> f64 {
    let mesh = terrain.mesh((0, 0), lod);
    let point = |i: u32| {
        let p = mesh.positions[usize::try_from(i).unwrap()];
        DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
    };
    for t in mesh.indices.as_chunks::<3>().0 {
        let (a, b, c) = (point(t[0]), point(t[1]), point(t[2]));
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        // a skirt triangle stands upright: no area seen from above
        if area.abs() < 1e-9 {
            continue;
        }
        assert!(area > 0.0, "a triangle faces down: {a} {b} {c}");
        let wb = ((x - a.x) * (c.y - a.y) - (y - a.y) * (c.x - a.x)) / area;
        let wc = ((b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x)) / area;
        if wb >= -1e-9 && wc >= -1e-9 && wb + wc <= 1.0 + 1e-9 {
            return a.z + wb * (b.z - a.z) + wc * (c.z - a.z);
        }
    }
    panic!("no triangle at ({x}, {y})");
}

#[test]
fn a_cell_is_split_as_the_game_splits_it() {
    // Corners not on one plane: SW 3, SE 7, NW 11, NE 2 (the first cell; the rest of the map is flat).
    let hm = grid(65, 4.0, |c, r| match (c, r) {
        (0, 0) => 3.0,
        (1, 0) => 7.0,
        (0, 1) => 11.0,
        (1, 1) => 2.0,
        _ => 0.0,
    });
    let terrain = Terrain::new(hm.clone());
    // South-west triangle, north-east triangle, the diagonal and points near it.
    for (u, v) in [
        (0.2, 0.3),
        (0.6, 0.1),
        (0.45, 0.45),
        (0.8, 0.7),
        (0.3, 0.9),
        (0.55, 0.55),
        (0.25, 0.75),
    ] {
        let (x, y) = (u * 4.0, v * 4.0);
        let want = hm.sample_game(x, y);
        let height = terrain.height(x, y);
        assert!(
            (height - want).abs() < 1e-6,
            "height {height} vs {want} at {u} {v}"
        );
        let picked = terrain
            .pick(&ray(DVec3::new(x, y, 100.0), DVec3::new(0.0, 0.0, -1.0)))
            .expect("hit")
            .z;
        assert!(
            (picked - want).abs() < 1e-6,
            "pick {picked} vs {want} at {u} {v}"
        );
        let drawn = mesh_height(&terrain, 0, x, y);
        assert!(
            (drawn - want).abs() < 1e-6,
            "mesh {drawn} vs {want} at {u} {v}"
        );
    }
}

#[test]
fn a_coarse_cell_is_split_the_same_way() {
    // at level 1 a cell is 2 by 2 cells of the map; its corners are not on one plane
    let corner = |c: u16, r: u16| match (c, r) {
        (0, 0) => 3.0,
        (2, 0) => 7.0,
        (0, 2) => 11.0,
        (2, 2) => 2.0,
        _ => 0.0,
    };
    let terrain = Terrain::new(grid(65, 4.0, corner));
    // the heightmap of the level's own vertices, which the game's rule splits
    let coarse = grid(33, 8.0, |c, r| corner(c * 2, r * 2));
    for (u, v) in [(0.2, 0.3), (0.6, 0.1), (0.8, 0.7), (0.3, 0.9), (0.55, 0.55)] {
        let (x, y) = (u * 8.0, v * 8.0);
        let (drawn, want) = (mesh_height(&terrain, 1, x, y), coarse.sample_game(x, y));
        assert!((drawn - want).abs() < 1e-6, "{drawn} vs {want} at {u} {v}");
    }
}
