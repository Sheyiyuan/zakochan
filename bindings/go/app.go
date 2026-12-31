package zakochan

import (
	"fmt"
	"math"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"unsafe"
)

// AppEventData is a Go-owned copy of ZakoAppEvent delivered to Callbacks.OnAppEvent.
type AppEventData struct {
	Kind     uint32
	Flags    uint32
	Text     string
	Reserved uint64
}

// IsDark reports whether AppEventFlagDark is set (for AppEventThemeChanged).
func (e AppEventData) IsDark() bool {
	return e.Flags&AppEventFlagDark != 0
}

// OpenFiles decodes the '\n'-separated UTF-8 path list carried by AppEventOpenFiles.
func (e AppEventData) OpenFiles() []string {
	if e.Kind != AppEventOpenFiles || e.Text == "" {
		return nil
	}
	return splitLinesNonEmpty(e.Text)
}

func splitLinesNonEmpty(raw string) []string {
	if raw == "" {
		return nil
	}
	parts := strings.Split(raw, "\n")
	out := make([]string, 0, len(parts))
	for _, p := range parts {
		p = strings.TrimSuffix(p, "\r")
		if p != "" {
			out = append(out, p)
		}
	}
	if len(out) == 0 {
		return nil
	}
	return out
}

// WindowEventData is a Go-owned copy of ZakoWindowEvent delivered to Callbacks.OnWindowEvent.
type WindowEventData struct {
	Kind     uint32
	Bounds   Rect
	Reserved uint64
}

// SurfaceEventData is a Go-owned copy of ZakoSurfaceEvent delivered to Callbacks.OnSurfaceEvent.
type SurfaceEventData struct {
	Kind           uint32
	Flags          uint32
	X              float64
	Y              float64
	DX             float64
	DY             float64
	Scale          float64
	RefreshHz      float64
	TimeSeconds    float64
	Text           string
	ReplaceStart   int32
	ReplaceEnd     int32
	CaretBeginByte int32
	CaretEndByte   int32
	Clicks         uint32
	Key            uint16
	PhysicalKey    uint16
	KeyCode        uint16
	Mods           uint8
	Button         uint8
	PointerKind    uint8
	ScrollPhase    uint8
}

func (e SurfaceEventData) Repeat() bool     { return e.Flags&SurfFlagRepeat != 0 }
func (e SurfaceEventData) Precise() bool    { return e.Flags&SurfFlagPrecise != 0 }
func (e SurfaceEventData) Momentum() bool   { return e.Flags&SurfFlagMomentum != 0 }
func (e SurfaceEventData) HasReplace() bool { return e.Flags&SurfFlagHasReplace != 0 }
func (e SurfaceEventData) HasCaret() bool   { return e.Flags&SurfFlagHasCaret != 0 }
func (e SurfaceEventData) Canceled() bool   { return e.Flags&SurfFlagCanceled != 0 }

// TrayEventData is a Go-owned copy of ZakoTrayEvent delivered to Callbacks.OnTrayEvent.
type TrayEventData struct {
	Kind            uint32
	MenuItemID      int32
	ActivationToken string
	Reserved        uint64
}

// Callbacks holds Go event handlers invoked synchronously on the main thread.
// Any nil handler behaves as returning EventIgnored.
type Callbacks struct {
	OnAppEvent     func(ev AppEventData) uint8
	OnWindowEvent  func(windowID uint64, ev WindowEventData) uint8
	OnSurfaceEvent func(windowID uint64, ev SurfaceEventData) uint8
	OnTrayEvent    func(trayID uint64, ev TrayEventData) uint8
}

type callbackEntry struct {
	cb    Callbacks
	depth atomic.Int32
}

// callbackRegistry maps integer user_data handles (never Go pointers) to Callbacks.
type callbackRegistry struct {
	mu     sync.RWMutex
	nextID uintptr
	items  map[uintptr]*callbackEntry
}

func newCallbackRegistry() *callbackRegistry {
	return &callbackRegistry{
		items: make(map[uintptr]*callbackEntry),
	}
}

func (r *callbackRegistry) register(cb Callbacks) uintptr {
	entry := &callbackEntry{cb: cb}
	r.mu.Lock()
	defer r.mu.Unlock()
	r.nextID++
	if r.nextID == 0 {
		r.nextID = 1
	}
	id := r.nextID
	r.items[id] = entry
	return id
}

