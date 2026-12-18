# Session links

A `rex://session` link names one session, or one tab of it, on a saved host
([#420](https://github.com/shuv1337/rex-rune/issues/420)).

```text
rex://session?host=<endpoint>&session=<session ID>
rex://session?host=<endpoint>&session=<session ID>&tab=<tab ID>
```

## Copying a link

Right-click a session in the sidebar or the toolbar's session chip for **Copy
session link**, or a tab in the toolbar or the sidebar for **Copy tab link**.
Both work while the host is offline and send nothing to the server.

`host` is the saved host's endpoint in its canonical form (lower-case scheme and
host name, no default port, no trailing `/`), percent-encoded where needed. A
copied link never carries anything secret from that endpoint: a web endpoint
(`https`, `http`, `wss`, `ws`) loses its user name, password, query and fragment,
and an SSH endpoint keeps its user name but loses a password. SSH endpoints
containing `?` or `#` cannot be copied as links. `host=local` is also read, and
names the saved host with this computer's own Rex socket.

## Opening a link

Click the link, run `xdg-open '<link>'`, or run `rex-rune '<link>'`. The desktop
entry declares `MimeType=x-scheme-handler/rex;` and `Exec=rex-rune %u`, and the
`.deb`, `.rpm`, pacman, Nix and AppImage packages and `install.sh` install that
entry; a desktop picks it up once its MIME cache is refreshed
(`update-desktop-database`, which `install.sh` runs).

- **A host must be saved.** The link's endpoint is matched against saved hosts
  in their canonical, secret-free form. No match, or more than one, leaves the
  window as it was and says so. A link never adds a host and never connects to
  one that is not saved; `REX_SERVER` is not consulted for a link launch.
- **A session link** selects the session, showing the tab this client last
  showed there.
- **A tab link** focuses that tab. Rex checks that the tab belongs to the
  session (`session.focus_window`); a tab that closed leaves the selection where
  it was and says so.
- **An offline host** is waited for, up to 30 seconds, then the link gives up
  with a notice.
- **Not from terminal output.** Ctrl+clicking a `rex://` link that a program
  printed in a pane does nothing: **Links that open apps** never hands the
  `rex` scheme to the desktop, so a program cannot move this window to another
  session ([#415](https://github.com/shuv1337/rex-rune/issues/415)).
- **An open question or form** (a script's prompt, a confirmation, a rename or
  other form) is never dismissed by a link: the link is refused with a notice
  and the dialog keeps what was typed. Menus and lists close.

## Which window takes a link (Linux)

Every Rex Rune window on Linux listens on a Unix socket of its own (mode 0600)
in a private folder (mode 0700) under the user's runtime folder:
`$XDG_RUNTIME_DIR/rex-rune/links-v1/<scope>/`. The scope is a hash of the
settings file's path and the display (`WAYLAND_DISPLAY`, `DISPLAY`), so a link
reaches only windows that read the same saved hosts on the same desktop. Each
window also records when it last had the keyboard.

A launch with a link offers it to those windows, most recently focused first,
with the launch's activation token (`XDG_ACTIVATION_TOKEN` or
`DESKTOP_STARTUP_ID`). The window reads the link again, opens it, comes forward
and answers; the launch then exits with status 0. Sockets of windows that have
ended are removed. When no window takes the link, the launch opens a window of
its own and opens the link there, after its hosts connect.

This is not a single-instance app: every launch without a link, `-e` and the
xdg-terminal-exec arguments included, still opens its own window. A restart
after an update does not open the link again. On macOS and Windows a link
always opens a new window.

## What is refused

A link is read strictly and refused, without repeating it, when it:

- is longer than 2048 bytes, or contains whitespace, control characters or
  characters outside ASCII;
- has a user name, password, port, path or fragment around `session`;
- has a key other than `host`, `session` and `tab`, gives one twice, or leaves
  one empty;
- has an escape that is not `%` and two hex digits, or one that decodes to a
  control character or to bytes that are not UTF-8;
- has no `host` or `session`, or a session or tab ID with characters other than
  letters, digits, `-`, `_`, `.` and `:`.

`rex://pair` links are recognised and refused as not supported; their contents
are not read. A refused link on the command line is a usage error (status 2).
