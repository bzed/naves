// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which model stands at a place (design 5.4, 9).
//!
//! A preset says what it wants (a kind, size classes with weights, a stand, a leaf type, species prefixes with
//! shares); the tag file says what exists. When nothing exists the wish is relaxed step by step, in this order:
//! the winter variants of the snow, the stand (the dry climate has solitary trees only), the size classes, the
//! species prefixes and last the leaf type. A prefix that has no model is skipped and the others keep their
//! proportions.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::climate::Climate;
use crate::fill::{FillPreset, weighted};
use crate::surface::SurfaceClass;
use crate::surround::{KeepKind, YOUNG_ONLY_FROM_M};
use crate::vegetation::bands::{
    Band, DWARF_PINE_SPECIES, StandRule, TreeLineProfile, Wander, has_trees, horizontal, is_belt,
    place_roll,
};
use crate::vegetation::belt;
use crate::vegetation::stands::Age;
use crate::vegetation::tags::{Kind, Leaf, Stand, TreeTags, Variant};

use super::{
    KAMPF_TREE_PRESET, KAMPF_TREE_SHARE, THICKET_PRESET, VegetationInput, in_forest_stand,
    in_kampfzone, in_patch, site, stand_for, zone,
};

/// Palms, figs and oleander grow only this close to water or settlement ground in a dry climate (map metres).
const WET_REACH_M: f64 = 200.0;
/// Species prefixes of the models that need water or settlement ground in a dry climate.
const NEEDS_WATER: [&str; 3] = ["phoenix", "ficus", "nerium"];
/// What the dry climate adds to the trees of a band near water and settlements.
const DRY_EXTRAS: [(&str, f64); 3] = [("phoenix", 25.0), ("ficus", 15.0), ("nerium", 10.0)];

type Sizes = [(u8, f64)];
const FOREST_SIZES: &Sizes = &[(3, 50.0), (2, 35.0), (1, 15.0)];
/// Needleleaved trees become pines in the last this many real metres below the size line ...
const PINE_FROM_REAL_M: f64 = 500.0;
/// ... with a chance that rises evenly to this at the line.
const PINE_AT_LINE: f64 = 0.8;
const EDGE_TREE_SIZES: &Sizes = &[(2, 50.0), (1, 50.0)];
const BUSH_SIZES: &Sizes = &[(1, 60.0), (2, 40.0)];
const ONE: &Sizes = &[(1, 1.0)];
const BIG: &Sizes = &[(3, 1.0)];
const SOLITARY_SIZES: &Sizes = &[(3, 50.0), (2, 40.0), (1, 10.0)];
const ANY_SIZE: &Sizes = &[(1, 1.0), (2, 1.0), (3, 1.0)];
const YOUNG_SIZES: &Sizes = &[(2, 60.0), (1, 40.0)];

/// The trees of the forest edge have a crown radius (at scale 1) of at most this many metres (design 9.9).
const EDGE_CROWN_MAX_M: f64 = 5.0;
/// The share of the bushes among the plants of the edge at the outline, and where it has fallen to
/// [`EDGE_BUSH_FAR`] ([`EDGE_BUSH_FALL_REAL_M`] real metres inside the shifted outline); it stays there.
const EDGE_BUSH_NEAR: f64 = 0.9;
const EDGE_BUSH_FAR: f64 = 0.3;
const EDGE_BUSH_FALL_REAL_M: f64 = 15.0;
/// The share of wild fruit trees among the edge trees of the lowest band of a temperate map, and where settlement
/// ground lies within [`FRUIT_NEAR_REAL_M`] real metres of the place.
const FRUIT_SHARE: f64 = 0.06;
const FRUIT_SHARE_NEAR: f64 = 0.20;
const FRUIT_NEAR_REAL_M: f64 = 300.0;
/// The species of the wild fruit trees (prefixes).
const FRUIT_SPECIES: [&str; 3] = ["malus", "pyrus", "prunus"];
/// Share of the objects of scrub that are small trees: one tree per 400 m2 among 16 objects per 400 m2 (400 per ha).
const SCRUB_TREE_SHARE: f64 = 1.0 / 16.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Any,
    Hedge,
    Fruit,
    Riparian,
}

struct Spec {
    kind: Kind,
    sizes: Vec<(u8, f64)>,
    stand: Option<Stand>,
    leaf: Option<Leaf>,
    prefixes: Vec<(String, f64)>,
    role: Role,
    palms: bool,
    /// The largest crown radius of a model at scale 1 (an unknown radius counts as small enough).
    max_crown: Option<f64>,
}

/// The rule for the species of a dense stand in the project's tree-line profile.
fn stand_rule(input: &VegetationInput<'_>) -> StandRule {
    Wander::of(input.project).profile.data().stand_rule
}

/// How many wishes still hold in an attempt: 0 none are given up, 1 the winter variants, 2 also the stand, 3 also the
/// size classes, 4 also the species prefixes, 5 also the leaf type.
#[derive(Clone, Copy)]
struct Keep(u8);

impl Keep {
    fn snow(self) -> bool {
        self.0 < 1
    }
    fn stand(self) -> bool {
        self.0 < 2
    }
    fn sizes(self) -> bool {
        self.0 < 3
    }
    fn prefixes(self) -> bool {
        self.0 < 4
    }
    fn leaf(self) -> bool {
        self.0 < 5
    }
}

const ATTEMPTS: [Keep; 6] = [Keep(0), Keep(1), Keep(2), Keep(3), Keep(4), Keep(5)];
/// The attempts of a wish for a species: everything but the species and the leaf type may give way.
const SPECIES_ATTEMPTS: usize = 4;

/// `r` as an index below `n` (`n` is at least 1).
fn index_below(r: f64, n: usize) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "r is clamped to 0..1 and n is a count of models"
    )]
    let i = (r.clamp(0.0, 1.0) * n as f64).floor() as usize;
    i.min(n.saturating_sub(1))
}

/// The index that the number `r` in `0..1` picks among the weights (those that are not positive and finite count
/// as 0), and what is left of `r` inside that entry; `None` when no weight counts.
fn pick_index(weights: &[f64], r: f64) -> Option<(usize, f64)> {
    let usable = |w: f64| w.is_finite() && w > 0.0;
    let total: f64 = weights.iter().copied().filter(|w| usable(*w)).sum();
    if total <= 0.0 {
        return None;
    }
    let target = r.clamp(0.0, 1.0 - f64::EPSILON) * total;
    let mut acc = 0.0;
    let mut last = None;
    for (i, w) in weights
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, w)| usable(*w))
    {
        last = Some((i, w, acc));
        if target < acc + w {
            break;
        }
        acc += w;
    }
    last.map(|(i, w, before)| (i, ((target - before) / w).clamp(0.0, 1.0 - f64::EPSILON)))
}

/// The species prefixes and the leaf type that the id of a preset names after its `/` (`single_tree/quercusrobur,
/// quercus`, `tree_row/needleleaved`).
fn parse_suffix(suffix: &str) -> (Vec<String>, Option<Leaf>) {
    let mut species = Vec::new();
    let mut leaf = None;
    for token in suffix.split(',').filter(|t| !t.is_empty()) {
        match token {
            "broadleaved" => leaf = Some(Leaf::Broadleaved),
            "needleleaved" => leaf = Some(Leaf::Needleleaved),
            other => species.push(other.to_owned()),
        }
    }
    (species, leaf)
}

/// The recipes: what each kind of object wants. A recipe and the altitude band, the leaf type, the snow, the water
/// near and the young growth at a place decide the candidate models completely, so their lists are made once.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Recipe {
    Forest,
    Undergrowth,
    EdgeBush,
    EdgeTree,
    ScrubTree,
    ScrubBush,
    Group,
    Park,
    Single,
    Row,
    Hedge,
    Vineyard,
    Orchard,
    Riparian,
    DwarfBush,
    DwarfTree,
    DwarfPine,
    /// The forest in a dense stand: conifers only (design 9.6).
    StandForest,
    /// The edge trees in a dense stand.
    StandEdgeTree,
    /// The undergrowth in a dense stand: needleleaved bushes only (design 9.7).
    StandUndergrowth,
    /// The edge bushes in a dense stand.
    StandEdgeBush,
}

