// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Proton binarize bridge, tested against a fake `proton` script.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "test helper code; failing loudly is the point, and the positions are small"
)]

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dayzmake_core::measure::ModelShape;
use dayzmake_core::p3d::{Face, LOD, P3D, Point, Vertex};
use naves_core::objects::{PlacedObject, piece_transform};
use naves_export::game_files::GameFiles;
use naves_export::tools::{BinarizeBridge, ToolError, Tools};
use naves_formats::wrp8::{EditableWorld, WorldObject};

/// Serialises the tests of this file. Writing a script and executing it while another thread forks
/// fails with "Text file busy" (the child inherits the open write handle until it execs).
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn script(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A fake Steam root with DayZ Tools and a Proton whose `proton` script runs `proton_body`.
fn fake_steam(root: &Path, proton_body: &str) -> PathBuf {
    let steam = root.join("steam");
    let common = steam.join("steamapps/common");
    std::fs::create_dir_all(common.join("DayZ Tools/Bin/Binarize")).unwrap();
    std::fs::write(common.join("DayZ Tools/Bin/Binarize/binarize.exe"), "MZ").unwrap();
    std::fs::create_dir_all(common.join("DayZ")).unwrap();
    std::fs::create_dir_all(common.join("DayZServer/mpmissions")).unwrap();
    script(&common.join("Proton Hotfix/proton"), proton_body);
    script(&common.join("Proton Hotfix/files/bin/wineserver"), "exit 0");
    steam
}

fn env_of(pairs: Vec<(&'static str, PathBuf)>) -> impl Fn(&str) -> Option<OsString> {
    move |key| {
        pairs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone().into_os_string())
    }
}

/// A proton stub: creates the prefix on `cmd.exe /c exit`, otherwise runs `on_binarize` in the sandbox.
fn proton_stub(on_binarize: &str) -> String {
    format!(
        r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
dev="$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"
[ -L "$dev/z:" ] && [ "$(readlink "$dev/z:")" = "$sandbox" ] || {{ echo "z: not confined" >&2; exit 9; }}
[ -L "$dev/p:" ] && [ "$(readlink "$dev/p:")" = "$(pwd -P)" ] || {{ echo "p: is not the cwd" >&2; exit 9; }}
[ -f "$sandbox/Binarize/binarize.exe" ] || {{ echo "no Binarize copy" >&2; exit 9; }}
case "$4" in *'P:\naves\worlds\w'*) ;; *) echo "bad command: $4" >&2; exit 9;; esac
{on_binarize}"#
    )
}

fn bridge(steam: &Path, base: &Path, timeout: Duration) -> BinarizeBridge {
    BinarizeBridge {
        steam_root: steam.to_path_buf(),
        dayz_tools: steam.join("steamapps/common/DayZ Tools"),
        dayz: steam.join("steamapps/common/DayZ"),
        proton: steam.join("steamapps/common/Proton Hotfix/proton"),
        sandbox_base: base.to_path_buf(),
        timeout,
    }
}

fn staging(root: &Path) -> PathBuf {
    let p = root.join("staging");
    std::fs::create_dir_all(p.join("naves/worlds/w")).unwrap();
    std::fs::write(p.join("naves/worlds/w/w.wrp"), "8WVR").unwrap();
    p
}

fn leftovers(base: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(base)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect()
}

#[test]
fn locates_everything_from_the_environment() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(dir.path(), "exit 0");
    let env = env_of(vec![("STEAM_ROOT", steam.clone())]);
    let tools = Tools::locate_with(&env, None).unwrap();
    assert_eq!(
        tools.binarize.dayz_tools,
        steam.join("steamapps/common/DayZ Tools")
    );
    assert_eq!(
        tools.binarize.proton,
        steam.join("steamapps/common/Proton Hotfix/proton")
    );
    assert_eq!(tools.dayz_server, steam.join("steamapps/common/DayZServer"));
}

