// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The vegetation stage of the build (design 9): the ground that trees stand on, then the trees themselves.
//!
//! [`ground_for_vegetation`] runs right after the ground is decided and before the lots are painted, so that lots,
//! paths, the user's ground edits and the road beds still win over what it paints. [`vegetation`] runs after the road
//! beds: it reads the map as built ([`Surroundings`]) and places the trees. The trees are not objects of the build
//! ([`crate::generate::Generated::objects`]); they have lists of their own and are written to the world after every
//! other object.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use naves_core::fill::{FillPreset, Form, hash_of};
use naves_core::heightmap::{Heightmap, HeightmapError, MapGeo};
use naves_core::lot::LotArea;
pub use naves_core::objects::Tilt;
use naves_core::objects::{
    GeneratedObject, ObjectId, OrphanedEdit, PinnedEdit, PlacedObject, leaned_axes,
};
use naves_core::project::Project;
use naves_core::stop::Stop;
use naves_core::surface::{SurfaceGrid, SurfaceSources};
use naves_core::surround::{
    Earthwork, ExclusionMask, Followers, KeepKind, KeptShape, Surroundings, earthwork_ground,
};
use naves_core::treecover::{TreeCover, TreeCoverError};
use naves_core::validate::{Rule, VegetationChecks, Violation, check_vegetation};
use naves_core::vegetation::VegetationReport;
use naves_core::vegetation::bands::{
    Band, TreeLineProfile, Wander, band_for, effective_height_m, position_roll, project_bands,
    tree_line_m, with_tree_line,
};
use naves_core::vegetation::belt::split_belt;
use naves_core::vegetation::cliffs::paint_cliffs;
use naves_core::vegetation::edits::{TreeOrigin, edit_trees};
use naves_core::vegetation::fills::{
    Fills, VegetationInput, belt_pine_sink_for, belt_pine_sink_m, place_fills, plant_form,
    preset_by_fill, project_presets, split_fill_id, stand_bands, vegetation_fills,
};
use naves_core::vegetation::floor::{FloorInput, paint_forest_floor};
use naves_core::vegetation::forest::{Forest, close_line_gaps, forest};
use naves_core::vegetation::measured::{MeasuredCover, tree_limit_m};
use naves_core::vegetation::mountain::MountainGround;
use naves_core::vegetation::tags::{Kind, TreeTags, project_tags, usable};
use naves_core::vegetation::tree_line::{TreeLineFrom, drawn_tree_line_m};
use naves_formats::osm::OsmData;

use crate::build::BuildError;
use crate::generate::{WAY_MARGIN_M, missing_plants};
use crate::plant_library::library_model;
use crate::tools::Tools;
use crate::tree_catalog::{TreeCatalog, library_catalog, plant_catalog};

/// How deep a tree stands in the ground per unit of slope (rise per metre), in metres, so that the downhill side of
/// the trunk is not in the air.
pub const SINK_PER_SLOPE_M: f64 = 0.3;

/// What [`ground_for_vegetation`] found out and [`vegetation`] needs.
#[derive(Debug, Clone)]
pub struct VegetationGround {
    /// The forest outline, with the gaps of the lines closed.
    pub forest: Forest,
    /// How far the build moved the terrain.
    pub earth: Earthwork,
    /// The altitude bands of the project, with the tree line moved to `tree_line`.
    pub bands: Vec<Band>,
    /// The tree line (real metres) and what it was taken from; `None` for bands without trees.
    pub tree_line: Option<(f64, TreeLineFrom)>,
    /// The measured tree cover of the forest and the belt; `None` when the project lists no tree cover file.
    pub measured: Option<MeasuredCover>,
    /// The drawn scrub and rock and the crests that the mountain pine follows; `None` for a map without such ground.
    pub mountain: Option<MountainGround>,
    /// The highest measured trees, when they moved the tree line (real metres).
    pub tree_limit_m: Option<f64>,
    /// The line that the sizes of the trees follow, when it lies below the tree line of the bands (real metres).
    pub size_line_m: Option<f64>,
    /// The ground cells the earthwork turned to rock or grass.
    pub earthwork_cells: usize,
    /// The ground cells of a cliff that turned to rock.
    pub cliff_cells: usize,
    /// The forest cells that closed over a line the build moved or left out.
    pub line_gap_cells: usize,
}

/// What [`ground_for_vegetation`] reads.
pub struct GroundInput<'a> {
    /// The project.
    pub project: &'a Project,
    /// The project folder, where the project's own `vegetation-tags.toml` lies.
    pub project_dir: &'a Path,
    /// The land cover and the OpenStreetMap areas the ground was decided from.
    pub sources: &'a SurfaceSources<'a>,
    /// The terrain the roads were fitted on (the DEM with the user's ground edits).
    pub base: &'a Heightmap,
    /// The finished terrain.
    pub heightmap: &'a Heightmap,
    /// The map as built.
    pub surroundings: &'a Surroundings,
    /// The lots that lie on the ground (those with a decision).
    pub lots: &'a [LotArea],
    /// The ground as it will be once the user's ground edits are applied (the same grid with the edits on it, made
    /// by the caller for this): the forest stays off the cells the user painted to a class that is no forest. The
    /// edits themselves are applied to the real grid later, after the lots and the paths.
    pub edited: &'a SurfaceGrid,
}

