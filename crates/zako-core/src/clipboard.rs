//! Clipboard MIME negotiation, file URI encoding/decoding, and non-blocking
//! pipe write helpers, adapted from `scene/src/clipboard.rs` and
//! `scene/src/image_io.rs`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// Maximum number of concurrent detached clipboard pipe-writer threads.
pub const MAX_CONCURRENT_PIPE_WRITERS: usize = 8;

static ACTIVE_PIPE_WRITERS: AtomicUsize = AtomicUsize::new(0);

pub const MIME_PNG: &str = "image/png";
pub const MIME_URI_LIST: &str = "text/uri-list";
pub const MIME_TEXT_UTF8: &str = "text/plain;charset=utf-8";
pub const MIME_UTF8_STRING: &str = "UTF8_STRING";
pub const MIME_TEXT_PLAIN: &str = "text/plain";

const TEXT_MIMES: [&str; 3] = [MIME_TEXT_UTF8, MIME_UTF8_STRING, MIME_TEXT_PLAIN];
const FILE_URI_MIMES: [&str; 4] = [
    MIME_URI_LIST,
    MIME_TEXT_UTF8,
    MIME_UTF8_STRING,
    MIME_TEXT_PLAIN,
];

/// Protocol-independent clipboard payload offered or received across Wayland
/// data devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardContent {
    Png(Vec<u8>),
    Text(String),
    FileUri {
        /// RFC 2483 CRLF-terminated `file://...` list.
        uri_list: String,
        /// Plain-text fallback containing the absolute path.
        path_text: String,
    },
}

/// High-level category returned by [`select_preferred_mime`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardMimeKind {
    Png,
    Text,
}

impl ClipboardContent {
    /// Build a `text/uri-list` payload for a local filesystem path, with an
    /// absolute plain-text path fallback.
    pub fn file_uri(path: &Path) -> Self {
        let abs = resolve_absolute_path(path);
        let uri = path_to_file_uri(&abs);
        Self::FileUri {
            uri_list: format!("{uri}\r\n"),
            path_text: abs.to_string_lossy().into_owned(),
        }
    }

    /// MIME types to advertise on a `wl_data_source`.
    pub fn offered_mimes(&self) -> &'static [&'static str] {
        match self {
            Self::Png(_) => &[MIME_PNG],
            Self::Text(_) => &TEXT_MIMES,
            Self::FileUri { .. } => &FILE_URI_MIMES,
        }
    }

    /// Canonical primary MIME type for this content.
    pub fn primary_mime(&self) -> &'static str {
        match self {
            Self::Png(_) => MIME_PNG,
            Self::Text(_) => MIME_TEXT_UTF8,
            Self::FileUri { .. } => MIME_URI_LIST,
        }
    }

    /// Return the bytes to write for a requested MIME type, if compatible.
    pub fn payload_for_mime(&self, mime: &str) -> Option<&[u8]> {
        match self {
            Self::Png(bytes) if is_png_mime(mime) => Some(bytes.as_slice()),
            Self::Text(text) if is_text_mime(mime) => Some(text.as_bytes()),
            Self::FileUri { uri_list, .. } if is_uri_list_mime(mime) => Some(uri_list.as_bytes()),
            Self::FileUri { path_text, .. } if is_text_mime(mime) => Some(path_text.as_bytes()),
            _ => None,
        }
    }

    /// Return the primary payload bytes.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Png(bytes) => bytes.as_slice(),
            Self::Text(text) => text.as_bytes(),
            Self::FileUri { uri_list, .. } => uri_list.as_bytes(),
        }
    }
}

/// Encode a filesystem path as a percent-encoded `file://` URI.
pub fn path_to_file_uri(path: &Path) -> String {
    let abs = resolve_absolute_path(path);
    let raw = path_as_raw_bytes(&abs);
    let mut uri = String::with_capacity("file://".len() + raw.len() + 16);
    uri.push_str("file://");
    if !raw.starts_with(b"/") {
        uri.push('/');
    }
    for &byte in &raw {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            uri.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            uri.push('%');
            uri.push(char::from(HEX[(byte >> 4) as usize]));
            uri.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }
    uri
}