#[test]
fn dayz_server_variable_wins_and_missing_server_is_named() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(dir.path(), "exit 0");
    let server = dir.path().join("my server");
    std::fs::create_dir_all(server.join("mpmissions")).unwrap();
    let env = env_of(vec![
        ("STEAM_ROOT", steam.clone()),
        ("DAYZ_SERVER", server.clone()),
    ]);
    assert_eq!(Tools::locate_with(&env, None).unwrap().dayz_server, server);
    std::fs::remove_dir_all(steam.join("steamapps/common/DayZServer")).unwrap();
    let env = env_of(vec![("STEAM_ROOT", steam)]);
    match Tools::locate_with(&env, None) {
        Err(ToolError::Missing { tool, env, .. }) => {
            assert_eq!((tool, env), ("DayZ Server", "DAYZ_SERVER"));
        }
        other => panic!("expected Missing DayZ Server, got {other:?}"),
    }
}

#[test]
fn explicit_variables_win() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(dir.path(), "exit 0");
    let other_tools = dir.path().join("my tools");
    std::fs::create_dir_all(other_tools.join("Bin/Binarize")).unwrap();
    let env = env_of(vec![
        ("STEAM_ROOT", steam),
        ("DAYZ_TOOLS", other_tools.clone()),
    ]);
    assert_eq!(
        Tools::locate_with(&env, None).unwrap().binarize.dayz_tools,
        other_tools
    );
}

#[test]
fn the_dayzmake_and_armake2_variables_are_ignored() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(dir.path(), "exit 0");
    // neither a wrong nor a missing path in them matters: nothing runs dayzmake any more
    let env = env_of(vec![
        ("DAYZMAKE", dir.path().join("gone/dayzmake")),
        ("ARMAKE2", dir.path().join("gone/armake2")),
        ("STEAM_ROOT", steam),
    ]);
    assert!(Tools::locate_with(&env, None).is_ok());
}

#[test]
fn missing_dayz_tools_is_named() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let empty_steam = dir.path().join("empty-steam");
    std::fs::create_dir_all(&empty_steam).unwrap();
    let env = env_of(vec![("STEAM_ROOT", empty_steam)]);
    match Tools::locate_with(&env, None) {
        Err(ToolError::Missing { tool, env, .. }) => {
            assert_eq!((tool, env), ("DayZ Tools", "DAYZ_TOOLS"));
        }
        other => panic!("expected Missing DayZ Tools, got {other:?}"),
    }
}

#[test]
fn missing_proton_is_named() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(dir.path(), "exit 0");
    std::fs::remove_dir_all(steam.join("steamapps/common/Proton Hotfix")).unwrap();
    let env = env_of(vec![("STEAM_ROOT", steam)]);
    match Tools::locate_with(&env, None) {
        Err(ToolError::Missing { tool, env, .. }) => assert_eq!((tool, env), ("Proton", "PROTON")),
        other => panic!("expected Missing Proton, got {other:?}"),
    }
}

#[test]
fn missing_steam_is_named() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let env = env_of(vec![]);
    // an empty home folder has no Steam in it
    match Tools::locate_with(&env, Some(dir.path().join("home"))) {
        Err(ToolError::Missing { tool, env, .. }) => {
            assert_eq!((tool, env), ("Steam", "STEAM_ROOT"));
        }
        other => panic!("expected Missing Steam, got {other:?}"),
    }
}

#[test]
fn binarizes_with_fake_proton() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let ok = r#"printf 'OPRW\040\000\000\000' > "$sandbox/out/w.wrp"; echo "fake log" > "$sandbox/binarize.log"; exit 0"#;
    let steam = fake_steam(dir.path(), &proton_stub(ok));
    let base = dir.path().join("sandboxes");
    std::fs::create_dir_all(&base).unwrap();
    let out = dir.path().join("out");
    let world = bridge(&steam, &base, Duration::from_secs(30))
        .binarize_world(&staging(dir.path()), "naves\\worlds\\w", "w", &out)
        .unwrap();
    assert_eq!(world, out.join("w.wrp"));
    assert_eq!(&std::fs::read(&world).unwrap()[..4], b"OPRW");
    assert_eq!(
        std::fs::read_to_string(out.join("binarize.log"))
            .unwrap()
            .trim(),
        "fake log"
    );
    assert!(
        leftovers(&base).is_empty(),
        "the sandbox is deleted on success"
    );
}

