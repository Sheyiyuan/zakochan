//! Presentation pipelines and pixel conversion helpers for `zakochan`.
//!
//! Default feature `shm` provides zero-GPU `wl_shm` presentation helpers;
//! optional `wgpu` and `egl` features will host GPU surface backends in M3.
#![forbid(unsafe_code)]

pub mod pixel;

pub const FEATURE_SHM: u32 = 1 << 0;
pub const FEATURE_WGPU: u32 = 1 << 1;
pub const FEATURE_EGL: u32 = 1 << 2;

/// Bitmask of presentation backends compiled into `zako-present`.
pub const fn compiled_features_mask() -> u32 {
    let mut mask = 0u32;
    if cfg!(feature = "shm") {
        mask |= FEATURE_SHM;
    }
    if cfg!(feature = "wgpu") {
        mask |= FEATURE_WGPU;
    }
    if cfg!(feature = "egl") {
        mask |= FEATURE_EGL;
    }
    mask
}
