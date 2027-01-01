//! Optional `wgpu` transparent GPU presentation surface for Wayland.
//!
//! Built exclusively when `feature = "wgpu"` is enabled. Default `shm`-only
//! builds never compile this module or pull any GPU/Vulkan/wgpu dependency.

use std::borrow::Cow;
use std::ffi::c_void;
use std::fmt;
use std::future::Future;
use std::pin::pin;
use std::ptr::NonNull;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Wake, Waker};

use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use zako_core::geometry::{fractional_scale_from_wp, physical_size};

use crate::pixel::{
    rgba_premul_to_shm_argb8888, rgba_premul_to_straight, rgba_straight_to_premul,
    rgba_straight_to_shm_argb8888,
};

/// Raw native Wayland handles required to bind a `wgpu::Surface`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaylandRawHandles {
    pub display: NonNull<c_void>,
    pub surface: NonNull<c_void>,
}

impl WaylandRawHandles {
    /// Construct from raw C pointers returned by `zako_surface_native_handles`.
    pub fn from_raw_ptrs(
        display: *mut c_void,
        surface: *mut c_void,
    ) -> Result<Self, WgpuPresentError> {
        let display = NonNull::new(display).ok_or(WgpuPresentError::NullHandle("wl_display"))?;
        let surface = NonNull::new(surface).ok_or(WgpuPresentError::NullHandle("wl_surface"))?;
        Ok(Self { display, surface })
    }
}

/// Pixel buffer formats accepted by [`WgpuSurface::present_pixels`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WgpuPixelFormat {
    /// Premultiplied `[B, G, R, A]` little-endian (`ZAKO_PIXEL_PREMUL_BGRA8`).
    PremulBgra8,
    /// Premultiplied `[R, G, B, A]` (`ZAKO_PIXEL_PREMUL_RGBA8`).
    PremulRgba8,
    /// Straight-alpha `[R, G, B, A]` (`ZAKO_PIXEL_STRAIGHT_RGBA8`).
    StraightRgba8,
}

/// Initial configuration for creating a [`WgpuSurface`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WgpuSurfaceConfig {
    /// Logical surface width (DIPs; physical pixels when `scale_numerator == 120`).
    pub width: u32,
    /// Logical surface height (DIPs; physical pixels when `scale_numerator == 120`).
    pub height: u32,
    /// `wp_fractional_scale_v1` numerator in 1/120ths (`120` = 1.0x, `150` = 1.25x,
    /// `180` = 1.5x). A value of `0` falls back to `120` (1.0x).
    pub scale_numerator: u32,
    /// Request transparent compositor alpha blending (`PreMultiplied` preferred).
    pub transparent: bool,
    /// Prefer FIFO vsync (`true`) or low-latency Mailbox/Immediate (`false`).
    pub fifo_vsync: bool,
}

impl Default for WgpuSurfaceConfig {
    fn default() -> Self {
        Self {
            width: 1,
            height: 1,
            scale_numerator: 120,
            transparent: true,
            fifo_vsync: true,
        }
    }
}

/// Errors produced by the `wgpu` Wayland presentation surface.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WgpuPresentError {
    NullHandle(&'static str),
    InvalidDimensions { width: u32, height: u32 },
    InvalidPixelBuffer {
        expected_min: usize,
        actual: usize,
        stride: u32,
    },
    CreateSurface(String),
    NoAdapter(String),
    RequestDevice(String),
    UnsupportedSurface(String),
    SurfaceAcquire(String),
}

impl fmt::Display for WgpuPresentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NullHandle(name) => write!(f, "null native Wayland handle: {name}"),
            Self::InvalidDimensions { width, height } => {
                write!(f, "invalid surface dimensions: {width}x{height}")
            }
            Self::InvalidPixelBuffer {
                expected_min,
                actual,
                stride,
            } => write!(
                f,
                "invalid pixel buffer (stride={stride}, actual={actual}, expected_min={expected_min})"
            ),
            Self::CreateSurface(msg) => write!(f, "wgpu surface creation failed: {msg}"),
            Self::NoAdapter(msg) => write!(f, "no compatible wgpu GPU adapter: {msg}"),
            Self::RequestDevice(msg) => write!(f, "wgpu device request failed: {msg}"),
            Self::UnsupportedSurface(msg) => write!(f, "unsupported wgpu surface capability: {msg}"),
            Self::SurfaceAcquire(msg) => write!(f, "wgpu surface frame acquire failed: {msg}"),
        }
    }
}

