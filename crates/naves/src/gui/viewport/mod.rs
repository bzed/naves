// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Views of the map. Everything outside a view speaks map metres, never pixels, so that the shell, the tools and
//! the markers work the same on the top-down map and on a view that looks at the ground from the side.

pub mod gizmo;
pub mod map;
pub mod model_library;
pub mod stand_ins;
pub mod terrain;

use std::collections::VecDeque;
use std::sync::Arc;

use eframe::egui::{self, Modifiers};
use naves_core::edits::Stroke;
use naves_core::heightmap::Heightmap;
use naves_core::project::Project;
use naves_core::render::{MapLayer, Overlay};
use naves_render::Hit;

use super::edit::gizmo::Pull;
use super::edit::overlay::OverlayShape;
use super::worker::MapData;

/// A point on the map: metres east and north of the south-west corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldPoint {
    /// Metres east.
    pub x: f64,
    /// Metres north.
    pub y: f64,
}

/// A place on the map that both views can show: the centre and how many metres the view spans.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewFocus {
    /// The middle of the view.
    pub center: WorldPoint,
    /// The metres covered by the shorter side of a top-down view.
    pub span_m: f64,
}

/// What the pointer of a view is on: the nearest thing under it.
#[derive(Debug, Clone, PartialEq)]
pub struct Pointed {
    /// Where on the map.
    pub at: WorldPoint,
    /// How high, in metres; [`None`] on the map, which has no heights.
    pub z: Option<f64>,
    /// What it is.
    pub hit: Hit,
    /// What a model put down at the pointer stands on.
    pub footing: Footing,
    /// There is ground under the pointer, be it behind an object. Without it the `at` of a hover or a click is the
    /// point on the object, and a click is nothing for a tool that works on the ground.
    pub has_ground: bool,
}

/// What a model put down at the pointer stands on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Footing {
    /// The ground, or a road that lies on it: it goes to [`Pointed::at`].
    Here,
    /// The top of a building, bridge or prop, at [`Pointed::at`] and [`Pointed::z`]; the value is the height of the
    /// ground under it, in metres.
    Top(f64),
    /// A wall or a plant: it goes on the ground behind, at the `at` of the event.
    Behind,
    /// A wall or a plant with no ground behind it: nowhere.
    Nowhere,
}

impl Pointed {
    /// The ground at `at`, without a height: what a view from above points at.
    #[must_use]
    pub fn flat(at: WorldPoint) -> Self {
        Self {
            at,
            z: None,
            hit: Hit::Terrain,
            footing: Footing::Here,
            has_ground: true,
        }
    }
}

/// What happened in a view, in map metres. `at` is the point of the ground under the pointer, which the tools
/// work with, so that a building does not get in the way of a brush. `on` is the nearest thing under the pointer.
/// Where there is no ground behind an object, `at` of a hover or a click is the point on the object, and
/// [`Pointed::has_ground`] says so: a click is then for selecting and placing objects only. A press and a drag are not
/// sent there, and a release is at the last ground point.
#[derive(Debug, Clone, PartialEq)]
pub enum ViewEvent {
    /// The pointer moved over the map.
    Hover {
        /// Where.
        at: WorldPoint,
        /// What is under the pointer.
        on: Pointed,
    },
    /// The pointer left the view.
    Left,
    /// A button went down.
    Press {
        /// Where.
        at: WorldPoint,
        /// The modifier keys.
        modifiers: Modifiers,
        /// What is under the pointer.
        on: Pointed,
    },
    /// The pointer moved with the button down.
    Drag {
        /// Where.
        at: WorldPoint,
        /// The modifier keys.
        modifiers: Modifiers,
        /// What is under the pointer.
        on: Pointed,
    },
    /// The button went up after a drag.
    Release {
        /// Where.
        at: WorldPoint,
        /// The modifier keys.
        modifiers: Modifiers,
        /// What is under the pointer.
        on: Pointed,
    },
    /// A click.
    Click {
        /// Where.
        at: WorldPoint,
        /// The modifier keys.
        modifiers: Modifiers,
        /// What is under the pointer.
        on: Pointed,
    },
    /// A click with the secondary (right) button.
    SecondaryClick {
        /// Where.
        at: WorldPoint,
        /// The modifier keys.
        modifiers: Modifiers,
        /// What is under the pointer.
        on: Pointed,
    },
    /// A double click (it comes after the two clicks).
    DoubleClick {
        /// Where.
        at: WorldPoint,
        /// The modifier keys.
        modifiers: Modifiers,
        /// What is under the pointer.
        on: Pointed,
    },
    /// A handle of the gizmo, or the object it is at, was taken hold of. What the pointer does until [`ViewEvent::LetGo`]
    /// is for the gizmo alone: nothing else is sent of it.
    Grab,
    /// What the drag of it asks for now, measured from the grab.
    Pull(Pull),
    /// It was let go.
    LetGo,
}

