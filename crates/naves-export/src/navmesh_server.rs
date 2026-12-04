// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Running `DayZDiag` as the navmesh data server of a project, and stopping it again.
//!
//! `DayZDiag_x64.exe` serves the navigation geometry of a loaded world over TCP when it is started with
//! `-startNavmeshDataServer`; [`generate_navmesh`](crate::navmesh::generate_navmesh) fetches the tiles
//! from it. The recipe is in `docs/formats/navmesh-data-server.md`.
//!
//! Everything the run needs lives in a sandbox: the server config, a copy of the mission with an empty
//! `init.c`, the profile folder and a private Wine prefix (`STEAM_COMPAT_DATA_PATH`), never the game's
//! own `compatdata/221100`. The one thing written into the DayZ install is the mod symlink
//! `<install>/@naves_<world>`, because the game resolves `-mod=` relative to its install; it is removed
//! on [`DataServer::stop`], on drop and by [`Stopper::stop`], and only if it still points at this project's
//! mod.
//!
//! Only Linux starts the server (Proton). On Windows, point `--server` at a `DayZDiag` the user started.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use dayzmake_core::navmesh::client::Host;
use dayzmake_core::navmesh::wire::DEFAULT_PORT;
use wait_timeout::ChildExt;

use crate::bridge;
use crate::navmesh::{NavmeshError, check_world};
use crate::tools::{BinarizeBridge, Tools};

/// The TCP port `DayZDiag`'s navmesh data server listens on.
pub const DATA_PORT: u16 = DEFAULT_PORT;

/// The first value tried for DayZ's `-port=`.
const GAME_PORT_FIRST: u16 = 2402;
/// How many game ports are tried, [`GAME_PORT_STEP`] apart (2402, 2412, … 2492).
const GAME_PORT_TRIES: u16 = 10;
/// Distance between two game port candidates: DayZ uses the port and the two after it.
const GAME_PORT_STEP: u16 = 10;
/// How many ports from the game port on the server binds.
const GAME_PORT_SPAN: u16 = 3;

/// Steam app id of the DayZ client (`SteamGameId`, `STEAM_COMPAT_APP_ID`).
const APP_ID: &str = "221100";

/// How long the server may take to stop after `wineserver -k`.
const STOP_WAIT: Duration = Duration::from_secs(30);

/// How much of the end of a log an error message quotes, and how many of its lines.
const LOG_TAIL_BYTES: u64 = 64 << 10;
const LOG_TAIL_LINES: usize = 20;

/// The `init.c` of the server's mission: the server needs no game mode, only the world.
const MISSION_INIT_C: &str = "void main()\n{\n}\n";

/// Options of the [`DataServer`].
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// The TCP port the navmesh data server serves on ([`DATA_PORT`] by default).
    pub data_port: u16,
    /// How long [`DataServer::wait_ready`] waits for the data server to answer.
    pub start_timeout: Duration,
    /// How long it waits between two probes.
    pub poll: Duration,
    /// How many probes in a row, [`ServerOptions::poll`] apart, must succeed before the data server is used.
    ///
    /// A margin for a world that is still loading; zero counts as one. (A refused connect right after a finished
    /// one is retried by dayzmake-core, see `docs/formats/navmesh-data-server.md`.)
    pub stable: u32,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            data_port: DATA_PORT,
            start_timeout: Duration::from_mins(5),
            poll: Duration::from_secs(2),
            stable: 3,
        }
    }
}

