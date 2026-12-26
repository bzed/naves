<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Keyboard shortcuts

The defaults of the [GUI](gui.md); every key can be changed in the [settings](settings.md). Press **F1** in the editor for the keys that work in the level you are in.
Only what exists today does anything: a key whose action is not built yet is ignored. Letters are logical keys, so
a tool's letter is what the keycap says, on a German keyboard too; no default needs Shift or AltGr for a symbol.

While a text field has the keyboard, typing is typing: no single key fires. Only the F-keys, Esc,
Ctrl+B and Ctrl+Tab still work; Enter and Space belong to the field. In the [chat](agent.md)'s own field Enter sends
and Shift+Enter begins a new line, Esc gives the keyboard back to the map without stopping the turn, and Ctrl+E
closes the panel.

**Ctrl+E** opens the [agent chat](agent.md) and puts the cursor in its field, so the first thing you type is
your question.

**The left hand works the keyboard, the right hand stays on the mouse.** Every default you use while working with the
mouse is on the left half of the keyboard (`1` to `6`, `Q W E R T`, `A S D F G`, `X C V B`, Esc, Tab, Space, Shift,
Ctrl and Alt). When the left half runs out, a whole set moves to the right half together: the problem keys, the level
visibility (`H`), the brush size (`,` and `.`), help and the settings. A second key for the same action has its own
row: the digits `7`, `8`, `9` and `0` go to the same levels as `Alt+1` to `Alt+4`, `Delete` is a second key for
Delete, `Enter` for Finish, `F5` for Regenerate.

