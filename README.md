# zakochan

Zero-GTK Wayland/Linux native shell core and C ABI v0 library (`libzakochan.so`), written in Rust with zero-cgo Go (`purego`) bindings.

## Workspace Layout

- `crates/zako-core` — Protocol-independent core logic (`#![forbid(unsafe_code)]`): `text-input-v3` IME state machine, fractional scaling & layer-drag geometry, clipboard MIME/URI helpers, and input/scroll normalization.
- `crates/zako-present` — Pixel format conversion (`wl_shm` ARGB8888, incremental damage blit, SNI big-endian ARGB32) and presentation backend features (`shm` default; `wgpu` and `egl` planned).
- `crates/zako-ffi` — Frozen C ABI v0 shared/static library (`libzakochan.so`) and C11 header (`crates/zako-ffi/include/zakochan.h`).
- `bindings/go` — Go ABI v0 struct/constant definitions (`structs.HostLayout`, `CGO_ENABLED=0` / `purego` compatible).
- `docs/abi-v0.md` — C ABI v0 contract, threading/shutdown rules, and `mygo/internal/platform` mapping.

## Quick Verification

```bash
cargo test --workspace --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
(cd bindings/go && go test ./... && go vet ./...)
```

## License

Copyright (c) 2026 Sheyiyuan.

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.
