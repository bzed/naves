// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the world file has the rails and the water: what the build lays stays where it laid it (its heights and
//! places are those of the bounding centre, which the world file stores), what the user chose stands on its author's
//! zero, and a world with only tracks has no road network to look for.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test code; failing loudly is the point")]

mod common;
mod kept;
mod pbo_pack;

use std::path::Path;

use common::{FakeEnv, Ways, project_full, quiet, setup};
use naves_core::catalog::RailPart;
use naves_core::catalog::rail::classify;
use naves_core::edits::{By, HeightMode, NewModel, NewObjectEdit, ObjectAction, ObjectEdits};
use naves_core::heightmap::MapGeo;
use naves_core::objects::{piece_transform, piece_transform_tilted};
use naves_core::project::Project;
use naves_export::build::build_with;
use naves_export::generate::{Stages, generate_with};
use naves_export::testing::SYNTHETIC_CENTRE;

const ROCK: &str = "dz\\rocks\\rock_big.p3d";
const ROCK_CENTRE: [f32; 3] = [1.0, 4.0, -2.0];
const TRACK: &str = "dz\\structures\\rail\\tracks\\rail_tracke_25.p3d";

const ON: Stages = Stages {
    rail: true,
    water: true,
    ..Stages::DEFAULT
};

/// Tracks of both sets, a bridge on a slope, a station and water; with `road` a road and level crossings too.
fn rails_and_water(proj: &Path, road: bool) -> Project {
    project_full(
        proj,
        Ways {
            rail: true,
            short: false,
            beside: false,
            road,
            crossing: road,
            bridges: false,
            grade: true,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            station: Some((12.0, true)),
            tilt: None,
            corridor: false,
            water: true,
        },
    )
}

fn write_rock(env: &FakeEnv) {
    pbo_pack::pack(
        &env.steam.join("steamapps/common/DayZ"),
        "Addons/rocks.pbo",
        "DZ\\rocks",
        &[(
            "rock_big.p3d",
            naves_formats::odol::synthetic::boxed_model_bytes([-1.0; 3], [1.0; 3], ROCK_CENTRE),
        )],
    );
}

