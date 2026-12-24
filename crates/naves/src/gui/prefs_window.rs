// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The settings window: shortcuts, the map, the external tools and the agents. It belongs to the person, not to the
//! map, so it applies to every project. The code says `Preferences` because `settings.rs` is the project's form. The
//! agents the chat starts are in `prefs_agents.rs`.

use std::path::PathBuf;
use std::sync::mpsc;

use eframe::egui::{self, Event, Key, Modifiers, RichText, WidgetInfo};
use naves_export::model_catalog::ModelCatalog;
use naves_export::tools::{Origin, ToolOrigin};

use super::NavesApp;
use super::agent_server::AgentServer;
use super::levels::Level;
use super::shortcuts::{self, Action, Binding, SHORTCUTS, Scope, Shortcut};
use super::stack::{BASE_MAPS, overlay_id};
use super::theme::{active, problem};
use crate::agent::register::{self, CLIS};
use naves_core::edits::terrain::{RADIUS_M, STRENGTH_RAISE_M};
use naves_core::prefs::{BrushPrefs, DEFAULT_LANGUAGE, ThemeChoice, is_language_name};
use naves_core::render::MapLayer;

/// The tabs, in the order of the spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefsTab {
    /// Every shortcut.
    Keyboard,
    /// The wheel, the fade, the scale and what a project opens with.
    Map,
    /// The paths of Steam, DayZ Tools, DayZ, DayZ Server and Proton.
    ExternalTools,
    /// The mods folder and the language of the in-game names.
    Models,
    /// Whether MCP clients may use the running editor, and the connection for them.
    Agent,
}

impl PrefsTab {
    const ALL: [(PrefsTab, &'static str); 5] = [
        (PrefsTab::Keyboard, "Keyboard"),
        (PrefsTab::Map, "Map"),
        (PrefsTab::ExternalTools, "External tools"),
        (PrefsTab::Models, "Models"),
        (PrefsTab::Agent, "Agent"),
    ];
}

/// A key that is already in use, waiting for Replace or Cancel.
#[derive(Debug, Clone, Copy)]
pub struct Pending {
    /// The key that was pressed.
    pub binding: Binding,
    /// The id of the shortcut that wants it.
    pub id: &'static str,
    /// The shortcut that has it.
    pub other: &'static Shortcut,
}

/// The state of the window.
#[derive(Debug)]
pub struct PrefsWindow {
    /// The tab in front.
    pub tab: PrefsTab,
    /// The shortcut that listens for its next key.
    pub capturing: Option<&'static str>,
    /// A key that is already in use.
    pub pending: Option<Pending>,
    /// What is typed in the search field.
    pub search: String,
    /// Why the last key was not taken.
    message: Option<String>,
    /// The mods folder as it is typed.
    mods_folder: Option<String>,
    /// Where each tool comes from; looked up when the tab opens and when a path changes.
    origins: Option<Vec<ToolOrigin>>,
    /// The text of the path fields.
    paths: Vec<String>,
    /// The connection was copied and the pointer has not left the button since.
    copied: bool,
    /// Where each agent CLI is, in the order of `CLIS`; looked up when the tab opens.
    clis: Option<Vec<Option<PathBuf>>>,
    /// How each agent's "Add" stands.
    adds: [Adding; CLIS.len()],
    /// The agents the chat starts, as the tab edits them; read again when the tab opens.
    pub(super) chat_agents: Option<super::prefs_agents::Rows>,
}

impl Default for PrefsWindow {
    fn default() -> Self {
        Self {
            tab: PrefsTab::Keyboard,
            capturing: None,
            pending: None,
            search: String::new(),
            message: None,
            mods_folder: None,
            origins: None,
            paths: Vec::new(),
            copied: false,
            clis: None,
            adds: std::array::from_fn(|_| Adding::Idle),
            chat_agents: None,
        }
    }
}

/// Esc, Enter and F1 always work; Tab and Shift+Tab always move through the panels.
fn why_not(binding: Binding) -> Option<&'static str> {
    let plain = binding.modifiers == Modifiers::NONE;
    match binding.key {
        Key::Tab
            if binding.modifiers == Modifiers::NONE || binding.modifiers == Modifiers::SHIFT =>
        {
            Some(
                "Tab and Shift+Tab cannot be assigned, so that the way through the panels always works.",
            )
        }
        Key::Enter if plain => Some("Enter cannot be assigned: it finishes a line or an area."),
        Key::F1 if plain => Some("F1 cannot be assigned: it is the way to the help."),
        _ => None,
    }
}

