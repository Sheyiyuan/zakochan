//! Native Wayland clipboard (`wl_data_device_manager`), primary selection
//! (`zwp_primary_selection_v1`), SIGPIPE-safe pipe writers, bounded `poll`
//! readers, and `text/uri-list` file drag-and-drop.

use std::io;
use std::os::fd::AsFd;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;

use smithay_client_toolkit::{
    data_device_manager::{
        WritePipe,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{CopyPasteSource, DataSourceHandler},
    },
    primary_selection::{
        device::{PrimarySelectionDevice, PrimarySelectionDeviceHandler},
        selection::{PrimarySelectionSource, PrimarySelectionSourceHandler},
    },
};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{
        wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
        wl_data_source::WlDataSource, wl_seat, wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
};
use zako_core::clipboard::{
    ClipboardContent, ClipboardMimeKind, file_uri_to_path, is_png_mime, is_text_mime,
    is_uri_list_mime, select_preferred_mime, spawn_pipe_writer,
};

use crate::{
    AppEvent, PendingEvent, WaylandError,
    clipboard_io::{CLIPBOARD_MAX_BYTES, CLIPBOARD_READ_TIMEOUT, SigpipeSafePipeWriter, read_fd_bounded},
    state::WaylandState,
};

/// Clipboard format availability bitmask matching `ZAKO_CLIPBOARD_FORMAT_*`.
pub const CLIPBOARD_FORMAT_TEXT: u32 = 1 << 0;
pub const CLIPBOARD_FORMAT_PNG: u32 = 1 << 1;

/// Compute the lightweight `ZakoClipboardFormatMask` from an offer's MIME list
/// without performing any pipe reads or copies.
pub fn formats_mask_for_mimes(mimes: &[String]) -> u32 {
    let mut mask = 0u32;
    for m in mimes {
        if is_text_mime(m) {
            mask |= CLIPBOARD_FORMAT_TEXT;
        }
        if is_png_mime(m) {
            mask |= CLIPBOARD_FORMAT_PNG;
        }
    }
    mask
}

/// Compute the lightweight `ZakoClipboardFormatMask` from owned local content.
pub fn formats_mask_for_local_content(content: Option<&ClipboardContent>) -> u32 {
    match content {
        Some(ClipboardContent::Text(_)) | Some(ClipboardContent::FileUri { .. }) => {
            CLIPBOARD_FORMAT_TEXT
        }
        Some(ClipboardContent::Png(_)) => CLIPBOARD_FORMAT_PNG,
        None => 0,
    }
}

/// Pure protocol rule for `wl_data_offer::finish()` on `drop_performed`:
/// Wayland forbids calling `finish()` unless a valid MIME was accepted, a
/// concrete non-`Ask` action was negotiated, and receiving the payload succeeded.
pub fn should_finish_dnd_offer(
    has_uri_mime: bool,
    selected_action: DndAction,
    read_ok: bool,
) -> bool {
    has_uri_mime && !selected_action.is_empty() && selected_action != DndAction::Ask && read_ok
}

/// Select the preferred MIME from an offer list filtered by `want_kind`.
pub fn select_offer_mime_for_kind(
    mimes: &[String],
    want_kind: ClipboardMimeKind,
) -> Option<String> {
    let mut filtered = String::new();
    for m in mimes {
        let keep = match want_kind {
            ClipboardMimeKind::Png => is_png_mime(m),
            ClipboardMimeKind::Text => is_text_mime(m),
        };
        if keep {
            filtered.push_str(m);
            filtered.push('\n');
        }
    }
    let (kind, mime) = select_preferred_mime(&filtered)?;
    (kind == want_kind).then_some(mime)
}

/// Parse an RFC 2483 `text/uri-list` payload into local filesystem paths.
pub fn parse_uri_list_paths(raw: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(raw);
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(path) = file_uri_to_path(trimmed) {
            out.push(path.to_string_lossy().into_owned());
        }
    }
    out
}

/// Clipboard, primary selection, and DnD state owned by [`WaylandState`].
pub struct ClipboardState {
    pub seat: Option<wl_seat::WlSeat>,
    pub data_device: Option<DataDevice>,
    pub primary_device: Option<PrimarySelectionDevice>,
    pub copy_source: Option<CopyPasteSource>,
    pub primary_source: Option<PrimarySelectionSource>,
    pub local_content: Option<ClipboardContent>,
    /// Separate payload for `zwp_primary_selection_v1` so writing a PNG to the
    /// regular clipboard never corrupts middle-click primary text paste.
    pub local_primary_content: Option<ClipboardContent>,
    pub selection_seq: u64,
    pub selection_marker: Option<String>,
    pub owns_selection: bool,
    pub owns_primary: bool,
    pub dropped_files: Vec<String>,
    pub pipe_shutdown: Arc<AtomicBool>,
    pub writer_threads: Vec<thread::JoinHandle<io::Result<()>>>,
}

