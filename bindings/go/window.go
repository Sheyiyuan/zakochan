package zakochan

import (
	"runtime"
	"unsafe"
)

// LayerOptions configures a zwlr_layer_shell_v1 surface inside WindowOptions.
type LayerOptions struct {
	Layer         uint32
	NamespaceName string
	DisplayID     int64
	HasDisplayID  bool
	Anchors       uint32
	ExclusiveZone int32
	Margins       [4]int32 // [top, right, bottom, left]
	Keyboard      uint32
}

// FlyoutOptions configures a popup/flyout surface inside WindowOptions.
type FlyoutOptions struct {
	ParentWindowID uint64
	TrayID         uint64
	Anchor         Rect
	Gap            int32
	Side           uint8
	Align          uint8
	Focusable      bool
	Popover        bool
}

// WindowOptions configures zako_window_create.
type WindowOptions struct {
	Flags              uint32
	Title              string
	AppID              string
	ParentWindowID     uint64
	Layer              *LayerOptions
	Flyout             *FlyoutOptions
	Opacity            float64
	HasOpacity         bool
	Bounds             Rect
	MinSize            Size
	MaxSize            Size
	BackgroundColor    Color
	HasBackgroundColor bool
}

// InputRegion describes the hit-testable area of a window in logical DIPs.
//
//   - FullSurface == true: entire surface accepts input (Rects ignored).
//   - FullSurface == false && len(Rects) == 0: empty input region (click-through).
//   - FullSurface == false && len(Rects) > 0: union of logical DIP rectangles.
type InputRegion struct {
	FullSurface bool
	Rects       []Rect
}

// FullInputRegion returns an InputRegion covering the entire window surface.
func FullInputRegion() InputRegion {
	return InputRegion{FullSurface: true}
}

// EmptyInputRegion returns a click-through InputRegion with no hit-testable area.
func EmptyInputRegion() InputRegion {
	return InputRegion{FullSurface: false}
}

// RectsInputRegion returns an InputRegion accepting input inside the union of rects.
func RectsInputRegion(rects ...Rect) InputRegion {
	return InputRegion{FullSurface: false, Rects: rects}
}

func (r InputRegion) rawArgs() (rects []Rect, fullSurface uint8) {
	if r.FullSurface {
		return nil, 1
	}
	return r.Rects, 0
}

func buildLayerConfig(opts *LayerOptions) LayerConfig {
	return LayerConfig{
		StructSize:    uint32(unsafe.Sizeof(LayerConfig{})),
		Layer:         opts.Layer,
		NamespaceName: StrFromString(opts.NamespaceName),
		DisplayID:     opts.DisplayID,
		Anchors:       opts.Anchors,
		ExclusiveZone: opts.ExclusiveZone,
		Margins:       opts.Margins,
		Keyboard:      opts.Keyboard,
		HasDisplayID:  boolU8(opts.HasDisplayID),
	}
}

func buildFlyoutConfig(opts *FlyoutOptions) FlyoutConfig {
	return FlyoutConfig{
		StructSize:     uint32(unsafe.Sizeof(FlyoutConfig{})),
		ParentWindowID: opts.ParentWindowID,
		TrayID:         opts.TrayID,
		Anchor:         opts.Anchor,
		Gap:            opts.Gap,
		Side:           opts.Side,
		Align:          opts.Align,
		Focusable:      boolU8(opts.Focusable),
		Popover:        boolU8(opts.Popover),
	}
}

func buildWindowConfig(opts WindowOptions, layerDst *LayerConfig, flyoutDst *FlyoutConfig) WindowConfig {
	flags := opts.Flags
	if opts.HasOpacity {
		flags |= WinHasOpacity
	}
	cfg := WindowConfig{
		StructSize:         uint32(unsafe.Sizeof(WindowConfig{})),
		Flags:              flags,
		Title:              StrFromString(opts.Title),
		AppID:              StrFromString(opts.AppID),
		ParentWindowID:     opts.ParentWindowID,
		Opacity:            opts.Opacity,
		Bounds:             opts.Bounds,
		MinSize:            opts.MinSize,
		MaxSize:            opts.MaxSize,
		BackgroundColor:    opts.BackgroundColor,
		HasBackgroundColor: boolU8(opts.HasBackgroundColor),
	}
	if opts.Layer != nil {
		*layerDst = buildLayerConfig(opts.Layer)
		cfg.Layer = layerDst
	}
	if opts.Flyout != nil {
		*flyoutDst = buildFlyoutConfig(opts.Flyout)
		cfg.Flyout = flyoutDst
	}
	return cfg
}

