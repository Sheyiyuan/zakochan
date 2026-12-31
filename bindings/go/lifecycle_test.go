//go:build linux && !android && (amd64 || arm64 || loong64)

package zakochan

import (
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"sync"
	"sync/atomic"
	"testing"
	"unsafe"

	"github.com/ebitengine/purego"
)

type mockNativeApp struct {
	alive atomic.Bool
	uaf   atomic.Bool
}

var (
	mockCBOnce            sync.Once
	mockDestroyFn         uintptr
	mockIsMainFn          uintptr
	mockThreadSafeFn      uintptr
	mockPortalOpenURIFn   uintptr
	mockClipboardFmtFn    uintptr
	mockRunWithCallbackFn uintptr
	mockAppRegistry       sync.Map // uintptr -> *mockNativeApp
	mockCallbackHooks     sync.Map // uintptr -> func()
	mockNextHandle        atomic.Uintptr
)

func ensureMockNativeFns() {
	mockCBOnce.Do(func() {
		mockDestroyFn = purego.NewCallback(func(ptr uintptr) int32 {
			v, ok := mockAppRegistry.Load(ptr)
			if !ok {
				return int32(StatusInvalidArg)
			}
			m := v.(*mockNativeApp)
			if !m.alive.CompareAndSwap(true, false) {
				m.uaf.Store(true)
			}
			return int32(StatusOK)
		})
		mockIsMainFn = purego.NewCallback(func(ptr uintptr) uint8 {
			v, ok := mockAppRegistry.Load(ptr)
			if !ok {
				return 0
			}
			m := v.(*mockNativeApp)
			if !m.alive.Load() {
				m.uaf.Store(true)
				return 0
			}
			return 1
		})
		mockThreadSafeFn = purego.NewCallback(func(ptr uintptr) int32 {
			v, ok := mockAppRegistry.Load(ptr)
			if !ok {
				return int32(StatusInvalidArg)
			}
			m := v.(*mockNativeApp)
			if !m.alive.Load() {
				m.uaf.Store(true)
				return int32(StatusBackend)
			}
			return int32(StatusOK)
		})
		mockPortalOpenURIFn = purego.NewCallback(func(ptr uintptr, uri *Str) int32 {
			v, ok := mockAppRegistry.Load(ptr)
			if !ok {
				return int32(StatusInvalidArg)
			}
			m := v.(*mockNativeApp)
			if !m.alive.Load() {
				m.uaf.Store(true)
				return int32(StatusBackend)
			}
			if uri == nil || uri.Len == 0 {
				return int32(StatusInvalidArg)
			}
			return int32(StatusOK)
		})
		mockClipboardFmtFn = purego.NewCallback(func(ptr uintptr, outMask *uint32) int32 {
			v, ok := mockAppRegistry.Load(ptr)
			if !ok {
				return int32(StatusInvalidArg)
			}
			m := v.(*mockNativeApp)
			if !m.alive.Load() {
				m.uaf.Store(true)
				return int32(StatusBackend)
			}
			if outMask != nil {
				*outMask = ClipboardFormatText
			}
			return int32(StatusOK)
		})
		mockRunWithCallbackFn = purego.NewCallback(func(ptr uintptr) int32 {
			if hook, ok := mockCallbackHooks.Load(ptr); ok {
				hook.(func())()
			}
			return int32(StatusOK)
		})
	})
}

