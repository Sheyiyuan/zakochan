//! X11 MIT-SHM double-buffered incremental damage presentation with automatic
//! horizontal/vertical tiled `PutImage` fallback and RAII leak-free SysV SHM.

use std::ptr::NonNull;

use x11rb::connection::Connection;
use x11rb::protocol::shm::{self, ConnectionExt as _, Seg};
use x11rb::protocol::xproto::{ConnectionExt as _, Gcontext, ImageFormat, Window};
use zako_core::Rect;
use zako_desktop::{PixelFormat, RuntimeError, SurfaceMetrics};
use zako_present::pixel::{
    blit_premul_bgra_to_shm_argb8888_rect, blit_rgba_premul_to_shm_argb8888_rect,
    blit_rgba_straight_to_shm_argb8888_rect,
};

/// Core X11 `PutImage` fixed request header size in bytes.
const PUT_IMAGE_HEADER_BYTES: usize = 24;

/// Probe whether the X11 server supports the `MIT-SHM` extension.
pub fn probe_mit_shm<C: Connection>(conn: &C) -> bool {
    let has_ext = conn
        .extension_information(shm::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_some();
    if !has_ext {
        return false;
    }
    conn.shm_query_version()
        .ok()
        .and_then(|c| c.reply().ok())
        .is_some()
}

/// RAII cleanup guard ensuring SysV SHM segments always execute `IPC_RMID`
/// and `shmdt` across every error return or panic unwind path.
struct SysvShmGuard {
    shmid: libc::c_int,
    addr: Option<*mut libc::c_void>,
    rmid_done: bool,
    disarmed: bool,
}

impl SysvShmGuard {
    fn new(shmid: libc::c_int) -> Self {
        Self {
            shmid,
            addr: None,
            rmid_done: false,
            disarmed: false,
        }
    }

    fn mark_rmid_now(&mut self) {
        if !self.rmid_done {
            unsafe {
                libc::shmctl(self.shmid, libc::IPC_RMID, std::ptr::null_mut());
            }
            self.rmid_done = true;
        }
    }
}

impl Drop for SysvShmGuard {
    fn drop(&mut self) {
        self.mark_rmid_now();
        if !self.disarmed
            && let Some(addr) = self.addr.take()
        {
            unsafe {
                libc::shmdt(addr);
            }
        }
    }
}

/// Owned SysV shared memory segment attached to an X11 server via `MIT-SHM`.
struct ShmSegment {
    seg_id: Seg,
    ptr: NonNull<u8>,
    size: usize,
    width: u32,
    height: u32,
    attached_x11: bool,
    in_flight: u32,
}

impl ShmSegment {
    fn create<C: Connection>(conn: &C, width: u32, height: u32) -> Result<Self, RuntimeError> {
        let size = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| RuntimeError::InvalidArg("SHM surface size overflow".into()))?;
        if size == 0 {
            return Err(RuntimeError::InvalidArg("zero SHM size".into()));
        }

        let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600) };
        if shmid < 0 {
            return Err(RuntimeError::Backend(format!(
                "shmget({size}) failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        let mut guard = SysvShmGuard::new(shmid);

        let addr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
        if addr == (-1isize as *mut libc::c_void) || addr.is_null() {
            let err = std::io::Error::last_os_error();
            return Err(RuntimeError::Backend(format!("shmat failed: {err}")));
        }
        guard.addr = Some(addr);

        let seg_id = conn
            .generate_id()
            .map_err(|err| RuntimeError::Backend(format!("X11 generate_id for SHM seg failed: {err}")))?;

        let attach_res = conn
            .shm_attach(seg_id, shmid as u32, true)
            .map_err(|e| e.to_string())
            .and_then(|cookie| cookie.check().map_err(|e| e.to_string()));

        // Immediately mark IPC_RMID so kernel destroys the segment when both client & server detach.
        guard.mark_rmid_now();

        if let Err(err) = attach_res {
            return Err(RuntimeError::Backend(format!("MIT-SHM attach failed: {err}")));
        }

        unsafe {
            std::ptr::write_bytes(addr.cast::<u8>(), 0, size);
        }

        guard.disarmed = true;
        Ok(Self {
            seg_id,
            ptr: NonNull::new(addr.cast::<u8>()).expect("checked non-null shmat pointer"),
            size,
            width,
            height,
            attached_x11: true,
            in_flight: 0,
        })
    }

    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.size) }
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.size) }
    }

    fn detach<C: Connection>(&mut self, conn: &C) {
        if self.attached_x11 {
            let _ = conn.get_input_focus().ok().and_then(|c| c.reply().ok());
            let _ = conn.shm_detach(self.seg_id);
            self.attached_x11 = false;
            self.in_flight = 0;
        }
    }
}

