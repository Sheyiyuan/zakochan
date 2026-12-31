package zakochan

import (
	"encoding/json"
	"runtime"
	"unsafe"
)

// TrayMenuItemKind identifies the type of a tray menu entry in JSON serialization.
type TrayMenuItemKind string

const (
	TrayMenuItemNormal    TrayMenuItemKind = "normal"
	TrayMenuItemSeparator TrayMenuItemKind = "separator"
	TrayMenuItemSubmenu   TrayMenuItemKind = "submenu"
	TrayMenuItemCheckbox  TrayMenuItemKind = "checkbox"
	TrayMenuItemRadio     TrayMenuItemKind = "radio"
)

// TrayMenuItem is a JSON-serializable helper matching crates/zako-wayland/src/tray.rs
// TrayMenuNode (`id`, `type`, `label`, `enabled`, `visible`, `checked`, `children`).
// Enabled and Visible omit `omitempty` intentionally so `false` is always serialized
// explicitly instead of falling back to Rust's `default = true`.
type TrayMenuItem struct {
	ID      int32            `json:"id"`
	Kind    TrayMenuItemKind `json:"type,omitempty"`
	Label   string           `json:"label,omitempty"`
	Enabled bool             `json:"enabled"`
	Visible bool             `json:"visible"`
	Checked bool             `json:"checked,omitempty"`
	Submenu []TrayMenuItem   `json:"children,omitempty"`
}

// MarshalTrayMenuJSON encodes tray menu items as a UTF-8 JSON array string.
func MarshalTrayMenuJSON(items []TrayMenuItem) (string, error) {
	if len(items) == 0 {
		return "[]", nil
	}
	data, err := json.Marshal(items)
	if err != nil {
		return "", err
	}
	return string(data), nil
}

// TrayOptions configures zako_tray_create.
type TrayOptions struct {
	Visible     bool
	Activatable bool
	ID          string
	Tooltip     string
	Title       string
	MenuJSON    string
}

func buildTrayConfig(opts TrayOptions) TrayConfig {
	var flags uint32
	if opts.Visible {
		flags |= TrayVisible
	}
	if opts.Activatable {
		flags |= TrayActivatable
	}
	return TrayConfig{
		StructSize: uint32(unsafe.Sizeof(TrayConfig{})),
		Flags:      flags,
		ID:         StrFromString(opts.ID),
		Tooltip:    StrFromString(opts.Tooltip),
		Title:      StrFromString(opts.Title),
		MenuJSON:   StrFromString(opts.MenuJSON),
	}
}

// Tray is a handle to a StatusNotifierItem tray icon owned by an App.
type Tray struct {
	app *App
	id  uint64
}

// Tray returns a handle for an existing tray ID (e.g. received in callbacks).
func (a *App) Tray(trayID uint64) *Tray {
	return &Tray{app: a, id: trayID}
}

// ID returns the native tray identifier.
func (t *Tray) ID() uint64 {
	if t == nil {
		return 0
	}
	return t.id
}

// App returns the owning App.
func (t *Tray) App() *App {
	if t == nil {
		return nil
	}
	return t.app
}

// CreateTray registers a StatusNotifierItem tray icon.
func (a *App) CreateTray(opts TrayOptions) (*Tray, error) {
	ptr, release, err := a.acquireCall("zako_tray_create")
	if err != nil {
		return nil, err
	}
	defer release()
	cfg := buildTrayConfig(opts)
	var trayID uint64
	r1, _, _ := ffiCall(
		a.lib.syms.trayCreate,
		ptr,
		uintptr(unsafe.Pointer(&cfg)),
		uintptr(unsafe.Pointer(&trayID)),
	)
	runtime.KeepAlive(opts.ID)
	runtime.KeepAlive(opts.Tooltip)
	runtime.KeepAlive(opts.Title)
	runtime.KeepAlive(opts.MenuJSON)
	runtime.KeepAlive(&cfg)
	runtime.KeepAlive(&trayID)
	if err := statusError("zako_tray_create", Status(int32(r1))); err != nil {
		return nil, err
	}
	return &Tray{app: a, id: trayID}, nil
}

// DestroyTray destroys a tray icon by ID.
func (a *App) DestroyTray(trayID uint64) error {
	ptr, release, err := a.acquireCall("zako_tray_destroy")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.trayDestroy, ptr, uintptr(trayID))
	return statusError("zako_tray_destroy", Status(int32(r1)))
}

// SetTrayTooltip updates the tooltip of a tray icon.
func (a *App) SetTrayTooltip(trayID uint64, tooltip string) error {
	ptr, release, err := a.acquireCall("zako_tray_set_tooltip")
	if err != nil {
		return err
	}
	defer release()
	s := StrFromString(tooltip)
	r1, _, _ := ffiCall(a.lib.syms.traySetTooltip, ptr, uintptr(trayID), uintptr(unsafe.Pointer(&s)))
	runtime.KeepAlive(tooltip)
	runtime.KeepAlive(&s)
	return statusError("zako_tray_set_tooltip", Status(int32(r1)))
}

