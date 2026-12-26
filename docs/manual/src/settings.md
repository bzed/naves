<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Settings

The **Settings** button at the right end of the dock, or **F2**, opens a window that dims the rest. What is in it
belongs to you, not to the map: **it applies to every project**. It is stored per user in
`settings.toml` in Náves' configuration folder (`$XDG_CONFIG_HOME/naves`, normally `~/.config/naves`; on Windows
the `naves` folder of the user's configuration folder), never in a project's `naves.toml`, so that a project
stays the same for everyone who opens it. The vegetation (seed, density, altitude bands, fills) is a setting of the
map and so is in `naves.toml`, not here; see [Vegetation](vegetation.md). A project's own values are in level 0. Every change is saved as soon as
you make it. **Esc** closes the window.

## Keyboard

Every shortcut of the [table of defaults](shortcuts.md), grouped by level in the order of the stack. Only what is
built is listed. The box at the top searches the names.

- Click the key of a row: the button reads **Press a key**. The next key, with its modifiers, is the new one.
  **Esc** cancels. No shortcut fires meanwhile.
- A key that is already in use is never taken silently: the window says "R is Scale in every level." and asks
  **Replace** or **Cancel**. Replace leaves the other action with no key (its row says **no key**). The same key in two
  different levels is no conflict, but a key used everywhere conflicts with all levels.
- A changed row says **changed** and has its own **Reset**; **Reset all to defaults** is at the bottom.
- **Esc**, **Enter** and **F1** cannot be changed, so that a cancel and the way to the help always work. **Tab**
  and **Shift+Tab** cannot be assigned, so that the way through the panels always works. Ctrl+Tab and every other key
  can be.
- Any key the keyboard can produce is allowed, but the window only hears keys that egui has a name for. On a German
  keyboard the keys **ö**, **ü**, **ä** and **ß** have none: the button stays at "Press a key". The defaults avoid
  such keys.

## Map

- **Invert the zoom direction of the wheel.**
- **Other levels are drawn at** (40 % by default): how strongly the levels you are not working on fade.
- **Theme**: Dark (the default), Light, or Same as the system. The dark theme uses a colour-blind safe palette: problems are
  orange and always carry a ▲ and a word, notices are yellow with a ●, and what is on or selected is sky blue.
- **Interface scale**, from 0.5 to 3.
- **Terrain brushes**: the radius (20 m), the strength of Raise and Lower (2 m) and of Smooth and Flatten (50 %) a
  brush starts with; the bracket keys change them and the new values are kept. A value in `settings.toml` outside the limits
  (radius 0.5 to 500 m, raise 0.01 to 50 m, share 0.01 to 1) is replaced by its default, and this tab says so.
