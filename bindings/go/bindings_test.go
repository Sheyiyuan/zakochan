package zakochan

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"sync"
	"testing"
	"unsafe"
)

func TestSymbolTableCompleteness(t *testing.T) {
	var s symbols
	table := symbolTable(&s)
	if len(table) != 73 {
		t.Fatalf("symbolTable len = %d, want 73", len(table))
	}

	seenNames := make(map[string]struct{}, len(table))
	seenPtrs := make(map[*uintptr]string, len(table))
	for _, e := range table {
		if e.name == "" {
			t.Fatalf("empty symbol name in table")
		}
		if e.dst == nil {
			t.Fatalf("nil dst pointer for symbol %q", e.name)
		}
		if _, dup := seenNames[e.name]; dup {
			t.Fatalf("duplicate symbol name %q", e.name)
		}
		seenNames[e.name] = struct{}{}
		if prev, dup := seenPtrs[e.dst]; dup {
			t.Fatalf("symbol %q aliases dst pointer of %q", e.name, prev)
		}
		seenPtrs[e.dst] = e.name
	}

	// Cross-check against crates/zako-ffi/include/zakochan.h when available in the repo.
	headerPath := filepath.Join("..", "..", "crates", "zako-ffi", "include", "zakochan.h")
	data, err := os.ReadFile(headerPath)
	if err != nil {
		return
	}
	re := regexp.MustCompile(`(?m)^(?:ZakoStatus|uint32_t|uint8_t|void)\s+(zako_[a-z0-9_]+)\s*\(`)
	matches := re.FindAllStringSubmatch(string(data), -1)
	if len(matches) != 73 {
		t.Fatalf("header %s declares %d zako_* functions, want 73", headerPath, len(matches))
	}
	headerSet := make(map[string]struct{}, len(matches))
	for _, m := range matches {
		name := m[1]
		headerSet[name] = struct{}{}
		if _, ok := seenNames[name]; !ok {
			t.Errorf("header symbol %q missing from Go symbolTable", name)
		}
	}
	for name := range seenNames {
		if _, ok := headerSet[name]; !ok {
			t.Errorf("Go symbolTable symbol %q not declared in %s", name, headerPath)
		}
	}
}

func TestStatusError(t *testing.T) {
	if err := StatusOK.Err(); err != nil {
		t.Fatalf("StatusOK.Err() = %v, want nil", err)
	}
	if err := statusError("zako_app_run", StatusOK); err != nil {
		t.Fatalf("statusError(OK) = %v, want nil", err)
	}

	cases := []struct {
		status Status
		target error
	}{
		{StatusInvalidArg, ErrInvalidArg},
		{StatusWrongThread, ErrWrongThread},
		{StatusNotFound, ErrNotFound},
		{StatusUnsupported, ErrUnsupported},
		{StatusNotImplemented, ErrNotImplemented},
		{StatusBackend, ErrBackend},
		{StatusABIMismatch, ErrABIMismatch},
		{StatusAlreadyRunning, ErrAlreadyRunning},
	}

	for _, tc := range cases {
		err := statusError("zako_test_op", tc.status)
		if !errors.Is(err, tc.target) {
			t.Errorf("errors.Is(%v, %v) = false, want true", err, tc.target)
		}
		for _, other := range cases {
			if other.status == tc.status {
				continue
			}
			if errors.Is(err, other.target) {
				t.Errorf("errors.Is(%v, %v) = true, want false", err, other.target)
			}
		}
		var se *StatusError
		if !errors.As(err, &se) {
			t.Fatalf("errors.As(%v, *StatusError) = false", err)
		}
		if se.Op != "zako_test_op" || se.Status != tc.status {
			t.Errorf("StatusError = %+v, want op=zako_test_op status=%v", se, tc.status)
		}
		if se.Error() == "" {
			t.Errorf("empty Error() string for %v", tc.status)
		}
	}

	unknown := statusError("zako_unknown", Status(-999))
	if unknown == nil || unknown.Error() == "" {
		t.Fatalf("unexpected error for unknown status: %v", unknown)
	}
	if errors.Is(unknown, ErrBackend) {
		t.Errorf("unknown status should not match ErrBackend")
	}
}

