//! Per-window Wayland surface state: `wp_viewporter`, `wp_fractional_scale_v1`,
//! multi-buffer `wl_shm` incremental damage presentation, and frame callbacks.

use smithay_client_toolkit::shm::{
    Shm,
    slot::{Buffer, SlotPool},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{wl_shm, wl_surface},
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::WpFractionalScaleV1,
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use zako_core::{Rect, geometry::effective_scale};
use zako_present::pixel::{
    blit_premul_bgra_to_shm_argb8888_rect, blit_rgba_premul_to_shm_argb8888_rect,
    blit_rgba_straight_to_shm_argb8888_rect,
};

use crate::{NativeHandles, PixelFormat, SurfaceMetrics, WaylandError, state::WaylandState};

const MAX_ACCUMULATED_DIRTY_RECTS: usize = 32;
const MIN_POOL_BYTES: usize = 256 * 1024;
const MAX_SLOTS: usize = 4;

/// Per-slot incremental damage tracking state (protocol-independent for unit testing).
#[derive(Debug, Default)]
struct SlotSyncMeta {
    needs_full_copy: bool,
    dirty_rects: Vec<Rect>,
}

/// Blit plan produced by [`plan_and_advance_slots`] for one frame presentation.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BlitPlan {
    Full,
    Partial(Vec<Rect>),
}

fn is_full_damage_rects(resized: bool, damage: &[Rect], width_i32: i32, height_i32: i32) -> bool {
    resized
        || damage.is_empty()
        || damage.iter().any(|r| {
            !r.is_empty()
                && r.x <= 0
                && r.y <= 0
                && r.right() >= width_i32
                && r.bottom() >= height_i32
        })
}

/// Compute which rectangles must be blitted into `slots[slot_idx]` and update
/// synchronization metadata on `slots[slot_idx]` and all sibling slots.
fn plan_and_advance_slots(
    slots: &mut [SlotSyncMeta],
    slot_idx: usize,
    is_full_damage: bool,
    damage: &[Rect],
) -> BlitPlan {
    let slot = &slots[slot_idx];
    let copy_full = is_full_damage
        || slot.needs_full_copy
        || slot.dirty_rects.len().saturating_add(damage.len()) > MAX_ACCUMULATED_DIRTY_RECTS;

    let plan = if copy_full {
        BlitPlan::Full
    } else {
        let mut rects = Vec::with_capacity(slot.dirty_rects.len() + damage.len());
        rects.extend_from_slice(&slot.dirty_rects);
        rects.extend_from_slice(damage);
        BlitPlan::Partial(rects)
    };

    for (i, s) in slots.iter_mut().enumerate() {
        if i == slot_idx {
            s.needs_full_copy = false;
            s.dirty_rects.clear();
        } else if is_full_damage
            || s.needs_full_copy
            || s.dirty_rects.len().saturating_add(damage.len()) > MAX_ACCUMULATED_DIRTY_RECTS
        {
            s.needs_full_copy = true;
            s.dirty_rects.clear();
        } else {
            s.dirty_rects.extend_from_slice(damage);
        }
    }

    plan
}

/// A retained `wl_shm` buffer slot with incremental sync tracking so multi-buffering
/// never exposes stale pixels when only partial damage rectangles are updated.
struct BufferSlot {
    buffer: Buffer,
    sync: SlotSyncMeta,
}

/// Frame staged when `present_damage` arrives before the initial Wayland `configure`
/// (or while the surface is unmapped), flushed once the surface is configured.
pub struct PendingFrame {
    pub pixels: Vec<u8>,
    pub stride: u32,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub damage: Vec<Rect>,
}

/// Wayland surface presentation state owned by each [`crate::window::ManagedWindow`].
pub struct ShmSurfaceState {
    /// Must remain the first field so `wl_egl_window` is dropped strictly before
    /// any protocol object or parent `wl_surface`.
    #[cfg(feature = "egl")]
    pub egl_window: Option<zako_present::egl_window::WaylandEglWindow>,
    pub viewport: Option<WpViewport>,
    pub fractional_scale_obj: Option<WpFractionalScaleV1>,
    pub pool: Option<SlotPool>,
    slots: Vec<BufferSlot>,
    slot_dims: (u32, u32),
    pub integer_scale: i32,
    pub fractional_scale: Option<f64>,
    pub last_reported_scale: f64,
    pub logical_width: u32,
    pub logical_height: u32,
    pub refresh_hz: f64,
    pub configured: bool,
    pub has_attached_buffer: bool,
    pub external_gpu_active: bool,
    pub frame_pending: bool,
    pub frame_request_pending: bool,
    pub occluded: bool,
    pub pending_frame: Option<PendingFrame>,
}

