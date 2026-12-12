# Independent active tab per client (#237)

Rex keeps one active tab per session for every client. Rex Rune used to show that tab, so
when another client opened or switched a tab in the same session, this window switched with
it. The macOS client keeps its own tab instead, and now Rex Rune does too: another client's
tab changes never move this window.

## Scope

- Always on; there is no setting.
- Pane focus inside a tab (`focused_block_id`) is still the server's and shared by every
  client.
- The tab each session shows is kept for this launch only, including across reconnects. It is
  not saved between launches.
- No wire change: the client uses the methods it already sent.
- Not followed: a tab switch made by a server Lua binding through `client.key`
  (`handled: true`). A config `client.action` is followed (below).

## How it works

`src/connection/active_tab.rs` owns the state. `HostModel::local_tabs` holds, per session
this client has opened, the tab it shows and that tab's last position. Only the host worker
writes it:

- `HostModel::settle_tabs` runs at the end of every `Shared::update`, so no path can skip it.
  It forgets sessions that ended, follows a tab that moved, and when this client's tab closed
  (by anyone) steps to the tab now at its position, or the last tab, the same neighbour
  `session.close_window` makes active. A session with no tabs left loses its
  entry. The first time the selected session has a loaded view, it pins the server's active
  tab (or the first tab). Background, prefetched and `FetchView` layouts never pin.
- `HostModel::choose_tab` records a tab after one of this client's own requests has been
  applied and its view lists that tab.

Every reader goes through `HostModel::active_window_id`, `window_of`, `window` and
`is_active_window`: this client's tab while it exists, else the server's active tab, else the
first. The sidebar, toolbar, Commands' tab rows, `tab_in_front` and `tab_seen`,
`session_icon`, `active_tab_place`, Next/Previous across sessions, the focus history request
and the worker's `reconcile` all use them. So another client's change never starts a terminal
stream for a tab this client has not shown; a tab this client showed earlier keeps its pane
workers, hidden (`Visible(false)`) as before.
`src/app/independent_tab_tests.rs` fails if production code under `src/app/` or the
connection module reads `view.active_window_id` anywhere but `active_tab.rs`.

## What moves this client's tab

| Path | Effect |
| --- | --- |
| Another client's `session_view_changed`, `event_dropped` re-read | Ignored; only the position is updated, or a closed tab steps to its neighbour. |
| `Navigate` with a tab (sidebar, toolbar, switcher, Go to tab, Activity, Back/Forward, Next/Previous across sessions) | A successful visit chooses the named tab locally (#345). Every visit to a named tab sends exactly one `session.focus_window`, whatever the cached session and tab counts say: another client can create or focus a session or tab before its event arrives, and the request also records the visit in the server's focus history. The view read is skipped only when the reply's revision matches an attached, non-background cached view with no fresh attachment or pending tab change, in which the tab is listed, pinned locally and active on the server. Otherwise the view is read once. |
| `client.tab.next` / `client.tab.previous` | `Workspace::step_tab` picks the neighbour of this client's tab (or of a navigation still on its way, in that navigation's session; nothing while it goes to another host or to a session whose tabs are not known yet), stopping at the ends as Rex does, and navigates to it. `session.focus_next_window` / `session.focus_previous_window` are no longer sent. |
| Coming back to a session without naming a tab | When the server names another tab active, `session.focus_window` for this client's tab replaces the `session.view` read, so API 19 focus history records the tab on screen. If that tab has just closed (`not_found` or `conflict`), the view is read instead and the tab settles on its neighbour. |
| `session.new_window` | The reply's `window_id`, unless the request had `focus: false`. |
| `client.undo_close` | The reply's `window_id`; a restored session without one starts on the server's tab. |
| `focus_history.reverse` | The reply's tab in the target session. |
| `--block` at startup | The tab holding the block. |
| `session.focus_direction`, `session.focus_next_pane`, `session.focus_previous_pane` | When the server names another tab active, `session.focus_window` for this client's tab first, so the pane move happens on screen. |
| `session.focus_block`, `session.zoom_block` | The tab that holds the block, whatever tab the server had before. |
| `session.move_block` | When the moved pane was its tab's focused pane (read before sending), the tab it moved to; otherwise nothing, even if another client switches tabs meanwhile. |
| Direct `session.focus_window` | The tab it names. |
| `session.swap_blocks`, direct `session.focus_next_window` / `focus_previous_window` | The server's active tab before and after is compared; when it moved, this client shows the new one. |
| Config `client.action` (no dot in its name, with a session) | Aligned first like a relative verb; when that fails, or the server still names another tab afterwards, the action is not sent and a notice says so. When it returns no client actions, no other action is out and it never asked a `rex.ui` question, the session is read once and a changed active tab is shown. Block actions (`com.superlogical.*`) are neither aligned nor followed. |
| Reconnect | Views are dropped, local tabs are kept; a tab that closed meanwhile steps to its neighbour by its saved position. |

## Checks

- `src/connection/active_tab_tests.rs`: pinning, ignored pushes, background views, close
  fallback for the middle, last, first and only tab, reorder, a restored tab, stale
  revisions, reconnect and ended sessions.
- `src/connection/independent_tab_tests.rs`: the production host worker against a small fake
  Rex server with a second client: an unsolicited new tab is neither shown nor streamed;
  `new_window` adopts its reply despite interleaved tabs, and `focus: false` does not move;
  closes, Undo close of a tab and a session, and focus history across sessions; relative
  verbs and coming back align only when drifted; `event_dropped` and reconnects keep the tab
  or its neighbour; config versus block `client.action`, and no action sent when alignment fails; a focused pane
  moved or a pane focused onto the tab the server already shows, and an unfocused pane moved
  while another client switches tabs; coming back after this client's tab closed unseen;
  `--block` startup.
- `src/app/independent_tab_tests.rs`: every surface shows this client's tab while the server
  names another; another client's switch adds no history entry and its tab still notifies;
  Next/Previous tab step from this client's tab without wrapping, and during a navigation to
  another session step that session or nothing; the lint guard.
- `scripts/independent-tabs-private.py` (with `examples/independent_tabs_probe.rs`) starts a
  disposable `/usr/bin/rex` server with a private socket, HOME and XDG folders under TMPDIR,
  attaches two production host workers to one session and checks, against the real server:
  B opening and focusing T2 leaves A on T1 and streaming T1 only; each client navigates
  without moving the other; B closing A's tab steps A to its neighbour; A keeps its tab
  across a reconnect while the server's active tab differs; A's Undo close shows the restored
  tab while B stays where it was. The run refuses any other socket, removes its folder, and
  fails if a process it started is still alive.
