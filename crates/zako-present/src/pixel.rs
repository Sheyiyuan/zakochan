//! Pure pixel format conversion helpers for Wayland `wl_shm` buffers and
//! freedesktop StatusNotifierItem (`ksni`) tray icons, adapted from `scene`.

use zako_core::Rect;

/// Convert premultiplied RGBA8 pixels (`[R, G, B, A]`) into
/// `wl_shm::Format::Argb8888` (premultiplied `[B, G, R, A]` in little-endian
/// memory).
///
/// Only complete 4-byte pixels up to `src.len().min(dst.len())` are copied.
pub fn rgba_premul_to_shm_argb8888(src: &[u8], dst: &mut [u8]) {
    let len = src.len().min(dst.len());
    let (src_chunks, _) = src[..len].as_chunks::<4>();
    let (dst_chunks, _) = dst[..len].as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        d[0] = s[2]; // B
        d[1] = s[1]; // G
        d[2] = s[0]; // R
        d[3] = s[3]; // A (premultiplied)
    }
}

/// Convert straight-alpha RGBA8 pixels (`[R, G, B, A]`) into premultiplied
/// `wl_shm::Format::Argb8888` (`[B, G, R, A]` LE).
pub fn rgba_straight_to_shm_argb8888(src: &[u8], dst: &mut [u8]) {
    let len = src.len().min(dst.len());
    let (src_chunks, _) = src[..len].as_chunks::<4>();
    let (dst_chunks, _) = dst[..len].as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        let a = s[3];
        if a == 0 {
            *d = [0, 0, 0, 0];
        } else if a == 255 {
            *d = [s[2], s[1], s[0], 255];
        } else {
            let a_u32 = u32::from(a);
            let r = ((u32::from(s[0]) * a_u32 + 127) / 255) as u8;
            let g = ((u32::from(s[1]) * a_u32 + 127) / 255) as u8;
            let b = ((u32::from(s[2]) * a_u32 + 127) / 255) as u8;
            *d = [b, g, r, a];
        }
    }
}

/// Blit a damaged rectangle of premultiplied RGBA8 pixels into a tightly or
/// strided `wl_shm::Format::Argb8888` destination buffer.
///
/// `rect` is in physical pixels relative to `(width, height)`. Coordinates are
/// clipped to `(width, height)`. Returns `true` if at least one pixel was
/// copied, or `false` if the clipped region is empty or strides are too small.
#[allow(clippy::too_many_arguments)]
pub fn blit_rgba_premul_to_shm_argb8888_rect(
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    width: u32,
    height: u32,
    rect: Rect,
) -> bool {
    if width == 0 || height == 0 || rect.is_empty() {
        return false;
    }

    let x0 = rect.x.max(0) as u64;
    let y0 = rect.y.max(0) as u64;
    let x1 = (i64::from(rect.x) + i64::from(rect.width)).clamp(0, i64::from(width)) as u64;
    let y1 = (i64::from(rect.y) + i64::from(rect.height)).clamp(0, i64::from(height)) as u64;
    if x1 <= x0 || y1 <= y0 {
        return false;
    }

    let Some(row_bytes) = usize::try_from(x1 - x0).ok().and_then(|w| w.checked_mul(4)) else {
        return false;
    };
    let Some(byte_x0) = usize::try_from(x0).ok().and_then(|x| x.checked_mul(4)) else {
        return false;
    };
    let Some(min_src_row) = byte_x0.checked_add(row_bytes) else {
        return false;
    };
    if src_stride < min_src_row || dst_stride < min_src_row {
        return false;
    }

    let Some(last_row) = usize::try_from(y1 - 1).ok() else {
        return false;
    };
    let Some(required_src) = last_row
        .checked_mul(src_stride)
        .and_then(|n| n.checked_add(min_src_row))
    else {
        return false;
    };
    let Some(required_dst) = last_row
        .checked_mul(dst_stride)
        .and_then(|n| n.checked_add(min_src_row))
    else {
        return false;
    };
    if src.len() < required_src || dst.len() < required_dst {
        return false;
    }

    for y in y0 as usize..y1 as usize {
        let src_start = y * src_stride + byte_x0;
        let dst_start = y * dst_stride + byte_x0;
        rgba_premul_to_shm_argb8888(
            &src[src_start..src_start + row_bytes],
            &mut dst[dst_start..dst_start + row_bytes],
        );
    }
    true
}

