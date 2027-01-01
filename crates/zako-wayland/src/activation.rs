//! Asynchronous `xdg_activation_v1` token requests with bounded 120ms timeout,
//! explicit `xdg_activation_token_v1` lifecycle cleanup, and strict
//! single-delivery deduplication.
//!
//! Callers (such as application launchers) should invoke
//! [`WaylandState::request_activation_token`] **while the window is still
//! mapped and focused**, wait for [`AppEvent::ActivationToken`], and only then
//! hide the launcher window and spawn the target process with
//! `XDG_ACTIVATION_TOKEN`.

use std::collections::HashMap;
use std::time::Duration;

use calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{
    self, XdgActivationTokenV1,
};

use crate::{AppEvent, PendingEvent, WaylandError, state::WaylandState};

/// Hard upper bound to wait for a compositor `xdg_activation_token_v1::done`
/// reply before emitting a fallback `token: None` event.
pub const ACTIVATION_TOKEN_TIMEOUT: Duration = Duration::from_millis(120);

/// Maximum number of concurrent in-flight `xdg_activation_token_v1` requests.
pub const MAX_PENDING_ACTIVATION_REQUESTS: usize = 64;

/// Tracked in-flight `xdg_activation_token_v1` request combining its calloop
/// timeout token and protocol proxy so both are always cleaned up on reply,
/// timeout, or runtime drop.
pub struct PendingActivation {
    pub timer: RegistrationToken,
    pub token_proxy: Option<XdgActivationTokenV1>,
}

/// Validate an optional `app_id` before sending it across Wayland wire strings.
pub(crate) fn validate_activation_app_id(app_id: Option<&str>) -> Result<(), WaylandError> {
    if app_id.is_some_and(|s| s.contains('\0')) {
        return Err(WaylandError::InvalidArg(
            "app_id must not contain NUL bytes".into(),
        ));
    }
    Ok(())
}

/// Pure deduplication helper guaranteeing each `request_id` emits at most one
/// [`AppEvent::ActivationToken`] regardless of whether the compositor reply or
/// the 120ms fallback timer wins the race.
pub(crate) fn complete_activation_request<T>(
    pending: &mut HashMap<u64, T>,
    request_id: u64,
    token: Option<String>,
) -> Option<(T, PendingEvent)> {
    let entry = pending.remove(&request_id)?;
    let normalized = token.filter(|t| !t.is_empty());
    Some((
        entry,
        PendingEvent::App(AppEvent::ActivationToken {
            request_id,
            token: normalized,
        }),
    ))
}

impl WaylandState {
    fn alloc_activation_request_id(&mut self) -> u64 {
        let id = self.next_activation_request_id.max(1);
        let next = id.wrapping_add(1);
        self.next_activation_request_id = if next == 0 { 1 } else { next };
        id
    }

    /// Arm a fallback timer for `request_id` and track its [`PendingActivation`]
    /// for cancellation and `xdg_activation_token_v1.destroy()` cleanup.
    pub(crate) fn arm_activation_timeout(
        &mut self,
        request_id: u64,
        timeout: Duration,
        token_proxy: Option<XdgActivationTokenV1>,
    ) -> Result<RegistrationToken, ()> {
        let timer = Timer::from_duration(timeout);
        let reg = self
            .loop_handle
            .insert_source(timer, move |_, _, state| {
                if let Some((entry, ev)) = complete_activation_request(
                    &mut state.pending_activation_requests,
                    request_id,
                    None,
                ) {
                    if let Some(proxy) = entry.token_proxy {
                        proxy.destroy();
                        let _ = state.conn.flush();
                    }
                    state.push_event(ev);
                }
                TimeoutAction::Drop
            })
            .map_err(|_| ())?;
        self.pending_activation_requests.insert(
            request_id,
            PendingActivation {
                timer: reg,
                token_proxy,
            },
        );
        Ok(reg)
    }

    /// Cancel all pending activation timers and destroy any live
    /// `xdg_activation_token_v1` proxies during runtime teardown.
    pub fn cleanup_pending_activation_requests(&mut self) {
        let pending: Vec<PendingActivation> = self
            .pending_activation_requests
            .drain()
            .map(|(_, entry)| entry)
            .collect();
        for entry in pending {
            self.loop_handle.remove(entry.timer);
            if let Some(proxy) = entry.token_proxy {
                proxy.destroy();
            }
        }
    }

