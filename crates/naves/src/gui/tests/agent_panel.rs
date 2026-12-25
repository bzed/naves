// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The chat panel: opening and closing it, its side, its width and the place it shares with its neighbour.

use std::collections::BTreeMap;
use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use naves_core::prefs::{
    AgentCommand, ModelChoice, PanelSide, Preferences, ThemeChoice, default_path,
};
use naves_ui::CommandPaletteProvider;

use agent_client_protocol::v1::schema as v1;
use naves_core::prefs::ChosenValue;

use super::agent_chat;
use super::*;
use crate::agent::events::{AgentState, Event, QuestionOption, QuestionView};
use crate::gui::conversation::Entry;
use crate::gui::{agent_panel, agent_view, command_palette};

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

// The header: the picker for agent and model, and the line of the agent's other settings (spec 5.9).

/// The settings `vibe-acp` 3.1.5 answers `session/new` with (spec 5.9), cut to what the chat needs.
fn vibe() -> Vec<v1::SessionConfigOption> {
    use v1::SessionConfigOptionCategory as Category;
    let choice = |value: &str, name: &str| {
        v1::SessionConfigSelectOption::new(value.to_owned(), name.to_owned())
    };
    vec![
        v1::SessionConfigOption::select(
            "mode",
            "Mode",
            "accept_edits",
            vec![choice("ask", "Ask"), choice("accept_edits", "Accept edits")],
        )
        .category(Some(Category::Mode)),
        v1::SessionConfigOption::select(
            "model",
            "Model",
            "mistral-large-4",
            vec![
                choice("mistral-large-4", "Mistral Large 4"),
                choice("zai-glm-5-3", "GLM 5.3"),
                choice("deepseek-v4-flash", "DeepSeek V4.1 Flash"),
            ],
        )
        .category(Some(Category::Model)),
        v1::SessionConfigOption::select(
            "thinking",
            "Thinking",
            "high",
            vec![
                choice("off", "Off"),
                choice("low", "Low"),
                choice("high", "High"),
            ],
        )
        .category(Some(Category::Other("thinking".to_owned()))),
    ]
}

/// An app whose agent is the fake, calling itself Mistral Vibe and offering `options` as its settings, with the
/// chat panel open beside the stack of its side and its conversation started: wide enough that the panel is not
/// sharing its place, so that what the header draws is inside the panel's own place.
fn with_the_agent(options: Vec<v1::SessionConfigOption>) -> agent_chat::Chat {
    let mut c = agent_chat::chat_with(false, move |_| {
        agent_chat::fake_named("Mistral Vibe", true, options, || {})
    });
    c.h.set_size(egui::vec2(WIDE.0, WIDE.1));
    c.app_mut().prefs.agent.agents[0].name = "Mistral Vibe".to_string();
    c.app_mut().chat_ui.open = true;
    c.h.run_steps(2);
    c.say("hello");
    c
}

/// The menus of the chat panel's header, in the order they stand: the picker of the first line, then the agent's
/// other settings. The window has menus besides them, which are none of this test's business.
fn header_menus<'a>(h: &'a Harness<'_, NavesApp>) -> Vec<egui_kittest::Node<'a>> {
    let panel = h.state().seen_chat_rect;
    h.get_all_by_role(Role::ComboBox)
        .filter(|node| panel.contains_rect(node.rect()))
        .collect()
}

/// What the header's picker shows, as screen readers read it: the agent's name and the model's.
fn picker_text(h: &Harness<'_, NavesApp>) -> Option<String> {
    header_menus(h)
        .into_iter()
        .filter_map(|node| node.value())
        .find(|value| value.contains("Mistral Vibe"))
}

/// What the menus of the header show, in the order they stand.
fn menu_values(h: &Harness<'_, NavesApp>) -> Vec<String> {
    header_menus(h)
        .into_iter()
        .filter_map(|node| node.value())
        .filter(|value| !value.contains("Mistral Vibe"))
        .collect()
}

