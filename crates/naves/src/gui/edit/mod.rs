// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The edit session: the ways of the project with the hand-made edits of the ways, the terrain and the objects, saved
//! at once and undone step by step.

pub mod brush;
pub mod built;
#[cfg(test)]
mod e2e;
pub mod earthwork;
#[cfg(test)]
pub mod fixture;
pub mod hit;
pub mod overlay;
pub mod place;
pub mod properties;
pub mod shapes;
pub mod stage;
pub mod tools;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use naves_core::edits::{
    EditsError, ObjectEdits, TerrainEdits, USER_ID_BASE, WayEdits, fingerprint_text,
};
use naves_core::objects::{ObjectId, Overrides};
use naves_core::osm::OsmWay;
use naves_export::generate::Source;

use crate::gui::viewport::WorldPoint;

/// What the editor holds.
#[derive(Debug, Default)]
pub enum EditState {
    /// No session: there is no project data to edit yet.
    #[default]
    None,
    /// The source layer is being read.
    Loading,
    /// Ready to edit.
    Ready(Box<EditSession>),
    /// The source layer could not be read; the text says why.
    Failed(String),
}

impl EditState {
    /// The session, once it is there.
    #[must_use]
    pub fn session(&self) -> Option<&EditSession> {
        match self {
            EditState::Ready(session) => Some(session),
            _ => None,
        }
    }

    /// The session, once it is there, to change it.
    pub fn session_mut(&mut self) -> Option<&mut EditSession> {
        match self {
            EditState::Ready(session) => Some(session),
            _ => None,
        }
    }
}

/// Where a way comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// An OpenStreetMap way as it is.
    Osm,
    /// An OpenStreetMap way that has an edit, or one of whose nodes was moved.
    EditedOsm,
    /// A way drawn by the user.
    Drawn,
}

/// A road way of the session projected to map metres, for hit-testing and the overlay.
#[derive(Debug, Clone)]
pub struct ProjectedWay {
    /// The raw id of the way.
    pub id: i64,
    /// Its nodes with their raw ids; a node that cannot be projected is left out.
    pub points: Vec<(i64, WorldPoint)>,
    /// Where the way comes from.
    pub origin: Origin,
}

/// The edit files as one state: what one gesture changes, and one step of the undo stack.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// `edits/ways.toml`.
    pub ways: WayEdits,
    /// `edits/terrain.toml`.
    pub terrain: TerrainEdits,
    /// `edits/objects.toml`.
    pub objects: ObjectEdits,
}

/// The fingerprints of the text of the edit files as last read or written, to notice a change made outside Náves.
/// `None` is a file that is not there.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    ways: Option<String>,
    terrain: Option<String>,
    objects: Option<String>,
}

const WAYS_FILE: &str = "ways.toml";
const TERRAIN_FILE: &str = "terrain.toml";
const OBJECTS_FILE: &str = "objects.toml";
/// The old file of the object edits: the first save of `objects.toml` moves its entries over and renames it.
const OVERRIDES_FILE: &str = "overrides.toml";
/// How many names the renamed old file is tried on before the save is refused.
const MIGRATED_NAMES: u32 = 1000;

