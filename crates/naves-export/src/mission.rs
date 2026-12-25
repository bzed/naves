// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The server mission: the installed `dayzOffline.enoch` with the player spawn moved onto the new map.
//!
//! The mission is assembled at build time from the user's server install (read-only source) into the
//! build folder and is never committed. The player spawn points become one position, and the positions
//! of Livonia's buildings and events are removed, because they do not exist on the new map.
//!
//! The server spawns loot in a building only if `mapgrouppos.xml` has a `<group>` for it whose name is a group of
//! `mapgroupproto.xml`, so the objects of the world with such a class get one.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::io::Write;
use std::path::{Path, PathBuf};

use naves_formats::wrp8::WorldObject;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, Writer, XmlVersion};
use walkdir::WalkDir;

/// Name of the mission folder that is copied.
const SOURCE_MISSION: &str = "dayzOffline.enoch";

/// The file of the mission that names the classes with loot.
const PROTO: &str = "mapgroupproto.xml";

/// Where that file is below the server install.
pub(crate) const PROTO_PATH: [&str; 3] = ["mpmissions", SOURCE_MISSION, PROTO];

/// The file of the mission with the loot groups of the map.
const GROUP_POS: &str = "mapgrouppos.xml";

/// Errors assembling the mission.
#[derive(Debug, thiserror::Error)]
pub enum MissionError {
    /// The world identifier is not `^[a-z][a-z0-9_]*$`.
    #[error("invalid world identifier {0:?}")]
    BadWorld(String),
    /// The spawn position is not a finite number.
    #[error("the spawn position must be finite")]
    BadSpawn,
    /// The installed `dayzOffline.enoch` is missing.
    #[error("source mission not found: {}", .0.display())]
    SourceMissing(PathBuf),
    /// The target mission folder already exists.
    #[error("{} already exists", .0.display())]
    Exists(PathBuf),
    /// Reading or writing a file failed.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or folder concerned.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// A mission XML file could not be processed.
    #[error("{file}: {message}")]
    Xml {
        /// The file concerned.
        file: String,
        /// What went wrong.
        message: String,
    },
    /// Walking the source folder failed.
    #[error("cannot read the source mission: {0}")]
    Walk(#[from] walkdir::Error),
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> MissionError + '_ {
    move |source| MissionError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn is_world_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A building of the world that gets loot: one entry of `mapgrouppos.xml`.
#[derive(Debug, Clone, PartialEq)]
pub struct LootGroup {
    /// The class, spelled as in `mapgroupproto.xml`.
    pub class: String,
    /// Position x, height, north of the model's bounding centre, as in the world file.
    pub pos: [f32; 3],
    /// Degrees clockwise from north.
    pub yaw_deg: f64,
}

/// The objects whose class (`Land_<file name>`, any case) is a group of `mapgroupproto.xml`, sorted by position
/// (x, z, y), then class.
///
/// `pos` is the position as written to the world: the model's centre. The class is spelled as in the proto file.
/// `proto` is what [`loot_classes`] returns. An object whose position or yaw is not finite is left out.
#[must_use]
pub fn loot_groups(world: &[WorldObject], proto: &BTreeMap<String, String>) -> Vec<LootGroup> {
    let mut groups: Vec<LootGroup> = world
        .iter()
        .filter_map(|object| {
            let file = object
                .model
                .rsplit(['\\', '/'])
                .next()?
                .to_ascii_lowercase();
            let class = proto.get(&format!("land_{}", file.strip_suffix(".p3d")?))?;
            // the images of the model's x axis (east, height, north) and the position
            let [east, _, north, .., x, height, y] = object.transform;
            let yaw_deg = f64::from(-north).atan2(f64::from(east)).to_degrees();
            let pos = [x, height, y];
            (pos.iter().all(|v| v.is_finite()) && yaw_deg.is_finite()).then(|| LootGroup {
                class: class.clone(),
                pos,
                yaw_deg,
            })
        })
        .collect();
    groups.sort_by(|a, b| {
        let [ax, ay, az] = a.pos;
        let [bx, by, bz] = b.pos;
        ax.total_cmp(&bx)
            .then_with(|| az.total_cmp(&bz))
            .then_with(|| ay.total_cmp(&by))
            .then_with(|| a.class.cmp(&b.class))
            .then_with(|| a.yaw_deg.total_cmp(&b.yaw_deg))
    });
    groups
}

/// Lower-case name to name as written, of every group of the mission's `mapgroupproto.xml`; empty when there is no
/// such file.
///
/// # Errors
///
/// I/O and XML errors, naming the file.
pub fn loot_classes(server_mpmissions: &Path) -> Result<BTreeMap<String, String>, MissionError> {
    let path = server_mpmissions.join(SOURCE_MISSION).join(PROTO);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(io_err(&path)(e)),
    };
    parse_loot_classes(&String::from_utf8_lossy(&bytes)).map_err(|message| MissionError::Xml {
        file: PROTO.to_string(),
        message,
    })
}

/// [`loot_classes`] of the text of a `mapgroupproto.xml`. Of two names that differ only in case the first counts.
///
/// # Errors
///
/// What is wrong with the text: it is not well-formed XML, or has no element at all.
pub fn parse_loot_classes(text: &str) -> Result<BTreeMap<String, String>, String> {
    let groups = parse_groups(text)?;
    Ok(groups
        .into_iter()
        .map(|(key, group)| (key, group.name))
        .collect())
}

/// Lower-case class name to the names of its `<usage>`s, in the order of the file and each once.
///
/// # Errors
///
/// Those of [`parse_loot_classes`].
pub(crate) fn parse_loot_usage(text: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let groups = parse_groups(text)?;
    Ok(groups
        .into_iter()
        .map(|(key, group)| (key, group.usage))
        .collect())
}

/// A group of `mapgroupproto.xml`.
struct Group {
    name: String,
    usage: Vec<String>,
}

/// The value of the attribute `name`. All attributes are read, so that a damaged one behind it is seen too.
fn name_of(element: &BytesStart<'_>) -> Result<Option<String>, String> {
    let mut name = None;
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|e| e.to_string())?;
        if attribute.key.into_inner() == "name" {
            name = Some(attribute);
        }
    }
    name.map(|name| {
        name.normalized_value(XmlVersion::Implicit1_0)
            .map(std::borrow::Cow::into_owned)
            .map_err(|e| e.to_string())
    })
    .transpose()
}

