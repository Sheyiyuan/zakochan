package zakochan

import (
	"errors"
	"fmt"
)

// Sentinel errors corresponding to ZakoStatus codes and binding lifecycle states.
var (
	ErrInvalidArg          = errors.New("zakochan: invalid argument")
	ErrWrongThread         = errors.New("zakochan: wrong thread")
	ErrNotFound            = errors.New("zakochan: not found")
	ErrUnsupported         = errors.New("zakochan: unsupported")
	ErrNotImplemented      = errors.New("zakochan: not implemented")
	ErrBackend             = errors.New("zakochan: backend error")
	ErrABIMismatch         = errors.New("zakochan: ABI mismatch")
	ErrAlreadyRunning      = errors.New("zakochan: already running")
	ErrClosed              = errors.New("zakochan: handle closed")
	ErrUnsupportedPlatform = errors.New("zakochan: unsupported platform (requires linux amd64/arm64/loong64)")
)

// String returns the C ABI constant name for s.
func (s Status) String() string {
	switch s {
	case StatusOK:
		return "ZAKO_OK"
	case StatusInvalidArg:
		return "ZAKO_ERR_INVALID_ARG"
	case StatusWrongThread:
		return "ZAKO_ERR_WRONG_THREAD"
	case StatusNotFound:
		return "ZAKO_ERR_NOT_FOUND"
	case StatusUnsupported:
		return "ZAKO_ERR_UNSUPPORTED"
	case StatusNotImplemented:
		return "ZAKO_ERR_NOT_IMPLEMENTED"
	case StatusBackend:
		return "ZAKO_ERR_BACKEND"
	case StatusABIMismatch:
		return "ZAKO_ERR_ABI_MISMATCH"
	case StatusAlreadyRunning:
		return "ZAKO_ERR_ALREADY_RUNNING"
	default:
		return fmt.Sprintf("ZakoStatus(%d)", int32(s))
	}
}

// Err converts s into a Go error (nil for StatusOK).
func (s Status) Err() error {
	return statusError("", s)
}

// StatusError wraps a non-OK ZakoStatus returned by a C ABI function.
// Use errors.Is with ErrInvalidArg, ErrWrongThread, etc. to classify it.
type StatusError struct {
	Op     string
	Status Status
}

func (e *StatusError) Error() string {
	if e == nil {
		return "<nil>"
	}
	if e.Op != "" {
		return fmt.Sprintf("zakochan: %s failed: %s (%d)", e.Op, e.Status.String(), int32(e.Status))
	}
	return fmt.Sprintf("zakochan: %s (%d)", e.Status.String(), int32(e.Status))
}

func (e *StatusError) Unwrap() error {
	if e == nil {
		return nil
	}
	switch e.Status {
	case StatusInvalidArg:
		return ErrInvalidArg
	case StatusWrongThread:
		return ErrWrongThread
	case StatusNotFound:
		return ErrNotFound
	case StatusUnsupported:
		return ErrUnsupported
	case StatusNotImplemented:
		return ErrNotImplemented
	case StatusBackend:
		return ErrBackend
	case StatusABIMismatch:
		return ErrABIMismatch
	case StatusAlreadyRunning:
		return ErrAlreadyRunning
	default:
		return nil
	}
}

func statusError(op string, s Status) error {
	if s == StatusOK {
		return nil
	}
	return &StatusError{Op: op, Status: s}
}
