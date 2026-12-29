// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which buildings stand and as what, and what that does to the roads (design 6.4 to 6.6): the first of the two steps
//! of the stage, and a pure one.
//!
//! In this part only the members of the single and the farm groups are chosen; the buildings of villages and towns are
//! [`DropReason::NotYet`], and their roads stay as they are although none of them is chosen. A building the user put or
//! wants back is chosen in every group (design 6.9), and a wanted one counts like a landmark.
//!
//! The road rules come after the choice, in the order [`farm_roads`], [`driveways`] and [`service_roads`] need them:
//! the driveways are cut for the buildings that stay, and the service roads go where nothing stays. What counts as
//! chosen for them is every building that is placed and every member of a group that is [`DropReason::NotYet`]: its
//! roads may not change before its buildings are chosen.
//!
//! Same input, same output: nothing here reads an order but that of the ids.

use std::collections::BTreeMap;

use super::edits::{UserSite, UserSites};
use super::group::{Group, GroupKind, Role, groups, roles};
use super::models::{
    ModelSet, Standing, category, palace, provisional, tags_make_a_house, touching, vary,
};
use super::network::{
    RoadChanges, Served, StreetClass, at_lots, driveways, exempt, farm_roads, narrow_blocks,
    service_roads,
};
use super::place::Built;
use super::read::{ReadSites, Site};
use super::sides::{SideId, feet};
use super::{BuildingId, BuildingModel, Category};
use crate::catalog::same_model;
use crate::features::Feature;
use crate::flat::Point;
use crate::lot::LotArea;
use crate::project::{BuildingSettings, Scale};
use crate::roadnet::RoadGraph;

/// Where the user put a building, and as what (design 6.9).
#[derive(Debug, Clone, PartialEq)]
pub struct Put {
    /// Where the zero of its model stands, in map metres.
    pub at: Point,
    /// Its turn in radians clockwise from north.
    pub yaw: f64,
    /// The model, as the edit names it.
    pub model: String,
}

/// What [`plan`] needs: the buildings, the roads and the lots, the models, and what the user decided.
pub struct PlanInput<'a> {
    /// The buildings of OpenStreetMap, by id.
    pub sites: &'a ReadSites,
    /// The road network of the features, without the railways: the one of [`crate::roadnet::build_graph`].
    pub graph: &'a RoadGraph,
    /// The class of the way each stretch is made of ([`super::network::street_classes`]).
    pub classes: &'a BTreeMap<i64, StreetClass>,
    /// The ways and paths the graph is made of, for the driveways.
    pub features: &'a [Feature],
    /// The lots: no rule of the roads changes a road at one, and one it reaches keeps a service road.
    pub lots: &'a [LotArea],
    /// The models of the catalogue.
    pub models: &'a [BuildingModel],
    /// What the user decided of the buildings.
    pub user: &'a UserSites,
    /// The settings of the stage.
    pub settings: &'a BuildingSettings,
    /// The scale of the map.
    pub scale: &'a Scale,
    /// The side of a terrain cell, in map metres.
    pub cell_m: f64,
}

/// One building that is chosen, and what it is built as.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen<'a> {
    /// Its index into [`ReadSites::sites`].
    pub site: usize,
    /// Its index into [`BuildingPlan::groups`].
    pub group: usize,
    /// The part it plays in its group; [`Role::Landmark`] for a building the user wants back.
    pub role: Role,
    /// What it is used as ([`category`]).
    pub category: Category,
    /// The model, or the parts of a palace, it is built as. None only for a building the user put with a model that is
    /// no model of the catalogue: that one stands as the game's own object, on the ground as it is.
    pub built: Option<Built<'a>>,
    /// What the user put, when they put it: where it stands and as what.
    pub put: Option<Put>,
}

/// Why a building is not chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DropReason {
    /// The density limit of its group leaves it out.
    Density,
    /// There was no room for it.
    NoRoom,
    /// Nowhere within its reach was ground that takes it.
    NoHeight,
    /// Neither its category nor a neighbouring one has a model.
    NoModel,
    /// The user took it away.
    UserDeleted,
    /// The buildings of villages and towns are not chosen yet.
    NotYet,
}

