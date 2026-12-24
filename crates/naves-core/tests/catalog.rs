// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests for the catalog of vanilla road pieces. The models are synthetic (see
//! `naves_core::catalog::testing`); no game data is used.

#![expect(
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI};

use naves_core::catalog::testing::{
    SYNTHETIC_CENTRE, SYNTHETIC_DECK_THICKNESS, synthetic_catalog, synthetic_models,
    synthetic_models_with_bridges,
};
use naves_core::catalog::{
    CatalogError, Family, PieceCatalog, PieceKind, RailPart, ThicknessSource,
};
use naves_formats::odol::OdolModel;

const PARTS: &str = "dz\\structures\\roads\\parts\\";

fn model(name: &str) -> String {
    format!("{PARTS}{name}.p3d")
}

fn empty_model(points: &[(&str, [f32; 3])]) -> OdolModel {
    OdolModel {
        version: 56,
        bbox_min: [0.0; 3],
        bbox_max: [0.0; 3],
        centre: [0.0; 3],
        memory: points
            .iter()
            .map(|(k, p)| ((*k).to_string(), vec![*p]))
            .collect(),
        properties: BTreeMap::new(),
        geometry: None,
        geometry_faces: Vec::new(),
        geometry_faces_error: None,
        roadway: Vec::new(),
    }
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn piece<'a>(
    c: &'a PieceCatalog,
    family: Family,
    name: &str,
) -> &'a naves_core::catalog::RoadPiece {
    let wanted = model(name);
    c.pieces(family)
        .iter()
        .find(|p| p.model == wanted)
        .unwrap_or_else(|| panic!("no piece {wanted}"))
}

#[test]
fn arc_angles_come_from_the_models() {
    let c = synthetic_catalog();
    let arc = piece(&c, Family::Asf3, "asf3_10 25");
    assert_eq!(arc.kind, PieceKind::Arc);
    assert!(near(arc.heading_change().to_degrees(), 10.0, 1e-4));
    assert!(near(arc.chord(), 4.358, 0.001));
    assert!(near(arc.width, 7.0, 1e-6));

    // the angle is read from the points, not from the "10" in the name
    let mut models = synthetic_models();
    let key = model("asf3_10 25");
    let turned = models["dz\\structures\\roads\\parts\\asf3_30 25.p3d"].clone();
    models.insert(key, turned);
    let c = PieceCatalog::from_models(&models).unwrap();
    let arc = piece(&c, Family::Asf3, "asf3_10 25");
    assert!(near(arc.heading_change().to_degrees(), 30.0, 1e-4));
}

#[test]
fn used_backwards_a_piece_turns_the_other_way() {
    let c = synthetic_catalog();
    let arc = piece(&c, Family::Asf3, "asf3_10 25");
    let back = arc.reversed();
    assert!(near(back.heading_change(), -arc.heading_change(), 1e-9));
    assert!(near(back.start.x, arc.end.x, 1e-12) && near(back.start.z, arc.end.z, 1e-12));
    assert!(near(back.end.x, arc.start.x, 1e-12) && near(back.end.z, arc.start.z, 1e-12));
    // both headings turn by pi, wrapped into (-pi, pi]
    let turned = (arc.end.heading + PI + PI).rem_euclid(2.0 * PI) - PI;
    assert!(near(back.start.heading.sin(), turned.sin(), 1e-9));
    assert!(near(back.start.heading.cos(), turned.cos(), 1e-9));
    assert_eq!(back.model, arc.model);
    assert!(near(back.chord(), arc.chord(), 1e-9));
}

#[test]
fn the_road_enters_an_end_cap_at_its_le_pe_end() {
    // the game's caps (`*_6konec`) draw the road surface at the `le`/`pe` edge and fade out towards `lb`/`pb`:
    // the road joins at `le`/`pe`, the dead end is `lb`/`pb`
    let c = synthetic_catalog();
    let cap = piece(&c, Family::City, "city_6konec");
    assert!(
        near(cap.start.z, 3.125, 1e-6),
        "enters at z {}",
        cap.start.z
    );
    assert!(near(cap.end.z, -3.125, 1e-6), "ends at z {}", cap.end.z);
    // and runs from there towards lb/pb, south in model coordinates
    assert!(near(cap.start.heading.abs(), PI, 1e-9));
    assert!(near(cap.chord(), 6.25, 1e-6));
}

