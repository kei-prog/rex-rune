# Rex Server API 32 through 37 compatibility

Rex `1.0.2-preview.1` advertises API **0 through 37**. Rex Rune 0.16.4 offers
at most 31, so it negotiates 31 with it; the refreshed SDK lets Rex Rune
negotiate 37, and it still negotiated 21 with snapshot 2562.
[API 28-31](server-api28.md) covers the previous range and [API 38-41](server-api41.md) the next.

## Server build

The build was tested as a disposable Linux x86-64 server with an explicit
private Unix socket, isolated HOME and XDG directories, its own state and
config, and no inherited SSH agent or desktop session.

| Source | `server.version` | Build time (PST) | Commit | API |
| --- | --- | --- | --- | --- |
| Preview tarball `rex-linux-amd64.tar.gz` | `1.0.2-preview.1` | Dec 4, 2026 2:50:17 PM | `e4ea8225448e191c2a6bbff3a17cef3fc124c5f0` | 37 |

It reported `platform: linux_amd64` and `dirty: false`. The tarball came
from Superlogical's preview channel
(`https://blob.superlogical.com/download/rex/preview/latest/rex-linux-amd64.tar.gz`,
which redirects to the commit's release path) and was extracted without
installing it.

| SHA-256 | Value |
| --- | --- |
| Tarball | `3c42817a5b471990c3de09fb8e065de5068feb38f156bd10e24b1fd5ee335d50` |
| `rex` | `647467a17ab41f24ff1b576c5a8b0189f79bc47ee4d0390a2c46d723246db324` |

The inspection that preceded this change also found that the Arch snapshot
`rex-1.0.2alpha3024-1` (`1.0.2-snapshot.3024`, commit
`12ce71760c4761c2025b5007fee631df9ff88044`, also API 37) serves a
byte-identical `/api/help` and `/llms.txt`; it was not run here. The older branches below also ran
against snapshot 2562 (`0.1.0-snapshot.2562`, commit `9e2eef18`, API 21).

## Wire changes

`vendor/rexrs/codegen/help.json` is `rex api list --json` from the private
server, byte-identical to its `/api/help`. The catalog grew from 375,691 to
386,836 bytes. The 82 control methods are the same; the terminal block gained
one method, `input`. No methods were removed; `undoable` was replaced (see 33).
The table quotes the server's own revision notes, which are compiled into the
binary.

| API | Server change | Rex Rune |
| --- | --- | --- |
| 32 | `server.tailscale.enable` takes optional `outbound`, and the Tailscale status in `server.status` and `session.bootstrap.server_status` reports it. A local-only HTTP route, `GET /api/tailnet/dial`, connects a client on the server's machine to one of its saved hosts through the built-in node. | Decodes status with or without `outbound`, and reads a report without it as off. Settings → Server's **Connect through this server's Tailscale** switch (#432) sends `outbound` with the reported `allow_tailnet_members` while built-in Tailscale is on, on 32 or newer, tagged or not, and a member access change echoes the reported value; turning built-in Tailscale on still leaves it out, so Rex uses its default ([record](parity-2026-11/M3.3-server-tailscale.md)). While the server on this computer's own socket reports it on and running, saved `https://` tailnet hosts dial through the route first ([below](#tailnet-dial-432)). The route asks to upgrade to `rex.tailnet.tcp.v1` on 32 and 33. |
| 33 | `block.close`, `session.close_window` and `session.destroy` take `undoable_for_secs` (a whole number of seconds, held for at most 600) in place of `undoable`. **A server at this revision ignores `undoable`**, so a client that negotiates 33 and still sends it can no longer undo a close. The server translates for older clients: `undoable: true` from a client below 33 becomes 60 seconds. | Sends `undoable_for_secs` with the Undo Close time limit (Settings → Interface → Closing: 30, 60 by default (`DEFAULT_UNDO_CLOSE_SECS`, the hold every earlier revision gave), 120 or 300) on a person's close when it negotiated 33 or later, neither member when the limit is Off, or `undoable_for_secs: 600` (`MAX_UNDO_CLOSE_SECS`) whatever the limit for a close that skipped its question under Ask before closing's If a program is running ([#223](https://github.com/shuv1337/rex-rune/issues/223)); `undoable: true` on 20 through 32 unless the limit is Off; neither below 20, and never both. Automated `HostCommand::Request` closes send neither. |
| 34 | A local-only HTTP route, `GET /api/pairing/dial`, connects a client to a server its user paired with, over one shared tunnel. `/api/tailnet/dial` now upgrades to `rex.bytes.v1`. There is no control API change. | `/api/tailnet/dial` asks for `rex.bytes.v1` from 34 on. `/api/pairing/dial` is not used; paired-server dialing is out of scope. |
| 35 | Terminal blocks have `com.superlogical.terminal.input`, whose `parts` (each exactly one of `text`, `paste` or `key`) are encoded and queued as a single write; the reply is `bytes_written`. Below 35 the call fails with `revision_too_low`. | Generated as `terminal::Input`; the app keeps its existing input paths. The keymap reply lists the new block action; it needs arguments, so Commands does not offer it. |
| 36 | `block_created` and `block_closed` carry `creator_name`, `flavor` and `label`; `block_closed` adds `reason` (`request`, `exit` or `session`, with unknown values to be read as `request`). Blocks from `session.list_blocks` and `session.describe_block`, and block candidates from `target.resolve` and `target.complete`, carry `layer_id`. Peers below 36 see none of these. | The event handlers read only `block_id`, so both shapes clean up the same way. `layer_id` is decoded and unused. |
| 37 | `com.superlogical.terminal.format` takes optional `area` with `from` and `to` (each `"cursor"` or `{tag, x, y}` with tag `active`, `screen` or `history`) and `rectangle`. Older servers ignore `area` and return the whole terminal. | Generated as `terminal::Area`; the app does not call it. |

Other catalog changes are documentation: `client_id` is now optional, but
must name the caller, on the client methods that refused it before, and
`block.event` explains how a paste submits. Rex Rune sends none of these
members. `client.perform`, `client.reply`, `rex.ui` prompt events,
`focus_history.reverse`, terminal `ports`, `program_resume_records` and the
`hosts.*` methods did not change.

The SDK's generator picked the object branch of an `anyOf`. `area.from` and
`area.to` are the catalog's only members that allow a string as well, so the
generator now gives those `serde_json::Value`, which can hold `"cursor"` or a
point. No other generated type changed shape because of it.

## Private acceptance

| Check | 1.0.2-preview.1 (API 37) | Snapshot 2562 (API 21) |
| --- | --- | --- |
| `rex-probe --version-only` | Negotiated 37 | Negotiated 21 |
| `api-compat-private.py` | Pinned 0, 1, 3, 4, 7, 8, 9 and 24 through 37 (22 passes, clean `server.stop`) | Not run |
| `undo-close-private.py` | Pane, tab and session restored with the original live PTY and a fresh stream at 37, sending `undoable_for_secs: 60`; empty history kept the host connected | Same at 21, sending `undoable: true` |
| `program-resume-private.py` | Checks 1 through 9 passed; the metadata worker ran at 37 and `env` stayed out of its output | Check 6: stayed connected with zero resume reads |
| `prompt-contract.py` | Passed wire and production worker at 37 | Passed wire and production worker at 21 |
| `url-open-x11.py` | Passed with private Xvfb and a fake opener | Not run |

The Undo Close time limit was checked later with the same script (`--only-api37`) against a private copy of `1.0.2-snapshot.3201` (commit `e9f65b62`, negotiating 37): a pane closed with `undoable_for_secs: 30` came back through Undo close 3 seconds later with its shell still running, and after a second close and 33 seconds the server answered **Nothing to reopen** and the shell had ended; a pane closed with the limit Off (neither member) left nothing to reopen and its shell ended at once.

`api-compat-private.py` now also checks the API 32 through 37 changes live at
each pinned revision from 24 up, on its own connection:

- Tailscale `outbound` is absent from `server.status` while built-in
  Tailscale is off.
- A close with `undoable: true` can be undone at 24 through 32 and not at 33
  through 37. At 33 and later, `undoable_for_secs: 1` cannot be undone after
  2.2 seconds, and `undoable_for_secs: 60` can.
- `terminal.input` with a paste and Enter submits a line at 35 and later; at
  24 through 34 it fails with `revision_too_low`, and the probe types with
  `write` instead.
- `layer_id` is on a listed and a described block only at 36 and later, and
  `block_closed` says `reason: "exit"`, `creator_name` and `flavor` for a
  program that exits and `reason: "request"` for a closed block, with none of
  them below 36.
- `format` with an `area` of the first two rows returns only those rows at 37
  and the whole terminal below it.

The focus-history and ports scripts need an API 14 server as well, which was
not at hand, so they were not run; their worker paths did not change. No
device was paired, no Tailscale node ran, and neither HTTP dial route was
called. The all-features client suite (1,808 tests), the no-default-features
suite (673 tests), the vendored SDK suite (189 tests), formatting and Clippy
passed.

To reproduce the main checks, set `rex` to the extracted server, `rex_api21`
to the extracted 2562 server, `client` to the built app, and `revision` to the
expected API:

```sh
rex-probe --version-only "unix:///path/to/private/rex.sock"
python3 scripts/api-compat-private.py --rex "$rex" --max-revision "$revision" --probe target/debug/examples/api_compat_probe
python3 scripts/undo-close-private.py target/debug/examples/undo_close_probe "$rex_api21" --api37 "$rex"
python3 scripts/program-resume-private.py target/debug/examples/program_resume_probe "$rex" "$rex_api21"
REX_BIN="$client" python3 scripts/url-open-x11.py --rex "$rex"
REX_SERVER_BIN="$rex" REX_PROMPT_PROBE=target/debug/examples/prompt_probe \
  python3 scripts/prompt-contract.py --revision "$revision"
```

## Tailnet dial (#432)

`src/transport/tailnet.rs` is the client side of `GET /api/tailnet/dial`, and
`src/app/tailnet_relay.rs` decides when it is offered.

- **Who offers it.** Only the saved host whose endpoint is exactly this user's
  own socket (`platform::local::default_socket_endpoint()`, the same host
  `home.rs` calls home: never `REX_SERVER`, a shared-list row, an `ssh://`
  forward or another Unix socket), while it is connected on API 32 or newer
  with a fresh status (`tailscale_stale` false) that says `running` with
  `outbound: true`. Anything else withdraws it at once, as does that host
  leaving or being replaced, or a shared row linking to it. That socket named
  for one launch by `--endpoint` or `REX_SERVER` and not saved (including a
  first run without a settings file) never offers it. Unix only
  (`platform::local::TAILNET_RELAY`).
- **Who uses it.** Only hosts the person saved, on an `https://` or `wss://`
  endpoint whose host is a MagicDNS name (`<machine>.<tailnet>.ts.net`, whole
  labels) or a Tailscale address (`100.64.0.0/10` without `100.100.100.100`,
  `fd7a:115c:a1e0::/48` without `fd7a:115c:a1e0::53`), with no user, query,
  fragment or path (checked on the text as written, so `https://@host` or
  `/foo/..` is refused before URL parsing tidies it). A host added for one
  launch by `--endpoint` or
  `REX_SERVER` never does. Control, terminal data (resume included), uploads,
  downloads and ticket releases all dial through `transport::socket_via`.
- **The request.** `GET /api/tailnet/dial?host=<host>&port=<port>` with
  `Host: localhost`, `Connection: Upgrade` and `Upgrade: rex.bytes.v1` (34+)
  or `rex.tailnet.tcp.v1` (32 and 33), nothing else: no cookie, token or
  ticket, and never `tls=1`. The answer head is read within 8 KiB and must be
  plain HTTP/1: no control character or bare line feed in the status line or
  a header, and at most one all-digit `Content-Length`, or the attempt ends
  without going direct. A `101` must be `HTTP/1.1`, name the asked protocol
  and `upgrade` in `Connection`, and bytes read
  past the head go to the TLS handshake first. Rex Rune then runs TLS and the
  WebSocket handshake over the stream as it would directly, so the `Host`
  header, SNI and certificate check are the saved name's.
- **When it goes direct.** Only after 409 (Tailscale or `outbound` off), 404
  (an older server), 400 `not_supported`, or a local socket that does not
  answer, within the same 10 second limit. A 403 `refused` (the host is not in
  the server's host list) is shown with what to do; 502, 400 `bad_request`, a
  redirect, a malformed answer, a timeout and a TLS failure end the attempt.
  Messages never repeat the server's words.
- **Reconnects.** A saved tailnet host waiting to reconnect tries again as soon
  as the relay is offered, even when it was offered while the failed attempt
  was under way. A connection already made through the relay is
  left to end on its own when the server closes it.

Checked against a private `1.0.2-snapshot.3281` (API 46, negotiating 41) with
`scripts/tailnet-dial-private.py`, which never turns built-in Tailscale on:
`server.status` reports `{"state":"disabled","allow_tailnet_members":false}`
without `outbound`; the route answers 400 without a code for a request missing
`host`/`port` or the upgrade, 400 `bad_request` for `example.com`, 403
`refused` for a tailnet name outside the host list (whether or not Tailscale
is on) and, once `hosts.put` saved it, 409 `conflict` ("turn on Tailscale
before connecting to a tailnet device"); `rex.tailnet.tcp.v1` is refused with
400 by that API 34+ server. Error bodies are `{"error": "<message>", "code":
"<code>"}`. Rex Rune classified each as above, and a saved host's dial fell
back to the machine's own network after the 409.
