// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The command line: `naves new`, `naves build` and the steps that feed them.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{CommandFactory, Parser, Subcommand};
use dayzmake_core::navmesh::client::{Host, RetryPolicy};
use dayzmake_core::navmesh::generate::probe;
use naves_core::heightmap::MapGeo;
use naves_core::imagery::catalog::{
    ImageryOption, WHOLE_MAP, catalog, find_source, options_for, user_catalog_path,
};
use naves_core::landcover::GeoWindow;
use naves_core::osmcopy::COPY_PBF;
use naves_core::project::{PROJECT_FILE, Project};
use naves_core::stop::Stop;
use naves_export::build::{BuildOutput, build_until};
use naves_export::dem_fetch::{
    DemFetchRequest, MAPTERHORN, RealTiles, describe_dem_fetch, fetch_dem,
};
use naves_export::fetch_missing::{Endpoints, FetchReport, Kind, KindOutcome, fetch_missing};
use naves_export::generate::Stages;
use naves_export::imagery_fetch::{FetchRequest, RealHttp, describe_fetch, fetch};
use naves_export::landcover_fetch::{WORLDCOVER_BASE, fetch_landcover};
use naves_export::navmesh::{
    NavmeshOptions, NavmeshReport, NavmeshSource, generate_navmesh, seed_of_report,
};
use naves_export::navmesh_server::{DATA_PORT, DataServer, ServerOptions, Stopper};
use naves_export::osm_fetch::{OVERPASS_ENDPOINT, fetch_osm};
use naves_export::osm_import::{ImportOutcome, import_with};
use naves_export::tools::Tools;
use naves_export::treecover_fetch::{
    Endpoints as TreecoverEndpoints, Source, TreeCoverRequest, fetch_treecover,
};
use naves_export::weather_fetch::{API_KEY_ENV, archive_base, fetch_weather};

use crate::output;

/// What `naves new` puts into `.gitignore`: generated output and the signing key.
const GITIGNORE: &str = "build/\nsecrets/\n";

/// What `naves navmesh` says when `build/report.json` holds no seed: without it the island filter floods from
/// the seed the data server or the capture reports, which lies at height 0.
const NO_SEED: &str = "navmesh: no seed in build/report.json (built with an older Náves?); the island filter \
                       uses the seed of the data server";

/// How often `naves navmesh` says how many tiles are done.
const NAVMESH_PROGRESS: Duration = Duration::from_secs(1);

/// How long one probe of the data server may take: a server that just started is not worth retrying for
/// minutes, because the caller waits and probes again anyway.
const PROBE_CONNECT: Duration = Duration::from_secs(2);
/// How long one probe waits for the answer of the data server.
const PROBE_RECV: Duration = Duration::from_secs(30);

/// Náves – terrain generator and map editor for DayZ.
#[derive(Parser)]
#[command(version, arg_required_else_help = true)]
pub struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a project folder with a `naves.toml`.
    New {
        /// The folder to create (it must not contain a `naves.toml` yet).
        dir: PathBuf,
        /// Display name of the map.
        #[arg(long)]
        name: String,
        /// Centre of the real-world area as `<lat>,<lon>` in degrees.
        #[arg(long, value_parser = parse_center, allow_hyphen_values = true)]
        center: (f64, f64),
        /// Side length of the real-world square in metres.
        #[arg(long, allow_hyphen_values = true)]
        extent: f64,
    },
    /// Build the mod and the server mission of a project.
    Build {
        /// The project folder (the one with `naves.toml`).
        dir: PathBuf,
        /// Print a `TIME` table of where the build spent its time to standard error.
        #[arg(long)]
        timings: bool,
        /// How many threads the build may use (1–1024; default: `NAVES_THREADS`, else half the cores; the result is the same for any number).
        #[arg(long, value_name = "N", value_parser = parse_build_threads)]
        threads: Option<usize>,
        /// Make every fit again instead of reusing the fits of earlier builds (also `NAVES_CACHE=off`); the
        /// result is the same either way.
        #[arg(long)]
        no_cache: bool,
    },
    /// Fetch every input a project is missing: elevation, land cover, tree cover, OpenStreetMap data, imagery and
    /// the real weather.
    Fetch {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
    },
    /// Build the navigation mesh of the project's world from `DayZDiag`'s data server or from a capture.
    Navmesh {
        /// The project folder (the one with `naves.toml`).
        dir: PathBuf,
        /// Use this navmesh data server, `HOST[:PORT]`, instead of starting `DayZDiag` (port 36533 by default).
        #[arg(long, value_name = "HOST[:PORT]", conflicts_with = "capture")]
        server: Option<String>,
        /// Build the mesh from a `.dzgeo` capture instead of from a server.
        #[arg(long, value_name = "FILE")]
        capture: Option<PathBuf>,
        /// How many tiles to build at once (default: the cores minus one; the mesh is the same for any number).
        #[arg(long, value_name = "N")]
        threads: Option<usize>,
        /// How many seconds to wait for the data server of the `DayZDiag` it starts (default: 300).
        #[arg(long, value_name = "SECS", default_value_t = 300)]
        start_timeout: u64,
        /// The TCP port the navmesh data server serves on. Hidden: it is there for the tests, which must not
        /// need the port `DayZDiag` uses (36533), because a game on the same machine may hold it.
        #[arg(long, value_name = "PORT", hide = true, default_value_t = DATA_PORT)]
        data_port: u16,
    },
    /// Open the graphical editor on a project.
    Gui {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
    },
    /// Run the MCP server on standard input and output: for a project folder, or as the bridge to a running
    /// editor (`--attach`).
    Mcp {
        /// The project folder.
        #[arg(conflicts_with = "attach")]
        dir: Option<PathBuf>,
        /// Connect to the MCP server of a running editor instead. Without a value the editor is found by itself
        /// (the one that has the working folder open, else the newest); with an endpoint the token is read from
        /// `NAVES_MCP_TOKEN`.
        #[arg(long, value_name = "ENDPOINT", num_args = 0..=1)]
        #[expect(
            clippy::option_option,
            reason = "absent, bare `--attach`, or `--attach ENDPOINT`"
        )]
        attach: Option<Option<String>>,
        /// With the bare `--attach`: connect only to the editor that has this project folder open.
        #[arg(long, value_name = "DIR", requires = "attach")]
        project: Option<PathBuf>,
    },
    /// Find imagery for the area of a project.
    Imagery {
        #[command(subcommand)]
        action: ImageryAction,
    },
    /// Fetch elevation data for the area of a project.
    Dem {
        #[command(subcommand)]
        action: DemAction,
    },
    /// Fetch land cover (ESA `WorldCover`) for the area of a project.
    Landcover {
        #[command(subcommand)]
        action: LandcoverAction,
    },
    /// Fetch measured tree cover for the area of a project: the Copernicus data in Europe, and Hansen Global Forest
    /// Change everywhere.
    Treecover {
        #[command(subcommand)]
        action: TreecoverAction,
    },
    /// Keep the project's own copy of the OpenStreetMap data of its area.
    Osm {
        #[command(subcommand)]
        action: OsmAction,
    },
    /// Fetch real monthly weather (1991–2020) for the area of a project from Open-Meteo.
    Weather {
        #[command(subcommand)]
        action: WeatherAction,
    },
    /// Print the man page (roff) to standard output; used by the packaging.
    #[command(hide = true)]
    Man,
}

