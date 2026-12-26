// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The objects of the 3D view as boxes: which there are, where each stands and what kind of thing it is.
//!
//! What the last build made and what the user placed since are separate parts, so that an edit of one placed model
//! leaves the others alone; the plants and the rocks are a third one, because they are a layer of their own. Each part is made
//! again only when something it depends on changed, on a thread of its own when it is large. The transform is the one
//! of the world file ([`object_transform`]).
//!
//! An edit of a built object shows when the roads are built again, as on the map; only a deleted one goes at once.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

use eframe::egui::{self, Color32};
use naves_core::catalog::{
    BRIDGES_PREFIX, PANELS_PREFIX, PARTS_PREFIX, PieceCatalog, SAKHAL_BRIDGES_PREFIX,
    SAKHAL_PARTS_PREFIX, model_key, same_model,
};
use naves_core::edits::objects::{ObjectAction, PlacedModel};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::{Leaning, ObjectId, PlacedObject, Tilt};
use naves_core::render::MapLayer;
use naves_core::vegetation::TREE_PRESET;
use naves_export::build::{has_own_origin, is_piece_preset, is_road_preset, leans};
use naves_export::catalog_read::in_road_catalog_folder;
use naves_export::generate::{Generated, Source};
use naves_export::model_catalog::{Category, ModelInfo};
use naves_export::plant_library::library_model;
use naves_export::transform::{
    Orientation, object_matrix, object_transform, orientation_of, placed_height,
};
use naves_render::{
    DVec3, Hit, Instance, Marks, ObjectKey, ObjectLook, ObjectSet, Objects, StandInKind, Tiling,
};

use super::VisibleLayer;
use crate::gui::edit::gizmo_tool::{BuiltPose, Subject};
use crate::gui::edit::hit::Target;
use crate::gui::models::Read;
use crate::gui::theme::{map_objects, tokens};
use crate::gui::{NavesApp, layers, selection, shortcuts};

/// A part with more objects than this is made on a thread of its own.
const INLINE: usize = 1000;
/// The id of what is acted on and not saved yet: one no entry of a file has.
pub const GHOST_ID: u64 = u64::MAX;
/// The key of its box.
pub const GHOST: ObjectKey = ObjectKey::Placed(GHOST_ID);
/// How strongly that box is drawn while the model hangs at the pointer: it is not there yet.
const GHOST_OPACITY: f32 = 0.6;

/// What the shell hands to the 3D view for the objects each frame.
pub struct ObjectInputs<'a> {
    /// What the last build made, also while the next one runs.
    pub generated: Option<&'a Arc<Generated>>,
    /// The road catalogue, once it is read.
    pub roads: Option<&'a Arc<PieceCatalog>>,
    /// The general catalogue, once it is read.
    pub models: Option<&'a Arc<Read>>,
    /// Whether the buildings and props are drawn as their models; when this is off, every object is its box.
    pub models_on: bool,
    /// The project's data with the edits of the session, and a number that changes with every edit and every read.
    pub source: Option<(&'a Source, (u64, u64))>,
    /// What is acted on now and not saved yet.
    pub ghost: Option<Ghost>,
    /// Which of them are drawn, and how.
    pub shown: Shown,
}

/// An object that is drawn by itself, because it changes with every move of the pointer.
#[derive(Debug, Clone, PartialEq)]
pub enum Ghost {
    /// The model that Place would put down now, as the entry a click would make, with [`GHOST_ID`].
    Hanging(PlacedModel),
    /// An object that is being moved, turned or scaled, as it is now; its box of before is not drawn.
    Dragged(Subject),
}

/// Which objects the 3D view draws.
pub struct Shown {
    /// How strongly the objects are drawn; [`None`] while their layer is hidden.
    pub objects: Option<f32>,
    /// How strongly the plants and the rocks are drawn; [`None`] while their layer is hidden.
    pub trees: Option<f32>,
    /// What is selected and under the pointer.
    pub marks: Marks,
}

/// The catalogues the size, the centre and the kind of a model come from.
#[derive(Clone, Default)]
pub struct Catalogues {
    /// The road pieces, junctions, bridges and panels.
    pub roads: Option<Arc<PieceCatalog>>,
    /// All models of the game and the mods.
    pub models: Option<Arc<Read>>,
}

/// What the box of a model is made from.
#[derive(Clone, Debug, PartialEq)]
struct Shape {
    kind: StandInKind,
    /// The box around the point the world file positions, in model space.
    min: [f32; 3],
    max: [f32; 3],
    /// See [`object_transform`].
    centre: Option<[f32; 3]>,
    /// The build puts it upright whatever its entry says; it is a search in the road catalogue too.
    upright: bool,
    /// The path of the model, for a building or a prop that the game or a mod has: it is drawn as that model
    /// instead of its box when the view has read it.
    model: Option<Arc<str>>,
}

