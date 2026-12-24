// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The world's `config.cpp`, generated as text.
//!
//! The world inherits the world class of its climate (`class <world>: <class>`, `Enoch` for a temperate map) so
//! that sky, clouds, weather, ocean and terrain materials come from the game by reference, not copied (without them
//! the game client crashes when it starts drawing the world). Livonia's navmesh and holes are replaced by empty
//! classes. The field list is what `tools/bridge-experiment/config.cpp` needed for binarize and a 1.30 server to
//! load a world, see `docs/formats/binarize-world.md`. The text contains no Bohemia content, only paths
//! that refer to files of the game.

use std::collections::BTreeSet;

use naves_core::heightmap::Heightmap;
use naves_core::ident::ascii_name;
use naves_core::osmkind::PlaceName;
use naves_core::project::Project;

use crate::scripts::MISSION_SCRIPT_DIR;

/// The map grid zoom levels of the in-game map.
const GRID_ZOOMS: &str = r#"            class Zoom1 {
                zoomMax = 0.15;
                format = "XY";
                formatX = "000";
                formatY = "000";
                stepX = 100;
                stepY = -100;
            };
            class Zoom2 {
                zoomMax = 0.85;
                format = "XY";
                formatX = "00";
                formatY = "00";
                stepX = 1000;
                stepY = -1000;
            };
            class Zoom3 {
                zoomMax = 1e30;
                format = "XY";
                formatX = "0";
                formatY = "0";
                stepX = 10000;
                stepY = -10000;
            };"#;

/// A value of a config string: `"` is written doubled, a control character becomes a space.
fn quoted(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .replace('"', "\"\"")
}

/// The `class Name_<id>` entries of `class Names`, one per place, each led by a line break.
fn names_classes(names: &[PlaceName]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for place in names {
        // the OSM id as a class name: `n123`; a negative id (an unsaved edit) has `m` for its sign
        let id = place.osm_id.replace('-', "m");
        let name = quoted(&place.name);
        let kind = place.kind.config_type();
        let (x, y) = (place.x, place.y);
        // writing to a String cannot fail
        let _ = write!(
            out,
            "\n            class Name_{id} {{\n                name = \"{name}\";\n                \
             position[] = {{{x:.2}, {y:.2}}};\n                type = \"{kind}\";\n            }};"
        );
    }
    out
}

/// The in-game path prefix of a world: `naves\worlds\<world>`.
#[must_use]
pub fn prefix(world: &str) -> String {
    format!("naves\\worlds\\{world}")
}

/// `value` as the config text writes the height of the seed: a `{:.2}` number, as an `f64` for the report.
/// Both places go through here, so the config and `build/report.json` cannot disagree.
fn two_decimals(value: f32) -> f64 {
    // the text of a `{:.2}` number is a number again, so the fallback is never used
    format!("{value:.2}").parse().unwrap_or(f64::from(value))
}

/// The seed of the world's navigation mesh, `[x, y, z]`: the middle of the map, at the height of the ground
/// there.
///
/// `DayZDiag`'s navmesh data server sends the seed at height 0 (see `docs/formats/navmesh-data-server.md`),
/// and the island filter of `dayzmake-core` looks for a polygon within 30 m of the seed only. On a map whose
/// ground is far from the water line that filter would find nothing and be skipped, so `naves navmesh` passes
/// this seed to the generator, recorded in `build/report.json`.
#[must_use]
pub(crate) fn navmesh_seed(project: &Project, hm: &Heightmap) -> [f64; 3] {
    let half = project.map_size_m() / 2.0;
    [half, two_decimals(hm.sample(half, half).height), half]
}

/// The `config.cpp` text of the project's world; `hm` supplies the highest point for `centerPosition`.
#[must_use]
pub fn world_config(project: &Project, hm: &Heightmap) -> String {
    world_config_with(project, hm, false, &[], &[])
}