/// The tree cover files of the project around the map.
///
/// # Errors
/// [`BuildError::TreeCover`] if a listed file is missing or cannot be read, [`BuildError::Heightmap`] if the map
/// cannot be projected.
fn open_tree_cover(project_dir: &Path, project: &Project) -> Result<TreeCover, BuildError> {
    let window = MapGeo::new(project)
        .and_then(|frame| frame.window(WAY_MARGIN_M))
        .map_err(HeightmapError::from)?;
    Ok(TreeCover::open(
        project_dir,
        &project.sources.tree_cover,
        window,
    )?)
}

/// Why a listed tree cover file cannot be read, or `None` when all can. The vegetation reads them only after the
/// roads and the terrain, so this is asked first: reading the window of the map takes milliseconds.
///
/// # Errors
/// [`BuildError::Heightmap`] if the map cannot be projected.
pub(crate) fn unreadable_tree_cover(
    project_dir: &Path,
    project: &Project,
) -> Result<Option<TreeCoverError>, BuildError> {
    if project.sources.tree_cover.is_empty() {
        return Ok(None);
    }
    match open_tree_cover(project_dir, project) {
        Ok(_) => Ok(None),
        Err(BuildError::TreeCover(error)) => Ok(Some(error)),
        Err(other) => Err(other),
    }
}

/// The measured cover of `outline` from the tree cover files of the project and the height of the highest trees
/// (measured density design 5.3 to 5.5). Nothing is read when the project lists no file.
fn measured_cover(
    input: &GroundInput<'_>,
    outline: &Forest,
) -> Result<(Option<MeasuredCover>, Option<f64>), BuildError> {
    let project = input.project;
    if project.sources.tree_cover.is_empty() {
        return Ok((None, None));
    }
    let cover = open_tree_cover(input.project_dir, project)?;
    let measured = MeasuredCover::new(project, &cover, outline)?.with_highest_trees(
        project,
        &cover,
        input.heightmap,
        outline,
    )?;
    let limit = tree_limit_m(project, &cover, input.heightmap, outline)?;
    Ok((Some(measured.with_belt(project, &cover, limit)?), limit))
}

/// The bands of the map and its tree line from the best source that gives one (mountain forest design 1): the
/// project's own bands as they are, the highest measured trees (`measured_m`), the highest drawn wood, the profile.
fn bands_and_tree_line(
    input: &GroundInput<'_>,
    outline: &Forest,
    measured_m: Option<f64>,
) -> (Vec<Band>, Option<(f64, TreeLineFrom)>) {
    let project = input.project;
    let bands = project_bands(project);
    let Some(line) = tree_line_m(&bands) else {
        return (bands, None);
    };
    if !project.vegetation.bands.is_empty() {
        return (bands, Some((line, TreeLineFrom::Bands)));
    }
    let found = measured_m
        .map(|line| (line, TreeLineFrom::TreeCover))
        .or_else(|| {
            drawn_tree_line_m(project, input.heightmap, outline)
                .map(|line| (line, TreeLineFrom::DrawnWood))
        });
    match found {
        Some((line, from)) => (with_tree_line(&bands, line), Some((line, from))),
        None => (bands, Some((line, TreeLineFrom::Profile))),
    }
}

