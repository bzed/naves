// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! **Get missing data**: the button at the top of the Sources section that fetches every input the project lacks
//! — elevation, land cover, tree cover, OpenStreetMap, imagery and the real weather — in the background, and
//! leaves the kinds that have a file on disk alone (tree cover: a file that covers the map).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::JoinHandle;

use eframe::egui::{self, RichText};
use naves_export::dem_fetch::{RealTiles, TileGet};
use naves_export::fetch_missing::{Endpoints, FetchReport, KindOutcome, fetch_missing};
#[cfg(test)]
use naves_export::imagery_fetch::FetchError;
use naves_export::imagery_fetch::Http;
use naves_export::landcover_fetch::WORLDCOVER_BASE;
use naves_export::osm_fetch::OVERPASS_ENDPOINT;
use naves_export::treecover_fetch::Endpoints as TreeCoverEndpoints;
use naves_export::weather_fetch::archive_base;

use super::theme::{active, on_active, problem};
use super::{Line, NavesApp};
use crate::cli::{current_year, weather_written};

/// What a run reports back.
enum MissingMsg {
    /// A line of progress.
    Progress(String),
    /// The run ended; what it did is in the report, whatever failed.
    Done(Box<FetchReport>),
    Failed(String),
}

/// The servers a run asks for the elevation, the land cover, the tree cover and OpenStreetMap: the real ones, except
/// in the tests of the editor, which must not reach the network. Imagery and weather go through `NavesApp::http`.
#[derive(Clone)]
struct Servers {
    /// The elevation tiles; [`None`] is the real source.
    tiles: Option<Arc<dyn TileGet + Send + Sync>>,
    land_cover_base: &'static str,
    tree_cover: TreeCoverEndpoints<'static>,
    overpass: &'static str,
}

impl Default for Servers {
    fn default() -> Self {
        let real = Endpoints::default();
        Self {
            tiles: None,
            land_cover_base: WORLDCOVER_BASE,
            tree_cover: real.tree_cover,
            overpass: OVERPASS_ENDPOINT,
        }
    }
}

/// A run of the button on its own thread.
struct MissingJob {
    rx: Receiver<MissingMsg>,
    handle: Option<JoinHandle<()>>,
}

impl MissingJob {
    fn start(
        dir: &Path,
        http: Arc<dyn Http + Send + Sync>,
        catalog: Option<PathBuf>,
        key: Option<String>,
        servers: Servers,
    ) -> Self {
        let (tx, rx) = channel();
        let dir = dir.to_path_buf();
        let handle = std::thread::spawn(move || {
            let progress_tx = tx.clone();
            let progress = move |line: &str| {
                // a closed channel means the window is gone; there is nobody left to tell
                progress_tx
                    .send(MissingMsg::Progress(line.to_string()))
                    .ok();
            };
            let endpoints = Endpoints {
                imagery_catalog: catalog.as_deref(),
                weather_base: archive_base(key.as_deref()),
                weather_key: key.as_deref(),
                land_cover_base: servers.land_cover_base,
                tree_cover: servers.tree_cover,
                overpass: servers.overpass,
                ..Endpoints::default()
            };
            let tiles = servers
                .tiles
                .unwrap_or_else(|| Arc::new(RealTiles::new(endpoints.dem)));
            let result = fetch_missing(
                &dir,
                &endpoints,
                current_year(),
                tiles.as_ref(),
                http.as_ref(),
                &progress,
            )
            .map_err(|error| error.to_string());
            tx.send(match result {
                Ok(report) => MissingMsg::Done(Box::new(report)),
                Err(error) => MissingMsg::Failed(error),
            })
            .ok();
        });
        Self {
            rx,
            handle: Some(handle),
        }
    }

    /// The end of the run, once there is one. A thread that died without a result is a failure.
    ///
    /// The lines of progress that came in meanwhile are put into `lines`.
    fn poll(&mut self, lines: &mut Vec<String>) -> Option<MissingMsg> {
        let msg = loop {
            match self.rx.try_recv() {
                Ok(MissingMsg::Progress(line)) => lines.push(line),
                Ok(msg) => break msg,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    break MissingMsg::Failed("The fetch ended without a result".to_string());
                }
            }
        };
        if let Some(handle) = self.handle.take() {
            handle.join().ok(); // the thread has sent its last message; a panic was reported as Disconnected
        }
        Some(msg)
    }
}

