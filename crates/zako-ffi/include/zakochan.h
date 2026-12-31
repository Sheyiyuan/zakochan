/*
 * zakochan C ABI v0
 * Dual-licensed under MIT OR Apache-2.0.
 *
 * Design invariants (for C, Rust, and Go purego / CGO_ENABLED=0):
 *   1. All structs are passed by pointer; functions and callbacks return only
 *      scalars (int32_t / uint32_t / uint64_t / uint8_t).
 *   2. No C _Bool or C enum types appear in struct fields; fixed-width integers
 *      and explicit padding guarantee identical layout across C11, Rust, and Go.
 *   3. Callbacks never accept floating-point register arguments directly; all
 *      event data is carried in flat const struct pointers.
 *   4. Unless marked [thread-safe], functions must be called on the main thread
 *      (the OS thread that called zako_app_create). All callbacks fire
 *      synchronously on the main thread.
 *   5. Strings (ZakoStr) are UTF-8 byte slices (not NUL-terminated; embedded
 *      NUL bytes are rejected except in clipboard raw text writes). Borrowed
 *      pointers passed into zako_* functions are valid for the call only;
 *      pointers passed into callbacks are valid for the callback duration only.
 *      Heap buffers returned by zakochan must be released with their matching
 *      zako_*_free function. Out parameters are zero-initialized on entry.
 *   6. Shutdown protocol: callers must stop issuing new [thread-safe] calls
 *      and wait for any in-flight calls to return before invoking
 *      zako_app_destroy on the main thread. Destroying from inside an active
 *      callback is forbidden and returns ZAKO_ERR_ALREADY_RUNNING.
 *   7. Extensible config structs begin with uint32_t struct_size; zakochan
 *      reads this 4-byte prefix first before accessing remaining fields.
 *      Reserved/unknown flag bits must be 0.
 */

#ifndef ZAKOCHAN_H
#define ZAKOCHAN_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* === Versioning, Build Features & Status Codes === */

#define ZAKO_ABI_VERSION 0u

/* Bitmask returned by zako_build_features().
 * Prebuilt cdylibs ship in `shm` (SHM only) and `egl` (SHM|EGL) variants;
 * ZAKO_FEATURE_WGPU targets Rust `zako-present` / `rlib` hosts. */
#define ZAKO_FEATURE_SHM  (1u << 0)
#define ZAKO_FEATURE_WGPU (1u << 1)
#define ZAKO_FEATURE_EGL  (1u << 2)

/* Status codes (int32_t): 0 = success, negative = failure */
typedef int32_t ZakoStatus;
#define ZAKO_OK                   0
#define ZAKO_ERR_INVALID_ARG     -1
#define ZAKO_ERR_WRONG_THREAD    -2
#define ZAKO_ERR_NOT_FOUND       -3
#define ZAKO_ERR_UNSUPPORTED     -4
#define ZAKO_ERR_NOT_IMPLEMENTED -5
#define ZAKO_ERR_BACKEND         -6
#define ZAKO_ERR_ABI_MISMATCH    -7
#define ZAKO_ERR_ALREADY_RUNNING -8

/* Opaque application handle */
typedef struct ZakoApp ZakoApp;

/* === Fundamental Value Structs === */

typedef struct ZakoStr {
    const uint8_t *ptr;
    size_t len;
} ZakoStr;

typedef struct ZakoBytes {
    const uint8_t *ptr;
    size_t len;
} ZakoBytes;

typedef struct ZakoOwnedBytes {
    uint8_t *ptr;
    size_t len;
    size_t cap;
} ZakoOwnedBytes;

typedef struct ZakoRect {
    int32_t x;
    int32_t y;
    int32_t width;
    int32_t height;
} ZakoRect;

typedef struct ZakoRectF {
    double x;
    double y;
    double width;
    double height;
} ZakoRectF;

typedef struct ZakoSize {
    uint32_t width;
    uint32_t height;
} ZakoSize;

typedef struct ZakoColor {
    uint8_t r;
    uint8_t g;
    uint8_t b;
    uint8_t a;
} ZakoColor;

/* === Enumerations & Bitmasks === */

/* ZakoPixelFormat */
#define ZAKO_PIXEL_PREMUL_BGRA8   0u /* Premultiplied [B,G,R,A] LE (wl_shm ARGB8888) */
#define ZAKO_PIXEL_PREMUL_RGBA8   1u /* Premultiplied [R,G,B,A] */
#define ZAKO_PIXEL_STRAIGHT_RGBA8 2u /* Straight-alpha [R,G,B,A] */

