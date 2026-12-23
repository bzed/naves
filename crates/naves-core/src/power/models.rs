// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The game's pole models and the points where their wires hang, measured on the official maps (design 3.1, 5.2).

/// A pole model of the game and the points its conductors hang from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoleModel {
    /// The game path of the model, lower case, with `\`.
    pub path: &'static str,
    /// Half the height of the model, in metres (the model's centre is at this height).
    pub half_height_m: f64,
    /// Half the width of the model's base, in metres: what a pole keeps free of roads and the like.
    pub half_base_m: f64,
    /// Half the measured bounding box of the model, in metres (x across the crossbar, up, z along the line; the lower
    /// arm of the joint widens z). A build checks the installed model against it.
    pub half_box_m: [f64; 3],
    /// Through or end line: conductors from -x to +x, relative to the model's centre (x, up, z).
    pub main: [[f64; 3]; 3],
    /// Joint only: the conductors of the through line on the +x side, from -z to +z; the -x side is mirrored in x.
    pub lower: Option<[[f64; 3]; 3]>,
}

/// The three-wire pole of a straight line.
pub const WOOD5: PoleModel = PoleModel {
    path: "dz\\structures_bliss\\industrial\\power\\power_pole_wood5.p3d",
    half_height_m: 4.61,
    half_base_m: 0.20,
    half_box_m: [1.505, 4.61, 0.197],
    main: [
        [-1.38, 4.594, 0.09],
        [0.02, 4.594, 0.09],
        [1.42, 4.594, 0.09],
    ],
    lower: None,
};

/// The three-wire pole at the end of a line.
pub const WOOD5_END: PoleModel = PoleModel {
    path: "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_end.p3d",
    half_height_m: 4.61,
    half_base_m: 0.63,
    half_box_m: [1.505, 4.61, 0.634],
    main: [
        [-1.38, 4.594, 0.45],
        [0.02, 4.594, 0.45],
        [1.42, 4.594, 0.45],
    ],
    lower: None,
};

/// The joint of three lines: the through line on the lower arm, the branch on the upper one.
pub const WOOD5_J: PoleModel = PoleModel {
    path: "dz\\structures_bliss\\industrial\\power\\power_pole_wood5_j.p3d",
    half_height_m: 4.61,
    half_base_m: 0.63,
    half_box_m: [1.506, 4.61, 1.226],
    main: [
        [-1.40, 4.594, 0.09],
        [0.0, 4.594, 0.09],
        [1.40, 4.594, 0.09],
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
    main: [
        [-0.40, 5.314, 0.144],
        [0.417, 5.427, 0.144],
        [1.238, 5.313, 0.144],
    ],
    lower: None,
};

/// Every pole model of the table.
pub const MODELS: [&PoleModel; 4] = [&WOOD5, &WOOD5_END, &WOOD5_J, &WOOD4_A];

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