/// The picker's top edge, so that a test can tell the first line from the second.
fn picker_top(h: &Harness<'_, NavesApp>) -> f32 {
    header_menus(h)
        .into_iter()
        .find(|node| node.value().is_some_and(|v| v.contains("Mistral Vibe")))
        .expect("the header has the picker")
        .rect()
        .min
        .y
}

/// Steps until the fake agent was asked to change a setting, and returns what it was asked. The request reaches
/// it on other threads, after no fixed number of frames.
fn sent_to(c: &mut agent_chat::Chat) -> Vec<(String, v1::SessionConfigOptionValue)> {
    let sets = Arc::clone(&c.fake.sets);
    step_until(&mut c.h, |_| !sets.lock().unwrap().is_empty());
    sets.lock().unwrap().clone()
}

/// Opens the picker's menu.
fn open_the_picker(h: &mut Harness<'_, NavesApp>) {
    header_menus(h)
        .into_iter()
        .find(|node| node.value().is_some_and(|v| v.contains("Mistral Vibe")))
        .expect("the header has the picker")
        .click();
    h.run_steps(2);
}

// The agent starts with the panel, so that its models and settings are in the header before the first message.

/// [`with_the_agent`] with the panel still closed: what the panel does when it is opened (spec 5.6).
fn the_agent_before_the_panel_opens(options: Vec<v1::SessionConfigOption>) -> agent_chat::Chat {
    let mut c = agent_chat::chat_with(false, move |_| {
        agent_chat::fake_named("Mistral Vibe", true, options, || {})
    });
    c.h.set_size(egui::vec2(WIDE.0, WIDE.1));
    c.app_mut().prefs.agent.agents[0].name = "Mistral Vibe".to_string();
    c.h.run_steps(2);
    c
}

#[test]
fn opening_the_chat_starts_the_agent_and_offers_its_models() {
    let mut c = the_agent_before_the_panel_opens(vibe());
    assert!(
        c.app().agent_client.is_none(),
        "nothing runs while the panel is closed"
    );
    open_the_panel(&mut c.h);
    // the session opens by itself: no message was sent
    step_until(&mut c.h, |h| h.state().chat.state == AgentState::Ready);
    assert!(
        c.fake.prompts.lock().unwrap().is_empty(),
        "no message was sent"
    );
    let shown = picker_text(&c.h).expect("the header has the picker");
    assert!(
        shown.contains("Mistral Large 4"),
        "the model of the session stands in the header: {shown}"
    );
    // the menu of the picker lists the models the agent offered
    open_the_picker(&mut c.h);
    for model in ["GLM 5.3", "DeepSeek V4.1 Flash"] {
        assert!(
            c.h.query_by_label(model).is_some(),
            "{model} is not in the picker's menu"
        );
    }
}

#[test]
fn an_agent_that_stopped_is_not_started_again_by_itself() {
    let mut c = the_agent_before_the_panel_opens(vibe());
    open_the_panel(&mut c.h);
    step_until(&mut c.h, |h| h.state().chat.state == AgentState::Ready);
    // the agent ends the way Stop ends it; the panel stays open
    c.app_mut().agent_stop();
    step_until(&mut c.h, |h| h.state().agents_stopping.is_empty());
    assert!(c.app().agent_client.is_none(), "the agent is gone");
    let said = c.app().chat.entries.len();
    c.h.run_steps(60);
    assert!(
        c.app().agent_client.is_none(),
        "the panel does not start the agent again by itself"
    );
    assert_eq!(
        c.app().chat.entries.len(),
        said,
        "a start that was tried again would say why it failed: {:?}",
        c.app().chat.entries
    );
    assert_eq!(
        c.app().chat.state,
        AgentState::Stopped,
        "the agent stays stopped until the next message or Start again"
    );
}

#[test]
fn no_agent_set_up_starts_nothing_and_says_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (mut h, _) = started(root.path(), WIDE, None);
    open_the_panel(&mut h);
    h.run_steps(10);
    assert!(h.state().agent_client.is_none(), "nothing was started");
    assert!(
        h.state().chat.entries.is_empty(),
        "no note was pushed: {:?}",
        h.state().chat.entries
    );
}