/// A layer to draw over the base map, and how strongly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisibleLayer {
    /// Which layer.
    pub layer: MapLayer,
    /// 1 for the active level, less for the faded ones.
    pub opacity: f32,
}

/// The zoom factor for a wheel turn of `scroll` (positive scrolls up): below 1 zooms in. `invert` is the setting that turns
/// the wheel around. Every view takes its wheel zoom from here, so that the setting holds in all of them.
#[must_use]
pub fn zoom_factor(scroll: f64, invert: bool) -> f64 {
    let scroll = if invert { -scroll } else { scroll };
    (-scroll * 0.002).exp()
}

/// The kind of view a drag happens in; the drag rule differs only where a camera can look around.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    /// The 2D map.
    Map,
    /// The 3D view.
    ThreeD,
}

/// What a drag does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragRole {
    /// The active tool gets the drag.
    Tool,
    /// The view moves sideways (the map, or the camera in the 3D view).
    Pan,
    /// The 3D camera turns on the spot.
    Look,
    /// The 3D camera circles the point it looks at.
    Orbit,
}

/// What a drag with `button` and `modifiers` does in `view`, as in Workbench: the left button is the tool (with Alt it
/// orbits in the 3D view), the middle button pans, the right button pans the map and looks around in the 3D view. A
/// right click that does not move is not a drag: it is a secondary click and finishes a line. Every view uses this rule.
#[must_use]
pub fn drag_role(
    button: egui::PointerButton,
    modifiers: egui::Modifiers,
    view: ViewKind,
) -> DragRole {
    use egui::PointerButton::{Primary, Secondary};
    match (button, view) {
        (Primary, ViewKind::ThreeD) if modifiers.alt => DragRole::Orbit,
        (Primary, _) => DragRole::Tool,
        (Secondary, ViewKind::ThreeD) => DragRole::Look,
        _ => DragRole::Pan,
    }
}

/// What the shell hands to a view each frame.
pub struct ViewFrame<'a> {
    /// The data of the map.
    pub data: &'a Arc<MapData>,
    /// The project.
    pub project: &'a Project,
    /// The base map.
    pub base: Overlay,
    /// The layers to draw over it, bottom first.
    pub layers: &'a [VisibleLayer],
    /// The generated roads, once they are there; the road layers draw nothing before.
    pub roads: Option<&'a naves_export::generate::Generated>,
    /// What the 3D view draws the objects from.
    pub objects: stand_ins::ObjectInputs<'a>,
    /// The wheel zooms the other way.
    pub invert_zoom: bool,
    /// The editing overlay, over the layers, in map metres.
    pub overlay: &'a [OverlayShape],
    /// Counts up with every new `MapData` (and every change of what the pictures show).
    pub generation: u64,
    /// The terrain the roads shaped (what the game gets), and the generation of the terrain edits it was made
    /// from.
    pub shaped: Option<(Arc<Heightmap>, u64)>,
    /// The generation of the terrain edits that `data.heightmap` shows.
    pub terrain_gen: u64,
    /// The generation of the terrain edits the session holds now.
    pub edits_gen: u64,
    /// The terrain stroke being dragged, if any.
    pub stroke: Option<&'a StrokePreview>,
    /// The gizmo of the selected object; only the 3D view is given one.
    pub gizmo: Option<&'a super::edit::gizmo_tool::Offer>,
}

