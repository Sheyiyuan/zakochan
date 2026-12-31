//! Pure display-protocol-independent clipboard MIME/URI helpers shared across
//! `zako-wayland` and `zako-x11`.

use zako_core::clipboard::{
    ClipboardContent, ClipboardMimeKind, file_uri_to_path, is_png_mime, is_text_mime,
    select_preferred_mime,
};

/// Clipboard format availability bitmask matching `ZAKO_CLIPBOARD_FORMAT_*`.
pub const CLIPBOARD_FORMAT_TEXT: u32 = 1 << 0;
pub const CLIPBOARD_FORMAT_PNG: u32 = 1 << 1;

/// Compute the lightweight `ZakoClipboardFormatMask` from an offer's MIME list
/// without performing any pipe or selection I/O.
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
