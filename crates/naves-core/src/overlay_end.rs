// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The end of a road that stops under another road where the two meet without a junction piece (the overlay rule,
//! `docs/research/2026-11-10-road-alignment.md` §9.2 and §11.6).
//!
//! Such an end is a square cut across the road's own heading. It is hidden when both of its corners lie at least
//! [`END_REACH_M`] inside the other road's edge, measured to the other road's centre line as it runs (so a road
//! that bends at the crossing counts as it bends). [`exposure`] says how far an end misses that.
//!
//! The end is cut at the depth that shows least. [`best_line_depth`] sweeps the depths on the road's own line first
//! (cheap, without fitting anything); the end of a part is then fitted at that depth and at the depths next to it,
//! and the fit whose end shows least wins ([`fit_depths`] gives the order). Plenty of depths hide an end, so of the
//! depths that show the same the one nearest [`default_depth`] wins: an end that the default depth already hides is
//! left where it is, and the search only moves an end that shows there. The coarse [`candidate_depths`] are always
//! among the depths tried, so the search never leaves an end worse than the fixed order it replaces.
//!
//! An end that the surface has a cap for (`*_6konec`) ends with it instead ([`CapShape`]). The cap continues the road
//! under the other one and its alpha fades it out, so it is placed by a line a fixed distance along it, the line at
//! which its road is still visible ([`cap_visible_m`]) or, for a cap that fades out over its whole length, its fully
//! faded edge ([`CapAnchor`]). That line goes into the band of the road above ([`CapShape::anchor_reach`]), its opaque
//! part may lie on that road (it continues the road, it is not a square edge) and its fully faded end stops at that
//! road's far edge ([`cap_fits`]). A cap whose line does not reach the road above leaves a gap ([`cap_short`]).

use std::cmp::Ordering;

use crate::catalog::{Family, RoadLook};
use crate::lot::segment_distance;
use crate::roadfit::Pose;

/// How far inside the other road's edge both corners of an end have to lie: the edges of the road models slope
/// down to the ground, and an end at the nominal edge shows its cut face.
pub const END_REACH_M: f64 = 1.0;

/// The default depth of an end: this far inside the other road's edge (but see [`default_depth`]).
pub const SIDE_OVERLAP_M: f64 = 2.0;

/// The end of a road under another one is at least this far from the crossing, along its own line.
pub const MIN_UNDER_M: f64 = 0.1;

/// The steps in which the depth of an end is tried (see [`candidate_depths`]).
pub const DEPTH_STEP_M: f64 = 0.5;

/// The steps in which the depths on the road's own line are swept before anything is fitted
/// (see [`best_line_depth`]).
pub const FINE_DEPTH_STEP_M: f64 = 0.1;

/// The steps in which the depths either side of the best one are tried with a fit (see [`fit_depths`]).
pub const RETRY_DEPTH_STEP_M: f64 = 0.25;

/// How far either side of the best depth a fit is tried (see [`fit_depths`]). Task 0 measured how far the end of a
/// fit lands from the cut it was fitted to: p50 1.14 m, p90 2.32 m, so this reaches past nine fits in ten.
pub const RETRY_DEPTH_REACH_M: f64 = 3.0;

/// Two depths nearer than this are the same depth (see [`fit_depths`]).
const SAME_DEPTH_M: f64 = 0.05;

/// The most depths [`fit_depths`] names, so that the fits one end costs stay bounded: two fits per depth, a free
/// one and one closed onto the cut, so at most 30 fits an end.
pub const MAX_FIT_DEPTHS: usize = 15;

/// No road is half as wide as this, nor is a part that ends under one longer along its own line: a `max_depth`
/// above it is cut down to it, so that a nonsensical bound cannot make a search sweep for ever.
const MAX_SEARCH_DEPTH_M: f64 = 100.0;

/// An end that shows by more than this is reported.
pub const SHOWS_TOLERATED_M: f64 = 0.1;

/// Where the maps put the faded edge of an end cap, as a share of the half width of the road it lies on: a study of
/// the official maps has the centre of the faded edge a median 2.1 m past the near edge, which is 0.45 of the half
/// width from the centre line (Livonia ends every one of its 540 road ends on another road with its cap, and 97 % of
/// them lie past the near edge; see `docs/research/2026-11-10-road-alignment.md` §11.6). The caps that fade out over
/// their whole length keep this place ([`CapAnchor::Faded`]).
pub const CAP_FADE_SHARE: f64 = 0.45;

