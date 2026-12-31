use super::*;

#[test]
fn done_double_buffer_commit_and_preedit_lifecycle() {
    let mut ime = TextInputState::new();
    ime.on_enter();
    assert!(ime.ime_entered);
    assert_eq!(ime.record_client_commit(), 1);
    assert_eq!(ime.commit_serial(), 1);

    // Queued preedit must NOT mutate visible state before `on_done`.
    ime.queue_preedit(Some("nihao".to_string()), 5, 5);
    assert!(!ime.has_preedit());
    assert_eq!(ime.composed_view().full_text, "");

    let out = ime.on_done(1);
    assert!(out.changed);
    assert!(!out.text_changed);
    assert!(out.serial_matched);
    assert_eq!(ime.last_done_serial(), Some(1));
    assert!(ime.has_preedit());

    let view = ime.composed_view();
    assert_eq!(view.full_text, "nihao");
    assert_eq!(view.preedit_range, Some((0, 5)));
    assert_eq!(view.preedit_selection_range, None);
    assert_eq!(view.caret_byte_index, 5);
    assert!(!view.caret_hidden);

    // Candidate committed without a new preedit clears preedit on `on_done`.
    ime.queue_commit(Some("你好".to_string()));
    assert_eq!(ime.text(), "");
    assert_eq!(ime.composed_view().full_text, "nihao");

    let out = ime.on_done(1);
    assert!(out.changed);
    assert!(out.text_changed);
    assert!(out.serial_matched);
    assert_eq!(ime.text(), "你好");
    assert_eq!(ime.cursor(), "你好".len());
    assert!(!ime.has_preedit());

    // Empty `on_done` is a no-op.
    let out = ime.on_done(1);
    assert!(!out.changed);
    assert!(!out.text_changed);
}

#[test]
fn done_transaction_order_remove_preedit_delete_commit_then_new_preedit() {
    let mut ime = TextInputState::new();
    ime.insert_text("你好世界");
    assert!(ime.move_left());
    assert!(ime.move_left());
    assert_eq!(ime.cursor(), "你好".len());

    // Install an initial preedit.
    ime.queue_preedit(Some("ceshi".to_string()), 0, 5);
    ime.on_done(0);
    assert_eq!(ime.composed_view().full_text, "你好ceshi世界");

    // Atomically: discard old preedit -> delete "好" (3B) & "世" (3B) -> commit "Rust" -> new preedit "zhong".
    ime.queue_delete_surrounding(3, 3);
    ime.queue_commit(Some("Rust".to_string()));
    ime.queue_preedit(Some("zhong".to_string()), 2, 5);
    let out = ime.on_done(0);
    assert!(out.changed);
    assert!(out.text_changed);
    assert_eq!(ime.text(), "你Rust界");
    assert_eq!(ime.cursor(), "你Rust".len());

    let view = ime.composed_view();
    assert_eq!(view.full_text, "你Rustzhong界");
    let start = "你Rust".len();
    assert_eq!(view.preedit_range, Some((start, start + 5)));
    assert_eq!(view.preedit_selection_range, Some((start + 2, start + 5)));
    assert_eq!(view.caret_byte_index, start + 5);
}

#[test]
fn utf8_mixed_cjk_emoji_and_multiline_editing() {
    let mut ime = TextInputState::new();
    assert!(ime.insert_text("第一行Hi中文🎉"));
    assert!(ime.insert_newline());
    assert!(ime.insert_text("第二行"));
    assert_eq!(ime.text(), "第一行Hi中文🎉\n第二行");
    assert_eq!(ime.cursor(), ime.text().len());

    // Move left across "第二行" and '\n' to right after emoji.
    for _ in 0..4 {
        assert!(ime.move_left());
    }
    assert_eq!(ime.cursor(), "第一行Hi中文🎉".len());

    // Backspace deletes 4-byte emoji cleanly.
    assert!(ime.backspace());
    assert_eq!(ime.text(), "第一行Hi中文\n第二行");

    // Delete removes '\n' joining lines.
    assert!(ime.delete());
    assert_eq!(ime.text(), "第一行Hi中文第二行");

    assert!(ime.move_home());
    assert_eq!(ime.cursor(), 0);
    assert!(!ime.move_home());
    assert!(!ime.backspace());

    assert!(ime.move_end());
    assert_eq!(ime.cursor(), ime.text().len());
    assert!(!ime.move_end());
    assert!(!ime.delete());

    // Pre-fill via `set_text` sets cursor to end and clears preedit.
    ime.queue_preedit(Some("abc".to_string()), 3, 3);
    ime.on_done(0);
    assert!(ime.has_preedit());
    ime.set_text("已有批注\n下一行".to_string());
    assert_eq!(ime.text(), "已有批注\n下一行");
    assert_eq!(ime.cursor(), "已有批注\n下一行".len());
    assert!(!ime.has_preedit());

    assert!(ime.clear());
    assert_eq!(ime.text(), "");
    assert_eq!(ime.cursor(), 0);
    assert!(!ime.clear());
}

