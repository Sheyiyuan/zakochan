//! UTF-8 editing and double-buffered text-input-v3 transactions, adapted from
//! scene's IME state machine. All offsets here are byte offsets.
//!
//! The host routes events for the entered surface and records each protocol
//! commit. Only `done` makes queued edits visible.

/// Leaves headroom below the protocol's 4000-byte surrounding text limit.
pub const MAX_SURROUNDING_BYTES: usize = 3500;

/// Logical cursor rectangle reported to `zwp_text_input_v3::set_cursor_rectangle`.
///
/// Derives `PartialEq` and `Eq` so callers can deduplicate unchanged rectangles and avoid
/// `commit -> done -> commit` feedback loops with compositors/Fcitx5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaretRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl CaretRect {
    /// Construct a logical caret rectangle.
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
}

/// Current IME composition (preedit) state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preedit {
    pub text: String,
    /// Byte offset of cursor start within `text`, or `-1` if cursor is hidden.
    pub cursor_begin: i32,
    /// Byte offset of cursor end within `text`, or `-1` if cursor is hidden.
    pub cursor_end: i32,
}

/// Pending double-buffered events received before `zwp_text_input_v3::Event::Done`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct PendingImeEvents {
    preedit: Option<Preedit>,
    commit: Option<String>,
    delete_surrounding: Option<(u32, u32)>,
}

/// Result of atomically applying pending events on `zwp_text_input_v3::Event::Done`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoneOutcome {
    /// Whether either committed text or preedit visual state changed.
    pub changed: bool,
    /// Whether the committed text buffer or cursor changed.
    pub text_changed: bool,
    /// Whether the `done` serial matched the client's committed serial counter.
    pub serial_matched: bool,
}

/// Snapshot of text + inline preedit ready for layout and rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposedView {
    pub full_text: String,
    /// Byte range `[start, end)` of the active preedit inside `full_text`.
    pub preedit_range: Option<(usize, usize)>,
    /// Byte range `[start, end)` of selected segment inside preedit (when `cursor_begin != cursor_end`).
    pub preedit_selection_range: Option<(usize, usize)>,
    /// Caret byte offset inside `full_text`.
    pub caret_byte_index: usize,
    /// True when the IME explicitly requested hiding the caret (`cursor_begin == -1 && cursor_end == -1`).
    pub caret_hidden: bool,
}

/// Manages a multiline UTF-8 text buffer and the `zwp_text_input_v3` double-buffered state machine.
#[derive(Debug, Default, Clone)]
pub struct TextInputState {
    text: String,
    cursor: usize,
    anchor: usize,
    preedit: Option<Preedit>,
    pending: PendingImeEvents,
    pub ime_entered: bool,
    pub ime_enabled: bool,
    commit_serial: u32,
    last_done_serial: Option<u32>,
}

impl TextInputState {
    /// Create an empty text input state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Committed text buffer (excluding transient IME preedit).
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Current caret byte offset within `text()` (always on a valid UTF-8 char boundary).
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Current selection anchor byte offset within `text()` (always on a valid UTF-8 char boundary).
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    /// Ordered byte range `[start, end)` of the active selection, if non-empty.
    pub fn selection(&self) -> Option<(usize, usize)> {
        if self.cursor == self.anchor {
            None
        } else {
            Some((self.cursor.min(self.anchor), self.cursor.max(self.anchor)))
        }
    }

    /// Update caret and selection anchor (clamped to valid UTF-8 char boundaries).
    pub fn set_selection(&mut self, cursor: usize, anchor: usize) {
        self.cursor = self.text.floor_char_boundary(cursor.min(self.text.len()));
        self.anchor = self.text.floor_char_boundary(anchor.min(self.text.len()));
    }

    /// Returns `true` when there is a non-empty active IME preedit string.
    pub fn has_preedit(&self) -> bool {
        self.preedit.as_ref().is_some_and(|p| !p.text.is_empty())
    }

