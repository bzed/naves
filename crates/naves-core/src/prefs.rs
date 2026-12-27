// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The per-user settings: `settings.toml` in Náves' configuration folder.
//!
//! They belong to the person, not to the map, so they never go into `naves.toml`. Only what differs from the
//! default is written, so that a later version's new defaults still reach you. Keys and shortcut ids this version
//! does not know are kept when the file is saved, for a file shared between versions. A damaged file is an
//! error and is never overwritten by the program that failed to read it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Smallest and largest interface scale.
const SCALE_RANGE: (f32, f32) = (0.5, 3.0);

/// Why the settings cannot be read or written.
#[derive(Debug, thiserror::Error)]
pub enum PrefsError {
    /// The file cannot be read or written.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or folder.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
    /// The file is not valid TOML or has a value of the wrong type.
    #[error("{}: {message}", path.display())]
    Syntax {
        /// The file.
        path: PathBuf,
        /// What is wrong, with the line.
        message: String,
    },
    /// The settings cannot be written as TOML.
    #[error("cannot write the settings: {0}")]
    Write(String),
}

/// The folder of Náves' per-user files: `naves` in `$XDG_CONFIG_HOME`, else `~/.config`, else `%APPDATA%`.
#[must_use]
pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })
        .or_else(|| {
            std::env::var_os("APPDATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })?;
    Some(base.join("naves"))
}

/// The settings file in the configuration folder `config_dir` (see [`config_dir`]).
#[must_use]
pub fn default_path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.toml")
}

/// The settings of a person.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Shortcuts by stable id, as text such as `Ctrl+B`; `""` is no key. Only what differs from the default.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shortcuts: BTreeMap<String, String>,
    /// How the map behaves.
    #[serde(skip_serializing_if = "MapPrefs::is_default")]
    pub map: MapPrefs,
    /// Where the external tools are.
    #[serde(skip_serializing_if = "ToolPaths::is_default")]
    pub tools: ToolPaths,
    /// Where mods are and the language of the in-game names.
    #[serde(skip_serializing_if = "ModelPrefs::is_default")]
    pub models: ModelPrefs,
    /// What agents (MCP clients) may do with the running editor.
    #[serde(skip_serializing_if = "AgentPrefs::is_default")]
    pub agent: AgentPrefs,
    /// Tables and keys of a newer version.
    #[serde(flatten)]
    pub other: BTreeMap<String, toml::Value>,
}

/// The language of the in-game names when the settings say nothing.
pub const DEFAULT_LANGUAGE: &str = "english";
/// The longest language name, in characters.
const MAX_LANGUAGE_LEN: usize = 32;

/// The model lists of the editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPrefs {
    /// The folder that holds the mods that are not from the Workshop.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_path"
    )]
    pub mods_path: Option<PathBuf>,
    /// The language of the in-game names, a column of the game's stringtables such as `english` or `german`.
    #[serde(deserialize_with = "language_name")]
    pub language: String,
    /// Keys of a newer version.
    #[serde(flatten)]
    pub other: BTreeMap<String, toml::Value>,
}

impl Default for ModelPrefs {
    fn default() -> Self {
        Self {
            mods_path: None,
            language: DEFAULT_LANGUAGE.to_string(),
            other: BTreeMap::new(),
        }
    }
}

impl ModelPrefs {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// An empty path is no path.
fn some_path<'de, D>(deserializer: D) -> Result<Option<PathBuf>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<PathBuf>::deserialize(deserializer)?.filter(|p| !p.as_os_str().is_empty()))
}

/// Whether `name` can be stored as the language of the in-game names and read back.
#[must_use]
pub fn is_language_name(name: &str) -> bool {
    (1..=MAX_LANGUAGE_LEN).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_lowercase() || c == '_')
}

/// A language name that no stringtable can have is replaced by the default.
fn language_name<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let name = String::deserialize(deserializer)?;
    Ok(if is_language_name(&name) {
        name
    } else {
        DEFAULT_LANGUAGE.to_string()
    })
}

