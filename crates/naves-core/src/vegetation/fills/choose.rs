// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which model stands at a place (design 5.4, 9).
//!
//! A preset says what it wants (a kind, size classes with weights, a stand, a leaf type, species prefixes with
//! shares); the tag file says what exists. When nothing exists the wish is relaxed step by step, in this order:
//! the winter variants of the snow, the stand (the dry climate has solitary trees only), the size classes, the
//! species prefixes and last the leaf type. A prefix that has no model is skipped and the others keep their
//! proportions.

use crate::climate::Climate;
use crate::fill::{FillPreset, weighted};
use crate::surface::SurfaceClass;
use crate::surround::{KeepKind, YOUNG_ONLY_FROM_M};
use crate::vegetation::bands::{Band, band_at};
use crate::vegetation::tags::{Kind, Leaf, Stand, TreeTags, Variant};

use super::VegetationInput;

/// Palms, figs and oleander grow only this close to water or settlement ground in a dry climate (map metres).
const WET_REACH_M: f64 = 200.0;
/// Species prefixes of the models that need water or settlement ground in a dry climate.
const NEEDS_WATER: [&str; 3] = ["phoenix", "ficus", "nerium"];
/// What the dry climate adds to the trees of a band near water and settlements.
const DRY_EXTRAS: [(&str, f64); 3] = [("phoenix", 25.0), ("ficus", 15.0), ("nerium", 10.0)];

type Sizes = [(u8, f64)];
const FOREST_SIZES: &Sizes = &[(3, 50.0), (2, 35.0), (1, 15.0)];
const EDGE_TREE_SIZES: &Sizes = &[(2, 50.0), (1, 50.0)];
const BUSH_SIZES: &Sizes = &[(1, 60.0), (2, 40.0)];
const ONE: &Sizes = &[(1, 1.0)];
const BIG: &Sizes = &[(3, 1.0)];
const SOLITARY_SIZES: &Sizes = &[(3, 50.0), (2, 40.0), (1, 10.0)];
const ANY_SIZE: &Sizes = &[(1, 1.0), (2, 1.0), (3, 1.0)];
const YOUNG_SIZES: &Sizes = &[(2, 60.0), (1, 40.0)];

/// Share of the objects of the forest edge that are bushes.
const EDGE_BUSH_SHARE: f64 = 0.6;
/// Share of the objects of scrub that are small trees: one tree per 400 m2 among 25 objects per 400 m2.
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

struct Ctx<'a> {
    input: &'a VegetationInput<'a>,
    band: Option<&'a Band>,
    snowy: bool,
    wet: bool,
    young: bool,
    osm_leaf: Option<Leaf>,
}

