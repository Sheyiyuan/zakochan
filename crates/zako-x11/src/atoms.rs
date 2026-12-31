//! Pre-interned EWMH, ICCCM, Motif, Xdnd, and Clipboard atoms.

use x11rb::atom_manager;

atom_manager! {
    pub Atoms: AtomsCookie {
        // ICCCM
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        WM_TAKE_FOCUS,
        WM_STATE,
        WM_CHANGE_STATE,
        WM_NAME,
        WM_CLASS,
        UTF8_STRING,
        STRING,
        ATOM,
        CARDINAL,
        RESOURCE_MANAGER,

        // Motif WM Hints (frameless windows)
        _MOTIF_WM_HINTS,

        // EWMH window properties & states
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_BELOW,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_MAXIMIZED_HORZ,
        _NET_WM_STATE_MAXIMIZED_VERT,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_STICKY,
        _NET_WM_STATE_MODAL,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_NORMAL,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_POPUP_MENU,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_WINDOW_OPACITY,
        _NET_WM_DESKTOP,
        _NET_WM_USER_TIME,
        _NET_ACTIVE_WINDOW,
        _NET_WM_MOVERESIZE,
        _NET_WORKAREA,
        _NET_CURRENT_DESKTOP,
        _NET_WM_PING,

        // Clipboard / ICCCM selections
        CLIPBOARD,
        PRIMARY,
        TARGETS,
        TIMESTAMP,
        MULTIPLE,
        INCR,
        ZAKO_CLIPBOARD_PROP,
        ZAKO_DND_PROP,
        TEXT_PLAIN_UTF8: b"text/plain;charset=utf-8",
        TEXT_PLAIN: b"text/plain",
        IMAGE_PNG: b"image/png",
        TEXT_URI_LIST: b"text/uri-list",

        // Xdnd v5
        XdndAware,
        XdndEnter,
        XdndPosition,
        XdndStatus,
        XdndLeave,
        XdndDrop,
        XdndFinished,
        XdndSelection,
        XdndTypeList,
        XdndActionCopy,
        XdndActionMove,
        XdndActionLink,
        XdndActionAsk,
        XdndActionPrivate,
    }
}

/// `_NET_WM_STATE` action constants (EWMH).
pub const NET_WM_STATE_REMOVE: u32 = 0;
pub const NET_WM_STATE_ADD: u32 = 1;

/// `_NET_WM_MOVERESIZE` direction constants (EWMH).
pub const NET_WM_MOVERESIZE_SIZE_TOPLEFT: u32 = 0;
pub const NET_WM_MOVERESIZE_SIZE_TOP: u32 = 1;
pub const NET_WM_MOVERESIZE_SIZE_TOPRIGHT: u32 = 2;
pub const NET_WM_MOVERESIZE_SIZE_RIGHT: u32 = 3;
pub const NET_WM_MOVERESIZE_SIZE_BOTTOMRIGHT: u32 = 4;
pub const NET_WM_MOVERESIZE_SIZE_BOTTOM: u32 = 5;
pub const NET_WM_MOVERESIZE_SIZE_BOTTOMLEFT: u32 = 6;
pub const NET_WM_MOVERESIZE_SIZE_LEFT: u32 = 7;
pub const NET_WM_MOVERESIZE_MOVE: u32 = 8;

/// `_NET_WM_DESKTOP` value meaning "visible on all workspaces".
pub const NET_WM_DESKTOP_ALL: u32 = 0xFFFF_FFFF;

/// Motif WM Hints payload (`flags`, `functions`, `decorations`, `input_mode`, `status`).
/// Setting `flags = 2` (`MWM_HINTS_DECORATIONS`) and `decorations = 0` removes window borders/titlebar.
pub const MOTIF_HINTS_FRAMELESS: [u32; 5] = [2, 0, 0, 0, 0];
pub const MOTIF_HINTS_DECORATED: [u32; 5] = [2, 0, 1, 0, 0];
