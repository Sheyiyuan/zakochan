#!/usr/bin/env bash
set -euo pipefail

# Verify a built libzakochan.so variant (shm or egl) against ABI, runtime dlopen,
# and dependency hygiene gates, optionally package a release tarball with
# SHA256SUMS, and optionally assert 100% symbol-table parity between two .so variants.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
HEADER_PATH="${ROOT_DIR}/crates/zako-ffi/include/zakochan.h"
EXPECTED_SYMBOL_COUNT=73

VARIANT=""
SO_PATH=""
COMPARE_SO=""
PACKAGE=0
VERSION=""
ARCH=""
OUT_DIR=""

usage() {
    cat <<EOF
Usage:
  $0 --variant <shm|egl> --so <path/to/libzakochan.so> [options]

Options:
  --variant <shm|egl>       Build variant to verify (required)
  --so <path>               Path to libzakochan.so (required)
  --compare-symbols <path>  Optional second libzakochan.so to assert 100% identical zako_* symbols
  --package                 Package verified tarball + SHA256SUMS into --out-dir
  --version <ver>           Release version string (required with --package, e.g. v0.1.0)
  --arch <arch>             Target arch string (required with --package, e.g. amd64 or arm64)
  --out-dir <dir>           Output directory for tarball (required with --package)
EOF
}

require_value() {
    if [[ "$1" -lt 2 ]]; then
        echo "ERROR: Missing value for option $2" >&2
        usage >&2
        exit 2
    fi
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --variant)
            require_value "$#" "$1"
            VARIANT="$2"
            shift 2
            ;;
        --so)
            require_value "$#" "$1"
            SO_PATH="$2"
            shift 2
            ;;
        --compare-symbols)
            require_value "$#" "$1"
            COMPARE_SO="$2"
            shift 2
            ;;
        --package)
            PACKAGE=1
            shift
            ;;
        --version)
            require_value "$#" "$1"
            VERSION="$2"
            shift 2
            ;;
        --arch)
            require_value "$#" "$1"
            ARCH="$2"
            shift 2
            ;;
        --out-dir)
            require_value "$#" "$1"
            OUT_DIR="$2"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "Unknown argument: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if [[ "$VARIANT" != "shm" && "$VARIANT" != "egl" ]]; then
    echo "ERROR: --variant must be 'shm' or 'egl'" >&2
    exit 2
fi
if [[ -z "$SO_PATH" || ! -f "$SO_PATH" ]]; then
    echo "ERROR: --so file not found: $SO_PATH" >&2
    exit 2
fi
if [[ ! -f "$HEADER_PATH" ]]; then
    echo "ERROR: C ABI header not found: $HEADER_PATH" >&2
    exit 2
fi
if [[ -n "$VERSION" && ! "$VERSION" =~ ^[A-Za-z0-9._-]+$ ]]; then
    echo "ERROR: Invalid --version value: $VERSION" >&2
    exit 2
fi
if [[ -n "$ARCH" && ! "$ARCH" =~ ^[A-Za-z0-9._-]+$ ]]; then
    echo "ERROR: Invalid --arch value: $ARCH" >&2
    exit 2
fi

SO_ABS="$(cd "$(dirname "$SO_PATH")" && pwd)/$(basename "$SO_PATH")"

extract_so_symbols() {
    nm -D --defined-only "$1" \
        | awk '$3 ~ /^zako_/ { print $3 }' \
        | LC_ALL=C sort
}

extract_header_symbols() {
    grep -oE '^(ZakoStatus|uint32_t|uint8_t|void)[[:space:]]+zako_[a-z0-9_]+[[:space:]]*\(' "$HEADER_PATH" \
        | sed -E 's/^[A-Za-z0-9_]+[[:space:]]+(zako_[a-z0-9_]+)[[:space:]]*\(/\1/' \
        | LC_ALL=C sort
}

echo "==> Verifying ${VARIANT} artifact: ${SO_ABS}"

# 1. ldd dependency hygiene check
LDD_OUT="$(ldd "$SO_ABS")"
echo "--- ldd (${VARIANT}) ---"
echo "$LDD_OUT"

if echo "$LDD_OUT" | grep -q '=> not found'; then
    echo "ERROR: Unresolved shared library dependency ('=> not found') detected in ${VARIANT} build!" >&2
    exit 1
fi

if echo "$LDD_OUT" | grep -iE '(libgtk|gtk-layer-shell|libglib|libgobject|libgio|libgdk|appindicator|ayatana)'; then
    echo "ERROR: Forbidden GTK/GLib/AppIndicator dependency detected in ${VARIANT} build!" >&2
    exit 1
fi

if echo "$LDD_OUT" | grep -iE '(libX11|libxcb|libXext|libXrandr|libXcursor|libXfixes|libXrender|libXi)'; then
    echo "ERROR: Forbidden X11 C library dependency detected in ${VARIANT} build (must use pure-Rust x11rb RustConnection)!" >&2
    exit 1
fi

if [[ "$VARIANT" == "shm" ]]; then
    if echo "$LDD_OUT" | grep -iE '(libvulkan|libEGL|libGLES|libGL\.|libGLX|libGLdispatch|libOpenGL|libdrm|libwayland-egl|mesa|libgbm)'; then
        echo "ERROR: Forbidden GPU/Vulkan/EGL/GL/DRM/Mesa dependency detected in shm-only build!" >&2
        exit 1
    fi
fi

# 2. Exported zako_* symbol count, duplicate detection, and header parity check
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

extract_so_symbols "$SO_ABS" > "${TMP_DIR}/so_syms.txt"
extract_header_symbols > "${TMP_DIR}/hdr_syms.txt"

