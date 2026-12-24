// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The right-hand properties of what the editor holds: the card of a catalogue model and the properties of a
//! selected way.

use std::collections::BTreeMap;

use eframe::egui::{self, RichText};
use naves_core::edits::{ClassSet, EdgeSet, GroundArea, Height, Shape, ShapeKind, Stage};
use naves_core::surface::SurfaceClass;

use super::{EditSession, Origin};
use crate::gui::levels::roads::{ROAD_CLASSES, RoadClass};
use crate::gui::palette::PaletteItem;
use crate::gui::theme::{checkbox, tokens};

/// The surfaces the combo offers, in the order of the combo.
pub const SURFACES: &[&str] = &["asphalt", "paved", "gravel", "compacted", "dirt", "grass"];

/// The tags a class sets that no other class shares by name: removed when the class changes.
const CLASS_KEYS: &[&str] = &["highway", "tracktype"];

/// A change of one property of a way. Each is one edit, so one undo step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WayChange {
    /// The class (an id of [`ROAD_CLASSES`]).
    Class(&'static str),
    /// The surface; `None` removes the tag.
    Surface(Option<&'static str>),
    /// On or off the `bridge` tag.
    Bridge(bool),
    /// The `layer` tag, limited to -5 to 5; 0 removes the tag.
    Layer(i32),
    /// `naves:keep`: the way stays as drawn.
    Keep(bool),
    /// `naves:plan`: road planning may route the way.
    Plan(bool),
    /// `naves:earthwork`: whether the ground is shaped to fit the way; off is the tag `no`, on removes the tag.
    Earthwork(bool),
    /// Removes the edit of an OpenStreetMap way.
    Reset,
}

/// A change of one property of an earthwork shape. Each is one edit, so one undo step.
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeChange {
    /// The height of a pad, cut, fill or terrace.
    Target(Height),
    /// The height at the start of a ramp.
    From(Height),
    /// The height at the end of a ramp.
    To(Height),
    /// The height of a mound or an embankment, the depth of a pit or a ditch, in real metres.
    HeightM(f64),
    /// The width of a line shape in real metres.
    WidthM(f64),
    /// The width of the soft edge in real metres.
    BlendM(f64),
    /// When the shape applies.
    Stage(Stage),
    /// Takes the shape away.
    Delete,
}

/// A change of one property of a painted ground area. Each is one edit, so one undo step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GroundAreaChange {
    /// The class it paints; `None` keeps the class the map decided under the area.
    Class(Option<ClassSet>),
    /// The width of its soft edge in map metres; `None` keeps the edge the cell has.
    Edge(Option<EdgeSet>),
    /// Takes the area away.
    Delete,
}

/// The class the area keeps, as the combo words it.
const CLASS_KEEP: &str = "Keep as it is";
/// The class that puts back what the map decided: the eraser.
const CLASS_AUTO: &str = "Automatic";
/// The three ways an area can treat the edge under it, as the combo words them.
const EDGE_KEEP: &str = "Keep";
const EDGE_WIDTH: &str = "Set width";
const EDGE_AUTO: &str = "Project's width";

/// The class the area paints, as the combo shows it.
fn class_text(class: Option<ClassSet>) -> String {
    match class {
        None => CLASS_KEEP.to_string(),
        Some(ClassSet::Auto) => CLASS_AUTO.to_string(),
        Some(ClassSet::Class(class)) => class.name().to_string(),
    }
}

/// How the area treats the edge under it, as the combo shows it.
fn edge_text(edge: Option<EdgeSet>) -> String {
    match edge {
        None => EDGE_KEEP.to_string(),
        Some(EdgeSet::Auto) => EDGE_AUTO.to_string(),
        Some(EdgeSet::Metres(_)) => EDGE_WIDTH.to_string(),
    }
}

/// The width the slider starts at: the one the area sets, else the project's own width (`project_edge_m`).
fn edge_width(edge: Option<EdgeSet>, project_edge_m: f64) -> f64 {
    match edge {
        Some(EdgeSet::Metres(metres)) => metres,
        Some(EdgeSet::Auto) | None => project_edge_m,
    }
}