// SetTrayTitle updates the title of a tray icon.
func (a *App) SetTrayTitle(trayID uint64, title string) error {
	ptr, release, err := a.acquireCall("zako_tray_set_title")
	if err != nil {
		return err
	}
	defer release()
	s := StrFromString(title)
	r1, _, _ := ffiCall(a.lib.syms.traySetTitle, ptr, uintptr(trayID), uintptr(unsafe.Pointer(&s)))
	runtime.KeepAlive(title)
	runtime.KeepAlive(&s)
	return statusError("zako_tray_set_title", Status(int32(r1)))
}

// SetTrayVisible shows or hides a tray icon.
func (a *App) SetTrayVisible(trayID uint64, visible bool) error {
	ptr, release, err := a.acquireCall("zako_tray_set_visible")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.traySetVisible, ptr, uintptr(trayID), boolArg(visible))
	return statusError("zako_tray_set_visible", Status(int32(r1)))
}

// SetTrayActivatable controls whether the tray icon accepts activation clicks.
func (a *App) SetTrayActivatable(trayID uint64, activatable bool) error {
	ptr, release, err := a.acquireCall("zako_tray_set_activatable")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.traySetActivatable, ptr, uintptr(trayID), boolArg(activatable))
	return statusError("zako_tray_set_activatable", Status(int32(r1)))
}

// SetTrayMenuJSON updates a tray icon's menu from a JSON payload.
func (a *App) SetTrayMenuJSON(trayID uint64, menuJSON string) error {
	ptr, release, err := a.acquireCall("zako_tray_set_menu_json")
	if err != nil {
		return err
	}
	defer release()
	s := StrFromString(menuJSON)
	r1, _, _ := ffiCall(a.lib.syms.traySetMenuJSON, ptr, uintptr(trayID), uintptr(unsafe.Pointer(&s)))
	runtime.KeepAlive(menuJSON)
	runtime.KeepAlive(&s)
	return statusError("zako_tray_set_menu_json", Status(int32(r1)))
}

// SetTrayIconRGBA updates a tray icon's RGBA pixel buffer (PixelPremulRGBA8 or
// PixelStraightRGBA8). Pass nil/empty pixels with width=0, height=0 to clear.
func (a *App) SetTrayIconRGBA(trayID uint64, pixels []byte, width, height, pixelFormat uint32) error {
	ptr, release, err := a.acquireCall("zako_tray_set_icon_rgba")
	if err != nil {
		return err
	}
	defer release()
	var pixelsPtr unsafe.Pointer
	if len(pixels) > 0 {
		pixelsPtr = unsafe.Pointer(unsafe.SliceData(pixels))
	}
	r1, _, _ := ffiCall(
		a.lib.syms.traySetIconRGBA,
		ptr,
		uintptr(trayID),
		uintptr(pixelsPtr),
		uintptr(len(pixels)),
		uintptr(width),
		uintptr(height),
		uintptr(pixelFormat),
	)
	runtime.KeepAlive(pixels)
	return statusError("zako_tray_set_icon_rgba", Status(int32(r1)))
}

// Destroy destroys this tray icon.
func (t *Tray) Destroy() error {
	if t == nil || t.app == nil {
		return &StatusError{Op: "zako_tray_destroy", Status: StatusInvalidArg}
	}
	return t.app.DestroyTray(t.id)
}

// SetTooltip updates this tray icon's tooltip.
func (t *Tray) SetTooltip(tooltip string) error {
	if t == nil || t.app == nil {
		return &StatusError{Op: "zako_tray_set_tooltip", Status: StatusInvalidArg}
	}
	return t.app.SetTrayTooltip(t.id, tooltip)
}

// SetTitle updates this tray icon's title.
func (t *Tray) SetTitle(title string) error {
	if t == nil || t.app == nil {
		return &StatusError{Op: "zako_tray_set_title", Status: StatusInvalidArg}
	}
	return t.app.SetTrayTitle(t.id, title)
}

// SetVisible shows or hides this tray icon.
func (t *Tray) SetVisible(visible bool) error {
	if t == nil || t.app == nil {
		return &StatusError{Op: "zako_tray_set_visible", Status: StatusInvalidArg}
	}
	return t.app.SetTrayVisible(t.id, visible)
}

// SetActivatable controls whether this tray icon accepts activation clicks.
func (t *Tray) SetActivatable(activatable bool) error {
	if t == nil || t.app == nil {
		return &StatusError{Op: "zako_tray_set_activatable", Status: StatusInvalidArg}
	}
	return t.app.SetTrayActivatable(t.id, activatable)
}

