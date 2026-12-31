package zakochan

import (
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"unsafe"
)

const (
	envLibPath     = "ZAKOCHAN_LIB"
	defaultLibName = "libzakochan.so"
)

// Lib represents a loaded libzakochan.so shared library with all 73 C ABI v0
// symbols resolved (64 frozen core + 6 additive M2 Portal/Clipboard + 3
// additive M3 EGL window symbols).
type Lib struct {
	mu         sync.RWMutex
	handle     uintptr
	path       string
	closed     bool
	activeApps int
	syms       symbols
}

func (l *Lib) releaseApp() {
	if l == nil {
		return
	}
	l.mu.Lock()
	if l.activeApps > 0 {
		l.activeApps--
	}
	l.mu.Unlock()
}

type symbolEntry struct {
	name string
	dst  *uintptr
}

// symbols stores the resolved addresses of all 73 C ABI v0 exports
// (64 frozen core + 6 additive M2 Portal/Clipboard + 3 additive M3 EGL window).
type symbols struct {
	// Library info & memory management (4)
	abiVersion      uintptr
	buildFeatures   uintptr
	bytesFree       uintptr
	displayListFree uintptr

	// App lifecycle (10)
	appCreate             uintptr
	appDestroy            uintptr
	appRun                uintptr
	appStep               uintptr
	appIsMainThread       uintptr
	appSignal             uintptr
	appWake               uintptr
	appQuit               uintptr
	appThemeIsDark        uintptr
	appSetActivationToken uintptr

	// Screen (1)
	screenDisplays uintptr

	// Window & InputRegion (29)
	windowCreate         uintptr
	windowDestroy        uintptr
	windowShow           uintptr
	windowShowInactive   uintptr
	windowHide           uintptr
	windowIsVisible      uintptr
	windowClose          uintptr
	windowSetTitle       uintptr
	windowSetBounds      uintptr
	windowGetBounds      uintptr
	windowSetMinSize     uintptr
	windowSetMaxSize     uintptr
	windowSetResizable   uintptr
	windowFocus          uintptr
	windowBlur           uintptr
	windowIsFocused      uintptr
	windowMinimize       uintptr
	windowMaximize       uintptr
	windowUnmaximize     uintptr
	windowRestore        uintptr
	windowSetFullscreen  uintptr
	windowSetAlwaysOnTop uintptr
	windowSetSkipTaskbar uintptr
	windowSetOpacity     uintptr
	windowSetIgnoreMouse uintptr
	windowIgnoresMouse   uintptr
	windowSetInputRegion uintptr
	windowStartDrag      uintptr
	windowStartResize    uintptr

	// Surface & DamageSurface (7 core + 3 additive M3 EGL window)
	surfaceMetrics          uintptr
	surfaceRequestFrame     uintptr
	surfaceIsOccluded       uintptr
	surfacePresentDamage    uintptr
	surfaceSetCursor        uintptr
	surfaceSetTextInput     uintptr
	surfaceNativeHandles    uintptr
	surfaceEglWindowCreate  uintptr
	surfaceEglWindowResize  uintptr
	surfaceEglWindowDestroy uintptr

	// Tray (8)
	trayCreate         uintptr
	trayDestroy        uintptr
	traySetTooltip     uintptr
	traySetTitle       uintptr
	traySetVisible     uintptr
	traySetActivatable uintptr
	traySetMenuJSON    uintptr
	traySetIconRGBA    uintptr

	// Clipboard (6)
	clipboardWriteText uintptr
	clipboardWritePNG  uintptr
	clipboardReadText  uintptr
	clipboardReadPNG   uintptr
	clipboardFormats   uintptr
	clipboardClear     uintptr

	// XDG Desktop Portal (5, additive M2)
	portalOpenFile           uintptr
	portalSaveFile           uintptr
	portalOpenURI            uintptr
	portalShowNotification   uintptr
	portalRemoveNotification uintptr
}

