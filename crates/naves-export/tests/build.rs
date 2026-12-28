// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The build pipeline against fake tools and the Königssee DEM fixture.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::panic,
    reason = "test helper code; failing loudly is the point, and the pixel positions are small and positive"
)]

mod kept;
mod pbo_pack;

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use dayzmake_core::p3d::{Face, LOD, P3D, Point, Tagg, Vertex};
use naves_core::edits::{By, HeightMode, NewModel, NewObjectEdit, ObjectAction, ObjectEdits};
use naves_core::features::FeatureKind;
use naves_core::objects::piece_transform;
use naves_core::project::{ModRef, Project};
use naves_core::reroute::REROUTE_ENABLED;
use naves_core::smooth::SMOOTH_ENABLED;
use naves_core::surface::SurfaceClass;
use naves_core::weather::{RealWeather, WeatherSettings};
use naves_export::build::BuildError;
use naves_export::game_files::GameFiles;
use naves_export::model_catalog::ResolvedMod;
use naves_export::staged_models::{ModelError, StagedModels, bounding_centre};
use naves_export::testing::{
    FakeEnv, SYNTHETIC_CENTRE, build_without_plants as build, generate_without_plants as generate,
};

/// A project below `dir` whose area lies inside the Königssee fixture.
fn project(dir: &Path, center: (f64, f64)) -> Project {
    let mut p = Project::new("Test", center.0, center.1, 1500.0);
    p.grid.terrain_size = 256;
    p.grid.land_size = 32;
    p.sources.dem = vec!["dem/koenigssee.tif".into()];
    std::fs::create_dir_all(dir.join("dem")).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dem/koenigssee.tif");
    std::fs::copy(fixture, dir.join("dem/koenigssee.tif")).unwrap();
    p.save(dir).unwrap();
    p
}

const INSIDE: (f64, f64) = (47.55, 12.975);

fn setup() -> (tempfile::TempDir, FakeEnv, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(&dir.path().join("fake")).unwrap();
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    (dir, env, proj)
}

fn quiet(_: &str) {}

/// The entries of a PBO, with `/` as separator.
fn pbo_names(path: &Path) -> Vec<String> {
    let pbo = dayzmake_core::pbo::PBO::read(&mut std::fs::File::open(path).unwrap()).unwrap();
    pbo.entry_names().map(|n| n.replace('\\', "/")).collect()
}

/// A fresh key pair `<name>.{biprivatekey,bikey}` in `dir` (a small key: the tests only need it to work).
fn write_key_pair(dir: &Path, name: &str) {
    let private = dayzmake_core::sign::BIPrivateKey::generate(1024, name.to_string()).unwrap();
    private
        .write(&mut std::fs::File::create(dir.join(format!("{name}.biprivatekey"))).unwrap())
        .unwrap();
    private
        .to_public_key()
        .unwrap()
        .write(&mut std::fs::File::create(dir.join(format!("{name}.bikey"))).unwrap())
        .unwrap();
}

#[test]
fn builds_mod_keys_and_mission() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let lines = RefCell::new(Vec::new());
    let out = build(&proj, &env.tools(), &|l| {
        lines.borrow_mut().push(l.to_string());
    })
    .unwrap();
    assert_eq!(out.mod_dir, proj.join("build/@naves_test"));
    assert_eq!(
        out.mission_dir,
        proj.join("build/missions/dayzOffline.test")
    );
    assert!(!lines.borrow().is_empty(), "progress is reported");

    let names = pbo_names(&out.mod_dir.join("addons/naves_test.pbo"));
    for wanted in [
        "config.bin",
        "test.wrp",
        "data/layers/p_000-000.rvmat",
        "data/layers/s_000_000_lco.paa",
        "data/layers/m_000_000_lca.paa",
        "ce/cfgenvironment.xml",
        "ce/env/bear_territories.xml",
        "scripts/5_Mission/naves_climate.c",
    ] {
        assert!(
            names.iter().any(|l| l == wanted),
            "{wanted} missing from:\n{names:?}"
        );
    }
    assert!(
        !names
            .iter()
            .any(|n| n.to_ascii_lowercase().ends_with("png")),
        "PNG sources must not be packed:\n{names:?}"
    );
    assert_eq!(
        std::fs::read_to_string(proj.join("build/staging/pack/naves/worlds/test/$PBOPREFIX$"))
            .unwrap(),
        "naves\\worlds\\test"
    );
    assert!(out.mod_dir.join("keys/naves_test.bikey").is_file());
    assert!(proj.join("secrets/naves_test.biprivatekey").is_file());
    // the map's climate: a mission script that answers for this world's name
    let script = std::fs::read_to_string(
        proj.join("build/staging/pack/naves/worlds/test/scripts/5_Mission/naves_climate.c"),
    )
    .unwrap();
    assert!(script.contains("modded class MissionBase"), "{script}");
    assert!(script.contains(r#"worldName == "test""#), "{script}");
    assert!(
        out.mod_dir
            .join("addons/naves_test.pbo.naves_test.bisign")
            .is_file()
    );
    assert!(proj.join("build/logs/binarize.log").is_file());

    let spawns = std::fs::read_to_string(out.mission_dir.join("cfgplayerspawnpoints.xml")).unwrap();
    // 1500 m * 0.5 = 750 m map, spawn in the middle
    assert!(spawns.contains(r#"<pos x="375" z="375" />"#), "{spawns}");
}

#[test]
fn the_packed_world_is_the_binarized_one() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    build(&proj, &env.tools(), &quiet).unwrap();
    let packed = std::fs::read(proj.join("build/staging/pack/naves/worlds/test/test.wrp")).unwrap();
    assert_eq!(&packed[..4], b"OPRW", "the 8WVR must not be packed");
}

#[test]
fn no_dem_is_explained() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    p.sources.dem.clear();
    p.save(&proj).unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(matches!(err, BuildError::NoDem), "{err}");
    assert!(err.to_string().contains("sources.dem"), "{err}");
}

#[test]
fn area_outside_the_dem_names_a_location_and_builds_nothing() {
    let (_dir, env, proj) = setup();
    project(&proj, (47.0, 12.0));
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(err.to_string().contains("no DEM data at 46.99"), "{err}");
    assert!(!proj.join("build/@naves_test").exists());
    assert!(!proj.join("build/missions").exists());
}

#[test]
fn missing_dem_file_names_the_file() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    std::fs::remove_file(proj.join("dem/koenigssee.tif")).unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(err.to_string().contains("koenigssee.tif"), "{err}");
}

#[test]
fn rebuild_removes_stale_files_but_keeps_secrets() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    for stale in [
        "build/@naves_test/addons/old.pbo",
        "build/staging/pack/old.txt",
        "build/missions/dayzOffline.old/x",
    ] {
        let p = proj.join(stale);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "stale").unwrap();
    }
    std::fs::create_dir_all(proj.join("secrets")).unwrap();
    write_key_pair(&proj.join("secrets"), "naves_test");
    let my_key = std::fs::read(proj.join("secrets/naves_test.biprivatekey")).unwrap();
    std::fs::write(proj.join("secrets/other.txt"), "keep").unwrap();

    build(&proj, &env.tools(), &quiet).unwrap();
    build(&proj, &env.tools(), &quiet).unwrap();

    assert!(!proj.join("build/@naves_test/addons/old.pbo").exists());
    assert!(!proj.join("build/staging/pack/old.txt").exists());
    assert!(!proj.join("build/missions/dayzOffline.old").exists());
    assert!(
        proj.join("build/@naves_test/addons/naves_test.pbo")
            .is_file()
    );
    assert_eq!(
        std::fs::read(proj.join("secrets/naves_test.biprivatekey")).unwrap(),
        my_key
    );
    assert_eq!(
        std::fs::read_to_string(proj.join("secrets/other.txt")).unwrap(),
        "keep"
    );
    // the public key of the existing private key is regenerated next to it
    assert!(
        proj.join("build/@naves_test/keys/naves_test.bikey")
            .is_file()
    );
}

#[test]
fn non_ascii_project_names_give_ascii_files() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    p.name = "Königssee Test".to_string();
    p.world = "konigssee_test".to_string();
    p.save(&proj).unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(out.mod_dir.ends_with("@naves_konigssee_test"));
    let names = pbo_names(&out.mod_dir.join("addons/naves_konigssee_test.pbo"));
    assert!(names.iter().all(|n| n.is_ascii()), "{names:?}");
    let config = std::fs::read_to_string(
        proj.join("build/staging/pack/naves/worlds/konigssee_test/config.cpp"),
    )
    .unwrap();
    assert!(config.is_ascii());
}

#[test]
fn existing_keys_are_reused_and_published() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    std::fs::create_dir_all(proj.join("secrets")).unwrap();
    write_key_pair(&proj.join("secrets"), "naves_test");
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert_eq!(
        std::fs::read(out.mod_dir.join("keys/naves_test.bikey")).unwrap(),
        std::fs::read(proj.join("secrets/naves_test.bikey")).unwrap()
    );
}

#[test]
fn private_key_without_public_key_is_an_error() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    std::fs::create_dir_all(proj.join("secrets")).unwrap();
    std::fs::write(proj.join("secrets/naves_test.biprivatekey"), "k").unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(matches!(err, BuildError::MissingPublicKey { .. }), "{err}");
    assert_eq!(
        std::fs::read_to_string(proj.join("secrets/naves_test.biprivatekey")).unwrap(),
        "k",
        "the private key is never touched"
    );
}

#[test]
fn the_mod_pbo_is_rapified_and_signed() {
    use dayzmake_core::pbo::PBO;
    use dayzmake_core::sign::{BIPublicKey, BISign};
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let path = out.mod_dir.join("addons/naves_test.pbo");
    let pbo = PBO::read(&mut std::fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(pbo.prefix(), Some("naves\\worlds\\test"));
    let names = pbo_names(&path);
    assert!(names.iter().any(|n| n == "config.bin"), "{names:?}");
    assert!(!names.iter().any(|n| n == "config.cpp"), "{names:?}");
    let key = BIPublicKey::read(
        &mut std::fs::File::open(out.mod_dir.join("keys/naves_test.bikey")).unwrap(),
    )
    .unwrap();
    let sign = BISign::read(
        &mut std::fs::File::open(out.mod_dir.join("addons/naves_test.pbo.naves_test.bisign"))
            .unwrap(),
    )
    .unwrap();
    key.verify(&pbo, &sign).unwrap();
}

#[test]
fn two_builds_give_the_same_pbo_and_signature() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let pbo = out.mod_dir.join("addons/naves_test.pbo");
    let sign = out.mod_dir.join("addons/naves_test.pbo.naves_test.bisign");
    let first = (std::fs::read(&pbo).unwrap(), std::fs::read(&sign).unwrap());
    build(&proj, &env.tools(), &quiet).unwrap();
    assert!(first.0 == std::fs::read(&pbo).unwrap(), "the PBO differs");
    assert!(
        first.1 == std::fs::read(&sign).unwrap(),
        "the signature differs"
    );
}

#[test]
fn the_mod_files_are_readable_by_other_users_and_the_private_key_is_not() {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode();
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    for file in [
        "addons/naves_test.pbo",
        "addons/naves_test.pbo.naves_test.bisign",
        "keys/naves_test.bikey",
    ] {
        let m = mode(&out.mod_dir.join(file));
        assert_eq!(m & 0o044, 0o044, "{file} has mode {m:o}");
    }
    let m = mode(&proj.join("secrets/naves_test.biprivatekey"));
    assert_eq!(m & 0o077, 0, "the private key has mode {m:o}");
}

#[test]
fn a_missing_key_pair_is_created_once() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    assert!(!proj.join("secrets").exists());
    build(&proj, &env.tools(), &quiet).unwrap();
    let private = proj.join("secrets/naves_test.biprivatekey");
    let public = proj.join("secrets/naves_test.bikey");
    let first = (
        std::fs::read(&private).unwrap(),
        std::fs::read(&public).unwrap(),
    );
    assert!(!first.0.is_empty() && !first.1.is_empty());
    build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        first.0 == std::fs::read(&private).unwrap(),
        "private key changed"
    );
    assert!(
        first.1 == std::fs::read(&public).unwrap(),
        "public key changed"
    );
}

#[test]
fn an_unreadable_private_key_is_an_error_naming_the_file() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    std::fs::create_dir_all(proj.join("secrets")).unwrap();
    write_key_pair(&proj.join("secrets"), "naves_test");
    std::fs::write(proj.join("secrets/naves_test.biprivatekey"), "not a key").unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(matches!(err, BuildError::DayzmakeCore { .. }), "{err}");
    assert!(err.to_string().contains("naves_test.biprivatekey"), "{err}");
}

#[test]
fn a_project_navmesh_is_packed_where_the_config_points() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    std::fs::create_dir_all(proj.join("navmesh")).unwrap();
    std::fs::write(proj.join("navmesh/test.nm"), "NAVMESH").unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let names = pbo_names(&out.mod_dir.join("addons/naves_test.pbo"));
    assert!(names.iter().any(|l| l == "navmesh/test.nm"), "{names:?}");
}

#[test]
fn without_a_navmesh_nothing_navmesh_is_packed() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let names = pbo_names(&out.mod_dir.join("addons/naves_test.pbo"));
    assert!(!names.iter().any(|n| n.contains("navmesh")), "{names:?}");
}

/// The tags of a PAA file in order, with their payloads.
fn paa_tags(d: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut o = 2;
    let mut out = Vec::new();
    while d.get(o..o + 4) == Some(b"GGAT".as_slice()) {
        let name: String = d[o + 4..o + 8]
            .iter()
            .rev()
            .map(|&b| char::from(b))
            .collect();
        let len = u32::from_le_bytes(d[o + 8..o + 12].try_into().unwrap()) as usize;
        out.push((name, d[o + 12..o + 12 + len].to_vec()));
        o += 12 + len;
    }
    out
}