#[test]
fn straights_and_end_caps_are_told_apart() {
    let c = synthetic_catalog();
    assert_eq!(piece(&c, Family::Mud, "mud_25").kind, PieceKind::Straight);
    assert!(near(piece(&c, Family::Mud, "mud_25").chord(), 25.0, 1e-6));
    assert!(near(piece(&c, Family::Mud, "mud_6").chord(), 6.25, 1e-6));
    assert_eq!(
        piece(&c, Family::City, "city_6konec").kind,
        PieceKind::EndCap
    );
    // a straight does not turn
    assert!(piece(&c, Family::Grav, "grav_12").heading_change().abs() < 1e-9);
}

#[test]
fn junction_ports_are_found() {
    let c = synthetic_catalog();
    let t = c.t_junction(Family::Asf3, Family::Asf3).unwrap();
    assert_eq!(t.model, model("kr_t_asf3_asf3"));
    assert_eq!(t.through, Family::Asf3);
    assert_eq!(t.side, Family::Asf3);
    assert_eq!(t.side_ports.len(), 1);
    let port = &t.side_ports[0];
    // on the left of the through road, pointing away from it (west)
    assert!(port.x < t.start.x);
    assert!(near(port.heading, -FRAC_PI_2, 1e-9));
    assert!(near(port.z, 0.0, 1e-9));

    let x = c.x_junction(Family::City, Family::City).unwrap();
    assert_eq!(x.side_ports.len(), 2);
    let headings: Vec<f64> = x.side_ports.iter().map(|p| p.heading).collect();
    assert!(headings.iter().any(|h| near(*h, -FRAC_PI_2, 1e-9)));
    assert!(headings.iter().any(|h| near(*h, FRAC_PI_2, 1e-9)));
}

#[test]
fn a_t_is_found_by_its_families() {
    let c = synthetic_catalog();
    assert!(c.t_junction(Family::Asf3, Family::Mud).is_some());
    // the list is not symmetric
    assert!(c.t_junction(Family::Asf2, Family::Asf3).is_some());
    assert!(c.t_junction(Family::Mud, Family::Asf3).is_none());
    assert!(c.t_junction(Family::Grav, Family::Grav).is_none());
}

#[test]
fn an_x_for_a_pair_that_does_not_exist_is_none() {
    let c = synthetic_catalog();
    assert!(c.x_junction(Family::Grav, Family::Grav).is_none());
    assert!(c.x_junction(Family::Asf3, Family::Asf1).is_none());
    assert!(c.x_junction(Family::Asf1, Family::Asf3).is_some());
}

#[test]
fn a_family_without_straights_names_the_missing_model() {
    let mut models = synthetic_models();
    models.retain(|k, _| !k.contains("grav_"));
    let e = PieceCatalog::from_models(&models).unwrap_err();
    assert!(matches!(e, CatalogError::NoStraight { .. }), "{e}");
    assert!(e.to_string().contains("grav_25"), "{e}");
}

#[test]
fn a_piece_without_its_points_names_the_model_and_the_point() {
    let mut models = synthetic_models();
    models
        .get_mut(&model("asf1_12"))
        .unwrap()
        .memory
        .remove("lb");
    let e = PieceCatalog::from_models(&models).unwrap_err();
    let text = e.to_string();
    assert!(text.contains("asf1_12") && text.contains("lb"), "{text}");
}

#[test]
fn models_that_are_not_road_pieces_are_left_out() {
    let before = synthetic_catalog();
    let mut models = synthetic_models();
    let spare = models[&model("asf3_25")].clone();
    for name in [
        "asf3_6_crosswalk",
        "runway_main",
        "taxiway_25",
        "centerline_25",
        "path_dirt_10",
        "asf1enoch_25",
        "kr_x_city_city_asf3",
        "decal_manhole",
    ] {
        models.insert(model(name), spare.clone());
    }
    let after = PieceCatalog::from_models(&models).unwrap();
    assert_eq!(after, before);
}