/// A terrain stroke that is being dragged and not saved yet.
#[derive(Debug, Clone, PartialEq)]
pub struct StrokePreview {
    /// The stroke as it will be saved.
    pub stroke: Stroke,
}

/// A way of looking at the map.
pub trait Viewport {
    /// The name, for the status line and the shortcut sheet.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the shortcut sheet names it (Task 4)")
    )]
    fn name(&self) -> &'static str;
    /// What kind of view it is: the 2D map unless it says otherwise.
    fn kind(&self) -> ViewKind {
        ViewKind::Map
    }
    /// Draws the view into `rect` and reports what happened there.
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        frame: &ViewFrame<'_>,
    ) -> Vec<ViewEvent>;
    /// The place on the map this view shows, once it knows.
    fn focus(&self) -> Option<ViewFocus>;
    /// Moves the view to a place; before the first `show` it is remembered.
    fn set_focus(&mut self, focus: ViewFocus);
    /// Where a map point is on the screen inside `rect`, or `None` when it is not visible (also behind a camera).
    fn project(&self, at: WorldPoint, rect: egui::Rect) -> Option<egui::Pos2>;
    /// Forgets the camera and every picture: the map under it has changed.
    fn reset(&mut self);
    /// Forgets the pictures only: they look different now, but the data is the same.
    fn invalidate(&mut self);
    /// How many pictures were rendered so far (for tests).
    #[cfg(test)]
    fn renders(&self) -> u64;
    /// Whether a picture of the map is held (for tests).
    #[cfg(test)]
    fn holds_picture(&self) -> bool;
    /// Moves the view by the held movement keys, in a way of its own. `false` (the default) leaves it to the shell,
    /// which moves the focus; the 3D view returns `true` and flies.
    fn fly(&mut self, movement: &super::shortcuts::Movement) -> bool {
        let _ = movement;
        false
    }
    /// Whether the view takes the presets of the compass rose. `false` (the default) for a view without them: the
    /// map has the whole-map button in the same corner instead.
    fn has_presets(&self) -> bool {
        false
    }
    /// Puts the view on `preset`. `true` when the view has presets and took it; `false` (the default) when it has
    /// none, and the shell should show the whole map instead.
    fn show_preset(&mut self, preset: naves_render::ViewPreset) -> bool {
        let _ = preset;
        false
    }
    /// The terrain the view shows, where that is one of its own; [`None`] (the default) for a view that draws the map
    /// data.
    fn shown_heights(&self) -> Option<Arc<Heightmap>> {
        None
    }
    /// The height of the terrain the view shows at `at` (for tests).
    #[cfg(test)]
    fn terrain_height(&self, at: WorldPoint) -> Option<f64> {
        let _ = at;
        None
    }
    /// The revision of a tile of the terrain the view shows; it changes when the tile is made again (for tests).
    #[cfg(test)]
    fn tile_revision(&self, tile: (u32, u32)) -> Option<u64> {
        let _ = tile;
        None
    }
    /// Shows `instances` in place of the objects of the project in a view that draws objects (for tests).
    #[cfg(test)]
    fn set_objects(&mut self, instances: Vec<naves_render::Instance>) {
        let _ = instances;
    }
    /// The scene of a view that has one (for tests).
    #[cfg(test)]
    fn scene(&self) -> Option<Arc<std::sync::RwLock<naves_render::Scene>>> {
        None
    }
    /// The models of a view that loads them (for tests).
    #[cfg(test)]
    fn model_library(&self) -> Option<&model_library::ModelLibrary> {
        None
    }
    /// Makes a list of more than `count` objects on a thread of its own (for tests).
    #[cfg(test)]
    fn set_inline_objects(&mut self, count: usize) {
        let _ = count;
    }
    /// The camera of a view that has one (for tests).
    #[cfg(test)]
    fn camera(&self) -> Option<naves_render::Camera> {
        None
    }
    /// Puts the camera of a view that has one (for tests).
    #[cfg(test)]
    fn set_camera(&mut self, camera: naves_render::Camera) {
        let _ = camera;
    }
}

