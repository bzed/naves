// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// The models of a scene: one indexed, instanced draw per surface of a model, with the picture or the layers of the
// material, the sun of the boxes and the tone curve of dayzmake-core. Included after `globals.wgsl`.

struct Map {
    // The rows of the transform of the picture: u' = u.x * uv.x + u.y * uv.y + u.z, and the same for v'.
    u: vec4<f32>,
    v: vec4<f32>,
    // x: 1 when there is a picture in this slot, y: 1 when it reads the second uv set.
    flags: vec4<u32>,
}

struct Look {
    // The plain picture or the first layer, then the second, third and fourth layer, then the mask of the layers.
    maps: array<Map, 5>,
    // x: 1 for a surface that blends layers.
    kind: vec4<u32>,
}

@group(1) @binding(0) var<uniform> look: Look;
@group(1) @binding(1) var picture_0: texture_2d<f32>;
@group(1) @binding(2) var picture_1: texture_2d<f32>;
@group(1) @binding(3) var picture_2: texture_2d<f32>;
@group(1) @binding(4) var picture_3: texture_2d<f32>;
@group(1) @binding(5) var picture_4: texture_2d<f32>;
@group(1) @binding(6) var picture_sampler: sampler;

// A picture less than half opaque is a hole in the model.
const OPAQUE: f32 = 0.5;

struct ModelIn {
    // The point, in metres from the centre of the model.
    @location(0) at: vec3<f32>,
    // Each axis -1 to 1, scaled by the model.
    @location(1) normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv2: vec2<f32>,
}

struct InstanceIn {
    // The columns of the matrix that takes the model to the map.
    @location(4) right: vec4<f32>,
    @location(5) up: vec4<f32>,
    @location(6) forward: vec4<f32>,
    // The position of the model on the map, in metres.
    @location(7) at: vec4<f32>,
    @location(8) marks: u32,
}

struct ModelOut {
    @builtin(position) @invariant clip: vec4<f32>,
    // Where the point is, relative to the eye.
    @location(0) at: vec3<f32>,
    // The normal, turned with the model but not scaled, and not yet of length 1.
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv2: vec2<f32>,
    @location(4) @interpolate(flat) marks: u32,
}

@vertex
fn vs_model(in: ModelIn, instance: InstanceIn) -> ModelOut {
    let right = instance.right.xyz;
    let up = instance.up.xyz;
    let forward = instance.forward.xyz;
    let at = from_eye(instance.at.xyz) + right * in.at.x + up * in.at.y + forward * in.at.z;
    // The cofactor matrix turns a normal with the model, also when that is leaned, scaled or mirrored: it is the
    // determinant times the inverse transpose, so the fragment shader takes its length away. A matrix of the game has a
    // negative determinant, so the normal points inwards until the fragment shader turns it towards the eye; the sign is
    // left to that turn, not to this matrix.
    let turned = cross(up, forward) * in.normal.x + cross(forward, right) * in.normal.y
        + cross(right, up) * in.normal.z;
    var out: ModelOut;
    out.clip = globals.view_proj * vec4<f32>(at, 1.0);
    out.at = at;
    out.normal = turned;
    out.uv = in.uv;
    out.uv2 = in.uv2;
    out.marks = instance.marks;
    return out;
}

// The two uv sets of the fragment and how they change from one pixel to the next.
struct Uvs {
    first: vec2<f32>,
    second: vec2<f32>,
    along_first: vec2<f32>,
    up_first: vec2<f32>,
    along_second: vec2<f32>,
    up_second: vec2<f32>,
}

// Where the slot of `map` reads its texel.
fn place(map: Map, uvs: Uvs) -> vec2<f32> {
    let at = select(uvs.first, uvs.second, map.flags.y == 1u);
    return vec2<f32>(dot(map.u.xyz, vec3<f32>(at, 1.0)), dot(map.v.xyz, vec3<f32>(at, 1.0)));
}

// How the texel of `map` changes along `d`, which is a step of the uv set on the screen.
fn step(map: Map, d: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(dot(map.u.xy, d), dot(map.v.xy, d));
}

// The colour of the picture of `slot` at the fragment. The steps are given, so that the level is that of the
// transformed uv and not of the raw one.
fn sample(map: Map, picture: texture_2d<f32>, uvs: Uvs) -> vec4<f32> {
    let second = map.flags.y == 1u;
    return textureSampleGrad(
        picture,
        picture_sampler,
        place(map, uvs),
        step(map, select(uvs.along_first, uvs.along_second, second)),
        step(map, select(uvs.up_first, uvs.up_second, second)),
    );
}

@fragment
fn fs_model(in: ModelOut) -> @location(0) vec4<f32> {
    var uvs: Uvs;
    uvs.first = in.uv;
    uvs.second = in.uv2;
    uvs.along_first = dpdx(in.uv);
    uvs.up_first = dpdy(in.uv);
    uvs.along_second = dpdx(in.uv2);
    uvs.up_second = dpdy(in.uv2);
    var colour = sample(look.maps[0], picture_0, uvs);
    if look.kind.x == 1u {
        if look.maps[4].flags.x != 0u {
            let mask = sample(look.maps[4], picture_4, uvs);
            // the red of the mask blends the second layer in, the green the third and the blue the fourth, as
            // dayzmake-core does
            if look.maps[1].flags.x != 0u {
                let other = sample(look.maps[1], picture_1, uvs);
                colour = vec4<f32>(mix(colour.rgb, other.rgb, mask.r), colour.a);
            }
            if look.maps[2].flags.x != 0u {
                let other = sample(look.maps[2], picture_2, uvs);
                colour = vec4<f32>(mix(colour.rgb, other.rgb, mask.g), colour.a);
            }
            if look.maps[3].flags.x != 0u {
                let other = sample(look.maps[3], picture_3, uvs);
                colour = vec4<f32>(mix(colour.rgb, other.rgb, mask.b), colour.a);
            }
        }
        // a layer is never see-through, whatever its picture says
        colour.a = 1.0;
    } else if colour.a < OPAQUE {
        discard;
    }
    // The winding of a model is not reliable, so both sides are drawn and a normal that looks away from the eye is
    // turned round before the light. A normal of length 0 must not give a colour that is not a number.
    var normal = in.normal;
    if dot(normal, in.at) > 0.0 {
        normal = -normal;
    }
    let unit = normal * inverseSqrt(max(dot(normal, normal), 1e-24));
    let lambert = max(dot(unit, globals.sun.xyz), 0.0);
    let light = globals.sun.w + (1.0 - globals.sun.w) * lambert;
    var rgb = colour.rgb;
    if (in.marks & SELECTED) != 0u {
        rgb = mix(rgb, globals.selected.rgb, 0.25);
    } else if (in.marks & HOVERED) != 0u {
        rgb = mix(rgb, globals.hovered.rgb, 0.10);
    }
    // The tone curve of dayzmake-core lifts the dark colours, which the exposure of the game shows lighter; black and
    // white stay.
    let lit = clamp(rgb * light, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>((lit + sqrt(lit)) * 0.5, 1.0);
}