impl ShmSurfaceState {
    pub fn new(logical_width: u32, logical_height: u32, initial_scale: Option<f64>, refresh_hz: f64) -> Self {
        let initial_eff = initial_scale.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
        Self {
            #[cfg(feature = "egl")]
            egl_window: None,
            viewport: None,
            fractional_scale_obj: None,
            pool: None,
            slots: Vec::new(),
            slot_dims: (0, 0),
            integer_scale: 1,
            fractional_scale: initial_scale,
            last_reported_scale: initial_eff,
            logical_width: logical_width.max(1),
            logical_height: logical_height.max(1),
            refresh_hz: if refresh_hz > 0.0 { refresh_hz } else { 60.0 },
            configured: false,
            has_attached_buffer: false,
            external_gpu_active: false,
            frame_pending: false,
            frame_request_pending: false,
            occluded: true,
            pending_frame: None,
        }
    }

    /// Attach `WpViewport`, `WpFractionalScaleV1`, and a fresh `SlotPool` to a newly
    /// created `wl_surface`. Allocates the `SlotPool` before binding protocol objects
    /// so failure leaves zero leaked protocol objects on `wl_surface`.
    #[allow(clippy::too_many_arguments)]
    pub fn attach_protocols(
        &mut self,
        window_id: u64,
        wl_surface: &wl_surface::WlSurface,
        shm: &Shm,
        viewporter: Option<&WpViewporter>,
        fractional_scale_mgr: Option<&WpFractionalScaleManagerV1>,
        qh: &QueueHandle<WaylandState>,
    ) -> Result<(), WaylandError> {
        self.detach_protocols();

        // Reserve space for >= 3 frames so double/triple buffering avoids immediate remaps.
        let est_scale = effective_scale(
            self.integer_scale,
            self.fractional_scale,
            viewporter.is_some(),
        );
        let est_w = (self.logical_width.max(1) as f64 * est_scale).ceil() as usize;
        let est_h = (self.logical_height.max(1) as f64 * est_scale).ceil() as usize;
        let init_bytes = est_w
            .saturating_mul(est_h)
            .saturating_mul(4)
            .saturating_mul(3)
            .max(MIN_POOL_BYTES);
        let pool = SlotPool::new(init_bytes, shm)
            .map_err(|err| WaylandError::Backend(format!("wl_shm SlotPool failed: {err}")))?;

        self.viewport = viewporter.map(|vp| vp.get_viewport(wl_surface, qh, ()));
        self.fractional_scale_obj = fractional_scale_mgr
            .map(|mgr| mgr.get_fractional_scale(wl_surface, qh, window_id));

        self.pool = Some(pool);
        self.slots.clear();
        self.slot_dims = (0, 0);
        self.configured = false;
        self.has_attached_buffer = false;
        self.frame_pending = false;
        self.frame_request_pending = false;
        self.last_reported_scale = self.effective_scale();
        Ok(())
    }

    /// Tear down protocol objects and SHM buffers when unmapping or remapping a window.
    /// Intentionally preserves `self.pending_frame`; callers clear it explicitly on
    /// `hide_window` / `destroy_window`.
    pub fn detach_protocols(&mut self) {
        #[cfg(feature = "egl")]
        {
            // Destroy wl_egl_window strictly before its parent wl_surface is dropped.
            self.egl_window = None;
        }
        self.slots.clear();
        self.slot_dims = (0, 0);
        self.pool = None;
        if let Some(fs) = self.fractional_scale_obj.take() {
            fs.destroy();
        }
        if let Some(vp) = self.viewport.take() {
            vp.destroy();
        }
        self.configured = false;
        self.has_attached_buffer = false;
        self.external_gpu_active = false;
        self.frame_pending = false;
        self.frame_request_pending = false;
    }

