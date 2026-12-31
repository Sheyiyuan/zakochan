//! Pure unit tests for `wgpu_surface` selection, scaling, pixel upload, and executor helpers.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

#[test]
fn block_on_resolves_immediate_woken_and_unpark_isolated_futures() {
    assert_eq!(block_on(async { 42u32 }), 42);

    // Pre-existing thread unpark token must NOT be consumed or cause busy loops
    // because block_on uses a private (Mutex<bool>, Condvar) waker.
    thread::current().unpark();

    struct YieldOnce {
        ready: Arc<AtomicBool>,
        spawned: bool,
    }
    impl Future for YieldOnce {
        type Output = &'static str;
        fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            if self.ready.load(Ordering::Acquire) {
                return Poll::Ready("woken");
            }
            if !self.spawned {
                self.spawned = true;
                let waker = cx.waker().clone();
                let flag = Arc::clone(&self.ready);
                thread::spawn(move || {
                    flag.store(true, Ordering::Release);
                    waker.wake();
                });
            }
            Poll::Pending
        }
    }

    let res = block_on(YieldOnce {
        ready: Arc::new(AtomicBool::new(false)),
        spawned: false,
    });
    assert_eq!(res, "woken");
    // The pre-existing thread park token must still be intact (non-blocking park).
    thread::park();
}

#[test]
fn raw_handles_reject_null_pointers() {
    let mut dummy = 0u8;
    let ptr = (&raw mut dummy).cast::<c_void>();
    assert_eq!(
        WaylandRawHandles::from_raw_ptrs(std::ptr::null_mut(), ptr),
        Err(WgpuPresentError::NullHandle("wl_display"))
    );
    assert_eq!(
        WaylandRawHandles::from_raw_ptrs(ptr, std::ptr::null_mut()),
        Err(WgpuPresentError::NullHandle("wl_surface"))
    );
    assert!(WaylandRawHandles::from_raw_ptrs(ptr, ptr).is_ok());
}

#[test]
fn composite_alpha_mode_priority_respects_transparency() {
    use wgpu::CompositeAlphaMode::*;

    let all = [Opaque, PostMultiplied, PreMultiplied, Inherit];
    assert_eq!(select_composite_alpha_mode(&all, true), PreMultiplied);
    assert_eq!(select_composite_alpha_mode(&all, false), Opaque);

    let no_premul = [Opaque, Inherit, PostMultiplied];
    assert_eq!(select_composite_alpha_mode(&no_premul, true), PostMultiplied);

    let inherit_only = [Opaque, Inherit];
    assert_eq!(select_composite_alpha_mode(&inherit_only, true), Inherit);

    let opaque_only = [Opaque];
    assert_eq!(select_composite_alpha_mode(&opaque_only, true), Opaque);
    assert_eq!(select_composite_alpha_mode(&[], true), Auto);
    assert_eq!(
        select_composite_alpha_mode(&[PreMultiplied], false),
        PreMultiplied
    );
}

#[test]
fn surface_format_and_present_mode_selection() {
    use wgpu::{PresentMode::*, TextureFormat::*};

    assert_eq!(
        select_surface_format(&[Rgba8UnormSrgb, Bgra8UnormSrgb, Bgra8Unorm]),
        Some(Bgra8Unorm)
    );
    assert_eq!(
        select_surface_format(&[Rgba8UnormSrgb, Bgra8UnormSrgb]),
        Some(Bgra8UnormSrgb)
    );
    assert_eq!(
        select_surface_format(&[Rgba16Float, Rgba8Unorm]),
        Some(Rgba8Unorm)
    );
    assert_eq!(select_surface_format(&[Rgba16Float]), Some(Rgba16Float));
    assert_eq!(select_surface_format(&[]), None);

    assert_eq!(select_present_mode(&[Immediate, Fifo, Mailbox], true), Fifo);
    assert_eq!(
        select_present_mode(&[Fifo, Immediate, Mailbox], false),
        Mailbox
    );
    assert_eq!(
        select_present_mode(&[Fifo, Immediate], false),
        Immediate
    );
}