/* ZakoLayer (matches zwlr_layer_shell_v1) */
#define ZAKO_LAYER_BACKGROUND 0u
#define ZAKO_LAYER_BOTTOM     1u
#define ZAKO_LAYER_TOP        2u
#define ZAKO_LAYER_OVERLAY    3u

/* ZakoLayerAnchor bitmask */
#define ZAKO_ANCHOR_TOP    (1u << 0)
#define ZAKO_ANCHOR_BOTTOM (1u << 1)
#define ZAKO_ANCHOR_LEFT   (1u << 2)
#define ZAKO_ANCHOR_RIGHT  (1u << 3)

/* ZakoKeyboardInteractivity */
#define ZAKO_KEYBOARD_NONE      0u
#define ZAKO_KEYBOARD_EXCLUSIVE 1u
#define ZAKO_KEYBOARD_ON_DEMAND 2u

/* ZakoFlyoutSide */
#define ZAKO_SIDE_BOTTOM 0u
#define ZAKO_SIDE_TOP    1u
#define ZAKO_SIDE_RIGHT  2u
#define ZAKO_SIDE_LEFT   3u

/* ZakoFlyoutAlign */
#define ZAKO_ALIGN_START  0u
#define ZAKO_ALIGN_CENTER 1u
#define ZAKO_ALIGN_END    2u

/* ZakoResizeEdge (matches xdg_toplevel_resize_edge) */
#define ZAKO_RESIZE_NONE         0u
#define ZAKO_RESIZE_TOP          1u
#define ZAKO_RESIZE_BOTTOM       2u
#define ZAKO_RESIZE_LEFT         4u
#define ZAKO_RESIZE_TOP_LEFT     5u
#define ZAKO_RESIZE_BOTTOM_LEFT  6u
#define ZAKO_RESIZE_RIGHT        8u
#define ZAKO_RESIZE_TOP_RIGHT    9u
#define ZAKO_RESIZE_BOTTOM_RIGHT 10u

/* ZakoAppFlags */
#define ZAKO_APP_BACKGROUND (1u << 0)

/* ZakoWindowFlags */
#define ZAKO_WIN_RESIZABLE                 (1u << 0)
#define ZAKO_WIN_FOCUSABLE                 (1u << 1)
#define ZAKO_WIN_FRAMELESS                 (1u << 2)
#define ZAKO_WIN_TRANSPARENT               (1u << 3)
#define ZAKO_WIN_ALWAYS_ON_TOP             (1u << 4)
#define ZAKO_WIN_SKIP_TASKBAR              (1u << 5)
#define ZAKO_WIN_CENTER                    (1u << 6)
#define ZAKO_WIN_FULLSCREEN                (1u << 7)
#define ZAKO_WIN_MAXIMIZED                 (1u << 8)
#define ZAKO_WIN_MOVABLE                   (1u << 9)
#define ZAKO_WIN_MINIMIZABLE               (1u << 10)
#define ZAKO_WIN_MAXIMIZABLE               (1u << 11)
#define ZAKO_WIN_CLOSABLE                  (1u << 12)
#define ZAKO_WIN_HAS_SHADOW                (1u << 13)
#define ZAKO_WIN_MODAL                     (1u << 14)
#define ZAKO_WIN_VISIBLE_ON_ALL_WORKSPACES (1u << 15)
#define ZAKO_WIN_HAS_OPACITY               (1u << 16)

/* ZakoTrayFlags */
#define ZAKO_TRAY_VISIBLE     (1u << 0)
#define ZAKO_TRAY_ACTIVATABLE (1u << 1)

/* ZakoTextInputFlags */
#define ZAKO_TEXT_INPUT_ACTIVE          (1u << 0)
#define ZAKO_TEXT_INPUT_NO_INPUT_METHOD (1u << 1)
#define ZAKO_TEXT_INPUT_MULTILINE       (1u << 2)
#define ZAKO_TEXT_INPUT_SECURE          (1u << 3)

/* ZakoTextKeyboardKind (aligned with mygo/internal/platform.KeyboardKind) */
#define ZAKO_TEXT_KEYBOARD_DEFAULT 0u
#define ZAKO_TEXT_KEYBOARD_EMAIL   1u
#define ZAKO_TEXT_KEYBOARD_NUMBER  2u
#define ZAKO_TEXT_KEYBOARD_DECIMAL 3u
#define ZAKO_TEXT_KEYBOARD_PHONE   4u
#define ZAKO_TEXT_KEYBOARD_URL     5u
#define ZAKO_TEXT_KEYBOARD_SEARCH  6u
#define ZAKO_TEXT_KEYBOARD_ASCII   7u

