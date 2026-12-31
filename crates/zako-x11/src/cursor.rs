//! X11 cursor theme loader and cache backed by `x11rb::cursor::Handle` (`xcursor`),
//! covering all 31 `zako_core::CursorShape` variants including `CursorShape::None`.

use std::collections::HashMap;

use x11rb::connection::Connection;
use x11rb::cursor::Handle as CursorHandle;
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ConnectionExt as _, CreateGCAux, Cursor, Pixmap, Rectangle, Window,
};
use x11rb::resource_manager::Database;
use zako_core::CursorShape;
use zako_desktop::cursor_shape_to_xcursor_names;

/// Cached X11 cursors mapped from [`CursorShape`] to server `Cursor` IDs.
pub struct X11CursorCache {
    handle: Option<CursorHandle>,
    cache: HashMap<u8, Cursor>,
    blank_pixmap: Option<Pixmap>,
}

impl X11CursorCache {
    pub fn new<C: Connection>(conn: &C, screen_num: usize, db: &Database) -> Self {
        let handle = CursorHandle::new(conn, screen_num, db)
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        Self {
            handle,
            cache: HashMap::new(),
            blank_pixmap: None,
        }
    }

    /// Resolve (or lazily load and cache) an X11 `Cursor` ID for `shape`.
    pub fn cursor_for<C: Connection>(
        &mut self,
        conn: &C,
        root: Window,
        shape: CursorShape,
    ) -> Option<Cursor> {
        let key = shape as u8;
        if let Some(&cid) = self.cache.get(&key) {
            return Some(cid);
        }

        if shape == CursorShape::None {
            let cid = self.create_blank_cursor(conn, root)?;
            self.cache.insert(key, cid);
            return Some(cid);
        }

        let handle = self.handle.as_ref()?;
        for &name in cursor_shape_to_xcursor_names(shape) {
            if let Ok(cid) = handle.load_cursor(conn, name)
                && cid != x11rb::NONE
            {
                self.cache.insert(key, cid);
                return Some(cid);
            }
        }
        None
    }

    /// Apply `shape` to X11 window `xid`.
    pub fn apply_to_window<C: Connection>(
        &mut self,
        conn: &C,
        root: Window,
        xid: Window,
        shape: CursorShape,
    ) {
        if let Some(cid) = self.cursor_for(conn, root, shape) {
            let _ = conn.change_window_attributes(
                xid,
                &ChangeWindowAttributesAux::new().cursor(cid),
            );
        } else if shape == CursorShape::Default {
            // Fall back to server/parent default cursor (`None`) when theme lookup fails.
            let _ = conn.change_window_attributes(
                xid,
                &ChangeWindowAttributesAux::new().cursor(x11rb::NONE),
            );
        }
    }

    fn create_blank_cursor<C: Connection>(&mut self, conn: &C, root: Window) -> Option<Cursor> {
        let pixmap = match self.blank_pixmap {
            Some(p) => p,
            None => {
                let p = conn.generate_id().ok()?;
                conn.create_pixmap(1, p, root, 1, 1).ok()?;
                // Clear the 1x1 depth-1 pixmap to 0 using a temporary depth-1 GC so the
                // cursor never displays uninitialized server memory.
                if let Ok(gc) = conn.generate_id()
                    && conn
                        .create_gc(gc, p, &CreateGCAux::new().foreground(0))
                        .is_ok()
                {
                    let _ = conn.poly_fill_rectangle(
                        p,
                        gc,
                        &[Rectangle {
                            x: 0,
                            y: 0,
                            width: 1,
                            height: 1,
                        }],
                    );
                    let _ = conn.free_gc(gc);
                }
                self.blank_pixmap = Some(p);
                p
            }
        };
        let cid = conn.generate_id().ok()?;
        conn.create_cursor(cid, pixmap, pixmap, 0, 0, 0, 0, 0, 0, 0, 0)
            .ok()?;
        Some(cid)
    }

    /// Free all server-side cursors and pixmaps created by this cache.
    pub fn destroy<C: Connection>(&mut self, conn: &C) {
        for (_, cid) in self.cache.drain() {
            let _ = conn.free_cursor(cid);
        }
        if let Some(p) = self.blank_pixmap.take() {
            let _ = conn.free_pixmap(p);
        }
    }
}
