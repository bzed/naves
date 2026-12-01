<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The agent chat

The chat is a side panel of the editor where you talk to a coding agent about the project that is open: what
the map looks like at a place, what a change did, what to build next. The agent is a program you chose in
[Settings → Agent](settings.md#agent), and it works on the project with the tools of
[the MCP server](mcp.md).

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

## The agent runs with your rights

The agent is a program you started, and **it runs with your rights**: Náves does not sandbox it. An agent with its
own shell or file tools can do what you can do on this computer, in the project folder and outside it, and it can
read and write what you can. Choose an agent you trust, the same way you would choose any program you install.

What the agent may do to the *editor* is separate: with **Let agents use the editor** switched on it can read the
project, move the view and edit roads in this window, and Ctrl+Z takes its edits back. See
[Settings → Agent](settings.md#agent).
