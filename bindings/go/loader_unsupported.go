//go:build !(linux && !android && (amd64 || arm64 || loong64))

package zakochan

// Open always returns ErrUnsupportedPlatform on unsupported OS/architecture targets.
func Open(path string) (*Lib, error) {
	return nil, ErrUnsupportedPlatform
}

// Close is a no-op on unsupported platforms.
func (l *Lib) Close() error {
	return nil
}

func ensureGlobalCallbacks() (onApp, onWindow, onSurface, onTray uintptr) {
	return 0, 0, 0, 0
}

//go:uintptrescapes
func ffiCall(fn uintptr, args ...uintptr) (r1, r2, err uintptr) {
	s := StatusUnsupported
	return uintptr(uint32(s)), 0, 0
}