    /// Active IME preedit state, if any.
    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    /// Latest client commit serial sent via `zwp_text_input_v3::commit`.
    pub fn commit_serial(&self) -> u32 {
        self.commit_serial
    }

    /// Serial of the most recently processed `zwp_text_input_v3::Event::Done`.
    pub fn last_done_serial(&self) -> Option<u32> {
        self.last_done_serial
    }

    /// Increment local commit serial whenever the client sends `zwp_text_input_v3.commit()`.
    pub fn record_client_commit(&mut self) -> u32 {
        self.commit_serial = self.commit_serial.wrapping_add(1);
        self.commit_serial
    }

    /// Mark surface focus entered when `zwp_text_input_v3::Event::Enter` arrives.
    pub fn on_enter(&mut self) {
        self.ime_entered = true;
        self.pending = PendingImeEvents::default();
    }

    /// Reset transient IME state when `zwp_text_input_v3::Event::Leave` arrives.
    ///
    /// Returns `true` if an active preedit was cleared.
    pub fn on_leave(&mut self) -> bool {
        self.ime_entered = false;
        self.on_disable()
    }

    /// Clear preedit & pending state when disabling text input (e.g. clicking outside text box).
    ///
    /// Returns `true` if an active preedit was cleared.
    pub fn on_disable(&mut self) -> bool {
        self.ime_enabled = false;
        self.pending = PendingImeEvents::default();
        self.preedit.take().is_some()
    }

    /// Buffer `preedit_string` event until `done`.
    pub fn queue_preedit(&mut self, text: Option<String>, cursor_begin: i32, cursor_end: i32) {
        self.pending.preedit = text.filter(|s| !s.is_empty()).map(|text| Preedit {
            text,
            cursor_begin,
            cursor_end,
        });
    }

    /// Buffer `commit_string` event until `done`.
    pub fn queue_commit(&mut self, text: Option<String>) {
        self.pending.commit = text.filter(|s| !s.is_empty());
    }

    /// Buffer `delete_surrounding_text` event until `done`.
    pub fn queue_delete_surrounding(&mut self, before_length: u32, after_length: u32) {
        self.pending.delete_surrounding = Some((before_length, after_length));
    }

    /// Atomically apply pending `text-input-v3` events upon receiving `Event::Done { serial }`.
    ///
    /// Follows the exact order specified by `text-input-unstable-v3.xml`:
    /// 1. Replace existing preedit string with cursor.
    /// 2. Delete requested surrounding text around cursor (clamped to UTF-8 char boundaries).
    /// 3. Insert commit string with cursor at its end.
    /// 4. Install new preedit string (or clear it if none was queued before `done`).
    /// 5. Clear all pending double-buffered events.
    pub fn on_done(&mut self, serial: u32) -> DoneOutcome {
        let pending = std::mem::take(&mut self.pending);
        let prev_preedit = self.preedit.take();
        let mut text_changed = false;

        // Step 2: Delete surrounding text safely on UTF-8 char boundaries.
        if let Some((before, after)) = pending.delete_surrounding {
            let sel_start = self.cursor.min(self.anchor);
            let sel_end = self.cursor.max(self.anchor);
            let start = self.text.floor_char_boundary(sel_start.saturating_sub(before as usize));
            let end = self.text.ceil_char_boundary(sel_end.saturating_add(after as usize));
            if start < end {
                self.text.drain(start..end);
                self.cursor = start;
                self.anchor = start;
                text_changed = true;
            }
        }

        // Step 3: Insert committed text at cursor (replacing active selection) and advance cursor to its end.
        if let Some(commit) = pending.commit {
            text_changed |= self.insert_text(&commit);
        }

        // Step 4: Replace preedit (if no PreeditString was queued, preedit stays cleared).
        self.preedit = pending.preedit.map(|mut p| {
            normalize_preedit_cursors(&mut p);
            p
        });

        let preedit_changed = prev_preedit != self.preedit;
        self.last_done_serial = Some(serial);
        let serial_matched = serial == self.commit_serial;

        DoneOutcome {
            changed: text_changed || preedit_changed,
            text_changed,
            serial_matched,
        }
    }