#[test]
fn terrain_images_get_livonias_colour_tags() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    build(&proj, &env.tools(), &quiet).unwrap();
    let layers = proj.join("build/staging/P/naves/worlds/test/data/layers");
    let sat = std::fs::read(layers.join("s_000_000_lco.paa")).unwrap();
    let names: Vec<String> = paa_tags(&sat).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["AVGC", "MAXC", "OFFS"], "satellite");
    let avgc = &paa_tags(&sat)[0].1;
    assert_eq!(avgc[3], 255, "the satellite image is opaque");
    assert!(
        avgc[..3].iter().any(|&c| c > 0),
        "a real average colour: {avgc:?}"
    );
    let mask = std::fs::read(layers.join("m_000_000_lca.paa")).unwrap();
    let names: Vec<String> = paa_tags(&mask).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["AVGC", "MAXC", "FLAG", "OFFS"], "mask");
}

/// The mipmaps of a PAA file as (width, height, LZO-compressed, stored bytes), read from the file itself.
fn paa_mipmaps(d: &[u8]) -> Vec<(u16, u16, bool, Vec<u8>)> {
    let offs = paa_tags(d)
        .into_iter()
        .find(|(n, _)| n == "OFFS")
        .unwrap()
        .1;
    let mut o = u32::from_le_bytes(offs[..4].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    loop {
        let w = u16::from_le_bytes(d[o..o + 2].try_into().unwrap());
        let h = u16::from_le_bytes(d[o + 2..o + 4].try_into().unwrap());
        if w == 0 || h == 0 {
            break;
        }
        let len = u32::from_le_bytes([d[o + 4], d[o + 5], d[o + 6], 0]) as usize;
        out.push((
            w & 0x7fff,
            h,
            w & 0x8000 != 0,
            d[o + 7..o + 7 + len].to_vec(),
        ));
        o += 7 + len;
    }
    out
}

#[test]
fn lzo_mipmaps_end_on_the_end_marker_and_decode() {
    use dayzmake_core::paa::Paa;
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    build(&proj, &env.tools(), &quiet).unwrap();
    let layers = proj.join("build/staging/P/naves/worlds/test/data/layers");
    let (mut compressed, mut raw) = (0, 0);
    for entry in std::fs::read_dir(&layers).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "paa") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let paa = Paa::read(&mut std::io::Cursor::new(&bytes)).unwrap();
        let block = if paa.compression() == "DXT1" { 8 } else { 16 };
        for (i, (w, h, lzo, data)) in paa_mipmaps(&bytes).into_iter().enumerate() {
            let wanted =
                usize::from(w.div_ceil(4).max(1)) * usize::from(h.div_ceil(4).max(1)) * block;
            if lzo {
                compressed += 1;
                // no stray byte after the stream: it ends with exactly the LZO end marker
                assert!(data.ends_with(&[0x11, 0, 0]), "{path:?} mipmap {i} end");
            } else {
                raw += 1;
                assert_eq!(data.len(), wanted, "{path:?} mipmap {i} raw size");
            }
            assert_eq!(
                paa.mipmap(i).unwrap().bytes.len(),
                wanted,
                "{path:?} mipmap {i} decoded"
            );
        }
    }
    // the test terrain has both kinds (64 LZO and 192 raw when this was written); rust-lzo1x keeps a mipmap raw
    // when the stream would not be shorter
    assert!(compressed > 0 && raw > 0, "{compressed} LZO, {raw} raw");
}

#[test]
fn terrain_textures_are_real_paas() {
    use dayzmake_core::paa::Paa;
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    build(&proj, &env.tools(), &quiet).unwrap();
    let layers = proj.join("build/staging/P/naves/worlds/test/data/layers");
    let mut seen = 0;
    for entry in std::fs::read_dir(&layers).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        if path.extension().is_none_or(|e| e != "paa") {
            continue;
        }
        let paa = Paa::read(&mut std::fs::File::open(&path).unwrap()).unwrap();
        let (compression, flag) = if name.starts_with("s_") {
            ("DXT1", false)
        } else {
            assert!(name.starts_with("m_"), "{name}");
            ("DXT5", true)
        };
        assert_eq!(paa.compression(), compression, "{name}");
        // dayzmake-core names a tag as it is in the file: the marker and the reversed name
        assert!(paa.tagg("GGATCGVA").is_some(), "{name} has AVGC");
        assert!(paa.tagg("GGATCXAM").is_some(), "{name} has MAXC");
        assert_eq!(paa.tagg("GGATGALF").is_some(), flag, "{name} FLAG");
        seen += 1;
    }
    assert!(seen >= 2, "found {seen} PAA files");
}

#[test]
fn a_failed_build_keeps_the_last_good_output() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let good = build(&proj, &env.tools(), &quiet).unwrap();
    let pbo = good.mod_dir.join("addons/naves_test.pbo");
    let before = std::fs::read(&pbo).unwrap();
    // the source of the mission disappears: this fails only after the world has been binarized
    let source = env.tools().dayz_server.join("mpmissions/dayzOffline.enoch");
    std::fs::remove_dir_all(source).unwrap();
    assert!(build(&proj, &env.tools(), &quiet).is_err());
    assert_eq!(
        std::fs::read(&pbo).unwrap(),
        before,
        "the mod is still there"
    );
    assert!(
        good.mission_dir.join("init.c").is_file(),
        "so is the mission"
    );
}

// ---- ground from land cover and OSM ----

use naves_core::heightmap::MapGeo;
use naves_core::landcover::{GeoWindow, LandCover};
use naves_export::layers::tile_grid;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// Copies the fixtures into the project and lists them as sources.
fn with_sources(proj: &Path, land_cover: &[&str], osm: &[&str]) -> Project {
    let mut p = Project::load(proj).unwrap();
    for (dir, names, list) in [
        ("landcover", land_cover, &mut p.sources.land_cover),
        ("osm", osm, &mut p.sources.osm),
    ] {
        std::fs::create_dir_all(proj.join(dir)).unwrap();
        for name in names {
            std::fs::copy(fixture(&format!("{dir}/{name}")), proj.join(dir).join(name)).unwrap();
            list.push(PathBuf::from(dir).join(name));
        }
    }
    p.save(proj).unwrap();
    if !p.sources.osm.is_empty() {
        // builds read the project's own copy of the OSM data
        naves_export::osm_import::import(proj, &p, false).unwrap();
    }
    p
}

/// The pixel of the tile mask at a latitude and longitude, read from the PAA.
fn mask_at(proj: &Path, p: &Project, lat: f64, lon: f64) -> [u8; 4] {
    layer_pixel(proj, p, lat, lon, "m", "lca")
}

/// The pixel of the satellite image at a latitude and longitude.
fn sat_at(proj: &Path, p: &Project, lat: f64, lon: f64) -> [u8; 3] {
    let [r, g, b, _] = layer_pixel(proj, p, lat, lon, "s", "lco");
    [r, g, b]
}

/// The tile (`tx`, `ty`) that holds a latitude and longitude, and the pixel of that tile's image.
fn tile_pixel(p: &Project, lat: f64, lon: f64) -> (u32, u32, u32, u32) {
    let (x, y) = MapGeo::new(p).unwrap().to_map(lat, lon).unwrap();
    let grid = tile_grid(p.map_size_m(), p.grid.land_size);
    let overlap = f64::from(grid.overlap_px);
    let tile_m = f64::from(grid.tile_px - 2 * grid.overlap_px) * grid.px_m;
    let tx = (x / tile_m).floor();
    let ty_from_south = (y / tile_m).floor();
    let ty = f64::from(grid.tiles_y) - 1.0 - ty_from_south;
    let px = (x - tx * tile_m) / grid.px_m + overlap;
    let py = ((ty_from_south + 1.0) * tile_m - y) / grid.px_m + overlap;
    (tx as u32, ty as u32, px as u32, py as u32)
}

/// The folder the build stages the terrain layers in.
fn layers_dir(proj: &Path) -> std::path::PathBuf {
    proj.join("build/staging/P/naves/worlds/test/data/layers")
}

/// The pixel of a tile image (`m_..._lca` or `s_..._lco`) at a latitude and longitude.
fn layer_pixel(proj: &Path, p: &Project, lat: f64, lon: f64, kind: &str, suffix: &str) -> [u8; 4] {
    let (tx, ty, px, py) = tile_pixel(p, lat, lon);
    let path = layers_dir(proj).join(format!("{kind}_{tx:03}_{ty:03}_{suffix}.paa"));
    let paa = dayzmake_core::paa::Paa::read(&mut std::fs::File::open(path).unwrap()).unwrap();
    let image = paa.to_dynamic_image().unwrap().to_rgba8();
    image.get_pixel(px, py).0
}

/// The tile material of the tile that holds a latitude and longitude.
fn tile_material_text(proj: &Path, p: &Project, lat: f64, lon: f64) -> String {
    let (tx, ty, _, _) = tile_pixel(p, lat, lon);
    std::fs::read_to_string(layers_dir(proj).join(format!("p_{tx:03}-{ty:03}.rvmat"))).unwrap()
}

/// The mask colour that selects the layer of `surface` in the tile material of the tile that holds the position.
/// Every tile picks its own four materials, so which slot a class gets is the tile's business; that it got one at
/// all is what the build tests check.
fn mask_colour_of(proj: &Path, p: &Project, lat: f64, lon: f64, surface: &str) -> [u8; 4] {
    let text = tile_material_text(proj, p, lat, lon);
    let mut stage_without = None;
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("class Stage") {
            let number = rest.split_whitespace().next().unwrap_or("");
            stage_without = number.trim_end_matches('{').parse::<usize>().ok();
            continue;
        }
        if !line.contains(surface) {
            continue;
        }
        let stage = stage_without.unwrap_or_else(|| panic!("no stage before {surface}:\n{text}"));
        return match stage.saturating_sub(3) / 2 {
            0 => [0, 0, 0, 255],
            1 => [255, 0, 0, 255],
            2 => [0, 255, 0, 255],
            3 => [0, 0, 255, 255],
            other => panic!("stage {stage} is slot {other}, which a tile does not have:\n{text}"),
        };
    }
    panic!("the tile material does not name {surface}:\n{text}");
}

/// The latitude and longitude of a spot inside the project's area where the land cover is `code` all
/// around (so that the mask pixel cannot sit on a class boundary).
fn spot_with_code(p: &Project, code: u8) -> (f64, f64) {
    let geo = MapGeo::new(p).unwrap();
    let (south_west, north_east) = (
        geo.to_geo(30.0, 30.0).unwrap(),
        geo.to_geo(p.map_size_m() - 30.0, p.map_size_m() - 30.0)
            .unwrap(),
    );
    let window = GeoWindow {
        south: south_west.0 - 0.001,
        west: south_west.1 - 0.001,
        north: north_east.0 + 0.001,
        east: north_east.1 + 0.001,
    };
    let lc = LandCover::open(&[fixture("landcover/koenigssee.tif")], window).unwrap();
    let step = 0.0001;
    let mut lat = south_west.0;
    while lat < north_east.0 {
        let mut lon = south_west.1;
        while lon < north_east.1 {
            let around = [(0.0, 0.0), (2.0, 0.0), (-2.0, 0.0), (0.0, 2.0), (0.0, -2.0)];
            if around.iter().all(|(dlat, dlon)| {
                lc.class_code(lat + dlat * step, lon + dlon * step) == Some(code)
            }) {
                return (lat, lon);
            }
            lon += step;
        }
        lat += step;
    }
    panic!("no spot with class {code} in the area");
}

#[test]
fn land_cover_reaches_the_mask() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let p = with_sources(&proj, &["koenigssee.tif"], &[]);
    build(&proj, &env.tools(), &quiet).unwrap();
    let (lat, lon) = spot_with_code(&p, 10);
    assert_eq!(
        mask_at(&proj, &p, lat, lon),
        mask_colour_of(&proj, &p, lat, lon, "en_forest_con"),
        "trees: the conifer floor, in the slot the tile gives it"
    );
    let (lat, lon) = spot_with_code(&p, 30);
    assert_eq!(
        mask_at(&proj, &p, lat, lon),
        mask_colour_of(&proj, &p, lat, lon, "en_grass1"),
        "grassland: grass, in the slot the tile gives it"
    );
}

#[test]
fn osm_reaches_the_mask() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let p = with_sources(&proj, &[], &["koenigssee.osm.pbf"]);
    build(&proj, &env.tools(), &quiet).unwrap();
    // the Königssee: soil, in the slot the tile gives it
    let (lat, lon) = (47.5534, 12.9765);
    assert_eq!(
        mask_at(&proj, &p, lat, lon),
        mask_colour_of(&proj, &p, lat, lon, "en_soil")
    );
}

#[test]
fn attribution_names_the_sources_used() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let text = std::fs::read_to_string(out.mod_dir.join("ATTRIBUTION.txt")).unwrap();
    assert!(text.contains("COPERNICUS"), "{text}");
    assert!(
        !text.contains("OpenStreetMap") && !text.contains("WorldCover"),
        "{text}"
    );

    with_sources(&proj, &["koenigssee.tif"], &["koenigssee.osm.pbf"]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let text = std::fs::read_to_string(out.mod_dir.join("ATTRIBUTION.txt")).unwrap();
    assert!(text.contains("COPERNICUS"), "{text}");
    assert!(
        text.contains("© OpenStreetMap contributors") && text.contains("ODbL"),
        "{text}"
    );
    assert!(
        text.contains("© ESA WorldCover project 2021") && text.contains("CC BY 4.0"),
        "{text}"
    );
}

#[test]
fn attribution_with_weather() {
    // A map with real weather carries the credits of the weather data: the Open-Meteo credit and the Copernicus
    // notice with the year of the fetch.
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    p.weather = Some(WeatherSettings {
        real: Some(real_weather()),
        ..WeatherSettings::default()
    });
    p.save(&proj).unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let text = attribution_of(&out);
    for expected in [
        "Weather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0",
        "Generated using Copernicus Climate Change Service information 2026",
    ] {
        assert!(text.contains(expected), "{expected}:\n{text}");
    }
    // the mission's copy is the mod's copy
    let mission = std::fs::read_to_string(out.mission_dir.join("ATTRIBUTION.txt")).unwrap();
    assert_eq!(mission, text);
}

