// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading the road catalog from the game's archives, against real PBOs packed from trees of synthetic models
//! (see `naves_export::testing`).

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::path::{Path, PathBuf};

use naves_core::catalog::Family;
use naves_core::catalog::testing::synthetic_catalog;
use naves_export::catalog_read::{CatalogReadError, road_catalog, unpack_roads, unpack_used};
use naves_export::testing::FakeEnv;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    env: FakeEnv,
    trees: PathBuf,
    cache: PathBuf,
    project: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let env = FakeEnv::new(&root).unwrap();
    let trees = root.join("pbo-trees");
    // things the catalog must not stumble over, nor take out of the archives
    std::fs::write(
        trees.join("structures_roads/Parts/runway_main.p3d"),
        b"not a model",
    )
    .unwrap();
    std::fs::create_dir_all(trees.join("structures_roads/Decals")).unwrap();
    std::fs::write(
        trees.join("structures_roads/Decals/Decal_Manhole.p3d"),
        b"not a model",
    )
    .unwrap();
    std::fs::write(
        trees.join("structures_roads/Panels/Panel_Concrete_Dam.p3d"),
        b"not a model",
    )
    .unwrap();
    std::fs::write(
        trees.join("structures_sakhal/roads/bridges/Bridge_Wood2_Snow.p3d"),
        b"not a model",
    )
    .unwrap();
    env.repack().unwrap();
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    Fixture {
        cache: root.join("cache"),
        _dir: dir,
        root,
        env,
        trees,
        project,
    }
}

/// Makes an archive garbage of the same size and modification time: a cache made from it is still valid, a
/// read of it fails.
fn corrupt_in_place(pbo: &Path) {
    let meta = std::fs::metadata(pbo).unwrap();
    std::fs::write(pbo, vec![0xFF_u8; usize::try_from(meta.len()).unwrap()]).unwrap();
    std::fs::File::options()
        .write(true)
        .open(pbo)
        .unwrap()
        .set_modified(meta.modified().unwrap())
        .unwrap();
}

/// The bytes of the archive with the bytes `from` (an entry name) replaced by `to` (of the same length).
fn patch_name(pbo: &Path, from: &str, to: &str) {
    assert_eq!(from.len(), to.len());
    let mut bytes = std::fs::read(pbo).unwrap();
    let at = bytes
        .windows(from.len())
        .position(|w| w == from.as_bytes())
        .unwrap();
    bytes
        .get_mut(at..at + to.len())
        .unwrap()
        .copy_from_slice(to.as_bytes());
    std::fs::write(pbo, bytes).unwrap();
}

#[test]
fn the_catalog_is_read_from_the_archives() {
    let f = fixture();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(catalog, synthetic_catalog());
    assert_eq!(catalog.warnings().len(), 0, "{:?}", catalog.warnings());
    assert_eq!(catalog.panels().len(), 2);
    assert!(catalog.pipe().is_some());
    assert!(
        catalog
            .bridges()
            .iter()
            .any(|b| b.model == "dz\\structures_sakhal\\roads\\bridges\\bridge_wood2.p3d")
    );
}

#[test]
fn only_what_the_catalog_uses_is_read() {
    let f = fixture();
    // these entries are not models: reading one of them would fail the catalog or warn about it
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(catalog.warnings().len(), 0, "{:?}", catalog.warnings());
    for file in walk(&f.cache) {
        let text = std::fs::read_to_string(file).unwrap();
        for unwanted in [
            "runway_main",
            "decal_manhole",
            "panel_concrete_dam",
            "wood2_snow",
        ] {
            assert!(!text.to_lowercase().contains(unwanted), "{unwanted}");
        }
    }
}

#[test]
fn the_model_paths_follow_the_prefix_the_archive_names() {
    let f = fixture();
    std::fs::write(
        f.trees.join("structures_industrial/$PBOPREFIX$"),
        "DZ\\structures\\Industrial2",
    )
    .unwrap();
    f.env.repack().unwrap();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(
        catalog.pipe().unwrap().model,
        "dz\\structures\\industrial2\\misc\\misc_concretepipe.p3d"
    );
}

