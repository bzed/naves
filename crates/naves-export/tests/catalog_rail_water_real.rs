// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A spike against the real game files: prints, per model of the rail and water archives of the DayZ Server
//! install, its bounding box, memory points, LODs, proxies and selections. It checks nothing: the table is read
//! by a person (see `docs/formats/rail-water-objects.md`). Run it with
//! `cargo test -p naves-export --test catalog_rail_water_real -- --ignored --nocapture`.

#![expect(
    clippy::print_stdout,
    reason = "a manual spike: printing a table is the point"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};

use dayzmake_core::odol::{
    MeshLods, Odol, OdolLod, OdolMesh, RESOLUTION_MEMORY, RESOLUTION_ROADWAY, ReadOptions,
};
use dayzmake_core::pbo::{PBO, TolerantRead};
use naves_export::tools::Tools;

const ARCHIVES: [&str; 4] = [
    "structures_rail.pbo",
    "structures_rail_bliss.pbo",
    "water.pbo",
    "water_bliss.pbo",
];

/// Models whose Roadway LOD end edges are printed: the curved rail pieces (they give the turn angle).
const CURVES: [&str; 4] = ["_L25", "_R25", "_L30", "_R30"];

/// The `addons` archive `name` of the install, whatever the case of the folder.
fn find(root: &Path, name: &str) -> Option<PathBuf> {
    ["addons", "Addons"]
        .iter()
        .map(|d| root.join(d).join(name))
        .find(|p| p.is_file())
}

fn point(p: [f32; 3]) -> String {
    format!("({:.3},{:.3},{:.3})", p[0], p[1], p[2])
}

fn is_res(lod: &OdolLod, wanted: f32) -> bool {
    (lod.resolution - wanted).abs() < wanted * 1e-5
}

/// Lower and upper corner of the vertices of a mesh.
fn extent(mesh: &OdolMesh) -> Option<String> {
    let axis = |i: usize| {
        let values = mesh.positions.iter().filter_map(move |p| p.get(i).copied());
        (
            values.clone().fold(f32::MAX, f32::min),
            values.fold(f32::MIN, f32::max),
        )
    };
    let (x, y, z) = (axis(0), axis(1), axis(2));
    (!mesh.positions.is_empty()).then(|| {
        format!(
            " extent {} .. {}",
            point([x.0, y.0, z.0]),
            point([x.1, y.1, z.1])
        )
    })
}

/// The two ends of a roadway surface: the vertices within 2 m of its end in z, sorted by x. The end edge of a
/// curved piece is turned by half the curve's angle.
fn print_roadway_ends(mesh: &OdolMesh) {
    let z = |p: &[f32; 3]| p[2];
    let top = mesh.positions.iter().map(z).fold(f32::MIN, f32::max);
    let low = mesh.positions.iter().map(z).fold(f32::MAX, f32::min);
    for (label, end) in [("far", top), ("near", low)] {
        let mut v: Vec<_> = mesh
            .positions
            .iter()
            .filter(|p| (p[2] - end).abs() < 2.0)
            .collect();
        v.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let pts: Vec<_> = v.iter().take(40).map(|p| point(**p)).collect();
        println!("    roadway {label} end {}", pts.join(" "));
    }
}

fn print_lod(archive: &str, name: &str, lod: &OdolLod) {
    let mesh_info = lod.mesh.as_ref().and_then(extent).unwrap_or_default();
    println!(
        "  LOD res={:e} verts={} faces={}{mesh_info}",
        lod.resolution, lod.vertex_count, lod.face_count
    );
    if archive.starts_with("water") && !lod.materials.is_empty() {
        let names: Vec<_> = lod.materials.iter().map(|m| m.name.as_str()).collect();
        println!("    materials {}", names.join(","));
    }
    let Some(mesh) = &lod.mesh else {
        if !lod.proxies.is_empty() {
            println!("    proxies {}", lod.proxies.join(","));
        }
        return;
    };
    let roadway = is_res(lod, RESOLUTION_ROADWAY);
    let land_contact = lod.resolution > 1.5e15 && lod.resolution < 2.5e15;
    if mesh.positions.len() <= 64 && (roadway || land_contact) {
        let pts: Vec<_> = mesh.positions.iter().map(|p| point(*p)).collect();
        println!("    verts {}", pts.join(" "));
    }
    if roadway && mesh.positions.len() > 64 && CURVES.iter().any(|c| name.contains(c)) {
        print_roadway_ends(mesh);
    }
    for proxy in &mesh.proxies {
        let t = proxy.transform;
        println!(
            "    proxy {} at ({:.3},{:.3},{:.3})",
            proxy.model, t[0][3], t[1][3], t[2][3]
        );
    }
    let names: Vec<_> = mesh.selections.iter().map(|s| s.name.as_str()).collect();
    if !is_res(lod, RESOLUTION_MEMORY) && !names.is_empty() {
        println!("    selections {}", names.join(","));
    }
}