/// The fingerprint of the text of `edits/{name}` below `dir`; `None` when there is no such file. A file that
/// cannot be read has a fingerprint that no text has.
fn file_fingerprint(dir: &Path, name: &str) -> Option<String> {
    match std::fs::read(dir.join("edits").join(name)) {
        Ok(bytes) => Some(fingerprint_text(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(format!("unreadable: {e}")),
    }
}

/// The source layer with its edits, and the steps to undo and redo.
#[derive(Debug)]
pub struct EditSession {
    /// The extract, the edits and the ways with the edits applied.
    pub source: Arc<Source>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Edits were made since the roads were built.
    pub dirty: bool,
    /// The edit files as last read or written; `None` until [`EditSession::watch`] ran.
    seen: Option<Seen>,
    /// An edit was refused because a file was changed outside Náves: the session has to be read again.
    outside_change: bool,
    /// The road ways in map metres, rebuilt only when the edits change.
    projected: Vec<ProjectedWay>,
    /// The raw ids of the OpenStreetMap ways that have an edit.
    edited: BTreeSet<i64>,
    /// The raw ids of the nodes that were moved.
    moved: BTreeSet<i64>,
    /// How often `projected` was built (for the tests).
    builds: usize,
}

impl EditSession {
    /// How many steps can be undone.
    pub const UNDO_DEPTH: usize = 100;

    /// A session on `source`, with nothing to undo.
    #[must_use]
    pub fn new(source: Source) -> Self {
        let mut session = Self {
            source: Arc::new(source),
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: false,
            seen: None,
            outside_change: false,
            projected: Vec::new(),
            edited: BTreeSet::new(),
            moved: BTreeSet::new(),
            builds: 0,
        };
        session.project();
        session
    }

    /// The road ways in map metres, in id order.
    #[must_use]
    pub fn projected(&self) -> &[ProjectedWay] {
        &self.projected
    }

    /// How often the road ways were projected: once when the session starts and once per change of the edits.
    #[cfg(test)]
    #[must_use]
    pub fn projection_builds(&self) -> usize {
        self.builds
    }

    fn project(&mut self) {
        self.edited = self
            .source
            .edits
            .ways
            .iter()
            .filter_map(|w| w.id.raw())
            .collect();
        self.moved = self
            .source
            .edits
            .nodes
            .iter()
            .filter_map(|n| n.id.raw())
            .collect();
        let mut projected = Vec::new();
        for way in &self.source.ways.ways {
            if !way.tags.contains_key("highway") {
                continue;
            }
            let points = way
                .nodes
                .iter()
                .zip(&way.points)
                .filter_map(|(node, &(lat, lon))| {
                    let (x, y) = self.source.frame.to_map(lat, lon).ok()?;
                    Some((*node, WorldPoint { x, y }))
                })
                .collect();
            projected.push(ProjectedWay {
                id: way.id,
                points,
                origin: self.origin(way.id),
            });
        }
        self.projected = projected;
        self.builds += 1;
    }

    /// Whether there is a step to undo.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether there is a step to redo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Starts watching the edit files of `dir`: what they hold now is what the session has read.
    pub fn watch(&mut self, dir: &Path) {
        self.seen = Some(Seen {
            ways: file_fingerprint(dir, WAYS_FILE),
            terrain: file_fingerprint(dir, TERRAIN_FILE),
            objects: file_fingerprint(dir, OBJECTS_FILE),
        });
    }

    /// Whether an edit was refused because an edit file was changed outside Náves; the answer is reset.
    pub fn take_outside_change(&mut self) -> bool {
        std::mem::take(&mut self.outside_change)
    }

    /// The edits as they are now.
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            ways: self.source.edits.clone(),
            terrain: self.source.terrain.clone(),
            objects: self.source.objects.clone(),
        }
    }

    /// Makes an edit: `op` runs on a copy of the edit sets, the parts that changed are saved to `dir` (the ways, then
    /// the terrain, then the objects), and only then do they replace the edits. Any error leaves the session and the
    /// files as they were. One call is one undo step.
    ///
    /// # Errors
    ///
    /// The text of what went wrong, starting with "The edit cannot be made: " or "Could not save the edit: ", or
    /// "edits/... was changed outside Náves; it is read again" when a file is not what the session last saw.
    pub fn apply<T>(
        &mut self,
        dir: &Path,
        op: impl FnOnce(&mut Snapshot, &Source) -> Result<T, EditsError>,
    ) -> Result<T, String> {
        let mut next = self.snapshot();
        let value =
            op(&mut next, &self.source).map_err(|e| format!("The edit cannot be made: {e}"))?;
        next.ways.prune_nodes(); // once per gesture: its steps may list a node only in a later step
        let before = self.store(dir, next)?;
        push_capped(&mut self.undo, before);
        self.redo.clear();
        Ok(value)
    }

    /// Takes `edits` (what the agent left in `edits/ways.toml` of `dir`) as the session's ways: one undo step, the
    /// terrain and the objects as they are. The file is not written; it is what it should be already, and it counts
    /// as seen, so that the next edit is not refused as a change made outside Náves.
    pub fn adopt(&mut self, dir: &Path, edits: &WayEdits) {
        let next = self.keeping_ids(&Snapshot {
            ways: edits.clone(),
            terrain: self.source.terrain.clone(),
            objects: self.source.objects.clone(),
        });
        let source = Arc::make_mut(&mut self.source);
        let before = Snapshot {
            ways: std::mem::replace(&mut source.edits, next.ways),
            terrain: source.terrain.clone(),
            objects: source.objects.clone(),
        };
        push_capped(&mut self.undo, before);
        self.redo.clear();
        if let Some(seen) = &mut self.seen {
            seen.ways = file_fingerprint(dir, WAYS_FILE);
        }
        self.changed();
    }

    /// [`EditSession::apply`] for an edit of the ways alone (the tests of the session use it).
    ///
    /// # Errors
    ///
    /// As [`EditSession::apply`].
    #[cfg(test)]
    pub fn apply_ways(
        &mut self,
        dir: &Path,
        op: impl FnOnce(&mut WayEdits, &Source) -> Result<(), EditsError>,
    ) -> Result<(), String> {
        self.apply(dir, |snapshot, source| op(&mut snapshot.ways, source))
    }

    /// Saves what differs between `next` and the current edits, makes `next` the current edits and returns the
    /// edits that were. The ways go first, then the terrain, then the objects: a file that cannot be saved leaves
    /// every file saved before it as it was. The first save of the objects also moves the entries of the old
    /// `edits/overrides.toml` over and renames that file; the edits this returns keep the entries it moved over, so
    /// that undo takes back only the change that triggered the migration.
    fn store(&mut self, dir: &Path, mut next: Snapshot) -> Result<Snapshot, String> {
        let ways_changed = next.ways != self.source.edits;
        let terrain_changed = next.terrain != self.source.terrain;
        let objects_changed = next.objects != self.source.objects;
        self.check_outside(dir, ways_changed, terrain_changed, objects_changed)?;
        let old = if objects_changed {
            old_overrides(dir)?
        } else {
            None
        };
        // The entries of the old file join `next` in this step, so they are part of what undo puts back: what undo
        // restores keeps them, with the ids and the counter `next` gave them, and only the user's own change goes
        // away. Renaming `overrides.toml` is not undone, so a step that dropped them would lose them from the map.
        let mut restored = None;
        if let Some(old) = &old {
            let edited: BTreeSet<ObjectId> = next
                .objects
                .objects
                .iter()
                .map(|edit| edit.object.clone())
                .collect();
            next.objects
                .migrate(old, &self.source.frame)
                .map_err(|e| format!("The edit cannot be made: {e}"))?;
            let mut before = self.source.objects.clone();
            before.objects.extend(
                next.objects
                    .objects
                    .iter()
                    .filter(|edit| !edited.contains(&edit.object))
                    .cloned(),
            );
            before.next_id = before.next_id.max(next.objects.next_id);
            restored = Some(before);
        }
        let ways_text = ways_changed.then(|| read_text(dir, WAYS_FILE));
        let terrain_text = terrain_changed.then(|| read_text(dir, TERRAIN_FILE));
        let objects_text = objects_changed.then(|| read_text(dir, OBJECTS_FILE));
        if ways_changed {
            save(next.ways.save(dir))?;
        }
        if terrain_changed && let Err(error) = save(next.terrain.save(dir)) {
            write_back(dir, WAYS_FILE, ways_changed, ways_text.as_ref());
            return Err(error);
        }
        if objects_changed && let Err(error) = save(next.objects.save(dir)) {
            write_back(dir, TERRAIN_FILE, terrain_changed, terrain_text.as_ref());
            write_back(dir, WAYS_FILE, ways_changed, ways_text.as_ref());
            return Err(error);
        }
        if old.is_some()
            && let Err(error) = rename_migrated(dir)
        {
            write_back(dir, OBJECTS_FILE, objects_changed, objects_text.as_ref());
            write_back(dir, TERRAIN_FILE, terrain_changed, terrain_text.as_ref());
            write_back(dir, WAYS_FILE, ways_changed, ways_text.as_ref());
            return Err(error);
        }
        // what was just written is what the session has seen
        if let Some(seen) = &mut self.seen {
            if ways_changed {
                seen.ways = file_fingerprint(dir, WAYS_FILE);
            }
            if terrain_changed {
                seen.terrain = file_fingerprint(dir, TERRAIN_FILE);
            }
            if objects_changed {
                seen.objects = file_fingerprint(dir, OBJECTS_FILE);
            }
        }
        let source = Arc::make_mut(&mut self.source);
        let was = std::mem::replace(&mut source.objects, next.objects);
        let before = Snapshot {
            ways: std::mem::replace(&mut source.edits, next.ways),
            terrain: std::mem::replace(&mut source.terrain, next.terrain),
            objects: restored.unwrap_or(was),
        };
        self.changed();
        Ok(before)
    }

    /// Refuses a save of a file that is not what the session last saw.
    fn check_outside(
        &mut self,
        dir: &Path,
        ways: bool,
        terrain: bool,
        objects: bool,
    ) -> Result<(), String> {
        let Some(seen) = &self.seen else {
            return Ok(());
        };
        for (name, wanted, seen) in [
            (WAYS_FILE, ways, &seen.ways),
            (TERRAIN_FILE, terrain, &seen.terrain),
            (OBJECTS_FILE, objects, &seen.objects),
        ] {
            if wanted && file_fingerprint(dir, name) != *seen {
                self.outside_change = true;
                return Err(format!(
                    "edits/{name} was changed outside Náves; it is read again"
                ));
            }
        }
        Ok(())
    }

    /// The source layer, shared (cheap to clone, for the editor's MCP host).
    #[must_use]
    pub fn source_arc(&self) -> Arc<Source> {
        Arc::clone(&self.source)
    }

    /// Takes back the last edit. `false` when there is none.
    ///
    /// # Errors
    ///
    /// "Could not save the edit: ..." when a file cannot be written; nothing changes then.
    pub fn undo(&mut self, dir: &Path) -> Result<bool, String> {
        let Some(last) = self.undo.last() else {
            return Ok(false);
        };
        let previous = self.keeping_ids(last);
        let current = self.store(dir, previous)?;
        self.undo.pop();
        self.redo.push(current);
        Ok(true)
    }

    /// Does the last undone edit again. `false` when there is none.
    ///
    /// # Errors
    ///
    /// "Could not save the edit: ..." when a file cannot be written; nothing changes then.
    pub fn redo(&mut self, dir: &Path) -> Result<bool, String> {
        let Some(last) = self.redo.last() else {
            return Ok(false);
        };
        let next = self.keeping_ids(last);
        let current = self.store(dir, next)?;
        self.redo.pop();
        push_capped(&mut self.undo, current);
        Ok(true)
    }

    /// The edits to go back (or forward) to, with the id counter of the present: an id that was handed out (to an
    /// agent, say) is never given again after an undo.
    fn keeping_ids(&self, snapshot: &Snapshot) -> Snapshot {
        let mut snapshot = snapshot.clone();
        snapshot.ways.next_id = snapshot.ways.next_id.max(self.source.edits.next_id);
        snapshot.terrain.next_id = snapshot.terrain.next_id.max(self.source.terrain.next_id);
        snapshot.objects.next_id = snapshot.objects.next_id.max(self.source.objects.next_id);
        snapshot
    }

    fn changed(&mut self) {
        Arc::make_mut(&mut self.source).reapply();
        self.project();
        self.dirty = true;
    }

    /// The way with this raw id, with the edits applied.
    #[must_use]
    pub fn way(&self, raw: i64) -> Option<&OsmWay> {
        let ways = &self.source.ways.ways;
        ways.binary_search_by_key(&raw, |w| w.id)
            .ok()
            .and_then(|i| ways.get(i))
    }

    /// The way as the extract has it (for an OSM id), or as drawn (for a user id).
    #[must_use]
    pub fn original(&self, raw: i64) -> Option<&OsmWay> {
        if raw >= USER_ID_BASE {
            self.way(raw)
        } else {
            let ways = &self.source.extract.ways;
            ways.binary_search_by_key(&raw, |w| w.id)
                .ok()
                .and_then(|i| ways.get(i))
        }
    }

    /// Where the way comes from.
    #[must_use]
    pub fn origin(&self, raw: i64) -> Origin {
        if raw >= USER_ID_BASE {
            Origin::Drawn
        } else if self.edited.contains(&raw)
            || self
                .way(raw)
                .is_some_and(|w| w.nodes.iter().any(|n| self.moved.contains(n)))
        {
            Origin::EditedOsm
        } else {
            Origin::Osm
        }
    }
}