// SetMenuJSON updates this tray icon's menu from raw JSON.
func (t *Tray) SetMenuJSON(menuJSON string) error {
	if t == nil || t.app == nil {
		return &StatusError{Op: "zako_tray_set_menu_json", Status: StatusInvalidArg}
	}
	return t.app.SetTrayMenuJSON(t.id, menuJSON)
}

// SetMenu marshals items as JSON and updates this tray icon's menu.
func (t *Tray) SetMenu(items []TrayMenuItem) error {
	encoded, err := MarshalTrayMenuJSON(items)
	if err != nil {
		return err
	}
	return t.SetMenuJSON(encoded)
}

// SetIconRGBA updates this tray icon's RGBA pixel buffer.
func (t *Tray) SetIconRGBA(pixels []byte, width, height, pixelFormat uint32) error {
	if t == nil || t.app == nil {
		return &StatusError{Op: "zako_tray_set_icon_rgba", Status: StatusInvalidArg}
	}
	return t.app.SetTrayIconRGBA(t.id, pixels, width, height, pixelFormat)
}

// ClearIcon clears this tray icon's image.
func (t *Tray) ClearIcon() error {
	return t.SetIconRGBA(nil, 0, 0, PixelPremulRGBA8)
}

// ClipboardWriteText writes UTF-8 text to the system clipboard.
func (a *App) ClipboardWriteText(text string) error {
	ptr, release, err := a.acquireCall("zako_clipboard_write_text")
	if err != nil {
		return err
	}
	defer release()
	s := StrFromString(text)
	r1, _, _ := ffiCall(a.lib.syms.clipboardWriteText, ptr, uintptr(unsafe.Pointer(&s)))
	runtime.KeepAlive(text)
	runtime.KeepAlive(&s)
	return statusError("zako_clipboard_write_text", Status(int32(r1)))
}

// ClipboardWritePNG writes PNG image bytes to the system clipboard.
func (a *App) ClipboardWritePNG(png []byte) error {
	ptr, release, err := a.acquireCall("zako_clipboard_write_png")
	if err != nil {
		return err
	}
	defer release()
	b := BytesFromSlice(png)
	r1, _, _ := ffiCall(a.lib.syms.clipboardWritePNG, ptr, uintptr(unsafe.Pointer(&b)))
	runtime.KeepAlive(png)
	runtime.KeepAlive(&b)
	return statusError("zako_clipboard_write_png", Status(int32(r1)))
}

// ClipboardReadText reads UTF-8 text from the system clipboard as a Go-owned string.
// The underlying Rust OwnedBytes buffer is always released before returning.
func (a *App) ClipboardReadText() (string, error) {
	ptr, release, err := a.acquireCall("zako_clipboard_read_text")
	if err != nil {
		return "", err
	}
	defer release()
	var out OwnedBytes
	defer func() {
		if out.Ptr != nil || out.Cap != 0 {
			a.lib.freeBytes(&out)
		}
	}()
	r1, _, _ := ffiCall(a.lib.syms.clipboardReadText, ptr, uintptr(unsafe.Pointer(&out)))
	runtime.KeepAlive(&out)
	if err := statusError("zako_clipboard_read_text", Status(int32(r1))); err != nil {
		return "", err
	}
	return out.String(), nil
}

// ClipboardReadPNG reads PNG image bytes from the system clipboard as a Go-owned slice.
// The underlying Rust OwnedBytes buffer is always released before returning.
func (a *App) ClipboardReadPNG() ([]byte, error) {
	ptr, release, err := a.acquireCall("zako_clipboard_read_png")
	if err != nil {
		return nil, err
	}
	defer release()
	var out OwnedBytes
	defer func() {
		if out.Ptr != nil || out.Cap != 0 {
			a.lib.freeBytes(&out)
		}
	}()
	r1, _, _ := ffiCall(a.lib.syms.clipboardReadPNG, ptr, uintptr(unsafe.Pointer(&out)))
	runtime.KeepAlive(&out)
	if err := statusError("zako_clipboard_read_png", Status(int32(r1))); err != nil {
		return nil, err
	}
	return out.CopyBytes(), nil
}

// ClipboardFormats probes the available clipboard format categories as a
// ClipboardFormat* bitmask without performing pipe I/O.
func (a *App) ClipboardFormats() (uint32, error) {
	ptr, release, err := a.acquireCall("zako_clipboard_formats")
	if err != nil {
		return 0, err
	}
	defer release()
	var mask uint32
	r1, _, _ := ffiCall(a.lib.syms.clipboardFormats, ptr, uintptr(unsafe.Pointer(&mask)))
	runtime.KeepAlive(&mask)
	if err := statusError("zako_clipboard_formats", Status(int32(r1))); err != nil {
		return 0, err
	}
	return mask, nil
}

// ClipboardClear clears the system clipboard selection owned by this application.
func (a *App) ClipboardClear() error {
	ptr, release, err := a.acquireCall("zako_clipboard_clear")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.clipboardClear, ptr)
	return statusError("zako_clipboard_clear", Status(int32(r1)))
}