/// The properties of a painted ground area: the class it paints, the width of its soft edge and Delete. Returns the
/// change the person made, if any. Every change is one edit, so one undo step. `project_edge_m` is the project's
/// edge width, where *Set width* starts.
pub fn ground_area_properties(
    ui: &mut egui::Ui,
    area: &GroundArea,
    project_edge_m: f64,
) -> Option<GroundAreaChange> {
    let mut change = None;
    ui.label(RichText::new("Ground area").strong());
    ui.label(RichText::new(format!("Area {}", area.id)).color(tokens::INK_QUIET));
    ui.add_space(6.0);
    egui::Grid::new(("ground-area", area.id))
        .num_columns(2)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            let label = ui.label("Class");
            let class_box = egui::ComboBox::from_id_salt(("ground-area-class", area.id))
                .selected_text(class_text(area.class))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(area.class.is_none(), CLASS_KEEP)
                        .clicked()
                    {
                        change = Some(GroundAreaChange::Class(None));
                    }
                    if ui
                        .selectable_label(area.class == Some(ClassSet::Auto), CLASS_AUTO)
                        .on_hover_text("Put back the class the map decided here.")
                        .clicked()
                    {
                        change = Some(GroundAreaChange::Class(Some(ClassSet::Auto)));
                    }
                    for class in SurfaceClass::ALL {
                        let current = area.class == Some(ClassSet::Class(class));
                        if ui.selectable_label(current, class.name()).clicked() {
                            change = Some(GroundAreaChange::Class(Some(ClassSet::Class(class))));
                        }
                    }
                });
            class_box.response.labelled_by(label.id);
            ui.end_row();

            let label = ui.label("Soft edge");
            let edge_box = egui::ComboBox::from_id_salt(("ground-area-edge", area.id))
                .selected_text(edge_text(area.edge_m))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(area.edge_m.is_none(), EDGE_KEEP)
                        .clicked()
                    {
                        change = Some(GroundAreaChange::Edge(None));
                    }
                    if ui
                        .selectable_label(
                            matches!(area.edge_m, Some(EdgeSet::Metres(_))),
                            EDGE_WIDTH,
                        )
                        .on_hover_text("Hard at 0 m, soft at 32 m: the width in map metres.")
                        .clicked()
                    {
                        change = Some(GroundAreaChange::Edge(Some(EdgeSet::Metres(edge_width(
                            area.edge_m,
                            project_edge_m,
                        )))));
                    }
                    if ui
                        .selectable_label(area.edge_m == Some(EdgeSet::Auto), EDGE_AUTO)
                        .on_hover_text("The width the project sets for [ground] edge_m.")
                        .clicked()
                    {
                        change = Some(GroundAreaChange::Edge(Some(EdgeSet::Auto)));
                    }
                });
            edge_box.response.labelled_by(label.id);
            ui.end_row();

            if let Some(EdgeSet::Metres(width)) = area.edge_m {
                let label = ui.label("Width");
                if let Some(width) = slider_m(ui, area.id, "edge-width", &label, width, 0.0..=32.0)
                {
                    change = Some(GroundAreaChange::Edge(Some(EdgeSet::Metres(width))));
                }
                ui.end_row();
            }
        });
    ui.add_space(6.0);
    if ui.button("Delete area").clicked() {
        change = Some(GroundAreaChange::Delete);
    }
    change
}

/// A width of a soft edge that is one edit per gesture: the value being dragged is held until the drag ends, so that
/// one drag of the slider is one undo step.
fn slider_m(
    ui: &mut egui::Ui,
    id: u64,
    key: &str,
    label: &egui::Response,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
) -> Option<f64> {
    let memory = ui.make_persistent_id((key, id));
    let held: Option<f64> = ui.data(|d| d.get_temp(memory));
    let mut shown = held.unwrap_or(value);
    let response = ui
        .add(
            egui::Slider::new(&mut shown, range)
                .max_decimals(2)
                .suffix(" m"),
        )
        .labelled_by(label.id);
    if response.changed() {
        ui.data_mut(|d| d.insert_temp(memory, shown));
    }
    if response.drag_stopped() || response.lost_focus() {
        ui.data_mut(|d| d.remove_temp::<f64>(memory));
        return (held.is_some() || response.changed()).then_some(shown);
    }
    if held.is_some() && !response.dragged() && !response.has_focus() {
        ui.data_mut(|d| d.remove_temp::<f64>(memory)); // the gesture was abandoned
    }
    None
}