#[test]
fn attribution_follows_a_hand_made_table() {
    // A table from anywhere else carries the source it names and no Open-Meteo credit: the two notices belong to
    // the data of the fetch, the CC BY 4.0 licence and the Copernicus service.
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    let mut table = real_weather();
    table.source = "Weather station of the valley, 2019-2024".to_string();
    p.weather = Some(WeatherSettings {
        real: Some(table),
        ..WeatherSettings::default()
    });
    p.save(&proj).unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let text = attribution_of(&out);
    assert!(
        text.contains("\nWeather data: Weather station of the valley, 2019-2024\n"),
        "{text}"
    );
    for absent in [
        "Open-Meteo",
        "Copernicus Climate Change Service",
        "CC BY 4.0",
    ] {
        assert!(!text.contains(absent), "{absent}:\n{text}");
    }
}

#[test]
fn attribution_without_weather() {
    // A map without a weather table uses no Open-Meteo data, so it carries no such credit.
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let text = attribution_of(&out);
    for absent in ["Open-Meteo", "Copernicus Climate Change Service"] {
        assert!(!text.contains(absent), "{absent}:\n{text}");
    }
}

/// A real monthly weather table with plausible values for the Königssee, January first, from the source
/// `naves weather fetch` records.
fn real_weather() -> RealWeather {
    RealWeather {
        source: naves_export::weather_fetch::SOURCE.to_string(),
        fetched_year: 2026,
        lat: INSIDE.0,
        lon: INSIDE.1,
        ref_elevation_m: 610.0,
        t_max_c: [
            2.4, 4.1, 8.6, 13.2, 17.6, 20.9, 22.8, 22.3, 18.4, 13.5, 7.3, 3.4,
        ],
        t_min_c: [
            -5.9, -5.1, -1.8, 2.1, 6.3, 9.8, 11.8, 11.3, 8.1, 3.8, -0.6, -4.6,
        ],
        wet_days: [
            0.42, 0.38, 0.42, 0.41, 0.45, 0.48, 0.49, 0.46, 0.41, 0.40, 0.41, 0.44,
        ],
        snow_share: [
            0.55, 0.48, 0.28, 0.06, 0.0, 0.0, 0.0, 0.0, 0.0, 0.03, 0.18, 0.45,
        ],
        cloud_cover: [
            0.70, 0.66, 0.61, 0.59, 0.60, 0.56, 0.52, 0.52, 0.56, 0.62, 0.69, 0.71,
        ],
        rel_humidity: [
            0.82, 0.79, 0.75, 0.72, 0.72, 0.73, 0.73, 0.75, 0.79, 0.81, 0.83, 0.83,
        ],
        wind_dir_deg: [
            255.0, 250.0, 240.0, 230.0, 225.0, 230.0, 240.0, 245.0, 250.0, 250.0, 255.0, 260.0,
        ],
        wind_speed_ms: [3.4, 3.5, 3.6, 3.4, 3.1, 3.0, 2.9, 2.8, 2.9, 3.0, 3.2, 3.4],
    }
}

#[test]
fn missing_source_file_names_the_file() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    p.sources.land_cover = vec!["landcover/nope.tif".into()];
    p.save(&proj).unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(err.to_string().contains("nope.tif"), "{err}");
    assert!(!proj.join("build/staging").exists(), "no tool ran");

    let mut p = Project::load(&proj).unwrap();
    p.sources.land_cover.clear();
    p.sources.osm = vec!["osm/nope.osm.pbf".into()];
    p.save(&proj).unwrap();
    // the build reads only the project's copy, so the listed extract is not looked at: the import names it
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(err.to_string().contains("naves osm import"), "{err}");
    let err = naves_export::osm_import::import(&proj, &p, false).unwrap_err();
    assert!(err.to_string().contains("nope.osm.pbf"), "{err}");
}

#[test]
fn partial_coverage_warns() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    // the western half of the crop: the map's eastern half has no land cover
    with_sources(&proj, &["koenigssee_west.tif"], &[]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("land cover") && w.contains("50 %")),
        "{:?}",
        out.warnings
    );
}

#[test]
fn full_coverage_does_not_warn() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    with_sources(&proj, &["koenigssee.tif"], &["koenigssee.osm.pbf"]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
}

#[test]
fn a_cold_build_warns_when_the_world_pack_is_missing() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    p.climate = naves_core::climate::Climate::Cold;
    p.save(&proj).unwrap();
    // the fake install has every DLC folder, so the cold world class is there
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        !out.warnings
            .iter()
            .any(|w| w.contains("world_pack_missing")),
        "{:?}",
        out.warnings
    );
    // an install without the Sakhal folder cannot give the client the class `Sakhal`, and the build says so
    let dayz = env.steam.join("steamapps/common/DayZ");
    std::fs::remove_file(dayz.join("sakhal/Addons/worlds_sakhal.ebo")).unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        out.warnings.iter().any(|w| w.contains("world_pack_missing")
            && w.contains("DZ_Worlds_Sakhal")
            && w.contains("sakhal/Addons/worlds_sakhal.ebo")),
        "{:?}",
        out.warnings
    );
}

#[test]
fn cut_osm_polygons_are_reported() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    // an extract that cuts the lake: its rings do not close
    with_sources(&proj, &[], &["koenigssee_cut.osm.pbf"]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("OpenStreetMap") && w.contains("skipped")),
        "{:?}",
        out.warnings
    );
}

// ---- imagery ----

use naves_core::project::ImageryFile;
use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::Tag;

/// A small map inside both the DEM fixture and the Sentinel-2 crop (12.9697–12.9789 °E, 47.5542–47.5600 °N).
const SENTINEL_CENTRE: (f64, f64) = (47.5570, 12.9743);

/// A project of `extent` real metres around `centre`, inside the DEM fixture.
fn small_project(dir: &Path, centre: (f64, f64), extent: f64) -> Project {
    let mut p = project(dir, centre);
    p.area.real_extent_m = extent;
    p.imagery.brightness = 1.0; // the tests compare colours with the files
    p.save(dir).unwrap();
    p
}

/// Copies the Sentinel-2 crop into the project as `imagery/<name>` and lists it.
fn add_crop(proj: &Path, name: &str, attribution: &str, licence: &str, non_commercial: bool) {
    let mut p = Project::load(proj).unwrap();
    std::fs::create_dir_all(proj.join("imagery")).unwrap();
    std::fs::copy(
        fixture("imagery/sentinel2_crop.tif"),
        proj.join("imagery").join(name),
    )
    .unwrap();
    p.sources.imagery.push(ImageryFile {
        path: PathBuf::from("imagery").join(name),
        attribution: attribution.to_string(),
        licence: licence.to_string(),
        non_commercial,
    });
    p.save(proj).unwrap();
}

const SENTINEL: &str = "Contains modified Copernicus Sentinel data 2025";
const SENTINEL_LICENCE: &str = "Copernicus Sentinel data, free and open";

/// Writes a geographic RGB GeoTIFF of one colour with its upper left corner at (`west`, `north`).
fn write_flat_tiff(
    path: &Path,
    (west, north): (f64, f64),
    pixel_deg: f64,
    size: u32,
    rgb: [u8; 3],
) {
    let mut cur = std::io::Cursor::new(Vec::new());
    {
        let mut enc = TiffEncoder::new(&mut cur).unwrap();
        let mut img = enc.new_image::<colortype::RGB8>(size, size).unwrap();
        let keys: [u16; 16] = [1, 1, 0, 3, 1024, 0, 1, 2, 1025, 0, 1, 1, 2048, 0, 1, 4326];
        img.encoder()
            .write_tag(Tag::ModelPixelScaleTag, &[pixel_deg, pixel_deg, 0.0][..])
            .unwrap();
        img.encoder()
            .write_tag(
                Tag::ModelTiepointTag,
                &[0.0, 0.0, 0.0, west, north, 0.0][..],
            )
            .unwrap();
        img.encoder()
            .write_tag(Tag::GeoKeyDirectoryTag, &keys[..])
            .unwrap();
        let data: Vec<u8> = (0..size * size).flat_map(|_| rgb).collect();
        img.write_data(&data).unwrap();
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, cur.into_inner()).unwrap();
}

fn attribution_of(out: &naves_export::build::BuildOutput) -> String {
    std::fs::read_to_string(out.mod_dir.join("ATTRIBUTION.txt")).unwrap()
}

const NOTICE: &str = "NON-COMMERCIAL USE ONLY\n\
    The satellite images of this map come from sources that do not allow commercial use (marked below).\n\
    Do not use this map commercially without a licence from those sources.\n";

/// 64 bit FNV-1a, for a value that must not change between Rust versions.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[test]
fn old_project_builds_the_same() {
    // a project without imagery keys: the satellite image is what it was before imagery existed
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    with_sources(&proj, &["koenigssee.tif"], &["koenigssee.osm.pbf"]);
    build(&proj, &env.tools(), &quiet).unwrap();
    let dir = proj.join("build/staging/P/naves/worlds/test/data/layers");
    let hash = fnv(&std::fs::read(dir.join("s_000_000_lco.paa")).unwrap());
    assert_eq!(
        hash, 8_725_779_646_979_131_072,
        "satellite image of tile 0, 0 (as it was before imagery existed; pinned again for the per-tile ground palettes and for the satellite colour that now is each ground class's own even where the tile draws it with another class's material, so a meadow or a scrub patch no longer takes the grass colour; and for dayzmake-core 0.6.1: the LZO encoder is rust-lzo1x, which writes other streams than lzo1x and 0.6.0; two runs give the same bytes; and for the soft edges, which blend the colours of two classes in a band, 8 m wide by default)"
    );
}

#[test]
fn imagery_reaches_the_png() {
    let (_dir, env, proj) = setup();
    let p = small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "s2.tif", SENTINEL, SENTINEL_LICENCE, false);
    build(&proj, &env.tools(), &quiet).unwrap();
    // the centre of the pixel that gdallocationinfo reads as 2, 8, 5 (tests/fixtures/README.md)
    let got = sat_at(&proj, &p, 47.557_108_415_078_8, 12.974_288_132_34);
    for (g, want) in got.iter().zip([2_u8, 8, 5]) {
        assert!(g.abs_diff(want) <= 2, "{got:?}");
    }
    // and no hillshade: a pixel two crop pixels away is whatever the crop says there
    let other = sat_at(&proj, &p, 47.5599, 12.9698);
    assert_ne!(other, got);
}

#[test]
fn missing_imagery_names_the_file() {
    let (_dir, env, proj) = setup();
    small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "s2.tif", SENTINEL, SENTINEL_LICENCE, false);
    std::fs::remove_file(proj.join("imagery/s2.tif")).unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(err.to_string().contains("s2.tif"), "{err}");
    assert!(!proj.join("build/staging").exists(), "no tool ran");
    // a file of your own: said to be missing, with no advice about JPEG that has nothing to do with it
    let text = err.to_string();
    assert!(
        text.contains("missing") && !text.contains("JPEG") && !text.contains("fetch"),
        "{text}"
    );

    // a file that a fetch wrote (imagery/<id>-<scene>.tif): the command to get it again
    let mut p = Project::load(&proj).unwrap();
    p.sources.imagery[0].path =
        PathBuf::from("imagery/sentinel2-scenes-S2C_T32TQT_20250919T101514_L2A.tif");
    p.save(&proj).unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("S2C_T32TQT") && text.contains("missing"),
        "{text}"
    );
    assert!(
        text.contains("naves imagery fetch sentinel2-scenes"),
        "{text}"
    );
    assert!(!text.contains("JPEG"), "{text}");
}

#[test]
fn bad_imagery_costs_nothing() {
    let (_dir, env, proj) = setup();
    small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "s2.tif", SENTINEL, SENTINEL_LICENCE, false);
    let good = build(&proj, &env.tools(), &quiet).unwrap();
    let pbo = good.mod_dir.join("addons/naves_test.pbo");
    let before = std::fs::read(&pbo).unwrap();
    std::fs::write(proj.join("imagery/s2.tif"), b"not a tiff").unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(err.to_string().contains("s2.tif"), "{err}");
    assert_eq!(
        std::fs::read(&pbo).unwrap(),
        before,
        "the mod is still there"
    );
}

#[test]
fn partial_imagery_coverage_warns() {
    let (_dir, env, proj) = setup();
    // 500 m around a point south of the crop's middle: the crop covers the northern part of the map only
    small_project(&proj, (47.5545, 12.9743), 500.0);
    add_crop(&proj, "s2.tif", SENTINEL, SENTINEL_LICENCE, false);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("satellite") && w.contains('%')),
        "{:?}",
        out.warnings
    );
}

#[test]
fn full_imagery_coverage_does_not_warn() {
    let (_dir, env, proj) = setup();
    small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "s2.tif", SENTINEL, SENTINEL_LICENCE, false);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
}

#[test]
fn merge_warnings_reach_the_build() {
    let (_dir, env, proj) = setup();
    // the crop covers the north of the map; a flat file covers the south and does not overlap it
    small_project(&proj, (47.5552, 12.9743), 500.0);
    add_crop(&proj, "s2.tif", SENTINEL, SENTINEL_LICENCE, false);
    write_flat_tiff(
        &proj.join("imagery/south.tif"),
        (12.970, 47.5536),
        1e-4,
        40,
        [90, 90, 90],
    );
    let mut p = Project::load(&proj).unwrap();
    p.sources.imagery.push(ImageryFile {
        path: "imagery/south.tif".into(),
        attribution: "South".into(),
        licence: "CC BY 4.0".into(),
        non_commercial: false,
    });
    p.save(&proj).unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("south.tif") && w.contains("not matched")),
        "{:?}",
        out.warnings
    );
}

#[test]
fn non_commercial_is_stated_everywhere() {
    let (_dir, env, proj) = setup();
    small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "eox.tif", "EOxCloudless", "CC BY-NC-SA 4.0", true);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        attribution_of(&out).starts_with(NOTICE),
        "{}",
        attribution_of(&out)
    );
    let mission = std::fs::read_to_string(out.mission_dir.join("ATTRIBUTION.txt")).unwrap();
    assert!(mission.starts_with(NOTICE), "{mission}");
    let mod_cpp = std::fs::read_to_string(out.mod_dir.join("mod.cpp")).unwrap();
    assert!(mod_cpp.contains("Non-commercial use only"), "{mod_cpp}");
    assert!(
        out.warnings.iter().any(|w| w.contains("non-commercial")),
        "{:?}",
        out.warnings
    );
    let text = attribution_of(&out);
    assert!(
        text.contains("EOxCloudless")
            && text.contains("CC BY-NC-SA 4.0")
            && text.contains("non-commercial"),
        "{text}"
    );
}

