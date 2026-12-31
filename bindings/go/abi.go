// Package zakochan defines Go ABI v0 structures, constants, and status codes
// matching crates/zako-ffi/include/zakochan.h for zero-cgo (purego) bindings.
package zakochan

import (
	"structs"
	"unsafe"
)

const (
	ABIVersion uint32 = 0

	FeatureSHM  uint32 = 1 << 0
	FeatureWGPU uint32 = 1 << 1
	FeatureEGL  uint32 = 1 << 2
)

type Status int32

const (
	StatusOK             Status = 0
	StatusInvalidArg     Status = -1
	StatusWrongThread    Status = -2
	StatusNotFound       Status = -3
	StatusUnsupported    Status = -4
	StatusNotImplemented Status = -5
	StatusBackend        Status = -6
	StatusABIMismatch    Status = -7
	StatusAlreadyRunning Status = -8
)

const (
	PixelPremulBGRA8   uint32 = 0
	PixelPremulRGBA8   uint32 = 1
	PixelStraightRGBA8 uint32 = 2
)

const (
	LayerBackground uint32 = 0
	LayerBottom     uint32 = 1
	LayerTop        uint32 = 2
	LayerOverlay    uint32 = 3
)

const (
	AnchorTop    uint32 = 1 << 0
	AnchorBottom uint32 = 1 << 1
	AnchorLeft   uint32 = 1 << 2
	AnchorRight  uint32 = 1 << 3
)

const (
	KeyboardNone      uint32 = 0
	KeyboardExclusive uint32 = 1
	KeyboardOnDemand  uint32 = 2
)

const (
	WinResizable              uint32 = 1 << 0
	WinFocusable              uint32 = 1 << 1
	WinFrameless              uint32 = 1 << 2
	WinTransparent            uint32 = 1 << 3
	WinAlwaysOnTop            uint32 = 1 << 4
	WinSkipTaskbar            uint32 = 1 << 5
	WinCenter                 uint32 = 1 << 6
	WinFullscreen             uint32 = 1 << 7
	WinMaximized              uint32 = 1 << 8
	WinMovable                uint32 = 1 << 9
	WinMinimizable            uint32 = 1 << 10
	WinMaximizable            uint32 = 1 << 11
	WinClosable               uint32 = 1 << 12
	WinHasShadow              uint32 = 1 << 13
	WinModal                  uint32 = 1 << 14
	WinVisibleOnAllWorkspaces uint32 = 1 << 15
	WinHasOpacity             uint32 = 1 << 16
)

const (
	TrayVisible     uint32 = 1 << 0
	TrayActivatable uint32 = 1 << 1
)

const (
	SurfFlagRepeat     uint32 = 1 << 0
	SurfFlagPrecise    uint32 = 1 << 1
	SurfFlagMomentum   uint32 = 1 << 2
	SurfFlagHasReplace uint32 = 1 << 3
	SurfFlagHasCaret   uint32 = 1 << 4
	SurfFlagCanceled   uint32 = 1 << 5
)

const (
	ModShift uint8 = 1 << 0
	ModCtrl  uint8 = 1 << 1
	ModAlt   uint8 = 1 << 2
	ModSuper uint8 = 1 << 3
)

const (
	AppEventReady           uint32 = 1
	AppEventDispatch        uint32 = 2
	AppEventQuitRequested   uint32 = 3
	AppEventTerminating     uint32 = 4
	AppEventThemeChanged    uint32 = 5
	AppEventDisplaysChanged uint32 = 6
)

const (
	WinEventShouldClose       uint32 = 1
	WinEventClosed            uint32 = 2
	WinEventFocused           uint32 = 3
	WinEventBlurred           uint32 = 4
	WinEventResized           uint32 = 5
	WinEventMoved             uint32 = 6
	WinEventMinimized         uint32 = 7
	WinEventRestored          uint32 = 8
	WinEventMaximized         uint32 = 9
	WinEventUnmaximized       uint32 = 10
	WinEventEnteredFullscreen uint32 = 11
	WinEventLeftFullscreen    uint32 = 12
)

const (
	SurfEventFrame            uint32 = 0
	SurfEventResize           uint32 = 1
	SurfEventPointerMove      uint32 = 2
	SurfEventPointerDown      uint32 = 3
	SurfEventPointerUp        uint32 = 4
	SurfEventPointerCancel    uint32 = 5
	SurfEventPointerLeave     uint32 = 6
	SurfEventPointerScroll    uint32 = 7
	SurfEventPointerZoom      uint32 = 8
	SurfEventKeyPressed       uint32 = 9
	SurfEventKeyReleased      uint32 = 10
	SurfEventModifiersChanged uint32 = 11
	SurfEventRawKeyPressed    uint32 = 12
	SurfEventRawKeyReleased   uint32 = 13
	SurfEventTextInput        uint32 = 14
	SurfEventTextComposition  uint32 = 15
	SurfEventFocus            uint32 = 16
	SurfEventBlur             uint32 = 17
	SurfEventShown            uint32 = 25
	SurfEventHidden           uint32 = 26
	SurfEventRenew            uint32 = 30
)

const (
	EventIgnored  uint8 = 0
	EventConsumed uint8 = 1 << 0
	EventHandled  uint8 = 1 << 1
)

