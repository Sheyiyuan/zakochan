//! Pure-Rust Fcitx5 D-Bus IME client (`org.freedesktop.portal.Fcitx` / `org.fcitx.Fcitx5`)
//! running on a dedicated managed Tokio worker thread with a private `zbus::Connection`.
//!
//! Zero XIM, zero libX11, and zero sharing with `ashpd`'s global session connection.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc as std_mpsc,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::{mpsc as tokio_mpsc, oneshot};
use zako_core::Modifiers;
use zako_core::ime::{byte_to_rune_index, rune_to_byte_index, surrounding_text_window};
use zako_desktop::TextInputParams;
use zbus::{
    Connection, MatchRule, MessageStream,
    message::Type as MessageType,
    zvariant::OwnedObjectPath,
};

const FCITX_CONNECT_TIMEOUT: Duration = Duration::from_millis(250);
const FCITX_CALL_TIMEOUT: Duration = Duration::from_millis(200);
const FCITX_KEY_TIMEOUT: Duration = Duration::from_millis(80);
const FCITX_DESTROY_TIMEOUT: Duration = Duration::from_millis(200);

const FCITX_IM_PATH: &str = "/org/freedesktop/portal/inputmethod";
const FCITX_IM_IFACE: &str = "org.fcitx.Fcitx.InputMethod1";
const FCITX_IC_IFACE: &str = "org.fcitx.Fcitx.InputContext1";

/// Fcitx5 `CapabilityFlag` bitmask values (`fcitx-utils/capabilityflags.h`).
pub const CAP_PREEDIT: u64 = 1 << 1;
pub const CAP_PASSWORD: u64 = 1 << 3;
pub const CAP_FORMATTED_PREEDIT: u64 = 1 << 4;
pub const CAP_SURROUNDING_TEXT: u64 = 1 << 6;
pub const CAP_EMAIL: u64 = 1 << 7;
pub const CAP_DIGIT: u64 = 1 << 8;
pub const CAP_UPPERCASE: u64 = 1 << 9;
#[allow(dead_code)]
pub const CAP_LOWERCASE: u64 = 1 << 10;
pub const CAP_NO_AUTO_UPPERCASE: u64 = 1 << 11;
pub const CAP_URL: u64 = 1 << 12;
pub const CAP_DIALABLE: u64 = 1 << 13;
pub const CAP_NUMBER: u64 = 1 << 14;
pub const CAP_NO_SPELL_CHECK: u64 = 1 << 17;
pub const CAP_MULTILINE: u64 = 1 << 35;

/// Fcitx5 `KeyState` modifier bitmask constants (`fcitx-utils/keysym.h`).
pub const FCITX_KEY_STATE_SHIFT: u32 = 1 << 0;
pub const FCITX_KEY_STATE_CTRL: u32 = 1 << 2;
pub const FCITX_KEY_STATE_ALT: u32 = 1 << 3;
pub const FCITX_KEY_STATE_SUPER: u32 = 1 << 6;
pub const FCITX_KEY_STATE_SUPER2: u32 = 1 << 26;
pub const FCITX_KEY_STATE_META: u32 = 1 << 28;

/// Map Fcitx5 `KeyState` (`uint32`) bits to `zako_core::Modifiers` without `u16` truncation.
pub fn fcitx_key_state_to_modifiers(state: u32) -> Modifiers {
    let mut bits = 0u8;
    if (state & FCITX_KEY_STATE_SHIFT) != 0 {
        bits |= Modifiers::SHIFT.bits();
    }
    if (state & FCITX_KEY_STATE_CTRL) != 0 {
        bits |= Modifiers::CTRL.bits();
    }
    if (state & FCITX_KEY_STATE_ALT) != 0 {
        bits |= Modifiers::ALT.bits();
    }
    if (state & (FCITX_KEY_STATE_SUPER | FCITX_KEY_STATE_SUPER2 | FCITX_KEY_STATE_META)) != 0 {
        bits |= Modifiers::SUPER.bits();
    }
    Modifiers::from_bits(bits)
}