/// A running `DayZDiag` navmesh data server with its sandbox and the mod link it placed.
#[derive(Debug)]
pub struct DataServer {
    /// The Proton child; `None` once it exited or was reaped.
    child: Option<Child>,
    /// The sandbox, deleted on stop unless [`DataServer::keep_sandbox`] was called.
    sandbox: Option<Sandbox>,
    /// The sandbox path, which outlives the `TempDir` here.
    root: PathBuf,
    /// The mod link in the DayZ install; its `Drop` removes it again.
    link: ModLink,
    /// The data server address.
    host: Host,
    /// The bridge, for its `wineserver`.
    bridge: BinarizeBridge,
    /// The private Wine prefix (the sandbox's `prefix`).
    wine_prefix: PathBuf,
    /// The log of the Proton child, filled with `DayZDiag`'s console output.
    log: PathBuf,
    /// The start timeout of [`DataServer::wait_ready`].
    start_timeout: Duration,
    /// The probe interval of [`DataServer::wait_ready`].
    poll: Duration,
    /// How many probes in a row [`DataServer::wait_ready`] wants.
    stable: u32,
    /// Whether the server was already shut down, so that `Drop` does not repeat it.
    done: bool,
}

impl DataServer {
    /// Starts `DayZDiag` as the navmesh data server of `project_dir`'s world `world`.
    ///
    /// Everything that can be checked is checked before anything is created: the build output, the
    /// program, the data port and a game port for `-port=`. A failure leaves no sandbox and no link
    /// behind; a failure after the spawn is reported by [`DataServer::wait_ready`], and the caller stops
    /// the server with [`DataServer::stop`] (or drops it) to clean up.
    ///
    /// # Errors
    ///
    /// [`NavmeshError::Start`] with a message that names what to do: run `naves build` first, the path of
    /// a missing `DayZDiag_x64.exe`, a data port already in use (a game is running), no free game port, an
    /// entry in the DayZ install that must not be replaced, or a program that cannot be started. A world
    /// name that is not a plain identifier is refused by [`NavmeshError::Generate`], like everywhere else.
    pub fn start(
        tools: &Tools,
        project_dir: &Path,
        world: &str,
        opts: &ServerOptions,
    ) -> Result<DataServer, NavmeshError> {
        if cfg!(windows) {
            return Err(NavmeshError::Start(
                "naves navmesh starts DayZDiag on Linux only; use --server".to_string(),
            ));
        }
        check_world(world)?;
        let (mod_dir, mission) = check_build(project_dir, world)?;
        let dayz = &tools.binarize.dayz;
        check_program(dayz)?;
        check_data_port(opts.data_port)?;
        let game_port = free_game_port().ok_or_else(|| {
            NavmeshError::Start(format!(
                "no free game port left: {} to {} (and the two after each) are all taken; is DayZ already running?",
                GAME_PORT_FIRST,
                GAME_PORT_FIRST + (GAME_PORT_TRIES - 1) * GAME_PORT_STEP
            ))
        })?;

        let target = mod_dir.canonicalize().map_err(io(&mod_dir))?;
        let link = ModLink::place(&dayz.join(format!("@naves_{world}")), &target)?;
        let sandbox = Sandbox::new(&tools.binarize, world, &mission)?;
        let child = sandbox.spawn(&tools.binarize, world, game_port)?;
        let host = Host::parse(&format!("{}:{}", Ipv4Addr::LOCALHOST, opts.data_port))
            .map_err(|error| NavmeshError::Start(format!("the data server address: {error}")))?;

        Ok(DataServer {
            child: Some(child),
            root: sandbox.root.clone(),
            wine_prefix: sandbox.prefix(),
            log: sandbox.log(),
            sandbox: Some(sandbox),
            link,
            host,
            bridge: tools.binarize.clone(),
            start_timeout: opts.start_timeout,
            poll: opts.poll,
            stable: opts.stable,
            done: false,
        })
    }

    /// The address of the data server: `127.0.0.1:<data_port>`.
    #[must_use]
    pub fn host(&self) -> Host {
        self.host.clone()
    }

    /// The sandbox the run lives in (server config, mission copy, profiles, private prefix, `diag.log`).
    #[must_use]
    pub fn sandbox(&self) -> &Path {
        &self.root
    }