#[test]
fn a_closed_chat_starts_no_agent() {
    let mut c = the_agent_before_the_panel_opens(vibe());
    assert!(!c.app().chat_ui.open, "the panel is closed");
    c.h.run_steps(60);
    assert!(
        c.app().agent_client.is_none(),
        "a closed panel starts no agent"
    );
    assert!(c.app().agent_fake.is_some(), "the fake was never started");
    assert!(
        c.app().chat.entries.is_empty(),
        "nothing is said while the panel is closed: {:?}",
        c.app().chat.entries
    );
}

#[test]
fn the_header_shows_the_agent_its_model_and_the_other_settings() {
    let c = with_the_agent(vibe());
    let shown = picker_text(&c.h).expect("the header has the picker");
    assert!(shown.contains("Mistral Vibe"), "{shown}");
    assert!(shown.contains("Mistral Large 4"), "{shown}");

    // the second line: thinking first, then mode, each with its value, and New chat at the right end
    for label in ["Thinking", "Mode"] {
        assert!(c.h.query_by_label(label).is_some(), "{label} is missing");
    }
    let values = menu_values(&c.h);
    for value in ["High", "Accept edits"] {
        assert!(values.iter().any(|v| v == value), "{value} in {values:?}");
    }
    assert!(
        values.iter().position(|v| v == "High") < values.iter().position(|v| v == "Accept edits"),
        "thinking comes first: {values:?}"
    );
    // each name stands in front of its value, as the spec draws it ("Thinking High ▼")
    for (label, value) in [("Thinking", "High"), ("Mode", "Accept edits")] {
        let name = c.h.get_by_label(label).rect();
        let menu = header_menus(&c.h)
            .into_iter()
            .find(|node| node.value().as_deref() == Some(value))
            .expect("the menu of the setting")
            .rect();
        assert!(
            name.max.x <= menu.min.x,
            "{label} {name:?} is not in front of {value} {menu:?}"
        );
    }
    let new_chat = c.h.get_by_role_and_label(Role::Button, "New chat").rect();
    assert!(
        new_chat.min.y > picker_top(&c.h),
        "New chat stands on the second line: {new_chat:?}"
    );
}

#[test]
fn choosing_a_model_changes_the_agents_model() {
    let mut c = with_the_agent(vibe());
    open_the_picker(&mut c.h);
    c.h.get_by_label("GLM 5.3").click();
    // the header follows once the agent has answered, which takes other threads and no fixed number of frames
    step_until(&mut c.h, |h| {
        picker_text(h).is_some_and(|shown| shown.contains("GLM 5.3"))
    });
    let sent = c.fake.sets.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "model");
    assert_eq!(
        sent[0].1,
        v1::SessionConfigOptionValue::value_id("zai-glm-5-3")
    );
    // what the user picked is remembered for the agent's next session
    let agent = &c.app().prefs.agent.agents[0];
    assert_eq!(
        agent.chosen.get("model"),
        Some(&ChosenValue::Value("zai-glm-5-3".into()))
    );
}

#[test]
fn choosing_a_thinking_level_changes_it() {
    let mut c = with_the_agent(vibe());
    c.h.get_all_by_role(Role::ComboBox)
        .find(|node| node.value().as_deref() == Some("High"))
        .expect("the Thinking menu shows its value")
        .click();
    c.h.run_steps(2);
    c.h.get_by_label("Low").click();
    let sent = sent_to(&mut c);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "thinking");
    assert_eq!(sent[0].1, v1::SessionConfigOptionValue::value_id("low"));
    let agent = &c.app().prefs.agent.agents[0];
    assert_eq!(
        agent.chosen.get("thinking"),
        Some(&ChosenValue::Value("low".into()))
    );
}

