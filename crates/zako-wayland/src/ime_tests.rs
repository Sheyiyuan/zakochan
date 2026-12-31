//! Unit and CR regression tests for `zwp_text_input_v3` Chinese IME handling.

use super::*;

fn sample_params(active: bool, no_ime: bool, multiline: bool, secure: bool) -> TextInputParams {
    TextInputParams {
        active,
        no_input_method: no_ime,
        multiline,
        secure,
        caret: CaretRect::new(40, 20, 2, 24),
        surrounding_text: "你好世界".into(),
        cursor_byte: 6,
        anchor_byte: 6,
        keyboard_kind: text_traits::KEYBOARD_DEFAULT,
        return_key_kind: 0,
        capitalize_kind: text_traits::CAPITALIZE_DEFAULT,
        autocorrect_kind: text_traits::AUTOCORRECT_DEFAULT,
    }
}

#[test]
fn content_type_aligns_with_frozen_text_trait_enums() {
    let mut p = sample_params(true, false, true, true);
    let (hint, purpose) = map_content_type(&p);
    assert!(hint.contains(ContentHint::Multiline));
    assert!(hint.contains(ContentHint::SensitiveData));
    assert!(hint.contains(ContentHint::HiddenText));
    assert_eq!(purpose, ContentPurpose::Password);

    p.secure = false;
    p.keyboard_kind = text_traits::KEYBOARD_EMAIL;
    assert_eq!(map_content_type(&p).1, ContentPurpose::Email);

    p.keyboard_kind = text_traits::KEYBOARD_NUMBER;
    assert_eq!(map_content_type(&p).1, ContentPurpose::Digits);

    p.keyboard_kind = text_traits::KEYBOARD_DECIMAL;
    assert_eq!(map_content_type(&p).1, ContentPurpose::Number);

    p.keyboard_kind = text_traits::KEYBOARD_PHONE;
    assert_eq!(map_content_type(&p).1, ContentPurpose::Phone);

    p.keyboard_kind = text_traits::KEYBOARD_URL;
    assert_eq!(map_content_type(&p).1, ContentPurpose::Url);

    p.keyboard_kind = text_traits::KEYBOARD_ASCII;
    let (h_ascii, p_ascii) = map_content_type(&p);
    assert!(h_ascii.contains(ContentHint::Latin));
    assert_eq!(p_ascii, ContentPurpose::Normal);

    p.keyboard_kind = text_traits::KEYBOARD_DEFAULT;
    p.capitalize_kind = text_traits::CAPITALIZE_NONE;
    assert!(!map_content_type(&p).0.contains(ContentHint::Lowercase));
    assert!(!map_content_type(&p).0.contains(ContentHint::Uppercase));

    p.capitalize_kind = text_traits::CAPITALIZE_WORDS;
    assert!(map_content_type(&p).0.contains(ContentHint::Titlecase));

    p.capitalize_kind = text_traits::CAPITALIZE_SENTENCES;
    assert!(
        map_content_type(&p)
            .0
            .contains(ContentHint::AutoCapitalization)
    );

    p.capitalize_kind = text_traits::CAPITALIZE_CHARACTERS;
    assert!(map_content_type(&p).0.contains(ContentHint::Uppercase));

    p.autocorrect_kind = text_traits::AUTOCORRECT_ON;
    let (h_ac, _) = map_content_type(&p);
    assert!(h_ac.contains(ContentHint::Completion | ContentHint::Spellcheck));

    assert_eq!(effective_layer_for_ime(Layer::Overlay, true, true), Layer::Top);
    assert_eq!(effective_layer_for_ime(Layer::Overlay, false, true), Layer::Overlay);
    assert_eq!(effective_layer_for_ime(Layer::Overlay, true, false), Layer::Overlay);
    assert_eq!(effective_layer_for_ime(Layer::Top, true, true), Layer::Top);
}

