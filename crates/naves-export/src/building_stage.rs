// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
//
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The building stage in the build: the reading of the catalogue, the buildings of OpenStreetMap and the user's edits of
//! them, [`naves_core::buildings::plan`] and [`naves_core::buildings::place`], and what the build keeps of both.
//!
//! [`prepare`] reads everything the plan needs and the plan is made of it ([`Prepared::plan`]); the build merges what the
//! plan changes on the roads, cuts the driveways it says ([`naves_core::buildings::network::cut_driveways`]) and gives
//! the rest to [`place_all`] after the roads, the rails, the water and the lots are built. Nothing here writes a file,
//! and while [`naves_core::buildings::BUILDINGS_ENABLED`] is off the build never calls it.

use std::collections::{BTreeMap, BTreeSet};

use naves_core::buildings::network::{
    ChangedRoad, RoadChanges, StreetClass, apply, changed_roads, street_classes,
};
use naves_core::buildings::{
    BuildingId, BuildingModel, BuildingPlan, BuildingsBuilt, DropReason, EarthReport, Fault, Group,
    PlaceInput, PlacedBuilding, PlanInput, ReadSites, Site, SkippedSites, UserSite, UserSites,
    centre_at, check_built, footprint, held_ground, kind_words, name_of, place, plan, read_sites,
    user_sites,
};
use naves_core::catalog::same_model;
use naves_core::climate::Climate;
use naves_core::edits::{WayEdits, apply_way_edits};
use naves_core::features::Feature;
use naves_core::fill::Form;
use naves_core::flat::Rect;
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::lot::LotArea;
use naves_core::objects::{ObjectId, PinnedEdit, PlacedObject};
use naves_core::osm::OsmWays;
use naves_core::power::clearance::DeckSurface;
use naves_core::project::{Project, Scale};
use naves_core::roadnet::{RoadGraph, build_graph, split_rails};
use naves_core::stop::Stop;
use naves_core::surround::{Followers, KeepKind, KeptShape, Outline, Surroundings, keep_free_m};
use naves_formats::osm::OsmData;

use crate::build::BuildError;
use crate::building_catalog::BuildingCatalog;
use crate::game_files::GameFiles;
use crate::generate::narrow;
use crate::model_catalog::resolve_mods;
use crate::tools::Tools;

/// What the stage reads of the project for the plan, once the build has read the roads and the lots.
pub struct Inputs<'a> {
    /// The project, for its scale and its `[buildings]` options.
    pub project: &'a Project,
    /// Where map metres and degrees meet.
    pub frame: &'a MapGeo,
    /// The installs and the cache folder.
    pub tools: &'a Tools,
    /// The project's copy of the OpenStreetMap data; `None` without one, and then there is no building.
    pub osm: Option<&'a OsmData>,
    /// The ways of the extract as read, before the edits: the user's edits are applied to them again for the classes.
    pub extract: &'a OsmWays,
    /// The edits of `edits/ways.toml`: the plan reads the class of a road as the build has it.
    pub way_edits: &'a WayEdits,
    /// The `[[object]]` entries of `edits/objects.toml` that name a building, taken out of the overrides.
    pub edits: &'a [PinnedEdit],
    /// The buildings that `[[wanted]]` of `edits/objects.toml` wants back, in the order of their ids.
    pub wanted: &'a [ObjectId],
    /// The roads and paths of the map after the small streets, and with the railways: the plan cuts the rails off.
    pub features: &'a [Feature],
    /// The lots of the map, as the build read them.
    pub lots: &'a [LotArea],
    /// Ends the stage when the map is not wanted any more.
    pub stop: &'a Stop,
    /// The line the build prints before a long step.
    pub progress: &'a dyn Fn(&str),
}

/// What the stage read, and what the plan makes of it. Everything the plan borrows lives here, so that the plan can
/// outlive the step that made it: it is made before the roads are placed and placed with them.
pub struct Prepared {
    /// The climate of the map.
    climate: Climate,
    read: ReadSites,
    user: UserSites,
    /// The buildings the wishes of the file named, for the editor: see [`BuildingStage::wanted`].
    wanted: Vec<BuildingId>,
    models: Vec<BuildingModel>,
    /// The features the plan read, before the driveways are cut: what [`changed_roads`] is told of too.
    features: Vec<Feature>,
    graph: RoadGraph,
    classes: BTreeMap<i64, StreetClass>,
    lots: Vec<LotArea>,
    /// What the catalogue could not read, and what the user's edits came to.
    warnings: Vec<String>,
}