/// The cube that stands for a model nothing is known about: 1 m, on the ground.
const UNKNOWN: Shape = Shape {
    kind: StandInKind::Unknown,
    min: [-0.5, 0.0, -0.5],
    max: [0.5, 1.0, 0.5],
    centre: None,
    upright: true,
    model: None,
};

/// The shapes of the models met so far: a search in the road catalogue goes through all of it.
struct Shapes<'a> {
    catalogues: &'a Catalogues,
    known: BTreeMap<(Option<&'a str>, &'a str), Shape>,
}

impl<'a> Shapes<'a> {
    fn new(catalogues: &'a Catalogues) -> Self {
        Self {
            catalogues,
            known: BTreeMap::new(),
        }
    }

    fn of(&mut self, preset: Option<&'a str>, model: &'a str) -> Shape {
        self.known
            .entry((preset, model))
            .or_insert_with(|| shape_of(self.catalogues, preset, model))
            .clone()
    }
}

fn shape_of(catalogues: &Catalogues, preset: Option<&str>, model: &str) -> Shape {
    let roads = catalogues.roads.as_deref();
    let key = model_key(model);
    let info = catalogues
        .models
        .as_ref()
        .and_then(|read| read.catalog.model(model));
    let kind = kind_of(roads, info, preset, &key);
    let upright = is_upright(roads, preset, model);
    let own_origin = has_own_origin(roads, preset, model)
        || (roads.is_none() && road_folder(&key).is_some() && !leans(preset));
    if let Some(info) = info {
        let mut max = info.bounds.max;
        let deck = roads.and_then(|roads| deck_of(roads, model));
        if let Some(deck) = deck.filter(|deck| (info.bounds.min[1]..max[1]).contains(deck)) {
            max[1] = deck;
        }
        // only a building and a prop of the catalogue are drawn as their model, and only these two are read
        let drawn_as = matches!(kind, StandInKind::Building | StandInKind::Prop)
            .then(|| Arc::from(info.path.as_str()));
        return Shape {
            kind,
            min: info.bounds.min,
            max,
            centre: Some(info.centre)
                .filter(|centre| !own_origin && centre.iter().any(|c| c.abs() > 0.0)),
            upright,
            model: drawn_as,
        };
    }
    match roads.and_then(|roads| box_of_a_road_model(roads, model, own_origin)) {
        Some((min, max)) => Shape {
            kind,
            min,
            max,
            centre: None,
            upright,
            model: None,
        },
        None => library_model(model).map_or(UNKNOWN, |plant| Shape {
            kind: StandInKind::Plant,
            min: plant.bbox_min,
            max: plant.bbox_max,
            centre: Some(plant.centre),
            upright,
            model: None,
        }),
    }
}

/// The height of the deck of a bridge of the road catalogue, in model space. Its box ends there: a box as high as a truss
/// would hide the deck, and what is placed on it would hang over the deck.
fn deck_of(roads: &PieceCatalog, model: &str) -> Option<f32> {
    let mut bridges = roads.bridges().iter();
    let bridge = bridges.find(|b| same_model(&b.model, model))?;
    Some(narrow(bridge.deck_height))
}

/// Whether the build puts `model`, made by `preset` or placed by the user, upright whatever its entry says.
#[must_use]
pub fn is_upright(roads: Option<&PieceCatalog>, preset: Option<&str>, model: &str) -> bool {
    // it does not depend on how the entry turns the model, and some lean whatever their model. Without the road
    // catalogue its models are told by their folder, so that they do not stand askew meanwhile
    let by_the_build = matches!(
        orientation_of(preset, model, roads, 0.0, 0.0),
        Orientation::Upright
    );
    let by_its_folder =
        roads.is_none() && in_road_catalog_folder(&model_key(model)) && !by_a_profile(preset);
    !leans(preset) && (by_the_build || by_its_folder)
}

/// Whether the engine lays a placed `model` on the ground whatever its height: a road piece or a junction, not a panel.
#[must_use]
pub fn is_laid_on_the_ground(roads: Option<&PieceCatalog>, model: &str) -> bool {
    kind_of(roads, None, None, &model_key(model)) == StandInKind::Road
}

/// Whether the build places what stands at (`x`, `y`): on the map, its edges with it.
#[must_use]
pub fn is_on_the_map(map_size_m: f64, x: f64, y: f64) -> bool {
    let on_map = 0.0..=map_size_m;
    on_map.contains(&x) && on_map.contains(&y)
}

/// Whether the rail or the water stage made the object: it follows the profile of its line.
fn by_a_profile(preset: Option<&str>) -> bool {
    preset.is_some_and(|preset| is_piece_preset(preset) && !is_road_preset(preset))
}

