// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Assembling the server mission from the installed `dayzOffline.enoch`.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use naves_export::mission::{LootGroup, MissionError, loot_classes, loot_groups, write_mission};
use naves_formats::wrp8::WorldObject;

const SPAWNS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?>
<playerspawnpoints>
    <fresh>
        <spawn_params><min_dist_infected>30</min_dist_infected></spawn_params>
        <generator_params><grid_density>4</grid_density></generator_params>
        <generator_posbubbles>
            <group name="A">
                <pos x="1136.6" z="8039.5" />
                <pos x="1155.7" z="7771.2" />
            </group>
        </generator_posbubbles>
    </fresh>
    <hop>
        <generator_posbubbles>
            <group name="B"><pos x="10" z="20" /></group>
        </generator_posbubbles>
    </hop>
    <travel>
        <generator_posbubbles>
            <group name="C"><pos x="30" z="40" /></group>
        </generator_posbubbles>
    </travel>
</playerspawnpoints>
"#;

const GROUPS: &str = r#"<map>
    <group name="Land_A" pos="1 2 3" rpy="0 0 0" a="0" />
    <group name="Land_B" pos="4 5 6" rpy="0 0 0" a="0" />
</map>
"#;

const EVENTS: &str = r#"<eventposdef>
    <event name="StaticHeliCrash">
        <pos x="100" z="200" a="0" />
        <pos x="300" z="400" a="0" />
    </event>
    <event name="Other"><zone smin="0" smax="0" dmin="1" dmax="2" r="50" /></event>
</eventposdef>
"#;

/// A minimal `mpmissions` folder with `dayzOffline.enoch`.
fn fake_install(root: &Path) -> PathBuf {
    let mpmissions = root.join("mpmissions");
    let enoch = mpmissions.join("dayzOffline.enoch");
    std::fs::create_dir_all(enoch.join("db")).unwrap();
    std::fs::write(enoch.join("cfgplayerspawnpoints.xml"), SPAWNS).unwrap();
    std::fs::write(enoch.join("mapgrouppos.xml"), GROUPS).unwrap();
    std::fs::write(enoch.join("cfgeventspawns.xml"), EVENTS).unwrap();
    std::fs::write(enoch.join("init.c"), "void main() {}\n").unwrap();
    std::fs::write(
        enoch.join("cfgeffectarea.json"),
        r#"{"Areas":[{"AreaName":"Radunin","Data":{"Pos":[7500,0,6156]}}],"SafePositions":[[1,2]]}"#,
    )
    .unwrap();
    std::fs::write(enoch.join("db/types.xml"), "<types/>\n").unwrap();
    mpmissions
}

#[test]
fn mission_spawn_point() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let out = dir.path().join("out");
    let mission = write_mission(&src, &out, "x", (3200.0, 3200.0), &[]).unwrap();
    assert_eq!(mission, out.join("dayzOffline.x"));
    let spawns = std::fs::read_to_string(mission.join("cfgplayerspawnpoints.xml")).unwrap();
    for section in ["fresh", "hop", "travel"] {
        let start = spawns.find(&format!("<{section}>")).unwrap();
        let end = spawns.find(&format!("</{section}>")).unwrap();
        let body = &spawns[start..end];
        assert_eq!(body.matches("<pos ").count(), 1, "{section}: {body}");
        assert!(
            body.contains("<group name=\"naves\">"),
            "points live in a group: {section}: {body}"
        );
        assert!(
            body.contains(r#"<pos x="3200" z="3200" />"#),
            "{section}: {body}"
        );
    }
    assert!(
        spawns.contains("<grid_density>4</grid_density>"),
        "other settings are kept"
    );
    assert!(!spawns.contains("1136.6"));
}