/// Where a way comes from, for the last line of the properties.
#[must_use]
pub fn origin_line(origin: Origin, raw: i64) -> String {
    match origin {
        Origin::Osm => format!("OSM way {raw}, unchanged"),
        Origin::EditedOsm => format!("OSM way {raw}, edited by you"),
        Origin::Drawn => "Drawn by you".to_string(),
    }
}

/// The class a way's tags make: the matching one with the most tags (a grade 2 track is not a plain track).
#[must_use]
pub fn class_of(tags: &BTreeMap<String, String>) -> Option<&'static RoadClass> {
    ROAD_CLASSES
        .iter()
        .filter(|c| {
            c.tags
                .iter()
                .all(|(k, v)| tags.get(*k).is_some_and(|t| t == v))
        })
        .max_by_key(|c| c.tags.len())
}

/// The class in the combo: its name, or `Other: highway=...`.
#[must_use]
pub fn class_label(tags: &BTreeMap<String, String>) -> String {
    match (class_of(tags), tags.get("highway")) {
        (Some(class), _) => class.name.to_string(),
        (None, Some(value)) => format!("Other: highway={value}"),
        (None, None) => "Other".to_string(),
    }
}

/// The title of a way: the name of its class, else "Road".
#[must_use]
pub fn way_title(tags: &BTreeMap<String, String>) -> String {
    class_of(tags).map_or_else(|| "Road".to_string(), |c| c.name.to_string())
}

fn set_or_remove(tags: &mut BTreeMap<String, String>, key: &str, value: Option<String>) {
    match value {
        Some(value) => {
            tags.insert(key.to_string(), value);
        }
        None => {
            tags.remove(key);
        }
    }
}

/// The tags after `change`; `None` when the change names no class or is a reset.
#[must_use]
pub fn changed_tags(
    tags: &BTreeMap<String, String>,
    change: &WayChange,
) -> Option<BTreeMap<String, String>> {
    let mut tags = tags.clone();
    match change {
        WayChange::Class(id) => {
            let new = ROAD_CLASSES.iter().find(|c| c.id == *id)?;
            // the old class's tags go, every other tag stays
            for key in CLASS_KEYS {
                tags.remove(*key);
            }
            for (k, v) in new.tags {
                tags.insert((*k).to_string(), (*v).to_string());
            }
        }
        WayChange::Surface(surface) => {
            set_or_remove(&mut tags, "surface", surface.map(str::to_string));
        }
        WayChange::Bridge(on) => {
            if *on {
                tags.insert("bridge".to_string(), "yes".to_string());
                tags.entry("layer".to_string())
                    .or_insert_with(|| "1".to_string());
            } else {
                // the same as the Bridge tool: the road is a plain road again
                tags.remove("bridge");
                tags.remove("layer");
            }
        }
        WayChange::Layer(layer) => {
            let layer = (*layer).clamp(-5, 5);
            set_or_remove(&mut tags, "layer", (layer != 0).then(|| layer.to_string()));
        }
        WayChange::Keep(on) => {
            let value = if *on { "yes" } else { "no" };
            tags.insert("naves:keep".to_string(), value.to_string());
        }
        WayChange::Plan(on) => {
            set_or_remove(&mut tags, "naves:plan", on.then(|| "yes".to_string()));
        }
        WayChange::Earthwork(on) => {
            set_or_remove(
                &mut tags,
                "naves:earthwork",
                (!*on).then(|| "no".to_string()),
            );
        }
        WayChange::Reset => return None,
    }
    Some(tags)
}