#[test]
fn commercial_sources_state_no_restriction() {
    let (_dir, env, proj) = setup();
    small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "s2.tif", SENTINEL, SENTINEL_LICENCE, false);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let text = attribution_of(&out);
    assert!(
        !text.contains("NON-COMMERCIAL") && text.contains(SENTINEL),
        "{text}"
    );
    let mod_cpp = std::fs::read_to_string(out.mod_dir.join("mod.cpp")).unwrap();
    assert!(
        mod_cpp.contains("Made with Náves.") && !mod_cpp.contains("Non-commercial"),
        "{mod_cpp}"
    );
    assert!(!out.warnings.iter().any(|w| w.contains("non-commercial")));
}

#[test]
fn unused_source_gets_no_notice_and_no_credit() {
    let (_dir, env, proj) = setup();
    // a map in the south of the DEM fixture, 1 km from the crop
    small_project(&proj, (47.5440, 12.9743), 500.0);
    add_crop(&proj, "eox.tif", "EOxCloudless", "CC BY-NC-SA 4.0", true);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let text = attribution_of(&out);
    assert!(
        !text.contains("NON-COMMERCIAL") && !text.contains("EOxCloudless"),
        "{text}"
    );
    assert!(!out.warnings.iter().any(|w| w.contains("non-commercial")));
}

#[test]
fn covered_source_still_counts() {
    let (_dir, env, proj) = setup();
    small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "eox.tif", "EOxCloudless", "CC BY-NC-SA 4.0", true);
    // a sharper commercial file over the whole map
    write_flat_tiff(
        &proj.join("imagery/sharp.tif"),
        (12.9700, 47.5600),
        1e-5,
        900,
        [60, 80, 50],
    );
    let mut p = Project::load(&proj).unwrap();
    p.sources.imagery.push(ImageryFile {
        path: "imagery/sharp.tif".into(),
        attribution: "Sharp".into(),
        licence: "CC BY 4.0".into(),
        non_commercial: false,
    });
    p.save(&proj).unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        attribution_of(&out).starts_with(NOTICE),
        "{}",
        attribution_of(&out)
    );
    assert!(attribution_of(&out).contains("Sharp"));
}

#[test]
fn share_alike_line() {
    let (_dir, env, proj) = setup();
    small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "eox.tif", "EOxCloudless", "CC BY-NC-SA 4.0", true);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let text = attribution_of(&out);
    let line = "Images derived from a share-alike source stay under that licence (marked below).";
    assert!(text.starts_with(&format!("{NOTICE}{line}\n")), "{text}");
    // without the share-alike source the line is gone
    let mut p = Project::load(&proj).unwrap();
    p.sources.imagery.clear();
    p.save(&proj).unwrap();
    add_crop(&proj, "plain.tif", SENTINEL, "CC BY 4.0", false);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(!attribution_of(&out).contains("share-alike"));
}

#[test]
fn same_attribution_once() {
    let (_dir, env, proj) = setup();
    small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "a.tif", SENTINEL, SENTINEL_LICENCE, false);
    add_crop(&proj, "b.tif", SENTINEL, SENTINEL_LICENCE, false);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert_eq!(attribution_of(&out).matches(SENTINEL).count(), 1);
}

#[test]
fn quotes_are_doubled_in_mod_cpp() {
    let (_dir, env, proj) = setup();
    let mut p = small_project(&proj, SENTINEL_CENTRE, 500.0);
    p.name = "Königssee \"Test\"".to_string();
    p.save(&proj).unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let mod_cpp = std::fs::read_to_string(out.mod_dir.join("mod.cpp")).unwrap();
    assert!(
        mod_cpp.contains("name = \"Königssee \"\"Test\"\"\";"),
        "{mod_cpp}"
    );
}

#[test]
fn build_is_reproducible_with_imagery() {
    let (_dir, env, proj) = setup();
    small_project(&proj, SENTINEL_CENTRE, 500.0);
    add_crop(&proj, "s2.tif", SENTINEL, SENTINEL_LICENCE, false);
    let read = || {
        let out = build(&proj, &env.tools(), &quiet).unwrap();
        let dir = proj.join("build/staging/P/naves/worlds/test/data/layers");
        (
            std::fs::read(dir.join("s_000_000_lco.paa")).unwrap(),
            std::fs::read(dir.join("s_001_001_lco.paa")).unwrap(),
            attribution_of(&out),
        )
    };
    assert_eq!(read(), read());
}

// --- roads -------------------------------------------------------------------------------------------------------

use naves_export::generate::read_source;
use naves_formats::wrp8::EditableWorld;

/// The Königssee project with the OSM highways of the area listed as a source.
fn roads_project(proj: &Path) -> Project {
    project(proj, INSIDE);
    with_sources(proj, &[], &["koenigssee_roads.osm.pbf"])
}

fn staged_world(proj: &Path) -> EditableWorld {
    let bytes = std::fs::read(proj.join("build/staging/P/naves/worlds/test/test.wrp")).unwrap();
    EditableWorld::read(&mut &bytes[..]).unwrap()
}

#[test]
fn roads_reach_the_world_file() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    build(&proj, &env.tools(), &quiet).unwrap();
    let world = staged_world(&proj);
    assert!(world.objects.len() > 20, "{} objects", world.objects.len());
    let size = 750.0_f32;
    for (i, o) in world.objects.iter().enumerate() {
        assert!(
            o.model.starts_with("dz\\structures\\roads\\"),
            "{}",
            o.model
        );
        assert_eq!(o.id, i32::try_from(i + 1).unwrap(), "ids count up from 1");
        // upright, as the engine drapes the pieces
        assert!((o.transform[4] - 1.0).abs() < 1e-6, "{:?}", o.transform);
        let (x, y) = (o.transform[9], o.transform[11]);
        assert!(
            (0.0..=size).contains(&x) && (0.0..=size).contains(&y),
            "{x},{y}"
        );
    }
}

#[test]
fn required_addons_follow_the_objects_in_the_staged_config() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    build(&proj, &env.tools(), &quiet).unwrap();
    let config =
        std::fs::read_to_string(proj.join("build/staging/P/naves/worlds/test/config.cpp")).unwrap();
    assert!(config.contains("DZ_Structures_Roads"), "{config}");

    let (_dir2, env2, proj2) = setup();
    project(&proj2, INSIDE);
    with_sources(&proj2, &[], &["koenigssee.osm.pbf"]);
    build(&proj2, &env2.tools(), &quiet).unwrap();
    let config =
        std::fs::read_to_string(proj2.join("build/staging/P/naves/worlds/test/config.cpp"))
            .unwrap();
    assert!(!config.contains("DZ_Structures_Roads"));
}

#[test]
fn game_models_are_not_in_the_mod() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let names = pbo_names(&out.mod_dir.join("addons/naves_test.pbo"));
    assert!(
        !names
            .iter()
            .any(|n| n.contains(".p3d") || n.starts_with("dz")),
        "{names:?}"
    );
    // nor in the staging folder that binarize and the packer read
    let found = walkdir::WalkDir::new(proj.join("build"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|e| e.path().extension().is_some_and(|x| x == "p3d"));
    assert!(!found, "a model of the game ended up in the build folder");
}

#[test]
fn a_project_without_osm_builds_as_before() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    // without the PBO of the road pieces a build that asked for them would fail
    std::fs::remove_file(env.server.join("addons/structures_roads.pbo")).unwrap();
    build(&proj, &env.tools(), &quiet).unwrap();
    assert_eq!(staged_world(&proj).objects.len(), 0);
    // and the same for an OSM source that has no highways
    with_sources(&proj, &[], &["koenigssee.osm.pbf"]);
    build(&proj, &env.tools(), &quiet).unwrap();
}

#[test]
fn osm_without_roads_builds_with_no_objects() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    with_sources(&proj, &[], &["koenigssee.osm.pbf"]);
    build(&proj, &env.tools(), &quiet).unwrap();
    assert_eq!(staged_world(&proj).objects.len(), 0);
}

#[test]
fn the_terrain_under_a_road_is_conformed() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    build(&proj, &env.tools(), &quiet).unwrap();
    let shaped = staged_world(&proj).elevation;
    let (_dir2, env2, proj2) = setup();
    project(&proj2, INSIDE);
    build(&proj2, &env2.tools(), &quiet).unwrap();
    let plain = staged_world(&proj2).elevation;
    assert_eq!(shaped.len(), plain.len());
    let changed = shaped
        .iter()
        .zip(&plain)
        .filter(|(a, b)| a.to_bits() != b.to_bits())
        .count();
    assert!(changed > 20, "{changed} vertices differ");
}

#[test]
fn paths_are_in_the_mask_and_have_no_objects() {
    let (_dir, env, proj) = setup();
    let p = roads_project(&proj);
    let generated = generate(&proj, &p, &env.tools(), &quiet).unwrap();
    let roads: Vec<&naves_core::features::Feature> = generated
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Road { .. }))
        .collect();
    let near_road = |at: (f64, f64)| {
        roads.iter().any(|r| {
            r.points
                .iter()
                .any(|q| (q.0 - at.0).hypot(q.1 - at.1) < 20.0)
        })
    };
    let mut checked = 0;
    for path in generated
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Path { .. }))
    {
        for &(x, y) in &path.points {
            if near_road((x, y)) {
                continue;
            }
            checked += 1;
            assert_eq!(
                generated.surfaces.at(x, y),
                SurfaceClass::Soil,
                "path at {x:.0},{y:.0}"
            );
            assert!(
                generated
                    .objects
                    .iter()
                    .all(|o| (o.x - x).hypot(o.y - y) > 3.0),
                "an object stands on the path at {x:.0},{y:.0}"
            );
        }
    }
    assert!(checked > 5, "only {checked} path points away from roads");
}

#[test]
fn two_builds_are_byte_identical() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    build(&proj, &env.tools(), &quiet).unwrap();
    let first = (
        std::fs::read(proj.join("build/staging/P/naves/worlds/test/test.wrp")).unwrap(),
        std::fs::read(proj.join("build/report.json")).unwrap(),
    );
    build(&proj, &env.tools(), &quiet).unwrap();
    let second = (
        std::fs::read(proj.join("build/staging/P/naves/worlds/test/test.wrp")).unwrap(),
        std::fs::read(proj.join("build/report.json")).unwrap(),
    );
    assert!(first.0 == second.0, "the world files differ");
    assert!(first.1 == second.1, "the reports differ");
}

/// Every object of `value`, at any depth, lists its keys in sorted order.
fn keys_are_sorted(value: &serde_json::Value, at: &str, bad: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            let keys: Vec<&String> = map.keys().collect();
            if !keys.is_sorted() {
                bad.push(format!("{at}: {keys:?}"));
            }
            for (key, child) in map {
                keys_are_sorted(child, &format!("{at}/{key}"), bad);
            }
        }
        serde_json::Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                keys_are_sorted(child, &format!("{at}/{i}"), bad);
            }
        }
        _ => {}
    }
}

#[test]
fn the_report_lists_its_keys_in_sorted_order() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    build(&proj, &env.tools(), &quiet).unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap())
            .unwrap();
    let mut bad = Vec::new();
    keys_are_sorted(&report, "", &mut bad);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The seed the generator needs (`naves navmesh` passes it on) is in the report, with the numbers the config
/// line has: both come from one helper, so they cannot disagree.
#[test]
fn the_report_has_the_navmesh_seed_of_the_config() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    build(&proj, &env.tools(), &quiet).unwrap();
    let config =
        std::fs::read_to_string(proj.join("build/staging/P/naves/worlds/test/config.cpp")).unwrap();
    let line = config
        .lines()
        .find(|l| l.contains("seedPosition[]"))
        .unwrap_or_else(|| panic!("the config has no seedPosition line: {config}"));
    let numbers: Vec<f64> = line
        .split_once('{')
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0
        .split(',')
        .map(|n| n.trim().parse::<f64>().unwrap())
        .collect();
    assert_eq!(numbers.len(), 3, "not three numbers: {line}");

    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap())
            .unwrap();
    let seed = report["navmesh"]["seed"]
        .as_array()
        .unwrap_or_else(|| panic!("the report has no navmesh.seed: {report}"));
    assert_eq!(seed.len(), 3, "not three numbers: {seed:?}");
    for (i, want) in numbers.iter().enumerate() {
        assert_eq!(
            seed[i].as_f64().unwrap(),
            *want,
            "the report's seed[{i}] differs from the config line {line}"
        );
    }
}