impl Default for ClipboardState {
    fn default() -> Self {
        Self {
            seat: None,
            data_device: None,
            primary_device: None,
            copy_source: None,
            primary_source: None,
            local_content: None,
            local_primary_content: None,
            selection_seq: 0,
            selection_marker: None,
            owns_selection: false,
            owns_primary: false,
            dropped_files: Vec::new(),
            pipe_shutdown: Arc::new(AtomicBool::new(false)),
            writer_threads: Vec::new(),
        }
    }
}

impl ClipboardState {
    fn reap_finished_writers(&mut self) {
        let mut remaining = Vec::with_capacity(self.writer_threads.len());
        for handle in self.writer_threads.drain(..) {
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                remaining.push(handle);
            }
        }
        self.writer_threads = remaining;
    }

    fn spawn_writer(&mut self, pipe: WritePipe, payload: Vec<u8>) {
        self.reap_finished_writers();
        let writer = SigpipeSafePipeWriter::new(pipe, Arc::clone(&self.pipe_shutdown));
        if let Ok(handle) = spawn_pipe_writer(writer, payload) {
            self.writer_threads.push(handle);
        }
    }

    /// Gracefully stop and join all active clipboard pipe-writer threads.
    pub fn shutdown(&mut self) {
        self.pipe_shutdown.store(true, Ordering::Release);
        for handle in self.writer_threads.drain(..) {
            let _ = handle.join();
        }
        self.copy_source = None;
        self.primary_source = None;
        self.primary_device = None;
        self.data_device = None;
        self.seat = None;
        self.selection_marker = None;
        self.owns_selection = false;
        self.owns_primary = false;
    }
}

impl WaylandState {
    /// Bind data-device and optional primary-selection-device for `seat`.
    pub fn bind_clipboard_for_seat(&mut self, seat: &wl_seat::WlSeat) {
        if self.clipboard.seat.is_some() {
            return;
        }
        self.clipboard.seat = Some(seat.clone());
        if let Some(mgr) = &self.data_device_mgr {
            self.clipboard.data_device = Some(mgr.get_data_device(&self.qh, seat));
        }
        if let Some(pmgr) = &self.primary_selection_mgr {
            self.clipboard.primary_device = Some(pmgr.get_selection_device(&self.qh, seat));
        }
    }

    /// Release clipboard devices when their owning seat disappears.
    pub fn unbind_clipboard_for_seat(&mut self, seat: &wl_seat::WlSeat) {
        if self.clipboard.seat.as_ref() != Some(seat) {
            return;
        }
        self.clipboard.copy_source = None;
        self.clipboard.primary_source = None;
        self.clipboard.primary_device = None;
        self.clipboard.data_device = None;
        self.clipboard.seat = None;
        self.clipboard.selection_marker = None;
        self.clipboard.owns_selection = false;
        self.clipboard.owns_primary = false;
    }

    pub fn clipboard_write_text(&mut self, text: String) -> Result<(), WaylandError> {
        let content = ClipboardContent::Text(text);
        self.clipboard_write_content(content, true)
    }

    pub fn clipboard_write_png(&mut self, png: Vec<u8>) -> Result<(), WaylandError> {
        let content = ClipboardContent::Png(png);
        self.clipboard_write_content(content, false)
    }

    fn clipboard_write_content(
        &mut self,
        content: ClipboardContent,
        sync_primary: bool,
    ) -> Result<(), WaylandError> {
        let mimes: Vec<&str> = content.offered_mimes().to_vec();
        self.clipboard.local_content = Some(content.clone());

        if let (Some(mgr), Some(dev)) = (&self.data_device_mgr, &self.clipboard.data_device) {
            self.clipboard.selection_seq = self.clipboard.selection_seq.wrapping_add(1);
            let marker = format!(
                "application/x-zakochan-owner-{}-{}",
                std::process::id(),
                self.clipboard.selection_seq
            );
            let mut source_mimes = Vec::with_capacity(mimes.len() + 1);
            source_mimes.extend(mimes.iter().copied());
            source_mimes.push(marker.as_str());
            let source = mgr.create_copy_paste_source(&self.qh, source_mimes);
            source.set_selection(dev, self.last_input_serial);
            self.clipboard.copy_source = Some(source);
            self.clipboard.selection_marker = Some(marker);
            self.clipboard.owns_selection = true;
        } else {
            self.clipboard.copy_source = None;
            self.clipboard.selection_marker = None;
            self.clipboard.owns_selection = false;
        }

        if sync_primary
            && let (Some(pmgr), Some(pdev)) =
                (&self.primary_selection_mgr, &self.clipboard.primary_device)
        {
            self.clipboard.local_primary_content = Some(content);
            let psource = pmgr.create_selection_source(&self.qh, mimes.iter().copied());
            psource.set_selection(pdev, self.last_input_serial);
            self.clipboard.primary_source = Some(psource);
            self.clipboard.owns_primary = true;
        }

        let _ = self.conn.flush();
        Ok(())
    }

