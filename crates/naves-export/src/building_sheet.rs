// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The contact sheet of the building models: a page to check their entrances, categories and tags by eye.
//!
//! The page loads nothing but its own pictures, which lie in a folder beside it, and shows shapes of the game: it is
//! for the developer who made it and is never committed or published. The example `building-sheet` writes it.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use naves_core::buildings::{BuildingModel, Category, Entrance, EntranceKind, Shape};
use naves_core::flat::Point;
use quick_xml::escape::escape;
use serde::Serialize;

use crate::building_catalog::shape::Meshes;
use crate::building_catalog::{Tag, Tags};

/// The plan is cut at this height over the zero: over the window sills, under the lintels.
const CUT_M: f64 = 1.2;
/// Length of the arrow of an entrance.
const ARROW_M: f64 = 1.6;
/// Free ground around a drawing, for the arrows and their heights: the middle of a number is up to 3 m out.
const MARGIN_M: f64 = 4.4;

/// The visible mesh and the outline differ in size when it is by more than this, and by more than this part.
const APART_M: f64 = 2.0;
const APART_PART: f64 = 0.15;

/// A floor more than this over or under the lowest sill is one to look at.
const FLOOR_OFF_M: f64 = 0.6;

/// A model of the sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// What the catalogue knows about it.
    pub model: BuildingModel,
    /// What its drawing is made of.
    pub meshes: Meshes,
    /// Pictures of it, as paths from the page.
    pub pictures: Vec<String>,
    /// Width (x), height (y) and length (z) of its visible mesh, if known.
    pub size: Option<[f64; 3]>,
}

/// Width (x), height with the foundation (y) and length (z) of what the catalogue knows.
fn known_size(model: &BuildingModel) -> [f64; 3] {
    let extent = |of: fn(&Point) -> f64| {
        let values = || model.shape.outline.iter().map(of);
        let (low, high) = (
            values().fold(f64::INFINITY, f64::min),
            values().fold(f64::NEG_INFINITY, f64::max),
        );
        (high - low).max(0.0)
    };
    [
        extent(|p| p.0),
        model.shape.height + model.shape.depth,
        extent(|p| p.1),
    ]
}

/// Whether the visible mesh is so much larger or smaller that one should look why.
fn is_apart(seen: [f64; 3], known: [f64; 3]) -> bool {
    seen.iter()
        .zip(known)
        .any(|(a, b)| (a - b).abs() > APART_M && (a - b).abs() > APART_PART * a.max(b))
}

/// The category after `category` on the page; what is never chosen comes last. A match, so that a new category cannot be
/// forgotten here.
fn next(category: Category) -> Option<Category> {
    Some(match category {
        Category::House => Category::RowHouse,
        Category::RowHouse => Category::Apartment,
        Category::Apartment => Category::Shop,
        Category::Shop => Category::Office,
        Category::Office => Category::Hotel,
        Category::Hotel => Category::Church,
        Category::Church => Category::Chapel,
        Category::Chapel => Category::School,
        Category::School => Category::Hospital,
        Category::Hospital => Category::FireStation,
        Category::FireStation => Category::Police,
        Category::Police => Category::Barn,
        Category::Barn => Category::Stable,
        Category::Stable => Category::Greenhouse,
        Category::Greenhouse => Category::Workshop,
        Category::Workshop => Category::Warehouse,
        Category::Warehouse => Category::Industrial,
        Category::Industrial => Category::Garage,
        Category::Garage => Category::Shed,
        Category::Shed => Category::Hut,
        Category::Hut => Category::Castle,
        Category::Castle => Category::Palace,
        Category::Palace => Category::Station,
        Category::Station => Category::Special,
        Category::Special => return None,
    })
}

/// The word of the tag file for a category or a style.
fn word(value: impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(word)) => word,
        _ => String::new(),
    }
}

/// Metres as whole centimetres, the unit inside a drawing.
fn cm(metres: f64) -> String {
    // adding zero turns -0 into 0
    format!("{:.0}", (metres * 100.0).round() + 0.0)
}