/// What the GUI holds about the run of "Get missing data".
#[derive(Default)]
pub(super) struct MissingInputsState {
    /// The run that works in the background.
    job: Option<MissingJob>,
    /// What the last run said (true: it failed), for the line under the button.
    pub(super) status: Option<(bool, String)>,
    /// Where a run fetches from.
    servers: Servers,
}

/// Elevation tiles of a test: there is no such server.
#[cfg(test)]
struct NoTiles;

#[cfg(test)]
impl TileGet for NoTiles {
    fn tile(&self, _z: u8, _x: u32, _y: u32) -> Result<Option<Vec<u8>>, FetchError> {
        Err(FetchError::Other(
            "no elevation server in this test".to_string(),
        ))
    }
}

impl NavesApp {
    /// The same editor, with servers for "Get missing data" that nothing listens at (for tests).
    #[cfg(test)]
    pub fn with_offline_servers(mut self) -> Self {
        const NOWHERE: &str = "http://127.0.0.1:1";
        self.missing.servers = Servers {
            tiles: Some(Arc::new(NoTiles)),
            land_cover_base: NOWHERE,
            tree_cover: TreeCoverEndpoints {
                eu: NOWHERE,
                hansen: NOWHERE,
            },
            overpass: NOWHERE,
        };
        self
    }

    /// Whether "Get missing data" works in the background.
    pub fn get_missing_running(&self) -> bool {
        self.missing.job.is_some()
    }

    /// Fetches every input the project lacks, in the background: elevation, land cover, tree cover, the
    /// OpenStreetMap data and imagery. A kind that has a file on disk is left alone (tree cover: one that covers
    /// the map); a kind that fails is reported and the others are fetched anyway.
    ///
    /// # Errors
    ///
    /// The reason, in words: an import, a fetch or a build already runs, or the project has unsaved errors.
    pub fn start_get_missing_data(&mut self) -> Result<(), String> {
        if self.missing.job.is_some() {
            return Err("A fetch of the missing data is already running".to_string());
        }
        if self.osm.job.is_some() {
            return Err("An import is running; wait for it to end".to_string());
        }
        if self.fetch.is_some() {
            return Err("An imagery fetch is running; wait for it to end".to_string());
        }
        if self.building() {
            return Err("A build is running; wait for it to end".to_string());
        }
        if let Some(error) = &self.form.error {
            return Err(error.clone());
        }
        // the key is read and checked here, where the user gets to see why it is refused
        let key = crate::cli::api_key().map_err(|error| error.to_string())?;
        self.missing.status = None;
        self.log.push(Line::Info(
            "Fetching the inputs the project is missing".to_string(),
        ));
        self.missing.job = Some(MissingJob::start(
            self.form.dir(),
            Arc::clone(&self.http),
            self.user_catalog.clone(),
            key,
            self.missing.servers.clone(),
        ));
        Ok(())
    }