/// What the folder of a model of the road archives says it is: a road part or a rigid bridge or panel.
fn road_folder(key: &str) -> Option<StandInKind> {
    if [PARTS_PREFIX, SAKHAL_PARTS_PREFIX]
        .iter()
        .any(|prefix| key.starts_with(prefix))
    {
        Some(StandInKind::Road)
    } else if [BRIDGES_PREFIX, PANELS_PREFIX, SAKHAL_BRIDGES_PREFIX]
        .iter()
        .any(|prefix| key.starts_with(prefix))
    {
        Some(StandInKind::Bridge)
    } else {
        None
    }
}

fn kind_of(
    roads: Option<&PieceCatalog>,
    info: Option<&ModelInfo>,
    preset: Option<&str>,
    key: &str,
) -> StandInKind {
    // what the vegetation stage planted is a plant whatever its folder
    if preset == Some(TREE_PRESET) {
        return StandInKind::Plant;
    }
    if let Some(roads) = roads {
        // a panel is a road part of the catalogue, but it is rigid: it does not lie down on the ground
        if roads.bridges().iter().any(|b| same_model(&b.model, key))
            || roads.panels().iter().any(|p| same_model(&p.model, key))
        {
            return StandInKind::Bridge;
        }
        if roads.is_road_part(key) {
            return StandInKind::Road;
        }
    }
    let folder = road_folder(key).filter(|&kind| roads.is_none() || kind == StandInKind::Bridge);
    if let Some(kind) = folder {
        return kind;
    }
    match info.map(|info| &info.category) {
        Some(Category::Buildings | Category::Military) => StandInKind::Building,
        Some(Category::Plants) => StandInKind::Plant,
        Some(Category::Mod(_)) => mod_folder(key),
        _ => StandInKind::Prop,
    }
}

/// What the folders of a mod's model say it is; a mod names them as it likes.
fn mod_folder(key: &str) -> StandInKind {
    let folders = || key.rsplit('\\').skip(1);
    let any = |names: &[&str]| folders().any(|f| names.iter().any(|name| f.starts_with(name)));
    if any(&["plant", "tree", "bush", "vegetation"]) {
        StandInKind::Plant
    } else if any(&[
        "building",
        "structure",
        "residential",
        "industrial",
        "military",
        "house",
    ]) {
        StandInKind::Building
    } else {
        StandInKind::Prop
    }
}

/// The box of a model the road catalogue has the size of, around the point the build puts it at: how high it is, is
/// known of bridges and panels only.
fn box_of_a_road_model(
    roads: &PieceCatalog,
    model: &str,
    own_origin: bool,
) -> Option<([f32; 3], [f32; 3])> {
    let (bottom, top) =
        if let Some(b) = roads.bridges().iter().find(|b| same_model(&b.model, model)) {
            (b.deck_height - b.deck_thickness, b.deck_height)
        } else if let Some(p) = roads.panels().iter().find(|p| same_model(&p.model, model)) {
            let (x, z) = if p.along_x {
                (p.along, p.across)
            } else {
                (p.across, p.along)
            };
            let (half_x, half_z) = (x / 2.0, z / 2.0);
            return Some((
                [-half_x, p.top - p.thickness, -half_z].map(narrow),
                [half_x, p.top, half_z].map(narrow),
            ));
        } else {
            (0.0, 0.0)
        };
    let outline = if own_origin {
        roads.footprint(model)
    } else {
        roads.placed_footprint(model)
    }?;
    // the outline is along model z, then across along model x
    let start = (f64::INFINITY, f64::NEG_INFINITY);
    let (z, x) = outline
        .iter()
        .fold((start, start), |(z, x), &(along, across)| {
            (
                (z.0.min(along), z.1.max(along)),
                (x.0.min(across), x.1.max(across)),
            )
        });
    Some(([x.0, bottom, z.0].map(narrow), [x.1, top, z.1].map(narrow)))
}

fn free(pitch_rad: f64, roll_rad: f64) -> Orientation {
    Orientation::Free {
        pitch_rad,
        roll_rad,
    }
}

/// `object` as a box: `shape` where the world file puts it, turned as `orientation` says unless the shape is upright.
fn instance(
    key: ObjectKey,
    object: &PlacedObject,
    height: f32,
    shape: &Shape,
    orientation: Orientation,
    ground: &Heightmap,
) -> Instance {
    let unknown = shape.kind == StandInKind::Unknown;
    let orientation = if shape.upright {
        Orientation::Upright
    } else {
        orientation
    };
    // the cube says "something is here" and has one size
    let cube = unknown.then(|| PlacedObject {
        scale: 1.0,
        ..object.clone()
    });
    let object = cube.as_ref().unwrap_or(object);
    let matrix = object_matrix(&object_transform(object, height, orientation, shape.centre));
    let mut instance = Instance {
        key,
        matrix,
        bbox_min: shape.min,
        bbox_max: shape.max,
        kind: shape.kind,
        lift: [0.0; 4],
        model: shape.model.clone(),
    };
    if shape.kind == StandInKind::Road
        && let Some([a, b, c, d, ..]) = instance.corners()
    {
        // the engine lays a road part on the ground
        instance.lift = [a, b, c, d]
            .map(|corner| narrow(ground.sample_game(corner.x, corner.y) - f64::from(height)));
    }
    instance
}

