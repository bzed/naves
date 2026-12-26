// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mods a project takes models from: where they are on this machine, the Mods section of the project settings
//! and what is wrong with them.
//!
//! The places of the mods are looked up on the GUI thread (a few folder checks). The list of installed mods reads
//! the headers of every Workshop PBO and is made on a thread of its own, one at a time. Which of the mods that are
//! there give no models, the read of the model catalogue tells.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, RichText};
use naves_core::catalog::model_key;
use naves_core::edits::ObjectAction;
use naves_core::modref::{CannotAdd, MAX_MODS, why_not_add};
use naves_core::prefs::ToolPaths;
use naves_core::project::ModRef;
use naves_export::model_catalog::{
    Installed, MissingMod, ModPlaces, ResolvedMod, UnusableMod, installed, resolve_mods,
};
use naves_export::plant_library::library_model;
use naves_export::tools::steam_libraries_preferring;
use naves_ui::{ButtonExt as _, Size};

use super::NavesApp;
use super::levels::Level;
use super::problems::Problem;
use super::section;
use super::theme::{active, problem, tokens};
use super::viewport::WorldPoint;
use super::worker::ModelRequest;

/// The height of a row of the list of installed mods.
const ROW_PX: f32 = 22.0;
/// How high the list of installed mods is before it scrolls.
const LIST_PX: f32 = 220.0;
/// The most warnings the hover text of the list of installed mods shows.
const HOVER_WARNINGS: usize = 20;
/// The most mods that the problem of a model of unknown origin names.
const NAMED_MODS: usize = 3;

/// How the Steam libraries are found, a seam for the tests.
pub type FindLibraries = Box<dyn Fn(&ToolPaths) -> Vec<PathBuf>>;

/// The libraries of this machine, by the rule of the tools.
pub fn find_libraries() -> FindLibraries {
    Box::new(steam_libraries_preferring)
}

/// How the installed mods are listed, a seam for the tests.
pub type ListMods = Arc<dyn Fn(&[PathBuf], Option<&Path>) -> Installed + Send + Sync>;

/// The Steam folder of the settings.
#[derive(Debug, Clone, PartialEq)]
struct SteamSetting(Option<PathBuf>);

/// What a list of the installed mods is made from.
#[derive(Debug, Clone, PartialEq)]
struct ListInputs {
    libraries: Vec<PathBuf>,
    mods_path: Option<PathBuf>,
}

/// The list of installed mods, while it is open.
struct Adding {
    search: String,
    /// Scroll the panel to the list the next time it is drawn whole.
    reveal: bool,
}

/// What the problems of the placed models were last looked for with.
#[derive(Debug, PartialEq)]
struct UnknownKey {
    edits: u64,
    listing: u64,
    mods: u64,
}

/// The state of the mods of the open project.
pub struct Mods {
    find: FindLibraries,
    libraries: Vec<PathBuf>,
    /// The Steam folder of the settings that `libraries` were found with; `None` before the first look.
    libraries_for: Option<SteamSetting>,
    /// The project list and mods folder that `resolved`, `dirs` and `missing` are for.
    resolved_for: Option<(Vec<ModRef>, Option<PathBuf>)>,
    /// The chosen mods that are on this machine, in load order.
    pub resolved: Vec<ResolvedMod>,
    /// The folder of each chosen mod, in the order of the project; `None` for a missing one.
    dirs: Vec<Option<PathBuf>>,
    /// The chosen mods that are not on this machine.
    pub missing: Vec<MissingMod>,
    /// The mods that the last read of the models got nothing from.
    unusable: Vec<UnusableMod>,
    /// Counts the changes of `dirs`, `missing` and `unusable`.
    serial: u64,
    /// What the models were last read with.
    pub requested: Option<ModelRequest>,
    lister: ListMods,
    /// The list that is being made, and from what. At most one runs: the next starts when it has ended.
    listing: Option<(ListInputs, Receiver<Installed>)>,
    /// The last list that was made.
    listed: Option<(ListInputs, Installed)>,
    adding: Option<Adding>,
    /// The problems of the placed models that nothing has.
    unknown: Option<(UnknownKey, Vec<Problem>)>,
    /// How often the placed models were looked through.
    #[cfg(test)]
    looks: usize,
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
            dirs: Vec::new(),
            missing: Vec::new(),
            unusable: Vec::new(),
            serial: 0,
            requested: None,
            lister: Arc::new(installed),
            listing: None,
            listed: None,
            adding: None,
            unknown: None,
            #[cfg(test)]
            looks: 0,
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