#[derive(Subcommand)]
enum DemAction {
    /// Fetch a bare-earth height model (Mapterhorn) for the area of a project into its `dem` folder and list it first in `sources.dem`.
    Fetch {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
        /// The zoom level to fetch at (default: the finest zoom that the pixel needs and Mapterhorn has for the area).
        #[arg(long)]
        zoom: Option<u8>,
        /// The pixel size in real metres (default: 2.5; it grows until the raster fits the limits).
        #[arg(long)]
        pixel_m: Option<f64>,
        /// Fetch the 30 m Copernicus GLO-30 fallback where Mapterhorn has nothing finer.
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum LandcoverAction {
    /// Fetch the ESA `WorldCover` tiles the map needs into the `landcover` folder and list them in `sources.land_cover`.
    Fetch {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum TreecoverAction {
    /// Fetch the tree cover of the map into the `treecover` folder and list it in `sources.tree_cover`.
    Fetch {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
        /// Fetch from this source only (default: both, the EU first).
        #[arg(long, value_enum)]
        source: Option<TreecoverSource>,
        /// Fetch again what is already there.
        #[arg(long)]
        refresh: bool,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum TreecoverSource {
    /// Copernicus Tree Cover Density 2018, Europe, 10 m.
    Eu,
    /// Hansen Global Forest Change, worldwide, 30 m.
    Hansen,
}

#[derive(Subcommand)]
enum OsmAction {
    /// Import the OpenStreetMap extracts of `[sources] osm` for the area of a project into `osm/copy.osm.pbf`.
    Import {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
        /// Read the extracts again and replace the copy, even when it covers the map.
        #[arg(long)]
        refresh: bool,
    },
    /// Download the OpenStreetMap data of the area of a project from the Overpass API into `osm/overpass.osm.pbf`,
    /// list it in `sources.osm` and import it. For a project without extracts of its own.
    Fetch {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum WeatherAction {
    /// Fetch real monthly weather (1991–2020) for the area of a project from Open-Meteo into `[weather.real]`.
    /// The free API is for non-commercial use only; set `NAVES_OPEN_METEO_API_KEY` for a paid key.
    Fetch {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ImageryAction {
    /// Fetch imagery for the area of a project into its `imagery` folder and list it in `naves.toml`.
    Fetch {
        /// The id of the source, from `naves imagery list`.
        id: String,
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
        /// First day of the search for scenes, `YYYY-MM-DD` (needs `--to`).
        #[arg(long)]
        from: Option<String>,
        /// Last day of the search for scenes, `YYYY-MM-DD` (needs `--from`).
        #[arg(long)]
        to: Option<String>,
    },
    /// Show which imagery sources exist for the area of a project and what each one allows.
    List {
        /// The project folder (default: the current folder).
        dir: Option<PathBuf>,
    },
}

/// Parses `<lat>,<lon>`.
fn parse_center(text: &str) -> Result<(f64, f64), String> {
    let (lat, lon) = text
        .split_once(',')
        .ok_or("expected <lat>,<lon>, for example 47.585,12.965")?;
    let number = |s: &str, what: &str| {
        s.trim()
            .parse::<f64>()
            .map_err(|_| format!("{what} {s:?} is not a number"))
    };
    Ok((number(lat, "latitude")?, number(lon, "longitude")?))
}

/// Parses a build `--threads` count (`1..=MAX_THREADS`) so invalid values fail before opening the project or tools.
fn parse_build_threads(raw: &str) -> Result<usize, String> {
    let max = naves_export::threads::MAX_THREADS;
    let count: usize = raw
        .parse()
        .map_err(|_| format!("{raw:?} is not a thread count between 1 and {max}"))?;
    if count == 0 || count > max {
        return Err(format!(
            "thread count must be between 1 and {max} (got {count})"
        ));
    }
    Ok(count)
}

/// Runs the command line.
///
/// # Errors
///
/// Any error of the command, with context for the user.
pub fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::New {
            dir,
            name,
            center,
            extent,
        } => new_project(&dir, &name, center, extent),
        Command::Build {
            dir,
            timings,
            threads,
            no_cache,
        } => build_project(&dir, timings, threads, no_cache),
        Command::Fetch { dir } => fetch_project(&dir.unwrap_or_else(|| PathBuf::from("."))),
        Command::Navmesh {
            dir,
            server,
            capture,
            threads,
            start_timeout,
            data_port,
        } => navmesh(
            &dir,
            server.as_deref(),
            capture.as_deref(),
            threads,
            start_timeout,
            data_port,
        ),
        Command::Mcp {
            dir,
            attach,
            project,
        } => run_mcp(
            dir.as_deref(),
            attach.as_ref().map(Option::as_deref),
            project.as_deref(),
        ),
        Command::Imagery { action } => match action {
            ImageryAction::List { dir } => imagery_list(&dir.unwrap_or_else(|| PathBuf::from("."))),
            ImageryAction::Fetch { id, dir, from, to } => imagery_fetch(
                &dir.unwrap_or_else(|| PathBuf::from(".")),
                &id,
                &FetchRequest { from, to },
            ),
        },
        Command::Dem { action } => match action {
            DemAction::Fetch {
                dir,
                zoom,
                pixel_m,
                force,
            } => dem_fetch(
                &dir.unwrap_or_else(|| PathBuf::from(".")),
                &DemFetchRequest {
                    zoom,
                    pixel_m,
                    force,
                },
            ),
        },
        Command::Landcover { action } => match action {
            LandcoverAction::Fetch { dir } => {
                landcover_fetch(&dir.unwrap_or_else(|| PathBuf::from(".")))
            }
        },
        Command::Treecover { action } => match action {
            TreecoverAction::Fetch {
                dir,
                source,
                refresh,
            } => treecover_fetch(&dir.unwrap_or_else(|| PathBuf::from(".")), source, refresh),
        },
        Command::Osm { action } => match action {
            OsmAction::Import { dir, refresh } => {
                osm_import(&dir.unwrap_or_else(|| PathBuf::from(".")), refresh)
            }
            OsmAction::Fetch { dir } => osm_fetch(&dir.unwrap_or_else(|| PathBuf::from("."))),
        },
        Command::Weather { action } => match action {
            WeatherAction::Fetch { dir } => {
                weather_fetch(&dir.unwrap_or_else(|| PathBuf::from(".")))
            }
        },
        Command::Gui { dir } => crate::gui::run(&dir.unwrap_or_else(|| PathBuf::from("."))),
        Command::Man => {
            let mut buf = Vec::new();
            clap_mangen::Man::new(Cli::command()).render(&mut buf)?;
            output::result(String::from_utf8(buf)?.trim_end());
            Ok(())
        }
    }
}

fn new_project(dir: &Path, name: &str, center: (f64, f64), extent: f64) -> Result<()> {
    let file = dir.join(PROJECT_FILE);
    if file.exists() {
        bail!("{} exists already", file.display());
    }
    let project = Project::new(name, center.0, center.1, extent);
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    project.save(dir)?;
    let ignore = dir.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(&ignore, GITIGNORE)
            .with_context(|| format!("cannot write {}", ignore.display()))?;
    }
    output::result(&format!("Created {}", file.display()));
    output::result(
        "Next: `naves fetch` downloads a height model, the land cover, the tree cover, the OpenStreetMap data, a satellite image and the real weather of the map; your own files go into `sources.dem` and the other lists in `naves.toml`. Then run `naves build`.",
    );
    Ok(())
}

fn build_project(dir: &Path, timings: bool, threads: Option<usize>, no_cache: bool) -> Result<()> {
    // Tools first: a missing tool must be reported before any long work starts.
    let tools = crate::user_prefs::locate_tools()?;
    let (out, table) = if timings {
        let (res, span_times) = naves_export::timing::with_timings(|| {
            build_world_with(dir, &tools, threads, no_cache, &Stop::NEVER, &|line| {
                output::note(line);
            })
        });
        (res?, Some(span_times.table()))
    } else {
        (
            build_world_with(dir, &tools, threads, no_cache, &Stop::NEVER, &|line| {
                output::note(line);
            })?,
            None,
        )
    };
    for warning in &out.warnings {
        output::note(&format!("warning: {warning}"));
    }
    for bridge in &out.bridges {
        output::note(bridge);
    }
    if let Some(line) = &out.planning {
        output::note(line);
    }
    if let Some(line) = &out.smoothing {
        output::note(line);
    }
    if let Some(line) = &out.lots {
        output::note(line);
    }
    if let Some(line) = &out.edits {
        output::note(line);
    }
    if let Some(line) = &out.weather {
        output::note(line);
    }
    for line in &out.mods {
        output::note(line);
    }
    if let Some(table) = table.as_deref().filter(|t| !t.is_empty()) {
        for line in table.lines() {
            output::note(line);
        }
    }
    output::result(&format!("Mod:     {}", out.mod_dir.display()));
    output::result(&format!("Mission: {}", out.mission_dir.display()));
    Ok(())
}

/// Builds the project like [`naves_export::build::build`], but first refuses a grid the game client cannot show
/// ([`Project::check_game_grid`]): such a world builds, but the client crashes in it. CLI, GUI and MCP build
/// through here. `stop` ends it early while the map is generated.
pub(crate) fn build_world(
    dir: &Path,
    tools: &Tools,
    stop: &Stop,
    progress: &dyn Fn(&str),
) -> Result<BuildOutput> {
    build_world_with(dir, tools, None, false, stop, progress)
}

fn build_world_with(
    dir: &Path,
    tools: &Tools,
    threads: Option<usize>,
    no_cache: bool,
    stop: &Stop,
    progress: &dyn Fn(&str),
) -> Result<BuildOutput> {
    Project::load(dir)?.check_game_grid()?;
    let stages = Stages {
        threads,
        cache: !no_cache,
        ..Stages::DEFAULT
    };
    Ok(build_until(dir, tools, stages, stop, progress)?)
}

/// The island-filter seed `naves build` recorded in `<project>/build/report.json`, if there is a usable one.
///
/// A project without a report (an older Náves) or one whose report is damaged has no seed:
/// [`seed_of_report`] never fails, it only finds none.
fn recorded_seed(project_dir: &Path) -> Option<[f32; 3]> {
    // a missing report is what an older Náves left behind: no seed, and the caller says so
    let text = std::fs::read_to_string(project_dir.join("build/report.json")).ok()?;
    seed_of_report(&text)
}

/// `naves navmesh`: builds the navigation mesh of the project's world, from a `DayZDiag` it starts or from a
/// data server or capture the user names.
fn navmesh(
    dir: &Path,
    server: Option<&str>,
    capture: Option<&Path>,
    threads: Option<usize>,
    start_timeout: u64,
    data_port: u16,
) -> Result<()> {
    // The world name comes from the project in every case: a mesh belongs to the world it was made for.
    let project = Project::load(dir)?;
    // The seed of the world's config, which the data server does not send: `DayZDiag` reports it at height 0.
    let seed = recorded_seed(dir);
    if seed.is_none() {
        output::note(NO_SEED);
    }
    let options = NavmeshOptions {
        threads,
        retry: None,
        seed,
    };
    let mut tiles = Tiles::new();
    let report = match (server, capture) {
        (Some(server), _) => {
            let host = Host::parse(server)
                .with_context(|| format!("--server {server:?} is not a HOST[:PORT] address"))?;
            run_navmesh(
                dir,
                &project.world,
                NavmeshSource::Server(host),
                &options,
                &mut tiles,
            )?
        }
        (None, Some(capture)) => run_navmesh(
            dir,
            &project.world,
            NavmeshSource::Capture(capture.to_path_buf()),
            &options,
            &mut tiles,
        )?,
        (None, None) => with_own_server(
            dir,
            &project.world,
            &options,
            start_timeout,
            data_port,
            &mut tiles,
        )?,
    };
    output::result(&format!(
        "wrote {} ({} tiles, {} empty, {:.1} s)",
        report.path.display(),
        report.built,
        report.empty,
        report.seconds
    ));
    if !report.islands_found
        && let Some([x, y, z]) = report.seed
    {
        output::note(&format!(
            "navmesh: island filter skipped: no polygon near the seed ({x:.1} {y:.1} {z:.1})"
        ));
    }
    output::note(&format!(
        "Next: run naves build {} to pack it into the mod.",
        dir.display()
    ));
    Ok(())
}

/// One navmesh run, with `tiles` reporting its progress.
fn run_navmesh(
    dir: &Path,
    world: &str,
    source: NavmeshSource,
    options: &NavmeshOptions,
    tiles: &mut Tiles,
) -> Result<NavmeshReport> {
    Ok(generate_navmesh(
        dir,
        world,
        source,
        options,
        &mut |done, total| tiles.show(done, total),
    )?)
}

/// Generates the mesh with a `DayZDiag` that this run starts, and stops the server in every case.
fn with_own_server(
    dir: &Path,
    world: &str,
    options: &NavmeshOptions,
    start_timeout: u64,
    data_port: u16,
    tiles: &mut Tiles,
) -> Result<NavmeshReport> {
    // The tools first, so that a missing DayZ or Proton is reported before anything is created.
    let tools = crate::user_prefs::locate_tools()?;
    let mut server = DataServer::start(
        &tools,
        dir,
        world,
        &ServerOptions {
            data_port,
            start_timeout: Duration::from_secs(start_timeout),
            ..ServerOptions::default()
        },
    )?;
    // The watcher goes in before the first line about the server: from the moment the user reads that it
    // runs, a `Ctrl-C` is handled (the tests wait for that line before they send the signal).
    watch_for_signals(server.stopper());
    output::note(&format!(
        "navmesh: starting DayZDiag (data server on {})",
        server.host()
    ));
    let mut retry = RetryPolicy::default();
    retry.attempts = 1;
    retry.connect_timeout = PROBE_CONNECT;
    retry.recv_timeout = PROBE_RECV;
    let mut ready = |host: &Host| probe(host, &retry).map(|_params| ());
    let result: Result<NavmeshReport> = match server.wait_ready(&mut ready) {
        Ok(()) => run_navmesh(
            dir,
            world,
            NavmeshSource::Server(server.host()),
            options,
            tiles,
        ),
        Err(error) => Err(error.into()),
    };
    // The log explains a run that fails after the server started, be it the wait or the generation: keep the
    // folder it is in. A run that worked takes the whole sandbox with it.
    let sandbox = match &result {
        Ok(_) => None,
        Err(_) => Some(server.keep_sandbox()),
    };
    // The server goes whatever happened; the first error is what the user gets to see.
    let stopped = server.stop();
    match result {
        Ok(report) => {
            stopped?;
            Ok(report)
        }
        Err(error) => {
            if let Err(error) = stopped {
                output::note(&format!("warning: stopping DayZDiag: {error}"));
            }
            Err(match sandbox {
                Some(sandbox) => logs_of_failed_run(error, &sandbox),
                None => error,
            })
        }
    }
}

/// The error of a navmesh run that failed after its server started, saying where the logs of the run are.
fn logs_of_failed_run(error: anyhow::Error, sandbox: &Path) -> anyhow::Error {
    error.context(format!(
        "the DayZDiag logs are in {} (diag.log, profiles/)",
        sandbox.display()
    ))
}

/// Starts the thread that turns an interrupt into a clean stop of the navmesh data server.
///
/// `Ctrl-C` (`SIGINT`), `SIGTERM` and `SIGHUP` end the program without running `Drop`: `DayZDiag` would keep
/// running in the private Wine prefix, its data port would stay taken, and the mod link and the sandbox would
/// stay behind. The thread waits for one of them, stops the server through `stopper` (which is safe to call
/// twice, and while the run still owns the server) and exits with `128 + <signal>`.
///
/// A run that ends normally leaves the thread behind; the process exits anyway. A watcher that cannot be
/// started, or a signal handler that cannot be installed, is a warning: the run goes on without it.
fn watch_for_signals(stopper: Stopper) {
    let (ready, installed) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("navmesh-signals".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    output::note(&format!("warning: Ctrl-C will not stop DayZDiag: {error}"));
                    return;
                }
            };
            let Some(code) = runtime.block_on(interrupted(ready)) else {
                return;
            };
            output::note("navmesh: interrupted, stopping DayZDiag");
            stopper.stop();
            std::process::exit(code);
        });
    match spawned {
        Ok(handle) => {
            // The thread lives as long as the process: it is not joined, only detached.
            drop(handle);
            // The first line about the server is printed after this: a signal that arrives once the user
            // reads that it runs must not be missed.
            let _ = installed.recv(); // a thread that gave up above dropped its end, and warned
        }
        Err(error) => output::note(&format!("warning: Ctrl-C will not stop DayZDiag: {error}")),
    }
}

/// Installs the signal handlers, tells [`watch_for_signals`] that they are in place and waits for a signal.
///
/// Returns the exit code `128 + <signal>`, or `None` when no handler can be installed; that is a warning.
async fn interrupted(ready: std::sync::mpsc::Sender<()>) -> Option<i32> {
    let mut signals = match Interrupt::new() {
        Ok(signals) => signals,
        Err(error) => {
            output::note(&format!("warning: Ctrl-C will not stop DayZDiag: {error}"));
            return None;
        }
    };
    let _ = ready.send(()); // the caller is gone only when the process ends anyway
    Some(signals.wait().await)
}

/// The signals that end a run early: `Ctrl-C` (`SIGINT`), `SIGTERM` (a service stopping the program) and
/// `SIGHUP` (a closed terminal).
#[cfg(unix)]
struct Interrupt {
    /// `SIGINT`, from `Ctrl-C`.
    ctrl_c: tokio::signal::unix::Signal,
    /// `SIGTERM`.
    terminate: tokio::signal::unix::Signal,
    /// `SIGHUP`.
    hangup: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl Interrupt {
    /// Installs the three handlers.
    ///
    /// # Errors
    ///
    /// The system's error when a handler cannot be installed.
    fn new() -> std::io::Result<Interrupt> {
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Interrupt {
            ctrl_c: signal(SignalKind::interrupt())?,
            terminate: signal(SignalKind::terminate())?,
            hangup: signal(SignalKind::hangup())?,
        })
    }

    /// Waits for the first of them, as the shell expects it: `128 + <signal number>`.
    async fn wait(&mut self) -> i32 {
        tokio::select! {
            _ = self.ctrl_c.recv() => 130,
            _ = self.terminate.recv() => 143,
            _ = self.hangup.recv() => 129,
        }
    }
}

/// `Ctrl-C` on a system that has no Unix signals.
#[cfg(not(unix))]
struct Interrupt;

#[cfg(not(unix))]
impl Interrupt {
    /// Nothing to install.
    ///
    /// # Errors
    ///
    /// Never: the signature matches the Unix one.
    fn new() -> std::io::Result<Interrupt> {
        Ok(Interrupt)
    }

    /// Waits for `Ctrl-C`.
    async fn wait(&mut self) -> i32 {
        if let Err(error) = tokio::signal::ctrl_c().await {
            // A console that cannot be watched leaves nothing to wait for; the run goes on without a watcher
            // instead of ending at once.
            output::note(&format!("warning: Ctrl-C will not stop DayZDiag: {error}"));
            std::future::pending::<()>().await;
        }
        130
    }
}

/// The progress line of `naves navmesh`: `navmesh: <done>/<total> tiles`, at most once a second, and always
/// the last one.
struct Tiles {
    /// When the last line was printed; `None` before the first one.
    last: Option<Instant>,
}

impl Tiles {
    /// A reporter that has not printed yet.
    fn new() -> Self {
        Self { last: None }
    }

    /// Prints `<done>/<total>`, if a second has passed since the last line or the run is finished.
    fn show(&mut self, done: usize, total: usize) {
        let due = self
            .last
            .is_none_or(|last| last.elapsed() >= NAVMESH_PROGRESS);
        if !due && done < total {
            return;
        }
        output::note(&format!("navmesh: {done}/{total} tiles"));
        self.last = Some(Instant::now());
    }
}

#[expect(
    clippy::option_option,
    reason = "absent, bare `--attach`, or `--attach ENDPOINT`"
)]
fn run_mcp(dir: Option<&Path>, attach: Option<Option<&str>>, project: Option<&Path>) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    match (dir, attach) {
        (Some(dir), None) => {
            // Fail early and clearly if the folder is not a project; then serve until the client leaves.
            Project::load(dir)?;
            runtime.block_on(crate::mcp::serve(dir))
        }
        (None, Some(Some(_))) if project.is_some() => {
            anyhow::bail!("--project goes with --attach without an endpoint")
        }
        (None, Some(endpoint)) => {
            let result = runtime.block_on(async {
                match endpoint {
                    Some(endpoint) => crate::mcp::attach(endpoint).await,
                    None => crate::mcp::attach_found(project).await,
                }
            });
            // A read of standard input may still be blocked; do not wait for it.
            runtime.shutdown_background();
            result
        }
        _ => anyhow::bail!("give a project folder, or --attach to use a running editor"),
    }
}

/// `naves fetch`: fetches every input the project is missing, and leaves the kinds that have a file on disk alone.
///
/// A listed file that is gone is named; when its kind is fetched anyway, the file that fetch writes takes its place
/// and the gone entry comes off the list. A kind whose fetch fails keeps its list as it was. One kind that fails
/// does not stop the others, and the run ends with an error when a kind failed. The real weather of the place is
/// fetched after the kinds when the project has no `[weather.real]` yet.
fn fetch_project(dir: &Path) -> Result<()> {
    // the imagery source a run falls back on is looked up in the user's catalogue, as `imagery fetch` does
    let catalog = user_catalog_path();
    let key = api_key()?;
    let endpoints = Endpoints {
        imagery_catalog: catalog.as_deref(),
        weather_base: archive_base(key.as_deref()),
        weather_key: key.as_deref(),
        ..Endpoints::default()
    };
    let tiles = RealTiles::new(endpoints.dem);
    output::note(
        "Elevation from Mapterhorn (https://mapterhorn.com); land cover from ESA WorldCover \
         (https://esa-worldcover.org/), CC BY 4.0; tree cover from the Copernicus Land Monitoring \
         Service (https://land.copernicus.eu/), in Europe, and from Hansen Global Forest Change \
         (https://glad.earthengine.app/view/global-forest-change), CC BY 4.0; OpenStreetMap from the Overpass API \
         (https://overpass-api.de/), © OpenStreetMap contributors, ODbL 1.0; imagery from Sentinel-2, \
         Copernicus Sentinel data; weather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0",
    );
    let report = fetch_missing(
        dir,
        &endpoints,
        current_year(),
        &tiles,
        &RealHttp::new(),
        &|line| {
            output::note(line);
        },
    )?;
    for kind in &report.kinds {
        for file in &kind.added {
            output::result(&format!("{}: added {}", kind.kind.name(), file.display()));
        }
        if let Some(line) = kind.replaced_line() {
            output::result(&line);
        }
        for line in kind.gone_lines() {
            output::result(&line);
        }
        if let Some(error) = &kind.failed {
            output::note(&format!("{}: failed: {error}", kind.kind.name()));
        }
        if let Some(line) = kind.state_line() {
            output::note(&line);
        }
    }
    match &report.weather {
        Some(Ok(height)) => output::result(&weather_written(*height)),
        Some(Err(error)) => output::note(&format!("weather: failed: {error}")),
        None => output::note("weather: left alone ([weather.real] is there)"),
    }
    let mut failed: Vec<&str> = report.failures().map(|kind| kind.kind.name()).collect();
    if report.weather.as_ref().is_some_and(Result::is_err) {
        failed.push("weather");
    }
    if !failed.is_empty() {
        bail!("the fetch failed for: {}", failed.join(", "));
    }
    output::result(closing_line(&report));
    Ok(())
}

/// The last line of a `naves fetch` in which nothing failed.
fn closing_line(report: &FetchReport) -> &'static str {
    let tree_cover_added = report
        .kinds
        .iter()
        .any(|kind| kind.kind == Kind::TreeCover && !kind.added.is_empty());
    if report.nothing_to_fetch() {
        "Every input of the project is there; nothing to fetch."
    } else if report.kinds.iter().any(KindOutcome::nothing_measured) {
        "No tree cover is measured here; every other input is there, and `naves build` uses them."
    } else if tree_cover_added {
        "The project has every input now; `naves build` uses them. The tree cover is for the forests."
    } else {
        "The project has every input now; `naves build` uses them."
    }
}

