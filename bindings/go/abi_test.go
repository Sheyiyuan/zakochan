package zakochan

import (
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
		{"WindowConfig.Layer", unsafe.Offsetof(WindowConfig{}.Layer), 48},
		{"WindowConfig.Opacity", unsafe.Offsetof(WindowConfig{}.Opacity), 64},
		{"WindowConfig.HasBackgroundColor", unsafe.Offsetof(WindowConfig{}.HasBackgroundColor), 108},
		{"SurfaceEvent.TimeSeconds", unsafe.Offsetof(SurfaceEvent{}.TimeSeconds), 56},
		{"SurfaceEvent.Text", unsafe.Offsetof(SurfaceEvent{}.Text), 64},
		{"SurfaceEvent.CaretBeginByte", unsafe.Offsetof(SurfaceEvent{}.CaretBeginByte), 88},
		{"SurfaceEvent.CaretEndByte", unsafe.Offsetof(SurfaceEvent{}.CaretEndByte), 92},
		{"SurfaceEvent.Key", unsafe.Offsetof(SurfaceEvent{}.Key), 100},
		{"SurfaceEvent.ScrollPhase", unsafe.Offsetof(SurfaceEvent{}.ScrollPhase), 109},
		{"AppCallbacks.OnTrayEvent", unsafe.Offsetof(AppCallbacks{}.OnTrayEvent), 40},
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