    /// Takes in what the last read of the models could not use.
    pub(super) fn set_unusable(&mut self, unusable: &[UnusableMod]) {
        if self.unusable != unusable {
            self.unusable = unusable.to_vec();
            self.serial += 1;
        }
    }

    /// Forgets the problems of the placed models: another edit session starts to count anew.
    pub(super) fn forget_problems(&mut self) {
        self.unknown = None;
    }

    /// Whether the list of installed mods is being made.
    pub(super) fn is_listing(&self) -> bool {
        self.listing.is_some()
    }

    /// Why the chosen mod at `at` gives no models although it is there.
    fn unusable_at(&self, at: usize) -> Option<&UnusableMod> {
        let dir = self.dirs.get(at)?.as_ref()?;
        self.unusable.iter().find(|u| &u.dir == dir)
    }

    /// The missing entry of the chosen mod `one`.
    fn missing_of(&self, one: &ModRef) -> Option<&MissingMod> {
        self.missing
            .iter()
            .find(|m| m.workshop_id == one.workshop_id && m.folder == one.folder)
    }
}

/// `the mod` and its name, with the Workshop id when it has one.
fn with_id(one: &ModRef) -> String {
    match one.workshop_id {
        Some(id) => format!("{} (Workshop {id})", one.name),
        None => one.name.clone(),
    }
}

/// The names of mods as a sentence part: the first few, then how many more.
fn named(names: &[&str]) -> String {
    let shown = names.len().min(NAMED_MODS);
    let first = names.iter().take(shown).copied().collect::<Vec<_>>();
    match names.len() - shown {
        0 => first.join(", "),
        more => format!("{} and {more} more", first.join(", ")),
    }
}

/// The Workshop page link of a mod that needs attention.
fn workshop_link(ui: &mut egui::Ui, url: String) {
    let link = RichText::new("Open in the Workshop")
        .color(active(ui.visuals()))
        .underline();
    ui.hyperlink_to(link, url);
}

impl NavesApp {
    /// Looks for Workshop mods with `find` from now on.
    #[must_use]
    pub(super) fn with_mod_libraries(mut self, find: FindLibraries) -> Self {
        self.mods.set_finder(find);
        self
    }

    /// Lists the installed mods with `lister` from now on: the seam of the tests.
    #[cfg(test)]
    pub(super) fn with_mod_lister(mut self, lister: ListMods) -> Self {
        self.mods.lister = lister;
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
            self.mods.resolved.clear();
            self.mods.dirs.clear();
            self.mods.missing.clear();
            // one at a time, to know the folder of each entry of the project
            for one in &self.form.project.mods {
                let (found, missing) = resolve_mods(std::slice::from_ref(one), &places);
                self.mods.dirs.push(found.first().map(|m| m.dir.clone()));
                self.mods.resolved.extend(found);
                self.mods.missing.extend(missing);
            }
            self.mods.resolved_for = Some((self.form.project.mods.clone(), path.clone()));
            self.mods.serial += 1;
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

    /// Reads the models again when the chosen mods or the language changed, and sees to the list of installed
    /// mods.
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
        self.poll_listing();
    }