#[test]
fn bridges_keep_their_direction_and_deck_height() {
    let c = synthetic_catalog();
    assert!(c.bridges().len() >= 2);
    let stone = c
        .bridges()
        .iter()
        .find(|b| b.model.contains("stone"))
        .unwrap();
    assert!(near(stone.length, 25.0, 1e-4));
    assert!(near(stone.deck_height, 7.9, 1e-4));
    assert!(near(stone.start.heading, 0.0, 1e-9));
    // a bridge that lies along the x axis runs east
    let wood = c
        .bridges()
        .iter()
        .find(|b| b.model.contains("wood"))
        .unwrap();
    assert!(near(wood.start.heading, FRAC_PI_2, 1e-6));
    assert!(near(wood.width, 5.0, 1e-4));
}

#[test]
fn a_bridge_without_a_memory_lod_is_left_out() {
    let mut models = synthetic_models();
    models.insert(
        "dz\\structures\\roads\\bridges\\bridge_wood_50.p3d".to_string(),
        empty_model(&[]),
    );
    let before = synthetic_catalog();
    assert_eq!(PieceCatalog::from_models(&models).unwrap(), before);
}

#[test]
fn the_synthetic_catalog_is_complete() {
    let c = synthetic_catalog();
    for family in Family::ALL {
        assert!(c.pieces(family).len() >= 14, "{family:?}");
    }
    let junctions = Family::ALL
        .iter()
        .flat_map(|a| Family::ALL.iter().map(move |b| (*a, *b)))
        .filter(|(a, b)| c.t_junction(*a, *b).is_some() || c.x_junction(*a, *b).is_some())
        .count();
    // the dirt-track T is left out (`UNUSED_JUNCTIONS`)
    assert!(junctions >= 10);
}

#[test]
fn the_catalog_survives_a_json_round_trip() {
    let c = synthetic_catalog();
    let json = serde_json::to_string(&c).unwrap();
    let back: PieceCatalog = serde_json::from_str(&json).unwrap();
    assert_eq!(back, c);
}

#[test]
fn the_same_models_give_the_same_catalog() {
    let a = serde_json::to_string(&synthetic_catalog()).unwrap();
    let b = serde_json::to_string(&synthetic_catalog()).unwrap();
    assert_eq!(a, b);
}

#[test]
fn the_tightest_arc_is_the_smallest_radius_of_the_families_arcs() {
    let c = synthetic_catalog();
    for family in Family::ALL {
        let radius = c.tightest_arc(family).unwrap();
        // the synthetic set has a 60 degree arc of 10 m radius
        assert!((radius - 10.0).abs() < 1e-6, "{family:?}: {radius}");
    }
}

#[test]
fn a_bridge_deck_thickness_is_measured_from_the_geometry() {
    let c = PieceCatalog::from_models(&synthetic_models_with_bridges(&[
        ("bridge_stone_25", 25.0, 9.0, 7.9),
        ("bridge_wood_25", 31.6, 5.0, 0.05),
    ]))
    .unwrap();
    for b in c.bridges() {
        assert_eq!(b.thickness_source, ThicknessSource::Measured, "{}", b.model);
        assert!(
            near(b.deck_thickness, SYNTHETIC_DECK_THICKNESS, 1e-4),
            "{}",
            b.model
        );
    }
}

const STONE_25: &str = "dz\\structures\\roads\\bridges\\bridge_stone_25.p3d";
const WOOD2: &str = "dz\\structures_sakhal\\roads\\bridges\\bridge_wood2.p3d";
const CONCRETE3: &str = "dz\\structures_sakhal\\roads\\bridges\\bridge_concrete3.p3d";
const WOOD_25: &str = "dz\\structures\\roads\\bridges\\bridge_wood_25.p3d";
const CONCRETE_25: &str = "dz\\structures\\roads\\bridges\\bridge_concrete_25.p3d";