/* ZakoReturnKeyKind (aligned with mygo/internal/platform.ReturnKeyKind) */
#define ZAKO_RETURN_KEY_DEFAULT 0u
#define ZAKO_RETURN_KEY_DONE    1u
#define ZAKO_RETURN_KEY_GO      2u
#define ZAKO_RETURN_KEY_NEXT    3u
#define ZAKO_RETURN_KEY_SEARCH  4u
#define ZAKO_RETURN_KEY_SEND    5u

/* ZakoCapitalizeKind (aligned with mygo/internal/platform.CapitalizeKind) */
#define ZAKO_CAPITALIZE_DEFAULT    0u
#define ZAKO_CAPITALIZE_NONE       1u
#define ZAKO_CAPITALIZE_WORDS      2u
#define ZAKO_CAPITALIZE_SENTENCES  3u
#define ZAKO_CAPITALIZE_CHARACTERS 4u

/* ZakoAutocorrectKind (aligned with mygo/internal/platform.AutocorrectKind) */
#define ZAKO_AUTOCORRECT_DEFAULT 0u
#define ZAKO_AUTOCORRECT_ON      1u
#define ZAKO_AUTOCORRECT_OFF     2u

/* ZakoClipboardFormatMask */
#define ZAKO_CLIPBOARD_FORMAT_TEXT (1u << 0)
#define ZAKO_CLIPBOARD_FORMAT_PNG  (1u << 1)

/* ZakoFileDialogFlags (reserved bits must be 0) */
#define ZAKO_FILE_DIALOG_MULTIPLE (1u << 0)
#define ZAKO_FILE_DIALOG_FOLDERS  (1u << 1)
#define ZAKO_FILE_DIALOG_MODAL    (1u << 2)

/* ZakoModifiers bitmask (matches mygo/internal/platform.Modifiers) */
#define ZAKO_MOD_SHIFT (1u << 0)
#define ZAKO_MOD_CTRL  (1u << 1)
#define ZAKO_MOD_ALT   (1u << 2)
#define ZAKO_MOD_SUPER (1u << 3)

/* ZakoMouseButton */
#define ZAKO_BUTTON_PRIMARY   0u
#define ZAKO_BUTTON_SECONDARY 1u
#define ZAKO_BUTTON_MIDDLE    2u

/* ZakoPointerKind */
#define ZAKO_POINTER_MOUSE 0u
#define ZAKO_POINTER_PEN   1u
#define ZAKO_POINTER_TOUCH 2u

/* ZakoScrollPhase */
#define ZAKO_SCROLL_PHASE_NONE     0u
#define ZAKO_SCROLL_PHASE_BEGAN    1u
#define ZAKO_SCROLL_PHASE_MOVED    2u
#define ZAKO_SCROLL_PHASE_ENDED    3u
#define ZAKO_SCROLL_PHASE_CANCELED 4u

/* ZakoCursorShape (matches mygo/internal/platform.Cursor, 0..30) */
#define ZAKO_CURSOR_DEFAULT       0u
#define ZAKO_CURSOR_POINTER       1u
#define ZAKO_CURSOR_TEXT          2u
#define ZAKO_CURSOR_MOVE          3u
#define ZAKO_CURSOR_RESIZE_EW     4u
#define ZAKO_CURSOR_RESIZE_NS     5u
#define ZAKO_CURSOR_RESIZE_NWSE   6u
#define ZAKO_CURSOR_RESIZE_NESW   7u
#define ZAKO_CURSOR_NOT_ALLOWED   8u
#define ZAKO_CURSOR_CROSSHAIR     9u
#define ZAKO_CURSOR_GRAB          10u
#define ZAKO_CURSOR_GRABBING      11u
#define ZAKO_CURSOR_RESIZE_N      12u
#define ZAKO_CURSOR_RESIZE_E      13u
#define ZAKO_CURSOR_RESIZE_S      14u
#define ZAKO_CURSOR_RESIZE_W      15u
#define ZAKO_CURSOR_RESIZE_COLUMN 16u
#define ZAKO_CURSOR_RESIZE_ROW    17u
#define ZAKO_CURSOR_VERTICAL_TEXT 18u
#define ZAKO_CURSOR_COPY          19u
#define ZAKO_CURSOR_ALIAS         20u
#define ZAKO_CURSOR_CONTEXT_MENU  21u
#define ZAKO_CURSOR_NONE          22u
#define ZAKO_CURSOR_PROGRESS      23u
#define ZAKO_CURSOR_WAIT          24u
#define ZAKO_CURSOR_HELP          25u
#define ZAKO_CURSOR_CELL          26u
#define ZAKO_CURSOR_ZOOM_IN       27u
#define ZAKO_CURSOR_ZOOM_OUT      28u
#define ZAKO_CURSOR_ALL_SCROLL    29u
#define ZAKO_CURSOR_NO_DROP       30u