    /// Insert direct keyboard UTF-8 text at cursor, replacing any active selection.
    pub fn insert_text(&mut self, s: &str) -> bool {
        let deleted = self.delete_selection();
        if s.is_empty() {
            return deleted;
        }
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
        self.anchor = self.cursor;
        true
    }

    /// Insert a newline (`'\n'`) at the cursor for multiline input.
    pub fn insert_newline(&mut self) -> bool {
        self.insert_text("\n")
    }

    /// Delete the active selection if non-empty.
    pub fn delete_selection(&mut self) -> bool {
        if let Some((start, end)) = self.selection() {
            self.text.drain(start..end);
            self.cursor = start;
            self.anchor = start;
            true
        } else {
            false
        }
    }

    /// Delete active selection, or one UTF-8 scalar value immediately before the cursor.
    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let prev = self.text.floor_char_boundary(self.cursor - 1);
        self.text.drain(prev..self.cursor);
        self.cursor = prev;
        self.anchor = prev;
        true
    }

    /// Delete active selection, or one UTF-8 scalar value immediately after the cursor.
    pub fn delete(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let next = self.text.ceil_char_boundary(self.cursor + 1);
        self.text.drain(self.cursor..next);
        self.anchor = self.cursor;
        true
    }

    /// Move cursor left by one UTF-8 scalar value (collapsing selection to its start).
    pub fn move_left(&mut self) -> bool {
        if let Some((start, _)) = self.selection() {
            self.cursor = start;
            self.anchor = start;
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        self.cursor = self.text.floor_char_boundary(self.cursor - 1);
        self.anchor = self.cursor;
        true
    }

    /// Move cursor right by one UTF-8 scalar value (collapsing selection to its end).
    pub fn move_right(&mut self) -> bool {
        if let Some((_, end)) = self.selection() {
            self.cursor = end;
            self.anchor = end;
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        self.cursor = self.text.ceil_char_boundary(self.cursor + 1);
        self.anchor = self.cursor;
        true
    }

    /// Move cursor to the start of the buffer (byte 0).
    pub fn move_home(&mut self) -> bool {
        if self.cursor == 0 && self.anchor == 0 {
            return false;
        }
        self.cursor = 0;
        self.anchor = 0;
        true
    }

    /// Move cursor to the end of the buffer.
    pub fn move_end(&mut self) -> bool {
        if self.cursor == self.text.len() && self.anchor == self.text.len() {
            return false;
        }
        self.cursor = self.text.len();
        self.anchor = self.cursor;
        true
    }

    /// Clear committed text, preedit, and pending IME state.
    pub fn clear(&mut self) -> bool {
        let changed = !self.text.is_empty() || self.preedit.is_some();
        self.text.clear();
        self.cursor = 0;
        self.anchor = 0;
        self.preedit = None;
        self.pending = PendingImeEvents::default();
        changed
    }

    /// Pre-fill the buffer,
    /// placing the cursor at the end and clearing any transient preedit/pending state.
    pub fn set_text(&mut self, s: String) {
        self.cursor = s.len();
        self.anchor = s.len();
        self.text = s;
        self.preedit = None;
        self.pending = PendingImeEvents::default();
    }

    /// Produce a combined text view (`before + preedit + after`) for rendering and caret measurement.
    pub fn composed_view(&self) -> ComposedView {
        let Some(preedit) = &self.preedit else {
            return ComposedView {
                full_text: self.text.clone(),
                preedit_range: None,
                preedit_selection_range: None,
                caret_byte_index: self.cursor,
                caret_hidden: false,
            };
        };

        let mut full_text = String::with_capacity(self.text.len() + preedit.text.len());
        full_text.push_str(&self.text[..self.cursor]);
        let preedit_start = full_text.len();
        full_text.push_str(&preedit.text);
        let preedit_end = full_text.len();
        full_text.push_str(&self.text[self.cursor..]);

        let caret_hidden = preedit.cursor_begin < 0 && preedit.cursor_end < 0;
        let (caret_byte_index, preedit_selection_range) = if caret_hidden {
            (preedit_end, None)
        } else {
            let b = preedit.cursor_begin as usize;
            let e = preedit.cursor_end as usize;
            let sel = if b != e {
                Some((preedit_start + b.min(e), preedit_start + b.max(e)))
            } else {
                None
            };
            (preedit_start + e, sel)
        };

        ComposedView {
            full_text,
            preedit_range: Some((preedit_start, preedit_end)),
            preedit_selection_range,
            caret_byte_index,
            caret_hidden,
        }
    }

    /// Borrow the committed context, excluding transient preedit, preserving
    /// both cursor and selection anchor offsets.
    pub fn surrounding_text_window(&self) -> (&str, i32, i32) {
        surrounding_text_window(&self.text, self.cursor, self.anchor)
    }
}

/// Convert a UTF-8 byte offset (floored to a char boundary) into a Unicode
/// scalar (rune) index.
pub fn byte_to_rune_index(text: &str, byte_offset: usize) -> usize {
    let clamped = text.floor_char_boundary(byte_offset.min(text.len()));
    text[..clamped].chars().count()
}

/// Convert a Unicode scalar (rune) index into a UTF-8 byte offset.
pub fn rune_to_byte_index(text: &str, rune_index: usize) -> usize {
    text.char_indices()
        .nth(rune_index)
        .map_or(text.len(), |(idx, _)| idx)
}

/// Convert a UTF-8 byte offset (floored to a char boundary) into a UTF-16 code
/// unit offset (as used by `mygo`'s `TextInputClient`).
pub fn byte_to_utf16_index(text: &str, byte_offset: usize) -> usize {
    let clamped = text.floor_char_boundary(byte_offset.min(text.len()));
    text[..clamped].encode_utf16().count()
}

/// Convert a UTF-16 code unit offset into a UTF-8 byte offset. A surrogate
/// midpoint floors to the start of the supplementary scalar.
pub fn utf16_to_byte_index(text: &str, utf16_index: usize) -> usize {
    let mut u16_pos = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        let len16 = ch.len_utf16();
        if u16_pos + len16 > utf16_index {
            return byte_idx;
        }
        u16_pos += len16;
    }
    text.len()
}