/// The ground under the vegetation (design 5.4 and 9): the forest outline from land cover and OpenStreetMap, the forest closed over the lines the build
/// moved or dropped, the tree cover files read, and the forest floor painted; then rock or grass where the build moved the ground by half a metre
/// or more (after the floor, so that the rock of a steep cut in a forest stays) and rock on cliffs. Edited cells are never touched, and the
/// forest stays off the cells the user's ground edits cover with a class that is no forest (`edited`).
///
/// # Errors
/// [`BuildError::Surface`] if a position cannot be converted, [`BuildError::TreeCover`] if a listed tree cover file
/// is missing or cannot be read, [`BuildError::Vegetation`] if the tag file of the project is not valid.
pub fn ground_for_vegetation(
    input: &GroundInput<'_>,
    surfaces: &mut SurfaceGrid,
) -> Result<VegetationGround, BuildError> {
    let earth = Earthwork::new(input.base, input.heightmap);
    let mut outline = forest(
        input.project,
        input.heightmap,
        input.sources,
        input.edited,
        input.lots,
    )?;
    let line_gap_cells = close_line_gaps(
        &mut outline,
        input.surroundings,
        input.project.scale.horizontal,
    );
    // before the floor, which needs the moved tree line
    let (measured, tree_limit_m) = measured_cover(input, &outline)?;
    let (bands, tree_line) = bands_and_tree_line(input, &outline, tree_limit_m);
    // the drawn scrub is that of the ground before the floor is painted
    let mountain = MountainGround::new(
        input.project,
        input.heightmap,
        input.sources,
        input.edited,
        &bands,
        tree_line,
    )?;
    let size_line_m = (Wander::of(input.project).profile == TreeLineProfile::Alpine)
        .then(|| measured.as_ref().and_then(MeasuredCover::highest_trees_m))
        .flatten()
        .filter(|&h| tree_line_m(&bands).is_some_and(|line| h < line));
    // the floor asks the tags for the leaf types of a stand's species (design 9.9)
    // (the radii only matter for the belt's plants, which the floor has no use for)
    let named_tags = project_tags(input.project_dir)?;
    let (tags, _) = split_belt(&named_tags, &BTreeMap::new(), input.project.climate);
    paint_forest_floor(
        surfaces,
        &FloorInput {
            project: input.project,
            forest: &outline,
            bands: &bands,
            heightmap: input.heightmap,
            tags: &tags,
            named_tags: &named_tags,
        },
    );
    // after the forest floor, which paints every forest cell: the rock of a steep cut stays
    let earthwork_cells = earthwork_ground(surfaces, &earth, input.heightmap);
    // the outline stays, so that the trees of a steep wood stand on that rock
    let seed = input.project.vegetation.seed;
    let cliff_cells = paint_cliffs(surfaces, input.heightmap, seed);
    Ok(VegetationGround {
        forest: outline,
        earth,
        bands,
        tree_line,
        measured,
        mountain,
        tree_limit_m,
        size_line_m,
        earthwork_cells,
        cliff_cells,
        line_gap_cells,
    })
}

/// The trees of a map and what was found out placing them.
#[derive(Debug, Clone, PartialEq)]
pub struct VegetationBuilt {
    /// The trees, bushes and hedge plants.
    pub objects: Vec<PlacedObject>,
    /// The height at which each stands, in the order of `objects`.
    pub heights: Vec<f32>,
    /// Where the plants stand that the stones keep off.
    pub feet: Feet,
    /// The lean of each, in the order of `objects` (no lean for a tree).
    pub tilts: Vec<Tilt>,
    /// The edits that found no tree (see [`apply_tree_edits_to`]).
    pub orphans: Vec<OrphanedEdit>,
    /// The ids of the edits that took a tree.
    pub applied: Vec<ObjectId>,
    /// The numbers of the report.
    pub report: VegetationReport,
    /// Models the install lacks or the tag file does not know, and the like.
    pub violations: Vec<Violation>,
    /// Plant archives that could not be read, and models that could not be read from them.
    pub warnings: Vec<String>,
}

/// What [`vegetation`] reads.
pub struct VegetationParams<'a> {
    /// The project.
    pub project: &'a Project,
    /// The project folder, where the project's own `vegetation-tags.toml` lies.
    pub project_dir: &'a Path,
    /// The game's files: the plant models are read from the server install, cached in `tools.cache_dir`.
    pub tools: &'a Tools,
    /// The OpenStreetMap data of the map, if there is any.
    pub osm: Option<&'a OsmData>,
    /// The map frame.
    pub frame: &'a MapGeo,
    /// What [`ground_for_vegetation`] made.
    pub ground: &'a VegetationGround,
    /// The ground as finished, road beds included.
    pub surfaces: &'a SurfaceGrid,
    /// The map as built.
    pub surroundings: &'a Surroundings,
    /// The finished terrain.
    pub heightmap: &'a Heightmap,
    /// The user's edits of trees (the edits whose id has the preset `veg`).
    pub edits: &'a [PinnedEdit],
    /// What big rocks that are placed after the plants keep free: the generated plants there are taken away.
    pub under_rocks: &'a [KeptShape],
    /// Whether the plants are still wanted.
    pub stop: &'a Stop,
}

/// The crown radius of a model in map metres: half the larger horizontal extent of its bounding box (the y axis
/// of a model points up).
fn crown_radius(min: [f32; 3], max: [f32; 3]) -> f64 {
    let extent = |axis: usize| {
        let lo = min.get(axis).copied().unwrap_or(0.0);
        let hi = max.get(axis).copied().unwrap_or(0.0);
        f64::from(hi - lo)
    };
    extent(0).max(extent(2)) / 2.0
}

/// The crown radius of every model at scale 1 by the model's path in lower case, from the catalogue's sizes.
fn crowns_of(sizes: &[(String, f64)]) -> BTreeMap<String, f64> {
    sizes
        .iter()
        .map(|(path, radius)| (path.to_lowercase(), *radius))
        .collect()
}

/// `hash` as a number in `0..1`.
fn unit(hash: u64) -> f64 {
    f64::from(u32::try_from(hash >> 32).unwrap_or(0)) / f64::from(u32::MAX)
}