fn parse_groups(text: &str) -> Result<BTreeMap<String, Group>, String> {
    let mut reader = Reader::from_str(text);
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    // the group that the reader is in, and its depth
    let mut inside: Option<(String, usize)> = None;
    let mut depth = 0_usize;
    let mut elements = false;
    loop {
        let (element, empty) = match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) => {
                depth += 1;
                (e, false)
            }
            Event::Empty(e) => (e, true),
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if inside.as_ref().is_some_and(|(_, at)| depth < *at) {
                    inside = None;
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        elements = true;
        if has_name(&element, &["group"]) {
            let Some(name) = name_of(&element)? else {
                continue;
            };
            let key = name.to_ascii_lowercase();
            if let Entry::Vacant(slot) = groups.entry(key) {
                if !empty {
                    inside = Some((slot.key().clone(), depth));
                }
                let usage = Vec::new();
                slot.insert(Group { name, usage });
            }
        } else if has_name(&element, &["usage"])
            && let Some((key, _)) = &inside
            && let Some(usage) = name_of(&element)?
            && let Some(group) = groups.get_mut(key)
            && !group.usage.contains(&usage)
        {
            group.usage.push(usage);
        }
    }
    // the reader itself accepts a file that ends inside an element
    if depth > 0 || !elements {
        return Err("the file is incomplete".to_string());
    }
    Ok(groups)
}

/// An angle for `mapgrouppos.xml`: wrapped to (-180, 180], six decimals.
fn angle(deg: f64) -> String {
    let text = format!("{:.6}", 180.0 - (180.0 - deg).rem_euclid(360.0));
    match text.as_str() {
        "-0.000000" => "0.000000".to_string(),
        "-180.000000" => "180.000000".to_string(),
        _ => text,
    }
}