// Window is a handle to a native window owned by an App.
type Window struct {
	app *App
	id  uint64
}

// Window returns a handle for an existing window ID (e.g. received in callbacks).
func (a *App) Window(windowID uint64) *Window {
	return &Window{app: a, id: windowID}
}

// ID returns the native window identifier.
func (w *Window) ID() uint64 {
	if w == nil {
		return 0
	}
	return w.id
}

// App returns the owning App.
func (w *Window) App() *App {
	if w == nil {
		return nil
	}
	return w.app
}

func (w *Window) acquireCall(op string) (uintptr, func(), error) {
	if w == nil || w.app == nil {
		return 0, nil, &StatusError{Op: op, Status: StatusInvalidArg}
	}
	return w.app.acquireCall(op)
}

// CreateWindow creates a new xdg_toplevel, layer-shell, or flyout window.
func (a *App) CreateWindow(opts WindowOptions) (*Window, error) {
	ptr, release, err := a.acquireCall("zako_window_create")
	if err != nil {
		return nil, err
	}
	defer release()

	var layerCfg LayerConfig
	var flyoutCfg FlyoutConfig
	var layerNS string
	if opts.Layer != nil {
		layerNS = opts.Layer.NamespaceName
	}
	cfg := buildWindowConfig(opts, &layerCfg, &flyoutCfg)

	var windowID uint64
	r1, _, _ := ffiCall(
		a.lib.syms.windowCreate,
		ptr,
		uintptr(unsafe.Pointer(&cfg)),
		uintptr(unsafe.Pointer(&windowID)),
	)
	runtime.KeepAlive(opts.Title)
	runtime.KeepAlive(opts.AppID)
	runtime.KeepAlive(opts.Layer)
	runtime.KeepAlive(opts.Flyout)
	runtime.KeepAlive(layerNS)
	runtime.KeepAlive(&layerCfg)
	runtime.KeepAlive(&flyoutCfg)
	runtime.KeepAlive(&cfg)
	runtime.KeepAlive(&windowID)

	if err := statusError("zako_window_create", Status(int32(r1))); err != nil {
		return nil, err
	}
	return &Window{app: a, id: windowID}, nil
}

// DestroyWindow destroys a window by ID.
func (a *App) DestroyWindow(windowID uint64) error {
	ptr, release, err := a.acquireCall("zako_window_destroy")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.windowDestroy, ptr, uintptr(windowID))
	return statusError("zako_window_destroy", Status(int32(r1)))
}

// Destroy destroys the window.
func (w *Window) Destroy() error {
	if w == nil || w.app == nil {
		return &StatusError{Op: "zako_window_destroy", Status: StatusInvalidArg}
	}
	return w.app.DestroyWindow(w.id)
}

// Show shows and activates the window.
func (w *Window) Show() error {
	ptr, release, err := w.acquireCall("zako_window_show")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowShow, ptr, uintptr(w.id))
	return statusError("zako_window_show", Status(int32(r1)))
}

// ShowInactive shows the window without focusing/activating it.
func (w *Window) ShowInactive() error {
	ptr, release, err := w.acquireCall("zako_window_show_inactive")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowShowInactive, ptr, uintptr(w.id))
	return statusError("zako_window_show_inactive", Status(int32(r1)))
}

// Hide hides the window.
func (w *Window) Hide() error {
	ptr, release, err := w.acquireCall("zako_window_hide")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowHide, ptr, uintptr(w.id))
	return statusError("zako_window_hide", Status(int32(r1)))
}

// IsVisible reports whether the window is currently visible.
func (w *Window) IsVisible() (bool, error) {
	ptr, release, err := w.acquireCall("zako_window_is_visible")
	if err != nil {
		return false, err
	}
	defer release()
	var visible uint8
	r1, _, _ := ffiCall(w.app.lib.syms.windowIsVisible, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&visible)))
	runtime.KeepAlive(&visible)
	if err := statusError("zako_window_is_visible", Status(int32(r1))); err != nil {
		return false, err
	}
	return visible != 0, nil
}

// Close requests that the window close (firing WinEventShouldClose).
func (w *Window) Close() error {
	ptr, release, err := w.acquireCall("zako_window_close")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowClose, ptr, uintptr(w.id))
	return statusError("zako_window_close", Status(int32(r1)))
}