/// How far inside the near edge of the road above the visible line of an asphalt or city cap goes where the two
/// surfaces look different, in metres. Deeper than that, the half-faded part of the cap lies across the middle of that
/// road and reads as a hard line across it (game check of sites 2 and 4, 2026-12-19); this deep, the cap's opaque part
/// still reaches that road, so no gap opens, and only its nearly transparent part lies over it. Where the two surfaces
/// look alike the cap goes to the middle of that road instead ([`surfaces_look_alike`]).
pub const CAP_VISIBLE_INSIDE_M: f64 = 0.5;

/// The least distance of the visible line of a cap that goes deep, under a road of a surface like its own, from the
/// centre line of that road, in metres: the middle of the band inside that road's edge is nearer only for a road of
/// less than 2 m of half width.
pub const CAP_MIN_REACH_M: f64 = 0.5;

/// The largest difference in colour (CIE76 ΔE of the textures' mean colours, [`surface_lab`]) at which two road
/// surfaces count as looking alike. City and asphalt 1 differ by 0.2 and blend seamlessly where one ends deep on the
/// other (sites 1 and 12); city and asphalt 3 differ by 4.0, and the same depth shows a hard line (sites 2 and 4).
pub const SURFACES_ALIKE_DE: f64 = 2.0;

/// The mean colour of the road texture of `family`, in CIE L\*a\*b\* (D65).
///
/// Measured 2026-12-19 from `structures_roads.pbo` of a DayZ 1.30 install: the texture of the straight 25 m piece of
/// each family (`asf1_dashedline_ca`, `asf2_dashedline_ca`, `asf3_clear_ca`, `city_dashedline_ca`, `grav_dirt_ca`,
/// `mud_gravel_ca`), its largest mipmap averaged over the middle half across the road and weighted by its alpha.
/// Numbers in the code for the reason given at [`cap_visible_m`].
#[must_use]
pub fn surface_lab(family: Family) -> [f64; 3] {
    match family {
        Family::Asf1 => [30.9, 0.6, 4.3],
        Family::Asf2 => [27.5, 0.4, 3.9],
        Family::Asf3 => [33.2, 1.2, 7.6],
        Family::City => [30.8, 0.6, 4.5],
        Family::Grav => [26.9, 2.5, 13.0],
        // a railway has no end cap and never ends under a road; the ballast is taken for the dirt track here, and so
        // is a water piece, which has no end cap either
        Family::Mud | Family::Rail | Family::RailSmall | Family::Water => [26.9, 1.1, 14.1],
    }
}

/// [`surface_lab`] of the grey 7 m road ([`RoadLook::Grey`]): `asf3_sakhal_ca` of `structures_sakhal.pbo`, measured in
/// the same way on 2026-12-25. It is much lighter than every other surface, so only a grey road looks like it.
pub const GREY_SURFACE_LAB: [f64; 3] = [48.6, -0.5, 3.4];

/// The mean colour of a road of `family` that looks like `look`.
fn look_lab(family: Family, look: RoadLook) -> [f64; 3] {
    match (family, look) {
        (Family::Asf3, RoadLook::Grey) => GREY_SURFACE_LAB,
        _ => surface_lab(family),
    }
}

/// Whether the surfaces of `a` and `b` look alike: their mean colours ([`surface_lab`]) differ by no more than
/// [`SURFACES_ALIKE_DE`]. Over a surface like its own the half-faded part of a cap does not show, so the cap can go
/// deep and the join reads as one road; over a different one it shows as a line and the cap stays near the edge.
#[must_use]
pub fn surfaces_look_alike(a: Family, b: Family) -> bool {
    labs_alike(surface_lab(a), surface_lab(b))
}

/// Whether two mean colours differ by no more than [`SURFACES_ALIKE_DE`].
fn labs_alike(a: [f64; 3], b: [f64; 3]) -> bool {
    let delta_e = a
        .iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt();
    delta_e <= SURFACES_ALIKE_DE
}

/// How far the fully faded end of a cap may go past the far edge of the road it ends under, in metres: the cap's
/// alpha is 0 there, so that much of its tail lying beside that road does not show, and a cap longer than the road is
/// wide could not be placed at all on a grid of [`FINE_DEPTH_STEP_M`] otherwise.
pub const CAP_OVER_TOLERATED_M: f64 = 0.25;

