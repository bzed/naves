// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The chat panel: opening and closing it, its side, its width and the place it shares with its neighbour.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use naves_core::prefs::{PanelSide, Preferences, ThemeChoice, default_path};
use naves_ui::CommandPaletteProvider;

use super::*;
use crate::agent::events::{AgentState, Event, QuestionOption, QuestionView};
use crate::gui::conversation::Entry;
use crate::gui::{agent_panel, command_palette};

/// A window wide enough for the chat to stand beside its neighbour, and one narrow enough that it has to
/// share its place: 1600 - 300 - 56 - 230 - 400 leaves the map 614 px, 1100 leaves it 114.
const WIDE: (f32, f32) = (1600.0, 900.0);
const NARROW: (f32, f32) = (1100.0, 800.0);

/// The settings file of the test app, below `root`.
fn settings_file(root: &Path) -> PathBuf {
    default_path(&root.join("config/naves"))
}

fn prefs(path: &Path) -> Preferences {
    Preferences::load(path).unwrap()
}

/// An app with its settings in a file below `root`, in a window of `size`, with `text` in the settings file.
fn started(
    root: &Path,
    size: (f32, f32),
    text: Option<&str>,
) -> (Harness<'static, NavesApp>, PathBuf) {
    let dir = project(root);
    let path = settings_file(root);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    if let Some(text) = text {
        std::fs::write(&path, text).unwrap();
    }
    let app = app(root, &dir).with_preferences(path.clone());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| crate::gui::theme::apply_theme(ctx, ThemeChoice::Dark))
        .with_size(size)
        .build_ui_state(
            |ui, app: &mut NavesApp| {
                app.tick();
                app.show(ui);
            },
            app,
        );
    // the map's rectangle is what says how wide the map is
    step_until(&mut h, |h| h.state().seen_rect != egui::Rect::NOTHING);
    (h, path)
}

fn open_the_panel(h: &mut Harness<'_, NavesApp>) {
    h.get_by_role_and_label(Role::Button, "Agent").click();
    h.run_steps(3);
}

fn question() -> QuestionView {
    QuestionView {
        request: 7,
        title: "Run `curl` in the project folder?".to_string(),
        options: vec![
            QuestionOption {
                id: "once".to_string(),
                name: "Allow once".to_string(),
                kind: "allow_once".to_string(),
            },
            QuestionOption {
                id: "always".to_string(),
                name: "Always allow".to_string(),
                kind: "allow_always".to_string(),
            },
            QuestionOption {
                id: "no".to_string(),
                name: "Reject".to_string(),
                kind: "reject_once".to_string(),
            },
        ],
    }
}

#[test]
fn the_toggle_opens_and_closes_the_panel() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), WIDE, None);
    assert!(!h.state().chat_ui.open);
    assert!(
        h.query_by_role_and_label(Role::Button, "Close").is_none(),
        "no panel yet"
    );
    open_the_panel(&mut h);
    assert!(h.state().chat_ui.open, "the toggle opens the panel");
    assert!(
        h.query_by_role_and_label(Role::Button, "Close").is_some(),
        "the header is there"
    );
    assert!(
        h.query_by_role_and_label(Role::Button, "Move to the other side")
            .is_some(),
        "the header can move the panel"
    );
    assert!(prefs(&path).agent.panel_open, "the choice is kept");

    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run_steps(3);
    assert!(!h.state().chat_ui.open, "✕ closes the panel");
    assert!(
        h.query_by_role_and_label(Role::Button, "Close").is_none(),
        "the panel is gone"
    );
    assert!(!prefs(&path).agent.panel_open, "the choice is kept");
}

#[test]
fn ctrl_e_opens_the_panel_with_the_cursor() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), WIDE, None);
    h.key_press_modifiers(Modifiers::CTRL, Key::E);
    h.run_steps(4);
    assert!(h.state().chat_ui.open, "Ctrl+E opens the panel");
    assert!(
        h.ctx.text_edit_focused(),
        "the cursor is in the field of the panel"
    );
    assert!(h.state().chat_ui.draft.is_empty(), "nothing is typed");
}