/* ZakoKey (matches mygo/internal/platform.Key, 0..77) */
#define ZAKO_KEY_UNKNOWN       0u
#define ZAKO_KEY_ENTER         1u
#define ZAKO_KEY_ESCAPE        2u
#define ZAKO_KEY_BACKSPACE     3u
#define ZAKO_KEY_TAB           4u
#define ZAKO_KEY_SPACE         5u
#define ZAKO_KEY_DELETE        6u
#define ZAKO_KEY_INSERT        7u
#define ZAKO_KEY_HOME          8u
#define ZAKO_KEY_END           9u
#define ZAKO_KEY_PAGE_UP       10u
#define ZAKO_KEY_PAGE_DOWN     11u
#define ZAKO_KEY_LEFT          12u
#define ZAKO_KEY_RIGHT         13u
#define ZAKO_KEY_UP            14u
#define ZAKO_KEY_DOWN          15u
#define ZAKO_KEY_F1            16u
#define ZAKO_KEY_F12           27u
#define ZAKO_KEY_MINUS         28u
#define ZAKO_KEY_EQUAL         29u
#define ZAKO_KEY_COMMA         30u
#define ZAKO_KEY_PERIOD        31u
#define ZAKO_KEY_SLASH         32u
#define ZAKO_KEY_SEMICOLON     33u
#define ZAKO_KEY_QUOTE         34u
#define ZAKO_KEY_BRACKET_LEFT  35u
#define ZAKO_KEY_BRACKET_RIGHT 36u
#define ZAKO_KEY_BACKSLASH     37u
#define ZAKO_KEY_BACKQUOTE     38u
#define ZAKO_KEY_CONTEXT_MENU  39u
#define ZAKO_KEY_0             40u
#define ZAKO_KEY_9             49u
#define ZAKO_KEY_A             50u
#define ZAKO_KEY_Z             75u
#define ZAKO_KEY_BACK          76u
#define ZAKO_KEY_FORWARD       77u

/* ZakoAppEventKind */
#define ZAKO_APP_EVENT_READY            1u
#define ZAKO_APP_EVENT_DISPATCH         2u
#define ZAKO_APP_EVENT_QUIT_REQUESTED   3u /* return 1 to allow quit, 0 to veto */
#define ZAKO_APP_EVENT_TERMINATING      4u
#define ZAKO_APP_EVENT_THEME_CHANGED    5u /* flags & ZAKO_APP_EVENT_FLAG_DARK */
#define ZAKO_APP_EVENT_DISPLAYS_CHANGED 6u
#define ZAKO_APP_EVENT_OPEN_FILES       7u /* '\n'-separated UTF-8 paths (paths with literal '\n' unsupported) */

#define ZAKO_APP_EVENT_FLAG_DARK (1u << 0)

/* ZakoWindowEventKind */
#define ZAKO_WIN_EVENT_SHOULD_CLOSE       1u /* return 1 to allow close, 0 to veto */
#define ZAKO_WIN_EVENT_CLOSED             2u
#define ZAKO_WIN_EVENT_FOCUSED            3u
#define ZAKO_WIN_EVENT_BLURRED            4u
#define ZAKO_WIN_EVENT_RESIZED            5u
#define ZAKO_WIN_EVENT_MOVED              6u
#define ZAKO_WIN_EVENT_MINIMIZED          7u
#define ZAKO_WIN_EVENT_RESTORED           8u
#define ZAKO_WIN_EVENT_MAXIMIZED          9u
#define ZAKO_WIN_EVENT_UNMAXIMIZED        10u
#define ZAKO_WIN_EVENT_ENTERED_FULLSCREEN 11u
#define ZAKO_WIN_EVENT_LEFT_FULLSCREEN    12u

/* ZakoSurfaceEventKind (subset aligned with mygo/internal/platform.SurfaceEventKind) */
#define ZAKO_SURF_EVENT_FRAME             0u
#define ZAKO_SURF_EVENT_RESIZE            1u
#define ZAKO_SURF_EVENT_POINTER_MOVE      2u
#define ZAKO_SURF_EVENT_POINTER_DOWN      3u
#define ZAKO_SURF_EVENT_POINTER_UP        4u
#define ZAKO_SURF_EVENT_POINTER_CANCEL    5u
#define ZAKO_SURF_EVENT_POINTER_LEAVE     6u
#define ZAKO_SURF_EVENT_POINTER_SCROLL    7u
#define ZAKO_SURF_EVENT_POINTER_ZOOM      8u
#define ZAKO_SURF_EVENT_KEY_PRESSED       9u
#define ZAKO_SURF_EVENT_KEY_RELEASED      10u
#define ZAKO_SURF_EVENT_MODIFIERS_CHANGED 11u
#define ZAKO_SURF_EVENT_RAW_KEY_PRESSED   12u
#define ZAKO_SURF_EVENT_RAW_KEY_RELEASED  13u
#define ZAKO_SURF_EVENT_TEXT_INPUT        14u
#define ZAKO_SURF_EVENT_TEXT_COMPOSITION  15u
#define ZAKO_SURF_EVENT_FOCUS             16u
#define ZAKO_SURF_EVENT_BLUR              17u
#define ZAKO_SURF_EVENT_SHOWN             25u
#define ZAKO_SURF_EVENT_HIDDEN            26u
#define ZAKO_SURF_EVENT_RENEW             30u

