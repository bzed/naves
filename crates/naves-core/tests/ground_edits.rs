// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `edits/ground.toml`: the ground classes and soft edges the user painted.

use naves_core::edits::{
    By, ClassSet, EdgeSet, EditsError, GroundArea, GroundEdit, GroundEdits, GroundStroke,
    MAX_SHAPE_POINTS, MAX_SHAPES, MAX_STROKE_POINTS, MAX_STROKES, NewGroundArea, NewGroundStroke,
    apply_ground_edits,
};
use naves_core::heightmap::MapGeo;
use naves_core::project::{Project, Scale};
use naves_core::surface::{SurfaceClass, SurfaceGrid, edge_units};

fn pts(n: usize) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            #[expect(clippy::cast_precision_loss, reason = "small test index")]
            let f = i as f64;
            (47.5 + f * 0.0001, 12.9 + (f * f) * 0.00001)
        })
        .collect()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the field a class goes into is an Option"
)]
fn paint(class: SurfaceClass) -> Option<ClassSet> {
    Some(ClassSet::Class(class))
}

fn stroke(class: Option<ClassSet>, edge_m: Option<EdgeSet>) -> NewGroundStroke {
    NewGroundStroke {
        points: pts(3),
        radius_m: 12.0,
        class,
        edge_m,
        by: By::User,
    }
}

fn area(class: Option<ClassSet>, edge_m: Option<EdgeSet>) -> NewGroundArea {
    NewGroundArea {
        ring: pts(4),
        class,
        edge_m,
        by: By::Ai,
    }
}

fn with_stroke(id: u64, new: NewGroundStroke) -> GroundEdits {
    let mut edits = GroundEdits {
        next_id: id + 1,
        ..GroundEdits::default()
    };
    edits.strokes.push(GroundStroke::from_new(id, new));
    edits
}

fn with_area(id: u64, new: NewGroundArea) -> GroundEdits {
    let mut edits = GroundEdits {
        next_id: id + 1,
        ..GroundEdits::default()
    };
    edits.areas.push(GroundArea::from_new(id, new));
    edits
}

fn invalid_what(r: Result<impl std::fmt::Debug, EditsError>) -> String {
    match r {
        Err(EditsError::Invalid { what, .. }) => what,
        Err(other) => format!("not Invalid: {other}"),
        Ok(value) => format!("no error: {value:?}"),
    }
}

#[test]
fn round_trip() {
    let mut edits = GroundEdits::default();
    assert_eq!(
        edits
            .add_stroke(stroke(
                paint(SurfaceClass::Tarmac),
                Some(EdgeSet::Metres(0.0))
            ))
            .unwrap(),
        1
    );
    assert_eq!(
        edits
            .add_area(area(paint(SurfaceClass::Meadow), None))
            .unwrap(),
        2
    );
    assert_eq!(
        edits.add_stroke(stroke(None, Some(EdgeSet::Auto))).unwrap(),
        3
    );
    assert_eq!(
        edits
            .add_area(area(Some(ClassSet::Auto), Some(EdgeSet::Metres(4.5))))
            .unwrap(),
        4
    );
    assert_eq!(edits.next_id, 5);

    let dir = tempfile::tempdir().unwrap();
    edits.save(dir.path()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("edits/ground.toml")).unwrap();
    assert!(
        text.contains("[[stroke]]") && text.contains("[[area]]"),
        "{text}"
    );
    assert!(text.contains("class = \"tarmac\""), "{text}");
    assert!(text.contains("class = \"auto\""), "{text}");
    assert!(text.contains("edge_m = \"auto\""), "{text}");
    assert!(text.contains("edge_m = 4.5"), "{text}");
    assert_eq!(GroundEdits::load(dir.path()).unwrap(), edits);

    // saved in id order, whatever order the edits are held in
    let mut unordered = edits.clone();
    unordered.strokes.reverse();
    unordered.areas.reverse();
    unordered.save(dir.path()).unwrap();
    let sorted = std::fs::read_to_string(dir.path().join("edits/ground.toml")).unwrap();
    assert_eq!(sorted, text);
    assert_eq!(GroundEdits::load(dir.path()).unwrap(), edits);
}

