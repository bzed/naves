// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the streams of a map do where roads, tracks and railways cross them, measured on what was built.
//!
//! `cargo run --release -p naves-export --example water-check <project dir> [--list] [--site x,y]...`
//!
//! It builds the map once, without packing anything and without plants, and prints
//!
//! - `TIME`: the seconds of the build;
//! - `CROSSINGS`: how many crossings there are that lead the water under the line (a culvert, or a river without the bridge
//!   it asks for), by class of the water; how many have a pipe over the middle of the road, one at all, and how many show
//!   both ends of their row of pipes (the ground just outside an end lies under the middle of the pipe);
//! - `DRY`: the metres of the streams and rivers around those crossings where neither water can be seen nor a pipe lies, read
//!   from the crossing both ways to the first water, also over the nodes of the network, and how many crossings have more
//!   than a metre of it;
//! - `RULE`: the findings by rule;
//! - with `--list`, a `LACKS` line for every crossing without a pipe over the middle of the road, with a shut end or with a
//!   dry metre;
//! - for every `--site`, the heights along the water at the nearest crossing, every 2 m: the original ground, the ground as
//!   built, the road, the bed and the water as they were solved, the water that is laid, and the pipe's bottom and top.
//!
//! The figures read the objects, the ground and the water sheets alone, so that two builds can be compared whatever made
//! them. The project is read, never written to; work on a copy all the same.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a developer tool; it talks to its user"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use naves_core::catalog::Pipe;
use naves_core::corridor::{Pt, WaterClass};
use naves_core::culvert::PIPE_PRESET;
use naves_core::heightmap::Heightmap;
use naves_core::project::Project;
use naves_core::rail::point_along;
use naves_core::water::crossings::{CrossingKind, WaterCrossing};
use naves_core::water::network::{FlowNetwork, NodeRef, Reach};
use naves_core::water::wet::Sheets;
use naves_export::catalog_read::road_catalog;
use naves_export::generate::{Generated, Stages, WaterBuilt, generate_with};
use naves_export::tools::Tools;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: water-check <project dir> [--list] [--site x,y]...";

/// How far the water has to stand over the ground to be seen, in metres.
const SEEN_M: f64 = 0.05;

/// The step a reach is walked in, in metres.
const STEP_M: f64 = 0.5;

/// How far from a crossing its dry metres are read, in metres.
const WALK_MAX_M: f64 = 80.0;

/// How far beside the water's line a pipe may lie that leads it, in metres: a row goes straight where the water bends under a
/// road.
const ASIDE_M: f64 = 4.0;

/// How far outside the end of a pipe the ground is read, in metres.
const MOUTH_OUT_M: f64 = 0.4;

/// A pipe as it is placed.
struct LaidPipe {
    middle: Pt,
    /// The unit heading of its axis.
    axis: Pt,
    half_length: f64,
    half_width: f64,
    /// Its lowest line and its top in the middle, and how much they rise for every metre along its axis.
    bottom: f64,
    top: f64,
    rise: f64,
}

impl LaidPipe {
    /// How far `p` lies along the axis from the middle, and how far beside it.
    fn along_across(&self, p: Pt) -> (f64, f64) {
        let (dx, dy) = (p.0 - self.middle.0, p.1 - self.middle.1);
        (
            dx * self.axis.0 + dy * self.axis.1,
            (dx * self.axis.1 - dy * self.axis.0).abs(),
        )
    }

    fn holds(&self, p: Pt, slack: f64) -> bool {
        self.goes_by(p, slack, slack)
    }

    /// Whether it lies at `p`, `slack` metres longer and `aside` metres wider than it is.
    fn goes_by(&self, p: Pt, slack: f64, aside: f64) -> bool {
        let (along, across) = self.along_across(p);
        along.abs() <= self.half_length + slack && across <= self.half_width + aside
    }

    /// How much higher it lies next to `p` than in its middle.
    fn lift_at(&self, p: Pt) -> f64 {
        let along = self.along_across(p).0;
        self.rise * along.clamp(-self.half_length, self.half_length)
    }

    /// The height of its middle line next to `p`.
    fn middle_at(&self, p: Pt) -> f64 {
        f64::midpoint(self.bottom, self.top) + self.lift_at(p)
    }

    /// Its two ends, `out` metres outside.
    fn ends(&self, out: f64) -> [Pt; 2] {
        [-1.0, 1.0].map(|side| {
            let along = side * (self.half_length + out);
            (
                self.middle.0 + self.axis.0 * along,
                self.middle.1 + self.axis.1 * along,
            )
        })
    }
}