impl Prepared {
    /// The buildings of OpenStreetMap, by id.
    #[must_use]
    pub fn sites(&self) -> &[Site] {
        &self.read.sites
    }

    /// What is none of the buildings: too small, the wrong kind, off the map, a double.
    #[must_use]
    pub fn skipped(&self) -> SkippedSites {
        self.read.skipped
    }

    /// What the user decided of the buildings.
    #[must_use]
    pub fn user(&self) -> &UserSites {
        &self.user
    }

    /// The models of the catalogue, by path.
    #[must_use]
    pub fn models(&self) -> &[BuildingModel] {
        &self.models
    }

    /// The features the plan read: those of the build before the driveways are cut.
    #[must_use]
    pub fn features(&self) -> &[Feature] {
        &self.features
    }

    /// The road graph of those features, without the railways: the stretches that the changes name are its.
    #[must_use]
    pub fn graph(&self) -> &RoadGraph {
        &self.graph
    }

    /// What the catalogue could not read, and what the user's edits came to.
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Which buildings stand, as what and where the user wants them ([`naves_core::buildings::plan`]). `terrain` is the
    /// ground of the terrain data, before anything is built on it.
    #[must_use]
    pub fn plan<'a>(
        &'a self,
        project: &'a Project,
        terrain: &'a Heightmap,
        cell_m: f64,
    ) -> BuildingPlan<'a> {
        plan(&PlanInput {
            climate: project.climate,
            terrain: Some(terrain),
            sites: &self.read,
            graph: &self.graph,
            classes: &self.classes,
            features: &self.features,
            lots: &self.lots,
            models: &self.models,
            user: &self.user,
            settings: &project.buildings,
            scale: &project.scale,
            cell_m,
        })
    }

    /// Every road that the small streets and the plan change, once, with the metres of each rule: computed from the
    /// features before the driveways are cut, so that it holds both stages' rules.
    #[must_use]
    pub fn changed_roads(
        &self,
        changes: &RoadChanges,
        name: &dyn Fn(i64) -> Option<String>,
    ) -> Vec<ChangedRoad> {
        changed_roads(&self.features, &self.graph, changes, name)
    }

    /// The real rectangle of `object` where it stands, when its model is one of the catalogue: a model the user placed
    /// keeps its own size free, not the square of 2 m that the build gives a model it does not know. `None` for every
    /// other model.
    #[must_use]
    pub fn real_outline(&self, object: &PlacedObject) -> Option<Vec<(f64, f64)>> {
        let model = self
            .models
            .iter()
            .find(|model| same_model(&model.path, &object.model))?;
        let zero = (object.x, object.y);
        let centre = centre_at(&model.shape, zero, object.yaw);
        let (long, wide) = model.shape.rect.half;
        let scaled = Rect {
            half: (long * object.scale, wide * object.scale),
            ..footprint(&model.shape, centre, object.yaw)
        };
        Some(scaled.corners().to_vec())
    }
}

/// A building of OpenStreetMap that the build did not place: what it is, where OpenStreetMap has it and why it does not
/// stand. Nothing of the build reads this: the editor lists it, so that the user can ask for the building back.
#[derive(Debug, Clone, PartialEq)]
pub struct NotPlaced {
    /// The element it comes from.
    pub id: BuildingId,
    /// Its name: the tag `name`, else the street and the number of its address.
    pub name: Option<String>,
    /// What it is in plain words: `house`, `barn`, `office building`; `building` where nothing is known.
    pub kind: String,
    /// Its place in map metres: the middle of what OpenStreetMap has of it.
    pub at: (f64, f64),
    /// Why it is not there.
    pub reason: DropReason,
    /// The user asked for it back, and the plan dropped it all the same: a wish is not there to make a building easier
    /// to place.
    pub wanted: bool,
}