    /// Takes in a list of installed mods that is ready, and makes one when the open list has none for what is set
    /// now and none is being made.
    fn poll_listing(&mut self) {
        if let Some((inputs, job)) = self.mods.listing.take() {
            match job.try_recv() {
                Ok(found) => {
                    for warning in found.warnings.iter().chain(&found.folder_error) {
                        tracing::warn!("listing the installed mods: {warning}");
                    }
                    self.mods.listed = Some((inputs, found));
                }
                Err(TryRecvError::Empty) => self.mods.listing = Some((inputs, job)),
                Err(TryRecvError::Disconnected) => {
                    let stopped = Installed {
                        warnings: vec!["the reading stopped".to_string()],
                        ..Installed::default()
                    };
                    self.mods.listed = Some((inputs, stopped));
                }
            }
        }
        if self.mods.adding.is_none() || self.mods.listing.is_some() {
            return;
        }
        let current = self.mods.listed.as_ref().is_some_and(|(inputs, _)| {
            inputs.libraries == self.mods.libraries
                && inputs.mods_path == self.prefs.models.mods_path
        });
        if current {
            return;
        }
        let inputs = ListInputs {
            libraries: self.mods.libraries.clone(),
            mods_path: self.prefs.models.mods_path.clone(),
        };
        let (tx, rx) = channel();
        let lister = Arc::clone(&self.mods.lister);
        let of = inputs.clone();
        std::thread::spawn(move || {
            // the window may be gone already
            tx.send(lister(&of.libraries, of.mods_path.as_deref())).ok();
        });
        self.mods.listing = Some((inputs, rx));
    }

    /// Opens the list of installed mods; it is made anew.
    pub(super) fn open_mod_list(&mut self) {
        self.refresh_mods();
        self.mods.listed = None;
        self.mods.adding = Some(Adding {
            search: String::new(),
            reveal: true,
        });
        self.poll_listing();
    }

    /// Closes the list of installed mods.
    pub(super) fn close_mod_list(&mut self) {
        self.mods.adding = None;
    }

    /// Whether the list of installed mods is being made.
    #[cfg(test)]
    pub(super) fn listing_mods(&self) -> bool {
        self.mods.is_listing()
    }

    /// How often the placed models were looked through for ones that nothing has.
    #[cfg(test)]
    pub(super) fn unknown_model_looks(&self) -> usize {
        self.mods.looks
    }

    /// The problems of the mods: each missing or unusable one, and each placed model that nothing has, once per
    /// model.
    pub(super) fn mod_problems(&mut self) -> Vec<Problem> {
        let mut rows: Vec<Problem> = self
            .mods
            .missing
            .iter()
            .map(|m| Problem::note(format!("Missing mod: {m}")))
            .collect();
        for (at, one) in self.form.project.mods.iter().enumerate() {
            if let Some(unusable) = self.mods.unusable_at(at) {
                rows.push(Problem::note(format!(
                    "Unusable mod: the mod {} cannot be used: {}",
                    with_id(one),
                    unusable.why
                )));
            }
        }
        rows.extend(self.unknown_model_problems());
        rows
    }

    /// Looks through the placed models only when the edits, the catalogues or the mods changed: there can be very
    /// many, and the problems are collected in every frame. Only once the models are read: before that nothing is
    /// known to be missing.
    fn unknown_model_problems(&mut self) -> Vec<Problem> {
        let (Some(session), Some(_), None) = (
            self.edit.session(),
            self.browser.catalog(),
            self.catalog_job.as_ref(),
        ) else {
            return Vec::new();
        };
        let key = UnknownKey {
            edits: session.revision(),
            listing: self.browser.listing_serial(),
            mods: self.mods.serial,
        };
        if let Some((last, rows)) = &self.mods.unknown
            && *last == key
        {
            return rows.clone();
        }
        let rows = self.look_for_unknown_models();
        #[cfg(test)]
        {
            self.mods.looks += 1;
        }
        self.mods.unknown = Some((key, rows.clone()));
        rows
    }

