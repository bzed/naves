// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water models of the game as catalog pieces: what each model is, how wide and how long it is, and where its two
//! ends are.
//!
//! Everything here comes from the measurements of `docs/formats/rail-water-objects.md`, section 6:
//!
//! - **No end points.** No water model carries them: the memory LOD of the rivers, streams and beds holds sound
//!   positions (`sound_waterstream_1`), and a pond or a lake plane has unnamed corner points. The ends are therefore
//!   the bounding box's ends along z, on the centre line across x; a model without a usable box takes its size from
//!   its name (the width and the length of `river_24_24`, the square of `lake_50x50`) or from the set it belongs to
//!   (a long bed is 24 m long, a short one 12 m, both 14 m wide; the arrow is 12 m long and 6 m wide).
//! - **Which models are pieces.** The straights: `river_24_{6,12,24}`, `stream_14_{6,12,24}`, the straight beds
//!   (`streambed_<ground>_long_straight`, `..._short_straight` and the narrow `..._short_arrow`, in the three grounds, the
//!   moss and leaf sets also as `_2`), the stone groups, and the planes (`lake_*`, `pond_*`) as pieces of the size an area is covered with.
//!   Everything else is left out: a curve, a snake and a slanted bed need their exit edge measured, and that
//!   was not done for water (as it was for the rail curves in section 3), so they are not pieces until it is; a `_water`
//!   model is the sheet of water a bed carries as its proxy (section 6, and section 9.5 for what it holds in the game),
//!   not a piece of its own; Livonia's own models (`enoch_*`, its lakes and its river) are shaped for Livonia's terrain
//!   and are never used (spec 5.2, ruling F18); and so is Sakhal's water (`sakhal/addons/water_sakhal.pbo`: its ice
//!   lakes, its sea ice and its springs are shaped for Sakhal's terrain, like Livonia's).
//!
//! The ground of a bed is in its **file name**, not in a folder of its own: `addons/water.pbo` holds
//! `Streambed\streambed_sand_long_straight.p3d`, `streambed_moss_long_straight_2.p3d` and so on, and the only models
//! below `Streambed\Proxy\` are the eight `streambed_<shape>_water.p3d` sheets (the entries of the archive, read in
//! `catalog_rail_water_real`). A bed has no `_water` model of its own: the bed's proxy carries the water.
//!
//! Coordinates are model coordinates: x across, z along the river. A piece's two ports run from its lower-z end to its
//! higher-z end, heading 0 (which is +z). [`WaterPiece::angle_deg`] is 0 for every piece here: a curving one is not a
//! piece (see above).

use naves_formats::odol::OdolModel;
use serde::{Deserialize, Serialize};

use super::{Family, PieceKind, Port, RoadPiece, stem};
use crate::roadfit::Pose;

/// The ground a streambed is drawn in: the set the model belongs to (spec 5.5: sand in the valley, moss in the
/// forest, leaf under broadleaved trees).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BedGround {
    /// `sand`: the bed of a valley.
    Sand,
    /// `moss`: the bed of a forest.
    Moss,
    /// `leaf`: the bed under broadleaved trees.
    Leaf,
}

impl BedGround {
    /// The set of this ground, as the model's file name spells it (`streambed_sand_long_straight`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            BedGround::Sand => "sand",
            BedGround::Moss => "moss",
            BedGround::Leaf => "leaf",
        }
    }

    /// Every ground, in the order of the file names.
    const ALL: [BedGround; 3] = [BedGround::Sand, BedGround::Moss, BedGround::Leaf];
}

/// The shape of a streambed piece. Only the ones whose line runs straight through them are pieces (see the module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BedShape {
    /// `long_straight`: 14 m wide, 24 m along.
    LongStraight,
    /// `short_straight`: 14 m wide, 12 m along.
    ShortStraight,
    /// `short_arrow`: 6 m wide, 12 m along, its corners cut off.
    ShortArrow,
}