impl Recipe {
    const ALL: [Recipe; 21] = [
        Recipe::Forest,
        Recipe::Undergrowth,
        Recipe::EdgeBush,
        Recipe::EdgeTree,
        Recipe::ScrubTree,
        Recipe::ScrubBush,
        Recipe::Group,
        Recipe::Park,
        Recipe::Single,
        Recipe::Row,
        Recipe::Hedge,
        Recipe::Vineyard,
        Recipe::Orchard,
        Recipe::Riparian,
        Recipe::DwarfBush,
        Recipe::DwarfTree,
        Recipe::DwarfPine,
        Recipe::StandForest,
        Recipe::StandEdgeTree,
        Recipe::StandUndergrowth,
        Recipe::StandEdgeBush,
    ];

    /// The leaf type the recipe asks for, given the one that the place or the preset suggests.
    fn leaf(self, suggested: Option<Leaf>) -> Option<Leaf> {
        match self {
            Recipe::Forest
            | Recipe::Undergrowth
            | Recipe::EdgeBush
            | Recipe::EdgeTree
            | Recipe::Group
            | Recipe::Single
            | Recipe::Row => suggested,
            Recipe::Park => Some(Leaf::Broadleaved),
            // the stand decides the leaf type, not OpenStreetMap
            _ => None,
        }
    }

    fn is_tree(self) -> bool {
        matches!(
            self,
            Recipe::Forest
                | Recipe::EdgeTree
                | Recipe::ScrubTree
                | Recipe::Group
                | Recipe::Park
                | Recipe::Single
                | Recipe::Row
                | Recipe::Orchard
                | Recipe::Riparian
                | Recipe::DwarfTree
                | Recipe::DwarfPine
                | Recipe::StandForest
                | Recipe::StandEdgeTree
        )
    }

    /// The recipe for a plant in a dense stand: the same wish with conifers only.
    fn in_stand(self) -> Recipe {
        match self {
            Recipe::Forest => Recipe::StandForest,
            Recipe::EdgeTree => Recipe::StandEdgeTree,
            Recipe::Undergrowth => Recipe::StandUndergrowth,
            Recipe::EdgeBush => Recipe::StandEdgeBush,
            other => other,
        }
    }

    /// A wish for one species by its prefix (the small pines) or for the plants of a stand (the band's own species
    /// that the stand rule accepts): it never gives the species or the leaf type up, so where the models are missing
    /// it has no answer and the caller takes something else (a stand then has no bushes).
    fn wants_species(self) -> bool {
        matches!(
            self,
            Recipe::DwarfPine
                | Recipe::ScrubTree
                | Recipe::StandForest
                | Recipe::StandEdgeTree
                | Recipe::StandUndergrowth
                | Recipe::StandEdgeBush
        )
    }

    /// What the recipe asks for in a band (`None` above the last one).
    fn spec(self, band: Option<&Band>, leaf: Option<Leaf>, rule: StandRule) -> Spec {
        let leaf = self.leaf(leaf);
        let trees = |sizes: &Sizes, stand: Stand, palms: bool| Spec {
            kind: Kind::Tree,
            sizes: sizes.to_vec(),
            stand: Some(stand),
            leaf,
            prefixes: band.map(|b| band_prefixes(&b.trees)).unwrap_or_default(),
            role: Role::Any,
            palms,
            max_crown: None,
        };
        // bushes of the band; a band without bushes gets the small models of its tree species
        let bushes = |stand: Option<Stand>| Spec {
            kind: Kind::Bush,
            sizes: ONE.to_vec(),
            stand,
            leaf,
            prefixes: band.map_or_else(Vec::new, |b| {
                band_prefixes(if b.bushes.is_empty() {
                    &b.trees
                } else {
                    &b.bushes
                })
            }),
            role: Role::Any,
            palms: false,
            max_crown: None,
        };
        let free = |kind: Kind, sizes: &Sizes, stand: Option<Stand>, role: Role| Spec {
            kind,
            sizes: sizes.to_vec(),
            stand,
            leaf: None,
            prefixes: Vec::new(),
            role,
            palms: false,
            max_crown: None,
        };
        match self {
            Recipe::Forest => trees(FOREST_SIZES, Stand::Forest, false),
            Recipe::StandForest => in_stand(trees(FOREST_SIZES, Stand::Forest, false), rule),
            Recipe::StandEdgeTree => in_stand(trees(EDGE_TREE_SIZES, Stand::Solitary, false), rule),
            Recipe::StandUndergrowth => in_stand(bushes(Some(Stand::Forest)), rule),
            Recipe::StandEdgeBush => in_stand(bushes(None), rule),
            Recipe::Undergrowth => bushes(Some(Stand::Forest)),
            Recipe::EdgeBush | Recipe::DwarfBush => bushes(None),
            // (scrub trees: the band's own trees, weighted by their shares, design 9.7)
            Recipe::EdgeTree | Recipe::ScrubTree => trees(EDGE_TREE_SIZES, Stand::Solitary, false),
            Recipe::ScrubBush => free(Kind::Bush, BUSH_SIZES, Some(Stand::Solitary), Role::Any),
            Recipe::Group | Recipe::Park | Recipe::Row => {
                trees(SOLITARY_SIZES, Stand::Solitary, true)
            }
            Recipe::Single => trees(BIG, Stand::Solitary, true),
            Recipe::Hedge => free(Kind::Bush, BUSH_SIZES, None, Role::Hedge),
            Recipe::Vineyard => free(Kind::Bush, ONE, Some(Stand::Solitary), Role::Any),
            Recipe::Orchard => free(Kind::Tree, ANY_SIZE, None, Role::Fruit),
            Recipe::Riparian => free(Kind::Tree, ANY_SIZE, None, Role::Riparian),
            Recipe::DwarfTree => trees(ONE, Stand::Solitary, false),
            // the stand-in for the dwarf pine: the small Scots pines, whatever the band says
            // (the forest models of size 1, `1f`; where there are none every small Scots pine)
            Recipe::DwarfPine => Spec {
                prefixes: vec![(DWARF_PINE_SPECIES.to_owned(), 1.0)],
                ..free(Kind::Tree, ONE, Some(Stand::Forest), Role::Any)
            },
        }
    }
}

/// `spec` for a dense stand: the band's needleleaved trees, or the band's trees of the species that the profile's
/// rule names. The band's own species are never replaced: where the band names none that the rule accepts, nothing
/// matches (such a band has no stands, see [`super::stand_bands`]).
fn in_stand(spec: Spec, rule: StandRule) -> Spec {
    match rule {
        StandRule::Conifers => Spec {
            leaf: Some(Leaf::Needleleaved),
            ..spec
        },
        StandRule::Species(prefix) => {
            // a band prefix inside the rule's species stays, one that is shorter (`pi` for `pinus`) narrows to it
            let mut prefixes: Vec<(String, f64)> = spec
                .prefixes
                .iter()
                .filter_map(|(name, share)| {
                    if name.starts_with(prefix) {
                        Some((name.clone(), *share))
                    } else {
                        prefix
                            .starts_with(name.as_str())
                            .then(|| (prefix.to_owned(), *share))
                    }
                })
                .collect();
            if prefixes.is_empty() {
                // a prefix with no weight matches nothing (an empty list would match every species)
                prefixes.push((prefix.to_owned(), 0.0));
            }
            Spec {
                leaf: None,
                prefixes,
                ..spec
            }
        }
    }
}

fn band_prefixes(list: &[(String, f64)]) -> Vec<(String, f64)> {
    list.iter()
        .map(|(name, share)| (name.to_ascii_lowercase(), *share))
        .collect()
}

/// What differs from place to place besides the recipe.
#[derive(Clone, Copy)]
struct Flags {
    snowy: bool,
    wet: bool,
    /// The largest size class of a tree (3: no limit): young growth on earthwork and the tree line limit it.
    cap: u8,
    /// A tree of size 3 that the size line forbids becomes one of size 2 (the alpine profile; measured density design
    /// 10), so that the other sizes keep their shares.
    demote: bool,
}