fn save(result: Result<(), EditsError>) -> Result<(), String> {
    result.map_err(|e| format!("Could not save the edit: {e}"))
}

/// The text of `edits/{name}`; `None` when the file is not there.
fn read_text(dir: &Path, name: &str) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(dir.join("edits").join(name)) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes `text` back to `edits/{name}` atomically, or removes the file when it was not there.
fn restore_text(dir: &Path, name: &str, text: Option<Vec<u8>>) -> std::io::Result<()> {
    let folder = dir.join("edits");
    let path = folder.join(name);
    match text {
        None => std::fs::remove_file(path),
        Some(text) => {
            // a file beside it, then a rename: the file is never half written
            let temp = folder.join(format!(".{name}.restore"));
            std::fs::write(&temp, text)?;
            std::fs::rename(temp, path)
        }
    }
}

/// The entries of the old `edits/overrides.toml`, when the project has a file that was not moved over yet.
fn old_overrides(dir: &Path) -> Result<Option<Overrides>, String> {
    if !dir.join("edits").join(OVERRIDES_FILE).is_file() {
        return Ok(None);
    }
    Overrides::load(dir)
        .map(Some)
        .map_err(|e| format!("The edit cannot be made: {e}"))
}

/// Puts the text an edit file had back, when this step saved it: a later file that could not be saved leaves the
/// files before it as they were. A file that cannot be put back is reported by the error of the failed save.
fn write_back(
    dir: &Path,
    name: &str,
    changed: bool,
    text: Option<&std::io::Result<Option<Vec<u8>>>>,
) {
    if !changed {
        return;
    }
    if let Some(Ok(old)) = text {
        restore_text(dir, name, old.clone()).ok(); // the error of the save that failed names the way out
    }
}

