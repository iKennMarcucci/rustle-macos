#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustle_session::{
    Branch, CloseOutcome, Direction, PaneKey, PaneNode, PaneTree, Rect, SplitAxis,
};

fn grid() -> PaneTree {
    let mut tree = PaneTree::new();
    let right = tree.split(PaneKey(1), SplitAxis::Horizontal).unwrap();
    let below = tree.split(right, SplitAxis::Vertical).unwrap();
    assert_eq!((right, below), (PaneKey(2), PaneKey(3)));
    tree
}

fn rect(tree: &PaneTree, key: u32) -> Rect {
    tree.rects()
        .into_iter()
        .find(|(leaf, _)| *leaf == PaneKey(key))
        .map(|(_, rect)| rect)
        .unwrap()
}

#[test]
fn a_new_tree_has_one_pane_that_cannot_be_closed() {
    let mut tree = PaneTree::new();
    assert!(tree.is_single());
    assert_eq!(tree.leaves(), vec![PaneKey(1)]);
    assert_eq!(tree.close(PaneKey(1)), CloseOutcome::Last);
    assert_eq!(tree.close(PaneKey(9)), CloseOutcome::Missing);
    assert_eq!(tree.leaves(), vec![PaneKey(1)]);
}

#[test]
fn splits_put_the_new_pane_right_or_below_and_keys_are_never_reused() {
    let mut tree = grid();
    assert_eq!(tree.leaves(), vec![PaneKey(1), PaneKey(2), PaneKey(3)]);
    assert_eq!(
        rect(&tree, 1),
        Rect {
            x: 0.0,
            y: 0.0,
            width: 0.5,
            height: 1.0
        }
    );
    assert_eq!(
        rect(&tree, 3),
        Rect {
            x: 0.5,
            y: 0.5,
            width: 0.5,
            height: 0.5
        }
    );
    assert_eq!(tree.split(PaneKey(7), SplitAxis::Vertical), None);
    assert_eq!(
        tree.close(PaneKey(3)),
        CloseOutcome::Closed { focus: PaneKey(2) }
    );
    assert_eq!(
        tree.split(PaneKey(2), SplitAxis::Vertical),
        Some(PaneKey(4))
    );
}

#[test]
fn closing_gives_the_space_to_the_sibling_and_focuses_the_nearest_pane() {
    let mut tree = grid();
    assert_eq!(
        tree.close(PaneKey(1)),
        CloseOutcome::Closed { focus: PaneKey(2) }
    );
    assert_eq!(tree.leaves(), vec![PaneKey(2), PaneKey(3)]);
    assert_eq!(
        rect(&tree, 2),
        Rect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 0.5
        }
    );
    let mut tree = grid();
    assert_eq!(
        tree.close(PaneKey(2)),
        CloseOutcome::Closed { focus: PaneKey(3) }
    );
    assert_eq!(tree.to_layout(), "h(0.5000,1,3)");
    assert_eq!(
        tree.close(PaneKey(3)),
        CloseOutcome::Closed { focus: PaneKey(1) }
    );
    assert!(tree.is_single());
}

#[test]
fn neighbors_follow_the_layout_and_prefer_the_larger_shared_edge() {
    let mut tree = grid();
    assert_eq!(
        tree.neighbor(PaneKey(1), Direction::Right),
        Some(PaneKey(2))
    );
    assert_eq!(tree.neighbor(PaneKey(3), Direction::Left), Some(PaneKey(1)));
    assert_eq!(tree.neighbor(PaneKey(2), Direction::Down), Some(PaneKey(3)));
    assert_eq!(tree.neighbor(PaneKey(3), Direction::Up), Some(PaneKey(2)));
    assert_eq!(tree.neighbor(PaneKey(1), Direction::Left), None);
    assert_eq!(tree.neighbor(PaneKey(2), Direction::Right), None);
    assert_eq!(tree.neighbor(PaneKey(9), Direction::Right), None);
    assert!(tree.set_ratio(&[Branch::Second], 0.3, 0.1));
    assert_eq!(
        tree.neighbor(PaneKey(1), Direction::Right),
        Some(PaneKey(3))
    );
}

#[test]
fn ratios_are_clamped_and_only_splits_take_one() {
    let mut tree = grid();
    assert!(tree.set_ratio(&[], 0.01, 0.2));
    assert_eq!(rect(&tree, 1).width, 0.2);
    assert!(tree.set_ratio(&[], 0.99, 0.2));
    assert!((rect(&tree, 1).width - 0.8).abs() < 1e-6);
    assert!(tree.set_ratio(&[], f32::NAN, 0.2));
    assert_eq!(rect(&tree, 1).width, 0.5);
    assert!(tree.set_ratio(&[], 0.7, 0.9));
    assert_eq!(rect(&tree, 1).width, 0.5);
    assert!(!tree.set_ratio(&[Branch::First], 0.3, 0.1));
    assert!(!tree.set_ratio(&[Branch::Second, Branch::First, Branch::First], 0.3, 0.1));
}

#[test]
fn layouts_round_trip_and_bad_text_is_refused() {
    let mut tree = grid();
    tree.set_ratio(&[Branch::Second], 0.42, 0.0);
    let text = tree.to_layout();
    assert_eq!(text, "h(0.5000,1,v(0.4200,2,3))");
    let mut restored = PaneTree::from_layout(&text).unwrap();
    assert_eq!(restored, tree);
    assert_eq!(
        restored.split(PaneKey(3), SplitAxis::Horizontal),
        Some(PaneKey(4))
    );
    assert_eq!(
        PaneTree::from_layout("7").unwrap().root(),
        &PaneNode::Leaf(PaneKey(7))
    );
    for bad in [
        "",
        "0",
        "h(0.5,1,1)",
        "h(1.5,1,2)",
        "h(0,1,2)",
        "h(0.5,1,2",
        "h(0.5,1,2))",
        "x(0.5,1,2)",
        "h(0.5,1)",
        "4294967295",
        "h(0.5,1,-2)",
    ] {
        assert!(PaneTree::from_layout(bad).is_none(), "{bad}");
    }
    let deep = format!("{}1{}", "h(0.5,".repeat(80), ",2)".repeat(80));
    assert!(PaneTree::from_layout(&deep).is_none());
}

#[test]
fn a_tree_holds_at_most_sixty_four_panes() {
    let mut tree = PaneTree::new();
    let mut last = PaneKey(1);
    for _ in 0..63 {
        last = tree.split(last, SplitAxis::Horizontal).unwrap();
    }
    assert_eq!(tree.pane_count(), 64);
    assert_eq!(tree.split(last, SplitAxis::Vertical), None);
    assert_eq!(
        PaneTree::from_layout(&tree.to_layout())
            .unwrap()
            .pane_count(),
        64
    );
}
