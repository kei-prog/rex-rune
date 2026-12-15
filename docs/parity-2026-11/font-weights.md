# Font weights, bold weight and live font changes

[#358](https://github.com/shuv1337/rex-rune/issues/358), from
[@petolofsson](https://github.com/petolofsson)'s proposal and first implementation
(`petolofsson/rex-rune` `28aaae3f`), rewritten on the 0.20.0 Settings pages. Official Rex
clients have a font weight, draw bold 300 heavier than it, let you choose the bold weight and
apply font changes to open terminals. Rex Rune offered four styles (Regular, Italic, Bold,
Bold Italic) and used a new family or fallback list only after the client was reopened.

| Font weight, 1024×700 | Bold weight, 1024×700 |
| --- | --- |
| ![The weights of CaskaydiaMono Nerd Font Mono under Font weight](images/font-weights-list.png) | ![Automatic and the family's weights under Bold weight](images/font-weights-bold.png) |

![The Typography card at the 640×480 minimum](images/font-weights-minimum.png)

The pictures are the built headless client in CaskaydiaMono Nerd Font Mono (ExtraLight,
Light, 350, Regular, SemiBold and Bold), with ExtraLight chosen for ordinary text.

## What changed

- **Font weight** (Settings → Terminal, where Font style was) lists the weights of the family
  terminals are drawn in, from Rune's installed-family catalog: each static face's weight, and
  every hundred of a variable font's range. The nine hundreds have their usual names (Thin to
  Black); another weight shows as its number. Where the platform does not list a family's
  weights (a generic family, the system's hidden monospaced font) every hundred is offered and
  the row says the closest the font can draw is used. A family that isn't installed lists its stand-in's
  weights. **Italic** is a switch in Advanced font settings: a row for it on the Terminal
  page pushed the Cursor heading out of the first view at 1280×800, which
  `settings_tests.rs` keeps there.
- A saved weight the family's catalog doesn't list stays in the list, marked "not listed".
  It is still what the text system is asked for: a variable font draws it exactly, a static
  family draws its nearest face, and a saved Bold in a Regular-only family is thickened as
  before.
- **Bold weight** (Advanced font settings, between Italic and Render bold and italic) is
  Automatic or one of
  the family's weights, for text a program marks bold. Automatic is the ordinary weight plus
  300, at most 900, drawn at the family's nearest weight among those heavier than ordinary
  text. Of two equally near it takes the heavier. A family with nothing heavier, or with
  unknown weights, is asked for the 300 more itself, and the text system draws as near as it
  can (it thickens a face more than 200 lighter than the request, which is what Bold in a
  Regular-only family always did). With the defaults that is Bold (700), as before.
- Fallback fonts are asked for the same weights as the terminal font, so a fallback with a
  matching face uses it.
- A family or fallback-list change in Settings is drawn at once in every terminal of the
  window. `Workspace::apply_fonts` finds the stack again as a launch does (`fonts::load`) and
  puts it behind Rune's mono slot with `Tx::set_font_families`, so the grid, the previews, the
  sprites, the Nerd Symbols fallback and the chrome's code-like values all follow. The new
  cell is measured in the same handler, and `resize_terminals` tells every pane this client
  sizes its rows and columns. A pane another client sizes is only redrawn. Nothing is typed
  into a terminal and nothing else is asked of Rex.
- A family chosen in Settings ends that window's `--font`, and a change to the fallback list
  ends its `--font-fallback`: the choice just made is the one drawn. Until then the footnotes
  still name the override.

## Saved settings

`terminal.font.style` keeps its four values and their meaning. Regular (400) and Bold (700)
are saved as the style alone, so a file written here reads the same in 0.20.0. Any other
ordinary weight is `terminal.font.weight` beside a style that keeps the slant, and a chosen
bold weight is `terminal.font.bold_weight`. Both are written only when set, a number outside
1 to 1000 reads as unset, and a number beside a bold style wins.

The weight is one choice in two keys (`weight` and the boldness of `style`), so a merged save
writes whichever of weight and slant its window changed whole and keeps the other as the file
has it (`typography::merge_face`). Otherwise one window's Medium could survive beside another
window's Bold and win on the next launch.

One thing does look different with no change to the file: with the style saved as Bold or
Bold Italic, ordinary text is 700 as before, and text a program marks bold is now 300 heavier
(900 where the family has it) instead of also 700.

## Out of scope

Decided for this change:

- Character spacing stays in points or percent. Moving it to percent only would rewrite saved
  settings.
- No kerning switch. Kerning stays off: the grid relies on it.
- Advanced font settings stays a page of its own, as 0.20.0 laid it out.
- Ligatures keep their default (off).

## Checks

- `settings/typography.rs`: files from before these keys, the four styles, Regular and Bold
  staying in the style, out-of-range numbers, and `automatic_bold` over every list of the
  hundreds (heavier than ordinary text and in the family whenever it can be, nearest to +300,
  the heavier of a tie).
- `app/font_weight_tests.rs` (headless): the list per family (Regular and Bold only, one face,
  static faces between the hundreds, a variable font, unknown weights, a missing family's
  stand-in), saving and Settings search, a saved weight the family lacks, Automatic and chosen
  bold weights, and a family, weight and fallback change reaching open panes: the owned pane
  is told exactly one size, equal to what the window measures on its next frame, the pane
  another client sizes is told nothing and is redrawn in the new family, and no input or
  request is sent.
- `app/fonts.rs`: weights of bundled, installed, generic and missing families, one interned
  stack per family list, and a variable fallback set to the weight asked of the grid.
- `app/term/typography_tests.rs`: the face, the fit cache key and the row's bold span use the
  bold weight.
- `font_weights_draw` (real fonts, `REX_TEST_SNAP_DIR`, `REX_358_MINIMUM=1` for 640×480): the
  pane redrawn in a lighter weight and in another bold weight, the first pixels back after
  returning, a live change to DejaVu Sans Mono and back to identical pixels, and the Settings
  card and lists.
- `scripts/font-metrics-x11.py` on a private Rex server and Xvfb: a font chosen in Settings
  with real input gives the open pane the grid a launch with that family gets, the PTY's own
  `stty size` agrees, size ownership does not move, and returning to IBM Plex Mono restores
  112×30. Run with bundled Inter and installed DejaVu Sans Mono.

## Limits

- Only the window the change is made in follows. Another open window keeps its fonts until it
  is reopened or changed there.
- Checked on Linux (X11, fontconfig). The macOS and Windows catalogs supply weights through
  the same Rune call, but the lists and the live change were not run there.
- Not checked on Wayland with real input, or with a screen reader.
- A weight list taller than the room under its row opens over the row, as every Settings
  choice list does, and at 640×480 can cover the page's title until it closes.