/* ZakoSurfaceEventFlags */
#define ZAKO_SURF_FLAG_REPEAT      (1u << 0)
#define ZAKO_SURF_FLAG_PRECISE     (1u << 1)
#define ZAKO_SURF_FLAG_MOMENTUM    (1u << 2)
#define ZAKO_SURF_FLAG_HAS_REPLACE (1u << 3)
#define ZAKO_SURF_FLAG_HAS_CARET   (1u << 4)
#define ZAKO_SURF_FLAG_CANCELED    (1u << 5)

/* ZakoTrayEventKind */
#define ZAKO_TRAY_EVENT_CLICKED            1u
#define ZAKO_TRAY_EVENT_RIGHT_CLICKED      2u
#define ZAKO_TRAY_EVENT_MENU_WILL_OPEN     3u
#define ZAKO_TRAY_EVENT_MENU_ITEM_CLICKED  4u
#define ZAKO_TRAY_EVENT_APPEARANCE_CHANGED 5u

/* Callback return bitmask (uint8_t) */
#define ZAKO_EVENT_IGNORED  0u
#define ZAKO_EVENT_CONSUMED (1u << 0) /* accepted/consumed (or allow quit/close) */
#define ZAKO_EVENT_HANDLED  (1u << 1) /* key handled by content (mygo Handled flag) */

/* ZakoNativeBackendKind */
#define ZAKO_NATIVE_WAYLAND 1u

/* === Configuration, Metrics & Event Structs === */

typedef struct ZakoDisplayInfo {
    int64_t id;
    double scale_factor;
    double refresh_hz;
    ZakoStr label;
    ZakoRect bounds;
    ZakoRect work_area;
    int32_t rotation;
    uint8_t internal;
    uint8_t primary;
    uint8_t _pad[2];
} ZakoDisplayInfo;

typedef struct ZakoDisplayList {
    ZakoDisplayInfo *items;
    size_t len;
    size_t cap;
} ZakoDisplayList;

typedef struct ZakoLayerConfig {
    uint32_t struct_size;
    uint32_t layer;
    ZakoStr namespace_name;
    int64_t display_id;
    uint32_t anchors;
    int32_t exclusive_zone;
    int32_t margins[4]; /* [top, right, bottom, left] */
    uint32_t keyboard;
    uint8_t has_display_id;
    uint8_t _pad[3];
} ZakoLayerConfig;

typedef struct ZakoFlyoutConfig {
    uint32_t struct_size;
    uint32_t _pad0;
    uint64_t parent_window_id;
    uint64_t tray_id;
    ZakoRect anchor;
    int32_t gap;
    uint8_t side;
    uint8_t align;
    uint8_t focusable;
    uint8_t popover;
} ZakoFlyoutConfig;

typedef struct ZakoWindowConfig {
    uint32_t struct_size;
    uint32_t flags;
    ZakoStr title;
    ZakoStr app_id;
    uint64_t parent_window_id;
    const ZakoLayerConfig *layer;   /* NULL => xdg_toplevel */
    const ZakoFlyoutConfig *flyout; /* NULL => non-flyout */
    double opacity;                 /* applied only when flags & ZAKO_WIN_HAS_OPACITY */
    ZakoRect bounds;
    ZakoSize min_size;
    ZakoSize max_size;
    ZakoColor background_color;
    uint8_t has_background_color;
    uint8_t _pad[3];
} ZakoWindowConfig;

typedef struct ZakoSurfaceMetrics {
    double logical_width;
    double logical_height;
    double scale;
    double refresh_hz;
} ZakoSurfaceMetrics;

typedef struct ZakoNativeHandles {
    uint32_t backend_kind;
    uint32_t _pad;
    void *display;  /* wl_display* */
    void *surface;  /* wl_surface* */
    void *reserved;
} ZakoNativeHandles;

