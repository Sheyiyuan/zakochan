//! Unit and live Wayland tests for layer fallback policy, fallback sizing,
//! active-screen launcher output clearing, mutual-exclusion checks, and
//! dynamic layer keyboard interactivity.

use super::*;
use crate::{
    FlyoutCreateParams, LayerCreateParams, RuntimeConfig, WaylandRuntime, anchor_flags,
    window_map::{
        DEFAULT_FALLBACK_TOPLEVEL_HEIGHT, DEFAULT_FALLBACK_TOPLEVEL_WIDTH, LayerWindowResolution,
        resolve_fallback_toplevel_size, resolve_layer_window_role,
    },
};

#[test]
fn resolve_layer_window_role_handles_fallback_policy() {
    assert_eq!(
        resolve_layer_window_role(true, true, false).unwrap(),
        LayerWindowResolution::LayerShell
    );
    assert_eq!(
        resolve_layer_window_role(true, false, true).unwrap(),
        LayerWindowResolution::LayerShell
    );
    assert!(matches!(
        resolve_layer_window_role(false, true, false),
        Err(WaylandError::Unsupported(_))
    ));
    assert_eq!(
        resolve_layer_window_role(false, true, true).unwrap(),
        LayerWindowResolution::FallbackFramelessToplevel
    );
    assert!(matches!(
        resolve_layer_window_role(false, false, true),
        Err(WaylandError::Unsupported(_))
    ));
}

#[test]
fn resolve_fallback_toplevel_size_handles_explicit_stretched_and_zero_bounds() {
    let mon = Rect::new(0, 0, 1920, 1080);

    // Explicit positive bounds are preserved verbatim.
    assert_eq!(
        resolve_fallback_toplevel_size(Rect::new(0, 0, 520, 340), Some(mon), 0, [0; 4]),
        (520, 340)
    );

    // Non-stretched zero bounds use sensible non-1x1 defaults (640x480).
    assert_eq!(
        resolve_fallback_toplevel_size(Rect::new(0, 0, 0, 0), Some(mon), 0, [0; 4]),
        (
            DEFAULT_FALLBACK_TOPLEVEL_WIDTH,
            DEFAULT_FALLBACK_TOPLEVEL_HEIGHT
        )
    );
    assert_eq!(
        resolve_fallback_toplevel_size(Rect::new(0, 0, 0, 0), None, 0, [0; 4]),
        (
            DEFAULT_FALLBACK_TOPLEVEL_WIDTH,
            DEFAULT_FALLBACK_TOPLEVEL_HEIGHT
        )
    );

    // Horizontally stretched panel (LEFT|RIGHT, width=0, height=36) uses monitor width minus margins.
    assert_eq!(
        resolve_fallback_toplevel_size(
            Rect::new(0, 0, 0, 36),
            Some(mon),
            anchor_flags::TOP | anchor_flags::LEFT | anchor_flags::RIGHT,
            [0, 10, 0, 20]
        ),
        (1890, 36)
    );

    // Vertically stretched sidebar (TOP|BOTTOM, width=280, height=0).
    assert_eq!(
        resolve_fallback_toplevel_size(
            Rect::new(0, 0, 280, 0),
            Some(mon),
            anchor_flags::LEFT | anchor_flags::TOP | anchor_flags::BOTTOM,
            [12, 0, 28, 0]
        ),
        (280, 1040)
    );
}

