//! XDG Desktop Portal integration (`FileChooser`, `OpenURI`, `Notification`,
//! `Settings`) running on a dedicated managed Tokio worker thread with an
//! explicit private `zbus::Connection`.
//!
//! Because every `ashpd` request passes `.connection(Some(conn))` or
//! `::with_connection(conn)`, `ashpd`'s process-global `SESSION` `OnceLock` is
//! never initialized or poisoned across runtime lifecycles, and the main thread
//! never enters a nested Tokio `block_on`.

use std::fs::{File, OpenOptions};
use std::os::fd::AsFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ashpd::{
    ActivationToken, Error as AshpdError, Uri,
    desktop::{
        ResponseError,
        file_chooser::{FileFilter, OpenFileRequest as FcOpenFileRequest, SaveFileRequest},
        notification::{Notification, NotificationProxy},
        open_uri::{OpenDirectoryRequest, OpenFileRequest as OpenUriFileRequest},
        settings::Settings,
    },
    zbus,
};
use tokio::sync::{mpsc as tokio_mpsc, oneshot};
use zako_core::clipboard::file_uri_to_path;

use crate::{FileDialogParams, NotificationParams, WaylandError, theme::map_color_scheme_is_dark};

/// Bounded timeout for non-interactive portal calls (`OpenURI`, `Notification`).
const PORTAL_ACTION_TIMEOUT: Duration = Duration::from_secs(5);

/// Validated target for `org.freedesktop.portal.OpenURI`.
#[derive(Debug, Clone)]
pub enum ParsedOpenUri {
    LocalPath(PathBuf),
    RemoteUri(Uri),
}

/// Validate and classify an `open_uri` target before consuming any staged
/// activation token or dispatching to the background portal worker.
pub fn validate_and_parse_open_uri(uri_str: &str) -> Result<ParsedOpenUri, WaylandError> {
    let trimmed = uri_str.trim();
    if trimmed.is_empty() {
        return Err(WaylandError::InvalidArg("uri must not be empty".into()));
    }
    if trimmed.starts_with('/') {
        return Ok(ParsedOpenUri::LocalPath(PathBuf::from(trimmed)));
    }
    if let Some(path) = file_uri_to_path(trimmed) {
        return Ok(ParsedOpenUri::LocalPath(path));
    }
    let has_valid_scheme = trimmed.split_once(':').is_some_and(|(scheme, rest)| {
        !scheme.is_empty()
            && !rest.is_empty()
            && scheme.as_bytes()[0].is_ascii_alphabetic()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
            && !trimmed
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    });
    if !has_valid_scheme {
        return Err(WaylandError::InvalidArg(format!("invalid uri: {trimmed}")));
    }
    let uri = Uri::parse(trimmed)
        .map_err(|err| WaylandError::InvalidArg(format!("invalid uri: {err}")))?;
    Ok(ParsedOpenUri::RemoteUri(uri))
}

/// Open a local file or directory safely without blocking on named pipes (FIFOs)
/// or special devices. Returns `(File, is_dir)`.
pub fn open_local_path_nonblocking(path: &Path) -> Result<(File, bool), WaylandError> {
    let meta = std::fs::metadata(path)
        .map_err(|err| WaylandError::Backend(format!("stat failed: {err}")))?;
    let ft = meta.file_type();
    if ft.is_fifo() || (!meta.is_file() && !meta.is_dir()) {
        return Err(WaylandError::InvalidArg(
            "cannot open FIFO or special file via portal".into(),
        ));
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|err| WaylandError::Backend(format!("open failed: {err}")))?;
    let fmeta = file
        .metadata()
        .map_err(|err| WaylandError::Backend(format!("fstat failed: {err}")))?;
    let fft = fmeta.file_type();
    if fft.is_fifo() || (!fmeta.is_file() && !fmeta.is_dir()) {
        return Err(WaylandError::InvalidArg(
            "cannot open FIFO or special file via portal".into(),
        ));
    }
    Ok((file, fmeta.is_dir()))
}

