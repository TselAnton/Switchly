use super::*;

#[test]
fn portrait_desktop_swaps_dimensions_without_changing_the_saved_source() {
    let mut path = DISPLAYCONFIG_PATH_INFO::default();
    path.sourceInfo.Anonymous.modeInfoIdx = 0;
    path.targetInfo.Anonymous.modeInfoIdx = 1;
    let mut source = DISPLAYCONFIG_MODE_INFO {
        infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
        ..Default::default()
    };
    source.Anonymous.sourceMode = DISPLAYCONFIG_SOURCE_MODE {
        width: 1920,
        height: 1080,
        ..Default::default()
    };
    let modes = [
        source,
        DISPLAYCONFIG_MODE_INFO {
            infoType: DISPLAYCONFIG_MODE_INFO_TYPE_TARGET,
            ..Default::default()
        },
    ];
    for rotation in 1..=4 {
        path.targetInfo.rotation = rotation;
        let rect = active_mode(&path, &modes, 0).unwrap().rect;
        let expected = if rotation == 2 || rotation == 4 {
            (1080, 1920)
        } else {
            (1920, 1080)
        };
        assert_eq!((rect.w, rect.h), expected);
    }
    assert_eq!(unsafe { modes[0].Anonymous.sourceMode.width }, 1920);
}

#[test]
fn reject_gdi_mismatch_even_with_equal_screen_counts() {
    let inv = Inventory::index(vec![target("b", 1, true), target("c", 2, true)]).unwrap();
    let make = |id: &str| switchly_rules::display::Display {
        id: id.into(),
        number: 1,
        rect: inv.active[id].rect,
        dpi: 96,
        rotation: 1,
    };
    let b = make("b");
    let c = make("c");
    assert!(inv.matches(&[c.clone(), b.clone()]));
    assert!(!inv.matches(&[b.clone(), b.clone()]));
    let mut other = c.clone();
    other.id = "stale".into();
    assert!(!inv.matches(&[b.clone(), other]));
    let mut moved = c.clone();
    moved.rect.y = 10;
    assert!(!inv.matches(&[b.clone(), moved]));
    let mut rotated = c;
    rotated.rotation = 3;
    assert!(!inv.matches(&[b, rotated]));
}

fn target(id: &str, port: u32, active: bool) -> Target {
    Target {
        id: id.into(),
        port: (0, 0, port),
        active: active.then_some(Active {
            source: (0, 0, port),
            rect: Rect {
                x: if port == 1 { 0 } else { -1080 },
                y: 0,
                w: 1080,
                h: 1920,
            },
            rotation: 1,
            refresh: (60000, 1001),
            path_index: port as usize,
        }),
    }
}

#[test]
fn prefer_active_path_over_other_routes_to_same_target_in_any_order() {
    let mut rows = vec![
        target("b", 1, false),
        target("b", 1, true),
        target("c", 2, true),
    ];
    for _ in 0..2 {
        let inv = Inventory::index(rows.clone()).unwrap();
        assert_eq!(inv.active["b"].refresh, (60000, 1001));
        assert_eq!(inv.active["c"].rect.x, -1080);
        assert_eq!(inv.state("b", &Default::default()), Presence::Active);
        rows.reverse();
    }
}

#[test]
fn unavailable_targets_cannot_be_revived_by_a_stale_exclusion() {
    let inv = Inventory::index(vec![target("a", 1, true), target("b", 2, false)]).unwrap();
    let excluded = ["b".into(), "c".into()].into();
    assert_eq!(inv.state("b", &Default::default()), Presence::Disabled);
    assert_eq!(inv.state("b", &excluded), Presence::Excluded);
    assert_eq!(inv.state("c", &excluded), Presence::Absent);
}

#[test]
fn ambiguous_id_mirror_duplicate_active_or_missing_primary_blocks_changes() {
    let mut mirror = target("c", 2, true);
    mirror.active.as_mut().unwrap().source = (0, 0, 1);
    for other in [
        target("b", 2, false),
        target("b", 1, true),
        mirror,
        target("c", 1, false),
    ] {
        assert!(Inventory::index(vec![target("b", 1, true), other]).is_err());
    }
    assert!(Inventory::index(vec![target("c", 2, true)]).is_err());
    assert!(Inventory::index(vec![]).is_err());
}
