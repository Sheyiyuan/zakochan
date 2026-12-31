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

	"github.com/ebitengine/purego"
)

type mockNativeApp struct {
	alive atomic.Bool
	uaf   atomic.Bool
}

var (
	mockCBOnce       sync.Once
	mockDestroyFn    uintptr
	mockIsMainFn     uintptr
	mockThreadSafeFn uintptr
	mockAppRegistry  sync.Map // uintptr -> *mockNativeApp
	mockNextHandle   atomic.Uintptr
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
	})
}

func TestAppDestroyConcurrentThreadSafeNoRaceOrUAF(t *testing.T) {
	ensureMockNativeFns()

	for iter := range 64 {
		lib := &Lib{
			handle:     1, // non-zero sentinel for Close() activeApps check
			activeApps: 1,
			syms: symbols{
				appDestroy:      mockDestroyFn,
				appIsMainThread: mockIsMainFn,
				appSignal:       mockThreadSafeFn,
				appWake:         mockThreadSafeFn,
				appQuit:         mockThreadSafeFn,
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
					switch (id + i) % 4 {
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
	}
}

func TestSharedLibraryAppConcurrentDestroyIntegration(t *testing.T) {
	if os.Getenv("WAYLAND_DISPLAY") == "" {
		t.Skip("WAYLAND_DISPLAY not set; skipping live Wayland .so stress test")
	}
	candidates := []string{
		filepath.Join("..", "..", "target", "release", "libzakochan.so"),
		filepath.Join("..", "..", "target", "debug", "libzakochan.so"),
	}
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
	for w := range 6 {
		wg.Add(1)
		go func(id int) {
			defer wg.Done()
			<-start
			for i := range 100 {
				switch (id + i) % 3 {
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
