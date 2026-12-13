# Local multi-server workspace spike

Ships in Rex Rune 0.17.0 as an experimental feature, off by default ([#250](https://github.com/shuv1337/rex-rune/issues/250)). It is still experimental: the flag, its owner and its removal date below stand until the promotion criteria are met.

Everything here is off until **Settings → Experimental → Multi-server workspaces** is turned on. The setting is local, saved as `experimental.multi_server_workspaces` in `workspace.json` only while it is on. While it is off the client looks and behaves as it does without the spike: no Workspaces section in the sidebar, no workspace button in the toolbar, no pinned tabs in the toolbar, no workspace rows in Commands, session menus or tab menus, and no unbound workspace rows on Settings → Shortcuts. A shortcut someone bound to one of these actions still shows there, and running it says how to turn the preview on and changes nothing.

## Two views, one at a time

The window shows either **one server's view** (the active host's selected session at this client's own tab, exactly as without the preview) or **a named workspace** (one to four slots, each a whole Rex tab from any saved host). `Slots::view` is `ViewMode::Server` or `ViewMode::Workspace(id)`; only the transitions in `src/app/workspaces.rs` change it, and that file's header lists them:

| From | Event | To |
| --- | --- | --- |
| Server | open a workspace, New workspace, Open in split, Split workspace, a drop on a canvas edge | Workspace |
| Workspace W | open X, New workspace | Workspace X (W stored first) |
| Workspace W | a sidebar host, session or tab; Switch to session; New session; a target no slot shows | Server (W stored) |
| Workspace W | Leave workspace, delete W, the preview turned off | Server (W stored, or removed) |
| Workspace W | split, close slot, choose a session, drop, swap, equalize, resize | Workspace W (stored) |

A workspace with one slot is still a workspace: slot chrome, `VisibleWindows` and requested ownership. One server's view is never turned into slots behind the person's back. Closing a workspace's last slot empties it and keeps it open; nothing closes on any server.

A slot follows a tab change only when this client made it, never another client switching the server's active tab ([#237](https://github.com/shuv1337/rex-rune/issues/237)): the slot's session reads its tab through `HostModel::active_window_id`, like every other surface.

In a workspace, history, Go to tab, next and previous tab, Activity, notifications and pinned tabs focus the slot that already shows their tab, put another tab of the focused slot's session into that slot, or else go back to one server's view and navigate there as usual. Ordinary tabs appear in each slot header. Choosing one changes that slot or focuses the slot already showing it. Pinned tabs stay in the window toolbar.

## Making and filling workspaces

- The sidebar lists workspaces above the hosts: a header with **New workspace** (+), a row per workspace with its slot count, and a right-click menu (Open, Rename, Move up and down, Leave, Delete). Double-click a row to rename it. Up to nine; names default to the lowest unused `Workspace N`.
- An empty workspace says so on the canvas and offers **Choose a session…**, and Rename or Show sidebar.
- Drag a session from the sidebar, a tab from the sidebar (vertical tabs) or a tab from the server toolbar or a slot header onto the canvas. Inside a tab row, a drop reorders tabs or moves a tab to another session on the same host when the server supports it. On the canvas, the highlighted area shows the effect of the drop. An empty workspace or vacant slot fills, a slot's edges split it (left, right, up or down), its middle replaces what it shows, a tab already shown focuses its slot, and in one server's view an edge makes a new workspace with what is on screen and the dropped tab on that side. A 24 pt strip along the canvas's left and top edges, and the gaps between slots, drop nothing. Escape and a host wake that invalidates the drag cancel it. Canvas drops change the local workspace and send no layout request to any server.
- Session, tab and pinned tab menus offer **Open in split right**, **Open in split down** and **Add to workspace…**, which lists a new workspace and each saved one (Open, Full, Already there, or its slot count). Adding to a workspace that is not open appends it after its last slot without switching views.
- The toolbar's workspace button opens the Workspaces menu in one server's view (New workspace from this view, New empty workspace, each workspace) and the layout menu in a workspace (Split right and down, Swap slots, Equalize splits, Rename, Leave, Close active slot, Delete). In a workspace the button has a subtle tint, the toolbar shows the workspace name, and the window title starts with that name.
- Commands lists New, Rename, Leave and Delete workspace, Choose session for this slot, and Go to workspace N. `client.workspace.new`, `.rename`, `.delete`, `.leave` and `.goto` (`{"index": 1..9}`) are unbound by default, local only (`Remote::Never`) and for the person at this computer.

Deleting a workspace with slots asks first; its sessions and tabs keep running. Deleting the open one goes back to one server's view with the focused slot's host and session on screen.

## Slots

Each slot header shows a host icon and a host and session picker. Click the picker to choose a session or tab. The list opens beside the picker with **Current** selected. **Shown in split** takes you to the slot already showing that tab. The tab row supports scrolling, dragging, right-click for the tab menu, double-click to rename and middle-click to close, even with just one tab. The focused slot shows **Slot actions** and **Close slot**. Hover another header to reveal its buttons. You can also right-click its picker for slot actions. Closing a slot keeps the server session running. With the active outline enabled, the focus border surrounds the focused slot for a single pane or the focused pane for a split.

A slot waiting for a connection, session or tab keeps its picker and close button. It can show Host unavailable (with Retry connection), Empty slot (with Choose a session), Session not found (with Choose a session and Close slot), Opening session… or This session has no tabs (with New tab). A slot whose session disappears keeps its saved tab and binds again if the session comes back, unless another slot shows it by then.

Drag the divider between slots to resize them, or double-click it to return that split to half and half. Directional pane focus can cross a slot boundary from a tiled pane. Remote actions cannot cross it, and neither a remote `session.select` nor one a host returns as a client action can show another slot's tab or leave the workspace. Adding a host by hand goes back to one server's view first; a shared host added in the background keeps the focused slot's host in front.

A monitor identifies a local host and a server icon identifies a remote one. The first eight saved hosts have distinct colours, assigned in saved order from a hash of each endpoint. With one host the glyph is neutral. A narrow slot keeps the session name ahead of the host name when space runs out. The picker tooltip gives both names. The drop cue's outline is the accent, or ink on a palette whose accent falls under 3:1 on a slot's card.

## What is saved

`workspace.json` keeps `workspaces` (each an `id`, a `name` and an optional `layout`) and `last_workspace`. A layout is a tree of `{"split": "right" | "down", "ratio", "first", "second"}` and slots `{"endpoint", "session", "window", "label"}`; `{}` is a vacant slot. Ratios are kept to three decimals between 0.15 and 0.85. Only durable intent is saved: slot IDs, measured rectangles, focus and resolved windows are rebuilt each time a workspace opens. The open workspace is stored only at the end of a person's gesture, never on a host wake.

Loading is lenient: a list that is not a list reads as none, an unreadable item or layout is skipped or emptied, slots on unsaved hosts, repeated tabs and anything past four slots are dropped, IDs must be unique and at most 64 characters, names are one readable line of at most 40 characters, nine workspaces at most, and a `last_workspace` that names none is dropped. `save_merged` merges workspaces by ID, so a rename in one window and a layout change in another both survive, a layout is replaced whole, and a deleted workspace is not brought back. Removing a host, by hand or from the shared host list, removes its slots from every saved workspace; editing its endpoint, either way, moves them to the new endpoint. Both transform the saved copies where they are, so a shared host list arriving on a wake never writes the live canvas into a workspace. Move up and Move down keep their order across windows and launches.

At launch, with the preview on and no `--endpoint`, `--session` or `--new`, the last open workspace opens again; offline hosts show in their slots until they connect. Turning the preview off goes back to one server's view without any server focus change or close, keeps Settings open, and leaves `workspaces`, `last_workspace` and `pinned_tabs` on disk. Turning it on again stays in one server's view.

Stock v0.16.2 loads `workspace.json` with `pinned_tabs`, `experimental`, `workspaces` or `last_workspace` without error, but its full save drops unknown keys; builds with [merge-on-save](https://github.com/shuv1337/rex-rune/pull/246) preserve them when merging into an existing file.

## Pinned tabs

Use **Pin tab** in a tab menu or **Pin or unpin tab** in Commands. The first nine pins can be reached through **Go to pinned tab** with an index. Pinned tabs carry their host's icon. Pins are local settings and use the same merge-on-save behavior as the rest of the workspace. A pin keeps its saved identity while locating a transferred tab through the host's available session views. Missing or offline entries remain available for **Unpin tab** in their context menu.

Rex still owns the tab layout, terminal, and PTY size. Visible slots request ownership of unowned terminals only. Typing retains the usual per-pane ownership behavior. Slot attachment is passive and does not send `session.view`.

## The flag and its exit

- **Flag:** `experimental.multi_server_workspaces`, one local boolean, default off, with a checked declaration in `src/settings/experimental.rs` (`experimental::FLAGS`, enforced by unit tests for 1:1 field coverage, owner, literal `remove_by` date, and non-expiration). Off has no footprint (`with_the_preview_off_nothing_multi_server_shows_or_runs`), and every preview action and intent is refused by name before anything moves. Turning it off or on takes effect at once without a restart and loses no saved workspace or pin; while it is off, any save that does not change saved host endpoints, `workspaces`, `last_workspace`, or `pinned_tabs` preserves their raw JSON values in the file.
- **Owner and authority:** `shuv1337` (rex-rune lead). Any user may opt in locally via **Settings → Experimental → Multi-server workspaces** (saved locally in `workspace.json` only while on). Promoting the feature to permanent/default-on or removing it requires `shuv1337` approval on recorded evidence meeting every criterion below.
- `removeBy: 2027-02-01` (promote-or-remove decision, enforced by `src/settings/experimental.rs`). On that date the flag goes: the behaviour becomes permanent, or the spike is deleted with its settings keys.
- **Verification for 0.17.0 (default-off experimental):** `src/app/workspaces_tests.rs`, `src/app/drag_tests.rs` (`canvas`), `src/app/slots_tests.rs`, `src/connection/visible_windows_tests.rs`, `src/settings/experimental.rs`, `src/settings/workspaces.rs`, `src/settings.rs`, and the 640 pt bar and 50-palette contrast checks listed in Checks below.

It is promoted out of experimental only when all of these hold and are recorded:

1. Named workspaces, drops and pins are used daily on at least two real multi-host setups for two weeks with no lost workspace, no unexpected server focus change and no closed pane, tab or session, recorded under Live test drive below.
2. The full suite, the 640 pt toolbar checks under every window-button layout, and the palette contrast checks stay green, and a private X11 run with two Rex servers covers drag to canvas, launch restore and turning the preview off.
3. Upstream Rex agrees that client-side multi-server composition belongs in clients, or offers a server API this should use instead.

Until then it ships off by default as an experimental feature, first in 0.17.0, and every part of it stays behind the setting.

### Live test drive (promotion ledger)

Not yet recorded for the two-week multi-host promotion gate. Record the date (Pacific Time), the build's commit, the hosts, and what was tried and seen here before promotion.

## Checks

`src/app/workspaces_tests.rs` (the view mode, the sidebar, the empty canvas, rename, delete, switching, launch restore with missing sessions and late views, closed tabs resolving to distinct tabs, returned session selects, added hosts, the preview off and on, host removal and edits, slot tab pills, menus, Settings' quick start and Commands), `src/app/drag_tests.rs` `canvas` (real pointer drags from the sidebar and toolbar onto the canvas at 70%, 100% and 150% zoom, dead strips, a floating toolbar, gaps, Escape and host wakes, and sidebar reordering still winning), `shared_hosts_tests.rs` (a shared host's endpoint move carrying open and saved workspaces), `src/app/slots_tests.rs` (the default-off footprint and refusals, turning the preview off in a workspace, only this client's own tab changes moving the focused slot (#237), the toolbar button and its menus, the switcher and tab menu, slot chrome, and the divider's double-click), `key_mode_tests.rs` (the 640 pt bar with every window-button layout), `settings_nav_tests.rs` (finding the setting), `theme.rs` (host dots and the drop cue on every palette), and the library tests for saved workspaces (`src/settings/workspaces.rs`, `src/settings.rs`), the slot tree and drop zones (`src/slots.rs`). Real-font captures: run `multi_server_workspaces_draw` by itself with `REX_TEST_SNAP_DIR` (`REX_MULTI_MINIMUM=1` for 640×480).
