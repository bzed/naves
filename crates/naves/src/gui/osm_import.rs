// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! "Import OSM data" and "Fetch OSM data": the project's own copy of the OpenStreetMap data, made in the background
//! from the settings panel (or from the build panel, when a build says the copy is missing), from an extract of the
//! project, or downloaded from the Overpass API when the project has no extract of its own.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::JoinHandle;

use eframe::egui::{self, RichText};
use naves_core::project::Project;
use naves_export::osm_fetch::{OVERPASS_ENDPOINT, fetch_osm};
use naves_export::osm_import::{ImportOutcome, ImportReport, import_with};

use super::theme::{active, on_active, problem};
use super::{Line, NavesApp};
use crate::mcp::editor::ImportReply;

/// What a job of this module does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsmJobKind {
    /// Read the extracts listed in `sources.osm` into the project's copy; `refresh` replaces the copy.
    Import {
        /// Read the extracts again and replace the copy.
        refresh: bool,
    },
    /// Download the OpenStreetMap data of the map's area from the Overpass API and import it.
    Fetch,
}

/// What an import or a fetch reports back.
enum ImportMsg {
    /// A line of progress.
    Progress(String),
    Done(ImportReport),
    /// The extract was fetched, listed and imported as `path` (the file, relative to the project).
    Fetched(PathBuf),
    Failed(String),
}

/// An import or a fetch running on its own thread.
pub struct OsmImportJob {
    rx: Receiver<ImportMsg>,
    handle: Option<JoinHandle<()>>,
}

impl OsmImportJob {
    fn start(dir: &Path, kind: OsmJobKind, overpass: Option<&str>) -> Self {
        let (tx, rx) = channel();
        let dir = dir.to_path_buf();
        let overpass = overpass.unwrap_or(OVERPASS_ENDPOINT).to_string();
        let handle = std::thread::spawn(move || {
            let progress_tx = tx.clone();
            let progress = move |line: &str| {
                // a closed channel means the window is gone; there is nobody left to tell
                progress_tx.send(ImportMsg::Progress(line.to_string())).ok();
            };
            let result = Project::load(&dir)
                .map_err(|e| e.to_string())
                .and_then(|project| match kind {
                    OsmJobKind::Import { refresh } => {
                        import_with(&dir, &project, refresh, &progress)
                            .map(ImportMsg::Done)
                            .map_err(|e| e.to_string())
                    }
                    OsmJobKind::Fetch => fetch_osm(&dir, &project, &overpass, &progress)
                        .map(ImportMsg::Fetched)
                        .map_err(|e| e.to_string()),
                });
            tx.send(result.unwrap_or_else(ImportMsg::Failed)).ok();
        });
        Self {
            rx,
            handle: Some(handle),
        }
    }

    /// The end of the job, once there is one. A thread that died without a result is a failure.
    ///
    /// The lines of progress that came in meanwhile are put into `lines`.
    fn poll(&mut self, lines: &mut Vec<String>) -> Option<ImportMsg> {
        let msg = loop {
            match self.rx.try_recv() {
                Ok(ImportMsg::Progress(line)) => lines.push(line),
                Ok(msg) => break msg,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    break ImportMsg::Failed("The import ended without a result".to_string());
                }
            }
        };
        if let Some(handle) = self.handle.take() {
            handle.join().ok(); // the thread has sent its last message; a panic was reported as Disconnected
        }
        Some(msg)
    }
}

/// Where an import button sits: the question of Refresh is shown where it was clicked, once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPlace {
    /// The banner over the map.
    Banner,
    /// The project settings.
    Settings,
    /// The build panel.
    Build,
}

/// What the GUI holds about the import and the fetch of the OSM copy.
#[derive(Default)]
pub struct OsmImportState {
    /// The import that runs in the background.
    pub(super) job: Option<OsmImportJob>,
    /// The agent's imports that wait for the end of the running import.
    pub(super) replies: Vec<ImportReply>,
    /// What the last import said (true: it failed), for the line under the button.
    pub(super) status: Option<(bool, String)>,
    /// Refresh was clicked here and waits for the answer to its question, which only this place shows.
    pub(super) confirm_refresh: Option<ImportPlace>,
    /// The last build failed for want of the OSM copy: the build panel offers the import.
    pub(super) build_needs: bool,
    /// The Overpass API the fetch asks; `None` is the public one (`OVERPASS_ENDPOINT`). Tests set a local server.
    pub(super) overpass: Option<String>,
}