impl BedShape {
    /// The name of the shape, as the model's file name has it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            BedShape::LongStraight => "long_straight",
            BedShape::ShortStraight => "short_straight",
            BedShape::ShortArrow => "short_arrow",
        }
    }

    /// The width across and the length along of this shape in metres, for a model whose bounding box cannot be read
    /// (the measurements of the doc, section 6).
    fn size_m(self) -> (f64, f64) {
        match self {
            BedShape::LongStraight => (14.0, 24.0),
            BedShape::ShortStraight => (14.0, 12.0),
            BedShape::ShortArrow => (6.0, 12.0),
        }
    }

    fn of(name: &str) -> Option<BedShape> {
        [
            BedShape::LongStraight,
            BedShape::ShortStraight,
            BedShape::ShortArrow,
        ]
        .into_iter()
        .find(|shape| shape.name() == name)
    }
}

/// What a water model is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum WaterPart {
    /// A river piece (`river_24_*`): 24 m of water across.
    River,
    /// A stream piece (`stream_14_*`): 14 m of water across.
    Stream,
    /// A streambed piece: the ground it is drawn in and the shape that fixes its length. Its sheet of water comes with
    /// it as the model's proxy.
    Streambed {
        /// The set it is drawn in.
        ground: BedGround,
        /// Its shape, which fixes its length.
        shape: BedShape,
    },
    /// A stone group along a bed (`stones_*`).
    Stones,
    /// A flat plane of water (`lake_50x50`, `pond_*`), of the side its name says or of its bounding box.
    Plane {
        /// The side of the square in the model's name, in metres; 0 for a model the map shaped for its place, whose
        /// size is its box ([`WaterPiece::width_m`]).
        size_m: f64,
    },
}

impl WaterPart {
    /// Whether a line is fitted with this part: a river, a stream or a bed. A plane covers an area and a stone group
    /// is laid along a bed; neither is fitted along a line.
    #[must_use]
    pub fn is_line(self) -> bool {
        matches!(
            self,
            WaterPart::River | WaterPart::Stream | WaterPart::Streambed { .. }
        )
    }
}

/// One water model of the catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaterPiece {
    /// Model path, lower case with backslashes.
    pub model: String,
    /// What it is.
    pub part: WaterPart,
    /// The length along the river in metres: the bounding box's extent along z, the length in its name, or the length
    /// of its set.
    pub length_m: f64,
    /// The turn from the first port to the last: 0 for every piece of this catalog (see the module doc).
    pub angle_deg: f64,
    /// The width across in metres: the bounding box's extent along x, the width in its name, or the width of the
    /// side of a plane.
    pub width_m: f64,
    /// Where a line enters and leaves the piece, at the ends of the centre line. Empty for a plane and a stone
    /// group, which are laid over the ground rather than along a line.
    pub ports: Vec<Pose>,
}

/// What the water model `path` (with or without folder and extension) is, `None` for a model the catalog does not use
/// (see the module doc).
#[must_use]
pub fn classify(path: &str) -> Option<WaterPart> {
    let lower = path.replace('/', "\\").to_ascii_lowercase();
    let folders: Vec<&str> = lower.split('\\').collect();
    let name = stem(&lower).to_string();
    // Livonia's own water models are shaped for Livonia's terrain and are not used
    if name.starts_with("enoch_") {
        return None;
    }
    match name.as_str() {
        "river_24_6" | "river_24_12" | "river_24_24" => return Some(WaterPart::River),
        "stream_14_6" | "stream_14_12" | "stream_14_24" => return Some(WaterPart::Stream),
        _ => {}
    }
    if name.starts_with("stones_") {
        return Some(WaterPart::Stones);
    }
    if name.starts_with("lake_") || name.starts_with("pond_") {
        return Some(WaterPart::Plane {
            size_m: square_size(&name),
        });
    }
    // the sheet of water a bed carries is its proxy: it comes with the bed, so it is no piece of its own
    if folders.contains(&"proxy") || name.contains("_water") {
        return None;
    }
    // a streambed: `streambed_<ground>_<shape>`, and `_2` for the second variant of the moss and leaf sets
    let rest = name.strip_prefix("streambed_")?;
    let rest = rest.strip_suffix("_2").unwrap_or(rest);
    let (ground, shape) = BedGround::ALL.into_iter().find_map(|ground| {
        let shape = rest.strip_prefix(ground.name())?.strip_prefix('_')?;
        Some((ground, shape))
    })?;
    Some(WaterPart::Streambed {
        ground,
        shape: BedShape::of(shape)?,
    })
}

