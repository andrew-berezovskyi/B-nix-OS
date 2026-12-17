extern crate std;

use self::std::vec::Vec;
use super::*;
use core::num::NonZeroU64;

fn widget(id: u64) -> WidgetId {
    WidgetId(NonZeroU64::new(id).unwrap())
}

fn size(width: u32, height: u32) -> Size {
    Size { width, height }
}

fn leaf(id: u64, dimensions: Size, paint_revision: u64, enabled: Option<bool>) -> Node<'static> {
    Node::Leaf(Leaf {
        id: widget(id),
        size: dimensions,
        focus: enabled.map(|enabled| FocusProps {
            modal: None,
            enabled,
        }),
        paint_revision,
    })
}

fn rect(x: u32, y: u32, dimensions: Size) -> Rect {
    Rect {
        x,
        y,
        size: dimensions,
    }
}

fn group<'a>(axis: Axis, gap: u32, children: &'a [Node<'a>]) -> Node<'a> {
    Node::Group {
        axis,
        gap,
        children,
    }
}

#[test]
fn lays_out_nested_groups_and_delivers_focus_in_tree_order() {
    let children = [
        leaf(2, size(3, 2), 0, Some(false)),
        leaf(3, size(4, 1), 0, Some(true)),
    ];
    let middle = [leaf(1, size(8, 2), 0, None), group(Axis::Row, 1, &children)];
    let layout = Layout::<3>::compile(&group(Axis::Column, 2, &middle), size(8, 6)).unwrap();
    assert_eq!(layout.size(), size(8, 6));
    assert!(layout.placements().map(|item| item.rect).eq([
        rect(0, 0, size(8, 2)),
        rect(0, 4, size(3, 2)),
        rect(4, 4, size(4, 1)),
    ]));
    let targets: Vec<_> = layout.focus_targets().collect();
    assert_eq!(
        targets.iter().map(|target| target.id).collect::<Vec<_>>(),
        [widget(2), widget(3)]
    );
    let mut focus = crate::Focus::<3, 0>::default();
    focus.replace_targets(&targets).unwrap();
    assert_eq!(focus.current(), Some(widget(3)));
}

#[test]
fn focus_edges_use_layout_tree_order_across_nested_groups() {
    let row = [
        leaf(9, size(2, 1), 0, Some(true)),
        leaf(100, size(3, 1), 0, None),
        leaf(2, size(2, 1), 0, Some(true)),
    ];
    let column = [
        leaf(6, size(1, 2), 0, Some(false)),
        group(Axis::Row, 1, &row),
        leaf(7, size(1, 2), 0, Some(false)),
    ];
    let layout = Layout::<5>::compile(&group(Axis::Column, 1, &column), size(9, 7)).unwrap();
    let mut focus = crate::Focus::<5, 0>::default();
    focus
        .replace_targets(&layout.focus_targets().collect::<Vec<_>>())
        .unwrap();
    assert_eq!(focus.focus_edge(crate::Edge::Last), Some(widget(2)));
    assert_eq!(focus.focus_edge(crate::Edge::First), Some(widget(9)));
    let rects: Vec<_> = layout
        .placements()
        .filter(|placement| [widget(9), widget(2)].contains(&placement.leaf.id))
        .map(|placement| placement.rect)
        .collect();
    assert_eq!(rects, [rect(0, 3, size(2, 1)), rect(7, 3, size(2, 1))]);
}

#[test]
fn tracks_moved_changed_removed_and_added_leaf_damage() {
    let original = [
        leaf(1, size(2, 2), 1, None),
        leaf(2, size(2, 2), 0, None),
        leaf(3, size(2, 2), 0, None),
    ];
    let before = Layout::<4>::compile(&group(Axis::Row, 0, &original), size(12, 4)).unwrap();
    let changed = [
        leaf(1, size(2, 2), 2, None),
        leaf(4, size(3, 2), 0, None),
        leaf(2, size(2, 2), 0, None),
    ];
    let after = Layout::<4>::compile(&group(Axis::Row, 0, &changed), size(12, 4)).unwrap();
    let mut damage = Vec::new();
    after.dirty_since(&before, |rect| damage.push(rect));
    assert_eq!(
        damage,
        [
            rect(0, 0, size(2, 2)),
            rect(2, 0, size(2, 2)),
            rect(5, 0, size(2, 2)),
            rect(4, 0, size(2, 2)),
            rect(2, 0, size(3, 2)),
        ]
    );
    after.dirty_since(&after, |_| panic!("unchanged layout must not invalidate"));
}

#[test]
fn enforces_capacity_identity_and_geometry_limits() {
    let viewport = size(10, 10);
    let duplicate = [leaf(1, size(2, 2), 0, None), leaf(1, size(2, 2), 0, None)];
    assert_eq!(
        Layout::<2>::compile(&group(Axis::Row, 0, &duplicate), viewport).err(),
        Some(Error::DuplicateWidget)
    );
    assert_eq!(
        Layout::<1>::compile(&group(Axis::Row, 0, &duplicate), viewport).err(),
        Some(Error::LeafCapacity)
    );
    assert_eq!(
        Layout::<1>::compile(&leaf(1, size(0, 1), 0, None), viewport).err(),
        Some(Error::EmptyLeaf)
    );
    assert_eq!(
        Layout::<1>::compile(&leaf(1, size(11, 1), 0, None), viewport).err(),
        Some(Error::OutsideViewport)
    );
    let pair = [leaf(1, size(1, 1), 0, None), leaf(2, size(1, 1), 0, None)];
    assert_eq!(
        Layout::<2>::compile(&group(Axis::Row, u32::MAX, &pair), viewport).err(),
        Some(Error::Geometry)
    );
}

#[test]
fn bounds_even_empty_groups_and_nested_input() {
    let empty = core::array::from_fn::<_, MAX_NODES, _>(|_| group(Axis::Row, 0, &[]));
    assert_eq!(
        Layout::<0>::compile(&group(Axis::Column, 0, &empty), size(0, 0)).err(),
        Some(Error::NodeLimit)
    );
    fn nested(node: Node<'_>, levels: usize) -> Option<Error> {
        if levels == 0 {
            return Layout::<1>::compile(&node, size(1, 1)).err();
        }
        let children = [node];
        nested(group(Axis::Row, 0, &children), levels - 1)
    }
    assert_eq!(nested(leaf(1, size(1, 1), 0, None), MAX_DEPTH), None);
    assert_eq!(
        nested(leaf(1, size(1, 1), 0, None), MAX_DEPTH + 1),
        Some(Error::Depth)
    );
}