/// A place on the ground as the drawing has it: x to the right, z up.
fn place((x, z): Point) -> String {
    format!("{} {}", cm(x), cm(-z))
}

/// Lines as the data of one path, each once.
#[derive(Default)]
struct Lines(BTreeSet<(String, String)>);

impl Lines {
    fn add(&mut self, a: Point, b: Point) {
        let (a, b) = (place(a), place(b));
        if a != b {
            self.0.insert(if a < b { (a, b) } else { (b, a) });
        }
    }

    fn data(&self) -> String {
        self.0.iter().fold(String::new(), |mut data, (a, b)| {
            push(&mut data, format_args!("M{a}L{b}"));
            data
        })
    }
}

/// Appends to `out`.
fn push(out: &mut String, text: std::fmt::Arguments) {
    // writing into a String never fails
    let _ = out.write_fmt(text);
}

/// Where the triangle is cut by the plane at `height`.
fn cut(corners: [[f64; 3]; 3], height: f64) -> Option<(Point, Point)> {
    let [a, b, c] = corners;
    let mut ends = [(a, b), (b, c), (c, a)].into_iter().filter_map(|(p, q)| {
        let [px, py, pz] = p;
        let [qx, qy, qz] = q;
        ((py < height) != (qy < height)).then(|| {
            let t = (height - py) / (qy - py);
            (px + t * (qx - px), pz + t * (qz - pz))
        })
    });
    Some((ends.next()?, ends.next()?))
}

/// The arrow of an entrance: from the middle of the door outwards, over a bar as wide as the door.
fn arrow(out: &mut String, entrance: &Entrance) {
    let ((x, z), (dx, dz)) = (entrance.at, entrance.dir);
    let at =
        |out_m: f64, side: f64| place((x + dx * out_m - dz * side, z + dz * out_m + dx * side));
    let half = entrance.width / 2.0;
    let class = match entrance.kind {
        EntranceKind::Door => "door",
        EntranceKind::Opening => "opening",
    };
    let neck = ARROW_M - 0.8;
    push(
        out,
        format_args!(
            "<g class=\"{class}\"><path class=\"bar\" d=\"M{}L{}\"/><path class=\"arrow\" d=\"M{}L{}M{}L{}L{}Z\"/>",
            at(0.0, -half),
            at(0.0, half),
            at(0.0, 0.0),
            at(neck, 0.0),
            at(ARROW_M, 0.0),
            at(neck, 0.45),
            at(neck, -0.45),
        ),
    );
    // the number is wider than high
    let beyond = ARROW_M + 0.7 + 0.7 * dx.abs();
    let (tx, tz) = (x + dx * beyond, z + dz * beyond);
    push(
        out,
        format_args!(
            "<text x=\"{}\" y=\"{}\">{:.2}</text></g>",
            cm(tx),
            cm(-tz),
            entrance.sill + 0.0
        ),
    );
}