func TestCallbackRegistryRoutingAndRelease(t *testing.T) {
	reg := newCallbackRegistry()

	var appGot1 AppEventData
	var winGot1 WindowEventData
	var winID1 uint64
	var surfGot1 SurfaceEventData
	var surfWinID1 uint64
	var trayGot1 TrayEventData
	var trayID1 uint64

	id1 := reg.register(Callbacks{
		OnAppEvent: func(ev AppEventData) uint8 {
			appGot1 = ev
			return EventConsumed
		},
		OnWindowEvent: func(windowID uint64, ev WindowEventData) uint8 {
			winID1 = windowID
			winGot1 = ev
			return EventConsumed
		},
		OnSurfaceEvent: func(windowID uint64, ev SurfaceEventData) uint8 {
			surfWinID1 = windowID
			surfGot1 = ev
			return EventConsumed | EventHandled
		},
		OnTrayEvent: func(trayID uint64, ev TrayEventData) uint8 {
			trayID1 = trayID
			trayGot1 = ev
			return EventConsumed
		},
	})

	var app2Called bool
	id2 := reg.register(Callbacks{
		OnAppEvent: func(ev AppEventData) uint8 {
			app2Called = true
			return EventIgnored
		},
	})

	if id1 == 0 || id2 == 0 || id1 == id2 {
		t.Fatalf("expected distinct non-zero callback IDs, got id1=%d id2=%d", id1, id2)
	}
	if reg.len() != 2 {
		t.Fatalf("registry len = %d, want 2", reg.len())
	}

	// App event with mutable backing buffer to verify Go-side string copy.
	appTextBuf := []byte("dark-theme")
	rawAppEv := AppEvent{
		Kind:     AppEventThemeChanged,
		Flags:    AppEventFlagDark,
		Text:     Str{Ptr: unsafe.SliceData(appTextBuf), Len: uintptr(len(appTextBuf))},
		Reserved: 42,
	}
	if ret := reg.dispatchApp(id1, &rawAppEv); ret != EventConsumed {
		t.Fatalf("dispatchApp = %d, want %d", ret, EventConsumed)
	}
	appTextBuf[0] = 'X'
	if appGot1.Kind != AppEventThemeChanged || !appGot1.IsDark() || appGot1.Text != "dark-theme" || appGot1.Reserved != 42 {
		t.Fatalf("appGot1 = %+v, unexpected", appGot1)
	}
	if app2Called {
		t.Fatalf("app2 should not have been called for id1")
	}

	// AppEventOpenFiles with mutable buffer, spaces, and CJK paths.
	openFilesBuf := []byte("/tmp/hello world.png\n/tmp/中文 文档.txt\n\n")
	rawOpenEv := AppEvent{
		Kind: AppEventOpenFiles,
		Text: Str{Ptr: unsafe.SliceData(openFilesBuf), Len: uintptr(len(openFilesBuf))},
	}
	if ret := reg.dispatchApp(id1, &rawOpenEv); ret != EventConsumed {
		t.Fatalf("dispatchApp(OpenFiles) = %d, want %d", ret, EventConsumed)
	}
	openFilesBuf[0] = '!'
	gotFiles := appGot1.OpenFiles()
	if len(gotFiles) != 2 || gotFiles[0] != "/tmp/hello world.png" || gotFiles[1] != "/tmp/中文 文档.txt" {
		t.Fatalf("OpenFiles() = %q, want [/tmp/hello world.png /tmp/中文 文档.txt]", gotFiles)
	}
	if (AppEventData{Kind: AppEventThemeChanged, Text: "/tmp/a"}).OpenFiles() != nil {
		t.Fatalf("non-OpenFiles AppEventData.OpenFiles() should return nil")
	}

	// Window event.
	rawWinEv := WindowEvent{
		Kind:   WinEventResized,
		Bounds: Rect{X: 10, Y: 20, Width: 800, Height: 600},
	}
	if ret := reg.dispatchWindow(id1, 77, &rawWinEv); ret != EventConsumed {
		t.Fatalf("dispatchWindow = %d, want %d", ret, EventConsumed)
	}
	if winID1 != 77 || winGot1.Kind != WinEventResized || winGot1.Bounds != rawWinEv.Bounds {
		t.Fatalf("winGot1 = (id=%d, %+v), unexpected", winID1, winGot1)
	}

	// Surface event with UTF-8 preedit text and flags.
	imeBuf := []byte("中文输入")
	rawSurfEv := SurfaceEvent{
		Kind:           SurfEventTextComposition,
		Flags:          SurfFlagHasCaret | SurfFlagHasReplace | SurfFlagPrecise,
		X:              12.5,
		Y:              34.25,
		Scale:          1.5,
		RefreshHz:      120.0,
		Text:           Str{Ptr: unsafe.SliceData(imeBuf), Len: uintptr(len(imeBuf))},
		ReplaceStart:   1,
		ReplaceEnd:     3,
		CaretBeginByte: 0,
		CaretEndByte:   6,
		Key:            KeyA,
		Mods:           ModCtrl | ModShift,
		Button:         ButtonPrimary,
		PointerKind:    PointerMouse,
		ScrollPhase:    ScrollPhaseMoved,
	}
	if ret := reg.dispatchSurface(id1, 99, &rawSurfEv); ret != (EventConsumed | EventHandled) {
		t.Fatalf("dispatchSurface = %d, want %d", ret, EventConsumed|EventHandled)
	}
	imeBuf[0] = '!'
	if surfWinID1 != 99 || surfGot1.Text != "中文输入" || !surfGot1.HasCaret() || !surfGot1.HasReplace() || !surfGot1.Precise() || surfGot1.Repeat() {
		t.Fatalf("surfGot1 = (id=%d, %+v), unexpected", surfWinID1, surfGot1)
	}

	// Tray event with activation token.
	tokBuf := []byte("xdg-activation-token-123")
	rawTrayEv := TrayEvent{
		Kind:            TrayEventMenuItemClicked,
		MenuItemID:      5,
		ActivationToken: Str{Ptr: unsafe.SliceData(tokBuf), Len: uintptr(len(tokBuf))},
	}
	if ret := reg.dispatchTray(id1, 11, &rawTrayEv); ret != EventConsumed {
		t.Fatalf("dispatchTray = %d, want %d", ret, EventConsumed)
	}
	tokBuf[0] = '?'
	if trayID1 != 11 || trayGot1.MenuItemID != 5 || trayGot1.ActivationToken != "xdg-activation-token-123" {
		t.Fatalf("trayGot1 = (id=%d, %+v), unexpected", trayID1, trayGot1)
	}

	// Nil events, nil handlers on id2, and unknown IDs must safely return EventIgnored.
	if reg.dispatchApp(id1, nil) != EventIgnored ||
		reg.dispatchWindow(id1, 1, nil) != EventIgnored ||
		reg.dispatchSurface(id1, 1, nil) != EventIgnored ||
		reg.dispatchTray(id1, 1, nil) != EventIgnored {
		t.Fatalf("nil event must return EventIgnored")
	}
	if reg.dispatchWindow(id2, 1, &rawWinEv) != EventIgnored ||
		reg.dispatchSurface(id2, 1, &rawSurfEv) != EventIgnored ||
		reg.dispatchTray(id2, 1, &rawTrayEv) != EventIgnored {
		t.Fatalf("unset handler must return EventIgnored")
	}
	if reg.dispatchApp(999999, &rawAppEv) != EventIgnored {
		t.Fatalf("unknown userData must return EventIgnored")
	}

	// Unregister id1; id2 still works.
	reg.unregister(id1)
	if reg.len() != 1 {
		t.Fatalf("registry len after unregister = %d, want 1", reg.len())
	}
	if reg.dispatchApp(id1, &rawAppEv) != EventIgnored {
		t.Fatalf("unregistered id1 must return EventIgnored")
	}
	_ = reg.dispatchApp(id2, &rawAppEv)
	if !app2Called {
		t.Fatalf("id2 should still receive events after id1 is unregistered")
	}

	reg.unregister(id2)
	if reg.len() != 0 {
		t.Fatalf("registry len after second unregister = %d, want 0", reg.len())
	}
}