#[test]
fn illegal_byte_offsets_are_handled_safely_without_panicking() {
    let mut ime = TextInputState::new();
    ime.insert_text("中文测试🎉");
    // Move cursor between "中文" and "测试🎉".
    assert!(ime.move_left());
    assert!(ime.move_left());
    assert!(ime.move_left());
    assert_eq!(ime.cursor(), "中文".len());

    // Mid-codepoint surrounding delete lengths (1 byte before, 2 bytes after in 3-byte chars).
    ime.queue_delete_surrounding(1, 2);
    // Out-of-bounds and mid-codepoint preedit cursor offsets.
    ime.queue_preedit(Some("你好".to_string()), 1, 999);
    let out = ime.on_done(0);
    assert!(out.text_changed);
    assert_eq!(ime.text(), "中试🎉");
    assert_eq!(ime.cursor(), "中".len());

    let view = ime.composed_view();
    assert_eq!(view.full_text, "中你好试🎉");
    let start = "中".len();
    assert_eq!(view.preedit_range, Some((start, start + "你好".len())));
    // cursor_begin=1 floored to 0, cursor_end=999 clamped to "你好".len() (6).
    assert_eq!(
        view.preedit_selection_range,
        Some((start, start + "你好".len()))
    );
    assert_eq!(view.caret_byte_index, start + "你好".len());

    // Huge surrounding delete saturates cleanly to whole buffer.
    ime.queue_delete_surrounding(u32::MAX, u32::MAX);
    ime.on_done(0);
    assert_eq!(ime.text(), "");
    assert_eq!(ime.cursor(), 0);
}

#[test]
fn surrounding_text_window_truncates_safely_under_wayland_limit() {
    let mut ime = TextInputState::new();
    // 2000 CJK chars = 6000 bytes (> 4000 Wayland limit).
    let long = "汉".repeat(2000);
    ime.set_text(long);

    // Cursor at end.
    let (win_end, cur_end, anc_end) = ime.surrounding_text_window();
    assert!(win_end.len() <= 3500);
    assert_eq!(cur_end, anc_end);
    assert_eq!(cur_end as usize, win_end.len());
    assert!(win_end.is_char_boundary(cur_end as usize));

    // Cursor in the middle.
    for _ in 0..1000 {
        ime.move_left();
    }
    let (win_mid, cur_mid, anc_mid) = ime.surrounding_text_window();
    assert!(win_mid.len() <= 3500);
    assert_eq!(cur_mid, anc_mid);
    assert!(cur_mid > 0 && (cur_mid as usize) < win_mid.len());
    assert!(win_mid.is_char_boundary(cur_mid as usize));

    // Cursor at start.
    ime.move_home();
    let (win_start, cur_start, anc_start) = ime.surrounding_text_window();
    assert!(win_start.len() <= 3500);
    assert_eq!(cur_start, 0);
    assert_eq!(anc_start, 0);
}

#[test]
fn leave_and_disable_clear_preedit_and_pending_without_losing_committed_text() {
    let mut ime = TextInputState::new();
    ime.on_enter();
    ime.ime_enabled = true;
    ime.insert_text("abc");
    ime.queue_preedit(Some("pinyin".to_string()), -1, -1);
    ime.on_done(0);

    let view = ime.composed_view();
    assert!(view.caret_hidden);
    assert_eq!(view.full_text, "abcpinyin");

    // Queue pending commit, then disable before done -> must discard pending & preedit.
    ime.queue_commit(Some("dropped".to_string()));
    assert!(ime.on_disable());
    assert!(!ime.ime_enabled);
    assert!(ime.ime_entered);
    assert!(!ime.has_preedit());
    let out = ime.on_done(0);
    assert!(!out.changed);
    assert_eq!(ime.text(), "abc");

    // Re-enable, install preedit, then leave.
    ime.ime_enabled = true;
    ime.queue_preedit(Some("ceshi".to_string()), 0, 5);
    ime.on_done(0);
    assert!(ime.has_preedit());

    assert!(ime.on_leave());
    assert!(!ime.ime_entered);
    assert!(!ime.ime_enabled);
    assert!(!ime.has_preedit());
    assert!(!ime.on_leave());
    assert_eq!(ime.text(), "abc");
}