impl NavesApp {
    /// Whether an import runs.
    pub fn osm_import_running(&self) -> bool {
        self.osm.job.is_some()
    }

    /// Starts importing the OSM extracts into the project's copy; `refresh` replaces the copy.
    ///
    /// # Errors
    ///
    /// An import or a build already runs, or the project has unsaved errors.
    pub fn start_osm_import(&mut self, refresh: bool) -> Result<(), String> {
        if self.osm.job.is_some() {
            return Err("An import is already running in the editor".to_string());
        }
        if self.building() {
            return Err("A build is running; wait for it to end".to_string());
        }
        if self.get_missing_running() {
            return Err("A fetch of the missing data is running; wait for it to end".to_string());
        }
        if let Some(error) = &self.form.error {
            return Err(error.clone());
        }
        self.osm.confirm_refresh = None;
        self.osm.status = None;
        self.log.push(Line::Info(if refresh {
            "Importing OSM data again (refresh)".to_string()
        } else {
            "Importing OSM data".to_string()
        }));
        self.osm.job = Some(OsmImportJob::start(
            self.form.dir(),
            OsmJobKind::Import { refresh },
            None,
        ));
        Ok(())
    }

    /// Starts downloading the OpenStreetMap data of the map's area from the Overpass API; the import of what was
    /// downloaded follows on the same thread.
    ///
    /// # Errors
    ///
    /// An import or a fetch already runs, a build runs, or the project has unsaved errors.
    pub fn start_osm_fetch(&mut self) -> Result<(), String> {
        if self.osm.job.is_some() {
            return Err("A fetch is already running in the editor".to_string());
        }
        if self.building() {
            return Err("A build is running; wait for it to end".to_string());
        }
        if self.get_missing_running() {
            return Err("A fetch of the missing data is running; wait for it to end".to_string());
        }
        if let Some(error) = &self.form.error {
            return Err(error.clone());
        }
        self.osm.confirm_refresh = None;
        self.osm.status = None;
        self.log.push(Line::Info(
            "Fetching the OpenStreetMap data of the map (Overpass API)".to_string(),
        ));
        self.osm.job = Some(OsmImportJob::start(
            self.form.dir(),
            OsmJobKind::Fetch,
            self.osm.overpass.as_deref(),
        ));
        Ok(())
    }

    /// Takes in the end of the job: the log and the status line say what happened, the map data is read again from
    /// the new copy and the agents that wait are answered.
    pub(super) fn poll_osm_import(&mut self) {
        let mut lines = Vec::new();
        let msg = self.osm.job.as_mut().and_then(|job| job.poll(&mut lines));
        self.log.extend(lines.into_iter().map(Line::Info));
        let Some(msg) = msg else {
            return;
        };
        self.osm.job = None;
        let result = match msg {
            ImportMsg::Progress(_) => return, // `poll` takes these in itself
            ImportMsg::Done(report) => {
                let text = crate::cli::describe_import(&report.outcome);
                self.log.push(Line::Result(text.clone()));
                self.log
                    .extend(report.warnings.iter().cloned().map(Line::Warning));
                self.osm.status = Some((false, text));
                self.osm.build_needs = false;
                // an import that found nothing to do changed nothing: the map stays as it is
                if report.outcome != ImportOutcome::UpToDate {
                    self.reload_osm_data();
                }
                Some(Ok(report))
            }
            ImportMsg::Fetched(path) => {
                let text = format!("Fetched {} and imported it.", path.display());
                self.log.push(Line::Result(text.clone()));
                self.osm.status = Some((false, text));
                self.osm.build_needs = false;
                // the project file now lists the extract: the settings swap the fetch for the import buttons
                self.reload_project_form();
                self.reload_osm_data();
                // no agent can start a fetch (there is no MCP action for it), so nothing waits for an answer
                None
            }
            ImportMsg::Failed(error) => {
                self.log.push(Line::Error(error.clone()));
                self.osm.status = Some((true, error.clone()));
                Some(Err(error))
            }
        };
        if let Some(result) = result {
            for reply in std::mem::take(&mut self.osm.replies) {
                reply.send(result.clone()).ok();
            }
        }
    }