/// What the stage came to, as the build hands it on: the buildings that stand, the plan behind them and what was found
/// of them. `None` in [`crate::generate::Generated`] with the stage off.
#[derive(Debug, Clone)]
pub struct BuildingStage {
    /// The buildings that stand, by id and then by slot, in map metres.
    pub buildings: Vec<PlacedBuilding>,
    /// The groups of the plan, in their order.
    pub groups: Vec<Group>,
    /// The groups of each kind, and how many buildings they hold.
    pub group_counts: BTreeMap<&'static str, (usize, usize)>,
    /// How many buildings OpenStreetMap has on the map, and what is none of them.
    pub read: usize,
    /// The buildings of OpenStreetMap that are none: too small, the wrong kind, off the map, a double.
    pub skipped: SkippedSites,
    /// How many buildings the plan chose, a part of a palace counting as one building.
    pub chosen: usize,
    /// What the plan and the placing dropped, by id.
    pub dropped: Vec<(BuildingId, DropReason)>,
    /// What each of them is and why it does not stand, for the editor: the named ones first by name, then the rest by
    /// kind and id. What the user took away is not in it, since Reset brings those back.
    pub not_placed: Vec<NotPlaced>,
    /// The buildings the wishes of `edits/objects.toml` named when this generation started, sorted and without
    /// duplicates, whatever became of them: one that stands is not in [`NotPlaced`], and one that OpenStreetMap has no
    /// more is in no list at all. The editor tells a wish the generation read from one that came after it.
    pub wanted: Vec<BuildingId>,
    /// The ids of the edits that name one part of a building rather than the building itself: nothing of them is
    /// applied, and the whole building stands as it was.
    pub unknown: Vec<ObjectId>,
    /// The models an edit names that no archive has, with the building it edits: those are chosen anew.
    pub missing: Vec<(BuildingId, String)>,
    /// What [`check_built`] found of the buildings that stand: a fault here is a bug of Náves.
    pub faults: Vec<(BuildingId, Fault)>,
    /// What the plan changes on the roads: nothing of the small streets is in it. The build merges the two for the graph
    /// and for the report ([`crate::generate::Generated::changed_roads`], which is the one list).
    pub changes: RoadChanges,
    /// What shaping the ground for the buildings moved.
    pub earth: EarthReport,
    /// What the catalogue and the user's edits said.
    pub warnings: Vec<String>,
}

/// Reads what the stage needs: the models of the catalogue, the buildings of OpenStreetMap and the user's edits of them,
/// the classes of the ways and the road graph of `inputs.features`.
///
/// `None` when the stage has nothing to do: without the OpenStreetMap data of the project, or without a building on the
/// map and without an edit of one. No catalogue is read then: an install without building archives builds.
///
/// # Errors
/// [`BuildError::Buildings`] for a catalogue that cannot be read (the build stops, as for the road models), and
/// [`BuildError::Catalog`] when the files of the install cannot be listed for the edits. A model of the catalogue that
/// cannot be read is a warning.
pub fn prepare(inputs: &Inputs<'_>) -> Result<Option<Prepared>, BuildError> {
    let Some(osm) = inputs.osm else {
        return Ok(None);
    };
    let project = inputs.project;
    let read = read_sites(osm, inputs.frame, &project.scale);
    if read.sites.is_empty() && inputs.edits.is_empty() && inputs.wanted.is_empty() {
        return Ok(None);
    }
    inputs.stop.check()?;
    (inputs.progress)("Reading the building models");
    let mut catalogue = BuildingCatalog::open(&inputs.tools.dayz_server, &inputs.tools.cache_dir)?;
    // the catalogue is read from the server install, the files of the models are copied into the world from the game
    // install: what the latter has lost since is left out before the plan chooses
    let mut warnings = catalogue.warnings().to_vec();
    warnings.extend(catalogue.keep_installed(&inputs.tools.binarize.dayz, project.climate));
    // the files of the install are listed only when an edit names a model that has to be looked for
    let user = if inputs.edits.is_empty() {
        user_sites(inputs.edits, inputs.wanted, &read.sites, &|_| false)
    } else {
        let (files, unread) = install_files(inputs.tools, project)?;
        warnings.extend(unread);
        user_sites(inputs.edits, inputs.wanted, &read.sites, &|model| {
            files.get(model).is_some()
        })
    };
    // the classes of the ways as the build has them: with the hand-made edits of `edits/ways.toml`
    let ways = apply_way_edits(inputs.extract, inputs.way_edits).0;
    let classes = street_classes(&ways);
    // the graph the roads are placed from, whose stretches the changes are named by: its railways are split off before
    // anything else reads it (see `fitted_graph_switched`)
    let graph = split_rails(&build_graph(inputs.features)).0;
    warnings.extend(edit_warnings(&user, &read.sites));
    // every wish of the file, as the generation read it: `user_sites` keeps a wish for a building OpenStreetMap no
    // longer has, and leaves out the wish of a building that has an edit, so the editor has to know of them all
    let mut wanted: Vec<BuildingId> = inputs.wanted.iter().filter_map(BuildingId::of).collect();
    wanted.sort_unstable();
    wanted.dedup();
    Ok(Some(Prepared {
        climate: project.climate,
        read,
        user,
        wanted,
        models: catalogue.models().to_vec(),
        features: inputs.features.to_vec(),
        graph,
        classes,
        lots: inputs.lots.to_vec(),
        warnings,
    }))
}