impl Drop for ShmSegment {
    fn drop(&mut self) {
        unsafe {
            libc::shmdt(self.ptr.as_ptr().cast::<libc::c_void>());
        }
    }
}

/// Per-window X11 presentation surface state with double-buffered MIT-SHM.
pub struct X11SurfaceState {
    pub gc: Gcontext,
    pub depth: u8,
    pub logical_width: f64,
    pub logical_height: f64,
    pub scale: f64,
    pub refresh_hz: f64,
    pub occluded: bool,
    pub frame_requested: bool,
    pub shm_enabled: bool,
    shm_slots: [Option<ShmSegment>; 2],
    active_slot: usize,
    fallback_buf: Vec<u8>,
    buf_width: u32,
    buf_height: u32,
}

impl X11SurfaceState {
    pub fn new(
        gc: Gcontext,
        depth: u8,
        logical_w: i32,
        logical_h: i32,
        scale: f64,
        refresh_hz: f64,
        shm_enabled: bool,
    ) -> Self {
        Self {
            gc,
            depth,
            logical_width: f64::from(logical_w.max(1)),
            logical_height: f64::from(logical_h.max(1)),
            scale,
            refresh_hz,
            occluded: false,
            frame_requested: false,
            shm_enabled,
            shm_slots: [None, None],
            active_slot: 0,
            fallback_buf: Vec::new(),
            buf_width: 0,
            buf_height: 0,
        }
    }

    pub fn metrics(&self) -> SurfaceMetrics {
        SurfaceMetrics {
            logical_width: self.logical_width,
            logical_height: self.logical_height,
            scale: self.scale,
            refresh_hz: self.refresh_hz,
        }
    }

    /// Decrement in-flight counter when the X server finishes reading a SHM segment.
    pub fn on_shm_completion(&mut self, seg: Seg) {
        for slot in self.shm_slots.iter_mut().flatten() {
            if slot.seg_id == seg {
                slot.in_flight = slot.in_flight.saturating_sub(1);
            }
        }
    }

