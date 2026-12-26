// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The `naves new` and `naves build` commands, run as the real binary.

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helper code; failing loudly is the point"
)]

use std::path::{Path, PathBuf};

use assert_cmd::Command;
use naves_export::testing::FakeEnv;

/// `naves` with `HOME` and the XDG folders in a temporary folder, so nothing outside it is touched, and with a proxy
/// that nothing listens at for everything but this machine, so that no test reaches the network.
fn naves(home: &Path) -> Command {
    let mut cmd = Command::cargo_bin("naves").unwrap();
    cmd.env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("PATH", home.join("no-bin"))
        .env("ALL_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1,localhost");
    // keep coverage runs from writing profile data into the working directory
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        cmd.env("LLVM_PROFILE_FILE", profile);
    }
    cmd
}

fn with_fakes(cmd: &mut Command, fakes: &FakeEnv) {
    for (key, value) in fakes.env() {
        cmd.env(key, value);
    }
}

fn stdout(assert: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(assert.get_output().stdout.clone()).unwrap()
}

fn stderr(assert: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(assert.get_output().stderr.clone()).unwrap()
}

/// A project folder with the Königssee DEM, created through the CLI.
fn new_project(home: &Path) -> PathBuf {
    let proj = home.join("proj");
    naves(home)
        .args(["new"])
        .arg(&proj)
        .args([
            "--name",
            "Test",
            "--center",
            "47.55,12.975",
            "--extent",
            "1500",
        ])
        .assert()
        .success();
    std::fs::create_dir_all(proj.join("dem")).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dem/koenigssee.tif");
    std::fs::copy(fixture, proj.join("dem/koenigssee.tif")).unwrap();
    let toml = std::fs::read_to_string(proj.join("naves.toml")).unwrap();
    let toml = toml
        .replace("dem = []", "dem = [\"dem/koenigssee.tif\"]")
        // 1500 m on 256 vertices: cells of 5.9 m, which the game client shows
        .replace("horizontal = 0.5", "horizontal = 1.0");
    std::fs::write(proj.join("naves.toml"), toml).unwrap();
    // the fake install has no forest object or rock models
    let mut project = naves_core::project::Project::load(&proj).unwrap();
    naves_export::testing::without_forest_objects_and_rocks(&mut project);
    project.save(&proj).unwrap();
    proj
}

#[test]
fn new_writes_the_vegetation_seed() {
    let home = tempfile::tempdir().unwrap();
    let proj = new_project(home.path());
    let toml = std::fs::read_to_string(proj.join("naves.toml")).unwrap();
    assert!(toml.contains("[vegetation]\nseed = 0\n"), "{toml}");
}

#[test]
fn fetch_help_names_the_project_folder() {
    let home = tempfile::tempdir().unwrap();
    let out = naves(home.path())
        .args(["fetch", "--help"])
        .assert()
        .success();
    let text = stdout(&out);
    assert!(text.contains("[DIR]"), "{text}");
    assert!(text.contains("tree cover"), "{text}");
    assert!(text.contains("imagery"), "{text}");
}

#[test]
fn fetch_without_a_project_names_the_folder() {
    let home = tempfile::tempdir().unwrap();
    let empty = home.path().join("nothing-here");
    std::fs::create_dir(&empty).unwrap();
    let out = naves(home.path())
        .arg("fetch")
        .arg(&empty)
        .assert()
        .failure();
    assert!(stderr(&out).contains("nothing-here"), "{}", stderr(&out));
}

/// A valid `[weather.real]`, so that `naves fetch` finds its weather table already there and never asks
/// Open-Meteo for one.
const WEATHER_SECTION: &str = "\n[weather]\n[weather.real]\n\
     source = \"Open-Meteo ERA5-Land / ERA5, 1991-2020\"\nfetched_year = 2026\nlat = 47.55\nlon = 12.975\n\
     ref_elevation_m = 480.0\n\
     t_max_c = [2.0, 3.0, 8.0, 13.0, 18.0, 21.0, 23.0, 23.0, 19.0, 13.0, 7.0, 3.0]\n\
     t_min_c = [-4.0, -3.0, 0.0, 3.0, 7.0, 10.0, 12.0, 12.0, 9.0, 5.0, 1.0, -3.0]\n\
     wet_days = [0.3, 0.3, 0.3, 0.3, 0.3, 0.3, 0.3, 0.3, 0.3, 0.3, 0.3, 0.3]\n\
     snow_share = [0.3, 0.2, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.1, 0.2]\n\
     cloud_cover = [0.7, 0.6, 0.6, 0.6, 0.6, 0.6, 0.5, 0.5, 0.5, 0.6, 0.7, 0.7]\n\
     rel_humidity = [0.8, 0.75, 0.7, 0.7, 0.7, 0.7, 0.7, 0.7, 0.75, 0.8, 0.8, 0.8]\n\
     wind_dir_deg = [200.0, 200.0, 220.0, 220.0, 240.0, 240.0, 250.0, 250.0, 230.0, 210.0, 200.0, 200.0]\n\
     wind_speed_ms = [3.0, 3.0, 3.5, 3.5, 3.5, 3.5, 3.5, 3.5, 3.5, 3.0, 3.0, 3.0]\n";

/// A project of 1.5 km real ground that lists a file of every kind, all of them on disk: elevation, land cover,
/// tree cover, OpenStreetMap and imagery. With `extra_dem` it also lists a height model that is not written.
///
/// The weather table is there as well, so that a run has nothing to ask Open-Meteo for.
///
/// The user's catalogue makes `sentinel2-scenes` a WMS on a port that refuses every connection, so a test that
/// fetches the imagery fails at once instead of reaching the network.
fn project_with_every_input(home: &Path, extra_dem: bool) -> PathBuf {
    let proj = home.join("proj");
    naves(home)
        .arg("new")
        .arg(&proj)
        .args([
            "--name",
            "Test",
            "--center",
            "47.55,12.975",
            "--extent",
            "1500",
        ])
        .assert()
        .success();
    for file in [
        "dem/own.tif",
        "landcover/own.tif",
        "osm/own.osm.pbf",
        "imagery/own.tif",
    ] {
        let path = proj.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }
    // the tree cover has to cover the map to count, so it is a real file
    let cover = naves_export::geotiff_write::CoverMosaic {
        width: 4,
        height: 4,
        data: vec![50; 16],
    };
    let bounds = naves_core::landcover::GeoWindow {
        south: 47.0,
        west: 12.0,
        north: 48.0,
        east: 14.0,
    };
    naves_export::geotiff_write::write_cover(&proj.join("treecover/own.tif"), &cover, bounds)
        .unwrap();
    let dem = if extra_dem {
        "[\"dem/own.tif\", \"dem/gone.tif\"]"
    } else {
        "[\"dem/own.tif\"]"
    };
    let toml = std::fs::read_to_string(proj.join("naves.toml")).unwrap();
    let toml = toml.replace(
        "dem = []",
        &format!(
            "dem = {dem}\nland_cover = [\"landcover/own.tif\"]\nosm = [\"osm/own.osm.pbf\"]\n\
             \n[[sources.tree_cover]]\npath = \"treecover/own.tif\"\nattribution = \"credit\"\n\
             licence = \"CC BY 4.0\"\n\
             \n[[sources.imagery]]\npath = \"imagery/own.tif\"\nattribution = \"credit\"\n\
             licence = \"CC BY 4.0\""
        ),
    );
    std::fs::write(proj.join("naves.toml"), format!("{toml}{WEATHER_SECTION}")).unwrap();
    let config = home.join(".config/naves");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("imagery-sources.toml"),
        "[[source]]\nid = \"sentinel2-scenes\"\nname = \"Unreachable\"\nkind = \"wms\"\n\
         url = \"https://127.0.0.1:1/wms\"\nlayer = \"ortho\"\nnative_m = 10.0\n\
         licence = \"CC BY 4.0\"\nattribution = \"credit\"\n",
    )
    .unwrap();
    proj
}