/// The lean of a bush: an angle up to the preset's `tilt_deg` and a direction, both from the object's id and the
/// project's seed, so that they stay when other objects change.
fn bush_tilt(seed: u64, object: &GeneratedObject, preset: &FillPreset) -> Tilt {
    if preset.form != Form::Bush || !(preset.tilt_deg.is_finite() && preset.tilt_deg > 0.0) {
        return Tilt::default();
    }
    let Some((fill, tile)) = split_fill_id(&object.id.feature) else {
        return Tilt::default();
    };
    let hash = |what: &'static str| hash_of(seed, &[what, fill], tile, object.id.slot);
    Tilt {
        angle: (unit(hash("tilt")) * preset.tilt_deg).to_radians(),
        azimuth: unit(hash("lean")) * std::f64::consts::TAU,
    }
}

/// The transform of a plant of the world file: scale and yaw like [`naves_core::objects::piece_transform`], and the
/// plant's up axis leaning by `tilt` (after the yaw, so that it leans towards the compass direction of the tilt), at
/// `height`.
#[must_use]
pub fn plant_transform(object: &PlacedObject, height: f32, tilt: Tilt) -> [f32; 12] {
    if tilt.angle == 0.0 {
        return naves_core::objects::piece_transform(object, height);
    }
    let mut out = [0.0_f32; 12];
    let axes = leaned_axes(object.yaw, object.scale, tilt);
    for (slot, value) in out.iter_mut().zip(axes.into_iter().flatten()) {
        *slot = narrow(value);
    }
    if let Some(p) = out.get_mut(9..12) {
        p.copy_from_slice(&[narrow(object.x), height, narrow(object.y)]);
    }
    out
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "world file transforms are 32 bit floats"
    )]
    let narrowed = v as f32;
    narrowed
}

/// The number of `count` out of `total` as a share, 0 for no total.
fn share(count: usize, total: usize) -> f64 {
    if total == 0 {
        return 0.0;
    }
    #[expect(clippy::cast_precision_loss, reason = "counts of plants and cells")]
    let share = count as f64 / total as f64;
    share
}

/// The plants of the game and ours, and whether those of the game were not read: a map with a density of 0 is made
/// without them when the install has none. Ours are known then too, for the trees that the user replaced with one.
fn known_plants(p: &VegetationParams<'_>) -> Result<(TreeCatalog, bool), BuildError> {
    if p.project.vegetation.density <= 0.0 && missing_plants(p.tools).is_some() {
        return Ok((library_catalog(), true));
    }
    Ok((plant_catalog(p.tools, &p.tools.cache_dir)?, false))
}

/// The fills and where they put their plants; none at all at a density of 0.
fn filled(input: &VegetationInput<'_>) -> (Fills, Vec<GeneratedObject>) {
    if input.project.vegetation.density <= 0.0 {
        return (Fills::default(), Vec::new());
    }
    let fills = vegetation_fills(input);
    let placed = place_fills(input, &fills, None);
    (fills, placed)
}