#[test]
fn failing_binarize_keeps_sandbox_and_log() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(
        dir.path(),
        &proton_stub(r#"echo "boom" > "$sandbox/binarize.log"; exit 3"#),
    );
    let base = dir.path().join("sandboxes");
    std::fs::create_dir_all(&base).unwrap();
    let out = dir.path().join("out");
    let err = bridge(&steam, &base, Duration::from_secs(30))
        .binarize_world(&staging(dir.path()), "naves\\worlds\\w", "w", &out)
        .unwrap_err();
    match &err {
        ToolError::Binarize { code, log, sandbox } => {
            assert_eq!(*code, 3);
            assert_eq!(log, &out.join("binarize.log"));
            assert!(
                sandbox.starts_with(&base) && sandbox.exists(),
                "kept for inspection"
            );
        }
        other => panic!("expected Binarize, got {other:?}"),
    }
    assert!(err.to_string().contains("binarize.log"), "{err}");
    assert_eq!(
        std::fs::read_to_string(out.join("binarize.log"))
            .unwrap()
            .trim(),
        "boom"
    );
}

#[test]
fn success_without_a_world_is_an_error() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(dir.path(), &proton_stub("exit 0"));
    let base = dir.path().join("sandboxes");
    std::fs::create_dir_all(&base).unwrap();
    let err = bridge(&steam, &base, Duration::from_secs(30))
        .binarize_world(
            &staging(dir.path()),
            "naves\\worlds\\w",
            "w",
            &dir.path().join("out"),
        )
        .unwrap_err();
    assert!(matches!(err, ToolError::NoWorld { .. }), "{err}");
}

#[test]
fn output_that_is_not_oprw_is_an_error() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(
        dir.path(),
        &proton_stub(r#"printf '8WVR' > "$sandbox/out/w.wrp"; exit 0"#),
    );
    let base = dir.path().join("sandboxes");
    std::fs::create_dir_all(&base).unwrap();
    let err = bridge(&steam, &base, Duration::from_secs(30))
        .binarize_world(
            &staging(dir.path()),
            "naves\\worlds\\w",
            "w",
            &dir.path().join("out"),
        )
        .unwrap_err();
    assert!(matches!(err, ToolError::NoWorld { .. }), "{err}");
}

#[test]
fn hanging_tool_times_out() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(dir.path(), &proton_stub("exec sleep 60"));
    let base = dir.path().join("sandboxes");
    std::fs::create_dir_all(&base).unwrap();
    let started = std::time::Instant::now();
    let err = bridge(&steam, &base, Duration::from_secs(1))
        .binarize_world(
            &staging(dir.path()),
            "naves\\worlds\\w",
            "w",
            &dir.path().join("out"),
        )
        .unwrap_err();
    assert!(matches!(err, ToolError::Timeout { .. }), "{err}");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the tool was stopped, not waited for"
    );
}

#[test]
fn unsafe_names_are_rejected_before_anything_runs() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let steam = fake_steam(dir.path(), "exit 99");
    let base = dir.path().join("sandboxes");
    std::fs::create_dir_all(&base).unwrap();
    for (prefix, world) in [
        ("naves\\worlds\\w & calc", "w"),
        ("naves\\worlds\\w", "w\"x"),
        ("", "w"),
    ] {
        let err = bridge(&steam, &base, Duration::from_secs(5))
            .binarize_world(&staging(dir.path()), prefix, world, &dir.path().join("out"))
            .unwrap_err();
        assert!(
            matches!(err, ToolError::BadName(_)),
            "{prefix} {world}: {err}"
        );
    }
    assert_eq!(leftovers(&base), [] as [std::path::PathBuf; 0]);
}

/// Writes the world `bridgetest` with `objects` on flat ground below `world`, as the bridge experiment has it.
fn write_flat_world(world: &Path, objects: Vec<WorldObject>) {
    std::fs::create_dir_all(world).unwrap();
    let w = EditableWorld {
        land_range_x: 64,
        land_range_y: 64,
        terrain_range_x: 256,
        terrain_range_y: 256,
        cell_size: 25.0,
        elevation: vec![100.0; 256 * 256],
        material_index: vec![1; 64 * 64],
        materials: vec![
            String::new(),
            "naves\\worlds\\bridgetest\\data\\layers\\p_000-000.rvmat".to_string(),
        ],
        objects,
    };
    let mut bytes = Vec::new();
    w.write(&mut bytes).unwrap();
    std::fs::write(world.join("bridgetest.wrp"), bytes).unwrap();
    let experiment = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/bridge-experiment");
    std::fs::copy(experiment.join("config.cpp"), world.join("config.cpp")).unwrap();
    let layers = world.join("data/layers");
    std::fs::create_dir_all(&layers).unwrap();
    std::fs::copy(
        experiment.join("p_000-000.rvmat"),
        layers.join("p_000-000.rvmat"),
    )
    .unwrap();
}

