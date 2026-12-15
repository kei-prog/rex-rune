# Keyboard shortcuts, actions and remote control

Global tab navigation uses cached tab order without fetching extra views. A session
whose view is missing counts as one stop, and selecting it loads its tabs.
Switches between sessions already open on this connection are immediate, even
across hosts. Once you reach a session that needs attaching or has only a background
view, Rex waits 150 ms after your last step before going to the final stop. This
lets you hold the shortcut without attaching to every session you pass. The first
stop can attach before key repeat begins. During the wait there is no target
preview, and typing still goes to the displayed pane.

Back/Forward history belongs to this window and survives reconnects. It skips
unavailable targets. Commands also exposes these navigation actions. Remove the
default Ctrl Tab binding (see [recipes](#more-recipes)) to pass it to editors
such as Neovim.

A single-chord Copy shortcut copies the focused pane's selection. In ordinary
terminal input, if Rex has no selection, the shortcut goes to the running
program so it can handle its own selection.

## Default shortcuts

| Shortcut | Behavior | Action (and args where required) |
| --- | --- | --- |
| Ctrl K | Search sessions across saved hosts, or find a terminal while By state is visible | `session.switch` |
| Ctrl Shift P | Search commands, sessions and current-session tabs | `client.palette.toggle` |
| Ctrl Shift N / T | New session on the active host / new tab | `session.new` / `client.tab.new` |
| Ctrl Shift D / Ctrl Alt D | Split right / down (left, up and best fit have no default key) | `pane.split`, `{"direction":"right"}` / `{"direction":"down"}` |
| Ctrl Tab / Ctrl Shift Tab | Next / previous tab across connected hosts and sessions, in sidebar order (wraps) | `client.tab.next_global` / `client.tab.previous_global` |
| Ctrl PageUp / PageDown | Previous / next tab within the current session (server-controlled, no wrap) | `client.tab.previous` / `client.tab.next` |
| Ctrl Shift Up / Down | Previous / next shell prompt (OSC 133; viewport only) | `client.prompt.previous` / `client.prompt.next` |
| Ctrl Shift PageUp / PageDown | Move the current tab left / right in its session's tab order (the server's order, so every client sees it) | `client.tab.move`, `{"direction":"left"}` / `{"direction":"right"}` |
| Mouse Back / Forward | Revisit tabs, sessions and hosts in navigation history | `client.history.back` / `client.history.forward` |
| Ctrl Alt arrows | Focus an adjacent pane (Alt arrows reach terminal programs) | `pane.focus`, `{"direction":"left"}` (or `right`, `up`, `down`) |
| Ctrl Shift Enter | Zoom / restore the focused pane | `pane.zoom` |
| Ctrl Shift Space | Focused-pane actions | `pane.actions` |
| Ctrl Shift W | Close the focused pane, or the tab when it has one pane (asks first) | `client.close` |
| Ctrl , | Settings | `client.settings` |
| Ctrl Shift B | Collapse / restore the sidebar | `client.sidebar.toggle` |
| Ctrl Alt Shift T | Reveal / put away the toolbar when it has no row | `client.toolbar.toggle` |
| Ctrl Shift C / V | Copy selection / paste text (bracketed-paste aware), or upload copied files or an image | `pane.copy` / `pane.paste` |
| Ctrl Shift X | Enter Vim copy mode on the focused pane (local scrollback navigation, visual selection, `/` and `?` search, and yank) | `pane.copy_mode` |
| Ctrl Shift F | Search the focused terminal's screen and scrollback | `client.search` |
| Ctrl Shift R | Resume the focused terminal's data stream | `pane.reconnect` |
| Shift PageUp / PageDown, wheel, Shift+wheel | Scroll local history. Use plain wheel on the primary screen when mouse reporting is off, or Shift+wheel to keep scrolling locally on the alternate screen or while mouse reporting is on. | `pane.scroll`, `{"lines":-20}` / `{"lines":20}` (wheel is pointer input) |
| Ctrl + / Ctrl − / Ctrl 0 | Enlarge / shrink / reset the whole interface | `client.zoom.in` / `client.zoom.out` / `client.zoom.reset` |

These are the client defaults on Linux and Windows; [on macOS they are on the
Command key](#shortcuts-on-macos). Bound chords do not reach terminal programs, and
every other key goes to the focused pane. Interface zoom changes in 10% steps (70–150%),
is saved as `ui_scale`, and is independent of the terminal font size. `Ctrl =` and
the numpad `+`/`−` also work. Commands lists the zoom actions too, and every other
action here that needs no argument.

Windows also binds Ctrl V to `pane.paste`. To send Ctrl V to terminal programs
while keeping Ctrl Shift V for paste, remove the Ctrl V binding in
**Settings → Shortcuts**, or add `{"keys":"ctrl+v","action":null}` to the
`shortcuts` array in `shortcuts.json`.

On Linux and macOS, Ctrl V goes to terminal programs by default for uses such as
Vim's block selection and the shell's quoted insert. If your dictation tool
sends Ctrl V, add `{"keys":"ctrl+v","action":"pane.paste"}` to the `shortcuts`
array to enable paste alongside Ctrl Shift V on Linux or Cmd V on macOS. You
can also replace the Paste shortcut in **Settings → Shortcuts**.

In Rex Rune's Vim copy mode, Ctrl V starts rectangular block selection even
when a single-chord Ctrl V shortcut is bound to Paste.

The following actions have no default key binding:

| Action | Args schema | Behavior |
| --- | --- | --- |
| `client.tab.goto` | `{"index": integer >= 1}` | Focus the 1-based tab in the current session |
| `client.tab.close` | None | Confirm closing the current tab |
| `client.tab.rename` | None | Open the current tab's rename dialog |
| `client.tab.mute` | Optional `{"window_id": string, "session_id": string, "muted": boolean}` | Mute or unmute a tab on this client. Local calls default to toggling the current tab; `session_id` requires `window_id`. Remote calls require explicit `window_id` and `muted` |
| `client.tab.close_others` | None | Confirm closing every other tab of the current session |
| `session.rename` | None | Open the current session's rename dialog |
| `session.next` / `session.previous` | None | Show the next / previous session, in sidebar order across connected hosts (wraps) |
| `session.refresh` | None | Read every connected host's session list again, and the layout of the session each shows (read-only; sessions normally follow the server's events without it) |
| `session.close` | None | Confirm closing the current session |
| `client.sidebar.collapse_others` | None | Collapse every host in the sidebar except the current one |
| `client.theme.choose` | None | Open the terminal theme list |
| `client.font.increase` / `client.font.decrease` / `client.font.reset` | None | Step the terminal font size one point within 8–48 pt, or return it to the default (11 pt off macOS, 15 pt on macOS). It applies to every terminal and is saved as `font_size`; interface zoom is untouched. `Ctrl Alt =`, `Ctrl Alt -` and `Ctrl Alt 0` are free to bind, but then stop reaching terminal programs |
| `client.about` | None | Open Settings → About |
| `client.version.copy` | None | Copy the version info, as Settings → About does |
| `client.debug.copy` | None | Copy the debug info, as Settings → About does |
| `client.issue.report` | None | Open the issue form in the browser |
| `pane.close` | None | Confirm closing the focused pane |
| `pane.focus_next` | None | Focus the next pane of the current tab, in the server's layout order (wraps) |
| `pane.focus_previous` | None | Focus the previous pane of the current tab (wraps) |
| `client.help` | None | Open this guide for the installed version in the browser |
| `client.search.next` | None | Find next: select the next older match in the focused terminal. With its search closed, search again for the last text searched there, or open the field when there is none |
| `client.search.previous` | None | Find previous: select the next newer match, or reopen the search as Find next does |
| `pane.select_all` | None | Select the focused terminal's screen and scrollback |
| `pane.copy_id` | None | Copy the focused pane's block ID to the clipboard |
| `pane.clear` | None | Send Rex's `terminal.clear` for the focused terminal, once. What it clears is the server's doing; this client has not yet been checked against a live server for it |
| `pane.reset` | None | Send Rex's `terminal.reset` for the focused terminal, once. What it resets is the server's doing; this client has not yet been checked against a live server for it |
| `pane.send_key` | `{"key": "single chord"}` | Send a synthesizable key directly to the PTY, bypassing Lua bindings |
| `pane.download` | None | Open the Download file… dialog for the focused pane (API revision 13). Never available to `client.perform` |
| `client.pane_headers.toggle` | None | Float the header on every pane that has none, or put them back; not saved |

Omit `args` for actions with no arguments (an empty object also works). For
argument-taking actions, supply exactly the required field: `pane.split` accepts
`direction` = `right`, `left`, `down`, `up` or `best_fit` (right of a pane wider
than it is tall, otherwise below it); `pane.focus` accepts `left`, `right`, `up`
and `down`; `pane.scroll` takes a signed 32-bit integer `lines` (negative scrolls
up). `pane.send_key` takes a single supported chord, not a sequence; for example
`{"key":"ctrl+b"}`.

## Shortcuts on macOS

On macOS the defaults are on Command (⌘), which terminal programs do not use, so
Control keeps its terminal meanings (`Ctrl C`, `Ctrl T`, `Ctrl W`) and nothing
needs Shift to stay clear of them. Each Linux default above is the same key with
Command in Control's place, except these:

| Shortcut on macOS | Linux default | Action |
| --- | --- | --- |
| ⌘T | Ctrl Shift T | New tab |
| ⌘W | Ctrl Shift W | Close the focused pane, or the tab |
| ⌘C / ⌘V | Ctrl Shift C / V | Copy / paste |
| ⌘F | Ctrl Shift F | Search the terminal |
| ⌘D / ⇧⌘D | Ctrl Shift D / Ctrl Alt D | Split right / down |
| ⌥⌘ arrows | Ctrl Alt arrows | Focus an adjacent pane |
| ⇧⌘[ / ⇧⌘] (and ⌘ Page Up / Down) | Ctrl PageUp / PageDown | Previous / next tab in the session |
| ⌘A | none | Select the terminal's screen and scrollback (`pane.select_all`) |
| ⌃⌘F | none | Enter or leave full screen (`client.full_screen.toggle`). A debug build's View menu has the system's own Enter Full Screen item, which answers ⌃⌘F first, so there rebinding it changes nothing. Not yet pressed by hand |
| Ctrl Tab / Ctrl Shift Tab | the same | Next / previous tab across sessions |
| Shift PageUp / PageDown | the same | Scroll local history |

So ⌘K switches sessions, ⇧⌘P opens Commands, ⌘, opens Settings and ⌘= / ⌘− / ⌘0
zoom.

- **Unbound Command keys** go to the program as Super, for the few programs that
  read it. ⌘M and ⌘W are the exception when nothing is bound to them: they stay
  the window's Minimize and Close. With a popup or Settings open, ⌘W closes that,
  not the window. ⌘Q and ⌘H are the system's.
- **Option** follows Settings → Terminal → **Option key**, as in Rex for macOS.
  **Automatic (by keyboard layout)**, the default, makes Option act as Alt on the
  U.S. and ABC layouts and type characters on every other layout, and reads the
  layout again when macOS says you picked another. **Acts as Alt** always sends
  Alt with the key, so Option+B reaches the program as Alt+B (ESC b) and
  Option+Shift+B as Alt+Shift+B. **Composes characters** types what macOS
  composes: ∫ for Option+B, or @ for Option+L on a German layout. **Left sends
  Alt** makes the left Option act as Alt and leaves the right one composing
  characters, dead keys included; **Right sends Alt** is the mirror. With both
  Options held, the key is Alt. Option with Control or Command, and Option with a
  key that types nothing (an arrow), are Alt in every mode. Option is Alt only
  while none of Rex's own fields has the keyboard: those fields (find, Commands,
  Settings, Add host) get Option's characters, from the first key after Rex has
  handled the one that focused them. In Composes characters, a shortcut bound to
  an Option key still takes it unless the chord is a dead key on that layout
  (Option+E, I, U, N or \` on U.S.), which goes to the system's input and reaches
  the pane as the composed text. Automatic reads the keyboard layout, not the
  input method, so Pinyin, Kotoeri or Korean over ABC counts as U.S.; Dvorak and
  Colemak count as other layouts. The encodings were checked by sending these key
  events to a Rex server on macOS. For the left and right choices,
  [`scripts/option-sides-private.py`](../scripts/option-sides-private.py) sends
  keys through the built client to a private Rex server: with Left sends Alt, left
  Option+B reaches the program as ESC b and right Option+B as ∫ on U.S., and the
  mirror with Right sends Alt. Those keys are sent as the window delivers them, so
  how macOS reports which Option is down, and the window turning that key into
  Alt, were not exercised. Pressing the keys by hand, whether Option+E is Alt+E
  rather than a dead accent in Acts as Alt or on the side that sends Alt, and
  switching layouts while Rex runs have not been tried.
- **Links** open on ⌘-click, because macOS makes Control+click the secondary
  click.
- **A `shortcuts.json` written on Linux** keeps its meaning: `ctrl+…` there is
  the Control key on macOS too, not Command. Write `cmd+…` for Command. In
  `shortcuts.json` and on the Shortcuts page Command is spelled `cmd`, and keycaps
  read Cmd and Option. The layer of built-in defaults is still named `linux` where
  a report names a binding's source, on every platform.

## Configuring shortcuts

In **Settings → Shortcuts**, press a row’s keys to replace or remove them, or
**Record shortcut** to give an unbound action a key. The recorder opens in that
row. Type a chord or a sequence of up to four chords, shown with **›** between
them. Press **Enter** or choose **Save** on the status line to save. **Escape**,
the Cancel icon or a click outside cancels. **Backspace** takes back a chord.
With none typed it removes the old binding, as the Remove icon does.
Start with Ctrl, Alt, Super (on macOS:
Cmd, Ctrl, Option), a function key or Shift with a named key. Plain typing and IME
composition are not recorded. Workspace shortcuts are captured, not run, while
the recorder has the keyboard. Conflicts are warned about before saving,
including overlapping sequences.

Recordings live in **`recorded_shortcuts` in workspace.json**, above the user’s
file, and are declared to every saved host. Replacing a mode-scoped binding keeps
its mode; conditional bindings keep their arguments. Actions needing arguments
that the row cannot supply stay read-only references. The **⋯** menu beside the
filter copies the shortcuts-file path or the recorded layer as JSON, and offers
**Reset all…** with confirmation. The copied JSON is a **workspace.json
fragment**, not a shortcuts.json file: it preserves named modes and
action-scoped removals. Reset forgets only recordings, never edits either user or
server configuration. **Change shortcuts…** in Commands opens this page; **Ctrl
Enter** (⌘ Enter on macOS) on a command opens its recorder when that command has a
valid binding target.

For file-based overrides, edit `$XDG_CONFIG_HOME/rex-rune/shortcuts.json`
(normally `~/.config/rex-rune/shortcuts.json`). With a custom `--config
/path/demo.json`, edit `/path/demo.shortcuts.json`. The app never writes this
file, except for the one-time import of custom bindings from nivox's legacy
`keybindings` field.

The preferred format is an object; a bare array also works. A missing, empty or
whitespace-only file means no overrides. Bad entries are skipped; invalid JSON
uses defaults and appears in Settings → Shortcuts → Problems.

```json
{
  "shortcuts": [
    {"keys": "ctrl+b>c", "action": "client.tab.new"},
    {"keys": "ctrl+tab", "action": null},
    {"keys": "ctrl+shift+tab", "action": null}
  ]
}
```

Layers run lowest to highest: **built-in defaults → each server’s Rex config →
shortcuts.json → recorded shortcuts**. The app sends its defaults, override layers
and action registry to `client.keymap`; `rex.bind`, `rex.unbind`, Lua-function
sequences and config-file actions participate in the same resolution. When the
session's host is offline, has not answered, or rejects the keymap request, local
defaults plus overrides work instead, or this computer's own keymap while [its
config applies](#this-computers-rex-config-in-every-session). A keymap error never
disconnects the host; Settings → Shortcuts retains its explanation. Config changes
refresh by hash and server instance, and every reconnect registers again. A host's
own keymap stays in effect until its replacement arrives.

### This computer's Rex config in every session

When a Rex server runs on the computer Rex Rune runs on, its config also applies to
sessions on other hosts, as in Rex for Mac and Windows
([#379](https://github.com/shuv1337/rex-rune/issues/379)). For a session on another
host the layers are, lowest to highest: **built-in defaults → that host’s Rex config →
this computer’s Rex config → shortcuts.json → recorded shortcuts**. This computer's
config wins a key both bind, its `rex.unbind` removes the host's binding on that
key, and the host's config adds whatever is left free. A mode both define by the same
name is one mode, with this computer's keys first; a mode is exclusive when this
computer's config says so, or when the host's does and the mode still holds one of the
host's keys. Sessions on this computer keep their layers as above.

What it needs and what it never does:

- "This computer's server" is the saved host whose address is exactly this user's own
  Rex socket (the default first host), and only while Rex Rune is already connected
  to it. A server reached at any other address, `REX_SERVER`, SSH or HTTPS included,
  is never taken for it, and there is no setting to pick another one. Rex Rune never starts, stops, probes or reconfigures a server for this, makes
  no extra connection and creates no session. With no such host, or while its server
  is not running, every host keeps its own keymap, and the layer arrives when the
  server does. Windows has no local socket transport yet, so nothing changes there.
- The Rex servers still do all the resolving. Each host gets the same `client.keymap`
  request as before. Rex Rune then sends the host's resolved bindings (keys, action
  names and arguments) to this computer's server as a lower layer and uses the map it
  returns. Nothing from this computer's config is sent to another host.
- A host that runs as the same machine and account as this computer's server reads
  the same files, so it is not layered.
- A host that is offline, has not answered or rejected the keymap request has no
  config to layer under: this computer's own keymap is used for it.
- A stale layered map is never used: when this computer's config or the host's is
  reloaded, this computer's server goes away, the host reconnects or the switch is
  turned off, the layered map is dropped at once, a pending key sequence is dropped
  and a key mode entered under it ends at that moment, not when the new map arrives.
  Until it does, the host's own keymap applies, as it does without this feature.
  Nothing typed so far is replayed. If this computer's server refuses the request, the host
  keeps its own keymap and Settings → Shortcuts says why.

What runs where, for a session on another host:

| Binding | What happens |
| --- | --- |
| A client action (`client.tab.new`, `pane.split`, `client.mode.enter`…), from either config | Runs in Rex Rune, on the session on screen |
| The host's own custom action or Lua function | Sent to the host, as before |
| A block action (`com.superlogical.terminal.reset`…), from either config | Sent to the host that owns the block |
| A custom action (`rex.action`) of this computer's config | Runs on this computer's server for the session on screen, as below |
| A Lua function bound in this computer's config | Skipped: Rex's `client.key` only reaches the server that owns the session, so the key goes to the next binding on it, or to the terminal. Define it with `rex.action` and bind the action's name instead |

Settings → Shortcuts lists the skipped Lua functions once under Problems, and its rows
say which config a binding comes from ("This computer's Rex config, init.lua:12",
"devbox's Rex config, keys.lua:3"). A host's binding is never treated as this
computer's, whatever the host reports as its source, so a host's config can never run
one of this computer's actions. Remote control and its per-host consent are unchanged:
no request from another client can start one either.

#### This computer's actions in a session on another host

A custom action of this computer's config runs for a session on another host from its
key, or from Commands, which lists the ones that need no arguments under **This
computer** (one with the same title as a host's action is listed once, as this
computer's). It runs as in Rex for Mac and Windows: on this computer's server, with
`ctx.server` set to the host's name and `ctx.session_id` and `ctx.block_id` the host's.
Rex Rune sends Rex's `client.action` with `server` and `servers` naming that host alone,
under a random id that is never its address. `rex.exec` runs on this computer and
`rex.exec.session` on the host, by Rex's own rules. A `rex.ui` question comes from this
computer's server, under its **Allow script prompts** switch.

The calls the action makes on the host (`rex.call`, `rex.session`, `rex.block.call`)
come back to Rex Rune, which makes each one once on its own connection to the host, as
this client, and passes back the result or the host's error unchanged. It refuses, at
once and without asking the host, only what would change this client's own standing
there or what Rex Rune itself does only after you confirm: `client.*`,
`session.attach`, `session.attach_all`, `session.bootstrap`, `session.detach`,
`data.*`, `server.stop`, `server.tailscale.*`, `hosts.put` and `hosts.remove`
(`block.method` is judged by the method it names). Everything else is made, including
methods newer than this client, because the caller is your own config and Rex's helpers
make calls nobody can list ahead of time. A refused call fails in Lua with an error that
names the method. Limits: 64 calls per action, one at a time, 8 seconds each (a call
that runs out says it may have run). A call no running action asked for is refused at
once, so no action waits on Rex Rune.

While the action runs, what you type to the host waits behind it, as for the host's own
actions, for at most 35 seconds, and goes on at once if the action asks a question.
Client actions the action queues with `rex.client.queue` run on the host's session
under the same rules as the host's own: only if the host, session and keymap are
unchanged and no dialog is open, and never one that needs you in person. The action is
sent once and never retried; a call is made once; an answer that arrives after either
connection changed is dropped. Nothing is started, stopped or created on either server
by this, other than what the action itself asks for.

#### Reload and Copy for both servers

Commands has **Reload config** and **Copy config file path** for the server of the
session on screen, named for it ("Reload devbox's Rex config", "Copy devbox's config file
path"; "this computer's" when that server is this computer's). While the switch below is
on and the session is on another host (one that does not run as the same machine and
account, which reads the same files), it also has **Reload this computer's Rex config**
and **Copy this computer's config file path**, which act on this computer's server and no
other. Both stay listed while that server is not running, disabled with the reason; Copy
is also disabled until the server has sent its keymap, which carries the path. A host
whose name could pass for this computer's is named in quotes ("Reload “This computer”'s
Rex config"). A key bound to `client.config.reload` or `client.config.copy_path` always
acts on the session's host, whichever config the binding comes from; this computer's
rows have no action, so no key can be recorded for them.

Each row acts only on the server and connection it was listed for. If the host on screen
or that connection changes while Commands is open (a move to another host that fails and
comes back, a reconnect), the row is refused and nothing is sent; it is never run on
another server.

Reload sends the server the same `server.config_reload` request Reload config always
sent, on that server's own connection, once: the server reads its config again and
restarts nothing. If the connection it was asked on has ended by the time it is sent,
it is not sent; nothing is retried. Rex answers a config with mistakes with success and
a list of problems: an error is a part it skipped, and a file that does not load at all
leaves the last config that loaded in use. Rex Rune then says the config has errors (or
warnings) and shows the first one, never that it reloaded cleanly. Copy copies only the
path the server reported with its keymap; Rex Rune never reads or opens the file. Each
leaves one notice that names the server ("Reloaded this computer's Rex config.", "Could
not reload devbox's Rex config: …", "devbox's Rex config has errors (init.lua:3: …)"),
and Settings → Shortcuts → Files lists each config file under its owner's name.

Turn it off with **Use this computer's Rex config in every session** in Settings →
Shortcuts (on by default; `"local_rex_config": false` in workspace.json). Off, every
request Rex Rune sends is what it sent before this feature. The switch is disabled,
with the reason, when no saved host is this computer's server or it is not running.
Any single binding can still be replaced or removed by recording over it or with a
`null` entry in shortcuts.json.

Known limit: recorded shortcuts and `shortcuts.json` are declared to every connected
host, as they always were. An entry that names one of this computer's custom actions
therefore sends that name and its arguments to those hosts too.

## Rex action compatibility

Settings → Shortcuts lists supported actions even when **Unbound**, with their
action names; compatibility spellings are marked **alias**. This is a focused
subset of the [official Mac action
reference](https://www.superlogical.com/rex/docs/reference/mac-actions), not full
Mac parity. Every newly added compatibility action is **local-only**; the remote
allowed set below is unchanged.

| Status | Actions / behavior |
| --- | --- |
| Supported | `client.config.reload` (Reload the host's Rex config) rereads local shortcut overrides and requests `server.config_reload` on the session's host (its `init.lua`, not a server restart), whichever config the key came from. Rex permits reload only over a local Unix socket or SSH-forwarded socket; HTTPS/Tailscale hosts return an error notice. `client.config.copy_path` copies that host's reported config path. Commands names the host in both rows, and in the notice each leaves; this computer's server has its own rows ([above](#reload-and-copy-for-both-servers)). |
| Supported | `pane.resize` takes `direction` (`left/right/up/down`) and optional positive numeric `amount` (percentage points of the split, default 5). It moves the next border from server geometry, clamped like a divider drag. `pane.balance` evenly distributes branches along each same-direction split chain; `pane.move` swaps with the neighbour in `direction`. |
| Supported | `pane.rename`, `pane.close_others` (confirmation), `pane.move_to_tab` (picker for another tab in the same session; optional `window_id`). No program is restarted by a move. |
| Supported | `session.close/next/previous/refresh`; `client.host.switch/add/remove`; `client.tab.close_others` and `client.tab.move` (`direction`: `left/right` or `backward/forward`). |
| Supported | `client.tab.move_to_previous_session` and `client.tab.move_to_next_session` (API 22+, no arguments, unbound). In Commands, move the current tab to the end of the adjacent session on this host. You stay in the source session. Neither command wraps. |
| Supported | `pane.select_all`, `pane.focus_next/focus_previous`, `client.font.increase/decrease/reset`, and `client.scroll.page_up/page_down` (one visible page). |
| Supported | `client.mode.enter` (`name`, optional boolean `once`), `client.mode.exit/exit_all`: host-defined modes, nesting, sequences, exclusive modes, blocked keys and Escape to leave. The innermost active mode, a once mode included, is named in a toolbar chip for as long as it lasts. |
| Aliases | `pane.focus.left/right/up/down`, `pane.split.left/right/up/down/auto`, `pane.move.left/right/up/down`; `client.tab.move.backward/forward`; `client.find.open/next/previous` for `client.search[.next/.previous]`; `client.theme.change` for `client.theme.choose`. Find next/previous also accept `when = "searching"`. |
| Supported | `client.prompt.previous/next` (`Ctrl Shift Up/Down`) moves only this client’s viewport between shell OSC 133 prompt groups, relative to the viewport top, without wrapping. No marks means no movement. Commands lists both; `pane.prompt_previous/prompt_next` are aliases. No PTY input, ownership claim or server layout change. Verified through real snapshots and live streams; see [M3.7 evidence](parity-2026-11/prompt-navigation.md). |
| Recognized, not supported | `pane.move_to_new_tab`: the supported server API cannot create a window containing an existing block; `session.new_window` starts new programs. This produces an explicit Problems diagnostic and a notice when invoked, not a silent no-op. |
| Not applicable | Mac system permissions, Quick Look and Sparkle updater actions. Native multi-window, floating-pane controls and other reference actions not listed here are not implemented by this compatibility pass. |

Declare modes in the host's `init.lua` (or this computer's, which then applies to
every session; see above), using [Rex's key-mode
syntax](https://www.superlogical.com/rex/docs/customize/key-modes); local
`shortcuts.json` can bind entry/exit actions but does not define mode-scoped keys.
Leaving a mode, running a once mode's key or Exit all key modes takes the chip
away at once. A mode belongs to the host, session, keymap and connection it was
entered under, and Reload config, a changed host, session, connection or keymap
end it where that change happens rather than at the next key: switching away and
back does not bring back a mode that was ended that way. The chip appears the
moment an accepted entry takes the mode, whether a key or a host action ran it;
entering a mode shows no notice of its own. In a narrow window the chip is the
mode's name alone, cut to fit, with the whole name in its tooltip. Resize
amounts and the same-session move picker above describe Linux
behavior: the Mac action index does not publish full argument schemas, and exact
Mac behavior beyond its documented examples is not claimed. Move-to-new-tab
remains a gap in [#44](https://github.com/shuv1337/rex-rune/issues/44).

## Remote control

Settings → Remote Hosts has a **Remote control** switch for each saved host, **off
by default, including local hosts**. Changing an endpoint turns it off again.
Commands can turn it on or off for the host on screen. With it on, `rex do` and
`client.perform` can run eight view-only actions (`session.select`,
`client.tab.goto`, `client.tab.next`, `client.tab.previous`, `pane.focus`,
`pane.zoom`, `pane.scroll`, and `client.sidebar.toggle`) and mute a tab
(`client.tab.mute`) on that host. `rex open` can ask the client to open a
web link (`client.url.open`). Remote actions cannot create or close terminals,
type, access the clipboard, open Rex Rune dialogs, start a download, change
interface zoom, or change state on another Rex host. Refusals name the server
command to use instead where one exists
(`rex window new`, `rex send-key`, `rex capture`, etc.). Actions remain listed even
with the switch off.

`session.select` shows a session on the requesting host, switching to that host if
needed; an optional `window_id` selects a tab. It replies only after navigation is
acknowledged, or fails after five seconds. Unknown sessions/tabs return
`not_found`. All other view-only requests must match the host, session and pane on
screen. Navigation runs only after a pause in typing, and never while a text field
has focus. The pause must last at least 1.5 seconds, counted from the last input a
live terminal took: a key sent to it (typed, or by `pane.send_key`), composed text,
or a paste (the clipboard, the primary selection, Insert path or Go to directory).
Caps Lock and Num Lock do not count, and neither does a key that a shortcut, popup
or field took, so a `rex.ui` picker opened by a shortcut can select a session as
soon as the picker closes. All view-only remote actions
are refused while a text field has focus, a panel is open or a key sequence is
pending.

`client.tab.mute` requires both `window_id` and `muted` (`true` or `false`) on
remote calls, with an optional `session_id`, so scripts stay explicit and
idempotent. It touches no focus, keyboard, or view, so it runs unattended even when
a panel is open, a field has focus, a key sequence is pending, the user is typing,
or the requesting host is off screen. Target lookup is strictly confined to the
requesting host across both opened and background session views (fetching a listed
unloaded session's read-only view on demand without selecting or attaching it); an
unknown session or tab returns `not_found`, and a mismatched envelope `session_id`
or `block_id` returns `refused`. Remote calls with only `window_id` match
already-loaded sessions; supplying `session_id` (in `args` or the request
envelope) also fetches an unloaded listed session on demand. Muting a tab closes any active desktop
notification for it. Repeating the same muted state succeeds without rewriting
`workspace.json` or emitting a duplicate notice; a state change shows a six-second
in-app notice naming host, requester and tab.

`rex -C LABEL open https://example.com/` opens a link in the default browser on
the machine running Rex Rune. The requesting host's **Remote control** switch
applies even when a different host is on screen. The action accepts one absolute
HTTP or HTTPS URL per request, with no embedded credentials and up to 8192 bytes
both before and after normalization. A host gets up to five launch attempts in
any 30-second period, including attempts that fail to start the opener. Invalid
URLs and busy-opener refusals do not count. If four remote URL openers are still
running across all hosts, further requests are refused until one finishes.
Linux and BSD use `xdg-open`; macOS uses `open`. Windows does not offer the action.
Other schemes, including `file:`, are refused. `rex open FILE` is not built yet
([#381](https://github.com/shuv1337/rex-rune/issues/381)); it depends on opening
files, which is
[agreed in principle only](parity-rules.md#agreed-in-principle-only) and waits
for its own security review.

Requests not acted on within five seconds are discarded, including time buffered
during a busy connection step (counted conservatively from that step's start).
Replies never cross a reconnect. Performed view and URL requests get a six-second
in-app notice naming host, requester and action. The first request refused because
control is off shows one explanatory notice per host per launch. Requester
identity is displayed but isn't used as a second permission filter.

The **Client label**, also in Remote Hosts, defaults to this computer's current
hostname (or “Rex Rune” if empty), without saving that default as an override. It
is visible to clients on every connected server and can be edited (reopen the app
to apply it). Use `rex -C LABEL actions` to list actions, then, for example, `rex
-C LABEL do client.sidebar.toggle`. Local shortcuts and queued actions from this
client's own `client.action` are independent of Remote control.

```sh
rex -C LABEL do session.select session_id="$REX_SESSION"
rex -C LABEL do session.select session_id=SESSION window_id=WINDOW
rex -C LABEL do client.tab.goto index=2
rex -C LABEL do client.tab.goto index=-1  # last tab
rex -C LABEL do client.tab.mute window_id="$WINDOW" muted=true
rex -C LABEL do client.tab.mute session_id="$REX_SESSION" window_id="$WINDOW" muted=false
rex -C LABEL open https://example.com/
```

`session.select` can also be bound with fixed arguments in `shortcuts.json` or
queued by Lua; it does not add an argument-free Commands entry. Cross-host remote
control was checked against two private preview.14 servers, with the second
reached through a real `ssh://` socket forward and disposable SSH keys. Run
`scripts/remote-control-acceptance.py` with `REX_BIN` pointing to a built client
and preview.14's `rex` on `PATH`; it owns its servers, sockets, HOME/XDG state and
Xvfb display under `~/.cache/agent-ws/`, and stops all its processes by PID. It
also captures Settings → Remote Hosts and the performed-request notice. If a
private `sshd` cannot run, it reports that and checks two local sockets instead.
Run `python3 scripts/url-open-x11.py --rex /path/to/extracted/rex` with `REX_BIN`
pointing to a built client to check URL opening against a private server on
API 27 or newer and a fake `xdg-open` that records arguments without launching
a browser.

## More recipes

Later entries win; `null` frees those exact keys for the terminal. Hand edits
reload when the window regains focus or Settings opens, gated by file mtime and
length. `cmd`/`super` means Super, not Ctrl. Physical keys use W3C names such as
`ctrl+[KeyT]`; sequences use `>`, Escape cancels, and a failed tail goes to the
terminal without retrying it as a new shortcut. Non-ASCII bindings such as
`ctrl+é` work in the client but are not readable by the server's parser, like the
client-only `ctrl++` extension. Ordinary terminal keys still use `client.key`.

```json
{
  "shortcuts": [
    {"keys":"ctrl+shift+t", "action":null},
    {"keys":"ctrl+b>c", "action":"client.tab.new"},
    {"keys":"ctrl+b>shift+5", "action":"pane.split", "args":{"direction":"right"}},
    {"keys":"ctrl+b>ctrl+b", "action":"pane.send_key", "args":{"key":"ctrl+b"}},
    {"keys":"ctrl+1", "action":"client.tab.goto", "args":{"index":1}}
  ]
}
```

`pane.send_key` is the explicit escape hatch through `block.event` (press and
release); normal keys and forwarded Lua sequences use `client.key`, with the
server’s original prefix spellings. Action arguments are checked before dispatch.
Keys accept modifier aliases, named keys, F1–F12, W3C physical codes and `>`
sequences. Letters follow the keyboard layout, with physical US-position fallbacks
on non-Latin layouts; Shift stays a modifier instead of being folded into the key.
Caps Lock and Num Lock, as the layout reports them, are no shortcut's key: they
run no binding, the recorder ignores them, and they leave a pending sequence
waiting. A `[CapsLock]` binding names the physical key, so it runs only where the
layout makes that key something else, such as Escape under `caps:swapescape`.
From the main view, with no popup, pending sequence, copy mode
or focused field in the way, they go to the focused terminal as `caps_lock` and
`num_lock` press and release, named after what the key does: under
`caps:swapescape` the Escape key sends `caps_lock`, never `escape`. Ghostty encodes
them only for a program that turned on the kitty keyboard protocol's report-all-keys
flag; every other program receives no bytes. The layout-switch keys stay the
keyboard's.
The shortcut recorder, key modes and pane-resize bindings are described above.
Commands runs a server action with `client.action` (origin `palette`) for the
session and pane on screen, once: a failure is a notice and is never retried.
Server actions that require arguments are not listed. `client_call_requested` is
relayed only for this computer's actions run for a session on another host ([see
above](#this-computers-actions-in-a-session-on-another-host)); one host's config
reaching another host's sessions is not implemented
([#20](https://github.com/shuv1337/rex-rune/issues/20)). Agents should use Rex's
session, window and block commands for server state, and show refusal messages.

The parser, sequence machine, action-registry structure and repeat suppression
adapt Andrea Zito ([nivox](https://github.com/nivox))’s `8037d78` work. Importing a
legacy `keybindings` field drops copied defaults, writes only custom entries once,
and reports a move only when at least one custom entry remains.

Server action calls use a dedicated 35-second timeout (Rex allows an action 30
seconds). The host's control loop is serial: later input and control commands
queue behind a running action. Failed or timed-out input is never replayed
automatically. Known returned client actions are performed once, in order;
unknown names are ignored. A host's own action advertises no `servers` list;
only this computer's action for a session on another host names that one host. A
returned action whose original host, session, pane or local keymap generation is
no longer current is skipped with an informational notice rather than applied to
a different target.

Settings → Shortcuts is a searchable list and recorder for supported actions,
including unbound actions and aliases that are bound. Alternate bindings share a
row; keycaps spell a literal `+` as **Plus** and join sequence steps with “then”.
Filter by action name, category or keys (for example `ctrl+shift+d` or
`ctrl+b>c`). Key matches include shadowed bindings in priority order within each
mode, with source, mode and conflict notes. Escape clears the filter, then closes
Settings. Persistent Problems include unsupported-action diagnostics; Files lists
both config paths. Recording never writes `shortcuts.json`. Commands shows the
highest binding for each action and argument set, or no shortcut when unbound.
Only settings-source diagnostic sets toast, once per distinct set per host; file
and default-layer diagnostics stay in Problems. A pending sequence shows `Ctrl B
…` in the toolbar. Host/pane/session/focus/map changes and opening a dialog cancel
it.

Outside the recorder, only popup navigation/editing keys and Escape cancelling a
sequence stay reserved; zoom is global (including fields), but still rebindable.
Hold-to-repeat works for zoom, terminal font size, pane focus (by direction or
next/previous) and scroll, within-session tab navigation (Ctrl PageUp/PageDown)
and global tab cycling. Other completed shortcuts and prefix repeats are
suppressed, and releases only reach terminals when presses did.