func (r *callbackRegistry) lookupEntry(id uintptr) *callbackEntry {
	if id == 0 {
		return nil
	}
	r.mu.RLock()
	entry := r.items[id]
	r.mu.RUnlock()
	return entry
}

func (r *callbackRegistry) lookup(id uintptr) *Callbacks {
	entry := r.lookupEntry(id)
	if entry == nil {
		return nil
	}
	return &entry.cb
}

func (r *callbackRegistry) inCallback(id uintptr) bool {
	entry := r.lookupEntry(id)
	return entry != nil && entry.depth.Load() > 0
}

func (r *callbackRegistry) unregister(id uintptr) {
	if id == 0 {
		return
	}
	r.mu.Lock()
	delete(r.items, id)
	r.mu.Unlock()
}

func (r *callbackRegistry) len() int {
	r.mu.RLock()
	n := len(r.items)
	r.mu.RUnlock()
	return n
}

var defaultCallbacks = newCallbackRegistry()

func dispatchAppEvent(userData uintptr, ev *AppEvent) (ret uint8) {
	defer func() {
		if recover() != nil {
			ret = EventIgnored
		}
	}()
	return defaultCallbacks.dispatchApp(userData, ev)
}

func dispatchWindowEvent(userData uintptr, windowID uint64, ev *WindowEvent) (ret uint8) {
	defer func() {
		if recover() != nil {
			ret = EventIgnored
		}
	}()
	return defaultCallbacks.dispatchWindow(userData, windowID, ev)
}

func dispatchSurfaceEvent(userData uintptr, windowID uint64, ev *SurfaceEvent) (ret uint8) {
	defer func() {
		if recover() != nil {
			ret = EventIgnored
		}
	}()
	return defaultCallbacks.dispatchSurface(userData, windowID, ev)
}

func dispatchTrayEvent(userData uintptr, trayID uint64, ev *TrayEvent) (ret uint8) {
	defer func() {
		if recover() != nil {
			ret = EventIgnored
		}
	}()
	return defaultCallbacks.dispatchTray(userData, trayID, ev)
}

func (r *callbackRegistry) dispatchApp(userData uintptr, ev *AppEvent) uint8 {
	if ev == nil {
		return EventIgnored
	}
	entry := r.lookupEntry(userData)
	if entry == nil || entry.cb.OnAppEvent == nil {
		return EventIgnored
	}
	entry.depth.Add(1)
	defer entry.depth.Add(-1)
	return entry.cb.OnAppEvent(AppEventData{
		Kind:     ev.Kind,
		Flags:    ev.Flags,
		Text:     ev.Text.String(),
		Reserved: ev.Reserved,
	})
}

func (r *callbackRegistry) dispatchWindow(userData uintptr, windowID uint64, ev *WindowEvent) uint8 {
	if ev == nil {
		return EventIgnored
	}
	entry := r.lookupEntry(userData)
	if entry == nil || entry.cb.OnWindowEvent == nil {
		return EventIgnored
	}
	entry.depth.Add(1)
	defer entry.depth.Add(-1)
	return entry.cb.OnWindowEvent(windowID, WindowEventData{
		Kind:     ev.Kind,
		Bounds:   ev.Bounds,
		Reserved: ev.Reserved,
	})
}

func (r *callbackRegistry) dispatchSurface(userData uintptr, windowID uint64, ev *SurfaceEvent) uint8 {
	if ev == nil {
		return EventIgnored
	}
	entry := r.lookupEntry(userData)
	if entry == nil || entry.cb.OnSurfaceEvent == nil {
		return EventIgnored
	}
	entry.depth.Add(1)
	defer entry.depth.Add(-1)
	return entry.cb.OnSurfaceEvent(windowID, SurfaceEventData{
		Kind:           ev.Kind,
		Flags:          ev.Flags,
		X:              ev.X,
		Y:              ev.Y,
		DX:             ev.DX,
		DY:             ev.DY,
		Scale:          ev.Scale,
		RefreshHz:      ev.RefreshHz,
		TimeSeconds:    ev.TimeSeconds,
		Text:           ev.Text.String(),
		ReplaceStart:   ev.ReplaceStart,
		ReplaceEnd:     ev.ReplaceEnd,
		CaretBeginByte: ev.CaretBeginByte,
		CaretEndByte:   ev.CaretEndByte,
		Clicks:         ev.Clicks,
		Key:            ev.Key,
		PhysicalKey:    ev.PhysicalKey,
		KeyCode:        ev.KeyCode,
		Mods:           ev.Mods,
		Button:         ev.Button,
		PointerKind:    ev.PointerKind,
		ScrollPhase:    ev.ScrollPhase,
	})
}

