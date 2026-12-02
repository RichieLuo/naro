package main

import (
	"context"
	"errors"
	"sync"
	"time"
)

const (
	wsRequestWindowMax     = 256 << 10
	wsRequestTransferRate  = 32 << 10
	wsRequestTransferFloor = 15 * time.Second
	wsRequestTransferLimit = 3 * time.Minute
)

func negotiatedWSRequestWindow(offered int) int {
	if offered < wsMaxChunkBytes {
		return 0
	}
	return min(offered, wsRequestWindowMax)
}

func wsRequestTransferTimeout(size int) time.Duration {
	return min(wsRequestTransferLimit, wsRequestTransferFloor+time.Duration(size)*time.Second/wsRequestTransferRate)
}

func (s *wsSession) usesUploadWindow(size int) bool {
	return s.uploads != nil && size > wsMaxChunkBytes
}

type wsUploadWindow struct {
	mu       sync.Mutex
	limit    int
	inFlight int
	pending  map[string]*wsRequestUpload
	changed  chan struct{}
}

type wsRequestUpload struct {
	window      *wsUploadWindow
	id          string
	outstanding int
	written     int
	responded   bool
	finished    bool
}

func newWSUploadWindow(limit int) *wsUploadWindow {
	if limit == 0 {
		return nil
	}
	return &wsUploadWindow{limit: limit, pending: make(map[string]*wsRequestUpload), changed: make(chan struct{})}
}

func (w *wsUploadWindow) start(id string) *wsRequestUpload {
	w.mu.Lock()
	defer w.mu.Unlock()
	upload := &wsRequestUpload{window: w, id: id}
	w.pending[id] = upload
	return upload
}

func (w *wsUploadWindow) acknowledge(id string, size int) {
	w.mu.Lock()
	defer w.mu.Unlock()
	upload := w.pending[id]
	if upload == nil || size <= 0 || size > upload.written {
		return
	}
	upload.written -= size
	upload.outstanding -= size
	w.inFlight -= size
	w.notify()
}

func (w *wsUploadWindow) responseStarted(id string) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if upload := w.pending[id]; upload != nil && !upload.responded {
		upload.responded = true
		w.notify()
	}
}

func (w *wsUploadWindow) notify() {
	close(w.changed)
	w.changed = make(chan struct{})
}

// A positive size reserves space across the connection. Zero waits for every
// queued chunk of this request to be consumed. An early response ends either wait.
func (u *wsRequestUpload) wait(ctx context.Context, sessionDone, requestDone <-chan struct{}, size int) (bool, error) {
	w := u.window
	for {
		select {
		case <-ctx.Done():
			return false, ctx.Err()
		case <-sessionDone:
			return false, errors.New("ws session closed")
		case <-requestDone:
			return false, errors.New("ws request aborted")
		default:
		}

		w.mu.Lock()
		if u.responded || (size == 0 && u.outstanding == 0) {
			w.mu.Unlock()
			return false, nil
		}
		if size > 0 && size <= w.limit-w.inFlight {
			u.outstanding += size
			w.inFlight += size
			w.mu.Unlock()
			return true, nil
		}
		changed := w.changed
		w.mu.Unlock()

		select {
		case <-changed:
		case <-ctx.Done():
			return false, ctx.Err()
		case <-sessionDone:
			return false, errors.New("ws session closed")
		case <-requestDone:
			return false, errors.New("ws request aborted")
		}
	}
}

func (u *wsRequestUpload) beginWrite(size int) bool {
	u.window.mu.Lock()
	defer u.window.mu.Unlock()
	if u.finished || u.responded {
		return false
	}
	u.written += size
	return true
}

func (u *wsRequestUpload) finish() {
	w := u.window
	w.mu.Lock()
	defer w.mu.Unlock()
	u.finished = true
	w.inFlight -= u.outstanding
	delete(w.pending, u.id)
	w.notify()
}
