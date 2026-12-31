//! XDG Desktop Portal `org.freedesktop.portal.Settings` `color-scheme` probe
//! and live change watcher, aligned with `zakochan.h` (`PreferDark => true`,
//! `PreferLight | NoPreference => false`).
//!
//! All portal calls bind an explicit private `zbus::Connection` instead of
//! `Settings::new()` so `ashpd`'s process-global `SESSION` `OnceLock` is never
//! initialized or poisoned by a temporary runtime.

use std::thread::{self, JoinHandle};
use std::time::Duration;

use ashpd::desktop::settings::{ColorScheme, Settings};
use ashpd::zbus;
use futures_util::StreamExt;
use tokio::sync::oneshot;

/// Bounded timeout for synchronous startup probing so `zako_app_create` never
/// stalls when `xdg-desktop-portal` is absent or slow.
pub const PORTAL_PROBE_TIMEOUT: Duration = Duration::from_millis(150);

/// Map an XDG Desktop Portal [`ColorScheme`] to `zakochan`'s `is_dark` boolean.
///
/// Strictly aligns with `zakochan.h`:
/// - `PreferDark` -> `true` (`1`)
/// - `PreferLight` / `NoPreference` -> `false` (`0`)
#[inline]
pub const fn map_color_scheme_is_dark(scheme: ColorScheme) -> bool {
    matches!(scheme, ColorScheme::PreferDark)
}

/// Probe `org.freedesktop.appearance / color-scheme` with a bounded 150ms
/// timeout on an isolated `zbus::Connection`, falling back to `false` on
/// timeout or error.
#[allow(dead_code)]
pub fn probe_initial_dark() -> bool {
    probe_portal_dark_bounded(PORTAL_PROBE_TIMEOUT)
}

#[allow(dead_code)]
fn probe_portal_dark_bounded(timeout: Duration) -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    rt.block_on(async move {
        let probe = async {
            let conn = zbus::Connection::session().await?;
            let settings = Settings::with_connection(conn).await?;
            settings.color_scheme().await
        };
        match tokio::time::timeout(timeout, probe).await {
            Ok(Ok(scheme)) => map_color_scheme_is_dark(scheme),
            Ok(Err(_)) | Err(_) => false,
        }
    })
}

/// Owned handle to the `zako-portal-theme` background watcher thread.
///
/// Calling [`Self::shutdown`] (or dropping the handle) signals the tokio loop
/// via a oneshot channel and joins the thread so no background code can outlive
/// `zako_app_destroy` or a subsequent `dlclose`.
pub struct ThemeWatcherHandle {
    shutdown_tx: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl ThemeWatcherHandle {
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ThemeWatcherHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Spawn a managed background thread streaming live `color-scheme` changes
/// into the `calloop` main loop via `tx`. Terminates promptly on [`ThemeWatcherHandle::shutdown`].
pub fn spawn_theme_watcher(tx: calloop::channel::Sender<bool>) -> ThemeWatcherHandle {
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let thread = thread::Builder::new()
        .name("zako-portal-theme".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(async move {
                let _ = run_watcher(tx, shutdown_rx).await;
            });
        })
        .ok();
    ThemeWatcherHandle {
        shutdown_tx: thread.as_ref().map(|_| shutdown_tx),
        thread,
    }
}

async fn run_watcher(
    tx: calloop::channel::Sender<bool>,
    mut shutdown_rx: oneshot::Receiver<()>,
) -> ashpd::Result<()> {
    let conn = tokio::select! {
        biased;
        _ = &mut shutdown_rx => return Ok(()),
        res = zbus::Connection::session() => res?,
    };
    let settings = tokio::select! {
        biased;
        _ = &mut shutdown_rx => return Ok(()),
        res = Settings::with_connection(conn) => res?,
    };

    let mut last_sent = None;
    let initial = tokio::select! {
        biased;
        _ = &mut shutdown_rx => return Ok(()),
        res = settings.color_scheme() => res,
    };
    if let Ok(scheme) = initial {
        let dark = map_color_scheme_is_dark(scheme);
        if tx.send(dark).is_err() {
            return Ok(());
        }
        last_sent = Some(dark);
    }

    let mut stream = tokio::select! {
        biased;
        _ = &mut shutdown_rx => return Ok(()),
        res = settings.receive_color_scheme_changed() => res?,
    };
    loop {
        let scheme = tokio::select! {
            biased;
            _ = &mut shutdown_rx => break,
            next = stream.next() => match next {
                Some(s) => s,
                None => break,
            },
        };
        let dark = map_color_scheme_is_dark(scheme);
        if last_sent == Some(dark) {
            continue;
        }
        if tx.send(dark).is_err() {
            break;
        }
        last_sent = Some(dark);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn color_scheme_maps_strictly_to_zakochan_dark_contract() {
        assert!(map_color_scheme_is_dark(ColorScheme::PreferDark));
        assert!(!map_color_scheme_is_dark(ColorScheme::PreferLight));
        assert!(!map_color_scheme_is_dark(ColorScheme::NoPreference));
    }

    #[test]
    fn theme_watcher_shutdown_exits_and_joins_promptly() {
        let (tx, _rx) = calloop::channel::channel::<bool>();
        let mut handle = spawn_theme_watcher(tx);
        let started = Instant::now();
        handle.shutdown();
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "theme watcher shutdown took {:?}",
            started.elapsed()
        );
        // Second shutdown is an idempotent no-op.
        handle.shutdown();
    }
}
