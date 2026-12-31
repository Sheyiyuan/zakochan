//! Additive XDG Desktop Portal FFI symbols (`FileChooser`, `OpenURI`, `Notification`).
//!
//! All portal calls execute on the runtime's dedicated background `PortalWorker`
//! thread with zero `RefMut<WaylandRuntime>` held across D-Bus waits and zero
//! Tokio `block_on` calls on the main thread.

use std::sync::mpsc;
use std::time::Duration;

use zako_desktop::{
    FileDialogParams, NotificationParams, RuntimeError, validate_and_parse_open_uri,
};

use crate::abi::*;
use crate::{
    ZakoApp, ffi_catch_status, map_wayland_err, read_aligned_ptr, read_sized_struct,
    read_zako_str, with_main_thread_status, write_aligned_out, zero_out_ptr,
};

const ZAKO_FILE_DIALOG_VALID_FLAGS: u32 =
    ZAKO_FILE_DIALOG_MULTIPLE | ZAKO_FILE_DIALOG_FOLDERS | ZAKO_FILE_DIALOG_MODAL;

const DIALOG_POLL_INTERVAL: Duration = Duration::from_millis(16);

unsafe fn parse_file_dialog_config(
    config: *const ZakoFileDialogConfig,
) -> Result<FileDialogParams, ZakoStatus> {
    let cfg = unsafe { read_sized_struct(config)? };
    if (cfg.flags & !ZAKO_FILE_DIALOG_VALID_FLAGS) != 0 {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    let title = unsafe { read_zako_str(cfg.title)? };
    let accept_label = unsafe { read_zako_str(cfg.accept_label)? };
    let directory = unsafe { read_zako_str(cfg.directory)? };
    let default_name = unsafe { read_zako_str(cfg.default_name)? };
    let filters_spec = unsafe { read_zako_str(cfg.filters_spec)? };
    Ok(FileDialogParams {
        title,
        accept_label,
        directory,
        default_name,
        filters_spec,
        multiple: (cfg.flags & ZAKO_FILE_DIALOG_MULTIPLE) != 0,
        folders: (cfg.flags & ZAKO_FILE_DIALOG_FOLDERS) != 0,
        modal: (cfg.flags & ZAKO_FILE_DIALOG_MODAL) != 0,
    })
}

/// Wait for an interactive file dialog result from the background portal worker.
///
/// While waiting, no `RefMut<WaylandRuntime>` is held across sleeps and no C/Go
/// callbacks are ever invoked (preventing reentrancy). Every 16ms we briefly
/// pump the Wayland socket so `xdg_wm_base::ping` is answered promptly and
/// KWin/Mutter do not flag the application as unresponsive.
fn wait_for_dialog_result(
    app_ref: &ZakoApp,
    rx: mpsc::Receiver<Result<String, RuntimeError>>,
) -> Result<String, RuntimeError> {
    loop {
        match rx.recv_timeout(DIALOG_POLL_INTERVAL) {
            Ok(res) => return res,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(mut rt) = app_ref.try_runtime_mut() {
                    rt.pump_protocol_nonblocking();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(RuntimeError::Backend(
                    "portal worker disconnected".into(),
                ));
            }
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_portal_open_file(
    app: *mut ZakoApp,
    config: *const ZakoFileDialogConfig,
    out_paths_utf8: *mut ZakoOwnedBytes,
) -> ZakoStatus {
    ffi_catch_status(|| {
        if let Err(code) = unsafe { zero_out_ptr(out_paths_utf8) } {
            return code;
        }
        unsafe {
            with_main_thread_status(app, |app_ref| {
                let params = match parse_file_dialog_config(config) {
                    Ok(p) => p,
                    Err(code) => return code,
                };
                let worker = match app_ref.try_runtime() {
                    Ok(rt) => rt.portal_worker(),
                    Err(code) => return code,
                };
                let rx = match worker.start_open_files(params) {
                    Ok(rx) => rx,
                    Err(err) => return map_wayland_err(err),
                };
                match wait_for_dialog_result(app_ref, rx) {
                    Ok(paths) => match write_aligned_out(
                        out_paths_utf8,
                        ZakoOwnedBytes::from_vec(paths.into_bytes()),
                    ) {
                        Ok(()) => ZAKO_OK,
                        Err(code) => code,
                    },
                    Err(err) => map_wayland_err(err),
                }
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_portal_save_file(
    app: *mut ZakoApp,
    config: *const ZakoFileDialogConfig,
    out_path_utf8: *mut ZakoOwnedBytes,
) -> ZakoStatus {
    ffi_catch_status(|| {
        if let Err(code) = unsafe { zero_out_ptr(out_path_utf8) } {
            return code;
        }
        unsafe {
            with_main_thread_status(app, |app_ref| {
                let params = match parse_file_dialog_config(config) {
                    Ok(p) => p,
                    Err(code) => return code,
                };
                let worker = match app_ref.try_runtime() {
                    Ok(rt) => rt.portal_worker(),
                    Err(code) => return code,
                };
                let rx = match worker.start_save_file(params) {
                    Ok(rx) => rx,
                    Err(err) => return map_wayland_err(err),
                };
                match wait_for_dialog_result(app_ref, rx) {
                    Ok(path) => match write_aligned_out(
                        out_path_utf8,
                        ZakoOwnedBytes::from_vec(path.into_bytes()),
                    ) {
                        Ok(()) => ZAKO_OK,
                        Err(code) => code,
                    },
                    Err(err) => map_wayland_err(err),
                }
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_portal_open_uri(
    app: *mut ZakoApp,
    uri: *const ZakoStr,
) -> ZakoStatus {
    unsafe {
        with_main_thread_status(app, |app_ref| {
            let raw = match read_aligned_ptr(uri) {
                Ok(v) => v,
                Err(code) => return code,
            };
            let s = match read_zako_str(raw) {
                Ok(s) => s,
                Err(code) => return code,
            };
            // Validate URI BEFORE consuming any staged activation token.
            let parsed = match validate_and_parse_open_uri(&s) {
                Ok(p) => p,
                Err(err) => return map_wayland_err(err),
            };
            let (worker, token) = match app_ref.try_runtime_mut() {
                Ok(mut rt) => (rt.portal_worker(), rt.take_activation_token()),
                Err(code) => return code,
            };
            worker
                .open_uri(parsed, token)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_portal_show_notification(
    app: *mut ZakoApp,
    config: *const ZakoNotificationConfig,
) -> ZakoStatus {
    unsafe {
        with_main_thread_status(app, |app_ref| {
            let cfg = match read_sized_struct(config) {
                Ok(c) => c,
                Err(code) => return code,
            };
            if cfg.flags != 0 {
                return ZAKO_ERR_INVALID_ARG;
            }
            let id = match read_zako_str(cfg.id) {
                Ok(s) => s,
                Err(code) => return code,
            };
            let title = match read_zako_str(cfg.title) {
                Ok(s) => s,
                Err(code) => return code,
            };
            let body = match read_zako_str(cfg.body) {
                Ok(s) => s,
                Err(code) => return code,
            };
            if id.is_empty() || title.is_empty() {
                return ZAKO_ERR_INVALID_ARG;
            }
            let worker = match app_ref.try_runtime() {
                Ok(rt) => rt.portal_worker(),
                Err(code) => return code,
            };
            worker
                .show_notification(NotificationParams { id, title, body })
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_portal_remove_notification(
    app: *mut ZakoApp,
    id: *const ZakoStr,
) -> ZakoStatus {
    unsafe {
        with_main_thread_status(app, |app_ref| {
            let raw = match read_aligned_ptr(id) {
                Ok(v) => v,
                Err(code) => return code,
            };
            let s = match read_zako_str(raw) {
                Ok(s) => s,
                Err(code) => return code,
            };
            if s.is_empty() {
                return ZAKO_ERR_INVALID_ARG;
            }
            let worker = match app_ref.try_runtime() {
                Ok(rt) => rt.portal_worker(),
                Err(code) => return code,
            };
            worker
                .remove_notification(&s)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}