/// Decode a `file://` or `file://localhost/...` URI into a local [`PathBuf`].
///
/// Matches the `file://` scheme and optional `localhost` host case-insensitively
/// at the raw-byte level (safe for unencoded Unicode paths) and rejects
/// embedded NUL bytes (`%00`).
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let raw = uri.trim().as_bytes();
    if raw.len() < 7 || !raw[..7].eq_ignore_ascii_case(b"file://") {
        return None;
    }
    let after_scheme = &raw[7..];
    let bytes = if after_scheme.len() >= 10
        && after_scheme[..9].eq_ignore_ascii_case(b"localhost")
        && after_scheme[9] == b'/'
    {
        &after_scheme[9..]
    } else {
        after_scheme
    };
    if !bytes.starts_with(b"/") {
        return None;
    }

    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            let b = (hi << 4) | lo;
            if b == 0 {
                return None;
            }
            decoded.push(b);
            i += 3;
            continue;
        }
        if bytes[i] == 0 {
            return None;
        }
        decoded.push(bytes[i]);
        i += 1;
    }

    raw_bytes_to_path(decoded)
}

/// Return `true` if `mime` identifies PNG image data.
pub fn is_png_mime(mime: &str) -> bool {
    mime.trim().eq_ignore_ascii_case(MIME_PNG)
}

/// Return `true` if `mime` identifies a `text/uri-list` payload.
pub fn is_uri_list_mime(mime: &str) -> bool {
    let trimmed = mime.trim();
    trimmed.eq_ignore_ascii_case(MIME_URI_LIST)
        || trimmed
            .to_ascii_lowercase()
            .starts_with("text/uri-list;")
}

/// Return `true` if `mime` identifies a UTF-8 or generic plain-text MIME.
///
/// Explicit non-UTF-8 charsets (e.g. `text/plain;charset=iso-8859-1`) are
/// rejected instead of being misread as UTF-8.
pub fn is_text_mime(mime: &str) -> bool {
    let trimmed = mime.trim();
    if trimmed.eq_ignore_ascii_case(MIME_TEXT_PLAIN)
        || trimmed.eq_ignore_ascii_case(MIME_UTF8_STRING)
    {
        return true;
    }
    let Some((base, params)) = trimmed.split_once(';') else {
        return false;
    };
    if !base.trim().eq_ignore_ascii_case(MIME_TEXT_PLAIN) {
        return false;
    }
    for param in params.split(';') {
        let param = param.trim();
        if let Some((key, value)) = param.split_once('=')
            && key.trim().eq_ignore_ascii_case("charset")
        {
            let cs = value.trim().trim_matches('"');
            return cs.eq_ignore_ascii_case("utf-8")
                || cs.eq_ignore_ascii_case("utf8")
                || cs.eq_ignore_ascii_case("us-ascii")
                || cs.eq_ignore_ascii_case("ascii");
        }
    }
    true
}

/// Choose the highest-priority supported MIME from a newline-delimited offer
/// list. Prefers PNG over text, and prefers UTF-8 text over generic `text/plain`.
pub fn select_preferred_mime(mime_list: &str) -> Option<(ClipboardMimeKind, String)> {
    let mut best_text: Option<(u8, String)> = None;

    for raw in mime_list.lines() {
        let mime = raw.trim();
        if mime.is_empty() {
            continue;
        }
        if is_png_mime(mime) {
            return Some((ClipboardMimeKind::Png, mime.to_string()));
        }
        if is_text_mime(mime) {
            let lower = mime.to_ascii_lowercase();
            let rank = if lower == MIME_TEXT_UTF8 || lower == "text/plain; charset=utf-8" {
                3
            } else if mime.eq_ignore_ascii_case(MIME_UTF8_STRING) {
                2
            } else if lower == MIME_TEXT_PLAIN {
                1
            } else {
                0
            };
            if best_text.as_ref().is_none_or(|(best_rank, _)| rank > *best_rank) {
                best_text = Some((rank, mime.to_string()));
            }
        }
    }

    best_text.map(|(_, mime)| (ClipboardMimeKind::Text, mime))
}

struct ActiveWriterGuard;