    /// Validate entry dimensions before mutating any internal surface state.
    fn validate_dimensions(width: u32, height: u32) -> Result<(usize, usize), RuntimeError> {
        if width == 0 || height == 0 {
            return Err(RuntimeError::InvalidArg("surface dimensions must be > 0".into()));
        }
        i16::try_from(width)
            .map_err(|_| RuntimeError::InvalidArg("surface width exceeds i16::MAX".into()))?;
        i16::try_from(height)
            .map_err(|_| RuntimeError::InvalidArg("surface height exceeds i16::MAX".into()))?;
        let dst_stride = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| RuntimeError::InvalidArg("surface stride overflow".into()))?;
        let total_bytes = dst_stride
            .checked_mul(height as usize)
            .ok_or_else(|| RuntimeError::InvalidArg("surface size overflow".into()))?;
        Ok((dst_stride, total_bytes))
    }

    fn detach_all_shm<C: Connection>(&mut self, conn: &C) {
        for slot in &mut self.shm_slots {
            if let Some(mut old) = slot.take() {
                old.detach(conn);
            }
        }
        self.active_slot = 0;
    }

    /// Acquire a free SHM slot for `(width, height)`, using double buffering and a
    /// server sync fence if both slots are still in flight. Returns `Some((slot_idx, needs_full_copy))`.
    fn acquire_shm_slot<C: Connection>(
        &mut self,
        conn: &C,
        width: u32,
        height: u32,
        resized: bool,
    ) -> Option<(usize, bool)> {
        if !self.shm_enabled {
            return None;
        }
        if resized {
            self.detach_all_shm(conn);
        }

        // Prefer the current active slot if it matches dimensions and is idle.
        let cur = self.active_slot;
        let alt = 1 - cur;

        if self.shm_slots[cur]
            .as_ref()
            .is_some_and(|s| s.width == width && s.height == height && s.in_flight == 0)
        {
            return Some((cur, false));
        }

        // First allocation on active slot.
        if self.shm_slots[cur].is_none() {
            match ShmSegment::create(conn, width, height) {
                Ok(seg) => {
                    self.shm_slots[cur] = Some(seg);
                    self.fallback_buf.clear();
                    return Some((cur, true));
                }
                Err(_) => {
                    self.shm_enabled = false;
                    return None;
                }
            }
        }

        // Active slot is in flight: try the alternate slot for lock-free double buffering.
        if self.shm_slots[alt]
            .as_ref()
            .is_some_and(|s| s.width == width && s.height == height && s.in_flight == 0)
        {
            return Some((alt, true));
        }
        if self.shm_slots[alt].is_none() {
            match ShmSegment::create(conn, width, height) {
                Ok(seg) => {
                    self.shm_slots[alt] = Some(seg);
                    return Some((alt, true));
                }
                Err(_) => {
                    // Fall through to sync-fence reuse of active slot instead of dropping SHM.
                }
            }
        }

        // Both slots are in flight (or secondary alloc unavailable): fence once so the
        // X server finishes all queued ShmPutImage reads before we overwrite memory.
        let _ = conn.get_input_focus().ok().and_then(|c| c.reply().ok());
        for slot in self.shm_slots.iter_mut().flatten() {
            slot.in_flight = 0;
        }
        Some((cur, false))
    }

    /// Blit damaged rectangles from `pixels` into the surface backing store and
    /// present them to `xid` via double-buffered `MIT-SHM` (or tiled `PutImage` fallback).
    #[allow(clippy::too_many_arguments)]
    pub fn present_damage<C: Connection>(
        &mut self,
        conn: &C,
        xid: Window,
        pixels: &[u8],
        stride: u32,
        width: u32,
        height: u32,
        format: PixelFormat,
        damage: &[Rect],
    ) -> Result<(), RuntimeError> {
        let (dst_stride, total_bytes) = Self::validate_dimensions(width, height)?;

        let resized = self.buf_width != width || self.buf_height != height;
        let full_rect = Rect::new(0, 0, width as i32, height as i32);

        let clipped_rects: Vec<Rect> = if resized || damage.is_empty() {
            vec![full_rect]
        } else {
            damage
                .iter()
                .filter_map(|&r| clip_rect_to_bounds(r, width, height))
                .collect()
        };
        if clipped_rects.is_empty() {
            return Ok(());
        }

        let shm_target = self.acquire_shm_slot(conn, width, height, resized);

        if let Some((slot_idx, switched_slot)) = shm_target {
            // If we switched to the secondary SHM buffer for an incremental update,
            // carry over unchanged pixels from the previous active buffer (read-only)
            // so future Expose redraws from this buffer remain 100% intact.
            let prev_idx = self.active_slot;
            if switched_slot && prev_idx != slot_idx && !resized {
                let (s0, s1) = self.shm_slots.split_at_mut(1);
                let (src_opt, dst_opt) = if prev_idx == 0 {
                    (&s0[0], &mut s1[0])
                } else {
                    (&s1[0], &mut s0[0])
                };
                if let (Some(src), Some(dst)) = (src_opt, dst_opt)
                    && src.size == dst.size
                {
                    dst.as_mut_slice().copy_from_slice(src.as_slice());
                }
            }

            let dst_buf = self.shm_slots[slot_idx]
                .as_mut()
                .expect("acquired SHM slot must exist")
                .as_mut_slice();
            for &rect in &clipped_rects {
                blit_rect_by_format(
                    pixels,
                    stride as usize,
                    dst_buf,
                    dst_stride,
                    width,
                    height,
                    format,
                    rect,
                );
            }
            self.active_slot = slot_idx;
            self.buf_width = width;
            self.buf_height = height;
            return self.submit_rects(conn, xid, &clipped_rects);
        }

        if self.fallback_buf.len() != total_bytes {
            self.fallback_buf.resize(total_bytes, 0);
        }
        for &rect in &clipped_rects {
            blit_rect_by_format(
                pixels,
                stride as usize,
                self.fallback_buf.as_mut_slice(),
                dst_stride,
                width,
                height,
                format,
                rect,
            );
        }
        self.buf_width = width;
        self.buf_height = height;
        self.submit_rects(conn, xid, &clipped_rects)
    }

    /// Re-blit the cached backing buffer on `Expose` events.
    pub fn redraw_exposed<C: Connection>(&mut self, conn: &C, xid: Window, rect: Rect) {
        if self.buf_width == 0 || self.buf_height == 0 {
            return;
        }
        if let Some(clipped) = clip_rect_to_bounds(rect, self.buf_width, self.buf_height) {
            let _ = self.submit_rects(conn, xid, &[clipped]);
        }
    }

    fn submit_rects<C: Connection>(
        &mut self,
        conn: &C,
        xid: Window,
        rects: &[Rect],
    ) -> Result<(), RuntimeError> {
        let total_w = u16::try_from(self.buf_width)
            .map_err(|_| RuntimeError::InvalidArg("surface width exceeds u16".into()))?;
        let total_h = u16::try_from(self.buf_height)
            .map_err(|_| RuntimeError::InvalidArg("surface height exceeds u16".into()))?;

        if let Some(seg) = self.shm_slots[self.active_slot].as_mut() {
            for &r in rects {
                let src_x = r.x.max(0) as u16;
                let src_y = r.y.max(0) as u16;
                let src_w = r.width.max(0) as u16;
                let src_h = r.height.max(0) as u16;
                if src_w == 0 || src_h == 0 {
                    continue;
                }
                conn.shm_put_image(
                    xid,
                    self.gc,
                    total_w,
                    total_h,
                    src_x,
                    src_y,
                    src_w,
                    src_h,
                    src_x as i16,
                    src_y as i16,
                    self.depth,
                    ImageFormat::Z_PIXMAP.into(),
                    true,
                    seg.seg_id,
                    0,
                )
                .map_err(|err| RuntimeError::Backend(format!("shm_put_image failed: {err}")))?;
                seg.in_flight = seg.in_flight.saturating_add(1);
            }
            return Ok(());
        }

        let max_request_bytes = conn.maximum_request_bytes();
        put_image_tiled(
            conn,
            xid,
            self.gc,
            self.depth,
            self.fallback_buf.as_slice(),
            self.buf_width,
            rects,
            max_request_bytes,
        )
    }

    /// Cleanly detach SHM segments and free GC before destroying the X11 window.
    pub fn destroy<C: Connection>(&mut self, conn: &C) {
        self.detach_all_shm(conn);
        let _ = conn.free_gc(self.gc);
        self.fallback_buf.clear();
        self.buf_width = 0;
        self.buf_height = 0;
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_rect_by_format(
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    width: u32,
    height: u32,
    format: PixelFormat,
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

/// Clip a damage rectangle against `(width, height)`.
pub fn clip_rect_to_bounds(rect: Rect, width: u32, height: u32) -> Option<Rect> {
    if rect.is_empty() || width == 0 || height == 0 {
        return None;
    }
    let x0 = rect.x.max(0);
    let y0 = rect.y.max(0);
    let x1 = (i64::from(rect.x) + i64::from(rect.width)).clamp(0, i64::from(width)) as i32;
    let y1 = (i64::from(rect.y) + i64::from(rect.height)).clamp(0, i64::from(height)) as i32;
    (x1 > x0 && y1 > y0).then_some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// Compute `(tile_width, tile_height)` for core `PutImage` such that every request
/// strictly satisfies `tile_width * 4 * tile_height + 24 <= max_request_bytes`.
/// Automatically tiles horizontally when a single row exceeds `max_request_bytes`.
pub fn compute_put_image_tile_dims(rect_width: u32, max_request_bytes: usize) -> (u32, u32) {
    let payload_budget = max_request_bytes
        .saturating_sub(PUT_IMAGE_HEADER_BYTES)
        .max(4);
    let max_tile_w = (payload_budget / 4).clamp(1, u16::MAX as usize) as u32;
    let tile_w = rect_width.max(1).min(max_tile_w);
    let tile_row_bytes = (tile_w as usize) * 4;
    let tile_h = (payload_budget / tile_row_bytes).clamp(1, u16::MAX as usize) as u32;
    (tile_w, tile_h)
}

#[allow(clippy::too_many_arguments)]
fn put_image_tiled<C: Connection>(
    conn: &C,
    xid: Window,
    gc: Gcontext,
    depth: u8,
    buf: &[u8],
    buf_width: u32,
    rects: &[Rect],
    max_request_bytes: usize,
) -> Result<(), RuntimeError> {
    let buf_stride = (buf_width as usize) * 4;
    let mut tile = Vec::new();
    for &r in rects {
        let rx = r.x.max(0) as usize;
        let ry = r.y.max(0) as usize;
        let rw = r.width.max(0) as u32;
        let rh = r.height.max(0) as u32;
        if rw == 0 || rh == 0 {
            continue;
        }
        let (max_tile_w, max_tile_h) = compute_put_image_tile_dims(rw, max_request_bytes);
        let mut x_off = 0u32;
        while x_off < rw {
            let chunk_w = (rw - x_off).min(max_tile_w);
            let chunk_row_bytes = (chunk_w as usize) * 4;
            let mut y_off = 0u32;
            while y_off < rh {
                let chunk_h = (rh - y_off).min(max_tile_h);
                tile.clear();
                tile.reserve(chunk_row_bytes * chunk_h as usize);
                for dy in 0..chunk_h {
                    let row_start =
                        (ry + (y_off + dy) as usize) * buf_stride + (rx + x_off as usize) * 4;
                    if row_start + chunk_row_bytes <= buf.len() {
                        tile.extend_from_slice(&buf[row_start..row_start + chunk_row_bytes]);
                    }
                }
                conn.put_image(
                    ImageFormat::Z_PIXMAP,
                    xid,
                    gc,
                    chunk_w as u16,
                    chunk_h as u16,
                    (rx + x_off as usize) as i16,
                    (ry + y_off as usize) as i16,
                    0,
                    depth,
                    &tile,
                )
                .map_err(|err| RuntimeError::Backend(format!("put_image failed: {err}")))?;
                y_off += chunk_h;
            }
            x_off += chunk_w;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_rect_and_put_image_tiling_respect_max_request_bytes() {
        assert_eq!(
            clip_rect_to_bounds(Rect::new(-10, -5, 30, 25), 100, 100),
            Some(Rect::new(0, 0, 20, 20))
        );
        assert_eq!(clip_rect_to_bounds(Rect::new(200, 0, 10, 10), 100, 100), None);
        assert_eq!(clip_rect_to_bounds(Rect::new(0, 0, 0, 10), 100, 100), None);

        // 1920px wide -> 7680 bytes/row; 65536 max_request_bytes -> 8 rows, full width.
        let (tw, th) = compute_put_image_tile_dims(1920, 65536);
        assert_eq!(tw, 1920);
        assert_eq!(th, 8);
        assert!((tw as usize) * 4 * (th as usize) + PUT_IMAGE_HEADER_BYTES <= 65536);

        // Ultra-wide 8000px row (32000 bytes/row) on a 16384-byte X11 server MUST tile horizontally!
        let (tw2, th2) = compute_put_image_tile_dims(8000, 16384);
        assert!(tw2 < 8000);
        assert_eq!(th2, 1);
        assert!((tw2 as usize) * 4 * (th2 as usize) + PUT_IMAGE_HEADER_BYTES <= 16384);
    }

    #[test]
    fn validate_dimensions_rejects_zero_and_i16_overflow() {
        assert!(X11SurfaceState::validate_dimensions(0, 100).is_err());
        assert!(X11SurfaceState::validate_dimensions(100, 0).is_err());
        assert!(X11SurfaceState::validate_dimensions(u32::from(i16::MAX as u16) + 1, 10).is_err());
        assert!(X11SurfaceState::validate_dimensions(10, u32::from(i16::MAX as u16) + 1).is_err());
        assert!(X11SurfaceState::validate_dimensions(1920, 1080).is_ok());
    }
}