/// Most ACP agents that can be listed.
pub const MAX_AGENTS: usize = 32;
/// Longest agent id, in characters.
const MAX_ID_LEN: usize = 64;
/// Longest agent name and longest argument, in characters.
const MAX_TEXT_LEN: usize = 1024;
/// Most arguments an agent is started with.
const MAX_ARGS: usize = 64;
/// Most of an agent's settings whose value is remembered.
pub const MAX_CHOSEN: usize = 16;
/// Most models remembered for one agent.
pub const MAX_MODELS: usize = 128;
/// How wide the chat panel may be, in pixels: its least and its greatest width.
pub const PANEL_WIDTH: (f32, f32) = (320.0, 2000.0);
/// The width the chat panel has until it is dragged.
pub const PANEL_WIDTH_DEFAULT: f32 = 400.0;

/// The Agent tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPrefs {
    /// The running editor serves its MCP server to local clients that have the connection (default on).
    #[serde(skip_serializing_if = "is_true")]
    pub editor_access: bool,
    /// The id of the agent in `agents` that Náves starts.
    #[serde(rename = "use", skip_serializing_if = "Option::is_none")]
    pub use_agent: Option<String>,
    /// The ACP agents Náves can start, at most 32.
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "bounded_agents"
    )]
    pub agents: Vec<AgentCommand>,
    /// Where the chat panel is.
    #[serde(skip_serializing_if = "PanelSide::is_default")]
    pub panel: PanelSide,
    /// How wide the chat panel is, in pixels (320 to 2000).
    #[serde(skip_serializing_if = "is_default_panel_width")]
    pub panel_width: f32,
    /// Whether the chat panel is open.
    #[serde(skip_serializing_if = "is_false")]
    pub panel_open: bool,
    /// Keys of a newer version.
    #[serde(flatten)]
    pub other: BTreeMap<String, toml::Value>,
}

/// Which side of the window the chat panel is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelSide {
    /// The left, outside the level panel.
    Left,
    /// The right, outside the stack (the default).
    #[default]
    Right,
}

impl PanelSide {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's skip_serializing_if passes a reference"
    )]
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for AgentPrefs {
    fn default() -> Self {
        Self {
            editor_access: true,
            use_agent: None,
            agents: Vec::new(),
            panel: PanelSide::default(),
            panel_width: PANEL_WIDTH_DEFAULT,
            panel_open: false,
            other: BTreeMap::new(),
        }
    }
}

/// An ACP agent that Náves can start in the project folder. It has no environment and no keys: those stay with the
/// agent's own settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawAgentCommand")]
pub struct AgentCommand {
    /// The id, 1 to 64 characters of `a-z`, `0-9` and `-`.
    pub id: String,
    /// The name shown in the GUI, at most 1 024 characters.
    pub name: String,
    /// The program to start.
    pub command: PathBuf,
    /// Its arguments: at most 64, each at most 1 024 characters. Blank ones are dropped when the file is read.
    pub args: Vec<String>,
    /// The value the user last chose for the agent's settings, by option id: at most 16, and one whose id or value
    /// is empty or over 1 024 characters is dropped when the file is read.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub chosen: BTreeMap<String, ChosenValue>,
    /// The models the agent offered last time, at most 128, so that the chat can offer them while it is not
    /// running. An entry whose value or name is empty or over 1 024 characters is dropped when the file is read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<ModelChoice>,
}

/// What the user last chose for one of an agent's settings (spec 5.9): a choice of a select, or the state of a
/// toggle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ChosenValue {
    /// The value of a select.
    Value(String),
    /// Whether a toggle is on.
    Toggle(bool),
}

/// One model an agent offered last time (spec 5.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    /// The value the agent is sent.
    pub value: String,
    /// The name shown.
    pub name: String,
}

/// The file form of [`AgentCommand`]; the limits are checked when it is converted.
#[derive(Deserialize)]
struct RawAgentCommand {
    id: String,
    name: String,
    command: PathBuf,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    chosen: BTreeMap<String, ChosenValue>,
    #[serde(default)]
    models: Vec<ModelChoice>,
}

impl TryFrom<RawAgentCommand> for AgentCommand {
    type Error = String;

