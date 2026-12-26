// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading the shape and the textures of a model of the catalog, against synthetic installs.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test code; failing loudly is the point"
)]

mod model_install;

use dayzmake_core::measure::Bounds;
use dayzmake_core::paa::{Paa, PaaFormat};
use dayzmake_core::render::{Scene, Surface};
use model_install::{
    HOUSE, Install, Look, class, config, config_with, model, model_with, model_with_look, pack,
    unit,
};
use naves_export::model_catalog::ModelCatalog;
use naves_export::model_mesh::{ModelScene, ModelSceneError};

/// The least and the greatest point of `scene`, moved by `centre` so that they can be compared with the box
/// of the catalog.
fn box_of(scene: &Scene, centre: [f32; 3]) -> Bounds {
    let moved = |[x, y, z]: [f32; 3]| [x - centre[0], y - centre[1], z - centre[2]];
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for point in scene
        .triangles
        .iter()
        .flat_map(|triangle| triangle.positions)
    {
        let point = moved(point);
        for axis in 0..3 {
            min[axis] = min[axis].min(point[axis]);
            max[axis] = max[axis].max(point[axis]);
        }
    }
    Bounds::new(min, max)
}

fn close(got: [f32; 3], want: [f32; 3]) {
    assert!(
        got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3),
        "{got:?} != {want:?}"
    );
}

/// Compiles only for a type that a worker thread can hold.
fn send_sync<T: Send + Sync>() {}

/// The surface of the first triangle of `scene`.
fn surface_of(scene: &Scene) -> Option<&Surface> {
    let triangle = scene.triangles.first()?;
    scene.surfaces.get(triangle.surface)
}

/// A `.paa` of one colour, 8 x 8 pixels.
fn paa(colour: [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba(colour));
    let mut paa =
        Paa::from_dynamic_image(&image::DynamicImage::ImageRgba8(image), PaaFormat::Dxt1).unwrap();
    paa.lzo_compress().unwrap();
    let mut bytes = Vec::new();
    paa.write(&mut bytes).unwrap();
    bytes
}

#[test]
fn the_scene_fits_the_box_of_the_catalogue() {
    let install = Install::new();
    // the box of the model is not around the zero of its author
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[("house.p3d", model([4.0, 1.0, -9.0], [6.0, 5.0, -3.0]))],
    );
    let catalog = install.open(&[]);

    let read = catalog.reader().read(HOUSE).unwrap();
    let bounds = catalog.model(HOUSE).unwrap().bounds;
    let found = box_of(&read.scene, read.centre);
    close(found.min, bounds.min);
    close(found.max, bounds.max);
}

/// A game with one model with the property `class` and the box x 1 to 3, z 2 to 5, and `classes`.
fn turned_install(classes: &str) -> Install {
    let install = Install::new();
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[
            (
                "house.p3d",
                model_with([1.0, 0.0, 2.0], [3.0, 1.0, 5.0], Some("house"), true),
            ),
            ("config.cpp", config("house", classes)),
        ],
    );
    install
}

#[test]
fn a_reversed_class_fits_its_box_too() {
    let install = turned_install(&class("Land_House", HOUSE, "reversed = 1;"));
    let catalog = install.open(&[]);

    let read = catalog.reader().read(HOUSE).unwrap();
    let bounds = catalog.model(HOUSE).unwrap().bounds;
    let found = box_of(&read.scene, read.centre);
    close(found.min, bounds.min);
    close(found.max, bounds.max);
    // the corner that the file has at x = 3 is at x = -3
    let xs: Vec<f32> = read
        .scene
        .triangles
        .iter()
        .flat_map(|triangle| triangle.positions)
        .map(|point| point[0])
        .collect();
    let least = xs.iter().copied().fold(f32::INFINITY, f32::min);
    let most = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!((least + 3.0).abs() < 1e-4, "the least x is {least}");
    assert!((most + 1.0).abs() < 1e-4, "the greatest x is {most}");
}

/// The class of the houses of `selected_install`, derived from `base` or from nothing.
fn land_house(base: &str) -> String {
    format!("class Land_House{base} {{ scope = 2; model = \"\\{HOUSE}\" }};")
}

/// A class body that makes the selection `body` red.
const RED: &str = "hiddenSelections[] = {\"body\"}; \
                   hiddenSelectionsTextures[] = {\"#(argb,8,8,3)color(1,0,0,1,CO)\"};";

/// A game with one model that has the `class` property `house` and the selection `body`, and the `CfgVehicles`
/// `classes`; `top` is the top level of its `config.cpp`.
fn selected_install(top: &str, classes: &str) -> Install {
    let install = Install::new();
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[
            (
                "house.p3d",
                model_with_look(
                    [0.0; 3],
                    [1.0; 3],
                    Some("house"),
                    true,
                    Look {
                        texture: "",
                        selection: Some("body"),
                    },
                ),
            ),
            ("config.cpp", config_with(top, "house", classes)),
        ],
    );
    install
}