#[test]
fn the_folders_are_found_in_any_case() {
    let f = fixture();
    let server = &f.env.server;
    std::fs::rename(server.join("addons"), server.join("Addons")).unwrap();
    std::fs::rename(server.join("sakhal/addons"), server.join("sakhal/Addons")).unwrap();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(catalog, synthetic_catalog());
}

#[test]
fn without_the_sakhal_archive_the_catalog_warns_and_has_no_wood2() {
    let f = fixture();
    let sakhal = f.env.server.join("sakhal/addons/structures_sakhal.pbo");
    std::fs::remove_file(&sakhal).unwrap();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert!(
        !catalog
            .bridges()
            .iter()
            .any(|b| b.model.contains("bridge_wood2"))
    );
    assert!(
        catalog
            .warnings()
            .iter()
            .any(|w| w.contains("structures_sakhal.pbo")),
        "{:?}",
        catalog.warnings()
    );
    // the archive appears: the cache is made again
    f.env.repack().unwrap();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert!(
        catalog
            .bridges()
            .iter()
            .any(|b| b.model.contains("bridge_wood2"))
    );
}

#[test]
fn an_optional_archive_that_cannot_be_listed_is_a_warning() {
    let f = fixture();
    std::fs::write(
        f.env.server.join("addons/structures_industrial.pbo"),
        b"not a pbo",
    )
    .unwrap();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert!(catalog.pipe().is_none());
    assert!(
        catalog
            .warnings()
            .iter()
            .any(|w| w.contains("structures_industrial.pbo") && w.contains("cannot be read")),
        "{:?}",
        catalog.warnings()
    );
}

#[test]
fn the_catalog_is_cached() {
    let f = fixture();
    let first = road_catalog(&f.env.tools(), &f.cache).unwrap();
    // the archives are unreadable now but look the same: the second call must not read them
    for pbo in [
        "addons/structures_roads.pbo",
        "addons/structures_industrial.pbo",
        "sakhal/addons/structures_sakhal.pbo",
    ] {
        corrupt_in_place(&f.env.server.join(pbo));
    }
    let second = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(first, second);
}

#[test]
fn a_cache_of_an_older_format_is_rebuilt() {
    // The reader of the beds of `water.pbo` reads more models than the one before it, so a cache it did not write is
    // rebuilt rather than taken: its beds would be missing from a build (review finding D1).
    let f = fixture();
    let first = road_catalog(&f.env.tools(), &f.cache).unwrap();
    let file = f.cache.join("catalog").join("roads.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let older = text.replacen("\"format\":14", "\"format\":12", 1);
    assert_ne!(
        older,
        text,
        "the cache names the format of its reader: {}",
        file.display()
    );
    std::fs::write(&file, &older).unwrap();
    // the second call reads the archives again and writes the cache back in the format of this build
    let second = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(second, first);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("{\"format\":14"), "{text}");
}

#[test]
fn a_changed_archive_rebuilds_the_cache() {
    let f = fixture();
    let tools = f.env.tools();
    road_catalog(&tools, &f.cache).unwrap();
    // only the modification time of another archive changes: it is read again, and now it is garbage
    let industrial = f.env.server.join("addons/structures_industrial.pbo");
    corrupt_in_place(&industrial);
    std::fs::File::options()
        .write(true)
        .open(&industrial)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
        .unwrap();
    let catalog = road_catalog(&tools, &f.cache).unwrap();
    assert!(catalog.pipe().is_none());
    // the size of the road archive changes: it is read again, and now it is garbage
    std::fs::write(
        f.env.server.join("addons/structures_roads.pbo"),
        b"pbo version 2, a different size",
    )
    .unwrap();
    let e = road_catalog(&tools, &f.cache).unwrap_err();
    assert!(matches!(e, CatalogReadError::Dayzmake { .. }), "{e}");
}

#[test]
fn a_corrupt_cache_is_rebuilt() {
    let f = fixture();
    road_catalog(&f.env.tools(), &f.cache).unwrap();
    for entry in walk(&f.cache) {
        std::fs::write(entry, b"{ not json").unwrap();
    }
    let again = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(again, synthetic_catalog());
    // and the cache is whole again
    for entry in walk(&f.cache) {
        serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(entry).unwrap())
            .unwrap();
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .map(|e| e.unwrap().into_path())
        .filter(|p| p.is_file())
        .collect()
}