#[test]
fn fetch_skips_kinds_that_are_there() {
    let home = tempfile::tempdir().unwrap();
    let proj = project_with_every_input(home.path(), false);
    let before = std::fs::read(proj.join("naves.toml")).unwrap();
    let out = naves(home.path())
        .arg("fetch")
        .arg(&proj)
        .assert()
        .success();
    assert!(
        stdout(&out).contains("Every input of the project is there; nothing to fetch."),
        "{}",
        stdout(&out)
    );
    let err = stderr(&out);
    for kind in [
        "elevation",
        "land cover",
        "tree cover",
        "OpenStreetMap",
        "imagery",
    ] {
        assert!(err.contains(kind), "{kind} missing from:\n{err}");
    }
    assert!(err.contains("left alone (dem/own.tif on disk)"), "{err}");
    assert!(err.contains("weather: left alone"), "{err}");
    // a run that fetches nothing does not touch the project file
    assert_eq!(std::fs::read(proj.join("naves.toml")).unwrap(), before);
}

#[test]
fn fetch_reports_a_listed_file_that_is_missing() {
    let home = tempfile::tempdir().unwrap();
    let proj = project_with_every_input(home.path(), true);
    let before = std::fs::read(proj.join("naves.toml")).unwrap();
    let out = naves(home.path())
        .arg("fetch")
        .arg(&proj)
        .assert()
        .success();
    let text = stdout(&out);
    assert!(
        text.contains(
            "elevation: dem/gone.tif is missing (listed in sources.dem); `naves dem fetch` writes a new one"
        ),
        "{text}"
    );
    // the file stays on the list: a run neither takes it off nor writes over it
    assert_eq!(std::fs::read(proj.join("naves.toml")).unwrap(), before);
    assert!(!proj.join("dem/gone.tif").exists());
}

#[test]
fn a_failed_fetch_keeps_a_listed_file_that_is_gone() {
    let home = tempfile::tempdir().unwrap();
    let proj = project_with_every_input(home.path(), false);
    // the only image the project lists is gone, so the run fetches the imagery, and the source is unreachable
    std::fs::remove_file(proj.join("imagery/own.tif")).unwrap();
    let toml = std::fs::read_to_string(proj.join("naves.toml"))
        .unwrap()
        .replace("path = \"imagery/own.tif\"", "path = \"imagery/gone.tif\"");
    std::fs::write(proj.join("naves.toml"), toml).unwrap();
    let out = naves(home.path())
        .arg("fetch")
        .arg(&proj)
        .assert()
        .failure();
    let text = stdout(&out);
    assert!(
        text.contains("imagery: imagery/gone.tif is missing (listed in sources.imagery)"),
        "{text}"
    );
    assert!(
        stderr(&out).contains("imagery: failed:"),
        "{}",
        stderr(&out)
    );
    // a fetch that failed replaces nothing: the file is still on the list
    let listed = std::fs::read_to_string(proj.join("naves.toml")).unwrap();
    assert!(listed.contains("path = \"imagery/gone.tif\""), "{listed}");
}

#[test]
fn a_kind_that_fails_is_reported_and_the_rest_go_on() {
    let home = tempfile::tempdir().unwrap();
    let proj = project_with_every_input(home.path(), false);
    // no imagery is listed, so the run fetches it, and the unreachable source fails
    let toml = std::fs::read_to_string(proj.join("naves.toml")).unwrap();
    let toml = toml
        .split("\n[[sources.imagery]]")
        .next()
        .unwrap()
        .to_string();
    // the cut above drops the weather table too: put it back, or the run would ask Open-Meteo for it
    let toml = format!("{toml}{WEATHER_SECTION}");
    std::fs::write(proj.join("naves.toml"), &toml).unwrap();
    let out = naves(home.path())
        .arg("fetch")
        .arg(&proj)
        .assert()
        .failure();
    let err = stderr(&out);
    assert!(err.contains("weather: left alone"), "{err}");
    assert!(err.contains("imagery: failed:"), "{err}");
    assert!(err.contains("elevation: left alone"), "{err}");
    assert!(err.contains("the fetch failed for: imagery"), "{err}");
    // the kinds that were there are untouched
    assert!(
        std::fs::read_to_string(proj.join("naves.toml"))
            .unwrap()
            .contains("dem = [\"dem/own.tif\"]")
    );
}