/// The actions whose keys cannot be changed.
fn fixed(action: Action) -> bool {
    matches!(action, Action::Cancel | Action::Finish | Action::Help)
}

/// Draws the window if it is open and listens to its keys.
pub fn show(app: &mut NavesApp, ctx: &egui::Context) {
    let Some(mut window) = app.prefs_window.take() else {
        return;
    };
    let escape = ctx.input(|i| i.key_pressed(Key::Escape));
    let pressed = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            Event::Key {
                key,
                pressed: true,
                modifiers,
                repeat: false,
                ..
            } => Some(Binding {
                key: *key,
                modifiers: *modifiers,
            }),
            _ => None,
        })
    });
    // Esc cancels what is going on first and closes the window last; the modal itself
    // closes on Esc and on a click on the backdrop, but not while a key is being chosen.
    let esc_cancels = escape && (window.capturing.is_some() || window.pending.is_some());
    if esc_cancels {
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            });
        });
        window.capturing = None;
        window.pending = None;
        window.message = None;
    } else if let (Some(id), Some(binding)) = (window.capturing, pressed) {
        capture(app, &mut window, id, binding);
    }
    let mut handler = std::mem::take(&mut app.prefs_modal);
    if !handler.is_open() {
        handler.open();
    }
    // While a key is being chosen, nothing may close the window: not Esc (the event is
    // taken above), not the backdrop, not the title's close button.
    let choosing = window.capturing.is_some() || window.pending.is_some();
    handler = handler.allow_escape(!choosing);
    handler.ui(
        ctx,
        || naves_ui::modal::ModalWrapper::new("Settings"),
        |ui| content(app, &mut window, ui),
    );
    app.prefs_modal = handler;
    if !app.prefs_modal.is_open() {
        return; // closed: the window goes with it
    }
    app.prefs_window = Some(window);
}

/// The modal's body: the tabs and their content.
fn content(app: &mut NavesApp, window: &mut PrefsWindow, ui: &mut egui::Ui) {
    ui.set_width(640.0);
    ui.set_min_height(420.0);
    ui.label("These apply to every project. Each project's own values are in level 0.");
    problems_ui(app, ui);
    ui.add_space(8.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(130.0);
            for (tab, name) in PrefsTab::ALL {
                let selected = window.tab == tab;
                let text = if selected {
                    RichText::new(name).strong()
                } else {
                    RichText::new(name)
                };
                let r = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
                if selected {
                    let bar = egui::Rect::from_min_size(
                        egui::pos2(r.rect.left() - 8.0, r.rect.top()),
                        egui::vec2(3.0, r.rect.height()),
                    );
                    ui.painter()
                        .rect_filled(bar, 0.0, super::theme::active(ui.visuals()));
                }
                if r.has_focus() {
                    ui.painter().rect_stroke(
                        r.rect.expand(2.0),
                        2.0,
                        egui::Stroke::new(2.0, super::theme::active(ui.visuals())),
                        egui::StrokeKind::Outside,
                    );
                }
                r.widget_info(|| {
                    WidgetInfo::selected(egui::Role::Tab, true, selected, name.to_string())
                });
                if r.clicked() {
                    window.tab = tab;
                    window.origins = None;
                    window.copied = false;
                    window.clis = None;
                    window.chat_agents = None;
                }
            }
        });
        ui.separator();
        ui.vertical(|ui| match window.tab {
            PrefsTab::Keyboard => keyboard_tab(app, window, ui),
            PrefsTab::Map => map_tab(app, ui),
            PrefsTab::ExternalTools => tools_tab(app, window, ui),
            PrefsTab::Models => models_tab(app, window, ui),
            PrefsTab::Agent => agent_tab(app, window, ui),
        });
    });
}