#[test]
fn a_missing_road_archive_names_the_file() {
    let f = fixture();
    std::fs::remove_file(f.env.server.join("addons/structures_roads.pbo")).unwrap();
    let e = road_catalog(&f.env.tools(), &f.cache).unwrap_err();
    assert!(matches!(e, CatalogReadError::MissingPbo(_)), "{e}");
    assert!(e.to_string().contains("structures_roads.pbo"), "{e}");
}

#[test]
fn a_damaged_road_piece_names_the_model() {
    let f = fixture();
    std::fs::write(
        f.trees.join("structures_roads/Parts/asf3_25.p3d"),
        b"ODOL damaged",
    )
    .unwrap();
    f.env.repack().unwrap();
    let e = road_catalog(&f.env.tools(), &f.cache).unwrap_err();
    assert!(matches!(e, CatalogReadError::Model { .. }), "{e}");
    assert!(e.to_string().contains("asf3_25"), "{e}");
}

#[test]
fn a_damaged_bridge_part_is_left_out_with_a_warning() {
    let f = fixture();
    std::fs::write(
        f.trees.join("structures_roads/Bridges/Bridge_Stone_25.p3d"),
        b"ODOL damaged",
    )
    .unwrap();
    f.env.repack().unwrap();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert!(
        !catalog
            .bridges()
            .iter()
            .any(|b| b.model.contains("bridge_stone_25"))
    );
    assert!(
        catalog
            .warnings()
            .iter()
            .any(|w| w.contains("bridge_stone_25") && w.contains("cannot be read")),
        "{:?}",
        catalog.warnings()
    );
}

#[test]
fn a_truncated_archive_is_an_error_naming_the_file() {
    let f = fixture();
    let pbo = f.env.server.join("addons/structures_roads.pbo");
    let bytes = std::fs::read(&pbo).unwrap();
    std::fs::write(&pbo, bytes.get(..bytes.len() / 2).unwrap()).unwrap();
    let e = road_catalog(&f.env.tools(), &f.cache).unwrap_err();
    assert!(matches!(e, CatalogReadError::Dayzmake { .. }), "{e}");
    assert!(e.to_string().contains("structures_roads.pbo"), "{e}");
    // the same for a file that is no archive at all
    std::fs::write(&pbo, b"x").unwrap();
    let e = road_catalog(&f.env.tools(), &f.cache).unwrap_err();
    assert!(e.to_string().contains("structures_roads.pbo"), "{e}");
}

#[test]
fn an_archive_without_a_prefix_is_an_error() {
    let f = fixture();
    // an archive with a model but no header extensions
    let mut archive = dayzmake_core::pbo::PBO::new();
    archive
        .insert_entry("Parts\\asf3_25.p3d", b"x".to_vec())
        .unwrap();
    let mut bytes = Vec::new();
    archive.write(&mut bytes).unwrap();
    std::fs::write(f.env.server.join("addons/structures_roads.pbo"), bytes).unwrap();
    let e = road_catalog(&f.env.tools(), &f.cache).unwrap_err();
    assert!(matches!(e, CatalogReadError::NoPrefix(_)), "{e}");
}

#[test]
fn entries_with_unsafe_names_are_skipped() {
    let f = fixture();
    // the packer refuses such names, so they are written into the archive by renaming entries of the same length
    let pbo = f.env.server.join("addons/structures_roads.pbo");
    let mut archive = naves_export_pbo(&pbo);
    archive.insert_entry("ab\\x.p3d", b"x".to_vec()).unwrap();
    archive.insert_entry("Cc\\x.p3d", b"x".to_vec()).unwrap();
    let mut bytes = Vec::new();
    archive.write(&mut bytes).unwrap();
    std::fs::write(&pbo, bytes).unwrap();
    patch_name(&pbo, "ab\\x.p3d", "..\\x.p3d");
    patch_name(&pbo, "Cc\\x.p3d", "C:\\x.p3d");
    assert_eq!(
        road_catalog(&f.env.tools(), &f.cache).unwrap(),
        synthetic_catalog()
    );
}

fn naves_export_pbo(path: &Path) -> dayzmake_core::pbo::PBO {
    dayzmake_core::pbo::PBO::read(&mut std::fs::File::open(path).unwrap()).unwrap()
}