impl Drop for ActiveWriterGuard {
    fn drop(&mut self) {
        ACTIVE_PIPE_WRITERS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Write clipboard bytes on a dedicated worker thread so a stalled or slow
/// Wayland clipboard reader cannot block the compositor event loop.
///
/// Enforces a concurrency ceiling ([`MAX_CONCURRENT_PIPE_WRITERS`]) and uses
/// [`thread::Builder::spawn`] so resource exhaustion returns a recoverable
/// [`io::Error`] instead of panicking.
///
/// Note for foreign C/Go hosts: `zako-ffi` / M1 Wayland data-device senders
/// must ensure `SIGPIPE` does not terminate the host (e.g. via non-blocking
/// pipe/socket writes or per-thread `SIGPIPE` masking on worker threads).
pub fn spawn_pipe_writer<W>(
    mut writer: W,
    payload: Vec<u8>,
) -> io::Result<thread::JoinHandle<io::Result<()>>>
where
    W: Write + Send + 'static,
{
    let mut current = ACTIVE_PIPE_WRITERS.load(Ordering::Acquire);
    loop {
        if current >= MAX_CONCURRENT_PIPE_WRITERS {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "too many concurrent clipboard pipe writers",
            ));
        }
        match ACTIVE_PIPE_WRITERS.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(actual) => current = actual,
        }
    }

    let guard = ActiveWriterGuard;
    thread::Builder::new()
        .name("zako-clip-write".to_string())
        .spawn(move || {
            let _guard = guard;
            writer.write_all(&payload)?;
            writer.flush()
        })
}

fn resolve_absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    }
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(unix)]
fn path_as_raw_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(not(unix))]
fn path_as_raw_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().as_bytes().to_vec()
}