/// The synthetic models with the geometry of the deck of `path` reaching `thickness` below its surface.
fn with_thickness(models: &mut BTreeMap<String, OdolModel>, path: &str, thickness: f32) {
    let m = models.get_mut(path).unwrap();
    let deck = m.memory["lb"][0][1];
    m.geometry = Some(vec![[0.0, deck, 0.0], [0.0, deck - thickness, 1.0]]);
    // vertices only: the thickness is the lowest vertex near the deck
    m.geometry_faces = Vec::new();
}

fn bridge<'a>(c: &'a PieceCatalog, name: &str) -> &'a naves_core::catalog::BridgeModel {
    c.bridges().iter().find(|b| b.model.contains(name)).unwrap()
}

#[test]
fn an_unreadable_deck_takes_the_thickest_of_its_type_and_each_readable_one_keeps_its_own() {
    let mut models = synthetic_models();
    with_thickness(&mut models, STONE_25, 1.0);
    with_thickness(&mut models, WOOD_25, 0.5);
    // a second wooden bridge whose geometry cannot be read
    models.get_mut(WOOD2).unwrap().geometry = None;
    let c = PieceCatalog::from_models(&models).unwrap();
    assert!(near(bridge(&c, "stone_25").deck_thickness, 1.0, 1e-4));
    assert!(near(bridge(&c, "wood_25").deck_thickness, 0.5, 1e-4));
    let unreadable = bridge(&c, "wood2");
    assert_eq!(unreadable.thickness_source, ThicknessSource::SameType);
    assert!(
        near(unreadable.deck_thickness, 0.5, 1e-4),
        "{}",
        unreadable.deck_thickness
    );
    // it is level at that depth over its whole length, and the build is told
    assert_eq!(unreadable.solid.len(), 0);
    assert!(
        unreadable
            .underside
            .depth
            .iter()
            .all(|d| near(*d, 0.5, 1e-4))
    );
    assert!(
        c.warnings()
            .iter()
            .any(|w| w.contains("bridge_wood2") && w.contains("thickest deck of its type"))
    );
    assert_eq!(
        bridge(&c, "wood_25").thickness_source,
        ThicknessSource::Vertices
    );
    // the model with faces keeps its own measure
    assert_eq!(
        bridge(&c, "metal_25").thickness_source,
        ThicknessSource::Measured
    );
}

#[test]
fn an_unreadable_deck_of_a_type_without_a_readable_one_takes_the_thickest_of_all() {
    let mut models = synthetic_models();
    with_thickness(&mut models, STONE_25, 1.0);
    with_thickness(&mut models, WOOD_25, 0.5);
    models.get_mut(WOOD2).unwrap().geometry = Some(vec![]);
    models.get_mut(CONCRETE3).unwrap().geometry = None;
    let mut concrete = models[STONE_25].clone();
    concrete.geometry = None;
    models.insert(CONCRETE_25.to_string(), concrete);
    let c = PieceCatalog::from_models(&models).unwrap();
    let thickest = c
        .bridges()
        .iter()
        .filter(|b| {
            matches!(
                b.thickness_source,
                ThicknessSource::Measured | ThicknessSource::Vertices
            )
        })
        .map(|b| b.deck_thickness)
        .fold(0.0, f64::max);
    let b = bridge(&c, "concrete_25");
    assert_eq!(b.thickness_source, ThicknessSource::Thickest);
    assert!(near(b.deck_thickness, thickest, 1e-4));
    assert!(thickest >= 1.0);
    assert!(
        c.warnings()
            .iter()
            .any(|w| w.contains("bridge_concrete_25") && w.contains("thickest deck of all"))
    );
}

#[test]
fn with_no_readable_bridge_the_thickness_is_unknown_not_zero() {
    let mut models = synthetic_models();
    for m in models.values_mut() {
        m.geometry = None;
    }
    let c = PieceCatalog::from_models(&models).unwrap();
    assert!(
        c.bridges()
            .iter()
            .all(|b| b.thickness_source == ThicknessSource::Unknown)
    );
}