func (r *callbackRegistry) dispatchTray(userData uintptr, trayID uint64, ev *TrayEvent) uint8 {
	if ev == nil {
		return EventIgnored
	}
	entry := r.lookupEntry(userData)
	if entry == nil || entry.cb.OnTrayEvent == nil {
		return EventIgnored
	}
	entry.depth.Add(1)
	defer entry.depth.Add(-1)
	return entry.cb.OnTrayEvent(trayID, TrayEventData{
		Kind:            ev.Kind,
		MenuItemID:      ev.MenuItemID,
		ActivationToken: ev.ActivationToken.String(),
		Reserved:        ev.Reserved,
	})
}

// AppOptions configures zako_app_create.
type AppOptions struct {
	Background bool
	Name       string
	AppID      string
}

func buildAppConfig(opts AppOptions) AppConfig {
	var flags uint32
	if opts.Background {
		flags |= AppFlagBackground
	}
	return AppConfig{
		StructSize: uint32(unsafe.Sizeof(AppConfig{})),
		Flags:      flags,
		Name:       StrFromString(opts.Name),
		AppID:      StrFromString(opts.AppID),
	}
}

// Display is a Go-owned snapshot of a monitor returned by App.Displays.
type Display struct {
	ID          int64
	ScaleFactor float64
	RefreshHz   float64
	Label       string
	Bounds      Rect
	WorkArea    Rect
	Rotation    int32
	Internal    bool
	Primary     bool
}

const (
	appStateClosing   uint64 = 1 << 63
	appStateCountMask uint64 = ^appStateClosing
)

// App owns a native ZakoApp instance bound to the OS thread that called CreateApp.
type App struct {
	lib       *Lib
	handle    atomic.Uintptr
	cbID      uintptr
	callState atomic.Uint64 // bit 63 = closing, bits 0..62 = in-flight FFI calls
	loopDepth atomic.Int32  // active App.Run / App.Step invocations

	destroyMu sync.Mutex
	drainMu   sync.Mutex
	drained   chan struct{}
}

// CreateApp initializes a native ZakoApp on the calling OS thread.
// Callers should lock the goroutine with runtime.LockOSThread() beforehand.
func (l *Lib) CreateApp(opts AppOptions, cb Callbacks) (*App, error) {
	if l == nil {
		return nil, &StatusError{Op: "zako_app_create", Status: StatusInvalidArg}
	}
	l.mu.Lock()
	if l.closed || l.syms.appCreate == 0 {
		l.mu.Unlock()
		return nil, fmt.Errorf("zako_app_create: %w", ErrClosed)
	}
	l.activeApps++
	appCreateFn := l.syms.appCreate
	l.mu.Unlock()

	cbID := defaultCallbacks.register(cb)
	onApp, onWin, onSurf, onTray := ensureGlobalCallbacks()

	cfg := buildAppConfig(opts)
	cbs := AppCallbacks{
		StructSize:     uint32(unsafe.Sizeof(AppCallbacks{})),
		UserData:       cbID,
		OnAppEvent:     onApp,
		OnWindowEvent:  onWin,
		OnSurfaceEvent: onSurf,
		OnTrayEvent:    onTray,
	}

	var rawApp uintptr
	r1, _, _ := ffiCall(
		appCreateFn,
		uintptr(unsafe.Pointer(&cfg)),
		uintptr(unsafe.Pointer(&cbs)),
		uintptr(unsafe.Pointer(&rawApp)),
	)
	runtime.KeepAlive(opts.Name)
	runtime.KeepAlive(opts.AppID)
	runtime.KeepAlive(&cfg)
	runtime.KeepAlive(&cbs)
	runtime.KeepAlive(&rawApp)

	if err := statusError("zako_app_create", Status(int32(r1))); err != nil {
		defaultCallbacks.unregister(cbID)
		l.releaseApp()
		return nil, err
	}
	if rawApp == 0 {
		defaultCallbacks.unregister(cbID)
		l.releaseApp()
		return nil, &StatusError{Op: "zako_app_create", Status: StatusBackend}
	}

	app := &App{
		lib:  l,
		cbID: cbID,
	}
	app.handle.Store(rawApp)
	return app, nil
}

