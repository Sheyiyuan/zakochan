//! System tray operations on [`crate::X11Runtime`] with optional `tray` feature gating.

use zako_desktop::{PixelFormat, RuntimeError, TrayCreateParams, TrayMenuNode};
#[cfg(feature = "tray")]
use zako_desktop::{PendingEvent, TrayHandle};

use crate::X11Runtime;

impl X11Runtime {
    pub fn create_tray(&mut self, params: TrayCreateParams) -> Result<u64, RuntimeError> {
        #[cfg(feature = "tray")]
        {
            let tray_id = self.state.next_tray_id;
            self.state.next_tray_id = self.state.next_tray_id.saturating_add(1);
            let handle = TrayHandle::spawn(tray_id, params, self.state.tray_tx.clone())?;
            self.state.trays.insert(tray_id, handle);
            Ok(tray_id)
        }
        #[cfg(not(feature = "tray"))]
        {
            let _ = params;
            Err(RuntimeError::Unsupported("tray feature is disabled".into()))
        }
    }

    pub fn destroy_tray(&mut self, tray_id: u64) -> Result<(), RuntimeError> {
        #[cfg(feature = "tray")]
        {
            let Some(mut handle) = self.state.trays.remove(&tray_id) else {
                return Err(RuntimeError::NotFound);
            };
            handle.shutdown();
            self.state.pending_events.retain(|ev| {
                !matches!(ev, PendingEvent::Tray { tray_id: id, .. } if *id == tray_id)
            });
            Ok(())
        }
        #[cfg(not(feature = "tray"))]
        {
            let _ = tray_id;
            Err(RuntimeError::Unsupported("tray feature is disabled".into()))
        }
    }

    pub fn set_tray_tooltip(&self, tray_id: u64, tooltip: String) -> Result<(), RuntimeError> {
        #[cfg(feature = "tray")]
        {
            let Some(handle) = self.state.trays.get(&tray_id) else {
                return Err(RuntimeError::NotFound);
            };
            handle.set_tooltip(tooltip);
            Ok(())
        }
        #[cfg(not(feature = "tray"))]
        {
            let _ = (tray_id, tooltip);
            Err(RuntimeError::Unsupported("tray feature is disabled".into()))
        }
    }

    pub fn set_tray_title(&self, tray_id: u64, title: String) -> Result<(), RuntimeError> {
        #[cfg(feature = "tray")]
        {
            let Some(handle) = self.state.trays.get(&tray_id) else {
                return Err(RuntimeError::NotFound);
            };
            handle.set_title(title);
            Ok(())
        }
        #[cfg(not(feature = "tray"))]
        {
            let _ = (tray_id, title);
            Err(RuntimeError::Unsupported("tray feature is disabled".into()))
        }
    }

    pub fn set_tray_visible(&self, tray_id: u64, visible: bool) -> Result<(), RuntimeError> {
        #[cfg(feature = "tray")]
        {
            let Some(handle) = self.state.trays.get(&tray_id) else {
                return Err(RuntimeError::NotFound);
            };
            handle.set_visible(visible);
            Ok(())
        }
        #[cfg(not(feature = "tray"))]
        {
            let _ = (tray_id, visible);
            Err(RuntimeError::Unsupported("tray feature is disabled".into()))
        }
    }

    pub fn set_tray_activatable(&self, tray_id: u64, activatable: bool) -> Result<(), RuntimeError> {
        #[cfg(feature = "tray")]
        {
            let Some(handle) = self.state.trays.get(&tray_id) else {
                return Err(RuntimeError::NotFound);
            };
            handle.set_activatable(activatable);
            Ok(())
        }
        #[cfg(not(feature = "tray"))]
        {
            let _ = (tray_id, activatable);
            Err(RuntimeError::Unsupported("tray feature is disabled".into()))
        }
    }

    pub fn set_tray_menu(
        &mut self,
        tray_id: u64,
        items: Vec<TrayMenuNode>,
    ) -> Result<(), RuntimeError> {
        #[cfg(feature = "tray")]
        {
            let Some(handle) = self.state.trays.get(&tray_id) else {
                return Err(RuntimeError::NotFound);
            };
            handle.set_menu(items);
            Ok(())
        }
        #[cfg(not(feature = "tray"))]
        {
            let _ = (tray_id, items);
            Err(RuntimeError::Unsupported("tray feature is disabled".into()))
        }
    }

    pub fn set_tray_menu_json(&self, tray_id: u64, menu_json: &str) -> Result<(), RuntimeError> {
        #[cfg(feature = "tray")]
        {
            let Some(handle) = self.state.trays.get(&tray_id) else {
                return Err(RuntimeError::NotFound);
            };
            handle.set_menu_json(menu_json)
        }
        #[cfg(not(feature = "tray"))]
        {
            let _ = (tray_id, menu_json);
            Err(RuntimeError::Unsupported("tray feature is disabled".into()))
        }
    }

    pub fn set_tray_icon_rgba(
        &self,
        tray_id: u64,
        pixels: Option<&[u8]>,
        width: u32,
        height: u32,
        format: PixelFormat,
    ) -> Result<(), RuntimeError> {
        #[cfg(feature = "tray")]
        {
            let Some(handle) = self.state.trays.get(&tray_id) else {
                return Err(RuntimeError::NotFound);
            };
            handle.set_icon_rgba(pixels, width, height, format)
        }
        #[cfg(not(feature = "tray"))]
        {
            let _ = (tray_id, pixels, width, height, format);
            Err(RuntimeError::Unsupported("tray feature is disabled".into()))
        }
    }
}