#[test]
fn edit_needs_class_or_edge() {
    let mut edits = GroundEdits::default();
    assert!(edits.add_stroke(stroke(None, None)).is_err());
    assert!(edits.add_area(area(None, None)).is_err());
    assert_eq!(edits, GroundEdits::default());

    let text =
        "format = 1\nnext_id = 2\n[[stroke]]\nid = 1\npoints = [[47.5, 12.9]]\nradius_m = 5.0\n";
    assert_eq!(invalid_what(GroundEdits::parse(text)), "stroke 1");
    let text = "format = 1\nnext_id = 3\n[[area]]\nid = 2\nring = [[47.5, 12.9], [47.6, 12.9], [47.6, 12.91]]\n";
    assert_eq!(invalid_what(GroundEdits::parse(text)), "area 2");

    // one of the two is enough
    let edge_only = "format = 1\nnext_id = 2\n[[stroke]]\nid = 1\npoints = [[47.5, 12.9]]\nradius_m = 5.0\nedge_m = 2.0\n";
    assert!(GroundEdits::parse(edge_only).is_ok());
    let class_only = "format = 1\nnext_id = 2\n[[stroke]]\nid = 1\npoints = [[47.5, 12.9]]\nradius_m = 5.0\nclass = \"soil\"\n";
    assert!(GroundEdits::parse(class_only).is_ok());
}

#[test]
fn unknown_class_is_error() {
    assert_eq!(SurfaceClass::from_id("swamp"), None);
    assert_eq!(SurfaceClass::from_id(""), None);
    assert_eq!(SurfaceClass::from_id("Tarmac"), None);
    assert_eq!(SurfaceClass::from_id("auto"), None);

    let text = "format = 1\nnext_id = 2\n[[area]]\nid = 1\nring = [[47.5, 12.9], [47.6, 12.9], [47.6, 12.91]]\nclass = \"swamp\"\n";
    match GroundEdits::parse(text) {
        Err(EditsError::Parse(error)) => assert!(error.to_string().contains("swamp"), "{error}"),
        other => panic!("not a parse error: {other:?}"),
    }
    let text = "format = 1\nnext_id = 2\n[[area]]\nid = 1\nring = [[47.5, 12.9], [47.6, 12.9], [47.6, 12.91]]\nclass = 3\n";
    assert!(GroundEdits::parse(text).is_err());
    // a word other than "auto" is no edge width
    let text = "format = 1\nnext_id = 2\n[[area]]\nid = 1\nring = [[47.5, 12.9], [47.6, 12.9], [47.6, 12.91]]\nedge_m = \"wide\"\n";
    assert!(GroundEdits::parse(text).is_err());
}

#[test]
fn limits() {
    let mut edits = GroundEdits::default();
    let mut s = stroke(paint(SurfaceClass::Grass), None);
    s.radius_m = 0.4;
    assert!(edits.add_stroke(s).is_err());
    let mut s = stroke(paint(SurfaceClass::Grass), None);
    s.radius_m = 501.0;
    assert!(edits.add_stroke(s).is_err());
    let mut s = stroke(paint(SurfaceClass::Grass), None);
    s.points = pts(MAX_STROKE_POINTS + 1);
    assert!(edits.add_stroke(s).is_err());
    let mut s = stroke(paint(SurfaceClass::Grass), None);
    s.points[1].0 = f64::NAN;
    assert!(edits.add_stroke(s).is_err());
    let wide = area(paint(SurfaceClass::Meadow), Some(EdgeSet::Metres(32.5)));
    assert!(edits.add_area(wide).is_err());
    let narrow = area(paint(SurfaceClass::Meadow), Some(EdgeSet::Metres(-0.5)));
    assert!(edits.add_area(narrow).is_err());
    let mut a = area(paint(SurfaceClass::Meadow), None);
    a.ring = pts(MAX_SHAPE_POINTS + 1);
    assert!(edits.add_area(a).is_err());
    let mut a = area(paint(SurfaceClass::Meadow), None);
    a.ring[0].0 = 91.0;
    assert!(edits.add_area(a).is_err());
    assert_eq!(edits, GroundEdits::default());

    // the same through the file, so that `what` names the stroke or area
    let mut narrow = stroke(paint(SurfaceClass::Grass), None);
    narrow.radius_m = 0.4;
    assert_eq!(invalid_what(with_stroke(7, narrow).validate()), "stroke 7");
    let mut far = stroke(paint(SurfaceClass::Grass), None);
    far.points = pts(MAX_STROKE_POINTS + 1);
    assert_eq!(invalid_what(with_stroke(7, far).validate()), "stroke 7");
    let mut nan = stroke(paint(SurfaceClass::Grass), None);
    nan.points[0].1 = f64::NAN;
    assert_eq!(invalid_what(with_stroke(7, nan).validate()), "stroke 7");
    let mut wide = area(paint(SurfaceClass::Meadow), None);
    wide.edge_m = Some(EdgeSet::Metres(32.5));
    assert_eq!(invalid_what(with_area(7, wide).validate()), "area 7");
    let mut big = area(paint(SurfaceClass::Meadow), None);
    big.ring = pts(MAX_SHAPE_POINTS + 1);
    assert_eq!(invalid_what(with_area(7, big).validate()), "area 7");

    // ten thousand edits are the most a file may hold
    let most_strokes = u64::try_from(MAX_STROKES).unwrap();
    let mut many = GroundEdits {
        next_id: most_strokes + 2,
        ..GroundEdits::default()
    };
    for id in 1..=most_strokes {
        many.strokes.push(GroundStroke::from_new(
            id,
            stroke(paint(SurfaceClass::Grass), None),
        ));
    }
    assert!(many.validate().is_ok());
    many.strokes.push(GroundStroke::from_new(
        most_strokes + 1,
        stroke(paint(SurfaceClass::Grass), None),
    ));
    assert_eq!(invalid_what(many.validate()), "file");

    let most_areas = u64::try_from(MAX_SHAPES).unwrap();
    let mut many = GroundEdits {
        next_id: most_areas + 2,
        ..GroundEdits::default()
    };
    for id in 1..=most_areas {
        many.areas.push(GroundArea::from_new(
            id,
            area(paint(SurfaceClass::Meadow), None),
        ));
    }
    assert!(many.validate().is_ok());
    many.areas.push(GroundArea::from_new(
        most_areas + 1,
        area(paint(SurfaceClass::Meadow), None),
    ));
    assert_eq!(invalid_what(many.validate()), "file");

    let text = "format = 1\nnext_id = 2\n[[stroke]]\nid = 1\npoints = [[47.5, 12.9]]\nradius_m = 0.4\nclass = \"grass\"\n";
    assert!(GroundEdits::parse(text).is_err());
    let text = text.replace("0.4", "0.5");
    assert!(GroundEdits::parse(&text).is_ok());
    assert!(GroundEdits::parse(&text.replace("12.9]]", "nan]]")).is_err());
}