func TestGlobalCallbacksBudget(t *testing.T) {
	if runtime.GOOS != "linux" || (runtime.GOARCH != "amd64" && runtime.GOARCH != "arm64" && runtime.GOARCH != "loong64") {
		t.Skip("purego global callbacks only active on linux amd64/arm64/loong64")
	}

	a0, w0, s0, t0 := ensureGlobalCallbacks()
	if a0 == 0 || w0 == 0 || s0 == 0 || t0 == 0 {
		t.Fatalf("expected 4 non-zero global callbacks, got %#x %#x %#x %#x", a0, w0, s0, t0)
	}
	uniq := map[uintptr]struct{}{a0: {}, w0: {}, s0: {}, t0: {}}
	if len(uniq) != 4 {
		t.Fatalf("expected 4 distinct callback pointers, got %d unique", len(uniq))
	}

	// Concurrent calls must always return the exact same 4 pointers (sync.Once).
	var wg sync.WaitGroup
	for range 8 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			a, w, s, tr := ensureGlobalCallbacks()
			if a != a0 || w != w0 || s != s0 || tr != t0 {
				t.Errorf("global callbacks changed across calls")
			}
		}()
	}
	wg.Wait()
}

func TestConfigBuildersAndStructSize(t *testing.T) {
	// AppConfig
	appCfg := buildAppConfig(AppOptions{
		Background: true,
		Name:       "MyGoApp",
		AppID:      "dev.mygo.app",
	})
	if appCfg.StructSize != uint32(unsafe.Sizeof(AppConfig{})) {
		t.Errorf("AppConfig.StructSize = %d, want %d", appCfg.StructSize, unsafe.Sizeof(AppConfig{}))
	}
	if appCfg.Flags != AppFlagBackground || appCfg.Name.String() != "MyGoApp" || appCfg.AppID.String() != "dev.mygo.app" {
		t.Errorf("unexpected AppConfig: %+v", appCfg)
	}

	// WindowConfig + LayerConfig + FlyoutConfig
	var layerDst LayerConfig
	var flyoutDst FlyoutConfig
	winCfg := buildWindowConfig(WindowOptions{
		Flags: WinFrameless | WinTransparent,
		Title: "Overlay",
		AppID: "dev.mygo.overlay",
		Layer: &LayerOptions{
			Layer:         LayerTop,
			NamespaceName: "mygo-bar",
			DisplayID:     7,
			HasDisplayID:  true,
			Anchors:       AnchorTop | AnchorLeft | AnchorRight,
			ExclusiveZone: 32,
			Margins:       [4]int32{4, 8, 4, 8},
			Keyboard:      KeyboardOnDemand,
		},
		Flyout: &FlyoutOptions{
			ParentWindowID: 1,
			TrayID:         2,
			Anchor:         Rect{X: 100, Y: 20, Width: 24, Height: 24},
			Gap:            6,
			Side:           SideBottom,
			Align:          AlignCenter,
			Focusable:      true,
			Popover:        true,
		},
		Opacity:            0.85,
		HasOpacity:         true,
		Bounds:             Rect{X: 0, Y: 0, Width: 400, Height: 300},
		MinSize:            Size{Width: 200, Height: 100},
		MaxSize:            Size{Width: 1920, Height: 1080},
		BackgroundColor:    Color{R: 10, G: 20, B: 30, A: 255},
		HasBackgroundColor: true,
	}, &layerDst, &flyoutDst)

	if winCfg.StructSize != uint32(unsafe.Sizeof(WindowConfig{})) {
		t.Errorf("WindowConfig.StructSize = %d, want %d", winCfg.StructSize, unsafe.Sizeof(WindowConfig{}))
	}
	if winCfg.Flags&(WinFrameless|WinTransparent|WinHasOpacity) != (WinFrameless | WinTransparent | WinHasOpacity) {
		t.Errorf("WindowConfig.Flags = %#x, missing WinHasOpacity", winCfg.Flags)
	}
	if winCfg.HasBackgroundColor != 1 || winCfg.Title.String() != "Overlay" {
		t.Errorf("unexpected WindowConfig fields")
	}
	if winCfg.Layer == nil || winCfg.Layer.StructSize != uint32(unsafe.Sizeof(LayerConfig{})) {
		t.Fatalf("LayerConfig not populated or wrong StructSize")
	}
	if winCfg.Layer.NamespaceName.String() != "mygo-bar" || winCfg.Layer.HasDisplayID != 1 || winCfg.Layer.ExclusiveZone != 32 {
		t.Errorf("unexpected LayerConfig: %+v", *winCfg.Layer)
	}
	if winCfg.Flyout == nil || winCfg.Flyout.StructSize != uint32(unsafe.Sizeof(FlyoutConfig{})) {
		t.Fatalf("FlyoutConfig not populated or wrong StructSize")
	}
	if winCfg.Flyout.Side != SideBottom || winCfg.Flyout.Align != AlignCenter || winCfg.Flyout.Focusable != 1 || winCfg.Flyout.Popover != 1 {
		t.Errorf("unexpected FlyoutConfig: %+v", *winCfg.Flyout)
	}

	// TextInputConfig
	tiCfg := buildTextInputConfig(TextInputOptions{
		Active:          true,
		NoInputMethod:   false,
		Multiline:       true,
		Secure:          true,
		Caret:           RectF{X: 10, Y: 20, Width: 2, Height: 18},
		SurroundingText: "hello 世界",
		CursorByte:      6,
		AnchorByte:      12,
		KeyboardKind:    TextKeyboardURL,
		ReturnKeyKind:   ReturnKeySearch,
		CapitalizeKind:  CapitalizeWords,
		AutocorrectKind: AutocorrectOff,
	})
	if tiCfg.StructSize != uint32(unsafe.Sizeof(TextInputConfig{})) {
		t.Errorf("TextInputConfig.StructSize = %d, want %d", tiCfg.StructSize, unsafe.Sizeof(TextInputConfig{}))
	}
	wantTIFlags := TextInputActive | TextInputMultiline | TextInputSecure
	if tiCfg.Flags != wantTIFlags {
		t.Errorf("TextInputConfig.Flags = %#x, want %#x", tiCfg.Flags, wantTIFlags)
	}
	if tiCfg.SurroundingText.String() != "hello 世界" || tiCfg.CursorByte != 6 || tiCfg.AnchorByte != 12 {
		t.Errorf("unexpected TextInputConfig text/offsets")
	}

	// TrayConfig
	trayCfg := buildTrayConfig(TrayOptions{
		Visible:     true,
		Activatable: true,
		ID:          "mygo-tray",
		Tooltip:     "MyGo",
		Title:       "Status",
		MenuJSON:    `[{"id":1,"label":"Quit","enabled":true,"visible":true}]`,
	})
	if trayCfg.StructSize != uint32(unsafe.Sizeof(TrayConfig{})) {
		t.Errorf("TrayConfig.StructSize = %d, want %d", trayCfg.StructSize, unsafe.Sizeof(TrayConfig{}))
	}
	if trayCfg.Flags != (TrayVisible|TrayActivatable) || trayCfg.ID.String() != "mygo-tray" {
		t.Errorf("unexpected TrayConfig: %+v", trayCfg)
	}

	// FileDialogConfig (M2 additive)
	fdCfg := buildFileDialogConfig(FileDialogOptions{
		Title:       "Open Files",
		AcceptLabel: "Choose",
		Directory:   "/tmp",
		DefaultName: "report.png",
		FiltersSpec: "Images|*.png;image/webp",
		Multiple:    true,
		Folders:     true,
		Modal:       true,
	})
	if fdCfg.StructSize != uint32(unsafe.Sizeof(FileDialogConfig{})) {
		t.Errorf("FileDialogConfig.StructSize = %d, want %d", fdCfg.StructSize, unsafe.Sizeof(FileDialogConfig{}))
	}
	wantFDFlags := FileDialogMultiple | FileDialogFolders | FileDialogModal
	if fdCfg.Flags != wantFDFlags ||
		fdCfg.Title.String() != "Open Files" ||
		fdCfg.AcceptLabel.String() != "Choose" ||
		fdCfg.Directory.String() != "/tmp" ||
		fdCfg.DefaultName.String() != "report.png" ||
		fdCfg.FiltersSpec.String() != "Images|*.png;image/webp" {
		t.Errorf("unexpected FileDialogConfig: %+v", fdCfg)
	}

	// NotificationConfig (M2 additive)
	notifCfg := buildNotificationConfig(NotificationOptions{
		Flags: 0,
		ID:    "notif-1",
		Title: "下载完成",
		Body:  "report.pdf 已保存",
	})
	if notifCfg.StructSize != uint32(unsafe.Sizeof(NotificationConfig{})) {
		t.Errorf("NotificationConfig.StructSize = %d, want %d", notifCfg.StructSize, unsafe.Sizeof(NotificationConfig{}))
	}
	if notifCfg.ID.String() != "notif-1" || notifCfg.Title.String() != "下载完成" || notifCfg.Body.String() != "report.pdf 已保存" {
		t.Errorf("unexpected NotificationConfig: %+v", notifCfg)
	}

	// InputRegion helpers
	if rects, full := FullInputRegion().rawArgs(); full != 1 || rects != nil {
		t.Errorf("FullInputRegion = (%v, %d), want (nil, 1)", rects, full)
	}
	if rects, full := (InputRegion{FullSurface: true, Rects: []Rect{{Width: 10, Height: 10}}}).rawArgs(); full != 1 || rects != nil {
		t.Errorf("FullSurface with Rects should ignore rects, got (%v, %d)", rects, full)
	}
	if rects, full := EmptyInputRegion().rawArgs(); full != 0 || len(rects) != 0 {
		t.Errorf("EmptyInputRegion = (%v, %d), want (empty, 0)", rects, full)
	}
	r1 := Rect{X: 0, Y: 0, Width: 100, Height: 50}
	r2 := Rect{X: 10, Y: 60, Width: 80, Height: 40}
	if rects, full := RectsInputRegion(r1, r2).rawArgs(); full != 0 || len(rects) != 2 || rects[0] != r1 || rects[1] != r2 {
		t.Errorf("RectsInputRegion = (%v, %d), unexpected", rects, full)
	}
}