    /// A [`Stopper`] for this run: everything a stop needs, without the child.
    ///
    /// It holds copies, not borrows, so that another thread can end the server while the run still owns
    /// the `DataServer` (a signal handler has no way to wait for it).
    #[must_use]
    pub fn stopper(&self) -> Stopper {
        Stopper {
            bridge: self.bridge.clone(),
            wine_prefix: self.wine_prefix.clone(),
            link: self.link.path.clone(),
            target: self.link.target.clone(),
            sandbox: self.root.clone(),
        }
    }

    /// Waits until `probe` reaches the data server [`ServerOptions::stable`] times in a row.
    ///
    /// `probe` is called at most every [`ServerOptions::poll`] until it succeeds that many times in a row or
    /// [`ServerOptions::start_timeout`] is over; a failed probe starts the count again, and a server that
    /// exits on its own is reported at once.
    ///
    /// # Errors
    ///
    /// [`NavmeshError::Start`] when the server exited, or when it did not answer steadily in time; the message
    /// has the exit status or the number of answers looked for with the last probe error, the last lines of the
    /// newest RPT (or of `diag.log`) and the sandbox path. The caller stops the server afterwards; this method
    /// does not.
    pub fn wait_ready(
        &mut self,
        probe: &mut dyn FnMut(&Host) -> io::Result<()>,
    ) -> Result<(), NavmeshError> {
        let stable = self.stable.max(1);
        let started = Instant::now();
        // Answers in a row so far, and why the last probe failed: a timeout has to explain what was missing.
        let mut answered = 0_u32;
        let mut last_error: Option<io::Error> = None;
        loop {
            if let Some(status) = self.exited() {
                return Err(NavmeshError::Start(format!(
                    "DayZDiag exited ({status}) before the navmesh data server answered; {}: {}; sandbox kept at {}",
                    self.log.display(),
                    self.log_tail(),
                    self.root.display()
                )));
            }
            match probe(&self.host) {
                Ok(()) => {
                    answered += 1;
                    if answered >= stable {
                        return Ok(());
                    }
                }
                Err(error) => {
                    answered = 0;
                    last_error = Some(error);
                }
            }
            let left = self.start_timeout.saturating_sub(started.elapsed());
            if left.is_zero() {
                let missing = match &last_error {
                    Some(error) => format!("{stable} in a row, the last probe failed: {error}"),
                    None => format!("{answered} of {stable} in a row"),
                };
                return Err(NavmeshError::Start(format!(
                    "the navmesh data server at {} did not answer steadily within {} s (it needs {missing}); {}: {}; sandbox kept at {}",
                    self.host,
                    self.start_timeout.as_secs(),
                    self.log.display(),
                    self.log_tail(),
                    self.root.display()
                )));
            }
            // The product's poll interval: probes are seconds apart, so waiting is not a busy loop.
            std::thread::sleep(self.poll.min(left));
        }
    }

    /// Stops the server and removes the link and the sandbox.
    ///
    /// # Errors
    ///
    /// [`NavmeshError::Io`] when the mod link could not be removed; the process is stopped and the sandbox
    /// is gone by then.
    pub fn stop(mut self) -> Result<(), NavmeshError> {
        self.shutdown()
    }

    /// Makes [`DataServer::stop`] keep the sandbox, so that the logs of a failed run stay readable.
    ///
    /// Returns the sandbox path.
    pub fn keep_sandbox(&mut self) -> PathBuf {
        if let Some(sandbox) = self.sandbox.take() {
            let kept = sandbox.dir.keep();
            tracing::info!("navmesh: keeping the server sandbox at {}", kept.display());
        }
        self.root.clone()
    }

    /// Ends the server and cleans up; called by `stop` and `Drop`.
    fn shutdown(&mut self) -> Result<(), NavmeshError> {
        if self.done {
            return Ok(());
        }
        self.done = true;
        // The private prefix's wineserver ends DayZDiag, the Wine steam.exe and the Proton launcher;
        // the game's own prefix is never touched.
        self.bridge.stop_wineserver(&self.wine_prefix);
        self.reap();
        drop(self.sandbox.take());
        self.link.remove()
    }