#[test]
fn new_writes_project() {
    let home = tempfile::tempdir().unwrap();
    let proj = home.path().join("koenigssee");
    let out = naves(home.path())
        .arg("new")
        .arg(&proj)
        .args([
            "--name",
            "Königssee Test",
            "--center",
            "47.55,12.97",
            "--extent",
            "4000",
        ])
        .assert()
        .success();
    let toml = std::fs::read_to_string(proj.join("naves.toml")).unwrap();
    assert!(toml.contains("world = \"konigssee_test\""), "{toml}");
    assert!(toml.contains("center_lat = 47.55"), "{toml}");
    assert!(toml.contains("real_extent_m = 4000.0"), "{toml}");
    let ignore = std::fs::read_to_string(proj.join(".gitignore")).unwrap();
    assert!(ignore.lines().any(|l| l == "secrets/") && ignore.lines().any(|l| l == "build/"));
    assert!(stdout(&out).contains("naves.toml"), "the new file is named");
    assert!(
        stdout(&out).contains("Next: `naves fetch` downloads a height model"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn dem_fetch_help_names_its_options() {
    let home = tempfile::tempdir().unwrap();
    let out = naves(home.path())
        .args(["dem", "fetch", "--help"])
        .assert()
        .success();
    for option in ["--zoom", "--pixel-m", "--force"] {
        assert!(stdout(&out).contains(option), "{option} missing");
    }
}

#[test]
fn dem_fetch_without_a_project_names_the_folder() {
    let home = tempfile::tempdir().unwrap();
    let empty = home.path().join("nothing-here");
    std::fs::create_dir(&empty).unwrap();
    let out = naves(home.path())
        .args(["dem", "fetch"])
        .arg(&empty)
        .assert()
        .failure();
    assert!(stderr(&out).contains("nothing-here"), "{}", stderr(&out));
}

#[test]
fn landcover_fetch_help_names_the_project_folder() {
    let home = tempfile::tempdir().unwrap();
    let out = naves(home.path())
        .args(["landcover", "fetch", "--help"])
        .assert()
        .success();
    let text = stdout(&out);
    assert!(text.contains("[DIR]"), "{text}");
    assert!(text.contains("WorldCover"), "{text}");
}

#[test]
fn landcover_fetch_without_a_project_names_the_folder() {
    let home = tempfile::tempdir().unwrap();
    let empty = home.path().join("nothing-here");
    std::fs::create_dir(&empty).unwrap();
    let out = naves(home.path())
        .args(["landcover", "fetch"])
        .arg(&empty)
        .assert()
        .failure();
    assert!(stderr(&out).contains("nothing-here"), "{}", stderr(&out));
}

#[test]
fn treecover_fetch_help_names_the_source_option() {
    let home = tempfile::tempdir().unwrap();
    let out = naves(home.path())
        .args(["treecover", "fetch", "--help"])
        .assert()
        .success();
    let text = stdout(&out);
    assert!(text.contains("[DIR]"), "{text}");
    assert!(text.contains("--source"), "{text}");
    assert!(text.contains("- hansen:"), "{text}");
    assert!(text.contains("- eu:"), "{text}");
    assert!(!text.contains("[default: hansen]"), "{text}");
    assert!(text.contains("--refresh"), "{text}");
}

#[test]
fn treecover_fetch_does_not_call_a_kept_file_added() {
    use naves_core::landcover::GeoWindow;
    use naves_export::geotiff_write::{CoverMosaic, write_cover};
    let home = tempfile::tempdir().unwrap();
    let proj = home.path().join("p");
    std::fs::create_dir(&proj).unwrap();
    naves_core::project::Project::new("T", 47.57, 12.95, 4096.0)
        .save(&proj)
        .unwrap();
    // a file that covers the map: nothing is asked of the network
    let cover = CoverMosaic {
        width: 4,
        height: 4,
        data: vec![50; 16],
    };
    let bounds = GeoWindow {
        south: 47.0,
        west: 12.0,
        north: 48.0,
        east: 14.0,
    };
    for name in ["hansen_gfc_v1.13.tif", "eu_tcd_2018.tif"] {
        write_cover(&proj.join("treecover").join(name), &cover, bounds).unwrap();
    }
    let out = naves(home.path())
        .args(["treecover", "fetch"])
        .arg(&proj)
        .assert()
        .success();
    let text = stdout(&out);
    assert!(text.contains("hansen_gfc_v1.13.tif"), "{text}");
    assert!(text.contains("eu_tcd_2018.tif"), "{text}");
    assert!(!text.contains("Added"), "{text}");
}

#[test]
fn weather_fetch_help() {
    let home = tempfile::tempdir().unwrap();
    let out = naves(home.path())
        .args(["weather", "fetch", "--help"])
        .assert()
        .success();
    let text = stdout(&out);
    assert!(text.contains("Open-Meteo"), "{text}");
    assert!(text.contains("non-commercial"), "{text}");
    assert!(text.contains("NAVES_OPEN_METEO_API_KEY"), "{text}");
    assert!(text.contains("[DIR]"), "{text}");
}

#[test]
fn weather_fetch_bad_dir() {
    let home = tempfile::tempdir().unwrap();
    let empty = home.path().join("nothing-here");
    std::fs::create_dir(&empty).unwrap();
    let out = naves(home.path())
        .args(["weather", "fetch"])
        .arg(&empty)
        .assert()
        .failure();
    assert!(stderr(&out).contains("naves.toml"), "{}", stderr(&out));
}

#[test]
fn a_malformed_weather_key_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let proj = project_with_every_input(home.path(), false);
    let out = naves(home.path())
        .arg("fetch")
        .arg(&proj)
        .env("NAVES_OPEN_METEO_API_KEY", "not a key!")
        .assert()
        .failure();
    let err = stderr(&out);
    assert!(err.contains("NAVES_OPEN_METEO_API_KEY"), "{err}");
    assert!(!err.contains("not a key!"), "the value is in {err}");
}

#[test]
fn osm_fetch_help_names_the_project_folder() {
    let home = tempfile::tempdir().unwrap();
    let out = naves(home.path())
        .args(["osm", "fetch", "--help"])
        .assert()
        .success();
    let text = stdout(&out);
    assert!(text.contains("[DIR]"), "{text}");
    assert!(text.contains("Overpass"), "{text}");
}

#[test]
fn osm_fetch_without_a_project_names_the_folder() {
    let home = tempfile::tempdir().unwrap();
    let empty = home.path().join("nothing-here");
    std::fs::create_dir(&empty).unwrap();
    let out = naves(home.path())
        .args(["osm", "fetch"])
        .arg(&empty)
        .assert()
        .failure();
    assert!(stderr(&out).contains("nothing-here"), "{}", stderr(&out));
}

#[test]
fn imagery_list_shows_licences_and_the_non_commercial_mark() {
    let home = tempfile::tempdir().unwrap();
    let proj = home.path().join("berchtesgaden");
    naves(home.path())
        .arg("new")
        .arg(&proj)
        .args([
            "--name",
            "Berchtesgaden",
            "--center",
            "47.585,12.965",
            "--extent",
            "12800",
        ])
        .assert()
        .success();
    // a user file with one more source, found through XDG_CONFIG_HOME
    let config = home.path().join(".config/naves");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("imagery-sources.toml"),
        "[[source]]\nid = \"my-wms\"\nname = \"My WMS\"\nkind = \"wms\"\nurl = \"https://example.org/wms\"\n\
         layer = \"l\"\nnative_m = 2.0\nlicence = \"CC0\"\nattribution = \"Me\"\n",
    )
    .unwrap();
    let out = naves(home.path())
        .args(["imagery", "list"])
        .arg(&proj)
        .assert()
        .success();
    let text = stdout(&out);
    assert!(text.contains("Berchtesgaden"), "{text}");
    for wanted in [
        "sentinel2-scenes",
        "bayern-dop40",
        "my-wms",
        "CC BY 4.0",
        "whole map",
        "naves imagery fetch",
    ] {
        assert!(text.contains(wanted), "{wanted} missing from:\n{text}");
    }
    let nc_line = text
        .lines()
        .find(|l| l.contains("eox-cloudless-2025"))
        .expect("the non-commercial mosaic is listed");
    assert!(
        nc_line.contains("CC BY-NC-SA 4.0") && nc_line.contains("NON-COMMERCIAL"),
        "{nc_line}"
    );
    let commercial = text
        .lines()
        .find(|l| l.contains("sentinel2-scenes"))
        .unwrap();
    assert!(!commercial.contains("NON-COMMERCIAL"), "{commercial}");
    // without the user file, my-wms is gone
    let plain = naves(home.path())
        .env("XDG_CONFIG_HOME", home.path().join("elsewhere"))
        .args(["imagery", "list"])
        .arg(&proj)
        .assert()
        .success();
    assert!(!stdout(&plain).contains("my-wms"));
}

#[test]
fn imagery_fetch_unknown_id_lists_the_ids() {
    let home = tempfile::tempdir().unwrap();
    let proj = home.path().join("p");
    naves(home.path())
        .arg("new")
        .arg(&proj)
        .args([
            "--name",
            "P",
            "--center",
            "47.585,12.965",
            "--extent",
            "4000",
        ])
        .assert()
        .success();
    let before = std::fs::read(proj.join("naves.toml")).unwrap();
    let out = naves(home.path())
        .args(["imagery", "fetch", "no-such-source"])
        .arg(&proj)
        .assert()
        .failure();
    let text = stderr(&out);
    assert!(text.contains("no-such-source"), "{text}");
    for id in ["sentinel2-scenes", "eox-cloudless-2017", "bayern-dop40"] {
        assert!(text.contains(id), "{id} missing from:\n{text}");
    }
    assert_eq!(std::fs::read(proj.join("naves.toml")).unwrap(), before);
    // dates must be dates, before anything is fetched
    let out = naves(home.path())
        .args([
            "imagery",
            "fetch",
            "sentinel2-scenes",
            "--from",
            "yesterday",
            "--to",
            "2025-09-30",
        ])
        .arg(&proj)
        .assert()
        .failure();
    assert!(stderr(&out).contains("YYYY-MM-DD"), "{}", stderr(&out));
}

#[test]
fn new_refuses_existing() {
    let home = tempfile::tempdir().unwrap();
    let proj = home.path().join("p");
    let run = || {
        naves(home.path())
            .arg("new")
            .arg(&proj)
            .args(["--name", "x", "--center", "1,2", "--extent", "1000"])
            .assert()
    };
    run().success();
    let before = std::fs::read(proj.join("naves.toml")).unwrap();
    let second = run().failure();
    assert!(stderr(&second).contains("exists"), "{}", stderr(&second));
    assert_eq!(std::fs::read(proj.join("naves.toml")).unwrap(), before);
}

#[test]
fn new_rejects_bad_numbers() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        ["--center", "abc", "--extent", "1000"],
        ["--center", "91,0", "--extent", "1000"],
        ["--center", "1,2", "--extent", "-5"],
    ] {
        let assert = naves(home.path())
            .arg("new")
            .arg(home.path().join("bad"))
            .args(["--name", "x"])
            .args(args)
            .assert()
            .failure();
        assert_ne!(stderr(&assert), "");
        assert!(!home.path().join("bad/naves.toml").exists(), "{args:?}");
    }
}

