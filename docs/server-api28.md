# Rex Server API 28 through 31 compatibility

Rex snapshot 2870 advertises API **0 through 31**. Rex Rune 0.16.0 negotiated
27 with it; the refreshed SDK lets Rex Rune negotiate 31, while still
negotiating 27 with snapshot 2714. [API 27](server-api27.md) covers the
previous snapshot and the creation-key gate, and [API 32-37](server-api37.md)
the current range.

## Server builds

Both were tested as disposable Linux x86-64 servers. Each server had an
explicit private Unix socket, isolated HOME and XDG directories, its own
state and config, and no inherited SSH agent or desktop session.

| Arch package | `server.version` | Build time (PST) | Commit | API |
| --- | --- | --- | --- | --- |
| `rex-0.1.0alpha2714-1` | `0.1.0-snapshot.2714` | Nov 28, 2026 7:01:59 AM | `165f3ad2b40cf9a11299bd2351530017b275a08b` | 27 |
| `rex-0.1.0alpha2870-1` | `0.1.0-snapshot.2870` | Dec 1, 2026 1:29:44 PM | `e48af6d4128c107af629ecf395bd41f43d8d3670` | 31 |

Both reported `platform: linux_amd64` and `dirty: false`. Snapshot 2714
came from the local pacman cache. Snapshot 2870 came from Superlogical's
Arch snapshot repository. `pacman -Qip` validated both package signatures
with full trust. The packages were extracted without installing them.

| SHA-256 | 2714 | 2870 |
| --- | --- | --- |
| Package | `d62c1f301aee301052dca8ecc4d6ea86fbc2dd4860d3b59307ea84d291aad1d3` | `2bf6bfda2ffd67ad18e8cf8eb1aa8e2edbf4b4d5bdab83810209e7f2ed932408` |
| `usr/bin/rex` | `ad991e306cd2f1b67878a69e8b220201b81c38457b961d2496ffefedbc5ec3e4` | `ed03f5af83fb4872227570fd3e2d11c2cbaffd3a1be98c29d20927368a587355` |

## Wire changes

Compared `rex api list --json`, `block_creator.list`, and `/llms.txt` side
by side. Each CLI catalog was byte-identical to its server's `/api/help`;
the catalog grew from 345,874 to 375,691 bytes. There are five new catalog
methods (77 to 82), four existing block types, and no method removals or
deprecations in this comparison.

| API | Server change | Rex Rune |
| --- | --- | --- |
| 28 | `com.superlogical.tunnel.dial` and `.listen` flavors accept a Unix socket `path` instead of TCP fields. Tunnel `info` can return a socket path as `target` or `address`, and adds optional `requested_path` with the original spelling. | Negotiates the revision; no tunnel controls. |
| 29 | The listen flavor accepts `ssh_agent: true` in place of the listen address and reports it in `info`. On supported servers, terminals get a per-terminal `SSH_AUTH_SOCK` proxy to the session or server agent unless explicitly overridden with the terminal's `env` option. | No change to the app's local SSH agent preference or SSH connection setup. |
| 30 | Adds local `server.pairing.open`, `.close`, `.confirm`, `.reject` and `.remove`. Eligible local `server.status` and `session.bootstrap.server_status` include optional `pairing`. Principal strings now include `paired_device` and `pairing`, respectively. The server documents status polling for pairing changes. | Decodes existing server facts with or without pairing status. The server-owner pairing UI manages these pairing windows on owner-local connections at API 30+, checks the verification code before confirmation, and keeps pairing methods out of relayed home actions. The existing Pair device dialog still shows Tailscale addresses. |
| 31 | `program_resume_records` can return optional `env`, a sorted array of `NAME=value` strings that the server's trust rule keeps from a reported program's startup environment. `program_resume_changed` omits it; `rules_changed` can indicate an environment-only change. | Discards environment values along with `command` and `reported_command`. The dedicated metadata decoder uses the same trust, revision and sequence checks. |

Other catalog changes describe Windows path handling for filesystem tar
methods and terminal download and directory listing. The block creator
catalog also documents a terminal launch `env` option and clarifies
interactive shell startup. The Linux client sends no new options as part of
this compatibility change.

The `client.keymap` method shape and default action names were unchanged.
The default reply changed only in config instance ID and descriptions for
the affected block actions. `client.perform`, `client.reply`,
`client_perform_requested`, and the `rex.ui` prompt event shapes were
unchanged. The X11 check confirmed `client.url.open` still uses the same
advertised action schema and consent policy. `focus_history.reverse`,
`client.undo_close` and the three `undoable` request flags, terminal `ports`
and `ports_changed`, and the `hosts.*` methods and `hosts_changed` did not
change in the catalog or event documentation.

## Private acceptance

| Check | Snapshot 2714 | Snapshot 2870 |
| --- | --- | --- |
| `rex-probe --version-only` | Negotiated 27 | Negotiated 31 |
| `api-compat-private.py` | Pinned 0, 1, 3, 4, 7, 8, 9 and 24 through 27 | Same and 28 through 31 |
| `program-resume-private.py` | Passed live records, revision gates, and clean restart | Same, plus live `env` on trusted reads at 31 only; absent from events and from worker snapshots |
| `url-open-x11.py` | Passed with private Xvfb and a fake opener | Passed with the API 31 build and with released Rex Rune 0.16.0 |
| `prompt-contract.py` | Passed wire and production worker at 27 | Passed wire and production worker at 31 |

The focus-history, undo-close, and ports worker probes also passed on both
servers at their maximum revisions. A separate wire check saw matching
`hosts_changed` hashes on a private `hosts.put` and `hosts.remove` on both.
On 2870, a local connection pinned to 29 did not receive pairing status and
got `revision_too_low` for `server.pairing.close`. At 30 both
`server.status` and `server.pairing.close` reported pairing `off`.

The older branches of the Program Resume and prompt checks also passed on
an actual API 21 server, snapshot 2562. The tests above did not pair a
device or use a real SSH agent. The all-features client suite (1,723 tests),
vendored SDK suite (183 tests), formatting, and Clippy passed.

To reproduce the main checks using binaries from the matching package
archives, set `rex` to the extracted server, `rex_api21` to the extracted
2562 server, `client` to the built app, and `revision` to the expected API:

```sh
rex-probe --version-only "unix:///path/to/private/rex.sock"
python3 scripts/api-compat-private.py --rex "$rex" --max-revision "$revision" --probe target/debug/examples/api_compat_probe
python3 scripts/program-resume-private.py target/debug/examples/program_resume_probe "$rex" "$rex_api21"
REX_BIN="$client" python3 scripts/url-open-x11.py --rex "$rex"
REX_SERVER_BIN="$rex" REX_PROMPT_PROBE=target/debug/examples/prompt_probe \
  python3 scripts/prompt-contract.py --revision "$revision"
```