func symbolTable(s *symbols) []symbolEntry {
	return []symbolEntry{
		// Library info & memory management (4)
		{"zako_abi_version", &s.abiVersion},
		{"zako_build_features", &s.buildFeatures},
		{"zako_bytes_free", &s.bytesFree},
		{"zako_display_list_free", &s.displayListFree},

		// App lifecycle (10)
		{"zako_app_create", &s.appCreate},
		{"zako_app_destroy", &s.appDestroy},
		{"zako_app_run", &s.appRun},
		{"zako_app_step", &s.appStep},
		{"zako_app_is_main_thread", &s.appIsMainThread},
		{"zako_app_signal", &s.appSignal},
		{"zako_app_wake", &s.appWake},
		{"zako_app_quit", &s.appQuit},
		{"zako_app_theme_is_dark", &s.appThemeIsDark},
		{"zako_app_set_activation_token", &s.appSetActivationToken},

		// Screen (1)
		{"zako_screen_displays", &s.screenDisplays},

		// Window & InputRegion (29)
		{"zako_window_create", &s.windowCreate},
		{"zako_window_destroy", &s.windowDestroy},
		{"zako_window_show", &s.windowShow},
		{"zako_window_show_inactive", &s.windowShowInactive},
		{"zako_window_hide", &s.windowHide},
		{"zako_window_is_visible", &s.windowIsVisible},
		{"zako_window_close", &s.windowClose},
		{"zako_window_set_title", &s.windowSetTitle},
		{"zako_window_set_bounds", &s.windowSetBounds},
		{"zako_window_get_bounds", &s.windowGetBounds},
		{"zako_window_set_min_size", &s.windowSetMinSize},
		{"zako_window_set_max_size", &s.windowSetMaxSize},
		{"zako_window_set_resizable", &s.windowSetResizable},
		{"zako_window_focus", &s.windowFocus},
		{"zako_window_blur", &s.windowBlur},
		{"zako_window_is_focused", &s.windowIsFocused},
		{"zako_window_minimize", &s.windowMinimize},
		{"zako_window_maximize", &s.windowMaximize},
		{"zako_window_unmaximize", &s.windowUnmaximize},
		{"zako_window_restore", &s.windowRestore},
		{"zako_window_set_fullscreen", &s.windowSetFullscreen},
		{"zako_window_set_always_on_top", &s.windowSetAlwaysOnTop},
		{"zako_window_set_skip_taskbar", &s.windowSetSkipTaskbar},
		{"zako_window_set_opacity", &s.windowSetOpacity},
		{"zako_window_set_ignore_mouse_events", &s.windowSetIgnoreMouse},
		{"zako_window_ignores_mouse_events", &s.windowIgnoresMouse},
		{"zako_window_set_input_region", &s.windowSetInputRegion},
		{"zako_window_start_drag", &s.windowStartDrag},
		{"zako_window_start_resize", &s.windowStartResize},

		// Surface & DamageSurface (7 core + 3 additive M3 EGL window)
		{"zako_surface_metrics", &s.surfaceMetrics},
		{"zako_surface_request_frame", &s.surfaceRequestFrame},
		{"zako_surface_is_occluded", &s.surfaceIsOccluded},
		{"zako_surface_present_damage", &s.surfacePresentDamage},
		{"zako_surface_set_cursor", &s.surfaceSetCursor},
		{"zako_surface_set_text_input", &s.surfaceSetTextInput},
		{"zako_surface_native_handles", &s.surfaceNativeHandles},
		{"zako_surface_egl_window_create", &s.surfaceEglWindowCreate},
		{"zako_surface_egl_window_resize", &s.surfaceEglWindowResize},
		{"zako_surface_egl_window_destroy", &s.surfaceEglWindowDestroy},

		// Tray (8)
		{"zako_tray_create", &s.trayCreate},
		{"zako_tray_destroy", &s.trayDestroy},
		{"zako_tray_set_tooltip", &s.traySetTooltip},
		{"zako_tray_set_title", &s.traySetTitle},
		{"zako_tray_set_visible", &s.traySetVisible},
		{"zako_tray_set_activatable", &s.traySetActivatable},
		{"zako_tray_set_menu_json", &s.traySetMenuJSON},
		{"zako_tray_set_icon_rgba", &s.traySetIconRGBA},

		// Clipboard (6)
		{"zako_clipboard_write_text", &s.clipboardWriteText},
		{"zako_clipboard_write_png", &s.clipboardWritePNG},
		{"zako_clipboard_read_text", &s.clipboardReadText},
		{"zako_clipboard_read_png", &s.clipboardReadPNG},
		{"zako_clipboard_formats", &s.clipboardFormats},
		{"zako_clipboard_clear", &s.clipboardClear},

		// XDG Desktop Portal (5, additive M2)
		{"zako_portal_open_file", &s.portalOpenFile},
		{"zako_portal_save_file", &s.portalSaveFile},
		{"zako_portal_open_uri", &s.portalOpenURI},
		{"zako_portal_show_notification", &s.portalShowNotification},
		{"zako_portal_remove_notification", &s.portalRemoveNotification},
	}
}