/// How much lying outside the band that a cap may be placed in counts against the place of its anchor point (see
/// [`cap_miss`]).
const CAP_BAND_WEIGHT: f64 = 4.0;

/// The road an end lies under.
#[derive(Debug, Clone, PartialEq)]
pub struct EndUnder {
    /// Its centre line near the crossing, in map metres.
    pub top: Vec<(f64, f64)>,
    /// Its half width.
    pub top_half: f64,
    /// Its surface, where it is known: a cap goes deeper under a road whose surface looks like its own
    /// ([`surfaces_look_alike`]).
    pub top_family: Option<Family>,
    /// Which set of pieces that road is laid with.
    pub top_look: RoadLook,
}

/// The default distance of an end from the crossing under a road of half width `top_half`: [`SIDE_OVERLAP_M`]
/// inside its edge, but not nearer to the centre line than half of `top_half`.
#[must_use]
pub fn default_depth(top_half: f64) -> f64 {
    (top_half - SIDE_OVERLAP_M).max(top_half / 2.0)
}

/// The distances from the crossing at which an end under a road of half width `top_half` is tried, in order:
/// [`default_depth`] first, then from [`END_REACH_M`] inside the edge down to [`MIN_UNDER_M`] in steps of
/// [`DEPTH_STEP_M`]. Never empty, no value twice.
#[must_use]
pub fn candidate_depths(top_half: f64) -> Vec<f64> {
    if !top_half.is_finite() || top_half <= 0.0 {
        return vec![MIN_UNDER_M];
    }
    let mut out = vec![default_depth(top_half).max(MIN_UNDER_M)];
    let mut push = |d: f64| {
        if !out.iter().any(|x| (x - d).abs() < 1e-9) {
            out.push(d);
        }
    };
    let mut d = (top_half - END_REACH_M).max(MIN_UNDER_M);
    while d > MIN_UNDER_M + 1e-9 {
        push(d);
        d -= DEPTH_STEP_M;
    }
    push(MIN_UNDER_M);
    out
}

/// Of two candidate ends `(how far it shows, its depth from the crossing)`, the better one: the one that shows
/// less, and of two that show the same, the one whose depth is nearer `target` (the depth the end is placed at when
/// nothing is searched, see [`default_depth`]), the earlier one of two that are equally near.
fn preferred(a: (f64, f64), b: (f64, f64), target: f64) -> (f64, f64) {
    match a.0.total_cmp(&b.0) {
        Ordering::Less => a,
        Ordering::Greater => b,
        Ordering::Equal => {
            if (a.1 - target).abs() <= (b.1 - target).abs() {
                a
            } else {
                b
            }
        }
    }
}

/// The depth in [`MIN_UNDER_M`] to `max_depth` at which an end under the road `under` shows least, and how far it
/// shows there, where `pose_at(depth)` is the end that a cut at `depth` gives.
///
/// The range is swept in steps of [`FINE_DEPTH_STEP_M`], and the coarse [`candidate_depths`] of a road of the same
/// half width are measured too, so that the answer is never worse than the fixed order this replaces. The least
/// [`exposure`] wins; of two depths that show the same — and since plenty of depths hide an end, that is the usual
/// case — the one nearest [`default_depth`] of the road above, kept within the range searched, wins: an end the
/// default depth already hides keeps it, and among other depths that hide an end the nearest the default wins. The
/// whole range is swept, because where the road above bends at the crossing the exposure is not monotone in the
/// depth. `None` for a `max_depth` that is not a finite number at or above [`MIN_UNDER_M`], where there is nothing
/// to search.
#[must_use]
pub fn best_line_depth(
    max_depth: f64,
    lower_half: f64,
    under: &EndUnder,
    pose_at: impl Fn(f64) -> Pose,
) -> Option<(f64, f64)> {
    let most = max_depth.min(MAX_SEARCH_DEPTH_M);
    if !max_depth.is_finite() || most < MIN_UNDER_M {
        return None;
    }
    let default = default_depth(under.top_half);
    let target = if default.is_finite() {
        default.clamp(MIN_UNDER_M, most)
    } else {
        MIN_UNDER_M
    };
    // (how far it shows, the depth), starting from an end nothing can hide less than
    let mut best = (f64::INFINITY, MIN_UNDER_M);
    let mut depth = MIN_UNDER_M;
    loop {
        best = preferred(
            best,
            (exposure(pose_at(depth), lower_half, under), depth),
            target,
        );
        if depth >= most - 1e-9 {
            break;
        }
        depth = (depth + FINE_DEPTH_STEP_M).min(most);
    }
    for coarse in candidate_depths(under.top_half) {
        if coarse > most + 1e-9 {
            continue;
        }
        best = preferred(
            best,
            (exposure(pose_at(coarse), lower_half, under), coarse),
            target,
        );
    }
    Some((best.1, best.0))
}