#[test]
fn mission_keeps_the_rest_and_empties_object_positions() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let mission = write_mission(&src, &dir.path().join("out"), "x", (1.5, 2.5), &[]).unwrap();
    assert_eq!(
        std::fs::read_to_string(mission.join("init.c")).unwrap(),
        "void main() {}\n"
    );
    assert_eq!(
        std::fs::read_to_string(mission.join("db/types.xml")).unwrap(),
        "<types/>\n"
    );
    let groups = std::fs::read_to_string(mission.join("mapgrouppos.xml")).unwrap();
    assert!(
        groups.contains("<map>") && !groups.contains("<group"),
        "{groups}"
    );
    let events = std::fs::read_to_string(mission.join("cfgeventspawns.xml")).unwrap();
    assert!(
        events.contains("StaticHeliCrash") && events.contains("Other"),
        "{events}"
    );
    assert!(!events.contains("<pos "), "{events}");
    assert!(events.contains("<zone "), "other event content stays");
    let spawns = std::fs::read_to_string(mission.join("cfgplayerspawnpoints.xml")).unwrap();
    assert!(spawns.contains(r#"<pos x="1.5" z="2.5" />"#));
}

#[test]
fn mission_is_deterministic() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let a = write_mission(&src, &dir.path().join("a"), "x", (1.0, 2.0), &[]).unwrap();
    let b = write_mission(&src, &dir.path().join("b"), "x", (1.0, 2.0), &[]).unwrap();
    for name in [
        "cfgplayerspawnpoints.xml",
        "mapgrouppos.xml",
        "cfgeventspawns.xml",
        "init.c",
    ] {
        assert_eq!(
            std::fs::read(a.join(name)).unwrap(),
            std::fs::read(b.join(name)).unwrap()
        );
    }
}

#[cfg(unix)]
#[test]
fn mission_never_writes_source() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let enoch = src.join("dayzOffline.enoch");
    let before = std::fs::read(enoch.join("cfgplayerspawnpoints.xml")).unwrap();
    // read-only files and directories, like an installed game
    for entry in [
        enoch.join("db/types.xml"),
        enoch.join("cfgplayerspawnpoints.xml"),
    ] {
        std::fs::set_permissions(entry, std::fs::Permissions::from_mode(0o444)).unwrap();
    }
    std::fs::set_permissions(enoch.join("db"), std::fs::Permissions::from_mode(0o555)).unwrap();
    std::fs::set_permissions(&enoch, std::fs::Permissions::from_mode(0o555)).unwrap();
    let result = write_mission(&src, &dir.path().join("out"), "x", (3200.0, 3200.0), &[]);
    std::fs::set_permissions(&enoch, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(enoch.join("db"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let mission = result.unwrap();
    assert_eq!(
        std::fs::read(enoch.join("cfgplayerspawnpoints.xml")).unwrap(),
        before
    );
    let copy = mission.join("cfgplayerspawnpoints.xml");
    assert!(
        std::fs::metadata(copy).unwrap().permissions().mode() & 0o200 != 0,
        "the copy is writable"
    );
}

#[test]
fn missing_source_mission_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let err = write_mission(dir.path(), &dir.path().join("out"), "x", (0.0, 0.0), &[]).unwrap_err();
    assert!(matches!(err, MissionError::SourceMissing(_)), "{err}");
    assert!(err.to_string().contains("dayzOffline.enoch"), "{err}");
}

#[test]
fn existing_target_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let out = dir.path().join("out");
    write_mission(&src, &out, "x", (0.0, 0.0), &[]).unwrap();
    let err = write_mission(&src, &out, "x", (0.0, 0.0), &[]).unwrap_err();
    assert!(matches!(err, MissionError::Exists(_)), "{err}");
}

#[test]
fn bad_world_name_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    for bad in ["", "../x", "a b", "Ä"] {
        let err = write_mission(&src, &dir.path().join("out"), bad, (0.0, 0.0), &[]).unwrap_err();
        assert!(matches!(err, MissionError::BadWorld(_)), "{bad}: {err}");
    }
}