impl std::error::Error for WgpuPresentError {}

/// Zero-dependency single-thread synchronous executor for wgpu async init futures.
///
/// Uses a local `(Mutex<bool>, Condvar)` instead of `thread::park()` so pending
/// or concurrent unpark tokens on the caller's thread can never interfere.
struct CondvarWaker {
    ready: Mutex<bool>,
    cv: Condvar,
}

impl Wake for CondvarWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        let mut ready = self.ready.lock().unwrap_or_else(|e| e.into_inner());
        *ready = true;
        self.cv.notify_one();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let signal = Arc::new(CondvarWaker {
        ready: Mutex::new(false),
        cv: Condvar::new(),
    });
    let waker = Waker::from(Arc::clone(&signal));
    let mut cx = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => {
                let mut ready = signal.ready.lock().unwrap_or_else(|e| e.into_inner());
                while !*ready {
                    ready = signal.cv.wait(ready).unwrap_or_else(|e| e.into_inner());
                }
                *ready = false;
            }
        }
    }
}

/// Select the preferred Wayland composite alpha mode.
///
/// When `transparent` is true, prioritizes `PreMultiplied` -> `PostMultiplied`
/// -> `Inherit` -> `Auto` -> first supported mode. When false, prioritizes
/// `Opaque` -> `Auto` -> first supported mode.
pub fn select_composite_alpha_mode(
    supported: &[wgpu::CompositeAlphaMode],
    transparent: bool,
) -> wgpu::CompositeAlphaMode {
    let priority: &[wgpu::CompositeAlphaMode] = if transparent {
        &[
            wgpu::CompositeAlphaMode::PreMultiplied,
            wgpu::CompositeAlphaMode::PostMultiplied,
            wgpu::CompositeAlphaMode::Inherit,
            wgpu::CompositeAlphaMode::Auto,
        ]
    } else {
        &[
            wgpu::CompositeAlphaMode::Opaque,
            wgpu::CompositeAlphaMode::Auto,
        ]
    };

    for candidate in priority {
        if supported.contains(candidate) {
            return *candidate;
        }
    }
    supported
        .first()
        .copied()
        .unwrap_or(wgpu::CompositeAlphaMode::Auto)
}

/// Select the preferred 8-bit swapchain texture format, prioritizing native
/// Wayland `Bgra8Unorm` for zero-swizzle `PremulBgra8` uploads.
pub fn select_surface_format(supported: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    const PRIORITY: &[wgpu::TextureFormat] = &[
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ];
    for candidate in PRIORITY {
        if supported.contains(candidate) {
            return Some(*candidate);
        }
    }
    supported.first().copied()
}

/// Select the preferred presentation mode given `fifo_vsync`.
pub fn select_present_mode(
    supported: &[wgpu::PresentMode],
    fifo_vsync: bool,
) -> wgpu::PresentMode {
    let priority: &[wgpu::PresentMode] = if fifo_vsync {
        &[wgpu::PresentMode::Fifo, wgpu::PresentMode::AutoVsync]
    } else {
        &[
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::FifoRelaxed,
            wgpu::PresentMode::AutoNoVsync,
            wgpu::PresentMode::Fifo,
        ]
    };
    for candidate in priority {
        if supported.contains(candidate) {
            return *candidate;
        }
    }
    supported
        .first()
        .copied()
        .unwrap_or(wgpu::PresentMode::Fifo)
}