/// What is wrong with the file, and the last failed save.
fn problems_ui(app: &NavesApp, ui: &mut egui::Ui) {
    if let Some(error) = &app.prefs_error {
        ui.colored_label(
            problem(ui.visuals()),
            format!("The settings file is damaged: {error}. It is left as it is. Changes hold until you close Náves and are not saved."),
        );
    }
    if let Some(error) = &app.prefs_save_error {
        ui.colored_label(problem(ui.visuals()), error);
    }
}

/// A key was pressed while a row listens.
fn capture(app: &mut NavesApp, window: &mut PrefsWindow, id: &'static str, binding: Binding) {
    if let Some(reason) = why_not(binding) {
        window.message = Some(reason.to_string());
        return; // it keeps listening
    }
    window.message = None;
    if let Some(other) = app.bindings.conflict(binding, id) {
        window.pending = Some(Pending { binding, id, other });
    } else {
        app.bindings.set(id, binding);
        app.save_shortcuts();
    }
    window.capturing = None;
}

/// "R is Scale in every level." or "S is Smooth in Terrain."
fn conflict_text(binding: Binding, other: &Shortcut) -> String {
    match other.scope {
        Scope::Everywhere => format!("{binding} is {} in every level.", other.label),
        Scope::Level(level) => format!("{binding} is {} in {}.", other.label, level.name()),
    }
}