/// Convert straight-alpha RGBA8 pixels to premultiplied RGBA8.
pub fn rgba_straight_to_premul(src: &[u8], dst: &mut [u8]) {
    let len = src.len().min(dst.len());
    let (src_chunks, _) = src[..len].as_chunks::<4>();
    let (dst_chunks, _) = dst[..len].as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        let a = s[3];
        if a == 0 {
            *d = [0, 0, 0, 0];
        } else if a == 255 {
            *d = *s;
        } else {
            let a_u32 = u32::from(a);
            d[0] = ((u32::from(s[0]) * a_u32 + 127) / 255) as u8;
            d[1] = ((u32::from(s[1]) * a_u32 + 127) / 255) as u8;
            d[2] = ((u32::from(s[2]) * a_u32 + 127) / 255) as u8;
            d[3] = a;
        }
    }
}

/// Convert premultiplied RGBA8 pixels back to straight-alpha RGBA8.
pub fn rgba_premul_to_straight(src: &[u8], dst: &mut [u8]) {
    let len = src.len().min(dst.len());
    let (src_chunks, _) = src[..len].as_chunks::<4>();
    let (dst_chunks, _) = dst[..len].as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        let a = s[3];
        if a == 0 {
            *d = [0, 0, 0, 0];
        } else if a == 255 {
            *d = *s;
        } else {
            let a_u32 = u32::from(a);
            let half = a_u32 / 2;
            d[0] = ((u32::from(s[0]) * 255 + half) / a_u32).min(255) as u8;
            d[1] = ((u32::from(s[1]) * 255 + half) / a_u32).min(255) as u8;
            d[2] = ((u32::from(s[2]) * 255 + half) / a_u32).min(255) as u8;
            d[3] = a;
        }
    }
}

/// Convert premultiplied RGBA8 bytes to straight-alpha big-endian ARGB32
/// (`[A, R, G, B]`) required by freedesktop StatusNotifierItem (`ksni::Icon`).
pub fn premul_rgba_to_sni_argb32_be(premul_rgba: &[u8]) -> Vec<u8> {
    let valid_len = premul_rgba.len() & !3;
    let mut out = vec![0u8; valid_len];
    let (src_chunks, _) = premul_rgba[..valid_len].as_chunks::<4>();
    let (dst_chunks, _) = out.as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        let a = s[3];
        if a == 0 {
            *d = [0, 0, 0, 0];
        } else if a == 255 {
            *d = [255, s[0], s[1], s[2]];
        } else {
            let a_u32 = u32::from(a);
            let half = a_u32 / 2;
            let r = ((u32::from(s[0]) * 255 + half) / a_u32).min(255) as u8;
            let g = ((u32::from(s[1]) * 255 + half) / a_u32).min(255) as u8;
            let b = ((u32::from(s[2]) * 255 + half) / a_u32).min(255) as u8;
            *d = [a, r, g, b];
        }
    }
    out
}

