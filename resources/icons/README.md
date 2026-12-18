# Rex application icon

These PNGs are the Rex Beta application icon (`App Icon Beta`, bundle version 0.1.0), taken
unchanged from the embedded `ic11` (32px), `ic07` (128px) and `ic13` (256px) representations of
the official macOS application's `.icns` file. Colours, transparency, padding, shadows and the
BETA badge are preserved.

The Linux notification image and the packaged desktop icons still use the
original PNGs. The five `rex-*.svg` files (`rex-bright.svg`, `rex-twilight.svg`,
`rex-vibe.svg`, `rex-shell.svg` and `rex-spookie.svg`) are AI-generated vector
recreations from a screenshot of the Rex app icon picker, made with the prompt
"Recreate this icons 1:1 into SVG".

**The underlying artwork belongs to Rex/Superlogical.** It is not original Rex Rune
artwork, and neither this repository's MIT license nor the dependencies' open-source
licenses cover that artwork. It is included only so the client can identify itself
as a client for Rex. If you redistribute or package Rex Rune, check that doing so is
acceptable to the icon's owner, or replace these files.

The client uses the selected SVG directly in Settings, About, first launch and empty
panes, and renders a 256 px PNG in memory for Rune's window icon API. Shell is the
default. On Linux, selecting a tile also updates the standard per-user launcher's
icon in the user's scalable `hicolor` theme while leaving system launchers, symlinks
and custom icons alone. `scripts/install-desktop.sh` copies the native-size PNG files
into the user's `hicolor` icon theme under the application ID `dev.shuv.rex-rune`.

Source ICNS SHA-256: `d28fc64c3e6f6919d0c69e99056b7234b549ad6d88bd457404d9402833e0e1ed`.

| PNG | SHA-256 |
| --- | --- |
| 32px | `6dcc0b20afba99ae52e8ffd16e85a9a33783324b9554fef65c312b41c717d8f0` |
| 128px | `b03afd23aa65bdcefc462704524e387c88430159a5d6dfa63d05fd3554d2a2c0` |
| 256px | `e65a53577e38070a03f163bf5c84aaab6e7d6d9006dd7902e7bf306930e4c24c` |

| SVG | SHA-256 |
| --- | --- |
| `rex-bright.svg` | `75c4168959d5eba1c1bd336b30c34a5c9423c33ebb0d987c85b56d0bf2aef5b8` |
| `rex-shell.svg` | `c2e4288802dbac0b3ae773f929fbaf1a568d86af59784f450a4d624ed737dd7c` |
| `rex-spookie.svg` | `d12f1d0b461f8dad303da53328dbe2af065651599cf9a37762aa24985cadf6c8` |
| `rex-twilight.svg` | `e9ebbf2bd2614c5edd95ae5d297b20ccc86aac22e7f43d756331edc792ddcd06` |
| `rex-vibe.svg` | `d05312d743dce98473a9f61b054d78ea0e8fcd274a388ce8224d8eac0e4f7a35` |