#[test]
fn the_settings_wait_for_the_turn_to_end() {
    let mut c = with_the_agent(vibe());
    c.app_mut().chat.state = AgentState::Working;
    c.h.run_steps(2);
    let menus = header_menus(&c.h);
    assert_eq!(menus.len(), 3, "the picker and two menus");
    for menu in &menus {
        assert!(
            menu.accesskit_node().is_disabled(),
            "a menu is disabled while a turn runs"
        );
    }
    // egui holds a tooltip back for half a second after the pointer moved: at 0.25 s a step, ten steps are
    // enough for the one of a menu to be drawn
    menus[0].hover();
    c.h.run_steps(10);
    assert!(
        c.h.query_by_value("Change it when the turn is over")
            .is_some(),
        "the hover text of a menu while a turn runs"
    );
}

#[test]
fn without_settings_the_header_shows_the_name_and_new_chat() {
    let c = with_the_agent(Vec::new());
    assert_eq!(picker_text(&c.h).as_deref(), Some("Mistral Vibe"));
    for label in ["Thinking", "Mode"] {
        assert!(c.h.query_by_label(label).is_none(), "{label}");
    }
    let new_chat = c.h.get_by_role_and_label(Role::Button, "New chat").rect();
    assert!(
        new_chat.min.y > picker_top(&c.h),
        "New chat stands on the second line, under the name: {new_chat:?}"
    );
}

#[test]
fn a_boolean_setting_is_a_checkbox() {
    let mut c = with_the_agent(vec![v1::SessionConfigOption::boolean(
        "fast",
        "Answer fast",
        true,
    )]);
    let checkbox = c.h.get_by_role_and_label(Role::CheckBox, "Answer fast");
    checkbox.click();
    let sent = sent_to(&mut c);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "fast");
    assert_eq!(sent[0].1, v1::SessionConfigOptionValue::boolean(false));
}

#[test]
fn choosing_a_model_of_another_agent_switches_to_it() {
    let mut c = with_the_agent(vibe());
    // the agent the test switches to, with the models it offered the last time it ran
    c.app_mut().prefs.agent.agents.push(AgentCommand {
        id: "other".into(),
        name: "Other".into(),
        command: "other-agent".into(),
        args: Vec::new(),
        chosen: BTreeMap::default(),
        models: vec![ModelChoice {
            value: "m1".into(),
            name: "Other Model".into(),
        }],
    });
    let (second, stream) = agent_chat::fake_named("Other", true, others(), || {});
    c.app_mut().agent_fake = Some(stream);
    open_the_picker(&mut c.h);
    c.h.get_by_label("Other Model").click();
    c.h.run_steps(3);
    // the chat talks to the other agent from now on, and the model it was given is remembered for it
    assert_eq!(c.app().prefs.agent.use_agent.as_deref(), Some("other"));
    assert_eq!(
        c.app().prefs.agent.agents[1].chosen.get("model"),
        Some(&ChosenValue::Value("m1".into()))
    );
    // and its session opens with that model
    step_until(&mut c.h, |_| !second.sets.lock().unwrap().is_empty());
    let sent = second.sets.lock().unwrap().clone();
    assert_eq!(sent[0].0, "model");
    assert_eq!(sent[0].1, v1::SessionConfigOptionValue::value_id("m1"));
}

/// The settings of the agent the test switches to: a model select that offers the remembered model.
fn others() -> Vec<v1::SessionConfigOption> {
    use v1::SessionConfigOptionCategory as Category;
    vec![
        v1::SessionConfigOption::select(
            "model",
            "Model",
            "m1",
            vec![v1::SessionConfigSelectOption::new(
                "m1".to_owned(),
                "Other Model".to_owned(),
            )],
        )
        .category(Some(Category::Model)),
    ]
}

#[test]
fn the_current_model_carries_the_check_mark() {
    let mut c = with_the_agent(vibe());
    open_the_picker(&mut c.h);
    let current = format!("{} Mistral Large 4", agent_view::DONE);
    let marked = c.h.get_by_label(&current);
    assert_eq!(
        marked.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "the model the agent answers with is the chosen one, also in words for screen readers"
    );
    let other = c.h.get_by_label("GLM 5.3");
    assert_eq!(
        other.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
}