/// `flags` without a limit on the size.
fn uncut(flags: Flags) -> Flags {
    Flags {
        cap: 3,
        demote: false,
        ..flags
    }
}

/// The cap and the demotion as one number, for the keys of the tables: 4 is a cap of 2 with demotion.
fn cap_code(flags: Flags) -> u8 {
    if flags.demote { 4 } else { flags.cap }
}

/// The caps and demotions a place can have.
const CAPS: [(u8, bool); 4] = [(3, false), (2, false), (2, true), (1, false)];

/// The candidates of an attempt: per size class its weight and, per species prefix, the weight and the models.
struct Table {
    rows: Vec<(f64, Vec<Group>)>,
}

/// The weight of a species prefix and the models that match it.
type Group = (f64, Vec<String>);

impl Table {
    fn build(input: &VegetationInput<'_>, spec: &Spec, flags: Flags, keep: Keep) -> Table {
        let mut sizes: Vec<(u8, f64)> = if keep.sizes() {
            spec.sizes.clone()
        } else {
            ANY_SIZE.to_vec()
        };
        if flags.demote && spec.kind == Kind::Tree {
            // the big trees become middle ones: the weight of size 3 goes to size 2
            if let Some(big) = sizes.iter().position(|s| s.0 == 3) {
                let (_, weight) = sizes.remove(big);
                match sizes.iter_mut().find(|s| s.0 == 2) {
                    Some(middle) => middle.1 += weight,
                    None => sizes.insert(big, (2, weight)),
                }
            }
        }
        if flags.cap < 3 && spec.kind == Kind::Tree {
            sizes.retain(|s| s.0 <= flags.cap);
            if sizes.is_empty() {
                sizes = if flags.cap >= 2 {
                    YOUNG_SIZES.to_vec()
                } else {
                    ONE.to_vec()
                };
            }
        }
        let mut prefixes: Vec<(String, f64)> = if keep.prefixes() {
            spec.prefixes.clone()
        } else {
            Vec::new()
        };
        if flags.wet && spec.palms && !prefixes.is_empty() {
            prefixes.extend(DRY_EXTRAS.iter().map(|(p, s)| ((*p).to_owned(), *s)));
        }
        let groups_n = prefixes.len().max(1);
        // models[size][group]
        let mut models: Vec<Vec<Vec<String>>> = vec![vec![Vec::new(); groups_n]; sizes.len()];
        for (name, t) in input.tags {
            if !eligible(input.project.climate, t, spec, flags, keep)
                || !crown_fits(input.crowns, name, spec.max_crown)
            {
                continue;
            }
            let Some(si) = sizes.iter().position(|s| s.0 == t.size) else {
                continue;
            };
            let group = if prefixes.is_empty() {
                Some(0)
            } else {
                prefixes
                    .iter()
                    .position(|(p, _)| t.species.starts_with(p.as_str()))
            };
            if let Some(cell) =
                group.and_then(|g| models.get_mut(si).and_then(|row| row.get_mut(g)))
            {
                cell.push(name.clone());
            }
        }
        let rows = sizes
            .iter()
            .zip(models)
            .map(|(s, row)| {
                let groups: Vec<Group> = row
                    .into_iter()
                    .enumerate()
                    .map(|(g, ms)| {
                        let w = if ms.is_empty() {
                            0.0
                        } else if prefixes.is_empty() {
                            1.0
                        } else {
                            prefixes.get(g).map_or(0.0, |p| p.1)
                        };
                        (w, ms)
                    })
                    .collect();
                let usable = groups.iter().any(|g| !g.1.is_empty());
                (if usable { s.1 } else { 0.0 }, groups)
            })
            .collect();
        Table { rows }
    }

    fn pick(&self, r: f64) -> Option<String> {
        let size_weights: Vec<f64> = self.rows.iter().map(|row| row.0).collect();
        let (si, r) = pick_index(&size_weights, r)?;
        let groups = &self.rows.get(si)?.1;
        let group_weights: Vec<f64> = groups.iter().map(|g| g.0).collect();
        let (gi, r) = pick_index(&group_weights, r)?;
        let list = &groups.get(gi)?.1;
        list.get(index_below(r, list.len())).cloned()
    }
}

/// Whether the crown radius of the model `name` is at most `max` (always when there is no limit; a model with no
/// known radius fits).
fn crown_fits(crowns: &BTreeMap<String, f64>, name: &str, max: Option<f64>) -> bool {
    let Some(max) = max else { return true };
    let radius = crown_of(crowns, name);
    radius.is_nan() || radius <= max
}

/// The crown radius of the model `name` at scale 1, `NaN` when unknown.
fn crown_of(crowns: &BTreeMap<String, f64>, name: &str) -> f64 {
    crowns
        .get(name)
        .or_else(|| crowns.get(&name.to_lowercase()))
        .copied()
        .unwrap_or(f64::NAN)
}

fn eligible(climate: Climate, t: &TreeTags, spec: &Spec, flags: Flags, keep: Keep) -> bool {
    let variant_ok = if keep.snow() && flags.snowy {
        matches!(t.variant, Some(Variant::Winter | Variant::Frozen))
    } else {
        t.variant.is_none()
    };
    t.kind == spec.kind
        && variant_ok
        && t.climate.contains(&climate)
        && (!keep.stand() || spec.stand.is_none_or(|s| s == t.stand))
        && (!keep.leaf() || spec.leaf.is_none_or(|l| l == t.leaf))
        && match spec.role {
            Role::Any => true,
            Role::Hedge => t.hedge,
            Role::Fruit => t.fruit,
            Role::Riparian => t.riparian,
        }
        && (flags.wet
            || climate != Climate::Dry
            || !NEEDS_WATER.iter().any(|p| t.species.starts_with(p)))
}

/// Whether a place being near water or settlements can change what a recipe picks: it adds palms, figs and oleander
/// to the choice, or such a model could be picked once the species prefixes give way.
fn wet_matters(input: &VegetationInput<'_>, spec: &Spec) -> bool {
    input.project.climate == Climate::Dry
        && (spec.palms
            || input.tags.values().any(|t| {
                t.kind == spec.kind
                    && NEEDS_WATER.iter().any(|p| t.species.starts_with(p))
                    && match spec.role {
                        Role::Any => true,
                        Role::Hedge => t.hedge,
                        Role::Fruit => t.fruit,
                        Role::Riparian => t.riparian,
                    }
            }))
}

/// The key of a table: the recipe, the band (`usize::MAX` above the last one), the leaf type and the flags of the
/// place, and how far the wishes have given way.
type Key = (Recipe, usize, u8, bool, bool, u8, u8);

fn leaf_code(leaf: Option<Leaf>) -> u8 {
    match leaf {
        None => 0,
        Some(Leaf::Broadleaved) => 1,
        Some(Leaf::Needleleaved) => 2,
    }
}

fn key(recipe: Recipe, band: Option<usize>, leaf: Option<Leaf>, flags: Flags, keep: Keep) -> Key {
    (
        recipe,
        band.unwrap_or(usize::MAX),
        leaf_code(recipe.leaf(leaf)),
        flags.snowy,
        flags.wet,
        if recipe.is_tree() { cap_code(flags) } else { 3 },
        keep.0,
    )
}

/// The key of the table of one species in a stand: the number of the name, the code of the [`Grown`] kind, the
/// age of the stand, the leaf type, and the flags and attempt like in [`Key`].
type SpeciesKey = (usize, u8, u8, u8, bool, bool, u8, u8);

/// The key of whether a species has a model at a place: the number of the name, the code of the [`Grown`] kind, the
/// leaf type, wet and the cap.
type HasKey = (usize, u8, u8, bool, u8);

/// What a tree chosen by the stand of its place is (design 9.9).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Grown {
    /// A tree of the forest: forest models, the sizes of the stand's age.
    Forest,
    /// A tree of a tree group: solitary models, the sizes of the stand's age.
    Group,
    /// A tree of the forest edge: solitary models of sizes 1 and 2 at 50:50 with a crown of at most
    /// [`EDGE_CROWN_MAX_M`].
    Edge,
}