/// The Open-Meteo API key from [`API_KEY_ENV`], or [`None`] when the variable is unset, empty or blank.
///
/// The key is read here and nowhere else, and it is never printed. A value with a character outside letters, digits,
/// `_` and `-` is refused before it can break the query it would be put into.
///
/// # Errors
///
/// An error that names the variable when its value holds such a character; the value itself is not in it.
pub(crate) fn api_key() -> Result<Option<String>> {
    let Ok(value) = std::env::var(API_KEY_ENV) else {
        // unset, or not valid Unicode: there is no key a request could carry
        return Ok(None);
    };
    let key = value.trim();
    if key.is_empty() {
        return Ok(None);
    }
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
    if !key.bytes().all(allowed) {
        bail!("{API_KEY_ENV} may hold letters, digits, `_` and `-` only; its value is not used");
    }
    Ok(Some(key.to_string()))
}

/// How many seconds a day has, for [`current_year`].
const SECONDS_PER_DAY: u64 = 86_400;

/// The current year, in UTC, for the Copernicus notice of a fetched weather table.
pub(crate) fn current_year() -> u16 {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / SECONDS_PER_DAY);
    year_of_day(i64::try_from(days).unwrap_or(0))
}

/// The civil year `days` days after 1970-01-01: H. Hinnant's `civil_from_days`, the year only. A year before year 0
/// does not fit a `u16` and gives 0.
fn year_of_day(days: i64) -> u16 {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    // the months of the shifted year start in March
    let march_month = (5 * day_of_year + 2) / 153;
    let january_is_next = i64::from(march_month >= 10);
    u16::try_from(year_of_era + era * 400 + january_is_next).unwrap_or(0)
}