#[test]
fn the_panel_moves_to_the_other_side() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), WIDE, None);
    open_the_panel(&mut h);
    let right = h.state().seen_chat_rect;
    let map = h.state().seen_rect;
    assert!(
        right.min.x >= map.max.x,
        "the panel stands right of the map: {right:?} and {map:?}"
    );
    h.get_by_role_and_label(Role::Button, "Move to the other side")
        .click();
    h.run_steps(3);
    assert_eq!(h.state().chat_ui.side, PanelSide::Left);
    let left = h.state().seen_chat_rect;
    let map = h.state().seen_rect;
    assert!(
        left.max.x <= map.min.x,
        "outside the level panel, left of the map: {left:?} and {map:?}"
    );
    assert!(
        left.min.x < right.min.x,
        "the panel went to the other side: {left:?} was {right:?}"
    );
    assert_eq!(
        prefs(&path).agent.panel,
        PanelSide::Left,
        "the side is kept"
    );
}

#[test]
fn a_narrow_window_shares_the_slot() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), NARROW, None);
    open_the_panel(&mut h);
    let tabs: Vec<String> = h
        .get_all_by_role(Role::Tab)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    assert!(tabs.iter().any(|t| t == "Layers"), "{tabs:?}");
    assert!(tabs.iter().any(|t| t == "Agent"), "{tabs:?}");
    // the place shows the chat, since that is what was opened
    assert!(
        h.query_by_role_and_label(Role::Button, "Close").is_some(),
        "the chat is in the place it shares"
    );
    let narrow = h.state().seen_rect;
    assert!(
        narrow.width() >= 360.0 - 1.0,
        "the map keeps 360 px: {narrow:?}"
    );

    h.get_by_role_and_label(Role::Tab, "Layers").click();
    h.run_steps(3);
    assert_eq!(
        h.state().chat_ui.shared_tab,
        agent_panel::SharedTab::Neighbour,
        "the tab picks what the place shows"
    );
    assert!(
        h.query_by_role_and_label(Role::Button, "Close").is_none(),
        "the chat made room"
    );
    assert!(
        h.query_by_label("Relief").is_some(),
        "the stack is back in the place"
    );
    assert!(
        h.state().seen_rect.width() > narrow.width(),
        "the map gets the room of the wider stack back"
    );
}

#[test]
fn the_toggle_says_the_state() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), WIDE, None);
    assert!(
        h.query_by_role_and_label(Role::Button, "Agent").is_some(),
        "nothing runs"
    );
    h.state_mut().chat.apply(Event::State(AgentState::Working));
    h.run_steps(2);
    assert_eq!(agent_panel::toggle_state(h.state()).0, "Agent ●");
    assert!(
        h.query_by_role_and_label(Role::Button, "Agent, working")
            .is_some(),
        "the state in words for screen readers"
    );
    h.state_mut().chat.push(Entry::Question(question(), None));
    h.run_steps(2);
    assert_eq!(agent_panel::toggle_state(h.state()).0, "Agent ?");
    assert!(
        h.query_by_role_and_label(Role::Button, "Agent, a question waits")
            .is_some(),
        "the question in words for screen readers"
    );
}

/// Types `words` into whatever text field has the keyboard (the palette's search).
fn type_into_focused(h: &Harness<'_, NavesApp>, words: &str) {
    let focused = h
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .find(egui_kittest::Node::is_focused)
        .expect("the palette's search has the keyboard");
    focused.type_text(words);
}