fn keyboard_tab(app: &mut NavesApp, window: &mut PrefsWindow, ui: &mut egui::Ui) {
    for note in app
        .binding_notes
        .iter()
        .chain(app.bindings.duplicates().iter())
    {
        ui.colored_label(problem(ui.visuals()), note);
    }
    if let Some(message) = &window.message {
        ui.colored_label(problem(ui.visuals()), message);
    }
    if let Some(pending) = window.pending {
        ui.horizontal(|ui| {
            ui.label(conflict_text(pending.binding, pending.other));
            if ui.button("Replace").clicked() {
                app.bindings.clear(pending.other.id);
                app.bindings.set(pending.id, pending.binding);
                app.save_shortcuts();
                window.pending = None;
            }
            if ui.button("Cancel").clicked() {
                window.pending = None;
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label("Search shortcuts");
        ui.text_edit_singleline(&mut window.search);
    });
    ui.add_space(6.0);
    let needle = window.search.trim().to_lowercase();
    let mut groups: Vec<(String, Vec<&'static Shortcut>)> = Vec::new();
    let listed = |s: &&Shortcut| {
        shortcuts::action_built(s.action, app)
            && (needle.is_empty() || s.label.to_lowercase().contains(&needle))
    };
    groups.push((
        "Everywhere".to_string(),
        SHORTCUTS
            .iter()
            .filter(|s| s.scope == Scope::Everywhere)
            .filter(listed)
            .collect(),
    ));
    for def in &app.levels {
        let rows: Vec<&Shortcut> = SHORTCUTS
            .iter()
            .filter(|s| s.scope == Scope::Level(def.level))
            .filter(listed)
            .collect();
        groups.push((def.level.name().to_string(), rows));
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .max_height(330.0)
        .show(ui, |ui| {
            for (name, rows) in groups.into_iter().filter(|(_, r)| !r.is_empty()) {
                ui.label(RichText::new(&name).strong());
                egui::Grid::new(("rows", name.as_str()))
                    .num_columns(3)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        for s in rows {
                            row(app, window, ui, s);
                        }
                    });
                ui.add_space(8.0);
            }
        });
    ui.add_space(6.0);
    if ui.button("Reset all to defaults").clicked() {
        app.bindings.reset_all();
        app.save_shortcuts();
    }
}

fn row(app: &mut NavesApp, window: &mut PrefsWindow, ui: &mut egui::Ui, s: &'static Shortcut) {
    ui.label(s.label);
    let key = app
        .bindings
        .key_of(s.id)
        .map_or_else(|| "no key".to_string(), |b| b.to_string());
    let listening = window.capturing == Some(s.id);
    let text = if listening { "Press a key" } else { &key };
    let locked = fixed(s.action);
    let response = ui.add_enabled(
        !locked,
        egui::Button::new(text).min_size(egui::vec2(110.0, 0.0)),
    );
    response.widget_info(|| {
        WidgetInfo::labeled(
            egui::Role::Button,
            !locked,
            format!("{} shortcut, {text}", s.label),
        )
    });
    if locked {
        response
            .clone()
            .on_disabled_hover_text("This key cannot be changed.");
    }
    if response.clicked() {
        window.capturing = Some(s.id);
        window.pending = None;
        window.message = None;
    }
    if app.bindings.is_changed(s) {
        ui.horizontal(|ui| {
            ui.label("changed");
            if ui.button("Reset").clicked() {
                app.bindings.reset(s.id);
                app.save_shortcuts();
            }
        });
    } else {
        ui.label("");
    }
    ui.end_row();
}

fn map_tab(app: &mut NavesApp, ui: &mut egui::Ui) {
    let mut changed = false;
    let map = &mut app.prefs.map;
    changed |= ui
        .checkbox(
            &mut map.invert_zoom,
            "Invert the zoom direction of the wheel",
        )
        .changed();
    ui.horizontal(|ui| {
        ui.label("Other levels are drawn at");
        changed |= ui
            .add(
                egui::DragValue::new(&mut map.fade_percent)
                    .range(0..=100)
                    .suffix(" %"),
            )
            .changed();
    });
    ui.horizontal(|ui| {
        ui.label("Interface scale");
        changed |= ui
            .add(
                egui::DragValue::new(&mut map.interface_scale)
                    .range(0.5..=3.0)
                    .speed(0.05)
                    .fixed_decimals(2),
            )
            .changed();
    });
    changed |= ui
        .checkbox(&mut map.no_unfold_animation, "Unfold without animation")
        .changed();
    ui.horizontal(|ui| {
        ui.label("Theme");
        for (choice, name) in [
            (ThemeChoice::Dark, "Dark"),
            (ThemeChoice::Light, "Light"),
            (ThemeChoice::System, "Same as the system"),
        ] {
            changed |= ui.radio_value(&mut map.theme, choice, name).changed();
        }
    });
    ui.add_space(8.0);
    changed |= brush_section(&mut map.brush, &app.prefs_notes, ui);
    ui.add_space(8.0);
    ui.label(RichText::new("A project opens with").strong());
    ui.horizontal(|ui| {
        ui.label("Base map");
        egui::ComboBox::from_id_salt("start-base")
            .selected_text(
                BASE_MAPS
                    .iter()
                    .find(|(o, _)| overlay_id(*o) == map.start_base)
                    .map_or("Relief", |(_, name)| *name),
            )
            .show_ui(ui, |ui| {
                for (overlay, name) in BASE_MAPS {
                    changed |= ui
                        .selectable_value(
                            &mut map.start_base,
                            overlay_id(overlay).to_string(),
                            name,
                        )
                        .changed();
                }
            });
    });
    let names: Vec<(MapLayer, &str, Level)> = app
        .levels
        .iter()
        .flat_map(|d| d.layers.iter().map(move |l| (l.layer, l.name, d.level)))
        .collect();
    for (layer, name, _) in names {
        let mut on = map.start_layers.iter().any(|id| id == layer.id());
        if ui.checkbox(&mut on, name).changed() {
            map.start_layers.retain(|id| id != layer.id());
            if on {
                map.start_layers.push(layer.id().to_string());
            }
            changed = true;
        }
    }
    if changed {
        app.save_prefs();
    }
}

/// The brushes' defaults of the Map tab, and what the settings file had that could not be used; `true` when
/// something was changed.
fn brush_section(brush: &mut BrushPrefs, notes: &[String], ui: &mut egui::Ui) -> bool {
    let mut changed = false;
    ui.label(RichText::new("Terrain brushes").strong());
    for (label, value, range, suffix, speed) in [
        ("Radius", &mut brush.radius_m, RADIUS_M, " m", 0.5),
        (
            "Raise and lower by",
            &mut brush.raise_m,
            STRENGTH_RAISE_M,
            " m",
            0.05,
        ),
    ] {
        ui.horizontal(|ui| {
            ui.label(label);
            changed |= ui
                .add(
                    egui::DragValue::new(value)
                        .range(range)
                        .suffix(suffix)
                        .speed(speed),
                )
                .changed();
        });
    }
    ui.horizontal(|ui| {
        ui.label("Smooth and flatten strength");
        let mut percent = (brush.strength * 100.0).round();
        if ui
            .add(
                egui::DragValue::new(&mut percent)
                    .range(1.0..=100.0)
                    .suffix(" %")
                    .fixed_decimals(0),
            )
            .changed()
        {
            brush.strength = percent / 100.0;
            changed = true;
        }
    });
    for note in notes {
        ui.colored_label(problem(ui.visuals()), note);
    }
    changed
}

fn origin_words(from: Origin) -> String {
    match from {
        Origin::Environment => "From an environment variable".to_string(),
        Origin::Settings => "From the settings".to_string(),
        Origin::Found => "Found by searching".to_string(),
        Origin::Missing => "Not found".to_string(),
    }
}

fn tools_tab(app: &mut NavesApp, window: &mut PrefsWindow, ui: &mut egui::Ui) {
    ui.label("An environment variable wins over these paths, and these over the search.");
    ui.add_space(6.0);
    let origins = window
        .origins
        .get_or_insert_with(|| (app.origins)(&app.prefs.tools))
        .clone();
    if window.paths.len() != origins.len() {
        window.paths = origins
            .iter()
            .map(|o| current_setting(app, o.tool))
            .collect();
    }
    let mut changed = None;
    egui::Grid::new("tools")
        .num_columns(2)
        .spacing([16.0, 12.0])
        .show(ui, |ui| {
            for (i, origin) in origins.iter().enumerate() {
                ui.label(RichText::new(origin.tool).strong());
                ui.vertical(|ui| {
                    ui.label(
                        origin
                            .path
                            .as_ref()
                            .map_or_else(|| "none".to_string(), |p| p.display().to_string()),
                    );
                    ui.label(RichText::new(origin_words(origin.from)).weak());
                    if let Some(text) = window.paths.get_mut(i) {
                        let r = ui.add(
                            egui::TextEdit::singleline(text)
                                .hint_text("Path in the settings")
                                .desired_width(340.0),
                        );
                        if r.changed() {
                            changed = Some((origin.tool, text.clone()));
                        }
                    }
                });
                ui.end_row();
            }
        });
    if let Some((tool, text)) = changed {
        set_tool_path(app, tool, &text);
        window.origins = None;
        app.save_prefs();
    }
    if let Some(error) = &app.prefs_save_error {
        ui.colored_label(problem(ui.visuals()), error);
    }
}

/// The languages that can be chosen: English, then the `columns` of the stringtables that the settings can store and
/// read back, and the `chosen` one. `original` is the column the translations are made from.
fn language_choices(columns: &[String], chosen: &str) -> Vec<String> {
    let mut languages = vec![DEFAULT_LANGUAGE.to_string()];
    languages.extend(
        columns
            .iter()
            .filter(|l| *l != "original" && *l != DEFAULT_LANGUAGE && is_language_name(l))
            .cloned(),
    );
    if !languages.iter().any(|l| l == chosen) {
        languages.push(chosen.to_string());
    }
    languages
}

/// The mods folder and the language of the in-game names. The models are read again after a change.
fn models_tab(app: &mut NavesApp, window: &mut PrefsWindow, ui: &mut egui::Ui) {
    let mut changed = false;
    let name = ui.label("Mods folder");
    let stored = app
        .prefs
        .models
        .mods_path
        .as_ref()
        .map_or_else(String::new, |p| p.display().to_string());
    // what is typed is kept as it is, so that a space can be typed; the settings get it trimmed
    let mut folder = window
        .mods_folder
        .take()
        .filter(|typed| typed.trim() == stored.trim())
        .unwrap_or(stored);
    let edit = ui
        .add(
            egui::TextEdit::singleline(&mut folder)
                .hint_text("Folder with mods that are not from the Workshop")
                .desired_width(420.0),
        )
        .labelled_by(name.id);
    if edit.changed() {
        let path = folder.trim();
        app.prefs.models.mods_path = (!path.is_empty()).then(|| PathBuf::from(path));
        changed = true;
    }
    window.mods_folder = Some(folder);
    ui.label(
        RichText::new(
            "Each folder in it that has an addons folder is a mod. A project stores only the name of \
             its folder.",
        )
        .weak(),
    );
    ui.add_space(12.0);
    let chosen = app.prefs.models.language.clone();
    let columns = app
        .browser
        .catalog()
        .map_or(&[][..], ModelCatalog::languages);
    let languages = language_choices(columns, &chosen);
    ui.horizontal(|ui| {
        let name = ui.label("Language of in-game names");
        egui::ComboBox::from_id_salt("language")
            .selected_text(&app.prefs.models.language)
            .show_ui(ui, |ui| {
                for language in languages {
                    changed |= ui
                        .selectable_value(
                            &mut app.prefs.models.language,
                            language.clone(),
                            language,
                        )
                        .changed();
                }
            })
            .response
            .labelled_by(name.id);
    });
    ui.label(RichText::new("Names a language lacks show in English.").weak());
    if changed {
        app.save_prefs();
    }
}

/// The state line: a dot and words, so that colour is never the only sign. With `whole` the words have the
/// colour of the dot (a failure).
pub(super) fn state_line(
    ui: &mut egui::Ui,
    dot: &str,
    words: &str,
    colour: egui::Color32,
    whole: bool,
) {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Body.resolve(ui.style());
    job.append(
        &format!("{dot} "),
        0.0,
        egui::TextFormat::simple(font.clone(), colour),
    );
    let ink = if whole {
        colour
    } else {
        ui.visuals().text_color()
    };
    job.append(words, 0.0, egui::TextFormat::simple(font, ink));
    let r = ui.add(egui::Label::new(job));
    // the sign is in the words for screen readers too: it says what the colour says
    let said = format!("{dot} {words}");
    r.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, said.clone()));
}