/// The model from above: all edges of its collision mesh, the walls cut at 1.2 m, the rectangle, the zero and an
/// arrow with the height of the sill per entrance. Its size is in metres (`--w`, `--h`), so that one style rule
/// gives all drawings the same scale.
#[must_use]
pub fn drawing(model: &BuildingModel, meshes: &Meshes) -> String {
    let shape = &model.shape;
    let height = CUT_M - f64::from(meshes.lift);
    let positions = &meshes.collision.positions;
    let corner = |index: u32| -> Option<[f64; 3]> {
        let index = usize::try_from(index).ok()?;
        positions.get(index).map(|p| p.map(f64::from))
    };
    let (mut edges, mut walls) = (Lines::default(), Lines::default());
    for [a, b, c] in &meshes.collision.triangles {
        let (Some(a), Some(b), Some(c)) = (corner(*a), corner(*b), corner(*c)) else {
            continue;
        };
        for ([ax, _, az], [bx, _, bz]) in [(a, b), (b, c), (c, a)] {
            edges.add((ax, az), (bx, bz));
        }
        if let Some((from, to)) = cut([a, b, c], height) {
            walls.add(from, to);
        }
    }

    let rect = shape.rect;
    let ((cx, cz), (ax, az), (l, w)) = (rect.centre, rect.along, rect.half);
    let corners = [(l, w), (-l, w), (-l, -w), (l, -w)]
        .map(|(l, w)| (cx + ax * l - az * w, cz + az * l + ax * w));
    let mut low = (0.0_f64, 0.0_f64);
    let mut high = low;
    let corners_of_mesh = positions
        .iter()
        .map(|[x, _, z]| (f64::from(*x), f64::from(*z)));
    let ways = shape.entrances.iter().map(|e| e.at);
    for (x, z) in corners_of_mesh.chain(corners).chain(ways) {
        low = (low.0.min(x), low.1.min(z));
        high = (high.0.max(x), high.1.max(z));
    }
    let (west, north) = (low.0 - MARGIN_M, high.1 + MARGIN_M);
    let (width, depth) = (
        high.0 - low.0 + 2.0 * MARGIN_M,
        high.1 - low.1 + 2.0 * MARGIN_M,
    );

    let mut out = String::new();
    push(
        &mut out,
        format_args!(
            "<svg viewBox=\"{} {} {} {}\" style=\"--w:{width:.2};--h:{depth:.2}\" role=\"img\" \
             aria-label=\"Plan from above\"><rect class=\"ground\" x=\"{0}\" y=\"{1}\" width=\"{2}\" height=\"{3}\"/>",
            cm(west),
            cm(-north),
            cm(width),
            cm(depth),
        ),
    );
    push(
        &mut out,
        format_args!(
            "<path class=\"edges\" d=\"{}\"/><path class=\"walls\" d=\"{}\"/>",
            edges.data(),
            walls.data()
        ),
    );
    push(
        &mut out,
        format_args!(
            "<path class=\"rect\" d=\"M{}Z\"/><path class=\"zero\" d=\"M-50 0H50M0 -50V50\"/>",
            corners.map(place).join("L")
        ),
    );
    for entrance in &shape.entrances {
        arrow(&mut out, entrance);
    }
    out.push_str("</svg>");
    out
}

/// "3 doors, 1 opening".
fn counted(entrances: &[Entrance]) -> String {
    let doors = entrances
        .iter()
        .filter(|e| e.kind == EntranceKind::Door)
        .count();
    let openings = entrances.len() - doors;
    let some = |n: usize, name: &str| match n {
        0 => None,
        1 => Some(format!("1 {name}")),
        _ => Some(format!("{n} {name}s")),
    };
    let parts: Vec<String> = [some(doors, "door"), some(openings, "opening")]
        .into_iter()
        .flatten()
        .collect();
    if parts.is_empty() {
        "no entrance".to_string()
    } else {
        parts.join(", ")
    }
}

/// What a tag sets, by the keys of the tag file.
fn set_by(tag: &Tag) -> String {
    let keys = [
        ("category", tag.category.is_some()),
        ("style", tag.style.is_some()),
        ("weight", tag.weight.is_some()),
        ("storeys", tag.storeys.is_some()),
        ("enterable", tag.enterable.is_some()),
        ("floor", tag.floor.is_some()),
        ("palace", tag.palace.is_some()),
        ("entrances", tag.entrances.is_some()),
    ];
    let set: Vec<&str> = keys
        .iter()
        .filter(|(_, set)| *set)
        .map(|(k, _)| *k)
        .collect();
    set.join(", ")
}

/// How many entrances there are, and what is known of each when opened.
fn entrance_list(out: &mut String, entrances: &[Entrance]) {
    if entrances.is_empty() {
        out.push_str("<p>No entrance</p>");
    } else {
        push(
            out,
            format_args!("<details><summary>{}</summary><ul>", counted(entrances)),
        );
        for e in entrances {
            push(
                out,
                format_args!(
                    "<li>{} at {:.2}, {:.2}, {:.1} m wide, sill {:.2} m{}</li>",
                    match e.kind {
                        EntranceKind::Door => "Door",
                        EntranceKind::Opening => "Opening",
                    },
                    e.at.0 + 0.0,
                    e.at.1 + 0.0,
                    e.width,
                    e.sill + 0.0,
                    if e.stairs { ", steps" } else { "" }
                ),
            );
        }
        out.push_str("</ul></details>");
    }
}