/// The boxes of the layer Objects that `generated` has, the forest objects among them, without the `deleted` ones and
/// without the placed models, which come from the edits.
pub(in crate::gui) fn built(
    generated: &Generated,
    deleted: &BTreeSet<ObjectId>,
    ground: &Heightmap,
    catalogues: &Catalogues,
) -> Vec<Instance> {
    let bridges: BTreeMap<usize, u64> = generated.bridge_entries.iter().copied().collect();
    let mut shapes = Shapes::new(catalogues);
    let of = generated.objects.iter().zip(&generated.heights);
    let turns = generated.pitches.iter().zip(&generated.rolls);
    let mut boxes: Vec<Instance> = of
        .zip(turns)
        .enumerate()
        .filter_map(|(index, ((object, &height), (&pitch, &roll)))| {
            let key = match (&object.id, bridges.get(&index)) {
                (Some(id), _) if deleted.contains(id) => return None,
                (Some(id), _) => ObjectKey::Built(id.clone()),
                (None, Some(&entry)) => ObjectKey::Bridge(entry),
                (None, None) => return None,
            };
            let preset = object.id.as_ref().map(|id| id.preset.as_str());
            let shape = shapes.of(preset, &object.model);
            let turned = free(pitch, roll);
            Some(instance(key, object, height, &shape, turned, ground))
        })
        .collect();
    boxes.extend(leaning(
        all_of(&generated.forestry),
        deleted,
        ground,
        &mut shapes,
    ));
    boxes
}

/// The boxes of the layer Trees: the plants and the rocks of `generated`, without the `deleted` ones.
fn trees(
    generated: &Generated,
    deleted: &BTreeSet<ObjectId>,
    ground: &Heightmap,
    catalogues: &Catalogues,
) -> Vec<Instance> {
    let plants = (generated.vegetation.iter())
        .zip(&generated.vegetation_heights)
        .zip(&generated.vegetation_tilts);
    let objects = plants.chain(all_of(&generated.rocks));
    leaning(objects, deleted, ground, &mut Shapes::new(catalogues)).collect()
}

/// An object, the height of its author's zero and its lean.
type Standing<'a> = ((&'a PlacedObject, &'a f32), &'a Tilt);

fn all_of(leaning: &Leaning) -> impl Iterator<Item = Standing<'_>> {
    (leaning.objects.iter())
        .zip(&leaning.zeros_m)
        .zip(&leaning.tilts)
}

/// The boxes of `objects` that lean, without the `deleted` ones.
fn leaning<'a>(
    objects: impl Iterator<Item = Standing<'a>>,
    deleted: &BTreeSet<ObjectId>,
    ground: &Heightmap,
    shapes: &mut Shapes<'a>,
) -> impl Iterator<Item = Instance> {
    objects.filter_map(move |((object, &height), &tilt)| {
        let id = object.id.as_ref().filter(|id| !deleted.contains(id))?;
        let shape = shapes.of(Some(id.preset.as_str()), &object.model);
        let key = ObjectKey::Built(id.clone());
        let turned = Orientation::Leaning(tilt);
        Some(instance(key, object, height, &shape, turned, ground))
    })
}

/// Where the placed models stand: the parts of the project that matter for them.
#[derive(Clone, Copy)]
pub struct Site<'a> {
    /// Between the globe and the map.
    pub frame: &'a MapGeo,
    /// The side of the map in metres.
    pub map_size_m: f64,
    /// Map metres per real metre of height.
    pub height_scale: f64,
}

/// The placed model `entry` as an object of the world and the height of its zero on the terrain `ground`; [`None`] for
/// one that is not on the map, which the build leaves out.
fn standing(
    entry: &PlacedModel,
    site: &Site<'_>,
    ground: &Heightmap,
) -> Option<(PlacedObject, f32)> {
    let (x, y) = site.frame.to_map(entry.at.0, entry.at.1).ok()?;
    if !is_on_the_map(site.map_size_m, x, y) {
        return None;
    }
    let object = PlacedObject {
        id: None,
        model: entry.model.clone(),
        x,
        y,
        yaw: entry.yaw_deg.to_radians(),
        scale: entry.scale,
    };
    let height = placed_height(ground, x, y, entry.height, site.height_scale);
    Some((object, height))
}

/// The height of the zero of the object `built` where it is now: as far over the ground as where the build put it.
fn built_height(built: &BuiltPose, ground: &Heightmap) -> f32 {
    let under = |x: f64, y: f64| ground.sample_game(x, y);
    let climb = under(built.object.x, built.object.y) - under(built.built_at.x, built.built_at.y);
    built.height + narrow(climb)
}