#[test]
fn a_selected_entry_over_the_byte_limit_is_a_warning() {
    let f = fixture();
    // the concrete pipe claims to be 768 MiB once decompressed (its header says so; no data of that size exists)
    let pbo = f.env.server.join("addons/structures_industrial.pbo");
    let mut bytes = std::fs::read(&pbo).unwrap();
    let name = b"Misc\\Misc_Concretepipe.p3d\0";
    let at = bytes.windows(name.len()).position(|w| w == name).unwrap() + name.len();
    // packing method, then the original size
    bytes
        .get_mut(at..at + 4)
        .unwrap()
        .copy_from_slice(&0x4370_7273_u32.to_le_bytes());
    bytes
        .get_mut(at + 4..at + 8)
        .unwrap()
        .copy_from_slice(&(768_u32 << 20).to_le_bytes());
    std::fs::write(&pbo, bytes).unwrap();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert!(catalog.pipe().is_none());
    assert!(
        catalog
            .warnings()
            .iter()
            .any(|w| w.contains("misc_concretepipe") && w.contains("limit")),
        "{:?}",
        catalog.warnings()
    );
}

#[test]
fn nothing_is_extracted_into_the_project_or_the_cache() {
    let f = fixture();
    road_catalog(&f.env.tools(), &f.cache).unwrap();
    // the project folder is untouched, and the cache holds nothing but the parsed result
    assert_eq!(walk(&f.project).len(), 0);
    for file in walk(&f.cache) {
        assert!(
            file.extension().is_some_and(|e| e == "json"),
            "{}",
            file.display()
        );
    }
}

#[test]
#[ignore = "needs DayZ"]
fn catalog_of_the_installed_game() {
    use naves_core::catalog::{Family, PieceKind};
    let tools = naves_export::tools::Tools::locate().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let catalog = road_catalog(&tools, cache.path()).unwrap();
    for family in Family::ALL {
        assert!(
            catalog.pieces(family).len() >= 14,
            "{family:?}: {}",
            catalog.pieces(family).len()
        );
        assert!(
            catalog
                .pieces(family)
                .iter()
                .any(|p| p.kind == PieceKind::Arc)
        );
    }
    let junctions = Family::ALL
        .iter()
        .flat_map(|a| Family::ALL.iter().map(move |b| (*a, *b)))
        .map(|(a, b)| {
            usize::from(catalog.t_junction(a, b).is_some())
                + usize::from(catalog.x_junction(a, b).is_some())
        })
        .sum::<usize>();
    // 15 with the dirt-track T, which the catalog leaves out
    assert!(junctions >= 14, "{junctions} junctions");
    assert_ne!(catalog.bridges().len(), 0);
    assert_eq!(catalog.panels().len(), 2);
    assert!(catalog.pipe().is_some());
    assert!(
        catalog
            .bridges()
            .iter()
            .any(|b| b.model.contains("bridge_wood2"))
    );
    assert!(
        catalog
            .bridges()
            .iter()
            .any(|b| b.model.contains("bridge_concrete3"))
    );
    // the rail models, as measured in docs/formats/rail-water-objects.md
    for (family, lengths) in [
        (Family::Rail, vec![2.0, 4.0, 8.0, 25.0, 39.69]),
        (Family::RailSmall, vec![3.0, 10.0, 20.0]),
    ] {
        let found = catalog.straights(family);
        assert_eq!(found.len(), lengths.len(), "{family:?}: {found:?}");
        for (a, b) in found.iter().zip(&lengths) {
            assert!((a - b).abs() < 0.03, "{family:?}: {found:?}");
        }
    }
    assert!(
        !catalog.warnings().iter().any(|w| w.contains("rail")),
        "{:?}",
        catalog.warnings()
    );
}