#[cfg(unix)]
fn raw_bytes_to_path(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(not(unix))]
fn raw_bytes_to_path(bytes: Vec<u8>) -> Option<PathBuf> {
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn clipboard_content_mime_matching_png_and_text() {
        let png = ClipboardContent::Png(vec![137, 80, 78, 71]);
        assert_eq!(png.offered_mimes(), &[MIME_PNG]);
        assert_eq!(png.primary_mime(), MIME_PNG);
        assert_eq!(png.payload_for_mime("IMAGE/PNG"), Some(&[137, 80, 78, 71][..]));
        assert_eq!(png.payload_for_mime(MIME_TEXT_UTF8), None);

        let text = ClipboardContent::Text("你好 zakochan".to_string());
        assert_eq!(
            text.offered_mimes(),
            &[MIME_TEXT_UTF8, MIME_UTF8_STRING, MIME_TEXT_PLAIN]
        );
        assert_eq!(text.primary_mime(), MIME_TEXT_UTF8);
        assert_eq!(
            text.payload_for_mime("text/plain; charset=utf-8"),
            Some("你好 zakochan".as_bytes())
        );
        assert_eq!(text.payload_for_mime("UTF8_STRING"), Some("你好 zakochan".as_bytes()));
        assert_eq!(text.payload_for_mime(MIME_PNG), None);
    }

    #[test]
    fn select_preferred_mime_prioritizes_png_then_utf8_text() {
        let with_png = "text/plain\nimage/png\ntext/plain;charset=utf-8\n";
        assert_eq!(
            select_preferred_mime(with_png),
            Some((ClipboardMimeKind::Png, MIME_PNG.to_string()))
        );

        let text_only = "text/plain\nUTF8_STRING\ntext/plain;charset=utf-8\n";
        assert_eq!(
            select_preferred_mime(text_only),
            Some((ClipboardMimeKind::Text, MIME_TEXT_UTF8.to_string()))
        );

        let utf8_string = "text/plain\nUTF8_STRING\n";
        assert_eq!(
            select_preferred_mime(utf8_string),
            Some((ClipboardMimeKind::Text, MIME_UTF8_STRING.to_string()))
        );

        let plain_only = "application/octet-stream\ntext/plain\n";
        assert_eq!(
            select_preferred_mime(plain_only),
            Some((ClipboardMimeKind::Text, MIME_TEXT_PLAIN.to_string()))
        );

        assert_eq!(select_preferred_mime("application/pdf\n"), None);
        assert_eq!(select_preferred_mime("text/plain;charset=iso-8859-1\n"), None);
        assert_eq!(select_preferred_mime("  \n\n"), None);
    }

    #[test]
    fn path_to_file_uri_encodes_ascii_spaces_utf8_and_special_chars() {
        let samples = [
            "/tmp/simple.png",
            "/tmp/my screenshot 01.png",
            "/home/cf/截图/中文文件.png",
            "/tmp/100%#?+&file.png",
        ];

        assert_eq!(
            path_to_file_uri(Path::new("/tmp/my screenshot 01.png")),
            "file:///tmp/my%20screenshot%2001.png"
        );
        assert_eq!(
            path_to_file_uri(Path::new("/tmp/100%#?+&file.png")),
            "file:///tmp/100%25%23%3F%2B%26file.png"
        );

        for sample in samples {
            let path = Path::new(sample);
            let uri = path_to_file_uri(path);
            assert!(uri.starts_with("file:///"));
            assert_eq!(file_uri_to_path(&uri).as_deref(), Some(path));
        }

        assert_eq!(
            file_uri_to_path("FILE://LocalHost/tmp/a%20b.png"),
            Some(PathBuf::from("/tmp/a b.png"))
        );
        // Unencoded Unicode paths and arbitrary Unicode input must never panic.
        assert_eq!(file_uri_to_path("你好世界"), None);
        assert_eq!(
            file_uri_to_path("file:///tmp/中文.png"),
            Some(PathBuf::from("/tmp/中文.png"))
        );
        assert_eq!(
            file_uri_to_path("file://LOCALHOST/tmp/中文.png"),
            Some(PathBuf::from("/tmp/中文.png"))
        );
        assert_eq!(file_uri_to_path("file:///tmp/bad%00name.png"), None);
        assert_eq!(file_uri_to_path("https://example.com/a.png"), None);
    }

    #[test]
    fn clipboard_content_file_uri_offers_uri_list_and_plain_text_fallback() {
        let content = ClipboardContent::file_uri(Path::new("/tmp/hello world.png"));
        assert_eq!(
            content.offered_mimes(),
            &[
                MIME_URI_LIST,
                MIME_TEXT_UTF8,
                MIME_UTF8_STRING,
                MIME_TEXT_PLAIN,
            ]
        );
        assert_eq!(content.primary_mime(), MIME_URI_LIST);
        assert_eq!(
            content.payload_for_mime("TEXT/URI-LIST"),
            Some(b"file:///tmp/hello%20world.png\r\n".as_slice())
        );
        assert_eq!(
            content.payload_for_mime("text/uri-list;charset=utf-8"),
            Some(b"file:///tmp/hello%20world.png\r\n".as_slice())
        );
        assert_eq!(
            content.payload_for_mime(MIME_TEXT_UTF8),
            Some(b"/tmp/hello world.png".as_slice())
        );
        assert_eq!(content.payload_for_mime(MIME_PNG), None);
    }

    #[test]
    fn spawn_pipe_writer_completes_and_propagates_broken_pipe() {
        let sink = Vec::new();
        let (tx, rx) = std::sync::mpsc::channel();
        struct ChannelWriter {
            buf: Vec<u8>,
            tx: Option<std::sync::mpsc::Sender<Vec<u8>>>,
        }
        impl Write for ChannelWriter {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.buf.extend_from_slice(data);
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                if let Some(tx) = self.tx.take() {
                    let _ = tx.send(std::mem::take(&mut self.buf));
                }
                Ok(())
            }
        }
        let handle = spawn_pipe_writer(
            ChannelWriter {
                buf: sink,
                tx: Some(tx),
            },
            b"payload".to_vec(),
        )
        .unwrap();
        assert!(handle.join().unwrap().is_ok());
        assert_eq!(rx.recv().unwrap(), b"payload");

        // Real OS pipe with closed reader returns BrokenPipe cleanly.
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        let err = spawn_pipe_writer(writer, b"data".to_vec())
            .unwrap()
            .join()
            .unwrap()
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    }
}
