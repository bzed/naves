// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mods a project takes models from: where they are on this machine, the Mods section of the project settings
//! and what is wrong with them.
//!
//! The places of the mods are looked up on the GUI thread (a few folder checks). The list of installed mods reads
//! the headers of every Workshop PBO and is made on a thread of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, RichText};
use naves_core::prefs::ToolPaths;
use naves_core::project::ModRef;
use naves_export::model_catalog::{
    MissingMod, ModPlaces, ResolvedMod, installed, resolve_mods, steam_libraries,
};
use naves_ui::{ButtonExt as _, Size};

use super::NavesApp;
use super::levels::Level;
use super::problems::Problem;
use super::section;
use super::theme::{active, problem, tokens};
use super::worker::ModelRequest;

/// The height of a row of the list of installed mods.
const ROW_PX: f32 = 22.0;
/// How high the list of installed mods is before it scrolls.
const LIST_PX: f32 = 220.0;

/// How the Steam libraries are found, a seam for the tests.
pub type FindLibraries = Box<dyn Fn(&ToolPaths) -> Vec<PathBuf>>;

/// The libraries of this machine: the folder of the environment variable `STEAM_ROOT`, else of the settings,
/// and the usual ones.
pub fn find_libraries() -> FindLibraries {
    Box::new(|paths| {
        let root = std::env::var_os("STEAM_ROOT")
            .map(PathBuf::from)
            .or_else(|| paths.steam_root.clone());
        steam_libraries(root, std::env::var_os("HOME").map(PathBuf::from))
    })
}

/// The Steam folder of the settings.
#[derive(Debug, Clone, PartialEq)]
struct SteamSetting(Option<PathBuf>);

/// The list of installed mods, while it is open.
struct Adding {
    /// Reading it; `None` once it is here.
    job: Option<Receiver<(Vec<ModRef>, Vec<String>)>>,
    found: Vec<ModRef>,
    warnings: Vec<String>,
    search: String,
    /// The mods folder it was read with.
    mods_path: Option<PathBuf>,
    /// Scroll the panel to the list the next time it is drawn whole.
    reveal: bool,
}

/// The state of the mods of the open project.
pub struct Mods {
    find: FindLibraries,
    libraries: Vec<PathBuf>,
    /// The Steam folder of the settings that `libraries` were found with; `None` before the first look.
    libraries_for: Option<SteamSetting>,
    /// The project list and mods folder that `resolved` and `missing` are for.
    resolved_for: Option<(Vec<ModRef>, Option<PathBuf>)>,
    /// The chosen mods that are on this machine, in load order.
    pub resolved: Vec<ResolvedMod>,
    /// The chosen mods that are not.
    pub missing: Vec<MissingMod>,
    /// What the models were last read with.
    pub requested: Option<ModelRequest>,
    adding: Option<Adding>,
}

impl Default for Mods {
    /// Without Steam: the window sets the finder of this machine.
    fn default() -> Self {
        Self {
            find: Box::new(|_| Vec::new()),
            libraries: Vec::new(),
            libraries_for: None,
            resolved_for: None,
            resolved: Vec::new(),
            missing: Vec::new(),
            requested: None,
            adding: None,
        }
    }
}

impl Mods {
    fn set_finder(&mut self, find: FindLibraries) {
        self.find = find;
        self.look_again();
    }

    /// Forgets what was found, so that the next look reads the folders again.
    fn look_again(&mut self) {
        self.libraries_for = None;
        self.resolved_for = None;
    }
}

impl NavesApp {
    /// Looks for Workshop mods with `find` from now on.
    #[must_use]
    pub(super) fn with_mod_libraries(mut self, find: FindLibraries) -> Self {
        self.mods.set_finder(find);
        self
    }

    /// Finds the chosen mods again when the project, the mods folder or the Steam folder changed.
    fn refresh_mods(&mut self) {
        let steam = SteamSetting(self.prefs.tools.steam_root.clone());
        if self.mods.libraries_for.as_ref() != Some(&steam) {
            self.mods.libraries = (self.mods.find)(&self.prefs.tools);
            self.mods.libraries_for = Some(steam);
            self.mods.resolved_for = None;
        }
        let path = &self.prefs.models.mods_path;
        let current = self
            .mods
            .resolved_for
            .as_ref()
            .is_some_and(|(mods, at)| mods == &self.form.project.mods && at == path);
        if !current {
            let places = ModPlaces::of(&self.mods.libraries, path.clone());
            (self.mods.resolved, self.mods.missing) =
                resolve_mods(&self.form.project.mods, &places);
            self.mods.resolved_for = Some((self.form.project.mods.clone(), path.clone()));
        }
    }

