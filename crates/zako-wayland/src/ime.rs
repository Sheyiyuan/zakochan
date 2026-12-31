//! `zwp_text_input_v3` Chinese IME bridge with KWin + Fcitx5 production
//! workarounds (double-commit for caret tracking, `Layer::Overlay` -> `Layer::Top`
//! dynamic avoidance, and UTF-8 byte-offset double-buffered staging).

use std::collections::HashMap;

use smithay_client_toolkit::shell::{
    WaylandSurface,
    wlr_layer::{Layer as WlrLayer, SurfaceKind},
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_seat, wl_surface},
};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    self, ContentHint, ContentPurpose, ZwpTextInputV3,
};
use zako_core::{
    Layer,
    ime::{CaretRect, TextInputState, surrounding_text_window},
};

use crate::{
    PendingEvent, SurfaceEventData, TextInputParams, WaylandError, state::WaylandState,
    window::WindowRole,
};

/// Frozen `ZakoTextInputConfig` trait enums aligned 1:1 with `zakochan.h` and
/// `mygo/internal/platform/surface.go`.
pub mod text_traits {
    pub const KEYBOARD_DEFAULT: u8 = 0;
    pub const KEYBOARD_EMAIL: u8 = 1;
    pub const KEYBOARD_NUMBER: u8 = 2;
    pub const KEYBOARD_DECIMAL: u8 = 3;
    pub const KEYBOARD_PHONE: u8 = 4;
    pub const KEYBOARD_URL: u8 = 5;
    pub const KEYBOARD_SEARCH: u8 = 6;
    pub const KEYBOARD_ASCII: u8 = 7;

    pub const CAPITALIZE_DEFAULT: u8 = 0;
    pub const CAPITALIZE_NONE: u8 = 1;
    pub const CAPITALIZE_WORDS: u8 = 2;
    pub const CAPITALIZE_SENTENCES: u8 = 3;
    pub const CAPITALIZE_CHARACTERS: u8 = 4;

    #[allow(dead_code)]
    pub const AUTOCORRECT_DEFAULT: u8 = 0;
    pub const AUTOCORRECT_ON: u8 = 1;
    #[allow(dead_code)]
    pub const AUTOCORRECT_OFF: u8 = 2;
}

/// Map [`TextInputParams`] flags onto `zwp_text_input_v3` `(ContentHint, ContentPurpose)`.
pub fn map_content_type(params: &TextInputParams) -> (ContentHint, ContentPurpose) {
    let mut hint = ContentHint::None;
    if params.multiline {
        hint |= ContentHint::Multiline;
    }
    if params.secure {
        hint |= ContentHint::SensitiveData | ContentHint::HiddenText;
        return (hint, ContentPurpose::Password);
    }
    if params.autocorrect_kind == text_traits::AUTOCORRECT_ON {
        hint |= ContentHint::Completion | ContentHint::Spellcheck;
    }
    match params.capitalize_kind {
        text_traits::CAPITALIZE_WORDS => hint |= ContentHint::Titlecase,
        text_traits::CAPITALIZE_SENTENCES => hint |= ContentHint::AutoCapitalization,
        text_traits::CAPITALIZE_CHARACTERS => hint |= ContentHint::Uppercase,
        text_traits::CAPITALIZE_DEFAULT | text_traits::CAPITALIZE_NONE => {}
        _ => {}
    }
    let purpose = match params.keyboard_kind {
        text_traits::KEYBOARD_EMAIL => ContentPurpose::Email,
        text_traits::KEYBOARD_NUMBER => ContentPurpose::Digits,
        text_traits::KEYBOARD_DECIMAL => ContentPurpose::Number,
        text_traits::KEYBOARD_PHONE => ContentPurpose::Phone,
        text_traits::KEYBOARD_URL => ContentPurpose::Url,
        text_traits::KEYBOARD_ASCII => {
            hint |= ContentHint::Latin;
            ContentPurpose::Normal
        }
        text_traits::KEYBOARD_DEFAULT | text_traits::KEYBOARD_SEARCH => ContentPurpose::Normal,
        _ => ContentPurpose::Normal,
    };
    (hint, purpose)
}