func TestAppDestroyConcurrentThreadSafeNoRaceOrUAF(t *testing.T) {
	ensureMockNativeFns()

	for iter := range 64 {
		lib := &Lib{
			handle:     1, // non-zero sentinel for Close() activeApps check
			activeApps: 1,
			syms: symbols{
				appDestroy:       mockDestroyFn,
				appIsMainThread:  mockIsMainFn,
				appSignal:        mockThreadSafeFn,
				appWake:          mockThreadSafeFn,
				appQuit:          mockThreadSafeFn,
				portalOpenURI:    mockPortalOpenURIFn,
				clipboardFormats: mockClipboardFmtFn,
			},
		}

		mock := &mockNativeApp{}
		mock.alive.Store(true)
		h := mockNextHandle.Add(1)
		mockAppRegistry.Store(h, mock)

		cbID := defaultCallbacks.register(Callbacks{})
		app := &App{
			lib:  lib,
			cbID: cbID,
		}
		app.handle.Store(h)

		// Closing Lib while an App is active must fail with ErrAlreadyRunning.
		if err := lib.Close(); !errors.Is(err, ErrAlreadyRunning) {
			t.Fatalf("iter %d: Lib.Close() with active app = %v, want ErrAlreadyRunning", iter, err)
		}

		start := make(chan struct{})
		var wg sync.WaitGroup
		const workers = 8
		for w := range workers {
			wg.Add(1)
			go func(id int) {
				defer wg.Done()
				<-start
				for i := range 200 {
					switch (id + i) % 6 {
					case 0:
						_ = app.IsMainThread()
					case 1:
						if err := app.Signal(); err != nil && !errors.Is(err, ErrClosed) {
							t.Errorf("iter %d: Signal unexpected err: %v", iter, err)
						}
					case 2:
						if err := app.Wake(); err != nil && !errors.Is(err, ErrClosed) {
							t.Errorf("iter %d: Wake unexpected err: %v", iter, err)
						}
					case 3:
						if err := app.Quit(); err != nil && !errors.Is(err, ErrClosed) {
							t.Errorf("iter %d: Quit unexpected err: %v", iter, err)
						}
					case 4:
						if err := app.PortalOpenURI(""); err != nil && !errors.Is(err, ErrClosed) && !errors.Is(err, ErrInvalidArg) {
							t.Errorf("iter %d: PortalOpenURI unexpected err: %v", iter, err)
						}
					case 5:
						if _, err := app.ClipboardFormats(); err != nil && !errors.Is(err, ErrClosed) {
							t.Errorf("iter %d: ClipboardFormats unexpected err: %v", iter, err)
						}
					}
				}
			}(w)
		}

		close(start)
		runtime.Gosched()
		if err := app.Destroy(); err != nil {
			t.Fatalf("iter %d: App.Destroy() failed: %v", iter, err)
		}
		wg.Wait()
		mockAppRegistry.Delete(h)

		if mock.uaf.Load() {
			t.Fatalf("iter %d: detected UAF — thread-safe FFI ran after Destroy", iter)
		}
		if defaultCallbacks.lookup(cbID) != nil {
			t.Fatalf("iter %d: callback ID was not unregistered on Destroy", iter)
		}
		lib.mu.Lock()
		active := lib.activeApps
		lib.mu.Unlock()
		if active != 0 {
			t.Fatalf("iter %d: lib.activeApps = %d, want 0", iter, active)
		}
		// Reset synthetic handle so Close() does not pass sentinel 1 to dlclose.
		lib.handle = 0
		if err := lib.Close(); err != nil {
			t.Fatalf("iter %d: Lib.Close() after Destroy failed: %v", iter, err)
		}
		if lib.ABIVersion() != 0 || lib.Features() != 0 {
			t.Fatalf("iter %d: closed Lib should return 0 for ABIVersion/Features", iter)
		}
		// Calling freeBytes/freeDisplayList on a closed Lib must be a safe no-op.
		var ob OwnedBytes
		var dl DisplayList
		lib.freeBytes(&ob)
		lib.freeDisplayList(&dl)
	}
}

func TestAppReentrantCallbacksAndDestroyGuardNoDeadlock(t *testing.T) {
	ensureMockNativeFns()

	lib := &Lib{
		handle:     1,
		activeApps: 1,
		syms: symbols{
			appDestroy:      mockDestroyFn,
			appIsMainThread: mockIsMainFn,
			appRun:          mockRunWithCallbackFn,
			appStep:         mockRunWithCallbackFn,
			appSignal:       mockThreadSafeFn,
			appQuit:         mockThreadSafeFn,
		},
	}

	mock := &mockNativeApp{}
	mock.alive.Store(true)
	h := mockNextHandle.Add(1)
	mockAppRegistry.Store(h, mock)
	defer mockAppRegistry.Delete(h)

	var app *App
	var destroyInRunErr error
	var signalInRunErr error
	var quitInRunErr error

	cbID := defaultCallbacks.register(Callbacks{
		OnAppEvent: func(AppEventData) uint8 {
			signalInRunErr = app.Signal()
			quitInRunErr = app.Quit()
			destroyInRunErr = app.Destroy()
			return EventConsumed
		},
	})
	app = &App{
		lib:  lib,
		cbID: cbID,
	}
	app.handle.Store(h)

	mockCallbackHooks.Store(h, func() {
		ev := AppEvent{Kind: AppEventDispatch}
		_ = dispatchAppEvent(cbID, &ev)
	})
	defer mockCallbackHooks.Delete(h)

	if err := app.Run(); err != nil {
		t.Fatalf("App.Run() failed: %v", err)
	}
	if signalInRunErr != nil || quitInRunErr != nil {
		t.Fatalf("reentrant Signal/Quit inside Run callback failed: signal=%v quit=%v", signalInRunErr, quitInRunErr)
	}
	if !errors.Is(destroyInRunErr, ErrAlreadyRunning) {
		t.Fatalf("Destroy() inside Run callback = %v, want ErrAlreadyRunning", destroyInRunErr)
	}
	if !mock.alive.Load() {
		t.Fatal("App should remain alive after rejected Destroy() inside callback")
	}

	// Step must behave identically.
	destroyInRunErr = nil
	if err := app.Step(); err != nil {
		t.Fatalf("App.Step() failed: %v", err)
	}
	if !errors.Is(destroyInRunErr, ErrAlreadyRunning) {
		t.Fatalf("Destroy() inside Step callback = %v, want ErrAlreadyRunning", destroyInRunErr)
	}

	// Destroy after Run/Step completes must succeed cleanly.
	if err := app.Destroy(); err != nil {
		t.Fatalf("App.Destroy() after Run/Step failed: %v", err)
	}
	if mock.uaf.Load() {
		t.Fatal("unexpected UAF detected")
	}
	_ = unsafe.Sizeof(OwnedBytes{})
}