#[test]
fn whole_number_edge_is_metres() {
    let area = |edge: &str| {
        format!(
            "format = 1\nnext_id = 2\n[[area]]\nid = 1\nring = [[47.5, 12.9], [47.6, 12.9], [47.6, 12.91]]\nedge_m = {edge}\n"
        )
    };
    let edits = GroundEdits::parse(&area("4")).unwrap();
    assert_eq!(edits.areas[0].edge_m, Some(EdgeSet::Metres(4.0)));
    assert!(GroundEdits::parse(&area("33")).is_err());
    assert!(GroundEdits::parse(&area("-1")).is_err());
}

#[test]
fn area_needs_three_distinct_points() {
    let mut edits = GroundEdits::default();
    let mut two = area(paint(SurfaceClass::Meadow), None);
    two.ring = pts(2);
    assert!(edits.add_area(two).is_err());
    let mut three_with_a_double = area(paint(SurfaceClass::Meadow), None);
    three_with_a_double.ring = vec![(47.5, 12.9), (47.6, 12.9), (47.5, 12.9)];
    assert!(edits.add_area(three_with_a_double).is_err());
    assert_eq!(edits, GroundEdits::default());

    let text = "format = 1\nnext_id = 2\n[[area]]\nid = 1\nring = [[47.5, 12.9], [47.6, 12.9]]\nclass = \"meadow\"\n";
    assert_eq!(invalid_what(GroundEdits::parse(text)), "area 1");
    let text = "format = 1\nnext_id = 2\n[[area]]\nid = 1\nring = [[47.5, 12.9], [47.6, 12.9], [47.5, 12.9]]\nclass = \"meadow\"\n";
    assert_eq!(invalid_what(GroundEdits::parse(text)), "area 1");
}

#[test]
fn one_point_stroke_is_valid() {
    let mut edits = GroundEdits::default();
    let mut one = stroke(paint(SurfaceClass::Sand), None);
    one.points = pts(1);
    one.radius_m = 8.0;
    let id = edits.add_stroke(one).unwrap();
    assert_eq!(id, 1);
    assert_eq!(edits.strokes[0].points.len(), 1);

    let text = "format = 1\nnext_id = 2\n[[stroke]]\nid = 1\npoints = [[47.5, 12.9]]\nradius_m = 8.0\nclass = \"sand\"\n";
    let parsed = GroundEdits::parse(text).unwrap();
    assert_eq!(parsed, edits);
}