#[test]
fn build_without_dem_explains() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = home.path().join("p");
    naves(home.path())
        .arg("new")
        .arg(&proj)
        .args([
            "--name",
            "x",
            "--center",
            "47.55,12.975",
            "--extent",
            "2048",
        ])
        .assert()
        .success();
    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);
    let out = cmd.arg("build").arg(&proj).assert().failure();
    assert!(stderr(&out).contains("sources.dem"), "{}", stderr(&out));
}

/// A grid whose terrain cells are shorter than 4 m crashes the game client: `naves build` refuses it before
/// it starts any work, and says which grid works.
#[test]
fn build_refuses_a_grid_the_game_cannot_show() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = new_project(home.path());
    let toml = std::fs::read_to_string(proj.join("naves.toml")).unwrap();
    let toml = toml
        .replace("terrain_size = 256", "terrain_size = 512")
        .replace("land_size = 32", "land_size = 64");
    std::fs::write(proj.join("naves.toml"), toml).unwrap();
    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);
    let out = cmd.arg("build").arg(&proj).assert().failure();
    let err = stderr(&out);
    assert!(err.contains("2.930 m"), "{err}");
    assert!(err.contains("terrain_size = 256"), "{err}");
    assert!(
        !proj.join("build").exists(),
        "the refused build left output"
    );
}

#[test]
fn build_names_missing_tools_before_doing_anything() {
    let home = tempfile::tempdir().unwrap();
    let proj = new_project(home.path());
    let out = naves(home.path())
        .arg("build")
        .arg(&proj)
        .assert()
        .failure();
    let err = stderr(&out);
    assert!(err.contains("Steam") && err.contains("STEAM_ROOT"), "{err}");
    assert!(!err.contains("dayzmake"), "{err}");
    assert!(!proj.join("build").exists(), "no work was started");
}

#[test]
fn build_prints_the_paths() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = new_project(home.path());
    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);
    let out = cmd.arg("build").arg(&proj).assert().success();
    let text = stdout(&out);
    assert!(
        text.contains(proj.join("build/@naves_test").to_str().unwrap()),
        "{text}"
    );
    assert!(
        text.contains(
            proj.join("build/missions/dayzOffline.test")
                .to_str()
                .unwrap()
        ),
        "{text}"
    );
    assert!(!stderr(&out).is_empty(), "progress goes to stderr");
}

#[test]
fn rebuild_removes_stale_files() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = new_project(home.path());
    let stale = proj.join("build/@naves_test/addons/old.pbo");
    std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
    std::fs::write(&stale, "old").unwrap();
    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);
    cmd.arg("build").arg(&proj).assert().success();
    assert!(!stale.exists());
    assert!(
        proj.join("build/@naves_test/addons/naves_test.pbo")
            .is_file()
    );
}

#[test]
#[ignore = "needs Steam, DayZ Tools, Proton"]
fn builds_koenigssee_fixture() {
    let home = tempfile::tempdir().unwrap();
    let proj = new_project(home.path());
    // the real tools: the real HOME is needed to find Steam, but nothing is written there
    let real_home = std::env::var_os("HOME").unwrap();
    let mut cmd = Command::cargo_bin("naves").unwrap();
    cmd.env("XDG_CACHE_HOME", home.path().join(".cache"));
    cmd.env("HOME", real_home);
    cmd.arg("build").arg(&proj).assert().success();
    let pbo = proj.join("build/@naves_test/addons/naves_test.pbo");
    assert!(pbo.is_file());
    let mut file = std::io::BufReader::new(std::fs::File::open(&pbo).unwrap());
    dayzmake_core::pbo::PBO::read(&mut file).unwrap();
}