#[test]
fn fractional_scale_physical_dimensions_and_clamping() {
    // 125% (150/120) and 150% (180/120) fractional scaling.
    assert_eq!(
        compute_physical_dimensions(800, 600, 150, 8192),
        Ok((1000, 750))
    );
    assert_eq!(
        compute_physical_dimensions(100, 50, 180, 8192),
        Ok((150, 75))
    );
    // Zero scale numerator defaults to 1.0x.
    assert_eq!(
        compute_physical_dimensions(320, 240, 0, 8192),
        Ok((320, 240))
    );
    // Clamping against max_texture_dimension_2d.
    assert_eq!(
        compute_physical_dimensions(4000, 3000, 240, 4096),
        Ok((4096, 4096))
    );
    assert_eq!(
        clamp_physical_dimensions(10_000, 50, 2048),
        Ok((2048, 50))
    );
    // Zero logical or physical dimensions are rejected.
    assert_eq!(
        compute_physical_dimensions(0, 100, 120, 8192),
        Err(WgpuPresentError::InvalidDimensions {
            width: 0,
            height: 100
        })
    );
    assert_eq!(
        clamp_physical_dimensions(100, 0, 8192),
        Err(WgpuPresentError::InvalidDimensions {
            width: 100,
            height: 0
        })
    );
}

#[test]
fn surface_error_reconfigure_policy() {
    assert!(should_reconfigure_on_surface_error(&wgpu::SurfaceError::Lost));
    assert!(should_reconfigure_on_surface_error(
        &wgpu::SurfaceError::Outdated
    ));
    assert!(!should_reconfigure_on_surface_error(
        &wgpu::SurfaceError::Timeout
    ));
    assert!(!should_reconfigure_on_surface_error(
        &wgpu::SurfaceError::OutOfMemory
    ));
}