func TestSharedLibraryAppConcurrentDestroyIntegration(t *testing.T) {
	if os.Getenv("WAYLAND_DISPLAY") == "" && os.Getenv("DISPLAY") == "" {
		t.Skip("WAYLAND_DISPLAY and DISPLAY not set; skipping live .so stress test")
	}
	var candidates []string
	if env := os.Getenv("ZAKOCHAN_LIB"); env != "" {
		candidates = append(candidates, env)
	}
	candidates = append(candidates,
		filepath.Join("..", "..", "target", "release", "libzakochan.so"),
		filepath.Join("..", "..", "target", "debug", "libzakochan.so"),
	)
	var soPath string
	for _, p := range candidates {
		if st, err := os.Stat(p); err == nil && !st.IsDir() {
			abs, err := filepath.Abs(p)
			if err == nil {
				soPath = abs
			} else {
				soPath = p
			}
			break
		}
	}
	if soPath == "" {
		t.Skip("libzakochan.so not found; skipping live integration stress test")
	}

	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	lib, err := Open(soPath)
	if err != nil {
		t.Fatalf("Open(%q) failed: %v", soPath, err)
	}
	defer func() {
		if err := lib.Close(); err != nil {
			t.Errorf("Lib.Close() failed: %v", err)
		}
	}()

	app, err := lib.CreateApp(AppOptions{Name: "zakochan-race-test", AppID: "com.sheyiyuan.zakochan.race"}, Callbacks{})
	if err != nil {
		t.Fatalf("CreateApp failed: %v", err)
	}
	if err := lib.Close(); !errors.Is(err, ErrAlreadyRunning) {
		t.Fatalf("Lib.Close() while App active = %v, want ErrAlreadyRunning", err)
	}

	start := make(chan struct{})
	var wg sync.WaitGroup
	for w := range 8 {
		wg.Add(1)
		go func(id int) {
			defer wg.Done()
			<-start
			for i := range 100 {
				switch (id + i) % 5 {
				case 0:
					_ = app.IsMainThread()
				case 1:
					if err := app.Signal(); err != nil && !errors.Is(err, ErrClosed) {
						t.Errorf("Signal err: %v", err)
					}
				case 2:
					if err := app.Wake(); err != nil && !errors.Is(err, ErrClosed) {
						t.Errorf("Wake err: %v", err)
					}
				case 3:
					if err := app.PortalOpenURI(""); err != nil &&
						!errors.Is(err, ErrClosed) &&
						!errors.Is(err, ErrInvalidArg) &&
						!errors.Is(err, ErrWrongThread) {
						t.Errorf("PortalOpenURI err: %v", err)
					}
				case 4:
					if _, err := app.ClipboardFormats(); err != nil &&
						!errors.Is(err, ErrClosed) &&
						!errors.Is(err, ErrWrongThread) {
						t.Errorf("ClipboardFormats err: %v", err)
					}
				}
			}
		}(w)
	}
	close(start)
	runtime.Gosched()
	if err := app.Destroy(); err != nil {
		t.Fatalf("App.Destroy() failed: %v", err)
	}
	wg.Wait()
}