/// The guard of [`naves`] rests on the fetchers reading `ALL_PROXY`: a fetch asks the proxy, not the server.
#[test]
fn a_fetch_goes_through_the_proxy_of_the_environment() {
    let home = tempfile::tempdir().unwrap();
    let proj = new_project(home.path());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader};
        // every request is refused by closing the connection
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            if BufReader::new(stream).read_line(&mut line).is_ok() {
                // the test may have ended already
                tx.send(line).ok();
            }
        }
    });
    naves(home.path())
        .env("ALL_PROXY", proxy)
        .args(["landcover", "fetch"])
        .arg(&proj)
        .assert()
        .failure();
    let asked = rx.try_recv().expect("the proxy was not asked");
    assert!(
        asked.starts_with("CONNECT esa-worldcover.s3.eu-central-1.amazonaws.com:443"),
        "{asked}"
    );
}

#[test]
fn gui_without_a_project_says_what_is_missing() {
    let home = tempfile::tempdir().unwrap();
    let empty = home.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let out = naves(home.path()).arg("gui").arg(&empty).assert().failure();
    assert!(stderr(&out).contains("naves.toml"), "{}", stderr(&out));
}

#[test]
fn build_accepts_a_relative_project_folder() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    new_project(home.path());
    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);
    // run from inside the project's parent with a relative path, as a user would
    cmd.current_dir(home.path())
        .args(["build", "proj"])
        .assert()
        .success();
    assert!(
        home.path()
            .join("proj/build/@naves_test/addons/naves_test.pbo")
            .is_file()
    );
}

/// Writes `settings.toml` where `naves()` makes the program look for it.
fn write_settings(home: &Path, text: &str) {
    let dir = home.join(".config/naves");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings.toml"), text).unwrap();
}

#[test]
fn naves_build_uses_the_settings() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = new_project(home.path());
    // no environment variable, nothing on PATH: the tools are named only in the settings
    write_settings(
        home.path(),
        &format!(
            "[tools]\nsteam_root = {:?}\ndayz_server = {:?}\n",
            fakes.steam, fakes.server
        ),
    );
    let out = naves(home.path())
        .arg("build")
        .arg(&proj)
        .assert()
        .success();
    assert!(
        stdout(&out).contains("Mod:"),
        "{}\n{}",
        stdout(&out),
        stderr(&out)
    );
}

#[test]
fn a_settings_path_that_does_not_exist_is_named() {
    let home = tempfile::tempdir().unwrap();
    let proj = new_project(home.path());
    write_settings(
        home.path(),
        "[tools]\nsteam_root = \"/nonexistent/steam\"\n",
    );
    let out = naves(home.path())
        .arg("build")
        .arg(&proj)
        .assert()
        .failure();
    let err = stderr(&out);
    assert!(
        err.contains("/nonexistent/steam") && err.contains("settings"),
        "{err}"
    );
}

#[test]
fn a_damaged_settings_file_does_not_stop_a_build() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = new_project(home.path());
    write_settings(home.path(), "this is [not toml");
    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);
    let out = cmd.arg("build").arg(&proj).assert().success();
    let err = stderr(&out);
    assert!(
        err.contains("settings.toml") && err.contains("warning"),
        "{err}"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join(".config/naves/settings.toml")).unwrap(),
        "this is [not toml",
        "the damaged file is left as it is"
    );
}

// --- `naves navmesh` -----------------------------------------------------------------------------------------

/// The DayZ client install of the fake Steam folder.
fn fake_dayz(fakes: &FakeEnv) -> PathBuf {
    fakes.steam.join("steamapps/common/DayZ")
}

/// A project created through the CLI, without elevation data (the navmesh command needs none).
fn bare_project(home: &Path) -> PathBuf {
    let proj = home.join("p");
    naves(home)
        .arg("new")
        .arg(&proj)
        .args([
            "--name",
            "Test",
            "--center",
            "47.55,12.975",
            "--extent",
            "1500",
        ])
        .assert()
        .success();
    proj
}

/// The build tree `naves build` leaves behind, made by hand: the navmesh command builds nothing itself.
fn fake_build(proj: &Path) {
    std::fs::create_dir_all(proj.join("build/@naves_test/addons")).unwrap();
    std::fs::create_dir_all(proj.join("build/missions/dayzOffline.test")).unwrap();
}

/// A free TCP port on `127.0.0.1`: bind port 0, read the number, drop it. The navmesh tests never use the real
/// 36533, so a DayZ that runs on the developer's machine cannot make them fail.
fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

/// How many times a `naves navmesh` run is tried on a fresh data port.
///
/// [`free_port`] binds port 0, reads the number and drops the listener again, so until the run checks it,
/// another test of this binary — the two test programs of the workspace run at the same time — can be given
/// the same ephemeral port as the local port of a client connection. Only the run's "port … is in use" start
/// error comes from that, so only it is repeated, always with a fresh port; every other failure is the test's
/// own.
const PORT_ATTEMPTS: u32 = 5;

/// Whether a run failed only because its data port was taken in the moment between picking it and checking it.
fn port_was_taken(stderr: &str) -> bool {
    stderr.contains(" is in use; is DayZ already running?")
}

