// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// What the boxes and the models of a scene share: the uniforms of the frame, the marks of an instance and the way
// from a point on the map to the eye. Included before `objects.wgsl` and before `models.wgsl`.

struct Globals {
    view_proj: mat4x4<f32>,
    // The eye in two parts: its f32 value and what that leaves of the f64 one.
    eye_hi: vec4<f32>,
    eye_lo: vec4<f32>,
    // xyz: unit vector towards the sun, w: ambient light.
    sun: vec4<f32>,
    // x, y: size of the picture in pixels, z: pixels per point.
    screen: vec4<f32>,
    // How a road is compared with the ground: x: metres higher than it is, y: the least share of its distance, z: how much
    // coarser the ground is drawn per metre of distance, w: metres higher per vertex of the ground that is left out.
    road: vec4<f32>,
    // One colour per kind: road, bridge, building, plant, prop, unknown.
    kinds: array<vec4<f32>, 6>,
    edge: vec4<f32>,
    selected: vec4<f32>,
    hovered: vec4<f32>,
    marker: vec4<f32>,
    marker_edge: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;

// The marks of an instance, in the bits of its mark.
const SELECTED: u32 = 1u;
const HOVERED: u32 = 2u;
const HIDDEN: u32 = 4u;
// The model of the object stands in its place: the box is not drawn, except for the lines of a marked one.
const MODEL: u32 = 8u;
// The matrix of the instance mirrors: its triangles turn the other way round.
const MIRRORED: u32 = 0x100u;

// A point of the map relative to the eye, in two parts: the f32 of the point loses half a millimetre 8 km out, and the
// rest of the f64 position of the eye would be lost with it.
fn from_eye(at: vec3<f32>) -> vec3<f32> {
    return (at - globals.eye_hi.xyz) - globals.eye_lo.xyz;
}