/// The zero of `subject` on the map, on the terrain `ground`: what a gizmo is about.
#[must_use]
pub fn zero_of(subject: &Subject, site: &Site<'_>, ground: &Heightmap) -> Option<DVec3> {
    let (object, height) = match subject {
        Subject::Model(entry) => standing(entry, site, ground)?,
        Subject::Built(built) => (built.object.clone(), built_height(built, ground)),
    };
    Some(DVec3::new(object.x, object.y, f64::from(height)))
}

/// The box of an object that is being dragged.
fn dragged(
    subject: &Subject,
    site: &Site<'_>,
    ground: &Heightmap,
    catalogues: &Catalogues,
) -> Vec<Instance> {
    match subject {
        Subject::Model(entry) => {
            let mut boxes = placed(std::slice::from_ref(entry), site, ground, catalogues);
            for b in &mut boxes {
                b.key = GHOST;
            }
            boxes
        }
        Subject::Built(built) => {
            let object = &built.object;
            let preset = object.id.as_ref().map(|id| id.preset.as_str());
            let shape = shape_of(catalogues, preset, &object.model);
            let height = built_height(built, ground);
            vec![instance(
                GHOST,
                object,
                height,
                &shape,
                built.orientation,
                ground,
            )]
        }
    }
}

/// The boxes of the placed `models` that are on the map, on the terrain `ground`.
fn placed(
    models: &[PlacedModel],
    site: &Site<'_>,
    ground: &Heightmap,
    catalogues: &Catalogues,
) -> Vec<Instance> {
    let mut shapes = Shapes::new(catalogues);
    models
        .iter()
        .filter_map(|entry| {
            let (object, height) = standing(entry, site, ground)?;
            let shape = shapes.of(None, &entry.model);
            let turned = free(entry.pitch_deg.to_radians(), entry.roll_deg.to_radians());
            let key = ObjectKey::Placed(entry.id);
            Some(instance(key, &object, height, &shape, turned, ground))
        })
        .collect()
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "metres of a model or a map to the 32 bits of the world file"
    )]
    let narrowed = v as f32;
    narrowed
}

/// Names a value by the memory it is in. A weak handle: a part that is not shown must not keep an old build, but the
/// address is not given to another value while the handle is there.
pub(in crate::gui) struct Same<T>(Option<Weak<T>>);

impl<T> Same<T> {
    /// The identity of `value`, which the 3D view keeps to know when to make a part, or its models, again.
    pub(in crate::gui) fn of(value: Option<&Arc<T>>) -> Self {
        Self(value.map(Arc::downgrade))
    }
}

impl<T> PartialEq for Same<T> {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Weak::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

/// What a part was made from; it is made again when this changes.
#[derive(PartialEq)]
struct Key {
    generated: Same<Generated>,
    ground: Same<Heightmap>,
    roads: Same<PieceCatalog>,
    models: Same<Read>,
    deleted: Same<BTreeSet<ObjectId>>,
    /// The state of the edits, and the bits of the height scale; only of the placed models.
    edits: Option<((u64, u64), u64)>,
}

/// The state of the edits: see [`ObjectInputs::source`].
type EditState = Option<(u64, u64)>;

/// One part of the list.
#[derive(Default)]
struct Part {
    /// What `shown` or the job in progress is made from.
    key: Option<Key>,
    shown: Arc<Objects>,
    job: Option<Receiver<Objects>>,
    /// The objects of `shown` that are not there any more: they go at once, however long the next list takes.
    gone: Arc<BTreeSet<ObjectKey>>,
    /// The list and the state of the edits `gone` was worked out from.
    gone_of: Option<(u64, EditState)>,
}

impl Part {
    /// Takes in a finished job; false while one runs.
    fn poll(&mut self) -> bool {
        match self.job.as_ref().map(Receiver::try_recv) {
            Some(Ok(objects)) => self.shown = Arc::new(objects),
            Some(Err(TryRecvError::Empty)) => return false,
            // `Disconnected` is a thread that ended without a result: what is there stays
            Some(Err(TryRecvError::Disconnected)) | None => {}
        }
        self.job = None;
        true
    }

    /// Makes the part again when `key` is not the one it was made from and no job runs: here, or for more than
    /// `inline` objects on a thread that repaints the window when it is done. Until then the old one is shown.
    fn update(
        &mut self,
        ctx: &egui::Context,
        key: Key,
        (count, inline): (usize, usize),
        make: impl FnOnce() -> Objects + Send + 'static,
    ) {
        if !self.poll() || self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        if count <= inline {
            self.shown = Arc::new(make());
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            tx.send(make()).ok(); // the view may be gone already
            ctx.request_repaint();
        });
        self.job = Some(rx);
    }

    /// The list to draw and pick, `state` being that of the edits and `gone` the ones of the list that they take away.
    fn set(
        &mut self,
        opacity: f32,
        state: EditState,
        gone: impl FnOnce(&Objects) -> BTreeSet<ObjectKey>,
    ) -> ObjectSet {
        let of = Some((self.shown.id(), state));
        if self.gone_of != of {
            self.gone = Arc::new(gone(&self.shown));
            self.gone_of = of;
        }
        ObjectSet {
            gone: Arc::clone(&self.gone),
            ..ObjectSet::new(Arc::clone(&self.shown), opacity)
        }
    }
}