#[test]
fn the_report_has_the_violations() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    let lines = RefCell::new(Vec::new());
    let out = build(&proj, &env.tools(), &|l| {
        lines.borrow_mut().push(l.to_string());
    })
    .unwrap();
    // the progress stream is sentences: the time of the smoothing is one, not a `TIMING` measurement line
    let lines = lines.into_inner();
    assert!(lines.iter().all(|l| !l.starts_with("TIMING")), "{lines:#?}");
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap())
            .unwrap();
    assert!(report["roads"]["pieces"].as_u64().unwrap() > 20);
    let smoothing = &report["roads"]["smoothing"];
    let progress_line = lines
        .iter()
        .any(|l| l.starts_with("Smoothing the road lines (") && l.ends_with(" s)"));
    if SMOOTH_ENABLED {
        assert!(progress_line, "{lines:#?}");
        for key in [
            "chains",
            "max_move_m",
            "max_outward_m",
            "tight_before_m",
            "tight_after_m",
            "skipped_short",
        ] {
            assert!(smoothing[key].is_number(), "{key}: {smoothing}");
        }
        for key in ["kept", "widen_failed", "zones"] {
            assert!(smoothing[key].is_array(), "{key}: {smoothing}");
        }
        assert!(smoothing["chains"].as_u64().unwrap() > 0, "{smoothing}");
        let line = out.smoothing.as_deref().expect("a summary line");
        assert!(line.contains("chains"), "{line}");
    } else {
        // the stage is off: no progress line, no summary line, and the report says so
        assert!(!progress_line, "{lines:#?}");
        assert_eq!(*smoothing, serde_json::json!({ "enabled": false }));
        assert!(out.smoothing.is_none());
    }
    // the planning is wired the same way: the report section, the progress line and the summary line
    let planning = &report["roads"]["planning"];
    let planning_line = lines
        .iter()
        .any(|l| l.starts_with("Planning the tight curves (") && l.ends_with(" s)"));
    if REROUTE_ENABLED {
        assert!(planning_line, "{lines:#?}");
        for key in [
            "tight_before_m",
            "tight_after_m",
            "max_stray_m",
            "steeper_than_drawn",
            "reverted",
            "states",
        ] {
            assert!(planning[key].is_number(), "{key}: {planning}");
        }
        for key in ["zones", "kept", "skipped"] {
            assert!(planning[key].is_array(), "{key}: {planning}");
        }
        let line = out.planning.as_deref().expect("a summary line");
        assert!(line.contains("zones"), "{line}");
    } else {
        // the stage is off: no progress line, no summary line, and the report section says so
        assert!(!planning_line, "{lines:#?}");
        assert_eq!(*planning, serde_json::json!({ "enabled": false }));
        assert!(out.planning.is_none());
    }
    let violations = report["violations"].as_array().unwrap();
    for v in violations {
        assert!(v["rule"].is_string() && v["message"].is_string() && v["x"].is_number());
    }
    // every violation is also a warning (up to the cap)
    assert!(
        out.warnings.len() >= violations.len().min(50),
        "{} warnings",
        out.warnings.len()
    );
}

#[test]
fn a_stale_navmesh_is_warned_about() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    std::fs::create_dir_all(proj.join("navmesh")).unwrap();
    std::fs::write(proj.join("navmesh/test.nm"), "NAVMESH").unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        out.warnings.iter().any(|w| w.contains("navigation mesh")
            && w.contains("naves navmesh")
            && w.contains("naves build")),
        "{:?}",
        out.warnings
    );
    // and not for a world without roads
    let (_dir2, env2, proj2) = setup();
    project(&proj2, INSIDE);
    std::fs::create_dir_all(proj2.join("navmesh")).unwrap();
    std::fs::write(proj2.join("navmesh/test.nm"), "NAVMESH").unwrap();
    let out = build(&proj2, &env2.tools(), &quiet).unwrap();
    assert!(!out.warnings.iter().any(|w| w.contains("navigation mesh")));
}

// --- road models on binarize's P: drive ----------------------------------------------------------------------------

use naves_export::build::check_binarize_log;

const LOG: &str = "build/logs/binarize.log";

#[test]
fn a_road_model_binarize_cannot_open_is_an_error_naming_it() {
    let log = "Cannot open object dz\\structures\\roads\\parts\\asf1_25.p3d\nRoad 2 dirs: 0\n";
    let err = check_binarize_log(log, Path::new(LOG), true).unwrap_err();
    assert!(matches!(err, BuildError::RoadModelsMissing { .. }), "{err}");
    assert!(err.to_string().contains("asf1_25.p3d"), "{err}");
}

#[test]
fn a_cannot_open_message_in_the_middle_of_another_line_is_found() {
    // binarize writes its progress and its errors through two buffers, so an error can start inside a line
    let log = "id: 7, processing object \"dz\\Cannot open object dz\\structures\\industrial\\misc\\misc_concretepipe.p3d\n\
               Road 2 dirs: 7\n";
    let err = check_binarize_log(log, Path::new(LOG), true).unwrap_err();
    let BuildError::RoadModelsMissing { models, .. } = &err else {
        panic!("{err}");
    };
    assert_eq!(
        models,
        &["dz\\structures\\industrial\\misc\\misc_concretepipe.p3d"]
    );
}

#[test]
fn the_nameless_cannot_open_line_of_every_build_is_ignored() {
    assert!(
        check_binarize_log(
            "Cannot open object \nRoad 0 dirs: 0\n",
            Path::new(LOG),
            false
        )
        .is_ok()
    );
}

#[test]
fn roads_but_no_road_directions_is_an_error() {
    assert!(matches!(
        check_binarize_log("Road 2 dirs: 0\nRoad 3 dirs: 0\n", Path::new(LOG), true),
        Err(BuildError::NoRoadNetwork { .. })
    ));
    assert!(check_binarize_log("Road 2 dirs: 0\nRoad 3 dirs: 7\n", Path::new(LOG), true).is_ok());
}

#[test]
fn road_models_are_staged_for_binarize_and_gone_afterwards() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let log = std::fs::read_to_string(proj.join("build/logs/binarize.log")).unwrap();
    assert!(log.contains("road models on P: yes"), "{log}");
    assert!(!proj.join("build/staging/P/dz").exists());
    let found = walkdir::WalkDir::new(&out.mod_dir)
        .into_iter()
        .filter_map(Result::ok)
        .any(|e| e.path().extension().is_some_and(|x| x == "p3d"));
    assert!(!found);
    // nor are they packed: the mod never holds the game's models
    let names = pbo_names(&out.mod_dir.join("addons/naves_test.pbo"));
    assert!(names.iter().any(|n| n == "test.wrp"), "{names:?}");
    assert!(
        !names
            .iter()
            .any(|n| n.to_ascii_lowercase().ends_with(".p3d")),
        "{names:?}"
    );
}

#[test]
fn the_road_archive_is_found_in_any_case() {
    // Windows does not care how the install spells its folders; the DayZ client's is `Addons`
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    let addons = env.server.join("Addons");
    std::fs::rename(env.server.join("addons"), &addons).unwrap();
    std::fs::rename(
        addons.join("structures_roads.pbo"),
        addons.join("Structures_Roads.PBO"),
    )
    .unwrap();
    build(&proj, &env.tools(), &quiet).unwrap();
    let log = std::fs::read_to_string(proj.join("build/logs/binarize.log")).unwrap();
    assert!(log.contains("road models on P: yes"), "{log}");
}

#[test]
fn a_build_without_roads_stages_no_models() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    build(&proj, &env.tools(), &quiet).unwrap();
    let log = std::fs::read_to_string(proj.join("build/logs/binarize.log")).unwrap();
    assert!(log.contains("road models on P: no"), "{log}");
}

#[test]
fn a_build_whose_binarize_cannot_open_a_road_model_fails_naming_it() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    env.replace_proton(
        r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
printf 'OPRW\040\000\000\000' > "$sandbox/out/test.wrp"
printf 'Cannot open object dz\\structures\\roads\\parts\\asf1_25.p3d\nRoad 2 dirs: 0\n' > "$sandbox/binarize.log""#,
    )
    .unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(matches!(err, BuildError::RoadModelsMissing { .. }), "{err}");
    assert!(err.to_string().contains("asf1_25.p3d"), "{err}");
    assert!(!proj.join("build/staging/P/dz").exists());
}

#[test]
fn a_missing_structures_roads_pbo_is_an_error_naming_the_file() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    std::fs::remove_file(env.server.join("addons/structures_roads.pbo")).unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(err.to_string().contains("structures_roads.pbo"), "{err}");
}

#[test]
fn a_failed_unpack_leaves_no_game_files_in_staging() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    // the first build caches the catalog; the archive then becomes garbage of the same size and time (zeros would be
    // an empty archive), so the
    // catalog comes from the cache and only unpacking fails
    build(&proj, &env.tools(), &quiet).unwrap();
    let pbo = env.server.join("addons/structures_roads.pbo");
    let modified = std::fs::metadata(&pbo).unwrap().modified().unwrap();
    let size = std::fs::metadata(&pbo).unwrap().len();
    std::fs::write(&pbo, vec![0xFF_u8; usize::try_from(size).unwrap()]).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&pbo)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let err = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(err.to_string().contains("cannot unpack"), "{err}");
    assert!(!proj.join("build/staging/P/dz").exists());
}

#[test]
fn a_binarize_log_in_another_encoding_is_read() {
    let (_dir, env, proj) = setup();
    roads_project(&proj);
    env.replace_proton(
        r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
printf 'OPRW\040\000\000\000' > "$sandbox/out/test.wrp"
printf 'caf\377\nRoad 2 dirs: 5\n' > "$sandbox/binarize.log""#,
    )
    .unwrap();
    build(&proj, &env.tools(), &quiet).unwrap();
}

// --- the grid height solve ---------------------------------------------------------------------------------------

use naves_core::heightmap::Heightmap;
use naves_core::project::HeightSolve;

/// The same project with the grid height solve chosen in `[roads]`.
fn grid_roads_project(proj: &Path) -> Project {
    let mut p = roads_project(proj);
    p.roads.height_solve = HeightSolve::Grid;
    p.save(proj).unwrap();
    p
}

/// One flag per vertex of `heightmap`: the vertex lies within `within_m` of a road of `features`.
fn vertices_near_roads(
    features: &[naves_core::features::Feature],
    heightmap: &Heightmap,
    within_m: f64,
) -> Vec<bool> {
    let size = usize::try_from(heightmap.size).unwrap();
    let cell = f64::from(heightmap.cell_m);
    let mut near = vec![false; heightmap.h.len()];
    let distance = |at: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let squared = dx * dx + dy * dy;
        let t = if squared > 0.0 {
            (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / squared).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (at.0 - (a.0 + t * dx)).hypot(at.1 - (a.1 + t * dy))
    };
    for feature in features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Road { .. }))
    {
        for pair in feature.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let margin = within_m + cell;
            let first_col = (((a.0.min(b.0) - margin) / cell).floor().max(0.0)) as usize;
            let last_col = (((a.0.max(b.0) + margin) / cell).ceil().max(0.0)) as usize;
            let first_row = (((a.1.min(b.1) - margin) / cell).floor().max(0.0)) as usize;
            let last_row = (((a.1.max(b.1) + margin) / cell).ceil().max(0.0)) as usize;
            for row in first_row..=last_row.min(size.saturating_sub(1)) {
                for col in first_col..=last_col.min(size.saturating_sub(1)) {
                    let vertex = row * size + col;
                    if near.get(vertex).copied().unwrap_or(true) {
                        continue;
                    }
                    let at = (col as f64 * cell, row as f64 * cell);
                    if distance(at, a, b) <= within_m
                        && let Some(slot) = near.get_mut(vertex)
                    {
                        *slot = true;
                    }
                }
            }
        }
    }
    near
}

/// The vertices where two terrains differ, as their count and the first three places.
fn differences(a: &Heightmap, b: &Heightmap) -> (usize, Vec<String>) {
    let size = usize::try_from(a.size).unwrap();
    let cell = f64::from(a.cell_m);
    let mut count = 0;
    let mut places = Vec::new();
    for (vertex, (x, y)) in a.h.iter().zip(&b.h).enumerate() {
        if x.to_bits() == y.to_bits() {
            continue;
        }
        count += 1;
        if places.len() < 3 {
            places.push(format!(
                "{:.0},{:.0}: {x} vs {y}",
                (vertex % size) as f64 * cell,
                (vertex / size) as f64 * cell
            ));
        }
    }
    (count, places)
}

#[test]
fn a_grid_build_writes_the_solved_terrain() {
    let (_dir, env, proj) = setup();
    // the reference: today's per-joint solve, the project without `[roads]`
    let joints_project = roads_project(&proj);
    let joints = generate(&proj, &joints_project, &env.tools(), &quiet).unwrap();
    let grid_project = grid_roads_project(&proj);
    let grid = generate(&proj, &grid_project, &env.tools(), &quiet).unwrap();
    assert_eq!(grid.heightmap.h.len(), joints.heightmap.h.len());

    let (moved, places) = differences(&grid.heightmap, &joints.heightmap);
    assert!(moved > 20, "only {moved} vertices differ: {places:?}");

    // outside the corridor of the solve (the road with a margin per side slope) the grid solve leaves the ground as
    // it is: the terrain the roads are fitted on, unchanged
    let near = vertices_near_roads(&grid.features, &grid.heightmap, 60.0);
    let mut wrong = Vec::new();
    for (vertex, (&x, &ground)) in grid.heightmap.h.iter().zip(&grid.base.h).enumerate() {
        if !near.get(vertex).copied().unwrap_or(true) && x.to_bits() != ground.to_bits() {
            wrong.push((vertex, x, ground));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} vertices away from the roads were shaped: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(5)]
    );
    assert!(
        near.iter().any(|&n| !n),
        "no vertex is far enough from the roads"
    );
}

#[test]
fn the_default_build_is_unchanged() {
    let (_dir, env, proj) = setup();
    // without `[roads]`: the default
    let default = roads_project(&proj);
    let as_default = generate(&proj, &default, &env.tools(), &quiet).unwrap();
    // and with the default named
    let mut named = default.clone();
    named.roads.height_solve = HeightSolve::Joints;
    named.save(&proj).unwrap();
    let as_joints = generate(&proj, &named, &env.tools(), &quiet).unwrap();
    let (different, places) = differences(&as_default.heightmap, &as_joints.heightmap);
    assert_eq!(different, 0, "{places:?}");
}

#[test]
fn the_report_names_the_height_solve() {
    let (_dir, env, proj) = setup();
    let p = grid_roads_project(&proj);
    build(&proj, &env.tools(), &quiet).unwrap();
    let report = |proj: &Path| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(proj.join("build/report.json")).unwrap())
            .unwrap()
    };
    let grid = report(&proj);
    assert_eq!(grid["height_solve"], serde_json::json!("grid"), "{grid}");

    let mut joints = p;
    joints.roads.height_solve = HeightSolve::Joints;
    joints.save(&proj).unwrap();
    build(&proj, &env.tools(), &quiet).unwrap();
    let joints = report(&proj);
    assert_eq!(
        joints["height_solve"],
        serde_json::json!("joints"),
        "{joints}"
    );
}

// ---- placed models of any archive ----

const HOUSE: &str = "dz\\structures\\residential\\houses\\house.p3d";