typedef struct ZakoTextInputConfig {
    uint32_t struct_size;
    uint32_t flags;
    ZakoRectF caret;
    ZakoStr surrounding_text;
    int32_t cursor_byte;
    int32_t anchor_byte;
    uint8_t keyboard_kind;
    uint8_t return_key_kind;
    uint8_t capitalize_kind;
    uint8_t autocorrect_kind;
    uint32_t _pad;
} ZakoTextInputConfig;

typedef struct ZakoTrayConfig {
    uint32_t struct_size;
    uint32_t flags;
    ZakoStr id;
    ZakoStr tooltip;
    ZakoStr title;
    ZakoStr menu_json;
} ZakoTrayConfig;

typedef struct ZakoAppEvent {
    uint32_t kind;
    uint32_t flags;
    ZakoStr text;
    uint64_t reserved;
} ZakoAppEvent;

typedef struct ZakoWindowEvent {
    uint32_t kind;
    uint32_t _pad;
    ZakoRect bounds;
    uint64_t reserved;
} ZakoWindowEvent;

typedef struct ZakoSurfaceEvent {
    uint32_t kind;
    uint32_t flags;
    double x;
    double y;
    double dx;
    double dy;
    double scale;
    double refresh_hz;
    double time_seconds;
    ZakoStr text;
    int32_t replace_start;
    int32_t replace_end;
    int32_t caret_begin_byte; /* -1 when caret is hidden/absent */
    int32_t caret_end_byte;   /* != caret_begin_byte denotes preedit selection */
    uint32_t clicks;
    uint16_t key;
    uint16_t physical_key;
    uint16_t key_code;
    uint8_t mods;
    uint8_t button;
    uint8_t pointer_kind;
    uint8_t scroll_phase;
    uint8_t _pad[2];
} ZakoSurfaceEvent;

typedef struct ZakoTrayEvent {
    uint32_t kind;
    int32_t menu_item_id;
    ZakoStr activation_token;
    uint64_t reserved;
} ZakoTrayEvent;

typedef uint8_t (*ZakoAppEventFn)(uintptr_t user_data, const ZakoAppEvent *ev);
typedef uint8_t (*ZakoWindowEventFn)(uintptr_t user_data, uint64_t window_id, const ZakoWindowEvent *ev);
typedef uint8_t (*ZakoSurfaceEventFn)(uintptr_t user_data, uint64_t window_id, const ZakoSurfaceEvent *ev);
typedef uint8_t (*ZakoTrayEventFn)(uintptr_t user_data, uint64_t tray_id, const ZakoTrayEvent *ev);

typedef struct ZakoAppCallbacks {
    uint32_t struct_size;
    uint32_t _pad;
    uintptr_t user_data;
    ZakoAppEventFn on_app_event;
    ZakoWindowEventFn on_window_event;
    ZakoSurfaceEventFn on_surface_event;
    ZakoTrayEventFn on_tray_event;
} ZakoAppCallbacks;

typedef struct ZakoAppConfig {
    uint32_t struct_size;
    uint32_t flags;
    ZakoStr name;
    ZakoStr app_id;
} ZakoAppConfig;

typedef struct ZakoFileDialogConfig {
    uint32_t struct_size;
    uint32_t flags; /* ZAKO_FILE_DIALOG_*; unknown bits must be 0 */
    ZakoStr title;
    ZakoStr accept_label;
    ZakoStr directory;
    ZakoStr default_name;
    ZakoStr filters_spec; /* optional '\n'-separated "Label|*.ext;mime/type" */
} ZakoFileDialogConfig;

typedef struct ZakoNotificationConfig {
    uint32_t struct_size;
    uint32_t flags; /* reserved, must be 0 */
    ZakoStr id;
    ZakoStr title;
    ZakoStr body;
} ZakoNotificationConfig;

/* === Library Info & Memory Management === */

/* [thread-safe] */
uint32_t zako_abi_version(void);
/* [thread-safe] */
uint32_t zako_build_features(void);
/* [thread-safe] Free bytes returned by zakochan APIs. Safe on zeroed/NULL. */
void zako_bytes_free(ZakoOwnedBytes *bytes);
/* [thread-safe] Free a display list returned by zako_screen_displays. */
void zako_display_list_free(ZakoDisplayList *list);

/* === Backend / App Lifecycle === */