    /// Takes in the end of the run: the log says for every kind what became of it, and the project is read again
    /// when the run added a file.
    pub(super) fn poll_get_missing(&mut self) {
        let mut lines = Vec::new();
        let msg = self
            .missing
            .job
            .as_mut()
            .and_then(|job| job.poll(&mut lines));
        self.log.extend(lines.into_iter().map(Line::Info));
        let Some(msg) = msg else {
            return;
        };
        self.missing.job = None;
        let failed = match msg {
            MissingMsg::Progress(_) => return, // `poll` takes these in itself
            MissingMsg::Failed(error) => {
                self.log.push(Line::Error(error.clone()));
                self.missing.status = Some((true, error));
                return;
            }
            MissingMsg::Done(report) => {
                for outcome in &report.kinds {
                    for file in &outcome.added {
                        self.log.push(Line::Result(format!(
                            "{}: added {}",
                            outcome.kind.name(),
                            file.display()
                        )));
                    }
                    if let Some(line) = outcome.replaced_line() {
                        self.log.push(Line::Result(line));
                    }
                    for line in outcome.gone_lines() {
                        self.log.push(Line::Warning(line));
                    }
                    if let Some(error) = &outcome.failed {
                        self.log
                            .push(Line::Error(format!("{}: {error}", outcome.kind.name())));
                    }
                    if let Some(line) = outcome.state_line() {
                        self.log.push(Line::Info(line));
                    }
                }
                match &report.weather {
                    Some(Ok(height)) => self.log.push(Line::Result(weather_written(*height))),
                    Some(Err(error)) => self.log.push(Line::Error(format!("weather: {error}"))),
                    None => self.log.push(Line::Info(
                        "weather: left alone ([weather.real] is there)".to_string(),
                    )),
                }
                let status = summary(&report);
                // a weather table is not a file: no listed source changed, and the map is drawn without it
                let table_written = report.weather.as_ref().is_some_and(Result::is_ok);
                if report.added() > 0 || report.replaced() > 0 {
                    // the project file lists other sources now, and the map is made from them
                    self.reload_project_form();
                    self.reload_heightmap();
                } else if table_written {
                    // the project file holds [weather.real] now; a form that was read before the run would save the
                    // project without it at the next change to the settings
                    self.reload_project_form();
                }
                status
            }
        };
        self.missing.status = Some(failed);
    }

    /// The button at the top of the Sources section, with what the last run said below it.
    pub(super) fn missing_inputs_ui(&mut self, ui: &mut egui::Ui) {
        let running = self.get_missing_running();
        let idle =
            !running && !self.building() && !self.osm_import_running() && self.fetch.is_none();
        let mut start = false;
        ui.horizontal(|ui| {
            let button =
                egui::Button::new(RichText::new("Get missing data").color(on_active(ui.visuals())))
                    .fill(active(ui.visuals()));
            if ui.add_enabled(idle, button).clicked() {
                start = true;
            }
            if running {
                ui.spinner();
                ui.label("Fetching: see the log");
            }
        });
        if start && let Err(error) = self.start_get_missing_data() {
            self.missing.status = Some((true, error));
        }
        match &self.missing.status {
            Some((true, text)) => {
                ui.colored_label(problem(ui.visuals()), format!("▲ {text}"));
            }
            Some((false, text)) => {
                ui.label(RichText::new(text).small());
            }
            None => {}
        }
    }
}

/// What the last run said in one line, and whether it failed.
fn summary(report: &FetchReport) -> (bool, String) {
    let mut failed: Vec<&str> = report
        .failures()
        .map(|outcome| outcome.kind.name())
        .collect();
    if report.weather.as_ref().is_some_and(Result::is_err) {
        failed.push("weather");
    }
    let gone: usize = report.kinds.iter().map(|outcome| outcome.gone.len()).sum();
    let mut text = if failed.is_empty() {
        let weather = if report.weather.is_some() {
            ", the real weather written"
        } else {
            ""
        };
        if report.nothing_to_fetch() {
            "Every input is there; nothing to fetch.".to_string()
        } else if report.kinds.iter().any(KindOutcome::nothing_measured) {
            format!(
                "No tree cover is measured here; every other input is there ({} added{weather}).",
                report.added()
            )
        } else {
            format!(
                "The project has every input now ({} added{weather}).",
                report.added()
            )
        }
    } else {
        format!("Could not fetch: {}. See the log.", failed.join(", "))
    };
    if gone > 0 {
        text = format!("{text} {gone} listed file(s) are missing; see the log.");
    }
    (!failed.is_empty(), text)
}

#[cfg(test)]
mod tests {
    use naves_export::fetch_missing::{FetchReport, Kind, KindOutcome};

    use super::summary;

    #[test]
    fn the_summary_says_when_no_tree_cover_is_measured() {
        let report = FetchReport {
            kinds: vec![KindOutcome {
                kind: Kind::TreeCover,
                fetched: true,
                kept: Vec::new(),
                gone: Vec::new(),
                replaced: Vec::new(),
                added: Vec::new(),
                failed: None,
            }],
            weather: None,
        };
        assert_eq!(
            summary(&report),
            (
                false,
                "No tree cover is measured here; every other input is there (0 added).".to_string()
            )
        );
    }
}
