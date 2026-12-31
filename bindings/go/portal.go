package zakochan

import (
	"runtime"
	"unsafe"
)

// FileDialogOptions configures zako_portal_open_file and zako_portal_save_file.
type FileDialogOptions struct {
	Title       string
	AcceptLabel string
	Directory   string
	DefaultName string
	FiltersSpec string // optional '\n'-separated "Label|*.ext;mime/type"
	Multiple    bool
	Folders     bool
	Modal       bool
}

func buildFileDialogConfig(opts FileDialogOptions) FileDialogConfig {
	var flags uint32
	if opts.Multiple {
		flags |= FileDialogMultiple
	}
	if opts.Folders {
		flags |= FileDialogFolders
	}
	if opts.Modal {
		flags |= FileDialogModal
	}
	return FileDialogConfig{
		StructSize:  uint32(unsafe.Sizeof(FileDialogConfig{})),
		Flags:       flags,
		Title:       StrFromString(opts.Title),
		AcceptLabel: StrFromString(opts.AcceptLabel),
		Directory:   StrFromString(opts.Directory),
		DefaultName: StrFromString(opts.DefaultName),
		FiltersSpec: StrFromString(opts.FiltersSpec),
	}
}

// NotificationOptions configures zako_portal_show_notification.
type NotificationOptions struct {
	Flags uint32
	ID    string
	Title string
	Body  string
}

func buildNotificationConfig(opts NotificationOptions) NotificationConfig {
	return NotificationConfig{
		StructSize: uint32(unsafe.Sizeof(NotificationConfig{})),
		Flags:      opts.Flags,
		ID:         StrFromString(opts.ID),
		Title:      StrFromString(opts.Title),
		Body:       StrFromString(opts.Body),
	}
}

// PortalOpenFile opens an XDG Desktop Portal file or directory chooser dialog.
// Returns (nil, nil) if the user cancels the dialog.
// The underlying Rust OwnedBytes buffer is always released before returning.
func (a *App) PortalOpenFile(opts FileDialogOptions) ([]string, error) {
	ptr, release, err := a.acquireCall("zako_portal_open_file")
	if err != nil {
		return nil, err
	}
	defer release()
	cfg := buildFileDialogConfig(opts)
	var out OwnedBytes
	defer func() {
		if out.Ptr != nil || out.Cap != 0 {
			a.lib.freeBytes(&out)
		}
	}()
	r1, _, _ := ffiCall(
		a.lib.syms.portalOpenFile,
		ptr,
		uintptr(unsafe.Pointer(&cfg)),
		uintptr(unsafe.Pointer(&out)),
	)
	runtime.KeepAlive(opts.Title)
	runtime.KeepAlive(opts.AcceptLabel)
	runtime.KeepAlive(opts.Directory)
	runtime.KeepAlive(opts.DefaultName)
	runtime.KeepAlive(opts.FiltersSpec)
	runtime.KeepAlive(&cfg)
	runtime.KeepAlive(&out)
	if err := statusError("zako_portal_open_file", Status(int32(r1))); err != nil {
		return nil, err
	}
	return splitLinesNonEmpty(out.String()), nil
}

// PortalSaveFile opens an XDG Desktop Portal save-file dialog.
// Returns ("", nil) if the user cancels the dialog.
// The underlying Rust OwnedBytes buffer is always released before returning.
func (a *App) PortalSaveFile(opts FileDialogOptions) (string, error) {
	ptr, release, err := a.acquireCall("zako_portal_save_file")
	if err != nil {
		return "", err
	}
	defer release()
	cfg := buildFileDialogConfig(opts)
	var out OwnedBytes
	defer func() {
		if out.Ptr != nil || out.Cap != 0 {
			a.lib.freeBytes(&out)
		}
	}()
	r1, _, _ := ffiCall(
		a.lib.syms.portalSaveFile,
		ptr,
		uintptr(unsafe.Pointer(&cfg)),
		uintptr(unsafe.Pointer(&out)),
	)
	runtime.KeepAlive(opts.Title)
	runtime.KeepAlive(opts.AcceptLabel)
	runtime.KeepAlive(opts.Directory)
	runtime.KeepAlive(opts.DefaultName)
	runtime.KeepAlive(opts.FiltersSpec)
	runtime.KeepAlive(&cfg)
	runtime.KeepAlive(&out)
	if err := statusError("zako_portal_save_file", Status(int32(r1))); err != nil {
		return "", err
	}
	paths := splitLinesNonEmpty(out.String())
	if len(paths) == 0 {
		return "", nil
	}
	return paths[0], nil
}

// PortalOpenURI opens a URI, local file, or directory via org.freedesktop.portal.OpenURI,
// forwarding any staged XDG activation token.
func (a *App) PortalOpenURI(uri string) error {
	ptr, release, err := a.acquireCall("zako_portal_open_uri")
	if err != nil {
		return err
	}
	defer release()
	s := StrFromString(uri)
	r1, _, _ := ffiCall(a.lib.syms.portalOpenURI, ptr, uintptr(unsafe.Pointer(&s)))
	runtime.KeepAlive(uri)
	runtime.KeepAlive(&s)
	return statusError("zako_portal_open_uri", Status(int32(r1)))
}

// PortalShowNotification displays or replaces a desktop notification via org.freedesktop.portal.Notification.
func (a *App) PortalShowNotification(opts NotificationOptions) error {
	ptr, release, err := a.acquireCall("zako_portal_show_notification")
	if err != nil {
		return err
	}
	defer release()
	cfg := buildNotificationConfig(opts)
	r1, _, _ := ffiCall(a.lib.syms.portalShowNotification, ptr, uintptr(unsafe.Pointer(&cfg)))
	runtime.KeepAlive(opts.ID)
	runtime.KeepAlive(opts.Title)
	runtime.KeepAlive(opts.Body)
	runtime.KeepAlive(&cfg)
	return statusError("zako_portal_show_notification", Status(int32(r1)))
}

// PortalRemoveNotification withdraws a previously shown desktop notification by ID.
func (a *App) PortalRemoveNotification(id string) error {
	ptr, release, err := a.acquireCall("zako_portal_remove_notification")
	if err != nil {
		return err
	}
	defer release()
	s := StrFromString(id)
	r1, _, _ := ffiCall(a.lib.syms.portalRemoveNotification, ptr, uintptr(unsafe.Pointer(&s)))
	runtime.KeepAlive(id)
	runtime.KeepAlive(&s)
	return statusError("zako_portal_remove_notification", Status(int32(r1)))
}