/// Parse a newline-delimited filter specification string into `ashpd` [`FileFilter`]s.
///
/// Format per non-empty line:
/// - `Label|pattern1;pattern2` (patterns containing `/` — including wildcard MIME
///   patterns such as `image/*` or `text/*` — are treated as MIME filters; all
///   other patterns are treated as shell globs).
/// - `pattern` (uses the pattern itself as the filter label).
pub fn parse_file_filters(spec: &str) -> Vec<FileFilter> {
    let mut out = Vec::new();
    for raw_line in spec.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let (label, raw_patterns) = match line.split_once('|') {
            Some((lbl, pats)) => (lbl.trim(), pats.trim()),
            None => (line, line),
        };
        if label.is_empty() || raw_patterns.is_empty() {
            continue;
        }
        let mut filter = FileFilter::new(label);
        let mut added = false;
        for pat in raw_patterns.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            if pat.contains('/') {
                filter = filter.mimetype(pat);
            } else {
                filter = filter.glob(pat);
            }
            added = true;
        }
        if added {
            out.push(filter);
        }
    }
    out
}

fn format_selected_uris(uris: &[Uri]) -> String {
    uris.iter()
        .map(|u| {
            file_uri_to_path(u.as_str())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| u.as_str().to_owned())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn map_ashpd_err(context: &str, err: AshpdError) -> WaylandError {
    WaylandError::Backend(format!("{context}: {err}"))
}

enum PortalJob {
    ProbeInitialDark {
        timeout: Duration,
        reply: mpsc::SyncSender<bool>,
    },
    OpenFiles {
        params: FileDialogParams,
        reply: mpsc::SyncSender<Result<String, WaylandError>>,
    },
    SaveFile {
        params: FileDialogParams,
        reply: mpsc::SyncSender<Result<String, WaylandError>>,
    },
    OpenUri {
        target: ParsedOpenUri,
        token: Option<String>,
        reply: mpsc::SyncSender<Result<(), WaylandError>>,
    },
    ShowNotification {
        params: NotificationParams,
        reply: mpsc::SyncSender<Result<(), WaylandError>>,
    },
    RemoveNotification {
        id: String,
        reply: mpsc::SyncSender<Result<(), WaylandError>>,
    },
}

/// Managed single-thread Tokio portal executor bound to a [`crate::WaylandRuntime`]'s
/// lifetime. Shuts down and joins its worker thread cleanly on [`Self::shutdown`]
/// / [`Drop`] (zero thread leaks on `dlclose`).
pub struct PortalWorker {
    tx: Mutex<Option<tokio_mpsc::UnboundedSender<PortalJob>>>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PortalWorker {
    pub fn spawn() -> Self {
        let (tx, rx) = tokio_mpsc::unbounded_channel::<PortalJob>();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let handle = thread::Builder::new()
            .name("zako-portal".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(run_portal_worker(rx, shutdown_rx));
            })
            .ok();
        Self {
            tx: Mutex::new(handle.as_ref().map(|_| tx)),
            shutdown_tx: Mutex::new(handle.as_ref().map(|_| shutdown_tx)),
            thread: Mutex::new(handle),
        }
    }

    fn send_job(&self, job: PortalJob) -> Result<(), WaylandError> {
        let guard = self
            .tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(tx) = guard.as_ref() else {
            return Err(WaylandError::Backend("portal worker is shut down".into()));
        };
        tx.send(job)
            .map_err(|_| WaylandError::Backend("portal worker channel closed".into()))
    }

    /// Probe initial `color-scheme` dark preference using the worker's own
    /// private `zbus::Connection` within `timeout`.
    pub fn probe_initial_dark(&self, timeout: Duration) -> bool {
        let (reply, rx) = mpsc::sync_channel(1);
        if self
            .send_job(PortalJob::ProbeInitialDark { timeout, reply })
            .is_err()
        {
            return false;
        }
        rx.recv_timeout(timeout + Duration::from_millis(100))
            .unwrap_or(false)
    }

    /// Start an interactive Open File / Directory dialog on the background
    /// portal worker and return a receiver for the main thread to wait on
    /// without holding `RefMut<WaylandRuntime>`.
    pub fn start_open_files(
        &self,
        params: FileDialogParams,
    ) -> Result<mpsc::Receiver<Result<String, WaylandError>>, WaylandError> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send_job(PortalJob::OpenFiles { params, reply })?;
        Ok(rx)
    }

    /// Start an interactive Save File dialog on the background portal worker.
    pub fn start_save_file(
        &self,
        params: FileDialogParams,
    ) -> Result<mpsc::Receiver<Result<String, WaylandError>>, WaylandError> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send_job(PortalJob::SaveFile { params, reply })?;
        Ok(rx)
    }

    /// Execute a validated `OpenURI` request on the background portal worker.
    pub fn open_uri(
        &self,
        target: ParsedOpenUri,
        token: Option<String>,
    ) -> Result<(), WaylandError> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send_job(PortalJob::OpenUri {
            target,
            token,
            reply,
        })?;
        rx.recv()
            .unwrap_or_else(|_| Err(WaylandError::Backend("portal worker exited".into())))
    }

    /// Show or replace a desktop notification via `org.freedesktop.portal.Notification`.
    pub fn show_notification(&self, params: NotificationParams) -> Result<(), WaylandError> {
        if params.id.is_empty() {
            return Err(WaylandError::InvalidArg(
                "notification id must not be empty".into(),
            ));
        }
        if params.title.is_empty() {
            return Err(WaylandError::InvalidArg(
                "notification title must not be empty".into(),
            ));
        }
        let (reply, rx) = mpsc::sync_channel(1);
        self.send_job(PortalJob::ShowNotification { params, reply })?;
        rx.recv()
            .unwrap_or_else(|_| Err(WaylandError::Backend("portal worker exited".into())))
    }

    /// Remove a previously shown desktop notification by id.
    pub fn remove_notification(&self, id: &str) -> Result<(), WaylandError> {
        if id.is_empty() {
            return Err(WaylandError::InvalidArg(
                "notification id must not be empty".into(),
            ));
        }
        let (reply, rx) = mpsc::sync_channel(1);
        self.send_job(PortalJob::RemoveNotification {
            id: id.to_owned(),
            reply,
        })?;
        rx.recv()
            .unwrap_or_else(|_| Err(WaylandError::Backend("portal worker exited".into())))
    }

    /// Signal the background Tokio runtime to exit and join the worker thread.
    pub fn shutdown(&self) {
        {
            let mut guard = self
                .tx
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

impl Drop for PortalWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn ensure_session_conn(
    cached: &mut Option<zbus::Connection>,
) -> Result<zbus::Connection, WaylandError> {
    if let Some(conn) = cached.as_ref() {
        return Ok(conn.clone());
    }
    let conn = zbus::Connection::session()
        .await
        .map_err(|err| WaylandError::Backend(format!("D-Bus session connect failed: {err}")))?;
    *cached = Some(conn.clone());
    Ok(conn)
}

fn maybe_invalidate_conn(cached: &mut Option<zbus::Connection>, err: &AshpdError) {
    if matches!(err, AshpdError::Zbus(_)) {
        *cached = None;
    }
}

async fn run_portal_worker(
    mut rx: tokio_mpsc::UnboundedReceiver<PortalJob>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    let mut cached_conn: Option<zbus::Connection> = None;

    loop {
        let job = tokio::select! {
            biased;
            _ = &mut shutdown_rx => break,
            next = rx.recv() => match next {
                Some(job) => job,
                None => break,
            },
        };

        match job {
            PortalJob::ProbeInitialDark { timeout, reply } => {
                let dark = tokio::select! {
                    biased;
                    _ = &mut shutdown_rx => break,
                    val = exec_probe_dark(&mut cached_conn, timeout) => val,
                };
                let _ = reply.send(dark);
            }
            PortalJob::OpenFiles { params, reply } => {
                let res = tokio::select! {
                    biased;
                    _ = &mut shutdown_rx => break,
                    val = exec_open_files(&mut cached_conn, params) => val,
                };
                let _ = reply.send(res);
            }
            PortalJob::SaveFile { params, reply } => {
                let res = tokio::select! {
                    biased;
                    _ = &mut shutdown_rx => break,
                    val = exec_save_file(&mut cached_conn, params) => val,
                };
                let _ = reply.send(res);
            }
            PortalJob::OpenUri {
                target,
                token,
                reply,
            } => {
                let res = tokio::select! {
                    biased;
                    _ = &mut shutdown_rx => break,
                    val = exec_open_uri(&mut cached_conn, target, token) => val,
                };
                let _ = reply.send(res);
            }
            PortalJob::ShowNotification { params, reply } => {
                let res = tokio::select! {
                    biased;
                    _ = &mut shutdown_rx => break,
                    val = exec_show_notification(&mut cached_conn, params) => val,
                };
                let _ = reply.send(res);
            }
            PortalJob::RemoveNotification { id, reply } => {
                let res = tokio::select! {
                    biased;
                    _ = &mut shutdown_rx => break,
                    val = exec_remove_notification(&mut cached_conn, id) => val,
                };
                let _ = reply.send(res);
            }
        }
    }
}

async fn exec_probe_dark(cached: &mut Option<zbus::Connection>, timeout: Duration) -> bool {
    let task = async {
        let conn = ensure_session_conn(cached).await?;
        let settings = Settings::with_connection(conn).await.map_err(|err| {
            maybe_invalidate_conn(cached, &err);
            map_ashpd_err("portal settings proxy failed", err)
        })?;
        let scheme = settings.color_scheme().await.map_err(|err| {
            maybe_invalidate_conn(cached, &err);
            map_ashpd_err("portal color_scheme failed", err)
        })?;
        Ok::<bool, WaylandError>(map_color_scheme_is_dark(scheme))
    };
    matches!(tokio::time::timeout(timeout, task).await, Ok(Ok(true)))
}

async fn exec_open_files(
    cached: &mut Option<zbus::Connection>,
    params: FileDialogParams,
) -> Result<String, WaylandError> {
    let conn = ensure_session_conn(cached).await?;
    let filters = parse_file_filters(&params.filters_spec);
    let mut req = FcOpenFileRequest::default()
        .connection(Some(conn))
        .modal(params.modal)
        .multiple(params.multiple)
        .directory(params.folders);
    if !params.title.is_empty() {
        req = req.title(params.title.as_str());
    }
    if !params.accept_label.is_empty() {
        req = req.accept_label(params.accept_label.as_str());
    }
    if !params.directory.is_empty() {
        req = req
            .current_folder(Path::new(&params.directory))
            .map_err(|err| map_ashpd_err("invalid directory path", err))?;
    }
    if !filters.is_empty() {
        req = req.filters(filters);
    }
    let response = req
        .send()
        .await
        .map_err(|err| {
            maybe_invalidate_conn(cached, &err);
            map_ashpd_err("portal open_file send failed", err)
        })?
        .response();
    match response {
        Ok(selected) => Ok(format_selected_uris(selected.uris())),
        Err(AshpdError::Response(ResponseError::Cancelled)) => Ok(String::new()),
        Err(err) => {
            maybe_invalidate_conn(cached, &err);
            Err(map_ashpd_err("portal open_file failed", err))
        }
    }
}

async fn exec_save_file(
    cached: &mut Option<zbus::Connection>,
    params: FileDialogParams,
) -> Result<String, WaylandError> {
    let conn = ensure_session_conn(cached).await?;
    let filters = parse_file_filters(&params.filters_spec);
    let mut req = SaveFileRequest::default()
        .connection(Some(conn))
        .modal(params.modal);
    if !params.title.is_empty() {
        req = req.title(params.title.as_str());
    }
    if !params.accept_label.is_empty() {
        req = req.accept_label(params.accept_label.as_str());
    }
    if !params.directory.is_empty() {
        req = req
            .current_folder(Path::new(&params.directory))
            .map_err(|err| map_ashpd_err("invalid directory path", err))?;
    }
    if !params.default_name.is_empty() {
        req = req.current_name(params.default_name.as_str());
    }
    if !filters.is_empty() {
        req = req.filters(filters);
    }
    let response = req
        .send()
        .await
        .map_err(|err| {
            maybe_invalidate_conn(cached, &err);
            map_ashpd_err("portal save_file send failed", err)
        })?
        .response();
    match response {
        Ok(selected) => Ok(format_selected_uris(selected.uris())),
        Err(AshpdError::Response(ResponseError::Cancelled)) => Ok(String::new()),
        Err(err) => {
            maybe_invalidate_conn(cached, &err);
            Err(map_ashpd_err("portal save_file failed", err))
        }
    }
}

async fn exec_open_uri(
    cached: &mut Option<zbus::Connection>,
    target: ParsedOpenUri,
    activation_token: Option<String>,
) -> Result<(), WaylandError> {
    let token = activation_token
        .filter(|t| !t.is_empty())
        .map(ActivationToken::from);
    let task = async {
        let conn = ensure_session_conn(cached).await?;
        match target {
            ParsedOpenUri::LocalPath(path) => {
                let (file, is_dir) =
                    tokio::task::spawn_blocking(move || open_local_path_nonblocking(&path))
                        .await
                        .map_err(|err| {
                            WaylandError::Backend(format!("open task panicked: {err}"))
                        })??;
                if is_dir {
                    OpenDirectoryRequest::default()
                        .connection(Some(conn))
                        .activation_token(token)
                        .send(&file.as_fd())
                        .await
                        .map_err(|err| {
                            maybe_invalidate_conn(cached, &err);
                            map_ashpd_err("portal open_directory failed", err)
                        })?;
                } else {
                    OpenUriFileRequest::default()
                        .connection(Some(conn))
                        .activation_token(token)
                        .send_file(&file.as_fd())
                        .await
                        .map_err(|err| {
                            maybe_invalidate_conn(cached, &err);
                            map_ashpd_err("portal open_file failed", err)
                        })?;
                }
                Ok(())
            }
            ParsedOpenUri::RemoteUri(uri) => {
                OpenUriFileRequest::default()
                    .connection(Some(conn))
                    .activation_token(token)
                    .send_uri(&uri)
                    .await
                    .map_err(|err| {
                        maybe_invalidate_conn(cached, &err);
                        map_ashpd_err("portal open_uri failed", err)
                    })?;
                Ok(())
            }
        }
    };
    match tokio::time::timeout(PORTAL_ACTION_TIMEOUT, task).await {
        Ok(res) => res,
        Err(_) => Err(WaylandError::Backend("portal open_uri timed out".into())),
    }
}

async fn exec_show_notification(
    cached: &mut Option<zbus::Connection>,
    params: NotificationParams,
) -> Result<(), WaylandError> {
    let task = async {
        let conn = ensure_session_conn(cached).await?;
        let proxy = NotificationProxy::with_connection(conn).await.map_err(|err| {
            maybe_invalidate_conn(cached, &err);
            map_ashpd_err("portal notification proxy failed", err)
        })?;
        let mut notif = Notification::new(&params.title);
        if !params.body.is_empty() {
            notif = notif.body(params.body.as_str());
        }
        proxy
            .add_notification(&params.id, notif)
            .await
            .map_err(|err| {
                maybe_invalidate_conn(cached, &err);
                map_ashpd_err("portal add_notification failed", err)
            })
    };
    match tokio::time::timeout(PORTAL_ACTION_TIMEOUT, task).await {
        Ok(res) => res,
        Err(_) => Err(WaylandError::Backend(
            "portal show_notification timed out".into(),
        )),
    }
}

async fn exec_remove_notification(
    cached: &mut Option<zbus::Connection>,
    id: String,
) -> Result<(), WaylandError> {
    let task = async {
        let conn = ensure_session_conn(cached).await?;
        let proxy = NotificationProxy::with_connection(conn).await.map_err(|err| {
            maybe_invalidate_conn(cached, &err);
            map_ashpd_err("portal notification proxy failed", err)
        })?;
        proxy.remove_notification(&id).await.map_err(|err| {
            maybe_invalidate_conn(cached, &err);
            map_ashpd_err("portal remove_notification failed", err)
        })
    };
    match tokio::time::timeout(PORTAL_ACTION_TIMEOUT, task).await {
        Ok(res) => res,
        Err(_) => Err(WaylandError::Backend(
            "portal remove_notification timed out".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::time::Instant;

    #[test]
    fn parse_file_filters_treats_wildcard_mimes_as_mimetypes() {
        let spec = "\nImages|*.png;*.jpg;image/*;image/webp\nText|text/*;text/plain\n*.rs\nBadLine|\n";
        let filters = parse_file_filters(spec);
        assert_eq!(filters.len(), 3);
        assert_eq!(filters[0].label(), "Images");
        assert_eq!(filters[0].pattern_filters(), vec!["*.png", "*.jpg"]);
        assert_eq!(filters[0].mimetype_filters(), vec!["image/*", "image/webp"]);
        assert_eq!(filters[1].label(), "Text");
        assert!(filters[1].pattern_filters().is_empty());
        assert_eq!(filters[1].mimetype_filters(), vec!["text/*", "text/plain"]);
        assert_eq!(filters[2].label(), "*.rs");
        assert_eq!(filters[2].pattern_filters(), vec!["*.rs"]);
    }

    #[test]
    fn portal_validation_rejects_empty_args_and_fifo_without_blocking() {
        assert!(matches!(
            validate_and_parse_open_uri("  "),
            Err(WaylandError::InvalidArg(_))
        ));
        assert!(matches!(
            validate_and_parse_open_uri("not a valid uri :::"),
            Err(WaylandError::InvalidArg(_))
        ));
        assert!(matches!(
            validate_and_parse_open_uri("https://example.com/test"),
            Ok(ParsedOpenUri::RemoteUri(_))
        ));
        assert!(matches!(
            validate_and_parse_open_uri("/tmp/demo.txt"),
            Ok(ParsedOpenUri::LocalPath(_))
        ));

        // FIFO named pipe must be rejected promptly without blocking open(2).
        let fifo_path = std::env::temp_dir().join(format!(
            "zakochan_fifo_test_{}_{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = std::fs::remove_file(&fifo_path);
        let c_path = CString::new(fifo_path.to_str().unwrap()).unwrap();
        let rc = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
        assert_eq!(rc, 0, "mkfifo failed");
        let started = Instant::now();
        let res = open_local_path_nonblocking(&fifo_path);
        let _ = std::fs::remove_file(&fifo_path);
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(matches!(res, Err(WaylandError::InvalidArg(_))));
    }

    #[test]
    fn portal_worker_reuses_runtime_across_repeated_calls_and_shuts_down_cleanly() {
        let worker = PortalWorker::spawn();
        // Repeated probes and validation errors must never poison subsequent calls.
        let _ = worker.probe_initial_dark(Duration::from_millis(150));
        let _ = worker.probe_initial_dark(Duration::from_millis(150));
        assert!(matches!(
            worker.show_notification(NotificationParams {
                id: String::new(),
                title: "Hi".into(),
                body: String::new(),
            }),
            Err(WaylandError::InvalidArg(_))
        ));
        assert!(matches!(
            worker.remove_notification(""),
            Err(WaylandError::InvalidArg(_))
        ));
        let started = Instant::now();
        worker.shutdown();
        assert!(started.elapsed() < Duration::from_secs(2));
        // Idempotent second shutdown.
        worker.shutdown();
    }
}
