//! Native ICCCM X11 `CLIPBOARD` manager with verified local zero-loopback
//! self-read, lightweight `TARGETS` format probing, bounded `INCR` streaming,
//! Latin-1 `STRING` transcoding, and independent `PRIMARY` preservation.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask,
    PropMode, Property, PropertyNotifyEvent, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
    SelectionRequestEvent, Window, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use zako_desktop::{CLIPBOARD_FORMAT_PNG, CLIPBOARD_FORMAT_TEXT, RuntimeError};

use crate::atoms::Atoms;

/// Bounded per-step / per-chunk inactivity wait for remote selection replies.
pub const CLIPBOARD_TIMEOUT: Duration = Duration::from_millis(500);

/// Hard total wall-clock cap for multi-chunk `INCR` reads.
pub const INCR_READ_TOTAL_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum incoming selection payload size (32 MiB, aligned with Wayland/FFI).
pub const CLIPBOARD_MAX_BYTES: usize = 32 * 1024 * 1024;

/// Upper bound for outbound `INCR` chunks before dynamic `maximum_request_bytes` capping.
const INCR_MAX_CHUNK_SIZE: usize = 256 * 1024;
const MAX_CONCURRENT_INCR_SENDS: usize = 8;
const INCR_SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// Compute an X11-safe `INCR` chunk size bounded by `max_request_bytes - 128` and 256 KiB.
pub fn compute_incr_chunk_size(max_request_bytes: usize) -> usize {
    max_request_bytes
        .saturating_sub(128)
        .clamp(64, INCR_MAX_CHUNK_SIZE)
}

/// Transcode an X11 `STRING` (ISO-8859-1 / Latin-1) byte slice into UTF-8 bytes.
pub fn latin1_to_utf8(bytes: &[u8]) -> Vec<u8> {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        out.push(char::from(b));
    }
    out.into_bytes()
}

/// Shared immutable clipboard payload enabling zero-copy `INCR` fanout via `Arc<[u8]>`.
#[derive(Clone)]
enum LocalClipboard {
    Text(Arc<[u8]>),
    Png(Arc<[u8]>),
    #[allow(dead_code)]
    FileUri {
        uri_list: Arc<[u8]>,
        path_text: Arc<[u8]>,
    },
}

impl LocalClipboard {
    fn formats_mask(&self) -> u32 {
        match self {
            Self::Text(_) | Self::FileUri { .. } => CLIPBOARD_FORMAT_TEXT,
            Self::Png(_) => CLIPBOARD_FORMAT_PNG,
        }
    }

    fn payload_for_target(&self, atoms: &Atoms, target: Atom) -> Option<Arc<[u8]>> {
        let is_text = |a| {
            a == atoms.UTF8_STRING
                || a == atoms.TEXT_PLAIN_UTF8
                || a == atoms.TEXT_PLAIN
                || a == atoms.STRING
        };
        match self {
            Self::Text(b) if is_text(target) => Some(Arc::clone(b)),
            Self::Png(b) if target == atoms.IMAGE_PNG => Some(Arc::clone(b)),
            Self::FileUri { uri_list, .. } if target == atoms.TEXT_URI_LIST => {
                Some(Arc::clone(uri_list))
            }
            Self::FileUri { path_text, .. } if is_text(target) => Some(Arc::clone(path_text)),
            _ => None,
        }
    }

    fn targets_for(&self, atoms: &Atoms) -> Vec<Atom> {
        let mut targets = vec![atoms.TARGETS, atoms.TIMESTAMP];
        match self {
            Self::Text(_) => targets.extend_from_slice(&[
                atoms.UTF8_STRING,
                atoms.TEXT_PLAIN_UTF8,
                atoms.TEXT_PLAIN,
                atoms.STRING,
            ]),
            Self::FileUri { .. } => targets.extend_from_slice(&[
                atoms.TEXT_URI_LIST,
                atoms.UTF8_STRING,
                atoms.TEXT_PLAIN_UTF8,
                atoms.TEXT_PLAIN,
                atoms.STRING,
            ]),
            Self::Png(_) => targets.push(atoms.IMAGE_PNG),
        }
        targets
    }
}

struct IncrSendState {
    target_atom: Atom,
    payload: Arc<[u8]>,
    offset: usize,
    chunk_size: usize,
    restore_no_event: bool,
    started_at: Instant,
}