impl Grown {
    const ALL: [Grown; 3] = [Grown::Forest, Grown::Group, Grown::Edge];

    fn code(self) -> u8 {
        match self {
            Grown::Forest => 0,
            Grown::Group => 1,
            Grown::Edge => 2,
        }
    }

    fn recipe(self) -> Recipe {
        match self {
            Grown::Forest => Recipe::Forest,
            Grown::Group => Recipe::Group,
            Grown::Edge => Recipe::EdgeTree,
        }
    }
}

const AGES: [Age; 3] = [Age::Young, Age::Middle, Age::Old];

fn age_code(age: Age) -> u8 {
    match age {
        Age::Young => 0,
        Age::Middle => 1,
        Age::Old => 2,
    }
}

/// The tables of every combination a place can have, each made when it is first needed (and then kept), and which
/// recipes care whether water is near. It changes no result, it saves making the same list for every tree.
///
/// The forest and the tree groups choose a species first (design 9.9): the tables of the species that the bands, the
/// dry climate's extras and the forest areas of OpenStreetMap name are kept too.
pub struct ModelCache {
    tables: BTreeMap<Key, OnceLock<Table>>,
    wet: BTreeMap<Recipe, bool>,
    names: BTreeMap<String, usize>,
    species: BTreeMap<SpeciesKey, OnceLock<Table>>,
    has: BTreeMap<HasKey, bool>,
    /// The wild fruit trees by the size cap of the place.
    fruit: BTreeMap<u8, OnceLock<Vec<String>>>,
    /// The smallest-crown models of the edge by band, leaf type, wet and size cap of the place.
    smallest: BTreeMap<(usize, u8, bool, u8), OnceLock<Vec<String>>>,
}

impl ModelCache {
    /// The cache for the models and bands of `input`; use it only with that input.
    #[must_use]
    pub fn new(input: &VegetationInput<'_>) -> ModelCache {
        let climate = input.project.climate;
        let rule = stand_rule(input);
        let mut tables = BTreeMap::new();
        let mut wet = BTreeMap::new();
        let bands = std::iter::once(None).chain((0..input.bands.len()).map(Some));
        let bands: Vec<Option<usize>> = bands.collect();
        for recipe in Recipe::ALL {
            let matters = wet_matters(input, &recipe.spec(None, None, rule));
            wet.insert(recipe, matters);
            for &band in &bands {
                for leaf in [None, Some(Leaf::Broadleaved), Some(Leaf::Needleleaved)] {
                    for snowy in [false, climate == Climate::Cold] {
                        for wetness in [false, matters] {
                            for (cap, demote) in CAPS {
                                for keep in ATTEMPTS {
                                    let flags = Flags {
                                        snowy,
                                        wet: wetness,
                                        cap,
                                        demote,
                                    };
                                    tables
                                        .entry(key(recipe, band, leaf, flags, keep))
                                        .or_insert_with(OnceLock::new);
                                }
                            }
                        }
                    }
                }
            }
        }
        let SpeciesTables {
            names,
            species,
            has,
        } = species_tables(input);
        let fruit = [3, 2, 1]
            .map(|cap| (cap, OnceLock::new()))
            .into_iter()
            .collect();
        let wets: &[bool] = if climate == Climate::Dry {
            &[false, true]
        } else {
            &[false]
        };
        let mut smallest = BTreeMap::new();
        for band in 0..input.bands.len() {
            for leaf in [None, Some(Leaf::Broadleaved), Some(Leaf::Needleleaved)] {
                for &wetness in wets {
                    for cap in [3, 2, 1] {
                        smallest.insert((band, leaf_code(leaf), wetness, cap), OnceLock::new());
                    }
                }
            }
        }
        ModelCache {
            tables,
            wet,
            names,
            species,
            has,
            fruit,
            smallest,
        }
    }
}

/// The species whose tables the forest and the tree groups may need: those of the bands, the extras of the dry
/// climate and those that forest areas name.
fn species_names(input: &VegetationInput<'_>) -> BTreeMap<String, usize> {
    let mut all: Vec<String> = input
        .bands
        .iter()
        .flat_map(|b| b.trees.iter().map(|(n, _)| n.to_ascii_lowercase()))
        .chain(DRY_EXTRAS.iter().map(|(n, _)| (*n).to_owned()))
        .chain(
            input
                .forest
                .osm_species_names()
                .into_iter()
                .map(str::to_owned),
        )
        .collect();
    all.sort();
    all.dedup();
    all.into_iter().enumerate().map(|(i, n)| (n, i)).collect()
}

/// The names of the species and the empty tables and answers for every combination a place can have.
struct SpeciesTables {
    names: BTreeMap<String, usize>,
    species: BTreeMap<SpeciesKey, OnceLock<Table>>,
    has: BTreeMap<HasKey, bool>,
}