#[test]
fn live_wayland_layer_fallback_active_screen_and_keyboard_interactivity() {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    let (mut rt, _ctrl) = WaylandRuntime::new(RuntimeConfig {
        name: "zako-layer-fallback-test".into(),
        app_id: "com.sheyiyuan.zakochan.layerfallback".into(),
        flags: 0,
    })
    .expect("WaylandRuntime::new failed on live WAYLAND_DISPLAY");

    // 0. layer && flyout conflict is rejected with InvalidArg.
    let conflict = rt.create_window(WindowCreateParams {
        layer: Some(LayerCreateParams::default()),
        flyout: Some(FlyoutCreateParams::default()),
        ..WindowCreateParams::default()
    });
    assert!(matches!(conflict, Err(WaylandError::InvalidArg(_))));

    // 1. Active-screen launcher (display_id: None, bounds x=0, y=0) keeps l.output == None
    //    and clears any cached output on unmap_surface, whereas explicit coords pin output.
    if rt.has_layer_shell() {
        let active_win = rt
            .create_window(WindowCreateParams {
                layer: Some(LayerCreateParams {
                    namespace: "launcher".into(),
                    display_id: None,
                    keyboard: KeyboardInteractivity::Exclusive,
                    ..LayerCreateParams::default()
                }),
                bounds: Rect::new(0, 0, 640, 420),
                ..WindowCreateParams::default()
            })
            .expect("create active-screen layer window failed");
        match &rt.state.windows[&active_win].role {
            WindowRole::Layer(l) => {
                assert!(l.follow_active_output);
                assert!(
                    l.output.is_none(),
                    "active-screen launcher must keep output=None"
                );
                assert!(l.display_id.is_none());
            }
            _ => panic!("expected Layer role"),
        }
        // Dynamic keyboard interactivity update succeeds on layer window.
        rt.set_layer_keyboard_interactivity(active_win, KeyboardInteractivity::OnDemand)
            .expect("set_layer_keyboard_interactivity failed");
        if let WindowRole::Layer(l) = &rt.state.windows[&active_win].role {
            assert_eq!(l.configured_keyboard, KeyboardInteractivity::OnDemand);
            assert_eq!(l.active_keyboard, KeyboardInteractivity::OnDemand);
        }
        // Simulate surface_enter caching an output, then unmap_surface clearing it.
        if let Some(first_out) = rt.state.output_state.outputs().next() {
            if let WindowRole::Layer(l) = &mut rt.state.windows.get_mut(&active_win).unwrap().role {
                l.output = Some(first_out);
            }
            rt.state
                .windows
                .get_mut(&active_win)
                .unwrap()
                .unmap_surface();
            if let WindowRole::Layer(l) = &rt.state.windows[&active_win].role {
                assert!(
                    l.output.is_none(),
                    "unmap_surface must clear cached output when display_id was None"
                );
            }
        }
        let _ = rt.destroy_window(active_win);

        // Explicit non-zero coordinates keep pinned output behavior unchanged.
        let pinned_win = rt
            .create_window(WindowCreateParams {
                layer: Some(LayerCreateParams {
                    namespace: "pinned".into(),
                    display_id: None,
                    ..LayerCreateParams::default()
                }),
                bounds: Rect::new(100, 100, 300, 200),
                ..WindowCreateParams::default()
            })
            .expect("create pinned layer window failed");
        if let WindowRole::Layer(l) = &rt.state.windows[&pinned_win].role {
            assert!(!l.follow_active_output);
            if rt.state.output_state.outputs().next().is_some() {
                assert!(l.output.is_some());
            }
        }
        let _ = rt.destroy_window(pinned_win);
    }

    // 2. Fallback toplevel branch when layer_shell is absent.
    let saved_layer_shell = rt.state.layer_shell.take();
    assert!(!rt.has_layer_shell());

    // fallback_toplevel = false -> Unsupported
    let err = rt.create_window(WindowCreateParams {
        title: "No Fallback".into(),
        layer: Some(LayerCreateParams {
            fallback_toplevel: false,
            ..LayerCreateParams::default()
        }),
        bounds: Rect::new(0, 0, 320, 200),
        ..WindowCreateParams::default()
    });
    assert!(matches!(err, Err(WaylandError::Unsupported(_))));

    // fallback_toplevel = true with explicit bounds -> frameless xdg_toplevel
    let win = rt
        .create_window(WindowCreateParams {
            title: "Fallback Toplevel".into(),
            layer: Some(LayerCreateParams {
                fallback_toplevel: true,
                ..LayerCreateParams::default()
            }),
            bounds: Rect::new(0, 0, 320, 200),
            ..WindowCreateParams::default()
        })
        .expect("fallback_toplevel=true should degrade to xdg_toplevel");

    match &rt.state.windows[&win].role {
        WindowRole::Xdg(x) => {
            assert_eq!(x.decorations, WindowDecorations::RequestClient);
        }
        other => panic!(
            "expected WindowRole::Xdg fallback, got {:?}",
            std::mem::discriminant(other)
        ),
    }
    assert_eq!(rt.get_window_bounds(win).unwrap().width, 320);
    assert_eq!(rt.get_window_bounds(win).unwrap().height, 200);
    assert!(matches!(
        rt.set_layer_keyboard_interactivity(win, KeyboardInteractivity::Exclusive),
        Err(WaylandError::Unsupported(_))
    ));
    let _ = rt.destroy_window(win);

    // fallback_toplevel = true with zero bounds -> sensible non-1x1 fallback size
    let zero_win = rt
        .create_window(WindowCreateParams {
            title: "Fallback Stretched".into(),
            layer: Some(LayerCreateParams {
                fallback_toplevel: true,
                anchors: anchor_flags::TOP | anchor_flags::LEFT | anchor_flags::RIGHT,
                ..LayerCreateParams::default()
            }),
            bounds: Rect::new(0, 0, 0, 0),
            ..WindowCreateParams::default()
        })
        .expect("fallback_toplevel=true with zero bounds should succeed");
    let zb = rt.get_window_bounds(zero_win).unwrap();
    assert!(
        zb.width > 1 && zb.height > 1,
        "fallback size must not be 1x1: {zb:?}"
    );
    let _ = rt.destroy_window(zero_win);

    rt.state.layer_shell = saved_layer_shell;
}