/// Convert straight-alpha RGBA8 bytes to big-endian ARGB32 (`[A, R, G, B]`)
/// required by freedesktop StatusNotifierItem (`ksni::Icon`).
pub fn straight_rgba_to_sni_argb32_be(straight_rgba: &[u8]) -> Vec<u8> {
    let valid_len = straight_rgba.len() & !3;
    let mut out = vec![0u8; valid_len];
    let (src_chunks, _) = straight_rgba[..valid_len].as_chunks::<4>();
    let (dst_chunks, _) = out.as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        let a = s[3];
        if a == 0 {
            *d = [0, 0, 0, 0];
        } else {
            *d = [a, s[0], s[1], s[2]];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_premul_rgba_to_shm_argb8888_swaps_r_and_b_preserving_alpha() {
        let src = [0xE0, 0x70, 0x18, 0xFF, 0x12, 0x34, 0x78, 0x80];
        let mut dst = [0u8; 8];
        rgba_premul_to_shm_argb8888(&src, &mut dst);
        assert_eq!(dst, [0x18, 0x70, 0xE0, 0xFF, 0x78, 0x34, 0x12, 0x80]);
    }

    #[test]
    fn copy_straight_rgba_to_shm_argb8888_premultiplies_and_reorders() {
        let src = [200, 100, 50, 0, 200, 100, 50, 255, 200, 100, 50, 128];
        let mut dst = [0u8; 12];
        rgba_straight_to_shm_argb8888(&src, &mut dst);
        assert_eq!(&dst[0..4], &[0, 0, 0, 0]);
        assert_eq!(&dst[4..8], &[50, 100, 200, 255]);
        assert_eq!(&dst[8..12], &[25, 50, 100, 128]);
    }

    #[test]
    fn blit_damaged_rect_copies_only_target_subregion() {
        // 2x2 premultiplied RGBA image.
        let src = [
            1, 2, 3, 255, 10, 20, 30, 255,
            40, 50, 60, 255, 70, 80, 90, 255,
        ];
        let mut dst = [0xAAu8; 16];
        assert!(blit_rgba_premul_to_shm_argb8888_rect(
            &src,
            8,
            &mut dst,
            8,
            2,
            2,
            Rect::new(1, 1, 1, 1)
        ));
        // Untouched pixels remain 0xAA; bottom-right (1,1) swapped to BGRA.
        assert_eq!(&dst[0..12], &[0xAA; 12]);
        assert_eq!(&dst[12..16], &[90, 80, 70, 255]);

        // Empty or out-of-bounds rect is a no-op.
        assert!(!blit_rgba_premul_to_shm_argb8888_rect(
            &src,
            8,
            &mut dst,
            8,
            2,
            2,
            Rect::new(5, 5, 1, 1)
        ));
    }

    #[test]
    fn straight_and_premul_roundtrip() {
        let straight = [200, 245, 38, 128, 10, 20, 30, 0, 12, 34, 56, 255];
        let mut premul = [0u8; 12];
        let mut back = [0u8; 12];
        rgba_straight_to_premul(&straight, &mut premul);
        rgba_premul_to_straight(&premul, &mut back);

        assert_eq!(&back[4..8], &[0, 0, 0, 0]);
        assert_eq!(&back[8..12], &[12, 34, 56, 255]);
        for i in 0..3 {
            assert!((i16::from(back[i]) - i16::from(straight[i])).abs() <= 2);
        }
        assert_eq!(back[3], 128);
    }

    #[test]
    fn premul_rgba_to_sni_argb32_be_unpremultiplies_and_reorders_cleanly() {
        let src = [
            0, 0, 0, 0,
            200, 245, 38, 255,
            100, 123, 19, 128,
        ];
        let out = premul_rgba_to_sni_argb32_be(&src);
        assert_eq!(&out[0..4], &[0, 0, 0, 0]);
        assert_eq!(&out[4..8], &[255, 200, 245, 38]);
        assert_eq!(out[8], 128);
        assert!((i16::from(out[9]) - 200).abs() <= 2);
        assert!((i16::from(out[10]) - 245).abs() <= 2);
        assert!((i16::from(out[11]) - 38).abs() <= 2);
    }

    #[test]
    fn straight_rgba_to_sni_argb32_be_handles_trailing_bytes() {
        let src = [10, 20, 30, 0, 10, 20, 30, 200, 99, 88];
        let out = straight_rgba_to_sni_argb32_be(&src);
        assert_eq!(out, vec![0, 0, 0, 0, 200, 10, 20, 30]);
    }
}