impl DropReason {
    /// The name of the reason in the report and in a finding, as snake case.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Density => "density",
            Self::NoRoom => "no_room",
            Self::NoHeight => "no_height",
            Self::NoModel => "no_model",
            Self::UserDeleted => "user_deleted",
            Self::NotYet => "not_yet",
        }
    }

    /// Every reason, in the order of the report.
    pub const ALL: [DropReason; 6] = [
        Self::Density,
        Self::NoRoom,
        Self::NoHeight,
        Self::NoModel,
        Self::UserDeleted,
        Self::NotYet,
    ];
}

/// Which buildings stand, as what, and what that changes on the roads.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildingPlan<'a> {
    /// One entry per site, in the order of [`ReadSites::sites`]: what is chosen of it, or nothing.
    pub chosen: Vec<Option<Chosen<'a>>>,
    /// The groups of the sites, as [`groups`] found them.
    pub groups: Vec<Group>,
    /// What the choice does to the roads.
    pub changes: RoadChanges,
    /// The buildings that are not chosen and why, by id.
    pub dropped: Vec<(BuildingId, DropReason)>,
    /// The part each site plays, in the order of [`ReadSites::sites`], with a building the user wants back counted as a
    /// landmark: what the findings and the report tell of a building that does not stand needs it too.
    pub roles: Vec<Role>,
    /// What each site would be built as, where the plan got that far, in the order of [`ReadSites::sites`]: `None` for
    /// a site it never asked (one that is gone, or one of a village or a town).
    pub categories: Vec<Option<Category>>,
}

/// The group each site belongs to, in the order of the sites.
fn groups_of(sites: &[Site], groups: &[Group]) -> Vec<Option<usize>> {
    let mut found = vec![None; sites.len()];
    for (number, group) in groups.iter().enumerate() {
        for &site in &group.members {
            if let Some(slot) = found.get_mut(site) {
                *slot = Some(number);
            }
        }
    }
    found
}

/// The dwelling of one farm or one farmyard among `members`: the largest main building for which the flag changes the
/// category, ties going to the lower id. None where the farm or the farmyard has a main building that its own tags make
/// a house (design 6.5).
fn pick_dwelling(
    sites: &[Site],
    roles: &[Role],
    touches: &[bool],
    kind: GroupKind,
    members: &[usize],
    dwelling: &mut [bool],
) {
    let main: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&i| roles.get(i) == Some(&Role::Main))
        .collect();
    // it has a house of its own: no other building becomes one
    let housed = main
        .iter()
        .filter_map(|&i| sites.get(i))
        .any(tags_make_a_house);
    if housed {
        return;
    }
    let of = |i: usize, first: bool| {
        sites
            .get(i)
            .map(|site| category(site, kind, Role::Main, first, touches.get(i) == Some(&true)))
    };
    let largest = main
        .iter()
        .copied()
        .filter(|&i| of(i, true) != of(i, false))
        .max_by(|&a, &b| {
            let area = |i: usize| sites.get(i).map_or(0.0, |site| site.area_m2);
            let id = |i: usize| sites.get(i).map(|site| site.id);
            // the largest wins; ties go to the lower id
            area(a).total_cmp(&area(b)).then_with(|| id(b).cmp(&id(a)))
        });
    if let Some(i) = largest
        && let Some(slot) = dwelling.get_mut(i)
    {
        *slot = true;
    }
}