/// Pure KWin `Layer::Top` dynamic avoidance rule: an `Overlay` layer surface
/// with `zwlr_layer_shell_v1` v2+ temporarily drops to `Top` while IME is active
/// so KWin does not render the overlay above Fcitx5's candidate popup.
pub const fn effective_layer_for_ime(
    logical_layer: Layer,
    ime_active: bool,
    supports_live_set_layer: bool,
) -> Layer {
    if matches!(logical_layer, Layer::Overlay) && ime_active && supports_live_set_layer {
        Layer::Top
    } else {
        logical_layer
    }
}

/// Compute clamped UTF-8 byte replacement bounds `(start, end)` for a
/// `delete_surrounding_text(before_length, after_length)` event.
pub fn compute_delete_replace_range(
    text: &str,
    cursor: usize,
    anchor: usize,
    before_length: u32,
    after_length: u32,
) -> Option<(i32, i32)> {
    let cursor = text.floor_char_boundary(cursor.min(text.len()));
    let anchor = text.floor_char_boundary(anchor.min(text.len()));
    let sel_start = cursor.min(anchor);
    let sel_end = cursor.max(anchor);
    let start = text.floor_char_boundary(sel_start.saturating_sub(before_length as usize));
    let end =
        text.ceil_char_boundary(sel_end.saturating_add(after_length as usize).min(text.len()));
    if start < end {
        Some((start as i32, end as i32))
    } else {
        None
    }
}

/// Per-window IME configuration and double-buffered `zwp_text_input_v3` state.
#[derive(Debug, Default)]
pub struct WindowImeState {
    pub params: Option<TextInputParams>,
    pub core: TextInputState,
    pub pending_commit: Option<String>,
    pub pending_delete: Option<(u32, u32)>,
}

impl WindowImeState {
    pub fn wants_ime(&self) -> bool {
        self.params
            .as_ref()
            .is_some_and(|p| p.active && !p.no_input_method)
    }

    /// Update host-supplied text input parameters without wiping any active
    /// IME preedit when the host updates the caret rectangle during composition.
    pub fn update_params(&mut self, params: TextInputParams) {
        self.params = Some(params);
    }

    pub fn surrounding_window(&self) -> (String, i32, i32) {
        if let Some(p) = &self.params {
            let (win, cursor, anchor) =
                surrounding_text_window(&p.surrounding_text, p.cursor_byte, p.anchor_byte);
            (win.to_owned(), cursor, anchor)
        } else {
            let (win, cursor, anchor) = self.core.surrounding_text_window();
            (win.to_owned(), cursor, anchor)
        }
    }

    pub fn caret_rect(&self) -> CaretRect {
        let raw = self.params.as_ref().map_or(CaretRect::new(0, 0, 1, 18), |p| p.caret);
        CaretRect::new(raw.x, raw.y, raw.w.max(1), raw.h.max(1))
    }

    pub fn content_type(&self) -> (ContentHint, ContentPurpose) {
        self.params
            .as_ref()
            .map_or((ContentHint::None, ContentPurpose::Normal), map_content_type)
    }