/// The name the old `edits/overrides.toml` is renamed to: `overrides.toml.migrated`, then `…migrated.1`, `.2`, … A
/// file that is already there is never overwritten.
fn migrated_path(dir: &Path) -> Result<PathBuf, String> {
    let folder = dir.join("edits");
    let first = folder.join(format!("{OVERRIDES_FILE}.migrated"));
    if !first.exists() {
        return Ok(first);
    }
    for n in 1..MIGRATED_NAMES {
        let path = folder.join(format!("{OVERRIDES_FILE}.migrated.{n}"));
        if !path.exists() {
            return Ok(path);
        }
    }
    Err(
        "Could not save the edit: there is no free name for the old edits/overrides.toml"
            .to_string(),
    )
}

/// Renames `edits/overrides.toml` out of the way, once its entries are in `edits/objects.toml`.
fn rename_migrated(dir: &Path) -> Result<(), String> {
    let from = dir.join("edits").join(OVERRIDES_FILE);
    let to = migrated_path(dir)?;
    std::fs::rename(&from, &to).map_err(|e| {
        format!(
            "Could not save the edit: {} stays where it is: {e}",
            from.display()
        )
    })
}

fn push_capped(stack: &mut Vec<Snapshot>, edits: Snapshot) {
    stack.push(edits);
    if stack.len() > EditSession::UNDO_DEPTH {
        stack.remove(0);
    }
}