/// The `requiredAddons` of the world: the addons every world of Náves needs, the world addon that defines the class
/// it inherits, the road pieces when the world has roads, and the surface packs its tile materials name, sorted and
/// each once.
fn required_addons(
    project: &Project,
    road_objects: bool,
    surface_addons: &[&str],
    model_addons: &[String],
) -> String {
    let mut addons: BTreeSet<&str> = BTreeSet::from([
        "DZ_Data",
        // the mod ships a mission script (see `crate::scripts`), so the game's own scripts come first
        "DZ_Scripts",
        "DZ_Surfaces_Bliss",
        project.climate.world_addon(),
    ]);
    if road_objects {
        addons.insert("DZ_Structures_Roads");
    }
    addons.extend(surface_addons.iter().copied());
    // the game compares class names without case; the addons of the models keep their load order at the end
    let mut seen: BTreeSet<String> = addons.iter().map(|a| a.to_ascii_lowercase()).collect();
    let more = model_addons
        .iter()
        .map(String::as_str)
        .filter(|addon| seen.insert(addon.to_ascii_lowercase()));
    addons
        .iter()
        .copied()
        .chain(more)
        .map(|addon| format!("\"{addon}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Like [`world_config`]. With `road_objects` the world lists the addon of the road pieces among the ones it
/// requires, so that the game loads their models. `names` become the entries of `class Names` next to `Center`, which
/// the in-game map shows as place names. `surface_addons` are the surface packs the tile materials of the map name
/// (see [`crate::layers::LayerSet::addons`]), which the world has to require as well.
#[must_use]
pub fn world_config_with(
    project: &Project,
    hm: &Heightmap,
    road_objects: bool,
    names: &[PlaceName],
    surface_addons: &[&str],
) -> String {
    world_config_declaring(project, hm, road_objects, names, surface_addons, &[])
}

/// [`world_config_with`] with `model_addons`, the addons of the archives that the models of the world come from.
#[must_use]
pub(crate) fn world_config_declaring(
    project: &Project,
    hm: &Heightmap,
    road_objects: bool,
    names: &[PlaceName],
    surface_addons: &[&str],
    model_addons: &[String],
) -> String {
    let addons = required_addons(project, road_objects, surface_addons, model_addons);
    let world = &project.world;
    let base = project.climate.world_class();
    let map = project.map_size_m();
    let top = hm.min_max().1;
    // The generation seed must lie on a polygon of the world: dayzmake-core only picks up the island of
    // the seed within 30 m of it, and skips the island filter for a seed that is nowhere near the ground.
    let [half, ground, _] = navmesh_seed(project, hm);
    let shown = ascii_name(&project.name);
    let shown = if shown.is_empty() {
        world.as_str()
    } else {
        shown.as_str()
    };
    let path = prefix(world);
    // the game names the folders of a script module with forward slashes, below the PBO prefix
    let script_path = format!("{}/{}", path.replace('\\', "/"), MISSION_SCRIPT_DIR);
    let names = names_classes(names);
    // the game counts latitude positive to the south (Livonia -54, Chernarus -56)
    let (lat, lon) = (-project.area.center_lat, project.area.center_lon);
    format!(
        r#"class CfgPatches {{
    class naves_{world} {{
        units[] = {{}};
        weapons[] = {{}};
        requiredVersion = 1.14;
        requiredAddons[] = {{{addons}}};
    }};
}};
class CfgMods {{
    class naves_{world} {{
        name = "{shown}";
        type = "mod";
        dependencies[] = {{"Mission"}};
        class defs {{
            class missionScriptModule {{
                value = "";
                files[] = {{"{script_path}"}};
            }};
        }};
    }};
}};
class CfgWorldList {{
    class {world} {{}};
}};
class CfgWorlds {{
    class CAWorld;
    class {base}: CAWorld {{
        class Navmesh {{
            class GenParams;
        }};
    }};
    class {world}: {base} {{
        access = 3;
        description = "{shown}";
        worldName = "{path}\{world}.wrp";
        ceFiles = "{path}\ce";
        class OutsideTerrain {{
            satellite = "DZ\worlds\enoch\data\enoch_satout_co.paa";
            enableTerrainSynth = 1;
            class Layers {{
                class Layer0 {{
                    nopx = "DZ\surfaces_bliss\data\terrain\en_grass1_nopx.paa";
                    texture = "DZ\surfaces_bliss\data\terrain\en_grass1_ca.paa";
                }};
            }};
        }};
        class Grid {{
            offsetX = 0;
            offsetY = {map};
{GRID_ZOOMS}
        }};
        centerPosition[] = {{{half}, {half}, {top}}};
        clutterGrid = 1.0;
        clutterDist = 125;
        noDetailDist = 65;
        fullDetailDist = 10;
        midDetailTexture = "DZ\worlds\enoch\data\enoch_middle_mco.paa";
        terrainNormalTexture = "DZ\worlds\enoch\data\enoch_global_nohq.paa";
        heightBlendingMode = 1;
        bicubicMode = 1;
        class Navmesh: Navmesh {{
            navmeshName = "{path}\navmesh\{world}.nm";
            class GenParams: GenParams {{
                seedPosition[] = {{{half}, {ground:.2}, {half}}};
            }};
        }};
        class Holes {{}};
        latitude = {lat};
        longitude = {lon};
        class Names {{
            class Center {{
                name = "{shown}";
                position[] = {{{half}, {half}}};
                type = "Village";
            }};{names}
        }};
    }};
}};
"#
    )
}
