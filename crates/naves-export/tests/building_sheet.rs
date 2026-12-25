// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The contact sheet of the building models, on a synthetic model.

use naves_core::buildings::{BuildingModel, Category, Entrance, EntranceKind, Shape, Style};
use naves_core::flat::Rect;
use naves_export::building_catalog::shape::{Mesh, Meshes};
use naves_export::building_catalog::{Tags, parse_tags};
use naves_export::building_sheet::{drawing, page};

/// A wall in the plane x = 1, from z 0 to 4, 3 m high, whose zero is `lift` over the origin of the mesh.
fn wall(lift: f32) -> Meshes {
    let corner = |y: f32, z: f32| [1.0, y - lift, z];
    Meshes {
        collision: Mesh {
            positions: vec![
                corner(0.0, 0.0),
                corner(3.0, 0.0),
                corner(3.0, 4.0),
                corner(0.0, 4.0),
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            selections: Vec::new(),
        },
        roadway: None,
        lift,
    }
}

fn way(kind: EntranceKind, sill: f64) -> Entrance {
    Entrance {
        at: (1.0, 2.0),
        dir: (1.0, 0.0),
        width: 1.0,
        sill,
        stairs: false,
        kind,
    }
}

fn model(path: &str, category: Category) -> BuildingModel {
    BuildingModel {
        path: path.to_string(),
        shape: Shape {
            rect: Rect {
                centre: (1.0, 2.0),
                along: (1.0, 0.0),
                half: (3.0, 2.0),
            },
            outline: Vec::new(),
            height: 3.0,
            depth: 0.0,
            floor: None,
            entrances: vec![
                way(EntranceKind::Door, 0.25),
                way(EntranceKind::Opening, 0.5),
            ],
            enterable: true,
        },
        category,
        style: Style::Any,
        weight: 1.0,
        storeys: 1,
        usage: Vec::new(),
        loot: false,
    }
}

fn paths_of<'a>(svg: &'a str, class: &str) -> Option<&'a str> {
    let start = format!("class=\"{class}\" d=\"");
    let (_, rest) = svg.split_once(&start)?;
    rest.split_once('"').map(|(data, _)| data)
}

#[test]
fn the_walls_are_cut_over_the_zero_and_z_points_up() {
    for lift in [0.0, 1.5] {
        let svg = drawing(&model("a.p3d", Category::House), &wall(lift));
        // the diagonal of the wall is crossed at 1.2 m of 3 m
        assert_eq!(
            paths_of(&svg, "walls"),
            Some("M100 -160L100 -400M100 -160L100 0")
        );
        assert_eq!(paths_of(&svg, "edges"), Some("M100 -400L100 0"));
    }
}

#[test]
fn a_wall_under_the_cut_is_only_an_edge() {
    let mut meshes = wall(0.0);
    for position in &mut meshes.collision.positions {
        position[1] /= 3.0;
    }
    let svg = drawing(&model("a.p3d", Category::House), &meshes);
    assert_eq!(paths_of(&svg, "walls"), Some(""));
    assert_eq!(paths_of(&svg, "edges"), Some("M100 -400L100 0"));
}

#[test]
fn a_drawing_says_its_size_in_metres() {
    let svg = drawing(&model("a.p3d", Category::House), &wall(0.0));
    // the rectangle is 6 m x 4 m, with 2.5 m on each side
    assert!(svg.contains("viewBox=\"-450 -650 1100 900\""), "{svg}");
    assert!(svg.contains("--w:11.00;--h:9.00"), "{svg}");
}

#[test]
fn an_entrance_points_out_with_the_height_of_its_sill() {
    let svg = drawing(&model("a.p3d", Category::House), &wall(0.0));
    for (class, sill) in [("door", "0.25"), ("opening", "0.50")] {
        let (_, rest) = svg.split_once(&format!("<g class=\"{class}\">")).unwrap();
        let (mark, _) = rest.split_once("</g>").unwrap();
        assert!(mark.contains("M100 -200L180 -200"), "{mark}");
        assert!(mark.contains(&format!(">{sill}</text>")), "{mark}");
    }
}

#[test]
fn the_page_has_the_special_models_last_and_names_the_excluded() {
    let models = [
        (model(r"a\tower.p3d", Category::Special), wall(0.0)),
        (model(r"a\hut.p3d", Category::Hut), wall(0.0)),
    ];
    let tags =
        parse_tags("[model.'a\\hut.p3d']\nweight = 0.5\n[model.'a\\wreck.p3d']\nexclude = true\n")
            .unwrap();
    let page = page(&models, &tags, &[]);
    let at = |text: &str| {
        page.find(text)
            .unwrap_or_else(|| panic!("no {text} in {page}"))
    };
    let order = [
        at("<section id=\"hut\">"),
        at(r#"">a\hut.p3d</code>"#),
        at("<section id=\"special\">"),
        at(r#"">a\tower.p3d</code>"#),
        at("<section id=\"excluded\">"),
        at(r#"">a\wreck.p3d</code>"#),
    ];
    assert!(order.is_sorted(), "{order:?}");
    assert!(page.contains("Tag file sets weight (weight 0.5)"));
    assert!(!page.contains("{{"));
}

#[test]
fn texts_of_the_files_cannot_add_markup() {
    let bad = "a\\<script>\"&{{nav}}.p3d";
    let mut hostile = model(bad, Category::Shed);
    hostile.usage = vec!["<b>".to_string()];
    let warnings = ["<img src=x>".to_string()];
    let page = page(&[(hostile, wall(0.0))], &Tags::default(), &warnings);
    assert_eq!(page.matches("<script>").count(), 1);
    assert!(page.contains("a\\&lt;script&gt;&quot;&amp;{{nav}}.p3d"));
    assert!(!page.contains("<b>,") && page.contains("Used in &lt;b&gt;"));
    assert!(!page.contains("<img"));
}

#[test]
fn the_page_loads_nothing() {
    let page = page(
        &[(model("a.p3d", Category::House), wall(0.0))],
        &Tags::default(),
        &[],
    );
    for sign in ["http:", "https:", "src=", "url(", "<link", "@import"] {
        assert!(!page.contains(sign), "{sign}");
    }
}