/// What a run says about the real weather table it wrote:
/// `weather: [weather.real] written (reference height 523 m)`.
pub(crate) fn weather_written(height_m: f64) -> String {
    format!("weather: [weather.real] written (reference height {height_m:.0} m)")
}

/// `naves weather fetch`: fetches the real monthly weather of the project's place into `[weather.real]`.
fn weather_fetch(dir: &Path) -> Result<()> {
    let key = api_key()?;
    output::note(
        "Weather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0; the free API is for \
         non-commercial use only",
    );
    let real = fetch_weather(
        dir,
        archive_base(key.as_deref()),
        key.as_deref(),
        current_year(),
        &RealHttp::new(),
        &|line| output::note(line),
    )?;
    output::result(&weather_written(real.ref_elevation_m));
    output::result("naves.toml has the table; `naves build` uses it.");
    Ok(())
}

/// `naves osm fetch`: downloads the OpenStreetMap data of the project's area, lists it and imports it.
fn osm_fetch(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    output::note(
        "OpenStreetMap data © OpenStreetMap contributors, ODbL 1.0; asked for at the Overpass API \
         (https://overpass-api.de/)",
    );
    let file = fetch_osm(dir, &project, OVERPASS_ENDPOINT, &output::note)?;
    output::result(&format!("Added {}.", file.display()));
    output::result(&format!(
        "The project's copy {COPY_PBF} holds the data; `naves build` uses it."
    ));
    Ok(())
}