/// The fakes plus a `naves navmesh` child that interacts with its data server, spawned by hand: `HOME` and the
/// XDG folders are the test's, and the coverage profile is kept so a coverage run does not lose it.
fn spawn_navmesh(fakes: &FakeEnv, home: &Path, proj: &Path, port: u16) -> std::process::Child {
    let mut cmd = std::process::Command::new(assert_cmd::cargo::cargo_bin("naves"));
    cmd.env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("PATH", home.join("no-bin"));
    for (key, value) in fakes.env() {
        cmd.env(key, value);
    }
    // keep coverage runs from losing this program's profile data
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        cmd.env("LLVM_PROFILE_FILE", profile);
    }
    cmd.arg("navmesh")
        .arg(proj)
        .args(["--start-timeout", "60", "--data-port", &port.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

/// Standard error of a spawned program, collected in the background as one growing text: the test reads it
/// while the program still runs.
type Errors = std::sync::Arc<std::sync::Mutex<String>>;

/// A spawned `naves navmesh` run whose data server it started, with the data port and its standard error.
///
/// The run is repeated with a fresh port while another test of this binary holds the port it was given (see
/// [`PORT_ATTEMPTS`]): that failure ends the program before it reports its data server, so it is recognized
/// here.
fn start_navmesh(fakes: &FakeEnv, home: &Path, proj: &Path) -> (std::process::Child, Errors, u16) {
    for attempt in 1..=PORT_ATTEMPTS {
        let port = free_port();
        let mut child = spawn_navmesh(fakes, home, proj, port);
        let errors: Errors = collect_stderr(child.stderr.take().unwrap());
        let started = format!("data server on 127.0.0.1:{port}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if errors.lock().unwrap().contains(&started) {
                return (child, errors, port);
            }
            if let Some(status) = child.try_wait().unwrap() {
                let said = errors.lock().unwrap().clone();
                assert!(
                    attempt < PORT_ATTEMPTS && port_was_taken(&said),
                    "the run ended ({status:?}) before it reported its data server: {said}"
                );
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the data server was not reported within 60 s: {}",
                errors.lock().unwrap()
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    panic!("no data port was free after {PORT_ATTEMPTS} attempts");
}

/// Whether a process with this PID exists (`/proc/<pid>`, so also a zombie).
fn running(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Polls `done` until it is true, with a deadline; no fixed waits for state.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        if done() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}");
}

/// The PID of the fake `DayZDiag`, from the file the fake Proton writes at its start.
fn diag_pid(fake_root: &Path) -> u32 {
    let path = fake_root.join("diag-pid");
    let mut pid = None;
    wait_until("the fake DayZDiag to write its pid file", || {
        pid = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok());
        pid.is_some()
    });
    pid.unwrap()
}

#[test]
fn navmesh_from_a_capture_writes_the_project_mesh() {
    let home = tempfile::tempdir().unwrap();
    let proj = bare_project(home.path());
    let capture = home.path().join("world.dzgeo");
    naves_export::testing::synthetic_capture(&capture).unwrap();

    let out = naves(home.path())
        .arg("navmesh")
        .arg(&proj)
        .arg("--capture")
        .arg(&capture)
        .assert()
        .success();

    let mesh = proj.join("navmesh/test.nm");
    assert!(mesh.is_file(), "{} is missing", mesh.display());
    let text = stdout(&out);
    assert!(
        text.contains(&format!("wrote {}", mesh.display())),
        "the mesh is named on stdout: {text}"
    );
    assert!(
        text.contains(" empty, "),
        "the report has the counts: {text}"
    );
    assert!(
        stderr(&out).contains(&format!("Next: run naves build {}", proj.display())),
        "{}",
        stderr(&out)
    );
}

/// `<project>/build/report.json` with `text` as its content: what `naves build` writes, or untrusted input.
fn write_report(proj: &Path, text: &str) {
    std::fs::create_dir_all(proj.join("build")).unwrap();
    std::fs::write(proj.join("build/report.json"), text).unwrap();
}

/// What no report means or a seed that is not usable: the run says so and keeps the seed of the data server.
const NO_SEED_NOTE: &str = "navmesh: no seed in build/report.json (built with an older Náves?); the island \
                            filter uses the seed of the data server";

/// The seed `naves build` wrote into `build/report.json` is the one the island filter floods from: a seed far
/// above the ground of the synthetic world finds no polygon, so the run says that the filter was skipped.
#[test]
fn navmesh_uses_the_seed_of_the_build_report() {
    let home = tempfile::tempdir().unwrap();
    let proj = bare_project(home.path());
    let capture = home.path().join("world.dzgeo");
    naves_export::testing::synthetic_capture(&capture).unwrap();
    let mesh = proj.join("navmesh/test.nm");

    // 1000 m above the ground at (60, 60) of the synthetic world: no polygon near the seed.
    write_report(&proj, r#"{"navmesh": {"seed": [60.0, 1010.0, 60.0]}}"#);
    let out = naves(home.path())
        .arg("navmesh")
        .arg(&proj)
        .arg("--capture")
        .arg(&capture)
        .assert()
        .success();
    assert!(mesh.is_file(), "{} is missing", mesh.display());
    let err = stderr(&out);
    assert!(
        err.contains("navmesh: island filter skipped: no polygon near the seed (60.0 1010.0 60.0)"),
        "the seed of the report was not used: {err}"
    );
    assert!(!err.contains(NO_SEED_NOTE), "{err}");

    // The ground of the synthetic world: the filter runs, so the run says nothing about a skipped filter.
    write_report(&proj, r#"{"navmesh": {"seed": [60.0, 10.0, 60.0]}}"#);
    let out = naves(home.path())
        .arg("navmesh")
        .arg(&proj)
        .arg("--capture")
        .arg(&capture)
        .assert()
        .success();
    let err = stderr(&out);
    assert!(mesh.is_file(), "{} is missing", mesh.display());
    assert!(!err.contains("island filter skipped"), "{err}");
}

/// A project without a report (an older Náves built it, or the file is gone): the run says so, uses the seed of
/// the data server, and writes the mesh anyway.
#[test]
fn navmesh_without_a_build_report_says_so() {
    let home = tempfile::tempdir().unwrap();
    let proj = bare_project(home.path());
    let capture = home.path().join("world.dzgeo");
    naves_export::testing::synthetic_capture(&capture).unwrap();

    let out = naves(home.path())
        .arg("navmesh")
        .arg(&proj)
        .arg("--capture")
        .arg(&capture)
        .assert()
        .success();

    assert!(
        proj.join("navmesh/test.nm").is_file(),
        "the mesh is written anyway"
    );
    assert!(stderr(&out).contains(NO_SEED_NOTE), "{}", stderr(&out));
}

/// A report that is not JSON, or has no seed, is not an error: the run says that it has no seed and writes the
/// mesh. The shapes of report that hold no usable seed are covered by
/// `a_report_seed_is_found_only_in_a_sane_report` in the library; here one case is enough to see that the
/// command goes on.
#[test]
fn a_report_without_a_usable_seed_is_not_an_error() {
    let home = tempfile::tempdir().unwrap();
    let proj = bare_project(home.path());
    let capture = home.path().join("world.dzgeo");
    naves_export::testing::synthetic_capture(&capture).unwrap();
    let mesh = proj.join("navmesh/test.nm");

    for text in ["not json at all", r#"{"navmesh": {"seed": "60,10,60"}}"#] {
        write_report(&proj, text);
        let _ = std::fs::remove_file(&mesh); // the run of the case before must not count
        let out = naves(home.path())
            .arg("navmesh")
            .arg(&proj)
            .arg("--capture")
            .arg(&capture)
            .assert()
            .success();
        let err = stderr(&out);
        assert!(err.contains(NO_SEED_NOTE), "for {text}: {err}");
        assert!(mesh.is_file(), "for {text}: {} is missing", mesh.display());
    }
}

#[test]
fn navmesh_without_a_build_says_to_build_first() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = bare_project(home.path());
    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);

    let out = cmd.arg("navmesh").arg(&proj).assert().failure();

    let err = stderr(&out);
    assert!(err.contains("naves build"), "{err}");
    assert!(
        !fake_dayz(&fakes).join("@naves_test").exists(),
        "nothing was linked into the install"
    );
}

#[test]
fn navmesh_with_an_unreachable_server_fails() {
    let home = tempfile::tempdir().unwrap();
    let proj = bare_project(home.path());
    let host = format!("127.0.0.1:{}", free_port());

    let out = naves(home.path())
        .arg("navmesh")
        .arg(&proj)
        .args(["--server", &host])
        .assert()
        .failure();

    let err = stderr(&out);
    assert!(err.contains(&host), "the error names the host: {err}");
    assert_eq!(
        err.matches("cannot connect").count(),
        1,
        "the cause is printed once, not twice: {err}"
    );
    assert!(
        !proj.join("navmesh").exists(),
        "a server that does not answer writes nothing"
    );
}

#[test]
fn navmesh_start_timeout_cleans_up() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = bare_project(home.path());
    fake_build(&proj);

    let started = std::time::Instant::now();
    let mut attempt = 0;
    let (port, out) = loop {
        attempt += 1;
        let port = free_port();
        let mut cmd = naves(home.path());
        with_fakes(&mut cmd, &fakes);
        let out = cmd
            .arg("navmesh")
            .arg(&proj)
            .args(["--start-timeout", "1", "--data-port", &port.to_string()])
            .timeout(std::time::Duration::from_secs(60))
            .output()
            .unwrap();
        // see PORT_ATTEMPTS: a port another test of this binary took is not what this test is about
        if attempt == PORT_ATTEMPTS || !port_was_taken(&String::from_utf8_lossy(&out.stderr)) {
            break (port, out);
        }
    };
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "gave up in time: {:?}",
        started.elapsed()
    );

    assert_ne!(out.status.code(), Some(0), "the run has to fail");
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        err.contains(&format!("data server on 127.0.0.1:{port}")),
        "the start is reported: {err}"
    );
    assert!(err.contains("did not answer steadily within 1 s"), "{err}");
    assert!(err.contains("diag.log"), "the log is named: {err}");
    let kept = err
        .rsplit("sandbox kept at ")
        .next()
        .unwrap_or_default()
        .trim();
    assert!(
        Path::new(kept).join("diag.log").is_file(),
        "the kept sandbox holds the log ({kept}): {err}"
    );
    assert!(
        Path::new(kept).starts_with(fakes.root.join("sandboxes")),
        "the sandbox goes into `NAVES_SANDBOX_BASE`, never into the system's temp folder ({kept}): {err}"
    );
    assert!(
        !fake_dayz(&fakes).join("@naves_test").exists(),
        "the link is gone from the install"
    );
    let pid = diag_pid(&fakes.root);
    assert!(!running(pid), "the fake DayZDiag ({pid}) is gone");
}