- **Ground brush** (`[map.ground_brush]`): the size of the [ground brush](gui.md#painting-the-ground) (4 m), the class
  it paints (`class`, `grass` unless the selector set another one, or `auto` for the eraser), whether Paint sets the
  class (`set_class`) and the edge (`set_edge`), and the width of the edge it sets: `edge_auto` for the project's
  `[ground] edge_m`, else `edge_m` itself in map metres (0 is a hard edge, up to 32). The Edge tool always sets the
  edge, whatever `set_edge` says. A radius outside 0.5 to 500 m, a class that is no class id and no `auto`, and a
  width outside 0 to 32 m are replaced by their defaults, and this tab says so.
- **Unfold without animation**: the stack's layers unfold in a tenth of a second; this switches the animation off.
- **A project opens with**: the base map and the layers that are switched on. Without a choice of yours, the Roads,
  Paths and Objects layers are on, so that the generated roads and objects show as soon as they are placed; switch them
  off to start with none.

The **Models** button of the 3D view is kept here too: while the buildings and props are drawn as plain boxes, the file
holds `plain_boxes = true`; switched back to their models, the key is taken out again. See
[Objects](gui.md#objects).

## External tools

The paths of Steam, DayZ Tools, DayZ, DayZ Server and Proton. Each row shows the path in use and where it
comes from: **From an environment variable**, **From the settings**, **Found by searching** or **Not found**.
An environment variable wins over a path you type here, and a path here over the search. A changed path reads the
road pieces and the models of the game again at once, and the next build uses it; see
[Installation](installation.md#external-tools).

## Models

- **Mods folder**: a folder that holds mods that are not from the Workshop, one folder each with an `addons` folder.
  A project can choose them ([level 0, Mods](gui.md#mods)) and stores only the folder name. None by default.
  Spaces around the path are dropped. A relative path is read from the folder Náves is started in, so give a full
  path.
- **Language of in-game names** (English by default): the language of the names and descriptions in the model browser.
  The choice holds the languages of the game and the chosen mods; a name that a language lacks shows in English.

A change reads the models again.

## Agent

**Agents for the chat** lists the agents the chat can start: a row for each, with the program it runs and its
arguments under the name. **Use** marks the one the chat starts; a fresh install has none.

- **Add** offers Claude Agent, Codex, Gemini CLI, Mistral Vibe and OpenCode, the ones found on your `PATH` first; the
  others say **not installed** and can be set up all the same. **Other program…** adds an empty row for any other
  ACP agent. An agent gets the id of its preset, or `custom-{n}` when that one is taken.
- **Change** unfolds a row's fields: the **Command** (the program's name or its full path) and one field per
  argument, with **Add argument**, and **×** to take one away. An argument is taken whole, spaces included, so
  nothing is split or quoted. A field left empty says nothing: that argument is not passed to the program and is not
  written to the settings.
- **Test** starts the agent, asks it who it is and ends it again. The row then says **✓** and its name and version,
  or **▲** and why it did not answer (the program was not found, it speaks another version of the protocol, it ended
  first). **Test** runs while the window stays usable.
- **Remove** takes the row away. When the agent the chat used is gone, none is used any more.
- A row that does not pass is not saved, and it says what to fix: its id is 1 to 64 characters of `a-z`, `0-9` and
  `-`, its name and each argument are at most 1 024 characters long, it has at most 64 arguments, and its command
  cannot be empty. **Nothing is written while a row does not pass**, so the file never holds an entry that the next
  start would refuse.
- The chat remembers, per agent, what you last picked for its settings (`chosen`, by the agent's own ids, at most 16
  entries) and the models it offered last time (`models`, at most 128). A session of that agent opens with what is
  remembered, as far as the agent still offers that setting and that value. The editor writes both, a row has no
  field for them and editing a row keeps them; delete them by hand and the agent opens with its own values.

[The agent chat](agent.md#setting-up-an-agent) has the programs of the presets and where each agent documents its
ACP command.

**Let agents use the editor** (on by default) lets an MCP client that you run use the running editor: it
reads the project, moves the view and edits roads in this window. Ctrl+Z undoes its edits. See
[MCP server](mcp.md#in-the-editor).

A line with a dot and words says the state: **On: programs you run can use this window.**, **Off: no client
can reach this window.**, **Could not open the connection: ...** with the reason, or **The connection stopped. Switch it
off and on to open it again.** when the connection broke while it was on. A damaged `settings.toml` keeps agents off
(**Off: the settings file is damaged, so agents stay off.**) and the checkbox cannot be changed until the file is
repaired: its defaults would otherwise switch access on.

**Use Náves from an agent you start yourself** lists Claude Code, Codex, Gemini CLI, Mistral Vibe and OpenCode. The
ones found on your `PATH` come first, each with an **Add** button; the others say **Not installed**. **Add** runs the
agent's own `mcp add` command (after an `mcp remove` of an older entry, where the agent has one), so the agent writes
its own settings: Náves writes no other program's configuration. The entry is `naves mcp --attach` and holds no
password. While it runs the button reads **Adding…**; then the row says **✓ In your user settings.** and the button
reads **Add again**, or **▲** and the reason, such as the agent's exit code and the last line of its error message.
Each command gets 30 seconds. With access off the section still shows, and a line says that agents can be added
now and reach the editor once you switch it on. See [the MCP server](mcp.md#adding-náves-to-an-agent).

**Other clients** has **Copy connection**, which puts the JSON entry for a client's MCP settings on the clipboard:
it starts `naves mcp --attach` (as `naves` when your `PATH` finds this program, else by its full path, like the **Add** buttons), which finds the running editor by itself and holds no password (see
[the MCP server](mcp.md#in-the-editor)). The button reads **Copied** until the pointer leaves it. The editor's
password in the discovery file is made when the connection opens and works until Náves closes; switching off and on
makes a new one and disconnects every client. Any program you run can use the editor while this is on. The connection is a private local socket (a named pipe on Windows), not a network port.

## The file

`settings.toml` holds only what differs from the default, so that a later version's new defaults still reach you.
Shortcuts are stored by a stable id and the key as text:

```toml
[shortcuts]
build = "F9"
"level.hide" = ""        # no key

[map]
invert_zoom = true
fade_percent = 30
interface_scale = 1.25
theme = "light"   # "dark" (default), "light" or "system"
start_base = "slope"
start_layers = ["too_steep_to_walk"]
plain_boxes = true   # false (default): the buildings and props as plain boxes

[map.folded]      # groups of the item list you folded, by level number
"6" = ["Houses"]

[map.unfolded]    # groups with more than 12 items that you opened
"4" = ["Pieces, asphalt"]

[tools]
steam_root = "/mnt/games/Steam"

[models]
mods_path = "/home/me/mods"
language = "german"      # "english" (default)

[agent]
use = "claude"          # the agent the chat starts
editor_access = false   # true (default): the editor serves its MCP server to local clients
panel = "left"          # "right" (default) or "left": the side of the agent chat
panel_width = 500       # 320 to 2000, default 400; the panel is held to half the window when it is drawn
panel_open = true       # false (default): whether the agent chat is open

[[agent.agents]]
id = "claude"           # 1 to 64 characters of a-z, 0-9 and -; at most 32 agents
name = "Claude Agent"
command = "claude-agent-acp"
args = []
```

The three panel values are written when you open, move or widen the [agent chat](agent.md); a width outside 320
to 2000 is pulled back to the limit, not an error, and a `panel` that is neither `left` nor `right` makes the
`[agent]` section damaged like the other values there. The same is true of an agent that does not pass (see
[Agent](#agent)): it is named in the window and the section is left as it is.

Ids and keys that this version does not know are kept when the file is saved, so that a file can be shared between
versions. A key name that is not understood keeps its default, and the window says so. Two actions on one key are
shown, and the first one in the table wins.

**A damaged file is not overwritten.** Náves starts with the defaults, the window says what is wrong, your changes hold
until you close the program, and nothing is saved. If the folder cannot be written the window says "Not saved:" and why.