/// The trees, bushes and hedges of the map as built (design 9): the fills of the forest, the OpenStreetMap features
/// and the tree groups, kept off everything the build placed ([`ExclusionMask`]) and put beside the roads, rails and
/// waterways as built ([`Followers`]). A tree stands at the terrain height of its trunk, sunk by
/// [`SINK_PER_SLOPE_M`] times the slope; the origin of a plant model is its foot. A bush leans by a few degrees,
/// from its id. The plants of our own library ([`library_model`]) are the exception: they also lean with the ground,
/// and only the part of the slope that they do not follow sinks them ([`follow_slope`]). The heights are those of the
/// models' zero; the build writes each plant at its model's bounding centre, turned and leaned with it (see
/// `docs/formats/binarize-world.md`).
///
/// The plant models are read from the game's server install, and ours come with the program ([`plant_catalog`]); the tag
/// file ([`project_tags`]) says what each is.
///
/// A `[vegetation] density` of 0 is no plant at all, also none of the rows, hedges and single trees, whose number no
/// density sets. It needs no plant archive.
///
/// # Errors
/// [`BuildError::Catalog`] if `plants.pbo` is missing and the map gets plants, or if an archive cannot be read,
/// [`BuildError::Vegetation`] if the tag file of the project is not valid, [`BuildError::Stopped`] once
/// [`VegetationParams::stop`] is asked.
pub fn vegetation(p: &VegetationParams<'_>) -> Result<VegetationBuilt, BuildError> {
    let (catalog, unread) = known_plants(p)?;
    let sizes: Vec<(String, f64)> = catalog
        .models
        .iter()
        .map(|m| (m.path.clone(), crown_radius(m.bbox_min, m.bbox_max)))
        .collect();
    let (tags, mut violations) = usable(&project_tags(p.project_dir)?, &sizes);
    let project = &fills_with_known_models(p.project, &sizes, &mut violations);
    if unread {
        // the game's plants were not read, so no model can be said to be missing
        violations.clear();
    }
    // the fills place as if nothing were kept free for the forest objects and big rocks: `Forms::clear` takes the
    // plants there away at the end, so that no other plant moves and none fills in (forest objects design 7)
    let (cleared, kept) = split_cleared(p.surroundings);
    let mask = mask_of(kept, p.frame.map_size_m());
    let cleared = clearing_of(cleared, p.frame.map_size_m());
    let under = clearing_of(p.under_rocks.to_vec(), p.frame.map_size_m());
    let followers = Followers::new(p.surroundings);
    let crowns = crowns_of(&sizes);
    // the automatic choice gets the tags without the marked models; whatever names a model looks in all of them
    let (automatic, belt_plants) = split_belt(&tags, &crowns, project.climate);
    let stands = stand_bands(project, &p.ground.bands, &automatic);
    let input = VegetationInput {
        project,
        osm: p.osm,
        frame: p.frame,
        forest: &p.ground.forest,
        surfaces: p.surfaces,
        surroundings: p.surroundings,
        mask: &mask,
        followers: &followers,
        earth: &p.ground.earth,
        heightmap: p.heightmap,
        bands: &p.ground.bands,
        stand_bands: &stands,
        tags: &automatic,
        named_tags: &tags,
        belt_plants: belt_plants.as_ref(),
        crowns: &crowns,
        measured: p.ground.measured.as_ref(),
        mountain: p.ground.mountain.as_ref(),
        stop: p.stop.clone(),
    };
    let (fills, placed) = filled(&input);
    p.stop.check()?;

    let mut presets = project_presets(project);
    presets.extend(fills.extra_presets.clone());
    let preset_of = preset_by_fill(&fills);
    let forms = Forms {
        tags: &tags,
        presets: &presets,
        preset_of: &preset_of,
    };
    let seed = project.vegetation.seed;
    let mut built = VegetationBuilt {
        objects: Vec::with_capacity(placed.len()),
        heights: Vec::with_capacity(placed.len()),
        tilts: Vec::with_capacity(placed.len()),
        feet: Feet::default(),
        report: VegetationReport::default(),
        orphans: Vec::new(),
        applied: Vec::new(),
        violations,
        warnings: catalog.warnings.clone(),
    };
    for object in placed {
        let at = (object.x, object.y);
        let fill = split_fill_id(&object.id.feature).map(|(fill, _)| fill);
        let preset_key = fill.and_then(|f| preset_of.get(f)).copied();
        let tilt = preset_key
            .and_then(|key| presets.get(key))
            .map_or_else(Tilt::default, |preset| bush_tilt(seed, &object, preset));
        built.heights.push(plant_height(
            p.heightmap,
            at,
            belt_pine_sink_m(&input, &object),
        ));
        built.tilts.push(tilt);
        built.objects.push(PlacedObject {
            id: Some(object.id),
            model: object.model,
            x: object.x,
            y: object.y,
            yaw: object.yaw,
            scale: object.scale,
        });
    }
    let belt_sink = |o: &PlacedObject| belt_pine_sink_for(&input, &o.model, (o.x, o.y));
    let origins = apply_tree_edits_to(&mut built, p.edits, &tags, p.heightmap, &belt_sink);
    // after the edits, so that they find every tree
    forms.clear(&mut built, &origins, cleared.as_ref(), under.as_ref());
    // after the edits too: a moved or replaced plant takes the slope of where it stands now
    follow_slope(&mut built, p.heightmap);
    // the numbers of the report count the plants as they stand after the edits
    let typed_by_osm = count_plants(&mut built.report, p, &preset_of, &built.objects);
    fill_report(&mut built, p, &fills, typed_by_osm);
    let ground = VegetationChecks {
        bands: &p.ground.bands,
        hm: p.heightmap,
        scale: &project.scale,
        wander: Wander::of(project),
        tags: &tags,
    };
    let found = check_vegetation(&built.objects, &mask, &ground, &built.report);
    built.violations.extend(found);
    Ok(built)
}

/// The feet of the plants after the user's edits: the trunks, of every plant that is no bush ([`plant_form`]), and
/// the bushes. Those that [`VegetationParams::under_rocks`] took away are among them, so that no stone moves when
/// the user puts a big rock in the place of another.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Feet {
    /// Of the trees.
    pub trunks: Vec<(f64, f64)>,
    /// Of the bushes.
    pub bushes: Vec<(f64, f64)>,
}

impl Feet {
    fn add(&mut self, at: (f64, f64), trunk: bool) {
        if trunk {
            self.trunks.push(at);
        } else {
            self.bushes.push(at);
        }
    }
}

/// The shapes of `surroundings` that only take plants away (forest objects, views, big rocks), and all others.
fn split_cleared(surroundings: &Surroundings) -> (Vec<KeptShape>, Vec<KeptShape>) {
    surroundings.kept.iter().cloned().partition(|shape| {
        matches!(
            shape.kind,
            KeepKind::ForestObject | KeepKind::StandView | KeepKind::Rock
        )
    })
}

/// The ground that the shapes `kept` keep free.
fn mask_of(kept: Vec<KeptShape>, map_size_m: f64) -> ExclusionMask {
    let shapes = Surroundings {
        kept,
        ..Surroundings::default()
    };
    ExclusionMask::new(&shapes, map_size_m)
}