/// Says the state of the connection in a line.
fn agent_state_line(app: &NavesApp, ui: &mut egui::Ui) {
    let damaged = app.prefs_error.is_some();
    if let Some(reason) = &app.agent_error {
        state_line(
            ui,
            "▲",
            &format!("Could not open the connection: {reason}. Agents cannot use this window."),
            problem(ui.visuals()),
            true,
        );
    } else if damaged {
        state_line(
            ui,
            "○",
            "Off: the settings file is damaged, so agents stay off.",
            problem(ui.visuals()),
            true,
        );
    } else if app.agent.as_ref().is_some_and(AgentServer::stopped) {
        state_line(
            ui,
            "▲",
            "The connection stopped. Switch it off and on to open it again.",
            problem(ui.visuals()),
            true,
        );
    } else if app.agent.is_some() {
        state_line(
            ui,
            "●",
            "On: programs you run can use this window.",
            active(ui.visuals()),
            false,
        );
    } else {
        state_line(
            ui,
            "○",
            "Off: no client can reach this window.",
            ui.visuals().text_color(),
            false,
        );
    }
}

fn agent_tab(app: &mut NavesApp, window: &mut PrefsWindow, ui: &mut egui::Ui) {
    // the text is held to the tab's width: the window is 640 px, the tab list and its separator take the rest
    ui.set_max_width(480.0);
    let ctx = ui.ctx().clone();
    super::prefs_agents::section(app, window, ui);
    ui.add_space(10.0);
    ui.separator();
    ui.add_space(6.0);
    let mut on = app.prefs.agent.editor_access;
    let damaged = app.prefs_error.is_some();
    if ui
        .add_enabled(
            !damaged,
            egui::Checkbox::new(&mut on, "Let agents use the editor"),
        )
        .changed()
    {
        app.set_agent_access(&ctx, on);
        window.copied = false;
    }
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 22,
            ..egui::Margin::ZERO
        })
        .show(ui, |ui| {
            ui.label(
                RichText::new(
                    "An MCP client you run can read the project, move the view and edit roads in this window. \
                     Ctrl+Z undoes its edits.",
                )
                .weak(),
            );
        });
    ui.add_space(8.0);
    agent_state_line(app, ui);
    ui.add_space(8.0);
    if app.agent.is_none() && app.agent_error.is_none() {
        ui.label(
            RichText::new("Agents can be added now; they reach the editor once you switch it on.")
                .weak(),
        );
        ui.add_space(4.0);
    }
    ui.label(RichText::new("Use Náves from an agent you start yourself").strong());
    ui.add_space(4.0);
    agent_rows(app, window, ui);
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "This adds naves mcp --attach to the agent's own settings. An agent started in a project folder finds \
             the editor that has that project open.",
        )
        .weak(),
    );
    ui.add_space(12.0);
    ui.label(RichText::new("Other clients").strong());
    ui.horizontal(|ui| {
        let text = if window.copied {
            "Copied"
        } else {
            "Copy connection"
        };
        let r = ui.button(text);
        if r.clicked() {
            ui.ctx()
                .copy_text(AgentServer::connection_json(app.search_path.as_deref()));
            window.copied = true;
        } else if window.copied && !r.hovered() && !r.has_focus() {
            window.copied = false;
        }
        ui.label(RichText::new("Paste it into the client's user settings.").weak());
    });
}

