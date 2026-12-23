// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The poles of a finished net as places of the search, for moving and adding poles (design 5.5): a free place
//! here is what it is when the poles are placed.

use std::f64::consts::{FRAC_PI_2, TAU};

use super::plan::{self, Plan, Planned};
use super::search::Field;
use super::{Arm, Point, Pole, PoleGround, PowerNet, foot, unit};
use crate::heightmap::Heightmap;
use crate::power::models::{LineAxis, PoleModel, WOOD5, WOOD5_J, pole_model};

/// The model of a pole, `WOOD5` for one that is not in the table.
fn model_of(pole: &Pole) -> &'static PoleModel {
    pole_model(&pole.model).unwrap_or(&WOOD5)
}

fn node(pole: &Pole) -> Planned {
    Planned {
        id: pole.id.clone(),
        at: pole.at,
        model: model_of(pole),
        added: pole.added,
        beside: None,
        droppable: false,
        joint: None,
        placed: Some(pole.at),
    }
}

/// The places of the poles of a net. Pole `n` of the net is node `n`; it follows the net through
/// [`Places::moved`] and [`Places::added`].
pub(in crate::power) struct Places<'a> {
    plan: Plan,
    field: Field,
    heightmap: &'a Heightmap,
}

impl<'a> Places<'a> {
    pub(in crate::power) fn new(net: &PowerNet, ground: &PoleGround<'a>) -> Places<'a> {
        let plan = Plan {
            nodes: net.poles.iter().map(node).collect(),
            ..Plan::default()
        };
        let mut around = vec![Vec::new(); net.poles.len()];
        for span in &net.spans {
            for (here, there) in [(span.from.0, span.to.0), (span.to.0, span.from.0)] {
                if let Some(list) = around.get_mut(here) {
                    list.push(there);
                }
            }
        }
        let along: Vec<Point> = around
            .iter()
            .enumerate()
            .map(|(n, list): (usize, &Vec<usize>)| {
                let at = |m: Option<&usize>| {
                    m.and_then(|&m| net.poles.get(m))
                        .or_else(|| net.poles.get(n))
                        .map(|p| p.at)
                };
                at(list.first())
                    .zip(at(list.get(1)))
                    .and_then(|(a, b)| unit(a, b))
                    .unwrap_or((1.0, 0.0))
            })
            .collect();
        let mut field = Field::new(ground);
        field.adopt(&plan, around, &along);
        Places {
            plan,
            field,
            heightmap: ground.heightmap,
        }
    }

    /// Whether the pole `n` may be moved to `p`, with spans up to `limit_m` (or as long as they are).
    pub(in crate::power) fn free(&self, n: usize, p: Point, limit_m: f64) -> bool {
        self.field
            .free(&self.plan, n, self.field.adjacent(n), p, limit_m)
            && self.field.on_side(n, p)
    }

    /// Whether a new pole of `model` may stand at `p` between the poles `a` and `b`: on their side of a road,
    /// unless the line crosses it between them.
    pub(in crate::power) fn free_between(
        &mut self,
        a: usize,
        b: usize,
        model: &'static PoleModel,
        p: Point,
        limit_m: f64,
    ) -> bool {
        let n = self.plan.nodes.len();
        let Some(id) = self.plan.nodes.get(a).map(|a| a.id.clone()) else {
            return false;
        };
        let new = Planned {
            id,
            at: p,
            model,
            added: true,
            beside: None,
            droppable: false,
            joint: None,
            placed: None,
        };
        self.plan.nodes.push(new);
        let free = self.field.free(&self.plan, n, &[a, b], p, limit_m);
        let beyond = |from: usize, other: usize| {
            self.plan
                .nodes
                .get(other)
                .is_some_and(|o| !self.field.on_side(from, o.at))
        };
        let crosses = beyond(a, b) || beyond(b, a);
        let sided = crosses || (self.field.on_side(a, p) && self.field.on_side(b, p));
        self.plan.nodes.pop();
        free && sided
    }

    /// The pole `n` of the net stands at `p` now.
    pub(in crate::power) fn moved(&mut self, n: usize, p: Point) {
        if let Some(node) = self.plan.nodes.get_mut(n) {
            self.field.restand(n, node.model.half_base_m, node.at, p);
            (node.at, node.placed) = (p, Some(p));
        }
    }

    /// The new pole `pole`, the last of the net, stands between `a` and `b`.
    pub(in crate::power) fn added(&mut self, pole: &Pole, a: usize, b: usize) {
        let n = self.plan.nodes.len();
        let new = node(pole);
        self.field
            .add_between(n, new.model.half_base_m, pole.at, a, b);
        self.plan.nodes.push(new);
    }

    /// [`face`] on the terrain of these places.
    pub(in crate::power) fn face(&self, pole: &mut Pole, wires: &[(Point, Arm, bool)]) {
        face(self.heightmap, pole, wires);
    }
}

/// Turns `pole` to its wires and sets its foot: `wires` has where each neighbour stands, the arm of this pole and
/// whether the span ends here. A pole without wires keeps its heading. A joint pole heads for its three lines, or for
/// its pair alone; with less it keeps its heading. A plain pole that lines still hang on a lower arm (a replaced joint
/// pole) heads along that pair.
pub(in crate::power) fn face(heightmap: &Heightmap, pole: &mut Pole, wires: &[(Point, Arm, bool)]) {
    let neighbour = |arm| wires.iter().find(|w| w.1 == arm).map(|w| w.0);
    let model = model_of(pole);
    if model.path == WOOD5_J.path {
        if let Some((plus, minus)) = neighbour(Arm::LowerPlus).zip(neighbour(Arm::LowerMinus)) {
            // without the third line, it stays on the side it is on
            let third = neighbour(Arm::Main)
                .unwrap_or_else(|| (pole.at.0 + pole.yaw.sin(), pole.at.1 + pole.yaw.cos()));
            pole.yaw = plan::joint_heading(pole.at, [plus, minus], third).0;
        }
    } else if !wires.is_empty() {
        let lower = wires.iter().any(|w| w.1 != Arm::Main);
        let towards: Vec<(Option<Point>, bool)> = wires
            .iter()
            .filter(|w| !lower || w.1 != Arm::Main)
            .map(|w| (Some(w.0), w.2))
            .collect();
        pole.yaw = plan::yaw_towards(pole.at, &towards);
        // that is the heading of a model whose z axis runs along the line
        if model.line_axis == LineAxis::X {
            pole.yaw = (pole.yaw - FRAC_PI_2).rem_euclid(TAU);
        }
    }
    pole.foot_m = foot(heightmap, pole.at, pole.yaw, model);
}