/// [`mask_of`], `None` without shapes.
fn clearing_of(kept: Vec<KeptShape>, map_size_m: f64) -> Option<ExclusionMask> {
    (!kept.is_empty()).then(|| mask_of(kept, map_size_m))
}

/// Which plants are trunks: all that are no bush ([`plant_form`]).
struct Forms<'a> {
    tags: &'a BTreeMap<String, TreeTags>,
    presets: &'a BTreeMap<String, FillPreset>,
    preset_of: &'a BTreeMap<&'a str, &'a str>,
}

impl Forms<'_> {
    fn is_trunk(&self, model: &str, feature: Option<&str>) -> bool {
        let bush_preset = feature
            .and_then(split_fill_id)
            .and_then(|(fill, _)| self.preset_of.get(fill))
            .and_then(|key| self.presets.get(*key))
            .is_some_and(|p| p.form == Form::Bush);
        plant_form(self.tags, model, bush_preset) == Form::Tree
    }

    /// Takes away the generated plants where `cleared` (forest objects, views, big rocks) and `under`
    /// ([`VegetationParams::under_rocks`]) keep free, and notes the feet that the stones keep off. A plant that an
    /// edit of the user touched stays (`origins`, of every plant of `built`).
    fn clear(
        &self,
        built: &mut VegetationBuilt,
        origins: &[TreeOrigin],
        cleared: Option<&ExclusionMask>,
        under: Option<&ExclusionMask>,
    ) {
        let mut feet = Feet::default();
        let mut stays = Vec::with_capacity(built.objects.len());
        for (object, origin) in built.objects.iter().zip(origins) {
            let at = (object.x, object.y);
            let feature = object.id.as_ref().map(|id| id.feature.as_str());
            let trunk = self.is_trunk(&object.model, feature);
            let form = if trunk { Form::Tree } else { Form::Bush };
            let taken = |mask: Option<&ExclusionMask>| {
                matches!(origin, TreeOrigin::Generated(_))
                    && mask.is_some_and(|m| m.blocked(at, form))
            };
            let gone = taken(cleared);
            if !gone {
                feet.add(at, trunk);
            }
            stays.push(!gone && !taken(under));
        }
        built.feet = feet;
        if stays.iter().all(|&stay| stay) {
            return;
        }
        keep_where(&mut built.objects, &stays);
        keep_where(&mut built.heights, &stays);
        keep_where(&mut built.tilts, &stays);
    }
}

/// Keeps the entries of `list` whose entry in `stays` is true.
fn keep_where<T>(list: &mut Vec<T>, stays: &[bool]) {
    let mut stays = stays.iter();
    list.retain(|_| stays.next().copied().unwrap_or(true));
}

/// `project` with the models of every `[[fill]]` named as the tag file and the catalogue name them, with backslashes: a
/// user may write `/`. The weights of two spellings of a model add up. The case stays as it is, every lookup ignores it.
pub(crate) fn fills_with_backslashes(project: &Project) -> Project {
    let mut out = project.clone();
    for fill in &mut out.fills {
        for (model, weight) in std::mem::take(&mut fill.models) {
            *fill.models.entry(model.replace('/', "\\")).or_insert(0.0) += weight;
        }
    }
    out
}

/// `project` with every `[[fill]]` model that the plant `catalog` lacks taken out (a model of a mod would
/// reach the world file without its addon being required or unpacked), each reported as
/// [`Rule::VegetationModelMissing`] in `violations`, and the others named as in [`fills_with_backslashes`]. A preset
/// left without a model picks from the tag file.
fn fills_with_known_models(
    project: &Project,
    catalog: &[(String, f64)],
    violations: &mut Vec<Violation>,
) -> Project {
    let known: BTreeSet<String> = catalog
        .iter()
        .map(|(path, _)| path.to_lowercase())
        .collect();
    let mut out = fills_with_backslashes(project);
    for fill in &mut out.fills {
        fill.models.retain(|model, _| {
            let present = known.contains(&model.to_lowercase());
            if !present {
                violations.push(Violation {
                    rule: Rule::VegetationModelMissing,
                    at: (0.0, 0.0),
                    message: format!(
                        "The [[fill]] {} names the model {model}, which is not in the game's plant archives nor a \
                         plant of Náves; it is not used",
                        fill.id
                    ),
                });
            }
            present
        });
    }
    out
}

/// The presets whose plants are the forest's: where one stands in an area that OpenStreetMap gave a leaf type, the
/// leaf type was decided by OpenStreetMap (a park or a hedge in the forest was not).
const FOREST_PRESETS: [&str; 4] = ["forest", "forest_edge", "undergrowth", "tree_group"];