/// The dwelling of every site (design 6.5, Ruling 67): one per farm group, and in every other group one per
/// `landuse=farmyard` area that holds main buildings, also in a town.
#[must_use]
fn dwellings(sites: &[Site], groups: &[Group], roles: &[Role], touches: &[bool]) -> Vec<bool> {
    let mut dwelling = vec![false; sites.len()];
    for group in groups {
        match group.kind {
            GroupKind::Farm => pick_dwelling(
                sites,
                roles,
                touches,
                group.kind,
                &group.members,
                &mut dwelling,
            ),
            GroupKind::Single | GroupKind::Village | GroupKind::Town => {
                let mut farmyards: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
                for &i in &group.members {
                    if let Some(number) = sites.get(i).and_then(|site| site.farmyard) {
                        farmyards.entry(number).or_default().push(i);
                    }
                }
                for members in farmyards.values() {
                    pick_dwelling(sites, roles, touches, group.kind, members, &mut dwelling);
                }
            }
        }
    }
    dwelling
}

/// What the choice does to the roads (design 6.6, rules 2 to 5), in the order the rules need.
///
/// Every building that is placed counts as chosen, and so does every member of a group that is [`DropReason::NotYet`]:
/// the roads and the driveways of villages and towns stay as they are until their buildings are chosen.
fn road_changes(
    input: &PlanInput,
    sites: &[Site],
    groups: &[Group],
    roles: &[Role],
    chosen: &[Option<Chosen>],
    not_yet: &[bool],
) -> RoadChanges {
    let served_chosen: Vec<bool> = (0..sites.len())
        .map(|i| {
            chosen.get(i).is_some_and(Option::is_some) || not_yet.get(i).copied().unwrap_or(false)
        })
        .collect();
    let served = Served {
        sites,
        groups,
        chosen: &served_chosen,
        classes: input.classes,
        scale: input.scale,
    };
    let (untouched, at_lots) = (
        exempt(input.lots, input.cell_m),
        at_lots(input.lots, input.cell_m),
    );
    let mut changes = RoadChanges::default();
    // design 6.3 rule 4 (a): the blocks too narrow for houses come before the choice, because every side needs the
    // roads as that rule leaves them. It needs the streets and the sides of the landmarks, nothing else. Task 20 turns
    // the villages and towns on; until then `not_yet` names every member of one and the rule keeps its hands off.
    if !not_yet.contains(&true) {
        let landmarks: Vec<SideId> = feet(sites, groups, roles, input.graph, input.scale)
            .into_iter()
            .zip(roles)
            .filter(|(_, role)| **role == Role::Landmark)
            .filter_map(|(foot, _)| foot.map(|foot| foot.side))
            .collect();
        // what it found is for the report of a build, not for the plan
        let _figures = narrow_blocks(
            input.graph,
            input.features,
            &served,
            input.lots,
            &landmarks,
            &untouched,
            &mut changes,
        );
    }
    farm_roads(input.graph, &served, &untouched, &at_lots, &mut changes);
    driveways(input.features, &served, input.lots, &mut changes);
    service_roads(
        input.graph,
        input.features,
        &served,
        &untouched,
        &mut changes,
    );
    changes
}

