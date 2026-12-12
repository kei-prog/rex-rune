# Vendored rune-accesskit-atspi-common

This is anomalyco/rune's `vendor/accesskit_atspi_common` at
`b3adba15d0eb32dd64ba5c50f0e19fefbb53b4d7`: AccessKit 0.21.1 (MIT OR
Apache-2.0, with code derived from Chromium under `LICENSE.chromium`) plus
Rune's `vendor/accesskit_atspi_common.patch`. Upstream
[#4613](https://github.com/anomalyco/rune/pull/4613) renamed the package to
`rune-accesskit-atspi-common`. `rune-accesskit-unix` now depends on it
internally, so Rex patches Rune's git source in the root `Cargo.toml`.
The license texts come from AccessKit's repository (`f0a9cb92`).

## Local patch

Rows a scroll brings into view reach AT-SPI
([#271](https://github.com/shuv1337/rex-rune/issues/271)).

AccessKit's `common_filter` leaves out a child of a node that clips its
children when the child's bounding box lies outside the node's, except for
the one next to a visible sibling. Rune sends a scroll view's rows in the
view's content space and moves only the view's own transform and bounds when
it scrolls, so a scroll changes which rows the filter keeps without changing
any row. AccessKit re-filters only the nodes an update changed
(`node_updated`), so the rows a scroll brought into view were never
registered on D-Bus and never announced (`CacheEvent::Added`): AT-SPI
clients listed them as children but could not read them, until something
rebuilt the whole tree (turning accessibility off and on).

In `src/adapter.rs`, `AdapterChangeHandler::node_updated` now calls
`refilter_clipped_children` for a node that is in the tree and clips its
children, when its bounds, transform or clipping changed. That compares each
child's old and new filter result, looking through the generic containers the
filter itself looks through, and adds or removes the ones that changed
(`filter_changed`, the transition `node_updated` already made for a changed
node). It keeps AccessKit's order for nodes an update adds or removes:
children that come into view are registered before the clipping node's
`ChildAdded`, and children that leave are unregistered after its
`ChildRemoved`. Adding and removing go through the handler's existing
once-per-update guards, so a row that also changed in the same update is
added once. A turn that changes nothing clipped costs nothing more.

`add_subtree` and `remove_subtree` now decide each node of the subtree by the
filter: a node is added only if the old tree did not include it and removed
only if the new tree does not. A focused control inside a group that scrolls
out of view (a Settings segmented control) is one the filter keeps, so it
stays registered while its group goes, is not added twice when the group comes
back, and goes when focus leaves it (AccessKit updates the node focus left).

Tests in `src/adapter.rs`:

- `scrolling_a_clipping_view_adds_rows_it_brings_into_view`: rows directly
  under the view and through a generic container, scrolling down and back.
- `growing_a_clipping_view_adds_rows_it_uncovers`.
- `a_row_changed_in_the_same_update_as_the_scroll_is_added_once`.
- `rows_are_registered_before_announced_and_announced_before_unregistered`:
  the order of registrations and the clipping node's children-changed events.
- `a_focused_control_stays_while_its_group_scrolls_away_and_back`: away, back,
  away, focus leaves, back, checking after each step that what is registered
  is exactly what the filter includes.

Without the patch the first two add or remove nothing. The third adds only
the changed row. The last two announce a row before it is registered. Without the
`add_subtree` / `remove_subtree` change the last fails with the focused button
unregistered. Run them from the Rex Rune root:

```sh
cargo test --locked --manifest-path vendor/rune-accesskit-atspi-common/Cargo.toml
```

The tests are part of the patch: any re-copy of this crate re-applies them
together with the change. CI's "Vendored AT-SPI adapter tests" step fails if
any of the five is missing, so a re-copy that drops them cannot pass by
running none.

`scripts/server-settings-x11.py` reads Settings rows through AT-SPI after
search scrolls to them, on a private bus and display, without asking the
client to publish its tree again.

## Removing the patch

At `b3adba15`, Rune's adapter sources are identical to `541435f0`.
One spelling test from [Rune #6039](https://github.com/anomalyco/rune/pull/6039)
still needs `collect::<Vec<_>>()` to compile
against `Node::set_character_positions`'s `impl Into<Vec<f32>>` parameter.
Keep that test-only fix until the upstream test names its collection type.
With that fix and just the five #271 test hunks, all five fail on Rune's
adapter and the 20 upstream tests pass. All 25 pass with Rex's clipping fix.
Once all five pass against Rune's
unmodified adapter, remove this directory and the
`rune-accesskit-atspi-common` git-source override
from the root `Cargo.toml`. Until then, refresh this copy from Rune's
`vendor/accesskit_atspi_common` and reapply the fix and tests. Its
standalone `Cargo.lock` must name the renamed package for `--locked`.
