package zakochan

import (
	"bytes"
	"testing"
	"unsafe"
)

func TestABIStructSizesLP64(t *testing.T) {
	if unsafe.Sizeof(uintptr(0)) != 8 {
		t.Skip("LP64 size check only applies on 64-bit targets")
	}

	checks := []struct {
		name      string
		gotSize   uintptr
		wantSize  uintptr
		gotAlign  uintptr
		wantAlign uintptr
	}{
		{"Str", unsafe.Sizeof(Str{}), 16, unsafe.Alignof(Str{}), 8},
		{"Bytes", unsafe.Sizeof(Bytes{}), 16, unsafe.Alignof(Bytes{}), 8},
		{"OwnedBytes", unsafe.Sizeof(OwnedBytes{}), 24, unsafe.Alignof(OwnedBytes{}), 8},
		{"Rect", unsafe.Sizeof(Rect{}), 16, unsafe.Alignof(Rect{}), 4},
		{"RectF", unsafe.Sizeof(RectF{}), 32, unsafe.Alignof(RectF{}), 8},
		{"Size", unsafe.Sizeof(Size{}), 8, unsafe.Alignof(Size{}), 4},
		{"Color", unsafe.Sizeof(Color{}), 4, unsafe.Alignof(Color{}), 1},
		{"DisplayInfo", unsafe.Sizeof(DisplayInfo{}), 80, unsafe.Alignof(DisplayInfo{}), 8},
		{"DisplayList", unsafe.Sizeof(DisplayList{}), 24, unsafe.Alignof(DisplayList{}), 8},
		{"LayerConfig", unsafe.Sizeof(LayerConfig{}), 64, unsafe.Alignof(LayerConfig{}), 8},
		{"FlyoutConfig", unsafe.Sizeof(FlyoutConfig{}), 48, unsafe.Alignof(FlyoutConfig{}), 8},
		{"WindowConfig", unsafe.Sizeof(WindowConfig{}), 112, unsafe.Alignof(WindowConfig{}), 8},
		{"SurfaceMetrics", unsafe.Sizeof(SurfaceMetrics{}), 32, unsafe.Alignof(SurfaceMetrics{}), 8},
		{"NativeHandles", unsafe.Sizeof(NativeHandles{}), 32, unsafe.Alignof(NativeHandles{}), 8},
		{"TextInputConfig", unsafe.Sizeof(TextInputConfig{}), 72, unsafe.Alignof(TextInputConfig{}), 8},
		{"TrayConfig", unsafe.Sizeof(TrayConfig{}), 72, unsafe.Alignof(TrayConfig{}), 8},
		{"AppEvent", unsafe.Sizeof(AppEvent{}), 32, unsafe.Alignof(AppEvent{}), 8},
		{"WindowEvent", unsafe.Sizeof(WindowEvent{}), 32, unsafe.Alignof(WindowEvent{}), 8},
		{"SurfaceEvent", unsafe.Sizeof(SurfaceEvent{}), 112, unsafe.Alignof(SurfaceEvent{}), 8},
		{"TrayEvent", unsafe.Sizeof(TrayEvent{}), 32, unsafe.Alignof(TrayEvent{}), 8},
		{"AppCallbacks", unsafe.Sizeof(AppCallbacks{}), 48, unsafe.Alignof(AppCallbacks{}), 8},
		{"AppConfig", unsafe.Sizeof(AppConfig{}), 40, unsafe.Alignof(AppConfig{}), 8},
		{"FileDialogConfig", unsafe.Sizeof(FileDialogConfig{}), 88, unsafe.Alignof(FileDialogConfig{}), 8},
		{"NotificationConfig", unsafe.Sizeof(NotificationConfig{}), 56, unsafe.Alignof(NotificationConfig{}), 8},
	}

	if len(checks) != 24 {
		t.Fatalf("expected 24 ABI struct layout checks, got %d", len(checks))
	}

	for _, tc := range checks {
		if tc.gotSize != tc.wantSize || tc.gotAlign != tc.wantAlign {
			t.Errorf("%s: (size=%d, align=%d), want (%d, %d)", tc.name, tc.gotSize, tc.gotAlign, tc.wantSize, tc.wantAlign)
		}
	}

	offsets := []struct {
		name string
		got  uintptr
		want uintptr
	}{
		{"DisplayInfo.Label", unsafe.Offsetof(DisplayInfo{}.Label), 24},
		{"DisplayInfo.Primary", unsafe.Offsetof(DisplayInfo{}.Primary), 77},
		{"LayerConfig.Margins", unsafe.Offsetof(LayerConfig{}.Margins), 40},
		{"LayerConfig.Keyboard", unsafe.Offsetof(LayerConfig{}.Keyboard), 56},
		{"FlyoutConfig.ParentWindowID", unsafe.Offsetof(FlyoutConfig{}.ParentWindowID), 8},
		{"FlyoutConfig.Popover", unsafe.Offsetof(FlyoutConfig{}.Popover), 47},
		{"WindowConfig.Layer", unsafe.Offsetof(WindowConfig{}.Layer), 48},
		{"WindowConfig.Opacity", unsafe.Offsetof(WindowConfig{}.Opacity), 64},
		{"WindowConfig.HasBackgroundColor", unsafe.Offsetof(WindowConfig{}.HasBackgroundColor), 108},
		{"NativeHandles.Display", unsafe.Offsetof(NativeHandles{}.Display), 8},
		{"TextInputConfig.SurroundingText", unsafe.Offsetof(TextInputConfig{}.SurroundingText), 40},
		{"TextInputConfig.AutocorrectKind", unsafe.Offsetof(TextInputConfig{}.AutocorrectKind), 67},
		{"TrayConfig.MenuJSON", unsafe.Offsetof(TrayConfig{}.MenuJSON), 56},
		{"SurfaceEvent.TimeSeconds", unsafe.Offsetof(SurfaceEvent{}.TimeSeconds), 56},
		{"SurfaceEvent.Text", unsafe.Offsetof(SurfaceEvent{}.Text), 64},
		{"SurfaceEvent.CaretBeginByte", unsafe.Offsetof(SurfaceEvent{}.CaretBeginByte), 88},
		{"SurfaceEvent.CaretEndByte", unsafe.Offsetof(SurfaceEvent{}.CaretEndByte), 92},
		{"SurfaceEvent.Key", unsafe.Offsetof(SurfaceEvent{}.Key), 100},
		{"SurfaceEvent.ScrollPhase", unsafe.Offsetof(SurfaceEvent{}.ScrollPhase), 109},
		{"AppCallbacks.OnTrayEvent", unsafe.Offsetof(AppCallbacks{}.OnTrayEvent), 40},
		{"AppConfig.AppID", unsafe.Offsetof(AppConfig{}.AppID), 24},
		{"FileDialogConfig.StructSize", unsafe.Offsetof(FileDialogConfig{}.StructSize), 0},
		{"FileDialogConfig.Flags", unsafe.Offsetof(FileDialogConfig{}.Flags), 4},
		{"FileDialogConfig.Title", unsafe.Offsetof(FileDialogConfig{}.Title), 8},
		{"FileDialogConfig.AcceptLabel", unsafe.Offsetof(FileDialogConfig{}.AcceptLabel), 24},
		{"FileDialogConfig.Directory", unsafe.Offsetof(FileDialogConfig{}.Directory), 40},
		{"FileDialogConfig.DefaultName", unsafe.Offsetof(FileDialogConfig{}.DefaultName), 56},
		{"FileDialogConfig.FiltersSpec", unsafe.Offsetof(FileDialogConfig{}.FiltersSpec), 72},
		{"NotificationConfig.StructSize", unsafe.Offsetof(NotificationConfig{}.StructSize), 0},
		{"NotificationConfig.Flags", unsafe.Offsetof(NotificationConfig{}.Flags), 4},
		{"NotificationConfig.ID", unsafe.Offsetof(NotificationConfig{}.ID), 8},
		{"NotificationConfig.Title", unsafe.Offsetof(NotificationConfig{}.Title), 24},
		{"NotificationConfig.Body", unsafe.Offsetof(NotificationConfig{}.Body), 40},
	}
	for _, tc := range offsets {
		if tc.got != tc.want {
			t.Errorf("offsetof(%s) = %d, want %d", tc.name, tc.got, tc.want)
		}
	}
}