ZakoStatus zako_app_create(
    const ZakoAppConfig *config,
    const ZakoAppCallbacks *callbacks,
    ZakoApp **out_app
);
ZakoStatus zako_app_destroy(ZakoApp *app);
ZakoStatus zako_app_run(ZakoApp *app);
/* Block until >= 1 native event is processed or zako_app_wake() is called. */
ZakoStatus zako_app_step(ZakoApp *app);
/* [thread-safe] Returns 1 if caller is on the main thread, 0 otherwise. */
uint8_t zako_app_is_main_thread(const ZakoApp *app);
/* [thread-safe] Schedule ZAKO_APP_EVENT_DISPATCH on the main thread (coalesced). */
ZakoStatus zako_app_signal(const ZakoApp *app);
/* [thread-safe] Unblock a pending zako_app_step() call. */
ZakoStatus zako_app_wake(const ZakoApp *app);
/* [thread-safe] Request the event loop to exit. */
ZakoStatus zako_app_quit(const ZakoApp *app);
/* Query current portal dark theme preference (0 = light/unknown, 1 = dark). */
ZakoStatus zako_app_theme_is_dark(const ZakoApp *app, uint8_t *out_is_dark);
/* Stage an XDG activation token (pass NULL or empty string to clear). */
ZakoStatus zako_app_set_activation_token(ZakoApp *app, const ZakoStr *token);

/* === Screen === */

ZakoStatus zako_screen_displays(const ZakoApp *app, ZakoDisplayList *out_list);

/* === Window & InputRegion === */