    /// Reads `naves.toml` again into the settings form, for a change the fetch made (the project now lists the
    /// extract, so the settings offer the import buttons instead). A file that cannot be read leaves the form as it
    /// is: the next change to it saves what it holds.
    pub(super) fn reload_project_form(&mut self) {
        let Ok(form) = super::settings::SettingsForm::load(self.form.dir()) else {
            return;
        };
        self.form = form;
        // a new extract is no news for the elevation: the map is read again by `reload_osm_data`, not built anew
        self.heightmap_inputs = super::heightmap_inputs(&self.form.project);
        self.agent_problems.project_saved();
    }

    /// An agent asked for an import: it starts as the button would start it, and the answer comes at its end.
    pub(super) fn osm_import_for_agent(&mut self, refresh: bool, reply: ImportReply) {
        match self.start_osm_import(refresh) {
            Ok(()) => self.osm.replies.push(reply),
            Err(error) => {
                reply.send(Err(error)).ok();
            }
        }
    }

    /// What the map shows while the project's OpenStreetMap copy cannot be used: why, and the way out. The ground is
    /// drawn without what OpenStreetMap gives it (water, rock, built-up land); nothing stands in for it.
    pub(super) fn osm_copy_banner(&mut self, ui: &mut egui::Ui, why: &str) {
        egui::Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.colored_label(
                    problem(ui.visuals()),
                    format!(
                        "▲ The map is drawn without the ground that OpenStreetMap gives (water, rock, built-up land): {why}"
                    ),
                );
                self.osm_import_ui(ui, ImportPlace::Banner);
            });
    }

    /// The import button of the settings panel and of the build panel: Import, and Refresh with a question,
    /// since it replaces the copy. The result is the line below.
    pub(super) fn osm_import_ui(&mut self, ui: &mut egui::Ui, place: ImportPlace) {
        let running = self.osm_import_running();
        let idle = !running && !self.building();
        let mut start: Option<bool> = None;
        ui.horizontal(|ui| {
            let button =
                egui::Button::new(RichText::new("Import OSM data").color(on_active(ui.visuals())))
                    .fill(active(ui.visuals()));
            if ui.add_enabled(idle, button).clicked() {
                start = Some(false);
            }
            if ui
                .add_enabled(idle, egui::Button::new("Refresh…"))
                .clicked()
            {
                self.osm.confirm_refresh = Some(place);
            }
            if running {
                ui.spinner();
                ui.label("Importing: see the log");
            }
        });
        if self.osm.confirm_refresh == Some(place) && idle {
            ui.label(
                "Refresh reads the files again and replaces the copy. Road edits whose OpenStreetMap \
                 original changed are listed afterwards.",
            );
            ui.horizontal(|ui| {
                if ui.button("Refresh and replace the copy").clicked() {
                    start = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    self.osm.confirm_refresh = None;
                }
            });
        }
        if let Some(refresh) = start
            && let Err(error) = self.start_osm_import(refresh)
        {
            self.osm.status = Some((true, error));
        }
        self.osm_status_ui(ui);
    }

    /// The fetch button of the settings panel, for a project without an extract of its own: it downloads the
    /// OpenStreetMap data of the map's area and imports it. The result is the line below.
    pub(super) fn osm_fetch_ui(&mut self, ui: &mut egui::Ui) {
        let running = self.osm_import_running();
        let idle = !running && !self.building();
        let mut start = false;
        ui.horizontal(|ui| {
            let button =
                egui::Button::new(RichText::new("Fetch OSM data").color(on_active(ui.visuals())))
                    .fill(active(ui.visuals()));
            if ui.add_enabled(idle, button).clicked() {
                start = true;
            }
            if running {
                ui.spinner();
                ui.label("Fetching: see the log");
            }
        });
        if start && let Err(error) = self.start_osm_fetch() {
            self.osm.status = Some((true, error));
        }
        self.osm_status_ui(ui);
    }

    /// What the last import or fetch said, under its button.
    fn osm_status_ui(&self, ui: &mut egui::Ui) {
        match &self.osm.status {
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