/// The property `autocenter = 0`, which counts only in the Geometry LOD.
fn autocenter_property() -> Tagg {
    let mut data = vec![0u8; 128];
    data[..10].copy_from_slice(b"autocenter");
    data[64] = b'0';
    Tagg::new(1, "#Property#", data)
}

/// An MLOD box from `min` to `max` (its bounding centre is the middle), with `autocenter=0` when asked.
fn mlod_box(min: [f32; 3], max: [f32; 3], autocenter_off: bool) -> Vec<u8> {
    let mut lod = LOD::new(1.0);
    for corner in 0..8_u32 {
        let mut point = Point::new();
        let pick = |axis: usize| {
            if corner & (1 << axis) == 0 {
                min[axis]
            } else {
                max[axis]
            }
        };
        point.coords = (pick(0), pick(1), pick(2));
        lod.points.push(point);
    }
    lod.face_normals = vec![(0.0, 1.0, 0.0)];
    let mut face = Face::new();
    for index in [0, 1, 2] {
        let mut vertex = Vertex::new();
        vertex.point_index = index;
        face.vertices.push(vertex);
    }
    lod.faces = vec![face];
    let mut p3d = P3D::new(0x101);
    p3d.lods = vec![lod];
    if autocenter_off {
        let mut geometry = LOD::new(1.0e13);
        geometry.points.clone_from(&p3d.lods[0].points);
        geometry.taggs.push(autocenter_property());
        p3d.lods.push(geometry);
    }
    let mut bytes = Vec::new();
    p3d.write(&mut bytes).unwrap();
    bytes
}

/// The box of the house: its bounding centre is (5, 3, -6).
fn house() -> Vec<u8> {
    mlod_box([4.0, 1.0, -9.0], [6.0, 5.0, -3.0], false)
}

/// Packs `files` into an archive of the fake client install.
fn client_archive(env: &FakeEnv, name: &str, prefix: &str, files: &[(&str, Vec<u8>)]) {
    let client = env.steam.join("steamapps/common/DayZ");
    pbo_pack::pack(&client, &format!("Addons/{name}.pbo"), prefix, files);
}

fn house_archive(env: &FakeEnv) {
    client_archive(
        env,
        "structures_residential",
        "DZ\\structures\\residential",
        &[("Houses/House.p3d", house()), ("Houses/Other.p3d", house())],
    );
}

/// A model to place at a point in map metres.
struct Place<'a> {
    model: &'a str,
    at: (f64, f64),
    yaw_deg: f64,
    scale: f64,
    height: HeightMode,
}

impl<'a> Place<'a> {
    fn at(model: &'a str, at: (f64, f64)) -> Self {
        Self {
            model,
            at,
            yaw_deg: 0.0,
            scale: 1.0,
            height: HeightMode::Ground,
        }
    }
}

fn place(proj: &Path, p: &Project, models: &[Place]) {
    let frame = MapGeo::new(p).unwrap();
    let mut edits = ObjectEdits::default();
    for model in models {
        edits
            .add_model(NewModel {
                model: model.model.to_string(),
                at: frame.to_geo(model.at.0, model.at.1).unwrap(),
                yaw_deg: model.yaw_deg,
                pitch_deg: 0.0,
                roll_deg: 0.0,
                scale: model.scale,
                height: model.height,
                earthwork: None,
                by: By::default(),
            })
            .unwrap();
    }
    edits.save(proj).unwrap();
}