    /// Apply a `done` transaction against the `ZwpTextInputV3`-wide
    /// `expected_serial`, synchronizing the local surrounding-text snapshot so
    /// consecutive `done` events compute accurate UTF-8 byte offsets.
    pub fn apply_done(
        &mut self,
        serial: u32,
        expected_serial: u32,
    ) -> (Option<SurfaceEventData>, Option<SurfaceEventData>, bool) {
        let had_preedit = self.core.has_preedit();
        let prev_preedit = self.core.preedit().cloned();
        let raw_commit = self.pending_commit.take();
        let raw_delete = self.pending_delete.take();

        let replace = raw_delete.and_then(|(before, after)| {
            if let Some(p) = &self.params {
                compute_delete_replace_range(
                    &p.surrounding_text,
                    p.cursor_byte,
                    p.anchor_byte,
                    before,
                    after,
                )
            } else {
                compute_delete_replace_range(
                    self.core.text(),
                    self.core.cursor(),
                    self.core.anchor(),
                    before,
                    after,
                )
            }
        });

        let _ = self.core.on_done(serial);
        let serial_matched = serial == expected_serial;

        // Keep the cached host surrounding-text snapshot synchronized across
        // consecutive Done transactions before the host calls set_text_input.
        if let Some(p) = &mut self.params {
            if let Some((start, end)) = replace {
                let s = (start as usize).min(p.surrounding_text.len());
                let e = (end as usize).min(p.surrounding_text.len());
                if s < e
                    && p.surrounding_text.is_char_boundary(s)
                    && p.surrounding_text.is_char_boundary(e)
                {
                    p.surrounding_text.drain(s..e);
                    p.cursor_byte = s;
                    p.anchor_byte = s;
                }
            }
            if let Some(commit) = raw_commit.as_deref() {
                let cur = p
                    .surrounding_text
                    .floor_char_boundary(p.cursor_byte.min(p.surrounding_text.len()));
                let anc = p
                    .surrounding_text
                    .floor_char_boundary(p.anchor_byte.min(p.surrounding_text.len()));
                let (sel_start, sel_end) = (cur.min(anc), cur.max(anc));
                if sel_start < sel_end {
                    p.surrounding_text.drain(sel_start..sel_end);
                }
                p.surrounding_text.insert_str(sel_start, commit);
                let new_pos = sel_start + commit.len();
                p.cursor_byte = new_pos;
                p.anchor_byte = new_pos;
            }
        }

        let is_text_edit = raw_commit.is_some() || replace.is_some();
        let text_event = if is_text_edit {
            Some(SurfaceEventData::TextInput {
                text: raw_commit.unwrap_or_default(),
                replace,
            })
        } else {
            None
        };

        let new_preedit = self.core.preedit();
        let comp_event = if prev_preedit.as_ref() != new_preedit {
            match new_preedit {
                Some(p) => {
                    let hidden = p.cursor_begin < 0 || p.cursor_end < 0;
                    Some(SurfaceEventData::TextComposition {
                        text: p.text.clone(),
                        caret_begin_byte: if hidden { -1 } else { p.cursor_begin },
                        caret_end_byte: if hidden { -1 } else { p.cursor_end },
                        has_caret: !hidden,
                        canceled: false,
                    })
                }
                None if had_preedit => Some(SurfaceEventData::TextComposition {
                    text: String::new(),
                    caret_begin_byte: -1,
                    caret_end_byte: -1,
                    has_caret: false,
                    canceled: !is_text_edit,
                }),
                None => None,
            }
        } else {
            None
        };

        (text_event, comp_event, serial_matched)
    }
}

/// Global `zwp_text_input_v3` protocol bridge state owned by [`WaylandState`].
#[derive(Default)]
pub struct ImeState {
    pub seat: Option<wl_seat::WlSeat>,
    pub text_input: Option<ZwpTextInputV3>,
    /// Per-`ZwpTextInputV3`-instance commit serial counter (only reset when
    /// the `ZwpTextInputV3` object itself is destroyed/rebound).
    pub commit_serial: u32,
    pub entered_surface: Option<wl_surface::WlSurface>,
    pub enabled_surface: Option<wl_surface::WlSurface>,
    pub enabled_window_id: Option<u64>,
    pub lowered_overlay_window: Option<u64>,
    pub last_sent_content_type: Option<(ContentHint, ContentPurpose)>,
    pub last_sent_surrounding: Option<(String, i32, i32)>,
    pub last_sent_cursor_rect: Option<CaretRect>,
    pub per_window: HashMap<u64, WindowImeState>,
}

impl ImeState {
    pub fn record_commit(&mut self) -> u32 {
        self.commit_serial = self.commit_serial.wrapping_add(1);
        self.commit_serial
    }

    pub fn reset_sent_cache(&mut self) {
        self.last_sent_content_type = None;
        self.last_sent_surrounding = None;
        self.last_sent_cursor_rect = None;
    }

    pub fn destroy(&mut self) {
        if let Some(ti) = self.text_input.take() {
            ti.destroy();
        }
        self.seat = None;
        self.commit_serial = 0;
        self.entered_surface = None;
        self.enabled_surface = None;
        self.enabled_window_id = None;
        self.lowered_overlay_window = None;
        self.reset_sent_cache();
    }
}

