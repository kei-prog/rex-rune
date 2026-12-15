# A host's keymap resolved again by this computer's server (#379)

Recorded on 2026-12-14 from two private Rex servers, `L` (this computer's) and `R` (another
host's), each with its own HOME, socket and state folder. The four files held the same
content on Rex 1.0.2-preview.3 (API 41), snapshot 2562 (API 21) and 0.1.0-preview.14
(API 12); only the config path, instance ID and hash are placeholders here.

- `host.json`: `R`'s reply to the client's ordinary `client.keymap` request.
- `home.json`: `L`'s reply to the same request.
- `layers.json`: the `defaults` layers the probe built from `host.json` and sent to `L`.
- `merged.json`: `L`'s reply to that chained request: `L`'s config above `R`'s.

The request's layers were a four-binding `linux` default (`ctrl+tab`, `ctrl+shift+tab`,
`ctrl+k`, `ctrl+g`) and a `settings` override that binds `ctrl+b`, `c` and removes
`ctrl+k`. `L` binds `ctrl+g`, `ctrl+h` (a Lua function), `ctrl+y`, `resize/left`, declares
`resize` exclusive, and unbinds `ctrl+tab` and `ctrl+u`. `R` binds `ctrl+j`, `ctrl+g`,
`ctrl+y` (a Lua function), `ctrl+u`, `resize/right`, `resize/x`, and unbinds `resize/q` and
`ctrl+shift+tab`.

The probe dropped `ctrl+k` from the `linux` layer it sent, which is why `merged.json`
reports that the `settings` removal found nothing. `keymap::chain::split` keeps a default
that one of the client's own removals accounts for, so that warning does not appear.
