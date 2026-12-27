// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The models of the game drawn from the poses of photos taken in it: does the window show what the game shows?
//!
//! Nine models that a game placed, from the camera poses of the photos of the phase 3 check. Per pose a picture with
//! the photo on the left and the view on the right, and one with the outline of the view over the photo.
//!
//! ```text
//! NAVES_PHOTO_CHECK_DIR=<the photos and the data of that check> NAVES_3D_OUT=<folder for the pictures> \
//!   cargo test -p naves --release models_of_a_real_game_against -- --ignored --nocapture
//! ```

#![expect(
    clippy::print_stdout,
    reason = "a developer check on real data: it reports what it measured"
)]
#![expect(
    clippy::cast_possible_truncation,
    reason = "map metres as the values of a matrix, and colours of a picture"
)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use naves_core::heightmap::Heightmap;
use naves_render::{
    Camera, DVec3, Instance, LoadedModels, Marks, ObjectKey, ObjectSet, Objects, OffscreenRenderer,
    Scene, StandInKind, Terrain, Tiling,
};

use super::stand_ins_real::real_catalogue;
use crate::gui::models::Read;
use crate::gui::viewport::model_library::{MEMORY, ModelLibrary, ModelSource};
use crate::gui::viewport::stand_ins::look;

/// The size of the photos and of the pictures that are compared with them.
const SIZE: (u32, u32) = (1920, 1080);

/// Metres between the cells of the flat ground: it is flat, only its height matters.
const GROUND_CELL_M: f32 = 8.0;

/// Cells along one side of that ground; enough for the places of the map the poses stand in.
const GROUND_CELLS: u32 = 1280;

/// The poses that are compared: those that show the nine models up close.
const POSES: [&str; 9] = [
    "B-from-north",
    "C-from-east",
    "D-container-pitch-20",
    "E-car-roll-20",
    "F-container-pitch-roll",
    "G-container-scale",
    "H-car-offset",
    "I-car-slope",
    "K-house",
];

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("set {name}")))
}

/// The vertical field of view of the game at `SetFOV(1.0)`: the tangent of its half is 0.75.
fn game_fov() -> f64 {
    2.0 * 0.75_f64.atan()
}

