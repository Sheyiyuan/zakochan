//! Unit tests for backend preference parsing and single/dual-backend routing.

use super::*;

#[test]
fn backend_preference_parsing_accepts_valid_and_rejects_unknown() {
    assert_eq!(BackendPreference::parse(None).unwrap(), BackendPreference::Auto);
    assert_eq!(BackendPreference::parse(Some("")).unwrap(), BackendPreference::Auto);
    assert_eq!(BackendPreference::parse(Some("  ")).unwrap(), BackendPreference::Auto);
    assert_eq!(BackendPreference::parse(Some("auto")).unwrap(), BackendPreference::Auto);
    assert_eq!(BackendPreference::parse(Some(" AUTO ")).unwrap(), BackendPreference::Auto);
    assert_eq!(BackendPreference::parse(Some("wayland")).unwrap(), BackendPreference::Wayland);
    assert_eq!(BackendPreference::parse(Some("Wayland")).unwrap(), BackendPreference::Wayland);
    assert_eq!(BackendPreference::parse(Some("x11")).unwrap(), BackendPreference::X11);
    assert_eq!(BackendPreference::parse(Some("X11")).unwrap(), BackendPreference::X11);
    assert_eq!("x11".parse::<BackendPreference>().unwrap(), BackendPreference::X11);
    assert_eq!(
        parse_backend_preference(Some("wayland")).unwrap(),
        BackendPreference::Wayland
    );

    assert!(matches!(
        BackendPreference::parse(Some("quartz")),
        Err(RuntimeError::InvalidArg(_))
    ));
}

#[test]
fn dual_backend_routing_plan_matches_env_and_preference() {
    assert_eq!(
        plan_backend_attempts(BackendPreference::Auto, true, true, true, true).unwrap(),
        vec![BackendKind::Wayland, BackendKind::X11]
    );
    assert_eq!(
        plan_backend_attempts(BackendPreference::Auto, true, false, true, true).unwrap(),
        vec![BackendKind::Wayland]
    );
    assert_eq!(
        plan_backend_attempts(BackendPreference::Auto, false, true, true, true).unwrap(),
        vec![BackendKind::X11]
    );
    assert_eq!(
        plan_backend_attempts(BackendPreference::Auto, false, false, true, true).unwrap(),
        vec![BackendKind::Wayland]
    );
    assert_eq!(
        plan_backend_attempts(BackendPreference::Wayland, false, true, true, true).unwrap(),
        vec![BackendKind::Wayland]
    );
    assert_eq!(
        plan_backend_attempts(BackendPreference::X11, true, false, true, true).unwrap(),
        vec![BackendKind::X11]
    );
}

#[test]
fn single_and_no_backend_routing_returns_clear_unsupported_errors() {
    // Wayland-only build
    assert_eq!(
        plan_backend_attempts(BackendPreference::Auto, true, true, true, false).unwrap(),
        vec![BackendKind::Wayland]
    );
    assert_eq!(
        plan_backend_attempts(BackendPreference::Wayland, false, false, true, false).unwrap(),
        vec![BackendKind::Wayland]
    );
    assert!(matches!(
        plan_backend_attempts(BackendPreference::X11, false, true, true, false),
        Err(RuntimeError::Unsupported(_))
    ));
    assert!(matches!(
        plan_backend_attempts(BackendPreference::Auto, false, true, true, false),
        Err(RuntimeError::Unsupported(_))
    ));

    // X11-only build
    assert_eq!(
        plan_backend_attempts(BackendPreference::Auto, true, true, false, true).unwrap(),
        vec![BackendKind::X11]
    );
    assert_eq!(
        plan_backend_attempts(BackendPreference::X11, false, false, false, true).unwrap(),
        vec![BackendKind::X11]
    );
    assert!(matches!(
        plan_backend_attempts(BackendPreference::Wayland, true, false, false, true),
        Err(RuntimeError::Unsupported(_))
    ));
    assert!(matches!(
        plan_backend_attempts(BackendPreference::Auto, true, false, false, true),
        Err(RuntimeError::Unsupported(_))
    ));

    // No-backend build (--no-default-features)
    for pref in [
        BackendPreference::Auto,
        BackendPreference::Wayland,
        BackendPreference::X11,
    ] {
        assert!(matches!(
            plan_backend_attempts(pref, true, true, false, false),
            Err(RuntimeError::Unsupported(_))
        ));
    }
}

#[cfg(not(any(feature = "wayland", feature = "x11")))]
#[test]
fn runtime_new_without_backends_returns_unsupported() {
    let cfg = RuntimeConfig {
        name: "zako-none".into(),
        app_id: "com.sheyiyuan.zakochan.none".into(),
        ..RuntimeConfig::default()
    };
    assert!(matches!(
        Runtime::new_with_preference(cfg, BackendPreference::Auto),
        Err(RuntimeError::Unsupported(_))
    ));
}

#[test]
fn public_reexports_and_config_defaults_are_ergonomic() {
    use crate::{
        CLIPBOARD_FORMAT_PNG, CLIPBOARD_FORMAT_TEXT, CaretRect, FlyoutAlign, FlyoutCreateParams,
        FlyoutSide, Key, MouseButton, PointerKind, RuntimeConfig, ScrollPhase, TextInputParams,
        TrayCreateParams, TrayMenuNode, WindowCreateParams, text_traits,
    };

    assert_ne!(CLIPBOARD_FORMAT_TEXT, 0);
    assert_ne!(CLIPBOARD_FORMAT_PNG, 0);
    assert_eq!(text_traits::KEYBOARD_DEFAULT, 0);
    assert_eq!(Key::default(), Key::Unknown);
    assert_eq!(MouseButton::default(), MouseButton::Primary);
    assert_eq!(PointerKind::default(), PointerKind::Mouse);
    assert_eq!(ScrollPhase::default(), ScrollPhase::None);
    assert_eq!(CaretRect::default(), CaretRect::new(0, 0, 0, 0));

    let rt_cfg = RuntimeConfig::default();
    assert!(rt_cfg.name.is_empty());
    assert!(rt_cfg.app_id.is_empty());
    assert_eq!(rt_cfg.flags, 0);

    let win_cfg = WindowCreateParams::default();
    assert!(win_cfg.layer.is_none());
    assert!(win_cfg.flyout.is_none());

    let flyout = FlyoutCreateParams::default();
    assert_eq!(flyout.side, FlyoutSide::Bottom);
    assert_eq!(flyout.align, FlyoutAlign::Start);

    let ti = TextInputParams::default();
    assert!(!ti.active);
    assert_eq!(ti.keyboard_kind, text_traits::KEYBOARD_DEFAULT);

    let tray = TrayCreateParams::default();
    assert!(tray.visible);
    assert!(tray.activatable);

    let node = TrayMenuNode::default();
    assert_eq!(node.item_type, "normal");
    assert!(node.enabled);
    assert!(node.visible);
    assert!(!node.checked);

    #[cfg(feature = "portal")]
    {
        let parsed = crate::validate_and_parse_open_uri("https://example.com").unwrap();
        assert!(matches!(parsed, crate::ParsedOpenUri::RemoteUri(_)));
    }
}