impl<'a> Ctx<'a> {
    fn new(input: &'a VegetationInput<'a>, at: (f64, f64)) -> Ctx<'a> {
        let scale_h = input.project.scale.height;
        let real = f64::from(input.heightmap.sample(at.0, at.1).height)
            / if scale_h > 0.0 { scale_h } else { 1.0 };
        let climate = input.project.climate;
        Ctx {
            input,
            band: band_at(input.bands, real),
            snowy: climate == Climate::Cold && input.surfaces.at(at.0, at.1) == SurfaceClass::Snow,
            wet: climate == Climate::Dry && near_wet(input, at),
            young: young_growth_only(input, at),
            osm_leaf: input.forest.osm_leaf(at),
        }
    }

    fn band_prefixes(list: &[(String, f64)]) -> Vec<(String, f64)> {
        list.iter()
            .map(|(name, share)| (name.to_ascii_lowercase(), *share))
            .collect()
    }

    fn trees(&self, sizes: &Sizes, stand: Option<Stand>, leaf: Option<Leaf>, palms: bool) -> Spec {
        let prefixes = self
            .band
            .map(|b| Self::band_prefixes(&b.trees))
            .unwrap_or_default();
        Spec {
            kind: Kind::Tree,
            sizes: sizes.to_vec(),
            stand,
            leaf,
            prefixes,
            role: Role::Any,
            palms,
        }
    }

    /// Bushes of the band; a band without bushes gets the small models of its tree species.
    fn bushes(&self, sizes: &Sizes, stand: Option<Stand>, leaf: Option<Leaf>) -> Spec {
        let prefixes = self.band.map_or_else(Vec::new, |b| {
            if b.bushes.is_empty() {
                Self::band_prefixes(&b.trees)
            } else {
                Self::band_prefixes(&b.bushes)
            }
        });
        Spec {
            kind: Kind::Bush,
            sizes: sizes.to_vec(),
            stand,
            leaf,
            prefixes,
            role: Role::Any,
            palms: false,
        }
    }

    fn free(kind: Kind, sizes: &Sizes, stand: Option<Stand>, role: Role) -> Spec {
        Spec {
            kind,
            sizes: sizes.to_vec(),
            stand,
            leaf: None,
            prefixes: Vec::new(),
            role,
            palms: false,
        }
    }

    fn pick(&self, spec: &Spec, attempts: usize, r: f64) -> Option<String> {
        if spec.kind == Kind::Tree && self.band.is_none() {
            // above the tree line
            return None;
        }
        ATTEMPTS
            .iter()
            .take(attempts)
            .find_map(|keep| self.select(spec, *keep, r))
    }

    fn eligible(&self, t: &TreeTags, spec: &Spec, keep: Keep) -> bool {
        let variant_ok = if keep.snow() && self.snowy {
            matches!(t.variant, Some(Variant::Winter | Variant::Frozen))
        } else {
            t.variant.is_none()
        };
        t.kind == spec.kind
            && variant_ok
            && t.climate.contains(&self.input.project.climate)
            && (!keep.stand() || spec.stand.is_none_or(|s| s == t.stand))
            && (!keep.leaf() || spec.leaf.is_none_or(|l| l == t.leaf))
            && match spec.role {
                Role::Any => true,
                Role::Hedge => t.hedge,
                Role::Fruit => t.fruit,
                Role::Riparian => t.riparian,
            }
            && (self.wet
                || self.input.project.climate != Climate::Dry
                || !NEEDS_WATER.iter().any(|p| t.species.starts_with(p)))
    }

    fn select(&self, spec: &Spec, keep: Keep, r: f64) -> Option<String> {
        let mut sizes: Vec<(u8, f64)> = if keep.sizes() {
            spec.sizes.clone()
        } else {
            ANY_SIZE.to_vec()
        };
        if self.young && spec.kind == Kind::Tree {
            sizes.retain(|s| s.0 <= 2);
            if sizes.is_empty() {
                sizes = YOUNG_SIZES.to_vec();
            }
        }
        let mut prefixes: Vec<(String, f64)> = if keep.prefixes() {
            spec.prefixes.clone()
        } else {
            Vec::new()
        };
        if self.wet && spec.palms && !prefixes.is_empty() {
            prefixes.extend(DRY_EXTRAS.iter().map(|(p, s)| ((*p).to_owned(), *s)));
        }
        let groups_n = prefixes.len().max(1);
        // models[size][group]
        let mut models: Vec<Vec<Vec<&str>>> = vec![vec![Vec::new(); groups_n]; sizes.len()];
        for (name, t) in self.input.tags {
            if !self.eligible(t, spec, keep) {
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
                cell.push(name.as_str());
            }
        }
        let size_weights: Vec<f64> = sizes
            .iter()
            .zip(&models)
            .map(|(s, row)| {
                if row.iter().any(|g| !g.is_empty()) {
                    s.1
                } else {
                    0.0
                }
            })
            .collect();
        let (si, r) = pick_index(&size_weights, r)?;
        let row = models.get(si)?;
        let group_weights: Vec<f64> = row
            .iter()
            .enumerate()
            .map(|(g, ms)| {
                if ms.is_empty() {
                    0.0
                } else if prefixes.is_empty() {
                    1.0
                } else {
                    prefixes.get(g).map_or(0.0, |p| p.1)
                }
            })
            .collect();
        let (gi, r) = pick_index(&group_weights, r)?;
        let list = row.get(gi)?;
        list.get(index_below(r, list.len()))
            .map(|m| (*m).to_owned())
    }
}

/// Rule 6 of design 9.4 (young growth against full forest on earthwork) is open with the maintainer. For now
/// trees of size 1 and 2 only stand where the build moved the ground by [`YOUNG_ONLY_FROM_M`] or more. To let
/// full-grown trees stand there, make this return `false`.
fn young_growth_only(input: &VegetationInput<'_>, at: (f64, f64)) -> bool {
    input.earth.moved_m(at) >= YOUNG_ONLY_FROM_M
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
    let wet = |p: (f64, f64)| {
        matches!(
            input.surfaces.at(p.0, p.1),
            SurfaceClass::Settlement | SurfaceClass::WaterBed
        )
    };
    if wet(at) {
        return true;
    }
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    [WET_REACH_M / 2.0, WET_REACH_M].iter().any(|&d| {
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
        .iter()
        .any(|(dx, dy)| wet((at.0 + dx * d, at.1 + dy * d)))
    })
}