/// Where one agent's "Add" stands.
#[derive(Debug, Default)]
enum Adding {
    /// Not asked yet.
    #[default]
    Idle,
    /// The commands run on the agent runtime's blocking pool.
    Running(mpsc::Receiver<Result<(), String>>),
    /// The entry is in the agent's settings.
    Done,
    /// The agent's own command said no.
    Failed(String),
}

impl Adding {
    /// Takes the answer of a command that has ended.
    fn poll(&mut self) {
        let Self::Running(rx) = self else { return };
        match rx.try_recv() {
            Ok(Ok(())) => *self = Self::Done,
            Ok(Err(reason)) => *self = Self::Failed(reason),
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                *self = Self::Failed("The command ended without an answer.".to_string());
            }
        }
    }
}

/// One row per agent CLI: installed ones first (in the table's order), then the missing ones.
fn agent_rows(app: &mut NavesApp, window: &mut PrefsWindow, ui: &mut egui::Ui) {
    let found = window
        .clis
        .get_or_insert_with(|| {
            CLIS.iter()
                .map(|cli| register::find_in(cli, app.search_path.as_deref()))
                .collect()
        })
        .clone();
    for state in &mut window.adds {
        state.poll();
    }
    let installed = (0..CLIS.len()).filter(|&i| found.get(i).is_some_and(Option::is_some));
    let missing = (0..CLIS.len()).filter(|&i| found.get(i).is_some_and(Option::is_none));
    let mut clicked = None;
    egui::Grid::new("agent_clis")
        .num_columns(2)
        .spacing([16.0, 8.0])
        .show(ui, |ui| {
            for i in installed.chain(missing) {
                let (Some(cli), Some(program)) = (CLIS.get(i), found.get(i)) else {
                    continue;
                };
                if program.is_none() {
                    ui.label(RichText::new(cli.name).weak());
                    ui.label(RichText::new("Not installed").weak());
                    ui.end_row();
                    continue;
                }
                ui.label(RichText::new(cli.name).strong());
                ui.horizontal(|ui| {
                    // a long reason wraps inside the tab instead of widening the window
                    ui.set_max_width(340.0);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    let state = window.adds.get(i);
                    let running = matches!(state, Some(Adding::Running(_)));
                    let text = match state {
                        Some(Adding::Running(_)) => "Adding…",
                        Some(Adding::Done) => "Add again",
                        _ => "Add",
                    };
                    if ui.add_enabled(!running, egui::Button::new(text)).clicked() {
                        clicked = Some(i);
                    }
                    match state {
                        Some(Adding::Done) => {
                            state_line(
                                ui,
                                "✓",
                                "In your user settings.",
                                ui.visuals().text_color(),
                                false,
                            );
                        }
                        Some(Adding::Failed(reason)) => {
                            state_line(ui, "▲", reason, problem(ui.visuals()), true);
                        }
                        _ => {}
                    }
                });
                ui.end_row();
            }
        });
    if let Some((i, Some(program))) = clicked.map(|i| (i, found.get(i).cloned().flatten())) {
        start_add(app, window, i, program, ui.ctx());
    }
}