/// Map `TextInputParams` into Fcitx5 `SetCapability(uint64)` flags.
pub fn text_input_to_fcitx_capability(params: &TextInputParams) -> u64 {
    let mut caps = CAP_PREEDIT | CAP_FORMATTED_PREEDIT | CAP_SURROUNDING_TEXT;
    if params.secure {
        caps |= CAP_PASSWORD;
    }
    if params.multiline {
        caps |= CAP_MULTILINE;
    }
    match params.keyboard_kind {
        1 => caps |= CAP_EMAIL,
        2 => caps |= CAP_DIGIT | CAP_NUMBER,
        3 => caps |= CAP_NUMBER,
        4 => caps |= CAP_DIALABLE,
        5 => caps |= CAP_URL,
        _ => {}
    }
    match params.capitalize_kind {
        1 => caps |= CAP_NO_AUTO_UPPERCASE,
        4 => caps |= CAP_UPPERCASE,
        _ => {}
    }
    if params.autocorrect_kind == 2 {
        caps |= CAP_NO_SPELL_CHECK;
    }
    caps
}

/// Concatenate Fcitx5 `UpdateFormattedPreedit` segments and clamp cursor byte offset.
pub fn flatten_formatted_preedit(segments: &[(String, i32)], cursor_pos: i32) -> (String, i32) {
    let mut text = String::new();
    for (seg, _) in segments {
        text.push_str(seg);
    }
    if text.is_empty() || cursor_pos < 0 {
        return (text, -1);
    }
    let clamped = text.floor_char_boundary((cursor_pos as usize).min(text.len())) as i32;
    (text, clamped)
}

/// Resolve Fcitx5 `DeleteSurroundingText(offset_chars, nchar)` into a valid,
/// non-negative, non-empty UTF-8 byte range `[start_byte, end_byte)` within `text`.
pub fn compute_delete_surrounding_byte_range(
    text: &str,
    cursor_byte: usize,
    offset_chars: i32,
    nchar: u32,
) -> Option<(usize, usize)> {
    if nchar == 0 || text.is_empty() {
        return None;
    }
    let total_runes = text.chars().count() as i64;
    let cursor_rune = byte_to_rune_index(text, cursor_byte) as i64;
    let start_i64 = cursor_rune.saturating_add(i64::from(offset_chars));
    let end_i64 = start_i64.saturating_add(i64::from(nchar));
    let start_rune = start_i64.clamp(0, total_runes) as usize;
    let end_rune = end_i64.clamp(0, total_runes) as usize;
    if start_rune >= end_rune {
        return None;
    }
    let start_byte = rune_to_byte_index(text, start_rune);
    let end_byte = rune_to_byte_index(text, end_rune);
    (start_byte < end_byte).then_some((start_byte, end_byte))
}

/// Events emitted asynchronously from Fcitx5 D-Bus signals back to `calloop`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FcitxImeEvent {
    Connected,
    Disconnected,
    Commit(String),
    Preedit {
        text: String,
        cursor_byte: i32,
    },
    DeleteSurrounding {
        offset_chars: i32,
        nchar: u32,
    },
    ForwardKey {
        keysym: u32,
        state: u32,
        is_release: bool,
    },
}