// acquireCall atomically registers an in-flight FFI call on this App, returning
// the native handle and an idempotent release function. It is re-entrant (so
// callbacks triggered inside Run/Step may freely invoke App/Window/Tray methods)
// and rejects new calls immediately once Destroy sets appStateClosing without
// RWMutex writer starvation.
func (a *App) acquireCall(op string) (uintptr, func(), error) {
	if a == nil || a.lib == nil {
		return 0, nil, &StatusError{Op: op, Status: StatusInvalidArg}
	}
	for {
		cur := a.callState.Load()
		if cur&appStateClosing != 0 {
			return 0, nil, fmt.Errorf("%s: %w", op, ErrClosed)
		}
		ptr := a.handle.Load()
		if ptr == 0 {
			return 0, nil, fmt.Errorf("%s: %w", op, ErrClosed)
		}
		if cur&appStateCountMask == appStateCountMask {
			return 0, nil, &StatusError{Op: op, Status: StatusBackend}
		}
		if a.callState.CompareAndSwap(cur, cur+1) {
			released := false
			release := func() {
				if released {
					return
				}
				released = true
				after := a.callState.Add(^uint64(0))
				if after == appStateClosing {
					a.drainMu.Lock()
					if ch := a.drained; ch != nil {
						a.drained = nil
						close(ch)
					}
					a.drainMu.Unlock()
				}
			}
			return ptr, release, nil
		}
	}
}

// Destroy tears down the ZakoApp on the main thread and releases its callback slot.
// Calling Destroy on an already-destroyed App is a no-op.
// Calling Destroy while Run/Step or an event callback is active returns ErrAlreadyRunning.
func (a *App) Destroy() error {
	if a == nil || a.lib == nil {
		return nil
	}
	a.destroyMu.Lock()
	defer a.destroyMu.Unlock()

	ptr := a.handle.Load()
	if ptr == 0 {
		return nil
	}
	if a.loopDepth.Load() > 0 || defaultCallbacks.inCallback(a.cbID) {
		return &StatusError{Op: "zako_app_destroy", Status: StatusAlreadyRunning}
	}
	// Pre-check main thread before latching closing so wrong-thread Destroy calls
	// fail fast without blocking or draining active callers.
	if a.lib.syms.appIsMainThread != 0 && !a.IsMainThread() {
		return &StatusError{Op: "zako_app_destroy", Status: StatusWrongThread}
	}

	ch := make(chan struct{})
	a.drainMu.Lock()
	a.drained = ch
	a.drainMu.Unlock()

	var inFlight uint64
	for {
		cur := a.callState.Load()
		if cur&appStateClosing != 0 {
			a.drainMu.Lock()
			a.drained = nil
			a.drainMu.Unlock()
			return nil
		}
		if a.callState.CompareAndSwap(cur, cur|appStateClosing) {
			inFlight = cur & appStateCountMask
			break
		}
	}

	if inFlight > 0 {
		<-ch
	}
	// Synchronize with any concurrent release goroutine finishing close(ch).
	a.drainMu.Lock()
	a.drained = nil
	a.drainMu.Unlock()

	r1, _, _ := ffiCall(a.lib.syms.appDestroy, ptr)
	if err := statusError("zako_app_destroy", Status(int32(r1))); err != nil {
		a.callState.Store(0)
		return err
	}
	a.handle.Store(0)
	if a.cbID != 0 {
		defaultCallbacks.unregister(a.cbID)
		a.cbID = 0
	}
	a.lib.releaseApp()
	return nil
}

// Run enters the native event loop until Quit is requested.
func (a *App) Run() error {
	if a == nil || a.lib == nil {
		return &StatusError{Op: "zako_app_run", Status: StatusInvalidArg}
	}
	a.loopDepth.Add(1)
	defer a.loopDepth.Add(-1)
	ptr, release, err := a.acquireCall("zako_app_run")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.appRun, ptr)
	return statusError("zako_app_run", Status(int32(r1)))
}