/// Clamp physical surface dimensions into `[1, max_dim]`, rejecting zero inputs.
pub fn clamp_physical_dimensions(
    width: u32,
    height: u32,
    max_dim: u32,
) -> Result<(u32, u32), WgpuPresentError> {
    if width == 0 || height == 0 {
        return Err(WgpuPresentError::InvalidDimensions { width, height });
    }
    let limit = max_dim.max(1);
    Ok((width.clamp(1, limit), height.clamp(1, limit)))
}

/// Convert logical `(logical_w, logical_h)` and a `wp_fractional_scale_v1`
/// `scale_numerator` (1/120ths) into physical buffer pixels clamped to
/// `[1, max_dim]`, reusing [`zako_core::geometry::physical_size`].
pub fn compute_physical_dimensions(
    logical_w: u32,
    logical_h: u32,
    scale_numerator: u32,
    max_dim: u32,
) -> Result<(u32, u32), WgpuPresentError> {
    if logical_w == 0 || logical_h == 0 {
        return Err(WgpuPresentError::InvalidDimensions {
            width: logical_w,
            height: logical_h,
        });
    }
    let scale = fractional_scale_from_wp(scale_numerator).unwrap_or(1.0);
    let (pw, ph) = physical_size(logical_w, logical_h, scale);
    clamp_physical_dimensions(pw.max(1), ph.max(1), max_dim)
}

/// Return `true` when a [`wgpu::SurfaceError`] should trigger an automatic
/// `Surface::configure` + single retry.
pub fn should_reconfigure_on_surface_error(err: &wgpu::SurfaceError) -> bool {
    matches!(err, wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated)
}