fn laid_pipes(built: &Generated, pipe: &Pipe) -> Vec<LaidPipe> {
    built
        .objects
        .iter()
        .zip(&built.heights)
        .zip(built.pitches.iter().zip(&built.rolls))
        .filter(|((o, _), _)| o.id.as_ref().is_some_and(|id| id.preset == PIPE_PRESET))
        .map(|((o, height), (pitch, roll))| {
            // a model along its x axis leans with its right side
            let (along, lean) = if pipe.axis_x {
                (o.yaw + std::f64::consts::FRAC_PI_2, -roll)
            } else {
                (o.yaw, *pitch)
            };
            let bottom = f64::from(*height) + pipe.bottom * o.scale / lean.cos();
            LaidPipe {
                middle: (o.x, o.y),
                axis: along.sin_cos(),
                half_length: pipe.length * o.scale / 2.0 * lean.cos(),
                half_width: pipe.diameter * o.scale / 2.0,
                bottom,
                top: bottom + pipe.diameter * o.scale / lean.cos(),
                rise: lean.tan(),
            }
        })
        .collect()
}

/// What is measured of one crossing.
struct Measured<'a> {
    crossing: &'a WaterCrossing,
    class: WaterClass,
    /// A pipe lies under the middle of the road.
    through: bool,
    /// A pipe lies near.
    any: bool,
    /// Both ends of the row of pipes are seen.
    open: bool,
    /// The metres with neither water nor a pipe.
    dry_m: f64,
}

/// The crossings that lead the water under a road or a track.
fn under_lines(water: &WaterBuilt) -> impl Iterator<Item = (&WaterCrossing, &Reach)> {
    water.crossings.iter().filter_map(|c| {
        let led = matches!(
            c.kind,
            CrossingKind::Culvert | CrossingKind::Bridge { added: true }
        );
        let reach = water.network.reaches.iter().find(|r| r.id == c.reach)?;
        led.then_some((c, reach))
    })
}

/// The places up (`way` -1) or down (`way` 1) the water from `along` metres on `reach`, every [`STEP_M`] as far as
/// [`WALK_MAX_M`], each with the heading of the water there. It goes on over the nodes: down where the water goes, and
/// up the largest of those that arrive, the first of them where they are alike. It ends at a lake and at the end of the water.
fn walk<'n>(flow: &'n FlowNetwork, reach: &'n Reach, along: f64, way: f64) -> Vec<(Pt, Pt)> {
    let mut found = Vec::new();
    let (mut reach, mut along, mut out) = (reach, along + way * STEP_M / 2.0, STEP_M / 2.0);
    while out < WALK_MAX_M {
        let over = if way > 0.0 {
            along - reach.length_m()
        } else {
            -along
        };
        if over > 0.0 {
            let next = if way > 0.0 {
                match &reach.downstream {
                    Some(NodeRef::Reach(id, _)) => flow.reaches.iter().find(|r| r.id == *id),
                    _ => None,
                }
            } else {
                let arrives = |r: &&Reach| r.nodes[1] == reach.nodes[0];
                let larger = |a: &'n Reach, b: &'n Reach| {
                    if b.channel.bed_m > a.channel.bed_m {
                        b
                    } else {
                        a
                    }
                };
                flow.reaches.iter().filter(arrives).reduce(larger)
            };
            let Some(next) = next else { break };
            reach = next;
            along = if way > 0.0 {
                over
            } else {
                next.length_m() - over
            };
            continue;
        }
        let (a, b) = (
            point_along(&reach.points, along - 0.5),
            point_along(&reach.points, along + 0.5),
        );
        let length = (b.0 - a.0).hypot(b.1 - a.1).max(1e-9);
        let heading = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        found.push((point_along(&reach.points, along), heading));
        along += way * STEP_M;
        out += STEP_M;
    }
    found
}

