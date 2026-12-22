// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The findings of the grid height solve: what a rule of the roads had to give way on, where, and how much.
//!
//! The solve reports every slack it used ([`crate::gridsolve::UsedSlack`]); a site asks about a place, not about
//! every sample of a road, so the slacks are merged into the squares of the report: one finding per rule and per
//! [`SQUARE_M`] square, with the largest slack of that square. A rule that gave way over a hundred metres of road is
//! one finding with the worst metre of it, not a hundred.
//!
//! Each slack belongs to one of the [`Rule`]s the report has ([`crate::validate`]), so a site of the grid height
//! solve reads like every other finding of the build, with the same id and the same list in the editor.
//!
//! Nothing here changes the terrain: this is the report of what the solve could not keep.

use std::collections::{BTreeMap, btree_map::Entry};

use crate::roadplace::PlacedNetwork;
use crate::validate::{Rule, Violation};

use super::{SlackRule, UsedSlack};

/// The side of one square of the report, in metres: slacks of one rule inside a square are one finding.
pub const SQUARE_M: f64 = 50.0;

/// One finding of the grid height solve: the largest used slack of one rule in one 50 m square.
#[derive(Debug, Clone, PartialEq)]
pub struct GridFinding {
    /// What the solve gave way on, as the report names it.
    pub rule: Rule,
    /// Where the largest slack of the square was used, in map metres.
    pub at: (f64, f64),
    /// How much of it, in the unit the message uses.
    pub amount: f64,
    /// The stretch of the road the slack belongs to, `None` where it belongs to no single road.
    pub road: Option<String>,
    /// The slack the rule stands for, which words the message: [`Rule::RoadGrade`] is both a grade and a grade
    /// break, and the two are measured differently.
    slack: SlackRule,
}

/// The findings of `used`, the slacks the solution took: one per [`Rule`] and 50 m square, holding the largest
/// slack of that square, sorted by rule id and then by the square.
pub(crate) fn of_slacks(net: &PlacedNetwork, used: &[UsedSlack]) -> Vec<GridFinding> {
    let mut found = Vec::new();
    for used in used {
        let slack = used.slack.rule;
        let placed = used.slack.road.and_then(|road| net.roads.get(road));
        // the bed of an abandoned line keeps the limits of a road: it is no railway for the rail rules
        let rail = used.slack.road.is_some_and(|index| {
            !net.path_roads.contains(&index)
                && net
                    .roads
                    .get(index)
                    .is_some_and(|road| road.family.is_rail())
        });
        let rule = rule_of(slack, rail);
        let road = placed.map(|road| road.slot.stretch.clone());
        found.push(GridFinding {
            rule,
            at: used.slack.at,
            amount: used.amount,
            road,
            slack,
        });
    }
    merged(found)
}

/// The findings of the water ties that snapped to no joint: where the solved terrain at the tie's place lies more than
/// [`crate::rail::LEVEL_STEP_TOLERANCE_M`] under the bank top the road was to be held at, the road stands in the water
/// there, as the joint solve reports it. They are merged with `findings`: one per rule and 50 m square, the largest.
pub(crate) fn with_dropped_ties(
    findings: Vec<GridFinding>,
    dropped: &[super::rules::DroppedTie],
    solved: &crate::heightmap::Heightmap,
) -> Vec<GridFinding> {
    let found: Vec<GridFinding> = dropped
        .iter()
        .filter_map(|tie| {
            let height = solved.sample_game(tie.at.0, tie.at.1);
            let under = tie.bank_top - height;
            (under.is_finite() && under > crate::rail::LEVEL_STEP_TOLERANCE_M).then(|| {
                GridFinding {
                    rule: Rule::RoadInWater,
                    at: tie.at,
                    amount: under,
                    road: Some(tie.stretch.clone()),
                    slack: SlackRule::WaterTie,
                }
            })
        })
        .chain(findings)
        .collect();
    merged(found)
}

/// `found` merged into one finding per [`Rule`] and 50 m square, holding the largest of that square, sorted by rule id
/// and then by the square.
fn merged(found: Vec<GridFinding>) -> Vec<GridFinding> {
    let mut squares: BTreeMap<(Rule, i64, i64), GridFinding> = BTreeMap::new();
    for finding in found {
        let Some(square) = square_of(finding.at) else {
            continue;
        };
        match squares.entry((finding.rule, square.0, square.1)) {
            Entry::Occupied(mut kept) => {
                // the first finding of a square wins a tie, so the report does not depend on the order of the solution
                if finding.amount > kept.get().amount {
                    kept.insert(finding);
                }
            }
            Entry::Vacant(empty) => {
                empty.insert(finding);
            }
        }
    }
    let mut squares: Vec<((Rule, i64, i64), GridFinding)> = squares.into_iter().collect();
    squares.sort_by(|((rule_a, x_a, y_a), _), ((rule_b, x_b, y_b), _)| {
        rule_a
            .id()
            .cmp(rule_b.id())
            .then(x_a.cmp(x_b))
            .then(y_a.cmp(y_b))
    });
    squares.into_iter().map(|(_, finding)| finding).collect()
}