/// The properties of the way `raw` (and of the `node` that was picked on it): the title, the class, surface,
/// bridge, layer and the two switches, the origin and, for an edited OpenStreetMap way, the reset. Returns the
/// change the person made, if any.
pub fn way_properties(
    ui: &mut egui::Ui,
    session: &EditSession,
    raw: i64,
    node: Option<i64>,
) -> Option<WayChange> {
    let way = session.way(raw)?;
    let origin = session.origin(raw);
    let tags = &way.tags;
    let mut change = None;
    ui.label(RichText::new(way_title(tags)).strong());
    ui.label(RichText::new(origin_line(origin, raw)).color(tokens::INK_QUIET));
    if let Some(name) = tags.get("name") {
        ui.label(name);
    }
    if let Some(node) = node {
        ui.label(RichText::new(format!("Node {node}")).color(tokens::INK_QUIET));
    }
    ui.add_space(6.0);
    egui::Grid::new("way-properties")
        .num_columns(2)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            let label = ui.label("Class");
            let class_box = egui::ComboBox::from_id_salt("way-class")
                .selected_text(class_label(tags))
                .show_ui(ui, |ui| {
                    let current = class_of(tags).map(|c| c.id);
                    for class in ROAD_CLASSES {
                        if ui
                            .selectable_label(current == Some(class.id), class.name)
                            .clicked()
                        {
                            change = Some(WayChange::Class(class.id));
                        }
                    }
                });
            class_box.response.labelled_by(label.id);
            ui.end_row();

            let label = ui.label("Surface");
            let surface = tags.get("surface").map(String::as_str);
            let surface_box = egui::ComboBox::from_id_salt("way-surface")
                .selected_text(surface.unwrap_or("—"))
                .show_ui(ui, |ui| {
                    for value in SURFACES {
                        if ui
                            .selectable_label(surface == Some(*value), *value)
                            .clicked()
                        {
                            change = Some(WayChange::Surface(Some(value)));
                        }
                    }
                    if ui.selectable_label(surface.is_none(), "—").clicked() {
                        change = Some(WayChange::Surface(None));
                    }
                });
            surface_box.response.labelled_by(label.id);
            ui.end_row();

            let label = ui.label("Bridge");
            let mut bridge = tags.get("bridge").is_some_and(|b| b != "no");
            if checkbox(ui, &mut bridge, "")
                .labelled_by(label.id)
                .changed()
            {
                change = Some(WayChange::Bridge(bridge));
            }
            ui.end_row();

            let label = ui.label("Layer");
            // the value being dragged or typed is kept until the drag ends or the field is left, so that
            // one gesture is one edit
            let memory = ui.make_persistent_id(("way-layer", raw));
            let held: Option<i32> = ui.data(|d| d.get_temp(memory));
            let mut layer: i32 = held.unwrap_or_else(|| {
                tags.get("layer")
                    .and_then(|l| l.parse().ok())
                    .unwrap_or(0)
                    .clamp(-5, 5)
            });
            let response = ui
                .add(egui::DragValue::new(&mut layer).range(-5..=5).speed(0.05))
                .labelled_by(label.id);
            if response.changed() {
                ui.data_mut(|d| d.insert_temp(memory, layer));
            }
            if response.drag_stopped() || response.lost_focus() {
                ui.data_mut(|d| d.remove_temp::<i32>(memory));
                if held.is_some() || response.changed() {
                    change = Some(WayChange::Layer(layer));
                }
            } else if held.is_some() && !response.dragged() && !response.has_focus() {
                ui.data_mut(|d| d.remove_temp::<i32>(memory)); // the gesture was abandoned
            }
            ui.end_row();
        });
    change = flags(ui, tags).or(change);
    if origin == Origin::EditedOsm {
        ui.add_space(6.0);
        if ui.button("Reset to OSM").clicked() {
            change = Some(WayChange::Reset);
        }
    }
    change
}

/// The two checkboxes below the grid: keep as drawn, and let road planning route it.
fn flags(ui: &mut egui::Ui, tags: &BTreeMap<String, String>) -> Option<WayChange> {
    let mut change = None;
    let mut keep = tags.get("naves:keep").is_some_and(|v| v == "yes");
    if checkbox(ui, &mut keep, "Keep as drawn").changed() {
        change = Some(WayChange::Keep(keep));
    }
    let mut plan = tags.get("naves:plan").is_some_and(|v| v == "yes");
    if checkbox(ui, &mut plan, "Let road planning route it").changed() {
        change = Some(WayChange::Plan(plan));
    }
    let mut earthwork = tags.get("naves:earthwork").is_none_or(|v| v != "no");
    if checkbox(ui, &mut earthwork, "Shape the ground to fit")
        .on_hover_text("Off: the ground is left as it is around this road, and no cut or embankment is made for it.")
        .changed()
    {
        change = Some(WayChange::Earthwork(earthwork));
    }
    change
}

/// The levels an item fits, in words: "Roads and paths".
fn fits_text(item: &PaletteItem) -> String {
    let names: Vec<&str> = item.fits.iter().map(|l| l.name()).collect();
    names.join(", ")
}