/// The depths at which the end of a part under the road `under` is tried with a fit, in the order to try them:
/// `best` (the depth [`best_line_depth`] found) first, then the coarse [`candidate_depths`] the search replaces
/// (so that a fit can never come out worse than the fixed order did), then the depths nearest to `best` in steps of
/// [`RETRY_DEPTH_STEP_M`] up to [`RETRY_DEPTH_REACH_M`] away. Depths nearer than 0.05 m to one already listed are
/// left out, as are depths outside [`MIN_UNDER_M`] to `max_depth`; a `max_depth` that is not a finite number keeps
/// only [`MIN_UNDER_M`]. At most [`MAX_FIT_DEPTHS`] depths, so that one end costs a bounded number of fits.
#[must_use]
pub fn fit_depths(best: f64, max_depth: f64, under: &EndUnder) -> Vec<f64> {
    let most = if max_depth.is_finite() {
        max_depth.min(MAX_SEARCH_DEPTH_M)
    } else {
        MIN_UNDER_M
    };
    let mut out: Vec<f64> = Vec::new();
    let mut push = |d: f64| {
        if d.is_finite()
            && (MIN_UNDER_M - 1e-9..=most + 1e-9).contains(&d)
            && !out.iter().any(|x| (x - d).abs() < SAME_DEPTH_M)
        {
            out.push(d);
        }
    };
    push(best);
    for coarse in candidate_depths(under.top_half) {
        push(coarse);
    }
    let mut away = RETRY_DEPTH_STEP_M;
    while away <= RETRY_DEPTH_REACH_M + 1e-9 {
        push(best - away);
        push(best + away);
        away += RETRY_DEPTH_STEP_M;
    }
    out.truncate(MAX_FIT_DEPTHS);
    out
}

/// The distance of `p` from the polyline `line`, or `None` for a line of fewer than two points.
fn distance_to(p: (f64, f64), line: &[(f64, f64)]) -> Option<f64> {
    line.windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(segment_distance(p, *a, *b)),
            _ => None,
        })
        .min_by(f64::total_cmp)
}

/// How far the square end `end` of a road of half width `lower_half` shows beyond the band in which it is hidden
/// under the road `under`: the larger of the two corners' distances past `max(top_half − END_REACH_M,
/// top_half / 2)` from the other road's centre line, 0 when both lie within it. Infinite for input that is not
/// finite and for a centre line of fewer than two points.
#[must_use]
pub fn exposure(end: Pose, lower_half: f64, under: &EndUnder) -> f64 {
    let finite = [end.x, end.y, end.heading, lower_half, under.top_half]
        .iter()
        .all(|v| v.is_finite());
    if !finite || under.top.len() < 2 {
        return f64::INFINITY;
    }
    let limit = (under.top_half - END_REACH_M).max(under.top_half / 2.0);
    let (nx, ny) = (end.heading.cos(), -end.heading.sin());
    let mut worst = 0.0_f64;
    for side in [1.0, -1.0] {
        let corner = (
            end.x + side * lower_half * nx,
            end.y + side * lower_half * ny,
        );
        match distance_to(corner, &under.top) {
            Some(d) if d.is_finite() => worst = worst.max(d - limit),
            _ => return f64::INFINITY,
        }
    }
    worst
}

/// The most a square end of a road of half width `lower_half` that lies under the road `under` can show:
/// `top_half + lower_half`. An end that shows more does not lie under that road at all.
#[must_use]
pub fn exposure_cap(lower_half: f64, under: &EndUnder) -> f64 {
    under.top_half + lower_half
}