#[test]
fn ids_unique_and_below_next_id() {
    let mut twice = GroundEdits {
        next_id: 3,
        ..GroundEdits::default()
    };
    twice.strokes.push(GroundStroke::from_new(
        2,
        stroke(paint(SurfaceClass::Grass), None),
    ));
    twice.areas.push(GroundArea::from_new(
        2,
        area(paint(SurfaceClass::Meadow), None),
    ));
    assert_eq!(invalid_what(twice.validate()), "area 2");

    let zero = with_stroke(0, stroke(paint(SurfaceClass::Grass), None));
    assert_eq!(invalid_what(zero.validate()), "stroke 0");

    let mut late = with_stroke(3, stroke(paint(SurfaceClass::Grass), None));
    late.next_id = 3;
    assert_eq!(invalid_what(late.validate()), "stroke 3");

    let text = "format = 1\nnext_id = 2\n[[area]]\nid = 1\nring = [[47.5, 12.9], [47.6, 12.9], [47.6, 12.91]]\nclass = \"meadow\"\n[[stroke]]\nid = 1\npoints = [[47.5, 12.9]]\nradius_m = 5.0\nclass = \"grass\"\n";
    // the strokes are checked first, so the area is the one that repeats an id
    assert_eq!(invalid_what(GroundEdits::parse(text)), "area 1");

    let text = "format = 2\nnext_id = 1\n";
    assert_eq!(invalid_what(GroundEdits::parse(text)), "file");
}

#[test]
fn in_order_merges_by_id() {
    let mut edits = GroundEdits::default();
    let a = edits
        .add_stroke(stroke(paint(SurfaceClass::Tarmac), None))
        .unwrap();
    let b = edits
        .add_area(area(paint(SurfaceClass::Meadow), None))
        .unwrap();
    let c = edits
        .add_stroke(stroke(paint(SurfaceClass::Soil), None))
        .unwrap();
    let ids: Vec<u64> = edits
        .in_order()
        .into_iter()
        .map(|edit| match edit {
            GroundEdit::Stroke(stroke) => stroke.id,
            GroundEdit::Area(area) => area.id,
        })
        .collect();
    assert_eq!(ids, vec![a, b, c]);

    // a set that is held out of order still replays in id order
    let mut shuffled = edits.clone();
    shuffled.strokes.reverse();
    shuffled.areas.reverse();
    let ids: Vec<u64> = shuffled
        .in_order()
        .into_iter()
        .map(|edit| match edit {
            GroundEdit::Stroke(stroke) => stroke.id,
            GroundEdit::Area(area) => area.id,
        })
        .collect();
    assert_eq!(ids, vec![a, b, c]);

    edits.delete(b).unwrap();
    assert_eq!(edits.in_order().len(), 2);
}

#[test]
fn replace_and_delete_leave_the_set_unchanged_on_error() {
    let mut edits = GroundEdits::default();
    let id = edits
        .add_area(area(paint(SurfaceClass::Meadow), None))
        .unwrap();
    edits
        .add_stroke(stroke(paint(SurfaceClass::Tarmac), None))
        .unwrap();
    let before = edits.clone();

    let mut bad = area(paint(SurfaceClass::Soil), None);
    bad.ring = pts(2);
    assert_eq!(invalid_what(edits.replace_area(id, bad)), "area 1");
    let other = area(paint(SurfaceClass::Soil), None);
    assert_eq!(invalid_what(edits.replace_area(99, other)), "area 99");
    assert_eq!(invalid_what(edits.delete(99)), "element 99");
    assert_eq!(edits, before);

    // the id and the place in the order stay
    edits
        .replace_area(
            id,
            area(paint(SurfaceClass::Snow), Some(EdgeSet::Metres(0.0))),
        )
        .unwrap();
    let order: Vec<u64> = edits.in_order().iter().map(|edit| edit.id()).collect();
    assert_eq!(order, vec![1, 2]);
    assert_eq!(edits.areas.len(), 1);
    assert_eq!(edits.areas[0].id, id);
    assert_eq!(edits.areas[0].class, paint(SurfaceClass::Snow));
    assert_eq!(edits.areas[0].by, By::Ai);

    edits.delete(id).unwrap();
    assert_eq!(edits.areas, Vec::new());
    assert_eq!(edits.strokes.len(), 1);
}