/// Validate CPU pixel input and convert byte order / alpha representation to
/// match `(dst_format, alpha_mode)`.
///
/// When `alpha_mode` is [`wgpu::CompositeAlphaMode::PostMultiplied`], output
/// pixels are straight (unpremultiplied) alpha so the compositor does not
/// double-multiply RGB channels; otherwise output pixels are premultiplied.
pub fn prepare_pixels_for_texture<'a>(
    pixels: &'a [u8],
    stride: u32,
    width: u32,
    height: u32,
    src_format: WgpuPixelFormat,
    dst_format: wgpu::TextureFormat,
    alpha_mode: wgpu::CompositeAlphaMode,
) -> Result<(Cow<'a, [u8]>, u32), WgpuPresentError> {
    if width == 0 || height == 0 {
        return Err(WgpuPresentError::InvalidDimensions { width, height });
    }
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or(WgpuPresentError::InvalidDimensions { width, height })?;
    let stride_usize = stride as usize;
    if stride_usize < row_bytes {
        return Err(WgpuPresentError::InvalidPixelBuffer {
            expected_min: row_bytes,
            actual: pixels.len(),
            stride,
        });
    }
    let required = stride_usize
        .checked_mul(height as usize)
        .ok_or(WgpuPresentError::InvalidPixelBuffer {
            expected_min: usize::MAX,
            actual: pixels.len(),
            stride,
        })?;
    if pixels.len() < required {
        return Err(WgpuPresentError::InvalidPixelBuffer {
            expected_min: required,
            actual: pixels.len(),
            stride,
        });
    }

    let dst_is_bgra = match dst_format {
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => true,
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => false,
        other => {
            return Err(WgpuPresentError::UnsupportedSurface(format!(
                "unsupported swapchain format for CPU pixel upload: {other:?}"
            )));
        }
    };

    let dst_is_straight = matches!(alpha_mode, wgpu::CompositeAlphaMode::PostMultiplied);

    if dst_is_straight {
        match (dst_is_bgra, src_format) {
            (false, WgpuPixelFormat::StraightRgba8) => {
                Ok((Cow::Borrowed(&pixels[..required]), stride))
            }
            (true, WgpuPixelFormat::StraightRgba8) => {
                // R <-> B channel swap preserves straight alpha in channel 3.
                let mut out = vec![0u8; row_bytes * (height as usize)];
                for y in 0..(height as usize) {
                    let src_row = &pixels[y * stride_usize..y * stride_usize + row_bytes];
                    let dst_row = &mut out[y * row_bytes..(y + 1) * row_bytes];
                    rgba_premul_to_shm_argb8888(src_row, dst_row);
                }
                Ok((Cow::Owned(out), row_bytes as u32))
            }
            (false, WgpuPixelFormat::PremulRgba8) | (true, WgpuPixelFormat::PremulBgra8) => {
                // Unpremultiplying channels [0, 1, 2] by channel 3 is channel-order agnostic.
                let mut out = vec![0u8; row_bytes * (height as usize)];
                for y in 0..(height as usize) {
                    let src_row = &pixels[y * stride_usize..y * stride_usize + row_bytes];
                    let dst_row = &mut out[y * row_bytes..(y + 1) * row_bytes];
                    rgba_premul_to_straight(src_row, dst_row);
                }
                Ok((Cow::Owned(out), row_bytes as u32))
            }
            (true, WgpuPixelFormat::PremulRgba8) | (false, WgpuPixelFormat::PremulBgra8) => {
                let mut out = vec![0u8; row_bytes * (height as usize)];
                for y in 0..(height as usize) {
                    let src_row = &pixels[y * stride_usize..y * stride_usize + row_bytes];
                    let dst_row = &mut out[y * row_bytes..(y + 1) * row_bytes];
                    rgba_premul_to_straight(src_row, dst_row);
                    for px in dst_row.as_chunks_mut::<4>().0 {
                        px.swap(0, 2);
                    }
                }
                Ok((Cow::Owned(out), row_bytes as u32))
            }
        }
    } else {
        match (dst_is_bgra, src_format) {
            (true, WgpuPixelFormat::PremulBgra8) | (false, WgpuPixelFormat::PremulRgba8) => {
                Ok((Cow::Borrowed(&pixels[..required]), stride))
            }
            (true, WgpuPixelFormat::PremulRgba8) | (false, WgpuPixelFormat::PremulBgra8) => {
                // R <-> B channel swap is involutive.
                let mut out = vec![0u8; row_bytes * (height as usize)];
                for y in 0..(height as usize) {
                    let src_row = &pixels[y * stride_usize..y * stride_usize + row_bytes];
                    let dst_row = &mut out[y * row_bytes..(y + 1) * row_bytes];
                    rgba_premul_to_shm_argb8888(src_row, dst_row);
                }
                Ok((Cow::Owned(out), row_bytes as u32))
            }
            (true, WgpuPixelFormat::StraightRgba8) => {
                let mut out = vec![0u8; row_bytes * (height as usize)];
                for y in 0..(height as usize) {
                    let src_row = &pixels[y * stride_usize..y * stride_usize + row_bytes];
                    let dst_row = &mut out[y * row_bytes..(y + 1) * row_bytes];
                    rgba_straight_to_shm_argb8888(src_row, dst_row);
                }
                Ok((Cow::Owned(out), row_bytes as u32))
            }
            (false, WgpuPixelFormat::StraightRgba8) => {
                let mut out = vec![0u8; row_bytes * (height as usize)];
                for y in 0..(height as usize) {
                    let src_row = &pixels[y * stride_usize..y * stride_usize + row_bytes];
                    let dst_row = &mut out[y * row_bytes..(y + 1) * row_bytes];
                    rgba_straight_to_premul(src_row, dst_row);
                }
                Ok((Cow::Owned(out), row_bytes as u32))
            }
        }
    }
}

/// Transparent-capable Wayland GPU presentation surface backed by `wgpu`.
///
/// Field declaration order ensures `surface` drops strictly before `queue`,
/// `device`, `adapter`, and `instance`.
pub struct WgpuSurface {
    surface: wgpu::Surface<'static>,
    queue: wgpu::Queue,
    device: wgpu::Device,
    _adapter: wgpu::Adapter,
    _instance: wgpu::Instance,
    config: wgpu::SurfaceConfiguration,
    max_texture_dimension_2d: u32,
    supports_copy_dst: bool,
}