/// Which buildings stand, as what, and what that changes on the roads (design 6.4 to 6.6).
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the sites, in the order the rules ask for"
)]
pub fn plan<'a>(input: &PlanInput<'a>) -> BuildingPlan<'a> {
    let sites = &input.sites.sites;
    let groups = groups(sites, input.scale);
    let found = groups_of(sites, &groups);
    let mut roles = roles(sites, &groups, input.scale);
    let touches = touching(sites, &groups, &roles, input.scale);
    let dwelling = dwellings(sites, &groups, &roles, &touches);
    // a building the user wants back counts like a landmark, in choosing and in placing
    for (i, role) in roles.iter_mut().enumerate() {
        if sites
            .get(i)
            .is_some_and(|site| input.user.by_id.get(&site.id) == Some(&UserSite::Wanted))
        {
            *role = Role::Landmark;
        }
    }
    let kinds: Vec<GroupKind> = (0..sites.len())
        .map(|i| {
            found
                .get(i)
                .copied()
                .flatten()
                .and_then(|g| groups.get(g))
                .map_or(GroupKind::Single, |g| g.kind)
        })
        .collect();
    let not_yet: Vec<bool> = kinds
        .iter()
        .map(|kind| matches!(kind, GroupKind::Village | GroupKind::Town))
        .collect();
    let standing: Vec<Standing> = (0..sites.len())
        .map(|i| Standing {
            group: kinds.get(i).copied().unwrap_or(GroupKind::Single),
            role: roles.get(i).copied().unwrap_or(Role::Main),
        })
        .collect();
    let set = ModelSet::new(input.models);
    let mut chosen: Vec<Option<Chosen<'a>>> = vec![None; sites.len()];
    let mut dropped: Vec<(BuildingId, DropReason)> = Vec::new();
    let mut categories: Vec<Option<Category>> = vec![None; sites.len()];
    for (i, site) in sites.iter().enumerate() {
        let (Some(group), Some(kind)) = (found.get(i).copied().flatten(), kinds.get(i).copied())
        else {
            dropped.push((site.id, DropReason::NotYet));
            continue;
        };
        let role = standing.get(i).map_or(Role::Main, |s| s.role);
        let wanted = category(
            site,
            kind,
            role,
            dwelling.get(i) == Some(&true),
            touches.get(i) == Some(&true),
        );
        if let Some(slot) = categories.get_mut(i) {
            *slot = Some(wanted);
        }
        match input.user.by_id.get(&site.id) {
            Some(UserSite::Gone) => {
                dropped.push((site.id, DropReason::UserDeleted));
                continue;
            }
            Some(UserSite::Put {
                at,
                yaw,
                model: put_model,
            }) => {
                // a model of the catalogue stands as itself, in whatever spelling the edit names it; any other object
                // of the game stands on the ground as it is, and needs no model of ours
                let built = input
                    .models
                    .iter()
                    .find(|candidate| same_model(&candidate.path, put_model))
                    .map(Built::Model);
                if let Some(slot) = chosen.get_mut(i) {
                    *slot = Some(Chosen {
                        site: i,
                        group,
                        role,
                        category: wanted,
                        built,
                        put: Some(Put {
                            at: *at,
                            yaw: *yaw,
                            model: put_model.clone(),
                        }),
                    });
                }
                continue;
            }
            None if not_yet.get(i).copied().unwrap_or(false) => {
                dropped.push((site.id, DropReason::NotYet));
                continue;
            }
            // a building the user wants back is chosen here, as is one of a single or a farm group
            Some(UserSite::Wanted) | None => {}
        }
        let built = if wanted == Category::Palace {
            let parts = palace(site, input.scale, &set);
            (!parts.is_empty()).then_some(Built::Palace(parts))
        } else {
            provisional(
                site,
                wanted,
                standing.get(i).copied().unwrap_or(Standing {
                    group: kind,
                    role: Role::Main,
                }),
                &set,
                input.settings.seed,
            )
            .map(Built::Model)
        };
        match built {
            Some(built) => {
                if let Some(slot) = chosen.get_mut(i) {
                    *slot = Some(Chosen {
                        site: i,
                        group,
                        role,
                        category: wanted,
                        built: Some(built),
                        put: None,
                    });
                }
            }
            None => dropped.push((site.id, DropReason::NoModel)),
        }
    }
    // rule 5: variety among the chosen ones, by id, a building the user put excepted
    let picked: Vec<(usize, &'a BuildingModel)> = chosen
        .iter()
        .enumerate()
        .filter_map(|(i, it)| match it {
            Some(Chosen {
                built: Some(Built::Model(model)),
                put: None,
                ..
            }) => Some((i, *model)),
            _ => None,
        })
        .collect();
    let varied = vary(
        &picked,
        sites,
        &standing,
        &set,
        input.settings.seed,
        &mut |_, _, _| true,
    );
    for (&(i, _), model) in picked.iter().zip(varied) {
        if let Some(Some(entry)) = chosen.get_mut(i) {
            entry.built = Some(Built::Model(model));
        }
    }
    let changes = road_changes(input, sites, &groups, &roles, &chosen, &not_yet);
    dropped.sort_by_key(|(id, _)| *id);
    BuildingPlan {
        chosen,
        groups,
        changes,
        dropped,
        roles,
        categories,
    }
}