// SetTitle updates the window title.
func (w *Window) SetTitle(title string) error {
	ptr, release, err := w.acquireCall("zako_window_set_title")
	if err != nil {
		return err
	}
	defer release()
	s := StrFromString(title)
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetTitle, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&s)))
	runtime.KeepAlive(title)
	runtime.KeepAlive(&s)
	return statusError("zako_window_set_title", Status(int32(r1)))
}

// SetBounds requests new window bounds in logical DIPs.
func (w *Window) SetBounds(bounds Rect) error {
	ptr, release, err := w.acquireCall("zako_window_set_bounds")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetBounds, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&bounds)))
	runtime.KeepAlive(&bounds)
	return statusError("zako_window_set_bounds", Status(int32(r1)))
}

// GetBounds returns the current window bounds in logical DIPs.
func (w *Window) GetBounds() (Rect, error) {
	ptr, release, err := w.acquireCall("zako_window_get_bounds")
	if err != nil {
		return Rect{}, err
	}
	defer release()
	var bounds Rect
	r1, _, _ := ffiCall(w.app.lib.syms.windowGetBounds, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&bounds)))
	runtime.KeepAlive(&bounds)
	if err := statusError("zako_window_get_bounds", Status(int32(r1))); err != nil {
		return Rect{}, err
	}
	return bounds, nil
}

// SetMinSize sets the minimum window size in logical DIPs.
func (w *Window) SetMinSize(size Size) error {
	ptr, release, err := w.acquireCall("zako_window_set_min_size")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetMinSize, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&size)))
	runtime.KeepAlive(&size)
	return statusError("zako_window_set_min_size", Status(int32(r1)))
}

// SetMaxSize sets the maximum window size in logical DIPs.
func (w *Window) SetMaxSize(size Size) error {
	ptr, release, err := w.acquireCall("zako_window_set_max_size")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetMaxSize, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&size)))
	runtime.KeepAlive(&size)
	return statusError("zako_window_set_max_size", Status(int32(r1)))
}

// SetResizable controls whether the window can be resized by the user.
func (w *Window) SetResizable(resizable bool) error {
	ptr, release, err := w.acquireCall("zako_window_set_resizable")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetResizable, ptr, uintptr(w.id), boolArg(resizable))
	return statusError("zako_window_set_resizable", Status(int32(r1)))
}

// Focus requests keyboard focus / activation for the window.
func (w *Window) Focus() error {
	ptr, release, err := w.acquireCall("zako_window_focus")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowFocus, ptr, uintptr(w.id))
	return statusError("zako_window_focus", Status(int32(r1)))
}

// Blur requests releasing focus from the window.
func (w *Window) Blur() error {
	ptr, release, err := w.acquireCall("zako_window_blur")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowBlur, ptr, uintptr(w.id))
	return statusError("zako_window_blur", Status(int32(r1)))
}

// IsFocused reports whether the window currently has keyboard focus.
func (w *Window) IsFocused() (bool, error) {
	ptr, release, err := w.acquireCall("zako_window_is_focused")
	if err != nil {
		return false, err
	}
	defer release()
	var focused uint8
	r1, _, _ := ffiCall(w.app.lib.syms.windowIsFocused, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&focused)))
	runtime.KeepAlive(&focused)
	if err := statusError("zako_window_is_focused", Status(int32(r1))); err != nil {
		return false, err
	}
	return focused != 0, nil
}

// Minimize minimizes the window.
func (w *Window) Minimize() error {
	ptr, release, err := w.acquireCall("zako_window_minimize")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowMinimize, ptr, uintptr(w.id))
	return statusError("zako_window_minimize", Status(int32(r1)))
}

// Maximize maximizes the window.
func (w *Window) Maximize() error {
	ptr, release, err := w.acquireCall("zako_window_maximize")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowMaximize, ptr, uintptr(w.id))
	return statusError("zako_window_maximize", Status(int32(r1)))
}

// Unmaximize unmaximizes the window.
func (w *Window) Unmaximize() error {
	ptr, release, err := w.acquireCall("zako_window_unmaximize")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowUnmaximize, ptr, uintptr(w.id))
	return statusError("zako_window_unmaximize", Status(int32(r1)))
}