/// The `rail_in_water` violations of the beds of railways that lie under the water: where the track is, how high, and how high
/// the surface stands there. The track does not give way, so the finding is the water's.
#[must_use]
pub fn rail_water_violations(places: &[super::RailInWater]) -> Vec<Violation> {
    places
        .iter()
        .map(|place| Violation {
            rule: Rule::RailInWater,
            at: place.at,
            message: format!(
                "The railway's bed is at {:.2} m here, {:.2} m under the water surface ({:.2} m): the track keeps its \
                 height and the water is not held away from it",
                place.height,
                place.surface - place.height,
                place.surface
            ),
        })
        .collect()
}

/// The violations `findings` make, one each, in the order they are given.
#[must_use]
pub fn violations(findings: &[GridFinding]) -> Vec<Violation> {
    findings
        .iter()
        .map(|finding| Violation {
            rule: finding.rule,
            at: finding.at,
            message: message(finding),
        })
        .collect()
}

/// The rule the report knows a slack by: the grade and the break of the grade of a railway (`rail`) are the rules
/// `rail_grade` and `rail_grade_change`.
fn rule_of(slack: SlackRule, rail: bool) -> Rule {
    match slack {
        SlackRule::Grade if rail => Rule::RailGrade,
        SlackRule::GradeBreak if rail => Rule::RailGradeChange,
        SlackRule::Grade | SlackRule::GradeBreak => Rule::RoadGrade,
        SlackRule::Lean | SlackRule::FlatAcross => Rule::RoadNotDrivable,
        SlackRule::Bank => Rule::BankTooSteep,
        SlackRule::Clearance => Rule::BridgeClearance,
        SlackRule::RailClearance => Rule::RailClearance,
        SlackRule::WaterClearance => Rule::WaterClearance,
        SlackRule::DeckEnd => Rule::BridgeEndStep,
        SlackRule::Water | SlackRule::WaterTie => Rule::RoadInWater,
        SlackRule::BranchTie => Rule::RailLevelCrossingStep,
        SlackRule::BankTie => Rule::RoadRailConflict,
    }
}

/// What a finding says, in the unit of its slack: per cent for what is measured as rise over run, else metres.
fn message(finding: &GridFinding) -> String {
    let road = match &finding.road {
        Some(stretch) => format!(" (road {stretch})"),
        None => String::new(),
    };
    let percent = finding.amount * 100.0;
    match finding.slack {
        SlackRule::Grade => format!(
            "The grid height solve could not keep the grade here: {percent:.1} % over the ceiling of the road{road}"
        ),
        SlackRule::GradeBreak => format!(
            "The grid height solve could not keep the grade here: it changes {percent:.1} % faster than the vertical \
             radius allows{road}"
        ),
        SlackRule::Lean => format!(
            "The grid height solve could not keep the road drivable here: it leans {percent:.1} % across more than a \
             car takes{road}"
        ),
        SlackRule::FlatAcross => format!(
            "The grid height solve could not keep the surface here flat: it is {:.2} m off flat across{road}",
            finding.amount
        ),
        SlackRule::Bank => format!(
            "The grid height solve could not keep the bank here: the bank is {:.2} m steeper than the cut or fill \
             slope allows",
            finding.amount
        ),
        SlackRule::RailClearance => format!(
            "The grid height solve could not keep the clearance over or under the railway here: {:.2} m are missing",
            finding.amount
        ),
        SlackRule::Clearance => format!(
            "The grid height solve could not keep the clearance here: {:.2} m are missing under the deck",
            finding.amount
        ),
        SlackRule::WaterClearance => format!(
            "The grid height solve could not keep the clearance over the water here: {:.2} m are missing under the \
             deck",
            finding.amount
        ),
        SlackRule::DeckEnd => format!(
            "The grid height solve could not meet the deck at its end here: the terrain is {:.2} m off it",
            finding.amount
        ),
        SlackRule::BranchTie => format!(
            "The grid height solve could not hold the branch of the turnout here at the turnout's height: it is {:.2} m off",
            finding.amount
        ),
        SlackRule::Water => format!(
            "The grid height solve could not keep the road above the water here: it lies {:.2} m below the surface",
            finding.amount
        ),
        SlackRule::WaterTie => format!(
            "The grid height solve could not hold the road at the bank top of the water here: it lies {:.2} m below \
             it",
            finding.amount
        ),
        SlackRule::BankTie => format!(
            "The grid height solve could not bring the two lines here together: they are {:.2} m apart in height more \
             than the slope between them takes, {}",
            finding.amount,
            crate::corridor::BANK_TIE_CONFLICT
        ),
    }
}

/// The 50 m square the map point `at` falls into, `None` where it is no position (a row written at a NaN).
pub(super) fn square_of(at: (f64, f64)) -> Option<(i64, i64)> {
    Some((axis_of(at.0)?, axis_of(at.1)?))
}

/// The number of the 50 m square of one axis a coordinate falls into.
fn axis_of(value: f64) -> Option<i64> {
    if !value.is_finite() {
        return None;
    }
    let square = (value / SQUARE_M).floor().clamp(-SQUARE_MAX, SQUARE_MAX);
    Some(as_i64(square))
}

/// The largest square number [`axis_of`] returns: a map is a few hundred squares across, so this is no map.
const SQUARE_MAX: f64 = 1.0e9;

/// `square` as the integer of the report: finite and clamped to ±[`SQUARE_MAX`] by its caller.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is finite and clamped to ±SQUARE_MAX, so the cast to i64 is exact"
)]
fn as_i64(square: f64) -> i64 {
    square as i64
}