ZakoStatus zako_window_create(
    ZakoApp *app,
    const ZakoWindowConfig *config,
    uint64_t *out_window_id
);
ZakoStatus zako_window_destroy(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_show(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_show_inactive(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_hide(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_is_visible(const ZakoApp *app, uint64_t window_id, uint8_t *out_visible);
ZakoStatus zako_window_close(ZakoApp *app, uint64_t window_id);

ZakoStatus zako_window_set_title(ZakoApp *app, uint64_t window_id, const ZakoStr *title);
ZakoStatus zako_window_set_bounds(ZakoApp *app, uint64_t window_id, const ZakoRect *bounds);
ZakoStatus zako_window_get_bounds(const ZakoApp *app, uint64_t window_id, ZakoRect *out_bounds);
ZakoStatus zako_window_set_min_size(ZakoApp *app, uint64_t window_id, const ZakoSize *size);
ZakoStatus zako_window_set_max_size(ZakoApp *app, uint64_t window_id, const ZakoSize *size);
ZakoStatus zako_window_set_resizable(ZakoApp *app, uint64_t window_id, uint8_t resizable);

ZakoStatus zako_window_focus(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_blur(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_is_focused(const ZakoApp *app, uint64_t window_id, uint8_t *out_focused);

ZakoStatus zako_window_minimize(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_maximize(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_unmaximize(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_restore(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_set_fullscreen(ZakoApp *app, uint64_t window_id, uint8_t fullscreen);
ZakoStatus zako_window_set_always_on_top(ZakoApp *app, uint64_t window_id, uint8_t always_on_top);
ZakoStatus zako_window_set_skip_taskbar(ZakoApp *app, uint64_t window_id, uint8_t skip_taskbar);
ZakoStatus zako_window_set_opacity(ZakoApp *app, uint64_t window_id, const double *opacity);

/* Orthogonal to zako_window_set_input_region: enabling ignore overrides region
 * without discarding it. */
ZakoStatus zako_window_set_ignore_mouse_events(ZakoApp *app, uint64_t window_id, uint8_t ignore);
ZakoStatus zako_window_ignores_mouse_events(const ZakoApp *app, uint64_t window_id, uint8_t *out_ignore);

/* full_surface == 1 => entire surface accepts input (rects ignored).
 * full_surface == 0 && count == 0 => empty input region (click-through).
 * full_surface == 0 && count > 0 => union of logical DIP rects. */
ZakoStatus zako_window_set_input_region(
    ZakoApp *app,
    uint64_t window_id,
    const ZakoRect *rects,
    size_t count,
    uint8_t full_surface
);
ZakoStatus zako_window_start_drag(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_window_start_resize(ZakoApp *app, uint64_t window_id, uint32_t edge);

/* === Surface & DamageSurface === */

ZakoStatus zako_surface_metrics(const ZakoApp *app, uint64_t window_id, ZakoSurfaceMetrics *out_metrics);
ZakoStatus zako_surface_request_frame(ZakoApp *app, uint64_t window_id);
ZakoStatus zako_surface_is_occluded(const ZakoApp *app, uint64_t window_id, uint8_t *out_occluded);

/* Present a full frame or incremental damaged rectangles (in device pixels).
 * damage == NULL || damage_count == 0 presents the full surface.
 * pixel_format is one of ZAKO_PIXEL_* (ZAKO_PIXEL_PREMUL_BGRA8 is zero-convert
 * for wl_shm ARGB8888). */
ZakoStatus zako_surface_present_damage(
    ZakoApp *app,
    uint64_t window_id,
    const uint8_t *pixels,
    size_t pixels_len,
    uint32_t stride,
    uint32_t width,
    uint32_t height,
    uint32_t pixel_format,
    const ZakoRect *damage,
    size_t damage_count
);
ZakoStatus zako_surface_set_cursor(ZakoApp *app, uint64_t window_id, uint8_t cursor_shape);
ZakoStatus zako_surface_set_text_input(
    ZakoApp *app,
    uint64_t window_id,
    const ZakoTextInputConfig *config
);
ZakoStatus zako_surface_native_handles(
    const ZakoApp *app,
    uint64_t window_id,
    ZakoNativeHandles *out_handles
);

/* Managed wl_egl_window lifecycle (additive M3; always exported; returns
 * ZAKO_ERR_UNSUPPORTED when built without ZAKO_FEATURE_EGL).
 * Window must be mapped; duplicate creation returns ZAKO_ERR_ALREADY_RUNNING.
 * External EGLSurface contract: callers MUST call eglDestroySurface BEFORE
 * zako_window_hide/destroy, zako_surface_egl_window_destroy, or app_destroy;
 * after ZAKO_SURF_EVENT_RENEW or ZAKO_WIN_EVENT_CLOSED never reuse old ptrs. */
ZakoStatus zako_surface_egl_window_create(
    ZakoApp *app,
    uint64_t window_id,
    int32_t width,
    int32_t height,
    void **out_egl_window
);
ZakoStatus zako_surface_egl_window_resize(
    ZakoApp *app,
    uint64_t window_id,
    int32_t width,
    int32_t height,
    int32_t dx,
    int32_t dy
);
ZakoStatus zako_surface_egl_window_destroy(
    ZakoApp *app,
    uint64_t window_id
);

/* === Tray (StatusNotifierItem / ksni) === */

ZakoStatus zako_tray_create(ZakoApp *app, const ZakoTrayConfig *config, uint64_t *out_tray_id);
ZakoStatus zako_tray_destroy(ZakoApp *app, uint64_t tray_id);
ZakoStatus zako_tray_set_tooltip(ZakoApp *app, uint64_t tray_id, const ZakoStr *tooltip);
ZakoStatus zako_tray_set_title(ZakoApp *app, uint64_t tray_id, const ZakoStr *title);
ZakoStatus zako_tray_set_visible(ZakoApp *app, uint64_t tray_id, uint8_t visible);
ZakoStatus zako_tray_set_activatable(ZakoApp *app, uint64_t tray_id, uint8_t activatable);
ZakoStatus zako_tray_set_menu_json(ZakoApp *app, uint64_t tray_id, const ZakoStr *menu_json);

/* Icon pixels in ZAKO_PIXEL_PREMUL_RGBA8 or ZAKO_PIXEL_STRAIGHT_RGBA8;
 * zakochan converts to SNI big-endian ARGB32 internally.
 * Pass pixels == NULL && pixels_len == 0 && width == 0 && height == 0 to clear. */
ZakoStatus zako_tray_set_icon_rgba(
    ZakoApp *app,
    uint64_t tray_id,
    const uint8_t *pixels,
    size_t pixels_len,
    uint32_t width,
    uint32_t height,
    uint32_t pixel_format
);

/* === Clipboard === */

ZakoStatus zako_clipboard_write_text(ZakoApp *app, const ZakoStr *text);
ZakoStatus zako_clipboard_write_png(ZakoApp *app, const ZakoBytes *png);
ZakoStatus zako_clipboard_read_text(const ZakoApp *app, ZakoOwnedBytes *out_utf8);
ZakoStatus zako_clipboard_read_png(const ZakoApp *app, ZakoOwnedBytes *out_png);
/* Lightweight format probe (ZAKO_CLIPBOARD_FORMAT_* bitmask, zero pipe I/O). */
ZakoStatus zako_clipboard_formats(ZakoApp *app, uint32_t *out_mask);
ZakoStatus zako_clipboard_clear(ZakoApp *app);

/* === XDG Desktop Portal === */

/* Multi-path results are '\n'-separated UTF-8 (paths containing literal '\n' are unsupported). */
ZakoStatus zako_portal_open_file(
    ZakoApp *app,
    const ZakoFileDialogConfig *config,
    ZakoOwnedBytes *out_paths_utf8
);
ZakoStatus zako_portal_save_file(
    ZakoApp *app,
    const ZakoFileDialogConfig *config,
    ZakoOwnedBytes *out_path_utf8
);
ZakoStatus zako_portal_open_uri(ZakoApp *app, const ZakoStr *uri);
ZakoStatus zako_portal_show_notification(ZakoApp *app, const ZakoNotificationConfig *config);
ZakoStatus zako_portal_remove_notification(ZakoApp *app, const ZakoStr *id);

#ifdef __cplusplus
}
#endif

#endif /* ZAKOCHAN_H */