impl WaylandState {
    /// Bind `zwp_text_input_v3` to `seat` if available and not yet bound (or
    /// upgrade to the active keyboard seat).
    pub fn bind_text_input_for_seat(&mut self, seat: &wl_seat::WlSeat, prefer: bool) {
        if self.ime.text_input.is_some() && (!prefer || self.ime.seat.as_ref() == Some(seat)) {
            return;
        }
        let Some(mgr) = self
            .text_input_mgr
            .as_ref()
            .and_then(|g| g.get().ok())
            .cloned()
        else {
            return;
        };
        if self.ime.text_input.is_some() {
            self.restore_lowered_ime_overlay();
            self.ime.destroy();
        }
        let ti = mgr.get_text_input(seat, &self.qh, ());
        self.ime.seat = Some(seat.clone());
        self.ime.text_input = Some(ti);
        self.ime.commit_serial = 0;
    }

    /// Tear down `zwp_text_input_v3` when its owning seat is removed.
    pub fn unbind_text_input_for_seat(&mut self, seat: &wl_seat::WlSeat) {
        if self.ime.seat.as_ref() != Some(seat) {
            return;
        }
        self.restore_lowered_ime_overlay();
        self.ime.destroy();
    }

    /// Configure `zwp_text_input_v3` state for `window_id` from `zako_surface_set_text_input`.
    pub fn set_surface_text_input(
        &mut self,
        window_id: u64,
        params: TextInputParams,
    ) -> Result<(), WaylandError> {
        if !self.windows.contains_key(&window_id) {
            return Err(WaylandError::NotFound);
        }
        let wants_ime = params.active && !params.no_input_method;
        self.ime
            .per_window
            .entry(window_id)
            .or_default()
            .update_params(params);

        if wants_ime {
            self.enable_or_sync_ime_for_window(window_id);
        } else if self.ime.enabled_window_id == Some(window_id) {
            self.disable_ime_for_window(window_id, true);
        }
        Ok(())
    }

    /// Clean up per-window IME state when a window is hidden, remapped, or destroyed.
    pub fn cleanup_ime_for_window(&mut self, window_id: u64, remove_config: bool) {
        if self.ime.enabled_window_id == Some(window_id) {
            self.disable_ime_for_window(window_id, false);
        } else if self.ime.lowered_overlay_window == Some(window_id) {
            self.restore_lowered_ime_overlay();
        }
        if let Some(entered) = self.ime.entered_surface.as_ref()
            && self
                .windows
                .get(&window_id)
                .is_some_and(|w| w.matches_surface(entered))
        {
            self.ime.entered_surface = None;
        }
        if remove_config {
            self.ime.per_window.remove(&window_id);
        }
    }

    /// KWin `Layer::Top` dynamic avoidance: drop `Layer::Overlay` -> `Layer::Top`
    /// while IME is active so Fcitx5's candidate popup stays visible above the window.
    fn apply_ime_overlay_avoidance(&mut self, window_id: u64) {
        if self.ime.lowered_overlay_window == Some(window_id) {
            return;
        }
        if self.ime.lowered_overlay_window.is_some() {
            self.restore_lowered_ime_overlay();
        }
        if let Some(win) = self.windows.get(&window_id)
            && let WindowRole::Layer(l) = &win.role
            && let Some(ls) = &l.layer_surface
        {
            let v2_plus = matches!(ls.kind(), SurfaceKind::Wlr(wlr) if wlr.version() >= 2);
            let target = effective_layer_for_ime(l.layer, true, v2_plus);
            if target != l.layer {
                ls.set_layer(WlrLayer::Top);
                self.ime.lowered_overlay_window = Some(window_id);
            }
        }
    }

    /// Restore a layer surface lowered during IME back to `Layer::Overlay`.
    pub fn restore_lowered_ime_overlay(&mut self) {
        let Some(win_id) = self.ime.lowered_overlay_window.take() else {
            return;
        };
        if let Some(win) = self.windows.get(&win_id)
            && let WindowRole::Layer(l) = &win.role
            && l.layer == Layer::Overlay
            && let Some(ls) = &l.layer_surface
            && matches!(ls.kind(), SurfaceKind::Wlr(wlr) if wlr.version() >= 2)
        {
            ls.set_layer(WlrLayer::Overlay);
            ls.commit();
            let _ = self.conn.flush();
        }
    }