/// The card of a model picked in the list: its name, size and levels, and how it is placed.
pub fn model_card(ui: &mut egui::Ui, item: &PaletteItem) {
    ui.label(RichText::new(&item.name).strong());
    egui::Grid::new("model-card")
        .num_columns(2)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            if let Some(size) = item
                .meta
                .as_ref()
                .and_then(|m| m.size.clone())
                .or_else(|| item.size_m.map(|size| format!("{size:.0} m")))
            {
                ui.label("Size");
                ui.label(size);
                ui.end_row();
            }
            ui.label("Fits");
            ui.label(fits_text(item));
            ui.end_row();
        });
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "Click on the map to place it. Alt+wheel turns it, R and Shift+R change it afterwards.",
        )
        .color(tokens::INK_QUIET),
    );
}

/// The two ways to measure a height, as the combo words them.
const OFFSET_TEXT: &str = "Height above the ground here";
const LEVEL_TEXT: &str = "Height above sea level";

/// The ground of the DEM, in real metres, where each height of a shape is measured. `None` while the elevation
/// data is not loaded, or for a height the kind does not have.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ShapeGround {
    /// Where `target` is measured.
    pub target: Option<f64>,
    /// Where `from` is measured.
    pub from: Option<f64>,
    /// Where `to` is measured.
    pub to: Option<f64>,
}

/// How a number of a property is shown and kept: the range it stays in, how fast a drag changes it, and its unit.
pub(super) struct Number {
    /// The value is kept in this range.
    pub range: std::ops::RangeInclusive<f64>,
    /// How much a drag changes the value per pixel.
    pub speed: f64,
    /// The unit shown after the number.
    pub suffix: &'static str,
}

/// A number of one property that is one edit per gesture: the value being dragged or typed is held until the drag
/// ends or the field is left, so that one gesture is one undo step. Right-aligned, with the unit of `number`. `id` is
/// the entry the number belongs to, so that two of them do not share a gesture. `Some` when the gesture ended with a
/// new value.
pub(super) fn gesture_value(
    ui: &mut egui::Ui,
    id: u64,
    key: &str,
    label: &egui::Response,
    value: f64,
    number: Number,
) -> Option<f64> {
    let Number {
        range,
        speed,
        suffix,
    } = number;
    let memory = ui.make_persistent_id((key, id));
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let held: Option<f64> = ui.data(|d| d.get_temp(memory));
        let mut shown = held.unwrap_or(value);
        let response = ui
            .add(
                egui::DragValue::new(&mut shown)
                    .range(range)
                    .speed(speed)
                    .max_decimals(2)
                    .suffix(suffix),
            )
            .labelled_by(label.id);
        if response.changed() {
            ui.data_mut(|d| d.insert_temp(memory, shown));
        }
        if response.drag_stopped() || response.lost_focus() {
            ui.data_mut(|d| d.remove_temp::<f64>(memory));
            return (held.is_some() || response.changed()).then_some(shown);
        }
        if held.is_some() && !response.dragged() && !response.has_focus() {
            ui.data_mut(|d| d.remove_temp::<f64>(memory)); // the gesture was abandoned
        }
        None
    })
    .inner
}

/// [`gesture_value`] in metres.
fn metres(
    ui: &mut egui::Ui,
    id: u64,
    key: &str,
    label: &egui::Response,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
) -> Option<f64> {
    gesture_value(
        ui,
        id,
        key,
        label,
        value,
        Number {
            range,
            speed: 0.05,
            suffix: " m",
        },
    )
}

/// A height row: the number, then how it is measured. Returns the new height, if the person changed one.
fn height_rows(
    ui: &mut egui::Ui,
    shape: u64,
    key: &str,
    name: &str,
    measured: &str,
    height: Height,
    ground: Option<f64>,
) -> Option<Height> {
    let (value, level) = match height {
        Height::Offset(v) => (v, false),
        Height::Level(v) => (v, true),
    };
    let mut change = None;
    let label = ui.label(name);
    let range = if level {
        -500.0..=9000.0
    } else {
        -500.0..=500.0
    };
    if let Some(v) = metres(ui, shape, key, &label, value, range) {
        change = Some(if level {
            Height::Level(v)
        } else {
            Height::Offset(v)
        });
    }
    ui.end_row();
    let label = ui.label(measured);
    // the same height, measured from the other reference: it needs the ground where the shape measures it
    let combo = ui
        .add_enabled_ui(ground.is_some(), |ui| {
            egui::ComboBox::from_id_salt((key, "from", shape))
                .selected_text(if level { LEVEL_TEXT } else { OFFSET_TEXT })
                .show_ui(ui, |ui| {
                    let g = ground.unwrap_or(0.0);
                    if ui.selectable_label(!level, OFFSET_TEXT).clicked() && level {
                        change = Some(Height::Offset((value - g).clamp(-500.0, 500.0)));
                    }
                    if ui.selectable_label(level, LEVEL_TEXT).clicked() && !level {
                        change = Some(Height::Level((value + g).clamp(-500.0, 9000.0)));
                    }
                })
        })
        .inner;
    if ground.is_none() {
        combo
            .response
            .clone()
            .on_hover_text("Waits for the elevation data");
    }
    combo.response.labelled_by(label.id);
    ui.end_row();
    change
}

