// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The contact sheet of the building models: a page to check their entrances, categories and tags by eye.
//!
//! The page is one file that loads nothing, and shows shapes of the game: it is for the developer who made it and is
//! never committed or published. The example `building-sheet` writes it.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use naves_core::buildings::{BuildingModel, Category, Entrance, EntranceKind};
use naves_core::flat::Point;
use quick_xml::escape::escape;
use serde::Serialize;

use crate::building_catalog::shape::Meshes;
use crate::building_catalog::{Tag, Tags};

/// The plan is cut at this height over the zero: over the window sills, under the lintels.
const CUT_M: f64 = 1.2;
/// Length of the arrow of an entrance.
const ARROW_M: f64 = 1.6;
/// Free ground around a drawing, for the arrows and their heights.
const MARGIN_M: f64 = 2.5;

/// All categories in the order of the page; what is never chosen comes last.
const CATEGORIES: [Category; 23] = [
    Category::House,
    Category::RowHouse,
    Category::Apartment,
    Category::Shop,
    Category::Office,
    Category::Hotel,
    Category::Church,
    Category::Chapel,
    Category::School,
    Category::Hospital,
    Category::FireStation,
    Category::Police,
    Category::Barn,
    Category::Stable,
    Category::Greenhouse,
    Category::Workshop,
    Category::Warehouse,
    Category::Industrial,
    Category::Garage,
    Category::Shed,
    Category::Hut,
    Category::Station,
    Category::Special,
];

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
        ("entrances", tag.entrances.is_some()),
    ];
    let set: Vec<&str> = keys
        .iter()
        .filter(|(_, set)| *set)
        .map(|(k, _)| *k)
        .collect();
    set.join(", ")
}

fn figure(out: &mut String, model: &BuildingModel, meshes: &Meshes, tag: Option<&Tag>) {
    let shape = &model.shape;
    let file = model.path.rsplit('\\').next().unwrap_or(&model.path);
    let name = file.strip_suffix(".p3d").unwrap_or(file);
    push(
        out,
        format_args!(
            "<figure data-text=\"{}\" data-in=\"{}\" data-tag=\"{}\">{}<figcaption><h3>{}</h3>",
            escape(&model.path),
            u8::from(shape.enterable),
            u8::from(tag.is_some()),
            drawing(model, meshes),
            escape(name),
        ),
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
    let entrances = &shape.entrances;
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
    push(
        out,
        format_args!(
            "<code title=\"Click to copy\">{}</code></figcaption></figure>",
            escape(&model.path)
        ),
    );
}

/// The whole page: the models by category, the smallest first, then the special ones and what the tag file leaves out.
#[must_use]
pub fn page(models: &[(BuildingModel, Meshes)], tags: &Tags, warnings: &[String]) -> String {
    let area = |m: &BuildingModel| m.shape.rect.half.0 * m.shape.rect.half.1;
    let (mut nav, mut body) = (String::new(), String::new());
    for category in CATEGORIES {
        let mut some: Vec<&(BuildingModel, Meshes)> = models
            .iter()
            .filter(|(m, _)| m.category == category)
            .collect();
        some.sort_by(|(a, _), (b, _)| {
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
        let inside = some.iter().filter(|(m, _)| m.shape.enterable).count();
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
        for (model, meshes) in some {
            figure(&mut body, model, meshes, tags.models.get(&model.path));
        }
        body.push_str("</div></section>");
    }
    let left_out: Vec<&String> = tags
        .models
        .iter()
        .filter(|(_, tag)| tag.exclude)
        .map(|(path, _)| path)
        .collect();
    push(
        &mut nav,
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
            &mut body,
            format_args!(
                "<li><code title=\"Click to copy\">{}</code></li>",
                escape(path)
            ),
        );
    }
    body.push_str("</ul></section>");
    if !warnings.is_empty() {
        body.push_str("<section id=\"warnings\"><h2>warnings</h2><ul class=\"paths\">");
        for warning in warnings {
            push(&mut body, format_args!("<li>{}</li>", escape(warning)));
        }
        body.push_str("</ul></section>");
        nav.push_str("<li><a href=\"#warnings\">warnings</a></li>");
    }
    include_str!("building_sheet/page.html")
        .replace("{{style}}", include_str!("building_sheet/page.css"))
        .replace("{{script}}", include_str!("building_sheet/page.js"))
        .replace("{{count}}", &models.len().to_string())
        .replace("{{nav}}", &nav)
        // last, as it holds texts of the game files
        .replace("{{body}}", &body)
}