/// Writes one line per loot group, each with the indent of a child of `<map>`, the first on a line of its own.
fn write_groups(writer: &mut Writer<Vec<u8>>, loot: &[LootGroup]) -> std::io::Result<()> {
    if !loot.is_empty() && !writer.get_ref().ends_with(b"\n") {
        writer.get_mut().write_all(b"\n")?;
    }
    for group in loot {
        let [x, y, z] = group.pos;
        let pos = format!("{x:.6} {y:.6} {z:.6}");
        let rpy = format!("0 0 {}", angle(group.yaw_deg));
        let a = angle(90.0 - group.yaw_deg);
        let mut element = BytesStart::new("group");
        element.push_attribute(("name", group.class.as_str()));
        element.push_attribute(("pos", pos.as_str()));
        element.push_attribute(("rpy", rpy.as_str()));
        element.push_attribute(("a", a.as_str()));
        writer.get_mut().write_all(b"    ")?;
        writer.write_event(Event::Empty(element))?;
        writer.get_mut().write_all(b"\n")?;
    }
    Ok(())
}

/// What happens to one XML file of the mission.
enum Edit<'a> {
    /// Replace the content of every `generator_posbubbles` by one position.
    SpawnPoint((f32, f32)),
    /// Remove every element with one of these names.
    Drop(&'static [&'static str]),
    /// Replace the groups of `<map>` by these.
    Groups(&'a [LootGroup]),
}

impl Edit<'_> {
    /// The names of the elements this edit removes.
    fn dropped(&self) -> &[&str] {
        match self {
            Edit::SpawnPoint(_) => &[],
            Edit::Drop(names) => names,
            Edit::Groups(_) => &["group"],
        }
    }
}

fn xml_edit(text: &str, edit: &Edit<'_>) -> Result<Vec<u8>, String> {
    let mut reader = Reader::from_str(text);
    let mut writer = Writer::new(Vec::new());
    let mut skip_depth = 0_usize;
    let mut groups_written = false;
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        if matches!(event, Event::Eof) {
            break;
        }
        match (&event, edit) {
            // inside an element that is being dropped
            (Event::Start(_), _) if skip_depth > 0 => skip_depth += 1,
            (Event::End(_), _) if skip_depth > 0 => {
                skip_depth -= 1;
                // The spawn-point edit keeps the element it fills: its end tag closes it again.
                if skip_depth == 0 && matches!(edit, Edit::SpawnPoint(_)) {
                    writer
                        .write_event(event.borrow())
                        .map_err(|e| e.to_string())?;
                }
            }
            (_, _) if skip_depth > 0 => {}
            (Event::Start(e), _) if has_name(e, edit.dropped()) => skip_depth = 1,
            (Event::Empty(e), _) if has_name(e, edit.dropped()) => {}
            (Event::End(e), Edit::Groups(loot)) if e.name().into_inner() == "map" => {
                write_groups(&mut writer, loot).map_err(|e| e.to_string())?;
                groups_written = true;
                writer
                    .write_event(event.borrow())
                    .map_err(|e| e.to_string())?;
            }
            (Event::Empty(e), Edit::Groups(loot)) if has_name(e, &["map"]) && !loot.is_empty() => {
                writer
                    .write_event(Event::Start(e.borrow()))
                    .map_err(|e| e.to_string())?;
                write_groups(&mut writer, loot).map_err(|e| e.to_string())?;
                groups_written = true;
                writer
                    .write_event(Event::End(e.to_end()))
                    .map_err(|e| e.to_string())?;
            }
            (Event::Start(e), Edit::SpawnPoint((x, z)))
                if has_name(e, &["generator_posbubbles"]) =>
            {
                writer
                    .write_event(event.borrow())
                    .map_err(|e| e.to_string())?;
                let pos = format!(
                    "\n            <group name=\"naves\">\n                <pos x=\"{x}\" z=\"{z}\" />\n            </group>\n        "
                );
                writer
                    .get_mut()
                    .write_all(pos.as_bytes())
                    .map_err(|e| e.to_string())?;
                skip_depth = 1;
            }
            _ => writer
                .write_event(event.borrow())
                .map_err(|e| e.to_string())?,
        }
    }
    if let Edit::Groups(loot) = edit
        && !loot.is_empty()
        && !groups_written
    {
        return Err("there is no complete <map> element for the loot groups".to_string());
    }
    Ok(writer.into_inner())
}