/// How far the centre of the end `end` lies from the edge of the road `under`, on whichever side: its centre
/// line's distance less `top_half`, never negative. The ends this is used for lie on the near side of the road
/// (the line they follow is cut short of it), so it is how far they stop short. Infinite for input that is not finite and for a centre line of fewer than two points.
#[must_use]
pub fn shortfall(end: Pose, under: &EndUnder) -> f64 {
    if !(end.x.is_finite() && end.y.is_finite() && under.top_half.is_finite()) {
        return f64::INFINITY;
    }
    match distance_to((end.x, end.y), &under.top) {
        Some(d) if d.is_finite() => (d - under.top_half).max(0.0),
        _ => f64::INFINITY,
    }
}

/// The angle in degrees, 0 to 90, between the heading of `end` and the segment of the other road's centre line
/// nearest to it. 0 for a centre line of fewer than two points.
#[must_use]
pub fn meeting_angle_deg(end: Pose, under: &EndUnder) -> f64 {
    let p = (end.x, end.y);
    let nearest = under
        .top
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((segment_distance(p, *a, *b), *a, *b)),
            _ => None,
        })
        .min_by(|x, y| x.0.total_cmp(&y.0));
    let Some((_, a, b)) = nearest else {
        return 0.0;
    };
    let along = (b.0 - a.0).atan2(b.1 - a.1);
    let diff = (end.heading - along).rem_euclid(std::f64::consts::PI);
    let deg = diff.to_degrees();
    if deg > 90.0 { 180.0 - deg } else { deg }
}

/// How far from the centre line of a road of half width `top_half` the fully faded edge of a cap of a dirt or gravel
/// road goes: [`CAP_FADE_SHARE`] of it, never past the centre line and never past the near edge. 0 for a half width
/// that is not a positive number.
#[must_use]
pub fn cap_fade_reach(top_half: f64) -> f64 {
    let reach = CAP_FADE_SHARE * top_half;
    if reach.is_finite() && top_half > 0.0 {
        reach.clamp(0.0, top_half)
    } else {
        0.0
    }
}

/// What places a cap under the road it ends on: a line across the cap, a fixed distance along it from its opaque
/// edge, which goes to a place on the road above. Which line that is depends on how the cap fades out, which differs
/// between the surfaces (`docs/research/2026-11-10-road-alignment.md` §11.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapAnchor {
    /// The line at which the cap's road is still visible, where its alpha has fallen to half ([`cap_visible_m`]).
    /// An asphalt or city cap turns transparent early along itself, so a cap placed by its fully faded edge leaves
    /// the road's visible end well short of the road it ends on and grass shows between them.
    Visible,
    /// The cap's fully faded edge ([`CAP_FADE_SHARE`] of the road above's half width from its centre line). A dirt or
    /// gravel cap fades out over its whole length; placed by its faded edge, as the maps have it, it reads right.
    Faded,
}

/// What places the caps of `family` ([`CapAnchor`]): the visible line for the asphalt and city surfaces, the fully
/// faded edge for the dirt and gravel ones.
#[must_use]
pub fn cap_anchor(family: Family) -> CapAnchor {
    match family {
        Family::Asf1 | Family::Asf2 | Family::Asf3 | Family::City => CapAnchor::Visible,
        // a railway and a water piece have no end cap (`Catalog::cap` is `None` for them), so this is never asked
        Family::Grav | Family::Mud | Family::Rail | Family::RailSmall | Family::Water => {
            CapAnchor::Faded
        }
    }
}