impl WgpuSurface {
    /// Create and configure a `wgpu` surface bound to native Wayland handles.
    ///
    /// # Safety
    /// - `handles.display` must be a valid `wl_display*` pointer.
    /// - `handles.surface` must be a valid `wl_surface*` pointer belonging to `handles.display`.
    /// - The returned [`WgpuSurface`] **must be dropped strictly before** either
    ///   `wl_surface` or `wl_display` is destroyed (for example before
    ///   `zako_window_hide`, `zako_window_destroy`, or `zako_app_destroy`).
    pub unsafe fn new(
        handles: WaylandRawHandles,
        cfg: WgpuSurfaceConfig,
    ) -> Result<Self, WgpuPresentError> {
        if cfg.width == 0 || cfg.height == 0 {
            return Err(WgpuPresentError::InvalidDimensions {
                width: cfg.width,
                height: cfg.height,
            });
        }

        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
            ..Default::default()
        });

        let raw_display_handle =
            RawDisplayHandle::Wayland(WaylandDisplayHandle::new(handles.display));
        let raw_window_handle =
            RawWindowHandle::Wayland(WaylandWindowHandle::new(handles.surface));

        // Safety: Caller guarantees `wl_display` and `wl_surface` remain valid
        // until after this `WgpuSurface` is dropped.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle,
                raw_window_handle,
            })
        }
        .map_err(|err| WgpuPresentError::CreateSurface(err.to_string()))?;

        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .map_err(|err| WgpuPresentError::NoAdapter(err.to_string()))?;

        let adapter_limits = adapter.limits();
        let required_limits =
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter_limits);

        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("zakochan-wgpu-device"),
            required_features: wgpu::Features::empty(),
            required_limits,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|err| WgpuPresentError::RequestDevice(err.to_string()))?;

        let caps = surface.get_capabilities(&adapter);
        let format = select_surface_format(&caps.formats).ok_or_else(|| {
            WgpuPresentError::UnsupportedSurface("adapter reported zero surface formats".into())
        })?;
        let alpha_mode = select_composite_alpha_mode(&caps.alpha_modes, cfg.transparent);
        let present_mode = select_present_mode(&caps.present_modes, cfg.fifo_vsync);

        let max_texture_dimension_2d = device.limits().max_texture_dimension_2d.max(1);
        let (phys_w, phys_h) = compute_physical_dimensions(
            cfg.width,
            cfg.height,
            cfg.scale_numerator,
            max_texture_dimension_2d,
        )?;

        let supports_copy_dst = caps.usages.contains(wgpu::TextureUsages::COPY_DST);
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if supports_copy_dst {
            usage |= wgpu::TextureUsages::COPY_DST;
        }

        let config = wgpu::SurfaceConfiguration {
            usage,
            format,
            width: phys_w,
            height: phys_h,
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: Vec::new(),
        };
        surface.configure(&device, &config);

        Ok(Self {
            surface,
            queue,
            device,
            _adapter: adapter,
            _instance: instance,
            config,
            max_texture_dimension_2d,
            supports_copy_dst,
        })
    }

    /// Resize the swapchain from logical DIP dimensions and a
    /// `wp_fractional_scale_v1` numerator (1/120ths, e.g. 150 = 125%, 180 = 150%).
    pub fn resize_logical(
        &mut self,
        logical_w: u32,
        logical_h: u32,
        scale_numerator: u32,
    ) -> Result<(u32, u32), WgpuPresentError> {
        let (pw, ph) = compute_physical_dimensions(
            logical_w,
            logical_h,
            scale_numerator,
            self.max_texture_dimension_2d,
        )?;
        self.resize_physical(pw, ph)
    }

    /// Resize the swapchain in physical buffer pixels, clamped to
    /// `[1, max_texture_dimension_2d]`.
    pub fn resize_physical(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<(u32, u32), WgpuPresentError> {
        let (pw, ph) = clamp_physical_dimensions(width, height, self.max_texture_dimension_2d)?;
        if self.config.width != pw || self.config.height != ph {
            self.config.width = pw;
            self.config.height = ph;
            self.reconfigure();
        }
        Ok((pw, ph))
    }

    /// Re-apply the current [`wgpu::SurfaceConfiguration`] to recover from
    /// `Lost` or `Outdated` swapchain errors.
    pub fn reconfigure(&self) {
        self.surface.configure(&self.device, &self.config);
    }

    /// Acquire the next swapchain frame, automatically reconfiguring and
    /// retrying once upon `SurfaceError::Lost` or `SurfaceError::Outdated`.
    pub fn acquire_frame(&mut self) -> Result<wgpu::SurfaceTexture, WgpuPresentError> {
        match self.surface.get_current_texture() {
            Ok(frame) => Ok(frame),
            Err(err) if should_reconfigure_on_surface_error(&err) => {
                self.reconfigure();
                self.surface
                    .get_current_texture()
                    .map_err(|retry_err| WgpuPresentError::SurfaceAcquire(retry_err.to_string()))
            }
            Err(err) => Err(WgpuPresentError::SurfaceAcquire(err.to_string())),
        }
    }

    /// Upload a CPU pixel frame (`PremulBgra8`, `PremulRgba8`, or `StraightRgba8`)
    /// to the swapchain texture and present it.
    ///
    /// Requires the swapchain surface to advertise `wgpu::TextureUsages::COPY_DST`.
    /// On pure GLES surfaces that do not support `COPY_DST`, this method returns
    /// [`WgpuPresentError::UnsupportedSurface`]; Rust hosts should render directly
    /// using [`Self::device`], [`Self::queue`], and [`Self::surface`] with a render pass.
    pub fn present_pixels(
        &mut self,
        pixels: &[u8],
        stride: u32,
        format: WgpuPixelFormat,
        width: u32,
        height: u32,
    ) -> Result<(), WgpuPresentError> {
        if !self.supports_copy_dst {
            return Err(WgpuPresentError::UnsupportedSurface(
                "surface does not support COPY_DST texture uploads".into(),
            ));
        }

        // Validate the declared source geometry first, then crop to the clamped
        // swapchain extent before converting pixels.
        let (copy_w, copy_h) =
            clamp_physical_dimensions(width, height, self.max_texture_dimension_2d)?;
        let full_row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or(WgpuPresentError::InvalidDimensions { width, height })?;
        if (stride as usize) < full_row_bytes {
            return Err(WgpuPresentError::InvalidPixelBuffer {
                expected_min: full_row_bytes,
                actual: pixels.len(),
                stride,
            });
        }
        let full_required = (stride as usize)
            .checked_mul(height as usize)
            .ok_or(WgpuPresentError::InvalidPixelBuffer {
                expected_min: usize::MAX,
                actual: pixels.len(),
                stride,
            })?;
        if pixels.len() < full_required {
            return Err(WgpuPresentError::InvalidPixelBuffer {
                expected_min: full_required,
                actual: pixels.len(),
                stride,
            });
        }

        let (upload_bytes, bytes_per_row) = prepare_pixels_for_texture(
            pixels,
            stride,
            copy_w,
            copy_h,
            format,
            self.config.format,
            self.config.alpha_mode,
        )?;

        self.resize_physical(copy_w, copy_h)?;

        let frame = self.acquire_frame()?;
        let suboptimal = frame.suboptimal;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &frame.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &upload_bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(copy_h),
            },
            wgpu::Extent3d {
                width: copy_w,
                height: copy_h,
                depth_or_array_layers: 1,
            },
        );
        // Flush pending staging writes and transition the swapchain image to PRESENT.
        self.queue.submit(std::iter::empty());
        frame.present();
        if suboptimal {
            self.reconfigure();
        }
        Ok(())
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn surface(&self) -> &wgpu::Surface<'static> {
        &self.surface
    }

    pub fn config(&self) -> &wgpu::SurfaceConfiguration {
        &self.config
    }

    pub fn alpha_mode(&self) -> wgpu::CompositeAlphaMode {
        self.config.alpha_mode
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn present_mode(&self) -> wgpu::PresentMode {
        self.config.present_mode
    }

    pub fn physical_size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn max_texture_dimension_2d(&self) -> u32 {
        self.max_texture_dimension_2d
    }
}

#[cfg(test)]
#[path = "wgpu_surface_tests.rs"]
mod tests;