/// `naves osm import`: imports the OpenStreetMap extracts of the project into its own copy.
fn osm_import(dir: &Path, refresh: bool) -> Result<()> {
    let project = Project::load(dir)?;
    let report = import_with(dir, &project, refresh, &output::note)?;
    output::result(&describe_import(&report.outcome));
    for warning in &report.warnings {
        output::note(&format!("Warning: {warning}"));
    }
    Ok(())
}

/// The message of `naves osm import` for what an import did (the warnings are separate).
pub(crate) fn describe_import(outcome: &ImportOutcome) -> String {
    match outcome {
        ImportOutcome::Created(added) => format!(
            "Imported {} nodes, {} ways, {} relations into {COPY_PBF}.",
            added.nodes, added.ways, added.relations
        ),
        ImportOutcome::Extended(added) => format!(
            "Added {} nodes, {} ways, {} relations to {COPY_PBF}.",
            added.nodes, added.ways, added.relations
        ),
        ImportOutcome::UpToDate => "The copy already covers the map; nothing to do.".to_string(),
        ImportOutcome::Refreshed {
            added,
            changed_edits,
        } => {
            let mut lines = vec![format!(
                "Refreshed: {} nodes, {} ways, {} relations in {COPY_PBF}.",
                added.nodes, added.ways, added.relations
            )];
            if !changed_edits.is_empty() {
                lines.push(format!(
                    "These edits still apply, but their OpenStreetMap original changed (a way's tags or nodes, or a moved node's position) and they may no longer match it: {}.",
                    changed_edits.join(", ")
                ));
            }
            lines.join("\n")
        }
    }
}

