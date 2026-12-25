// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reader for the parts of binarized DayZ models (ODOL, version 56) that Náves needs: the
//! bounding box, the points of the memory LOD, the named properties and the vertices and faces of the
//! Geometry LOD and the vertices of the Roadway LOD.
//!
//! The file is parsed by `dayzmake-core` ([`dayzmake_core::odol`]); this module turns what it reads into
//! the [`OdolModel`] that the rest of Náves uses. See `docs/formats/road-objects.md`. Only the meshes of
//! the three LODs named above are decoded.

use std::collections::BTreeMap;
use std::io::Cursor;

use dayzmake_core::odol::{MeshLods, Odol, RESOLUTION_GEOMETRY, RESOLUTION_MEMORY, ReadOptions};
use thiserror::Error;

/// The only ODOL version this reader accepts.
pub const SUPPORTED_VERSION: u32 = 56;

/// What went wrong while reading an ODOL file.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum OdolError {
    /// The file does not start with `ODOL`.
    #[error("not an ODOL file: the first four bytes are not \"ODOL\"")]
    BadMagic,
    /// A version other than 56.
    #[error("ODOL version {0} is not supported (only version {SUPPORTED_VERSION})")]
    Version(u32),
    /// `dayzmake-core` could not read the file or a part of it; the text names the LOD and offset.
    #[error("{0}")]
    Read(String),
}

/// What is read from a model.
#[derive(Debug, Clone, PartialEq)]
pub struct OdolModel {
    /// The file's version.
    pub version: u32,
    /// Lower corner of the bounding box in model coordinates.
    pub bbox_min: [f32; 3],
    /// Upper corner of the bounding box in model coordinates.
    pub bbox_max: [f32; 3],
    /// The bounding centre: a point in model coordinates plus this gives the coordinates of the author.
    pub centre: [f32; 3],
    /// Named points of the memory LOD, with the selection names lower-cased.
    /// Empty if the model has no memory LOD.
    pub memory: BTreeMap<String, Vec<[f32; 3]>>,
    /// Named properties of the geometry-type LODs; the first LOD that sets a key wins.
    pub properties: BTreeMap<String, String>,
    /// Vertices of the Geometry LOD (resolution 10¹³ exactly, not the other geometry-type LODs such as the
    /// roadway or the land contact), in model coordinates. `None` if there is none, or if its mesh cannot be
    /// decoded (then [`OdolModel::geometry_faces_error`] says why).
    pub geometry: Option<Vec<[f32; 3]>>,
    /// The faces of the Geometry LOD as triangles: indices into [`OdolModel::geometry`]. A quad `a b c d` is
    /// the triangles `a b c` and `a c d`; a face with repeated indices gives a zero-area triangle, which is
    /// kept. Empty if there is no Geometry LOD or its mesh cannot be decoded.
    pub geometry_faces: Vec<[u32; 3]>,
    /// Why the mesh of the Geometry LOD could not be decoded (a face with other than 3 or 4 corners, an index
    /// past the vertices, a count or a face cut short). That does not fail the model: it is recorded here,
    /// [`OdolModel::geometry`] is `None` and [`OdolModel::geometry_faces`] is empty. `None` if the mesh decodes
    /// or there is no Geometry LOD.
    pub geometry_faces_error: Option<OdolError>,
    /// Vertices of the Roadway LOD (resolution 3·10¹⁵) in model coordinates; empty if the model has none or
    /// it cannot be read (the wooden bridges' roadway LODs hold embedded materials).
    pub roadway: Vec<[f32; 3]>,
}

/// Reads a binarized model.
///
/// # Errors
/// Returns an [`OdolError`] for a file that is not version 56, is cut short, has counts or addresses that do
/// not fit the file, or whose memory LOD cannot be read. The Geometry and Roadway LODs do not fail the model:
/// a Roadway that cannot be decoded is empty, a Geometry LOD that cannot be decoded is `None` with
/// [`OdolModel::geometry_faces_error`] saying why.
pub fn read_odol(bytes: &[u8]) -> Result<OdolModel, OdolError> {
    if bytes.get(..4) != Some(b"ODOL".as_slice()) {
        return Err(OdolError::BadMagic);
    }
    let version = bytes
        .get(4..8)
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map(u32::from_le_bytes);
    if let Some(version) = version.filter(|v| *v != SUPPORTED_VERSION) {
        return Err(OdolError::Version(version));
    }
    let options = ReadOptions::new().meshes(MeshLods::Resolutions(vec![
        RESOLUTION_GEOMETRY,
        RESOLUTION_MEMORY,
        dayzmake_core::odol::RESOLUTION_ROADWAY,
    ]));
    let odol = Odol::read_with(&mut Cursor::new(bytes), &options)
        .map_err(|e| OdolError::Read(e.to_string()))?;
    from_core(&odol)
}

