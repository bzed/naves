// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// The objects as boxes, one instance per box and no vertex buffer: the vertex shader makes the 36 corners of the 12
// triangles. All colours come from the caller and are written as they are.

struct Globals {
    view_proj: mat4x4<f32>,
    // The eye in two parts: its f32 value and what that leaves of the f64 one.
    eye_hi: vec4<f32>,
    eye_lo: vec4<f32>,
    // xyz: unit vector towards the sun, w: ambient light.
    sun: vec4<f32>,
    // x, y: size of the picture in pixels, z: pixels per point.
    screen: vec4<f32>,
    // How a road counts in the depth test: x: metres higher than it is, y: the least share of its distance, z: how much
    // coarser the ground is drawn per metre of distance, w: metres higher per vertex of the ground that is left out.
    road: vec4<f32>,
    // How what stands on the ground counts there: x: times the lift of a road, y: less per metre above the ground, z: how
    // far under the ground that begins.
    standing: vec4<f32>,
    // One colour per kind: road, bridge, building, plant, prop, unknown.
    kinds: array<vec4<f32>, 6>,
    edge: vec4<f32>,
    selected: vec4<f32>,
    hovered: vec4<f32>,
    marker: vec4<f32>,
    marker_edge: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;

const KIND_ROAD: u32 = 0u;
const KIND_MASK: u32 = 0xffu;
// The matrix of the instance mirrors: its triangles turn the other way round.
const MIRRORED: u32 = 0x100u;
// `over_ground` says how the box stands on the ground.
const ON_GROUND: u32 = 0x200u;
const SELECTED: u32 = 1u;
const HOVERED: u32 = 2u;
const HIDDEN: u32 = 4u;

// The strength of the lines along the edges of a box that is not marked.
const EDGE_ALPHA: f32 = 0.65;
// The marker over an unknown model: half its height, its rim and its gap to the box, in points.
const MARKER_HALF: f32 = 9.0;
const MARKER_RIM: f32 = 2.5;
const MARKER_GAP: f32 = 3.0;

struct BoxIn {
    @builtin(vertex_index) vertex: u32,
    // The lowest corner of the box on the map, in metres.
    @location(0) origin: vec3<f32>,
    @location(1) flags: u32,
    // Its sides along model x, y and z, on the map.
    @location(2) side_x: vec3<f32>,
    @location(3) side_y: vec3<f32>,
    @location(4) side_z: vec3<f32>,
    // Metres added to the height at each upright edge.
    @location(5) lift: vec4<f32>,
    @location(6) marks: u32,
    // How a rigid box stands on the ground: x, y: metres the ground rises per metre to the east and north, z: metres from
    // the ground under its middle to its highest corner. Only with ON_GROUND.
    @location(7) over_ground: vec3<f32>,
}

struct BoxOut {
    @builtin(position) @invariant clip: vec4<f32>,
    // Where on the face, 0 to 1 in both directions.
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) normal: vec3<f32>,
    @location(2) @interpolate(flat) flags: u32,
    @location(3) @interpolate(flat) marks: u32,
    // Metres over the plane of the ground under the box.
    @location(4) high: f32,
    // The same of the eye, and how much a road there counts as higher; 0 for what never does.
    @location(5) @interpolate(flat) eye_high: f32,
    @location(6) @interpolate(flat) lift: f32,
}

// The corners of the faces, counter-clockwise seen from outside in model space. Corners 0 to 3 are the bottom, at the
// upright edges (min x, min z), (max x, min z), (max x, max z), (min x, max z); 4 to 7 are above them.
fn face_corner(face: u32, i: u32) -> u32 {
    var faces = array<vec4<u32>, 6>(
        vec4<u32>(0u, 1u, 2u, 3u),
        vec4<u32>(4u, 7u, 6u, 5u),
        vec4<u32>(0u, 4u, 5u, 1u),
        vec4<u32>(1u, 5u, 6u, 2u),
        vec4<u32>(2u, 6u, 7u, 3u),
        vec4<u32>(3u, 7u, 4u, 0u),
    );
    return faces[face][i];
}

fn from_eye(at: vec3<f32>) -> vec3<f32> {
    return (at - globals.eye_hi.xyz) - globals.eye_lo.xyz;
}

