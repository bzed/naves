// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Synthetic installs of the game and of mods for the tests of the catalogs: real PBOs with MLOD models
//! made in the test, text configs and stringtables.

#![allow(
    dead_code,
    reason = "shared test helpers; each integration test binary uses a subset"
)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

#[path = "../pbo_pack/mod.rs"]
mod pbo_pack;

use std::path::PathBuf;

use dayzmake_core::p3d::{Face, LOD, P3D, Point, Tagg, Vertex};
use naves_export::model_catalog::{ModelCatalog, ResolvedMod};

pub use self::pbo_pack::pack;

/// The model of a house of the game, as a synthetic install has it.
pub const HOUSE: &str = "dz\\structures\\residential\\house.p3d";

/// A point of an MLOD model.
fn point(at: [f32; 3]) -> Point {
    let mut point = Point::new();
    point.coords = (at[0], at[1], at[2]);
    point
}

/// What the triangle of a synthetic model looks like.
#[derive(Clone, Copy, Default)]
pub struct Look<'a> {
    /// The texture as the face names it: a path of a `.paa` or a procedural `#(...)` colour; empty for none.
    pub texture: &'a str,
    /// The selection that holds the face, when it is in one.
    pub selection: Option<&'a str>,
}

/// An MLOD model: a visual LOD with one triangle whose box is `min` to `max` (none when `visual` is false),
/// with `look`, and a Geometry LOD with the property `class` when `class` is given.
pub fn model_with_look(
    min: [f32; 3],
    max: [f32; 3],
    class: Option<&str>,
    visual: bool,
    look: Look<'_>,
) -> Vec<u8> {
    let mut p3d = P3D::new(0x101);
    if visual {
        let mut lod = LOD::new(1.0);
        lod.points = vec![point(min), point(max), point([max[0], min[1], min[2]])];
        lod.face_normals = vec![(0.0, 1.0, 0.0)];
        let mut face = Face::new();
        face.texture = look.texture.to_string();
        for index in 0..3 {
            let mut vertex = Vertex::new();
            vertex.point_index = index;
            face.vertices.push(vertex);
        }
        lod.faces = vec![face];
        if let Some(selection) = look.selection {
            // one weight byte per point and per face
            lod.taggs
                .push(Tagg::new(1, selection, vec![1; lod.points.len() + 1]));
        }
        p3d.lods.push(lod);
    }
    let mut geometry = LOD::new(1.0e13);
    if let Some(class) = class {
        let mut data = vec![0u8; 128];
        data[..5].copy_from_slice(b"class");
        data[64..64 + class.len()].copy_from_slice(class.as_bytes());
        geometry.taggs.push(Tagg::new(1, "#Property#", data));
    }
    p3d.lods.push(geometry);
    let mut bytes = Vec::new();
    p3d.write(&mut bytes).unwrap();
    bytes
}

/// An MLOD model with one triangle whose box is `min` to `max` (none when `visual` is false) and the
/// Geometry LOD property `class` when `class` is given.
pub fn model_with(min: [f32; 3], max: [f32; 3], class: Option<&str>, visual: bool) -> Vec<u8> {
    model_with_look(min, max, class, visual, Look::default())
}

/// A model of a box of one metre.
pub fn model(min: [f32; 3], max: [f32; 3]) -> Vec<u8> {
    model_with(min, max, None, true)
}

/// A model of a box of one metre at the author's zero.
pub fn unit() -> Vec<u8> {
    model([0.0; 3], [1.0; 3])
}

/// A `config.cpp` with a `CfgVehicles` of `classes`.
pub fn config(name: &str, classes: &str) -> Vec<u8> {
    config_with("", name, classes)
}

/// A `config.cpp` with `top` at the top level and a `CfgVehicles` of `classes`.
pub fn config_with(top: &str, name: &str, classes: &str) -> Vec<u8> {
    format!(
        "class CfgPatches {{ class {name} {{ requiredAddons[] = {{}}; }}; }};\n\
         {top}\nclass CfgVehicles {{ {classes} }};\n"
    )
    .into_bytes()
}

/// A placeable class of `model`, with `more` in its body.
pub fn class(name: &str, model: &str, more: &str) -> String {
    format!("class {name} {{ scope = 2; model = \"\\{model}\"; {more} }};\n")
}

/// A game and a folder for mods and the cache, all below one temporary folder.
pub struct Install {
    pub dir: tempfile::TempDir,
    pub game: PathBuf,
    pub cache: PathBuf,
}

impl Install {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game");
        std::fs::create_dir_all(&game).unwrap();
        let cache = dir.path().join("cache");
        Self { dir, game, cache }
    }

    /// The mod folder `name` with one PBO.
    pub fn add_mod(
        &self,
        name: &str,
        workshop_id: Option<u64>,
        prefix: &str,
        files: &[(&str, Vec<u8>)],
    ) -> ResolvedMod {
        let dir = self.dir.path().join("mods").join(name);
        pack(&dir, "addons/content.pbo", prefix, files);
        ResolvedMod {
            workshop_id,
            name: name.to_string(),
            dir,
        }
    }

    pub fn open(&self, mods: &[ResolvedMod]) -> ModelCatalog {
        ModelCatalog::open(&self.game, mods, "english", &self.cache).unwrap()
    }
}