/// The grey 7 m road of Sakhal beside the brown one, piece by piece: a grey piece takes the place of the brown one of
/// its size, so the two may differ in nothing the fit or the drawing of a road reads.
#[test]
#[ignore = "needs the DayZ install"]
#[expect(clippy::print_stdout, reason = "prints the comparison")]
fn the_grey_road_of_the_installed_game_has_the_pieces_of_the_brown_one() {
    use naves_core::catalog::RoadLook;
    let tools = naves_export::tools::Tools::locate().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let catalog = road_catalog(&tools, cache.path()).unwrap();
    let brown = catalog.pieces_of(Family::Asf3, RoadLook::Own);
    println!("piece, kind, width, ends (x z heading): brown | grey");
    for piece in catalog.grey() {
        let twin = catalog.brown_twin(piece);
        let port = |p: &naves_core::catalog::RoadPiece| {
            format!(
                "{:.2} m, ({:.3} {:.3} {:.2}) to ({:.3} {:.3} {:.2})",
                p.width,
                p.start.x,
                p.start.z,
                p.start.heading.to_degrees(),
                p.end.x,
                p.end.z,
                p.end.heading.to_degrees()
            )
        };
        println!(
            "{} {:?}: {} | {}",
            piece.model.rsplit_once('\\').unwrap().1,
            piece.kind,
            twin.map_or("none".into(), port),
            port(piece)
        );
        assert!(twin.is_some(), "{} has no brown twin", piece.model);
    }
    assert_eq!(catalog.grey().len(), 15);
    assert_eq!(brown.len(), 15);
}

#[test]
fn unpack_roads_puts_the_models_where_the_world_refers_to_them() {
    let f = fixture();
    let dest = f.root.join("p");
    let pbo = f.env.server.join("addons/structures_roads.pbo");
    unpack_roads(&pbo, &dest).unwrap();
    assert!(dest.join("dz/structures/roads/Parts/asf3_25.p3d").is_file());
    assert!(
        dest.join("dz/structures/roads/Bridges/Bridge_Metal_25.p3d")
            .is_file()
    );
    let e = unpack_roads(&f.root.join("nope.pbo"), &dest).unwrap_err();
    assert!(matches!(e, CatalogReadError::MissingPbo(_)), "{e}");
}

#[test]
fn unpack_used_provides_the_archives_of_the_models_a_world_uses() {
    let f = fixture();
    let dest = f.root.join("p");
    let wood2 = "dz\\structures_sakhal\\roads\\bridges\\bridge_wood2.p3d";
    let road = "dz\\structures\\roads\\parts\\asf3_25.p3d";
    // only road models: nothing more is unpacked
    unpack_used(&f.env.server, [road], &dest).unwrap();
    assert!(!dest.join("dz/structures_sakhal").exists());
    // a Sakhal bridge: its archive is below the P drive
    unpack_used(&f.env.server, [road, wood2], &dest).unwrap();
    assert!(dest.join("dz/structures_sakhal/roads/bridges").is_dir());
}

/// The files below `dir`, relative, with `\\`-free lower-case paths (the game's archives are mixed case).
fn files_below(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = format!(
                "{prefix}{}",
                entry.file_name().to_string_lossy().to_lowercase()
            );
            if entry.path().is_dir() {
                walk(&entry.path(), &format!("{name}/"), out);
            } else {
                out.push(name);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out);
    out.sort();
    out
}

#[test]
fn unpack_used_provides_the_rail_and_pipe_archives_of_the_models_a_world_uses() {
    let f = fixture();
    let dest = f.root.join("p");
    let road = "dz\\structures\\roads\\parts\\asf3_25.p3d";
    // only road models: no rail, no industrial archive
    unpack_used(&f.env.server, [road], &dest).unwrap();
    assert!(!dest.join("dz/structures/rail").exists());
    assert!(!dest.join("dz/structures/industrial").exists());
    // the models a rail build uses: the standard set, the small set (Livonia) and the culvert pipe
    let models = [
        road,
        "dz\\structures\\rail\\tracks\\rail_tracke_25.p3d",
        "dz\\structures_bliss\\rail\\tracks\\rail_tracksmall_10m.p3d",
        "dz\\structures\\industrial\\misc\\misc_concretepipe.p3d",
    ];
    unpack_used(&f.env.server, models, &dest).unwrap();
    let rail = files_below(&dest.join("dz/structures/rail"));
    assert!(
        rail.iter().any(|p| p == "tracks/rail_tracke_25.p3d"),
        "{rail:?}"
    );
    let small = files_below(&dest.join("dz/structures_bliss/rail"));
    assert!(
        small.iter().any(|p| p == "tracks/rail_tracksmall_10m.p3d"),
        "{small:?}"
    );
    let industrial = files_below(&dest.join("dz/structures/industrial"));
    assert!(
        industrial.iter().any(|p| p == "misc/misc_concretepipe.p3d"),
        "{industrial:?}"
    );
}