DUP_HDR="$(LC_ALL=C uniq -d "${TMP_DIR}/hdr_syms.txt")"
if [[ -n "$DUP_HDR" ]]; then
    echo "ERROR: Duplicate zako_* declaration(s) detected in ${HEADER_PATH}:" >&2
    echo "$DUP_HDR" >&2
    exit 1
fi

DUP_SO="$(LC_ALL=C uniq -d "${TMP_DIR}/so_syms.txt")"
if [[ -n "$DUP_SO" ]]; then
    echo "ERROR: Duplicate exported zako_* symbol(s) detected in ${SO_ABS}:" >&2
    echo "$DUP_SO" >&2
    exit 1
fi

SO_COUNT="$(wc -l < "${TMP_DIR}/so_syms.txt")"
HDR_COUNT="$(wc -l < "${TMP_DIR}/hdr_syms.txt")"
echo "--- Exported zako_* symbols: ${SO_COUNT} (header: ${HDR_COUNT}, expected: ${EXPECTED_SYMBOL_COUNT}) ---"

if [[ "$SO_COUNT" -ne "$EXPECTED_SYMBOL_COUNT" ]]; then
    echo "ERROR: Expected ${EXPECTED_SYMBOL_COUNT} exported zako_* symbols, got ${SO_COUNT}" >&2
    exit 1
fi
if ! diff -u "${TMP_DIR}/hdr_syms.txt" "${TMP_DIR}/so_syms.txt"; then
    echo "ERROR: Exported zako_* symbols do not match ${HEADER_PATH}" >&2
    exit 1
fi

# 3. Runtime dlopen ABI & feature bitmask probe
EXPECTED_FEATURES=1
if [[ "$VARIANT" == "egl" ]]; then
    EXPECTED_FEATURES=5
fi

python3 - "$SO_ABS" "$EXPECTED_FEATURES" <<'PY'
import ctypes
import sys

so_path = sys.argv[1]
expected_features = int(sys.argv[2], 0)

lib = ctypes.CDLL(so_path)
abi_fn = lib.zako_abi_version
abi_fn.argtypes = []
abi_fn.restype = ctypes.c_uint32

feat_fn = lib.zako_build_features
feat_fn.argtypes = []
feat_fn.restype = ctypes.c_uint32

abi = abi_fn()
features = feat_fn()
print(f"--- dlopen probe: zako_abi_version()={abi}, zako_build_features()={features:#x} (expected {expected_features:#x}) ---")

if abi != 0:
    sys.stderr.write(f"ERROR: Expected zako_abi_version() == 0, got {abi}\n")
    sys.exit(1)
if features != expected_features:
    sys.stderr.write(f"ERROR: Expected zako_build_features() == {expected_features:#x}, got {features:#x}\n")
    sys.exit(1)
PY

# 4. Optional cross-variant symbol parity check
if [[ -n "$COMPARE_SO" ]]; then
    if [[ ! -f "$COMPARE_SO" ]]; then
        echo "ERROR: --compare-symbols file not found: $COMPARE_SO" >&2
        exit 2
    fi
    extract_so_symbols "$COMPARE_SO" > "${TMP_DIR}/cmp_syms.txt"
    if ! diff -u "${TMP_DIR}/so_syms.txt" "${TMP_DIR}/cmp_syms.txt"; then
        echo "ERROR: Symbol table mismatch between ${SO_ABS} and ${COMPARE_SO}" >&2
        exit 1
    fi
    echo "--- Cross-variant symbol parity verified (100% identical ${SO_COUNT} symbols) ---"
fi

# 5. Optional release tarball packaging + checksum self-verification
if [[ "$PACKAGE" -eq 1 ]]; then
    if [[ -z "$VERSION" || -z "$ARCH" || -z "$OUT_DIR" ]]; then
        echo "ERROR: --package requires --version, --arch, and --out-dir" >&2
        exit 2
    fi
    mkdir -p "$OUT_DIR"
    OUT_DIR="$(cd "$OUT_DIR" && pwd)"

    PKG_NAME="zakochan-${VERSION}-linux-${ARCH}-${VARIANT}"
    STAGE_DIR="${TMP_DIR}/${PKG_NAME}"
    mkdir -p "$STAGE_DIR"

    cp "$SO_ABS" "${STAGE_DIR}/libzakochan.so"
    cp "$HEADER_PATH" "${STAGE_DIR}/zakochan.h"
    cp "${ROOT_DIR}/LICENSE-MIT" "${STAGE_DIR}/LICENSE-MIT"
    cp "${ROOT_DIR}/LICENSE-APACHE" "${STAGE_DIR}/LICENSE-APACHE"

    (
        cd "$STAGE_DIR"
        LC_ALL=C sha256sum libzakochan.so zakochan.h LICENSE-MIT LICENSE-APACHE > SHA256SUMS
    )

    TARBALL="${OUT_DIR}/${PKG_NAME}.tar.gz"
    tar -C "$TMP_DIR" -czf "$TARBALL" "$PKG_NAME"
    (
        cd "$OUT_DIR"
        LC_ALL=C sha256sum "${PKG_NAME}.tar.gz" > "${PKG_NAME}.tar.gz.sha256"
    )

    # Roundtrip extract & verify internal SHA256SUMS
    VERIFY_DIR="${TMP_DIR}/verify"
    mkdir -p "$VERIFY_DIR"
    tar -C "$VERIFY_DIR" -xzf "$TARBALL"
    (
        cd "${VERIFY_DIR}/${PKG_NAME}"
        sha256sum -c SHA256SUMS
    )
    echo "==> Packaged and verified: ${TARBALL} ($(stat -c%s "$TARBALL") bytes)"
fi

echo "==> OK: ${VARIANT} artifact passed all checks."