/// How far along the caps of `family` their road is still visible, in metres from the cap's opaque edge: the distance
/// at which the alpha of the cap's texture, averaged across the road's width, falls below half of the alpha of the
/// family's straight piece (its `_ca` texture, an even plateau along the road).
///
/// Measured 2026-12-19 from `structures_roads.pbo` of a DayZ 1.30 install: the largest mipmap of each cap's texture
/// (`asf1_konec_ca`, `asf2_dashedline_kr_ca`, `asf3_kr_ca`, `city_kr_ca`, `grav_dirt_konec_ca`,
/// `mud_gravel_konec_ca`, all DXT5) decoded to its alpha, sampled over the UVs of the visual LOD of the
/// `*_6konec.p3d` model, 25 columns across the road every 0.05 m along it (±0.05 m). The road's own alpha is 0.83,
/// 0.85, 0.81, 0.92, 0.80 and 0.53 there (of full); a cap's alpha begins to fall between 0.9 and 2.1 m along it and is
/// down to a tenth of the road's between 2.4 and 4.1 m, which is what the maintainer saw in the game: an asphalt or
/// city road visibly stops before the road it ends on, a dirt or gravel one fades onto it. They are numbers in the
/// code because Náves decodes no PAA texture and no model UVs while it builds the catalog (`naves_formats::paa` only
/// completes what `img2paa` writes for terrain images), and six constants do not pay for that reader.
#[must_use]
pub fn cap_visible_m(family: Family) -> f64 {
    match family {
        Family::Asf1 => 3.39,
        Family::Asf2 => 2.30,
        Family::Asf3 => 1.96,
        Family::City => 1.97,
        Family::Grav => 3.75,
        Family::Mud => 3.18,
        // a railway and a water piece have no end cap: nothing of one is visible
        Family::Rail | Family::RailSmall | Family::Water => 0.0,
    }
}

/// [`cap_visible_m`] of the grey cap of the 7 m road (`asf3sakhal_6konec`). It fades out later than the brown one, in
/// a ragged shape: measured in the same way on 2026-12-25 from `structures_sakhal.pbo` (`asf3_sakhal_konec_ca` against
/// `asf3_sakhal_ca`), its alpha begins to fall at 2.8 m and is down to a tenth of the road's at 5.3 m.
pub const GREY_CAP_VISIBLE_M: f64 = 3.89;

/// What an end cap is as far as its place under another road goes: its length from the opaque edge to the fully faded
/// one, how far along it its road is still visible, and which of the two places it ([`CapAnchor`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CapShape {
    /// Its length, from its opaque edge to its fully faded one, in metres.
    pub len: f64,
    /// How far along it from its opaque edge its road is still visible, in metres ([`cap_visible_m`]).
    pub visible_m: f64,
    /// What places it ([`cap_anchor`]).
    pub by: CapAnchor,
    /// The surface it belongs to.
    pub family: Family,
    /// Which set of pieces of that surface.
    pub look: RoadLook,
}

impl CapShape {
    /// The cap of `family`, `len` metres from its opaque edge to its fully faded one.
    #[must_use]
    pub fn of(family: Family, len: f64) -> CapShape {
        CapShape {
            len,
            visible_m: cap_visible_m(family),
            by: cap_anchor(family),
            family,
            look: RoadLook::Own,
        }
    }

    /// The cap `model` of `family`, `len` metres long: the grey cap of the 7 m road stays visible for longer
    /// ([`GREY_CAP_VISIBLE_M`]) and has another colour than the brown one.
    #[must_use]
    pub fn of_model(family: Family, model: &str, len: f64) -> CapShape {
        let own = CapShape::of(family, len);
        if family == Family::Asf3 && RoadLook::of_model(model) == RoadLook::Grey {
            CapShape {
                visible_m: GREY_CAP_VISIBLE_M,
                look: RoadLook::Grey,
                ..own
            }
        } else {
            own
        }
    }

    /// How far along the cap, from its opaque edge, the line that places it lies.
    #[must_use]
    pub fn anchor_m(&self) -> f64 {
        match self.by {
            CapAnchor::Visible => self.visible_m,
            CapAnchor::Faded => self.len,
        }
    }

    /// The distances from the centre line of a road of half width `top_half` that the line placing the cap may lie
    /// at, nearest that road first. The farther end is that road's near edge, and the nearer end is where the cap's
    /// fully faded end just reaches that road's far edge, so that its whole length stays on that road. A cap longer
    /// than the road is wide cannot have both, and then the far edge wins.
    #[must_use]
    pub fn anchor_range(&self, top_half: f64) -> (f64, f64) {
        if !top_half.is_finite() || top_half <= 0.0 {
            return (0.0, 0.0);
        }
        // where the cap's fully faded end just reaches the far edge of that road
        let far = (self.len - self.anchor_m() - top_half).max(0.0);
        (far, top_half.max(far))
    }