/// The files of the DayZ Server install and of the project's mods, and what could not be read of them: what is looked up
/// whether a building edit's model is there.
///
/// A chosen mod that is not on this machine is no business of this: the build's mods report names every chosen mod it
/// could not use (`crate::build_mods::Chosen::lost`), and the stage only asks whether a model's file is there. What the
/// files themselves say is handed on to the build's warnings.
///
/// # Errors
/// [`BuildError::Catalog`] when they cannot be listed.
fn install_files(tools: &Tools, project: &Project) -> Result<(GameFiles, Vec<String>), BuildError> {
    let (resolved, _missing) = resolve_mods(&project.mods, &tools.mods);
    Ok(GameFiles::open(&tools.dayz_server, &resolved)?)
}

/// What the user's edits are worth as a warning, one line per kind: an edit of one part of a building, and a model
/// that no archive has for a building that OpenStreetMap does not have any more. None of them stops the build.
///
/// A missing model for a building that is on the map is no warning: it is the finding `building_model_missing`
/// (design 6.10), and nothing is said twice.
fn edit_warnings(user: &UserSites, sites: &[Site]) -> Vec<String> {
    let mut warnings = Vec::new();
    let known: BTreeSet<BuildingId> = sites.iter().map(|site| site.id).collect();
    // a missing model of a building that OpenStreetMap has no more stands nowhere at all: it has no place on the map
    // to be a finding at
    let nowhere: Vec<String> = user
        .missing
        .iter()
        .filter(|(id, _)| !known.contains(id))
        .map(|(id, model)| format!("{} as {model}", name_of(*id)))
        .collect();
    if !nowhere.is_empty() {
        warnings.push(format!(
            "{} edit(s) are of a building that OpenStreetMap has no more and name a model that is in no archive of the \
             game or the mods: {}; nothing stands there",
            nowhere.len(),
            nowhere.join(", ")
        ));
    }
    if !user.unknown.is_empty() {
        let list: Vec<String> = user.unknown.iter().map(ToString::to_string).collect();
        warnings.push(format!(
            "{} edit(s) name one part of a building: {}; nothing of them is applied and the whole building stands as \
             it was",
            user.unknown.len(),
            list.join(", ")
        ));
    }
    let wanted_and_gone: Vec<String> = user
        .by_id
        .iter()
        .filter(|(id, decision)| matches!(decision, UserSite::Wanted) && !known.contains(id))
        .map(|(id, _)| name_of(*id))
        .collect();
    if !wanted_and_gone.is_empty() {
        warnings.push(format!(
            "{} building(s) are wanted back but OpenStreetMap has them no more: {}; nothing stands there",
            wanted_and_gone.len(),
            wanted_and_gone.join(", ")
        ));
    }
    warnings
}

/// What the buildings that stand keep free of trees and bushes: the ring of each outline (where a building stands) and
/// the ring in front of each of its entrances ([`KeepKind::Entrance`]), which keeps what stands in front of a door out
/// and needs no distance beyond itself.
fn kept_rings(buildings: &[PlacedBuilding]) -> Vec<KeptShape> {
    let ground_floor = |kind: KeepKind, outer: Vec<(f64, f64)>| KeptShape {
        kind,
        outline: Outline::Ring {
            outer,
            holes: Vec::new(),
        },
        trees_m: keep_free_m(kind, Form::Tree),
        bushes_m: keep_free_m(kind, Form::Bush),
        crown_air_m: None,
        way: None,
    };
    let mut out = Vec::with_capacity(buildings.len());
    for building in buildings {
        out.push(ground_floor(KeepKind::Building, building.outline.clone()));
        for front in &building.fronts {
            out.push(ground_floor(KeepKind::Entrance, front.corners().to_vec()));
        }
    }
    out
}

