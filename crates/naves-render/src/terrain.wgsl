// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// Terrain with a drape: the base map with up to eight layers blended over it, the result lit by one directional
// light (so that relief shows through an opaque layer too).
// All colours are written as they are (the target is Rgba8Unorm, never an sRGB format).

struct Globals {
    view_proj: mat4x4<f32>,
    // Opacity of layer 0..3 and 4..7.
    opacity: array<vec4<f32>, 2>,
    // xyz: unit vector towards the sun, w: ambient light.
    sun: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var drape_sampler: sampler;
@group(0) @binding(2) var base_map: texture_2d<f32>;
@group(0) @binding(3) var layer0: texture_2d<f32>;
@group(0) @binding(4) var layer1: texture_2d<f32>;
@group(0) @binding(5) var layer2: texture_2d<f32>;
@group(0) @binding(6) var layer3: texture_2d<f32>;
@group(0) @binding(7) var layer4: texture_2d<f32>;
@group(0) @binding(8) var layer5: texture_2d<f32>;
@group(0) @binding(9) var layer6: texture_2d<f32>;
@group(0) @binding(10) var layer7: texture_2d<f32>;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // Tile origin minus the eye, in metres.
    @location(3) offset: vec4<f32>,
}

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
}

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = globals.view_proj * vec4<f32>(in.position + in.offset.xyz, 1.0);
    out.normal = in.normal;
    // The images are north up, the mesh counts rows from the south.
    out.uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    return out;
}

fn over(under: vec3<f32>, layer: vec4<f32>, opacity: f32) -> vec3<f32> {
    return mix(under, layer.rgb, clamp(layer.a * opacity, 0.0, 1.0));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let lambert = max(dot(normalize(in.normal), globals.sun.xyz), 0.0);
    let light = globals.sun.w + (1.0 - globals.sun.w) * lambert;
    var colour = textureSample(base_map, drape_sampler, in.uv).rgb;
    colour = over(colour, textureSample(layer0, drape_sampler, in.uv), globals.opacity[0].x);
    colour = over(colour, textureSample(layer1, drape_sampler, in.uv), globals.opacity[0].y);
    colour = over(colour, textureSample(layer2, drape_sampler, in.uv), globals.opacity[0].z);
    colour = over(colour, textureSample(layer3, drape_sampler, in.uv), globals.opacity[0].w);
    colour = over(colour, textureSample(layer4, drape_sampler, in.uv), globals.opacity[1].x);
    colour = over(colour, textureSample(layer5, drape_sampler, in.uv), globals.opacity[1].y);
    colour = over(colour, textureSample(layer6, drape_sampler, in.uv), globals.opacity[1].z);
    colour = over(colour, textureSample(layer7, drape_sampler, in.uv), globals.opacity[1].w);
    return vec4<f32>(colour * light, 1.0);
}