#[test]
fn prepare_pixels_handles_zero_copy_swizzle_premul_and_validation() {
    use wgpu::CompositeAlphaMode::{PostMultiplied, PreMultiplied};

    // 2x1 premultiplied BGRA -> Bgra8Unorm (PreMultiplied) is zero-copy borrowed.
    let bgra = [10u8, 20, 30, 255, 40, 50, 60, 128];
    let (out, stride) = prepare_pixels_for_texture(
        &bgra,
        8,
        2,
        1,
        WgpuPixelFormat::PremulBgra8,
        wgpu::TextureFormat::Bgra8Unorm,
        PreMultiplied,
    )
    .unwrap();
    assert!(matches!(out, Cow::Borrowed(_)));
    assert_eq!(stride, 8);
    assert_eq!(&*out, &bgra);

    // PremulBgra8 -> Rgba8Unorm swaps B and R.
    let (out_rgba, stride_rgba) = prepare_pixels_for_texture(
        &bgra,
        8,
        2,
        1,
        WgpuPixelFormat::PremulBgra8,
        wgpu::TextureFormat::Rgba8Unorm,
        PreMultiplied,
    )
    .unwrap();
    assert_eq!(stride_rgba, 8);
    assert_eq!(&*out_rgba, &[30, 20, 10, 255, 60, 50, 40, 128]);

    // StraightRgba8 with padded stride=12 -> Bgra8Unorm (PreMultiplied) premultiplies & swizzles.
    let straight = [
        200u8, 100, 50, 128, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE,
    ];
    let (out_premul_bgra, stride_p) = prepare_pixels_for_texture(
        &straight,
        12,
        1,
        1,
        WgpuPixelFormat::StraightRgba8,
        wgpu::TextureFormat::Bgra8Unorm,
        PreMultiplied,
    )
    .unwrap();
    assert_eq!(stride_p, 4);
    assert_eq!(&*out_premul_bgra, &[25, 50, 100, 128]);

    // StraightRgba8 -> Rgba8Unorm (PreMultiplied) premultiplies preserving RGBA order.
    let (out_premul_rgba, _) = prepare_pixels_for_texture(
        &straight,
        12,
        1,
        1,
        WgpuPixelFormat::StraightRgba8,
        wgpu::TextureFormat::Rgba8Unorm,
        PreMultiplied,
    )
    .unwrap();
    assert_eq!(&*out_premul_rgba, &[100, 50, 25, 128]);

    // PostMultiplied: StraightRgba8 -> Rgba8Unorm is zero-copy pass-through!
    let (out_post_rgba, stride_post_rgba) = prepare_pixels_for_texture(
        &straight,
        12,
        1,
        1,
        WgpuPixelFormat::StraightRgba8,
        wgpu::TextureFormat::Rgba8Unorm,
        PostMultiplied,
    )
    .unwrap();
    assert!(matches!(out_post_rgba, Cow::Borrowed(_)));
    assert_eq!(stride_post_rgba, 12);
    assert_eq!(&out_post_rgba[..4], &[200, 100, 50, 128]);

    // PostMultiplied: StraightRgba8 -> Bgra8Unorm swaps R<->B without premultiplying!
    let (out_post_bgra, stride_post_bgra) = prepare_pixels_for_texture(
        &straight,
        12,
        1,
        1,
        WgpuPixelFormat::StraightRgba8,
        wgpu::TextureFormat::Bgra8Unorm,
        PostMultiplied,
    )
    .unwrap();
    assert_eq!(stride_post_bgra, 4);
    assert_eq!(&*out_post_bgra, &[50, 100, 200, 128]);

    // PostMultiplied: PremulRgba8 -> Rgba8Unorm unpremultiplies back to straight RGBA.
    let premul_rgba = [100u8, 50, 25, 128];
    let (unpremul_rgba, _) = prepare_pixels_for_texture(
        &premul_rgba,
        4,
        1,
        1,
        WgpuPixelFormat::PremulRgba8,
        wgpu::TextureFormat::Rgba8Unorm,
        PostMultiplied,
    )
    .unwrap();
    assert_eq!(unpremul_rgba[3], 128);
    assert!((i16::from(unpremul_rgba[0]) - 200).abs() <= 2);
    assert!((i16::from(unpremul_rgba[1]) - 100).abs() <= 2);
    assert!((i16::from(unpremul_rgba[2]) - 50).abs() <= 2);

    // PostMultiplied: PremulBgra8 -> Bgra8Unorm unpremultiplies preserving BGRA order.
    let premul_bgra = [25u8, 50, 100, 128];
    let (unpremul_bgra, _) = prepare_pixels_for_texture(
        &premul_bgra,
        4,
        1,
        1,
        WgpuPixelFormat::PremulBgra8,
        wgpu::TextureFormat::Bgra8Unorm,
        PostMultiplied,
    )
    .unwrap();
    assert_eq!(unpremul_bgra[3], 128);
    assert!((i16::from(unpremul_bgra[0]) - 50).abs() <= 2);
    assert!((i16::from(unpremul_bgra[1]) - 100).abs() <= 2);
    assert!((i16::from(unpremul_bgra[2]) - 200).abs() <= 2);

    // PostMultiplied: PremulRgba8 -> Bgra8Unorm unpremultiplies AND swaps R<->B.
    let (unpremul_swizzled, _) = prepare_pixels_for_texture(
        &premul_rgba,
        4,
        1,
        1,
        WgpuPixelFormat::PremulRgba8,
        wgpu::TextureFormat::Bgra8Unorm,
        PostMultiplied,
    )
    .unwrap();
    assert_eq!(unpremul_swizzled[3], 128);
    assert!((i16::from(unpremul_swizzled[0]) - 50).abs() <= 2);
    assert!((i16::from(unpremul_swizzled[1]) - 100).abs() <= 2);
    assert!((i16::from(unpremul_swizzled[2]) - 200).abs() <= 2);

    // Undersized stride or buffer is rejected.
    assert!(matches!(
        prepare_pixels_for_texture(
            &bgra,
            4,
            2,
            1,
            WgpuPixelFormat::PremulBgra8,
            wgpu::TextureFormat::Bgra8Unorm,
            PreMultiplied,
        ),
        Err(WgpuPresentError::InvalidPixelBuffer { .. })
    ));
    assert!(matches!(
        prepare_pixels_for_texture(
            &bgra[..4],
            8,
            2,
            1,
            WgpuPixelFormat::PremulBgra8,
            wgpu::TextureFormat::Bgra8Unorm,
            PreMultiplied,
        ),
        Err(WgpuPresentError::InvalidPixelBuffer { .. })
    ));
    assert!(matches!(
        prepare_pixels_for_texture(
            &bgra,
            8,
            2,
            1,
            WgpuPixelFormat::PremulBgra8,
            wgpu::TextureFormat::Rgba16Float,
            PreMultiplied,
        ),
        Err(WgpuPresentError::UnsupportedSurface(_))
    ));
}