#[test]
fn unpack_used_provides_the_concrete_pipe() {
    let f = fixture();
    let dest = f.root.join("p");
    // the path as the catalog gives it to the world
    let catalog = road_catalog(&f.env.tools(), &f.root.join("pipe-cache")).unwrap();
    let pipe = catalog.pipe().unwrap().model.clone();
    unpack_used(&f.env.server, [pipe.as_str()], &dest).unwrap();
    // the archive's names are mixed case; Wine finds them in any case
    let wanted = pipe.replace('\\', "/").to_ascii_lowercase();
    let found = walkdir::WalkDir::new(&dest)
        .into_iter()
        .map(|e| e.unwrap().into_path())
        .any(|p| {
            let below = p.strip_prefix(&dest).unwrap();
            below.to_string_lossy().to_ascii_lowercase() == wanted
        });
    assert!(found, "{wanted} is not below {}", dest.display());
}

/// Whether a file below `dest` is `model`, in any case (the archive's names are mixed case; Wine finds them so).
fn provides(dest: &Path, model: &str) -> bool {
    let wanted = model.replace('\\', "/").to_ascii_lowercase();
    walkdir::WalkDir::new(dest)
        .into_iter()
        // nothing unpacked leaves no folder to walk
        .filter_map(Result::ok)
        .map(walkdir::DirEntry::into_path)
        .any(|p| {
            let below = p.strip_prefix(dest).unwrap();
            below.to_string_lossy().to_ascii_lowercase() == wanted
        })
}

#[test]
fn unpack_used_provides_every_model_the_catalog_places() {
    // every model that is not in the road archive, so that the archive of a new kind of piece cannot be forgotten
    let f = fixture();
    let catalog = road_catalog(&f.env.tools(), &f.root.join("all-cache")).unwrap();
    let models: Vec<String> = [Family::Rail, Family::RailSmall]
        .into_iter()
        .flat_map(|family| catalog.rail(family).iter().map(|p| p.model.clone()))
        .chain(catalog.water().iter().map(|p| p.model.clone()))
        .chain(catalog.bridges().iter().map(|b| b.model.clone()))
        .chain(catalog.panels().iter().map(|p| p.model.clone()))
        .chain(catalog.pipe().map(|p| p.model.clone()))
        .filter(|m| !m.starts_with("dz\\structures\\roads\\"))
        .collect();
    assert!(
        models.iter().any(|m| m.starts_with("dz\\water\\")),
        "{models:?}"
    );
    for (i, model) in models.iter().enumerate() {
        // one at a time: a model may not ride on the archive another one asked for
        let dest = f.root.join(format!("p{i}"));
        unpack_used(&f.env.server, [model.as_str()], &dest).unwrap();
        assert!(provides(&dest, model), "{model} is not unpacked");
    }
}

#[test]
fn a_water_model_asks_for_its_own_archive_only() {
    let f = fixture();
    // Livonia's archive may be absent (Sakhal or Chernarus alone): `dz\water\` must not ask for it
    std::fs::remove_file(f.env.server.join("addons/water_bliss.pbo")).unwrap();
    let river = "dz\\water\\streams\\river_24_24.p3d";
    let dest = f.root.join("p");
    unpack_used(&f.env.server, [river], &dest).unwrap();
    assert!(provides(&dest, river));
    let bliss = "dz\\water_bliss\\river\\enoch_river.p3d";
    let e = unpack_used(&f.env.server, [bliss], &f.root.join("q")).unwrap_err();
    let CatalogReadError::MissingArchive { pbo, .. } = &e else {
        panic!("{e}");
    };
    assert!(pbo.ends_with("water_bliss.pbo"), "{pbo:?}");
}