    /// Where the line placing the cap goes, as a distance from the centre line of a road of half width `top_half`
    /// and surface `top_family`, laid with the pieces of `top_look`: for the visible line the middle of the band inside
    /// that road's edge where the two surfaces look alike ([`cap_deep_reach`]), [`CAP_VISIBLE_INSIDE_M`] inside that
    /// road's near edge otherwise or where that surface is not known ([`cap_visible_reach`]); [`CAP_FADE_SHARE`] of the
    /// half width for the faded edge; kept within [`CapShape::anchor_range`].
    #[must_use]
    pub fn anchor_reach(
        &self,
        top_half: f64,
        top_family: Option<Family>,
        top_look: RoadLook,
    ) -> f64 {
        let (lower, upper) = self.anchor_range(top_half);
        let wanted = match self.by {
            CapAnchor::Visible
                if top_family.is_some_and(|top| {
                    labs_alike(look_lab(self.family, self.look), look_lab(top, top_look))
                }) =>
            {
                cap_deep_reach(top_half)
            }
            CapAnchor::Visible => cap_visible_reach(top_half),
            CapAnchor::Faded => cap_fade_reach(top_half),
        };
        wanted.clamp(lower, upper)
    }
}

/// Where the visible line of a cap goes on a road of half width `top_half` whose surface looks like its own, as a
/// distance from that road's centre line: the middle of the band from [`END_REACH_M`] inside its near edge to its
/// centre line, never nearer that line than [`CAP_MIN_REACH_M`] (unless the band is narrower). 0 for a half width
/// that is not a positive number.
#[must_use]
pub fn cap_deep_reach(top_half: f64) -> f64 {
    if top_half.is_finite() && top_half > 0.0 {
        let limit = (top_half - END_REACH_M).max(0.0);
        (limit / 2.0).max(CAP_MIN_REACH_M.min(limit))
    } else {
        0.0
    }
}

/// Where the visible line of an asphalt or city cap goes on a road of half width `top_half` whose surface looks
/// different, as a distance from that road's centre line: [`CAP_VISIBLE_INSIDE_M`] inside its near edge, never
/// negative. 0 for a half width that is not
/// a positive number.
#[must_use]
pub fn cap_visible_reach(top_half: f64) -> f64 {
    if top_half.is_finite() && top_half > 0.0 {
        (top_half - CAP_VISIBLE_INSIDE_M).max(0.0)
    } else {
        0.0
    }
}

/// Where the point `reach` along a cap lies whose opaque edge is at `join`: `along` is +1 where the cap runs on from
/// the join in the road's direction of travel (the end of a run), -1 where it lies behind it (its start). `reach` is
/// the cap's length for its fully faded edge, less for a line inside it.
#[must_use]
pub fn cap_along(join: Pose, reach: f64, along: f64) -> Pose {
    Pose {
        x: join.x + along * reach * join.heading.sin(),
        y: join.y + along * reach * join.heading.cos(),
        heading: join.heading,
    }
}

/// How far the line `point` of a cap lies short of the near edge of the road `under`, 0 where it reaches it: the
/// gap a driver meets before the road that ends on it. `None` where that cannot be measured.
#[must_use]
pub fn cap_short(point: Pose, under: &EndUnder) -> Option<f64> {
    fade_reach(point, under).map(|reach| (reach - under.top_half).max(0.0))
}

/// How far the faded edge of an end cap at `faded` is from the centre line of the road `under`, or `None` where that
/// cannot be measured.
#[must_use]
pub fn fade_reach(faded: Pose, under: &EndUnder) -> Option<f64> {
    let finite = [faded.x, faded.y, under.top_half]
        .iter()
        .all(|v| v.is_finite());
    if !finite || under.top.len() < 2 {
        return None;
    }
    match distance_to((faded.x, faded.y), &under.top) {
        Some(d) if d.is_finite() => Some(d),
        _ => None,
    }
}

/// The side of the segment `a`-`b` that `p` lies on: the sign of the cross product, 0 on the line itself.
fn side_of(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}

/// How far `p` lies from the centre line of the road `under` on the side the cap's opaque edge `join` lies on,
/// negative where it lies on the other side: the distance the cap reaches into that road, which the faded end uses
/// to tell a cap that stays inside from one that runs out past it.
#[must_use]
fn signed_reach(join: Pose, p: Pose, under: &EndUnder) -> Option<f64> {
    let reach = fade_reach(p, under)?;
    let nearest = under
        .top
        .windows(2)
        .filter_map(|pair| {
            let [a, b] = pair else { return None };
            let d = segment_distance((p.x, p.y), *a, *b);
            d.is_finite().then_some((d, *a, *b))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0));
    let (_, a, b) = nearest?;
    let join_side = side_of((join.x, join.y), a, b);
    let point_side = side_of((p.x, p.y), a, b);
    Some(if join_side * point_side < 0.0 {
        -reach
    } else {
        reach
    })
}