#[test]
fn non_finite_spawn_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let err = write_mission(&src, &dir.path().join("out"), "x", (f32::NAN, 1.0), &[]).unwrap_err();
    assert!(matches!(err, MissionError::BadSpawn), "{err}");
}

#[test]
fn malformed_xml_is_an_error_naming_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    std::fs::write(
        src.join("dayzOffline.enoch/mapgrouppos.xml"),
        "<map><group></map>",
    )
    .unwrap();
    let err = write_mission(&src, &dir.path().join("out"), "x", (0.0, 0.0), &[]).unwrap_err();
    assert!(err.to_string().contains("mapgrouppos.xml"), "{err}");
}

/// Reads every event of `xml`; a mismatched or unclosed tag is an error.
fn assert_well_formed(name: &str, xml: &str) {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut failure = None;
    while failure.is_none() {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(e) => failure = Some(e.to_string()),
        }
    }
    assert!(
        failure.is_none(),
        "{name} is not well-formed: {failure:?}\n{xml}"
    );
}

#[test]
fn edited_files_stay_well_formed() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let mission = write_mission(&src, &dir.path().join("out"), "x", (3200.0, 3200.0), &[]).unwrap();
    for name in [
        "cfgplayerspawnpoints.xml",
        "mapgrouppos.xml",
        "cfgeventspawns.xml",
    ] {
        let xml = std::fs::read_to_string(mission.join(name)).unwrap();
        assert_well_formed(name, &xml);
    }
    let spawns = std::fs::read_to_string(mission.join("cfgplayerspawnpoints.xml")).unwrap();
    assert_eq!(
        spawns.matches("</generator_posbubbles>").count(),
        3,
        "{spawns}"
    );
    assert!(
        spawns.trim_end().ends_with("</playerspawnpoints>"),
        "{spawns}"
    );
}

/// Gas zones at Livonia's coordinates would be at arbitrary places on another map.
#[test]
fn mission_has_no_gas_zones_of_the_source_map() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let mission = write_mission(&src, &dir.path().join("out"), "x", (3200.0, 3200.0), &[]).unwrap();
    let areas = std::fs::read_to_string(mission.join("cfgeffectarea.json")).unwrap();
    assert!(
        !areas.contains("Radunin") && !areas.contains("[1,2]"),
        "{areas}"
    );
    assert!(
        areas.contains("\"Areas\"") && areas.contains("\"SafePositions\""),
        "{areas}"
    );
}

const PROTO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?>
<prototype>
    <defaults><default name="ce" lootmax="3" /></defaults>
    <group name="LAND_House_1W01" lootmax="4">
        <usage name="Village" />
        <container name="lootFloor" lootmax="4"><point pos="1 0 1" range="0.5" height="1" /></container>
    </group>
    <group name="Land_Shed_&amp;_Co" />
</prototype>
"#;

/// An object of `model` at (x, height, north) with no turn.
fn object(model: &str, pos: [f32; 3]) -> WorldObject {
    WorldObject {
        transform: [
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, pos[0], pos[1], pos[2],
        ],
        id: 1,
        model: model.to_string(),
    }
}

fn classes() -> BTreeMap<String, String> {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    std::fs::write(src.join("dayzOffline.enoch/mapgroupproto.xml"), PROTO).unwrap();
    loot_classes(&src).unwrap()
}

#[test]
fn a_model_without_a_class_in_the_proto_has_none() {
    let world = [
        object("dz\\rocks\\rock.p3d", [1.0, 2.0, 3.0]),
        object("dz\\structures\\house_1w01_wreck.p3d", [1.0, 2.0, 3.0]),
    ];
    assert_eq!(loot_groups(&world, &classes()), []);
}

#[test]
fn the_class_is_spelled_as_in_the_proto() {
    let world = [
        object("DZ\\Structures\\house_1w01.P3D", [1.0, 2.0, 3.0]),
        object("shed_&_co.p3d", [4.0, 5.0, 6.0]),
    ];
    let found = loot_groups(&world, &classes());
    let names: Vec<&str> = found.iter().map(|g| g.class.as_str()).collect();
    assert_eq!(names, ["LAND_House_1W01", "Land_Shed_&_Co"]);
}