    fn try_from(raw: RawAgentCommand) -> Result<Self, String> {
        let agent = Self {
            id: raw.id,
            name: raw.name,
            command: raw.command,
            // no agent needs an empty argument, and phase 4 wrote one for an argument row left empty
            args: raw
                .args
                .into_iter()
                .filter(|arg| !arg.trim().is_empty())
                .collect(),
            chosen: bounded_chosen(raw.chosen),
            models: bounded_models(raw.models),
        };
        agent.check()?;
        Ok(agent)
    }
}

/// Whether a text of the settings can be kept as it is: not empty, and at most [`MAX_TEXT_LEN`] characters like the
/// names and arguments.
fn is_short(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= MAX_TEXT_LEN
}

/// The remembered values of one agent: an id or value that is empty or over the limit is dropped, and the rest is
/// held to [`MAX_CHOSEN`]. More than the limit is not an error: the menus only ever offer that many.
fn bounded_chosen(chosen: BTreeMap<String, ChosenValue>) -> BTreeMap<String, ChosenValue> {
    chosen
        .into_iter()
        .filter(|(id, value)| {
            is_short(id)
                && match value {
                    ChosenValue::Value(value) => is_short(value),
                    ChosenValue::Toggle(_) => true,
                }
        })
        .take(MAX_CHOSEN)
        .collect()
}

/// The models of one agent: an entry whose value or name is empty or over the limit is dropped, and the rest is held
/// to [`MAX_MODELS`].
fn bounded_models(models: Vec<ModelChoice>) -> Vec<ModelChoice> {
    models
        .into_iter()
        .filter(|model| is_short(&model.value) && is_short(&model.name))
        .take(MAX_MODELS)
        .collect()
}

impl AgentCommand {
    /// Whether this is a usable entry, as the sentence that says what to fix: the same limits the file is read
    /// with, so that the settings window cannot save what the loader would refuse.
    ///
    /// # Errors
    ///
    /// The first field that is not usable, named with what a usable one looks like.
    pub fn check(&self) -> Result<(), String> {
        let id_ok = (1..=MAX_ID_LEN).contains(&self.id.chars().count())
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !id_ok {
            return Err(format!(
                "The id of the agent must be 1 to {MAX_ID_LEN} characters of a-z, 0-9 and -."
            ));
        }
        if self.name.chars().count() > MAX_TEXT_LEN {
            return Err(format!(
                "The name of the agent may be at most {MAX_TEXT_LEN} characters long."
            ));
        }
        if self.command.as_os_str().is_empty() {
            return Err(
                "The command of the agent is empty. Type the program's name, or its full path."
                    .to_string(),
            );
        }
        if self.args.len() > MAX_ARGS {
            return Err(format!(
                "The agent may be started with at most {MAX_ARGS} arguments."
            ));
        }
        if self.args.iter().any(|a| a.chars().count() > MAX_TEXT_LEN) {
            return Err(format!(
                "An argument may be at most {MAX_TEXT_LEN} characters long."
            ));
        }
        Ok(())
    }
}

/// Reads the agent list and refuses more than [`MAX_AGENTS`] entries, which makes the whole section damaged.
fn bounded_agents<'de, D>(deserializer: D) -> Result<Vec<AgentCommand>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let agents = Vec::<AgentCommand>::deserialize(deserializer)?;
    if agents.len() > MAX_AGENTS {
        return Err(<D::Error as serde::de::Error>::custom(format!(
            "agents: at most {MAX_AGENTS} agents"
        )));
    }
    Ok(agents)
}

impl AgentPrefs {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_true(v: &bool) -> bool {
    *v
}

/// Which theme the GUI shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    /// The dark theme (the default).
    #[default]
    Dark,
    /// The light theme.
    Light,
    /// Whatever the system uses.
    System,
}

/// What the item selector lists: the items that fit the level, or all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectorScope {
    /// Only the items that fit the level (the default).
    #[default]
    Level,
    /// Every item, the ones of the level first.
    Everything,
}