    /// Kills and reaps the Proton child: the wineserver normally ended it already, but the launcher is not
    /// a Wine process and a run that had not reached `DayZDiag` yet leaves it behind.
    fn reap(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if let Ok(Some(_)) = child.try_wait() {
            // Gone with the wineserver; try_wait reaped it.
            return;
        }
        child.kill().ok();
        if matches!(child.wait_timeout(STOP_WAIT), Ok(None)) {
            // Unkillable (a stuck process in the kernel); it stays a zombie and the sandbox is gone.
            tracing::warn!("navmesh: the Proton launcher did not exit after a kill");
        }
    }

    /// The exit status of the child, if it exited.
    fn exited(&mut self) -> Option<ExitStatus> {
        let child = self.child.as_mut()?;
        if let Ok(status) = child.try_wait() {
            if status.is_some() {
                // Reaped: there is nothing left to stop.
                self.child = None;
            }
            return status;
        }
        // Only an already reaped child fails here, and then there is no status to report.
        self.child = None;
        None
    }

    /// The last lines of the newest RPT in the profile folder, or of the console log if there is none.
    fn log_tail(&self) -> String {
        let profiles = self.root.join("profiles");
        let newest = std::fs::read_dir(&profiles)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("rpt"))
            })
            .filter_map(|path| {
                let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
                Some((modified, path))
            })
            .max_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, path)| path);
        tail_lines(newest.as_deref().unwrap_or(&self.log))
    }
}

impl Drop for DataServer {
    fn drop(&mut self) {
        // Drop cannot report; `stop` returns the error of removing the link.
        if let Err(error) = self.shutdown() {
            tracing::warn!("navmesh: stopping the data server: {error}");
        }
    }
}

/// Ends a running [`DataServer`] without owning it: what a signal handler holds on to.
///
/// [`DataServer::stop`] needs the `DataServer`, which the run owns and cannot give away; a `Ctrl-C` or a
/// `SIGTERM` kills the process before `Drop` runs, and then `DayZDiag` keeps running in the private Wine
/// prefix (its port stays taken) while the mod link and the sandbox stay behind. A `Stopper` copies what a stop
/// needs, so that another thread can do it.
///
/// [`Stopper::stop`] is safe to call twice and while the `DataServer` still exists: a later
/// [`DataServer::stop`] or drop finds nothing left to do. A link that is not this project's mod is never
/// touched.
#[derive(Debug, Clone)]
pub struct Stopper {
    /// The bridge, for its `wineserver`.
    bridge: BinarizeBridge,
    /// The private Wine prefix (the sandbox's `prefix`).
    wine_prefix: PathBuf,
    /// The mod link in the DayZ install.
    link: PathBuf,
    /// The canonical target that identifies this project's mod.
    target: PathBuf,
    /// The sandbox folder.
    sandbox: PathBuf,
}

impl Stopper {
    /// Stops the server of this run and removes the mod link and the sandbox.
    ///
    /// The sandbox goes even when the run asked [`DataServer::keep_sandbox`] to keep it: an interruption
    /// leaves nothing behind. A sandbox that cannot be deleted is logged and left, because an interrupted run
    /// has nothing to report it to. Called twice, or after the run cleaned up itself, it changes nothing.
    pub fn stop(&self) {
        // The private prefix's wineserver ends DayZDiag, the Wine steam.exe and the Proton launcher.
        self.bridge.stop_wineserver(&self.wine_prefix);
        if let Err(error) = remove_link(&self.link, &self.target) {
            tracing::warn!("navmesh: removing the mod link: {error}");
        }
        match std::fs::remove_dir_all(&self.sandbox) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(
                "navmesh: removing the sandbox {}: {error}",
                self.sandbox.display()
            ),
        }
    }
}

