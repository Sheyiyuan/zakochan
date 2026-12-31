// Package zakochan defines Go ABI v0 structures, constants, status codes,
// and zero-cgo (purego) bindings matching crates/zako-ffi/include/zakochan.h.
package zakochan

import (
	"math"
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

// FlyoutSide constants matching ZakoFlyoutSide.
const (
	SideBottom uint8 = 0
	SideTop    uint8 = 1
	SideRight  uint8 = 2
	SideLeft   uint8 = 3
)

// FlyoutAlign constants matching ZakoFlyoutAlign.
const (
	AlignStart  uint8 = 0
	AlignCenter uint8 = 1
	AlignEnd    uint8 = 2
)

// ResizeEdge constants matching ZakoResizeEdge (xdg_toplevel_resize_edge).
const (
	ResizeNone        uint32 = 0
	ResizeTop         uint32 = 1
	ResizeBottom      uint32 = 2
	ResizeLeft        uint32 = 4
	ResizeTopLeft     uint32 = 5
	ResizeBottomLeft  uint32 = 6
	ResizeRight       uint32 = 8
	ResizeTopRight    uint32 = 9
	ResizeBottomRight uint32 = 10
)

// AppFlags constants matching ZakoAppFlags.
const (
	AppFlagBackground uint32 = 1 << 0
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

// TextInputFlags constants matching ZakoTextInputFlags.
const (
	TextInputActive        uint32 = 1 << 0
	TextInputNoInputMethod uint32 = 1 << 1
	TextInputMultiline     uint32 = 1 << 2
	TextInputSecure        uint32 = 1 << 3
)

// ClipboardFormatMask constants matching ZakoClipboardFormatMask.
const (
	ClipboardFormatText uint32 = 1 << 0
	ClipboardFormatPNG  uint32 = 1 << 1
)

// FileDialogFlags constants matching ZakoFileDialogFlags.
const (
	FileDialogMultiple uint32 = 1 << 0
	FileDialogFolders  uint32 = 1 << 1
	FileDialogModal    uint32 = 1 << 2
)

// TextTraits keyboard/return/capitalize/autocorrect constants aligned with mygo/internal/platform.
const (
	TextKeyboardDefault uint8 = 0
	TextKeyboardEmail   uint8 = 1
	TextKeyboardNumber  uint8 = 2
	TextKeyboardDecimal uint8 = 3
	TextKeyboardPhone   uint8 = 4
	TextKeyboardURL     uint8 = 5
	TextKeyboardSearch  uint8 = 6
	TextKeyboardASCII   uint8 = 7

	ReturnKeyDefault uint8 = 0
	ReturnKeyDone    uint8 = 1
	ReturnKeyGo      uint8 = 2
	ReturnKeyNext    uint8 = 3
	ReturnKeySearch  uint8 = 4
	ReturnKeySend    uint8 = 5

	CapitalizeDefault    uint8 = 0
	CapitalizeNone       uint8 = 1
	CapitalizeWords      uint8 = 2
	CapitalizeSentences  uint8 = 3
	CapitalizeCharacters uint8 = 4

	AutocorrectDefault uint8 = 0
	AutocorrectOn      uint8 = 1
	AutocorrectOff     uint8 = 2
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

// MouseButton constants matching ZakoMouseButton.
const (
	ButtonPrimary   uint8 = 0
	ButtonSecondary uint8 = 1
	ButtonMiddle    uint8 = 2
)

// PointerKind constants matching ZakoPointerKind.
const (
	PointerMouse uint8 = 0
	PointerPen   uint8 = 1
	PointerTouch uint8 = 2
)

// ScrollPhase constants matching ZakoScrollPhase.
const (
	ScrollPhaseNone     uint8 = 0
	ScrollPhaseBegan    uint8 = 1
	ScrollPhaseMoved    uint8 = 2
	ScrollPhaseEnded    uint8 = 3
	ScrollPhaseCanceled uint8 = 4
)

// CursorShape constants matching ZakoCursorShape (0..30) and mygo/internal/platform.Cursor.
const (
	CursorDefault      uint8 = 0
	CursorPointer      uint8 = 1
	CursorText         uint8 = 2
	CursorMove         uint8 = 3
	CursorResizeEW     uint8 = 4
	CursorResizeNS     uint8 = 5
	CursorResizeNWSE   uint8 = 6
	CursorResizeNESW   uint8 = 7
	CursorNotAllowed   uint8 = 8
	CursorCrosshair    uint8 = 9
	CursorGrab         uint8 = 10
	CursorGrabbing     uint8 = 11
	CursorResizeN      uint8 = 12
	CursorResizeE      uint8 = 13
	CursorResizeS      uint8 = 14
	CursorResizeW      uint8 = 15
	CursorResizeColumn uint8 = 16
	CursorResizeRow    uint8 = 17
	CursorVerticalText uint8 = 18
	CursorCopy         uint8 = 19
	CursorAlias        uint8 = 20
	CursorContextMenu  uint8 = 21
	CursorNone         uint8 = 22
	CursorProgress     uint8 = 23
	CursorWait         uint8 = 24
	CursorHelp         uint8 = 25
	CursorCell         uint8 = 26
	CursorZoomIn       uint8 = 27
	CursorZoomOut      uint8 = 28
	CursorAllScroll    uint8 = 29
	CursorNoDrop       uint8 = 30
)

// Key constants matching ZakoKey (0..77) and mygo/internal/platform.Key.
const (
	KeyUnknown      uint16 = 0
	KeyEnter        uint16 = 1
	KeyEscape       uint16 = 2
	KeyBackspace    uint16 = 3
	KeyTab          uint16 = 4
	KeySpace        uint16 = 5
	KeyDelete       uint16 = 6
	KeyInsert       uint16 = 7
	KeyHome         uint16 = 8
	KeyEnd          uint16 = 9
	KeyPageUp       uint16 = 10
	KeyPageDown     uint16 = 11
	KeyLeft         uint16 = 12
	KeyRight        uint16 = 13
	KeyUp           uint16 = 14
	KeyDown         uint16 = 15
	KeyF1           uint16 = 16
	KeyF2           uint16 = 17
	KeyF3           uint16 = 18
	KeyF4           uint16 = 19
	KeyF5           uint16 = 20
	KeyF6           uint16 = 21
	KeyF7           uint16 = 22
	KeyF8           uint16 = 23
	KeyF9           uint16 = 24
	KeyF10          uint16 = 25
	KeyF11          uint16 = 26
	KeyF12          uint16 = 27
	KeyMinus        uint16 = 28
	KeyEqual        uint16 = 29
	KeyComma        uint16 = 30
	KeyPeriod       uint16 = 31
	KeySlash        uint16 = 32
	KeySemicolon    uint16 = 33
	KeyQuote        uint16 = 34
	KeyBracketLeft  uint16 = 35
	KeyBracketRight uint16 = 36
	KeyBackslash    uint16 = 37
	KeyBackquote    uint16 = 38
	KeyContextMenu  uint16 = 39
	Key0            uint16 = 40
	Key1            uint16 = 41
	Key2            uint16 = 42
	Key3            uint16 = 43
	Key4            uint16 = 44
	Key5            uint16 = 45
	Key6            uint16 = 46
	Key7            uint16 = 47
	Key8            uint16 = 48
	Key9            uint16 = 49
	KeyA            uint16 = 50
	KeyB            uint16 = 51
	KeyC            uint16 = 52
	KeyD            uint16 = 53
	KeyE            uint16 = 54
	KeyF            uint16 = 55
	KeyG            uint16 = 56
	KeyH            uint16 = 57
	KeyI            uint16 = 58
	KeyJ            uint16 = 59
	KeyK            uint16 = 60
	KeyL            uint16 = 61
	KeyM            uint16 = 62
	KeyN            uint16 = 63
	KeyO            uint16 = 64
	KeyP            uint16 = 65
	KeyQ            uint16 = 66
	KeyR            uint16 = 67
	KeyS            uint16 = 68
	KeyT            uint16 = 69
	KeyU            uint16 = 70
	KeyV            uint16 = 71
	KeyW            uint16 = 72
	KeyX            uint16 = 73
	KeyY            uint16 = 74
	KeyZ            uint16 = 75
	KeyBack         uint16 = 76
	KeyForward      uint16 = 77
)

const (
	AppEventReady           uint32 = 1
	AppEventDispatch        uint32 = 2
	AppEventQuitRequested   uint32 = 3
	AppEventTerminating     uint32 = 4
	AppEventThemeChanged    uint32 = 5
	AppEventDisplaysChanged uint32 = 6
	AppEventOpenFiles       uint32 = 7

	AppEventFlagDark uint32 = 1 << 0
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

// NativeBackendKind constants matching ZakoNativeBackendKind.
const (
	NativeWayland uint32 = 1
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
	if s.Ptr == nil || s.Len == 0 || uint64(s.Len) > uint64(math.MaxInt) {
		return ""
	}
	return string(unsafe.Slice(s.Ptr, int(s.Len)))
}

type Bytes struct {
	_   structs.HostLayout
	Ptr *byte
	Len uintptr
}

// BytesFromSlice creates a borrowed Bytes view over b.
// Keep b alive with runtime.KeepAlive(b) until the FFI call returns.
func BytesFromSlice(b []byte) Bytes {
	if len(b) == 0 {
		return Bytes{}
	}
	return Bytes{Ptr: unsafe.SliceData(b), Len: uintptr(len(b))}
}

type OwnedBytes struct {
	_   structs.HostLayout
	Ptr *byte
	Len uintptr
	Cap uintptr
}

// CopyBytes copies an OwnedBytes buffer into a Go-owned byte slice.
func (b OwnedBytes) CopyBytes() []byte {
	if b.Ptr == nil || b.Len == 0 || uint64(b.Len) > uint64(math.MaxInt) {
		return nil
	}
	out := make([]byte, int(b.Len))
	copy(out, unsafe.Slice(b.Ptr, int(b.Len)))
	return out
}

// String copies an OwnedBytes UTF-8 buffer into a Go string.
func (b OwnedBytes) String() string {
	if b.Ptr == nil || b.Len == 0 || uint64(b.Len) > uint64(math.MaxInt) {
		return ""
	}
	return string(unsafe.Slice(b.Ptr, int(b.Len)))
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
	_              structs.HostLayout
	Kind           uint32
	Flags          uint32
	X              float64
	Y              float64
	DX             float64
	DY             float64
	Scale          float64
	RefreshHz      float64
	TimeSeconds    float64
	Text           Str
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

type FileDialogConfig struct {
	_           structs.HostLayout
	StructSize  uint32
	Flags       uint32
	Title       Str
	AcceptLabel Str
	Directory   Str
	DefaultName Str
	FiltersSpec Str
}

type NotificationConfig struct {
	_          structs.HostLayout
	StructSize uint32
	Flags      uint32
	ID         Str
	Title      Str
	Body       Str
}

func boolU8(v bool) uint8 {
	if v {
		return 1
	}
	return 0
}

func boolArg(v bool) uintptr {
	if v {
		return 1
	}
	return 0
}