fn species_tables(input: &VegetationInput<'_>) -> SpeciesTables {
    let climate = input.project.climate;
    let names = species_names(input);
    let wets: &[bool] = if climate == Climate::Dry {
        &[false, true]
    } else {
        &[false]
    };
    let leaves = [None, Some(Leaf::Broadleaved), Some(Leaf::Needleleaved)];
    let mut species = BTreeMap::new();
    let mut has = BTreeMap::new();
    for (name, &n) in &names {
        for leaf in leaves {
            for &wet in wets {
                for (cap, demote) in CAPS {
                    let flags = Flags {
                        snowy: false,
                        wet,
                        cap,
                        demote,
                    };
                    for grown in Grown::ALL {
                        let any = has_model(
                            input.project.climate,
                            input.tags,
                            input.crowns,
                            name,
                            leaf,
                            flags,
                            grown,
                        );
                        has.insert((n, grown.code(), leaf_code(leaf), wet, cap), any);
                        // a name that no model matches (a species of OpenStreetMap, which is untrusted) gets no
                        // tables
                        if !any {
                            continue;
                        }
                        for snowy in [false, climate == Climate::Cold] {
                            for age in AGES {
                                for keep in ATTEMPTS.iter().take(SPECIES_ATTEMPTS) {
                                    species
                                        .entry((
                                            n,
                                            grown.code(),
                                            age_code(age),
                                            leaf_code(leaf),
                                            snowy,
                                            wet,
                                            cap_code(flags),
                                            keep.0,
                                        ))
                                        .or_insert_with(OnceLock::new);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    SpeciesTables {
        names,
        species,
        has,
    }
}

/// Whether the species with the prefix `name` has a tree model at a place with `flags` and the leaf type `leaf`:
/// one that the climate, the leaf type, the wet rule of the dry climate and the size cap of the place allow, and for
/// an edge tree a small enough crown.
fn has_model(
    climate: Climate,
    tags: &BTreeMap<String, TreeTags>,
    crowns: &BTreeMap<String, f64>,
    name: &str,
    leaf: Option<Leaf>,
    flags: Flags,
    grown: Grown,
) -> bool {
    let spec = Spec {
        kind: Kind::Tree,
        sizes: Vec::new(),
        stand: None,
        leaf,
        prefixes: Vec::new(),
        role: Role::Any,
        palms: false,
        max_crown: edge_crown(grown),
    };
    tags.iter().any(|(model, t)| {
        t.species.starts_with(name)
            && (flags.cap >= 3 || t.size <= flags.cap)
            && eligible(climate, t, &spec, flags, Keep(2))
            && crown_fits(crowns, model, spec.max_crown)
    })
}

/// Whether the species with the prefix `name` has a tree model of the climate (and of the leaf type, when one is
/// given) by the tags alone, as [`has_model`] asks for a tree of the forest away from water: what the forest floor
/// takes for the species of a stand.
pub(in crate::vegetation) fn has_tree_model(
    climate: Climate,
    tags: &BTreeMap<String, TreeTags>,
    name: &str,
    leaf: Option<Leaf>,
) -> bool {
    let flags = Flags {
        snowy: false,
        wet: false,
        cap: 3,
        demote: false,
    };
    has_model(
        climate,
        tags,
        &BTreeMap::new(),
        name,
        leaf,
        flags,
        Grown::Forest,
    )
}

/// The species of the trees of a band and their shares, as a stand draws from them: the names in lower case, those
/// without a share left out.
pub(in crate::vegetation) fn band_species(band: &Band) -> Vec<(String, f64)> {
    let mut species = band_prefixes(&band.trees);
    species.retain(|(_, s)| s.is_finite() && *s > 0.0);
    species
}

/// The weights of the species in the stand (design 9.9): of the band's `species` and the species OpenStreetMap names
/// (`named`), those that `has` says have a model. The choice of a tree and the forest floor both ask this.
pub(in crate::vegetation) fn stand_weights(
    stand: &crate::vegetation::stands::Stand,
    species: &[(String, f64)],
    named: &[String],
    has: impl Fn(&str) -> bool,
) -> Vec<(String, f64)> {
    let list: Vec<(String, f64)> = species.iter().filter(|(n, _)| has(n)).cloned().collect();
    let named: Vec<String> = named.iter().filter(|n| has(n)).cloned().collect();
    stand.weights(&list, &named)
}

/// The crown limit of a kind of tree: only an edge tree has one.
fn edge_crown(grown: Grown) -> Option<f64> {
    (grown == Grown::Edge).then_some(EDGE_CROWN_MAX_M)
}

/// The spec of a tree of one species in a stand of this age: the sizes follow the age, the forest wants forest
/// models, a tree group solitary ones, and the edge solitary ones of sizes 1 and 2 with a small crown.
fn species_spec(name: &str, grown: Grown, age: Age, leaf: Option<Leaf>) -> Spec {
    Spec {
        kind: Kind::Tree,
        sizes: if grown == Grown::Edge {
            EDGE_TREE_SIZES.to_vec()
        } else {
            age.sizes().to_vec()
        },
        stand: Some(if grown == Grown::Forest {
            Stand::Forest
        } else {
            Stand::Solitary
        }),
        leaf,
        prefixes: vec![(name.to_owned(), 1.0)],
        role: Role::Any,
        palms: false,
        max_crown: edge_crown(grown),
    }
}

struct Ctx<'a> {
    input: &'a VegetationInput<'a>,
    cache: Option<&'a ModelCache>,
    band_index: Option<usize>,
    site: super::Site,
    flags: Flags,
    osm_leaf: Option<Leaf>,
    /// The place lies in a dense stand of the forest (design 9.6).
    stand: bool,
    /// The only limit on the size of a tree here is the chance of the size line (250 to 800 m below it): a species
    /// that has no smaller model keeps its big one.
    big_by_chance: bool,
}

impl<'a> Ctx<'a> {
    fn new(
        input: &'a VegetationInput<'a>,
        cache: Option<&'a ModelCache>,
        at: (f64, f64),
    ) -> Ctx<'a> {
        let site = site(input, at);
        let climate = input.project.climate;
        let line = super::size_tree_line(input, site.effective_m);
        // between the limits of the size line a tree of size 3 may stand by a chance of its place
        let big = line.max_size >= 3
            && place_roll(input.project.vegetation.seed, "big_tree", at) < line.big_chance;
        let line_cap = if line.max_size >= 3 && !big {
            2
        } else {
            line.max_size
        };
        let no_big =
            line.max_size >= 3 && (young_growth_only(input, at) || too_steep_for_big(input, at));
        let cap = line_cap.min(if no_big { 2 } else { 3 });
        // (the other profiles have no chance, and their forbidden big trees are cut away)
        let demote = cap == 2
            && line_cap == 2
            && Wander::of(input.project).profile == TreeLineProfile::Alpine;
        Ctx {
            big_by_chance: line.max_size >= 3 && !big && !no_big,
            stand: in_forest_stand(input, site, at),
            input,
            cache,
            band_index: site.band,
            site,
            flags: Flags {
                snowy: climate == Climate::Cold
                    && input.surfaces.at(at.0, at.1) == SurfaceClass::Snow,
                wet: false,
                cap,
                demote,
            },
            osm_leaf: input.forest.osm_leaf(at),
        }
    }

    /// The recipe for a plant of the forest at the place: the stand's when the place lies in a dense stand.
    fn in_stand(&self, recipe: Recipe) -> Recipe {
        if self.stand {
            recipe.in_stand()
        } else {
            recipe
        }
    }

    fn band(&self) -> Option<&'a Band> {
        self.band_index.and_then(|i| self.input.bands.get(i))
    }

    /// The model of a recipe at the place; `at` is the place (to look for water).
    fn recipe(&self, recipe: Recipe, leaf: Option<Leaf>, at: (f64, f64), r: f64) -> Option<String> {
        self.recipe_in(self.band_index, recipe, leaf, at, r)
    }

    /// [`Ctx::recipe`] with the models of the band `band_index` instead of the band of the place.
    fn recipe_in(
        &self,
        band_index: Option<usize>,
        recipe: Recipe,
        leaf: Option<Leaf>,
        at: (f64, f64),
        r: f64,
    ) -> Option<String> {
        let band = band_index.and_then(|i| self.input.bands.get(i));
        let rule = stand_rule(self.input);
        if recipe.is_tree() && recipe != Recipe::DwarfPine && band.is_none_or(|b| !has_trees(b)) {
            // (the dwarf pines stand in the belt's own band)
            // above the tree line, or in a belt of bushes
            return None;
        }
        let matters = match self.cache.and_then(|c| c.wet.get(&recipe)) {
            Some(m) => *m,
            None => wet_matters(self.input, &recipe.spec(band, leaf, rule)),
        };
        let flags = Flags {
            wet: matters && near_wet(self.input, at),
            ..self.flags
        };
        let attempts = if recipe.wants_species() {
            SPECIES_ATTEMPTS
        } else {
            ATTEMPTS.len()
        };
        ATTEMPTS.iter().take(attempts).find_map(|&keep| {
            if keep.0 == 0 && !flags.snowy {
                // the same as the next attempt
                return None;
            }
            let k = key(recipe, band_index, leaf, flags, keep);
            let table = match self.cache.and_then(|c| c.tables.get(&k)) {
                Some(cell) => cell.get_or_init(|| {
                    Table::build(self.input, &recipe.spec(band, leaf, rule), flags, keep)
                }),
                None => {
                    return Table::build(self.input, &recipe.spec(band, leaf, rule), flags, keep)
                        .pick(r);
                }
            };
            table.pick(r)
        })
    }

    /// The first `attempts` attempts for a wish for one species.
    fn species(&self, recipe: Recipe, name: String, at: (f64, f64), r: f64) -> Option<String> {
        let mut spec = recipe.spec(self.band(), None, stand_rule(self.input));
        spec.palms = false;
        spec.prefixes = vec![(name, 1.0)];
        let flags = Flags {
            wet: self.input.project.climate == Climate::Dry && near_wet(self.input, at),
            ..self.flags
        };
        let pick = |flags: Flags| {
            ATTEMPTS
                .iter()
                .take(SPECIES_ATTEMPTS)
                .find_map(|&keep| Table::build(self.input, &spec, flags, keep).pick(r))
        };
        pick(flags).or_else(|| self.big_by_chance.then(|| pick(uncut(flags))).flatten())
    }
}

impl Ctx<'_> {
    /// Whether one of the species `names` can be planted here: it has a model of the leaf type, whatever its size. A
    /// name without one (`Abies alba`) counts as no name, as it does for the planting.
    fn any_usable(&self, names: &[String], leaf: Option<Leaf>, grown: Grown) -> bool {
        names
            .iter()
            .any(|name| self.has(name, leaf, uncut(self.flags), grown))
    }

    /// Whether the species `name` has a model here (see [`has_model`]).
    fn has(&self, name: &str, leaf: Option<Leaf>, flags: Flags, grown: Grown) -> bool {
        let cached = self.cache.and_then(|c| {
            let n = *c.names.get(name)?;
            c.has
                .get(&(n, grown.code(), leaf_code(leaf), flags.wet, flags.cap))
                .copied()
        });
        cached.unwrap_or_else(|| {
            let input = self.input;
            has_model(
                input.project.climate,
                input.tags,
                input.crowns,
                name,
                leaf,
                flags,
                grown,
            )
        })
    }

    /// A model of the species `name` for a stand of this age (a tree of the forest, of a group or of the edge).
    fn species_model(
        &self,
        name: &str,
        grown: Grown,
        age: Age,
        leaf: Option<Leaf>,
        flags: Flags,
        r: f64,
    ) -> Option<String> {
        ATTEMPTS.iter().take(SPECIES_ATTEMPTS).find_map(|&keep| {
            if keep.0 == 0 && !flags.snowy {
                return None;
            }
            let build = || {
                Table::build(
                    self.input,
                    &species_spec(name, grown, age, leaf),
                    flags,
                    keep,
                )
            };
            let cell = self.cache.and_then(|c| {
                let n = *c.names.get(name)?;
                c.species.get(&(
                    n,
                    grown.code(),
                    age_code(age),
                    leaf_code(leaf),
                    flags.snowy,
                    flags.wet,
                    cap_code(flags),
                    keep.0,
                ))
            });
            match cell {
                Some(cell) => cell.get_or_init(build).pick(r),
                None => build().pick(r),
            }
        })
    }

    /// A tree of the forest, of a tree group or of the forest edge chosen by the stand of the place (design 9.9): the
    /// species from the stand's weights over the band's trees and the species OpenStreetMap names (those with a model
    /// here), then the size by the stand's age (the edge: sizes 1 and 2 at 50:50, crown radius up to 5 m), then the
    /// model. `None` when no species has a model.
    fn by_stand(&self, grown: Grown, at: (f64, f64), r: f64) -> Option<String> {
        let input = self.input;
        let band = self.band().filter(|b| has_trees(b))?;
        let recipe = grown.recipe();
        let matters = match self.cache.and_then(|c| c.wet.get(&recipe)) {
            Some(m) => *m,
            None => wet_matters(input, &recipe.spec(Some(band), None, stand_rule(input))),
        };
        let flags = Flags {
            wet: matters && near_wet(input, at),
            ..self.flags
        };
        let leaf = self.osm_leaf;
        let stand = stand_for(
            input,
            if grown == Grown::Group {
                "tree_group"
            } else {
                "forest"
            },
            at,
        );
        let mut species = band_species(band);
        if grown == Grown::Group && flags.wet {
            species.extend(DRY_EXTRAS.iter().map(|(p, s)| ((*p).to_owned(), *s)));
        }
        // (the sizes of the edge do not depend on the age: one table for every stand)
        let age = if grown == Grown::Edge {
            Age::Middle
        } else {
            stand.age
        };
        // The species is drawn from the list that the size cap of the place does not cut (earthwork, the tree line),
        // so that a stand keeps its main species where the cap changes; a species with no model that fits the cap
        // falls back to the draw over the species that have one.
        let free = uncut(flags);
        let pick = |flags: Flags, r: f64| -> Option<(String, f64)> {
            let weights = stand_weights(&stand, &species, input.forest.osm_species(at), |n| {
                self.has(n, leaf, flags, grown)
            });
            let numbers: Vec<f64> = weights.iter().map(|(_, w)| *w).collect();
            let (i, r) = pick_index(&numbers, r)?;
            let (name, _) = weights.get(i)?;
            Some((name.clone(), r))
        };
        if flags.cap < 3
            && let Some((name, r2)) = pick(free, r)
        {
            if let Some(model) = self.species_model(&name, grown, age, leaf, flags, r2) {
                return Some(model);
            }
            if self.big_by_chance
                && let Some(model) = self.species_model(&name, grown, age, leaf, free, r2)
            {
                return Some(model);
            }
        }
        let (name, r) = pick(flags, r)?;
        self.species_model(&name, grown, age, leaf, flags, r)
    }

    /// The model of a tree of the forest or of a tree group of a crowned preset: by the stand of the place; in a
    /// dense stand of design 9.6 the recipe of the stand; the old recipe when no species has a model.
    fn grown(&self, group: bool, at: (f64, f64), r: f64) -> Option<String> {
        let recipe = if group {
            Recipe::Group
        } else {
            self.in_stand(Recipe::Forest)
        };
        let grown = if group { Grown::Group } else { Grown::Forest };
        if (group || !self.stand)
            && let Some(model) = self.by_stand(grown, at, r)
        {
            return Some(model);
        }
        self.recipe(recipe, self.osm_leaf, at, r)
    }

    /// A tree of the forest edge (design 9.9) at `at`, `r` in `0..1`. In a dense stand the stand's recipe; else a wild
    /// fruit tree in the lowest band of a temperate map, else a tree of a species of the stand's weights with a crown
    /// of at most 5 m, else the smallest crown there is among the band's trees of the leaf type.
    fn edge_tree(&self, at: (f64, f64), r: f64) -> Option<String> {
        if self.stand {
            return self.recipe(self.in_stand(Recipe::EdgeTree), self.osm_leaf, at, r);
        }
        let (fruit, r) = self.fruit_tree(at, r);
        if fruit.is_some() {
            return fruit;
        }
        self.by_stand(Grown::Edge, at, r)
            .or_else(|| self.smallest_crown(at, r))
    }

    /// A wild fruit tree for the roll `r` (design 9.9) and the roll that is left for the other trees. Only in the
    /// lowest band of a temperate map, and only where that band has broadleaved trees: [`FRUIT_SHARE`] of the edge's
    /// trees, [`FRUIT_SHARE_NEAR`] where settlement ground lies within 300 m real. The settlement is looked for (it
    /// costs) only when the roll could make a fruit tree. Without a fruit model nothing is chosen.
    fn fruit_tree(&self, at: (f64, f64), r: f64) -> (Option<String>, f64) {
        let input = self.input;
        let other = (r * RESPLIT).fract();
        let lowest = self.band_index == Some(0)
            && self.band().is_some_and(|b| b.broadleaved > 0.0)
            && input.project.climate == Climate::Temperate;
        if !lowest || r >= FRUIT_SHARE_NEAR {
            return (None, other);
        }
        if r >= FRUIT_SHARE && !near_settlement(input, at) {
            return (None, other);
        }
        let share = if r < FRUIT_SHARE {
            FRUIT_SHARE
        } else {
            FRUIT_SHARE_NEAR
        };
        let cap = self.flags.cap;
        let owned;
        let cell = self.cache.and_then(|c| c.fruit.get(&cap));
        let models: &[String] = if let Some(cell) = cell {
            cell.get_or_init(|| fruit_models(input, cap))
        } else {
            owned = fruit_models(input, cap);
            &owned
        };
        if models.is_empty() {
            return (None, other);
        }
        (
            models.get(index_below(r / share, models.len())).cloned(),
            other,
        )
    }

    /// The edge tree of last resort: of the band's trees that have a model here (the leaf type of the area, the
    /// climate and the size cap of the place), the one with the smallest crown (an unknown radius counts as the
    /// largest; of equal ones `r` picks).
    fn smallest_crown(&self, at: (f64, f64), r: f64) -> Option<String> {
        let input = self.input;
        let band_index = self.band_index?;
        let band = self.band().filter(|b| has_trees(b))?;
        let matters = match self.cache.and_then(|c| c.wet.get(&Recipe::EdgeTree)) {
            Some(m) => *m,
            None => wet_matters(
                input,
                &Recipe::EdgeTree.spec(Some(band), None, stand_rule(input)),
            ),
        };
        let flags = Flags {
            wet: matters && near_wet(input, at),
            ..self.flags
        };
        let owned;
        let cell = self.cache.and_then(|c| {
            c.smallest
                .get(&(band_index, leaf_code(self.osm_leaf), flags.wet, flags.cap))
        });
        let best: &[String] = if let Some(cell) = cell {
            cell.get_or_init(|| smallest_models(input, band, self.osm_leaf, flags))
        } else {
            owned = smallest_models(input, band, self.osm_leaf, flags);
            &owned
        };
        best.get(index_below(r, best.len())).cloned()
    }
}

/// The wild fruit trees of the edge (design 9.9) for a place whose size cap is `cap`: models of `malus`, `pyrus` and
/// `prunus` marked `fruit`, without a variant, of the climate, with a crown of at most [`EDGE_CROWN_MAX_M`], in the
/// order of the tag file.
fn fruit_models(input: &VegetationInput<'_>, cap: u8) -> Vec<String> {
    input
        .tags
        .iter()
        .filter(|(name, t)| {
            t.kind == Kind::Tree
                && t.fruit
                && t.variant.is_none()
                && t.climate.contains(&input.project.climate)
                && t.size <= cap
                && FRUIT_SPECIES.iter().any(|p| t.species.starts_with(p))
                && crown_fits(input.crowns, name, Some(EDGE_CROWN_MAX_M))
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// The models of the edge tree of last resort: of the band's trees that have a model at a place with `flags` and the
/// leaf type `leaf`, those with the smallest crown (an unknown radius counts as the largest).
fn smallest_models(
    input: &VegetationInput<'_>,
    band: &Band,
    leaf: Option<Leaf>,
    flags: Flags,
) -> Vec<String> {
    let names: Vec<String> = band_prefixes(&band.trees)
        .into_iter()
        .filter(|(_, s)| s.is_finite() && *s > 0.0)
        .map(|(n, _)| n)
        .collect();
    let spec = Spec {
        kind: Kind::Tree,
        sizes: Vec::new(),
        stand: None,
        leaf,
        prefixes: Vec::new(),
        role: Role::Any,
        palms: false,
        max_crown: None,
    };
    let size = |c: f64| if c.is_nan() { f64::INFINITY } else { c };
    let mut best: Vec<String> = Vec::new();
    let mut least = f64::INFINITY;
    for (name, t) in input.tags {
        if !names.iter().any(|n| t.species.starts_with(n.as_str()))
            || t.size > flags.cap
            || !eligible(input.project.climate, t, &spec, flags, Keep(2))
        {
            continue;
        }
        let c = size(crown_of(input.crowns, name));
        match c.total_cmp(&least) {
            std::cmp::Ordering::Less => {
                least = c;
                best.clear();
                best.push(name.clone());
            }
            std::cmp::Ordering::Equal => best.push(name.clone()),
            std::cmp::Ordering::Greater => {}
        }
    }
    best
}

/// Splits the roll that chose among a few cases into an independent roll for the next choice: the fraction of a
/// large multiple (a roll below 0.2 is spread over `0..1` again).
const RESPLIT: f64 = 1_000_003.0;

/// Rule 6 of design 9.4 (young growth against full forest on earthwork) is open with the maintainer. For now
/// trees of size 1 and 2 only stand where the build moved the ground by [`YOUNG_ONLY_FROM_M`] or more. To let
/// full-grown trees stand there, make this return `false`.
fn young_growth_only(input: &VegetationInput<'_>, at: (f64, f64)) -> bool {
    input.earth.moved_m(at) >= YOUNG_ONLY_FROM_M
}

/// No tree of size 3 stands on steeper ground than this (degrees, mountain forest design 3).
const BIG_TREE_MAX_SLOPE_DEG: f32 = 45.0;

/// Whether the ground at `at` is too steep for a tree of size 3.
fn too_steep_for_big(input: &VegetationInput<'_>, at: (f64, f64)) -> bool {
    input.heightmap.sample(at.0, at.1).slope_deg() > BIG_TREE_MAX_SLOPE_DEG
}

/// The 8 directions of a ring probe: along the axes and the diagonals.
fn ring_directions() -> [(f64, f64); 8] {
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    [
        (1.0, 0.0),
        (diagonal, diagonal),
        (0.0, 1.0),
        (-diagonal, diagonal),
        (-1.0, 0.0),
        (-diagonal, -diagonal),
        (0.0, -1.0),
        (diagonal, -diagonal),
    ]
}

/// Whether `hit` is true at `at` or at a point of the rings of the given radii around it (8 directions each).
fn ring_probe(at: (f64, f64), radii: &[f64], hit: impl Fn((f64, f64)) -> bool) -> bool {
    hit(at)
        || radii.iter().any(|&d| {
            ring_directions()
                .iter()
                .any(|(dx, dy)| hit((at.0 + dx * d, at.1 + dy * d)))
        })
}

/// Whether water or settlement ground lies within [`WET_REACH_M`] of `at`: the nearest shape that is kept free is
/// a water bank, or ground of the settlement or water bed class lies at the place or on a ring of 100 and 200 m
/// around it.
fn near_wet(input: &VegetationInput<'_>, at: (f64, f64)) -> bool {
    if matches!(
        input.mask.nearest(at, WET_REACH_M),
        Some((KeepKind::WaterBank, _))
    ) {
        return true;
    }
    ring_probe(at, &[WET_REACH_M / 2.0, WET_REACH_M], |p| {
        matches!(
            input.surfaces.at(p.0, p.1),
            SurfaceClass::Settlement | SurfaceClass::WaterBed
        )
    })
}

/// Whether ground of the settlement class lies at `at` or on the rings of 100, 200 and 300 m real around it
/// (design 9.9: [`FRUIT_NEAR_REAL_M`]; the radii are map metres times the horizontal scale).
fn near_settlement(input: &VegetationInput<'_>, at: (f64, f64)) -> bool {
    let h = horizontal(&input.project.scale);
    let step = FRUIT_NEAR_REAL_M / 3.0 * h;
    ring_probe(at, &[step, 2.0 * step, 3.0 * step], |p| {
        input.surfaces.at(p.0, p.1) == SurfaceClass::Settlement
    })
}

/// The model for a candidate of `preset` at `at`; see [`super::choose_model`]. With a `cache` the lists of candidate
/// models are made once per combination; the result is the same without.
pub(super) fn choose(
    input: &VegetationInput<'_>,
    cache: Option<&ModelCache>,
    preset: &FillPreset,
    at: (f64, f64),
    r: f64,
) -> Option<String> {
    if !preset.models.is_empty() {
        return weighted(&preset.models, r);
    }
    let (base, suffix) = preset
        .id
        .split_once('/')
        .unwrap_or((preset.id.as_str(), ""));
    let ctx = Ctx::new(input, cache, at);
    let leaf = ctx.osm_leaf;
    let model = match base {
        "forest" if preset.crowns => ctx.grown(false, at, r),
        "forest" => ctx.recipe(ctx.in_stand(Recipe::Forest), leaf, at, r),
        "undergrowth" => ctx.recipe(ctx.in_stand(Recipe::Undergrowth), leaf, at, r),
        "forest_edge" => {
            // outside the shifted outline only bushes; from it the share of the bushes falls from 0.9 to 0.3 over 15 m
            let inside = zone(input, at).real_m;
            let bushes = if inside < 0.0 {
                1.0
            } else {
                EDGE_BUSH_NEAR
                    - (EDGE_BUSH_NEAR - EDGE_BUSH_FAR) * (inside / EDGE_BUSH_FALL_REAL_M).min(1.0)
            };
            if r < bushes {
                ctx.recipe(ctx.in_stand(Recipe::EdgeBush), leaf, at, r / bushes)
            } else {
                ctx.edge_tree(at, (r - bushes) / (1.0 - bushes))
            }
        }
        "scrub" if r < SCRUB_TREE_SHARE => {
            ctx.recipe(Recipe::ScrubTree, None, at, r / SCRUB_TREE_SHARE)
        }
        "scrub" => {
            let r = (r - SCRUB_TREE_SHARE) / (1.0 - SCRUB_TREE_SHARE);
            scrub_bush(&ctx, at, r)
        }
        "corridor_scrub" => scrub_bush(&ctx, at, r),
        "tree_group" if preset.crowns => ctx.grown(true, at, r),
        "tree_group" => ctx.recipe(Recipe::Group, leaf, at, r),
        "park" => ctx.recipe(Recipe::Park, None, at, r),
        "single_tree" | "tree_row" => single_or_row(&ctx, base, suffix, at, r),
        "hedge" => ctx.recipe(Recipe::Hedge, None, at, r),
        "vineyard" => ctx.recipe(Recipe::Vineyard, None, at, r),
        "orchard" => ctx.recipe(Recipe::Orchard, None, at, r),
        "riparian" => ctx.recipe(Recipe::Riparian, None, at, r),
        "dwarf_pine" => dwarf_pine(&ctx, preset, at, r),
        _ => None,
    };
    let edge = base == "forest_edge";
    // (only a mapped tree or row names a species after the `/`: the belt's fills name their kind there)
    let tagged = if matches!(base, "single_tree" | "tree_row") {
        parse_suffix(suffix)
    } else {
        (Vec::new(), None)
    };
    model.map(|model| pine_high(&ctx, &tagged, edge, at, model))
}

/// Pine high, spruce low (measured density design 10): on a temperate map with the alpine profile and the default
/// bands, a needleleaved tree in the last [`PINE_FROM_REAL_M`] below the size line becomes a pine
/// ([`DWARF_PINE_SPECIES`]) of its size, stand and variant, with a chance that rises evenly from 0 to
/// [`PINE_AT_LINE`] at the line. A species that OpenStreetMap names, for the forest area or the tree itself (`tagged`:
/// the names and the leaf type of a mapped tree or row), wins where it can be planted, and a model without a pine of
/// its kind stays.
fn pine_high(
    ctx: &Ctx<'_>,
    tagged: &(Vec<String>, Option<Leaf>),
    edge: bool,
    at: (f64, f64),
    model: String,
) -> String {
    let input = ctx.input;
    let project = input.project;
    if project.climate != Climate::Temperate
        || Wander::of(project).profile != TreeLineProfile::Alpine
        || !project.vegetation.bands.is_empty()
    {
        return model;
    }
    let below = super::below_size_line_m(input, ctx.site.effective_m);
    let chance = PINE_AT_LINE * ((PINE_FROM_REAL_M - below) / PINE_FROM_REAL_M).clamp(0.0, 1.0);
    let seed = project.vegetation.seed;
    let grown = if edge { Grown::Edge } else { Grown::Forest };
    if place_roll(seed, "pine", at) >= chance
        || ctx.any_usable(&tagged.0, tagged.1.or(ctx.osm_leaf), grown)
        || ctx.any_usable(input.forest.osm_species(at), ctx.osm_leaf, grown)
    {
        return model;
    }
    let Some(own) = input.tags.get(&model.to_lowercase()).filter(|t| {
        t.kind == Kind::Tree && t.leaf == Leaf::Needleleaved && !t.species.starts_with("pinus")
    }) else {
        return model;
    };
    let pines: Vec<&String> = input
        .tags
        .iter()
        .filter(|(name, t)| {
            t.kind == Kind::Tree
                && t.species == DWARF_PINE_SPECIES
                && t.size == own.size
                && t.stand == own.stand
                && t.variant == own.variant
                && t.climate.contains(&project.climate)
                && (!edge || crown_fits(input.crowns, name, Some(EDGE_CROWN_MAX_M)))
        })
        .map(|(name, _)| name)
        .collect();
    let picked = pines.get(index_below(
        place_roll(seed, "pine_model", at),
        pines.len().max(1),
    ));
    picked.map_or(model, |name| (*name).clone())
}

/// A bush of scrub (design 9.7), by the altitude band at the place: none above the last band; in a belt of bushes the
/// belt's plants (without the trees of the Kampfzone); in a band with trees the scrub bushes in the share of the band's
/// broadleaved trees and otherwise the band's own bushes (or the small models of its trees).
fn scrub_bush(ctx: &Ctx<'_>, at: (f64, f64), r: f64) -> Option<String> {
    let band = ctx.band()?;
    if is_belt(band) {
        return belt_plant(ctx, false, false, at, r);
    }
    let broadleaved = band.broadleaved.clamp(0.0, 1.0);
    if r < broadleaved {
        ctx.recipe(Recipe::ScrubBush, None, at, r / broadleaved)
    } else {
        ctx.recipe(
            Recipe::DwarfBush,
            None,
            at,
            (r - broadleaved) / (1.0 - broadleaved),
        )
    }
}

/// A single tree: the species of its tags if the tag file has one, else its leaf type, else the band. A tree row:
/// the leaf type of the row, else broadleaved.
fn single_or_row(
    ctx: &Ctx<'_>,
    base: &str,
    suffix: &str,
    at: (f64, f64),
    r: f64,
) -> Option<String> {
    let (species, leaf) = parse_suffix(suffix);
    let row = base == "tree_row";
    let recipe = if row { Recipe::Row } else { Recipe::Single };
    let leaf = leaf.or(if row {
        Some(Leaf::Broadleaved)
    } else {
        ctx.osm_leaf
    });
    // no band: above the tree line; a belt of bushes: no tree either, except in its Kampfzone (a species of the tags
    // does not make a tree grow where the bands let none)
    let band = ctx.band()?;
    if !has_trees(band) && !in_kampfzone(ctx.input, ctx.site) {
        return None;
    }
    for name in species {
        if let Some(model) = ctx.species(recipe, name, at, r) {
            return Some(model);
        }
    }
    ctx.recipe(recipe, leaf, at, r)
}

/// A plant of the dwarf-pine belt: a low conifer bush of the belt's band, among them small pines (design 9.6); in the
/// Kampfzone, outside the patches a small tree of the last band with trees, and inside a few of them too. A closed
/// `thicket` counts as a patch. A belt with plants of its own ([`belt::belt_plants`]) has those instead of the bushes and
/// the small pines.
fn dwarf_pine(ctx: &Ctx<'_>, preset: &FillPreset, at: (f64, f64), r: f64) -> Option<String> {
    if preset.id == KAMPF_TREE_PRESET {
        // the single trees of the Kampfzone: there the patches are not the only ground without them
        let band = ctx.band_index.filter(|_| ctx.band().is_some_and(is_belt))?;
        return ctx.recipe_in(band.checked_sub(1), Recipe::DwarfTree, None, at, r);
    }
    belt_plant(ctx, preset.id == THICKET_PRESET, true, at, r)
}

/// [`dwarf_pine`]; without `kampf_trees` the plants of the belt's Kampfzone are the same bushes and pines as higher up
/// (the scrub of the belt has no trees of the band below).
fn belt_plant(
    ctx: &Ctx<'_>,
    thicket: bool,
    kampf_trees: bool,
    at: (f64, f64),
    r: f64,
) -> Option<String> {
    if ctx.input.mountain.is_some()
        && !ctx.band().is_some_and(is_belt)
        && let Some(belt) = ctx.input.bands.iter().rposition(is_belt)
    {
        // mountain pine below the belt, on drawn scrub and between the last trees, and above it
        return match belt::belt_plants(ctx.input) {
            Some(plants) => Some(belt::belt_model(ctx.input, plants, ctx.site, at)),
            None => ctx.recipe_in(Some(belt), Recipe::DwarfBush, None, at, r),
        };
    }
    let band = ctx.band_index?;
    let data = Wander::of(ctx.input.project).profile.data();
    let bush = |r: f64| ctx.recipe(Recipe::DwarfBush, None, at, r);
    let tree = |r: f64| ctx.recipe_in(band.checked_sub(1), Recipe::DwarfTree, None, at, r);
    let kampf = kampf_trees && in_kampfzone(ctx.input, ctx.site);
    if kampf && !thicket && !in_patch(ctx.input, at, ctx.site.effective_m) {
        return tree(r);
    }
    // inside a patch: the single trees of the Kampfzone, then the small pines, the bushes
    let r = if kampf {
        if r < KAMPF_TREE_SHARE {
            return tree(r / KAMPF_TREE_SHARE);
        }
        (r - KAMPF_TREE_SHARE) / (1.0 - KAMPF_TREE_SHARE)
    } else {
        r
    };
    if ctx.band().is_some_and(is_belt)
        && let Some(plants) = belt::belt_plants(ctx.input)
    {
        return Some(belt::belt_model(ctx.input, plants, ctx.site, at));
    }
    let pines = data.small_pine_share;
    if r < pines {
        let r = r / pines;
        return ctx
            .recipe(Recipe::DwarfPine, None, at, r)
            .or_else(|| bush(r));
    }
    bush((r - pines) / (1.0 - pines))
}