/// The ground that the buildings may not change, one flag per vertex of `map`: what a road, a rail bed, water or a lot
/// holds free ([`held_ground`]), and what the user shaped by hand, which the earthwork of the fit pads under the placed
/// models is part of (they are `Finish` shapes, so the build's own run of them holds no vertex: their ground is in the
/// shaped one). Each of the masks may be shorter than the map, or empty.
#[must_use]
pub fn fixed_ground(map: &Heightmap, around: &Surroundings, shaped: &[&[bool]]) -> Vec<bool> {
    let mut fixed = held_ground(map, around);
    for mask in shaped {
        for (flag, &other) in fixed.iter_mut().zip(*mask) {
            *flag |= other;
        }
    }
    fixed
}

/// Where the buildings stand ([`naves_core::buildings::place`]), and what [`check_built`] finds of them.
///
/// `base` is the terrain as it is after the roads, the rails, the water, the lots, the terrain edits and the pads of the
/// placed models; `fixed` says which of its vertices no building may change, and `around` is the map as built, without
/// the buildings of OpenStreetMap.
///
/// # Errors
/// [`BuildError::Stopped`] when the map is not wanted any more.
#[expect(
    clippy::too_many_arguments,
    reason = "the stage, the plan it spreads, the map as built, the ground and the scale it places at"
)]
pub fn place_all(
    prepared: &Prepared,
    plan: &BuildingPlan<'_>,
    around: &Surroundings,
    base: &Heightmap,
    fixed: &[bool],
    map_m: f64,
    scale: &Scale,
    stop: &Stop,
) -> Result<(BuildingsBuilt, Vec<(BuildingId, Fault)>), BuildError> {
    // the graph the plan's feet are named by, and the ways as built, so that a foot is carried over to the road the
    // build made of its street (design 6.7)
    let graph = apply(&prepared.graph, &plan.changes);
    let followers = Followers::new(around);
    let built = place(&PlaceInput {
        climate: prepared.climate,
        plan,
        sites: &prepared.read,
        models: &prepared.models,
        around,
        graph: &graph,
        followers: &followers,
        scale,
        base,
        fixed,
        map_m,
        stop,
    })?;
    let faults = check_built(&built, around, &prepared.models, map_m);
    Ok((built, faults))
}

/// The buildings that stand as objects of the world, after the objects before them and before the poles: their objects
/// and the height of their origin, what is kept free of trees and bushes where they stand, and the line it logs at the
/// end.
///
/// What is wrong with a building is the finding `building_check`, or `building_step` for one the user put
/// ([`naves_core::buildings::findings`]), not a warning: nothing is said twice.
pub fn stand(
    stage: &BuildingStage,
    around: &mut Surroundings,
    objects: &mut Vec<PlacedObject>,
    heights: &mut Vec<f32>,
) {
    for building in &stage.buildings {
        objects.push(PlacedObject {
            id: Some(building.id.part(building.slot)),
            model: building.model.clone(),
            x: building.at.0,
            y: building.at.1,
            yaw: building.yaw,
            scale: 1.0,
        });
        heights.push(narrow(building.zero_m));
    }
    // what stands keeps its ground free now, where the buildings of OpenStreetMap did, and the ground in front of its
    // doors too
    around.kept.extend(kept_rings(&stage.buildings));
    // a building has several parts where it has several models: the ones that stand are counted, not the parts
    let standing: BTreeSet<BuildingId> = stage.buildings.iter().map(|b| b.id).collect();
    let dropped = stage.dropped.len();
    tracing::info!(
        "buildings: {} stand of {} chosen, {dropped} dropped: {:?}",
        standing.len(),
        stage.chosen,
        drop_counts(&stage.dropped)
    );
}

/// The tops of the buildings that stand, as the surfaces a wire has to keep a metre above
/// ([`naves_core::power::clearance::Under::with_roofs`]): the outline of each and the height of its zero plus the height
/// of its model, which that model measures over the author's zero ([`naves_core::buildings::Shape::height`]). A model
/// that is no building of the catalogue has no known height and is no roof.
#[must_use]
pub fn roofs(stage: &BuildingStage) -> Vec<DeckSurface> {
    stage
        .buildings
        .iter()
        .filter(|building| building.height_m > 0.0)
        .map(|building| DeckSurface {
            outline: building.outline.clone(),
            height_m: building.zero_m + building.height_m,
        })
        .collect()
}

