# Tabs by state (#276)

Based on [Dominic Rubas's terminal inventory and sidebar](https://github.com/shuv1337/rex-rune/issues/276),
adapted to the local tab, workspace and activity models on `f0147521`.

## What is listed

One row is one known tab of a connected host. A session the status sweep has
not reached yet can have no rows. The rail applies the sidebar host filter
with its active-host exception, regardless of the old session tree's disclosure
state. Both surfaces show Activity coverage while results are incomplete.
Machine counts include folded rows and wait for that machine's sweep to finish.
The finder includes all connected hosts and all runs. Neither surface
subscribes, attaches, acknowledges activity or asks for titles, processes
or layouts. Only the ordinary Sidebar position requests session-tree prefetch.

The tab keeps its explicit label or the cached title the toolbar would use.
For a default label without a title, keep `<session> tab <n>` searchable.
Prefix it with the focused pane's chosen label, otherwise the app behind the
displayed activity. Ignore path-like app names and Shell. Muting a tab or
turning off Activity in tabs also suppresses the app prefix. The glyph still
describes the focused pane, even when a different pane reports trouble.
The finder matches this name, the machine and the first line of the displayed
message. It never inspects a terminal buffer. See the [unopened tab measurements](#unopened-tab-measurements).

## Order and selection

Display Needs you, Idle, Running, Paused, Done, omitting empty sections.
Resolve conflicts in a different order:

1. Muted or Activity in tabs off: Idle, without a word, message or age.
2. Blocked, error, failed progress or an unseen bell: Needs you.
3. Paused progress: Paused.
4. Working or active or indeterminate progress: Running. Keep the row in
   Running for two seconds across a gap, unless trouble or a pause intervenes.
5. A Done record or an unseen completion: Done. Everything else: Idle.

The existing Activity clock orders each section newest first. Unknown ages
come last. Ties retain saved host order, then Rex session and tab order.
Percentages do not reset clocks. A single visible-list deadline covers holds
and elapsed labels. Running shows the first three and the focused tab;
Show all is window-local. Done is never folded.

`session.switch` opens Find a terminal while this rail is visible. Switch
session stays available through Commands and the session button. Closing the
sidebar restores toolbar tabs and the ordinary switcher. A finder selection
follows `(HostId, session, window)` across updates and hold expiry. Enter
refuses a vanished row. Explicit choices go through Activity navigation,
including focus of an existing split. Only the keyboard slot is selected.
Closing a tab never selects another machine on account of state order.
The tab menu, double-click rename and middle-click close use the captured
target and normal confirmation policy. Sorted rows do not accept reordering
drags. Tab numbers and relative moves still refer to the session's own order.
Known limit: if opening a tab reorders the rail between clicks, a double-click
may not start rename.

## Activity filters and Keep tabs in toolbar (#457)

Based on [Peter Olofsson's sidebar filters](https://github.com/shuv1337/rex-rune/issues/457):

- **All Tabs / Activity eye toggle** (`sidebar-activity-eye`, `client.sidebar.activity.toggle`, `interface.sidebar_activity`): **By state** opens in **All Tabs** by default and remembers the eye choice across launches without changing `TabPosition::Top` or `TabPosition::Sidebar`.
- **Activity rows**: one 44 pt row per reporting pane from cached `HostModel.activity` (zero extra polling or background requests), grouped by **Priority** (`Needs you`, `Error`, `Done`, `Working`, `Idle`; default) or **Session** (`interface.activity_grouping`), with per-pane unread `Done` tracking (`Done` in `ACCENT` until that split is visited, no status dots). Clicking a row for an unfocused split sends one `session.focus_block` request plus one confirming view read (`session.attach` when already attached, else read-only `session.view`) via `HostCommand::FocusActivityPane`, holding keyboard input, IME, clipboard/PRIMARY paste and implicit-pane actions until focus is confirmed.
- **Show Idle Tabs** (`interface.hide_idle_tabs` in **All Tabs**, `interface.hide_idle_activity` in **Activity**): remembered independently per view, toggleable in place with Space, while **Find a terminal** (`Ctrl K`) continues to search all tabs across all connected machines.
- **Tab stepping in All Tabs**: `Ctrl+Tab` and `Ctrl+Shift+Tab` step through unopened/background sessions using only the tabs currently listed in the sidebar (skipping folded `Running` rows and idle tabs hidden by **Show Idle Tabs**; a background session with no listed tabs remains a single session stop).
- **Keep tabs in toolbar** (`interface.keep_tabs_in_toolbar`, Settings -> Interface -> Sidebar and tabs, default off): keeps the current session's horizontal toolbar tab track visible while `TabPosition` is `Sidebar` or `ByState`.

## Checks

- `terminals_tests` exercises classification, folded counts, cached names,
  duplicate IDs across machines, clocks, filter visibility, offline Retry,
  incomplete coverage, a host wake between press and release, and selection
  as the first result arrives or a hold expires. Its local listing
  test observes the host command queues while opening, expanding, searching
  and dismissing the finder.
- `settings` and `settings_tests` cover legacy files, the two-key merge,
  search, fitting and saving. `command_tests`, `menu_tests`, `slots_tests`
  and `independent_tab_tests` cover dispatch, rebinding, workspace focus
  and the client's own active tab.
- `scripts/status-sweep-private.py --bench 12` on a disposable private server
  matched the [sweep baseline](M3.2-status-sweep.md#results): 11 background
  layout reads and 88 background status reads for 12 sessions, 60 tabs and
  96 panes. The script counts all detached status reads now. Matching the
  96 distinct block IDs in `wire.json` to `before.json` puts eight in the
  selected session. All eight title and eight process reads, and all attaches,
  were for that session. Views, sizes and owners matched before and after.
  This measures the worker; the UI command-queue test checks that the new
  surfaces do not add requests.

For each capture use a fresh directory and a separate invocation. `REX_276`
is `rail`, `reading`, `machines`, `finder`, `filtered` or `settings`, followed by `-dark`
or `-light`, optionally `-min` for 640×480 with toolbar buttons hidden
instead of 1024×700. The fixture has eight machines, two offline.
Use `unopened-dark` or `finder-unopened-light-min` to include cached names.
A long name can truncate beside a state word on the rail. Hover for the
full name or search for the location in the finder.

```sh
xvfb-run -a env -u RUNE_GPU_BACKEND \
  VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json \
  REX_276=rail-dark REX_TEST_SNAP_DIR="$(mktemp -d)" \
  cargo test --locked --all-features --bin rex-rune by_state_draw -- --ignored --nocapture
```

## Unopened tab measurements

For [#342](https://github.com/shuv1337/rex-rune/issues/342), keep the extra
background request budget at **zero**. Cached names halved the number of
location-only rows in this fixture. They also let the finder match the
reporter even when its status message omits the app name.

On 2026-12-11 PST a private Rex server (API 37 negotiated) ran 12 sessions,
five tabs each, with 1, 1, 1, 2 and 3 shell panes. One session was selected.
Each of the other 11 had a shell, a program setting only an OSC 2 title,
a blocked agent, a split and a tab named Release reporting an error.
Six splits had a focused pane named DB checks. In the other five, the
unfocused pane reported work. Python stand-ins emitted OSC 2 and OSC 7501
before connection. The reports named claude, codex or buildbot and included
messages. These are fixture rates, not estimates of user workloads.

We scored both rules on the same layouts and status replies, including
folded rows and using the default single icon. A generic name means only a location
in By state, or Shell or a generated window ID elsewhere.

| Surface | Generic name before → after | Shell glyph before → after |
| --- | --- | --- |
| By state and finder | 44/55 → 22/55 | 44/55 → 44/55 |
| Sidebar tab rows when expanded | 44/55 → 44/55 | 44/55 → 44/55 |
| Activity (blocked, working or error) | 16/27 → 16/27 | 16/27 → 16/27 |

The locations were unique but gave no task clue. Six pane labels and 16
reporters supplied one. Rows with both a generic name and Shell fell from
33 to 22 in By state. The remainder were the shells and title-only programs.
Only the 11 focused claude reporters had a recognized glyph. Ports are on demand and absent here. Notifications have no cold-sweep denominator. Queried
status is silent. For an eligible live transition, the summary already
prefers the reporter, available on all 27 records, then focused program,
then tab name. No live desktop notifications were exercised here.

A scratch variant of `scripts/status-sweep-private.py --bench 12` used the
fixture above and the unchanged `status_sweep_probe`. Match IDs in the
proxy trace to the initial layouts. Across five fresh connections per
condition, each pass had 11 background views and 88 background status reads,
matching #276. All attaches, eight bootstrap tickets and eight each of
status, title and process reads outside that count belonged to the selected
session. Views were unchanged. UI tests separately check empty command
queues and unchanged unseen completions.

Median hello to selected bootstrap reply was 2.7 ms locally and about 44 ms
with 20 ms added per incoming frame (including the final simulated delay).
The background pass ran afterward, taking 2.93 s and 3.47 s respectively.
These measure protocol attachment, not first paint. The UI change adds no
round trips. No speculative reads were run. Copying the selected batch
would add two calls per pane, 176 here. At the sweep's 25 ms cadence that
would use about 4.4 s of extra slots. Blocking attachment on such a pass
would put that delay on the startup path.

Titles can contain paths or secrets. Process replies can expose working
directories and executable paths. If real usage justifies a separate trial, require
per-host opt-in, after first attachment and the status sweep, only for
visible unresolved rows. Limit it to one title per focused pane, at most
eight per host per connection, one in flight, no retries or process reads.
Keep results in memory for that connection only, out of logs, settings and
notifications. Preserve zero background attaches, tickets and read receipts.