fn measure<'a>(
    crossing: &'a WaterCrossing,
    (flow, reach): (&FlowNetwork, &Reach),
    pipes: &[LaidPipe],
    sheets: &Sheets<'_>,
    ground: &Heightmap,
) -> Measured<'a> {
    let near: Vec<&LaidPipe> = pipes
        .iter()
        .filter(|p| {
            let apart = (p.middle.0 - crossing.at.0).hypot(p.middle.1 - crossing.at.1);
            apart <= WALK_MAX_M
        })
        .collect();
    let led = |p: Pt| near.iter().any(|pipe| pipe.goes_by(p, 0.5, ASIDE_M));
    let wet = |p: Pt, heading: Pt| {
        [0.0, -0.6, 0.6, -1.2, 1.2].iter().any(|across| {
            let q = (p.0 - heading.1 * across, p.1 + heading.0 * across);
            sheets
                .at(q)
                .is_some_and(|(surface, _)| surface - ground.sample_game(q.0, q.1) > SEEN_M)
        })
    };
    let through = near
        .iter()
        .any(|pipe| pipe.goes_by(crossing.at, 0.3, ASIDE_M));
    let (mut dry_m, mut any) = (0.0, through);
    for way in [-1.0, 1.0] {
        for (p, heading) in walk(flow, reach, crossing.along_m, way) {
            if led(p) {
                any = true;
            } else if wet(p, heading) {
                break;
            } else {
                dry_m += STEP_M;
            }
        }
    }
    // the ends of the row of pipes: those that no other pipe goes on from
    let row: Vec<&&LaidPipe> = near
        .iter()
        .filter(|pipe| pipe.goes_by(crossing.at, 0.3, ASIDE_M))
        .collect();
    let mut row_of: Vec<&LaidPipe> = row.into_iter().copied().collect();
    loop {
        let next = near.iter().copied().find(|pipe| {
            !row_of.iter().any(|have| std::ptr::eq(*have, *pipe))
                && row_of.iter().any(|have| {
                    have.ends(0.2).iter().any(|end| pipe.holds(*end, 0.2))
                        && (have.middle_at(pipe.middle) - pipe.middle_at(have.middle)).abs() < 1.0
                })
        });
        match next {
            Some(pipe) => row_of.push(pipe),
            None => break,
        }
    }
    let open = through
        && row_of.iter().all(|pipe| {
            pipe.ends(MOUTH_OUT_M).iter().all(|&end| {
                row_of
                    .iter()
                    .any(|other| !std::ptr::eq(*other, *pipe) && other.holds(end, 0.1))
                    || ground.sample_game(end.0, end.1) < pipe.middle_at(end)
            })
        });
    Measured {
        crossing,
        class: reach.class,
        through,
        any,
        open,
        dry_m,
    }
}

fn print_site(at: Pt, built: &Generated, water: &WaterBuilt, pipes: &[LaidPipe]) {
    let Some((crossing, reach)) = under_lines(water)
        .chain(
            water
                .crossings
                .iter()
                .filter_map(|c| Some((c, water.network.reaches.iter().find(|r| r.id == c.reach)?))),
        )
        .min_by(|a, b| {
            let apart = |c: &WaterCrossing| (c.at.0 - at.0).hypot(c.at.1 - at.1);
            apart(a.0).total_cmp(&apart(b.0))
        })
    else {
        return;
    };
    println!(
        "SITE {:.0},{:.0}: {} over {} at {:.1}/{:.1}, {:?}",
        at.0, at.1, crossing.line, crossing.reach, crossing.at.0, crossing.at.1, crossing.kind
    );
    println!("  along      x      y  before  ground    road     bed   level   water  pipe");
    let sheets = Sheets::of(&water.sheets);
    let number = |v: Option<f64>| v.map_or_else(|| "      -".to_string(), |v| format!("{v:7.2}"));
    for step in -20_i32..=20 {
        let along = crossing.along_m + f64::from(step) * 2.0;
        if along < 0.0 || along > reach.length_m() {
            continue;
        }
        let p = point_along(&reach.points, along);
        let road = water
            .strips
            .iter()
            .flat_map(|strip| strip.joints.windows(2).map(move |pair| (strip, pair)))
            .filter_map(|(strip, pair)| match pair {
                &[a, b] => {
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let length2 = dx * dx + dy * dy;
                    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length2).clamp(0.0, 1.0);
                    let apart = (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy);
                    (apart <= strip.half_width).then_some(a.2 + (b.2 - a.2) * t)
                }
                _ => None,
            })
            .max_by(f64::total_cmp);
        let top = water.levels.bank_top(&reach.id, along);
        let pipe = pipes.iter().find(|pipe| pipe.holds(p, 0.1));
        println!(
            "  {along:5.0} {:6.0} {:6.0} {:7.2} {:7.2} {} {} {} {}  {}",
            p.0,
            p.1,
            built.base.sample_game(p.0, p.1),
            built.heightmap.sample_game(p.0, p.1),
            number(road),
            number(top.map(|top| top - reach.channel.depth_m)),
            number(top.map(|top| top - naves_core::water::BANK_FREEBOARD_M)),
            number(sheets.at(p).map(|(surface, _)| surface)),
            pipe.map_or_else(
                || "-".to_string(),
                |pipe| {
                    let lift = pipe.lift_at(p);
                    format!("{:.2} to {:.2}", pipe.bottom + lift, pipe.top + lift)
                }
            ),
        );
    }
}