/// The `deleted` objects of the build that a list still has.
fn deleted_of(deleted: &BTreeSet<ObjectId>) -> impl FnOnce(&Objects) -> BTreeSet<ObjectKey> {
    |list| {
        let keys = deleted.iter().cloned().map(ObjectKey::Built);
        keys.filter(|key| list.find(key).next().is_some()).collect()
    }
}

/// The box of a [`Ghost`], kept while nothing about it changes.
struct Kept {
    ghost: Ghost,
    key: Key,
    objects: Arc<Objects>,
}

/// The list of the boxes, kept between frames.
pub struct StandIns {
    built: Part,
    placed: Part,
    trees: Part,
    ghost: Option<Kept>,
    /// The generated objects the edits delete, and the state of the edits they were read from.
    deleted: Arc<BTreeSet<ObjectId>>,
    deleted_of: EditState,
    /// See [`INLINE`]; the tests set it.
    pub inline: usize,
}

impl Default for StandIns {
    fn default() -> Self {
        Self {
            built: Part::default(),
            placed: Part::default(),
            trees: Part::default(),
            ghost: None,
            deleted: Arc::default(),
            deleted_of: None,
            inline: INLINE,
        }
    }
}

/// The terrain the boxes stand on.
pub struct Ground<'a> {
    /// The heights the view shows.
    pub shown: &'a Arc<Heightmap>,
    /// A stroke is being dragged: `shown` changes with every frame, and only the placed models follow it.
    pub dragging: bool,
    /// How it is cut into tiles.
    pub tiling: Tiling,
    /// Map metres per real metre of height.
    pub height_scale: f64,
}