/// The views of the editor and which one is shown.
pub struct ViewportSet {
    current: Box<dyn Viewport>,
    others: VecDeque<Box<dyn Viewport>>,
}

impl ViewportSet {
    /// A set of views; the first is shown. Without any, the map is shown.
    #[must_use]
    pub fn new(views: Vec<Box<dyn Viewport>>) -> Self {
        let mut views = VecDeque::from(views);
        let current = views
            .pop_front()
            .unwrap_or_else(|| Box::new(map::MapViewport::default()));
        Self {
            current,
            others: views,
        }
    }

    /// The view that is shown.
    #[must_use]
    pub fn active(&self) -> &dyn Viewport {
        self.current.as_ref()
    }

    /// The view that is shown.
    pub fn active_mut(&mut self) -> &mut dyn Viewport {
        self.current.as_mut()
    }

    /// Whether there is another view to switch to.
    #[must_use]
    pub fn can_switch(&self) -> bool {
        !self.others.is_empty()
    }

    /// Shows the next view at the place the current one shows.
    pub fn switch(&mut self) {
        let Some(mut next) = self.others.pop_front() else {
            return;
        };
        let focus = self.current.focus();
        std::mem::swap(&mut self.current, &mut next);
        self.others.push_back(next);
        if let Some(focus) = focus {
            self.current.set_focus(focus);
        }
    }

    /// Resets every view.
    pub fn reset_all(&mut self) {
        self.current.reset();
        for view in &mut self.others {
            view.reset();
        }
    }

    /// Drops the pictures of every view.
    pub fn invalidate_all(&mut self) {
        self.current.invalidate();
        for view in &mut self.others {
            view.invalidate();
        }
    }
}

/// What the GPU offers the 3D view: the formats of the window's colour and depth attachments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuInfo {
    /// The format of the window's colour target.
    pub format: eframe::wgpu::TextureFormat,
    /// The format of the window's depth attachment.
    pub depth: eframe::wgpu::TextureFormat,
}

/// The views of the editor: the map, and the 3D view when a GPU can draw it.
#[must_use]
pub fn default_views(gpu: Option<GpuInfo>) -> Vec<Box<dyn Viewport>> {
    let mut views: Vec<Box<dyn Viewport>> = vec![Box::new(map::MapViewport::default())];
    views.extend(gpu.map(|gpu| Box::new(terrain::TerrainViewport::new(gpu)) as Box<dyn Viewport>));
    views
}

#[cfg(test)]
mod default_tests {
    use super::*;

    #[test]
    fn the_map_view_has_none_of_the_3d_view_s_extras() {
        let mut views = default_views(None);
        assert_eq!(views.len(), 1);
        let map = &mut views[0];
        let at = WorldPoint { x: 1.0, y: 2.0 };
        assert!(!map.fly(&super::super::shortcuts::Movement {
            pan: (0.5, 0.5),
            zoom: 1.0,
        }));
        assert_eq!(map.terrain_height(at), None);
        assert_eq!(map.tile_revision((0, 0)), None);
        assert!(map.camera().is_none());
    }

    #[test]
    fn a_gpu_adds_the_3d_view() {
        let gpu = GpuInfo {
            format: eframe::wgpu::TextureFormat::Rgba8Unorm,
            depth: eframe::wgpu::TextureFormat::Depth24Plus,
        };
        let names: Vec<_> = default_views(Some(gpu)).iter().map(|v| v.name()).collect();
        assert_eq!(names.len(), 2);
        assert_eq!(names[1], "3D view");
    }
}