#[test]
fn agent_chat_is_in_the_palette_and_rebindable() {
    let root = tempfile::tempdir().unwrap();
    let (h, _) = started(root.path(), WIDE, None);
    let mut provider = command_palette::Provider::new(h.state());
    let groups = provider.all_matching(&naves_ui::FuzzyQuery::new(String::new()));
    let texts: Vec<String> = groups
        .iter()
        .flatten()
        .map(|m| m.fuzzy_match.target().to_owned())
        .collect();
    for needle in [
        "Agent: open or close the chat",
        "Agent: move the chat to the other side",
    ] {
        assert!(
            texts.iter().any(|t| t == needle),
            "{needle} is not in the palette: {texts:?}"
        );
    }

    // picking the second entry moves the panel, as its row says
    let mut h = h;
    h.key_press_modifiers(Modifiers::CTRL, Key::P);
    h.run_steps(3);
    type_into_focused(&h, "other side");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().chat_ui.side, PanelSide::Left);

    // the panel's key can be changed like every other, and the default does nothing then
    let other = tempfile::tempdir().unwrap();
    let (mut h, _) = started(
        other.path(),
        WIDE,
        Some("[shortcuts]\n\"agent.chat\" = \"Ctrl+J\"\n"),
    );
    h.key_press_modifiers(Modifiers::CTRL, Key::E);
    h.run_steps(3);
    assert!(!h.state().chat_ui.open, "the default key was replaced");
    h.key_press_modifiers(Modifiers::CTRL, Key::J);
    h.run_steps(3);
    assert!(h.state().chat_ui.open, "the new key opens the panel");
}

#[test]
fn the_header_starts_a_conversation_over() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), WIDE, None);
    open_the_panel(&mut h);
    assert!(
        h.query_by_role_and_label(Role::Button, "New chat")
            .is_some(),
        "nothing was said yet, so the agent is not started again"
    );
    // a conversation of its own, with the same agent
    h.state_mut().chat.state = AgentState::Ready;
    h.state_mut()
        .chat
        .push(Entry::Note("Something was said.".into()));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "New chat").click();
    h.run_steps(2);
    assert!(
        h.state().chat.entries.is_empty(),
        "the conversation starts over"
    );
    // the agent is gone: the header starts it again instead, and the next message opens the conversation
    h.state_mut()
        .chat
        .push(Entry::Note("The agent ended.".into()));
    h.state_mut().chat.state = AgentState::Stopped;
    h.run_steps(2);
    assert!(
        h.query_by_role_and_label(Role::Button, "Start again")
            .is_some(),
        "the agent stopped"
    );
}

#[test]
fn the_panel_signs_are_in_the_font() {
    // a sign that no font of the editor has is drawn as a box, and the header and the rows would carry no
    // information then; `agent_view::SIGNS` holds every sign the panel draws
    let root = tempfile::tempdir().unwrap();
    let (h, _) = started(root.path(), WIDE, None);
    let font = egui::FontId::proportional(14.0);
    for sign in agent_panel::SIGNS
        .into_iter()
        .chain(crate::gui::agent_view::SIGNS)
    {
        assert!(
            h.ctx.fonts_mut(|f| f.has_glyphs(&font, sign)),
            "{sign:?} is not drawn"
        );
    }
}

#[test]
fn the_width_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, path) = started(root.path(), WIDE, None);
    open_the_panel(&mut h);
    let before = h.state().seen_chat_rect.width();
    assert!(
        (before - 400.0).abs() < 1.0,
        "the panel starts at the width of the settings: {before}"
    );
    // the panel's resize handle: the splitter at its inner edge, which runs up and down
    let handle = h
        .get_all_by_role(Role::Splitter)
        .find(|n| n.accesskit_node().orientation() == Some(egui::accesskit::Orientation::Vertical))
        .expect("the chat panel has a resize handle");
    handle.increment_accesskit();
    h.run_steps(3);
    let after = h.state().seen_chat_rect.width();
    assert!(after > before, "the handle makes the panel wider: {after}");
    assert!(
        (prefs(&path).agent.panel_width - after).abs() < 1.0,
        "the width is kept: {} against {after}",
        prefs(&path).agent.panel_width
    );

    // a narrow window where the chat shares its place does not cost the panel the width it was given
    h.set_size(egui::vec2(NARROW.0, NARROW.1));
    h.run_steps(3);
    assert!(
        (prefs(&path).agent.panel_width - after).abs() < 1.0,
        "a narrow window keeps the width"
    );
    h.set_size(egui::vec2(WIDE.0, WIDE.1));
    h.run_steps(3);
    let back = h.state().seen_chat_rect.width();
    assert!(
        (back - after).abs() < 1.0,
        "the panel comes back at its width: {back} against {after}"
    );
}