func TestTrayMenuJSONMarshaling(t *testing.T) {
	emptyJSON, err := MarshalTrayMenuJSON(nil)
	if err != nil || emptyJSON != "[]" {
		t.Fatalf("MarshalTrayMenuJSON(nil) = (%q, %v), want (\"[]\", nil)", emptyJSON, err)
	}

	items := []TrayMenuItem{
		{ID: 1, Kind: TrayMenuItemNormal, Label: "Show", Enabled: true, Visible: true},
		{ID: 2, Kind: TrayMenuItemSeparator, Visible: true},
		{ID: 5, Kind: TrayMenuItemNormal, Label: "Disabled Hidden", Enabled: false, Visible: false},
		{
			ID:      3,
			Kind:    TrayMenuItemSubmenu,
			Label:   "More",
			Enabled: true,
			Visible: true,
			Submenu: []TrayMenuItem{
				{ID: 4, Kind: TrayMenuItemCheckbox, Label: "Dark Mode", Enabled: true, Visible: true, Checked: true},
			},
		},
	}
	raw, err := MarshalTrayMenuJSON(items)
	if err != nil {
		t.Fatalf("MarshalTrayMenuJSON failed: %v", err)
	}
	// Verify canonical Rust TrayMenuNode schema keys and explicit false booleans
	// (preventing omitempty from silently reverting to Rust's default=true).
	var rawMaps []map[string]any
	if err := json.Unmarshal([]byte(raw), &rawMaps); err != nil {
		t.Fatalf("Unmarshal raw maps failed: %v", err)
	}
	if rawMaps[0]["type"] != "normal" {
		t.Fatalf("expected canonical \"type\" key, got %v", rawMaps[0])
	}
	if v, ok := rawMaps[2]["enabled"]; !ok || v != false {
		t.Fatalf("expected explicit \"enabled\":false, got %v (present=%v)", v, ok)
	}
	if v, ok := rawMaps[2]["visible"]; !ok || v != false {
		t.Fatalf("expected explicit \"visible\":false, got %v (present=%v)", v, ok)
	}
	if _, ok := rawMaps[3]["children"]; !ok {
		t.Fatalf("expected canonical \"children\" key, got %v", rawMaps[3])
	}
	var decoded []TrayMenuItem
	if err := json.Unmarshal([]byte(raw), &decoded); err != nil {
		t.Fatalf("Unmarshal failed: %v", err)
	}
	if len(decoded) != 4 || decoded[2].Enabled || decoded[2].Visible || len(decoded[3].Submenu) != 1 || !decoded[3].Submenu[0].Checked {
		t.Fatalf("roundtrip mismatch: %+v", decoded)
	}
}

