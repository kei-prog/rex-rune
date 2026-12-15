# Rex Server API 38 through 41 compatibility

Rex Rune offers API **0 through 41**. Each connection uses the revision
chosen in WELCOME, even when `server.version` reports a higher ceiling.
[API 32-37](server-api37.md) covers the previous range.

## Server and catalog

The [official Linux x86-64 preview archive](https://blob.superlogical.com/download/rex/preview/b74a3a36ea94fa14b30a6891bec2f6f7016a647d/rex-linux-amd64.tar.gz)
was extracted without installation. The disposable server reported
`1.0.2-preview.3`, commit `b74a3a36ea94fa14b30a6891bec2f6f7016a647d`,
`linux_amd64`, `dirty: false`, built Dec 10, 2026 at 12:45:06 PM PST.

| File | SHA-256 |
| --- | --- |
| `rex-linux-amd64.tar.gz` | `b60c93aea4073f28208ea5fedc09d151e5b949c677b26930eb3b20ce37af6dd9` |
| `rex` | `ef49413cb0a470889ddb3f86c84c966591193909f966046f9fafa1a0e92593bf` |
| `help.json` | `5b6368be95c6de34184b89b1f3b095a93072e53de6bb52358aa4369b8d4b3d95` |

`vendor/rexrs/codegen/help.json` is `rex api list --json`, byte-identical
to this server's `/api/help`. `version.json` is `rex api call server.version`.
Both came from the private Unix endpoint with `--autostart=false -S <endpoint>`.
Regenerate from those files with `python3 codegen/generate.py` in
`vendor/rexrs`. The catalog grew from 386,836 to 409,725 bytes. All 82
control methods remain, with no changes to their inputs. One new block
creator supplies one method.

## Wire changes

These are the build's compiled revision notes, checked against its
`/llms.txt` (including “API Revisions”), its catalog and the
[server API reference](https://www.superlogical.com/rex/docs/reference/api).

| API | Server change | Rex Rune |
| --- | --- | --- |
| 38 | A trusted `com.superlogical.terminal.program_resume_records` record whose command starts with a bare name can include `program_path`, the absolute file Rex will run. Rex resolves it from the original process PATH or verifies a reported path against the running program or its launcher. A name rule can now match a path; a mismatch can yield `program_differs`. Reads and `program_resume_changed` add `program_not_found` and `program_in_dir`. | The SDK decodes the optional path. The app discards it like `command`, `reported_command` and `env`. It explains both new refusals, including when an older connection sees them. Unknown reasons still mean not trusted. |
| 39 | `server.status` and `session.bootstrap.server_status` gain optional `device_policy`: management, permitted remote features, origin rules, stores, warnings, what was disabled at startup and what requires restart. A server with no policy can omit the member and advertise the `device_policy` feature in WELCOME. Local callers can receive additional store and error details. There is no change event. | Both SDK shapes decode it. The app does not retain the policy in its server facts or present policy controls. |
| 40 | `com.superlogical.audio` supplies microphone and speaker blocks. Its `status` method and `status_changed` event describe readiness, backend, device, activity, owner and problems. Owner streams use data ref `audio` with `rex.data.audio.microphone.pcm16k.v1` or `rex.data.audio.speaker.pcm24k.v1` (16-bit mono). | Generated status types only. The app does not create, claim or stream audio blocks. |
| 41 | `rex.data.audio.speaker.pcm48k.stereo.v1` replaces the speaker protocol with 48 kHz stereo, signed 16-bit little-endian samples, left then right. The server refuses the old speaker format. | No terminal wire change. |

## Can a pane move to a new tab? (#44)

**Still blocked through API 41.** The [Windows preview.55 release notes](https://www.superlogical.com/rex/changelog)
and [action reference](https://www.superlogical.com/rex/docs/reference/mac-actions)
list Move Pane to New Tab. That client action does not establish an atomic
server operation. On preview.3, a connection attached to a session with a
two-pane window tried the following, always naming that session and one of
its existing blocks:

| Request | Result |
| --- | --- |
| `session.new_window` with `block_id` | `bad_request`: layout required |
| `session.new_window` with `layout.block.block_id` | `bad_request`: flavor required |
| `session.move_block` without an anchor, with or without `new_window: true` | `bad_request`: missing `anchor_block_id` |
| `session.move_block_to_new_window` and `session.new_window_from_block` | `method_not_found` |

The entire windows array stayed identical and the view revision stayed 1.
`session.new_window` starts new blocks, `session.move_block` splits beside
a placed block, and `session.detach_block` creates no destination. A future
check should compare those inputs and look for a new method that preserves
the block, running program and history in one operation. Rex Rune recognizes
`pane.move_to_new_tab` for a keymap diagnostic only. It never creates a
placeholder or restarts the program. See [#44](https://github.com/shuv1337/rex-rune/issues/44).

Moving a **whole tab** is different. [API 22](server-api24.md) already has
`session.transfer_window`. With the source attached, preview.3 returned
`revision_too_low` at 21 and moved the same window and both block IDs at 22
and 41. Omitting `before_window_id` and `focus` appended it without changing
the destination's active tab. Moving the last window left the source empty.

**Move tab to previous session** and **Move tab to next session** are
local Commands with no default keys. They use the same request as a drop on
a session row. They stop at the ends of this host's session list, append the
foreground tab and stay in the source session. The current tab there becomes
the tab at the old position, or the last tab if that position is gone.

## Private checks

On Linux, `rex-probe --version-only` negotiated 41 with preview.3 and 21
with the actual snapshot 2562 (`9e2eef18`). On preview.3 the compatibility
probe passed pins 0, 1, 3, 7, 8, 9 and 24 through 41, then stopped the
private server at 4. These are pins on a new server, not historical builds.
The probe checks bootstrap and status agree about policy presence. It tries
audio status on a terminal: `revision_too_low` below 40 and `conflict`
(wrong creator) from 40. No audio device or policy configuration is needed.
The SDK tests cover a synthetic managed policy.

Program Resume checked that a trusted bare name had an absolute path only
in reads from 38, never in the event or worker output. Undo close restored
the original PTY for pane, tab and session on both servers.

Two host workers transferred a split both ways at 22 and 41. The observing
client saw the same window and block IDs appended without switching tabs.
Moving the only tab left the source selected and empty. Undo close still
restored a tab closed before the move. On the return trip the sending client
fell back to the remaining tab. A fresh stream reached the same focused shell
(PID and shell variable checked). At pinned and actual 21 the tab stayed put
and the source accepted another request. The mock wire tests also check
zero sends at 21, stale epochs and no replay after a lost reply.

To repeat, set `preview` and `old` to the absolute paths of the extracted
preview.3 and snapshot 2562 executables. The scripts use private HOME,
XDG folders, state and sockets under `TMPDIR`.

```sh
cargo build --locked --no-default-features --bin rex-probe \
  --example api_compat_probe --example program_resume_probe --example undo_close_probe \
  --example independent_tabs_probe
probes="${CARGO_TARGET_DIR:-target}/debug/examples"
python3 scripts/api-compat-private.py --max-revision 41 --rex "$preview" \
  --probe "$probes/api_compat_probe"
python3 scripts/program-resume-private.py "$probes/program_resume_probe" "$preview" "$old"
python3 scripts/undo-close-private.py "$probes/undo_close_probe" "$old" --api41 "$preview"
for rev in 21 22 41; do
  python3 scripts/independent-tabs-private.py --probe "$probes/independent_tabs_probe" \
    --rex "$preview" --transfer "$rev"
done
python3 scripts/independent-tabs-private.py --probe "$probes/independent_tabs_probe" \
  --rex "$old" --transfer 21
```