/// A proton whose binarize finds no road in the world and that lists the models below `P:`.
fn roadless_proton(env: &FakeEnv) -> std::path::PathBuf {
    let list = env.root.join("models-on-p.txt");
    env.replace_proton(&format!(
        r#"if [ "$4" = "exit" ]; then mkdir -p "$STEAM_COMPAT_DATA_PATH/pfx/dosdevices"; exit 0; fi
sandbox="$(dirname "$STEAM_COMPAT_DATA_PATH")"
find . -iname '*.p3d' | tr 'A-Z' 'a-z' | LC_ALL=C sort > "{}"
for d in naves/worlds/*/; do w="$(basename "$d")"; printf 'OPRW\040\000\000\000' > "$sandbox/out/$w.wrp"; done
echo "Road 0 dirs: 0" > "$sandbox/binarize.log"
exit 0"#,
        list.display()
    ))
    .unwrap();
    list
}

#[test]
fn rails_and_water_keep_their_positions_in_the_world() {
    let (_dir, env, proj) = setup();
    let p = rails_and_water(&proj, true);
    build_with(&proj, &env.tools(), ON, &quiet).unwrap();
    let generated = generate_with(&proj, &p, &env.tools(), ON, &quiet).unwrap();
    let seen = kept::assert_kept(&proj, &generated, |_| true);
    // what the two stages place in the fixture is in it
    let parts: Vec<RailPart> = seen.iter().filter_map(|m| classify(m)).collect();
    for part in [
        RailPart::Straight,
        RailPart::TurnoutL,
        RailPart::Bridge,
        RailPart::CrossingBlock,
        RailPart::PlatformSegment,
    ] {
        assert!(parts.contains(&part), "no {part:?}: {seen:?}");
    }
    for water in [
        "\\streams\\river_",
        "\\streambed\\",
        "\\stones_",
        "\\ponds\\",
    ] {
        assert!(
            seen.iter().any(|m| m.contains(water)),
            "no {water}: {seen:?}"
        );
    }
    let pitched = |preset: &str| {
        generated
            .objects
            .iter()
            .zip(&generated.pitches)
            .any(|(o, pitch)| {
                pitch.abs() > 1e-3 && o.id.as_ref().is_some_and(|id| id.preset == preset)
            })
    };
    assert!(pitched("rail"), "no pitched track");
}

#[test]
fn a_world_with_only_tracks_and_water_needs_no_road_network() {
    let (_dir, env, proj) = setup();
    let p = rails_and_water(&proj, false);
    let list = roadless_proton(&env);
    build_with(&proj, &env.tools(), ON, &quiet).unwrap();
    let generated = generate_with(&proj, &p, &env.tools(), ON, &quiet).unwrap();
    // every model of the world was on `P:`, from the server's archives: the client install has none of them
    let on_p = std::fs::read_to_string(list).unwrap();
    let on_p: Vec<&str> = on_p.lines().collect();
    assert_ne!(generated.objects, []);
    for object in &generated.objects {
        let file = format!("./{}", object.model.replace('\\', "/"));
        assert_eq!(on_p.iter().filter(|f| **f == file).count(), 1, "{file}");
    }
}

#[test]
fn a_chosen_model_among_the_rails_stands_on_its_zero() {
    let (_dir, env, proj) = setup();
    write_rock(&env);
    let p = rails_and_water(&proj, true);
    let built = generate_with(&proj, &p, &env.tools(), ON, &quiet).unwrap();
    let frame = MapGeo::new(&p).unwrap();
    // a pitched piece of track and a piece of water give way to a rock, another piece of track to a shorter one
    let pick = |preset: &str, tilt: f64| {
        built
            .objects
            .iter()
            .zip(&built.pitches)
            .find(|(o, pitch)| {
                pitch.abs() >= tilt && o.id.as_ref().is_some_and(|id| id.preset == preset)
            })
            .map(|(o, _)| o.clone())
            .unwrap()
    };
    let track = pick("rail", 1e-3);
    let water = pick("water", 0.0);
    let twin = built
        .objects
        .iter()
        .find(|o| o.model == TRACK && o.id != track.id)
        .unwrap()
        .clone();
    let short = "dz\\structures\\rail\\tracks\\rail_tracke_8.p3d";
    let mut edits = ObjectEdits::load(&proj).unwrap();
    for (object, model) in [(&track, ROCK), (&water, ROCK), (&twin, short)] {
        edits
            .set_object_edit(NewObjectEdit {
                object: object.id.clone().unwrap(),
                generated_model: object.model.clone(),
                generated_at: frame.to_geo(object.x, object.y).unwrap(),
                generated_yaw_deg: object.yaw.to_degrees(),
                edit: ObjectAction::Replaced {
                    model: model.to_string(),
                },
                by: By::User,
            })
            .unwrap();
    }
    // and a piece of track from the list
    edits
        .add_model(NewModel {
            model: TRACK.to_string(),
            at: frame.to_geo(450.0, 430.0).unwrap(),
            yaw_deg: 30.0,
            scale: 1.0,
            height: HeightMode::Ground,
            earthwork: None,
            by: By::User,
        })
        .unwrap();
    edits.save(&proj).unwrap();
    build_with(&proj, &env.tools(), ON, &quiet).unwrap();
    let generated = generate_with(&proj, &p, &env.tools(), ON, &quiet).unwrap();
    let world = kept::staged(&proj);
    let mut rocks = 0;
    for (n, object) in generated.objects.iter().enumerate() {
        let (height, pitch, bank) = (
            generated.heights[n],
            generated.pitches[n],
            generated.banks[n],
        );
        let expected = if object.id.is_none() && object.model == TRACK {
            kept::to_centre(piece_transform(object, height), SYNTHETIC_CENTRE)
        } else if object.model == ROCK {
            rocks += 1;
            kept::to_centre(
                piece_transform_tilted(object, height, pitch, bank),
                ROCK_CENTRE,
            )
        } else {
            piece_transform_tilted(object, height, pitch, bank)
        };
        assert_eq!(world[n].0, object.model);
        assert!(
            kept::same(world[n].1, expected),
            "{:?} {}: {:?}, expected {expected:?}",
            object.id,
            object.model,
            world[n].1
        );
    }
    assert_eq!(rocks, 2);
    // the shorter piece of track lies where the build had the longer one
    assert!(
        generated
            .objects
            .iter()
            .any(|o| o.id == twin.id && o.model == short)
    );
}