#[test]
fn geometry_far_below_the_deck_is_a_pier_not_the_deck() {
    let mut models = synthetic_models();
    let key = "dz\\structures\\roads\\bridges\\bridge_stone_25.p3d";
    // the deck at 7.9: its beams down to 6.9, a pier down to 0
    let m = models.get_mut(key).unwrap();
    m.geometry = Some(vec![[0.0, 7.9, 0.0], [0.0, 6.9, 1.0], [0.0, 0.0, 2.0]]);
    m.geometry_faces = Vec::new();
    let c = PieceCatalog::from_models(&models).unwrap();
    let stone = c
        .bridges()
        .iter()
        .find(|b| b.model.contains("stone_25"))
        .unwrap();
    assert!(
        near(stone.deck_thickness, 1.0, 1e-4),
        "{}",
        stone.deck_thickness
    );
}

#[test]
fn a_geometry_lod_with_nothing_near_the_deck_is_not_called_unreadable() {
    let mut models = synthetic_models();
    let m = models.get_mut(STONE_25).unwrap();
    let deck = m.memory["lb"][0][1];
    // a pier only, 10 m below the deck, and no faces
    m.geometry = Some(vec![[0.0, deck - 10.0, 0.0]]);
    m.geometry_faces = Vec::new();
    let c = PieceCatalog::from_models(&models).unwrap();
    assert!(
        c.warnings()
            .iter()
            .any(|w| w.contains("bridge_stone_25") && w.contains("no vertex within 4 m")),
        "{:?}",
        c.warnings()
    );
    assert!(
        !c.warnings()
            .iter()
            .any(|w| w.contains("bridge_stone_25") && w.contains("cannot be read"))
    );
}

#[test]
fn junctions_lists_the_t_and_the_x_junctions() {
    let c = synthetic_catalog();
    let listed = c.junctions().count();
    assert!(listed > 0);
    let t = c.t_junction(Family::Asf2, Family::Asf2).unwrap();
    assert!(c.junctions().any(|j| j.model == t.model));
}

#[test]
fn the_footprint_is_the_selector_outline() {
    let c = synthetic_catalog();
    // a straight piece: the rectangle of its width between its ports, centred on the origin
    let straight = piece(&c, Family::Asf3, "asf3_25");
    let (length, width) = (straight.chord(), straight.width);
    let outline = c.footprint(&straight.model).unwrap();
    let (hx, hy) = (length / 2.0, width / 2.0);
    let corners = [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)];
    assert_eq!(outline.len(), corners.len(), "{outline:?}");
    for (point, corner) in outline.iter().zip(corners) {
        assert!(
            near(point.0, corner.0, 1e-9) && near(point.1, corner.1, 1e-9),
            "{point:?} is not {corner:?}"
        );
    }
    // a bridge is outlined between its ports, a panel by its sides
    let bridge = c.bridges().first().unwrap();
    let outline = c.footprint(&bridge.model).unwrap();
    let long = outline.iter().map(|p| p.0.abs()).fold(0.0, f64::max);
    assert!(near(long, bridge.length / 2.0, 1e-9), "{long}");
    let panel = c.panels().first().unwrap();
    let outline = c.footprint(&panel.model).unwrap();
    let along = outline.iter().map(|p| p.0.abs()).fold(0.0, f64::max);
    assert!(near(along, panel.along / 2.0, 1e-9), "{along}");
    // a model the catalog does not know has no outline
    assert!(c.footprint("dz\\rocks\\rock_big.p3d").is_none());
    // and a road part is a piece, a junction or a panel: a bridge is not
    assert!(c.is_road_part(&straight.model));
    assert!(c.is_road_part(&panel.model));
    let junction = c.t_junction(Family::Asf3, Family::Asf3).unwrap();
    assert!(c.is_road_part(&junction.model));
    assert!(!c.is_road_part(&bridge.model));
    assert!(!c.is_road_part("dz\\rocks\\rock_big.p3d"));
}