/// The mod link in the DayZ install: `<install>/@naves_<world>` → the project's mod folder.
#[derive(Debug)]
struct ModLink {
    /// The link.
    path: PathBuf,
    /// The canonical target that identifies this project's mod.
    target: PathBuf,
}

impl ModLink {
    /// Creates, or reuses, the link for `target`.
    ///
    /// A symlink that already points at this project's mod is a leftover of an interrupted run and is
    /// kept; anything else stays untouched and is an error.
    fn place(path: &Path, target: &Path) -> Result<Self, NavmeshError> {
        let link = Self {
            path: path.to_path_buf(),
            target: target.to_path_buf(),
        };
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if link_points_at(path, target) {
                    tracing::info!("navmesh: reusing the stale link {}", path.display());
                } else {
                    return Err(NavmeshError::Start(format!(
                        "{} is a symlink to {}; move it away or point it back at {} (a link elsewhere is never replaced)",
                        path.display(),
                        std::fs::read_link(path).map_or_else(
                            |_| "an unreadable target".to_string(),
                            |p| p.display().to_string(),
                        ),
                        target.display()
                    )));
                }
            }
            // Anything that is not a symlink stays exactly as it is: the install is the user's.
            Ok(_) => {
                return Err(NavmeshError::Start(format!(
                    "{} exists and is not a symlink; move it away so that the mod can be linked there",
                    path.display()
                )));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                symlink(target, path).map_err(io(path))?;
            }
            Err(error) => return Err(io(path)(error)),
        }
        Ok(link)
    }

    /// Removes the link, if it is still ours.
    fn remove(&self) -> Result<(), NavmeshError> {
        remove_link(&self.path, &self.target)
    }
}

/// Whether `link` is a symlink that resolves to `target`.
fn link_points_at(link: &Path, target: &Path) -> bool {
    let Ok(existing) = std::fs::read_link(link) else {
        return false;
    };
    // A relative target is relative to the folder of the link, as the filesystem resolves it.
    let resolved = if existing.is_absolute() {
        existing
    } else {
        match link.parent() {
            Some(parent) => parent.join(existing),
            None => return false,
        }
    };
    match resolved.canonicalize() {
        Ok(path) => path == target,
        // A dangling link points at nothing, so not at this project's mod.
        Err(_) => false,
    }
}

/// Removes `link` if it is the symlink to `target`, and leaves everything else alone.
///
/// A link that points elsewhere, or anything that is not a symlink, is the user's: it stays. A link that is
/// already gone is no error, so that a stop after another stop is fine.
fn remove_link(link: &Path, target: &Path) -> Result<(), NavmeshError> {
    if !link_points_at(link, target) {
        return Ok(());
    }
    match std::fs::remove_file(link) {
        Ok(()) => {
            tracing::debug!("navmesh: removed the link {}", link.display());
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io(link)(error)),
    }
}

impl Drop for ModLink {
    fn drop(&mut self) {
        // Best effort: a link that stays behind is what the next run reuses.
        if let Err(error) = self.remove() {
            tracing::warn!("navmesh: removing the mod link: {error}");
        }
    }
}

/// The build of `world`: its mod folder and its mission, checked to exist.
fn check_build(project_dir: &Path, world: &str) -> Result<(PathBuf, PathBuf), NavmeshError> {
    let mod_dir = project_dir.join("build").join(format!("@naves_{world}"));
    let mission = project_dir
        .join("build/missions")
        .join(format!("dayzOffline.{world}"));
    if !mod_dir.is_dir() || !mission.is_dir() {
        return Err(NavmeshError::Start(format!(
            "no build for {world}: {} or {} is missing; run `naves build {}` first",
            mod_dir.display(),
            mission.display(),
            project_dir.display()
        )));
    }
    Ok((mod_dir, mission))
}