/// Return a UTF-8 window with relative cursor and anchor offsets. Prefer a
/// centered cursor, shifting the window to retain the selection when possible.
/// For oversized selections the anchor is clipped to the nearest edge.
pub fn surrounding_text_window(text: &str, cursor: usize, anchor: usize) -> (&str, i32, i32) {
    let cursor = text.floor_char_boundary(cursor);
    let anchor = text.floor_char_boundary(anchor);
    let cap = MAX_SURROUNDING_BYTES;
    let mut start = cursor.saturating_sub(cap / 2).min(text.len().saturating_sub(cap));
    if cursor.abs_diff(anchor) <= cap {
        start = start.clamp(anchor.saturating_sub(cap), anchor);
    }
    let end = text.floor_char_boundary(start.saturating_add(cap));
    let start = text.ceil_char_boundary(start);
    let window = &text[start..end];
    (window, (cursor - start) as i32, (anchor.clamp(start, end) - start) as i32)
}

fn normalize_preedit_cursors(preedit: &mut Preedit) {
    if preedit.cursor_begin < 0 && preedit.cursor_end < 0 {
        preedit.cursor_begin = -1;
        preedit.cursor_end = -1;
        return;
    }
    let normalize = |pos: i32| preedit.text.floor_char_boundary(pos.max(0) as usize) as i32;
    preedit.cursor_begin = normalize(preedit.cursor_begin);
    preedit.cursor_end = normalize(preedit.cursor_end);
}

#[cfg(test)]
#[path = "ime_tests.rs"]
mod tests;
