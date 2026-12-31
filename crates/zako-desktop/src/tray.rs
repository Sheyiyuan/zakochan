//! Native KDE / freedesktop StatusNotifierItem system tray backed by `ksni`.
//!
//! Each tray instance runs on a lightweight single-threaded tokio runtime and
//! forwards activation and menu events back to the `calloop` main loop.
//!
//! ## `menu_json` Protocol Schema
//!
//! `menu_json` is a UTF-8 JSON array of [`TrayMenuNode`] objects:
//! ```json
//! [
//!   { "id": 1, "type": "normal", "label": "Show", "enabled": true },
//!   { "type": "separator" },
//!   { "id": 2, "type": "checkbox", "label": "Pin", "checked": true },
//!   {
//!     "id": 10, "type": "submenu", "label": "Mode",
//!     "children": [
//!       { "id": 11, "type": "radio", "label": "Calm", "checked": true },
//!       { "id": 12, "type": "radio", "label": "Active", "checked": false }
//!     ]
//!   }
//! ]
//! ```
//! Consecutive `"radio"` siblings are automatically grouped into a single
//! `ksni::menu::RadioGroup`.

use std::sync::mpsc as std_mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Icon, MenuItem, Status, ToolTip, Tray, TrayMethods};
use serde::Deserialize;
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

use crate::{PixelFormat, TrayCreateParams, TrayEvent, RuntimeError};

const TRAY_SPAWN_TIMEOUT: Duration = Duration::from_millis(1500);
const TRAY_SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(300);

/// One node in the `menu_json` array accepted by `zako_tray_create` and
/// `zako_tray_set_menu_json`.
///
/// Accepts both `"type"`/`"children"` and Go-binding aliases `"kind"`/`"submenu"`,
/// as well as optional `"visible"` (defaults to `true`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TrayMenuNode {
    #[serde(default)]
    pub id: i32,
    #[serde(rename = "type", alias = "kind", default = "default_item_type")]
    pub item_type: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub checked: bool,
    #[serde(default, alias = "submenu")]
    pub children: Vec<TrayMenuNode>,
}

fn default_item_type() -> String {
    "normal".to_owned()
}

const fn default_true() -> bool {
    true
}

/// Parse a `menu_json` string into a tree of [`TrayMenuNode`] items.
/// Empty or whitespace-only input produces an empty menu.
pub fn parse_menu_json(json: &str) -> Result<Vec<TrayMenuNode>, RuntimeError> {
    let trimmed = json.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str::<Vec<TrayMenuNode>>(trimmed)
        .map_err(|err| RuntimeError::InvalidArg(format!("invalid tray menu_json: {err}")))
}

/// Envelope pushed from a tray worker thread to the `calloop` main loop.
#[derive(Debug, Clone)]
pub struct TrayChannelMsg {
    pub tray_id: u64,
    pub event: TrayEvent,
}

#[allow(clippy::enum_variant_names)]
enum TrayCommand {
    SetTooltip(String),
    SetTitle(String),
    SetVisible(bool),
    SetActivatable(bool),
    SetMenu(Vec<TrayMenuNode>),
    SetIcons(Vec<Icon>),
}

struct ZakoKsniTray {
    tray_id: u64,
    id: String,
    title: String,
    tooltip: String,
    visible: bool,
    activatable: bool,
    menu_nodes: Vec<TrayMenuNode>,
    icons: Vec<Icon>,
    tx: calloop::channel::Sender<TrayChannelMsg>,
}

impl ZakoKsniTray {
    fn emit(&self, event: TrayEvent) {
        let _ = self.tx.send(TrayChannelMsg {
            tray_id: self.tray_id,
            event,
        });
    }
}