fn print_model(archive: &str, name: &str, bytes: Vec<u8>) {
    let options = ReadOptions::new().meshes(MeshLods::All);
    let odol = match Odol::read_with(&mut Cursor::new(bytes), &options) {
        Ok(o) => o,
        Err(e) => {
            println!("MODEL {name}: unreadable: {e}");
            return;
        }
    };
    println!(
        "MODEL {name} bbox {} .. {}",
        point(odol.bbox_min),
        point(odol.bbox_max)
    );
    for lod in &odol.lods {
        print_lod(archive, name, lod);
        if !lod.properties.is_empty() {
            println!("    properties {:?}", lod.properties);
        }
    }
    for (n, pts) in odol.memory_points() {
        let pts: Vec<_> = pts.iter().map(|p| point(*p)).collect();
        println!("  MEM {n} {}", pts.join(" "));
    }
}

#[test]
#[ignore = "needs DayZ"]
fn print_rail_and_water_models() {
    let tools = Tools::locate().unwrap();
    for archive in ARCHIVES {
        let Some(path) = find(&tools.dayz_server, archive) else {
            println!("ARCHIVE {archive}: not in {}", tools.dayz_server.display());
            continue;
        };
        let mut file = std::fs::File::open(&path).unwrap();
        let selection = PBO::read_entries_tolerant(
            &mut file,
            |name| name.to_ascii_lowercase().ends_with(".p3d"),
            &TolerantRead::new(1 << 30),
        )
        .unwrap();
        let prefix = selection
            .header_extensions()
            .find(|(k, _)| k.eq_ignore_ascii_case("prefix"))
            .map(|(_, v)| v.to_string())
            .unwrap_or_default();
        println!("ARCHIVE {archive} prefix={prefix}");
        let mut entries = selection.into_entries();
        entries.sort_by_key(|e| e.name().to_ascii_lowercase());
        for entry in entries {
            let name = entry.name().to_string();
            print_model(archive, &name, entry.into_data().unwrap());
        }
    }
}

/// The catalog of the real install has every kind of water piece, the beds of every ground among them: what the
/// names of `docs/formats/rail-water-objects.md` section 6 promise, checked against the archive (review finding C1: a
/// ground read from a folder instead of the file name leaves every real bed out, with no warning).
#[test]
#[ignore = "needs DayZ"]
fn the_real_install_has_every_kind_of_water() {
    use naves_core::catalog::water::{BedGround, WaterPart};
    use naves_export::catalog_read::road_catalog;

    let tools = Tools::locate().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let catalog = road_catalog(&tools, cache.path()).unwrap();
    let parts: Vec<(&str, WaterPart)> = catalog
        .water()
        .iter()
        .map(|p| (p.model.as_str(), p.part))
        .collect();
    for (part, name) in [
        (WaterPart::River, "a river"),
        (WaterPart::Stream, "a stream"),
        (WaterPart::Stones, "the stones"),
    ] {
        assert!(
            parts.iter().any(|(_, got)| *got == part),
            "{name}: {parts:?}"
        );
    }
    assert!(
        parts
            .iter()
            .any(|(_, part)| matches!(part, WaterPart::Plane { .. })),
        "a plane: {parts:?}"
    );
    for ground in [BedGround::Sand, BedGround::Moss, BedGround::Leaf] {
        let beds = parts
            .iter()
            .filter(
                |(_, part)| matches!(part, WaterPart::Streambed { ground: g, .. } if *g == ground),
            )
            .count();
        assert!(beds >= 2, "{} has {beds} beds: {parts:?}", ground.name());
    }
    assert!(
        catalog
            .water_fit()
            .iter()
            .any(|piece| piece.family == naves_core::catalog::Family::Water),
        "no water fit piece"
    );
    assert!(
        parts
            .iter()
            .all(|(model, _)| !model.contains("proxy") && !model.contains("enoch_")),
        "{parts:?}"
    );
}