/// Whether a LOD of the file has this resolution (the files store 10^13 a little below it).
fn is_resolution(lod: f32, wanted: f32) -> bool {
    (lod - wanted).abs() <= wanted * 1.0e-6
}

/// Builds the model from what `dayzmake-core` read (with the meshes of the Geometry, Memory and Roadway LODs).
///
/// # Errors
/// [`OdolError::Read`] if the mesh of the memory LOD could not be decoded.
pub fn from_core(odol: &Odol) -> Result<OdolModel, OdolError> {
    let failed = |wanted: f32| {
        odol.lods
            .iter()
            .find(|l| is_resolution(l.resolution, wanted))
            .and_then(|l| l.mesh_error.clone())
    };
    if let Some(e) = failed(RESOLUTION_MEMORY) {
        return Err(OdolError::Read(format!("the memory LOD: {e}")));
    }
    let mut model = OdolModel {
        version: odol.version,
        bbox_min: odol.bbox_min,
        bbox_max: odol.bbox_max,
        centre: odol.bounding_center,
        memory: odol.memory_points().into_iter().collect(),
        properties: odol.geometry_properties().into_iter().collect(),
        geometry: None,
        geometry_faces: Vec::new(),
        geometry_faces_error: None,
        // a Roadway LOD that cannot be decoded (embedded materials) stays empty
        roadway: odol
            .roadway()
            .map(|m| m.positions.clone())
            .unwrap_or_default(),
    };
    if let Some(mesh) = odol.geometry() {
        model.geometry = Some(mesh.positions.clone());
        model.geometry_faces.clone_from(&mesh.triangles);
    } else if let Some(e) = failed(RESOLUTION_GEOMETRY) {
        model.geometry_faces_error = Some(OdolError::Read(format!("the Geometry LOD: {e}")));
    }
    Ok(model)
}

/// A writer for small synthetic models, for tests of the crates that read them (feature
/// `test-util`). It writes the layout [`read_odol`] expects and no game data.
#[cfg(feature = "test-util")]
pub mod synthetic {
    /// Resolution of the memory LOD as the game files store it.
    const MEMORY_RESOLUTION: f32 = 999_999_986_991_104.0;
    /// Resolution of the roadway LOD as the game files store it.
    const ROADWAY_RESOLUTION: f32 = 2_999_999_983_755_264.0;
    /// Resolution of the geometry LOD as the game files store it.
    const GEOMETRY_RESOLUTION: f32 = 9_999_999_827_968.0;

    fn put_u32(out: &mut Vec<u8>, v: usize) {
        out.extend_from_slice(&u32::try_from(v).unwrap_or(u32::MAX).to_le_bytes());
    }