enum SelectionReadError {
    TimedOut(RuntimeError),
    Other(RuntimeError),
}

impl SelectionReadError {
    fn into_runtime_error(self) -> RuntimeError {
        match self {
            Self::TimedOut(e) | Self::Other(e) => e,
        }
    }
}

fn backend_err(ctx: &str, err: impl std::fmt::Display) -> SelectionReadError {
    SelectionReadError::Other(RuntimeError::Backend(format!("{ctx}: {err}")))
}

/// X11 ICCCM `CLIPBOARD` manager (leaves `PRIMARY` untouched).
pub struct X11Clipboard {
    pub selection_window: Window,
    local_clipboard: Option<LocalClipboard>,
    owns_clipboard: bool,
    clipboard_timestamp: u32,
    incr_sends: HashMap<(Window, Atom), IncrSendState>,
    /// Unrelated X11 events encountered while waiting synchronously for a `SelectionNotify`.
    pub deferred_events: RefCell<VecDeque<Event>>,
}

impl X11Clipboard {
    pub fn new<C: Connection>(conn: &C, screen_num: usize) -> Result<Self, RuntimeError> {
        let screen = &conn.setup().roots[screen_num];
        let win = conn
            .generate_id()
            .map_err(|e| RuntimeError::Backend(format!("clipboard window id failed: {e}")))?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            screen.root,
            -10,
            -10,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )
        .map_err(|e| RuntimeError::Backend(format!("clipboard window create failed: {e}")))?;