#[test]
#[ignore = "needs Steam, DayZ Tools and Proton"]
fn binarizes_flat_world() {
    let _serial = serial();
    let tools = Tools::locate().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let world = dir.path().join("P/naves/worlds/bridgetest");
    write_flat_world(&world, Vec::new());
    let out = dir.path().join("out");
    let wrp = tools
        .binarize
        .binarize_world(
            &dir.path().join("P"),
            "naves\\worlds\\bridgetest",
            "bridgetest",
            &out,
        )
        .unwrap();
    let head = std::fs::read(wrp).unwrap();
    assert_eq!(&head[..4], b"OPRW");
    assert_eq!(&head[4..8], &32u32.to_le_bytes());
}

/// `target` as a path relative to the current directory.
fn relative_to_cwd(target: &Path) -> PathBuf {
    let cwd = std::env::current_dir().unwrap();
    let mut out = PathBuf::new();
    for _ in cwd.components().skip(1) {
        out.push("..");
    }
    out.join(target.strip_prefix("/").unwrap())
}

/// The tools run in other working directories, so a relative path from the environment has to be resolved early.
#[test]
fn relative_tool_paths_become_absolute() {
    let _lock = serial();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let steam = fake_steam(&root, "exit 0");
    let proton = steam.join("steamapps/common/Proton Hotfix/proton");
    let env = env_of(vec![
        ("STEAM_ROOT", steam.clone()),
        ("PROTON", relative_to_cwd(&proton)),
        (
            "DAYZ_TOOLS",
            relative_to_cwd(&steam.join("steamapps/common/DayZ Tools")),
        ),
    ]);
    let tools = Tools::locate_with(&env, None).unwrap();
    assert!(tools.binarize.proton.is_absolute());
    assert!(tools.binarize.dayz_tools.is_absolute());
    assert!(tools.dayz_server.is_absolute());
}

#[test]
fn steam_is_found_in_the_windows_program_folder() {
    let _lock = serial();
    let dir = tempfile::tempdir().unwrap();
    let programs = dir.path().join("Program Files (x86)");
    let steam = programs.join("Steam");
    std::fs::rename(fake_steam(&programs, "exit 0"), &steam).unwrap();
    let env = env_of(vec![("ProgramFiles(x86)", programs.clone())]);
    let tools = Tools::locate_with(&env, None).unwrap();
    assert_eq!(tools.binarize.steam_root, steam);
}

/// The unit MLOD box of the measurement: x 4..6, y 1..5, z -9..-3, so its bounding centre is (5, 3, -6).
fn mlod_box() -> Vec<u8> {
    let (mut lod, mut p3d) = (LOD::new(1.0), P3D::new(257));
    let corners = [(4.0, 6.0), (1.0, 5.0), (-9.0, -3.0)];
    for i in 0..8_u32 {
        let mut point = Point::new();
        let pick = |axis: usize, bit: u32| {
            let (low, high) = corners[axis];
            if i & bit == 0 { low } else { high }
        };
        point.coords = (pick(0, 1), pick(1, 2), pick(2, 4));
        lod.points.push(point);
    }
    lod.face_normals.push((0.0, 1.0, 0.0));
    for quad in [
        [0, 1, 3, 2],
        [4, 6, 7, 5],
        [0, 4, 5, 1],
        [2, 3, 7, 6],
        [0, 2, 6, 4],
        [1, 5, 7, 3],
    ] {
        let mut face = Face::new();
        face.vertices = quad
            .iter()
            .map(|&point_index| {
                let mut vertex = Vertex::new();
                vertex.point_index = point_index;
                vertex.normal_index = 0;
                vertex
            })
            .collect();
        lod.faces.push(face);
    }
    p3d.lods.push(lod);
    let mut bytes = Vec::new();
    p3d.write(&mut bytes).unwrap();
    bytes
}

/// The positions of the transforms of `world` whose 3x3 part is `rotation` and whose position is near `near`.
fn positions_of(world: &[u8], rotation: [f32; 9], near: [f32; 3]) -> Vec<[f32; 3]> {
    let mut found = Vec::new();
    for window in world.windows(48) {
        let value = |i: usize| f32::from_le_bytes(window[i * 4..i * 4 + 4].try_into().unwrap());
        if (0..9).all(|i| (value(i) - rotation[i]).abs() < 1e-4) {
            let position = [value(9), value(10), value(11)];
            if (0..3).all(|i| (position[i] - near[i]).abs() < 60.0) {
                found.push(position);
            }
        }
    }
    found
}