func TestNilAndClosedGuards(t *testing.T) {
	var nilApp *App
	if nilApp.IsMainThread() {
		t.Errorf("nil App.IsMainThread() = true, want false")
	}
	if err := nilApp.Destroy(); err != nil {
		t.Errorf("nil App.Destroy() = %v, want nil", err)
	}
	if err := nilApp.Run(); !errors.Is(err, ErrInvalidArg) {
		t.Errorf("nil App.Run() = %v, want ErrInvalidArg", err)
	}

	closedApp := &App{lib: &Lib{}}
	if err := closedApp.Signal(); !errors.Is(err, ErrClosed) {
		t.Errorf("closed App.Signal() = %v, want ErrClosed", err)
	}
	if _, err := closedApp.Displays(); !errors.Is(err, ErrClosed) {
		t.Errorf("closed App.Displays() = %v, want ErrClosed", err)
	}
	if _, err := closedApp.ClipboardReadText(); !errors.Is(err, ErrClosed) {
		t.Errorf("closed App.ClipboardReadText() = %v, want ErrClosed", err)
	}
	if _, err := closedApp.ClipboardFormats(); !errors.Is(err, ErrClosed) {
		t.Errorf("closed App.ClipboardFormats() = %v, want ErrClosed", err)
	}
	if _, err := closedApp.PortalOpenFile(FileDialogOptions{}); !errors.Is(err, ErrClosed) {
		t.Errorf("closed App.PortalOpenFile() = %v, want ErrClosed", err)
	}
	if _, err := closedApp.PortalSaveFile(FileDialogOptions{}); !errors.Is(err, ErrClosed) {
		t.Errorf("closed App.PortalSaveFile() = %v, want ErrClosed", err)
	}
	if err := closedApp.PortalOpenURI("https://example.com"); !errors.Is(err, ErrClosed) {
		t.Errorf("closed App.PortalOpenURI() = %v, want ErrClosed", err)
	}
	if err := closedApp.PortalShowNotification(NotificationOptions{ID: "1", Title: "T"}); !errors.Is(err, ErrClosed) {
		t.Errorf("closed App.PortalShowNotification() = %v, want ErrClosed", err)
	}
	if err := closedApp.PortalRemoveNotification("1"); !errors.Is(err, ErrClosed) {
		t.Errorf("closed App.PortalRemoveNotification() = %v, want ErrClosed", err)
	}

	var nilWin *Window
	if err := nilWin.Show(); !errors.Is(err, ErrInvalidArg) {
		t.Errorf("nil Window.Show() = %v, want ErrInvalidArg", err)
	}
	if _, err := nilWin.CreateEglWindow(64, 64); !errors.Is(err, ErrInvalidArg) {
		t.Errorf("nil Window.CreateEglWindow() = %v, want ErrInvalidArg", err)
	}
	if err := nilWin.ResizeEglWindow(64, 64, 0, 0); !errors.Is(err, ErrInvalidArg) {
		t.Errorf("nil Window.ResizeEglWindow() = %v, want ErrInvalidArg", err)
	}
	if err := nilWin.DestroyEglWindow(); !errors.Is(err, ErrInvalidArg) {
		t.Errorf("nil Window.DestroyEglWindow() = %v, want ErrInvalidArg", err)
	}
	closedWin := &Window{app: closedApp, id: 1}
	if _, err := closedWin.CreateEglWindow(64, 64); !errors.Is(err, ErrClosed) {
		t.Errorf("closed Window.CreateEglWindow() = %v, want ErrClosed", err)
	}
	if err := closedWin.ResizeEglWindow(64, 64, 0, 0); !errors.Is(err, ErrClosed) {
		t.Errorf("closed Window.ResizeEglWindow() = %v, want ErrClosed", err)
	}
	if err := closedWin.DestroyEglWindow(); !errors.Is(err, ErrClosed) {
		t.Errorf("closed Window.DestroyEglWindow() = %v, want ErrClosed", err)
	}
	var nilTray *Tray
	if err := nilTray.SetTitle("x"); !errors.Is(err, ErrInvalidArg) {
		t.Errorf("nil Tray.SetTitle() = %v, want ErrInvalidArg", err)
	}
}