/// Puts every plant of `objects` into `report.by_band` and `report.by_fill` (by the base of the preset's key: the
/// species suffix of a row or a single tree is left off) and returns how many are plants of the forest that stand
/// where OpenStreetMap gave the forest a leaf type.
fn count_plants(
    report: &mut VegetationReport,
    p: &VegetationParams<'_>,
    preset_of: &BTreeMap<&str, &str>,
    objects: &[PlacedObject],
) -> usize {
    let mut typed_by_osm = 0;
    for object in objects {
        let at = (object.x, object.y);
        let fill = object
            .id
            .as_ref()
            .and_then(|id| split_fill_id(&id.feature))
            .map(|(fill, _)| fill);
        let key = fill.and_then(|f| preset_of.get(f)).copied();
        let base = key
            .or(fill)
            .map_or("unknown", |k| k.split('/').next().unwrap_or(k));
        let wander = Wander::of(p.project);
        let effective = effective_height_m(p.heightmap, &p.project.scale, at, wander);
        let band = band_for(&p.ground.bands, effective, position_roll(wander.seed, at));
        let band_name = band.map_or_else(
            || "above".to_owned(),
            |b| format!("below_{:.0}m", b.below_m),
        );
        *report.by_band.entry(band_name).or_insert(0) += 1;
        *report.by_fill.entry(base.to_owned()).or_insert(0) += 1;
        if FOREST_PRESETS.contains(&base) && p.ground.forest.osm_leaf(at).is_some() {
            typed_by_osm += 1;
        }
    }
    typed_by_osm
}

/// The numbers of `built.report` that come from the whole map rather than from one plant.
fn fill_report(
    built: &mut VegetationBuilt,
    p: &VegetationParams<'_>,
    fills: &Fills,
    typed_by_osm: usize,
) {
    let trees = built.objects.len();
    let map_m = p.frame.map_size_m();
    built.report.trees = trees;
    built.report.per_km2 = if map_m > 0.0 {
        #[expect(clippy::cast_precision_loss, reason = "a count of plants")]
        let count = trees as f64;
        count / (map_m * map_m / 1.0e6)
    } else {
        0.0
    };
    built.report.typed_by_osm = share(typed_by_osm, trees);
    // `1 - typed_by_osm`, or 0 without plants
    built.report.typed_by_band = (1.0 - built.report.typed_by_osm) * f64::from(u8::from(trees > 0));
    built.report.forest_share = forest_share(&p.ground.forest, p.surfaces);
    built.report.followers_moved = fills.followers_moved;
    built.report.followers_dropped = fills.followers_dropped;
    built.report.followers_dropped_site = fills.worst_follower_drop.map(|(_, at)| at);
    built.report.line_gap_cells = p.ground.line_gap_cells;
    built.report.earthwork_cells = p.ground.earthwork_cells;
    built.report.cliff_cells = p.ground.cliff_cells;
    built.report.tree_line_m = p.ground.tree_line.map(|(line, _)| line);
    built.report.tree_line_from = p.ground.tree_line.map(|(_, from)| from);
    built.report.tree_limit_m = p.ground.tree_limit_m;
    built.report.size_line_m = p.ground.size_line_m;
    if let Some(measured) = &p.ground.measured {
        built.report.density_measured_share = measured.measured_share();
        let listed = p.project.sources.tree_cover.iter();
        for (file, share) in listed.zip(measured.share_by_file()) {
            // (a file listed twice counts once, with both shares)
            *built
                .report
                .density_by_source
                .entry(file.path.to_string_lossy().into_owned())
                .or_insert(0.0) += share;
        }
    }
}

/// The height at which a plant stands at `at`: the finished terrain, sunk by [`SINK_PER_SLOPE_M`] times the slope
/// and by `extra_sink_m` (the belt's small pines, design 9.8).
fn plant_height(heightmap: &Heightmap, at: (f64, f64), extra_sink_m: f64) -> f32 {
    let slope = slope_at(heightmap, at);
    narrow(heightmap.sample_game(at.0, at.1) - slope * SINK_PER_SLOPE_M - extra_sink_m)
}

/// The slope of the ground at `at`, as rise per metre.
fn slope_at(heightmap: &Heightmap, at: (f64, f64)) -> f64 {
    let ground = heightmap.sample(at.0, at.1);
    f64::from(ground.dz_dx.hypot(ground.dz_dy))
}