#[test]
fn a_piece_of_track_and_a_rail_bridge_have_a_footprint_and_a_signal_has_none() {
    let c = synthetic_catalog();
    for part in [RailPart::Straight, RailPart::Arc, RailPart::Bridge] {
        let piece = c
            .rail(Family::Rail)
            .iter()
            .find(|piece| piece.part == part)
            .unwrap_or_else(|| panic!("the synthetic catalog has a {part:?}"));
        let outline = c.footprint(&piece.model).unwrap();
        // the length of the piece along the track, the width of the track at its sleepers across it
        let long = outline.iter().map(|p| p.0.abs()).fold(0.0, f64::max);
        let wide = outline.iter().map(|p| p.1.abs()).fold(0.0, f64::max);
        assert!(near(long, piece.length_m / 2.0, 1e-9), "{part:?} {long}");
        assert!(
            near(wide, Family::Rail.width_m() / 2.0, 1e-9),
            "{part:?} {wide}"
        );
        // placed by hand it stands on its author's zero, which its middle is the bounding centre away from
        let [x, _, z] = SYNTHETIC_CENTRE.map(f64::from);
        let placed = c.placed_footprint(&piece.model).unwrap();
        assert_eq!(placed.len(), outline.len());
        for (placed, centred) in placed.iter().zip(&outline) {
            assert!(near(placed.0, centred.0 + z, 1e-9), "{part:?} {placed:?}");
            assert!(near(placed.1, centred.1 + x, 1e-9), "{part:?} {placed:?}");
        }
    }
    // a road part and a bridge are positioned by their centre, also when the user places them
    let straight = &piece(&c, Family::Asf3, "asf3_25").model;
    let bridge = &c.bridges().first().unwrap().model;
    for model in [straight, bridge] {
        assert_eq!(c.placed_footprint(model), c.footprint(model), "{model}");
    }
    let signal = c
        .rail(Family::Rail)
        .iter()
        .find(|piece| piece.part == RailPart::Signal);
    if let Some(signal) = signal {
        assert!(c.footprint(&signal.model).is_none());
    }
}

#[test]
fn dirt_tracks_have_no_t_junction() {
    // the game's T for two dirt tracks is a white concrete slab; tracks meet overlaid instead
    let c = synthetic_catalog();
    assert!(c.t_junction(Family::Mud, Family::Mud).is_none());
    assert!(c.t_junction(Family::Asf3, Family::Mud).is_some());
}

// ---- rail pieces ----

const RAIL: &str = "dz\\structures\\rail\\";

fn rail_piece<'a>(
    c: &'a PieceCatalog,
    family: Family,
    name: &str,
) -> &'a naves_core::catalog::RailPiece {
    let wanted = name.to_ascii_lowercase();
    c.rail(family)
        .iter()
        .find(|p| p.model.rsplit('\\').next() == Some(&format!("{wanted}.p3d")))
        .unwrap_or_else(|| panic!("no rail piece {name}"))
}

#[test]
fn rail_names_classify_as_the_spike_found() {
    use naves_core::catalog::RailPart::{
        Arc, Barrier, Bridge, BridgeEnd, CrossingBlock, Down, LineBreak, PlatformSegment,
        PlatformStart, Signal, Straight, TurnoutL, TurnoutR, Up,
    };
    use naves_core::catalog::rail::classify;
    let table = [
        ("Rail_TrackE_2", Some(Straight)),
        ("Rail_TrackE_40", Some(Straight)),
        ("Rail_TrackE_L25_10", Some(Arc)),
        ("Rail_TrackE_R25_5", Some(Arc)),
        ("Rail_TrackE_L30_20", Some(Arc)),
        ("Rail_TrackE_TurnOutL", Some(TurnoutL)),
        ("Rail_TrackE_TurnOutR", Some(TurnoutR)),
        ("Rail_TrackSmall_3m", Some(Straight)),
        ("Rail_TrackSmall_15deg", Some(Arc)),
        ("Rail_TrackSmall_TurnOutR", Some(TurnoutR)),
        ("Rail_Track_Up_25", Some(Up)),
        ("Rail_Track_Down_40", Some(Down)),
        ("Rail_Crossing_Block_10", Some(CrossingBlock)),
        ("Rail_Crossing_Block_Small", Some(CrossingBlock)),
        ("Rail_Crossing_Barrier", Some(Barrier)),
        ("Rail_Signals", Some(Signal)),
        ("Rail_LineBreak_Iron", Some(LineBreak)),
        ("Rail_Platform_Start", Some(PlatformStart)),
        ("Rail_Platform_Segment", Some(PlatformSegment)),
        ("Rail_Bridge_15", Some(Bridge)),
        ("Rail_Bridge_40", Some(Bridge)),
        ("Rail_Bridge_15_End", Some(BridgeEnd)),
        // a path and an extension are fine
        (
            "dz\\structures\\rail\\tracks\\Rail_TrackE_8.p3d",
            Some(Straight),
        ),
        // the plain set is not used, except for its grades; passing loops, skew pieces and the rest are not pieces
        ("Rail_Track_25", None),
        ("Rail_Track_L25_10", None),
        ("Rail_Track_TurnOutL", None),
        ("Rail_Track_Passing_25", None),
        ("Rail_Track_SP", None),
        ("Rail_Track_LB_RE", None),
        ("Rail_TrackSmall_Switch", None),
        ("Rail_Bridge_15_3tracks", None),
        ("Rail_Station_Big", None),
        ("Rail_PoleT", None),
        // the twins with and without a land-contact line
        ("Rail_TrackE_25_lc", None),
        ("Rail_TrackE_8_nolc", None),
        ("asf1_25", None),
    ];
    for (name, part) in table {
        assert_eq!(classify(name), part, "{name}");
    }
}