/// The Map tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapPrefs {
    /// The wheel zooms the other way.
    #[serde(skip_serializing_if = "is_false")]
    pub invert_zoom: bool,
    /// The buildings and props of the 3D view are drawn as plain boxes instead of their models.
    #[serde(skip_serializing_if = "is_false")]
    pub plain_boxes: bool,
    /// How strongly the levels you are not working on are drawn, in percent.
    #[serde(skip_serializing_if = "is_default_fade")]
    pub fade_percent: u8,
    /// The scale of the whole interface.
    #[serde(skip_serializing_if = "is_default_scale")]
    pub interface_scale: f32,
    /// The stack unfolds without animation.
    #[serde(skip_serializing_if = "is_false")]
    pub no_unfold_animation: bool,
    /// The theme of the GUI.
    #[serde(skip_serializing_if = "is_default_theme")]
    pub theme: ThemeChoice,
    /// What the item selector lists in each level, by level id (`level.buildings`); a level that is not listed shows
    /// what fits it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub selector_scope: BTreeMap<String, SelectorScope>,
    /// The groups of the item list that the user folded, by level digit (`"4"`): the groups that start open.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub folded: BTreeMap<String, BTreeSet<String>>,
    /// The groups of the item list that the user opened, by level digit: the groups that start folded (more than 12
    /// items).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub unfolded: BTreeMap<String, BTreeSet<String>>,
    /// The base map a project opens with: `hillshade`, `slope`, `height`, `surface` or `imagery`.
    #[serde(skip_serializing_if = "is_default_base")]
    pub start_base: String,
    /// The map layers a project opens with, by id: the roads and the paths unless the user chose otherwise (an
    /// empty list is written, so that a choice of none is kept).
    #[serde(skip_serializing_if = "is_default_layers")]
    pub start_layers: Vec<String>,
    /// The terrain brushes' size and strength.
    #[serde(skip_serializing_if = "BrushPrefs::is_default")]
    pub brush: BrushPrefs,
    /// The ground brush's size, class and edge.
    #[serde(skip_serializing_if = "GroundBrushPrefs::is_default")]
    pub ground_brush: GroundBrushPrefs,
    /// Keys of a newer version.
    #[serde(flatten)]
    pub other: BTreeMap<String, toml::Value>,
}

/// The defaults of the terrain brushes: what a new stroke gets, and what the brush keys change.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrushPrefs {
    /// The radius, real metres (0.5 to 500).
    pub radius_m: f64,
    /// The strength of Raise and Lower, metres at the centre (0.01 to 50).
    pub raise_m: f64,
    /// The strength of Smooth and Flatten, a share (0.01 to 1).
    pub strength: f64,
}

impl Default for BrushPrefs {
    fn default() -> Self {
        Self {
            radius_m: 20.0,
            raise_m: 2.0,
            strength: 0.5,
        }
    }
}

impl BrushPrefs {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Replaces every value that is not usable (not a number, outside the limits of a stroke) with its default and
    /// says so.
    fn repair(&mut self, notes: &mut Vec<String>) {
        use crate::edits::terrain::{RADIUS_M, STRENGTH_FRACTION, STRENGTH_RAISE_M};
        let default = Self::default();
        for (value, fallback, range, name) in [
            (&mut self.radius_m, default.radius_m, &RADIUS_M, "radius"),
            (
                &mut self.raise_m,
                default.raise_m,
                &STRENGTH_RAISE_M,
                "raise strength",
            ),
            (
                &mut self.strength,
                default.strength,
                &STRENGTH_FRACTION,
                "smooth and flatten strength",
            ),
        ] {
            if !value.is_finite() || !range.contains(value) {
                notes.push(format!(
                    "The brush {name} in the settings is not usable; {fallback} is used."
                ));
                *value = fallback;
            }
        }
    }
}

/// The defaults of the ground brush: what a new stroke paints, and what the radius keys change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GroundBrushPrefs {
    /// The radius, real metres (0.5 to 500).
    pub radius_m: f64,
    /// The class the paint brush paints: a class id (`grass`, `tarmac`, ...) or `auto`, which puts back the class
    /// the build decided.
    pub class: String,
    /// The paint brush paints the class; off, it leaves the class as it is.
    pub set_class: bool,
    /// The paint brush sets the edge; off, it leaves the edge as it is.
    pub set_edge: bool,
    /// The edge a stroke sets is the project's `[ground] edge_m` rather than `edge_m` below.
    pub edge_auto: bool,
    /// The width of the soft edge a stroke sets, map metres (0 to 32).
    pub edge_m: f64,
}