/// The properties of a shape: what it serves, its heights or width, the soft edge, when it applies and Delete.
/// `attached_name` is the id of the way the shape belongs to, if any; `ground` is the DEM where its heights are
/// measured, for switching how a height is measured. Returns the change the person made, if any.
pub fn shape_properties(
    ui: &mut egui::Ui,
    shape: &Shape,
    attached_name: Option<String>,
    ground: ShapeGround,
) -> Option<ShapeChange> {
    let mut change = None;
    ui.label(RichText::new(super::shapes::kind_name(shape.kind)).strong());
    let serves = attached_name.map_or_else(
        || "Earthwork only".to_string(),
        |way| format!("Shapes the ground for way {way}"),
    );
    ui.label(RichText::new(serves).color(tokens::INK_QUIET));
    ui.add_space(6.0);
    egui::Grid::new(("shape-properties", shape.id))
        .num_columns(2)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            if let Some(h) = shape.target
                && let Some(h) = height_rows(
                    ui,
                    shape.id,
                    "target",
                    "Height",
                    "Measured from",
                    h,
                    ground.target,
                )
            {
                change = Some(ShapeChange::Target(h));
            }
            if let (Some(from), Some(to)) = (shape.from, shape.to) {
                if let Some(h) = height_rows(
                    ui,
                    shape.id,
                    "from",
                    "Height at start",
                    "Start measured from",
                    from,
                    ground.from,
                ) {
                    change = Some(ShapeChange::From(h));
                }
                if let Some(h) = height_rows(
                    ui,
                    shape.id,
                    "to",
                    "Height at end",
                    "End measured from",
                    to,
                    ground.to,
                ) {
                    change = Some(ShapeChange::To(h));
                }
            }
            if let Some(v) = shape.height_m {
                let name = if matches!(shape.kind, ShapeKind::Pit | ShapeKind::Ditch) {
                    "Depth"
                } else {
                    "Height"
                };
                let label = ui.label(name);
                if let Some(v) = metres(ui, shape.id, "height", &label, v, 0.0..=100.0) {
                    change = Some(ShapeChange::HeightM(v));
                }
                ui.end_row();
            }
            if let Some(v) = shape.width_m {
                let label = ui.label("Width");
                if let Some(v) = metres(ui, shape.id, "width", &label, v, 0.5..=200.0) {
                    change = Some(ShapeChange::WidthM(v));
                }
                ui.end_row();
            }
            let label = ui.label("Soft edge");
            if let Some(v) = metres(ui, shape.id, "blend", &label, shape.blend_m, 0.0..=200.0) {
                change = Some(ShapeChange::BlendM(v));
            }
            ui.end_row();
        });
    if let Some(stage) = stage_row(ui, shape.stage) {
        change = Some(ShapeChange::Stage(stage));
    }
    ui.add_space(6.0);
    if ui.button("Delete shape").clicked() {
        change = Some(ShapeChange::Delete);
    }
    change
}

/// When the shape applies: the two choices, Ground and Finish. The one that was clicked, if it is not the current.
fn stage_row(ui: &mut egui::Ui, current: Stage) -> Option<Stage> {
    let mut picked = None;
    ui.add_space(6.0);
    ui.label("Applies");
    ui.horizontal(|ui| {
        for (stage, word, tip) in [
            (
                Stage::Ground,
                "Ground",
                "Corrects the ground the roads are fitted on; roads do not change it.",
            ),
            (
                Stage::Finish,
                "Finish",
                "Shapes the finished terrain after the roads.",
            ),
        ] {
            if ui
                .selectable_label(current == stage, word)
                .on_hover_text(tip)
                .clicked()
            {
                picked = Some(stage);
            }
        }
    });
    picked
}