    pub fn clipboard_clear(&mut self) -> Result<(), WaylandError> {
        self.clipboard.local_content = None;
        self.clipboard.local_primary_content = None;
        self.clipboard.selection_marker = None;
        self.clipboard.owns_selection = false;
        self.clipboard.owns_primary = false;
        self.clipboard.copy_source = None;
        self.clipboard.primary_source = None;

        if let Some(dev) = &self.clipboard.data_device {
            dev.unset_selection(self.last_input_serial);
        }
        if let Some(pdev) = &self.clipboard.primary_device {
            pdev.unset_selection(self.last_input_serial);
        }
        let _ = self.conn.flush();
        Ok(())
    }

    /// Lightweight query of available clipboard formats (`CLIPBOARD_FORMAT_*`),
    /// inspecting only owned local state or remote offer MIME lists with zero
    /// pipe I/O.
    pub fn clipboard_formats(&self) -> u32 {
        if self.clipboard.owns_selection {
            return formats_mask_for_local_content(self.clipboard.local_content.as_ref());
        }
        let Some(dev) = &self.clipboard.data_device else {
            return 0;
        };
        let Some(offer) = dev.data().selection_offer() else {
            return 0;
        };
        offer.with_mime_types(formats_mask_for_mimes)
    }

    pub fn clipboard_read_text(&self) -> Result<Vec<u8>, WaylandError> {
        if self.clipboard.owns_selection {
            return Ok(match &self.clipboard.local_content {
                Some(ClipboardContent::Text(s)) => s.as_bytes().to_vec(),
                Some(ClipboardContent::FileUri { path_text, .. }) => path_text.as_bytes().to_vec(),
                _ => Vec::new(),
            });
        }
        let bytes = self.read_remote_selection(ClipboardMimeKind::Text)?;
        if bytes.is_empty() {
            return Ok(Vec::new());
        }
        match String::from_utf8(bytes) {
            Ok(s) => Ok(s.into_bytes()),
            Err(err) => Ok(String::from_utf8_lossy(err.as_bytes())
                .into_owned()
                .into_bytes()),
        }
    }

    pub fn clipboard_read_png(&self) -> Result<Vec<u8>, WaylandError> {
        if self.clipboard.owns_selection {
            return Ok(match &self.clipboard.local_content {
                Some(ClipboardContent::Png(bytes)) => bytes.clone(),
                _ => Vec::new(),
            });
        }
        self.read_remote_selection(ClipboardMimeKind::Png)
    }

    fn read_remote_selection(&self, kind: ClipboardMimeKind) -> Result<Vec<u8>, WaylandError> {
        let Some(dev) = &self.clipboard.data_device else {
            return Ok(Vec::new());
        };
        let Some(offer) = dev.data().selection_offer() else {
            return Ok(Vec::new());
        };
        let chosen = offer.with_mime_types(|mimes| select_offer_mime_for_kind(mimes, kind));
        let Some(mime) = chosen else {
            return Ok(Vec::new());
        };
        let pipe = offer
            .receive(mime)
            .map_err(|err| WaylandError::Backend(format!("clipboard receive failed: {err}")))?;
        let _ = self.conn.flush();
        read_fd_bounded(pipe.as_fd(), CLIPBOARD_READ_TIMEOUT, CLIPBOARD_MAX_BYTES)
    }

    fn accept_dnd_offer_if_uri_list(&self, offer: &DragOffer) {
        let uri_mime = offer.with_mime_types(|mimes| {
            mimes.iter().find(|m| is_uri_list_mime(m)).cloned()
        });
        if let Some(mime) = uri_mime {
            offer.accept_mime_type(offer.serial, Some(mime));
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        } else {
            offer.accept_mime_type(offer.serial, None);
            offer.set_actions(DndAction::None, DndAction::None);
        }
    }
}