/// The side of the square in the name of a plane (`lake_50x50` is 50), 0 if the name holds none.
fn square_size(name: &str) -> f64 {
    name.split('_')
        .find_map(|part| {
            let (across, along) = part.split_once('x')?;
            let (across, along): (f64, f64) = (across.parse().ok()?, along.parse().ok()?);
            (across.is_finite() && across > 0.0 && (across - along).abs() < 0.01).then_some(across)
        })
        .unwrap_or(0.0)
}

/// The width across and the length along of a model from its bounding box, if it can be read.
fn box_size(m: &OdolModel) -> Option<(f64, f64)> {
    let width = f64::from(m.bbox_max[0]) - f64::from(m.bbox_min[0]);
    let length = f64::from(m.bbox_max[2]) - f64::from(m.bbox_min[2]);
    (width.is_finite() && length.is_finite() && width > 0.0 && length > 0.0)
        .then_some((width, length))
}

/// The width across and the length along a model takes from its name or its set, where its bounding box cannot be
/// read.
fn named_size(part: WaterPart, name: &str) -> Option<(f64, f64)> {
    match part {
        WaterPart::River | WaterPart::Stream => {
            // `river_24_6`: the water across, then the length along
            let (head, length) = name.rsplit_once('_')?;
            let (_, width) = head.rsplit_once('_')?;
            let (width, length): (f64, f64) = (width.parse().ok()?, length.parse().ok()?);
            (width > 0.0 && length > 0.0).then_some((width, length))
        }
        WaterPart::Streambed { shape, .. } => Some(shape.size_m()),
        WaterPart::Plane { size_m } => (size_m > 0.0).then_some((size_m, size_m)),
        WaterPart::Stones => None,
    }
}

/// The catalog piece of the water model `m` at `path`, or why it cannot be used (the text starts with the model path).
pub(super) fn piece(m: &OdolModel, path: &str, part: WaterPart) -> Result<WaterPiece, String> {
    let name = stem(path).to_ascii_lowercase();
    let fail = |why: &str| format!("{path}: {why}");
    let (width_m, length_m) = match part {
        // a stone group is no line and has no size of its own
        WaterPart::Stones => (0.0, 0.0),
        _ => box_size(m)
            .or_else(|| named_size(part, &name))
            .ok_or_else(|| fail("it has no usable bounding box and no size in its name"))?,
    };
    let ports = if part.is_line() {
        let across = if box_size(m).is_some() {
            f64::midpoint(f64::from(m.bbox_min[0]), f64::from(m.bbox_max[0]))
        } else {
            0.0
        };
        vec![
            Pose {
                x: across,
                y: -length_m / 2.0,
                heading: 0.0,
            },
            Pose {
                x: across,
                y: length_m / 2.0,
                heading: 0.0,
            },
        ]
    } else {
        Vec::new()
    };
    Ok(WaterPiece {
        model: path.to_string(),
        part,
        length_m,
        angle_deg: 0.0,
        width_m,
        ports,
    })
}

/// The water pieces a line is fitted with, as the fit takes them ([`crate::roadfit::fit_line_with`]): one
/// [`RoadPiece`] per water piece that is a line ([`WaterPart::is_line`]), under [`Family::Water`].
///
/// A plane and a stone group are not in the list: a plane covers an area and a stone group is laid along a bed, so
/// neither is fitted along a line.
#[must_use]
pub fn fit_pieces(pieces: &[WaterPiece]) -> Vec<RoadPiece> {
    let port = |p: &Pose| Port {
        x: p.x,
        z: p.y,
        heading: p.heading,
    };
    pieces
        .iter()
        .filter_map(|piece| {
            if !piece.part.is_line() {
                return None;
            }
            let [first, last] = piece.ports.as_slice() else {
                return None;
            };
            Some(RoadPiece {
                model: piece.model.clone(),
                family: Family::Water,
                kind: PieceKind::Straight,
                width: piece.width_m,
                start: port(first),
                end: port(last),
            })
        })
        .collect()
}