/// The JSON file `name` of the data of `dir`.
fn read_json(dir: &Path, name: &str) -> serde_json::Value {
    let path = dir.join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_slice(&bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The number `key` of `value`, and 0 for one that is not there.
fn number(value: &serde_json::Value, key: &str) -> f64 {
    value
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0)
}

/// The numbers of `value` as a row of `N`.
fn row<const N: usize>(value: &serde_json::Value) -> [f64; N] {
    let mut out = [0.0_f64; N];
    for (at, cell) in out.iter_mut().enumerate() {
        *cell = value
            .get(at)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
    }
    out
}

/// A model of the game as the check found it: what is drawn for it, and where.
struct Model {
    /// The number of the model in the check, 1 to 9.
    number: u64,
    /// The path of its model in the game.
    path: String,
    kind: StandInKind,
    matrix: [[f32; 4]; 4],
    min: [f32; 3],
    max: [f32; 3],
}

impl Model {
    /// Its place on the map in metres.
    fn at(&self) -> DVec3 {
        DVec3::new(
            f64::from(self.matrix[3][0]),
            f64::from(self.matrix[3][1]),
            f64::from(self.matrix[3][2]),
        )
    }

    /// The instance that the 3D view draws for it, as its model.
    fn instance(&self) -> Instance {
        Instance {
            key: ObjectKey::Placed(self.number),
            matrix: self.matrix,
            bbox_min: self.min,
            bbox_max: self.max,
            kind: self.kind,
            lift: [0.0; 4],
            model: Some(Arc::from(self.path.as_str())),
        }
    }
}

/// The kind of a box, for those that are drawn as their model.
fn kind(value: Option<&serde_json::Value>) -> Option<StandInKind> {
    match value.and_then(serde_json::Value::as_str) {
        Some("Building") => Some(StandInKind::Building),
        Some("Prop") => Some(StandInKind::Prop),
        _ => None,
    }
}

/// The models of the check: the buildings and the props it placed. The roads and the bridges stay out, they are boxes.
fn models(dir: &Path) -> Vec<Model> {
    let boxes = read_json(dir, "boxes.json");
    let entries = boxes.as_array().map_or(&[][..], Vec::as_slice);
    assert!(!entries.is_empty(), "no boxes in the data");
    let mut drawn = Vec::new();
    for entry in entries {
        let Some(number) = entry.get("placed").and_then(serde_json::Value::as_u64) else {
            continue;
        };
        let Some(kind) = kind(entry.get("kind")) else {
            continue;
        };
        let path = entry
            .get("model")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        assert!(!path.is_empty(), "no model for {number}");
        let mut matrix = [[0.0_f32; 4]; 4];
        for (at, values) in matrix.iter_mut().enumerate() {
            let line = entry.get("matrix").and_then(|matrix| matrix.get(at));
            *values = line.map_or([0.0; 4], row).map(|v| v as f32);
        }
        let min = entry.get("min").map_or([0.0; 3], row);
        let max = entry.get("max").map_or([0.0; 3], row);
        drawn.push(Model {
            number,
            path,
            kind,
            matrix,
            min: min.map(|v| v as f32),
            max: max.map(|v| v as f32),
        });
    }
    assert_eq!(drawn.len(), 9, "nine models in the check");
    drawn
}

/// The camera of each of [`POSES`], with the field of view of the game.
fn cameras(dir: &Path) -> Vec<(String, Camera)> {
    let poses = read_json(dir, "poses.json");
    let shots = poses
        .get("shots")
        .and_then(|shots| shots.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(!shots.is_empty(), "no poses in the data");
    POSES
        .iter()
        .map(|wanted| {
            let shot = shots
                .iter()
                .find(|shot| shot.get("name").and_then(serde_json::Value::as_str) == Some(*wanted))
                .unwrap_or_else(|| panic!("no pose {wanted}"));
            let camera = Camera {
                eye: DVec3::new(number(shot, "x"), number(shot, "y"), number(shot, "z")),
                yaw: number(shot, "yaw").to_radians(),
                pitch: number(shot, "pitch").to_radians(),
                fov_y: game_fov(),
            };
            ((*wanted).to_string(), camera)
        })
        .collect()
}

/// The models of `paths`, read on four threads as the window reads them.
fn the_models(paths: &[Arc<str>]) -> LoadedModels {
    let read = Arc::new(Read {
        catalog: real_catalogue(),
        items: Vec::new(),
    });
    let source: Arc<dyn ModelSource> = Arc::clone(&read) as Arc<dyn ModelSource>;
    let mut library = ModelLibrary::new(source, eframe::egui::Context::default(), 4, MEMORY);
    let start = Instant::now();
    loop {
        library.poll();
        library.want(paths);
        let reading = library.is_reading();
        assert!(
            start.elapsed() < 6 * crate::gui::testing::HANG_GUARD,
            "the models: {} of {}",
            library.loaded().len(),
            paths.len()
        );
        if library.loaded().len() == paths.len() || !reading {
            break;
        }
        std::thread::yield_now();
    }
    let triangles: u64 = library.loaded().values().map(|mesh| mesh.triangles()).sum();
    println!(
        "{} of {} models read in {:.1} s; {triangles} triangles",
        library.loaded().len(),
        paths.len(),
        start.elapsed().as_secs_f64()
    );
    assert_eq!(library.loaded().len(), paths.len(), "every model was read");
    library.loaded().clone()
}

/// Flat ground at `height`, so that nothing of a model is behind it and the outline shows against it.
fn ground(height: f64, models: LoadedModels) -> Scene {
    let cells = usize::try_from(GROUND_CELLS * GROUND_CELLS).unwrap_or(0);
    let heights = Heightmap {
        size: GROUND_CELLS,
        cell_m: GROUND_CELL_M,
        h: vec![height as f32; cells],
    };
    Scene {
        terrain: Terrain::new(Arc::new(heights)),
        base: naves_render::Drape {
            image: Arc::new(image::RgbaImage::from_pixel(
                4,
                4,
                image::Rgba([96, 112, 64, 255]),
            )),
            generation: 1,
        },
        layers: Vec::new(),
        opacities: Vec::new(),
        sky: [0.62, 0.72, 0.84],
        objects: Vec::new(),
        look: look(1.0),
        marks: Marks::default(),
        models,
    }
}

/// For each pixel, whether `view` shows something there that `empty` does not: the models, against the ground.
fn shown(view: &image::RgbaImage, empty: &image::RgbaImage) -> Vec<bool> {
    let (width, height) = (view.width(), view.height());
    let mut mask = vec![false; usize::try_from(width * height).unwrap_or(0)];
    for y in 0..height {
        for x in 0..width {
            let (Some(a), Some(b)) = (view.get_pixel_checked(x, y), empty.get_pixel_checked(x, y))
            else {
                continue;
            };
            let at = usize::try_from(y * width + x).unwrap_or(0);
            mask[at] = (0..3).any(|i| u32::from(a.0[i]).abs_diff(u32::from(b.0[i])) > 6);
        }
    }
    mask
}

/// The pixels of `mask` that have a neighbour outside it: the outline of what was drawn.
fn outline(mask: &[bool], size: (u32, u32)) -> Vec<(u32, u32)> {
    let (width, height) = size;
    let at = |x: u32, y: u32| -> bool {
        let index =
            usize::try_from(y.saturating_mul(width).saturating_add(x)).unwrap_or(usize::MAX);
        mask.get(index).copied().unwrap_or(false)
    };
    let mut edge = Vec::new();
    for y in 0..height {
        for x in 0..width {
            if !at(x, y) {
                continue;
            }
            let neighbours = [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ];
            if neighbours.iter().any(|&(nx, ny)| !at(nx, ny)) {
                edge.push((x, y));
            }
        }
    }
    edge
}

/// `left` and `right` side by side.
fn side_by_side(left: &image::RgbaImage, right: &image::RgbaImage) -> image::RgbaImage {
    let width = left.width().saturating_add(right.width());
    let mut both = image::RgbaImage::new(width, left.height().max(right.height()));
    image::imageops::replace(&mut both, left, 0, 0);
    image::imageops::replace(&mut both, right, i64::from(left.width()), 0);
    both
}

#[test]
#[ignore = "needs DayZ"]
fn models_of_a_real_game_against_its_photos() {
    let dir = env_path("NAVES_PHOTO_CHECK_DIR");
    let out = env_path("NAVES_3D_OUT");
    let models = models(&dir.join("data"));
    println!(
        "{} models: {}",
        models.len(),
        models
            .iter()
            .map(|model| model.path.rsplit('\\').next().unwrap_or_default())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let paths: Vec<Arc<str>> = {
        let mut set = BTreeSet::new();
        for model in &models {
            set.insert(Arc::from(model.path.as_str()));
        }
        set.into_iter().collect()
    };
    let loaded = the_models(&paths);
    // the ground under the lowest of them, so that nothing of a model is behind it
    let lowest = models
        .iter()
        .map(|model| model.at().z)
        .fold(f64::INFINITY, f64::min);
    let mut scene = ground(lowest - 3.0, loaded);
    let set = ObjectSet::new(
        Arc::new(Objects::new(
            models.iter().map(Model::instance).collect(),
            Tiling::from(&scene.terrain),
        )),
        1.0,
    );
    let mut renderer = OffscreenRenderer::new().expect("a graphics device");
    println!("adapter: {}", renderer.adapter_name());
    for (name, camera) in cameras(&dir.join("data")) {
        scene.objects = vec![set.clone()];
        let mut picture = renderer.render(&scene, &camera, SIZE).unwrap();
        for _ in 0..20 {
            if !renderer.is_sending_models() {
                break;
            }
            picture = renderer.render(&scene, &camera, SIZE).unwrap();
        }
        let drawn = renderer.models_drawn();
        let triangles = renderer.triangles_drawn();
        scene.objects.clear();
        let empty = renderer.render(&scene, &camera, SIZE).unwrap();
        let edge = outline(&shown(&picture, &empty), SIZE);
        picture
            .save(out.join(format!("task-7-{name}.png")))
            .unwrap();
        let photo = image::open(dir.join(format!("{name}.png")))
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .to_rgba8();
        assert_eq!(photo.width(), SIZE.0, "the photo of {name}");
        side_by_side(&photo, &picture)
            .save(out.join(format!("task-7-{name}-pair.png")))
            .unwrap();
        let mut over = photo;
        for &(x, y) in &edge {
            if let Some(pixel) = over.get_pixel_mut_checked(x, y) {
                *pixel = image::Rgba([0, 255, 255, 255]);
            }
        }
        over.save(out.join(format!("task-7-{name}-overlay.png")))
            .unwrap();
        println!(
            "{name}: {drawn} models drawn, {triangles} triangles, {} pixels of outline",
            edge.len()
        );
    }
}