impl DataDeviceHandler for WaylandState {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        data_device: &WlDataDevice,
        _x: f64,
        _y: f64,
        _wl_surface: &WlSurface,
    ) {
        if let Some(dev) = &self.clipboard.data_device
            && dev.inner() == data_device
            && let Some(offer) = dev.data().drag_offer()
        {
            self.accept_dnd_offer_if_uri_list(&offer);
        }
    }

    fn leave(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _data_device: &WlDataDevice) {}

    fn motion(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        data_device: &WlDataDevice,
        _x: f64,
        _y: f64,
    ) {
        if let Some(dev) = &self.clipboard.data_device
            && dev.inner() == data_device
            && let Some(offer) = dev.data().drag_offer()
        {
            self.accept_dnd_offer_if_uri_list(&offer);
        }
    }

    fn selection(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        data_device: &WlDataDevice,
    ) {
        let is_own_offer = self
            .clipboard
            .data_device
            .as_ref()
            .filter(|dev| dev.inner() == data_device)
            .and_then(|dev| dev.data().selection_offer())
            .is_some_and(|offer| {
                self.clipboard.selection_marker.as_ref().is_some_and(|marker| {
                    offer.with_mime_types(|mimes| mimes.iter().any(|m| m == marker))
                })
            });
        if !is_own_offer {
            self.clipboard.owns_selection = false;
            self.clipboard.selection_marker = None;
        }
    }

    fn drop_performed(
        &mut self,
        conn: &Connection,
        _qh: &QueueHandle<Self>,
        data_device: &WlDataDevice,
    ) {
        let Some(offer) = self
            .clipboard
            .data_device
            .as_ref()
            .filter(|d| d.inner() == data_device)
            .and_then(|d| d.data().drag_offer())
        else {
            return;
        };

        let uri_mime = offer.with_mime_types(|mimes| {
            mimes.iter().find(|m| is_uri_list_mime(m)).cloned()
        });
        let action_ok =
            !offer.selected_action.is_empty() && offer.selected_action != DndAction::Ask;
        let mut parsed_paths = Vec::new();
        let mut read_ok = false;
        if action_ok
            && let Some(mime) = uri_mime.as_ref()
            && let Ok(pipe) = offer.receive(mime.clone())
        {
            let _ = conn.flush();
            if let Ok(raw) =
                read_fd_bounded(pipe.as_fd(), CLIPBOARD_READ_TIMEOUT, 1024 * 1024)
            {
                parsed_paths = parse_uri_list_paths(&raw);
                read_ok = true;
            }
        }
        if should_finish_dnd_offer(uri_mime.is_some(), offer.selected_action, read_ok) {
            offer.finish();
        }
        offer.destroy();
        let _ = conn.flush();

        if !parsed_paths.is_empty() {
            let joined = parsed_paths.join("\n");
            self.clipboard.dropped_files = parsed_paths;
            self.push_event(PendingEvent::App(AppEvent::OpenFiles {
                paths_utf8: joined,
            }));
        }
    }
}

impl DataOfferHandler for WaylandState {
    fn source_actions(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _offer: &mut DragOffer,
        _actions: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _offer: &mut DragOffer,
        _actions: DndAction,
    ) {
    }
}

impl DataSourceHandler for WaylandState {
    fn accept_mime(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
        _mime: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
        mime: String,
        fd: WritePipe,
    ) {
        if let Some(payload) = self
            .clipboard
            .local_content
            .as_ref()
            .and_then(|c| c.payload_for_mime(&mime))
            .map(|b| b.to_vec())
        {
            self.clipboard.spawn_writer(fd, payload);
        }
    }

    fn cancelled(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        source: &WlDataSource,
    ) {
        if self
            .clipboard
            .copy_source
            .as_ref()
            .is_some_and(|s| s.inner() == source)
        {
            self.clipboard.copy_source = None;
            self.clipboard.selection_marker = None;
            self.clipboard.owns_selection = false;
        }
    }

    fn dnd_dropped(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
    ) {
    }

    fn dnd_finished(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
    ) {
    }

    fn action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
        _action: DndAction,
    ) {
    }
}

impl PrimarySelectionDeviceHandler for WaylandState {
    fn selection(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _primary_selection_device: &ZwpPrimarySelectionDeviceV1,
    ) {
        if self.clipboard.primary_source.is_none() {
            self.clipboard.owns_primary = false;
        }
    }
}