impl StandIns {
    /// The boxes to draw and pick this frame, brought up to date with `inputs`: the built objects, the placed models
    /// and the trees, each only while its layer shows.
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        inputs: &ObjectInputs<'_>,
        ground: &Ground<'_>,
    ) -> Vec<ObjectSet> {
        self.note_deleted(inputs);
        let state = self.deleted_of;
        let catalogues = Catalogues {
            roads: inputs.roads.cloned(),
            models: inputs.models.cloned(),
        };
        let mut sets = Vec::new();
        if let Some(opacity) = inputs.shown.objects {
            if ground.dragging && self.built.key.is_some() {
                self.built.poll();
            } else {
                self.update_built(ctx, inputs, &catalogues, ground);
            }
            self.update_placed(ctx, inputs, &catalogues, ground);
            let of_the_build = self.built.set(opacity, state, deleted_of(&self.deleted));
            let placed = self.placed.set(opacity, state, |list| {
                let models = inputs.source.map(|(source, _)| &source.objects.models);
                let left: BTreeSet<u64> = models.into_iter().flatten().map(|m| m.id).collect();
                let keys = list.instances().iter().map(|instance| &instance.key);
                keys.filter(|key| matches!(key, ObjectKey::Placed(id) if !left.contains(id)))
                    .cloned()
                    .collect()
            });
            sets.extend([of_the_build, placed]);
        }
        if let Some(opacity) = inputs.shown.trees {
            self.update_trees(ctx, inputs, &catalogues, ground);
            let gone = deleted_of(&self.deleted);
            sets.push(self.trees.set(opacity, state, gone));
        }
        // what is not seen is not picked either
        sets.retain(|set| set.opacity > 0.0 && !set.objects.instances().is_empty());
        sets
    }

    /// The box of what is acted on, apart from the others, so that they stay as they are while it moves: the box its
    /// entry would have, whatever the layers show. That of a placed model that was let go stays until the list of the
    /// placed models has it, too (see [`StandIns::let_go`]).
    pub fn ghost(&mut self, inputs: &ObjectInputs<'_>, ground: &Ground<'_>) -> Option<ObjectSet> {
        let Some((ghost, (source, state))) = inputs.ghost.as_ref().zip(inputs.source) else {
            if self.let_go(inputs).is_none() {
                self.ghost = None;
            }
            return self.set_of_the_ghost(inputs);
        };
        let scale = ground.height_scale;
        let key = Key {
            generated: Same::of(None),
            ground: Same::of(Some(ground.shown)),
            roads: Same::of(inputs.roads),
            models: Same::of(inputs.models),
            deleted: Same::of(None),
            edits: Some((state, scale.to_bits())),
        };
        let same = |kept: &Kept| kept.ghost == *ghost && kept.key == key;
        if !self.ghost.as_ref().is_some_and(same) {
            let catalogues = Catalogues {
                roads: inputs.roads.cloned(),
                models: inputs.models.cloned(),
            };
            let site = Site {
                frame: &source.frame,
                map_size_m: source.map_size_m,
                height_scale: scale,
            };
            let boxes = match ghost {
                Ghost::Hanging(model) => placed(
                    std::slice::from_ref(model),
                    &site,
                    ground.shown,
                    &catalogues,
                ),
                Ghost::Dragged(subject) => dragged(subject, &site, ground.shown, &catalogues),
            };
            self.ghost = Some(Kept {
                ghost: ghost.clone(),
                key,
                objects: Arc::new(Objects::new(boxes, ground.tiling)),
            });
        }
        self.set_of_the_ghost(inputs)
    }

    fn set_of_the_ghost(&self, inputs: &ObjectInputs<'_>) -> Option<ObjectSet> {
        let kept = self.ghost.as_ref()?;
        let opacity = match &kept.ghost {
            Ghost::Hanging(_) => GHOST_OPACITY,
            // as strong as the box it is taken from; one of a hidden layer is seen while it moves
            Ghost::Dragged(subject) => {
                let layer = if subject.is_a_mark() {
                    inputs.shown.trees
                } else {
                    inputs.shown.objects
                };
                layer.filter(|opacity| *opacity > 0.0).unwrap_or(1.0)
            }
        };
        (!kept.objects.instances().is_empty())
            .then(|| ObjectSet::new(Arc::clone(&kept.objects), opacity))
    }

    /// The placed model whose drag was saved while the list of the placed models is still being made: its box is drawn
    /// where it was let go, and the one of the old list is not.
    pub fn let_go(&self, inputs: &ObjectInputs<'_>) -> Option<ObjectKey> {
        let kept = self.ghost.as_ref()?;
        let Ghost::Dragged(subject @ Subject::Model(model)) = &kept.ghost else {
            return None;
        };
        let (source, state) = inputs.source?;
        // given up, or edited since
        let is_saved = || source.objects.models.contains(model);
        let of = self.placed.key.as_ref().and_then(|key| key.edits);
        let is_made = self.placed.job.is_none() && of.is_some_and(|(of, _)| of == state);
        let is_waited_for = inputs.ghost.is_none() && inputs.shown.objects.is_some() && !is_made;
        (is_waited_for && is_saved()).then(|| subject.key())
    }

    /// Reads which generated objects the edits delete. The same ones as before keep their handle, so that an edit of
    /// a placed model leaves the built objects alone.
    fn note_deleted(&mut self, inputs: &ObjectInputs<'_>) {
        let state = inputs.source.map(|(_, state)| state);
        if self.deleted_of == state {
            return;
        }
        self.deleted_of = state;
        let edits = inputs.source.map(|(source, _)| &source.objects.objects);
        let deleted: BTreeSet<ObjectId> = edits
            .into_iter()
            .flatten()
            .filter(|edit| matches!(edit.edit, ObjectAction::Deleted))
            .map(|edit| edit.object.clone())
            .collect();
        if deleted != *self.deleted {
            self.deleted = Arc::new(deleted);
        }
    }

    fn update_built(
        &mut self,
        ctx: &egui::Context,
        inputs: &ObjectInputs<'_>,
        catalogues: &Catalogues,
        ground: &Ground<'_>,
    ) {
        let key = Key {
            generated: Same::of(inputs.generated),
            ground: Same::of(Some(ground.shown)),
            roads: Same::of(inputs.roads),
            models: Same::of(inputs.models),
            deleted: Same::of(Some(&self.deleted)),
            edits: None,
        };
        let count = inputs
            .generated
            .map_or(0, |g| g.objects.len() + g.forestry.objects.len());
        let (generated, catalogues) = (inputs.generated.cloned(), catalogues.clone());
        let (deleted, heights) = (Arc::clone(&self.deleted), Arc::clone(ground.shown));
        let tiling = ground.tiling;
        self.built.update(ctx, key, (count, self.inline), move || {
            let boxes = generated.map(|g| built(&g, &deleted, &heights, &catalogues));
            Objects::new(boxes.unwrap_or_default(), tiling)
        });
    }

    fn update_trees(
        &mut self,
        ctx: &egui::Context,
        inputs: &ObjectInputs<'_>,
        catalogues: &Catalogues,
        ground: &Ground<'_>,
    ) {
        let key = Key {
            generated: Same::of(inputs.generated),
            // A plant or a rock stands where the build put it, whatever the terrain of the view. Only a road piece in the
            // place of one lies on the ground, as in the game; its corners follow a changed terrain with the next build,
            // so that a stroke of a brush does not make the boxes of all plants again.
            ground: Same::of(None),
            roads: Same::of(None),
            models: Same::of(inputs.models),
            deleted: Same::of(Some(&self.deleted)),
            edits: None,
        };
        let count = inputs
            .generated
            .map_or(0, |g| g.vegetation.len() + g.rocks.objects.len());
        let (generated, catalogues) = (inputs.generated.cloned(), catalogues.clone());
        let (deleted, heights) = (Arc::clone(&self.deleted), Arc::clone(ground.shown));
        let tiling = ground.tiling;
        self.trees.update(ctx, key, (count, self.inline), move || {
            let boxes = generated.map(|g| trees(&g, &deleted, &heights, &catalogues));
            Objects::new(boxes.unwrap_or_default(), tiling)
        });
    }

    fn update_placed(
        &mut self,
        ctx: &egui::Context,
        inputs: &ObjectInputs<'_>,
        catalogues: &Catalogues,
        ground: &Ground<'_>,
    ) {
        let scale = ground.height_scale;
        let key = Key {
            generated: Same::of(None),
            ground: Same::of(Some(ground.shown)),
            roads: Same::of(inputs.roads),
            models: Same::of(inputs.models),
            deleted: Same::of(None),
            edits: inputs.source.map(|(_, state)| (state, scale.to_bits())),
        };
        // the models are copied out of the session, which is never shared with a thread (an edit would copy all of it),
        // but only for a list that is made now
        if !self.placed.poll() || self.placed.key.as_ref() == Some(&key) {
            return;
        }
        let entries = inputs.source.map(|(source, _)| {
            (
                source.objects.models.clone(),
                source.frame.clone(),
                source.map_size_m,
            )
        });
        let count = entries.as_ref().map_or(0, |(models, ..)| models.len());
        let (catalogues, heights) = (catalogues.clone(), Arc::clone(ground.shown));
        let tiling = ground.tiling;
        self.placed.update(ctx, key, (count, self.inline), move || {
            let boxes = entries.map(|(models, frame, map_size_m)| {
                let site = Site {
                    frame: &frame,
                    map_size_m,
                    height_scale: scale,
                };
                placed(&models, &site, &heights, &catalogues)
            });
            Objects::new(boxes.unwrap_or_default(), tiling)
        });
    }
}