/// An object of the measurement: the model, yaw, scale, the written position and the 3x3 of its transform.
type Written = (String, f64, f64, [f64; 3], [f32; 9]);

/// Six objects of each of `models` (path, bounding centre, bytes), at places that can be told apart.
fn measured_objects(models: &[(String, [f32; 3], Vec<u8>)]) -> (Vec<WorldObject>, Vec<Written>) {
    let mut objects = Vec::new();
    let mut expected = Vec::new();
    for (row, (path, centre, _)) in models.iter().enumerate() {
        for (column, (yaw, scale)) in [
            (0.0, 1.0),
            (30.0, 1.0),
            (90.0, 1.0),
            (0.0, 2.0),
            (30.0, 2.0),
            (90.0, 2.0),
        ]
        .into_iter()
        .enumerate()
        {
            let (x, z) = (150.0 + 230.0 * column as f64, 200.0 + 350.0 * row as f64);
            let object = PlacedObject {
                id: None,
                model: path.clone(),
                x,
                y: z,
                yaw: f64::to_radians(yaw),
                scale,
            };
            let transform = piece_transform(&object, 100.0);
            let rotation = std::array::from_fn(|i| transform[i]);
            let [cx, cy, cz] = centre.map(f64::from);
            let shift = scale * cx.abs().max(cy.abs()).max(cz.abs());
            assert!(shift > 1.0, "{path}: a shift by the centre would not show");
            expected.push((path.clone(), yaw, scale, [x, 100.0, z], rotation));
            objects.push(WorldObject {
                transform,
                id: i32::try_from(objects.len() + 1).unwrap(),
                model: path.clone(),
            });
        }
    }
    (objects, expected)
}

/// What `binarize` does with the position of an object: nothing. The world it writes holds the position of the
/// world it reads, also for a plant; the game takes it as the model's bounding centre (see
/// `docs/formats/binarize-world.md`), so the build has to write the centre. Run it inside a headless
/// compositor of its own.
#[test]
#[ignore = "needs Steam, DayZ Tools and Proton"]
fn binarize_keeps_the_written_position() {
    let _serial = serial();
    let tools = Tools::locate().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let drive = dir.path().join("P");
    let world = drive.join("naves/worlds/bridgetest");
    let (files, _) = GameFiles::open(&tools.binarize.dayz, &[]).unwrap();
    let game_models = [
        "dz\\structures\\industrial\\cementworks\\cementworks_milla.p3d",
        "dz\\structures\\rail\\bridges\\rail_bridge_15_3tracks.p3d",
        "dz\\plants\\tree\\t_piceaabies_2f.p3d",
    ];
    let mlod = "navesmod\\box.p3d";
    // (path, bounding centre)
    let mut models = Vec::new();
    for (path, read) in files.read_many(&game_models) {
        let bytes = read.unwrap();
        let centre = ModelShape::read(&bytes).unwrap().center.unwrap();
        models.push((path, centre, bytes));
    }
    models.push((mlod.to_string(), [5.0, 3.0, -6.0], mlod_box()));
    for (path, _, bytes) in &models {
        let file = path
            .split('\\')
            .fold(drive.clone(), |at, part| at.join(part));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }

    let (objects, expected) = measured_objects(&models);
    write_flat_world(&world, objects);
    let out = dir.path().join("out");
    let wrp = tools
        .binarize
        .binarize_world(&drive, "naves\\worlds\\bridgetest", "bridgetest", &out)
        .unwrap();
    let oprw = std::fs::read(wrp).unwrap();

    let mut wrong = Vec::new();
    for (model, yaw, scale, written, rotation) in expected {
        let near = written.map(|v| v as f32);
        let found = positions_of(&oprw, rotation, near);
        let file = model.rsplit('\\').next().unwrap();
        if !matches!(found.as_slice(), [p] if (0..3).all(|i| (p[i] - near[i]).abs() < 0.01)) {
            wrong.push(format!(
                "{file} yaw {yaw} scale {scale}: {written:?} -> {found:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "not at the written position: {wrong:?}");
}