/// `naves imagery list`: the sources that have imagery for the area of the project.
fn imagery_list(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    let window = MapGeo::new(&project)?.window(0.0)?;
    let sources = catalog(user_catalog_path().as_deref())?;
    let options = options_for(&sources, window);
    output::result(&format_options(&project, window, &options));
    Ok(())
}

/// The table of `naves imagery list`.
fn format_options(project: &Project, window: GeoWindow, options: &[ImageryOption]) -> String {
    let mut text = format!(
        "Imagery for {} ({:.2}..{:.2} E, {:.2}..{:.2} N)\n\n",
        project.name, window.west, window.east, window.south, window.north
    );
    let rows: Vec<[String; 5]> = options
        .iter()
        .map(|o| {
            let covers = if o.coverage_share >= WHOLE_MAP {
                "whole map".to_string()
            } else {
                format!("part (~{:.0}%)", o.coverage_share * 100.0)
            };
            let pixel = if o.source.native_m >= 1.0 {
                format!("{:.0} m", o.source.native_m)
            } else {
                format!("{} m", o.source.native_m)
            };
            let licence = if o.source.non_commercial {
                format!("{}  NON-COMMERCIAL", o.source.licence)
            } else {
                o.source.licence.clone()
            };
            [
                o.source.id.clone(),
                covers,
                pixel,
                licence,
                o.source.note.clone(),
            ]
        })
        .collect();
    let header = ["ID", "COVERS", "PIXEL", "LICENCE", "NOTES"].map(str::to_string);
    let widths: Vec<usize> = (0..5)
        .map(|c| {
            std::iter::once(&header)
                .chain(&rows)
                .map(|r| r.get(c).map_or(0, |cell| cell.chars().count()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    for row in std::iter::once(&header).chain(&rows) {
        let line: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        text.push_str(line.join("  ").trim_end());
        text.push('\n');
    }
    if rows.is_empty() {
        text.push_str("(no source has imagery for this area)\n");
    }
    text.push_str(
        "\nFetch with: naves imagery fetch <ID> [DIR]\n\
         Several can be combined: Náves evens out their colours and uses the sharpest where they overlap.\n\
         Or use your own files: see the manual, \"Imagery\".",
    );
    text
}

/// `naves dem fetch`: downloads a height model for the project and lists it first in `sources.dem`.
fn dem_fetch(dir: &Path, request: &DemFetchRequest) -> Result<()> {
    let tiles = RealTiles::new(&MAPTERHORN);
    output::note(
        "Elevation from Mapterhorn (https://mapterhorn.com); source list and licences: https://mapterhorn.com/attribution",
    );
    output::note(&describe_dem_fetch(dir, &MAPTERHORN, request, &tiles)?);
    output::note(
        "Other elevation sources exist (national portals, Sonny's 20 m, FABDEM if non-commercial); none is implemented. Terrarium XYZ sources slot into dem_fetch.rs, other formats need their own fetcher.",
    );
    let files = fetch_dem(dir, &MAPTERHORN, request, &tiles, &|line| {
        output::note(line);
    })?;
    for file in &files {
        output::result(&format!("Added {}", file.display()));
    }
    output::result("naves.toml lists the files; `naves build` uses them.");
    Ok(())
}

/// `naves landcover fetch`: downloads the `WorldCover` tiles of the project and lists them in `sources.land_cover`.
fn landcover_fetch(dir: &Path) -> Result<()> {
    let project = Project::load(dir)?;
    output::note(
        "Land cover from ESA WorldCover (https://esa-worldcover.org/), CC BY 4.0; each tile is 10 m ground classes",
    );
    let files = fetch_landcover(dir, &project, WORLDCOVER_BASE, &|line| {
        output::note(line);
    })?;
    for file in &files {
        output::result(&format!("Added {}", file.display()));
    }
    output::result("naves.toml lists the files; `naves build` uses them.");
    Ok(())
}

/// `naves treecover fetch`: downloads the tree cover of the project and lists it in `sources.tree_cover`.
fn treecover_fetch(dir: &Path, source: Option<TreecoverSource>, refresh: bool) -> Result<()> {
    let project = Project::load(dir)?;
    let source = source.map(|source| match source {
        TreecoverSource::Eu => Source::Eu,
        TreecoverSource::Hansen => Source::Hansen,
    });
    if source != Some(Source::Hansen) {
        output::note(
            "Tree cover in Europe from the Copernicus Land Monitoring Service (https://land.copernicus.eu/), Tree \
             Cover Density 2018, data policy: full, open and free access; the share of the ground under crowns at 10 m",
        );
    }
    if source != Some(Source::Eu) {
        output::note(
            "Tree cover from Hansen Global Forest Change (https://glad.earthengine.app/view/global-forest-change), \
             CC BY 4.0; the share of the ground under crowns at 30 m",
        );
    }
    let request = TreeCoverRequest { source, refresh };
    let files = fetch_treecover(
        dir,
        &project,
        &TreecoverEndpoints::default(),
        &request,
        &|line| {
            output::note(line);
        },
    )?;
    for file in &files {
        output::result(&format!("Tree cover in {}", file.display()));
    }
    if !files.is_empty() {
        output::result("naves.toml lists the files for the forests.");
    }
    Ok(())
}

/// `naves imagery fetch`: downloads imagery for the project and lists it in `naves.toml`.
fn imagery_fetch(dir: &Path, id: &str, request: &FetchRequest) -> Result<()> {
    let project = Project::load(dir)?;
    let sources = catalog(user_catalog_path().as_deref())?;
    let source = find_source(&sources, id)?;
    // what it is and what it allows, before anything is downloaded
    output::note(&format!("{}: {}", source.name, source.licence));
    if source.non_commercial {
        output::note(
            "NON-COMMERCIAL: this source does not allow commercial use, and the finished map will say so.",
        );
    }
    output::note(&describe_fetch(&project, source)?);
    let files = fetch(dir, source, request, &RealHttp::new(), &|line| {
        output::note(line);
    })?;
    for file in &files {
        output::result(&format!("Added {} ({})", file.path.display(), file.licence));
    }
    output::result("naves.toml lists the files; `naves build` uses them.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use naves_export::fetch_missing::{FetchReport, Kind, KindOutcome};

    use super::{closing_line, year_of_day};

    /// A run that asked for the tree cover and for nothing else, and got `added`.
    fn tree_cover_run(added: &[&str]) -> FetchReport {
        FetchReport {
            kinds: vec![KindOutcome {
                kind: Kind::TreeCover,
                fetched: true,
                kept: Vec::new(),
                gone: Vec::new(),
                replaced: Vec::new(),
                added: added.iter().map(Into::into).collect(),
                failed: None,
            }],
            weather: None,
        }
    }

    #[test]
    fn the_closing_line_claims_no_input_that_was_not_measured() {
        assert_eq!(
            closing_line(&tree_cover_run(&[])),
            "No tree cover is measured here; every other input is there, and `naves build` uses them."
        );
        assert_eq!(
            closing_line(&tree_cover_run(&["treecover/a.tif"])),
            "The project has every input now; `naves build` uses them. The tree cover is for the forests."
        );
    }

    #[test]
    fn the_closing_line_names_tree_cover_only_when_it_was_fetched() {
        let mut report = tree_cover_run(&["dem/a.tif"]);
        report.kinds[0].kind = Kind::Elevation;
        assert_eq!(
            closing_line(&report),
            "The project has every input now; `naves build` uses them."
        );
    }

    #[test]
    fn year_of_day_reads_the_calendar() {
        // the epoch itself, and the last day before the year turns over
        assert_eq!(year_of_day(0), 1970);
        assert_eq!(year_of_day(364), 1970);
        assert_eq!(year_of_day(365), 1971);
        // a leap year: the day before and the day after the 29th of February
        assert_eq!(year_of_day(10_957), 2000, "2000-01-01");
        assert_eq!(year_of_day(11_016), 2000, "2000-02-29");
        assert_eq!(year_of_day(11_017), 2000, "2000-03-01");
        // the reference period of the weather ends with 2020
        assert_eq!(year_of_day(18_627), 2020, "2020-12-31");
        assert_eq!(year_of_day(18_628), 2021, "2021-01-01");
        // 2100 is not a leap year: the 28th of February is followed by the 1st of March
        assert_eq!(year_of_day(47_540), 2100, "2100-02-28");
        assert_eq!(year_of_day(47_541), 2100, "2100-03-01");
        assert_eq!(year_of_day(47_846), 2100, "2100-12-31");
        assert_eq!(year_of_day(47_847), 2101, "2101-01-01");
        // before the epoch the calendar goes on, and a year before year 0 has nothing a clock can give
        assert_eq!(year_of_day(-1), 1969, "1969-12-31");
        assert_eq!(year_of_day(-900_000), 0);
    }
}