impl PrimarySelectionSourceHandler for WaylandState {
    fn send_request(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &ZwpPrimarySelectionSourceV1,
        mime: String,
        write_pipe: WritePipe,
    ) {
        if let Some(payload) = self
            .clipboard
            .local_primary_content
            .as_ref()
            .and_then(|c| c.payload_for_mime(&mime))
            .map(|b| b.to_vec())
        {
            self.clipboard.spawn_writer(write_pipe, payload);
        }
    }

    fn cancelled(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
    ) {
        if self
            .clipboard
            .primary_source
            .as_ref()
            .is_some_and(|s| s.inner() == source)
        {
            self.clipboard.primary_source = None;
            self.clipboard.owns_primary = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::OwnedFd;
    use std::time::Duration;

    #[test]
    fn select_offer_mime_and_formats_mask_cover_text_and_png() {
        let mimes = vec![
            "text/plain".to_string(),
            "image/png".to_string(),
            "text/plain;charset=utf-8".to_string(),
            "application/x-zakochan-owner-1-1".to_string(),
        ];
        assert_eq!(
            formats_mask_for_mimes(&mimes),
            CLIPBOARD_FORMAT_TEXT | CLIPBOARD_FORMAT_PNG
        );
        assert_eq!(
            select_offer_mime_for_kind(&mimes, ClipboardMimeKind::Text),
            Some("text/plain;charset=utf-8".to_string())
        );
        assert_eq!(
            select_offer_mime_for_kind(&mimes, ClipboardMimeKind::Png),
            Some("image/png".to_string())
        );

        let text_only = vec!["UTF8_STRING".to_string()];
        assert_eq!(formats_mask_for_mimes(&text_only), CLIPBOARD_FORMAT_TEXT);
        assert_eq!(
            select_offer_mime_for_kind(&text_only, ClipboardMimeKind::Png),
            None
        );
        assert_eq!(formats_mask_for_local_content(None), 0);
        assert_eq!(
            formats_mask_for_local_content(Some(&ClipboardContent::Text("hi".into()))),
            CLIPBOARD_FORMAT_TEXT
        );
        assert_eq!(
            formats_mask_for_local_content(Some(&ClipboardContent::Png(vec![1, 2]))),
            CLIPBOARD_FORMAT_PNG
        );
    }

    #[test]
    fn dnd_finish_guard_rejects_empty_ask_missing_mime_and_failed_read() {
        assert!(should_finish_dnd_offer(true, DndAction::Copy, true));
        assert!(should_finish_dnd_offer(true, DndAction::Move, true));
        assert!(!should_finish_dnd_offer(false, DndAction::Copy, true));
        assert!(!should_finish_dnd_offer(true, DndAction::empty(), true));
        assert!(!should_finish_dnd_offer(true, DndAction::Ask, true));
        assert!(!should_finish_dnd_offer(true, DndAction::Copy, false));
    }

    #[test]
    fn parse_uri_list_ignores_comments_and_decodes_utf8_paths() {
        let raw = b"# comment\r\nfile:///tmp/hello%20world.png\r\n\nfile:///tmp/%E4%B8%AD%E6%96%87.txt\r\nhttps://example.com/skip\r\n";
        assert_eq!(
            parse_uri_list_paths(raw),
            vec!["/tmp/hello world.png".to_string(), "/tmp/中文.txt".to_string()]
        );
    }

    #[test]
    fn bounded_pipe_reader_reads_data_and_enforces_timeout_and_limit() {
        let (reader, mut writer) = io::pipe().unwrap();
        writer.write_all(b"hello zakochan").unwrap();
        drop(writer);
        let got = read_fd_bounded(reader.as_fd(), Duration::from_millis(200), 1024).unwrap();
        assert_eq!(got, b"hello zakochan");

        let (reader2, _writer2) = io::pipe().unwrap();
        let err = read_fd_bounded(reader2.as_fd(), Duration::from_millis(30), 1024).unwrap_err();
        assert!(matches!(err, WaylandError::Backend(_)));

        let (reader3, mut writer3) = io::pipe().unwrap();
        writer3.write_all(&[b'x'; 128]).unwrap();
        drop(writer3);
        let err3 = read_fd_bounded(reader3.as_fd(), Duration::from_millis(200), 64).unwrap_err();
        assert!(matches!(err3, WaylandError::Backend(_)));
    }

    #[test]
    fn sigpipe_safe_writer_handles_closed_reader_and_clean_shutdown() {
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        let write_pipe = WritePipe::from(OwnedFd::from(writer));
        let mut st = ClipboardState::default();
        st.spawn_writer(write_pipe, b"payload".to_vec());
        st.shutdown();
        assert!(st.writer_threads.is_empty());
    }
}