/// Whether the floor is unknown or far from the lowest sill, so that one should look why.
fn is_floor_odd(shape: &Shape) -> bool {
    let sills = shape.entrances.iter().map(|e| e.sill);
    match (shape.floor, sills.min_by(f64::total_cmp)) {
        (None, _) => true,
        (Some(floor), Some(sill)) => (floor - sill).abs() > FLOOR_OFF_M,
        (Some(_), None) => false,
    }
}

/// The height of the floor and the depth of the foundation.
fn heights(out: &mut String, shape: &Shape) {
    let is_odd = is_floor_odd(shape);
    push(
        out,
        format_args!(
            "<p{}>Floor {}, foundation {:.2} m deep{}</p>",
            if is_odd { " class=\"apart\"" } else { "" },
            shape.floor.map_or_else(
                || "unknown".to_string(),
                |floor| format!("{:.2} m", floor + 0.0)
            ),
            shape.depth,
            match shape.floor {
                Some(_) if is_odd => "<br>The floor is far from the lowest sill",
                _ => "",
            },
        ),
    );
}

fn figure(out: &mut String, entry: &Entry, tag: Option<&Tag>) {
    let model = &entry.model;
    let known = known_size(model);
    let apart = entry.size.is_some_and(|seen| is_apart(seen, known));
    let shape = &model.shape;
    let file = model.path.rsplit('\\').next().unwrap_or(&model.path);
    let name = file.strip_suffix(".p3d").unwrap_or(file);
    push(
        out,
        format_args!(
            "<figure data-text=\"{}\" data-in=\"{}\" data-tag=\"{}\" data-apart=\"{}\" data-floor=\"{}\"><div class=\"views\">{}",
            escape(&model.path),
            u8::from(shape.enterable),
            u8::from(tag.is_some()),
            u8::from(apart),
            u8::from(is_floor_odd(shape)),
            drawing(model, &entry.meshes),
        ),
    );
    for picture in &entry.pictures {
        push(
            out,
            format_args!(
                "<a href=\"{0}\"><img src=\"{0}\" loading=\"lazy\" alt=\"Picture of {1}\"></a>",
                escape(picture),
                escape(name)
            ),
        );
    }
    push(
        out,
        format_args!("</div><figcaption><h3>{}</h3>", escape(name)),
    );
    let (l, w) = shape.rect.half;
    push(
        out,
        format_args!(
            "<p>{:.1} × {:.1} m, {:.1} m high, {} {}</p><p>Style {}, {}{}</p>",
            2.0 * l,
            2.0 * w,
            shape.height,
            model.storeys,
            if model.storeys == 1 {
                "storey"
            } else {
                "storeys"
            },
            word(model.style),
            if shape.enterable {
                "can be entered"
            } else {
                "<strong>cannot be entered</strong>"
            },
            if model.loot { ", has loot" } else { "" },
        ),
    );
    heights(out, shape);
    if let Some([x, y, z]) = entry.size {
        let [known_x, known_y, known_z] = known;
        push(
            out,
            format_args!(
                "<p{}>Visible: x {x:.1}, z {z:.1}, y {y:.1} m<br>Outline: x {known_x:.1}, z {known_z:.1}, y {known_y:.1} m{}</p>",
                if apart { " class=\"apart\"" } else { "" },
                if apart { "<br>These differ much" } else { "" },
            ),
        );
    }
    if !model.usage.is_empty() {
        push(
            out,
            format_args!("<p>Used in {}</p>", escape(model.usage.join(", "))),
        );
    }
    if let Some(tag) = tag {
        push(
            out,
            format_args!(
                "<p class=\"tagged\">Tag file sets {}{}</p>",
                set_by(tag),
                tag.weight
                    .map_or_else(String::new, |weight| format!(" (weight {weight})"))
            ),
        );
    }
    entrance_list(out, &shape.entrances);
    push(
        out,
        format_args!(
            "<code title=\"Click to copy\">{}</code></figcaption></figure>",
            escape(&model.path)
        ),
    );
}