// Path returns the library path that was successfully loaded by Open.
func (l *Lib) Path() string {
	if l == nil {
		return ""
	}
	return l.path
}

// ABIVersion calls zako_abi_version() on the loaded library.
func (l *Lib) ABIVersion() uint32 {
	if l == nil {
		return 0
	}
	l.mu.RLock()
	defer l.mu.RUnlock()
	if l.closed || l.syms.abiVersion == 0 {
		return 0
	}
	r1, _, _ := ffiCall(l.syms.abiVersion)
	return uint32(r1)
}

// Features calls zako_build_features() and returns the Feature* bitmask.
func (l *Lib) Features() uint32 {
	if l == nil {
		return 0
	}
	l.mu.RLock()
	defer l.mu.RUnlock()
	if l.closed || l.syms.buildFeatures == 0 {
		return 0
	}
	r1, _, _ := ffiCall(l.syms.buildFeatures)
	return uint32(r1)
}

// HasFeature reports whether all bits in feature are enabled in l.Features().
func (l *Lib) HasFeature(feature uint32) bool {
	if feature == 0 {
		return false
	}
	return l.Features()&feature == feature
}

func (l *Lib) freeBytes(b *OwnedBytes) {
	if l == nil || b == nil {
		return
	}
	l.mu.RLock()
	defer l.mu.RUnlock()
	if l.closed || l.syms.bytesFree == 0 {
		return
	}
	ffiCall(l.syms.bytesFree, uintptr(unsafe.Pointer(b)))
	runtime.KeepAlive(b)
}

func (l *Lib) freeDisplayList(list *DisplayList) {
	if l == nil || list == nil {
		return
	}
	l.mu.RLock()
	defer l.mu.RUnlock()
	if l.closed || l.syms.displayListFree == 0 {
		return
	}
	ffiCall(l.syms.displayListFree, uintptr(unsafe.Pointer(list)))
	runtime.KeepAlive(list)
}

func candidateLibraryPaths(explicit string) []string {
	if explicit != "" {
		return []string{explicit}
	}
	var out []string
	seen := make(map[string]struct{}, 4)
	add := func(p string) {
		if p == "" {
			return
		}
		if _, ok := seen[p]; ok {
			return
		}
		seen[p] = struct{}{}
		out = append(out, p)
	}

	if env := strings.TrimSpace(os.Getenv(envLibPath)); env != "" {
		add(env)
	}
	add(defaultLibName)
	if exe, err := os.Executable(); err == nil && exe != "" {
		add(filepath.Join(filepath.Dir(exe), defaultLibName))
		if resolved, err := filepath.EvalSymlinks(exe); err == nil && resolved != "" {
			add(filepath.Join(filepath.Dir(resolved), defaultLibName))
		}
	}
	return out
}