/// A data server that answers the readiness probe (the world params) and rejects every tile: it makes a run
/// that becomes ready and then fails while generating the mesh.
struct RejectingServer {
    /// Set by [`RejectingServer::stop`]: the accepting thread then ends.
    stopping: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The accepting thread.
    accept: Option<std::thread::JoinHandle<()>>,
}

impl RejectingServer {
    /// Listens on `port`, which the run has to have checked already: `naves navmesh` refuses a taken port.
    fn start(port: u16) -> Self {
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        listener.set_nonblocking(true).unwrap();
        // The answer to the readiness probe: the protocol version and the params of the synthetic world.
        let (params, _tiles) = dayzmake_core::navmesh::testing::synthetic_world();
        let mut world_params = dayzmake_core::navmesh::wire::PROTOCOL_VERSION
            .to_le_bytes()
            .to_vec();
        world_params.extend_from_slice(&params.encode());
        let stopping = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&stopping);
        let accept = std::thread::spawn(move || {
            while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let answer = world_params.clone();
                        std::thread::spawn(move || serve_one(stream, &answer));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    Err(_) => return,
                }
            }
        });
        Self {
            stopping,
            accept: Some(accept),
        }
    }

    /// Stops listening; open connections end when the run closes them.
    fn stop(mut self) {
        self.stopping
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(accept) = self.accept.take() {
            accept.join().unwrap();
        }
    }
}

/// Answers the requests of one connection of [`RejectingServer`]: the world params for message 2, a tile that
/// cannot be parsed for message 3 (a payload the client does not retry).
fn serve_one(mut stream: std::net::TcpStream, world_params: &[u8]) {
    use std::io::{Read, Write};

    loop {
        let mut head = [0_u8; 8];
        if stream.read_exact(&mut head).is_err() {
            return;
        }
        let length = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let id = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        if length > 1024 {
            return;
        }
        let mut payload = vec![0_u8; usize::try_from(length.saturating_sub(4)).unwrap()];
        if stream.read_exact(&mut payload).is_err() {
            return;
        }
        let answer = match id {
            2 => frame(4, world_params),
            3 => frame(5, &[0, 0, 0, 0]),
            _ => continue,
        };
        if stream.write_all(&answer).is_err() {
            return;
        }
    }
}

/// One message frame: the length in bytes behind it, the message id, then the payload.
fn frame(id: u32, payload: &[u8]) -> Vec<u8> {
    let length = u32::try_from(payload.len() + 4).unwrap();
    let mut out = length.to_le_bytes().to_vec();
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// A run that became ready and then failed keeps the logs: the failed tiles leave a partial mesh, and the
/// sandbox with `diag.log` and the profiles stays, in the sandbox base of the run.
#[test]
fn navmesh_keeps_the_logs_when_the_generation_fails() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = bare_project(home.path());
    fake_build(&proj);

    // The run is spawned by hand: its data port has to be free while it checks it, so the fake server binds
    // only after the run reported that its fake `DayZDiag` started.
    let (mut child, errors, port) = start_navmesh(&fakes, home.path(), &proj);
    let diag = diag_pid(&fakes.root);
    let server = RejectingServer::start(port);

    let status = wait_exit(&mut child);
    server.stop();

    assert_eq!(status.code(), Some(1), "the run has to fail: {status:?}");
    let said = errors.lock().unwrap().clone();
    assert!(
        proj.join("navmesh/test.partial.nm").is_file(),
        "the failed tiles leave a partial mesh: {said}"
    );
    assert!(
        !proj.join("navmesh/test.nm").exists(),
        "a failed run writes no mesh: {said}"
    );
    let kept = said
        .split("the DayZDiag logs are in ")
        .nth(1)
        .and_then(|rest| rest.split(" (diag.log").next())
        .unwrap_or_else(|| panic!("the error does not say where the logs are: {said}"));
    assert!(
        Path::new(kept).starts_with(fakes.root.join("sandboxes")),
        "the sandbox stays in the sandbox base ({kept}): {said}"
    );
    assert!(
        Path::new(kept).join("diag.log").is_file(),
        "the kept sandbox holds the log ({kept}): {said}"
    );
    assert!(
        !fake_dayz(&fakes).join("@naves_test").exists(),
        "the link is gone from the install"
    );
    wait_until("the fake DayZDiag to be gone", || !running(diag));
}

/// Standard error of a spawned program, collected in the background as one growing text: the test reads it
/// while the program still runs.
fn collect_stderr(stream: std::process::ChildStderr) -> std::sync::Arc<std::sync::Mutex<String>> {
    use std::io::BufRead;

    let text = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let sink = std::sync::Arc::clone(&text);
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stream)
            .lines()
            .map_while(Result::ok)
        {
            let mut text = sink.lock().unwrap();
            text.push_str(&line);
            text.push('\n');
        }
    });
    text
}