/// Whether a cap `cap` that ends a road under the road `under` with its opaque edge at `join` lies as the caps of
/// its surface are placed well enough to be worth putting there: the line that places it (at
/// [`CapShape::anchor_m`] along it, `along` being +1 for a cap at the end of a run and -1 for one at its start) lies
/// between that road's centre line and [`CapShape::anchor_range`]'s upper bound, so that it is on that road yet not
/// past its centre line, and its whole length stays within that road's band.
#[must_use]
pub fn cap_fits(join: Pose, cap: CapShape, along: f64, under: &EndUnder) -> bool {
    let anchor = cap_along(join, cap.anchor_m(), along);
    let (lower, upper) = cap.anchor_range(under.top_half);
    let lower = lower - CAP_OVER_TOLERATED_M;
    signed_reach(join, anchor, under).is_some_and(|reach| (lower..=upper + 1e-9).contains(&reach))
}

/// How far the cap `cap` that ends a road under the road `under` misses the place it should have, its opaque edge at
/// `join`: the distance of the line that places it ([`CapShape::anchor_m`] along it, `along` as in [`cap_fits`]) from
/// where that line is wanted ([`CapShape::anchor_reach`]), and `CAP_BAND_WEIGHT` times how far it lies outside the
/// band it may lie in ([`CapShape::anchor_range`]).
///
/// Where the two roads meet at a flat angle a 6.25 m cap may not be able to do both, and the band wins: the cap is
/// then placed as near where it belongs as the band allows, and an end that still shows at its last visible bit is
/// what `overlay_end_shows` reports. Infinite for a cap that cannot be measured at all.
#[must_use]
pub fn cap_miss(join: Pose, cap: CapShape, along: f64, under: &EndUnder) -> f64 {
    let anchor = cap_along(join, cap.anchor_m(), along);
    let Some(reach) = signed_reach(join, anchor, under) else {
        return f64::INFINITY;
    };
    let (lower, upper) = cap.anchor_range(under.top_half);
    let lower = lower - CAP_OVER_TOLERATED_M;
    let outside = (reach - upper).max(0.0) + (lower - reach).max(0.0);
    let wanted = cap.anchor_reach(under.top_half, under.top_family, under.top_look);
    (reach - wanted).abs() + CAP_BAND_WEIGHT * outside
}

/// The depth at which the opaque edge of a cap `cap` is cut so that the cap lies nearest where its surface's caps
/// belong ([`cap_miss`]), and how far it misses there: the depths from [`MIN_UNDER_M`] to `max_join` are swept in
/// steps of [`FINE_DEPTH_STEP_M`], `pose_at(depth)` being the pose a cut at that depth gives. The sweep stops where
/// the line, after it was under that road, is more than its half width and the cap's length from it. `None` for a
/// `max_join` that leaves nothing to search.
#[must_use]
pub fn best_cap_depth(
    max_join: f64,
    cap: CapShape,
    along: f64,
    under: &EndUnder,
    pose_at: impl Fn(f64) -> Pose,
) -> Option<(f64, f64)> {
    let most = max_join.min(MAX_SEARCH_DEPTH_M);
    if !max_join.is_finite() || most < MIN_UNDER_M {
        return None;
    }
    let mut best: Option<(f64, f64)> = None;
    let mut depth = MIN_UNDER_M;
    // a road that has left the one above may come back to it (a loop that ends under its own beginning): a cap there
    // would cut off all that lies between
    let left = under.top_half + cap.len;
    let mut was_under = false;
    loop {
        let join = pose_at(depth);
        match distance_to((join.x, join.y), &under.top) {
            Some(d) if d <= left => was_under = true,
            Some(_) if was_under => break,
            _ => {}
        }
        let miss = cap_miss(join, cap, along, under);
        if best.is_none_or(|(before, _)| miss < before) {
            best = Some((miss, depth));
        }
        if depth >= most - 1e-9 {
            break;
        }
        depth = (depth + FINE_DEPTH_STEP_M).min(most);
    }
    best
}