#[test]
fn missing_file_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        GroundEdits::load(dir.path()).unwrap(),
        GroundEdits::default()
    );
    assert_eq!(GroundEdits::default().next_id, 1);
    assert_eq!(GroundEdits::default().format, 1);
}

#[test]
fn class_ids_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let mut ids: Vec<&str> = Vec::new();
    for class in SurfaceClass::ALL {
        assert_eq!(
            SurfaceClass::from_id(class.id()),
            Some(class),
            "{}",
            class.id()
        );
        assert!(!ids.contains(&class.id()), "{} is used twice", class.id());
        ids.push(class.id());

        let mut edits = GroundEdits::default();
        edits.add_area(area(paint(class), None)).unwrap();
        edits.save(dir.path()).unwrap();
        let text = std::fs::read_to_string(dir.path().join("edits/ground.toml")).unwrap();
        assert!(
            text.contains(&format!("class = \"{}\"", class.id())),
            "{text}"
        );
        assert_eq!(GroundEdits::load(dir.path()).unwrap(), edits);
    }
    assert_eq!(ids.len(), SurfaceClass::ALL.len());
}

// Applying the edits to a ground grid: `apply_ground_edits`.

/// Side of the map the tests below paint on, in metres.
const MAP_M: f64 = 256.0;
/// Side of a ground cell, in metres.
const CELL_M: f64 = 4.0;
/// Cells per side of the grid of [`MAP_M`].
const GRID: u32 = 64;
/// The project's `[ground] edge_m` the tests pass.
const DEFAULT_EDGE: f64 = 4.0;

/// A project centred on the test area whose map is [`MAP_M`] metres wide on the map's scale.
fn project() -> Project {
    let mut p = Project::new("ground", 47.585, 12.965, MAP_M);
    p.scale.horizontal = 1.0;
    p.scale.height = 1.0;
    p
}

#[expect(
    clippy::unwrap_used,
    reason = "test helper; failing loudly is the point"
)]
fn frame(p: &Project) -> MapGeo {
    MapGeo::new(p).unwrap()
}

/// A grid of side `side` cells with the class `class` everywhere and a hard edge.
fn flat(side: u32, class: SurfaceClass) -> SurfaceGrid {
    SurfaceGrid::from_fn(side, CELL_M, |_, _| class)
}

/// Latitude and longitude of the map position (`x`, `y`) of `p`.
#[expect(
    clippy::unwrap_used,
    reason = "test helper; failing loudly is the point"
)]
fn geo(p: &Project, x: f64, y: f64) -> (f64, f64) {
    frame(p).to_geo(x, y).unwrap()
}

/// The map positions in map metres as latitudes and longitudes of `p`.
fn geos(p: &Project, points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    points.iter().map(|&(x, y)| geo(p, x, y)).collect()
}

/// The grid index of the cell nearest the map position (`x`, `y`).
#[expect(
    clippy::unwrap_used,
    reason = "test helper; failing loudly is the point"
)]
fn cell(grid: &SurfaceGrid, x: f64, y: f64) -> usize {
    let (col, row) = grid.cell_at(x, y);
    grid.cell_index(col, row).unwrap()
}

/// Whether the cell in column `col` of row `row` is marked as edited.
fn edited_at(grid: &SurfaceGrid, col: u32, row: u32) -> bool {
    grid.cell_index(col, row)
        .is_some_and(|index| grid.is_edited(index))
}

/// How many cells of `grid` are marked as edited.
fn edited_cells(grid: &SurfaceGrid) -> usize {
    (0..grid.size)
        .map(|row| {
            (0..grid.size)
                .filter(|&col| edited_at(grid, col, row))
                .count()
        })
        .sum()
}

/// The rows of `grid` that hold at least one edited cell.
fn edited_rows(grid: &SurfaceGrid) -> Vec<u32> {
    (0..grid.size)
        .filter(|&row| (0..grid.size).any(|col| edited_at(grid, col, row)))
        .collect()
}

fn ground_stroke(
    points: Vec<(f64, f64)>,
    radius_m: f64,
    class: Option<ClassSet>,
    edge_m: Option<EdgeSet>,
) -> NewGroundStroke {
    NewGroundStroke {
        points,
        radius_m,
        class,
        edge_m,
        by: By::User,
    }
}

fn ground_area(
    ring: Vec<(f64, f64)>,
    class: Option<ClassSet>,
    edge_m: Option<EdgeSet>,
) -> NewGroundArea {
    NewGroundArea {
        ring,
        class,
        edge_m,
        by: By::User,
    }
}