/// What the build keeps of the placing: everything but the terrain, which it hands back, because the buildings' ground
/// is the ground of everything after them.
#[must_use]
pub fn finish(
    prepared: &Prepared,
    plan: &BuildingPlan<'_>,
    built: BuildingsBuilt,
    faults: Vec<(BuildingId, Fault)>,
) -> (BuildingStage, Heightmap) {
    let BuildingsBuilt {
        buildings,
        heightmap,
        dropped,
        earth,
        // the figures of the tool, not of the build
        ..
    } = built;
    let mut group_counts: BTreeMap<&'static str, (usize, usize)> = BTreeMap::new();
    for group in &plan.groups {
        let entry = group_counts.entry(kind_name(group)).or_default();
        entry.0 += 1;
        entry.1 += group.members.len();
    }
    let not_placed = not_placed(prepared, plan, &dropped);
    let stage = BuildingStage {
        buildings,
        groups: plan.groups.clone(),
        group_counts,
        read: prepared.read.sites.len(),
        skipped: prepared.read.skipped,
        chosen: plan.chosen.iter().filter(|chosen| chosen.is_some()).count(),
        dropped,
        not_placed,
        wanted: prepared.wanted.clone(),
        unknown: prepared.user.unknown.clone(),
        missing: prepared.user.missing.clone(),
        faults,
        changes: plan.changes.clone(),
        earth,
        warnings: prepared.warnings.clone(),
    };
    (stage, heightmap)
}

/// The buildings that do not stand, for the editor: its name, what it is, where it is and why it is not there. A
/// building the user took away is none of them: Reset brings it back, and it stands as before.
fn not_placed(
    prepared: &Prepared,
    plan: &BuildingPlan<'_>,
    dropped: &[(BuildingId, DropReason)],
) -> Vec<NotPlaced> {
    let sites = &prepared.read.sites;
    let index: BTreeMap<BuildingId, usize> = sites
        .iter()
        .enumerate()
        .map(|(i, site)| (site.id, i))
        .collect();
    let mut found: Vec<NotPlaced> = dropped
        .iter()
        .filter(|(_, reason)| *reason != DropReason::UserDeleted)
        .filter_map(|&(id, reason)| {
            let &i = index.get(&id)?;
            let site = sites.get(i)?;
            Some(NotPlaced {
                id,
                name: name_of_site(site),
                kind: kind_words(plan.categories.get(i).copied().flatten()).to_string(),
                at: site.rect.centre,
                reason,
                wanted: prepared.user.by_id.get(&id) == Some(&UserSite::Wanted),
            })
        })
        .collect();
    // the named ones first, by name, then the others by kind and id: the order the editor lists them in
    found.sort_by(|a, b| {
        a.name
            .is_none()
            .cmp(&b.name.is_none())
            .then_with(|| {
                a.name
                    .as_deref()
                    .unwrap_or_default()
                    .cmp(b.name.as_deref().unwrap_or_default())
            })
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.id.cmp(&b.id))
    });
    found
}

/// What OpenStreetMap calls a building: its `name`, else the street and the number of its address. None where it has
/// neither.
fn name_of_site(site: &Site) -> Option<String> {
    let tag = |key: &str| {
        site.tags
            .get(key)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    };
    if let Some(name) = tag("name") {
        return Some(name.to_string());
    }
    let street = tag("addr:street")?;
    Some(match tag("addr:housenumber") {
        Some(number) => format!("{street} {number}"),
        None => street.to_string(),
    })
}

/// The name of a kind of group in a figure of the build.
fn kind_name(group: &Group) -> &'static str {
    match group.kind {
        naves_core::buildings::GroupKind::Single => "single",
        naves_core::buildings::GroupKind::Farm => "farm",
        naves_core::buildings::GroupKind::Village => "village",
        naves_core::buildings::GroupKind::Town => "town",
    }
}

/// How many buildings were dropped for each reason, for the line the build logs at the end.
#[must_use]
pub fn drop_counts(dropped: &[(BuildingId, DropReason)]) -> BTreeMap<&'static str, usize> {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (_, reason) in dropped {
        let name = match reason {
            DropReason::Density => "over the density",
            DropReason::NoRoom => "no room",
            DropReason::NoHeight => "no height",
            DropReason::NoModel => "no model",
            DropReason::UserDeleted => "deleted by the user",
        };
        *counts.entry(name).or_default() += 1;
    }
    counts
}
