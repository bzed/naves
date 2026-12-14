// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corridor model: what a road, a track and a channel need between them (spec 4).

use naves_core::corridor::{Channel, Extra, Member, Side, WaterClass, room};
use naves_core::railclear::RAIL_ROAD_CLEARANCE_M;
use naves_core::roadnet::NO_NODE;

/// The ends of a line that shares no node with another member.
const NONE: [i64; 2] = [NO_NODE, NO_NODE];

/// A member's line; the lengths along it are what the tests ask for.
fn line() -> Vec<(f64, f64)> {
    vec![(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)]
}

/// `got` is `want` to the rounding of the arithmetic.
fn assert_close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-9, "{got} is not {want}");
}

#[test]
fn a_track_needs_six_metres_to_the_edge_of_a_road() {
    let rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    assert_close(room(&rail, 0.0, &road, 0.0, true, 0.0), 6.0 + 3.0);
    assert_close(
        room(&rail, 0.0, &road, 0.0, true, 0.0) - road.half_m,
        RAIL_ROAD_CLEARANCE_M,
    );
}

#[test]
fn channels_have_the_design_s_top_widths() {
    assert_close(Channel::of(WaterClass::River, None).top_m(), 21.0);
    assert_close(Channel::of(WaterClass::Stream, None).top_m(), 4.2);
    assert_close(Channel::of(WaterClass::Creek, None).top_m(), 2.3);
    assert_close(Channel::of(WaterClass::Stream, Some(5.0)).top_m(), 6.2);
}

#[test]
fn odd_widths_fall_back_to_the_class() {
    for width in [Some(0.0), Some(-1.0), Some(f64::NAN), Some(1e9)] {
        assert_close(Channel::of(WaterClass::Stream, width).top_m(), 4.2);
        assert_close(Channel::of(WaterClass::River, width).top_m(), 21.0);
    }
    // a width above 200 m is not believed
    assert_close(Channel::of(WaterClass::Stream, Some(201.0)).top_m(), 4.2);
    assert_close(
        Channel::of(WaterClass::River, Some(f64::INFINITY)).top_m(),
        21.0,
    );
    // a believable one replaces the bed, and the banks stay the class's
    assert_close(Channel::of(WaterClass::River, Some(200.0)).top_m(), 206.0);
}

#[test]
fn odd_input_never_makes_the_room_nan() {
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    for width in [
        None,
        Some(0.0),
        Some(-1.0),
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(1e9),
    ] {
        let stream = Member::water(
            "w",
            line(),
            NONE,
            Channel::of(WaterClass::Stream, width),
            WaterClass::Stream,
        );
        let need = room(&stream, 0.0, &road, 0.0, true, 0.0);
        assert!(need.is_finite() && need > 0.0, "{width:?} gave {need}");
        // the height difference is untrusted too: a NaN one is level ground
        let need = room(&road, 0.0, &stream, 50.0, false, f64::NAN);
        assert!(need.is_finite() && need > 0.0, "{width:?} gave {need}");
    }
    // a channel whose banks are broken still has a bed
    let flat = Channel {
        bed_m: 3.0,
        depth_m: 0.6,
        bank_slope: 0.0,
    };
    let odd = Member::water("w", line(), NONE, flat, WaterClass::Stream);
    assert_close(flat.top_m(), 3.0);
    let need = room(&odd, 0.0, &road, 0.0, true, 4.0);
    assert!(need.is_finite() && need > 0.0, "{need}");
}

#[test]
fn a_stream_needs_four_point_six_metres_to_a_road_s_edge_and_seven_point_six_to_a_track() {
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    let rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    for (class, to_road_edge, to_track) in [
        (WaterClass::Stream, 4.6, 7.6),
        (WaterClass::River, 13.0, 16.0),
        (WaterClass::Creek, 3.65, 6.65),
    ] {
        let water = Member::water("w", line(), NONE, Channel::of(class, None), class);
        assert_close(
            room(&water, 0.0, &road, 0.0, true, 0.0) - road.half_m,
            to_road_edge,
        );
        assert_close(room(&water, 0.0, &rail, 0.0, true, 0.0), to_track);
    }
}

#[test]
fn a_height_difference_adds_the_slope_s_width_up_to_six_metres() {
    let rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    let level = room(&rail, 0.0, &road, 0.0, true, 0.0);
    // rail (fill 0.5) 2 m above a road, dz = +2.0: +4.0
    assert_close(room(&rail, 0.0, &road, 0.0, true, 2.0), level + 4.0);
    // 5 m above, dz = +5.0: +6.0 (cap)
    assert_close(room(&rail, 0.0, &road, 0.0, true, 5.0), level + 6.0);
    // the rail (cut 1:1.5) 2 m below the road, dz = −2.0: +3.0, its cut slope
    assert_close(room(&rail, 0.0, &road, 0.0, true, -2.0), level + 3.0);
    // the same pair the other way round: the road has no slope of its own, so the rail's fill sets the ground
    // between them, and the rail standing 2 m higher needs +4.0
    assert_close(room(&road, 0.0, &rail, 0.0, false, -2.0), level + 4.0);
}

#[test]
fn a_platform_widens_its_side_only_over_its_length() {
    let mut rail = Member::rail("r", line(), NONE, 5.0, 115.0);
    rail.extras.push(Extra {
        from_m: 20.0,
        to_m: 80.0,
        side: Side::Left,
        half_m: 1.5,
    });
    assert!(rail.half_at(50.0, Side::Left) > rail.half_at(50.0, Side::Right));
    assert_close(
        rail.half_at(50.0, Side::Right),
        rail.half_at(10.0, Side::Left),
    );
    assert_close(rail.half_at(50.0, Side::Left), 2.5 + 1.5);
    assert_close(
        rail.half_at(90.0, Side::Left),
        rail.half_at(90.0, Side::Right),
    );
    // and the room to a road on the platform's side is what the platform needs
    let road = Member::road("a", line(), NONE, 6.0, 12.0);
    assert!(room(&rail, 50.0, &road, 50.0, true, 0.0) > room(&rail, 50.0, &road, 50.0, false, 0.0));
}