#[test]
fn later_edit_wins() {
    let p = project();
    let mut edits = GroundEdits::default();
    edits
        .add_stroke(ground_stroke(
            geos(&p, &[(64.0, 128.0), (192.0, 128.0)]),
            8.0,
            paint(SurfaceClass::Tarmac),
            None,
        ))
        .unwrap();
    let square = geos(
        &p,
        &[(96.0, 96.0), (160.0, 96.0), (160.0, 160.0), (96.0, 160.0)],
    );
    edits
        .add_area(ground_area(square, paint(SurfaceClass::Meadow), None))
        .unwrap();

    let mut grid = flat(GRID, SurfaceClass::Grass);
    let report = apply_ground_edits(&mut grid, &edits, &frame(&p), &p.scale, DEFAULT_EDGE);
    assert_eq!(report.applied, 2);
    assert!(report.off_map.is_empty(), "{report:?}");
    assert!(report.unprojected.is_empty(), "{report:?}");

    // the area comes later, so it wins where the two overlap
    let middle = cell(&grid, 128.0, 128.0);
    assert_eq!(grid.class_of(middle), Some(SurfaceClass::Meadow));
    assert!(grid.is_edited(middle));
    // the stroke keeps what the area does not cover
    assert_eq!(grid.at(72.0, 128.0), SurfaceClass::Tarmac);
    // and nothing else changed
    let away = cell(&grid, 40.0, 128.0);
    assert_eq!(grid.class_of(away), Some(SurfaceClass::Grass));
    assert!(!grid.is_edited(away));
    // the area's 16 x 16 cells and the parts of the stroke outside it
    let square = (160 - 96) / 4 * (160 - 96) / 4;
    let edited = edited_cells(&grid);
    assert!(
        edited > square,
        "{edited} cells, the area alone has {square}"
    );
}

#[test]
fn class_only_keeps_edge() {
    let p = project();
    let mut edits = GroundEdits::default();
    let square = geos(
        &p,
        &[(96.0, 96.0), (160.0, 96.0), (160.0, 160.0), (96.0, 160.0)],
    );
    edits
        .add_area(ground_area(square, paint(SurfaceClass::Soil), None))
        .unwrap();

    let mut grid = flat(GRID, SurfaceClass::Grass);
    grid.fill_edge(edge_units(8.0));
    let report = apply_ground_edits(&mut grid, &edits, &frame(&p), &p.scale, DEFAULT_EDGE);
    assert_eq!(report.applied, 1);

    let inside = cell(&grid, 128.0, 128.0);
    assert_eq!(grid.class_of(inside), Some(SurfaceClass::Soil));
    assert!(grid.is_edited(inside));
    // the width of the band stays what the build gave the cells
    assert_eq!(grid.edge_of(inside), edge_units(8.0));

    let outside = cell(&grid, 20.0, 20.0);
    assert_eq!(grid.class_of(outside), Some(SurfaceClass::Grass));
    assert!(!grid.is_edited(outside));
    assert_eq!(grid.edge_of(outside), edge_units(8.0));
}

#[test]
fn edge_only_keeps_class() {
    let p = project();
    let mut edits = GroundEdits::default();
    let square = geos(
        &p,
        &[(96.0, 96.0), (160.0, 96.0), (160.0, 160.0), (96.0, 160.0)],
    );
    edits
        .add_area(ground_area(square, None, Some(EdgeSet::Metres(1.0))))
        .unwrap();

    let mut grid = flat(GRID, SurfaceClass::Grass);
    grid.fill_edge(edge_units(8.0));
    let report = apply_ground_edits(&mut grid, &edits, &frame(&p), &p.scale, DEFAULT_EDGE);
    assert_eq!(report.applied, 1);

    let inside = cell(&grid, 128.0, 128.0);
    assert_eq!(grid.class_of(inside), Some(SurfaceClass::Grass));
    assert_eq!(grid.edge_of(inside), edge_units(1.0));
    // the class did not change, so the cell is not edited: the palette keeps its slots
    assert!(!grid.is_edited(inside));

    let outside = cell(&grid, 20.0, 20.0);
    assert_eq!(grid.edge_of(outside), edge_units(8.0));
    assert!(!grid.is_edited(outside));
}

/// The grid `class` gives when the edits of [`eraser`] are applied to it.
fn erased(class: SurfaceClass, edits: &GroundEdits, frame: &MapGeo, scale: &Scale) -> SurfaceGrid {
    let mut grid = flat(GRID, class);
    let report = apply_ground_edits(&mut grid, edits, frame, scale, DEFAULT_EDGE);
    assert_eq!(report.applied, 2, "{report:?}");
    grid
}