    fn look_for_unknown_models(&self) -> Vec<Problem> {
        let (Some(session), Some(catalog)) = (self.edit.session(), self.browser.catalog()) else {
            return Vec::new();
        };
        // every model the edits put on the map: the placed ones, the replacements of objects and of bridges
        let objects = &session.source.objects;
        let placed = objects.models.iter().map(|m| (m.model.as_str(), m.at));
        let replaced = objects.objects.iter().filter_map(|edit| match &edit.edit {
            ObjectAction::Replaced { model } => Some((model.as_str(), edit.generated_at)),
            ObjectAction::Moved { .. } | ObjectAction::Deleted => None,
        });
        let bridges = objects.bridges.iter().map(|b| (b.model.as_str(), b.at));
        // how often each is used, as it is written first and where that is
        let mut used: BTreeMap<String, (usize, &str, (f64, f64))> = BTreeMap::new();
        for (model, at) in placed.chain(replaced).chain(bridges) {
            used.entry(model_key(model)).or_insert((0, model, at)).0 += 1;
        }
        if used.is_empty() {
            return Vec::new();
        }
        // the road pieces come from the server install
        let roads: BTreeSet<String> = self
            .browser
            .road_items()
            .iter()
            .filter_map(|i| i.id.strip_prefix("model."))
            .map(str::to_ascii_lowercase)
            .collect();
        // chosen mods whose models the catalogue does not have
        let absent: Vec<&str> = self
            .form
            .project
            .mods
            .iter()
            .enumerate()
            .filter(|(at, one)| {
                self.mods.missing_of(one).is_some() || self.mods.unusable_at(*at).is_some()
            })
            .map(|(_, one)| one.name.as_str())
            .collect();
        let origin = if absent.is_empty() {
            "is not in the game or a chosen mod".to_string()
        } else {
            format!(
                "is not in the game or a usable chosen mod; it may come from {}",
                named(&absent)
            )
        };
        used.into_iter()
            // the plants of Náves come with the program
            .filter(|(key, _)| {
                !roads.contains(key)
                    && library_model(key).is_none()
                    && catalog.files().get(key).is_none()
            })
            .map(|(_, (count, model, (lat, lon)))| {
                let times = match count {
                    1 => "once".to_string(),
                    n => format!("{n} times"),
                };
                let at = session.source.frame.to_map(lat, lon).ok();
                Problem {
                    at: at.map(|(x, y)| WorldPoint { x, y }),
                    level: Some(Level::Objects),
                    ..Problem::note(format!("model {model} {origin} (placed {times})"))
                }
            })
            .collect()
    }

