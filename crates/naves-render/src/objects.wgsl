// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// The objects as boxes, one instance per box and no vertex buffer: the vertex shader makes the 36 corners of the 12
// triangles. All colours come from the caller and are written as they are. Included after `globals.wgsl`.

const KIND_ROAD: u32 = 0u;
const KIND_MASK: u32 = 0xffu;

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
}

struct BoxOut {
    @builtin(position) @invariant clip: vec4<f32>,
    // Where on the face, 0 to 1 in both directions.
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) normal: vec3<f32>,
    @location(2) @interpolate(flat) flags: u32,
    @location(3) @interpolate(flat) marks: u32,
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

// How much of its distance a road face counts as when it is compared with the ground. The ground bulges over the parts, which
// are flat between their corners, so the depth is that of the face `lift` higher: `p0` is a corner of it and `normal` its unit
// normal. The view ray meets the plane of the higher face at the same share of the distance everywhere on it. Nothing else is
// ever compared with this depth: the road parts are drawn right after the ground and leave its depth as it is.
// `ModelBox::raised` in objects.rs picks by the same rule.
fn raised_share(p0: vec3<f32>, normal: vec3<f32>) -> f32 {
    // the level of detail of the ground there, see `Terrain::coarsening`
    let coarse = clamp(ceil(log2(length(p0) * globals.road.z)), 0.0, 4.0);
    var lift = globals.road.x;
    if coarse > 0.0 {
        lift = max(lift, globals.road.w * exp2(coarse));
    }
    let above = -dot(normal, p0);
    let share = 1.0 - lift * max(normal.z, 0.0) / above;
    // nothing moves before the near plane
    return min(max(max(share, globals.road.y), 1.0 / above), 1.0);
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
    let behind = (in.marks & MODEL) != 0u && (in.marks & (SELECTED | HOVERED)) == 0u;
    if dot(normal, p0) >= 0.0 || (in.marks & HIDDEN) != 0u || behind {
        // seen from behind, without an area, hidden or drawn by its model: outside the view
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
    if (in.marks & MODEL) != 0u {
        // Only the lines of this box are left, and they lie on the walls of its model: the two depths come from
        // different arithmetic, so the box counts as a little nearer than it is, as if its distance were 0.2 % less,
        // which with reversed z is a depth 0.2 % larger. What is not a line is discarded, so nothing else of the box
        // shadows its model.
        out.clip.z *= 1.002;
    }
    if (in.flags & KIND_MASK) == KIND_ROAD {
        // the depth is a + b / w, with b in the last column
        out.clip.z += globals.view_proj[3].z * (1.0 / raised_share(p0, out.normal) - 1.0);
    }
    return out;
}

@fragment
fn fs_box(in: BoxOut) -> @location(0) vec4<f32> {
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
    let coverage = max(lines.x, lines.y) * strength;
    if (in.marks & MODEL) != 0u {
        // the model stands in its place: only the lines of the box are left, around it
        if coverage < 0.5 {
            discard;
        }
        return vec4<f32>(line, 1.0);
    }
    return vec4<f32>(mix(colour * light, line, coverage), 1.0);
}

@fragment
fn fs_box_depth(in: BoxOut) -> @location(0) vec4<f32> {
    // the model of an object writes the depth of its own shape
    if (in.marks & MODEL) != 0u {
        discard;
    }
    return vec4<f32>(0.0);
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