// Step blocks until at least one native event is processed or Wake is called.
func (a *App) Step() error {
	if a == nil || a.lib == nil {
		return &StatusError{Op: "zako_app_step", Status: StatusInvalidArg}
	}
	a.loopDepth.Add(1)
	defer a.loopDepth.Add(-1)
	ptr, release, err := a.acquireCall("zako_app_step")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.appStep, ptr)
	return statusError("zako_app_step", Status(int32(r1)))
}

// IsMainThread reports whether the calling OS thread owns this App. [thread-safe]
func (a *App) IsMainThread() bool {
	ptr, release, err := a.acquireCall("zako_app_is_main_thread")
	if err != nil {
		return false
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.appIsMainThread, ptr)
	return uint8(r1) != 0
}

// Signal schedules a coalesced AppEventDispatch callback on the main thread. [thread-safe]
func (a *App) Signal() error {
	ptr, release, err := a.acquireCall("zako_app_signal")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.appSignal, ptr)
	return statusError("zako_app_signal", Status(int32(r1)))
}

// Wake unblocks a pending Step call on the main thread. [thread-safe]
func (a *App) Wake() error {
	ptr, release, err := a.acquireCall("zako_app_wake")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.appWake, ptr)
	return statusError("zako_app_wake", Status(int32(r1)))
}

// Quit requests the event loop to exit. [thread-safe]
func (a *App) Quit() error {
	ptr, release, err := a.acquireCall("zako_app_quit")
	if err != nil {
		return err
	}
	defer release()
	r1, _, _ := ffiCall(a.lib.syms.appQuit, ptr)
	return statusError("zako_app_quit", Status(int32(r1)))
}

// ThemeIsDark queries the current portal dark theme preference.
func (a *App) ThemeIsDark() (bool, error) {
	ptr, release, err := a.acquireCall("zako_app_theme_is_dark")
	if err != nil {
		return false, err
	}
	defer release()
	var isDark uint8
	r1, _, _ := ffiCall(a.lib.syms.appThemeIsDark, ptr, uintptr(unsafe.Pointer(&isDark)))
	runtime.KeepAlive(&isDark)
	if err := statusError("zako_app_theme_is_dark", Status(int32(r1))); err != nil {
		return false, err
	}
	return isDark != 0, nil
}

// SetActivationToken stages an XDG activation token for the next show/focus request.
// Pass an empty string to clear the staged token.
func (a *App) SetActivationToken(token string) error {
	ptr, release, err := a.acquireCall("zako_app_set_activation_token")
	if err != nil {
		return err
	}
	defer release()
	if token == "" {
		r1, _, _ := ffiCall(a.lib.syms.appSetActivationToken, ptr, 0)
		return statusError("zako_app_set_activation_token", Status(int32(r1)))
	}
	s := StrFromString(token)
	r1, _, _ := ffiCall(a.lib.syms.appSetActivationToken, ptr, uintptr(unsafe.Pointer(&s)))
	runtime.KeepAlive(token)
	runtime.KeepAlive(&s)
	return statusError("zako_app_set_activation_token", Status(int32(r1)))
}

// Displays queries connected monitors and returns a Go-owned slice.
// The underlying Rust ZakoDisplayList is always released before returning.
func (a *App) Displays() ([]Display, error) {
	ptr, release, err := a.acquireCall("zako_screen_displays")
	if err != nil {
		return nil, err
	}
	defer release()
	var list DisplayList
	defer func() {
		if list.Items != nil || list.Cap != 0 {
			a.lib.freeDisplayList(&list)
		}
	}()

	r1, _, _ := ffiCall(a.lib.syms.screenDisplays, ptr, uintptr(unsafe.Pointer(&list)))
	runtime.KeepAlive(&list)
	if err := statusError("zako_screen_displays", Status(int32(r1))); err != nil {
		return nil, err
	}
	if list.Items == nil || list.Len == 0 || uint64(list.Len) > uint64(math.MaxInt) {
		return nil, nil
	}
	raw := unsafe.Slice(list.Items, int(list.Len))
	out := make([]Display, len(raw))
	for i, item := range raw {
		out[i] = Display{
			ID:          item.ID,
			ScaleFactor: item.ScaleFactor,
			RefreshHz:   item.RefreshHz,
			Label:       item.Label.String(),
			Bounds:      item.Bounds,
			WorkArea:    item.WorkArea,
			Rotation:    item.Rotation,
			Internal:    item.Internal != 0,
			Primary:     item.Primary != 0,
		}
	}
	return out, nil
}