func TestDispatchCallbackRecoverPreventsPanicAcrossFFI(t *testing.T) {
	id := defaultCallbacks.register(Callbacks{
		OnAppEvent: func(AppEventData) uint8 {
			panic("boom app")
		},
		OnWindowEvent: func(uint64, WindowEventData) uint8 {
			panic("boom window")
		},
		OnSurfaceEvent: func(uint64, SurfaceEventData) uint8 {
			panic("boom surface")
		},
		OnTrayEvent: func(uint64, TrayEventData) uint8 {
			panic("boom tray")
		},
	})
	defer defaultCallbacks.unregister(id)

	if ret := dispatchAppEvent(id, &AppEvent{Kind: AppEventReady}); ret != EventIgnored {
		t.Fatalf("panicking dispatchAppEvent = %d, want EventIgnored", ret)
	}
	if ret := dispatchWindowEvent(id, 1, &WindowEvent{Kind: WinEventFocused}); ret != EventIgnored {
		t.Fatalf("panicking dispatchWindowEvent = %d, want EventIgnored", ret)
	}
	if ret := dispatchSurfaceEvent(id, 1, &SurfaceEvent{Kind: SurfEventFocus}); ret != EventIgnored {
		t.Fatalf("panicking dispatchSurfaceEvent = %d, want EventIgnored", ret)
	}
	if ret := dispatchTrayEvent(id, 1, &TrayEvent{Kind: TrayEventClicked}); ret != EventIgnored {
		t.Fatalf("panicking dispatchTrayEvent = %d, want EventIgnored", ret)
	}
	if defaultCallbacks.inCallback(id) {
		t.Fatalf("callback depth leaked after panic recovery")
	}
}

