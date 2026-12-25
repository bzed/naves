// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fake external tools for tests (feature `test-util`, Unix only): a `proton` that "binarizes" by writing an `OPRW` file, a DayZ Server with a tiny
//! `dayzOffline.enoch` and a Steam folder around them; and a synthetic navmesh capture for the navmesh
//! tests ([`synthetic_capture`]).
//!
//! The CLI tests of the `naves` crate use [`FakeEnv::env`] to run the real binary against these fakes.

use std::fs::File;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dayzmake_core::navmesh::capture::CaptureWriter;
use dayzmake_core::navmesh::testing::synthetic_world;
use dayzmake_core::pbo::{PBO, PackOptions};
use dayzmake_core::warning::Warnings;

use naves_core::project::{ForestObjectSettings, Project};

use crate::build::{BuildError, BuildOutput, build_with};
use crate::generate::{Generated, Stages, generate_with};
use crate::model_catalog::ModPlaces;
use crate::tools::{BinarizeBridge, Tools};

/// The fake `proton`: creates the prefix, then writes an `OPRW` world for every world below `P:`.
///
/// A `DayZDiag_x64.exe` call is the navmesh data server (`navmesh_server`): the fake appends its arguments
/// and the Steam variables to `<fake root>/diag-calls.log`, writes a line into the `-profiles=` folder
/// (converted back from a `Z:` path, `fake.RPT`), writes its PID to `<fake root>/diag-pid` (which stays
/// readable after the stop, unlike the one in the prefix), honours an exit code from
/// `<fake root>/diag-exit-code` and otherwise stays up until it is killed, so a test sees a running server.
const PROTON: &str = r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
diag=no
for a in "$@"; do
  case "$a" in
    *DayZDiag_x64.exe) diag=yes ;;
  esac
done
if [ "$diag" = yes ]; then
  mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx"
  root="$(dirname "$STEAM_COMPAT_CLIENT_INSTALL_PATH")"
  {
    for a in "$@"; do printf '%s\n' "$a"; done
    printf 'STEAM_COMPAT_CLIENT_INSTALL_PATH=%s\n' "$STEAM_COMPAT_CLIENT_INSTALL_PATH"
    printf 'STEAM_COMPAT_DATA_PATH=%s\n' "$STEAM_COMPAT_DATA_PATH"
    printf 'STEAM_COMPAT_INSTALL_PATH=%s\n' "$STEAM_COMPAT_INSTALL_PATH"
    printf 'STEAM_COMPAT_APP_ID=%s\n' "$STEAM_COMPAT_APP_ID"
    printf 'SteamAppId=%s\n' "${SteamAppId-}"
    printf 'SteamGameId=%s\n' "${SteamGameId-}"
  } > "$root/diag-calls.log.part"
  # renamed when it is whole: a test reads it as soon as it is there
  mv "$root/diag-calls.log.part" "$root/diag-calls.log"
  profiles=
  for a in "$@"; do
    case "$a" in
      -profiles=*) profiles="${a#-profiles=}" ;;
    esac
  done
  if [ -n "$profiles" ]; then
    unix="$(printf '%s\n' "$profiles" | sed -e 's/^[A-Za-z]://' -e 's/\\/\//g')"
    mkdir -p "$unix"
    echo "fake navmesh data server started" > "$unix/fake.RPT"
  fi
  if [ -f "$root/diag-exit-code" ]; then exit "$(cat "$root/diag-exit-code")"; fi
  echo "$$" > "$STEAM_COMPAT_DATA_PATH/fake-diag.pid"
  echo "$$" > "$root/diag-pid"
  exec sleep 3600
fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
for d in "$(pwd -P)"/naves/worlds/*/; do
  w="$(basename "$d")"
  [ -f "$d$w.wrp" ] || { echo "no $w.wrp in $d" >&2; exit 7; }
  printf 'OPRW\040\000\000\000' > "$sandbox/out/$w.wrp"
done
{ echo "fake binarize log"
  if [ -d "$(pwd -P)/dz/structures/roads/Parts" ]; then echo "road models on P: yes"; echo "Road 2 dirs: 4"; else echo "road models on P: no"; echo "Road 2 dirs: 0"; fi
  if [ -d "$(pwd -P)/dz/structures_sakhal/roads" ]; then echo "sakhal models on P: yes"; else echo "sakhal models on P: no"; fi
} > "$sandbox/binarize.log"
exit 0"#;

/// The fake `wineserver`: `-k` ends the fake `DayZDiag` of the same prefix (its PID is in the prefix folder,
/// written by the fake `proton`), so that a stop can be observed. Any other call does nothing.
const WINESERVER: &str = r#"if [ "$1" = "-k" ]; then
  pid_file="$WINEPREFIX/../fake-diag.pid"
  if [ -f "$pid_file" ]; then
    pid="$(cat "$pid_file")"
    kill "$pid" 2>/dev/null || true
    rm -f "$pid_file"
  fi
fi
exit 0"#;

const SPAWNS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?>
<playerspawnpoints>
    <fresh>
        <generator_params><grid_density>4</grid_density></generator_params>
        <generator_posbubbles>
            <group name="A"><pos x="1136.6" z="8039.5" /></group>
        </generator_posbubbles>
    </fresh>
    <hop>
        <generator_posbubbles>
            <group name="B"><pos x="10" z="20" /></group>
        </generator_posbubbles>
    </hop>
    <travel>
        <generator_posbubbles>
            <group name="C"><pos x="30" z="40" /></group>
        </generator_posbubbles>
    </travel>
</playerspawnpoints>
"#;

/// A set of fake tools below one folder.
#[derive(Debug, Clone)]
pub struct FakeEnv {
    /// The folder everything lives in.
    pub root: PathBuf,
    /// The fake Steam root.
    pub steam: PathBuf,
    /// The fake DayZ Server install.
    pub server: PathBuf,
}

fn write_script(path: &Path, body: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Write next to the script and rename it into place: a script that is still open for writing cannot be
    // executed ("Text file busy"), and the tests run it immediately after the fixture is made.
    let temporary = path.with_extension("tmp");
    std::fs::write(
        &temporary,
        format!("#!/bin/sh\nPATH=\"$PATH:/usr/bin:/bin\"\n{body}\n"),
    )?;
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&temporary, path)
}

impl FakeEnv {
    /// Creates the fakes below `root`.
    ///
    /// # Errors
    ///
    /// Any I/O error while writing the files.
    pub fn new(root: &Path) -> std::io::Result<FakeEnv> {
        let steam = root.join("steam");
        let common = steam.join("steamapps/common");
        let server = common.join("DayZServer");
        std::fs::create_dir_all(common.join("DayZ Tools/Bin/Binarize"))?;
        std::fs::write(common.join("DayZ Tools/Bin/Binarize/binarize.exe"), "MZ")?;
        std::fs::create_dir_all(common.join("DayZ"))?;
        // the navmesh data server: `navmesh_server` starts this through the fake proton
        std::fs::write(common.join("DayZ/DayZDiag_x64.exe"), "MZ")?;
        write_script(&common.join("Proton Hotfix/proton"), PROTON)?;
        write_script(
            &common.join("Proton Hotfix/files/bin/wineserver"),
            WINESERVER,
        )?;
        // the client's surface and world packs, whose files a build only checks for
        for pbo in [
            "Addons/surfaces_bliss.pbo",
            "sakhal/Addons/surfaces_sakhal.pbo",
            "sakhal/Addons/worlds_sakhal.ebo",
            "nasdara/addons/surfaces_nasdara.pbo",
            "nasdara/addons/worlds_nasdara.ebo",
        ] {
            let path = common.join("DayZ").join(pbo);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(path, "")?;
        }
        let enoch = server.join("mpmissions/dayzOffline.enoch");
        std::fs::create_dir_all(enoch.join("db"))?;
        std::fs::write(enoch.join("cfgplayerspawnpoints.xml"), SPAWNS)?;
        std::fs::write(
            enoch.join("mapgrouppos.xml"),
            "<map><group name=\"x\"/></map>\n",
        )?;
        std::fs::write(enoch.join("cfgeventspawns.xml"), "<eventposdef/>\n")?;
        std::fs::write(enoch.join("init.c"), "void main() {}\n")?;
        std::fs::write(enoch.join("cfgenvironment.xml"), "<env/>\n")?;
        std::fs::create_dir_all(enoch.join("env"))?;
        std::fs::write(
            enoch.join("env/bear_territories.xml"),
            "<territory-type/>\n",
        )?;
        std::fs::write(enoch.join("db/types.xml"), "<types/>\n")?;
        std::fs::create_dir_all(root.join("sandboxes"))?;
        write_pbo_trees(&root.join("pbo-trees"))?;
        let env = FakeEnv {
            root: root.to_path_buf(),
            steam,
            server,
        };
        env.repack()?;
        env.empty_plants()?;
        Ok(env)
    }

    /// `addons/plants.pbo` of the server install, which the vegetation needs, without a plant in it: a test with
    /// plants writes its own over it.
    fn empty_plants(&self) -> std::io::Result<()> {
        let tree = tempfile::tempdir()?;
        std::fs::write(tree.path().join("$PBOPREFIX$"), "DZ\\plants")?;
        let mut warnings = Warnings::new();
        let packed = PBO::from_directory(tree.path(), &PackOptions::pack(), None, &mut warnings)?;
        let mut bytes = Vec::new();
        packed.write(&mut bytes)?;
        std::fs::write(self.server.join("addons/plants.pbo"), bytes)
    }

    /// Packs the trees below `<root>/pbo-trees/` into the road archives of the fake server (real PBOs, with the
    /// prefix of the tree's `$PBOPREFIX$` file). Call it again after a test changed a tree. An archive whose
    /// tree is missing is left as it is.
    ///
    /// # Errors
    ///
    /// Any I/O error while packing or writing.
    pub fn repack(&self) -> std::io::Result<()> {
        for (tree, pbo) in [
            ("structures_roads", "addons/structures_roads.pbo"),
            ("structures_industrial", "addons/structures_industrial.pbo"),
            ("structures_sakhal", "sakhal/addons/structures_sakhal.pbo"),
            ("structures_rail", "addons/structures_rail.pbo"),
            ("structures_rail_bliss", "addons/structures_rail_bliss.pbo"),
            ("water", "addons/water.pbo"),
            ("water_bliss", "addons/water_bliss.pbo"),
        ] {
            let tree = self.root.join("pbo-trees").join(tree);
            if !tree.is_dir() {
                continue;
            }
            let mut warnings = Warnings::new();
            let packed = PBO::from_directory(&tree, &PackOptions::pack(), None, &mut warnings)?;
            let path = self.server.join(pbo);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut bytes = Vec::new();
            packed.write(&mut bytes)?;
            std::fs::write(path, bytes)?;
        }
        Ok(())
    }

    /// The fake tools as a [`Tools`] value.
    #[must_use]
    pub fn tools(&self) -> Tools {
        let common = self.steam.join("steamapps/common");
        Tools {
            dayz_server: self.server.clone(),
            cache_dir: self.root.join("cache"),
            mods: ModPlaces::of(std::slice::from_ref(&self.steam), None),
            binarize: BinarizeBridge {
                steam_root: self.steam.clone(),
                dayz_tools: common.join("DayZ Tools"),
                dayz: common.join("DayZ"),
                proton: common.join("Proton Hotfix/proton"),
                sandbox_base: self.root.join("sandboxes"),
                timeout: Duration::from_mins(1),
            },
        }
    }

    /// Environment variables that make [`Tools::locate`] find these fakes, and that keep the sandboxes of a
    /// run below [`FakeEnv::root`] instead of the system's temporary folder.
    #[must_use]
    pub fn env(&self) -> Vec<(&'static str, PathBuf)> {
        vec![
            ("STEAM_ROOT", self.steam.clone()),
            ("DAYZ_SERVER", self.server.clone()),
            ("NAVES_SANDBOX_BASE", self.root.join("sandboxes")),
        ]
    }

    /// Replaces the fake `proton` by a script with the given body (for binarize log tests).
    ///
    /// # Errors
    ///
    /// Any I/O error while writing the script.
    pub fn replace_proton(&self, body: &str) -> std::io::Result<()> {
        write_script(
            &self.steam.join("steamapps/common/Proton Hotfix/proton"),
            body,
        )
    }
}

/// The archive a synthetic model's path belongs to, its prefix as the game spells it, and the path inside it.
fn archive_of(path: &str) -> Option<(&'static str, &'static str, &str)> {
    [
        (
            "structures_roads",
            "DZ\\structures\\roads",
            "dz\\structures\\roads\\",
        ),
        (
            "structures_sakhal",
            "DZ\\structures_sakhal",
            "dz\\structures_sakhal\\",
        ),
        (
            "structures_industrial",
            "DZ\\structures\\industrial",
            "dz\\structures\\industrial\\",
        ),
        (
            "structures_rail",
            "DZ\\structures\\rail",
            "dz\\structures\\rail\\",
        ),
        (
            "structures_rail_bliss",
            "DZ\\structures_bliss\\rail",
            "dz\\structures_bliss\\rail\\",
        ),
        ("water", "DZ\\water", "dz\\water\\"),
        ("water_bliss", "DZ\\water_bliss", "dz\\water_bliss\\"),
    ]
    .into_iter()
    .find_map(|(pbo, prefix, key)| path.strip_prefix(key).map(|rest| (pbo, prefix, rest)))
}

/// `bridge_stone_25` as `Bridge_Stone_25`, `parts` as `Parts`: the game's files are mixed case. The road
/// pieces keep their lower-case names.
fn game_case(name: &str, capitalise: bool) -> String {
    if !capitalise {
        return name.to_string();
    }
    name.split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("_")
}

pub use naves_core::catalog::testing::SYNTHETIC_CENTRE;

/// Writes the content of the seven archives the catalog reads, with synthetic models of all pieces,
/// junctions, bridges, panels, the pipe and the water models, below `dir/<archive>/` (`structures_roads/Parts/`,
/// `.../Bridges/` and so on, in the mixed case of the game's files), each tree with its prefix in a file
/// `$PBOPREFIX$`.
///
/// # Errors
///
/// Any I/O error while writing the files.
pub fn write_pbo_trees(dir: &Path) -> std::io::Result<()> {
    for (path, model) in naves_core::catalog::testing::synthetic_models() {
        let Some((pbo, prefix, rest)) = archive_of(&path) else {
            continue;
        };
        let tree = dir.join(pbo);
        std::fs::create_dir_all(&tree)?;
        std::fs::write(tree.join("$PBOPREFIX$"), prefix)?;
        let parts: Vec<&str> = rest.split('\\').collect();
        let mut target = tree.clone();
        for (i, part) in parts.iter().enumerate() {
            let is_file = i + 1 == parts.len();
            // the road and the water pieces keep their lower-case names
            let piece = is_file && (rest.starts_with("parts\\") || pbo.starts_with("water"));
            let part = part.strip_suffix(".p3d").unwrap_or(part);
            // the Sakhal archive spells its folders in lower case
            let folder_case = is_file || pbo != "structures_sakhal";
            let name = game_case(part, !piece && folder_case);
            target = target.join(if is_file { format!("{name}.p3d") } else { name });
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let points: Vec<(&str, [f32; 3])> = model
            .memory
            .iter()
            .filter_map(|(name, v)| v.first().map(|p| (name.as_str(), *p)))
            .collect();
        let faces: Vec<Vec<u16>> = model
            .geometry_faces
            .iter()
            .map(|t| {
                t.iter()
                    .map(|i| u16::try_from(*i).unwrap_or(u16::MAX))
                    .collect()
            })
            .collect();
        std::fs::write(
            target,
            naves_formats::odol::synthetic::model_bytes_with_centre(
                &points,
                model.geometry.as_deref().unwrap_or_default(),
                &faces,
                &model.roadway,
                SYNTHETIC_CENTRE,
            ),
        )?;
    }
    Ok(())
}

/// Writes dayzmake-core's synthetic navmesh world (3 x 3 tiles of 50 m) as a `.dzgeo` capture to `path`.
///
/// The `naves` CLI tests use it to feed `naves navmesh` a capture instead of a running `DayZDiag` data
/// server.
///
/// # Errors
///
/// Any I/O error while writing the file.
pub fn synthetic_capture(path: &Path) -> std::io::Result<()> {
    let (params, tiles) = synthetic_world();
    let mut writer = CaptureWriter::new(File::create(path)?, &params)?;
    for tile in &tiles {
        writer.add(tile)?;
    }
    Ok(())
}

/// [`crate::build::build`] without the plants ([`Stages::NO_PLANTS`]): for tests that do not look at them, as it is
/// much faster.
///
/// # Errors
/// As [`crate::build::build`].
pub fn build_without_plants(
    project_dir: &Path,
    tools: &Tools,
    progress: &dyn Fn(&str),
) -> Result<BuildOutput, BuildError> {
    build_with(project_dir, tools, Stages::NO_PLANTS, progress)
}

/// [`crate::generate::generate`] without the plants, as [`build_without_plants`].
///
/// # Errors
/// As [`crate::generate::generate`].
pub fn generate_without_plants(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    progress: &dyn Fn(&str),
) -> Result<Generated, BuildError> {
    generate_with(project_dir, project, tools, Stages::NO_PLANTS, progress)
}

/// Sets `project` to get no forest objects and no rocks: for tests of other things on a fake install, which has none
/// of their models.
pub fn without_forest_objects_and_rocks(project: &mut Project) {
    project.forest_objects = ForestObjectSettings {
        hunting_stand: 0.0,
        feed_shack: 0.0,
        feed_rack: 0.0,
        beetle_trap: 0.0,
        anthill: 0.0,
        wood_piles: 0.0,
    };
    project.rocks.density = 0.0;
}