#[test]
fn the_groups_are_sorted() {
    let house = "a\\house_1w01.p3d";
    let world = [
        object(house, [2.0, 0.0, 1.0]),
        object(house, [1.0, 9.0, 2.0]),
        object("shed_&_co.p3d", [1.0, 5.0, 1.0]),
        object(house, [1.0, 5.0, 1.0]),
        object(house, [1.0, 4.0, 1.0]),
    ];
    let found: Vec<([f32; 3], String)> = loot_groups(&world, &classes())
        .into_iter()
        .map(|g| (g.pos, g.class))
        .collect();
    let house = || "LAND_House_1W01".to_string();
    assert_eq!(
        found,
        [
            ([1.0, 4.0, 1.0], house()),
            ([1.0, 5.0, 1.0], house()),
            ([1.0, 5.0, 1.0], "Land_Shed_&_Co".to_string()),
            ([1.0, 9.0, 2.0], house()),
            ([2.0, 0.0, 1.0], house()),
        ]
    );
}

#[test]
fn a_scaled_turned_object_has_its_yaw_and_no_value_is_not_finite() {
    // twice the size, turned by 90 degrees: model x points south, model z east
    let mut turned = object("house_1w01.p3d", [1.0, 2.0, 3.0]);
    turned.transform[..9].copy_from_slice(&[0.0, 0.0, -2.0, 0.0, 2.0, 0.0, 2.0, 0.0, 0.0]);
    let mut broken = object("house_1w01.p3d", [f32::NAN, 2.0, 3.0]);
    broken.transform[0] = f32::INFINITY;
    let found = loot_groups(&[turned, broken], &classes());
    assert_eq!(found.len(), 1);
    assert!(
        (found[0].yaw_deg - 90.0).abs() < 1e-6,
        "{}",
        found[0].yaw_deg
    );
}

#[test]
fn loot_groups_stand_before_the_end_of_the_map_with_escaped_names() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let loot = [LootGroup {
        class: "Land_\"A\"&<B>".to_string(),
        pos: [1.5, 2.0, 3.25],
        yaw_deg: -135.0,
    }];
    let mission = write_mission(&src, &dir.path().join("out"), "x", (0.0, 0.0), &loot).unwrap();
    let groups = std::fs::read_to_string(mission.join("mapgrouppos.xml")).unwrap();
    assert_eq!(
        groups,
        "<map>\n    \n    \n    <group name=\"Land_&quot;A&quot;&amp;&lt;B&gt;\" \
         pos=\"1.500000 2.000000 3.250000\" rpy=\"0 0 -135.000000\" a=\"-135.000000\"/>\n</map>\n"
    );
    assert_well_formed("mapgrouppos.xml", &groups);
}

#[test]
fn an_empty_map_element_gets_the_groups_too() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    std::fs::write(src.join("dayzOffline.enoch/mapgrouppos.xml"), "<map />\n").unwrap();
    let loot = [LootGroup {
        class: "Land_A".to_string(),
        pos: [1.0, 2.0, 3.0],
        yaw_deg: 0.0,
    }];
    let mission = write_mission(&src, &dir.path().join("out"), "x", (0.0, 0.0), &loot).unwrap();
    let groups = std::fs::read_to_string(mission.join("mapgrouppos.xml")).unwrap();
    assert_eq!(
        groups,
        "<map >\n    <group name=\"Land_A\" pos=\"1.000000 2.000000 3.000000\" rpy=\"0 0 0.000000\" \
         a=\"90.000000\"/>\n</map>\n"
    );
}