#[test]
fn a_missing_archive_names_the_model_that_needs_it() {
    let f = fixture();
    std::fs::remove_file(f.env.server.join("sakhal/addons/structures_sakhal.pbo")).unwrap();
    let wood2 = "dz\\structures_sakhal\\roads\\bridges\\bridge_wood2.p3d";
    let e = unpack_used(&f.env.server, [wood2], &f.root.join("p")).unwrap_err();
    let CatalogReadError::MissingArchive { model, pbo } = &e else {
        panic!("{e}");
    };
    assert_eq!(model, wood2);
    assert!(pbo.ends_with("structures_sakhal.pbo"), "{pbo:?}");
    assert!(e.to_string().contains("bridge_wood2"), "{e}");
}

/// Writes fuzz seeds of bridge models with faces from the synthetic trees:
/// `cargo test -p naves-export --test catalog_read -- --ignored write_fuzz_seeds`.
#[test]
#[ignore = "regenerates files under fuzz/corpus/odol_read"]
fn write_fuzz_seeds() {
    let dir = tempfile::tempdir().unwrap();
    naves_export::testing::write_pbo_trees(dir.path()).unwrap();
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/odol_read");
    for (seed, model) in [
        (
            "bridge_blocks",
            "structures_roads/Bridges/Bridge_Metal_25.p3d",
        ),
        (
            "bridge_arch",
            "structures_roads/Bridges/Bridge_Stone_25.p3d",
        ),
        ("panel", "structures_roads/Panels/Panel_Concrete_1.p3d"),
    ] {
        std::fs::copy(dir.path().join(model), corpus.join(seed)).unwrap();
    }
}

#[test]
fn the_catalog_reads_the_rail_archives() {
    let f = fixture();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(catalog.warnings().len(), 0, "{:?}", catalog.warnings());
    // the standard-gauge archive and the Livonia one
    assert_eq!(
        catalog.straights(Family::Rail),
        vec![2.0, 4.0, 8.0, 25.0, 40.0]
    );
    assert_eq!(catalog.straights(Family::RailSmall), vec![3.0, 10.0, 20.0]);
    assert_eq!(catalog, synthetic_catalog());
    // and from the cache
    assert_eq!(road_catalog(&f.env.tools(), &f.cache).unwrap(), catalog);
}

#[test]
fn the_catalog_reads_the_water_archives() {
    use naves_core::catalog::water::{BedGround, BedShape, WaterPart};
    let f = fixture();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(catalog.warnings().len(), 0, "{:?}", catalog.warnings());
    assert_eq!(catalog, synthetic_catalog());
    // the straights of the rivers and the streams, the straight beds and the planes; the proxy of a bed and Livonia's
    // own water are not pieces
    let found: Vec<(String, WaterPart)> = catalog
        .water()
        .iter()
        .map(|p| (p.model.clone(), p.part))
        .collect();
    assert!(
        found
            .iter()
            .any(|(model, part)| model.ends_with("streams\\river_24_24.p3d")
                && *part == WaterPart::River),
        "{found:?}"
    );
    assert!(
        found.iter().any(|(model, part)| model
            .ends_with("streambed\\streambed_moss_short_straight.p3d")
            && *part
                == WaterPart::Streambed {
                    ground: BedGround::Moss,
                    shape: BedShape::ShortStraight,
                }),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|(model, part)| model.ends_with("ponds\\lake_50x50.p3d")
                && matches!(part, WaterPart::Plane { .. })),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .all(|(model, _)| !model.contains("proxy") && !model.contains("enoch_")),
        "{found:?}"
    );
    // and from the cache
    assert_eq!(road_catalog(&f.env.tools(), &f.cache).unwrap(), catalog);
}

#[test]
fn a_missing_water_archive_is_a_warning_not_an_error() {
    use naves_core::catalog::water::WaterPart;
    let f = fixture();
    for pbo in ["water.pbo", "water_bliss.pbo"] {
        std::fs::remove_file(f.env.server.join("addons").join(pbo)).unwrap();
        let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
        let warnings: Vec<&String> = catalog
            .warnings()
            .iter()
            .filter(|w| w.contains(pbo))
            .collect();
        assert_eq!(warnings.len(), 1, "{pbo}: {:?}", catalog.warnings());
        assert!(naves_export::catalog_read::is_water_warning(warnings[0]));
        // what the archive held is gone, and what the other one holds stays
        assert_eq!(
            catalog.water().iter().any(|p| p.part == WaterPart::River),
            pbo == "water_bliss.pbo",
            "{pbo}"
        );
        f.env.repack().unwrap();
    }
    assert_eq!(
        road_catalog(&f.env.tools(), &f.cache).unwrap(),
        synthetic_catalog()
    );
}