#[test]
fn window_ime_state_cancels_preedit_and_syncs_surrounding_across_consecutive_done() {
    let mut ime = ImeState::default();
    let mut win_a = WindowImeState::default();
    let mut win_b = WindowImeState::default();
    win_a.update_params(sample_params(true, false, false, false));
    win_b.update_params(sample_params(true, false, false, false));

    // Commit serial belongs to the ZwpTextInputV3 instance (ImeState), so switching
    // windows from win_a to win_b keeps serial_matched working cleanly.
    let s1 = ime.record_commit(); // win_a enable -> serial 1
    let s2 = ime.record_commit(); // win_a disable -> serial 2
    let s3 = ime.record_commit(); // win_b enable -> serial 3
    assert_eq!((s1, s2, s3), (1, 2, 3));

    // 1. Preedit on win_b then Escape cancel (empty Done without commit/delete).
    win_b.core.on_enter();
    win_b.core.queue_preedit(Some("nihao".into()), 0, 5);
    let (t1, c1, matched1) = win_b.apply_done(s3, ime.commit_serial);
    assert!(t1.is_none());
    assert!(matched1);
    assert_eq!(
        c1,
        Some(SurfaceEventData::TextComposition {
            text: "nihao".into(),
            caret_begin_byte: 0,
            caret_end_byte: 5,
            has_caret: true,
            canceled: false,
        })
    );

    // Done with no preedit/commit/delete cancels the active preedit (`canceled: true`).
    let (t_cancel, c_cancel, matched_cancel) = win_b.apply_done(s3, ime.commit_serial);
    assert!(t_cancel.is_none());
    assert!(matched_cancel);
    assert_eq!(
        c_cancel,
        Some(SurfaceEventData::TextComposition {
            text: String::new(),
            caret_begin_byte: -1,
            caret_end_byte: -1,
            has_caret: false,
            canceled: true,
        })
    );

    // 2. Two consecutive Done transactions without an intervening set_text_input:
    // Initial surrounding_text = "你好世界" (cursor=6, right after "你好").
    // First Done: delete 3 bytes ("好") + commit "呀" => "你呀世界", cursor=6.
    win_b.core.queue_preedit(Some("ya".into()), -1, -1);
    let _ = win_b.apply_done(s3, ime.commit_serial);
    win_b.pending_delete = Some((3, 0));
    win_b.core.queue_delete_surrounding(3, 0);
    win_b.pending_commit = Some("呀".into());
    win_b.core.queue_commit(Some("呀".into()));
    let (t2, c2, _) = win_b.apply_done(s3, ime.commit_serial);
    assert_eq!(
        t2,
        Some(SurfaceEventData::TextInput {
            text: "呀".into(),
            replace: Some((3, 6)),
        })
    );
    // Clearing preedit alongside a commit is NOT a cancel (`canceled: false`).
    assert_eq!(
        c2,
        Some(SurfaceEventData::TextComposition {
            text: String::new(),
            caret_begin_byte: -1,
            caret_end_byte: -1,
            has_caret: false,
            canceled: false,
        })
    );
    let p_after = win_b.params.as_ref().unwrap();
    assert_eq!(p_after.surrounding_text, "你呀世界");
    assert_eq!((p_after.cursor_byte, p_after.anchor_byte), (6, 6));

    // Second consecutive Done: commit "！" (cursor advances to 9), then delete 3 bytes -> (6, 9).
    win_b.pending_commit = Some("！".into());
    win_b.core.queue_commit(Some("！".into()));
    let (t3, _, _) = win_b.apply_done(s3, ime.commit_serial);
    assert_eq!(
        t3,
        Some(SurfaceEventData::TextInput {
            text: "！".into(),
            replace: None,
        })
    );
    assert_eq!(win_b.params.as_ref().unwrap().surrounding_text, "你呀！世界");
    assert_eq!(win_b.params.as_ref().unwrap().cursor_byte, 9);

    win_b.pending_delete = Some((3, 0));
    win_b.core.queue_delete_surrounding(3, 0);
    let (t4, _, _) = win_b.apply_done(s3, ime.commit_serial);
    assert_eq!(
        t4,
        Some(SurfaceEventData::TextInput {
            text: String::new(),
            replace: Some((6, 9)),
        })
    );
    assert_eq!(win_b.params.as_ref().unwrap().surrounding_text, "你呀世界");
}