#[test]
fn a_world_without_placed_models_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    std::fs::write(src.join("dayzOffline.enoch/mapgroupproto.xml"), PROTO).unwrap();
    let mission = write_mission(&src, &dir.path().join("out"), "x", (0.0, 0.0), &[]).unwrap();
    assert_eq!(
        std::fs::read_to_string(mission.join("mapgrouppos.xml")).unwrap(),
        "<map>\n    \n    \n</map>\n"
    );
}

#[test]
fn a_mission_without_a_proto_file_has_no_loot_groups() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    assert_eq!(loot_classes(&src).unwrap(), BTreeMap::new());
    assert_eq!(
        loot_classes(&dir.path().join("none")).unwrap(),
        BTreeMap::new()
    );
}

#[test]
fn a_damaged_proto_file_is_an_error_that_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let proto = src.join("dayzOffline.enoch/mapgroupproto.xml");
    for damaged in [
        "",
        "not xml",
        "<prototype><group name=\"Land_A\">",
        "<prototype><group name=\"Land_A\"></prototype>",
        "<prototype><group name=\"&nope;\"/></prototype>",
        "<prototype><group name=Land_A/></prototype>",
        "<prototype><group lootmax=4 name=\"Land_A\"/></prototype>",
        "<prototype><group name=\"Land_A\" lootmax=4/></prototype>",
    ] {
        std::fs::write(&proto, damaged).unwrap();
        let err = loot_classes(&src).unwrap_err();
        assert!(
            matches!(err, MissionError::Xml { .. }),
            "{damaged:?}: {err}"
        );
        assert!(err.to_string().contains("mapgroupproto.xml"), "{err}");
    }
    std::fs::remove_file(&proto).unwrap();
    std::fs::create_dir(&proto).unwrap();
    let err = loot_classes(&src).unwrap_err();
    assert!(err.to_string().contains("mapgroupproto.xml"), "{err}");
}

fn one_group(yaw_deg: f64) -> LootGroup {
    LootGroup {
        class: "Land_A".to_string(),
        pos: [1.0, 2.0, 3.0],
        yaw_deg,
    }
}

#[test]
fn loot_that_cannot_be_written_is_an_error_naming_mapgrouppos() {
    for text in [
        None,
        Some(""),
        Some("<other/>\n"),
        Some("<map>\n    <group name=\"x\"/>\n"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let src = fake_install(dir.path());
        let file = src.join("dayzOffline.enoch/mapgrouppos.xml");
        match text {
            Some(text) => std::fs::write(&file, text).unwrap(),
            None => std::fs::remove_file(&file).unwrap(),
        }
        let out = dir.path().join("out");
        let err = write_mission(&src, &out, "x", (0.0, 0.0), &[one_group(0.0)]).unwrap_err();
        assert!(matches!(err, MissionError::Xml { .. }), "{text:?}: {err}");
        assert!(err.to_string().contains("mapgrouppos.xml"), "{err}");
        assert!(!out.join("dayzOffline.x").exists(), "{text:?}");
        // without loot the mission is copied as before
        let mission = write_mission(&src, &out, "x", (0.0, 0.0), &[]).unwrap();
        assert_eq!(
            mission.join("mapgrouppos.xml").exists(),
            text.is_some(),
            "{text:?}"
        );
    }
}

#[test]
fn angles_that_round_to_a_limit_are_written_in_range() {
    let dir = tempfile::tempdir().unwrap();
    let src = fake_install(dir.path());
    let loot = [one_group(-179.999_999_9), one_group(-0.000_000_1)];
    let mission = write_mission(&src, &dir.path().join("out"), "x", (0.0, 0.0), &loot).unwrap();
    let groups = std::fs::read_to_string(mission.join("mapgrouppos.xml")).unwrap();
    assert!(
        groups.contains(r#"rpy="0 0 180.000000" a="-90.000000""#),
        "{groups}"
    );
    assert!(
        groups.contains(r#"rpy="0 0 0.000000" a="90.000000""#),
        "{groups}"
    );
}