    /// Request a fresh `xdg_activation_v1` startup token associated with
    /// `window_id` and optional target `app_id`.
    ///
    /// Callers (such as launchers) should request the token **before** hiding
    /// the window, wait for [`AppEvent::ActivationToken`] with the returned
    /// `request_id`, and then hide the window and launch the child process.
    ///
    /// Returns [`WaylandError::InvalidArg`] if `app_id` contains embedded NUL
    /// bytes, [`WaylandError::NotFound`] if `window_id` does not exist, or
    /// [`WaylandError::AlreadyRunning`] if `MAX_PENDING_ACTIVATION_REQUESTS`
    /// requests are already in flight. When the compositor lacks
    /// `xdg_activation_v1` or the window is not currently mapped (has no
    /// `wl_surface`), this succeeds and immediately queues
    /// `AppEvent::ActivationToken { request_id, token: None }` so callers never
    /// stall.
    pub fn request_activation_token(
        &mut self,
        window_id: u64,
        app_id: Option<&str>,
    ) -> Result<u64, WaylandError> {
        validate_activation_app_id(app_id)?;
        let Some(win) = self.windows.get(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        if self.pending_activation_requests.len() >= MAX_PENDING_ACTIVATION_REQUESTS {
            return Err(WaylandError::AlreadyRunning(
                "too many pending activation token requests".into(),
            ));
        }
        let surface = win.wl_surface().cloned();
        let request_id = self.alloc_activation_request_id();

        let activation = self.activation_state.as_ref().and_then(|g| g.get().ok()).cloned();
        let (Some(xdg_activation), Some(surface)) = (activation, surface) else {
            self.push_event(PendingEvent::App(AppEvent::ActivationToken {
                request_id,
                token: None,
            }));
            return Ok(request_id);
        };

        if self
            .arm_activation_timeout(request_id, ACTIVATION_TOKEN_TIMEOUT, None)
            .is_err()
        {
            self.push_event(PendingEvent::App(AppEvent::ActivationToken {
                request_id,
                token: None,
            }));
            return Ok(request_id);
        }

        let token_proxy = xdg_activation.get_activation_token(&self.qh, request_id);
        if let Some(id) = app_id.filter(|s| !s.is_empty()) {
            token_proxy.set_app_id(id.to_owned());
        }
        if let Some((seat, serial)) = self
            .last_activation_serial
            .as_ref()
            .filter(|(s, _)| s.is_alive())
        {
            token_proxy.set_serial(*serial, seat);
        }
        if surface.is_alive() {
            token_proxy.set_surface(&surface);
        }
        token_proxy.commit();
        if let Some(entry) = self.pending_activation_requests.get_mut(&request_id) {
            entry.token_proxy = Some(token_proxy);
        } else {
            token_proxy.destroy();
        }
        let _ = self.conn.flush();
        Ok(request_id)
    }
}

impl Dispatch<XdgActivationTokenV1, u64> for WaylandState {
    fn event(
        state: &mut Self,
        _proxy: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        request_id: &u64,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event
            && let Some((entry, ev)) = complete_activation_request(
                &mut state.pending_activation_requests,
                *request_id,
                Some(token),
            )
        {
            state.loop_handle.remove(entry.timer);
            if let Some(proxy) = entry.token_proxy {
                proxy.destroy();
                let _ = state.conn.flush();
            }
            state.push_event(ev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    use calloop::EventLoop;
    use zako_core::{Rect, Size};

    use crate::{RuntimeConfig, WaylandRuntime, WindowCreateParams, win_flags};

    #[test]
    fn validate_activation_app_id_rejects_nul_bytes() {
        assert!(validate_activation_app_id(None).is_ok());
        assert!(validate_activation_app_id(Some("")).is_ok());
        assert!(validate_activation_app_id(Some("org.example.launcher")).is_ok());
        assert!(matches!(
            validate_activation_app_id(Some("org.example\0bad")),
            Err(WaylandError::InvalidArg(_))
        ));
    }

    #[test]
    fn complete_activation_request_deduplicates_token_and_timeout() {
        let mut pending = HashMap::new();
        pending.insert(1u64, "timer-1");
        pending.insert(2u64, "timer-2");
        pending.insert(3u64, "timer-3");

        // Case 1: compositor token wins before timer -> timer is returned for removal,
        // and a subsequent timeout for the same request_id is ignored.
        let (tok1, ev1) = complete_activation_request(&mut pending, 1, Some("kwin-tok".into()))
            .expect("first completion must succeed");
        assert_eq!(tok1, "timer-1");
        assert_eq!(
            ev1,
            PendingEvent::App(AppEvent::ActivationToken {
                request_id: 1,
                token: Some("kwin-tok".into()),
            })
        );
        assert!(complete_activation_request(&mut pending, 1, None).is_none());

        // Case 2: timeout wins before late compositor reply -> late reply is ignored.
        let (tok2, ev2) = complete_activation_request(&mut pending, 2, None)
            .expect("timeout completion must succeed");
        assert_eq!(tok2, "timer-2");
        assert_eq!(
            ev2,
            PendingEvent::App(AppEvent::ActivationToken {
                request_id: 2,
                token: None,
            })
        );
        assert!(
            complete_activation_request(&mut pending, 2, Some("late-tok".into())).is_none()
        );

        // Case 3: empty string from compositor normalizes to None.
        let (tok3, ev3) = complete_activation_request(&mut pending, 3, Some(String::new()))
            .expect("empty token still completes once");
        assert_eq!(tok3, "timer-3");
        assert_eq!(
            ev3,
            PendingEvent::App(AppEvent::ActivationToken {
                request_id: 3,
                token: None,
            })
        );
        assert!(pending.is_empty());
        assert!(complete_activation_request(&mut pending, 999, None).is_none());
    }

    #[test]
    fn calloop_timer_cancellation_and_timeout_fallback_are_single_shot() {
        struct LoopState {
            pending: HashMap<u64, RegistrationToken>,
            events: Vec<PendingEvent>,
        }

        let mut event_loop: EventLoop<'static, LoopState> =
            EventLoop::try_new().expect("calloop init");
        let handle = event_loop.handle();
        let mut state = LoopState {
            pending: HashMap::new(),
            events: Vec::new(),
        };

        // Request 10: cancelled early before timeout fires.
        let reg10 = handle
            .insert_source(
                Timer::from_duration(Duration::from_millis(25)),
                |_, _, st: &mut LoopState| {
                    if let Some((_, ev)) = complete_activation_request(&mut st.pending, 10, None) {
                        st.events.push(ev);
                    }
                    TimeoutAction::Drop
                },
            )
            .unwrap();
        state.pending.insert(10, reg10);

        // Request 11: allowed to time out.
        let reg11 = handle
            .insert_source(
                Timer::from_duration(Duration::from_millis(25)),
                |_, _, st: &mut LoopState| {
                    if let Some((_, ev)) = complete_activation_request(&mut st.pending, 11, None) {
                        st.events.push(ev);
                    }
                    TimeoutAction::Drop
                },
            )
            .unwrap();
        state.pending.insert(11, reg11);

        // Simulate compositor replying immediately for request 10 and cancelling its timer.
        let (cancelled_reg, ev10) =
            complete_activation_request(&mut state.pending, 10, Some("early-token".into())).unwrap();
        handle.remove(cancelled_reg);
        state.events.push(ev10);

        let deadline = Instant::now() + Duration::from_millis(80);
        while Instant::now() < deadline {
            event_loop
                .dispatch(Some(Duration::from_millis(10)), &mut state)
                .unwrap();
        }

        assert_eq!(state.events.len(), 2);
        assert_eq!(
            state.events[0],
            PendingEvent::App(AppEvent::ActivationToken {
                request_id: 10,
                token: Some("early-token".into()),
            })
        );
        assert_eq!(
            state.events[1],
            PendingEvent::App(AppEvent::ActivationToken {
                request_id: 11,
                token: None,
            })
        );
        assert!(state.pending.is_empty());
    }

    #[test]
    fn live_wayland_request_activation_token_and_timeout_fallback() {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return;
        }

        let (mut rt, _ctrl) = WaylandRuntime::new(RuntimeConfig {
            name: "zako-activation-test".into(),
            app_id: "com.sheyiyuan.zakochan.activationtest".into(),
            flags: 0,
        })
        .expect("WaylandRuntime::new failed on live WAYLAND_DISPLAY");

        // 1. Embedded NUL in app_id returns InvalidArg before touching state.
        assert!(matches!(
            rt.request_activation_token(1, Some("org.example\0bad")),
            Err(WaylandError::InvalidArg(_))
        ));
        assert!(rt.state.pending_activation_requests.is_empty());

        // 2. Unknown window returns NotFound.
        assert!(matches!(
            rt.request_activation_token(999_999, Some("org.example.none")),
            Err(WaylandError::NotFound)
        ));

        // 3. Unmapped window immediately queues token: None without stalling.
        let win = rt
            .create_window(WindowCreateParams {
                flags: win_flags::RESIZABLE | win_flags::FOCUSABLE | win_flags::CLOSABLE,
                title: "Activation Token Test".into(),
                app_id: "com.sheyiyuan.zakochan.activationtest".into(),
                bounds: Rect::new(0, 0, 240, 140),
                min_size: Size::default(),
                max_size: Size::default(),
                ..WindowCreateParams::default()
            })
            .expect("create_window failed");
        assert!(matches!(
            rt.request_activation_token(win, Some("bad\0id")),
            Err(WaylandError::InvalidArg(_))
        ));
        let unmapped_req = rt
            .request_activation_token(win, Some("org.example.unmapped"))
            .expect("unmapped request_activation_token should succeed");
        assert!(unmapped_req >= 1);
        let mut unmapped_ev = None;
        while let Some(ev) = rt.pop_pending_event() {
            if let PendingEvent::App(AppEvent::ActivationToken { request_id, token }) = ev {
                unmapped_ev = Some((request_id, token));
            }
        }
        assert_eq!(unmapped_ev, Some((unmapped_req, None)));

        // 4. Map window on live Wayland compositor and request an xdg_activation_v1 token.
        rt.show_window(win, false).expect("show_window failed");
        let configure_deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < configure_deadline {
            rt.dispatch_once(Some(Duration::from_millis(16))).unwrap();
            if rt
                .state
                .windows
                .get(&win)
                .is_some_and(|w| w.surface.configured)
            {
                break;
            }
        }
        while rt.pop_pending_event().is_some() {}

        let live_req = rt
            .request_activation_token(win, Some("org.example.launched"))
            .expect("mapped request_activation_token failed");
        assert!(live_req > unmapped_req);

        let mut received: Vec<(u64, Option<String>)> = Vec::new();
        let token_deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < token_deadline && received.is_empty() {
            rt.dispatch_once(Some(Duration::from_millis(16))).unwrap();
            while let Some(ev) = rt.pop_pending_event() {
                if let PendingEvent::App(AppEvent::ActivationToken { request_id, token }) = ev {
                    received.push((request_id, token));
                }
            }
        }
        assert_eq!(
            received.len(),
            1,
            "expected exactly one ActivationToken event for request {live_req}"
        );
        assert_eq!(received[0].0, live_req);
        if rt.has_activation() {
            if let Some(token) = received[0].1.as_deref() {
                assert!(!token.is_empty());
                eprintln!(
                    "[zako-wayland] live xdg_activation_v1 token received: request_id={live_req}, token={token}"
                );
            }
        } else {
            assert_eq!(received[0].1, None);
        }
        assert!(
            rt.state.pending_activation_requests.is_empty(),
            "pending map must be empty and proxy/timer cleaned up after completion"
        );

        // Pump past the 120ms timeout window to verify zero duplicate events.
        let post_deadline = Instant::now() + Duration::from_millis(160);
        while Instant::now() < post_deadline {
            rt.dispatch_once(Some(Duration::from_millis(20))).unwrap();
            while let Some(ev) = rt.pop_pending_event() {
                if let PendingEvent::App(AppEvent::ActivationToken { request_id, .. }) = ev {
                    panic!("duplicate ActivationToken event emitted for request {request_id}");
                }
            }
        }

        // 5. Verify live 120ms timeout fallback when compositor never answers a pending request.
        let timeout_req = rt.state.alloc_activation_request_id();
        rt.state
            .arm_activation_timeout(timeout_req, ACTIVATION_TOKEN_TIMEOUT, None)
            .expect("arm_activation_timeout failed");
        let started = Instant::now();
        let mut timeout_events: Vec<(u64, Option<String>)> = Vec::new();
        let fallback_deadline = started + Duration::from_millis(350);
        while Instant::now() < fallback_deadline && timeout_events.is_empty() {
            rt.dispatch_once(Some(Duration::from_millis(16))).unwrap();
            while let Some(ev) = rt.pop_pending_event() {
                if let PendingEvent::App(AppEvent::ActivationToken { request_id, token }) = ev {
                    timeout_events.push((request_id, token));
                }
            }
        }
        assert_eq!(timeout_events, vec![(timeout_req, None)]);
        assert!(
            started.elapsed() >= Duration::from_millis(100),
            "fallback timer fired too early: {:?}",
            started.elapsed()
        );
        assert!(rt.state.pending_activation_requests.is_empty());

        // 6. Verify MAX_PENDING_ACTIVATION_REQUESTS cap rejects overflow cleanly.
        for _ in 0..MAX_PENDING_ACTIVATION_REQUESTS {
            let id = rt.state.alloc_activation_request_id();
            rt.state
                .arm_activation_timeout(id, Duration::from_secs(30), None)
                .unwrap();
        }
        assert!(matches!(
            rt.request_activation_token(win, Some("org.example.overflow")),
            Err(WaylandError::AlreadyRunning(_))
        ));
        rt.state.cleanup_pending_activation_requests();
        assert!(rt.state.pending_activation_requests.is_empty());

        let _ = rt.destroy_window(win);
    }
}