    /// Synchronize `wp_viewport` destination or integer `buffer_scale` on `wl_surface`
    /// so external GPU (`wgpu`/EGL) and SHM buffers match logical dimensions under HiDPI.
    pub fn sync_viewport_scale(&self, wl_surface: &wl_surface::WlSurface) {
        if let Some(vp) = &self.viewport {
            wl_surface.set_buffer_scale(1);
            vp.set_destination(
                self.logical_width.max(1) as i32,
                self.logical_height.max(1) as i32,
            );
        } else {
            wl_surface.set_buffer_scale(self.integer_scale.max(1));
        }
    }

    /// Returns `true` when `wl_surface.frame()` can be registered immediately.
    pub fn can_request_frame(&self) -> bool {
        self.configured && (self.has_attached_buffer || self.external_gpu_active)
    }

    pub fn clear_pending_frame(&mut self) {
        self.pending_frame = None;
    }

    pub fn has_free_slot(&self) -> bool {
        self.slots.len() < MAX_SLOTS
            || self
                .slots
                .iter()
                .any(|slot| !slot.buffer.slot().has_active_buffers())
    }

    pub fn effective_scale(&self) -> f64 {
        effective_scale(
            self.integer_scale,
            self.fractional_scale,
            self.viewport.is_some(),
        )
    }

    pub fn metrics(&self) -> SurfaceMetrics {
        SurfaceMetrics {
            logical_width: f64::from(self.logical_width),
            logical_height: f64::from(self.logical_height),
            scale: self.effective_scale(),
            refresh_hz: self.refresh_hz,
        }
    }

    pub fn native_handles(conn: &Connection, wl_surface: Option<&wl_surface::WlSurface>) -> NativeHandles {
        let display = conn.backend().display_ptr().cast();
        let surface = wl_surface
            .map_or(std::ptr::null_mut(), |s| s.id().as_ptr().cast());
        NativeHandles { display, surface }
    }

    /// Request a compositor frame callback if one is not already pending.
    /// Defers until initial `configure` and either first SHM buffer attach or
    /// external GPU (`wgpu`/EGL) activation so bufferless commits never stall.
    pub fn request_frame(
        &mut self,
        wl_surface: Option<&wl_surface::WlSurface>,
        qh: &QueueHandle<WaylandState>,
    ) {
        if self.frame_pending {
            return;
        }
        let Some(surface) = wl_surface else {
            return;
        };
        if !self.can_request_frame() {
            self.frame_request_pending = true;
            return;
        }
        surface.frame(qh, surface.clone());
        surface.commit();
        self.frame_pending = true;
        self.frame_request_pending = false;
    }

    /// Flush a deferred `request_frame` once the surface is ready to receive frame callbacks.
    pub fn flush_pending_frame_request(
        &mut self,
        wl_surface: &wl_surface::WlSurface,
        qh: &QueueHandle<WaylandState>,
    ) {
        if self.can_request_frame() && self.frame_request_pending && !self.frame_pending {
            wl_surface.frame(qh, wl_surface.clone());
            wl_surface.commit();
            self.frame_pending = true;
            self.frame_request_pending = false;
        }
    }

    /// Present a full or incrementally damaged frame into `wl_shm` and commit.
    ///
    /// If the surface is not yet configured (or unmapped), stages the frame and
    /// returns `Ok(())`; it will be flushed immediately on the next `configure`.
    #[allow(clippy::too_many_arguments)]
    pub fn present_damage(
        &mut self,
        wl_surface: Option<&wl_surface::WlSurface>,
        shm: &Shm,
        qh: &QueueHandle<WaylandState>,
        pixels: &[u8],
        stride: u32,
        width: u32,
        height: u32,
        format: PixelFormat,
        damage: &[Rect],
    ) -> Result<(), WaylandError> {
        let Some(surface) = wl_surface else {
            self.stage_pending_frame(pixels, stride, width, height, format, damage);
            return Ok(());
        };
        if !self.configured {
            self.stage_pending_frame(pixels, stride, width, height, format, damage);
            return Ok(());
        }

        self.present_now(surface, shm, qh, pixels, stride, width, height, format, damage)
    }