/// Runs the add of agent `i` on the agent runtime's blocking pool; the window polls for the answer.
fn start_add(
    app: &mut NavesApp,
    window: &mut PrefsWindow,
    i: usize,
    program: PathBuf,
    ctx: &egui::Context,
) {
    let (Some(cli), Some(slot)) = (CLIS.get(i), window.adds.get_mut(i)) else {
        return;
    };
    let cli = *cli;
    let naves = register::naves_command_in(app.search_path.as_deref());
    let (tx, rx) = mpsc::channel();
    match app.agent_runtime.handle() {
        Ok(handle) => {
            let ctx = ctx.clone();
            drop(handle.spawn_blocking(move || {
                // the receiver is gone when the window was closed meanwhile; nobody waits for the answer then
                let _ = tx.send(register::add(&cli, &program, &naves));
                ctx.request_repaint();
            }));
            *slot = Adding::Running(rx);
        }
        Err(reason) => *slot = Adding::Failed(reason),
    }
}

fn tool_slot<'a>(app: &'a mut NavesApp, tool: &str) -> Option<&'a mut Option<PathBuf>> {
    let t = &mut app.prefs.tools;
    match tool {
        "Steam" => Some(&mut t.steam_root),
        "DayZ Tools" => Some(&mut t.dayz_tools),
        "DayZ" => Some(&mut t.dayz),
        "DayZ Server" => Some(&mut t.dayz_server),
        "Proton" => Some(&mut t.proton),
        _ => None,
    }
}

fn current_setting(app: &mut NavesApp, tool: &str) -> String {
    tool_slot(app, tool)
        .and_then(|s| s.as_ref())
        .map_or_else(String::new, |p| p.display().to_string())
}

fn set_tool_path(app: &mut NavesApp, tool: &str, text: &str) {
    if let Some(slot) = tool_slot(app, tool) {
        *slot = (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
    }
}

impl NavesApp {
    /// Saves after a change of the shortcuts: the table of overrides goes into the settings.
    pub(super) fn save_shortcuts(&mut self) {
        self.save_prefs();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_languages_that_can_be_stored_are_offered() {
        let columns =
            ["original", "english", "german", "chinese (simp.)", "Czech"].map(str::to_string);
        assert_eq!(
            language_choices(&columns, "french"),
            ["english", "german", "french"]
        );
    }
}
