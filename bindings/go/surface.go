package zakochan

import (
	"runtime"
	"unsafe"
)

// TextInputOptions configures IME / text input state for a window surface.
// Offsets (CursorByte, AnchorByte) are UTF-8 byte offsets into SurroundingText.
type TextInputOptions struct {
	Active          bool
	NoInputMethod   bool
	Multiline       bool
	Secure          bool
	Caret           RectF
	SurroundingText string
	CursorByte      int32
	AnchorByte      int32
	KeyboardKind    uint8
	ReturnKeyKind   uint8
	CapitalizeKind  uint8
	AutocorrectKind uint8
}

func buildTextInputConfig(opts TextInputOptions) TextInputConfig {
	var flags uint32
	if opts.Active {
		flags |= TextInputActive
	}
	if opts.NoInputMethod {
		flags |= TextInputNoInputMethod
	}
	if opts.Multiline {
		flags |= TextInputMultiline
	}
	if opts.Secure {
		flags |= TextInputSecure
	}
	return TextInputConfig{
		StructSize:      uint32(unsafe.Sizeof(TextInputConfig{})),
		Flags:           flags,
		Caret:           opts.Caret,
		SurroundingText: StrFromString(opts.SurroundingText),
		CursorByte:      opts.CursorByte,
		AnchorByte:      opts.AnchorByte,
		KeyboardKind:    opts.KeyboardKind,
		ReturnKeyKind:   opts.ReturnKeyKind,
		CapitalizeKind:  opts.CapitalizeKind,
		AutocorrectKind: opts.AutocorrectKind,
	}
}

// SurfaceMetrics queries logical dimensions, scale factor, and refresh rate.
func (w *Window) SurfaceMetrics() (SurfaceMetrics, error) {
	ptr, release, err := w.acquireCall("zako_surface_metrics")
	if err != nil {
		return SurfaceMetrics{}, err
	}
	defer release()
	var metrics SurfaceMetrics
	r1, _, _ := ffiCall(w.app.lib.syms.surfaceMetrics, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&metrics)))
	runtime.KeepAlive(&metrics)
	if err := statusError("zako_surface_metrics", Status(int32(r1))); err != nil {
		return SurfaceMetrics{}, err
	}
	return metrics, nil
}

// RequestFrame schedules a SurfEventFrame callback on the next compositor refresh.
func (w *Window) RequestFrame() error {
	ptr, release, err := w.acquireCall("zako_surface_request_frame")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.surfaceRequestFrame, ptr, uintptr(w.id))
	return statusError("zako_surface_request_frame", Status(int32(r1)))
}

// IsOccluded reports whether the surface is completely occluded/hidden.
func (w *Window) IsOccluded() (bool, error) {
	ptr, release, err := w.acquireCall("zako_surface_is_occluded")
	if err != nil {
		return false, err
	}
	defer release()
	var occluded uint8
	r1, _, _ := ffiCall(w.app.lib.syms.surfaceIsOccluded, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&occluded)))
	runtime.KeepAlive(&occluded)
	if err := statusError("zako_surface_is_occluded", Status(int32(r1))); err != nil {
		return false, err
	}
	return occluded != 0, nil
}

// PresentDamage submits a CPU pixel buffer with optional device-pixel damage rects.
// Passing nil or empty damage presents the full surface.
// PixelPremulBGRA8 matches wl_shm ARGB8888 with zero channel conversion.
func (w *Window) PresentDamage(pixels []byte, stride, width, height, pixelFormat uint32, damage []Rect) error {
	ptr, release, err := w.acquireCall("zako_surface_present_damage")
	if err != nil {
		return err
	}
	defer release()
	var pixelsPtr unsafe.Pointer
	if len(pixels) > 0 {
		pixelsPtr = unsafe.Pointer(unsafe.SliceData(pixels))
	}
	var damagePtr unsafe.Pointer
	if len(damage) > 0 {
		damagePtr = unsafe.Pointer(unsafe.SliceData(damage))
	}

	r1, _, _ := ffiCall(
		w.app.lib.syms.surfacePresentDamage,
		ptr,
		uintptr(w.id),
		uintptr(pixelsPtr),
		uintptr(len(pixels)),
		uintptr(stride),
		uintptr(width),
		uintptr(height),
		uintptr(pixelFormat),
		uintptr(damagePtr),
		uintptr(len(damage)),
	)
	runtime.KeepAlive(pixels)
	runtime.KeepAlive(damage)
	return statusError("zako_surface_present_damage", Status(int32(r1)))
}

