//! Client-owned viewport geometry. Rex still owns every window inside a leaf.
use rexrs::api::session::Window;

pub const MAX_SLOTS: usize = 4;
pub type Rect = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlotId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

impl SplitAxis {
    pub fn dimension(self) -> usize {
        match self {
            Self::Horizontal => 0,
            Self::Vertical => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SlotTree {
    Leaf(SlotId),
    Split {
        id: u64,
        axis: SplitAxis,
        ratio: f32,
        first: Box<SlotTree>,
        second: Box<SlotTree>,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Divider {
    pub id: u64,
    pub axis: SplitAxis,
    pub ratio: f32,
    pub rect: Rect,
    pub span: f32,
}

impl SlotTree {
    fn contains(&self, id: SlotId) -> bool {
        match self {
            Self::Leaf(leaf) => *leaf == id,
            Self::Split { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }

    pub fn count(&self) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Split { first, second, .. } => first.count() + second.count(),
        }
    }

    /// The leaves, left to right and top to bottom as the tree nests them.
    pub fn leaves(&self) -> Vec<SlotId> {
        match self {
            Self::Leaf(id) => vec![*id],
            Self::Split { first, second, .. } => {
                let mut leaves = first.leaves();
                leaves.extend(second.leaves());
                leaves
            }
        }
    }

    pub fn split(&mut self, target: SlotId, axis: SplitAxis, new_slot: SlotId) -> bool {
        let direction = match axis {
            SplitAxis::Horizontal => Direction::Right,
            SplitAxis::Vertical => Direction::Down,
        };
        self.split_side(target, direction, new_slot)
    }

    /// Splits `target` in two with `new_slot` on its `direction` side.
    pub fn split_side(&mut self, target: SlotId, direction: Direction, new_slot: SlotId) -> bool {
        if self.count() >= MAX_SLOTS || self.contains(new_slot) {
            return false;
        }
        self.insert(target, direction, new_slot)
    }

    fn insert(&mut self, target: SlotId, direction: Direction, new_slot: SlotId) -> bool {
        match self {
            Self::Leaf(id) if *id == target => {
                let (axis, after) = match direction {
                    Direction::Left => (SplitAxis::Horizontal, false),
                    Direction::Right => (SplitAxis::Horizontal, true),
                    Direction::Up => (SplitAxis::Vertical, false),
                    Direction::Down => (SplitAxis::Vertical, true),
                };
                let (first, second) = if after {
                    (target, new_slot)
                } else {
                    (new_slot, target)
                };
                *self = Self::Split {
                    id: new_slot.0,
                    axis,
                    ratio: 0.5,
                    first: Box::new(Self::Leaf(first)),
                    second: Box::new(Self::Leaf(second)),
                };
                true
            }
            Self::Split { first, second, .. } => {
                first.insert(target, direction, new_slot)
                    || second.insert(target, direction, new_slot)
            }
            _ => false,
        }
    }

    pub fn remove(&mut self, id: SlotId) -> bool {
        let Self::Split { first, second, .. } = self else {
            return false;
        };
        if **first == Self::Leaf(id) {
            *self = *std::mem::replace(second, Box::new(Self::Leaf(id)));
        } else if **second == Self::Leaf(id) {
            *self = *std::mem::replace(first, Box::new(Self::Leaf(id)));
        } else {
            return first.remove(id) || second.remove(id);
        }
        true
    }

    pub fn set_ratio(&mut self, split: u64, value: f32) -> bool {
        let Self::Split {
            id,
            ratio,
            first,
            second,
            ..
        } = self
        else {
            return false;
        };
        if !value.is_finite() {
            return false;
        }
        if *id == split {
            *ratio = value.clamp(0.15, 0.85);
            true
        } else {
            first.set_ratio(split, value) || second.set_ratio(split, value)
        }
    }

    /// Every split back to half and half; false when there is no split.
    pub fn equalize(&mut self) -> bool {
        match self {
            Self::Leaf(_) => false,
            Self::Split {
                ratio,
                first,
                second,
                ..
            } => {
                *ratio = 0.5;
                first.equalize();
                second.equalize();
                true
            }
        }
    }

    /// Trades two leaves' places, keeping every split's axis, ID and ratio.
    pub fn swap_leaves(&mut self, a: SlotId, b: SlotId) -> bool {
        if a == b || !self.contains(a) || !self.contains(b) {
            return false;
        }
        self.relabel(a, b);
        true
    }

    fn relabel(&mut self, a: SlotId, b: SlotId) {
        match self {
            Self::Leaf(id) if *id == a => *id = b,
            Self::Leaf(id) if *id == b => *id = a,
            Self::Leaf(_) => {}
            Self::Split { first, second, .. } => {
                first.relabel(a, b);
                second.relabel(a, b);
            }
        }
    }

    /// The first leaf on the other side of the split that directly holds `target`.
    pub fn sibling_leaf(&self, target: SlotId) -> Option<SlotId> {
        let Self::Split { first, second, .. } = self else {
            return None;
        };
        if **first == Self::Leaf(target) {
            Some(second.first_leaf())
        } else if **second == Self::Leaf(target) {
            Some(first.first_leaf())
        } else {
            first
                .sibling_leaf(target)
                .or_else(|| second.sibling_leaf(target))
        }
    }

    fn first_leaf(&self) -> SlotId {
        match self {
            Self::Leaf(id) => *id,
            Self::Split { first, .. } => first.first_leaf(),
        }
    }

    pub fn rects(&self, area: Rect, gap: f32, min: f32) -> Vec<(SlotId, Rect)> {
        let mut leaves = Vec::new();
        self.place(area, gap, min, &mut leaves, &mut Vec::new());
        leaves
    }

    pub fn dividers(&self, area: Rect, gap: f32, min: f32) -> Vec<Divider> {
        let mut dividers = Vec::new();
        self.place(area, gap, min, &mut Vec::new(), &mut dividers);
        dividers
    }

    fn place(
        &self,
        area: Rect,
        gap: f32,
        min: f32,
        leaves: &mut Vec<(SlotId, Rect)>,
        dividers: &mut Vec<Divider>,
    ) {
        match self {
            Self::Leaf(id) => leaves.push((*id, area)),
            Self::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => {
                let i = axis.dimension();
                let gap = gap.clamp(0., area[i + 2]);
                let span = area[i + 2] - gap;
                let left_min = first.floor(*axis, gap, min);
                let right_min = second.floor(*axis, gap, min);
                let extent = if left_min + right_min <= span {
                    (span * ratio).clamp(left_min, span - right_min)
                } else if left_min + right_min > 0. {
                    span * left_min / (left_min + right_min)
                } else {
                    span * ratio
                };
                let (mut a, mut b, mut line) = (area, area, area);
                a[i + 2] = extent;
                b[i] += extent + gap;
                b[i + 2] = (span - extent).max(0.);
                line[i] += extent;
                line[i + 2] = gap;
                dividers.push(Divider {
                    id: *id,
                    axis: *axis,
                    ratio: *ratio,
                    rect: line,
                    span,
                });
                first.place(a, gap, min, leaves, dividers);
                second.place(b, gap, min, leaves, dividers);
            }
        }
    }

    fn floor(&self, wanted: SplitAxis, gap: f32, min: f32) -> f32 {
        match self {
            Self::Leaf(_) => min,
            Self::Split {
                axis,
                first,
                second,
                ..
            } => {
                let a = first.floor(wanted, gap, min);
                let b = second.floor(wanted, gap, min);
                if *axis == wanted {
                    a + gap + b
                } else {
                    a.max(b)
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// Where a drop lands in a slot: beside it on one of its sides, or in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DropZone {
    Edge(Direction),
    Center,
}

/// The zone of `rect` that `p` is in, or None outside it. A band along each side, about a
/// quarter of the slot deep within 28 to 120 points (`scale` is points to the rect's units),
/// splits it toward that side; the rest replaces it. A slot that cannot split is all centre.
pub fn drop_zone(rect: Rect, p: [f32; 2], scale: f32, splittable: bool) -> Option<DropZone> {
    let [x, y, w, h] = rect;
    if !(p[0] >= x && p[0] < x + w && p[1] >= y && p[1] < y + h) {
        return None;
    }
    if !splittable {
        return Some(DropZone::Center);
    }
    let band = |extent: f32| {
        (0.28 * extent)
            .clamp(28. * scale, (120. * scale).max(28. * scale))
            .min(0.5 * extent)
            .max(f32::EPSILON)
    };
    // A toolbar can leave only a few dozen reachable points of a slot.
    // Keep a middle fifth for Replace between the up and down targets.
    let (bx, by) = (band(w), band(h).min(h * 0.4));
    [
        (Direction::Left, (p[0] - x) / bx),
        (Direction::Right, (x + w - p[0]) / bx),
        (Direction::Up, (p[1] - y) / by),
        (Direction::Down, (y + h - p[1]) / by),
    ]
    .into_iter()
    .filter(|(_, depth)| *depth < 1.)
    .fold(None::<(Direction, f32)>, |best, (dir, depth)| match best {
        Some((_, d)) if d <= depth => best,
        _ => Some((dir, depth)),
    })
    .map_or(Some(DropZone::Center), |(dir, _)| Some(DropZone::Edge(dir)))
}

/// The part of `rect` a new slot on its `direction` side takes: the half toward it.
pub fn half_toward(rect: Rect, direction: Direction) -> Rect {
    let [x, y, w, h] = rect;
    match direction {
        Direction::Left => [x, y, w / 2., h],
        Direction::Right => [x + w / 2., y, w / 2., h],
        Direction::Up => [x, y, w, h / 2.],
        Direction::Down => [x, y + h / 2., w, h / 2.],
    }
}

impl Direction {
    pub fn word(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
        }
    }

    pub fn parse(arg: &str) -> Option<Self> {
        Some(match arg {
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            _ => return None,
        })
    }

    pub fn axes(self) -> (usize, bool) {
        match self {
            Self::Left => (0, false),
            Self::Right => (0, true),
            Self::Up => (1, false),
            Self::Down => (1, true),
        }
    }
}

fn adjacent(a: Rect, b: Rect, dir: Direction) -> Option<(f32, f32)> {
    let (i, forward) = dir.axes();
    let j = 1 - i;
    let gap = if forward {
        b[i] - (a[i] + a[i + 2])
    } else {
        a[i] - (b[i] + b[i + 2])
    };
    let overlap = (a[j] + a[j + 2]).min(b[j] + b[j + 2]) - a[j].max(b[j]);
    (gap >= -1e-5 && overlap > 1e-5).then_some((gap, -overlap))
}

pub fn neighbour(rects: &[(SlotId, Rect)], from: SlotId, dir: Direction) -> Option<SlotId> {
    let rect = rects.iter().find(|(id, _)| *id == from)?.1;
    rects
        .iter()
        .filter(|(id, _)| *id != from)
        .filter_map(|(id, candidate)| adjacent(rect, *candidate, dir).map(|score| (*id, score)))
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(id, _)| id)
}

fn tiled(window: &Window) -> impl Iterator<Item = (String, Rect)> + '_ {
    crate::layout::placements(window, None)
        .0
        .into_iter()
        .filter_map(|p| {
            (window.layers.get(p.layer_index)?.kind == "tiled")
                .then(|| (p.block, p.rect.map(|v| v as f32)))
        })
}

/// Along-edge coordinate of the focused tiled pane, but only when the direction exits it.
pub fn exit_along(window: &Window, block: &str, dir: Direction) -> Option<f32> {
    let rect = tiled(window).find(|(id, _)| id == block)?.1;
    if tiled(window).any(|(id, other)| id != block && adjacent(rect, other, dir).is_some()) {
        return None;
    }
    let j = 1 - dir.axes().0;
    Some(rect[j] + rect[j + 2] / 2.)
}

pub fn edge_exit(window: &Window, block: &str, dir: Direction) -> bool {
    exit_along(window, block, dir).is_some()
}

pub fn entry_block(window: &Window, dir: Direction, along: f32) -> Option<String> {
    let (i, forward) = dir.axes();
    let j = 1 - i;
    tiled(window)
        .map(|(id, r)| {
            let edge = if forward {
                r[i]
            } else {
                1. - (r[i] + r[i + 2])
            };
            let distance = (r[j] - along).max(along - (r[j] + r[j + 2])).max(0.);
            (id, (edge, distance, (r[j] + r[j + 2] / 2. - along).abs()))
        })
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(id, _)| id)
}

/// An exact local tab can differ from Rex's active window. In that case the server's
/// direction RPC would start in the wrong tab; resolve an explicit block instead.
pub fn direction_block(window: &Window, block: &str, dir: Direction) -> Option<String> {
    let panes = crate::layout::placements(window, None).0;
    let rect = panes.iter().find(|p| p.block == block)?.rect;
    let (i, forward) = dir.axes();
    let j = 1 - i;
    let center = |r: [f64; 4], k| r[k] + r[k + 2] / 2.;
    panes
        .into_iter()
        .filter(|p| p.block != block)
        .filter_map(|p| {
            let dx = center(p.rect, i) - center(rect, i);
            let ds = center(p.rect, j) - center(rect, j);
            ((if forward { dx } else { -dx }) > 1e-6).then_some((p.block, dx.hypot(ds)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_geometry_and_collapse() {
        let [a, b, c, d, e] = [1, 2, 3, 4, 5].map(SlotId);
        let mut tree = SlotTree::Leaf(a);
        assert!(tree.split(a, SplitAxis::Horizontal, b));
        assert!(tree.split(a, SplitAxis::Vertical, c));
        assert!(tree.split(b, SplitAxis::Vertical, d));
        assert!(!tree.split(b, SplitAxis::Vertical, e));
        let area = [0., 0., 206., 206.];
        let rects = tree.rects(area, 6., 20.);
        assert_eq!(
            rects,
            vec![
                (a, [0., 0., 100., 100.]),
                (c, [0., 106., 100., 100.]),
                (b, [106., 0., 100., 100.]),
                (d, [106., 106., 100., 100.]),
            ]
        );
        assert_eq!(tree.dividers(area, 6., 20.).len(), 3);
        assert_eq!(neighbour(&rects, a, Direction::Right), Some(b));
        assert_eq!(neighbour(&rects, a, Direction::Down), Some(c));
        assert_eq!(neighbour(&rects, d, Direction::Left), Some(c));
        assert_eq!(neighbour(&rects, a, Direction::Up), None);
        assert!(tree.set_ratio(b.0, 100.));
        assert_eq!(tree.dividers(area, 6., 20.)[0].ratio, 0.85);
        assert!(!tree.set_ratio(b.0, f32::NAN));
        assert!(tree.remove(c));
        assert!(tree.remove(b));
        assert!(tree.remove(a));
        assert_eq!(tree, SlotTree::Leaf(d));
        assert!(!tree.remove(d));
    }

    #[test]
    fn swap_equalize_and_siblings_keep_the_tree_shape() {
        let [a, b, c, d] = [1, 2, 3, 4].map(SlotId);
        let mut tree = SlotTree::Leaf(a);
        assert!(!tree.equalize());
        assert_eq!(tree.sibling_leaf(a), None);
        assert!(tree.split(a, SplitAxis::Horizontal, b));
        assert_eq!(tree.sibling_leaf(a), Some(b));
        assert_eq!(tree.sibling_leaf(b), Some(a));

        assert!(tree.split(b, SplitAxis::Vertical, c));
        assert_eq!(
            tree.sibling_leaf(a),
            Some(b),
            "first leaf of the other side"
        );
        assert_eq!(tree.sibling_leaf(c), Some(b));

        assert!(tree.split(a, SplitAxis::Vertical, d));
        assert_eq!(tree.sibling_leaf(a), Some(d));
        assert_eq!(tree.sibling_leaf(SlotId(9)), None);

        assert!(tree.set_ratio(b.0, 0.3));
        assert!(tree.set_ratio(c.0, 0.7));
        let area = [0., 0., 206., 206.];
        let before = tree.dividers(area, 6., 20.);
        let rects = tree.rects(area, 6., 20.);
        assert!(!tree.swap_leaves(a, a));
        assert!(!tree.swap_leaves(a, SlotId(9)));
        assert!(tree.swap_leaves(a, c));
        let after = tree.dividers(area, 6., 20.);
        assert_eq!(
            before
                .iter()
                .map(|d| (d.id, d.axis, d.ratio))
                .collect::<Vec<_>>(),
            after
                .iter()
                .map(|d| (d.id, d.axis, d.ratio))
                .collect::<Vec<_>>()
        );
        let swapped = tree.rects(area, 6., 20.);
        let at = |list: &[(SlotId, Rect)], id| list.iter().find(|(i, _)| *i == id).unwrap().1;
        assert_eq!(at(&swapped, c), at(&rects, a));
        assert_eq!(at(&swapped, a), at(&rects, c));
        assert_eq!(at(&swapped, b), at(&rects, b));

        assert!(tree.equalize());
        assert!(tree.dividers(area, 6., 20.).iter().all(|d| d.ratio == 0.5));
    }

    #[test]
    fn split_side_places_the_new_slot_on_each_side() {
        let [a, b] = [1, 2].map(SlotId);
        let area = [0., 0., 206., 206.];
        for (dir, b_first, axis) in [
            (Direction::Left, true, 0),
            (Direction::Right, false, 0),
            (Direction::Up, true, 1),
            (Direction::Down, false, 1),
        ] {
            let mut tree = SlotTree::Leaf(a);
            assert!(tree.split_side(a, dir, b));
            assert_eq!(tree.count(), 2);
            let rects = tree.rects(area, 6., 20.);
            let at = |id| rects.iter().find(|(i, _)| *i == id).unwrap().1;
            assert_eq!(at(b)[axis] < at(a)[axis], b_first, "{dir:?}");
            assert_eq!(tree.leaves()[0], if b_first { b } else { a });
            assert_eq!(neighbour(&rects, a, dir), Some(b));
        }
        let mut full = SlotTree::Leaf(a);
        for n in 2..5 {
            assert!(full.split_side(a, Direction::Left, SlotId(n)));
        }
        assert!(!full.split_side(a, Direction::Up, SlotId(9)));
    }

    #[test]
    fn drop_zones_band_each_edge_and_leave_the_centre() {
        let rect = [100., 100., 400., 300.];
        let zone = |x, y| drop_zone(rect, [x, y], 1., true);
        assert_eq!(zone(99., 200.), None);
        assert_eq!(zone(500., 200.), None);
        // Bands: 0.28 × 400 = 112 wide, 0.28 × 300 = 84 tall.
        assert_eq!(zone(150., 250.), Some(DropZone::Edge(Direction::Left)));
        assert_eq!(zone(450., 250.), Some(DropZone::Edge(Direction::Right)));
        assert_eq!(zone(300., 120.), Some(DropZone::Edge(Direction::Up)));
        assert_eq!(zone(300., 390.), Some(DropZone::Edge(Direction::Down)));
        assert_eq!(zone(300., 250.), Some(DropZone::Center));
        // In a corner the shallower band wins; a tie goes left, right, up, down.
        assert_eq!(zone(101., 150.), Some(DropZone::Edge(Direction::Left)));
        assert_eq!(zone(150., 101.), Some(DropZone::Edge(Direction::Up)));
        let square = [0., 0., 200., 200.];
        assert_eq!(
            drop_zone(square, [10., 10.], 1., true),
            Some(DropZone::Edge(Direction::Left))
        );
        assert_eq!(
            drop_zone(rect, [101., 101.], 1., false),
            Some(DropZone::Center)
        );
        // Bands keep 28 points at least and 120 at most, scaled, and never pass the middle.
        let wide = [0., 0., 2000., 60.];
        assert_eq!(
            drop_zone(wide, [130., 30.], 1., true),
            Some(DropZone::Center)
        );
        assert_eq!(
            drop_zone(wide, [110., 30.], 1., true),
            Some(DropZone::Edge(Direction::Left))
        );
        assert_eq!(
            drop_zone(wide, [230., 30.], 2., true),
            Some(DropZone::Edge(Direction::Left))
        );
        let thin = [0., 0., 40., 40.];
        assert_eq!(
            drop_zone(thin, [19., 20.], 1., true),
            Some(DropZone::Edge(Direction::Left))
        );
        assert_eq!(half_toward(rect, Direction::Down), [100., 250., 400., 150.]);
    }

    #[test]
    fn directional_entry_uses_the_tiled_edge_and_ignores_floats() {
        let window: Window = serde_json::from_value(serde_json::json!({
            "window_id": "w",
            "layers": [
                {"kind":"tiled", "layout":{"split":{"direction":"vertical","ratio":0.5,
                    "before":{"block_id":"top"},"after":{"block_id":"bottom"}}},
                    "blocks":[{"block_id":"top"},{"block_id":"bottom"}]},
                {"kind":"floating","layout":{"block_id":"floating"},"blocks":[{"block_id":"floating"}],
                 "x":0.2,"y":0.2,"width":0.6,"height":0.6}
            ]
        })).unwrap();
        assert!(edge_exit(&window, "top", Direction::Right));
        assert!(!edge_exit(&window, "top", Direction::Down));
        assert!(!edge_exit(&window, "floating", Direction::Right));
        assert_eq!(
            entry_block(&window, Direction::Right, 0.1).as_deref(),
            Some("top")
        );
        assert_eq!(
            entry_block(&window, Direction::Right, 0.9).as_deref(),
            Some("bottom")
        );
        assert_eq!(
            entry_block(&window, Direction::Up, 0.1).as_deref(),
            Some("bottom")
        );
    }
}
