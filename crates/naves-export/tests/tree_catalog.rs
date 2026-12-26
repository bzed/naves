// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading the plant models from the game's archives, against real PBOs packed from trees of synthetic models.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

mod pbo_pack;

use std::path::PathBuf;

use naves_export::catalog_read::CatalogReadError;
use naves_export::plant_library::LIBRARY;
use naves_export::testing::FakeEnv;
use naves_export::tree_catalog::{
    TreeCatalog, TreeModel, plant_archive, plant_archives_of, plant_catalog, tree_catalog,
    unpack_plants,
};
use naves_formats::odol::synthetic::model_bytes;
use pbo_pack::pack;

/// A synthetic model whose bounding box is `min` to `max` (the header holds it after the LOD table).
fn model(min: [f32; 3], max: [f32; 3]) -> Vec<u8> {
    let mut bytes = model_bytes(&[("x", [0.0; 3])]);
    let lods = usize::try_from(u32::from_le_bytes(
        bytes.get(8..12).unwrap().try_into().unwrap(),
    ))
    .unwrap();
    let at = 12 + 4 * lods + 48;
    for (i, v) in min.iter().chain(max.iter()).enumerate() {
        bytes
            .get_mut(at + 4 * i..at + 4 * i + 4)
            .unwrap()
            .copy_from_slice(&v.to_le_bytes());
    }
    bytes
}

struct Fixture {
    _dir: tempfile::TempDir,
    env: FakeEnv,
    cache: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new(dir.path()).unwrap();
    let s = &env.server;
    pack(
        s,
        "addons/plants.pbo",
        "DZ\\plants",
        &[
            (
                "tree/t_PiceaAbies_3f.p3d",
                model([-3.0, -14.5, -3.0], [3.0, 14.5, 3.0]),
            ),
            (
                "bush/b_Rosa.p3d",
                model([-1.0, -0.5, -1.0], [1.0, 0.5, 1.0]),
            ),
            ("tree/readme.txt", b"not a model".to_vec()),
        ],
    );
    pack(
        s,
        "addons/plants_bliss.pbo",
        "DZ\\plants_bliss",
        &[(
            "Tree/t_PiceaAbies_3f_summer.p3d",
            model([-3.0, -14.5, -3.0], [3.0, 14.5, 3.0]),
        )],
    );
    pack(
        s,
        "sakhal/addons/plants_sakhal.pbo",
        "DZ\\plants_sakhal",
        &[("winter/t_Larix_winter.p3d", model([-2.0; 3], [2.0; 3]))],
    );
    pack(
        s,
        "nasdara/addons/plants_nasdara.pbo",
        "DZ\\plants_takistan",
        &[(
            "Tree/t_OleaEuropaea.p3d",
            model([-2.0, -3.0, -2.0], [2.0, 3.0, 2.0]),
        )],
    );
    Fixture {
        cache: dir.path().join("plant-cache"),
        _dir: dir,
        env,
    }
}

fn paths(models: &[TreeModel]) -> Vec<&str> {
    models.iter().map(|m| m.path.as_str()).collect()
}

#[test]
fn tree_catalog_reads_plant_pbos_in_every_addons_folder() {
    let f = fixture();
    let models = tree_catalog(&f.env.tools(), &f.cache).unwrap().models;
    assert_eq!(
        paths(&models),
        [
            "dz\\plants\\bush\\b_rosa.p3d",
            "dz\\plants\\tree\\t_piceaabies_3f.p3d",
            "dz\\plants_bliss\\tree\\t_piceaabies_3f_summer.p3d",
            "dz\\plants_sakhal\\winter\\t_larix_winter.p3d",
            "dz\\plants_takistan\\tree\\t_oleaeuropaea.p3d",
        ]
    );
    let pbos: Vec<&str> = models.iter().map(|m| m.pbo.as_str()).collect();
    assert_eq!(
        pbos,
        [
            "plants.pbo",
            "plants.pbo",
            "plants_bliss.pbo",
            "plants_sakhal.pbo",
            "plants_nasdara.pbo"
        ]
    );
    let spruce = &models[1];
    assert_eq!(spruce.bbox_min, [-3.0, -14.5, -3.0]);
    assert_eq!(spruce.bbox_max, [3.0, 14.5, 3.0]);
}