    /// What the models are to be read with now.
    pub(super) fn model_request(&mut self) -> ModelRequest {
        self.refresh_mods();
        ModelRequest {
            mods: self.mods.resolved.clone(),
            language: self.prefs.models.language.clone(),
        }
    }

    /// Reads the models again when the chosen mods or the language changed, and takes in the list of installed
    /// mods once it is read.
    pub(super) fn poll_mods(&mut self) {
        let request = self.model_request();
        if self
            .mods
            .requested
            .as_ref()
            .is_some_and(|last| *last != request)
        {
            self.mods.requested = Some(request);
            self.reload_models();
        }
        let Some(adding) = &mut self.mods.adding else {
            return;
        };
        let Some(job) = &adding.job else {
            return;
        };
        match job.try_recv() {
            Ok((found, warnings)) => {
                for warning in &warnings {
                    tracing::warn!("listing the installed mods: {warning}");
                }
                adding.found = found;
                adding.warnings = warnings;
                adding.job = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                adding.warnings = vec!["the reading stopped".to_string()];
                adding.job = None;
            }
        }
    }

    /// Whether the list of installed mods is being read.
    #[cfg(test)]
    pub(super) fn listing_mods(&self) -> bool {
        self.mods.adding.as_ref().is_some_and(|a| a.job.is_some())
    }

    fn start_listing(&mut self) {
        self.refresh_mods();
        let (tx, rx) = channel();
        let libraries = self.mods.libraries.clone();
        let mods_path = self.prefs.models.mods_path.clone();
        let base = mods_path.clone();
        std::thread::spawn(move || {
            tx.send(installed(&libraries, base.as_deref())).ok(); // the window may be gone already
        });
        let search = self
            .mods
            .adding
            .take()
            .map_or_else(String::new, |a| a.search);
        self.mods.adding = Some(Adding {
            job: Some(rx),
            found: Vec::new(),
            warnings: Vec::new(),
            search,
            mods_path,
            reveal: true,
        });
    }

    /// The problems of the mods: each missing one, and each placed model that nothing has, once per model.
    pub(super) fn mod_problems(&self) -> Vec<Problem> {
        let mut rows: Vec<Problem> = self
            .mods
            .missing
            .iter()
            .map(|m| Problem::note(format!("Missing mod: {m}")))
            .collect();
        rows.extend(self.unknown_model_problems());
        rows
    }

    /// Only once the models are read: before that nothing is known to be missing.
    fn unknown_model_problems(&self) -> Vec<Problem> {
        let (Some(session), Some(catalog), None) = (
            self.edit.session(),
            self.browser.catalog(),
            self.catalog_job.as_ref(),
        ) else {
            return Vec::new();
        };
        if session.source.objects.models.is_empty() {
            return Vec::new();
        }
        let mut used: BTreeMap<String, (usize, &naves_core::edits::objects::PlacedModel)> =
            BTreeMap::new();
        for model in &session.source.objects.models {
            let key = model.model.to_ascii_lowercase().replace('/', "\\");
            used.entry(key).or_insert((0, model)).0 += 1;
        }
        // the road pieces come from the server install
        let roads: BTreeSet<String> = self
            .browser
            .road_items()
            .iter()
            .filter_map(|i| i.id.strip_prefix("model."))
            .map(str::to_ascii_lowercase)
            .collect();
        used.into_iter()
            .filter(|(key, _)| !roads.contains(key) && catalog.files().get(key).is_none())
            .map(|(_, (count, model))| {
                let times = match count {
                    1 => "once".to_string(),
                    n => format!("{n} times"),
                };
                Problem {
                    at: self.model_origin(model),
                    level: Some(Level::Objects),
                    ..Problem::note(format!(
                        "model {} is not in the game or a chosen mod (placed {times})",
                        model.model
                    ))
                }
            })
            .collect()
    }

