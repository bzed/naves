// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The contact sheet of the building models, on a synthetic model.

use naves_core::buildings::{BuildingModel, Category, Entrance, EntranceKind, Shape, Style};
use naves_core::flat::Rect;
use naves_export::building_catalog::shape::{Mesh, Meshes};
use naves_export::building_catalog::{Tags, parse_tags};
use naves_export::building_sheet::{Entry, drawing, page};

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
        palace: None,
        set: None,
        places: Vec::new(),
        climate: None,
        purpose: None,
        usage: Vec::new(),
        loot: false,
        archive: String::new(),
    }
}

fn entry(path: &str, category: Category) -> Entry {
    Entry {
        model: model(path, category),
        meshes: wall(0.0),
        pictures: Vec::new(),
        size: None,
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
    // the rectangle is 6 m x 4 m, with 4.4 m on each side
    assert!(svg.contains("viewBox=\"-640 -840 1480 1280\""), "{svg}");
    assert!(svg.contains("--w:14.80;--h:12.80"), "{svg}");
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
        entry(r"a\tower.p3d", Category::Special),
        entry(r"a\hut.p3d", Category::Hut),
    ];
    let tags =
        parse_tags("[model.'a\\hut.p3d']\nweight = 0.5\n[model.'a\\wreck.p3d']\nexclude = true\n")
            .unwrap();
    let page = page(&models, &tags, &[], &[]);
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
    let mut hostile = entry(bad, Category::Shed);
    hostile.model.usage = vec!["<b>".to_string()];
    let warnings = ["<img src=x>".to_string()];
    let notes = ["<img src=y>{{body}}".to_string()];
    let page = page(&[hostile], &Tags::default(), &notes, &warnings);
    assert_eq!(page.matches("<script>").count(), 1);
    assert!(page.contains("a\\&lt;script&gt;&quot;&amp;{{nav}}.p3d"));
    assert!(!page.contains("<b>,") && page.contains("Used in &lt;b&gt;"));
    assert!(!page.contains("<img"));
}

#[test]
fn the_page_loads_nothing_but_its_pictures() {
    let mut shown = entry("a.p3d", Category::House);
    shown.pictures = vec!["pictures/a-front.png".to_string()];
    let page = page(&[shown], &Tags::default(), &[], &[]);
    for sign in ["http:", "https:", "url(", "<link", "@import"] {
        assert!(!page.contains(sign), "{sign}");
    }
    assert_eq!(page.matches("src=").count(), 1);
    assert!(page.contains("<img src=\"pictures/a-front.png\" loading=\"lazy\""));
}

#[test]
fn a_floor_that_is_missing_or_far_from_the_lowest_sill_stands_out() {
    // the lowest sill is at 0.25 m
    for (floor, says, marked) in [
        (Some(0.25), "Floor 0.25 m, foundation 1.50 m deep", 0),
        (Some(-0.3), "Floor -0.30 m, foundation 1.50 m deep", 0),
        (Some(-0.4), "Floor -0.40 m, foundation 1.50 m deep", 1),
        (Some(0.9), "Floor 0.90 m, foundation 1.50 m deep", 1),
        (None, "Floor unknown, foundation 1.50 m deep", 1),
    ] {
        let mut shown = entry("a.p3d", Category::House);
        shown.model.shape.floor = floor;
        shown.model.shape.depth = 1.5;
        let page = page(&[shown], &Tags::default(), &[], &[]);
        assert!(page.contains(says), "{floor:?}");
        assert!(
            page.contains(&format!("data-floor=\"{marked}\"")),
            "{floor:?}"
        );
    }
}

#[test]
fn a_visible_mesh_much_larger_than_the_outline_stands_out() {
    let with = |size| {
        let mut shown = entry("a.p3d", Category::House);
        shown.model.shape.outline = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
        shown.model.shape.depth = 1.0;
        shown.size = Some(size);
        page(&[shown], &Tags::default(), &[], &[])
    };
    // the outline is 10 m x 6 m, 3 m high with 1 m of foundation
    let roof = with([11.0, 4.5, 7.5]);
    assert!(roof.contains("data-apart=\"0\""));
    assert!(roof.contains("Visible: x 11.0, z 7.5, y 4.5 m<br>Outline: x 10.0, z 6.0, y 4.0 m"));
    for ramp in [[10.0, 4.0, 9.0], [7.0, 4.0, 6.0], [10.0, 7.0, 6.0]] {
        assert!(with(ramp).contains("data-apart=\"1\""), "{ramp:?}");
    }
}