**The brush:** `,` and `.` make the brush smaller and larger, `Ctrl+,` and `Ctrl+.` weaker and stronger (Alt or Ctrl with the
wheel do the same), while Brush, Smooth or Flatten is the tool; with another tool they do nothing. See
[Shaping the terrain](gui.md#shaping-the-terrain).

**The ground brush:** on the Ground level `B` paints the class the selector shows and `R` sets the edge between two
classes; **Shift** erases. `,` and `.` (and **Alt** with the wheel) change its size, which is the ground brush's own,
apart from the terrain brushes'. See [Painting the ground](gui.md#painting-the-ground).

**Area and Line:** `V` and `C` draw an [earthwork](gui.md#earthwork) shape. On a level that has no Line of its own
(every level but Roads and paths) they pick the shape of their kind that you used last, and a *Pad* for `V` or a
*Ditch* for `C` before you used one; `Shift+V` picks the last shape again. On Roads and paths `C` is the level's own
Draw, so a road is drawn there unless a shape is picked. On the Ground level `V` is that level's own
[Area](gui.md#painting-the-ground) tool, which paints a ground area and picks no shape.

**The Objects level:** `T` places a model, `R` turns it and `Shift+R` scales it (see
[Placing models](gui.md#placing-models)). With a placed model selected, `G` moves it, `Ctrl+G` puts a copy 5 m east of
it and `X` or `Delete` takes it away. On the Roads level `T` stays *Join*: a model picked there puts *Place* on the
rail, and Place has no key of its own there.

**Undo, redo and rebuild:** `Ctrl+Z` and `Ctrl+Shift+Z` undo and redo your edits (see
[the GUI](gui.md#edits-undo-and-redo)); `Ctrl+R` and `F5` build the roads again. The keys do nothing while there is
nothing to undo or redo.

**Moving the view:** hold `W`, `A`, `S` or `D` to pan the map north, west, south or east, `Q` or `E` to zoom out or
in. Hold **Shift** with one of them to move three times faster, **Ctrl** for three times slower. They do nothing
while you type in a field. **Esc** is Select: it cancels what is in progress and goes back to Select, so Select has
no letter. The rail shows `Esc` over "Select".

**In the 3D view** (`Ctrl+Tab`, see [the GUI](gui.md#3d-view)) the same keys fly the camera instead: `W A S D` forward,
left, back and right, `Q` down and `E` up, with `Shift` and `Ctrl` for faster and slower. The mouse is as in
Workbench: the right button looks (with the wheel it sets the fly speed), the middle button moves the camera sideways,
`Alt` and the left button orbit, the wheel moves towards the point under the pointer. `F` and `Shift+F` look at the
selection or the whole map from above at 45°. With Move, Rotate and Scale the left button drags the
[handles](gui.md#moving-turning-and-scaling-in-3d) of the selected object; `Shift+X` turns them along the object or the
world and does nothing on the map.

| Input | Map | 3D view |
|---|---|---|
| Right drag | Pan | Look around |
| Middle drag | Pan | Move the camera sideways |
| `Alt` + left drag | Tools | Orbit |
| Wheel | Zoom at the pointer | Move towards the point under the pointer |
| `W A S D` | Pan | Fly forward, left, back, right |
| `Q` / `E` | Zoom out / in | Fly down / up |
| `F` / `Shift+F` | Centre on the selection / show the map | Look at the selection / the map from above |

**Tab** and **Shift+Tab** always move through the panels. The **right or middle mouse button** (drag) and **W A S D**
pan the map, the **wheel** zooms; a right click without moving still finishes a line. **Space** finishes a line, so it does not pan.

| Key | Action | Where |
|---|---|---|
| `Alt+4` | Go to Project | Everywhere |
| `0` | Go to Project | Everywhere |
| `1` | Go to Terrain | Everywhere |
| `2` | Go to Ground | Everywhere |
| `3` | Go to Water | Everywhere |
| `4` | Go to Roads and paths | Everywhere |
| `5` | Go to Vegetation | Everywhere |
| `6` | Go to Buildings | Everywhere |
| `Alt+1` | Go to Objects | Everywhere |
| `7` | Go to Objects | Everywhere |
| `Alt+2` | Go to Life | Everywhere |
| `8` | Go to Life | Everywhere |
| `Alt+3` | Go to Economy | Everywhere |
| `9` | Go to Economy | Everywhere |
| `W` | Pan north (hold) | Everywhere |
| `A` | Pan west (hold) | Everywhere |
| `S` | Pan south (hold) | Everywhere |
| `D` | Pan east (hold) | Everywhere |
| `Q` | Zoom out (hold) | Everywhere |
| `E` | Zoom in (hold) | Everywhere |
| `G` | Move | Everywhere |
| `C` | Line | Everywhere |
| `V` | Area | Everywhere |
| `B` | Brush | Everywhere |
| `R` | Rotate | Buildings |
| `Shift+R` | Scale | Buildings |
| `T` | Place | Buildings |
| `R` | Smooth | Terrain |
| `T` | Flatten | Terrain |
| `Shift+R` | Ramp | Terrain |
| `Shift+C` | Hole | Terrain |
| `R` | Soften an edge | Ground |
| `B` | Paint | Ground |
| `R` | Cut | Roads |
| `T` | Join | Roads |
| `Shift+T` | Mark a bridge | Roads |
| `R` | Cut out | Vegetation |
| `T` | Place one tree | Vegetation |
| `Shift+C` | Make a composition | Buildings |
| `Shift+T` | Tag an entrance | Buildings |
| `Shift+B` | Hole for a bunker | Buildings |
| `R` | Rotate | Objects |
| `Shift+R` | Scale | Objects |
| `T` | Place | Objects |
| `Shift+C` | Make a composition | Objects |
| `T` | Place a group or a spawn | Life |
| `T` | Place an event | Economy |
| `H` | Hide the active level | Everywhere |
| `Shift+H` | Show the other levels in full | Everywhere |
| `Ctrl+Tab` | Switch between map and 3D view | Everywhere |
| `F` | Frame the selection | Everywhere |
| `Shift+F` | Frame the whole map | Everywhere |
| `Shift+V` | Pick the last earthwork shape again | Everywhere |
| `Shift+X` | World or local axes | Everywhere |
| `Shift+G` | Follow the ground | Everywhere |
| `X` | Delete | Everywhere |
| `Delete` | Delete | Everywhere |
| `Ctrl+G` | Duplicate | Everywhere |
| `Ctrl+Z` | Undo | Everywhere |
| `Ctrl+Shift+Z` | Redo | Everywhere |
| `Ctrl+F` | Search items | Everywhere |
| `Ctrl+P` | Command palette | Everywhere |
| `,` | Brush smaller | Everywhere |
| `.` | Brush larger | Everywhere |
| `Ctrl+,` | Brush weaker | Everywhere |
| `Ctrl+.` | Brush stronger | Everywhere |
| `Space` | Finish a line or area | Everywhere |
| `Enter` | Finish a line or area | Everywhere |
| `Esc` | Cancel and go back to Select | Everywhere |
| `Ctrl+R` | Regenerate the active level in the changed area | Everywhere |
| `F5` | Regenerate the active level in the changed area | Everywhere |
| `Ctrl+B` | Build | Everywhere |
| `F8` | Next problem | Everywhere |
| `Shift+F8` | Previous problem | Everywhere |
| `F1` | Show all shortcuts for this level | Everywhere |
| `F2` | Open the settings | Everywhere |
| `Ctrl+E` | Open or close the chat | Everywhere |