    fn put_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    }

    /// `data` (4 bytes or more) as an LZO1X stream that holds it as one run of literals and ends itself: the
    /// simplest stream a decompressor must accept, for tests of arrays that the format stores compressed.
    #[must_use]
    pub fn lzo_literals(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let len = data.len();
        if len <= 238 {
            out.push(u8::try_from(len + 17).unwrap_or(u8::MAX));
        } else {
            let extra = len - 18;
            let zeros = (extra - 1) / 255;
            out.push(0);
            out.resize(1 + zeros, 0);
            out.push(u8::try_from(extra - 255 * zeros).unwrap_or(u8::MAX));
        }
        out.extend_from_slice(data);
        out.extend_from_slice(&[17, 0, 0]);
        out
    }

    /// An array of `elem`-byte elements as the format stores it after its count: as it is, or from 1024 bytes
    /// on as an LZO stream.
    fn array_body(out: &mut Vec<u8>, bytes: &[u8]) {
        if bytes.len() >= 1024 {
            out.extend_from_slice(&lzo_literals(bytes));
        } else {
            out.extend_from_slice(bytes);
        }
    }

    /// A mesh to write with [`model_bytes_with_meshes`].
    #[derive(Debug, Clone, Default)]
    pub struct SyntheticMesh {
        /// The vertices, in model coordinates.
        pub vertices: Vec<[f32; 3]>,
        /// The faces, each with 3 or 4 vertex indices.
        pub faces: Vec<Vec<u16>>,
        /// The named selections.
        pub selections: Vec<SyntheticSelection>,
    }

    /// A named selection of a [`SyntheticMesh`].
    #[derive(Debug, Clone, Default)]
    pub struct SyntheticSelection {
        /// The name.
        pub name: String,
        /// Indices of faces.
        pub faces: Vec<u16>,
        /// Indices of vertices.
        pub vertices: Vec<u16>,
    }

    fn put_indices(out: &mut Vec<u8>, indices: &[u16]) {
        put_u32(out, indices.len());
        let raw: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        array_body(out, &raw);
    }

    /// One LOD: named selections of one point each (`names` index into `vertices`) and the vertices.
    fn lod(names: &[&str], vertices: &[[f32; 3]], faces: &[Vec<u16>]) -> Vec<u8> {
        let selections = names
            .iter()
            .enumerate()
            .map(|(i, name)| SyntheticSelection {
                name: (*name).to_string(),
                faces: Vec::new(),
                vertices: vec![u16::try_from(i).unwrap_or(u16::MAX)],
            })
            .collect();
        mesh_lod(&SyntheticMesh {
            vertices: vertices.to_vec(),
            faces: faces.to_vec(),
            selections,
        })
    }

    /// The bytes of one LOD.
    fn mesh_lod(mesh: &SyntheticMesh) -> Vec<u8> {
        let SyntheticMesh {
            vertices,
            faces,
            selections,
        } = mesh;
        let mut lod = Vec::new();
        lod.extend_from_slice(&[0; 12]); // proxies, sub-skeletons, skeleton map
        lod.extend_from_slice(&[0; 56]);
        lod.extend_from_slice(&[0; 4 * 4]); // textures, materials, two maps
        put_u32(&mut lod, faces.len());
        // the bytes the faces take: a u16 corner count and the u16 indices for each
        put_u32(&mut lod, faces.iter().map(|f| 2 * f.len() + 2).sum());
        lod.extend_from_slice(&[0; 2]); // unused
        for face in faces {
            lod.push(u8::try_from(face.len()).unwrap_or(u8::MAX));
            for index in face {
                lod.extend_from_slice(&index.to_le_bytes());
            }
        }
        lod.extend_from_slice(&[0; 4]); // sections
        put_u32(&mut lod, selections.len());
        for selection in selections {
            put_str(&mut lod, &selection.name);
            put_indices(&mut lod, &selection.faces);
            lod.extend_from_slice(&[0; 5 + 4]);
            put_indices(&mut lod, &selection.vertices);
            lod.extend_from_slice(&[0; 4]);
        }
        lod.extend_from_slice(&[0; 4]); // properties
        lod.extend_from_slice(&[0; 4 + 17]); // key frames and the flags after them
        lod.extend_from_slice(&[0; 4 + 1]); // clip flags: no values
        lod.extend_from_slice(&[0; 16 + 4 + 1]); // UV range, no coordinates
        put_u32(&mut lod, 1); // UV sets
        put_u32(&mut lod, vertices.len());
        let raw: Vec<u8> = vertices
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        array_body(&mut lod, &raw);
        lod.extend_from_slice(&[0; 4 + 1]); // normals: none
        lod
    }

    /// A version 56 model with one memory LOD. Each entry is a named selection holding one point.
    #[must_use]
    pub fn model_bytes(points: &[(&str, [f32; 3])]) -> Vec<u8> {
        model_bytes_with_geometry(points, &[])
    }

    /// [`model_bytes`] with a geometry LOD that has the vertices `geometry` (none: no geometry LOD).
    #[must_use]
    pub fn model_bytes_with_geometry(
        points: &[(&str, [f32; 3])],
        geometry: &[[f32; 3]],
    ) -> Vec<u8> {
        model_bytes_with_lods(points, geometry, &[], &[])
    }

    /// [`model_bytes_with_geometry`] with the faces of the geometry LOD (one entry per face: 3 or 4 vertex
    /// indices) and a roadway LOD with the vertices `roadway` (none: no roadway LOD).
    #[must_use]
    pub fn model_bytes_with_lods(
        points: &[(&str, [f32; 3])],
        geometry: &[[f32; 3]],
        faces: &[Vec<u16>],
        roadway: &[[f32; 3]],
    ) -> Vec<u8> {
        model_bytes_with_centre(points, geometry, faces, roadway, [0.0; 3])
    }

    /// [`model_bytes_with_lods`] with the bounding `centre`, which a model positions in a world.
    #[must_use]
    pub fn model_bytes_with_centre(
        points: &[(&str, [f32; 3])],
        geometry: &[[f32; 3]],
        faces: &[Vec<u16>],
        roadway: &[[f32; 3]],
        centre: [f32; 3],
    ) -> Vec<u8> {
        let names: Vec<&str> = points.iter().map(|(n, _)| *n).collect();
        let vertices: Vec<[f32; 3]> = points.iter().map(|(_, p)| *p).collect();
        let mut lods: Vec<(f32, Vec<u8>)> = Vec::new();
        if !geometry.is_empty() {
            lods.push((GEOMETRY_RESOLUTION, lod(&[], geometry, faces)));
        }
        lods.push((MEMORY_RESOLUTION, lod(&names, &vertices, &[])));
        if !roadway.is_empty() {
            lods.insert(0, (ROADWAY_RESOLUTION, lod(&[], roadway, &[])));
        }

        file_of(&lods, centre, false)
    }

    /// A model with these Geometry and Roadway LODs (each left out when None), the bounding `centre`, and
    /// `auto_center` as its flag.
    #[must_use]
    pub fn model_bytes_with_meshes(
        geometry: Option<&SyntheticMesh>,
        roadway: Option<&SyntheticMesh>,
        centre: [f32; 3],
        auto_center: bool,
    ) -> Vec<u8> {
        let mut lods = vec![(MEMORY_RESOLUTION, lod(&[], &[], &[]))];
        lods.extend(geometry.map(|mesh| (GEOMETRY_RESOLUTION, mesh_lod(mesh))));
        lods.extend(roadway.map(|mesh| (ROADWAY_RESOLUTION, mesh_lod(mesh))));
        file_of(&lods, centre, auto_center)
    }

    /// The bytes of an ODOL file of version 56 with one visual LOD, the box from `min` to `max` in model space, and
    /// the bounding `centre`, which a model positions in a world.
    #[must_use]
    pub fn boxed_model_bytes(min: [f32; 3], max: [f32; 3], centre: [f32; 3]) -> Vec<u8> {
        let vertices: Vec<[f32; 3]> = (0..8_u32)
            .map(|corner| {
                std::array::from_fn(|axis| {
                    let (low, high) = (min.get(axis), max.get(axis));
                    let pick = if corner & (1 << axis) == 0 { low } else { high };
                    pick.copied().unwrap_or_default()
                })
            })
            .collect();
        let faces: Vec<Vec<u16>> = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ]
        .iter()
        .map(|quad| quad.to_vec())
        .collect();
        file_of(&[(1.0, lod(&[], &vertices, &faces))], centre, false)
    }

    /// The file of `lods` (resolution and bytes) with the bounding `centre` and the flag `auto_center`.
    fn file_of(lods: &[(f32, Vec<u8>)], centre: [f32; 3], auto_center: bool) -> Vec<u8> {
        let mut file = Vec::new();
        file.extend_from_slice(b"ODOL");
        put_u32(&mut file, 56);
        put_u32(&mut file, lods.len());
        for (resolution, _) in lods {
            file.extend_from_slice(&resolution.to_le_bytes());
        }
        // the fixed fields, the bounding box and the visual box; then the centre
        file.extend_from_slice(&[0; 48 + 48]);
        for axis in centre {
            file.extend_from_slice(&axis.to_le_bytes());
        }
        file.extend_from_slice(&[0; 168 - 48 - 48 - 12]);
        file.push(u8::from(auto_center));
        file.extend_from_slice(&[0; 4 + 28 + 14 + 1 + 1 + 1 + 4 + 34]);
        put_str(&mut file, "road");
        put_str(&mut file, "");
        file.extend_from_slice(&[0; 6 + 1]);
        // the table: starts, ends, one "permanent" byte per LOD, then the LODs
        let table = file.len() + 4 * 2 * lods.len() + lods.len();
        let mut at = table;
        let mut ends = Vec::new();
        for (_, lod) in lods {
            put_u32(&mut file, at);
            at += lod.len();
            ends.push(at);
        }
        for end in ends {
            put_u32(&mut file, end);
        }
        file.extend_from_slice(&vec![1; lods.len()]);
        for (_, lod) in lods {
            file.extend_from_slice(lod);
        }
        file
    }
}