/// Waits for a spawned program to exit, with a deadline; a program that does not exit is killed.
fn wait_exit(child: &mut std::process::Child) -> std::process::ExitStatus {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    child.kill().ok(); // leave nothing running when the test fails
    panic!("the program did not exit within 30 s");
}

/// `Ctrl-C` cannot run `Drop`, so the program stops `DayZDiag` itself and takes the link and the sandbox with
/// it: the port is free again and the install is as it was.
#[test]
fn navmesh_interrupted_cleans_up() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = bare_project(home.path());
    fake_build(&proj);

    // The run is spawned by hand, because the test has to send it a signal; `start_navmesh` waits until it
    // reports its data server, which it does only after the handler for the signal is installed.
    let (mut child, errors, _port) = start_navmesh(&fakes, home.path(), &proj);
    // The fake DayZDiag has to run too: it writes its pid file when it starts.
    let diag = diag_pid(&fakes.root);

    // Only this program's PID: never a name, and never our own process.
    let signalled = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(signalled.success(), "kill -INT {}", child.id());

    let status = wait_exit(&mut child);
    assert_eq!(status.code(), Some(130), "128 + SIGINT: {status:?}");
    let said = errors.lock().unwrap().clone();
    assert!(
        said.contains("navmesh: interrupted, stopping DayZDiag"),
        "{said}"
    );
    assert!(
        !fake_dayz(&fakes).join("@naves_test").exists(),
        "the link is gone from the install"
    );
    wait_until("the fake DayZDiag to be gone", || !running(diag));
    let left: Vec<PathBuf> = std::fs::read_dir(fakes.root.join("sandboxes"))
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    assert!(left.is_empty(), "no sandbox is left: {left:?}");
}

#[test]
fn server_and_capture_conflict() {
    let home = tempfile::tempdir().unwrap();
    let out = naves(home.path())
        .args([
            "navmesh",
            "p",
            "--server",
            "127.0.0.1",
            "--capture",
            "world.dzgeo",
        ])
        .assert()
        .code(2);
    assert!(stderr(&out).contains("--server"), "{}", stderr(&out));
}

#[test]
fn help_for_navmesh_matches_the_manual() {
    let home = tempfile::tempdir().unwrap();
    let out = naves(home.path())
        .args(["navmesh", "--help"])
        .assert()
        .success();
    let text = stdout(&out);
    let manual = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/manual/src/cli.md"),
    )
    .unwrap();
    let options: Vec<&str> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| word.len() > 2 && word.starts_with("--"))
        .collect();
    for option in ["--server", "--capture", "--threads", "--start-timeout"] {
        assert!(options.contains(&option), "{option} missing from: {text}");
    }
    for option in options {
        assert!(
            manual.contains(option),
            "{option} is in `naves navmesh --help` but not in the manual's cli.md"
        );
    }
}

#[test]
fn build_with_timings_prints_time_table() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = new_project(home.path());
    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);
    let out = cmd
        .args(["build", "--timings"])
        .arg(&proj)
        .assert()
        .success();
    let err = stderr(&out);
    assert!(
        err.lines().any(|l| l.starts_with("TIME stage.")),
        "expected TIME lines on stderr:\n{err}"
    );
    assert!(
        err.lines().any(|l| l.starts_with("TIME fn.")),
        "expected TIME fn. lines on stderr:\n{err}"
    );
    assert!(stdout(&out).contains("Mod:"), "{}", stdout(&out));
}

#[test]
fn help_for_build_matches_the_manual() {
    let home = tempfile::tempdir().unwrap();
    let out = naves(home.path())
        .args(["build", "--help"])
        .assert()
        .success();
    let text = stdout(&out);
    let manual = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/manual/src/cli.md"),
    )
    .unwrap();
    let options: Vec<&str> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| word.len() > 2 && word.starts_with("--"))
        .collect();
    for option in ["--timings", "--threads", "--no-cache"] {
        assert!(options.contains(&option), "{option} missing from: {text}");
    }
    for option in options {
        assert!(
            manual.contains(option),
            "{option} is in `naves build --help` but not in the manual's cli.md"
        );
    }
}

/// `naves build --no-cache` builds without the fits of an earlier build and keeps none: no fit folder appears in the
/// cache folder, and the build after it, without the flag, keeps the fits there.
#[test]
fn build_no_cache_keeps_no_fits() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj = new_project(home.path());
    let fit = home.path().join(".cache/naves/fit");

    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);
    cmd.args(["build", "--no-cache"])
        .arg(&proj)
        .assert()
        .success();
    assert!(
        !fit.exists(),
        "a build with --no-cache kept fits in {}",
        fit.display()
    );

    let mut cmd = naves(home.path());
    with_fakes(&mut cmd, &fakes);
    cmd.args(["build"]).arg(&proj).assert().success();
    assert!(
        fit.is_dir(),
        "a build without --no-cache kept no fits in {}",
        fit.display()
    );
}

#[test]
fn build_threads_flag_matches_and_rejects_zero() {
    let home = tempfile::tempdir().unwrap();
    let fakes = FakeEnv::new(&home.path().join("fake")).unwrap();
    let proj1 = new_project(home.path());
    let mut cmd1 = naves(home.path());
    with_fakes(&mut cmd1, &fakes);
    cmd1.args(["build", "--threads", "1"])
        .arg(&proj1)
        .assert()
        .success();

    let mut cmd2 = naves(home.path());
    with_fakes(&mut cmd2, &fakes);
    cmd2.args(["build", "--threads", "2"])
        .arg(&proj1)
        .assert()
        .success();

    let mut cmd0 = naves(home.path());
    with_fakes(&mut cmd0, &fakes);
    cmd0.args(["build", "--threads", "0"])
        .arg(&proj1)
        .assert()
        .failure();

    let mut cmd_env0 = naves(home.path());
    with_fakes(&mut cmd_env0, &fakes);
    cmd_env0
        .env("NAVES_THREADS", "0")
        .args(["build"])
        .arg(&proj1)
        .assert()
        .failure();

    let mut cmd_over = naves(home.path());
    with_fakes(&mut cmd_over, &fakes);
    let over = cmd_over
        .args(["build", "--threads", "1025"])
        .arg(&proj1)
        .assert()
        .failure();
    assert!(
        stderr(&over).contains("1024"),
        "expected cap mention in stderr: {}",
        stderr(&over)
    );

    let mut cmd_env_over = naves(home.path());
    with_fakes(&mut cmd_env_over, &fakes);
    let env_over = cmd_env_over
        .env("NAVES_THREADS", "1025")
        .args(["build"])
        .arg(&proj1)
        .assert()
        .failure();
    assert!(
        stderr(&env_over).contains("1024"),
        "expected cap mention in stderr: {}",
        stderr(&env_over)
    );
}