/// A proton that records the models below `P:` in `<fake root>/models-on-p.txt` while it "binarizes" and exits
/// with `code`.
fn recording_proton(env: &FakeEnv, code: u8) -> PathBuf {
    let list = env.root.join("models-on-p.txt");
    env.replace_proton(&format!(
        r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
find . -name '*.p3d' | LC_ALL=C sort > "{}"
for d in naves/worlds/*/; do w="$(basename "$d")"; printf 'OPRW\040\000\000\000' > "$sandbox/out/$w.wrp"; done
echo "Road 0 dirs: 0" > "$sandbox/binarize.log"
exit {code}"#,
        list.display()
    ))
    .unwrap();
    list
}

/// Every `.p3d` below the staging `P:` drive of `proj`.
fn models_on_p(proj: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![proj.join("build/staging/P")];
    while let Some(folder) = folders.pop() {
        // a build that stops early has no drive
        for entry in std::fs::read_dir(folder).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "p3d") {
                found.push(path);
            }
        }
    }
    found
}

/// The transforms of the staged world, by model, in the order of the file.
fn staged_transforms(proj: &Path, model: &str) -> Vec<[f32; 12]> {
    let bytes = std::fs::read(proj.join("build/staging/P/naves/worlds/test/test.wrp")).unwrap();
    EditableWorld::read(&mut bytes.as_slice())
        .unwrap()
        .objects
        .iter()
        .filter(|o| o.model == model)
        .map(|o| o.transform)
        .collect()
}

#[test]
fn a_placed_model_of_another_archive_is_on_the_p_drive() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    house_archive(&env);
    place(&proj, &p, &[Place::at(HOUSE, (375.0, 375.0))]);
    let list = recording_proton(&env, 0);
    build(&proj, &env.tools(), &quiet).unwrap();
    assert_eq!(
        std::fs::read_to_string(list).unwrap(),
        "./dz/structures/residential/houses/house.p3d\n"
    );
}

#[test]
fn only_the_used_models_are_written() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    house_archive(&env);
    // twice the same model: one file, and the other model of the archive stays where it is
    place(
        &proj,
        &p,
        &[
            Place::at(HOUSE, (300.0, 300.0)),
            Place::at(HOUSE, (400.0, 400.0)),
        ],
    );
    let list = recording_proton(&env, 0);
    build(&proj, &env.tools(), &quiet).unwrap();
    let written = std::fs::read_to_string(list).unwrap();
    assert_eq!(written.lines().count(), 1, "{written}");
    assert!(!written.contains("other"), "{written}");
}

#[test]
fn the_models_are_removed_after_binarize() {
    for code in [0, 1] {
        let (_dir, env, proj) = setup();
        let p = project(&proj, INSIDE);
        house_archive(&env);
        place(&proj, &p, &[Place::at(HOUSE, (375.0, 375.0))]);
        let list = recording_proton(&env, code);
        let built = build(&proj, &env.tools(), &quiet);
        assert_eq!(built.is_err(), code == 1, "{built:?}");
        assert!(
            std::fs::read_to_string(list).unwrap().contains("house.p3d"),
            "it was there while binarize ran"
        );
        assert_eq!(models_on_p(&proj), Vec::<PathBuf>::new());
        assert!(
            proj.join("build/staging/P/naves/worlds/test/test.wrp")
                .is_file(),
            "the world's own files stay"
        );
    }
}

#[test]
fn a_model_that_no_archive_holds_fails_with_its_name() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    house_archive(&env);
    let missing = "dz\\structures\\residential\\houses\\lost.p3d";
    place(&proj, &p, &[Place::at(missing, (375.0, 375.0))]);
    let list = recording_proton(&env, 0);
    let error = build(&proj, &env.tools(), &quiet).unwrap_err();
    let text = error.to_string();
    assert!(text.contains(missing) && text.contains("mod"), "{text}");
    assert!(!list.exists(), "binarize did not run");
    assert_eq!(models_on_p(&proj), Vec::<PathBuf>::new());
}

#[test]
fn a_mod_model_below_its_own_prefix_is_written_and_removed() {
    let (dir, env, _proj) = setup();
    house_archive(&env);
    let tent = dir.path().join("mods/tent");
    pbo_pack::pack(
        &tent,
        "addons/content.pbo",
        "TentMod",
        &[("Models/Tent.p3d", house())],
    );
    let mods = [ResolvedMod {
        workshop_id: Some(7),
        name: "Tent".to_string(),
        dir: tent,
    }];
    let drive = dir.path().join("P");
    // the world's own files, which stay
    let own = drive.join("naves/worlds/test/config.cpp");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "world").unwrap();
    let client = env.steam.join("steamapps/common/DayZ");
    let (staged, _) = StagedModels::write(&drive, ["tentmod\\models\\tent.p3d"], || {
        GameFiles::open(&client, &mods)
    })
    .unwrap();
    assert!(drive.join("tentmod/models/tent.p3d").is_file());
    staged.remove().unwrap();
    assert!(!drive.join("tentmod").exists(), "the folders go too");
    assert_eq!(std::fs::read_to_string(own).unwrap(), "world");
}

#[test]
fn an_unsafe_model_path_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let drive = dir.path().join("P");
    for path in [
        "dz\\..\\..\\evil.p3d",
        "\\dz\\evil.p3d",
        "c:\\evil.p3d",
        "dz\\\\evil.p3d",
        "",
    ] {
        let found = StagedModels::write(&drive, [path], || panic!("no archive is opened"));
        assert!(
            matches!(found, Err(ModelError::UnsafePath { .. })),
            "{path}"
        );
    }
    assert!(!drive.exists());
}

#[test]
fn a_world_with_only_a_house_needs_no_road_network() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    house_archive(&env);
    place(&proj, &p, &[Place::at(HOUSE, (375.0, 375.0))]);
    // the fake of the game logs "Road 2 dirs: 0" when the road models are not on P:
    build(&proj, &env.tools(), &quiet).unwrap();
    let config =
        std::fs::read_to_string(proj.join("build/staging/P/naves/worlds/test/config.cpp")).unwrap();
    assert!(!config.contains("DZ_Structures_Roads"), "{config}");
}

#[test]
fn a_build_without_such_a_model_reads_no_file_index() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    let piece = naves_core::catalog::testing::synthetic_models()
        .into_keys()
        .find(|path| path.contains("\\roads\\parts\\asf"))
        .unwrap();
    place(&proj, &p, &[Place::at(&piece, (375.0, 375.0))]);
    let mut tools = env.tools();
    // reading the file index of a folder that is not there would fail
    tools.binarize.dayz = env.root.join("no-client");
    build(&proj, &tools, &quiet).unwrap();
}

#[test]
fn a_placed_house_stands_with_its_zero_on_the_ground() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    house_archive(&env);
    client_archive(
        &env,
        "structures_marks",
        "DZ\\structures\\marks",
        &[(
            "zero.p3d",
            mlod_box([4.0, 1.0, -9.0], [6.0, 5.0, -3.0], true),
        )],
    );
    // a model whose zero is its centre stands next to it, at the same point: its y is the ground there
    let mark = "dz\\structures\\marks\\zero.p3d";
    let at = (375.0, 375.0);
    let mut house = Place::at(HOUSE, at);
    (house.yaw_deg, house.scale) = (30.0, 2.0);
    let mut raised = Place::at(HOUSE, at);
    raised.height = HeightMode::Offset(2.0);
    place(&proj, &p, &[Place::at(mark, at), house, raised]);
    build(&proj, &env.tools(), &quiet).unwrap();

    let ground = staged_transforms(&proj, mark)[0];
    let [x, y, z] = [ground[9], ground[10], ground[11]];
    assert!((x - 375.0).abs() < 0.01 && (z - 375.0).abs() < 0.01);
    let found = staged_transforms(&proj, HOUSE);
    let (sin, cos) = 30.0_f32.to_radians().sin_cos();
    // the author's zero is `centre` below the position: (5, 3, -6), turned and scaled by 2
    let expected = [
        x + 2.0 * (5.0 * cos - 6.0 * sin),
        y + 2.0 * 3.0,
        z + 2.0 * (-6.0 * cos - 5.0 * sin),
    ];
    for (got, want) in found[0][9..].iter().zip(expected) {
        assert!(
            (got - want).abs() < 0.01,
            "{:?} != {expected:?}",
            &found[0][9..]
        );
    }
    // the offset of 2 m, times the height multiplier of the project, on top
    let up = 2.0 * p.scale.height as f32;
    assert!(
        (found[1][10] - (y + up + 3.0)).abs() < 0.01,
        "{:?}",
        found[1]
    );
}

#[test]
fn a_road_part_placed_by_hand_keeps_its_position() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    let piece = naves_core::catalog::testing::synthetic_models()
        .into_keys()
        .find(|path| path.contains("\\roads\\parts\\asf"))
        .unwrap();
    place(&proj, &p, &[Place::at(&piece, (375.0, 375.0))]);
    build(&proj, &env.tools(), &quiet).unwrap();
    let found = staged_transforms(&proj, &piece)[0];
    assert!(
        (found[9] - 375.0).abs() < 0.01 && (found[11] - 375.0).abs() < 0.01,
        "{found:?}"
    );
}

#[test]
fn a_grey_road_piece_placed_by_hand_lies_like_the_brown_one() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    // an arc: its middle is beside its author's zero in both directions
    let grey = catalog
        .grey()
        .iter()
        .find(|p| p.model.ends_with("_30 25.p3d"))
        .unwrap();
    let brown = catalog.brown_twin(grey).unwrap();
    let at = (375.0, 375.0);
    let mut placed = [Place::at(&grey.model, at), Place::at(&brown.model, at)];
    for one in &mut placed {
        one.yaw_deg = 30.0;
    }
    place(&proj, &p, &placed);
    build(&proj, &env.tools(), &quiet).unwrap();
    let grey_at = staged_transforms(&proj, &grey.model)[0];
    let brown_at = staged_transforms(&proj, &brown.model)[0];
    assert!(kept::same(grey_at, brown_at), "{grey_at:?} {brown_at:?}");
    assert!(
        (grey_at[9] - 375.0).abs() < 0.01 && (grey_at[11] - 375.0).abs() < 0.01,
        "its middle is at the point: {grey_at:?}"
    );
}

#[test]
fn a_world_with_grey_road_pieces_requires_the_addon_of_their_archive() {
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let grey = &catalog.grey()[0];
    let requires = |piece: &str| {
        // the archive of the fake install has no config that would name the addon
        let (_dir, env, proj) = setup();
        let p = project(&proj, INSIDE);
        place(&proj, &p, &[Place::at(piece, (375.0, 375.0))]);
        build(&proj, &env.tools(), &quiet).unwrap();
        let addons = required_addons_of(&proj);
        assert!(addons.contains(&"DZ_Structures_Roads".to_string()));
        addons.contains(&"DZ_Structures_Sakhal".to_string())
    };
    assert!(requires(&grey.model));
    assert!(!requires(&catalog.brown_twin(grey).unwrap().model));
}

#[test]
fn a_world_with_only_a_placed_road_piece_has_to_get_a_road_network() {
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let grey = &catalog.grey()[0];
    for piece in [&catalog.brown_twin(grey).unwrap().model, &grey.model] {
        let (_dir, env, proj) = setup();
        let p = project(&proj, INSIDE);
        place(&proj, &p, &[Place::at(piece, (375.0, 375.0))]);
        // binarize finds no road in the world
        recording_proton(&env, 0);
        let result = build(&proj, &env.tools(), &quiet);
        assert!(
            matches!(result, Err(BuildError::NoRoadNetwork { .. })),
            "{piece}: {result:?}"
        );
    }
}

/// Writes a damaged model over the grey piece named `name` in the server's archive.
fn damage_grey_piece(env: &FakeEnv, name: &str) -> String {
    let file = env
        .root
        .join("pbo-trees/structures_sakhal/roads/parts")
        .join(name);
    assert!(file.is_file(), "{}", file.display());
    std::fs::write(&file, b"ODOL damaged").unwrap();
    env.repack().unwrap();
    format!("{}{name}", naves_core::catalog::SAKHAL_PARTS_PREFIX).to_lowercase()
}

#[test]
fn a_damaged_grey_piece_stops_only_the_build_that_places_it() {
    let (_dir, env, proj) = setup();
    let p = roads_project(&proj);
    let damaged = damage_grey_piece(&env, "Asf3sakhal_25.p3d");
    // the small streets are off, and nothing uses the piece
    let mark = |out: &naves_export::generate::Generated| {
        out.warnings
            .iter()
            .filter(|w| w.contains("asf3sakhal"))
            .count()
    };
    let other = naves_core::catalog::testing::synthetic_catalog().grey()[0]
        .model
        .clone();
    assert_ne!(other, damaged);
    place(&proj, &p, &[Place::at(&other, (375.0, 375.0))]);
    let out = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
    assert_eq!(mark(&out), 0, "{:?}", out.warnings);
    build(&proj, &env.tools(), &quiet).unwrap();
    // the user placed it: it is reported, and the build cannot use it, like any other model
    place(&proj, &p, &[Place::at(&damaged, (375.0, 375.0))]);
    let out = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
    assert_eq!(mark(&out), 1, "{:?}", out.warnings);
    let error = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(error.to_string().contains("asf3sakhal_25"), "{error}");
}

#[test]
fn a_missing_grey_piece_is_told_to_the_build_that_places_it() {
    let (_dir, env, proj) = setup();
    let p = roads_project(&proj);
    let parts = env.root.join("pbo-trees/structures_sakhal/roads/parts");
    std::fs::remove_file(parts.join("Asf3sakhal_12.p3d")).unwrap();
    env.repack().unwrap();
    // it is told as what it is to the user: the piece they placed is not there, not what grey roads do without it
    let missing = |out: &naves_export::generate::Generated| {
        let told = "asf3sakhal_12.p3d, which you placed by hand, is missing in the game's archive";
        assert!(
            !out.warnings.iter().any(|w| w.contains("grey roads")),
            "{:?}",
            out.warnings
        );
        out.warnings.iter().filter(|w| w.contains(told)).count()
    };
    let grey = |name: &str| format!("{}{name}", naves_core::catalog::SAKHAL_PARTS_PREFIX);
    // the small streets are off: another grey piece, and the brown one of the shape, are no concern of the set
    let brown = format!("{}asf3_12.p3d", naves_core::catalog::PARTS_PREFIX);
    for (model, wanted) in [
        (grey("asf3sakhal_25.p3d"), 0),
        (brown, 0),
        (grey("asf3sakhal_12.p3d"), 1),
        (grey("Asf3Sakhal_12.p3d"), 1),
    ] {
        place(&proj, &p, &[Place::at(&model, (375.0, 375.0))]);
        let out = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
        assert_eq!(missing(&out), wanted, "{model}: {:?}", out.warnings);
    }
}

#[test]
fn road_catalogue_parts_keep_their_position_and_a_placed_pipe_does_not() {
    let (_dir, env, proj) = setup();
    let p = roads_project(&proj);
    let catalog = naves_core::catalog::testing::synthetic_catalog();
    let pipe = catalog.pipe().unwrap().model.clone();
    let piece = catalog
        .pieces(naves_core::catalog::Family::Grav)
        .first()
        .unwrap()
        .model
        .clone();
    let kept = [
        piece,
        catalog.junctions().next().unwrap().model.clone(),
        catalog.bridges().first().unwrap().model.clone(),
        catalog.panels().first().unwrap().model.clone(),
    ];
    // a generated piece that the user replaces by the pipe
    let built = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
    let replaced = built.objects.first().unwrap();
    let frame = read_source(&proj, &p).unwrap().frame;
    let at = frame.to_geo(replaced.x, replaced.y).unwrap();
    let mut places: Vec<Place> = kept
        .iter()
        .zip([100.0, 140.0, 180.0, 220.0])
        .map(|(model, x)| Place::at(model, (x, 100.0)))
        .collect();
    places.push(Place::at(&pipe, (260.0, 100.0)));
    place(&proj, &p, &places);
    let mut edits = ObjectEdits::load(&proj).unwrap();
    edits
        .set_object_edit(NewObjectEdit {
            object: replaced.id.clone().unwrap(),
            generated_model: replaced.model.clone(),
            generated_at: at,
            generated_yaw_deg: replaced.yaw.to_degrees(),
            edit: ObjectAction::Replaced {
                model: pipe.clone(),
            },
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();
    build(&proj, &env.tools(), &quiet).unwrap();
    let generated = generate(&proj, &p, &env.tools(), &|_| {}).unwrap();
    let world = kept::staged(&proj);
    let mut shifted = 0;
    for ((object, height), (model, found)) in
        generated.objects.iter().zip(&generated.heights).zip(&world)
    {
        assert_eq!(model, &object.model);
        let mut expected = piece_transform(object, *height);
        // the pipe the user chose stands with its zero there
        if *model == pipe {
            expected = kept::to_centre(expected, SYNTHETIC_CENTRE);
            shifted += 1;
        }
        assert!(
            kept::same(*found, expected),
            "{model}: {found:?} {expected:?}"
        );
    }
    assert_eq!(shifted, 2);
    for model in &kept {
        assert!(
            generated
                .objects
                .iter()
                .any(|o| o.id.is_none() && &o.model == model)
        );
    }
}

#[test]
fn the_bounding_centre_is_the_middle_of_all_lods_or_zero() {
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
    assert!(close(bounding_centre(&house()).unwrap(), [5.0, 3.0, -6.0]));
    let off = mlod_box([4.0, 1.0, -9.0], [6.0, 5.0, -3.0], true);
    assert!(close(bounding_centre(&off).unwrap(), [0.0; 3]));
    // a memory point far off counts too, as binarize counts it
    let mut with_memory = P3D::read(&mut house().as_slice()).unwrap();
    let mut memory = LOD::new(1.0e15);
    let mut point = Point::new();
    point.coords = (30.0, 20.0, 10.0);
    memory.points.push(point);
    with_memory.lods.push(memory);
    let mut bytes = Vec::new();
    with_memory.write(&mut bytes).unwrap();
    assert!(close(bounding_centre(&bytes).unwrap(), [17.0, 10.5, 0.5]));
    // binarize leaves an Edit LOD out, and an `autocenter` that is not in the Geometry LOD
    let mut with_edit = P3D::read(&mut house().as_slice()).unwrap();
    with_edit.lods[0].taggs.push(autocenter_property());
    let mut edit = LOD::new(20_000.0);
    edit.points.clone_from(&with_memory.lods[1].points);
    with_edit.lods.push(edit);
    let mut bytes = Vec::new();
    with_edit.write(&mut bytes).unwrap();
    assert!(close(bounding_centre(&bytes).unwrap(), [5.0, 3.0, -6.0]));
    let binarized =
        naves_formats::odol::synthetic::boxed_model_bytes([-1.0; 3], [1.0; 3], [5.0, 3.0, -6.0]);
    assert!(close(
        bounding_centre(&binarized).unwrap(),
        [5.0, 3.0, -6.0]
    ));
    assert!(bounding_centre(b"not a model").is_err());
    // a damaged model must not write a position out of the world
    for centre in [
        [1.0e38, 0.0, 0.0],
        [0.0, f32::NAN, 0.0],
        [0.0, 0.0, -1001.0],
    ] {
        let damaged =
            naves_formats::odol::synthetic::boxed_model_bytes([-1.0; 3], [1.0; 3], centre);
        assert!(bounding_centre(&damaged).is_err(), "{centre:?}");
    }
    let far = mlod_box([1.0e38; 3], [2.0e38; 3], false);
    assert!(bounding_centre(&far).is_err());
}

/// What a default project (no mods, no placed model) builds, hashed before the build declared its mods. The hashes may
/// be pinned again only for a change that is meant to alter a default build (the generated config, the world, a
/// texture, the packing or an update of dayzmake-core), with two runs that give the same bytes; never to make a
/// change of the mods' handling pass.
#[test]
fn the_default_build_without_mods_is_unchanged() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    let mut tools = env.tools();
    // reading the game's files or configs of a folder that is not there would fail or warn
    tools.binarize.dayz = env.root.join("no-client");
    build(&proj, &tools, &quiet).unwrap();
    let config = std::fs::read(proj.join("build/staging/P/naves/worlds/test/config.cpp")).unwrap();
    let pbo = std::fs::read(proj.join("build/@naves_test/addons/naves_test.pbo")).unwrap();
    assert_eq!(
        (fnv(&config), fnv(&pbo)),
        (3_654_839_141_699_787_688, 17_803_473_348_369_061_968)
    );
    assert!(!proj.join("build/mods.json").exists());
    assert!(
        !tools.cache_dir.join("catalog").exists(),
        "no catalog is read"
    );
}

/// The Workshop content folder of the fake Steam, which also gets the manifest that makes it the client's.
fn workshop_content(env: &FakeEnv) -> PathBuf {
    let steamapps = env.steam.join("steamapps");
    std::fs::write(
        steamapps.join("appmanifest_221100.acf"),
        "\"AppState\" {}\n",
    )
    .unwrap();
    let content = steamapps.join("workshop/content/221100");
    std::fs::create_dir_all(&content).unwrap();
    content
}

/// A Workshop mod with one model and the `CfgPatches` class `patches`, in the content folder of the fake Steam.
fn workshop_mod(env: &FakeEnv, id: u64, model: &str, patches: &str) {
    let dir = workshop_content(env).join(id.to_string());
    let config =
        format!("class CfgPatches {{ class {patches} {{ requiredAddons[] = {{}}; }}; }};\n");
    pbo_pack::pack(
        &dir,
        "addons/content.pbo",
        &format!("{patches}_data"),
        &[
            (&format!("models/{model}.p3d"), house()),
            ("config.cpp", config.into_bytes()),
        ],
    );
}

const TENT: &str = "tentmod_data\\models\\tent.p3d";

fn workshop(id: u64, name: &str) -> ModRef {
    ModRef {
        workshop_id: Some(id),
        name: name.to_string(),
        folder: None,
    }
}

/// The house archive of the game with a config, so that it has a `CfgPatches` class.
fn house_archive_with_patches(env: &FakeEnv) {
    client_archive(
        env,
        "structures_residential",
        "DZ\\structures\\residential",
        &[
            ("Houses/House.p3d", house()),
            (
                "config.cpp",
                b"class CfgPatches { class DZ_Structures_Residential { requiredAddons[] = {}; }; };\n"
                    .to_vec(),
            ),
        ],
    );
}

fn required_addons_of(proj: &Path) -> Vec<String> {
    let config =
        std::fs::read_to_string(proj.join("build/staging/P/naves/worlds/test/config.cpp")).unwrap();
    let line = config
        .lines()
        .find_map(|l| l.trim().strip_prefix("requiredAddons[] = {"))
        .unwrap();
    line.trim_end_matches("};")
        .split(", ")
        .map(|name| name.trim_matches('"').to_string())
        .collect()
}

fn mods_json(proj: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(proj.join("build/mods.json")).unwrap()).unwrap()
}

#[test]
fn required_addons_include_the_used_mods_patches() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    house_archive_with_patches(&env);
    workshop_mod(&env, 7, "tent", "TentMod");
    workshop_mod(&env, 8, "crate", "CrateMod");
    p.mods = vec![workshop(8, "Crate"), workshop(7, "Tent")];
    p.save(&proj).unwrap();
    place(
        &proj,
        &p,
        &[
            Place::at(TENT, (375.0, 375.0)),
            Place::at(HOUSE, (400.0, 400.0)),
        ],
    );
    build(&proj, &env.tools(), &quiet).unwrap();

    let addons = required_addons_of(&proj);
    let own = addons.len() - 2;
    // the addons of every world first, sorted, then the ones of the models in load order; the unused mod none
    assert_eq!(&addons[own..], ["dz_structures_residential", "tentmod"]);
    assert!(addons[..own].is_sorted(), "{addons:?}");
    assert!(addons.contains(&"DZ_Data".to_string()), "{addons:?}");
}

#[test]
fn the_build_lists_the_mods_players_need() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    workshop_mod(&env, 7, "tent", "TentMod");
    p.mods = vec![workshop(7, "Tent")];
    p.save(&proj).unwrap();
    place(&proj, &p, &[Place::at(TENT, (375.0, 375.0))]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();

    assert_eq!(
        mods_json(&proj),
        serde_json::json!({"mods": [{"workshop_id": 7, "name": "Tent"}], "notes": []})
    );
    assert_eq!(out.mods, ["players need the mod Tent (Workshop 7)"]);

    // without mods the list of an earlier build goes
    p.mods.clear();
    p.save(&proj).unwrap();
    place(&proj, &p, &[]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(!proj.join("build/mods.json").exists());
    assert_eq!(out.mods, Vec::<String>::new());
}

#[test]
fn an_unused_chosen_mod_is_a_note() {
    let (dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    workshop_mod(&env, 7, "tent", "TentMod");
    // a mod that is still being downloaded: no PBO
    std::fs::create_dir_all(workshop_content(&env).join("9/addons")).unwrap();
    p.mods = vec![
        workshop(7, "Tent"),
        workshop(99, "Castle"),
        workshop(9, "Half"),
    ];
    p.save(&proj).unwrap();
    let out = build(&proj, &env.tools(), &quiet).unwrap();

    let notes = serde_json::json!([
        "the mod Tent (Workshop 7) is chosen but no model of it is used",
        "the mod Castle (Workshop 99) is chosen but no model of it is used; it is missing: not subscribed or downloaded",
        "the mod Half (Workshop 9) is chosen but no model of it is used; no PBO in its addons folder",
    ]);
    assert_eq!(
        mods_json(&proj),
        serde_json::json!({"mods": [], "notes": notes})
    );
    assert_eq!(out.mods.len(), 3, "{:?}", out.mods);
    assert!(!required_addons_of(&proj).contains(&"tentmod".to_string()));
    let text = std::fs::read_to_string(proj.join("build/mods.json")).unwrap();
    assert!(!text.contains(dir.path().to_str().unwrap()), "{text}");
}

#[test]
fn a_build_using_a_missing_mod_fails_with_its_name() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    std::fs::create_dir_all(workshop_content(&env).join("9/addons")).unwrap();
    p.mods = vec![workshop(99, "Castle"), workshop(9, "Half")];
    p.save(&proj).unwrap();
    place(&proj, &p, &[Place::at(TENT, (375.0, 375.0))]);
    let list = recording_proton(&env, 0);
    let steps = RefCell::new(Vec::new());
    let error = build(&proj, &env.tools(), &|line| {
        steps.borrow_mut().push(line.to_string());
    })
    .unwrap_err();

    let BuildError::MissingMod { model, mods } = &error else {
        panic!("{error}");
    };
    assert_eq!(model, TENT);
    assert_eq!(
        mods.iter()
            .map(|m| (m.name.as_str(), m.workshop_id))
            .collect::<Vec<_>>(),
        [("Castle", Some(99)), ("Half", Some(9))]
    );
    let text = error.to_string();
    for part in [
        "Castle",
        "Half",
        "no PBO",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=99",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!list.exists(), "binarize did not run");
    assert!(
        !steps.borrow().iter().any(|s| s.contains("Painting")),
        "before the long steps: {:?}",
        steps.borrow()
    );
}

#[test]
fn a_model_missed_only_when_it_is_staged_names_the_missing_mod_too() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    p.mods = vec![workshop(99, "Castle")];
    p.save(&proj).unwrap();
    // in a folder of the road catalog, which the early check leaves to the staging
    place(
        &proj,
        &p,
        &[Place::at("dz\\structures\\roads\\gone.p3d", (375.0, 375.0))],
    );
    let error = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(
        matches!(&error, BuildError::MissingMod { mods, .. } if mods[0].name == "Castle"),
        "{error}"
    );
}

#[test]
fn a_placed_plant_of_our_own_needs_no_mod() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    p.mods = vec![workshop(99, "Castle")];
    p.save(&proj).unwrap();
    let plant = naves_export::plant_library::LIBRARY[0].path.to_uppercase();
    place(&proj, &p, &[Place::at(&plant, (375.0, 375.0))]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(out.mod_dir.join("addons/naves_plants.pbo").is_file());
}

/// A chosen mod that is a world of Náves itself has our plants too; the build takes and ships its own.
#[test]
fn a_mod_with_our_plants_is_not_needed_for_them() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    pbo_pack::pack(
        &workshop_content(&env).join("7"),
        "addons/naves_plants.pbo",
        naves_export::plant_library::LIBRARY_PREFIX,
        &[
            ("pinus_mugo/b_pinusmugo_flat.p3d", house()),
            (
                "config.cpp",
                b"class CfgPatches { class OtherWorld { requiredAddons[] = {}; }; };\n".to_vec(),
            ),
        ],
    );
    p.mods = vec![workshop(7, "World")];
    p.save(&proj).unwrap();
    let plant = "naves\\plants\\pinus_mugo\\b_pinusmugo_flat.p3d";
    place(&proj, &p, &[Place::at(plant, (375.0, 375.0))]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(out.mod_dir.join("addons/naves_plants.pbo").is_file());
    let addons = required_addons_of(&proj);
    assert!(addons.contains(&"Naves_Plants".to_string()), "{addons:?}");
    assert!(!addons.contains(&"otherworld".to_string()), "{addons:?}");
    assert_eq!(mods_json(&proj)["mods"], serde_json::json!([]));
}

#[test]
fn a_mod_without_cfg_patches_is_a_warning() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    let mod_dir = workshop_content(&env).join("7");
    pbo_pack::pack(
        &mod_dir,
        "addons/content.pbo",
        "tentmod_data",
        &[("models/tent.p3d", house())],
    );
    p.mods = vec![workshop(7, "Tent")];
    p.save(&proj).unwrap();
    place(&proj, &p, &[Place::at(TENT, (375.0, 375.0))]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("Tent") && w.contains("no CfgPatches")),
        "{:?}",
        out.warnings
    );
    assert_eq!(out.mods, ["players need the mod Tent (Workshop 7)"]);
}

#[test]
fn hand_placed_models_of_archives_that_are_unpacked_whole_are_declared() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    let tools = env.tools();
    for (archive, prefix, class) in [
        (
            "structures_industrial",
            "DZ\\structures\\industrial",
            "DZ_Structures_Industrial",
        ),
        ("plants", "DZ\\plants", "DZ_Plants_Hand"),
    ] {
        let config =
            format!("class CfgPatches {{ class {class} {{ requiredAddons[] = {{}}; }}; }};\n");
        let files = [("thing.p3d", house()), ("config.cpp", config.into_bytes())];
        client_archive(&env, archive, prefix, &files);
        // binarize unpacks these from the server
        pbo_pack::pack(
            &tools.dayz_server,
            &format!("addons/{archive}.pbo"),
            prefix,
            &files,
        );
    }
    place(
        &proj,
        &p,
        &[
            Place::at("dz\\structures\\industrial\\thing.p3d", (375.0, 375.0)),
            Place::at("dz\\plants\\thing.p3d", (400.0, 400.0)),
        ],
    );
    build(&proj, &tools, &quiet).unwrap();
    let addons = required_addons_of(&proj);
    for class in ["dz_structures_industrial", "dz_plants_hand"] {
        assert!(addons.contains(&class.to_string()), "{class}: {addons:?}");
    }
}

#[test]
fn an_entry_that_is_not_built_needs_no_mod() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    p.mods = vec![workshop(99, "Castle")];
    p.save(&proj).unwrap();
    // outside the map: kept in the file, not built
    place(&proj, &p, &[Place::at(TENT, (-500.0, 375.0))]);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    assert!(
        out.mods.iter().any(|line| line.contains("Castle")),
        "{:?}",
        out.mods
    );
}

#[test]
fn an_unreadable_archive_of_a_mod_is_in_the_error() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    workshop_mod(&env, 7, "tent", "TentMod");
    // the archive with the tent is damaged, another one is fine
    let addons = workshop_content(&env).join("7/addons");
    std::fs::rename(addons.join("content.pbo"), addons.join("fine.pbo")).unwrap();
    std::fs::write(addons.join("broken.pbo"), b"damaged").unwrap();
    p.mods = vec![workshop(7, "Tent")];
    p.save(&proj).unwrap();
    for model in [
        "tentmod_data\\models\\other.p3d",
        "dz\\structures\\roads\\gone.p3d",
    ] {
        place(&proj, &p, &[Place::at(model, (375.0, 375.0))]);
        let error = build(&proj, &env.tools(), &quiet).unwrap_err().to_string();
        for part in [model, "Tent (Workshop 7)", "broken.pbo"] {
            assert!(error.contains(part), "{part}: {error}");
        }
    }
}

#[test]
fn class_names_that_are_not_declared_are_told() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    let long = "x".repeat(200);
    let classes = (0..1002).fold(String::new(), |mut all, n| {
        let _ = writeln!(all, "class c{n:04} {{ requiredAddons[] = {{}}; }};");
        all
    });
    let many = format!("class CfgPatches {{\n{classes}}};\n");
    let refused = format!("class CfgPatches {{ class {long} {{ requiredAddons[] = {{}}; }}; }};\n");
    for (id, model, config) in [(7, "many", many), (8, "long", refused)] {
        pbo_pack::pack(
            &workshop_content(&env).join(id.to_string()),
            "addons/content.pbo",
            &format!("{model}_data"),
            &[("m.p3d", house()), ("config.cpp", config.into_bytes())],
        );
    }
    p.mods = vec![workshop(7, "Many"), workshop(8, "Long")];
    p.save(&proj).unwrap();
    place(
        &proj,
        &p,
        &[
            Place::at("many_data\\m.p3d", (375.0, 375.0)),
            Place::at("long_data\\m.p3d", (400.0, 400.0)),
        ],
    );
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let text = out.warnings.join("\n");
    assert!(text.contains("2 CfgPatches classes"), "{text}");
    assert!(
        text.contains("the mod Long (Workshop 8): content.pbo")
            || text.contains("the mod Long (Workshop 8): addons/content.pbo"),
        "{text}"
    );
    assert!(!text.contains("has no CfgPatches"), "{text}");
}

#[test]
fn a_model_nobody_has_stops_a_build_with_mods_before_the_long_steps() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    workshop_mod(&env, 7, "tent", "TentMod");
    p.mods = vec![workshop(7, "Tent")];
    p.save(&proj).unwrap();
    let nobody = "dz\\nobody\\gone.p3d";
    place(&proj, &p, &[Place::at(nobody, (375.0, 375.0))]);
    let steps = RefCell::new(Vec::new());
    let error = build(&proj, &env.tools(), &|line| {
        steps.borrow_mut().push(line.to_string());
    })
    .unwrap_err();
    assert!(
        matches!(&error, BuildError::Model(ModelError::NotFound { model }) if model == nobody),
        "{error}"
    );
    assert_eq!(*steps.borrow(), ["Loading the project"]);
}

#[test]
fn a_pole_that_only_the_server_could_have_is_left_to_the_staging() {
    let (_dir, env, proj) = setup();
    let mut p = project(&proj, INSIDE);
    workshop_mod(&env, 7, "tent", "TentMod");
    p.mods = vec![workshop(7, "Tent")];
    p.save(&proj).unwrap();
    let pole = "dz\\structures_bliss\\industrial\\power\\gone.p3d";
    place(&proj, &p, &[Place::at(pole, (375.0, 375.0))]);
    let steps = RefCell::new(0_u32);
    build(&proj, &env.tools(), &|_| *steps.borrow_mut() += 1).unwrap_err();
    assert!(*steps.borrow() > 1, "stopped before the generation");
}

/// The dwarf pines looked right when the game had them sunk with their middle: since plants stand with their zero on
/// the ground, the belt sinks them that much itself.
#[test]
fn the_belt_pines_keep_their_look() {
    let p = Project::new("Test", INSIDE.0, INSIDE.1, 1500.0);
    let (shallow, deep) = p.vegetation.belt_pine_sink_m;
    assert!((shallow - 2.5).abs() < 1e-12 && (deep - 2.9).abs() < 1e-12);
}

// ---- loot ----

/// Writes the loot classes of the fake server's mission.
fn loot_proto(env: &FakeEnv, text: &str) {
    let file = env
        .tools()
        .dayz_server
        .join("mpmissions/dayzOffline.enoch/mapgroupproto.xml");
    std::fs::write(file, text).unwrap();
}

#[test]
fn a_house_placed_by_hand_has_a_loot_group() {
    let (_dir, env, proj) = setup();
    let p = project(&proj, INSIDE);
    // the centre of the box is (0.5, 3, 0): off the zero of the model, to the east when it is not turned
    client_archive(
        &env,
        "structures_loot",
        "DZ\\structures\\loot",
        &[(
            "House.p3d",
            mlod_box([0.0, 1.0, -3.0], [1.0, 5.0, 3.0], false),
        )],
    );
    loot_proto(
        &env,
        "<prototype><group name=\"Land_House\"/></prototype>\n",
    );
    let model = "dz\\structures\\loot\\house.p3d";
    let yaws = [0.0, 90.0, 270.0];
    let places: Vec<Place> = yaws
        .iter()
        .zip([300.0, 400.0, 500.0])
        .map(|(&yaw_deg, x)| Place {
            yaw_deg,
            ..Place::at(model, (x, 375.0))
        })
        .collect();
    place(&proj, &p, &places);
    let out = build(&proj, &env.tools(), &quiet).unwrap();
    let written = std::fs::read_to_string(out.mission_dir.join("mapgrouppos.xml")).unwrap();
    let entries: Vec<&str> = written
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("<group "))
        .collect();
    let transforms = staged_transforms(&proj, model);
    let turns = [
        ("0.000000", "90.000000", (300.5, 375.0)),
        ("90.000000", "0.000000", (400.0, 374.5)),
        ("-90.000000", "180.000000", (500.0, 375.5)),
    ];
    let expected: Vec<String> = transforms
        .iter()
        .zip(turns)
        .map(|(t, (yaw, a, (x, z)))| {
            assert!(
                (t[9] - x).abs() < 0.01 && (t[11] - z).abs() < 0.01,
                "the centre of the model: {t:?}"
            );
            format!(
                "<group name=\"Land_House\" pos=\"{:.6} {:.6} {:.6}\" rpy=\"0 0 {yaw}\" a=\"{a}\"/>",
                t[9], t[10], t[11]
            )
        })
        .collect();
    assert_eq!(entries, expected);
}

#[test]
fn a_damaged_proto_file_stops_the_build_before_binarize() {
    let (_dir, env, proj) = setup();
    project(&proj, INSIDE);
    loot_proto(&env, "<prototype><group name=\"Land_A\">");
    let list = recording_proton(&env, 0);
    let error = build(&proj, &env.tools(), &quiet).unwrap_err();
    assert!(error.to_string().contains("mapgroupproto.xml"), "{error}");
    assert!(!list.exists(), "binarize did not run");
}