fn corner_at(in: BoxIn, base: vec3<f32>, corner: u32) -> vec3<f32> {
    let edge = corner & 3u;
    var at = base + vec3<f32>(0.0, 0.0, in.lift[edge]);
    if edge == 1u || edge == 2u {
        at += in.side_x;
    }
    if edge >= 2u {
        at += in.side_z;
    }
    if corner >= 4u {
        at += in.side_y;
    }
    return at;
}

// How many metres higher than it is a road part at `p0` counts in the depth test.
fn road_lift(p0: vec3<f32>) -> f32 {
    // the level of detail of the ground there, see `Terrain::coarsening`
    let coarse = clamp(ceil(log2(length(p0) * globals.road.z)), 0.0, 4.0);
    var lift = globals.road.x;
    if coarse > 0.0 {
        lift = max(lift, globals.road.w * exp2(coarse));
    }
    return lift;
}

// How much of its distance a road face counts as in the depth test. The ground bulges over the parts, which are flat between
// their corners, so the face is compared as if it lay `lift` higher: `p0` is a corner of it and `normal` its unit normal.
// The view ray meets the plane of the higher face at the same share of the distance everywhere on it. `ModelBox::order` in
// objects.rs picks by the same rule.
fn raised_share(p0: vec3<f32>, normal: vec3<f32>, lift: f32) -> f32 {
    return share_of(-dot(normal, p0), lift * max(normal.z, 0.0));
}

// The share of the way to a plane at which the view ray meets the one `lift` over it, with the eye `above` the first.
fn share_of(above: f32, lift: f32) -> f32 {
    // nothing moves before the near plane
    return min(max(max(1.0 - lift / above, globals.road.y), 1.0 / above), 1.0);
}

// What is added to the clip depth, which is a + b / w with b in the last column, for a point that counts as at `share` of
// its distance: this over w.
fn nearer(share: f32) -> f32 {
    return globals.view_proj[3].z * (1.0 / share - 1.0);
}

@vertex
fn vs_box(in: BoxIn) -> BoxOut {
    let face = in.vertex / 6u;
    let half = (in.vertex % 6u) / 3u;
    let i = in.vertex % 3u;
    // a face is the triangles 0 1 2 and 0 2 3 of its corners
    let picks = vec3<u32>(0u, 1u + half, 2u + half);
    let base = from_eye(in.origin);
    let p0 = corner_at(in, base, face_corner(face, picks.x));
    let p1 = corner_at(in, base, face_corner(face, picks.y));
    let p2 = corner_at(in, base, face_corner(face, picks.z));
    var normal = cross(p1 - p0, p2 - p0);
    if (in.flags & MIRRORED) != 0u {
        normal = -normal;
    }
    var out: BoxOut;
    out.flags = in.flags;
    out.marks = in.marks;
    if dot(normal, p0) >= 0.0 || (in.marks & HIDDEN) != 0u {
        // seen from behind, without an area or hidden: outside the view
        out.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
        out.uv = vec2<f32>(0.0, 0.0);
        out.normal = vec3<f32>(0.0, 0.0, 1.0);
        return out;
    }
    var at = p0;
    if i == 1u {
        at = p1;
    }
    if i == 2u {
        at = p2;
    }
    let corner = picks[i];
    out.uv = vec2<f32>(
        select(0.0, 1.0, corner == 1u || corner == 2u),
        select(0.0, 1.0, corner >= 2u),
    );
    out.normal = normalize(normal);
    out.clip = globals.view_proj * vec4<f32>(at, 1.0);
    if (in.flags & KIND_MASK) == KIND_ROAD {
        out.clip.z += nearer(raised_share(p0, out.normal, road_lift(p0)));
    } else if (in.flags & ON_GROUND) != 0u {
        // the ground under the middle of the box, from its highest corner
        var under = base + (in.side_x + in.side_y + in.side_z) / 2.0;
        under.z += (abs(in.side_x.z) + abs(in.side_y.z) + abs(in.side_z.z)) / 2.0 - in.over_ground.z;
        let slope = in.over_ground.xy;
        out.high = at.z - under.z - dot(slope, at.xy - under.xy);
        out.eye_high = dot(slope, under.xy) - under.z;
        out.lift = road_lift(under);
    }
    return out;
}