#[test]
fn a_rail_piece_without_end_points_takes_its_ends_from_the_box() {
    let mut models = synthetic_models();
    // a crossing block: no memory points, a box 3.28 wide and 9.06 long off the origin; the name says 10 m
    let mut block = empty_model(&[]);
    block.bbox_min = [-1.64, -1.058, -4.378];
    block.bbox_max = [1.64, 1.058, 4.679];
    models.insert(format!("{RAIL}misc\\rail_crossing_block_10.p3d"), block);
    // a signal: no points, no length in the name: the box says how long it is
    let mut signal = empty_model(&[]);
    signal.bbox_min = [-0.5, 0.0, -0.7];
    signal.bbox_max = [0.5, 8.0, 0.7];
    models.insert(format!("{RAIL}misc\\rail_signals.p3d"), signal);
    let c = PieceCatalog::from_models(&models).unwrap();
    let block = rail_piece(&c, Family::Rail, "rail_crossing_block_10");
    assert_eq!(block.part, RailPart::CrossingBlock);
    assert!(near(block.length_m, 10.0, 1e-9), "{}", block.length_m);
    assert_eq!(block.ports.len(), 2);
    let centre = f64::midpoint(-4.378, 4.679);
    assert!(
        near(block.ports[0].y, centre - 5.0, 1e-4),
        "{:?}",
        block.ports
    );
    assert!(
        near(block.ports[1].y, centre + 5.0, 1e-4),
        "{:?}",
        block.ports
    );
    assert!(block.ports.iter().all(|p| near(p.x, 0.0, 1e-9)));
    let signal = rail_piece(&c, Family::Rail, "rail_signals");
    assert!(near(signal.length_m, 1.4, 1e-6), "{}", signal.length_m);
    assert!(near(signal.ports[0].y, -0.7, 1e-6) && near(signal.ports[1].y, 0.7, 1e-6));
}

#[test]
fn straights_of_rail_are_2_4_8_25_40() {
    let c = synthetic_catalog();
    assert_eq!(c.straights(Family::Rail), vec![2.0, 4.0, 8.0, 25.0, 40.0]);
    assert_eq!(c.straights(Family::RailSmall), vec![3.0, 10.0, 20.0]);
    // a grade, a crossing block and the plain 25 m piece are not straights; roads have no rail straights
    assert_eq!(c.straights(Family::Asf1).len(), 0);
    assert!(
        c.rail(Family::Rail)
            .iter()
            .all(|p| !p.model.ends_with("rail_track_25.p3d"))
    );
}