#[test]
fn caret_rect_logical_dedup_equality() {
    let a = CaretRect::new(120, 240, 2, 22);
    let b = CaretRect {
        x: 120,
        y: 240,
        w: 2,
        h: 22,
    };
    let c = CaretRect::new(124, 240, 2, 22);
    assert_eq!(a, b);
    assert_ne!(a, c);
}

#[test]
fn serial_mismatch_applies_once_and_counter_wraps() {
    let mut ime = TextInputState {
        commit_serial: u32::MAX,
        ..Default::default()
    };
    assert_eq!(ime.record_client_commit(), 0);
    ime.queue_commit(Some("old".into()));
    ime.queue_commit(Some("new".into()));
    let done = ime.on_done(u32::MAX);
    assert!(done.text_changed);
    assert!(!done.serial_matched);
    assert_eq!(ime.text(), "new");
    assert!(!ime.on_done(0).changed);
    assert_eq!(ime.text(), "new");
}

#[test]
fn empty_preedit_and_commit_clear_staged_values() {
    let mut ime = TextInputState::new();
    ime.queue_preedit(Some("先".into()), -1, -1);
    ime.on_done(0);
    ime.queue_preedit(Some("后".into()), 0, 3);
    ime.queue_preedit(None, 0, 0);
    ime.queue_commit(Some("ignored".into()));
    ime.queue_commit(Some(String::new()));
    let done = ime.on_done(0);
    assert!(done.changed && !done.text_changed);
    assert!(!ime.has_preedit());
    assert!(ime.text().is_empty());
}

#[test]
fn surrounding_selection_is_retained_in_both_directions() {
    let text = "🎨".repeat(2000);
    for (cursor, anchor) in [(2400, 5600), (5600, 2400)] {
        let (window, c, a) = surrounding_text_window(&text, cursor, anchor);
        assert!(window.len() <= 3500);
        assert_eq!(c - a, cursor as i32 - anchor as i32);
        assert!(window.is_char_boundary(c as usize));
        assert!(window.is_char_boundary(a as usize));
    }
    let (window, c, a) = surrounding_text_window(&text, usize::MAX, 1);
    assert_eq!((window.len(), c, a), (3500, 3500, 0));
    let (window, c, a) = surrounding_text_window("a龙", 2, 4);
    assert_eq!((window, c, a), ("a龙", 1, 4));
}

#[test]
fn selection_commit_replaces_range_and_preserves_surrounding_anchor() {
    let mut ime = TextInputState::new();
    ime.set_text("a界b".to_string());
    ime.set_selection(1, 4);
    assert_eq!(ime.selection(), Some((1, 4)));
    assert_eq!(ime.surrounding_text_window(), ("a界b", 1, 4));

    ime.queue_commit(Some("X".to_string()));
    let out = ime.on_done(0);
    assert!(out.text_changed);
    assert_eq!(ime.text(), "aXb");
    assert_eq!(ime.cursor(), 2);
    assert_eq!(ime.anchor(), 2);
    assert_eq!(ime.selection(), None);
}

#[test]
fn utf8_rune_and_utf16_conversions_handle_cjk_and_emoji() {
    let sample = "a界🎉z";
    // Bytes: 'a'=0..1, '界'=1..4, '🎉'=4..8, 'z'=8..9
    // Runes: 0, 1, 2, 3, 4
    // UTF16: 0, 1, 2, 4, 5
    assert_eq!(byte_to_rune_index(sample, 4), 2);
    assert_eq!(byte_to_rune_index(sample, 6), 2);
    assert_eq!(rune_to_byte_index(sample, 3), 8);
    assert_eq!(byte_to_utf16_index(sample, 8), 4);
    assert_eq!(utf16_to_byte_index(sample, 3), 4); // surrogate midpoint floors to '🎉'
    assert_eq!(utf16_to_byte_index(sample, 4), 8);
    assert_eq!(utf16_to_byte_index(sample, 99), 9);
}