/// Applies the user's edits to the plants of `built` (see [`naves_core::vegetation::edits`]) and keeps the heights
/// and tilts in step. A moved plant stands at the terrain of its new place and keeps its lean; a replaced one keeps
/// its place and lean when the new model is a bush (`tags`) and stands upright otherwise; a plant of an edit that
/// found none is upright at the terrain. The edits that found no plant go to `built.orphans`. Gives back where each
/// plant of `built` comes from.
///
/// A moved or replaced plant gets its height from the terrain at its place, the slope sink and `belt_sink_m` of
/// the plant as it is now (a belt pine is sunk by the belt's depth, a bush that replaced one is not).
pub fn apply_tree_edits_to(
    built: &mut VegetationBuilt,
    edits: &[PinnedEdit],
    tags: &BTreeMap<String, TreeTags>,
    heightmap: &Heightmap,
    belt_sink_m: &dyn Fn(&PlacedObject) -> f64,
) -> Vec<TreeOrigin> {
    if edits.is_empty() {
        return (0..built.objects.len())
            .map(TreeOrigin::Generated)
            .collect();
    }
    let edited = edit_trees(&built.objects, edits);
    let heights = std::mem::take(&mut built.heights);
    let tilts = std::mem::take(&mut built.tilts);
    let mut new_heights = Vec::with_capacity(edited.objects.len());
    let mut new_tilts = Vec::with_capacity(edited.objects.len());
    for (object, origin) in edited.objects.iter().zip(&edited.origins) {
        let at = (object.x, object.y);
        let (height, tilt) = match *origin {
            TreeOrigin::Generated(i) => (heights.get(i).copied(), tilts.get(i).copied()),
            TreeOrigin::Moved(i) => (None, tilts.get(i).copied()),
            TreeOrigin::Replaced(i) => {
                let bush = tags
                    .get(&object.model.to_lowercase())
                    .is_some_and(|t| t.kind == Kind::Bush);
                (None, bush.then(|| tilts.get(i).copied()).flatten())
            }
            TreeOrigin::Orphan => (None, None),
        };
        new_heights
            .push(height.unwrap_or_else(|| plant_height(heightmap, at, belt_sink_m(object))));
        new_tilts.push(tilt.unwrap_or_default());
    }
    built.objects = edited.objects;
    built.heights = new_heights;
    built.tilts = new_tilts;
    built.orphans = edited.orphans;
    built.applied = edited.applied;
    edited.origins
}

/// Leans every library plant of `built` with the ground under it and corrects its height. Call it once, after
/// [`apply_tree_edits_to`]: a second call leans and raises the plants again.
pub fn follow_slope(built: &mut VegetationBuilt, heightmap: &Heightmap) {
    for ((object, height), tilt) in built
        .objects
        .iter()
        .zip(&mut built.heights)
        .zip(&mut built.tilts)
    {
        let Some(model) = library_model(&object.model) else {
            continue;
        };
        let at = (object.x, object.y);
        let width_radius = crown_radius(model.bbox_min, model.bbox_max) * object.scale;
        let (east, north) = gradient_over(heightmap, at, width_radius);
        let gradient = east.hypot(north);
        let follow = (model.slope.share * gradient.atan()).min(model.slope.max_deg.to_radians());
        // the sink that `plant_height` gave for the whole slope, less the part that the plant does not follow
        let slope = slope_at(heightmap, at);
        let raised = f64::from(*height) + SINK_PER_SLOPE_M * slope.min(follow.tan());
        // level ground has nothing to follow; a height that is not finite leaves the plant as it is
        if !(gradient.is_finite() && follow > 0.0 && raised.is_finite()) {
            continue;
        }
        // the leans add as vectors (angle times direction, east and north); the slope's points downhill
        let (sin, cos) = tilt.azimuth.sin_cos();
        let lean_east = tilt.angle * sin - follow * east / gradient;
        let lean_north = tilt.angle * cos - follow * north / gradient;
        *tilt = Tilt {
            angle: lean_east.hypot(lean_north),
            azimuth: lean_east
                .atan2(lean_north)
                .rem_euclid(std::f64::consts::TAU),
        };
        *height = narrow(raised);
    }
}

/// The rise per metre towards the east and towards the north over `radius` to either side of `at`, from the heights
/// that the game reads. Places outside the map are taken at its edge, and the rise is over the distance that is left.
fn gradient_over(heightmap: &Heightmap, at: (f64, f64), radius: f64) -> (f64, f64) {
    // (the guard of `Heightmap::sample`: a cell size that is no number must not reach the clamp)
    let cell = f64::from(heightmap.cell_m).max(f64::MIN_POSITIVE);
    let edge = f64::from(heightmap.size.saturating_sub(1)) * cell;
    let ends = |v: f64| ((v - radius).clamp(0.0, edge), (v + radius).clamp(0.0, edge));
    let rise = |from: (f64, f64), to: (f64, f64), run: f64| {
        if run > 0.0 {
            (heightmap.sample_game(to.0, to.1) - heightmap.sample_game(from.0, from.1)) / run
        } else {
            0.0
        }
    };
    let ((west, east), (south, north)) = (ends(at.0), ends(at.1));
    let (x, y) = (at.0.clamp(0.0, edge), at.1.clamp(0.0, edge));
    (
        rise((west, y), (east, y), east - west),
        rise((x, south), (x, north), north - south),
    )
}

/// The share of the cells of the ground grid that are forest.
fn forest_share(forest: &Forest, surfaces: &SurfaceGrid) -> f64 {
    let (size, cell) = (surfaces.size, surfaces.cell_m);
    let mut inside = 0;
    for row in 0..size {
        for col in 0..size {
            let centre = ((f64::from(col) + 0.5) * cell, (f64::from(row) + 0.5) * cell);
            if forest.is_forest(centre) {
                inside += 1;
            }
        }
    }
    let total = usize::try_from(u64::from(size) * u64::from(size)).unwrap_or(usize::MAX);
    share(inside, total)
}