func TestStrRoundTrip(t *testing.T) {
	const sample = "你好 zakochan"
	s := StrFromString(sample)
	if got := s.String(); got != sample {
		t.Fatalf("Str roundtrip = %q, want %q", got, sample)
	}
	if empty := StrFromString("").String(); empty != "" {
		t.Fatalf("empty Str = %q, want empty", empty)
	}
}

func TestBytesAndOwnedBytesRoundTrip(t *testing.T) {
	src := []byte{0x89, 'P', 'N', 'G', 0x0d, 0x0a}
	b := BytesFromSlice(src)
	if b.Ptr == nil || int(b.Len) != len(src) {
		t.Fatalf("BytesFromSlice = %+v, want non-nil len %d", b, len(src))
	}
	if empty := BytesFromSlice(nil); empty.Ptr != nil || empty.Len != 0 {
		t.Fatalf("empty BytesFromSlice = %+v, want zero", empty)
	}

	buf := append([]byte(nil), src...)
	owned := OwnedBytes{
		Ptr: unsafe.SliceData(buf),
		Len: uintptr(len(buf)),
		Cap: uintptr(cap(buf)),
	}
	copied := owned.CopyBytes()
	if !bytes.Equal(copied, src) {
		t.Fatalf("OwnedBytes.CopyBytes() = %x, want %x", copied, src)
	}
	// Mutating backing buffer must not affect the Go copy.
	buf[0] = 0x00
	if copied[0] != 0x89 {
		t.Fatalf("OwnedBytes.CopyBytes() aliased backing buffer")
	}

	txtBuf := []byte("clipboard utf-8 文本")
	ownedTxt := OwnedBytes{
		Ptr: unsafe.SliceData(txtBuf),
		Len: uintptr(len(txtBuf)),
		Cap: uintptr(cap(txtBuf)),
	}
	gotTxt := ownedTxt.String()
	txtBuf[0] = 'X'
	if gotTxt != "clipboard utf-8 文本" {
		t.Fatalf("OwnedBytes.String() = %q, want original UTF-8", gotTxt)
	}
	if (OwnedBytes{}).CopyBytes() != nil || (OwnedBytes{}).String() != "" {
		t.Fatalf("zero OwnedBytes should return nil/empty")
	}

	// Overflow length (> math.MaxInt) must safely return empty/nil instead of panicking.
	b0 := byte('A')
	hugeLen := ^uintptr(0)
	if got := (Str{Ptr: &b0, Len: hugeLen}).String(); got != "" {
		t.Fatalf("huge Str.String() = %q, want empty", got)
	}
	if got := (OwnedBytes{Ptr: &b0, Len: hugeLen}).CopyBytes(); got != nil {
		t.Fatalf("huge OwnedBytes.CopyBytes() = %v, want nil", got)
	}
	if got := (OwnedBytes{Ptr: &b0, Len: hugeLen}).String(); got != "" {
		t.Fatalf("huge OwnedBytes.String() = %q, want empty", got)
	}
}