#[test]
fn rail_ends_come_from_the_points_of_each_piece() {
    let c = synthetic_catalog();
    // each hand has its own points: R25_5 is not the mirror of L25_5
    let l = rail_piece(&c, Family::Rail, "rail_tracke_l25_5");
    let r = rail_piece(&c, Family::Rail, "rail_tracke_r25_5");
    assert!(near(l.ports[0].x, -0.138, 1e-4) && near(r.ports[0].x, 0.338, 1e-4));
    // the turn is read from the name's table (L30_20 is 10 degrees), left is negative
    assert!(near(l.angle_deg, -5.0, 1e-9) && near(r.angle_deg, 5.0, 1e-9));
    let wide = rail_piece(&c, Family::Rail, "rail_tracke_l30_20");
    assert!(near(wide.angle_deg, -10.0, 1e-9));
    // heights of the points are not used
    assert!(l.ports.iter().all(|p| p.y.abs() < 13.0));
    // the arc is longer than its chord
    assert!(l.length_m > 24.977 && l.length_m < 25.0, "{}", l.length_m);
    assert!(near(l.ports[0].heading, 2.5_f64.to_radians(), 1e-9));
    assert!(near(l.ports[1].heading, -(2.5_f64.to_radians()), 1e-9));
    // the small curves turn right as shipped, the chord starts along the axis
    let small = rail_piece(&c, Family::RailSmall, "rail_tracksmall_15deg");
    assert!(near(small.angle_deg, 15.0, 1e-9));
    assert!(near(small.ports[0].heading, 0.0, 1e-9));
    assert!(near(small.ports[1].heading, 15.0_f64.to_radians(), 1e-9));
    // turnouts: through route from map2 to map1, the branch end last; TurnOutR's wrong map3 is mirrored
    let tl = rail_piece(&c, Family::Rail, "rail_tracke_turnoutl");
    let tr = rail_piece(&c, Family::Rail, "rail_tracke_turnoutr");
    assert_eq!((tl.part, tr.part), (RailPart::TurnoutL, RailPart::TurnoutR));
    assert_eq!(tl.ports.len(), 3);
    assert!(near(tl.length_m, 25.0, 1e-4));
    assert!(near(tl.ports[2].x, -1.828, 1e-4), "{:?}", tl.ports);
    assert!(near(tr.ports[2].x, 1.828, 1e-4), "{:?}", tr.ports);
    assert!(near(tr.ports[2].y, 11.595, 1e-4));
    // grades: constant ramps, up rises towards +z
    let up = rail_piece(&c, Family::Rail, "rail_track_up_25");
    let down = rail_piece(&c, Family::Rail, "rail_track_down_40");
    assert_eq!((up.part, down.part), (RailPart::Up, RailPart::Down));
    assert!(near(up.grade, 0.0221, 1e-4) && near(down.grade, -0.0138, 1e-4));
    // a plain piece has none
    assert!(near(l.grade, 0.0, 1e-12));
}

#[test]
fn the_rail_pieces_do_not_change_the_roads() {
    // road families are the six, in their order; rail is separate
    assert_eq!(Family::ALL.len(), 6);
    assert_eq!(Family::RAILS, [Family::Rail, Family::RailSmall]);
    for family in Family::RAILS {
        assert!(near(family.width_m(), 4.5, 1e-12));
        assert!(Family::from_prefix(family.prefix()).is_none());
        assert_eq!(
            PieceCatalog::from_models(&synthetic_models())
                .unwrap()
                .pieces(family)
                .len(),
            0
        );
    }
}

#[test]
fn catalog_memo_is_shared_on_clone_and_skipped_in_eq_and_serde() {
    use naves_core::roadfit::{EndGoal, FitRules, Pose};

    let c = synthetic_catalog();
    let shared = c.clone();
    c.fits()
        .fit(
            &[(0.0, 0.0), (0.0, 100.0)],
            Pose {
                x: 0.0,
                y: 0.0,
                heading: 0.0,
            },
            EndGoal::Free,
            c.pieces(Family::Asf3),
            &FitRules::road(),
        )
        .unwrap();
    assert_eq!(shared.fits().counts(), (1, 1, 0));

    let fresh = c.with_fresh_fits();
    assert_eq!(fresh.fits().counts(), (0, 0, 0));
    assert_eq!(c, fresh);

    let debug = format!("{c:?}");
    assert!(debug.contains("FitMemo"), "{debug}");

    let roundtrip: PieceCatalog =
        serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(roundtrip.fits().counts(), (0, 0, 0));
    assert_eq!(c, roundtrip);
}
