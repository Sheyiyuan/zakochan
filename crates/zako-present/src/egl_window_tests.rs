//! Pure unit tests for `egl_window` dimension validation and exact RGBA8 config selection.

use super::*;

#[test]
fn validate_dimensions_rejects_zero_and_negative() {
    assert_eq!(
        validate_egl_dimensions(0, 100),
        Err(EglError::InvalidDimensions {
            width: 0,
            height: 100
        })
    );
    assert_eq!(
        validate_egl_dimensions(100, 0),
        Err(EglError::InvalidDimensions {
            width: 100,
            height: 0
        })
    );
    assert_eq!(
        validate_egl_dimensions(-1, 64),
        Err(EglError::InvalidDimensions {
            width: -1,
            height: 64
        })
    );
    assert_eq!(
        validate_egl_dimensions(64, -10),
        Err(EglError::InvalidDimensions {
            width: 64,
            height: -10
        })
    );
    assert_eq!(validate_egl_dimensions(1, 1), Ok(()));
    assert_eq!(validate_egl_dimensions(1920, 1080), Ok(()));
}

#[test]
fn egl_window_new_rejects_zero_dimensions_before_ffi_call() {
    let mut dummy = 0u8;
    let fake_surf = NonNull::new((&raw mut dummy).cast::<c_void>()).unwrap();
    let err = unsafe { WaylandEglWindow::new(fake_surf, 0, 64) }
        .err()
        .unwrap();
    assert_eq!(
        err,
        EglError::InvalidDimensions {
            width: 0,
            height: 64
        }
    );

    let err2 = unsafe { WaylandEglWindow::new(fake_surf, 64, -5) }
        .err()
        .unwrap();
    assert_eq!(
        err2,
        EglError::InvalidDimensions {
            width: 64,
            height: -5
        }
    );
}

#[test]
fn select_exact_rgba8_config_filters_hdr_and_prefers_zero_samples() {
    let c = |r, g, b, a, cbt, samples| EglConfigCandidate {
        red: r,
        green: g,
        blue: b,
        alpha: a,
        color_buffer_type: cbt,
        samples,
    };

    // Rejects 10-10-10-2, 16-16-16-16, luminance, and opaque 8-8-8-0; picks 8-8-8-8 samples=0.
    let list = [
        c(10, 10, 10, 2, EGL_RGB_BUFFER, 0),
        c(16, 16, 16, 16, EGL_RGB_BUFFER, 0),
        c(8, 8, 8, 8, 0x308F, 0), // EGL_LUMINANCE_BUFFER
        c(8, 8, 8, 0, EGL_RGB_BUFFER, 0),
        c(8, 8, 8, 8, EGL_RGB_BUFFER, 4),
        c(8, 8, 8, 8, EGL_RGB_BUFFER, 0),
    ];
    assert_eq!(select_exact_rgba8_config(&list), Some(5));

    // When all exact RGBA8 configs are MSAA, pick the lowest sample count.
    let msaa_only = [
        c(8, 8, 8, 8, EGL_RGB_BUFFER, 8),
        c(8, 8, 8, 8, EGL_RGB_BUFFER, 2),
        c(8, 8, 8, 8, EGL_RGB_BUFFER, 4),
    ];
    assert_eq!(select_exact_rgba8_config(&msaa_only), Some(1));

    // Returns None when no exact 8-8-8-8 RGB config exists.
    let none = [
        c(10, 10, 10, 2, EGL_RGB_BUFFER, 0),
        c(5, 6, 5, 0, EGL_RGB_BUFFER, 0),
    ];
    assert_eq!(select_exact_rgba8_config(&none), None);
    assert_eq!(select_exact_rgba8_config(&[]), None);
}