func TestABIConstantsAlignment(t *testing.T) {
	if ABIVersion != 0 {
		t.Fatalf("ABIVersion = %d, want 0", ABIVersion)
	}
	if FeatureSHM != 1<<0 || FeatureWGPU != 1<<1 || FeatureEGL != 1<<2 {
		t.Errorf("unexpected Feature bitmask constants: SHM=%d WGPU=%d EGL=%d", FeatureSHM, FeatureWGPU, FeatureEGL)
	}
	if AppFlagBackground != 1<<0 {
		t.Errorf("AppFlagBackground = %d, want 1", AppFlagBackground)
	}
	if AppEventFlagDark != 1<<0 {
		t.Errorf("AppEventFlagDark = %d, want 1", AppEventFlagDark)
	}
	if NativeWayland != 1 {
		t.Errorf("NativeWayland = %d, want 1", NativeWayland)
	}

	// FlyoutSide & FlyoutAlign
	if SideBottom != 0 || SideTop != 1 || SideRight != 2 || SideLeft != 3 {
		t.Errorf("unexpected FlyoutSide constants")
	}
	if AlignStart != 0 || AlignCenter != 1 || AlignEnd != 2 {
		t.Errorf("unexpected FlyoutAlign constants")
	}

	// ResizeEdge (xdg_toplevel_resize_edge)
	resizeChecks := map[string][2]uint32{
		"None":        {ResizeNone, 0},
		"Top":         {ResizeTop, 1},
		"Bottom":      {ResizeBottom, 2},
		"Left":        {ResizeLeft, 4},
		"TopLeft":     {ResizeTopLeft, 5},
		"BottomLeft":  {ResizeBottomLeft, 6},
		"Right":       {ResizeRight, 8},
		"TopRight":    {ResizeTopRight, 9},
		"BottomRight": {ResizeBottomRight, 10},
	}
	for name, pair := range resizeChecks {
		if pair[0] != pair[1] {
			t.Errorf("Resize%s = %d, want %d", name, pair[0], pair[1])
		}
	}

	// TextInputFlags
	if TextInputActive != 1<<0 || TextInputNoInputMethod != 1<<1 ||
		TextInputMultiline != 1<<2 || TextInputSecure != 1<<3 {
		t.Errorf("unexpected TextInputFlags constants")
	}

	// ClipboardFormatMask & FileDialogFlags & AppEventOpenFiles (M2 additive)
	if ClipboardFormatText != 1<<0 || ClipboardFormatPNG != 1<<1 {
		t.Errorf("unexpected ClipboardFormatMask constants")
	}
	if FileDialogMultiple != 1<<0 || FileDialogFolders != 1<<1 || FileDialogModal != 1<<2 {
		t.Errorf("unexpected FileDialogFlags constants")
	}
	if AppEventOpenFiles != 7 {
		t.Errorf("AppEventOpenFiles = %d, want 7", AppEventOpenFiles)
	}

	// MouseButton, PointerKind, ScrollPhase
	if ButtonPrimary != 0 || ButtonSecondary != 1 || ButtonMiddle != 2 {
		t.Errorf("unexpected MouseButton constants")
	}
	if PointerMouse != 0 || PointerPen != 1 || PointerTouch != 2 {
		t.Errorf("unexpected PointerKind constants")
	}
	if ScrollPhaseNone != 0 || ScrollPhaseBegan != 1 || ScrollPhaseMoved != 2 ||
		ScrollPhaseEnded != 3 || ScrollPhaseCanceled != 4 {
		t.Errorf("unexpected ScrollPhase constants")
	}

	// CursorShape 0..30
	cursors := []uint8{
		CursorDefault, CursorPointer, CursorText, CursorMove,
		CursorResizeEW, CursorResizeNS, CursorResizeNWSE, CursorResizeNESW,
		CursorNotAllowed, CursorCrosshair, CursorGrab, CursorGrabbing,
		CursorResizeN, CursorResizeE, CursorResizeS, CursorResizeW,
		CursorResizeColumn, CursorResizeRow, CursorVerticalText, CursorCopy,
		CursorAlias, CursorContextMenu, CursorNone, CursorProgress,
		CursorWait, CursorHelp, CursorCell, CursorZoomIn,
		CursorZoomOut, CursorAllScroll, CursorNoDrop,
	}
	if len(cursors) != 31 {
		t.Fatalf("cursor count = %d, want 31", len(cursors))
	}
	for i, c := range cursors {
		if int(c) != i {
			t.Errorf("cursor[%d] = %d, want %d", i, c, i)
		}
	}

	// Key 0..77
	keyChecks := []struct {
		name string
		got  uint16
		want uint16
	}{
		{"Unknown", KeyUnknown, 0},
		{"Enter", KeyEnter, 1},
		{"Down", KeyDown, 15},
		{"F1", KeyF1, 16},
		{"F12", KeyF12, 27},
		{"Minus", KeyMinus, 28},
		{"ContextMenu", KeyContextMenu, 39},
		{"0", Key0, 40},
		{"9", Key9, 49},
		{"A", KeyA, 50},
		{"Z", KeyZ, 75},
		{"Back", KeyBack, 76},
		{"Forward", KeyForward, 77},
	}
	for _, tc := range keyChecks {
		if tc.got != tc.want {
			t.Errorf("Key%s = %d, want %d", tc.name, tc.got, tc.want)
		}
	}
}