/// The colours of the boxes, for a screen with `scale` pixels per point.
pub fn look(scale: f32) -> ObjectLook {
    let rgb = |colour: Color32| {
        let [r, g, b, _] = colour.to_array();
        [r, g, b].map(|v| f32::from(v) / 255.0)
    };
    ObjectLook {
        road: rgb(map_objects::ROAD),
        bridge: rgb(map_objects::BRIDGE),
        building: rgb(map_objects::BUILDING),
        plant: rgb(map_objects::PLANT),
        prop: rgb(map_objects::PROP),
        unknown: rgb(map_objects::UNKNOWN),
        edge: rgb(tokens::GROUND),
        selected: rgb(tokens::ACTIVE),
        hovered: rgb(tokens::ACTIVE),
        marker: rgb(tokens::PROBLEM),
        marker_edge: [1.0; 3],
        scale,
    }
}

impl NavesApp {
    /// How strongly `layer` is drawn now, also when it has no picture; [`None`] while it is off or hidden.
    fn layer_opacity(&self, layer: MapLayer) -> Option<f32> {
        let fade = f32::from(self.prefs.map.fade_percent) / 100.0;
        layers::visible(&self.panel, &self.levels, fade)
            .into_iter()
            .find(|visible: &VisibleLayer| visible.layer == layer)
            .map(|visible| visible.opacity)
    }

    /// Which objects the 3D view draws this frame, of `generated` and of what the user placed.
    pub(in crate::gui) fn shown_objects(&self, generated: Option<&Generated>) -> Shown {
        Shown {
            objects: self.layer_opacity(MapLayer::Objects),
            trees: self.layer_opacity(MapLayer::Trees),
            marks: self.object_marks(generated),
        }
    }

    /// The boxes of the selection, and the one under the pointer when a click would select it.
    fn object_marks(&self, generated: Option<&Generated>) -> Marks {
        let target = self.selection.as_ref().and_then(|s| s.target.as_ref());
        let selected = match target {
            Some(Target::Model(id)) => vec![ObjectKey::Placed(*id)],
            Some(Target::Built(id)) => vec![ObjectKey::Built(id.clone())],
            Some(Target::Span(id)) => generated
                .and_then(|g| g.spans.iter().find(|span| &span.id == id))
                .map(|span| {
                    let replacement = self.span_replacement(span);
                    span.objects
                        .iter()
                        .cloned()
                        .map(ObjectKey::Built)
                        .chain(replacement.map(|entry| ObjectKey::Bridge(entry.id)))
                        .collect()
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let dragged = self.gizmo.dragged().map(Subject::key);
        let selected = match &dragged {
            Some(_) => vec![GHOST],
            None => selected,
        };
        let hovered = match self.pointed.as_ref().map(|pointed| &pointed.hit) {
            Some(hit @ Hit::Object(key))
                if self.tool == shortcuts::ToolId::SELECT
                    && selection::may_pick(self, hit, self.held) =>
            {
                Some(key.clone())
            }
            _ => None,
        };
        Marks {
            selected,
            hovered,
            hidden: dragged,
        }
    }
}