// Restore restores the window from minimized/maximized state.
func (w *Window) Restore() error {
	ptr, release, err := w.acquireCall("zako_window_restore")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowRestore, ptr, uintptr(w.id))
	return statusError("zako_window_restore", Status(int32(r1)))
}

// SetFullscreen toggles fullscreen mode for the window.
func (w *Window) SetFullscreen(fullscreen bool) error {
	ptr, release, err := w.acquireCall("zako_window_set_fullscreen")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetFullscreen, ptr, uintptr(w.id), boolArg(fullscreen))
	return statusError("zako_window_set_fullscreen", Status(int32(r1)))
}

// SetAlwaysOnTop controls whether the window stays above regular windows.
func (w *Window) SetAlwaysOnTop(alwaysOnTop bool) error {
	ptr, release, err := w.acquireCall("zako_window_set_always_on_top")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetAlwaysOnTop, ptr, uintptr(w.id), boolArg(alwaysOnTop))
	return statusError("zako_window_set_always_on_top", Status(int32(r1)))
}

// SetSkipTaskbar controls whether the window is hidden from the taskbar/pager.
func (w *Window) SetSkipTaskbar(skipTaskbar bool) error {
	ptr, release, err := w.acquireCall("zako_window_set_skip_taskbar")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetSkipTaskbar, ptr, uintptr(w.id), boolArg(skipTaskbar))
	return statusError("zako_window_set_skip_taskbar", Status(int32(r1)))
}

// SetOpacity sets the window opacity (passed by pointer per C ABI v0).
func (w *Window) SetOpacity(opacity float64) error {
	ptr, release, err := w.acquireCall("zako_window_set_opacity")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetOpacity, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&opacity)))
	runtime.KeepAlive(&opacity)
	return statusError("zako_window_set_opacity", Status(int32(r1)))
}

// SetIgnoreMouseEvents enables or disables global mouse click-through for the window.
// Orthogonal to SetInputRegion: enabling ignore overrides the region without discarding it.
func (w *Window) SetIgnoreMouseEvents(ignore bool) error {
	ptr, release, err := w.acquireCall("zako_window_set_ignore_mouse_events")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowSetIgnoreMouse, ptr, uintptr(w.id), boolArg(ignore))
	return statusError("zako_window_set_ignore_mouse_events", Status(int32(r1)))
}

// IgnoresMouseEvents reports whether mouse events are currently ignored.
func (w *Window) IgnoresMouseEvents() (bool, error) {
	ptr, release, err := w.acquireCall("zako_window_ignores_mouse_events")
	if err != nil {
		return false, err
	}
	defer release()
	var ignore uint8
	r1, _, _ := ffiCall(w.app.lib.syms.windowIgnoresMouse, ptr, uintptr(w.id), uintptr(unsafe.Pointer(&ignore)))
	runtime.KeepAlive(&ignore)
	if err := statusError("zako_window_ignores_mouse_events", Status(int32(r1))); err != nil {
		return false, err
	}
	return ignore != 0, nil
}

// SetInputRegion updates the hit-testable input region of the window.
func (w *Window) SetInputRegion(region InputRegion) error {
	ptr, release, err := w.acquireCall("zako_window_set_input_region")
	if err != nil {
		return err
	}
	defer release()
	rects, full := region.rawArgs()
	var rectsPtr unsafe.Pointer
	if len(rects) > 0 {
		rectsPtr = unsafe.Pointer(unsafe.SliceData(rects))
	}
	r1, _, _ := ffiCall(
		w.app.lib.syms.windowSetInputRegion,
		ptr,
		uintptr(w.id),
		uintptr(rectsPtr),
		uintptr(len(rects)),
		uintptr(full),
	)
	runtime.KeepAlive(rects)
	return statusError("zako_window_set_input_region", Status(int32(r1)))
}

// StartDrag begins an interactive compositor move/drag operation.
func (w *Window) StartDrag() error {
	ptr, release, err := w.acquireCall("zako_window_start_drag")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowStartDrag, ptr, uintptr(w.id))
	return statusError("zako_window_start_drag", Status(int32(r1)))
}

// StartResize begins an interactive compositor resize operation along edge (Resize*).
func (w *Window) StartResize(edge uint32) error {
	ptr, release, err := w.acquireCall("zako_window_start_resize")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(w.app.lib.syms.windowStartResize, ptr, uintptr(w.id), uintptr(edge))
	return statusError("zako_window_start_resize", Status(int32(r1)))
}