struct Painted {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

// How much nearer a point of what stands on the ground is in the depth buffer than it is. It counts as higher near the
// ground, or a road would hide it, and the less the higher it is: a function that grows with the height, the same for
// all, so that what stands on something stays in front of it. It bends on the faces, so it is worked out for each pixel.
// `standing_lift` in objects.rs picks by the same rule.
fn depth_of(in: BoxOut) -> f32 {
    let lift = globals.standing.x * in.lift - globals.standing.y * in.high;
    let above = in.eye_high - in.high;
    if in.lift <= 0.0 || in.high < -globals.standing.z || lift <= 0.0 || above <= 0.0 {
        return in.clip.z;
    }
    // here w is 1 / w
    return in.clip.z + nearer(share_of(above, lift)) * in.clip.w;
}

@fragment
fn fs_box(in: BoxOut) -> Painted {
    let lambert = max(dot(in.normal, globals.sun.xyz), 0.0);
    let light = globals.sun.w + (1.0 - globals.sun.w) * lambert;
    var colour = globals.kinds[min(in.flags & KIND_MASK, 5u)].rgb;
    var line = globals.edge.rgb;
    var width = 1.0;
    var strength = EDGE_ALPHA;
    // the size of the face in pixels, across and along
    let size = 1.0 / max(fwidth(in.uv), vec2<f32>(1e-6));
    // the lines of a face a few pixels wide would be all there is of it
    var shown = smoothstep(vec2<f32>(4.0), vec2<f32>(16.0), size / globals.screen.z);
    if (in.marks & HOVERED) != 0u {
        colour = mix(colour, globals.hovered.rgb, 0.15);
        line = globals.hovered.rgb;
        width = 2.0;
        strength = 1.0;
        shown = vec2<f32>(1.0);
    }
    if (in.marks & SELECTED) != 0u {
        colour = mix(colour, globals.selected.rgb, 0.45);
        line = globals.selected.rgb;
        width = 3.0;
        strength = 1.0;
        shown = vec2<f32>(1.0);
    }
    width *= globals.screen.z;
    let away = min(in.uv, 1.0 - in.uv) * size;
    let lines = (1.0 - smoothstep(vec2<f32>(width - 0.5), vec2<f32>(width + 0.5), away)) * shown;
    let painted = mix(colour * light, line, max(lines.x, lines.y) * strength);
    return Painted(vec4<f32>(painted, 1.0), depth_of(in));
}

struct MarkerOut {
    @builtin(position) clip: vec4<f32>,
    // Points from the middle of the marker.
    @location(0) at: vec2<f32>,
}

@vertex
fn vs_marker(@builtin(vertex_index) vertex: u32, @location(0) top: vec3<f32>) -> MarkerOut {
    var tips = array<vec2<f32>, 6>(
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, -1.0), vec2<f32>(0.0, 1.0), vec2<f32>(-1.0, 0.0),
    );
    // a pixel more for the soft rim
    let reach = MARKER_HALF + 1.0;
    let at = tips[vertex] * reach;
    var out: MarkerOut;
    out.at = at;
    out.clip = globals.view_proj * vec4<f32>(from_eye(top), 1.0);
    let points = at + vec2<f32>(0.0, MARKER_HALF + MARKER_GAP);
    let pixels = points * globals.screen.z;
    out.clip = vec4<f32>(out.clip.xy + pixels * 2.0 / globals.screen.xy * out.clip.w, out.clip.zw);
    return out;
}

@fragment
fn fs_marker(in: MarkerOut) -> @location(0) vec4<f32> {
    // points inside the rim, measured across it
    let inside = (MARKER_HALF - abs(in.at.x) - abs(in.at.y)) * 0.70710678;
    if inside < 0.0 {
        discard;
    }
    let half = 0.5 / globals.screen.z;
    let fill = smoothstep(MARKER_RIM - half, MARKER_RIM + half, inside);
    return vec4<f32>(mix(globals.marker_edge.rgb, globals.marker.rgb, fill), 1.0);
}