    /// Level 0's mods, in load order, and the way to add one.
    pub(super) fn mods_section(&mut self, ui: &mut egui::Ui) {
        let count = self.form.project.mods.len();
        let missing = self.mods.missing.len();
        let unusable = (0..count)
            .filter(|at| self.mods.unusable_at(*at).is_some())
            .count();
        let aside = match (missing, unusable) {
            (0, 0) => match count {
                0 => "none".to_string(),
                1 => "1 mod".to_string(),
                n => format!("{n} mods"),
            },
            (missing, 0) => format!("▲ {missing} missing"),
            (0, unusable) => format!("▲ {unusable} unusable"),
            (missing, unusable) => format!("▲ {} not usable", missing + unusable),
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
            let missing = self.mods.missing_of(one);
            let unusable = self.mods.unusable_at(at);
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
                        workshop_link(ui, url);
                    }
                } else if let Some(unusable) = unusable {
                    let text = format!("▲ Cannot be used: {}", unusable.why);
                    let colour = problem(ui.visuals());
                    ui.add(egui::Label::new(RichText::new(text).color(colour)).wrap());
                    if let Some(id) = one.workshop_id {
                        workshop_link(
                            ui,
                            format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}"),
                        );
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
            // also with all mods in order: Steam may have updated one
            if !self.form.project.mods.is_empty() {
                again = ui
                    .button("Check again")
                    .on_hover_text("Look for the mods and read their models once more")
                    .clicked();
            }
        });
        if again {
            self.mods.look_again();
            self.reload_models();
        }
        if toggle {
            if open {
                self.close_mod_list();
            } else {
                self.open_mod_list();
            }
        }
        if self.mods.adding.is_some() {
            ui.add_space(4.0);
            self.installed_list(ui);
        }
    }

    fn installed_list(&mut self, ui: &mut egui::Ui) {
        let chosen = &self.form.project.mods;
        let no_folder = self.prefs.models.mods_path.is_none();
        let Mods {
            adding,
            listing,
            listed,
            ..
        } = &mut self.mods;
        let Some(adding) = adding else {
            return;
        };
        let (None, Some((_, found))) = (listing, listed) else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading the installed mods…");
            });
            return;
        };
        let name = ui.label("Search by name or Workshop id");
        ui.add(egui::TextEdit::singleline(&mut adding.search).desired_width(f32::INFINITY))
            .labelled_by(name.id);
        let words = adding.search.to_lowercase();
        let shown: Vec<&ModRef> = found
            .mods
            .iter()
            .filter(|m| {
                let id = m.workshop_id.map_or_else(String::new, |id| id.to_string());
                let text = format!("{} {id}", m.name.to_lowercase());
                words.split_whitespace().all(|w| text.contains(w))
            })
            .collect();
        let mut picked = None;
        let quiet = |text: &str| RichText::new(text).color(tokens::INK_QUIET);
        if found.mods.is_empty() {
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
        if chosen.len() >= MAX_MODS {
            ui.label(quiet(&format!(
                "A project takes at most {MAX_MODS} mods. Remove one to add another."
            )));
        }
        if let Some(error) = &found.folder_error {
            let colour = problem(ui.visuals());
            let text = RichText::new(format!("▲ {error}")).color(colour);
            ui.add(egui::Label::new(text).wrap());
        }
        if no_folder {
            ui.label(quiet(
                "To add a folder that is not from the Workshop, set a mods folder under Settings, \
                 Models.",
            ));
        }
        if !found.warnings.is_empty() {
            // a warning is not a mod: a folder that cannot be listed hides any number
            let count = match found.warnings.len() {
                1 => "● 1 problem while reading the installed mods".to_string(),
                n => format!("● {n} problems while reading the installed mods"),
            };
            ui.label(quiet(&count)).on_hover_ui(|ui| {
                for warning in found.warnings.iter().take(HOVER_WARNINGS) {
                    ui.label(warning);
                }
            });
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
    // the word at the right of the row, and why it cannot be picked
    let (kind, why) = match why_not_add(chosen, one) {
        None if one.folder.is_some() => ("Folder", None),
        None => ("Workshop", None),
        Some(CannotAdd::Chosen) => ("added", None),
        Some(CannotAdd::FolderNameTaken) => {
            ("same folder name", Some("a chosen folder has this name"))
        }
        Some(CannotAdd::Unstorable) => ("unusable name", Some("its name cannot be stored")),
        Some(CannotAdd::Full) => (
            "list is full",
            Some("the project has no room for more mods"),
        ),
    };
    let can_add = matches!(kind, "Folder" | "Workshop");
    let label = match why {
        Some(why) => format!("{}: {why}", one.name),
        None if can_add => format!("Add {}", one.name),
        None => format!("{} is added", one.name),
    };
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, ROW_PX),
        if can_add {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_add, &label));
    let visuals = ui.visuals();
    if can_add && (response.hovered() || response.has_focus()) {
        ui.painter().rect_filled(rect, 2.0, visuals.faint_bg_color);
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let kind_galley =
        ui.painter()
            .layout_no_wrap(kind.to_string(), font.clone(), tokens::INK_QUIET);
    let room = (width - kind_galley.size().x - 16.0).max(0.0);
    let ink = if can_add {
        visuals.text_color()
    } else {
        tokens::INK_QUIET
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
    let mut hover = match one.workshop_id {
        Some(id) => format!("{}\nWorkshop {id}", one.name),
        None => one.name.clone(),
    };
    if let Some(why) = why {
        hover = format!("{hover}\nCannot be added: {why}");
    }
    let response = response.on_hover_text(hover);
    response.clicked()
}