const (
	TrayEventClicked           uint32 = 1
	TrayEventRightClicked      uint32 = 2
	TrayEventMenuWillOpen      uint32 = 3
	TrayEventMenuItemClicked   uint32 = 4
	TrayEventAppearanceChanged uint32 = 5
)

// Str is a borrowed UTF-8 byte slice matching ZakoStr.
// Callers must keep the backing Go string alive across the FFI call.
type Str struct {
	_   structs.HostLayout
	Ptr *byte
	Len uintptr
}

// StrFromString creates a borrowed Str view over s.
// Keep s alive with runtime.KeepAlive(s) until the FFI call returns.
func StrFromString(s string) Str {
	if len(s) == 0 {
		return Str{}
	}
	return Str{Ptr: unsafe.StringData(s), Len: uintptr(len(s))}
}

// String copies a borrowed Str into a Go string.
func (s Str) String() string {
	if s.Ptr == nil || s.Len == 0 {
		return ""
	}
	return string(unsafe.Slice(s.Ptr, int(s.Len)))
}

type Bytes struct {
	_   structs.HostLayout
	Ptr *byte
	Len uintptr
}

type OwnedBytes struct {
	_   structs.HostLayout
	Ptr *byte
	Len uintptr
	Cap uintptr
}

type Rect struct {
	_                   structs.HostLayout
	X, Y, Width, Height int32
}

type RectF struct {
	_                   structs.HostLayout
	X, Y, Width, Height float64
}

type Size struct {
	_             structs.HostLayout
	Width, Height uint32
}

type Color struct {
	_          structs.HostLayout
	R, G, B, A uint8
}

type DisplayInfo struct {
	_           structs.HostLayout
	ID          int64
	ScaleFactor float64
	RefreshHz   float64
	Label       Str
	Bounds      Rect
	WorkArea    Rect
	Rotation    int32
	Internal    uint8
	Primary     uint8
	_           [2]byte
}

type DisplayList struct {
	_     structs.HostLayout
	Items *DisplayInfo
	Len   uintptr
	Cap   uintptr
}

type LayerConfig struct {
	_             structs.HostLayout
	StructSize    uint32
	Layer         uint32
	NamespaceName Str
	DisplayID     int64
	Anchors       uint32
	ExclusiveZone int32
	Margins       [4]int32
	Keyboard      uint32
	HasDisplayID  uint8
	_             [3]byte
}

type FlyoutConfig struct {
	_              structs.HostLayout
	StructSize     uint32
	_              uint32
	ParentWindowID uint64
	TrayID         uint64
	Anchor         Rect
	Gap            int32
	Side           uint8
	Align          uint8
	Focusable      uint8
	Popover        uint8
}

type WindowConfig struct {
	_                  structs.HostLayout
	StructSize         uint32
	Flags              uint32
	Title              Str
	AppID              Str
	ParentWindowID     uint64
	Layer              *LayerConfig
	Flyout             *FlyoutConfig
	Opacity            float64
	Bounds             Rect
	MinSize            Size
	MaxSize            Size
	BackgroundColor    Color
	HasBackgroundColor uint8
	_                  [3]byte
}

type SurfaceMetrics struct {
	_             structs.HostLayout
	LogicalWidth  float64
	LogicalHeight float64
	Scale         float64
	RefreshHz     float64
}

type NativeHandles struct {
	_           structs.HostLayout
	BackendKind uint32
	_           uint32
	Display     uintptr
	Surface     uintptr
	Reserved    uintptr
}

type TextInputConfig struct {
	_               structs.HostLayout
	StructSize      uint32
	Flags           uint32
	Caret           RectF
	SurroundingText Str
	CursorByte      int32
	AnchorByte      int32
	KeyboardKind    uint8
	ReturnKeyKind   uint8
	CapitalizeKind  uint8
	AutocorrectKind uint8
	_               uint32
}

type TrayConfig struct {
	_          structs.HostLayout
	StructSize uint32
	Flags      uint32
	ID         Str
	Tooltip    Str
	Title      Str
	MenuJSON   Str
}

type AppEvent struct {
	_        structs.HostLayout
	Kind     uint32
	Flags    uint32
	Text     Str
	Reserved uint64
}

type WindowEvent struct {
	_        structs.HostLayout
	Kind     uint32
	_        uint32
	Bounds   Rect
	Reserved uint64
}

type SurfaceEvent struct {
	_            structs.HostLayout
	Kind         uint32
	Flags        uint32
	X            float64
	Y            float64
	DX           float64
	DY           float64
	Scale        float64
	RefreshHz    float64
	TimeSeconds  float64
	Text         Str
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
	_              [2]byte
}

type TrayEvent struct {
	_               structs.HostLayout
	Kind            uint32
	MenuItemID      int32
	ActivationToken Str
	Reserved        uint64
}

// AppCallbacks holds the 4 process-wide purego callback function pointers.
type AppCallbacks struct {
	_              structs.HostLayout
	StructSize     uint32
	_              uint32
	UserData       uintptr
	OnAppEvent     uintptr
	OnWindowEvent  uintptr
	OnSurfaceEvent uintptr
	OnTrayEvent    uintptr
}

type AppConfig struct {
	_          structs.HostLayout
	StructSize uint32
	Flags      uint32
	Name       Str
	AppID      Str
}
