// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The game's pole and tower models and the points where their wires hang, measured on the official maps and, for
//! the tower, in the game (design 3.1, 5.2).

use super::LineClass;

/// The axis of a model along which its line runs; the arms lie along the other one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineAxis {
    /// The model's x axis.
    X,
    /// The model's z axis.
    Z,
}

/// Where one conductor hangs on a pole, relative to the model's centre (x, up, z).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Attachment {
    /// The row of the conductor: the wires of a span join the same rows of both poles.
    pub row: u8,
    /// For a span that leaves towards the positive side of the line axis.
    pub front: [f64; 3],
    /// For a span that leaves towards the negative side.
    pub back: [f64; 3],
}

/// A point that is the same for both sides.
const fn both(point: [f64; 3]) -> Attachment {
    Attachment {
        row: 0,
        front: point,
        back: point,
    }
}

/// An arm end of the tower at height `up` and `across` the line: the wire ends at the insulator, on the side the
/// span leaves to.
const fn insulator(row: u8, up: f64, across: f64) -> Attachment {
    Attachment {
        row,
        front: [0.73, up, across],
        back: [-0.70, up, across],
    }
}

/// A pole model of the game and the points its conductors hang from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoleModel {
    /// The game path of the model, lower case, with `\`.
    pub path: &'static str,
    /// Half the height of the model, in metres (the model's centre is at this height).
    pub half_height_m: f64,
    /// Half the width of the model's base, in metres: what a pole keeps free of roads and the like.
    pub half_base_m: f64,
    /// Half the measured bounding box of the model, in metres (x, up, z; the lower arm of the joint widens the z of
    /// a pole). A build checks the installed model against it.
    pub half_box_m: [f64; 3],
    /// The axis along which the line runs through the pole.
    pub line_axis: LineAxis,
    /// The conductors of a through or end line.
    pub main: &'static [Attachment],
    /// Joint only: the conductors of the through line on the +x side, from -z to +z; the -x side is mirrored in x.
    pub lower: Option<[[f64; 3]; 3]>,
}

/// The three-wire pole of a straight line.
pub const WOOD5: PoleModel = PoleModel {
    path: "dz\\structures_bliss\\industrial\\power\\power_pole_wood5.p3d",
    half_height_m: 4.61,
    half_base_m: 0.20,
    half_box_m: [1.505, 4.61, 0.197],
    line_axis: LineAxis::Z,
    main: &[
        both([-1.38, 4.594, 0.09]),
        both([0.02, 4.594, 0.09]),
        both([1.42, 4.594, 0.09]),
    ],
    lower: None,
};

/// The three-wire pole at the end of a line.
pub const WOOD5_END: PoleModel = PoleModel {
    path: "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_end.p3d",
    half_height_m: 4.61,
    half_base_m: 0.63,
    half_box_m: [1.505, 4.61, 0.634],
    line_axis: LineAxis::Z,
    main: &[
        both([-1.38, 4.594, 0.45]),
        both([0.02, 4.594, 0.45]),
        both([1.42, 4.594, 0.45]),
    ],
    lower: None,
};

/// The joint of three lines: the through line on the lower arm, the branch on the upper one.
pub const WOOD5_J: PoleModel = PoleModel {
    path: "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_j.p3d",
    half_height_m: 4.61,
    half_base_m: 0.63,
    half_box_m: [1.506, 4.61, 1.226],
    line_axis: LineAxis::Z,
    main: &[
        both([-1.40, 4.594, 0.09]),
        both([0.0, 4.594, 0.09]),
        both([1.40, 4.594, 0.09]),
    ],
    lower: Some([
        [0.38, 2.804, -1.10],
        [0.38, 2.804, 0.0],
        [0.38, 2.804, 1.10],
    ]),
};

/// The taller pole, for a line that needs more height.
pub const WOOD4_A: PoleModel = PoleModel {
    path: "dz\\structures_bliss\\industrial\\power\\power_pole_wood4_a.p3d",
    half_height_m: 5.46,
    half_base_m: 0.20,
    half_box_m: [1.52, 5.46, 0.203],
    line_axis: LineAxis::Z,
    main: &[
        both([-0.40, 5.314, 0.144]),
        both([0.417, 5.427, 0.144]),
        both([1.238, 5.313, 0.144]),
    ],
    lower: None,
};

/// The tower of a high voltage line: three arms to each side and the earth wire at the tip.
pub const HV_TOWER: PoleModel = PoleModel {
    path: "dz\\structures\\industrial\\power\\power_hv_tower.p3d",
    half_height_m: 9.32,
    half_base_m: 1.0,
    half_box_m: [0.845, 9.32, 2.761],
    line_axis: LineAxis::X,
    main: &[
        insulator(0, 2.95, 2.16),
        insulator(1, 4.86, 2.51),
        insulator(2, 6.61, 2.01),
        insulator(0, 2.95, -2.12),
        insulator(1, 4.86, -2.52),
        insulator(2, 6.61, -1.98),
        Attachment {
            row: 3,
            front: [0.013, 9.30, 0.0],
            back: [0.013, 9.30, 0.0],
        },
    ],
    lower: None,
};

/// Every pole model of the table.
pub const MODELS: [&PoleModel; 5] = [&WOOD5, &WOOD5_END, &WOOD5_J, &WOOD4_A, &HV_TOWER];

impl PoleModel {
    /// Whether the model has the conductors of a line of `class`.
    pub(super) fn carries(&self, class: LineClass) -> bool {
        self.main.len()
            == match class {
                LineClass::Minor => WOOD5.main.len(),
                LineClass::High => HV_TOWER.main.len(),
            }
    }
}

/// The table entry for a game path. The path may use `/` or `\` and any letter case; `None` for a model that is not in
/// the table.
#[must_use]
pub fn pole_model(path: &str) -> Option<&'static PoleModel> {
    let key = path.replace('/', "\\");
    MODELS
        .iter()
        .copied()
        .find(|m| m.path.eq_ignore_ascii_case(&key))
}
