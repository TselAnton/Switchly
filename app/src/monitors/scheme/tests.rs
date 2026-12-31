use super::*;
use windows_sys::Win32::Graphics::Gdi::DISPLAYCONFIG_PATH_ACTIVE;

pub(crate) fn sample() -> Inventory {
    use crate::monitors::Active;
    let mut inv = Inventory::default();
    for (n, id) in ["b", "c"].into_iter().enumerate() {
        let mut path = DISPLAYCONFIG_PATH_INFO {
            flags: DISPLAYCONFIG_PATH_ACTIVE,
            ..Default::default()
        };
        path.sourceInfo.id = n as u32;
        path.sourceInfo.Anonymous.modeInfoIdx = (2 * n) as u32;
        path.targetInfo.id = n as u32;
        path.targetInfo.Anonymous.modeInfoIdx = (2 * n + 1) as u32;
        path.targetInfo.rotation = 1 + n as i32;
        path.targetInfo.targetAvailable = 1;
        path.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL {
            Numerator: if n == 0 { 144 } else { 60 },
            Denominator: 1,
        };
        let rect = Rect {
            x: -(n as i32) * 1080,
            y: 0,
            w: 1080,
            h: 1920,
        };
        inv.active.insert(
            id.into(),
            Active {
                source: (0, 0, n as u32),
                rect,
                rotation: n as u32,
                refresh: (path.targetInfo.refreshRate.Numerator, 1),
                path_index: n,
            },
        );
        let mut source = DISPLAYCONFIG_MODE_INFO {
            infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
            id: n as u32,
            ..Default::default()
        };
        source.Anonymous.sourceMode = DISPLAYCONFIG_SOURCE_MODE {
            width: if n == 0 { 1080 } else { 1920 },
            height: if n == 0 { 1920 } else { 1080 },
            position: windows_sys::Win32::Foundation::POINTL { x: rect.x, y: 0 },
            ..Default::default()
        };
        inv.modes.extend([
            source,
            DISPLAYCONFIG_MODE_INFO {
                infoType: DISPLAYCONFIG_MODE_INFO_TYPE_TARGET,
                id: n as u32,
                ..Default::default()
            },
        ]);
        inv.paths.push(path);
    }
    inv
}

#[test]
fn only_c_rebases_source_indices_and_preserves_its_mode() {
    let inv = sample();
    let c = Scheme::build(&inv, &["c"], "c").unwrap();
    assert_eq!((c.paths.len(), c.modes.len()), (1, 2));
    let path = c.paths[0];
    assert_eq!(path.targetInfo.rotation, 2);
    assert_eq!(path.targetInfo.refreshRate.Numerator, 60);
    unsafe {
        assert_eq!(path.sourceInfo.Anonymous.modeInfoIdx, 0);
        assert_eq!(path.targetInfo.Anonymous.modeInfoIdx, 1);
        assert_eq!(c.modes[0].Anonymous.sourceMode.position.x, 0);
        assert_eq!(c.modes[0].Anonymous.sourceMode.width, 1920);
        assert_eq!(inv.modes[2].Anonymous.sourceMode.position.x, -1080);
    }
    assert!(!c.matches(&inv));
    assert!(Scheme::build(&inv, &["b", "c"], "b").unwrap().matches(&inv));
}

#[test]
fn cannot_apply_empty_duplicate_unavailable_or_unvalidated_selection() {
    let inv = sample();
    for ids in [&[][..], &["a"], &["c"], &["b", "b"], &["b", "a"]] {
        assert!(Scheme::build(&inv, ids, "b").is_err());
    }
    let c = Scheme::build(&inv, &["c"], "c").unwrap();
    for fail_at in [0, 1, 2] {
        let mut flags = vec![];
        let result = c.submit(
            |flag| {
                flags.push(flag);
                if flags.len() == fail_at { 87 } else { 0 }
            },
            || Ok(sample()),
        );
        assert_eq!(result, Err(["mismatch", "validate", "apply"][fail_at]));
        assert_eq!(flags.len(), if fail_at == 1 { 1 } else { 2 });
        assert_eq!(flags[0], SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG);
        if flags.len() > 1 {
            assert_eq!(flags[1], SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG);
        }
        assert!(flags.iter().all(|flag| flag & SDC_SAVE_TO_DATABASE == 0));
    }
}

#[test]
fn successful_submit_requires_matching_rotation_and_frequency() {
    let mut inv = sample();
    let scheme = Scheme::build(&inv, &["b", "c"], "b").unwrap();
    assert_eq!(scheme.submit(|_| 0, || Ok(sample())), Ok(()));
    assert_eq!(
        scheme.submit(|_| 0, || anyhow::bail!("fail")),
        Err("inventory")
    );
    inv.active.get_mut("c").unwrap().refresh = (144, 1);
    assert!(!scheme.matches(&inv));
    inv.active.get_mut("c").unwrap().refresh = (60, 1);
    inv.active.get_mut("c").unwrap().rotation = 0;
    assert!(!scheme.matches(&inv));
}
