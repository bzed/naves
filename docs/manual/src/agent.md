<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The agent chat

The chat is a side panel of the editor where you talk to a coding agent about the project that is open: what
the map looks like at a place, what a change did, what to build next. The agent is a program you chose in
[Settings → Agent](settings.md#agent), and it works on the project with the tools of
[the MCP server](mcp.md).

## Setting up an agent

The chat starts one of the agents you set up in [Settings → Agent](settings.md#agent). A fresh install has none:
nothing is started that you did not choose, and the chat says **No agent is set up. Choose one in Settings →
Agent.**

An agent is a program on your computer that speaks ACP, the Agent Client Protocol. **Add** offers these five, and
any other program can be typed in:

| Agent | Program | Arguments | Where its ACP command is documented |
|---|---|---|---|
| Claude Agent | `claude-agent-acp` | — | https://github.com/agentclientprotocol/claude-agent-acp |
| Codex | `codex-acp` | — | https://github.com/agentclientprotocol/codex-acp |
| Gemini CLI | `gemini` | `--acp` | https://geminicli.com/docs/cli/acp-mode/ |
| Mistral Vibe | `vibe-acp` | — | https://github.com/mistralai/mistral-vibe |
| OpenCode | `opencode` | `acp` | https://github.com/anomalyco/opencode |

Install the agent as its own documentation says; the program must then be on your `PATH`, or you give its full path
in the row's **Command**. The programs change with the agents' releases: Claude Code's adapter, once Zed's
`claude-code-acp`, is `claude-agent-acp` now, and Gemini CLI's old `--experimental-acp` is `--acp`. When one of them
has changed, the address in the last column is where the agent says what it takes today.

The chat starts the agent whose row is marked **Use**. **Test** starts the agent, asks it who it is and ends it
again, so that the row can say **✓** and its name and version, or **▲** and why it did not answer.

Náves keeps no keys for the agent and gives it no environment of its own: it inherits yours and uses its own login.
The agents are kept in `settings.toml`, per user and never in a project, so that a shared project never starts a
program on someone else's machine.

## Opening and closing

Three things open the panel, and close it again:

- **Ctrl+E**, everywhere in the editor. The cursor goes into the text field, so that you can type at once.
- The **Agent** toggle at the right end of the dock's tab row, left of **Settings**.
- **Agent: open or close the chat** in the command palette.

The **×** in the panel's header closes it as well.

Whether the panel is open is kept for the next time you start Náves. Closing it costs nothing: the map gets
the width back, the conversation stays, and a turn that runs goes on.

The toggle also says what the agent is doing while the panel is closed, in words for screen readers and with a
sign: **Agent** when nothing runs, **Agent ●** while a turn runs, **Agent ?** while a question of the agent waits
for your answer.

## Either side

The **↔** in the header moves the panel to the other side of the window, and the side is kept. Someone who works
with the item list on the left can keep the chat on the right; someone who watches the levels can put the chat on
the left, outside the level panel. **Agent: move the chat to the other side** in the
command palette (**Ctrl+P**) does the same; unlike opening and closing, the move has no key of its own.

## Width and a narrow window

Drag the panel's inner edge to make it narrower or wider: 320 px at the least, half the window at the most, 400 px
when you have not dragged it. The width is kept, and the text in the panel is held to about 70 characters, so a wide
panel gets margins instead of long lines.

When the map would get less than 360 px beside the panel, the chat does not stand next to the panel of its side but
**takes its place**, and the top of that place gets two tabs: **Layers** and **Agent** on the right, **Level** and
**Agent** on the left. That is the switchable side panel; the map keeps its width, and the tabs go away again when
you widen the window.

## The agent's model and its other settings

The first line of the header is one menu, the strongest text in the panel: the agent's name, and beside it, in the
quiet text, the model it answers with. An agent without a model setting stands there with its name alone. The
menu lists every agent of the settings, and under each agent's name, indented, the models that agent offered the
last time it ran; the model in use carries a **✓**. Choosing a model of the agent that runs changes it in the
session at once. Choosing a model of another agent remembers it for that agent. Choosing another agent's name ends
the agent that runs and starts the new one, and the conversation stays (see
[Switching to another agent](#switching-to-another-agent)).

The second line carries the agent's other settings: **Thinking** first, then **Mode**, then whatever else the agent
offers, each in the agent's own order; a setting that is yes or no is a checkbox with the agent's name for it.
**New chat** stands at the right end of that line, and **Start again** takes its place once the agent has stopped.

While a turn runs the menus are off, with **Change it when the turn is over** as their hover text: what an agent
does with a change in the middle of its turn is nothing to rely on.

What you choose is kept for each agent in its entry of `settings.toml`
(see [Settings → Agent](settings.md#agent)), and its next session opens with it, as far as the agent still offers
that value: a model the agent no longer lists is skipped without a word. An agent that refuses a change says
**{agent} did not take this setting: {message}** in the conversation, and its menu goes back to what the agent has.

## Switching to another agent

Choosing another agent's name in the header's menu, or one of the models under it, ends the agent that runs and
starts the new one at once, so that its settings and its model stand in the header. The conversation **stays**:
nothing you said goes away, and the map changes of the agent before keep their rows, with **Undo** while one of them
is the newest edit and, where the change has a place, **Go to**.

What was said so far reaches the new agent with your next message, once: your messages, the answers of the agents
and the map changes, in the order they happened, without thoughts, tool output or pictures. The chat says so at the
end of the conversation, **Now talking to {agent}. It gets the conversation so far with your next message.** Under
the message you send next, **▶ Sent with the view and the conversation so far** unfolds what went with it: the
conversation, and what the editor showed.

At most the last 32 000 characters are carried; when something of it was left out, the line under the first one
says **(earlier messages left out)**. Switching again before you send a message keeps the one block, named for the
agent that last answered. **New chat** drops it: a new chat is a clean start.

## Reading the conversation

The panel is a logbook: the agent's name, its state and the conversation, in the order things happened.
What the agent said is read once; what it **changed** is what you come back to, so its changes to the map get rows
of their own. The top of the panel has two lines: the menu of the agent and its model, with the state in one word
(**Starting**, **Ready**, **Working**, **Stopping**, **Stopped**), **↔** and **×**, and under it the agent's other
settings with **New chat** (or **Start again** once the agent has stopped) at the right end, as described above.

- **Messages** carry a name line, **You** or the agent's, and the text. The agent's text is Markdown, so lists,
  code spans and emphasis are drawn as such. Under your own message, **▶ Sent with the view** unfolds what the
  editor showed the agent with it: the project, the part of the map the view covers, the level, the selection and
  where the pointer was. The first message after a switch says **▶ Sent with the view and the conversation so far**
  instead, and unfolds the conversation with it
  (see [Switching to another agent](#switching-to-another-agent)).
- **The plan**, when the agent sent one, stays at the top while the conversation scrolls: one line,
  **▶ Plan, 2 of 4 done**, that unfolds into the steps, **✓** done, **…** running, **○** to do.
- **Thoughts** are folded into **▶ Thought for a moment**.
- **Tool calls** are one line each: a mark and the agent's title for the call. **✓** means done, **…** that it runs,
  **✗** that it failed; a click unfolds what the call found — text in a monospace font, the first 40 lines of it and
  **Show all** behind them, a picture, or a change to a file, the old lines struck through above the new ones. The
  chat never applies a change: the agent made it already.
- **Pictures** are drawn for PNG only, at most 4 096 px a side. Anything else is named instead,
  **A picture (image/jpeg), not shown**.
- **Changes to the map** get a row the editor writes as the change happens, in the words of the tool that made it:
  **◆ Changed way 8421**, **Added a way**, **Deleted way 312**, **Reset way 8421 to OpenStreetMap**, and for the other
  edit files **Added a brush stroke**, **Placed a model**, **Changed object road/123:1-5/4** or **Deleted object 12**.
  **Go to** frames the place as a Problems row does, and **Undo** takes the change back the way Ctrl+Z does — only
  while the change is still the newest edit, so that a row never undoes what you did after it. Pointing at a row, or
  giving its buttons the keyboard, draws the place of the row on the map as a dashed outline. A change of the ground or
  of the placed models leaves the roads as they are, so its row has no **Go to**.
- **Notes** from Náves are quiet lines among them: what the agent may do, why it stopped, that a message was not
  sent.

The view follows new text. Scroll up to read something again and it stays where you left it; new text then waits
behind **New messages ▼** at the bottom, which brings the view back.

## Talking to the agent

The field at the bottom of the panel is where you talk. **Enter** sends what you wrote, **Shift+Enter** begins a new
line, and the field grows from three lines to eight as you type. **Send** does the same as Enter, and is greyed out
while the field is empty. The agent starts as soon as the panel opens, so that its model and its other settings can be
chosen before the first message; an agent that stopped is started again by the next message or by **Start again**.

While a turn runs, **Send** becomes **Stop** and Enter sends nothing; **Stop** cancels the turn
(`session/cancel`, so the agent keeps its conversation and its context). A message that was still waiting for the agent
to start is not sent when you stop it, and the chat says **Not sent: you stopped it before the agent was ready.**
**Esc** in the field gives the keyboard back to the map and does **not** stop the turn, which is too easy to hit;
**Ctrl+E** closes the panel while the cursor is in the field. Otherwise typing is typing, as in every other text
field: only the F-keys, Ctrl+B and Ctrl+Tab still fire (see [Keyboard shortcuts](shortcuts.md)).

### Questions and logging in

While the agent waits for you, its question is pinned above the field, above everything else, so that it never
scrolls away: what it wants to do, and its options as buttons (**Allow once**, **Always allow**, **Reject**, as the
agent names them). The first option has the keyboard when the question appears, and Tab walks the rest. An answered
question stays in the conversation with its answer.

When the agent asks you to log in first, its methods are buttons in the same place; the agent uses its own login,
Náves keeps no keys. If that does not get you in, log in with the agent's own program in a terminal, as its
documentation says (see [Setting up an agent](#setting-up-an-agent)), and begin a new chat in the panel.

### When the agent stops

An agent that ends on its own leaves **The agent stopped.** and the end of what it printed above the field, and the
header offers **Start again**. The last lines it printed stay in the conversation as a line of their own as well, so
that you can still read why it ended once the next session runs. **Start again** starts a new session; the
conversation you already had stays. The same word is there when the agent kept its turn after **Stop** (**The agent
did not stop. Start it again?**): **Start again** ends it and starts a fresh one.

### What the chat says when there is nothing to do

- No agent is set up yet: **No agent is set up. Choose one in Settings → Agent.** with the button **Open Settings →
  Agent**, which opens the settings on their agent tab.
- An agent is set up and nothing is said yet: where the conversation will be, **Ask about the map, or say what to
  change. {agent} answers here.**
- The agent's program is not there: **Cannot start gemini: the program was not found. Set its path in Settings →
  Agent.**
- The agent lost the editor while it ran (you switched **Let agents use the editor** off or on): **The agent has
  lost the editor. Start a new chat to give it the editor again.** with **New chat**.

### When the agent cannot see the map

The agent never sees the picture of the map; it asks the editor through the MCP server what is at a place, and it
changes roads through it. With **Let agents use the editor** off it has nothing to ask, and the chat says so when the
agent starts: **The agent cannot see the map: Settings → Agent → Let agents use the editor is off.** Switch it on in
[Settings → Agent](settings.md#agent) and start a new chat: an agent that already runs does not get the editor later,
it only says that it lost it.

With the setting on, the line under it can still name a reason (**Could not open the connection: ...**, or **The
connection stopped. Switch it off and on to open it again.**). Then the connection to the editor did not start, and
the chat says **The agent cannot see the map: the editor's connection did not start. See Settings → Agent.** Switch
access off and on again, and start a new chat.

## What the agent is told

Every agent gets a guide that Náves wrote for it: what Náves is, the project folder and `naves.toml`, how the
coordinates work, where the OpenStreetMap, elevation and imagery data comes from, what the levels and the layers
are, one line per [tool of the MCP server](mcp.md) with what it is for and which to use first, how road ids and
tags work, and what the tools cannot do (so that it asks instead of editing project files by hand). It comes with
Náves, so it is never stale: an update of Náves brings the guide of that version. It is not a skill you install into
the agent.

Read it in one of these places:

- in the agent's own answer, by asking what Náves is or which tool to use;
- with the MCP tool `guide` of the server that the editor runs (the same text you get from any MCP client);
- in the source, as `crates/naves/src/mcp/guide.md`.

The chat does not show the guide; it is the same for every conversation. An agent that takes a system prompt gets
it that way when its session starts. An agent that takes none gets the guide as the first text block of the first
message of each conversation, together with the view the editor sends (see **▶ Sent with the view** above). Both
only happen while **Let agents use the editor** is on: without the tools the guide has nothing to explain.

## The agent runs with your rights

The agent is a program you started, and **it runs with your rights**: Náves does not sandbox it. An agent with its
own shell or file tools can do what you can do on this computer, in the project folder and outside it, and it can
read and write what you can. Choose an agent you trust, the same way you would choose any program you install.

What the agent may do to the *editor* is separate: with **Let agents use the editor** switched on it can read the
project, move the view and edit roads in this window, and Ctrl+Z takes its edits back. See
[Settings → Agent](settings.md#agent).