fn build_ksni_menu(nodes: &[TrayMenuNode]) -> Vec<MenuItem<ZakoKsniTray>> {
    let mut out = Vec::with_capacity(nodes.len());
    let mut idx = 0;

    while idx < nodes.len() {
        let node = &nodes[idx];
        match node.item_type.as_str() {
            "separator" => {
                out.push(MenuItem::Separator);
                idx += 1;
            }
            "checkbox" => {
                let item_id = node.id;
                out.push(
                    CheckmarkItem {
                        label: node.label.clone(),
                        enabled: node.enabled,
                        visible: node.visible,
                        checked: node.checked,
                        activate: Box::new(move |tray: &mut ZakoKsniTray| {
                            let activation_token = ksni::current_xdg_activation_token();
                            tray.emit(TrayEvent::MenuItemClicked {
                                menu_item_id: item_id,
                                activation_token,
                            });
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
                idx += 1;
            }
            "radio" => {
                let mut options = Vec::new();
                let mut ids = Vec::new();
                let mut selected = 0usize;
                let mut found_checked = false;
                while idx < nodes.len() && nodes[idx].item_type == "radio" {
                    let r = &nodes[idx];
                    if r.checked && !found_checked {
                        selected = options.len();
                        found_checked = true;
                    }
                    ids.push(r.id);
                    options.push(RadioItem {
                        label: r.label.clone(),
                        enabled: r.enabled,
                        visible: r.visible,
                        ..Default::default()
                    });
                    idx += 1;
                }
                out.push(
                    RadioGroup {
                        selected,
                        select: Box::new(move |tray: &mut ZakoKsniTray, option_idx: usize| {
                            if let Some(&item_id) = ids.get(option_idx) {
                                let activation_token = ksni::current_xdg_activation_token();
                                tray.emit(TrayEvent::MenuItemClicked {
                                    menu_item_id: item_id,
                                    activation_token,
                                });
                            }
                        }),
                        options,
                    }
                    .into(),
                );
            }
            "submenu" => {
                out.push(
                    SubMenu {
                        label: node.label.clone(),
                        enabled: node.enabled,
                        visible: node.visible,
                        submenu: build_ksni_menu(&node.children),
                        ..Default::default()
                    }
                    .into(),
                );
                idx += 1;
            }
            _ => {
                let item_id = node.id;
                out.push(
                    StandardItem {
                        label: node.label.clone(),
                        enabled: node.enabled,
                        visible: node.visible,
                        activate: Box::new(move |tray: &mut ZakoKsniTray| {
                            let activation_token = ksni::current_xdg_activation_token();
                            tray.emit(TrayEvent::MenuItemClicked {
                                menu_item_id: item_id,
                                activation_token,
                            });
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
                idx += 1;
            }
        }
    }

    out
}

impl Tray for ZakoKsniTray {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn status(&self) -> Status {
        if self.visible {
            Status::Active
        } else {
            Status::Passive
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            icon_name: String::new(),
            icon_pixmap: self.icons.clone(),
            title: if self.title.is_empty() {
                self.tooltip.clone()
            } else {
                self.title.clone()
            },
            description: self.tooltip.clone(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        if !self.activatable {
            return;
        }
        let activation_token = ksni::current_xdg_activation_token();
        self.emit(TrayEvent::Clicked { activation_token });
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        let activation_token = ksni::current_xdg_activation_token();
        self.emit(TrayEvent::RightClicked { activation_token });
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        build_ksni_menu(&self.menu_nodes)
    }

    fn menu_about_to_show(&mut self) {
        self.emit(TrayEvent::MenuWillOpen);
    }
}

/// Owned handle to a live SNI tray worker thread.
pub struct TrayHandle {
    cmd_tx: tokio_mpsc::UnboundedSender<TrayCommand>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

async fn run_update_or_shutdown<T>(
    shutdown_rx: &mut oneshot::Receiver<()>,
    fut: impl std::future::Future<Output = T>,
) -> bool {
    tokio::select! {
        biased;
        _ = shutdown_rx => true,
        _ = fut => false,
    }
}

impl TrayHandle {
    pub fn spawn(
        tray_id: u64,
        params: TrayCreateParams,
        tx: calloop::channel::Sender<TrayChannelMsg>,
    ) -> Result<Self, RuntimeError> {
        let menu_nodes = match params.menu_json.as_deref() {
            Some(json) => parse_menu_json(json)?,
            None => Vec::new(),
        };
        let service_id = if params.id.is_empty() {
            format!("zakochan-tray-{tray_id}")
        } else {
            params.id
        };

        let (cmd_tx, mut cmd_rx) = tokio_mpsc::unbounded_channel::<TrayCommand>();
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
        let (init_tx, init_rx) = std_mpsc::sync_channel::<Result<(), String>>(1);

        let thread = thread::Builder::new()
            .name(format!("zako-tray-{tray_id}"))
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    let _ = init_tx.send(Err("failed to create tokio runtime".into()));
                    return;
                };
                rt.block_on(async move {
                    let tray = ZakoKsniTray {
                        tray_id,
                        id: service_id,
                        title: params.title,
                        tooltip: params.tooltip,
                        visible: params.visible,
                        activatable: params.activatable,
                        menu_nodes,
                        icons: Vec::new(),
                        tx,
                    };
                    let spawn_res = tokio::select! {
                        biased;
                        _ = &mut shutdown_rx => {
                            let _ = init_tx.send(Err("SNI tray registration canceled".into()));
                            return;
                        }
                        res = tokio::time::timeout(TRAY_SPAWN_TIMEOUT, tray.spawn()) => res,
                    };
                    let handle = match spawn_res {
                        Ok(Ok(h)) => {
                            let _ = init_tx.send(Ok(()));
                            h
                        }
                        Ok(Err(err)) => {
                            let _ = init_tx.send(Err(err.to_string()));
                            return;
                        }
                        Err(_) => {
                            let _ = init_tx.send(Err("SNI tray registration timed out".into()));
                            return;
                        }
                    };

                    loop {
                        let cmd = tokio::select! {
                            biased;
                            _ = &mut shutdown_rx => break,
                            next = cmd_rx.recv() => match next {
                                Some(c) => c,
                                None => break,
                            },
                        };
                        let aborted = match cmd {
                            TrayCommand::SetTooltip(tooltip) => {
                                run_update_or_shutdown(
                                    &mut shutdown_rx,
                                    handle.update(move |t| t.tooltip = tooltip),
                                )
                                .await
                            }
                            TrayCommand::SetTitle(title) => {
                                run_update_or_shutdown(
                                    &mut shutdown_rx,
                                    handle.update(move |t| t.title = title),
                                )
                                .await
                            }
                            TrayCommand::SetVisible(visible) => {
                                run_update_or_shutdown(
                                    &mut shutdown_rx,
                                    handle.update(move |t| t.visible = visible),
                                )
                                .await
                            }
                            TrayCommand::SetActivatable(activatable) => {
                                run_update_or_shutdown(
                                    &mut shutdown_rx,
                                    handle.update(move |t| t.activatable = activatable),
                                )
                                .await
                            }
                            TrayCommand::SetMenu(nodes) => {
                                run_update_or_shutdown(
                                    &mut shutdown_rx,
                                    handle.update(move |t| t.menu_nodes = nodes),
                                )
                                .await
                            }
                            TrayCommand::SetIcons(icons) => {
                                run_update_or_shutdown(
                                    &mut shutdown_rx,
                                    handle.update(move |t| t.icons = icons),
                                )
                                .await
                            }
                        };
                        if aborted {
                            break;
                        }
                    }
                    let _ = tokio::time::timeout(TRAY_SHUTDOWN_TIMEOUT, handle.shutdown()).await;
                });
            })
            .map_err(|err| RuntimeError::Backend(format!("tray thread spawn failed: {err}")))?;

        match init_rx.recv_timeout(TRAY_SPAWN_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                cmd_tx,
                shutdown_tx: Some(shutdown_tx),
                thread: Some(thread),
            }),
            Ok(Err(err)) => {
                let _ = shutdown_tx.send(());
                let _ = thread.join();
                Err(RuntimeError::Backend(format!(
                    "SNI tray registration failed: {err}"
                )))
            }
            Err(std_mpsc::RecvTimeoutError::Timeout) => {
                let _ = shutdown_tx.send(());
                let _ = thread.join();
                Err(RuntimeError::Backend(
                    "SNI tray registration timed out".into(),
                ))
            }
            Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                let _ = shutdown_tx.send(());
                let _ = thread.join();
                Err(RuntimeError::Backend(
                    "SNI tray thread exited during initialization".into(),
                ))
            }
        }
    }

    pub fn set_tooltip(&self, tooltip: String) {
        let _ = self.cmd_tx.send(TrayCommand::SetTooltip(tooltip));
    }

    pub fn set_title(&self, title: String) {
        let _ = self.cmd_tx.send(TrayCommand::SetTitle(title));
    }

    pub fn set_visible(&self, visible: bool) {
        let _ = self.cmd_tx.send(TrayCommand::SetVisible(visible));
    }

    pub fn set_activatable(&self, activatable: bool) {
        let _ = self.cmd_tx.send(TrayCommand::SetActivatable(activatable));
    }

    pub fn set_menu_json(&self, menu_json: &str) -> Result<(), RuntimeError> {
        let nodes = parse_menu_json(menu_json)?;
        let _ = self.cmd_tx.send(TrayCommand::SetMenu(nodes));
        Ok(())
    }

    pub fn set_icon_rgba(
        &self,
        pixels: Option<&[u8]>,
        width: u32,
        height: u32,
        format: PixelFormat,
    ) -> Result<(), RuntimeError> {
        let icons = match pixels {
            None => Vec::new(),
            Some(bytes) => {
                if width == 0 || height == 0 {
                    return Err(RuntimeError::InvalidArg("zero icon dimensions".into()));
                }
                let width_i32 = i32::try_from(width)
                    .map_err(|_| RuntimeError::InvalidArg("icon width exceeds i32".into()))?;
                let height_i32 = i32::try_from(height)
                    .map_err(|_| RuntimeError::InvalidArg("icon height exceeds i32".into()))?;
                let expected = (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or_else(|| RuntimeError::InvalidArg("icon dimensions overflow".into()))?;
                if bytes.len() < expected {
                    return Err(RuntimeError::InvalidArg("icon buffer too short".into()));
                }
                let src = &bytes[..expected];
                let data = match format {
                    PixelFormat::PremulRgba8 => {
                        zako_present::pixel::premul_rgba_to_sni_argb32_be(src)
                    }
                    PixelFormat::StraightRgba8 => {
                        zako_present::pixel::straight_rgba_to_sni_argb32_be(src)
                    }
                    PixelFormat::PremulBgra8 => {
                        return Err(RuntimeError::InvalidArg(
                            "tray icon requires RGBA8 pixel format".into(),
                        ));
                    }
                };
                vec![Icon {
                    width: width_i32,
                    height: height_i32,
                    data,
                }]
            }
        };
        let _ = self.cmd_tx.send(TrayCommand::SetIcons(icons));
        Ok(())
    }

    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_build_menu_json_groups_radios_and_submenus() {
        let json = r#"[
            {"id": 1, "type": "normal", "label": "Show"},
            {"type": "separator"},
            {"id": 2, "type": "checkbox", "label": "Top", "checked": true, "enabled": false},
            {"id": 3, "type": "radio", "label": "Low", "checked": false},
            {"id": 4, "type": "radio", "label": "High", "checked": true},
            {"id": 10, "type": "submenu", "label": "More", "children": [
                {"id": 11, "label": "Quit"}
            ]}
        ]"#;
        let nodes = parse_menu_json(json).expect("valid menu json");
        assert_eq!(nodes.len(), 6);
        assert!(nodes[0].enabled);
        assert_eq!(nodes[5].children[0].item_type, "normal");

        let menu = build_ksni_menu(&nodes);
        // Two consecutive radio nodes collapse into one RadioGroup => 5 top-level ksni items.
        assert_eq!(menu.len(), 5);
        assert!(matches!(menu[0], MenuItem::Standard(_)));
        assert!(matches!(menu[1], MenuItem::Separator));
        assert!(matches!(
            menu[2],
            MenuItem::Checkmark(CheckmarkItem {
                checked: true,
                enabled: false,
                ..
            })
        ));
        assert!(matches!(
            menu[3],
            MenuItem::RadioGroup(RadioGroup { selected: 1, ref options, .. }) if options.len() == 2
        ));
        assert!(matches!(menu[4], MenuItem::SubMenu(_)));

        assert!(parse_menu_json("   ").unwrap().is_empty());
        assert!(parse_menu_json("{not valid").is_err());

        // Go bindings canonical JSON ("type", "children", explicit false booleans)
        // plus backward-compatible aliases ("kind", "submenu").
        let go_canonical = r#"[
            {"id":1,"type":"normal","label":"Disabled","enabled":false,"visible":false},
            {"id":2,"type":"submenu","label":"Theme","enabled":true,"visible":true,"children":[
                {"id":3,"type":"checkbox","label":"Dark","enabled":false,"visible":true,"checked":true}
            ]}
        ]"#;
        let canonical_nodes = parse_menu_json(go_canonical).expect("go canonical menu json");
        assert!(!canonical_nodes[0].enabled);
        assert!(!canonical_nodes[0].visible);
        assert_eq!(canonical_nodes[1].item_type, "submenu");
        assert_eq!(canonical_nodes[1].children.len(), 1);
        assert!(!canonical_nodes[1].children[0].enabled);
        assert!(canonical_nodes[1].children[0].checked);

        let go_alias_json = r#"[
            {"id":1,"kind":"normal","label":"Show","enabled":true,"visible":false},
            {"id":2,"kind":"separator","visible":true},
            {"id":3,"kind":"submenu","label":"Theme","enabled":true,"visible":true,"submenu":[
                {"id":4,"kind":"checkbox","label":"Dark","enabled":true,"visible":true,"checked":true}
            ]}
        ]"#;
        let go_nodes = parse_menu_json(go_alias_json).expect("go alias menu json");
        assert!(!go_nodes[0].visible);
        assert_eq!(go_nodes[2].item_type, "submenu");
        assert_eq!(go_nodes[2].children.len(), 1);
        assert!(go_nodes[2].children[0].checked);
    }
}
