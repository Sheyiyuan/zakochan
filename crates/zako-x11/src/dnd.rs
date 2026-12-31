//! Xdnd v5 file drag-and-drop receiver emitting `AppEvent::OpenFiles`.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, CLIENT_MESSAGE_EVENT, ClientMessageData, ClientMessageEvent, ConnectionExt as _,
    EventMask, PropMode, Window,
};
use x11rb::wrapper::ConnectionExt as _;
use zako_desktop::parse_uri_list_paths;

use crate::atoms::Atoms;
use crate::clipboard::X11Clipboard;

/// Xdnd protocol version advertised on managed windows.
const XDND_VERSION: u32 = 5;

/// Validate an incoming `XdndEnter` protocol version (encoded in `data[1] >> 24`).
pub fn is_supported_xdnd_version(enter_flags: u32) -> bool {
    let version = (enter_flags >> 24) & 0xff;
    (1..=XDND_VERSION).contains(&version)
}

/// Active inbound Xdnd drag session state.
#[derive(Debug, Default)]
pub struct XdndState {
    source_window: Option<Window>,
    target_window: Option<Window>,
    has_uri_list: bool,
}

impl XdndState {
    /// Advertise `XdndAware` v5 on `xid`.
    pub fn mark_window_aware<C: Connection>(conn: &C, atoms: &Atoms, xid: Window) {
        let _ = conn.change_property32(
            PropMode::REPLACE,
            xid,
            atoms.XdndAware,
            atoms.ATOM,
            &[XDND_VERSION],
        );
    }

    /// Process an `Xdnd*` `ClientMessage`. Returns `Some(paths_utf8)` (newline-separated)
    /// when a drop succeeds with at least one local file path.
    pub fn handle_client_message<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &Atoms,
        clipboard: &X11Clipboard,
        ev: &ClientMessageEvent,
    ) -> Option<String> {
        let data = ev.data.as_data32();
        if ev.type_ == atoms.XdndEnter {
            if !is_supported_xdnd_version(data[1]) {
                self.reset();
                return None;
            }
            let source = data[0];
            let has_type_list = (data[1] & 1) != 0;
            let mut has_uri = data[2..5].contains(&atoms.TEXT_URI_LIST);
            if !has_uri && has_type_list {
                has_uri = query_xdnd_type_list(conn, atoms, source).contains(&atoms.TEXT_URI_LIST);
            }
            self.source_window = Some(source);
            self.target_window = Some(ev.window);
            self.has_uri_list = has_uri;
            return None;
        }

        if ev.type_ == atoms.XdndPosition {
            let source = data[0];
            let accept_flags: u32 = if self.has_uri_list && self.source_window == Some(source) {
                1
            } else {
                0
            };
            let action = if accept_flags != 0 {
                atoms.XdndActionCopy
            } else {
                x11rb::NONE
            };
            let status = ClientMessageEvent {
                response_type: CLIENT_MESSAGE_EVENT,
                format: 32,
                sequence: 0,
                window: source,
                type_: atoms.XdndStatus,
                data: ClientMessageData::from([ev.window, accept_flags, 0, 0, action]),
            };
            let _ = conn.send_event(false, source, EventMask::NO_EVENT, status);
            let _ = conn.flush();
            return None;
        }

        if ev.type_ == atoms.XdndLeave {
            if self.source_window == Some(data[0]) {
                self.reset();
            }
            return None;
        }

        if ev.type_ == atoms.XdndDrop {
            let source = data[0];
            let drop_timestamp = data[2];
            let target = ev.window;
            let mut accepted = false;
            let mut joined_paths = None;

            if self.has_uri_list
                && self.source_window == Some(source)
                && let Ok((_, raw)) = clipboard.request_selection_raw(
                    conn,
                    atoms,
                    atoms.XdndSelection,
                    atoms.TEXT_URI_LIST,
                    atoms.ZAKO_DND_PROP,
                    drop_timestamp,
                )
            {
                let paths = parse_uri_list_paths(&raw);
                if !paths.is_empty() {
                    accepted = true;
                    joined_paths = Some(paths.join("\n"));
                }
            }

            let finished = ClientMessageEvent {
                response_type: CLIENT_MESSAGE_EVENT,
                format: 32,
                sequence: 0,
                window: source,
                type_: atoms.XdndFinished,
                data: ClientMessageData::from([
                    target,
                    u32::from(accepted),
                    if accepted {
                        atoms.XdndActionCopy
                    } else {
                        x11rb::NONE
                    },
                    0,
                    0,
                ]),
            };
            let _ = conn.send_event(false, source, EventMask::NO_EVENT, finished);
            let _ = conn.flush();
            self.reset();
            return joined_paths;
        }

        None
    }

    fn reset(&mut self) {
        self.source_window = None;
        self.target_window = None;
        self.has_uri_list = false;
    }
}

fn query_xdnd_type_list<C: Connection>(conn: &C, atoms: &Atoms, source: Window) -> Vec<Atom> {
    conn.get_property(false, source, atoms.XdndTypeList, atoms.ATOM, 0, 1024)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(|it| it.collect()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdnd_version_validation_accepts_v1_to_v5_and_rejects_invalid() {
        assert!(!is_supported_xdnd_version(0));
        assert!(is_supported_xdnd_version(3 << 24));
        assert!(is_supported_xdnd_version((5 << 24) | 1));
        assert!(!is_supported_xdnd_version(6 << 24));
    }
}