    /// Level 0's mods, in load order, and the way to add one.
    pub(super) fn mods_section(&mut self, ui: &mut egui::Ui) {
        let count = self.form.project.mods.len();
        let missing = self.mods.missing.len();
        let aside = if missing > 0 {
            format!("▲ {missing} missing")
        } else {
            match count {
                0 => "none".to_string(),
                1 => "1 mod".to_string(),
                n => format!("{n} mods"),
            }
        };
        section::section(ui, "project-mods", "Mods", Some(&aside), true, |ui| {
            if self.form.project.mods.is_empty() {
                ui.label(
                    RichText::new(
                        "No mods: the model browser lists the models of the game. Add a mod to \
                         place its models too.",
                    )
                    .color(tokens::INK_QUIET),
                );
            } else {
                ui.label(RichText::new("In load order, first to last.").color(tokens::INK_QUIET));
                ui.add_space(4.0);
                self.chosen_mods(ui);
            }
            ui.add_space(6.0);
            self.add_controls(ui);
        });
    }

    /// The chosen mods, one numbered block each.
    fn chosen_mods(&mut self, ui: &mut egui::Ui) {
        enum Change {
            Up(usize),
            Down(usize),
            Remove(usize),
        }
        let mut change = None;
        let count = self.form.project.mods.len();
        for (at, one) in self.form.project.mods.iter().enumerate() {
            let missing = self
                .mods
                .missing
                .iter()
                .find(|m| m.workshop_id == one.workshop_id && m.folder == one.folder);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let name = &one.name;
                    if small(ui, "×", &format!("Remove {name}"), true) {
                        change = Some(Change::Remove(at));
                    }
                    if small(ui, "↓", &format!("Move {name} down"), at + 1 < count) {
                        change = Some(Change::Down(at));
                    }
                    if small(ui, "↑", &format!("Move {name} up"), at > 0) {
                        change = Some(Change::Up(at));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{}", at + 1)).color(tokens::INK_QUIET));
                        ui.add(egui::Label::new(RichText::new(name).strong()).truncate())
                            .on_hover_text(name);
                    });
                });
            });
            ui.indent(("mod", at), |ui| {
                let origin = match (one.workshop_id, &one.folder) {
                    (Some(id), _) => format!("Workshop {id}"),
                    (None, folder) => format!("Folder {}", folder.as_deref().unwrap_or_default()),
                };
                ui.add(egui::Label::new(RichText::new(origin).color(tokens::INK_QUIET)).wrap());
                if let Some(missing) = missing {
                    let text = format!("▲ Missing: {}", missing.reason());
                    let colour = problem(ui.visuals());
                    ui.add(egui::Label::new(RichText::new(text).color(colour)).wrap());
                    if let Some(url) = missing.url() {
                        let link = RichText::new("Open in the Workshop")
                            .color(active(ui.visuals()))
                            .underline();
                        ui.hyperlink_to(link, url);
                    }
                }
            });
        }
        let mods = &mut self.form.project.mods;
        match change {
            Some(Change::Up(at)) if at > 0 => mods.swap(at, at - 1),
            Some(Change::Down(at)) if at + 1 < mods.len() => mods.swap(at, at + 1),
            Some(Change::Remove(at)) if at < mods.len() => {
                mods.remove(at);
            }
            _ => return,
        }
        self.settings_changed();
    }

    /// The button that opens the installed mods, and the list.
    fn add_controls(&mut self, ui: &mut egui::Ui) {
        let open = self.mods.adding.is_some();
        let mut toggle = false;
        let mut again = false;
        ui.horizontal(|ui| {
            toggle = ui
                .add(egui::Button::new("Add mod").selected(open))
                .clicked();
            if !self.mods.missing.is_empty() {
                again = ui
                    .button("Check again")
                    .on_hover_text("Look for the missing mods once more")
                    .clicked();
            }
        });
        if again {
            self.mods.look_again();
        }
        if toggle {
            if open {
                self.mods.adding = None;
            } else {
                self.start_listing();
            }
        } else if self
            .mods
            .adding
            .as_ref()
            .is_some_and(|a| a.mods_path != self.prefs.models.mods_path)
        {
            self.start_listing();
        }
        if self.mods.adding.is_some() {
            ui.add_space(4.0);
            self.installed_list(ui);
        }
    }

    fn installed_list(&mut self, ui: &mut egui::Ui) {
        let chosen = &self.form.project.mods;
        let no_folder = self.prefs.models.mods_path.is_none();
        let Some(adding) = &mut self.mods.adding else {
            return;
        };
        if adding.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading the installed mods…");
            });
            return;
        }
        let name = ui.label("Search by name or Workshop id");
        ui.add(egui::TextEdit::singleline(&mut adding.search).desired_width(f32::INFINITY))
            .labelled_by(name.id);
        let words = adding.search.to_lowercase();
        let shown: Vec<&ModRef> = adding
            .found
            .iter()
            .filter(|m| {
                let id = m.workshop_id.map_or_else(String::new, |id| id.to_string());
                let text = format!("{} {id}", m.name.to_lowercase());
                words.split_whitespace().all(|w| text.contains(w))
            })
            .collect();
        let mut picked = None;
        let quiet = |text: &str| RichText::new(text).color(tokens::INK_QUIET);
        if adding.found.is_empty() {
            ui.label(quiet(
                "No Workshop mods found. Subscribe to mods in Steam, then open this list again.",
            ));
        } else if shown.is_empty() {
            ui.label(quiet("Nothing matches."));
        } else {
            egui::ScrollArea::vertical()
                .id_salt("installed-mods")
                .max_height(LIST_PX)
                // the panel around it scrolls, so the list takes its height and is not squeezed into the rest
                .min_scrolled_height(LIST_PX)
                .auto_shrink([false, true])
                .show_rows(ui, ROW_PX, shown.len(), |ui, rows| {
                    for one in shown.iter().take(rows.end).skip(rows.start) {
                        if installed_row(ui, one, chosen) {
                            picked = Some((*one).clone());
                        }
                    }
                });
        }
        if no_folder {
            ui.label(quiet(
                "To add a folder that is not from the Workshop, set a mods folder under Settings, \
                 Models.",
            ));
        }
        if let Some(first) = adding.warnings.first() {
            ui.label(quiet(&format!(
                "● {} of the installed mods could not be read",
                adding.warnings.len()
            )))
            .on_hover_text(first);
        }
        if std::mem::take(&mut adding.reveal) {
            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
        }
        if let Some(one) = picked {
            self.form.project.mods.push(one);
            self.settings_changed();
        }
    }
}

