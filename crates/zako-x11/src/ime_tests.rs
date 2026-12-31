use super::*;
use std::time::Instant;
use zako_core::ime::CaretRect;

#[test]
fn fcitx_capability_flags_match_upstream_header_exact_bits() {
    assert_eq!(CAP_PREEDIT, 1 << 1);
    assert_eq!(CAP_PASSWORD, 1 << 3);
    assert_eq!(CAP_FORMATTED_PREEDIT, 1 << 4);
    assert_eq!(CAP_SURROUNDING_TEXT, 1 << 6);
    assert_eq!(CAP_EMAIL, 1 << 7);
    assert_eq!(CAP_DIGIT, 1 << 8);
    assert_eq!(CAP_UPPERCASE, 1 << 9);
    assert_eq!(CAP_LOWERCASE, 1 << 10);
    assert_eq!(CAP_NO_AUTO_UPPERCASE, 1 << 11);
    assert_eq!(CAP_URL, 1 << 12);
    assert_eq!(CAP_DIALABLE, 1 << 13);
    assert_eq!(CAP_NUMBER, 1 << 14);
    assert_eq!(CAP_NO_SPELL_CHECK, 1 << 17);
    assert_eq!(CAP_MULTILINE, 1 << 35);

    let params = TextInputParams {
        active: true,
        no_input_method: false,
        multiline: true,
        secure: true,
        caret: CaretRect::new(10, 20, 2, 18),
        surrounding_text: String::new(),
        cursor_byte: 0,
        anchor_byte: 0,
        keyboard_kind: 1, // email
        return_key_kind: 0,
        capitalize_kind: 1, // none
        autocorrect_kind: 2, // off
    };
    let caps = text_input_to_fcitx_capability(&params);
    assert_ne!(caps & CAP_PREEDIT, 0);
    assert_ne!(caps & CAP_FORMATTED_PREEDIT, 0);
    assert_ne!(caps & CAP_SURROUNDING_TEXT, 0);
    assert_ne!(caps & CAP_PASSWORD, 0);
    assert_ne!(caps & CAP_MULTILINE, 0);
    assert_ne!(caps & CAP_EMAIL, 0);
    assert_ne!(caps & CAP_NO_AUTO_UPPERCASE, 0);
    assert_ne!(caps & CAP_NO_SPELL_CHECK, 0);

    let (text, cursor) = flatten_formatted_preedit(&[("ni".into(), 0), ("好".into(), 0)], 3);
    assert_eq!(text, "ni好");
    assert_eq!(cursor, 2);

    let (empty, neg) = flatten_formatted_preedit(&[], 0);
    assert!(empty.is_empty());
    assert_eq!(neg, -1);
}

#[test]
fn delete_surrounding_handles_multibyte_cjk_and_clamping() {
    let s = "你好世界abc";
    assert_eq!(compute_delete_surrounding_byte_range(s, 6, -1, 1), Some((3, 6)));
    assert_eq!(compute_delete_surrounding_byte_range(s, 6, -2, 3), Some((0, 9)));
    assert_eq!(compute_delete_surrounding_byte_range(s, 3, -10, 12), Some((0, 9)));
    assert_eq!(compute_delete_surrounding_byte_range(s, 12, 1, 100), Some((13, 15)));
    assert_eq!(compute_delete_surrounding_byte_range(s, 6, -1, 0), None);
    assert_eq!(compute_delete_surrounding_byte_range(s, 0, -5, 2), None);
    assert_eq!(compute_delete_surrounding_byte_range("", 0, -1, 1), None);
}

#[test]
fn fcitx_forward_key_state_maps_upper_bits_without_truncation() {
    assert_eq!(fcitx_key_state_to_modifiers(0), Modifiers::NONE);
    assert_eq!(fcitx_key_state_to_modifiers(FCITX_KEY_STATE_SHIFT), Modifiers::SHIFT);
    assert_eq!(fcitx_key_state_to_modifiers(FCITX_KEY_STATE_CTRL), Modifiers::CTRL);
    assert_eq!(fcitx_key_state_to_modifiers(FCITX_KEY_STATE_ALT), Modifiers::ALT);
    assert_eq!(fcitx_key_state_to_modifiers(FCITX_KEY_STATE_SUPER), Modifiers::SUPER);
    assert_eq!(fcitx_key_state_to_modifiers(FCITX_KEY_STATE_SUPER2), Modifiers::SUPER);
    assert_eq!(fcitx_key_state_to_modifiers(FCITX_KEY_STATE_META), Modifiers::SUPER);
    let combo = FCITX_KEY_STATE_CTRL | FCITX_KEY_STATE_SUPER2 | FCITX_KEY_STATE_ALT;
    assert_eq!(
        fcitx_key_state_to_modifiers(combo),
        Modifiers::CTRL.union(Modifiers::ALT).union(Modifiers::SUPER)
    );
}

#[test]
fn fcitx5_worker_connects_and_shuts_down_cleanly() {
    let (tx, _rx) = calloop::channel::channel::<FcitxImeEvent>();
    let worker = Fcitx5ImeWorker::spawn("zakochan-ime-unit".into(), tx);
    let deadline = Instant::now() + Duration::from_millis(300);
    while !worker.is_available() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    if worker.is_available() {
        worker.set_capability(CAP_PREEDIT | CAP_FORMATTED_PREEDIT);
        worker.focus_in();
        worker.set_cursor_rect(100, 120, 2, 20);
        let long_doc = "你".repeat(2000);
        worker.set_surrounding_text(&long_doc, 3000, 3000);
        worker.focus_out();
    }
    let started = Instant::now();
    worker.shutdown();
    assert!(started.elapsed() < Duration::from_secs(2));
    worker.shutdown();
}