/// The section of what the tag file leaves out, and its line in the list of categories.
fn excluded(nav: &mut String, body: &mut String, tags: &Tags) {
    let left_out: Vec<&String> = tags
        .models
        .iter()
        .filter(|(_, tag)| tag.exclude)
        .map(|(path, _)| path)
        .collect();
    push(
        nav,
        format_args!(
            "<li class=\"apart\"><a href=\"#excluded\">excluded</a> <b>{}</b></li>",
            left_out.len()
        ),
    );
    body.push_str(
        "<section id=\"excluded\"><h2>excluded</h2><p class=\"about\">The tag file leaves these out of the \
         catalogue: <code>exclude = true</code></p><ul class=\"paths\">",
    );
    for path in left_out {
        push(
            body,
            format_args!(
                "<li><code title=\"Click to copy\">{}</code></li>",
                escape(path)
            ),
        );
    }
    body.push_str("</ul></section>");
}

/// The whole page: the models by category, the smallest first, then the special ones and what the tag file leaves out.
/// `notes` stand at the top, `warnings` at the end.
#[must_use]
pub fn page(models: &[Entry], tags: &Tags, notes: &[String], warnings: &[String]) -> String {
    let area = |m: &BuildingModel| m.shape.rect.half.0 * m.shape.rect.half.1;
    let (mut nav, mut body) = (String::new(), String::new());
    for category in std::iter::successors(Some(Category::House), |c| next(*c)) {
        let mut some: Vec<&Entry> = models
            .iter()
            .filter(|entry| entry.model.category == category)
            .collect();
        some.sort_by(|a, b| {
            let (a, b) = (&a.model, &b.model);
            area(a)
                .total_cmp(&area(b))
                .then_with(|| a.path.cmp(&b.path))
        });
        let key = word(category);
        let title = key.replace('_', " ");
        if some.is_empty() {
            push(
                &mut nav,
                format_args!("<li><span>{title}</span> <b>0</b></li>"),
            );
            continue;
        }
        push(
            &mut nav,
            format_args!(
                "<li><a href=\"#{key}\">{title}</a> <b>{}</b></li>",
                some.len()
            ),
        );
        let inside = some
            .iter()
            .filter(|entry| entry.model.shape.enterable)
            .count();
        push(
            &mut body,
            format_args!(
                "<section id=\"{key}\"><h2>{title}</h2><p class=\"about\">{} models, {inside} can be entered.{} In \
                 the tag file: <code>category = \"{key}\"</code></p><div class=\"plans\">",
                some.len(),
                if category == Category::Special {
                    " Never chosen for a building."
                } else {
                    ""
                }
            ),
        );
        for entry in some {
            figure(&mut body, entry, tags.models.get(&entry.model.path));
        }
        body.push_str("</div></section>");
    }
    excluded(&mut nav, &mut body, tags);
    if !warnings.is_empty() {
        body.push_str("<section id=\"warnings\"><h2>warnings</h2><ul class=\"paths\">");
        for warning in warnings {
            push(&mut body, format_args!("<li>{}</li>", escape(warning)));
        }
        body.push_str("</ul></section>");
        nav.push_str("<li><a href=\"#warnings\">warnings</a></li>");
    }
    let mut said = String::new();
    for note in notes {
        push(
            &mut said,
            format_args!("<p class=\"note\">{}</p>", escape(note)),
        );
    }
    // the texts of the game files and of other programs go in last, so that nothing in them is replaced
    let page = include_str!("building_sheet/page.html")
        .replace("{{style}}", include_str!("building_sheet/page.css"))
        .replace("{{script}}", include_str!("building_sheet/page.js"))
        .replace("{{count}}", &models.len().to_string())
        .replace("{{nav}}", &nav);
    match page.split_once("{{body}}") {
        Some((before, after)) => [before, &said, &body, after].concat(),
        None => page,
    }
}