// SetCursor updates the pointer cursor shape (Cursor*).
func (w *Window) SetCursor(cursorShape uint8) error {
	ptr, release, err := w.acquireCall("zako_surface_set_cursor")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.surfaceSetCursor, ptr, uintptr(w.id), uintptr(cursorShape))
	return statusError("zako_surface_set_cursor", Status(int32(r1)))
}

// SetTextInput updates IME / text input state for the surface.
func (w *Window) SetTextInput(opts TextInputOptions) error {
	ptr, release, err := w.acquireCall("zako_surface_set_text_input")
	if err != nil {
		return err
	}
	defer release()
	cfg := buildTextInputConfig(opts)
	r1, _, _ := ffiCall(w.app.lib.syms.surfaceSetTextInput, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&cfg)))
	runtime.KeepAlive(opts.SurroundingText)
	runtime.KeepAlive(&cfg)
	return statusError("zako_surface_set_text_input", Status(int32(r1)))
}

// NativeHandles returns raw native Wayland handles (wl_display*, wl_surface*).
func (w *Window) NativeHandles() (NativeHandles, error) {
	ptr, release, err := w.acquireCall("zako_surface_native_handles")
	if err != nil {
		return NativeHandles{}, err
	}
	defer release()
	var handles NativeHandles
	r1, _, _ := ffiCall(w.app.lib.syms.surfaceNativeHandles, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&handles)))
	runtime.KeepAlive(&handles)
	if err := statusError("zako_surface_native_handles", Status(int32(r1))); err != nil {
		return NativeHandles{}, err
	}
	return handles, nil
}

// CreateEglWindow creates a managed wl_egl_window attached to the mapped
// surface and returns its raw wl_egl_window* pointer.
//
// Returns ErrUnsupported when libzakochan.so was built without FeatureEGL,
// ErrInvalidArg if the surface is not mapped or dimensions are < 1, and
// ErrAlreadyRunning if an EGL window already exists on this surface.
// Managed wl_egl_window handles are automatically destroyed strictly before
// wl_surface teardown on Hide, remap, Destroy, or App.Destroy.
func (w *Window) CreateEglWindow(width, height int32) (uintptr, error) {
	ptr, release, err := w.acquireCall("zako_surface_egl_window_create")
	if err != nil {
		return 0, err
	}
	defer release()
	var eglWin uintptr
	r1, _, _ := ffiCall(
		w.app.lib.syms.surfaceEglWindowCreate,
		ptr,
		uintptr(w.id),
		uintptr(width),
		uintptr(height),
		uintptr(unsafe.Pointer(&eglWin)),
	)
	runtime.KeepAlive(&eglWin)
	if err := statusError("zako_surface_egl_window_create", Status(int32(r1))); err != nil {
		return 0, err
	}
	return eglWin, nil
}

// ResizeEglWindow resizes the managed wl_egl_window attached to this surface.
func (w *Window) ResizeEglWindow(width, height, dx, dy int32) error {
	ptr, release, err := w.acquireCall("zako_surface_egl_window_resize")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(
		w.app.lib.syms.surfaceEglWindowResize,
		ptr,
		uintptr(w.id),
		uintptr(width),
		uintptr(height),
		uintptr(dx),
		uintptr(dy),
	)
	return statusError("zako_surface_egl_window_resize", Status(int32(r1)))
}

// DestroyEglWindow explicitly destroys the managed wl_egl_window attached to
// this surface. It is idempotent when no EGL window is currently attached.
func (w *Window) DestroyEglWindow() error {
	ptr, release, err := w.acquireCall("zako_surface_egl_window_destroy")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.surfaceEglWindowDestroy, ptr, uintptr(w.id))
	return statusError("zako_surface_egl_window_destroy", Status(int32(r1)))
}