#[test]
fn the_archive_of_a_model_is_found_again() {
    let f = fixture();
    let server = &f.env.server;
    assert_eq!(
        plant_archive(server, "plants_nasdara.pbo"),
        Some(server.join("nasdara/addons/plants_nasdara.pbo"))
    );
    // in any case of the folders
    std::fs::rename(server.join("addons"), server.join("Addons")).unwrap();
    assert_eq!(
        plant_archive(server, "plants.pbo"),
        Some(server.join("Addons/plants.pbo"))
    );
    assert_eq!(plant_archive(server, "structures_roads.pbo"), None);
}

#[test]
fn the_catalog_is_cached_by_stamps() {
    let f = fixture();
    let tools = f.env.tools();
    let first: TreeCatalog = tree_catalog(&tools, &f.cache).unwrap();
    // unreadable now but looking the same: the second call must not read them
    for pbo in [
        "addons/plants.pbo",
        "addons/plants_bliss.pbo",
        "sakhal/addons/plants_sakhal.pbo",
        "nasdara/addons/plants_nasdara.pbo",
    ] {
        let path = f.env.server.join(pbo);
        let meta = std::fs::metadata(&path).unwrap();
        std::fs::write(&path, vec![0xFF_u8; usize::try_from(meta.len()).unwrap()]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(meta.modified().unwrap())
            .unwrap();
    }
    assert_eq!(tree_catalog(&tools, &f.cache).unwrap(), first);
    assert_eq!(first.warnings, Vec::<String>::new());
}

#[test]
fn a_changed_archive_rebuilds_the_cache() {
    let f = fixture();
    let tools = f.env.tools();
    assert_eq!(tree_catalog(&tools, &f.cache).unwrap().models.len(), 5);
    pack(
        &f.env.server,
        "nasdara/addons/plants_nasdara.pbo",
        "DZ\\plants_takistan",
        &[("Tree/t_Other.p3d", model([-1.0; 3], [1.0; 3]))],
    );
    std::fs::remove_file(f.env.server.join("addons/plants_bliss.pbo")).unwrap();
    let models = tree_catalog(&tools, &f.cache).unwrap().models;
    assert_eq!(
        paths(&models),
        [
            "dz\\plants\\bush\\b_rosa.p3d",
            "dz\\plants\\tree\\t_piceaabies_3f.p3d",
            "dz\\plants_sakhal\\winter\\t_larix_winter.p3d",
            "dz\\plants_takistan\\tree\\t_other.p3d",
        ]
    );
}

#[test]
fn an_unreadable_model_is_a_warning_not_an_error() {
    let f = fixture();
    pack(
        &f.env.server,
        "addons/plants.pbo",
        "DZ\\plants",
        &[
            ("tree/t_Good.p3d", model([-1.0; 3], [1.0; 3])),
            ("tree/t_Broken.p3d", b"not a model".to_vec()),
        ],
    );
    let tools = f.env.tools();
    let first = tree_catalog(&tools, &f.cache).unwrap();
    let all = paths(&first.models);
    assert!(all.contains(&"dz\\plants\\tree\\t_good.p3d"), "{all:?}");
    assert!(!all.iter().any(|p| p.contains("broken")), "{all:?}");
    assert!(
        first.warnings.iter().any(|w| w.contains("t_broken.p3d")),
        "{:?}",
        first.warnings
    );
    // the warning survives the cache
    let again = tree_catalog(&tools, &f.cache).unwrap();
    assert_eq!(again, first);
}

#[test]
fn a_missing_dlc_folder_is_not_an_error() {
    let f = fixture();
    std::fs::remove_dir_all(f.env.server.join("sakhal/addons")).unwrap();
    std::fs::remove_dir_all(f.env.server.join("nasdara")).unwrap();
    let models = tree_catalog(&f.env.tools(), &f.cache).unwrap().models;
    assert_eq!(models.len(), 3, "{:?}", paths(&models));
    // the base archive is needed
    std::fs::remove_file(f.env.server.join("addons/plants.pbo")).unwrap();
    let e = tree_catalog(&f.env.tools(), &f.cache).unwrap_err();
    assert!(matches!(e, CatalogReadError::MissingPbo(_)), "{e}");
}

/// Reads the real install: `DAYZ_SERVER`, else the Steam folders under `$HOME` (what the program does).
#[test]
#[ignore = "needs DayZ Server"]
fn the_real_install_has_plants_in_every_archive_present() {
    let tools = naves_export::tools::Tools::locate().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let catalog = tree_catalog(&tools, cache.path()).unwrap();
    assert_ne!(catalog.models, Vec::<TreeModel>::new());
    for pbo in [
        "plants.pbo",
        "plants_bliss.pbo",
        "plants_sakhal.pbo",
        "plants_nasdara.pbo",
    ] {
        if plant_archive(&tools.dayz_server, pbo).is_some() {
            assert!(
                catalog.models.iter().any(|m| m.pbo == pbo),
                "no model from {pbo}: {:?}",
                catalog.warnings
            );
        }
    }
}

#[test]
fn the_archives_of_the_models_are_named_by_prefix() {
    let used = plant_archives_of([
        "DZ/Plants_Takistan/Tree/t_OleaEuropaea.p3d",
        "dz\\plants\\tree\\t_piceaabies_3f.p3d",
        "dz\\structures\\roads\\parts\\city_25.p3d",
    ]);
    let names: Vec<(&str, &str)> = used.iter().map(|a| (a.pbo, a.addon)).collect();
    // the Nasdara archive has the prefix of Takistan; the answer is in the order of the archives
    assert_eq!(
        names,
        [
            ("plants.pbo", "DZ_Plants"),
            ("plants_nasdara.pbo", "DZ_Plants_Nasdara")
        ]
    );
    assert_eq!(plant_archives_of(["dz\\plants_extra\\t.p3d"]).len(), 0);
}

#[test]
fn the_archives_of_the_used_models_are_unpacked_below_their_prefix() {
    let f = fixture();
    let drive = tempfile::tempdir().unwrap();
    unpack_plants(
        &f.env.server,
        &[
            "dz\\plants\\tree\\t_piceaabies_3f.p3d",
            "dz\\plants_takistan\\tree\\t_oleaeuropaea.p3d",
        ],
        drive.path(),
    )
    .unwrap();
    assert!(drive.path().join("dz/plants/tree").is_dir());
    assert!(drive.path().join("dz/plants_takistan/Tree").is_dir());
    // an archive no model names is left alone
    assert!(!drive.path().join("dz/plants_bliss").exists());
    assert!(!drive.path().join("dz/plants_sakhal").exists());
}

#[test]
fn a_missing_plant_archive_is_named() {
    let f = fixture();
    std::fs::remove_file(f.env.server.join("addons/plants_bliss.pbo")).unwrap();
    let drive = tempfile::tempdir().unwrap();
    let error = unpack_plants(
        &f.env.server,
        &["dz\\plants_bliss\\tree\\t_x.p3d"],
        drive.path(),
    )
    .unwrap_err();
    assert!(matches!(error, CatalogReadError::MissingArchive { .. }));
    let text = error.to_string();
    assert!(text.contains("plants_bliss.pbo"), "{text}");
    assert!(text.contains("t_x.p3d"), "{text}");
}

#[test]
fn the_catalog_has_the_library_beside_the_game() {
    let f = fixture();
    let game = tree_catalog(&f.env.tools(), &f.cache).unwrap();
    let all = plant_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(all.warnings, game.warnings);
    assert!(all.models.is_sorted_by(|a, b| a.path < b.path));
    let (ours, others): (Vec<TreeModel>, Vec<TreeModel>) = all
        .models
        .into_iter()
        .partition(|m| m.pbo == "naves_plants.pbo");
    assert_eq!(others, game.models);
    let expected: Vec<TreeModel> = LIBRARY
        .iter()
        .map(|m| TreeModel {
            path: m.path.to_owned(),
            bbox_min: m.bbox_min,
            bbox_max: m.bbox_max,
            pbo: "naves_plants.pbo".to_owned(),
        })
        .collect();
    assert_eq!(ours, expected);
}

/// The library is part of the program: a cache with it would keep the models of an older version.
#[test]
fn the_cache_holds_no_library_model() {
    let f = fixture();
    plant_catalog(&f.env.tools(), &f.cache).unwrap();
    let cached = std::fs::read_to_string(f.cache.join("catalog/trees.json")).unwrap();
    assert!(cached.contains("t_piceaabies_3f"));
    assert!(!cached.contains("mugo"), "{cached}");
    // read from the cache now
    let again = plant_catalog(&f.env.tools(), &f.cache).unwrap();
    assert_eq!(again.models.len(), 5 + LIBRARY.len());
}