/// Whether the DayZ install has the program the server needs.
fn check_program(dayz: &Path) -> Result<(), NavmeshError> {
    let program = dayz.join("DayZDiag_x64.exe");
    if program.is_file() {
        return Ok(());
    }
    Err(NavmeshError::Start(format!(
        "{} not found; point DAYZ at the DayZ client install",
        program.display()
    )))
}

/// Refuses a data port that something else already holds.
fn check_data_port(port: u16) -> Result<(), NavmeshError> {
    // Bound and dropped again: the server itself binds it once it runs.
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .map(|_listener| ())
        .map_err(|_| {
            NavmeshError::Start(format!("port {port} is in use; is DayZ already running?"))
        })
}

/// The tree a run lives in: server config, mission copy, profile folder, private prefix and the console log.
#[derive(Debug)]
struct Sandbox {
    /// The sandbox folder.
    root: PathBuf,
    /// Deletes the tree on drop.
    dir: tempfile::TempDir,
    /// `-config=` for the call.
    config: String,
    /// `-mission=` for the call.
    mission: String,
    /// `-profiles=` for the call.
    profiles: String,
}

impl Sandbox {
    /// Creates the sandbox below `bridge.sandbox_base` for the mission at `mission`.
    fn new(bridge: &BinarizeBridge, world: &str, mission: &Path) -> Result<Sandbox, NavmeshError> {
        let dir = tempfile::Builder::new()
            .prefix("naves-navmesh.")
            .tempdir_in(&bridge.sandbox_base)
            .map_err(io(&bridge.sandbox_base))?;
        let root = dir.path().to_path_buf();
        for name in ["profiles", "prefix"] {
            let path = root.join(name);
            std::fs::create_dir_all(&path).map_err(io(&path))?;
        }
        let copy = root.join("mpmissions").join(format!("dayzOffline.{world}"));
        std::fs::create_dir_all(&copy).map_err(io(&copy))?;
        bridge::copy_tree(mission, &copy)
            .map_err(|error| NavmeshError::Start(format!("copying the mission: {error}")))?;
        // The data server needs the world, not the game mode of the mission.
        let init = copy.join("init.c");
        std::fs::write(&init, MISSION_INIT_C).map_err(io(&init))?;
        let config = root.join("serverDZ_navmesh.cfg");
        std::fs::write(&config, server_config(world)).map_err(io(&config))?;
        let profiles = root.join("profiles");
        Ok(Sandbox {
            config: z_path(&config)?,
            mission: z_path(&copy)?,
            profiles: z_path(&profiles)?,
            root,
            dir,
        })
    }

    /// The private Wine prefix (`STEAM_COMPAT_DATA_PATH`).
    fn prefix(&self) -> PathBuf {
        self.root.join("prefix")
    }

    /// The console log of the run.
    fn log(&self) -> PathBuf {
        self.root.join("diag.log")
    }

    /// Starts `DayZDiag` as the navmesh data server of `world` in this sandbox.
    fn spawn(
        &self,
        bridge: &BinarizeBridge,
        world: &str,
        game_port: u16,
    ) -> Result<Child, NavmeshError> {
        let log = self.log();
        let out = File::create(&log).map_err(io(&log))?;
        let err = out.try_clone().map_err(io(&log))?;
        let mut cmd = Command::new(&bridge.proton);
        cmd.arg("run")
            .arg("./DayZDiag_x64.exe")
            .arg("-server")
            .arg("-startNavmeshDataServer")
            .arg(format!("-config={}", self.config))
            .arg(format!("-mission={}", self.mission))
            .arg(format!("-profiles={}", self.profiles))
            .arg(format!("-port={game_port}"))
            .arg("-dologs")
            .arg("-adminlog")
            .arg("-nosplash")
            .arg("-nopause")
            .arg(format!("-mod=@naves_{world}"))
            .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", &bridge.steam_root)
            .env("STEAM_COMPAT_DATA_PATH", self.prefix())
            .env("STEAM_COMPAT_INSTALL_PATH", &bridge.dayz)
            .env("STEAM_COMPAT_APP_ID", APP_ID)
            .env("SteamAppId", APP_ID)
            .env("SteamGameId", APP_ID)
            .current_dir(&bridge.dayz)
            .stdin(Stdio::null())
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err));
        bridge::spawn_retrying_busy(&mut cmd).map_err(|error| {
            NavmeshError::Start(format!("cannot start {}: {error}", bridge.proton.display()))
        })
    }
}

