//! Unit and CR regression tests for `xdg_popup` positioning, centering, and
//! post-order descendant teardown.

use super::*;

#[test]
fn positioner_spec_maps_all_sides_alignments_and_saturates_extreme_gaps() {
    let anchor = Rect::new(100, 50, 80, 30);
    let size = (200, 120);

    let cases = [
        (FlyoutSide::Bottom, FlyoutAlign::Start, 6, XdgAnchor::BottomLeft, XdgGravity::BottomRight, (0, 6)),
        (FlyoutSide::Bottom, FlyoutAlign::Center, 6, XdgAnchor::Bottom, XdgGravity::Bottom, (0, 6)),
        (FlyoutSide::Bottom, FlyoutAlign::End, 6, XdgAnchor::BottomRight, XdgGravity::BottomLeft, (0, 6)),
        (FlyoutSide::Top, FlyoutAlign::Start, 8, XdgAnchor::TopLeft, XdgGravity::TopRight, (0, -8)),
        (FlyoutSide::Top, FlyoutAlign::Center, 8, XdgAnchor::Top, XdgGravity::Top, (0, -8)),
        (FlyoutSide::Top, FlyoutAlign::End, 8, XdgAnchor::TopRight, XdgGravity::TopLeft, (0, -8)),
        (FlyoutSide::Right, FlyoutAlign::Start, 4, XdgAnchor::TopRight, XdgGravity::BottomRight, (4, 0)),
        (FlyoutSide::Right, FlyoutAlign::Center, 4, XdgAnchor::Right, XdgGravity::Right, (4, 0)),
        (FlyoutSide::Right, FlyoutAlign::End, 4, XdgAnchor::BottomRight, XdgGravity::TopRight, (4, 0)),
        (FlyoutSide::Left, FlyoutAlign::Start, 10, XdgAnchor::TopLeft, XdgGravity::BottomLeft, (-10, 0)),
        (FlyoutSide::Left, FlyoutAlign::Center, 10, XdgAnchor::Left, XdgGravity::Left, (-10, 0)),
        (FlyoutSide::Left, FlyoutAlign::End, 10, XdgAnchor::BottomLeft, XdgGravity::TopLeft, (-10, 0)),
    ];

    for (side, align, gap, exp_anchor, exp_gravity, exp_offset) in cases {
        let spec = compute_positioner_spec(size, anchor, side, align, gap);
        assert_eq!(spec.size, (200, 120));
        assert_eq!(spec.anchor_rect, (100, 50, 80, 30));
        assert_eq!(spec.anchor, exp_anchor, "side={side:?} align={align:?}");
        assert_eq!(spec.gravity, exp_gravity, "side={side:?} align={align:?}");
        assert_eq!(spec.offset, exp_offset, "side={side:?} align={align:?}");
        assert!(spec.constraint_adjustment.contains(ConstraintAdjustment::FlipX));
        assert!(spec.constraint_adjustment.contains(ConstraintAdjustment::FlipY));
        assert!(spec.constraint_adjustment.contains(ConstraintAdjustment::SlideX));
        assert!(spec.constraint_adjustment.contains(ConstraintAdjustment::SlideY));
        assert!(spec.constraint_adjustment.contains(ConstraintAdjustment::ResizeX));
        assert!(spec.constraint_adjustment.contains(ConstraintAdjustment::ResizeY));
    }

    // Extreme i32::MIN gap must saturate without overflow panic.
    let extreme_top = compute_positioner_spec(size, anchor, FlyoutSide::Top, FlyoutAlign::Center, i32::MIN);
    assert_eq!(extreme_top.offset, (0, i32::MAX));
    let extreme_left = compute_positioner_spec(size, anchor, FlyoutSide::Left, FlyoutAlign::Center, i32::MIN);
    assert_eq!(extreme_left.offset, (i32::MAX, 0));

    // Non-positive sizes/anchor extents clamp cleanly to >= 1.
    let clamped = compute_positioner_spec((0, -5), Rect::new(10, 20, 0, -2), FlyoutSide::Bottom, FlyoutAlign::Start, 0);
    assert_eq!(clamped.size, (1, 1));
    assert_eq!(clamped.anchor_rect, (10, 20, 1, 1));
}

#[test]
fn fallback_flyout_origin_and_tray_centering_clamp_within_work_area() {
    let work = Rect::new(0, 0, 1920, 1080);
    let anchor = Rect::new(1850, 1040, 40, 30);
    let (x, y) = compute_fallback_flyout_origin(
        (200, 150),
        anchor,
        FlyoutSide::Top,
        FlyoutAlign::End,
        6,
        work,
    );
    assert_eq!((x, y), (1690, 884));

    let (cx, cy) = compute_fallback_flyout_origin(
        (200, 150),
        anchor,
        FlyoutSide::Bottom,
        FlyoutAlign::Start,
        6,
        work,
    );
    assert_eq!((cx, cy), (1720, 930));

    // Parentless tray flyout with empty anchor centers cleanly in primary work_area.
    let (tx, ty) = compute_centered_in_work_area((300, 200), Rect::new(0, 40, 1920, 1040));
    assert_eq!((tx, ty), (810, 460));
}

#[test]
fn collect_descendant_popups_postorder_handles_deep_trees_siblings_and_cycles() {
    // Tree: root(1) -> popup(2) -> popup(4) -> popup(5); root(1) -> popup(3)
    let edges = vec![(2, 1), (3, 1), (4, 2), (5, 4)];
    let order = collect_descendant_popups_postorder_from_edges(1, &edges);
    // Sibling 3 (higher ID) visited first -> [3], then subtree 2 post-order -> [5, 4, 2].
    assert_eq!(order, vec![3, 5, 4, 2]);
    // Deepest child 5 always comes before its parent 4, which comes before 2.
    let pos = |id: u64| order.iter().position(|&x| x == id).unwrap();
    assert!(pos(5) < pos(4));
    assert!(pos(4) < pos(2));

    // Cycle safety: 10 -> 11 -> 12 -> 10 must terminate without duplicates.
    let cyclic = vec![(11, 10), (12, 11), (10, 12)];
    let cyc_order = collect_descendant_popups_postorder_from_edges(10, &cyclic);
    assert_eq!(cyc_order, vec![12, 11]);
}