        Ok(Self {
            selection_window: win,
            local_clipboard: None,
            owns_clipboard: false,
            clipboard_timestamp: x11rb::CURRENT_TIME,
            incr_sends: HashMap::new(),
            deferred_events: RefCell::new(VecDeque::new()),
        })
    }

    /// Obtain a genuine X11 server timestamp using ICCCM zero-length property append.
    fn acquire_server_timestamp<C: Connection>(&self, conn: &C, atoms: &Atoms) -> u32 {
        if conn
            .change_property8(
                PropMode::APPEND,
                self.selection_window,
                atoms.ZAKO_CLIPBOARD_PROP,
                atoms.STRING,
                &[],
            )
            .is_err()
        {
            return x11rb::CURRENT_TIME;
        }
        let _ = conn.flush();
        let deadline = Instant::now() + Duration::from_millis(50);
        loop {
            match conn.poll_for_event() {
                Ok(Some(Event::PropertyNotify(ev)))
                    if ev.window == self.selection_window
                        && ev.atom == atoms.ZAKO_CLIPBOARD_PROP =>
                {
                    return ev.time;
                }
                Ok(Some(other)) => self.deferred_events.borrow_mut().push_back(other),
                Ok(None) if Instant::now() >= deadline => return x11rb::CURRENT_TIME,
                Ok(None) => std::thread::sleep(Duration::from_millis(1)),
                Err(_) => return x11rb::CURRENT_TIME,
            }
        }
    }

    /// Confirm we still own `CLIPBOARD` on the X Server (guarding against pending `SelectionClear`).
    fn is_still_clipboard_owner<C: Connection>(&self, conn: &C, atoms: &Atoms) -> bool {
        self.owns_clipboard
            && conn
                .get_selection_owner(atoms.CLIPBOARD)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|r| r.owner == self.selection_window)
    }

    pub fn write_text<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &Atoms,
        text: String,
    ) -> Result<(), RuntimeError> {
        let ts = self.acquire_server_timestamp(conn, atoms);
        self.local_clipboard = Some(LocalClipboard::Text(Arc::from(
            text.into_bytes().into_boxed_slice(),
        )));
        conn.set_selection_owner(self.selection_window, atoms.CLIPBOARD, ts)
            .map_err(|e| RuntimeError::Backend(format!("set CLIPBOARD owner failed: {e}")))?;
        let _ = conn.flush();
        self.owns_clipboard = true;
        self.clipboard_timestamp = ts;
        Ok(())
    }

    pub fn write_png<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &Atoms,
        png: Vec<u8>,
    ) -> Result<(), RuntimeError> {
        let ts = self.acquire_server_timestamp(conn, atoms);
        self.local_clipboard = Some(LocalClipboard::Png(Arc::from(png.into_boxed_slice())));
        conn.set_selection_owner(self.selection_window, atoms.CLIPBOARD, ts)
            .map_err(|e| RuntimeError::Backend(format!("set CLIPBOARD owner failed: {e}")))?;
        let _ = conn.flush();
        self.owns_clipboard = true;
        self.clipboard_timestamp = ts;
        Ok(())
    }

    pub fn clear<C: Connection>(&mut self, conn: &C, atoms: &Atoms) -> Result<(), RuntimeError> {
        self.local_clipboard = None;
        if self.owns_clipboard {
            let _ =
                conn.set_selection_owner(x11rb::NONE, atoms.CLIPBOARD, self.clipboard_timestamp);
            self.owns_clipboard = false;
        }
        self.clear_all_incr_sends(conn);
        let _ = conn.flush();
        Ok(())
    }

    pub fn on_selection_clear(&mut self, atoms: &Atoms, selection: Atom) {
        if selection == atoms.CLIPBOARD {
            self.owns_clipboard = false;
            self.local_clipboard = None;
        }
    }

    /// Lightweight format probe (`ZAKO_CLIPBOARD_FORMAT_*`): zero payload read.
    pub fn formats<C: Connection>(&self, conn: &C, atoms: &Atoms) -> u32 {
        if self.is_still_clipboard_owner(conn, atoms) {
            return self
                .local_clipboard
                .as_ref()
                .map_or(0, LocalClipboard::formats_mask);
        }
        let owner = conn
            .get_selection_owner(atoms.CLIPBOARD)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.owner)
            .unwrap_or(x11rb::NONE);
        if owner == x11rb::NONE {
            return 0;
        }
        if owner == self.selection_window {
            return self
                .local_clipboard
                .as_ref()
                .map_or(0, LocalClipboard::formats_mask);
        }
        let Ok((prop_type, data)) = self.request_selection_raw(
            conn,
            atoms,
            atoms.CLIPBOARD,
            atoms.TARGETS,
            atoms.ZAKO_CLIPBOARD_PROP,
            x11rb::CURRENT_TIME,
        ) else {
            return 0;
        };
        if prop_type != atoms.ATOM && prop_type != u32::from(AtomEnum::ATOM) {
            return 0;
        }
        let mut mask = 0u32;
        for &chunk in data.as_chunks::<4>().0 {
            let atom = u32::from_ne_bytes(chunk);
            if atom == atoms.UTF8_STRING
                || atom == atoms.TEXT_PLAIN_UTF8
                || atom == atoms.TEXT_PLAIN
                || atom == atoms.STRING
            {
                mask |= CLIPBOARD_FORMAT_TEXT;
            }
            if atom == atoms.IMAGE_PNG {
                mask |= CLIPBOARD_FORMAT_PNG;
            }
        }
        mask
    }

    pub fn read_text<C: Connection>(&self, conn: &C, atoms: &Atoms) -> Result<Vec<u8>, RuntimeError> {
        if self.is_still_clipboard_owner(conn, atoms) {
            return match self.local_clipboard.as_ref() {
                Some(LocalClipboard::Text(b)) | Some(LocalClipboard::FileUri { path_text: b, .. }) => {
                    Ok(b.to_vec())
                }
                _ => Ok(Vec::new()),
            };
        }
        for target in [
            atoms.UTF8_STRING,
            atoms.TEXT_PLAIN_UTF8,
            atoms.TEXT_PLAIN,
            atoms.STRING,
        ] {
            match self.request_selection_raw_inner(
                conn,
                atoms,
                atoms.CLIPBOARD,
                target,
                atoms.ZAKO_CLIPBOARD_PROP,
                x11rb::CURRENT_TIME,
            ) {
                Ok((prop_type, data)) if !data.is_empty() => {
                    if target == atoms.STRING || prop_type == atoms.STRING {
                        return Ok(latin1_to_utf8(&data));
                    }
                    return Ok(data);
                }
                Ok(_) | Err(SelectionReadError::Other(_)) => continue,
                Err(SelectionReadError::TimedOut(_)) => return Ok(Vec::new()),
            }
        }
        Ok(Vec::new())
    }

    pub fn read_png<C: Connection>(&self, conn: &C, atoms: &Atoms) -> Result<Vec<u8>, RuntimeError> {
        if self.is_still_clipboard_owner(conn, atoms) {
            return match self.local_clipboard.as_ref() {
                Some(LocalClipboard::Png(bytes)) => Ok(bytes.to_vec()),
                _ => Ok(Vec::new()),
            };
        }
        match self.request_selection_raw(
            conn,
            atoms,
            atoms.CLIPBOARD,
            atoms.IMAGE_PNG,
            atoms.ZAKO_CLIPBOARD_PROP,
            x11rb::CURRENT_TIME,
        ) {
            Ok((_, data)) => Ok(data),
            Err(_) => Ok(Vec::new()),
        }
    }

    /// Perform a bounded ICCCM `ConvertSelection` transfer (including `INCR` streaming).
    pub fn request_selection_raw<C: Connection>(
        &self,
        conn: &C,
        atoms: &Atoms,
        selection: Atom,
        target: Atom,
        property: Atom,
        time: u32,
    ) -> Result<(Atom, Vec<u8>), RuntimeError> {
        self.request_selection_raw_inner(conn, atoms, selection, target, property, time)
            .map_err(SelectionReadError::into_runtime_error)
    }

    fn request_selection_raw_inner<C: Connection>(
        &self,
        conn: &C,
        atoms: &Atoms,
        selection: Atom,
        target: Atom,
        property: Atom,
        time: u32,
    ) -> Result<(Atom, Vec<u8>), SelectionReadError> {
        let owner = conn
            .get_selection_owner(selection)
            .map_err(|e| backend_err("get_selection_owner failed", e))?
            .reply()
            .map_err(|e| backend_err("get_selection_owner reply failed", e))?
            .owner;
        if owner == x11rb::NONE || owner == self.selection_window {
            return Ok((x11rb::NONE, Vec::new()));
        }

        let _ = conn.delete_property(self.selection_window, property);
        conn.convert_selection(self.selection_window, selection, target, property, time)
            .map_err(|e| backend_err("convert_selection failed", e))?;
        let _ = conn.flush();

        let deadline = Instant::now() + CLIPBOARD_TIMEOUT;
        let notify = self.wait_for_selection_notify(conn, selection, target, deadline)?;
        if notify.property == x11rb::NONE {
            return Ok((x11rb::NONE, Vec::new()));
        }

        let reply = conn
            .get_property(
                true,
                self.selection_window,
                notify.property,
                AtomEnum::ANY,
                0,
                (CLIPBOARD_MAX_BYTES / 4) as u32,
            )
            .map_err(|e| backend_err("get_property failed", e))?
            .reply()
            .map_err(|e| backend_err("get_property reply failed", e))?;

        if reply.type_ == atoms.INCR {
            let data = self.read_incr_property(conn, notify.property)?;
            return Ok((target, data));
        }

        if reply.bytes_after > 0 || reply.value.len() > CLIPBOARD_MAX_BYTES {
            let _ = conn.delete_property(self.selection_window, notify.property);
            let _ = conn.flush();
            return Err(SelectionReadError::Other(RuntimeError::Backend(
                "clipboard selection exceeds 32 MiB limit".into(),
            )));
        }
        Ok((reply.type_, reply.value))
    }

    fn wait_for_selection_notify<C: Connection>(
        &self,
        conn: &C,
        selection: Atom,
        target: Atom,
        deadline: Instant,
    ) -> Result<SelectionNotifyEvent, SelectionReadError> {
        loop {
            match conn.poll_for_event() {
                Ok(Some(Event::SelectionNotify(ev)))
                    if ev.requestor == self.selection_window
                        && ev.selection == selection
                        && ev.target == target =>
                {
                    return Ok(ev);
                }
                Ok(Some(other)) => self.deferred_events.borrow_mut().push_back(other),
                Ok(None) if Instant::now() >= deadline => {
                    return Err(SelectionReadError::TimedOut(RuntimeError::Backend(
                        "X11 selection read timed out".into(),
                    )));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => return Err(backend_err("X11 poll during selection failed", e)),
            }
        }
    }

    fn read_incr_property<C: Connection>(
        &self,
        conn: &C,
        property: Atom,
    ) -> Result<Vec<u8>, SelectionReadError> {
        let mut out = Vec::new();
        let total_deadline = Instant::now() + INCR_READ_TOTAL_TIMEOUT;
        let mut chunk_deadline = (Instant::now() + CLIPBOARD_TIMEOUT).min(total_deadline);
        loop {
            match conn.poll_for_event() {
                Ok(Some(Event::PropertyNotify(ev)))
                    if ev.window == self.selection_window
                        && ev.atom == property
                        && ev.state == Property::NEW_VALUE =>
                {
                    let reply = conn
                        .get_property(
                            true,
                            self.selection_window,
                            property,
                            AtomEnum::ANY,
                            0,
                            (CLIPBOARD_MAX_BYTES / 4) as u32,
                        )
                        .map_err(|e| backend_err("INCR get_property failed", e))?
                        .reply()
                        .map_err(|e| backend_err("INCR get_property reply failed", e))?;
                    if reply.bytes_after > 0
                        || out.len().saturating_add(reply.value.len()) > CLIPBOARD_MAX_BYTES
                    {
                        let _ = conn.delete_property(self.selection_window, property);
                        let _ = conn.flush();
                        return Err(SelectionReadError::Other(RuntimeError::Backend(
                            "INCR clipboard payload exceeds 32 MiB limit".into(),
                        )));
                    }
                    if reply.value.is_empty() {
                        return Ok(out);
                    }
                    out.extend_from_slice(&reply.value);
                    chunk_deadline = (Instant::now() + CLIPBOARD_TIMEOUT).min(total_deadline);
                }
                Ok(Some(other)) => self.deferred_events.borrow_mut().push_back(other),
                Ok(None) if Instant::now() >= chunk_deadline => {
                    let _ = conn.delete_property(self.selection_window, property);
                    let _ = conn.flush();
                    return Err(SelectionReadError::TimedOut(RuntimeError::Backend(
                        "INCR clipboard read timed out".into(),
                    )));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => return Err(backend_err("INCR poll failed", e)),
            }
        }
    }

    fn restore_requestor_mask_if_unused<C: Connection>(
        &self,
        conn: &C,
        requestor: Window,
        restore_no_event: bool,
    ) {
        if restore_no_event && !self.incr_sends.keys().any(|&(w, _)| w == requestor) {
            let _ = conn.change_window_attributes(
                requestor,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT),
            );
        }
    }

    /// Reap expired outbound `INCR` transfers and restore foreign window event masks.
    pub fn reap_stale_incr_sends<C: Connection>(&mut self, conn: &C) {
        if self.incr_sends.is_empty() {
            return;
        }
        let now = Instant::now();
        let expired: Vec<(Window, Atom)> = self
            .incr_sends
            .iter()
            .filter_map(|(&k, st)| {
                (now.duration_since(st.started_at) >= INCR_SEND_TIMEOUT).then_some(k)
            })
            .collect();
        for key in expired {
            if let Some(st) = self.incr_sends.remove(&key) {
                self.restore_requestor_mask_if_unused(conn, key.0, st.restore_no_event);
            }
        }
    }

    fn clear_all_incr_sends<C: Connection>(&mut self, conn: &C) {
        let entries: Vec<((Window, Atom), IncrSendState)> = self.incr_sends.drain().collect();
        for ((requestor, _), st) in entries {
            self.restore_requestor_mask_if_unused(conn, requestor, st.restore_no_event);
        }
    }

    /// Answer an inbound `SelectionRequest` from another X11 client (supporting `INCR`).
    pub fn handle_selection_request<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &Atoms,
        req: &SelectionRequestEvent,
        requestor_is_managed: bool,
    ) {
        self.reap_stale_incr_sends(conn);
        let prop = if req.property == x11rb::NONE {
            req.target
        } else {
            req.property
        };
        let mut served_prop = x11rb::NONE;

        if req.selection == atoms.CLIPBOARD
            && let Some(content) = self.local_clipboard.as_ref()
        {
            if req.target == atoms.TARGETS {
                let targets = content.targets_for(atoms);
                if conn
                    .change_property32(PropMode::REPLACE, req.requestor, prop, atoms.ATOM, &targets)
                    .is_ok()
                {
                    served_prop = prop;
                }
            } else if req.target == atoms.TIMESTAMP {
                if conn
                    .change_property32(
                        PropMode::REPLACE,
                        req.requestor,
                        prop,
                        AtomEnum::INTEGER,
                        &[self.clipboard_timestamp],
                    )
                    .is_ok()
                {
                    served_prop = prop;
                }
            } else if let Some(payload) = content.payload_for_target(atoms, req.target) {
                served_prop = self.serve_payload(conn, atoms, req, prop, payload, requestor_is_managed);
            }
        }

        let notify = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: req.time,
            requestor: req.requestor,
            selection: req.selection,
            target: req.target,
            property: served_prop,
        };
        let _ = conn.send_event(false, req.requestor, EventMask::NO_EVENT, notify);
        let _ = conn.flush();
    }

    fn serve_payload<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &Atoms,
        req: &SelectionRequestEvent,
        prop: Atom,
        payload: Arc<[u8]>,
        requestor_is_managed: bool,
    ) -> Atom {
        let chunk_size = compute_incr_chunk_size(conn.maximum_request_bytes());
        if payload.len() <= chunk_size {
            return if conn
                .change_property8(PropMode::REPLACE, req.requestor, prop, req.target, &payload)
                .is_ok()
            {
                prop
            } else {
                x11rb::NONE
            };
        }

        let key = (req.requestor, prop);
        if self.incr_sends.len() >= MAX_CONCURRENT_INCR_SENDS && !self.incr_sends.contains_key(&key)
        {
            return x11rb::NONE;
        }
        let restore_no_event = !requestor_is_managed && req.requestor != self.selection_window;
        if restore_no_event {
            let _ = conn.change_window_attributes(
                req.requestor,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            );
        }
        let total_len = payload.len().min(u32::MAX as usize) as u32;
        if conn
            .change_property32(PropMode::REPLACE, req.requestor, prop, atoms.INCR, &[total_len])
            .is_ok()
        {
            self.incr_sends.insert(
                key,
                IncrSendState {
                    target_atom: req.target,
                    payload,
                    offset: 0,
                    chunk_size,
                    restore_no_event,
                    started_at: Instant::now(),
                },
            );
            prop
        } else {
            self.restore_requestor_mask_if_unused(conn, req.requestor, restore_no_event);
            x11rb::NONE
        }
    }

    /// Advance active outbound `INCR` transfers when the requestor deletes the property.
    pub fn handle_property_notify<C: Connection>(&mut self, conn: &C, ev: &PropertyNotifyEvent) {
        if ev.state != Property::DELETE {
            return;
        }
        let key = (ev.window, ev.atom);
        let Some(state) = self.incr_sends.get_mut(&key) else {
            return;
        };
        if state.offset >= state.payload.len() {
            let target_atom = state.target_atom;
            let _ = conn.change_property8(PropMode::REPLACE, ev.window, ev.atom, target_atom, &[]);
            if let Some(done) = self.incr_sends.remove(&key) {
                self.restore_requestor_mask_if_unused(conn, ev.window, done.restore_no_event);
            }
            let _ = conn.flush();
            return;
        }
        let end = (state.offset + state.chunk_size).min(state.payload.len());
        let target_atom = state.target_atom;
        let payload = Arc::clone(&state.payload);
        let start = state.offset;
        state.offset = end;
        state.started_at = Instant::now();
        if conn
            .change_property8(
                PropMode::REPLACE,
                ev.window,
                ev.atom,
                target_atom,
                &payload[start..end],
            )
            .is_err()
            && let Some(failed) = self.incr_sends.remove(&key)
        {
            self.restore_requestor_mask_if_unused(conn, ev.window, failed.restore_no_event);
        }
        let _ = conn.flush();
    }

    pub fn destroy<C: Connection>(&mut self, conn: &C) {
        self.clear_all_incr_sends(conn);
        let _ = conn.destroy_window(self.selection_window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin1_string_transcodes_to_valid_utf8() {
        let raw = [0x63, 0x61, 0x66, 0xe9, b' ', 0xa3];
        let utf8 = latin1_to_utf8(&raw);
        assert_eq!(std::str::from_utf8(&utf8).unwrap(), "café £");
    }

    #[test]
    fn incr_chunk_size_respects_maximum_request_bytes_and_cap() {
        assert_eq!(compute_incr_chunk_size(16_384), 16_384 - 128);
        assert_eq!(compute_incr_chunk_size(65_536), 65_536 - 128);
        assert_eq!(compute_incr_chunk_size(16 * 1024 * 1024), INCR_MAX_CHUNK_SIZE);
        assert_eq!(compute_incr_chunk_size(100), 64);
    }
}