/// A small button with a sign for a label and words for its name.
fn small(ui: &mut egui::Ui, sign: &str, name: &str, enabled: bool) -> bool {
    let response = ui
        .add_enabled(enabled, egui::Button::new(sign).size(Size::Tiny))
        .on_hover_text(name);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    response.clicked()
}

/// One installed mod of the list; whether it was picked.
fn installed_row(ui: &mut egui::Ui, one: &ModRef, chosen: &[ModRef]) -> bool {
    let added = chosen
        .iter()
        .any(|m| m.workshop_id == one.workshop_id && m.folder == one.folder);
    let kind = if added {
        "added"
    } else if one.folder.is_some() {
        "Folder"
    } else {
        "Workshop"
    };
    let label = if added {
        format!("{} is added", one.name)
    } else {
        format!("Add {}", one.name)
    };
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, ROW_PX),
        if added {
            egui::Sense::hover()
        } else {
            egui::Sense::click()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !added, &label));
    let visuals = ui.visuals();
    if !added && (response.hovered() || response.has_focus()) {
        ui.painter().rect_filled(rect, 2.0, visuals.faint_bg_color);
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let kind_galley =
        ui.painter()
            .layout_no_wrap(kind.to_string(), font.clone(), tokens::INK_QUIET);
    let room = (width - kind_galley.size().x - 16.0).max(0.0);
    let ink = if added {
        tokens::INK_QUIET
    } else {
        visuals.text_color()
    };
    let mut job = egui::text::LayoutJob::simple_singleline(one.name.clone(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room);
    let name_galley = ui.painter().layout_job(job);
    let y = |height: f32| rect.center().y - height / 2.0;
    ui.painter().galley(
        egui::pos2(rect.left() + 4.0, y(name_galley.size().y)),
        name_galley,
        ink,
    );
    ui.painter().galley(
        egui::pos2(
            rect.right() - 4.0 - kind_galley.size().x,
            y(kind_galley.size().y),
        ),
        kind_galley,
        tokens::INK_QUIET,
    );
    let response = response.on_hover_text(match one.workshop_id {
        Some(id) => format!("{}\nWorkshop {id}", one.name),
        None => one.name.clone(),
    });
    response.clicked()
}