func TestCandidateLibraryPaths(t *testing.T) {
	t.Setenv("ZAKOCHAN_LIB", "/custom/path/libzakochan.so")
	explicit := candidateLibraryPaths("/explicit/libzakochan.so")
	if len(explicit) != 1 || explicit[0] != "/explicit/libzakochan.so" {
		t.Fatalf("explicit candidates = %v, want [/explicit/libzakochan.so]", explicit)
	}

	probed := candidateLibraryPaths("")
	if len(probed) < 2 {
		t.Fatalf("probed candidates too short: %v", probed)
	}
	if probed[0] != "/custom/path/libzakochan.so" {
		t.Errorf("probed[0] = %q, want ZAKOCHAN_LIB first", probed[0])
	}
	if probed[1] != "libzakochan.so" {
		t.Errorf("probed[1] = %q, want libzakochan.so second", probed[1])
	}
	if len(probed) >= 3 && filepath.Base(probed[2]) != "libzakochan.so" {
		t.Errorf("probed[2] = %q, want executable-adjacent libzakochan.so", probed[2])
	}
}

func TestOpenSharedLibraryIntegration(t *testing.T) {
	if runtime.GOOS != "linux" || (runtime.GOARCH != "amd64" && runtime.GOARCH != "arm64" && runtime.GOARCH != "loong64") {
		t.Skip("shared library integration test only runs on linux amd64/arm64/loong64")
	}

	var candidates []string
	if env := os.Getenv("ZAKOCHAN_LIB"); env != "" {
		candidates = append(candidates, env)
	}
	candidates = append(candidates,
		filepath.Join("..", "..", "target", "release", "libzakochan.so"),
		filepath.Join("..", "..", "target", "debug", "libzakochan.so"),
	)
	var soPath string
	for _, p := range candidates {
		if st, err := os.Stat(p); err == nil && !st.IsDir() {
			abs, err := filepath.Abs(p)
			if err == nil {
				soPath = abs
			} else {
				soPath = p
			}
			break
		}
	}
	if soPath == "" {
		t.Skip("libzakochan.so not found in ../../target/{debug,release}; skipping integration test")
	}

	lib, err := Open(soPath)
	if err != nil {
		t.Fatalf("Open(%q) failed: %v", soPath, err)
	}
	defer func() {
		if err := lib.Close(); err != nil {
			t.Errorf("Lib.Close() failed: %v", err)
		}
	}()

	if got := lib.ABIVersion(); got != ABIVersion {
		t.Fatalf("lib.ABIVersion() = %d, want %d", got, ABIVersion)
	}
	features := lib.Features()
	t.Logf("Loaded %s: ABI=%d features=%#x (SHM=%v WGPU=%v EGL=%v)",
		lib.Path(), lib.ABIVersion(), features,
		lib.HasFeature(FeatureSHM), lib.HasFeature(FeatureWGPU), lib.HasFeature(FeatureEGL))

	hasDisplay := os.Getenv("WAYLAND_DISPLAY") != "" || os.Getenv("DISPLAY") != ""
	isX11Backend := os.Getenv("ZAKO_BACKEND") == "x11" || (os.Getenv("ZAKO_BACKEND") == "" && os.Getenv("WAYLAND_DISPLAY") == "" && os.Getenv("DISPLAY") != "")
	if hasDisplay {
		runtime.LockOSThread()
		defer runtime.UnlockOSThread()

		app, err := lib.CreateApp(AppOptions{Name: "zakochan-go-m2-live", AppID: "com.sheyiyuan.zakochan.golive"}, Callbacks{})
		if err != nil {
			t.Fatalf("CreateApp failed: %v", err)
		}
		defer func() {
			if err := app.Destroy(); err != nil {
				t.Errorf("App.Destroy() failed: %v", err)
			}
		}()

		// Portal parameter validation without blocking GUI dialogs.
		if err := app.PortalOpenURI(""); !errors.Is(err, ErrInvalidArg) {
			t.Errorf("PortalOpenURI(\"\") = %v, want ErrInvalidArg", err)
		}
		if err := app.PortalOpenURI("not a valid uri :::"); !errors.Is(err, ErrInvalidArg) {
			t.Errorf("PortalOpenURI(invalid) = %v, want ErrInvalidArg", err)
		}
		if err := app.PortalShowNotification(NotificationOptions{ID: "", Title: "Hi"}); !errors.Is(err, ErrInvalidArg) {
			t.Errorf("PortalShowNotification(empty id) = %v, want ErrInvalidArg", err)
		}
		if err := app.PortalShowNotification(NotificationOptions{ID: "n1", Title: ""}); !errors.Is(err, ErrInvalidArg) {
			t.Errorf("PortalShowNotification(empty title) = %v, want ErrInvalidArg", err)
		}
		if err := app.PortalRemoveNotification(""); !errors.Is(err, ErrInvalidArg) {
			t.Errorf("PortalRemoveNotification(\"\") = %v, want ErrInvalidArg", err)
		}

		// Native Wayland clipboard self-read loopback + lightweight format probe.
		const sample = "你好 zakochan Go M2 剪贴板"
		if err := app.ClipboardWriteText(sample); err != nil {
			t.Fatalf("ClipboardWriteText failed: %v", err)
		}
		if mask, err := app.ClipboardFormats(); err != nil || mask&ClipboardFormatText == 0 {
			t.Fatalf("ClipboardFormats after WriteText = (%#x, %v), want ClipboardFormatText bit set", mask, err)
		}
		gotText, err := app.ClipboardReadText()
		if err != nil || gotText != sample {
			t.Fatalf("ClipboardReadText = (%q, %v), want (%q, nil)", gotText, err, sample)
		}
		samplePNG := []byte{0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a}
		if err := app.ClipboardWritePNG(samplePNG); err != nil {
			t.Fatalf("ClipboardWritePNG failed: %v", err)
		}
		if mask, err := app.ClipboardFormats(); err != nil || mask&ClipboardFormatPNG == 0 {
			t.Fatalf("ClipboardFormats after WritePNG = (%#x, %v), want ClipboardFormatPNG bit set", mask, err)
		}
		gotPNG, err := app.ClipboardReadPNG()
		if err != nil || string(gotPNG) != string(samplePNG) {
			t.Fatalf("ClipboardReadPNG = (%x, %v), want (%x, nil)", gotPNG, err, samplePNG)
		}
		if err := app.ClipboardClear(); err != nil {
			t.Fatalf("ClipboardClear failed: %v", err)
		}
		if mask, err := app.ClipboardFormats(); err != nil || mask != 0 {
			t.Fatalf("ClipboardFormats after Clear = (%#x, %v), want (0, nil)", mask, err)
		}

		// Additive M3 EGL window C ABI probe (works seamlessly on both shm-only and full variants).
		win, err := app.CreateWindow(WindowOptions{
			Flags:  WinFrameless | WinTransparent | WinResizable,
			Title:  "zakochan-go-m3-egl",
			Bounds: Rect{Width: 128, Height: 96},
		})
		if err != nil {
			t.Fatalf("CreateWindow failed: %v", err)
		}
		defer func() {
			_ = win.Destroy()
		}()
		if err := win.ShowInactive(); err != nil {
			t.Fatalf("ShowInactive failed: %v", err)
		}
		if !lib.HasFeature(FeatureEGL) || isX11Backend {
			if ptr, err := win.CreateEglWindow(128, 96); ptr != 0 || !errors.Is(err, ErrUnsupported) {
				t.Fatalf("CreateEglWindow (egl=%v x11=%v) = (%#x, %v), want (0, ErrUnsupported)", lib.HasFeature(FeatureEGL), isX11Backend, ptr, err)
			}
			if err := win.ResizeEglWindow(160, 120, 0, 0); !errors.Is(err, ErrUnsupported) {
				t.Fatalf("ResizeEglWindow (egl=%v x11=%v) = %v, want ErrUnsupported", lib.HasFeature(FeatureEGL), isX11Backend, err)
			}
			if err := win.DestroyEglWindow(); !errors.Is(err, ErrUnsupported) {
				t.Fatalf("DestroyEglWindow (egl=%v x11=%v) = %v, want ErrUnsupported", lib.HasFeature(FeatureEGL), isX11Backend, err)
			}
		} else {
			ptr, err := win.CreateEglWindow(128, 96)
			if err != nil || ptr == 0 {
				t.Fatalf("full CreateEglWindow = (%#x, %v), want non-zero pointer", ptr, err)
			}
			if dup, err := win.CreateEglWindow(128, 96); dup != 0 || !errors.Is(err, ErrAlreadyRunning) {
				t.Fatalf("duplicate CreateEglWindow = (%#x, %v), want (0, ErrAlreadyRunning)", dup, err)
			}
			if err := win.ResizeEglWindow(192, 144, 0, 0); err != nil {
				t.Fatalf("full ResizeEglWindow failed: %v", err)
			}
			if err := win.DestroyEglWindow(); err != nil {
				t.Fatalf("full DestroyEglWindow failed: %v", err)
			}
			// Re-create and verify Hide auto-destroys before wl_surface teardown.
			if ptr2, err := win.CreateEglWindow(128, 96); err != nil || ptr2 == 0 {
				t.Fatalf("re-CreateEglWindow = (%#x, %v), want non-zero pointer", ptr2, err)
			}
			if err := win.Hide(); err != nil {
				t.Fatalf("Hide failed: %v", err)
			}
			if err := win.ResizeEglWindow(128, 96, 0, 0); !errors.Is(err, ErrNotFound) {
				t.Fatalf("ResizeEglWindow after Hide = %v, want ErrNotFound", err)
			}
		}
	}
}