fn has_name(e: &BytesStart<'_>, names: &[&str]) -> bool {
    let name: &str = e.name().into_inner();
    names.contains(&name)
}

/// `cfgeffectarea.json` without the gas zones of the source map, whose positions mean nothing on another map.
const NO_GAS_ZONES: &str = "{\n    \"Areas\": [],\n    \"SafePositions\": []\n}\n";

/// Assembles `out_dir/dayzOffline.<world>` from `<server_mpmissions>/dayzOffline.enoch`.
///
/// `cfgplayerspawnpoints.xml` gets the single spawn position (`x`, `z`) in its fresh, hop and travel sections; the
/// building groups in `mapgrouppos.xml` (replaced by `loot`, in its order), the positions in `cfgeventspawns.xml` and
/// the gas zones in `cfgeffectarea.json` are removed; everything else is copied unchanged, including what is still made
/// for Livonia: `areaflags.map` (no generator yet) and the wildlife territories in `env/`. The source is only read, and
/// the copy is writable even if the source is not. The folder is built next to its destination and renamed into place.
///
/// # Errors
///
/// [`MissionError::BadWorld`] / [`MissionError::BadSpawn`] for invalid arguments,
/// [`MissionError::SourceMissing`] if the source mission is not installed,
/// [`MissionError::Exists`] if the target exists, and I/O or XML errors naming the file. With loot, a source mission
/// without `mapgrouppos.xml`, or with one that has no complete `<map>`, is such an XML error.
pub fn write_mission(
    server_mpmissions: &Path,
    out_dir: &Path,
    world: &str,
    spawn: (f32, f32),
    loot: &[LootGroup],
) -> Result<PathBuf, MissionError> {
    if !is_world_ident(world) {
        return Err(MissionError::BadWorld(world.to_string()));
    }
    if !(spawn.0.is_finite() && spawn.1.is_finite()) {
        return Err(MissionError::BadSpawn);
    }
    let source = server_mpmissions.join(SOURCE_MISSION);
    if !source.is_dir() {
        return Err(MissionError::SourceMissing(source));
    }
    if !loot.is_empty() && !source.join(GROUP_POS).is_file() {
        return Err(MissionError::Xml {
            file: GROUP_POS.to_string(),
            message: "the source mission has no such file for the loot groups".to_string(),
        });
    }
    let target = out_dir.join(format!("dayzOffline.{world}"));
    if target.exists() {
        return Err(MissionError::Exists(target));
    }
    std::fs::create_dir_all(out_dir).map_err(io_err(out_dir))?;
    let staging = tempfile::Builder::new()
        .prefix(".mission-")
        .tempdir_in(out_dir)
        .map_err(io_err(out_dir))?;

    let spawn_edit = Edit::SpawnPoint(spawn);
    let groups_edit = Edit::Groups(loot);
    let events_edit = Edit::Drop(&["pos"]);
    for entry in WalkDir::new(&source).follow_links(true).sort_by_file_name() {
        let entry = entry?;
        let relative = entry.path().strip_prefix(&source).unwrap_or(entry.path());
        let dest = staging.path().join(relative);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&dest).map_err(io_err(&dest))?;
            continue;
        }
        let bytes = std::fs::read(entry.path()).map_err(io_err(entry.path()))?;
        let name = relative.to_str().unwrap_or_default();
        let edit = match name {
            "cfgplayerspawnpoints.xml" => Some(&spawn_edit),
            GROUP_POS => Some(&groups_edit),
            "cfgeventspawns.xml" => Some(&events_edit),
            _ => None,
        };
        let bytes = match edit {
            _ if name == "cfgeffectarea.json" => NO_GAS_ZONES.as_bytes().to_vec(),
            Some(edit) => {
                let text = String::from_utf8_lossy(&bytes);
                xml_edit(&text, edit).map_err(|message| MissionError::Xml {
                    file: name.to_string(),
                    message,
                })?
            }
            None => bytes,
        };
        // Written as new files so the copy is writable even if the source is read-only.
        std::fs::write(&dest, bytes).map_err(io_err(&dest))?;
    }
    let staged = staging.keep();
    std::fs::rename(&staged, &target).map_err(io_err(&target))?;
    Ok(target)
}