#[test]
fn eraser_restores_current_automatic_class() {
    let p = project();
    let path = geos(&p, &[(80.0, 128.0), (176.0, 128.0)]);
    let mut edits = GroundEdits::default();
    edits
        .add_stroke(ground_stroke(
            path.clone(),
            20.0,
            paint(SurfaceClass::Tarmac),
            Some(EdgeSet::Metres(0.0)),
        ))
        .unwrap();
    // the eraser: the class the build decided, and the project's own width again
    edits
        .add_stroke(ground_stroke(
            path,
            20.0,
            Some(ClassSet::Auto),
            Some(EdgeSet::Auto),
        ))
        .unwrap();

    let frame = frame(&p);
    let grass = erased(SurfaceClass::Grass, &edits, &frame, &p.scale);
    let rock = erased(SurfaceClass::Rock, &edits, &frame, &p.scale);

    // each grid gets back its own automatic class, not the one of the other grid
    let inside = cell(&grass, 128.0, 128.0);
    assert_eq!(grass.class_of(inside), Some(SurfaceClass::Grass));
    assert_eq!(
        rock.class_of(cell(&rock, 128.0, 128.0)),
        Some(SurfaceClass::Rock)
    );
    // erased cells are no longer edited ones
    assert!(!grass.is_edited(inside));
    assert!(!rock.is_edited(cell(&rock, 128.0, 128.0)));
    // and the edge is the project's width again
    assert_eq!(grass.edge_of(inside), edge_units(DEFAULT_EDGE));
}

#[test]
fn tiny_stroke_covers_one_cell() {
    let p = project();
    let mut edits = GroundEdits::default();
    // a brush thinner than a cell still covers the cell under it
    edits
        .add_stroke(ground_stroke(
            geos(&p, &[(129.0, 130.0), (131.0, 130.0)]),
            0.5,
            paint(SurfaceClass::Sand),
            None,
        ))
        .unwrap();

    let mut grid = flat(GRID, SurfaceClass::Grass);
    let report = apply_ground_edits(&mut grid, &edits, &frame(&p), &p.scale, DEFAULT_EDGE);
    assert_eq!(report.applied, 1);
    assert_eq!(edited_cells(&grid), 1);
    assert_eq!(grid.at(130.0, 130.0), SurfaceClass::Sand);
}

#[test]
fn one_point_stroke_covers_cells() {
    let p = project();
    let mut edits = GroundEdits::default();
    edits
        .add_stroke(ground_stroke(
            geos(&p, &[(130.0, 130.0)]),
            12.0,
            paint(SurfaceClass::Soil),
            None,
        ))
        .unwrap();

    let mut grid = flat(GRID, SurfaceClass::Grass);
    let report = apply_ground_edits(&mut grid, &edits, &frame(&p), &p.scale, DEFAULT_EDGE);
    assert_eq!(report.applied, 1);
    assert_eq!(grid.at(130.0, 130.0), SurfaceClass::Soil);
    // the brush is a disc: 8 m out is covered, 16 m out is not
    assert_eq!(grid.at(138.0, 130.0), SurfaceClass::Soil);
    assert_eq!(grid.at(146.0, 130.0), SurfaceClass::Grass);
    assert!(edited_cells(&grid) > 1);
}

#[test]
fn radius_follows_horizontal_scale() {
    // the same brush in real metres covers half the width on a map drawn at half scale
    let half = {
        let mut p = Project::new("half", 47.585, 12.965, MAP_M / 0.5);
        p.scale.horizontal = 0.5;
        p.scale.height = 1.0;
        p
    };
    let rows = |p: &Project| {
        let mut edits = GroundEdits::default();
        edits
            .add_stroke(ground_stroke(
                geos(p, &[(64.0, 128.0), (192.0, 128.0)]),
                40.0,
                paint(SurfaceClass::Tarmac),
                None,
            ))
            .unwrap();
        let mut grid = flat(GRID, SurfaceClass::Grass);
        let report = apply_ground_edits(&mut grid, &edits, &frame(p), &p.scale, DEFAULT_EDGE);
        assert_eq!(report.applied, 1);
        assert_eq!(p.map_size_m(), MAP_M);
        edited_rows(&grid).len()
    };
    let wide = rows(&project());
    let narrow = rows(&half);
    assert!(wide > 4, "{wide}");
    assert_eq!(narrow * 2, wide, "{narrow} rows of {wide}");
}