#[test]
fn the_texture_of_the_class_is_used() {
    let install = selected_install("", &class("Land_House", HOUSE, RED));
    let catalog = install.open(&[]);

    let read = catalog.reader().read(HOUSE).unwrap();
    assert!(
        matches!(
            surface_of(&read.scene),
            Some(Surface::Colour([255, 0, 0, 255]))
        ),
        "{:?}",
        read.scene.surfaces
    );
}

#[test]
fn an_inherited_texture_of_the_class_is_used() {
    let classes = format!(
        "class HouseBase {{ {RED} }};\nclass Middle: HouseBase {{ }};\n{}",
        land_house(": Middle")
    );
    let install = selected_install("", &classes);
    let catalog = install.open(&[]);

    let read = catalog.reader().read(HOUSE).unwrap();
    assert!(
        matches!(
            surface_of(&read.scene),
            Some(Surface::Colour([255, 0, 0, 255]))
        ),
        "{:?}",
        read.scene.surfaces
    );
}

#[test]
fn a_base_outside_cfgvehicles_gives_the_texture_too() {
    // the core looks for a base class of a class at the top level as well
    let install = selected_install(
        &format!("class HouseBase {{ {RED} }};"),
        &land_house(": HouseBase"),
    );
    let catalog = install.open(&[]);

    let read = catalog.reader().read(HOUSE).unwrap();
    assert!(
        matches!(
            surface_of(&read.scene),
            Some(Surface::Colour([255, 0, 0, 255]))
        ),
        "{:?}",
        read.scene.surfaces
    );
}

#[test]
fn a_texture_of_a_mod_is_found() {
    let install = Install::new();
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[(
            "house.p3d",
            model_with_look(
                [0.0; 3],
                [1.0; 3],
                None,
                true,
                Look {
                    texture: "\\SomeMod\\red_co.paa",
                    selection: None,
                },
            ),
        )],
    );
    let textures = install.add_mod(
        "Textures",
        Some(7),
        "SomeMod",
        &[("red_co.paa", paa([255, 0, 0, 255]))],
    );
    let catalog = install.open(&[textures]);

    let read = catalog.reader().read(HOUSE).unwrap();
    let texture = read
        .scene
        .surfaces
        .iter()
        .find_map(|surface| match surface {
            Surface::Texture(image) => Some(image),
            _ => None,
        });
    let pixel = texture.unwrap().get_pixel(0, 0).0;
    assert!(pixel[0] > 200, "{pixel:?} is not red");
    assert!(pixel[1] < 60 && pixel[2] < 60, "{pixel:?} is not red");
    assert_eq!(pixel[3], 255);
}

#[test]
fn an_unknown_model_is_not_found() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let catalog = install.open(&[]);

    let path = "dz\\nowhere\\nothing.p3d";
    assert!(
        matches!(
            catalog.reader().read(path),
            Err(ModelSceneError::NotFound(asked)) if asked == path
        ),
        "not found"
    );
}

#[test]
fn a_damaged_model_is_an_error() {
    let install = Install::new();
    let bytes = model([0.0; 3], [2.0, 3.0, 4.0]);
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[("house.p3d", bytes.clone())],
    );
    let catalog = install.open(&[]);
    // the file is damaged after the catalog read it
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[("house.p3d", vec![0u8; bytes.len()])],
    );

    let read: Result<ModelScene, ModelSceneError> = catalog.reader().read(HOUSE);
    assert!(
        matches!(read, Err(ModelSceneError::Read { ref path, .. }) if path == HOUSE),
        "not an error of the read: {read:?}"
    );
}

#[test]
fn a_missing_texture_is_grey_and_no_error() {
    let install = Install::new();
    pack(
        &install.game,
        "addons/house.pbo",
        "DZ\\structures\\residential",
        &[(
            "house.p3d",
            model_with_look(
                [0.0; 3],
                [1.0; 3],
                None,
                true,
                Look {
                    texture: "\\dz\\data\\missing_co.paa",
                    selection: None,
                },
            ),
        )],
    );
    let catalog = install.open(&[]);

    let read = catalog.reader().read(HOUSE).unwrap();
    assert!(
        matches!(
            surface_of(&read.scene),
            Some(Surface::Colour([128, 128, 128, 255]))
        ),
        "{:?}",
        read.scene.surfaces
    );
}

#[test]
fn a_reader_reads_on_a_worker_thread() {
    let install = Install::new();
    pack(&install.game, "addons/a.pbo", "DZ\\a", &[("a.p3d", unit())]);
    let catalog = install.open(&[]);

    std::thread::scope(|scope| {
        let path = "dz\\a\\a.p3d";
        let read = scope.spawn(|| {
            let mut reader = catalog.reader();
            reader.read(path).map(|read| read.scene.triangles.len())
        });
        let read = read.join().unwrap();
        assert_eq!(read.unwrap(), 1);
    });
    send_sync::<ModelCatalog>();
}