/// The server config of a run, with `__WORLD__` in place of the mission template.
///
/// These are exactly the keys `DayZDiag` needs; a minimal config with `maxPlayers = 1` makes it log
/// `[Server] :: termination in: 10` and quit after ten seconds (verified 2026-12-04, see
/// `docs/formats/navmesh-data-server.md`).
const SERVER_CONFIG: &str = r#"hostname = "naves navmesh";
password = "";
passwordAdmin = "";
maxPlayers = 10;
verifySignatures = 0;
forceSameBuild = 0;
BattlEye = 0;
disableVoN = 1;
instanceId = 1;
storageAutoFix = 1;
class Missions
{
    class DayZ
    {
        template="__WORLD__";
    };
};
"#;

/// The server config of `world`.
fn server_config(world: &str) -> String {
    SERVER_CONFIG.replace("__WORLD__", &format!("dayzOffline.{world}"))
}

/// The first game port whose three ports are free on `127.0.0.1`, for DayZ's `-port=`.
fn free_game_port() -> Option<u16> {
    (0..GAME_PORT_TRIES)
        .map(|step| GAME_PORT_FIRST + step * GAME_PORT_STEP)
        .find(|port| (0..GAME_PORT_SPAN).all(|offset| ports_free(port + offset)))
}

/// Whether TCP and UDP port `port` can be bound on `127.0.0.1`.
fn ports_free(port: u16) -> bool {
    let address = (Ipv4Addr::LOCALHOST, port);
    // Both sockets are dropped again: this is a probe, the server binds them later.
    TcpListener::bind(address).is_ok() && UdpSocket::bind(address).is_ok()
}

/// `path` as a Wine `Z:` path: `Z:\` plus the absolute path with backslashes.
///
/// The forward resolution assumes the default `Z:` → `/` mapping. Only characters that cannot change the
/// meaning of a Windows command line are allowed: a space or a quote would end or split an argument, and
/// `..` would leave the sandbox.
fn z_path(path: &Path) -> Result<String, NavmeshError> {
    let text = path.to_str().unwrap_or_default();
    let plain = !text.is_empty()
        && path.is_absolute()
        && !text
            .split('/')
            .any(|segment| segment == ".." || segment == ".")
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'));
    if !plain {
        return Err(NavmeshError::Start(format!(
            "{} cannot be put on a Windows command line: use a path of letters, digits, `_`, `-`, `.` and `/`, without spaces",
            path.display()
        )));
    }
    Ok(format!("Z:{}", text.replace('/', "\\")))
}

/// The last [`LOG_TAIL_LINES`] lines of `path`, at most [`LOG_TAIL_BYTES`] of it; empty if unreadable.
fn tail_lines(path: &Path) -> String {
    // A missing log is not what the error message is about; the caller names the path anyway.
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let length = file.metadata().map_or(0, |meta| meta.len());
    if file
        .seek(SeekFrom::Start(length.saturating_sub(LOG_TAIL_BYTES)))
        .is_err()
    {
        return String::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    // The end of a log can start inside a multi-byte character; the lines below it are still readable.
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.len().saturating_sub(LOG_TAIL_LINES);
    lines.get(from..).unwrap_or_default().join("\n")
}

/// `io` as a [`NavmeshError::Io`] of `path`.
fn io(path: &Path) -> impl FnOnce(io::Error) -> NavmeshError + '_ {
    move |source| NavmeshError::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_target: &Path, _link: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "the mod link needs a Unix system",
    ))
}