enum ImeCommand {
    FocusIn,
    FocusOut,
    Reset,
    SetCapability(u64),
    SetCursorRect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    SetSurroundingText {
        text: String,
        cursor_chars: u32,
        anchor_chars: u32,
    },
    ProcessKeyEvent {
        keysym: u32,
        keycode: u32,
        state: u32,
        is_release: bool,
        time: u32,
        reply: std_mpsc::SyncSender<bool>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandOutcome {
    Continue,
    Disconnected,
    Shutdown,
}

/// Managed background Fcitx5 D-Bus IME worker bound to `X11Runtime`.
pub struct Fcitx5ImeWorker {
    connected: Arc<AtomicBool>,
    cmd_tx: Mutex<Option<tokio_mpsc::UnboundedSender<ImeCommand>>>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Fcitx5ImeWorker {
    /// Spawn the background Fcitx5 D-Bus worker. If Fcitx5 is absent or D-Bus
    /// is unavailable, the worker exits quietly and `is_available()` stays `false`.
    pub fn spawn(app_id: String, tx: calloop::channel::Sender<FcitxImeEvent>) -> Self {
        let connected = Arc::new(AtomicBool::new(false));
        let connected_bg = Arc::clone(&connected);
        let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel::<ImeCommand>();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let thread = thread::Builder::new()
            .name("zako-x11-ime".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(run_fcitx_worker(
                    app_id,
                    tx,
                    connected_bg,
                    cmd_rx,
                    shutdown_rx,
                ));
            })
            .ok();

        Self {
            connected,
            cmd_tx: Mutex::new(thread.as_ref().map(|_| cmd_tx)),
            shutdown_tx: Mutex::new(thread.as_ref().map(|_| shutdown_tx)),
            thread: Mutex::new(thread),
        }
    }

    pub fn is_available(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    fn send(&self, cmd: ImeCommand) -> bool {
        let guard = self
            .cmd_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().is_some_and(|tx| tx.send(cmd).is_ok())
    }

    pub fn focus_in(&self) {
        if self.is_available() {
            let _ = self.send(ImeCommand::FocusIn);
        }
    }

    pub fn focus_out(&self) {
        if self.is_available() {
            let _ = self.send(ImeCommand::FocusOut);
        }
    }

    pub fn reset(&self) {
        if self.is_available() {
            let _ = self.send(ImeCommand::Reset);
        }
    }

    pub fn set_capability(&self, caps: u64) {
        if self.is_available() {
            let _ = self.send(ImeCommand::SetCapability(caps));
        }
    }

    pub fn set_cursor_rect(&self, x: i32, y: i32, w: i32, h: i32) {
        if self.is_available() {
            let _ = self.send(ImeCommand::SetCursorRect {
                x,
                y,
                w: w.max(1),
                h: h.max(1),
            });
        }
    }

    pub fn set_surrounding_text(&self, text: &str, cursor_byte: usize, anchor_byte: usize) {
        if !self.is_available() {
            return;
        }
        let (window, rel_cursor_byte, rel_anchor_byte) =
            surrounding_text_window(text, cursor_byte, anchor_byte);
        let cursor_chars = byte_to_rune_index(window, rel_cursor_byte.max(0) as usize) as u32;
        let anchor_chars = byte_to_rune_index(window, rel_anchor_byte.max(0) as usize) as u32;
        let _ = self.send(ImeCommand::SetSurroundingText {
            text: window.to_owned(),
            cursor_chars,
            anchor_chars,
        });
    }

    /// Forward a key event to Fcitx5 with a bounded timeout so the main thread
    /// never blocks indefinitely if the IME daemon stalls. Returns `true` when
    /// Fcitx5 consumed the key.
    pub fn process_key_event(
        &self,
        keysym: u32,
        keycode: u32,
        state: u32,
        is_release: bool,
        time: u32,
    ) -> bool {
        if !self.is_available() {
            return false;
        }
        let (reply, rx) = std_mpsc::sync_channel(1);
        if !self.send(ImeCommand::ProcessKeyEvent {
            keysym,
            keycode,
            state,
            is_release,
            time,
            reply,
        }) {
            return false;
        }
        rx.recv_timeout(FCITX_KEY_TIMEOUT).unwrap_or(false)
    }

    /// Gracefully destroy the Fcitx5 input context and join the worker thread.
    pub fn shutdown(&self) {
        self.connected.store(false, Ordering::Release);
        {
            let mut guard = self
                .cmd_tx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = guard.take();
        }
        {
            let mut guard = self
                .shutdown_tx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(tx) = guard.take() {
                let _ = tx.send(());
            }
        }
        let handle = {
            let mut guard = self
                .thread
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.take()
        };
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

impl Drop for Fcitx5ImeWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn is_fatal_dbus_error(err: &zbus::Error) -> bool {
    match err {
        zbus::Error::MethodError(name, _, _) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
                | "org.freedesktop.DBus.Error.UnknownObject"
                | "org.freedesktop.DBus.Error.UnknownInterface"
        ),
        zbus::Error::InputOutput(_) => true,
        _ => false,
    }
}

async fn connect_fcitx(
    app_id: &str,
) -> Option<(Connection, &'static str, OwnedObjectPath)> {
    let conn = tokio::time::timeout(FCITX_CONNECT_TIMEOUT, Connection::session())
        .await
        .ok()?
        .ok()?;
    let display = format!("x11:{}", std::env::var("DISPLAY").unwrap_or_default());
    let args: Vec<(&str, &str)> = vec![("program", app_id), ("display", display.as_str())];

    for service in ["org.freedesktop.portal.Fcitx", "org.fcitx.Fcitx5"] {
        let body = (&args,);
        let call = conn.call_method(
            Some(service),
            FCITX_IM_PATH,
            Some(FCITX_IM_IFACE),
            "CreateInputContext",
            &body,
        );
        if let Ok(Ok(msg)) = tokio::time::timeout(FCITX_CONNECT_TIMEOUT, call).await
            && let Ok((path, _uuid)) = msg.body().deserialize::<(OwnedObjectPath, Vec<u8>)>()
        {
            return Some((conn, service, path));
        }
    }
    None
}

async fn run_fcitx_worker(
    app_id: String,
    tx: calloop::channel::Sender<FcitxImeEvent>,
    connected: Arc<AtomicBool>,
    mut cmd_rx: tokio_mpsc::UnboundedReceiver<ImeCommand>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    let Some((conn, service, ic_path)) = (tokio::select! {
        biased;
        _ = &mut shutdown_rx => return,
        res = connect_fcitx(&app_id) => res,
    }) else {
        return;
    };

    let rule = match MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(FCITX_IC_IFACE)
        .and_then(|b| b.path(ic_path.as_ref()))
        .map(|b| b.build())
    {
        Ok(r) => r,
        Err(_) => {
            let _ = tokio::time::timeout(
                FCITX_DESTROY_TIMEOUT,
                destroy_ic(&conn, service, &ic_path),
            )
            .await;
            return;
        }
    };

    let stream_res = tokio::select! {
        biased;
        _ = &mut shutdown_rx => {
            let _ = tokio::time::timeout(
                FCITX_DESTROY_TIMEOUT,
                destroy_ic(&conn, service, &ic_path),
            )
            .await;
            return;
        }
        res = tokio::time::timeout(
            FCITX_CALL_TIMEOUT,
            MessageStream::for_match_rule(rule, &conn, Some(64)),
        ) => res,
    };
    let mut signals = match stream_res {
        Ok(Ok(s)) => s,
        _ => {
            let _ = tokio::time::timeout(
                FCITX_DESTROY_TIMEOUT,
                destroy_ic(&conn, service, &ic_path),
            )
            .await;
            return;
        }
    };

    connected.store(true, Ordering::Release);
    let _ = tx.send(FcitxImeEvent::Connected);

    let mut remote_alive = true;
    loop {
        tokio::select! {
            _ = &mut shutdown_rx => break,
            maybe_cmd = cmd_rx.recv() => {
                let Some(cmd) = maybe_cmd else {
                    break;
                };
                match handle_ime_command(&conn, service, &ic_path, cmd, &mut shutdown_rx).await {
                    CommandOutcome::Continue => {}
                    CommandOutcome::Disconnected => {
                        remote_alive = false;
                        break;
                    }
                    CommandOutcome::Shutdown => break,
                }
            }
            maybe_sig = signals.next() => {
                match maybe_sig {
                    Some(Ok(msg)) => dispatch_fcitx_signal(&msg, &tx),
                    _ => {
                        remote_alive = false;
                        break;
                    }
                }
            }
        }
    }

    connected.store(false, Ordering::Release);
    if !remote_alive {
        let _ = tx.send(FcitxImeEvent::Disconnected);
    } else {
        let _ = tokio::time::timeout(FCITX_DESTROY_TIMEOUT, destroy_ic(&conn, service, &ic_path))
            .await;
    }
}

async fn destroy_ic(
    conn: &Connection,
    service: &str,
    ic_path: &OwnedObjectPath,
) -> zbus::Result<()> {
    conn.call_method(
        Some(service),
        ic_path.as_ref(),
        Some(FCITX_IC_IFACE),
        "DestroyIC",
        &(),
    )
    .await
    .map(|_| ())
}

async fn call_bounded(
    fut: impl std::future::Future<Output = zbus::Result<zbus::Message>>,
    timeout: Duration,
    shutdown_rx: &mut oneshot::Receiver<()>,
) -> Result<Option<zbus::Message>, CommandOutcome> {
    let timed = tokio::time::timeout(timeout, fut);
    tokio::select! {
        biased;
        _ = shutdown_rx => Err(CommandOutcome::Shutdown),
        res = timed => match res {
            Ok(Ok(msg)) => Ok(Some(msg)),
            Ok(Err(err)) if is_fatal_dbus_error(&err) => Err(CommandOutcome::Disconnected),
            Ok(Err(_)) | Err(_) => Ok(None),
        },
    }
}

async fn handle_ime_command(
    conn: &Connection,
    service: &str,
    ic_path: &OwnedObjectPath,
    cmd: ImeCommand,
    shutdown_rx: &mut oneshot::Receiver<()>,
) -> CommandOutcome {
    let p = ic_path.as_ref();
    let res = match cmd {
        ImeCommand::FocusIn => {
            call_bounded(
                conn.call_method(Some(service), p, Some(FCITX_IC_IFACE), "FocusIn", &()),
                FCITX_CALL_TIMEOUT,
                shutdown_rx,
            )
            .await
        }
        ImeCommand::FocusOut => {
            call_bounded(
                conn.call_method(Some(service), p, Some(FCITX_IC_IFACE), "FocusOut", &()),
                FCITX_CALL_TIMEOUT,
                shutdown_rx,
            )
            .await
        }
        ImeCommand::Reset => {
            call_bounded(
                conn.call_method(Some(service), p, Some(FCITX_IC_IFACE), "Reset", &()),
                FCITX_CALL_TIMEOUT,
                shutdown_rx,
            )
            .await
        }
        ImeCommand::SetCapability(caps) => {
            call_bounded(
                conn.call_method(
                    Some(service),
                    p,
                    Some(FCITX_IC_IFACE),
                    "SetCapability",
                    &(caps,),
                ),
                FCITX_CALL_TIMEOUT,
                shutdown_rx,
            )
            .await
        }
        ImeCommand::SetCursorRect { x, y, w, h } => {
            call_bounded(
                conn.call_method(
                    Some(service),
                    p,
                    Some(FCITX_IC_IFACE),
                    "SetCursorRect",
                    &(x, y, w, h),
                ),
                FCITX_CALL_TIMEOUT,
                shutdown_rx,
            )
            .await
        }
        ImeCommand::SetSurroundingText {
            text,
            cursor_chars,
            anchor_chars,
        } => {
            call_bounded(
                conn.call_method(
                    Some(service),
                    p,
                    Some(FCITX_IC_IFACE),
                    "SetSurroundingText",
                    &(text, cursor_chars, anchor_chars),
                ),
                FCITX_CALL_TIMEOUT,
                shutdown_rx,
            )
            .await
        }
        ImeCommand::ProcessKeyEvent {
            keysym,
            keycode,
            state,
            is_release,
            time,
            reply,
        } => {
            let call_res = call_bounded(
                conn.call_method(
                    Some(service),
                    p,
                    Some(FCITX_IC_IFACE),
                    "ProcessKeyEvent",
                    &(keysym, keycode, state, is_release, time),
                ),
                FCITX_KEY_TIMEOUT,
                shutdown_rx,
            )
            .await;
            match call_res {
                Ok(Some(msg)) => {
                    let consumed = msg.body().deserialize::<bool>().unwrap_or(false);
                    let _ = reply.send(consumed);
                    Ok(None)
                }
                Ok(None) => {
                    let _ = reply.send(false);
                    Ok(None)
                }
                Err(outcome) => {
                    let _ = reply.send(false);
                    Err(outcome)
                }
            }
        }
    };
    match res {
        Ok(_) => CommandOutcome::Continue,
        Err(outcome) => outcome,
    }
}

fn dispatch_fcitx_signal(msg: &zbus::Message, tx: &calloop::channel::Sender<FcitxImeEvent>) {
    let header = msg.header();
    let Some(member) = header.member() else {
        return;
    };
    match member.as_str() {
        "CommitString" => {
            if let Ok(text) = msg.body().deserialize::<String>()
                && !text.is_empty()
            {
                let _ = tx.send(FcitxImeEvent::Commit(text));
            }
        }
        "UpdateFormattedPreedit" => {
            if let Ok((segments, cursor_pos)) =
                msg.body().deserialize::<(Vec<(String, i32)>, i32)>()
            {
                let (text, cursor_byte) = flatten_formatted_preedit(&segments, cursor_pos);
                let _ = tx.send(FcitxImeEvent::Preedit { text, cursor_byte });
            }
        }
        "DeleteSurroundingText" => {
            if let Ok((offset_chars, nchar)) = msg.body().deserialize::<(i32, u32)>() {
                let _ = tx.send(FcitxImeEvent::DeleteSurrounding {
                    offset_chars,
                    nchar,
                });
            }
        }
        "ForwardKey" => {
            if let Ok((keysym, state, is_release)) = msg.body().deserialize::<(u32, u32, bool)>() {
                let _ = tx.send(FcitxImeEvent::ForwardKey {
                    keysym,
                    state,
                    is_release,
                });
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "ime_tests.rs"]
mod tests;