#[test]
fn survives_centre_move() {
    // a map 1024 m wide, so that a point 200 m off the centre is still on it
    const SIDE: u32 = 256;
    let wide = {
        let mut p = Project::new("here", 47.585, 12.965, 1024.0);
        p.scale.horizontal = 1.0;
        p.scale.height = 1.0;
        p
    };
    let (lat, lon) = geo(&wide, 512.0, 512.0);
    let (moved_lat, moved_lon) = geo(&wide, 712.0, 512.0);
    let moved = {
        let mut p = Project::new("there", moved_lat, moved_lon, 1024.0);
        p.scale.horizontal = 1.0;
        p.scale.height = 1.0;
        p
    };

    let mut edits = GroundEdits::default();
    let ring = geos(
        &wide,
        &[
            (492.0, 492.0),
            (532.0, 492.0),
            (532.0, 532.0),
            (492.0, 532.0),
        ],
    );
    edits
        .add_area(ground_area(ring, paint(SurfaceClass::Tarmac), None))
        .unwrap();

    let mut here = flat(SIDE, SurfaceClass::Grass);
    let mut there = flat(SIDE, SurfaceClass::Grass);
    let mut columns: Vec<u32> = Vec::new();
    for (grid, p) in [(&mut here, &wide), (&mut there, &moved)] {
        let frame = frame(p);
        let report = apply_ground_edits(grid, &edits, &frame, &p.scale, DEFAULT_EDGE);
        assert_eq!(report.applied, 1, "{report:?}");
        let (x, y) = frame.to_map(lat, lon).unwrap();
        let (col, row) = grid.cell_at(x, y);
        let index = grid.cell_index(col, row).unwrap();
        assert_eq!(
            grid.class_of(index),
            Some(SurfaceClass::Tarmac),
            "{col},{row}"
        );
        assert!(grid.is_edited(index));
        columns.push(col);
    }
    // the same latitude and longitude is another cell of the other map
    assert_eq!(columns.len(), 2);
    assert_ne!(columns[0], columns[1], "both maps cover the same column");
}

#[test]
fn off_map_edit_is_kept_and_reported() {
    let p = project();
    let far = geo(&p, 128.0, 128.0 + 10_000.0);
    let far_end = geo(&p, 148.0, 128.0 + 10_000.0);
    let mut edits = GroundEdits::default();
    let off = edits
        .add_stroke(ground_stroke(
            vec![far, far_end],
            20.0,
            paint(SurfaceClass::Sand),
            None,
        ))
        .unwrap();

    let mut grid = flat(GRID, SurfaceClass::Grass);
    let report = apply_ground_edits(&mut grid, &edits, &frame(&p), &p.scale, DEFAULT_EDGE);
    assert_eq!(report.applied, 0);
    assert_eq!(report.off_map, vec![off]);
    assert!(report.unprojected.is_empty(), "{report:?}");
    assert_eq!(edited_cells(&grid), 0);

    // the edit stays in the set, and applies again where the map covers it
    assert_eq!(edits.strokes.len(), 1);
    let covering = {
        let mut q = Project::new("far", far.0, far.1, MAP_M);
        q.scale.horizontal = 1.0;
        q.scale.height = 1.0;
        q
    };
    let mut there = flat(GRID, SurfaceClass::Grass);
    let again = apply_ground_edits(
        &mut there,
        &edits,
        &frame(&covering),
        &covering.scale,
        DEFAULT_EDGE,
    );
    assert!(again.off_map.is_empty(), "{again:?}");
    assert_eq!(again.applied, 1);
    assert_eq!(there.at(128.0, 128.0), SurfaceClass::Sand);
}

#[test]
fn unprojected_edit_is_reported() {
    let p = project();
    let mut edits = GroundEdits::default();
    let mut broken = ground_stroke(
        geos(&p, &[(120.0, 128.0), (136.0, 128.0)]),
        8.0,
        paint(SurfaceClass::Soil),
        None,
    );
    broken.points[0].1 = f64::NAN;
    edits.next_id = 2;
    edits.strokes.push(GroundStroke::from_new(1, broken));

    let mut grid = flat(GRID, SurfaceClass::Grass);
    let report = apply_ground_edits(&mut grid, &edits, &frame(&p), &p.scale, DEFAULT_EDGE);
    assert_eq!(report.applied, 0);
    assert_eq!(report.unprojected, vec![1]);
    assert!(report.off_map.is_empty(), "{report:?}");
    assert_eq!(edited_cells(&grid), 0);
}