/// The counts of the crossings by the class of the water and the sort of the line.
fn print_counts(measured: &[Measured<'_>]) {
    for class in [WaterClass::River, WaterClass::Stream, WaterClass::Creek] {
        for rail in [false, true] {
            let of: Vec<&Measured<'_>> = measured
                .iter()
                .filter(|m| m.class == class && m.crossing.rail == rail)
                .collect();
            if of.is_empty() {
                continue;
            }
            let count = |has: &dyn Fn(&Measured<'_>) -> bool| of.iter().filter(|m| has(m)).count();
            let line = if rail { "rail" } else { "road" };
            println!(
                "CROSSINGS {class:?} {line}: {} in all, {} with a pipe under the line, {} with any pipe, {} with both ends open",
                of.len(),
                count(&|m| m.through),
                count(&|m| m.any),
                count(&|m| m.open)
            );
            if class != WaterClass::Creek {
                println!(
                    "DRY {class:?} {line}: {:.0} m, {} crossings with more than 1 m",
                    of.iter().map(|m| m.dry_m).fold(0.0, |sum, m| sum + m),
                    count(&|m| m.dry_m > 1.0)
                );
            }
        }
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().ok_or(USAGE)?);
    let (mut list, mut sites) = (false, Vec::new());
    while let Some(option) = args.next() {
        match option.as_str() {
            "--list" => list = true,
            "--site" => {
                let place = args.next().ok_or(USAGE)?;
                let (x, y) = place.split_once(',').ok_or(USAGE)?;
                sites.push((x.parse::<f64>()?, y.parse::<f64>()?));
            }
            _ => return Err(USAGE.into()),
        }
    }
    let project = Project::load(&dir)?;
    let tools = Tools::locate()?;
    let stages = Stages {
        water: true,
        keep_surroundings: true,
        ..Stages::NO_PLANTS
    };
    let started = Instant::now();
    let built = generate_with(&dir, &project, &tools, stages, &|step| eprintln!("{step}"))?;
    println!("TIME {:.0} s", started.elapsed().as_secs_f64());
    let water = built
        .water_built
        .as_ref()
        .ok_or("there is no water on this map")?;
    let catalog = road_catalog(&tools, &tools.cache_dir)?;
    let pipe = catalog.pipe().ok_or("the game has no pipe")?;
    let pipes = laid_pipes(&built, pipe);
    let sheets = Sheets::of(&water.sheets);
    let measured: Vec<Measured<'_>> = under_lines(water)
        .map(|(crossing, reach)| {
            measure(
                crossing,
                (&water.network, reach),
                &pipes,
                &sheets,
                &built.heightmap,
            )
        })
        .collect();
    print_counts(&measured);
    println!("PIPES {}", pipes.len());
    let mut rules: BTreeMap<&str, usize> = BTreeMap::new();
    for finding in &built.violations {
        *rules.entry(finding.rule.id()).or_default() += 1;
    }
    for (rule, count) in rules {
        println!("RULE {rule} {count}");
    }
    if list {
        for m in measured
            .iter()
            .filter(|m| !m.through || !m.open || (m.class != WaterClass::Creek && m.dry_m > 1.0))
        {
            println!(
                "LACKS {:?} {} over {} at {:.0}/{:.0}: pipe {} {}, open {}, dry {:.1} m",
                m.class,
                m.crossing.line,
                m.crossing.reach,
                m.crossing.at.0,
                m.crossing.at.1,
                m.through,
                m.any,
                m.open,
                m.dry_m
            );
        }
        for finding in &built.violations {
            println!(
                "FINDING {} {:.0}/{:.0} {}",
                finding.rule.id(),
                finding.at.0,
                finding.at.1,
                finding.message
            );
        }
    }
    for site in sites {
        print_site(site, &built, water, &pipes);
    }
    Ok(())
}