impl Default for GroundBrushPrefs {
    fn default() -> Self {
        Self {
            radius_m: 4.0,
            class: "grass".to_string(),
            set_class: true,
            set_edge: false,
            edge_auto: false,
            edge_m: 0.0,
        }
    }
}

impl GroundBrushPrefs {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Replaces every value that is not usable with its default and says so: a radius outside the limits of a
    /// stroke, a class that is no class id and no `auto`, an edge outside 0 to 32 m.
    fn repair(&mut self, notes: &mut Vec<String>) {
        use crate::edits::terrain::RADIUS_M;
        use crate::project::EDGE_M;
        use crate::surface::SurfaceClass;
        let default = Self::default();
        if !self.radius_m.is_finite() || !RADIUS_M.contains(&self.radius_m) {
            notes.push(format!(
                "The ground brush radius in the settings is not usable; {} is used.",
                default.radius_m
            ));
            self.radius_m = default.radius_m;
        }
        if self.class != "auto" && SurfaceClass::from_id(&self.class).is_none() {
            notes.push(format!(
                "The ground brush class in the settings is no ground class; {} is used.",
                default.class
            ));
            self.class.clone_from(&default.class);
        }
        if !self.edge_m.is_finite() || !EDGE_M.contains(&self.edge_m) {
            notes.push(format!(
                "The ground brush edge in the settings is outside 0 to 32 m; {} is used.",
                default.edge_m
            ));
            self.edge_m = default.edge_m;
        }
    }
}

impl Default for MapPrefs {
    fn default() -> Self {
        Self {
            invert_zoom: false,
            plain_boxes: false,
            fade_percent: 40,
            interface_scale: 1.0,
            no_unfold_animation: false,
            theme: ThemeChoice::Dark,
            selector_scope: BTreeMap::new(),
            folded: BTreeMap::new(),
            unfolded: BTreeMap::new(),
            start_base: "hillshade".to_string(),
            start_layers: default_start_layers(),
            brush: BrushPrefs::default(),
            ground_brush: GroundBrushPrefs::default(),
            other: BTreeMap::new(),
        }
    }
}

