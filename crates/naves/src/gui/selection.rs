// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a click on the map picks: the active level only, or with Alt every level from the top down.

use eframe::egui::Modifiers;
use naves_export::build::is_piece_preset;
use naves_render::{Hit, ObjectKey};

use super::NavesApp;
use super::edit::hit::Target;
use super::edit::{built, place};
use super::levels::Level;
use super::viewport::WorldPoint;
use super::worker::RoadsState;

/// A thing that was picked, with what to say about it.
///
/// Today a click reads a point of the ground. When there are objects, they return their own `Selection`.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    /// The level it belongs to.
    pub level: Level,
    /// What it is.
    pub title: String,
    /// Its properties, name and value.
    pub rows: Vec<(String, String)>,
    /// Where it came from, for the last line: "Generated from road 8421, piece 17."
    pub origin: Option<String>,
    /// Where it is, for the marker and for Frame selection.
    pub at: WorldPoint,
    /// How many metres to show when framing it; `None` keeps the zoom.
    pub span_m: Option<f64>,
    /// The source way or node it is, when it is one (for the editing overlay and the tools).
    pub target: Option<Target>,
}

/// What a click at `at` picks. In the active level only, or with Alt in every built level, the highest first;
/// a hidden level picks nothing.
#[must_use]
pub fn pick_at(app: &NavesApp, at: WorldPoint, modifiers: Modifiers) -> Option<Selection> {
    let pick = |def: &&super::levels::LevelDef| {
        if app.panel.hidden.contains(&def.level) {
            return None;
        }
        (def.pick?)(app, at)
    };
    if modifiers.alt {
        app.levels.iter().rev().find_map(pick)
    } else {
        app.levels
            .iter()
            .filter(|d| d.level == app.panel.active)
            .find_map(pick)
    }
}

/// What a click on the object `hit` picks, when its level is the active one, or with Alt whatever its level: a
/// placed model and a built object belong to Objects, a road, track or water piece also to Roads, and a bridge
/// replacement to Roads. So on the Terrain level an object is only picked with Alt. [`None`] when the pointer is on
/// no object, on a hidden level and for an object that is not there any more.
#[must_use]
pub fn pick_hit(app: &NavesApp, hit: &Hit, modifiers: Modifiers) -> Option<Selection> {
    let Hit::Object(key) = hit else {
        return None;
    };
    let allowed = |level| is_allowed(app, level, modifiers);
    match key {
        ObjectKey::Placed(id) => allowed(Level::Objects).then(|| place::selection(app, *id))?,
        ObjectKey::Built(id) => allowed(Level::Objects)
            .then(|| built::selection_by_id(app, id))
            .flatten()
            .or_else(|| {
                allowed(Level::Roads)
                    .then(|| built::road_selection(app, id))
                    .flatten()
            }),
        ObjectKey::Bridge(id) => allowed(Level::Roads).then(|| built::span_of_entry(app, *id))?,
    }
}

/// Whether objects of `level` are picked: it is the active one, or any with Alt, and it is not hidden.
fn is_allowed(app: &NavesApp, level: Level, modifiers: Modifiers) -> bool {
    !app.panel.hidden.contains(&level) && (modifiers.alt || app.panel.active == level)
}

/// Whether [`pick_hit`] looks for `hit`: it is an object, and of a level whose objects are picked. When there is nothing
/// for it all the same, its box is still drawn but the object is gone.
#[must_use]
pub fn is_of_a_picked_level(app: &NavesApp, hit: &Hit, modifiers: Modifiers) -> bool {
    let allowed = |level| is_allowed(app, level, modifiers);
    match hit {
        Hit::Object(ObjectKey::Placed(_)) => allowed(Level::Objects),
        Hit::Object(ObjectKey::Built(id)) => {
            allowed(Level::Objects) || (is_piece_preset(&id.preset) && allowed(Level::Roads))
        }
        Hit::Object(ObjectKey::Bridge(_)) => allowed(Level::Roads),
        _ => false,
    }
}

/// Whether a click on `hit` selects it as an object. Asked every frame: it does not look the object up, but knows that
/// there is nothing to select of the last build while the roads are generated again.
#[must_use]
pub fn may_pick(app: &NavesApp, hit: &Hit, modifiers: Modifiers) -> bool {
    let there = matches!(hit, Hit::Object(ObjectKey::Placed(_)))
        || matches!(app.roads, RoadsState::Ready(_));
    there && is_of_a_picked_level(app, hit, modifiers)
}

/// The bridge span that the object `hit` is a part of, or is the replacement of.
#[must_use]
pub fn span_hit(app: &NavesApp, hit: &Hit) -> Option<Selection> {
    match hit {
        Hit::Object(ObjectKey::Built(id)) => built::span_of_object(app, id),
        Hit::Object(ObjectKey::Bridge(id)) => built::span_of_entry(app, *id),
        _ => None,
    }
}

/// Whether `hit` is an object that lies along a way: a road, track or water object, or a bridge replacement.
#[must_use]
pub fn is_on_a_way(hit: &Hit) -> bool {
    match hit {
        Hit::Object(ObjectKey::Built(id)) => is_piece_preset(&id.preset),
        Hit::Object(ObjectKey::Bridge(_)) => true,
        _ => false,
    }
}