/// The model for a candidate of `preset` at `at`; see [`super::choose_model`].
pub(super) fn choose(
    input: &VegetationInput<'_>,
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
    let ctx = Ctx::new(input, at);
    let all = ATTEMPTS.len();
    match base {
        "forest" => ctx.pick(
            &ctx.trees(FOREST_SIZES, Some(Stand::Forest), ctx.osm_leaf, false),
            all,
            r,
        ),
        "undergrowth" => ctx.pick(&ctx.bushes(ONE, Some(Stand::Forest), ctx.osm_leaf), all, r),
        "forest_edge" => {
            if r < EDGE_BUSH_SHARE {
                ctx.pick(
                    &ctx.bushes(ONE, None, ctx.osm_leaf),
                    all,
                    r / EDGE_BUSH_SHARE,
                )
            } else {
                let tree = ctx.trees(EDGE_TREE_SIZES, Some(Stand::Solitary), ctx.osm_leaf, false);
                ctx.pick(&tree, all, (r - EDGE_BUSH_SHARE) / (1.0 - EDGE_BUSH_SHARE))
            }
        }
        "scrub" | "corridor_scrub" => {
            if base == "scrub" && r < SCRUB_TREE_SHARE {
                let tree = Ctx::free(
                    Kind::Tree,
                    EDGE_TREE_SIZES,
                    Some(Stand::Solitary),
                    Role::Any,
                );
                ctx.pick(&tree, all, r / SCRUB_TREE_SHARE)
            } else {
                let r = if base == "scrub" {
                    (r - SCRUB_TREE_SHARE) / (1.0 - SCRUB_TREE_SHARE)
                } else {
                    r
                };
                let bush = Ctx::free(Kind::Bush, BUSH_SIZES, Some(Stand::Solitary), Role::Any);
                ctx.pick(&bush, all, r)
            }
        }
        "tree_group" => ctx.pick(
            &ctx.trees(SOLITARY_SIZES, Some(Stand::Solitary), ctx.osm_leaf, true),
            all,
            r,
        ),
        "park" => ctx.pick(
            &ctx.trees(
                SOLITARY_SIZES,
                Some(Stand::Solitary),
                Some(Leaf::Broadleaved),
                true,
            ),
            all,
            r,
        ),
        "single_tree" | "tree_row" => single_or_row(&ctx, base, suffix, r),
        "hedge" => ctx.pick(
            &Ctx::free(Kind::Bush, BUSH_SIZES, None, Role::Hedge),
            all,
            r,
        ),
        "vineyard" => ctx.pick(
            &Ctx::free(Kind::Bush, ONE, Some(Stand::Solitary), Role::Any),
            all,
            r,
        ),
        "orchard" => ctx.pick(&Ctx::free(Kind::Tree, ANY_SIZE, None, Role::Fruit), all, r),
        "riparian" => ctx.pick(
            &Ctx::free(Kind::Tree, ANY_SIZE, None, Role::Riparian),
            all,
            r,
        ),
        _ => None,
    }
}

/// A single tree: the species of its tags if the tag file has one, else its leaf type, else the band. A tree row:
/// the leaf type of the row, else broadleaved.
fn single_or_row(ctx: &Ctx<'_>, base: &str, suffix: &str, r: f64) -> Option<String> {
    let (species, leaf) = parse_suffix(suffix);
    let row = base == "tree_row";
    let sizes = if row { SOLITARY_SIZES } else { BIG };
    let leaf = leaf.or(if row {
        Some(Leaf::Broadleaved)
    } else {
        ctx.osm_leaf
    });
    for name in species {
        let mut spec = ctx.trees(sizes, Some(Stand::Solitary), None, false);
        spec.prefixes = vec![(name, 1.0)];
        if let Some(model) = ctx.pick(&spec, SPECIES_ATTEMPTS, r) {
            return Some(model);
        }
    }
    ctx.pick(
        &ctx.trees(sizes, Some(Stand::Solitary), leaf, true),
        ATTEMPTS.len(),
        r,
    )
}
