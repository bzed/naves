// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! "Import OSM data": the project's own copy of the OpenStreetMap data, made in the background from the
//! settings panel (or from the build panel, when a build says the copy is missing), and by agents.

use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::JoinHandle;

use eframe::egui::{self, RichText};
use naves_core::project::Project;
use naves_export::osm_import::{ImportOutcome, ImportReport, import_with};

use super::theme::{active, on_active, problem};
use super::{Line, NavesApp};
use crate::mcp::editor::ImportReply;

/// What an import reports back.
enum ImportMsg {
    /// A line of progress.
    Progress(String),
    Done(ImportReport),
    Failed(String),
}

/// An import running on its own thread.
pub struct OsmImportJob {
    rx: Receiver<ImportMsg>,
    handle: Option<JoinHandle<()>>,
}

impl OsmImportJob {
    fn start(dir: &Path, refresh: bool) -> Self {
        let (tx, rx) = channel();
        let dir = dir.to_path_buf();
        let handle = std::thread::spawn(move || {
            let progress_tx = tx.clone();
            let progress = move |line: &str| {
                // a closed channel means the window is gone; there is nobody left to tell
                progress_tx.send(ImportMsg::Progress(line.to_string())).ok();
            };
            let result = Project::load(&dir)
                .map_err(|e| e.to_string())
                .and_then(|project| {
                    import_with(&dir, &project, refresh, &progress).map_err(|e| e.to_string())
                });
            tx.send(match result {
                Ok(outcome) => ImportMsg::Done(outcome),
                Err(error) => ImportMsg::Failed(error),
            })
            .ok();
        });
        Self {
            rx,
            handle: Some(handle),
        }
    }

    /// The end of the import, once there is one. A thread that died without a result is a failure.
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

/// What the GUI holds about the import of the OSM copy.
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
        self.osm.job = Some(OsmImportJob::start(self.form.dir(), refresh));
        Ok(())
    }

    /// Takes in the end of the import: the log and the status line say what happened, the map data is read
    /// again from the new copy and the agents that wait are answered.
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
                Ok(report)
            }
            ImportMsg::Failed(error) => {
                self.log.push(Line::Error(error.clone()));
                self.osm.status = Some((true, error.clone()));
                Err(error)
            }
        };
        for reply in std::mem::take(&mut self.osm.replies) {
            reply.send(result.clone()).ok();
        }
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