impl MapPrefs {
    /// Forgets the folded and opened groups of a level that no item has any more, so that the file does not grow.
    /// `level` is the level digit. Returns whether anything changed.
    pub fn prune_folded(&mut self, level: &str, groups: &BTreeSet<String>) -> bool {
        let mut changed = false;
        for map in [&mut self.folded, &mut self.unfolded] {
            if let Some(set) = map.get_mut(level) {
                let before = set.len();
                set.retain(|g| groups.contains(g));
                changed |= set.len() != before;
                if set.is_empty() {
                    map.remove(level);
                    changed = true;
                }
            }
        }
        changed
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The External tools tab: a path here is used when the environment variable of the tool is not set.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolPaths {
    /// The Steam folder (the one with `steamapps/`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steam_root: Option<PathBuf>,
    /// DayZ Tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dayz_tools: Option<PathBuf>,
    /// The DayZ game.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dayz: Option<PathBuf>,
    /// DayZ Server, which the mission is built from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dayz_server: Option<PathBuf>,
    /// The `proton` script.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proton: Option<PathBuf>,
    /// Keys of a newer version.
    #[serde(flatten)]
    pub other: BTreeMap<String, toml::Value>,
}

impl ToolPaths {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_false(v: &bool) -> bool {
    !*v
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_default_panel_width(v: &f32) -> bool {
    (*v - PANEL_WIDTH_DEFAULT).abs() < f32::EPSILON
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_default_fade(v: &u8) -> bool {
    *v == MapPrefs::default().fade_percent
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_default_scale(v: &f32) -> bool {
    (*v - 1.0).abs() < f32::EPSILON
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_default_theme(v: &ThemeChoice) -> bool {
    *v == ThemeChoice::Dark
}

/// The layers a project opens with when the user chose none: the generated roads, paths and objects are drawn as
/// soon as they are there.
fn default_start_layers() -> Vec<String> {
    vec![
        "roads".to_string(),
        "paths".to_string(),
        "objects".to_string(),
    ]
}

fn is_default_layers(v: &[String]) -> bool {
    v == default_start_layers().as_slice()
}

fn is_default_base(v: &String) -> bool {
    *v == MapPrefs::default().start_base
}

impl Preferences {
    /// Reads the file; a missing file gives the defaults.
    ///
    /// # Errors
    ///
    /// [`PrefsError::Io`] if the file exists but cannot be read, [`PrefsError::Syntax`] if it is damaged.
    pub fn load(path: &Path) -> Result<Preferences, PrefsError> {
        Self::load_with_notes(path).map(|(prefs, _)| prefs)
    }

    /// Like [`Preferences::load`], with what was replaced by a default because it was not usable.
    ///
    /// # Errors
    ///
    /// As [`Preferences::load`].
    pub fn load_with_notes(path: &Path) -> Result<(Preferences, Vec<String>), PrefsError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Preferences::default(), Vec::new()));
            }
            Err(source) => {
                return Err(PrefsError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        Self::parse_with_notes(&text).map_err(|e| PrefsError::Syntax {
            path: path.to_path_buf(),
            message: e.to_string(),
        })
    }

    /// Reads settings from text. Out-of-range values are clamped.
    ///
    /// # Errors
    ///
    /// The TOML error for a damaged file or a value of the wrong type.
    pub fn parse(text: &str) -> Result<Preferences, toml::de::Error> {
        Self::parse_with_notes(text).map(|(prefs, _)| prefs)
    }

    /// Like [`Preferences::parse`], with a sentence for every value that was replaced by its default.
    ///
    /// # Errors
    ///
    /// As [`Preferences::parse`].
    pub fn parse_with_notes(text: &str) -> Result<(Preferences, Vec<String>), toml::de::Error> {
        let mut prefs: Preferences = toml::from_str(text)?;
        prefs.drop_retired_tools();
        prefs.clamp();
        let mut notes = Vec::new();
        prefs.map.brush.repair(&mut notes);
        prefs.map.ground_brush.repair(&mut notes);
        Ok((prefs, notes))
    }

    /// `tools.dayzmake` and `tools.armake2` of older files name programs Náves no longer runs (packing, signing
    /// and the image conversion happen in process): both keys are read and dropped, so they are not written back.
    fn drop_retired_tools(&mut self) {
        self.tools.other.remove("armake2");
        self.tools.other.remove("dayzmake");
    }

    fn clamp(&mut self) {
        self.map.fade_percent = self.map.fade_percent.min(100);
        let scale = self.map.interface_scale;
        self.map.interface_scale = if scale.is_nan() {
            1.0
        } else {
            scale.clamp(SCALE_RANGE.0, SCALE_RANGE.1)
        };
        // a width outside the limits is pulled back, not an error: the panel must fit
        let width = self.agent.panel_width;
        self.agent.panel_width = if width.is_nan() {
            PANEL_WIDTH_DEFAULT
        } else {
            width.clamp(PANEL_WIDTH.0, PANEL_WIDTH.1)
        };
    }

    /// Writes only what differs from the default, atomically (a temporary file in the same folder, then a rename),
    /// creating the folder. Keys this version does not know are written back.
    ///
    /// # Errors
    ///
    /// [`PrefsError::Io`] if the folder or file cannot be written; the old file is then still there.
    pub fn save(&self, path: &Path) -> Result<(), PrefsError> {
        let mut clamped = self.clone();
        clamped.clamp();
        clamped.map.brush.repair(&mut Vec::new());
        clamped.map.ground_brush.repair(&mut Vec::new());
        let text =
            toml::to_string_pretty(&clamped).map_err(|e| PrefsError::Write(e.to_string()))?;
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |source| PrefsError::Io { path, source }
        };
        let dir = path.parent().unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(dir).map_err(io(dir))?;
        let mut tmp = tempfile::Builder::new()
            .prefix(".settings-")
            .suffix(".tmp")
            .tempfile_in(dir)
            .map_err(io(dir))?;
        tmp.write_all(text.as_bytes())
            .and_then(|()| tmp.flush())
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(io(tmp.path()))?;
        tmp.persist(path).map_err(|e| PrefsError::Io {
            path: path.to_path_buf(),
            source: e.error,
        })?;
        Ok(())
    }
}
