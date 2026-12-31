//go:build linux && !android && (amd64 || arm64 || loong64)

package zakochan

import (
	"fmt"
	"strings"
	"sync"

	"github.com/ebitengine/purego"
)

// Open loads libzakochan.so, resolves all 70 C ABI v0 symbols (64 frozen core +
// 5 additive M2 Portal + 1 additive M2 Clipboard format probe symbols), and
// verifies that zako_abi_version() matches ABIVersion (0).
//
// When path is empty, Open probes in order:
//  1. $ZAKOCHAN_LIB (if non-empty)
//  2. "libzakochan.so" (dynamic linker search path)
//  3. libzakochan.so next to the current executable
func Open(path string) (*Lib, error) {
	candidates := candidateLibraryPaths(path)
	var handle uintptr
	var loadedPath string
	var errs []string

	for _, candidate := range candidates {
		h, err := purego.Dlopen(candidate, purego.RTLD_NOW|purego.RTLD_LOCAL)
		if err == nil && h != 0 {
			handle = h
			loadedPath = candidate
			break
		}
		if err != nil {
			errs = append(errs, fmt.Sprintf("%s: %v", candidate, err))
		} else {
			errs = append(errs, fmt.Sprintf("%s: dlopen returned null handle", candidate))
		}
	}
	if handle == 0 {
		return nil, fmt.Errorf("zakochan: failed to load library (%s)", strings.Join(errs, "; "))
	}

	var syms symbols
	for _, entry := range symbolTable(&syms) {
		addr, err := purego.Dlsym(handle, entry.name)
		if err != nil || addr == 0 {
			_ = purego.Dlclose(handle)
			if err == nil {
				err = fmt.Errorf("null symbol address")
			}
			return nil, fmt.Errorf("zakochan: failed to resolve symbol %q from %s: %w", entry.name, loadedPath, err)
		}
		*entry.dst = addr
	}

	lib := &Lib{
		handle: handle,
		path:   loadedPath,
		syms:   syms,
	}

	if got := lib.ABIVersion(); got != ABIVersion {
		_ = lib.Close()
		return nil, fmt.Errorf("zakochan: ABI version mismatch in %s: got %d, want %d: %w", loadedPath, got, ABIVersion, ErrABIMismatch)
	}

	return lib, nil
}

// Close releases the dynamic library handle. Calling Close more than once is a no-op.
// Returns ErrAlreadyRunning if any App created from this Lib has not been destroyed.
func (l *Lib) Close() error {
	if l == nil {
		return nil
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.closed || l.handle == 0 {
		l.closed = true
		l.syms = symbols{}
		return nil
	}
	if l.activeApps > 0 {
		return fmt.Errorf("zako_lib_close: %w", ErrAlreadyRunning)
	}
	h := l.handle
	l.handle = 0
	l.closed = true
	l.syms = symbols{}
	return purego.Dlclose(h)
}

// Process-wide purego callback slots.
// purego.NewCallback has a hard process-wide budget (~2000, never freed), so we
// allocate exactly 4 callbacks lazily once and route via user_data handle IDs.
var (
	globalCBOnce    sync.Once
	globalCBApp     uintptr
	globalCBWindow  uintptr
	globalCBSurface uintptr
	globalCBTray    uintptr
)

func ensureGlobalCallbacks() (onApp, onWindow, onSurface, onTray uintptr) {
	globalCBOnce.Do(func() {
		globalCBApp = purego.NewCallback(func(userData uintptr, ev *AppEvent) uint8 {
			return dispatchAppEvent(userData, ev)
		})
		globalCBWindow = purego.NewCallback(func(userData uintptr, windowID uint64, ev *WindowEvent) uint8 {
			return dispatchWindowEvent(userData, windowID, ev)
		})
		globalCBSurface = purego.NewCallback(func(userData uintptr, windowID uint64, ev *SurfaceEvent) uint8 {
			return dispatchSurfaceEvent(userData, windowID, ev)
		})
		globalCBTray = purego.NewCallback(func(userData uintptr, trayID uint64, ev *TrayEvent) uint8 {
			return dispatchTrayEvent(userData, trayID, ev)
		})
	})
	return globalCBApp, globalCBWindow, globalCBSurface, globalCBTray
}

//go:uintptrescapes
func ffiCall(fn uintptr, args ...uintptr) (r1, r2, err uintptr) {
	return purego.SyscallN(fn, args...)
}