    /// Flush any staged frame once the surface is configured and a slot is available.
    pub fn flush_pending_frame(
        &mut self,
        wl_surface: &wl_surface::WlSurface,
        shm: &Shm,
        qh: &QueueHandle<WaylandState>,
    ) {
        let can_present = match &self.pending_frame {
            Some(f) => (f.width, f.height) != self.slot_dims || self.has_free_slot(),
            None => false,
        };
        if !self.configured || !can_present {
            return;
        }
        if let Some(frame) = self.pending_frame.take() {
            let _ = self.present_now(
                wl_surface,
                shm,
                qh,
                &frame.pixels,
                frame.stride,
                frame.width,
                frame.height,
                frame.format,
                &frame.damage,
            );
        }
    }

    fn stage_pending_frame(
        &mut self,
        pixels: &[u8],
        stride: u32,
        width: u32,
        height: u32,
        format: PixelFormat,
        damage: &[Rect],
    ) {
        let needed = (stride as usize).saturating_mul(height as usize);
        let slice = &pixels[..pixels.len().min(needed)];
        // When coalescing onto an already staged frame before configure, full copy
        // guarantees no stale pixels regardless of earlier partial damage.
        let staged_damage = if self.pending_frame.is_some() {
            Vec::new()
        } else {
            damage.to_vec()
        };
        self.pending_frame = Some(PendingFrame {
            pixels: slice.to_vec(),
            stride,
            width,
            height,
            format,
            damage: staged_damage,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn present_now(
        &mut self,
        wl_surface: &wl_surface::WlSurface,
        shm: &Shm,
        qh: &QueueHandle<WaylandState>,
        pixels: &[u8],
        stride: u32,
        width: u32,
        height: u32,
        format: PixelFormat,
        damage: &[Rect],
    ) -> Result<(), WaylandError> {
        if self.pool.is_none() {
            return Err(WaylandError::Backend("wl_shm pool not initialized".into()));
        }

        let dst_stride = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| WaylandError::InvalidArg("buffer stride overflow".into()))?;
        let dst_stride_i32 = i32::try_from(dst_stride)
            .map_err(|_| WaylandError::InvalidArg("buffer stride exceeds i32".into()))?;
        let width_i32 = i32::try_from(width)
            .map_err(|_| WaylandError::InvalidArg("buffer width exceeds i32".into()))?;
        let height_i32 = i32::try_from(height)
            .map_err(|_| WaylandError::InvalidArg("buffer height exceeds i32".into()))?;

        // Dimensions changed => discard stale slots and shrink oversized pool when idle.
        let resized = self.slot_dims != (width, height);
        if resized {
            let any_active = self
                .slots
                .iter()
                .any(|slot| slot.buffer.slot().has_active_buffers());
            self.slots.clear();
            self.slot_dims = (width, height);

            let needed_bytes = dst_stride
                .saturating_mul(height as usize)
                .saturating_mul(3)
                .max(MIN_POOL_BYTES);
            let should_shrink = !any_active
                && self
                    .pool
                    .as_ref()
                    .is_some_and(|p| should_shrink_pool(p.len(), needed_bytes));
            if should_shrink
                && let Ok(new_pool) = SlotPool::new(needed_bytes, shm)
            {
                self.pool = Some(new_pool);
            }
        }

        let full_rect = Rect::new(0, 0, width_i32, height_i32);
        let is_full_damage = is_full_damage_rects(resized, damage, width_i32, height_i32);

        // Pick an already released slot, cap at MAX_SLOTS (staging if all busy), or allocate.
        let slot_idx = if let Some(idx) = self
            .slots
            .iter()
            .position(|slot| !slot.buffer.slot().has_active_buffers())
        {
            idx
        } else if self.slots.len() >= MAX_SLOTS {
            self.stage_pending_frame(pixels, stride, width, height, format, damage);
            return Ok(());
        } else {
            let Some(pool) = self.pool.as_mut() else {
                return Err(WaylandError::Backend("wl_shm pool not initialized".into()));
            };
            let (buffer, _) = pool
                .create_buffer(width_i32, height_i32, dst_stride_i32, wl_shm::Format::Argb8888)
                .map_err(|err| WaylandError::Backend(format!("wl_shm create_buffer failed: {err}")))?;
            self.slots.push(BufferSlot {
                buffer,
                sync: SlotSyncMeta {
                    needs_full_copy: true,
                    dirty_rects: Vec::new(),
                },
            });
            self.slots.len() - 1
        };

        let Some(pool) = self.pool.as_mut() else {
            return Err(WaylandError::Backend("wl_shm pool not initialized".into()));
        };

        let mut metas: Vec<SlotSyncMeta> = self
            .slots
            .iter_mut()
            .map(|s| std::mem::take(&mut s.sync))
            .collect();
        let plan = plan_and_advance_slots(&mut metas, slot_idx, is_full_damage, damage);
        for (slot, meta) in self.slots.iter_mut().zip(metas) {
            slot.sync = meta;
        }

        let canvas = self.slots[slot_idx]
            .buffer
            .canvas(pool)
            .ok_or_else(|| WaylandError::Backend("wl_shm slot unexpectedly busy".into()))?;

        let src_stride = stride as usize;
        match plan {
            BlitPlan::Full => {
                blit_rect(format, pixels, src_stride, canvas, dst_stride, width, height, full_rect);
            }
            BlitPlan::Partial(rects) => {
                for rect in rects {
                    blit_rect(format, pixels, src_stride, canvas, dst_stride, width, height, rect);
                }
            }
        }

        if let Some(vp) = &self.viewport {
            wl_surface.set_buffer_scale(1);
            vp.set_destination(self.logical_width.max(1) as i32, self.logical_height.max(1) as i32);
        } else {
            let scale = self.integer_scale.max(1);
            let scale_u32 = scale as u32;
            if width.is_multiple_of(scale_u32) && height.is_multiple_of(scale_u32) {
                wl_surface.set_buffer_scale(scale);
            } else {
                wl_surface.set_buffer_scale(1);
            }
        }

        self.slots[slot_idx]
            .buffer
            .attach_to(wl_surface)
            .map_err(|err| WaylandError::Backend(format!("wl_buffer attach failed: {err}")))?;

        if wl_surface.version() < 4 {
            wl_surface.damage(0, 0, i32::MAX, i32::MAX);
        } else if is_full_damage {
            wl_surface.damage_buffer(0, 0, width_i32, height_i32);
        } else {
            let mut any_damaged = false;
            for r in damage {
                if let Some((x, y, w, h)) = clip_damage_rect(*r, width_i32, height_i32) {
                    wl_surface.damage_buffer(x, y, w, h);
                    any_damaged = true;
                }
            }
            if !any_damaged {
                wl_surface.damage_buffer(0, 0, width_i32, height_i32);
            }
        }

        // Coalesce any deferred frame request into the same commit as the buffer attach.
        if self.frame_request_pending && !self.frame_pending {
            wl_surface.frame(qh, wl_surface.clone());
            self.frame_pending = true;
            self.frame_request_pending = false;
        }

        wl_surface.commit();
        self.has_attached_buffer = true;
        Ok(())
    }
}

fn should_shrink_pool(current_bytes: usize, needed_bytes: usize) -> bool {
    current_bytes > needed_bytes.saturating_mul(4)
}

#[allow(clippy::too_many_arguments)]
fn blit_rect(
    format: PixelFormat,
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    width: u32,
    height: u32,
    rect: Rect,
) {
    match format {
        PixelFormat::PremulBgra8 => {
            blit_premul_bgra_to_shm_argb8888_rect(src, src_stride, dst, dst_stride, width, height, rect);
        }
        PixelFormat::PremulRgba8 => {
            blit_rgba_premul_to_shm_argb8888_rect(src, src_stride, dst, dst_stride, width, height, rect);
        }
        PixelFormat::StraightRgba8 => {
            blit_rgba_straight_to_shm_argb8888_rect(src, src_stride, dst, dst_stride, width, height, rect);
        }
    }
}

fn clip_damage_rect(r: Rect, max_w: i32, max_h: i32) -> Option<(i32, i32, i32, i32)> {
    if r.is_empty() || max_w <= 0 || max_h <= 0 {
        return None;
    }
    let x0 = r.x.clamp(0, max_w);
    let y0 = r.y.clamp(0, max_h);
    let x1 = (i64::from(r.x) + i64::from(r.width)).clamp(i64::from(x0), i64::from(max_w)) as i32;
    let y1 = (i64::from(r.y) + i64::from(r.height)).clamp(i64::from(y0), i64::from(max_h)) as i32;
    let w = x1 - x0;
    let h = y1 - y0;
    (w > 0 && h > 0).then_some((x0, y0, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_plan(
        plan: &BlitPlan,
        src: &[u8],
        src_stride: usize,
        dst: &mut [u8],
        width: u32,
        height: u32,
    ) {
        let dst_stride = (width as usize) * 4;
        let full = Rect::new(0, 0, width as i32, height as i32);
        match plan {
            BlitPlan::Full => blit_rect(
                PixelFormat::PremulBgra8,
                src,
                src_stride,
                dst,
                dst_stride,
                width,
                height,
                full,
            ),
            BlitPlan::Partial(rects) => {
                for &r in rects {
                    blit_rect(
                        PixelFormat::PremulBgra8,
                        src,
                        src_stride,
                        dst,
                        dst_stride,
                        width,
                        height,
                        r,
                    );
                }
            }
        }
    }

    fn set_px(buf: &mut [u8], stride: usize, x: usize, y: usize, bgra: [u8; 4]) {
        let off = y * stride + x * 4;
        buf[off..off + 4].copy_from_slice(&bgra);
    }

    fn tight_copy(src: &[u8], src_stride: usize, w: usize, h: usize) -> Vec<u8> {
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            out[y * w * 4..(y + 1) * w * 4]
                .copy_from_slice(&src[y * src_stride..y * src_stride + w * 4]);
        }
        out
    }

    #[test]
    fn multi_slot_damage_sync_handles_slot_switch_custom_stride_and_resize() {
        // 4x4 framebuffer with padded source stride = 24 (> 4*4 = 16).
        let (w, h, src_stride) = (4u32, 4u32, 24usize);
        let mut fb = vec![0x10u8; src_stride * (h as usize)];
        let mut slots = vec![
            SlotSyncMeta { needs_full_copy: true, dirty_rects: Vec::new() },
            SlotSyncMeta { needs_full_copy: true, dirty_rects: Vec::new() },
        ];
        let mut bufs = vec![vec![0xFFu8; (w * h * 4) as usize]; 2];

        // Frame 1: full present into slot 0.
        let p1 = plan_and_advance_slots(&mut slots, 0, true, &[]);
        assert_eq!(p1, BlitPlan::Full);
        apply_plan(&p1, &fb, src_stride, &mut bufs[0], w, h);
        assert_eq!(bufs[0], tight_copy(&fb, src_stride, 4, 4));

        // Frame 2: partial damage at (1, 1) while slot 0 is busy -> slot 1 does full copy.
        set_px(&mut fb, src_stride, 1, 1, [1, 2, 3, 255]);
        let r1 = Rect::new(1, 1, 1, 1);
        let p2 = plan_and_advance_slots(&mut slots, 1, false, &[r1]);
        assert_eq!(p2, BlitPlan::Full);
        apply_plan(&p2, &fb, src_stride, &mut bufs[1], w, h);
        assert_eq!(bufs[1], tight_copy(&fb, src_stride, 4, 4));
        assert_eq!(slots[0].dirty_rects, vec![r1]);

        // Frame 3: partial damage at (3, 2) back on released slot 0 -> must copy r1 + r2!
        set_px(&mut fb, src_stride, 3, 2, [4, 5, 6, 255]);
        let r2 = Rect::new(3, 2, 1, 1);
        let p3 = plan_and_advance_slots(&mut slots, 0, false, &[r2]);
        assert_eq!(p3, BlitPlan::Partial(vec![r1, r2]));
        apply_plan(&p3, &fb, src_stride, &mut bufs[0], w, h);
        assert_eq!(bufs[0], tight_copy(&fb, src_stride, 4, 4));
        assert_eq!(slots[1].dirty_rects, vec![r2]);

        // Frame 4: negative / out-of-bounds / empty damage rects never panic and stay consistent.
        let weird = [
            Rect::new(-5, -5, 2, 2),
            Rect::new(100, 100, 10, 10),
            Rect::new(0, 0, 0, 4),
            Rect::new(-1, 0, 2, 2),
        ];
        set_px(&mut fb, src_stride, 0, 0, [9, 8, 7, 255]);
        let p4 = plan_and_advance_slots(&mut slots, 1, false, &weird);
        apply_plan(&p4, &fb, src_stride, &mut bufs[1], w, h);
        assert_eq!(bufs[1], tight_copy(&fb, src_stride, 4, 4));

        // Frame 5: > MAX_ACCUMULATED_DIRTY_RECTS on sibling degrades cleanly to Full copy.
        for i in 0..=MAX_ACCUMULATED_DIRTY_RECTS {
            let r = Rect::new((i % 4) as i32, ((i / 4) % 4) as i32, 1, 1);
            let _ = plan_and_advance_slots(&mut slots, 0, false, &[r]);
        }
        assert!(slots[1].needs_full_copy);
        assert!(slots[1].dirty_rects.is_empty());
        assert_eq!(plan_and_advance_slots(&mut slots, 1, false, &[r1]), BlitPlan::Full);
    }

    #[test]
    fn full_damage_and_clip_rect_edge_cases() {
        assert!(is_full_damage_rects(true, &[Rect::new(0, 0, 1, 1)], 100, 100));
        assert!(is_full_damage_rects(false, &[], 100, 100));
        assert!(is_full_damage_rects(false, &[Rect::new(-10, -10, 200, 200)], 100, 100));
        assert!(!is_full_damage_rects(false, &[Rect::new(0, 0, 0, 0)], 100, 100));
        assert!(!is_full_damage_rects(false, &[Rect::new(-10, -10, 5, 5)], 100, 100));

        assert_eq!(clip_damage_rect(Rect::new(-5, -5, 10, 10), 100, 100), Some((0, 0, 5, 5)));
        assert_eq!(clip_damage_rect(Rect::new(90, 95, 50, 50), 100, 100), Some((90, 95, 10, 5)));
        assert_eq!(clip_damage_rect(Rect::new(-50, -50, 10, 10), 100, 100), None);
        assert_eq!(clip_damage_rect(Rect::new(100, 0, 10, 10), 100, 100), None);
        assert_eq!(clip_damage_rect(Rect::new(0, 0, -4, 10), 100, 100), None);
        assert_eq!(clip_damage_rect(Rect::new(10, 10, i32::MAX, i32::MAX), 100, 100), Some((10, 10, 90, 90)));
    }

    #[test]
    fn detach_protocols_preserves_pending_frame_and_resets_buffer_state() {
        let mut surf = ShmSurfaceState::new(100, 80, Some(1.0), 60.0);
        assert!(!surf.can_request_frame());
        surf.configured = true;
        assert!(!surf.can_request_frame());
        surf.external_gpu_active = true;
        assert!(surf.can_request_frame());
        surf.has_attached_buffer = true;
        surf.frame_pending = true;
        surf.frame_request_pending = true;
        surf.stage_pending_frame(&[1, 2, 3, 4], 4, 1, 1, PixelFormat::PremulBgra8, &[]);
        assert!(surf.pending_frame.is_some());

        surf.detach_protocols();
        assert!(!surf.configured);
        assert!(!surf.has_attached_buffer);
        assert!(!surf.external_gpu_active);
        assert!(!surf.can_request_frame());
        assert!(!surf.frame_pending);
        assert!(!surf.frame_request_pending);
        assert!(surf.pending_frame.is_some(), "detach_protocols must preserve staged pending_frame");

        surf.clear_pending_frame();
        assert!(surf.pending_frame.is_none());
    }

    #[test]
    fn pool_shrink_threshold_and_slot_cap() {
        assert_eq!(MAX_SLOTS, 4);
        assert!(!should_shrink_pool(1024 * 1024, 256 * 1024));
        assert!(should_shrink_pool(1024 * 1024 + 1, 256 * 1024));
    }
}