#[test]
fn a_damaged_water_model_is_a_warning_that_names_its_archive_first() {
    let f = fixture();
    // the tree is in the game's mixed case; the water pieces keep their lower-case names
    let model = walk(&f.trees.join("water"))
        .into_iter()
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("river_24_6.p3d"))
        })
        .unwrap();
    std::fs::write(&model, b"ODOL damaged").unwrap();
    f.env.repack().unwrap();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    let water: Vec<&String> = catalog
        .warnings()
        .iter()
        .filter(|w| w.contains("river_24_6"))
        .collect();
    assert_eq!(water.len(), 1, "{:?}", catalog.warnings());
    assert!(water[0].starts_with("addons/water.pbo: "), "{}", water[0]);
    assert!(naves_export::catalog_read::is_water_warning(water[0]));
    // the rest of the catalog is read as ever
    assert_ne!(catalog.water(), []);
    assert!(
        catalog
            .water()
            .iter()
            .all(|p| !p.model.contains("river_24_6"))
    );
}

#[test]
fn a_cached_catalog_without_a_water_field_still_reads() {
    let f = fixture();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_ne!(catalog.water(), []);
    // a cache written before the water models were read holds no water field: it reads, with no water piece
    let file = walk(&f.cache)
        .into_iter()
        .find(|p| p.ends_with("catalog/roads.json"))
        .unwrap();
    let mut json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    json["catalog"]
        .as_object_mut()
        .unwrap()
        .remove("water")
        .unwrap();
    std::fs::write(&file, serde_json::to_string(&json).unwrap()).unwrap();
    let older = road_catalog(&f.env.tools(), &f.cache).unwrap();
    assert!(older.water().is_empty(), "{:?}", older.water());
    assert_eq!(
        older.pieces(Family::Asf1).len(),
        synthetic_catalog().pieces(Family::Asf1).len()
    );
}

#[test]
fn a_missing_rail_archive_is_a_warning_not_an_error() {
    let f = fixture();
    for (pbo, family, other) in [
        ("structures_rail_bliss.pbo", Family::RailSmall, Family::Rail),
        ("structures_rail.pbo", Family::Rail, Family::RailSmall),
    ] {
        std::fs::remove_file(f.env.server.join("addons").join(pbo)).unwrap();
        let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
        assert!(
            catalog.warnings().iter().any(|w| w.contains(pbo)),
            "{pbo}: {:?}",
            catalog.warnings()
        );
        assert!(catalog.rail(family).is_empty(), "{pbo}");
        assert!(!catalog.rail(other).is_empty(), "{pbo}");
        // the roads are read as ever
        assert_eq!(
            catalog.pieces(Family::Asf1).len(),
            synthetic_catalog().pieces(Family::Asf1).len()
        );
        f.env.repack().unwrap();
    }
}

#[test]
fn a_damaged_rail_model_is_a_warning_that_names_its_archive_first() {
    let f = fixture();
    // the tree is in the game's mixed case
    let model = walk(&f.trees.join("structures_rail"))
        .into_iter()
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("rail_tracke_2.p3d"))
        })
        .unwrap();
    std::fs::write(&model, b"ODOL damaged").unwrap();
    f.env.repack().unwrap();
    let catalog = road_catalog(&f.env.tools(), &f.cache).unwrap();
    let rail: Vec<&String> = catalog
        .warnings()
        .iter()
        .filter(|w| w.contains("rail_tracke_2"))
        .collect();
    assert_eq!(rail.len(), 1, "{:?}", catalog.warnings());
    // a build with the rail stage off knows it by its start and leaves it out
    assert!(
        rail[0].starts_with("addons/structures_rail.pbo: "),
        "{}",
        rail[0]
    );
    assert!(naves_export::catalog_read::is_rail_warning(rail[0]));
    assert!(
        catalog
            .warnings()
            .iter()
            .filter(|w| !w.contains("rail_tracke_2"))
            .all(|w| !naves_export::catalog_read::is_rail_warning(w)),
        "{:?}",
        catalog.warnings()
    );
}