    fn enable_or_sync_ime_for_window(&mut self, window_id: u64) {
        let Some(target_surface) = self
            .windows
            .get(&window_id)
            .and_then(|w| w.wl_surface().cloned())
        else {
            return;
        };
        if self.ime.entered_surface.as_ref() != Some(&target_surface) {
            return;
        }
        let Some(ti) = self.ime.text_input.clone() else {
            return;
        };
        let (content_type, surrounding, caret) = {
            let Some(win_ime) = self.ime.per_window.get_mut(&window_id) else {
                return;
            };
            if !win_ime.wants_ime() {
                return;
            }
            win_ime.core.ime_entered = true;
            win_ime.core.ime_enabled = true;
            (
                win_ime.content_type(),
                win_ime.surrounding_window(),
                win_ime.caret_rect(),
            )
        };

        let newly_enabled = self.ime.enabled_surface.as_ref() != Some(&target_surface);
        let content_changed = self.ime.last_sent_content_type != Some(content_type);
        let surrounding_changed = self.ime.last_sent_surrounding.as_ref() != Some(&surrounding);
        let caret_changed = self.ime.last_sent_cursor_rect != Some(caret);

        if !newly_enabled && !content_changed && !surrounding_changed && !caret_changed {
            return;
        }

        // Apply KWin Layer::Top avoidance before double-committing the surface.
        self.apply_ime_overlay_avoidance(window_id);

        if newly_enabled {
            ti.enable();
        }
        if newly_enabled || content_changed {
            ti.set_content_type(content_type.0, content_type.1);
            self.ime.last_sent_content_type = Some(content_type);
        }
        if newly_enabled || surrounding_changed {
            ti.set_surrounding_text(surrounding.0.clone(), surrounding.1, surrounding.2);
            self.ime.last_sent_surrounding = Some(surrounding);
        }
        if newly_enabled || caret_changed {
            ti.set_cursor_rectangle(caret.x, caret.y, caret.w, caret.h);
            self.ime.last_sent_cursor_rect = Some(caret);
        }
        ti.commit();
        self.ime.record_commit();
        if let Some(win_ime) = self.ime.per_window.get_mut(&window_id) {
            win_ime.core.record_client_commit();
        }
        self.ime.enabled_surface = Some(target_surface.clone());
        self.ime.enabled_window_id = Some(window_id);

        // Mandatory double commit for text-input-v3 v2 / KWin + Fcitx5 caret tracking.
        target_surface.commit();
        let _ = self.conn.flush();
    }

    fn disable_ime_for_window(&mut self, window_id: u64, emit_cancel: bool) {
        let had_preedit = self.ime.per_window.get_mut(&window_id).is_some_and(|w| {
            w.pending_commit = None;
            w.pending_delete = None;
            w.core.on_disable()
        });
        self.ime.reset_sent_cache();
        self.ime.enabled_window_id = None;

        if let Some(prev_surface) = self.ime.enabled_surface.take() {
            if let Some(ti) = &self.ime.text_input {
                ti.disable();
                ti.commit();
                self.ime.record_commit();
                if let Some(win_ime) = self.ime.per_window.get_mut(&window_id) {
                    win_ime.core.record_client_commit();
                }
            }
            prev_surface.commit();
            let _ = self.conn.flush();
        }
        self.restore_lowered_ime_overlay();

        if emit_cancel && had_preedit {
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::TextComposition {
                    text: String::new(),
                    caret_begin_byte: -1,
                    caret_end_byte: -1,
                    has_caret: false,
                    canceled: true,
                },
            });
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _proxy: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_text_input_v3::Event::Enter { surface } => {
                // If compositor enters a new surface without sending a prior
                // Leave for the previous surface, restore any lowered overlay
                // and cancel stale preedit on the previous window first.
                let switching_surface = state
                    .ime
                    .entered_surface
                    .as_ref()
                    .is_some_and(|prev| prev != &surface)
                    || state
                        .ime
                        .enabled_surface
                        .as_ref()
                        .is_some_and(|prev| prev != &surface);
                if switching_surface {
                    let prev_entered = state.ime.entered_surface.take();
                    state.ime.enabled_surface = None;
                    let prev_win_id = state.ime.enabled_window_id.take().or_else(|| {
                        prev_entered
                            .as_ref()
                            .and_then(|s| state.window_id_for_surface(s))
                    });
                    state.restore_lowered_ime_overlay();
                    if let Some(old_id) = prev_win_id {
                        let had_preedit =
                            state.ime.per_window.get_mut(&old_id).is_some_and(|w| {
                                w.pending_commit = None;
                                w.pending_delete = None;
                                w.core.on_leave()
                            });
                        if had_preedit {
                            state.push_event(PendingEvent::Surface {
                                window_id: old_id,
                                event: SurfaceEventData::TextComposition {
                                    text: String::new(),
                                    caret_begin_byte: -1,
                                    caret_end_byte: -1,
                                    has_caret: false,
                                    canceled: true,
                                },
                            });
                        }
                    }
                }

                state.ime.entered_surface = Some(surface.clone());
                state.ime.reset_sent_cache();
                if let Some(win_id) = state.window_id_for_surface(&surface) {
                    let wants = {
                        let win_ime = state.ime.per_window.entry(win_id).or_default();
                        win_ime.core.on_enter();
                        win_ime.wants_ime()
                    };
                    if wants {
                        state.enable_or_sync_ime_for_window(win_id);
                    }
                }
            }
            zwp_text_input_v3::Event::Leave { surface } => {
                if state.ime.entered_surface.as_ref() != Some(&surface) {
                    return;
                }
                state.ime.entered_surface = None;
                state.ime.enabled_surface = None;
                let win_id = state
                    .ime
                    .enabled_window_id
                    .take()
                    .or_else(|| state.window_id_for_surface(&surface));
                state.ime.reset_sent_cache();
                state.restore_lowered_ime_overlay();

                if let Some(id) = win_id {
                    let had_preedit = state.ime.per_window.get_mut(&id).is_some_and(|w| {
                        w.pending_commit = None;
                        w.pending_delete = None;
                        w.core.on_leave()
                    });
                    if had_preedit {
                        state.push_event(PendingEvent::Surface {
                            window_id: id,
                            event: SurfaceEventData::TextComposition {
                                text: String::new(),
                                caret_begin_byte: -1,
                                caret_end_byte: -1,
                                has_caret: false,
                                canceled: true,
                            },
                        });
                    }
                }
            }
            zwp_text_input_v3::Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                let win_id = state.ime.enabled_window_id.or_else(|| {
                    state
                        .ime
                        .entered_surface
                        .as_ref()
                        .and_then(|s| state.window_id_for_surface(s))
                });
                if let Some(id) = win_id {
                    state
                        .ime
                        .per_window
                        .entry(id)
                        .or_default()
                        .core
                        .queue_preedit(text, cursor_begin, cursor_end);
                }
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                let win_id = state.ime.enabled_window_id.or_else(|| {
                    state
                        .ime
                        .entered_surface
                        .as_ref()
                        .and_then(|s| state.window_id_for_surface(s))
                });
                if let Some(id) = win_id {
                    let win_ime = state.ime.per_window.entry(id).or_default();
                    let cleaned = text.filter(|s| !s.is_empty());
                    win_ime.pending_commit = cleaned.clone();
                    win_ime.core.queue_commit(cleaned);
                }
            }
            zwp_text_input_v3::Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => {
                let win_id = state.ime.enabled_window_id.or_else(|| {
                    state
                        .ime
                        .entered_surface
                        .as_ref()
                        .and_then(|s| state.window_id_for_surface(s))
                });
                if let Some(id) = win_id {
                    let win_ime = state.ime.per_window.entry(id).or_default();
                    win_ime.pending_delete = Some((before_length, after_length));
                    win_ime
                        .core
                        .queue_delete_surrounding(before_length, after_length);
                }
            }
            zwp_text_input_v3::Event::Done { serial } => {
                let Some(win_id) = state.ime.enabled_window_id.or_else(|| {
                    state
                        .ime
                        .entered_surface
                        .as_ref()
                        .and_then(|s| state.window_id_for_surface(s))
                }) else {
                    return;
                };
                let expected_serial = state.ime.commit_serial;
                let (text_ev, comp_ev, serial_matched) = {
                    let Some(win_ime) = state.ime.per_window.get_mut(&win_id) else {
                        return;
                    };
                    win_ime.apply_done(serial, expected_serial)
                };
                if let Some(ev) = text_ev {
                    state.push_event(PendingEvent::Surface {
                        window_id: win_id,
                        event: ev,
                    });
                }
                if let Some(ev) = comp_ev {
                    state.push_event(PendingEvent::Surface {
                        window_id: win_id,
                        event: ev,
                    });
                }
                if serial_matched {
                    state.enable_or_sync_ime_for_window(win_id);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "ime_tests.rs"]
mod tests;
