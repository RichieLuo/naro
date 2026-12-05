package main

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/hex"
	"net/http"
	"sync"
	"time"
)

const (
	shareEventsPath      = "/api/share/events"
	maxShareFeeds        = 32
	maxDeviceShareFeeds  = 4
	maxShareViewers      = 200
	maxTotalShareViewers = 2000
	maxShareEventBytes   = 8 << 20
	maxSharePatches      = 16 // Keep in sync with desktop's checkpoint policy.
)

// Keep one host-produced checkpoint and its bounded suffix. The relay never
// parses the conversation or computes a delta. Slow/new viewers replay this window.
type shareFeeds struct {
	mu      sync.Mutex
	byCode  map[string]*shareFeed
	devices map[string]int
	viewers int
}

type shareFeed struct {
	ctx         context.Context
	cancel      context.CancelFunc
	changed     chan struct{}
	route       TaskShareRoute
	frames      []shareFrame
	patchBytes  int
	version     uint64
	status      int
	viewers     int
	detachTimer *time.Timer
}

func (f *shareFeed) signal() {
	close(f.changed)
	f.changed = make(chan struct{})
}

func (s *shareFeeds) subscribe(key string) (*shareFeed, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.viewers >= maxTotalShareViewers {
		return nil, false
	}
	if feed := s.byCode[key]; feed != nil {
		if feed.viewers >= maxShareViewers {
			return nil, false
		}
		if feed.detachTimer != nil {
			feed.detachTimer.Stop()
			feed.detachTimer = nil
		}
		feed.viewers++
		s.viewers++
		return feed, false
	}
	if len(s.byCode) >= maxShareFeeds {
		return nil, false
	}
	if s.byCode == nil {
		s.byCode = make(map[string]*shareFeed)
		s.devices = make(map[string]int)
	}
	ctx, cancel := context.WithCancel(context.Background())
	feed := &shareFeed{ctx: ctx, cancel: cancel, changed: make(chan struct{}), viewers: 1}
	s.byCode[key] = feed
	s.viewers++
	return feed, true
}

func (s *shareFeeds) remove(key string, feed *shareFeed) {
	if s.byCode[key] != feed {
		return
	}
	delete(s.byCode, key)
	if id := feed.route.DeviceID; id != "" {
		s.devices[id]--
		if s.devices[id] == 0 {
			delete(s.devices, id)
		}
	}
	if feed.detachTimer != nil {
		feed.detachTimer.Stop()
		feed.detachTimer = nil
	}
	feed.cancel()
}

func (s *shareFeeds) unsubscribe(key string, feed *shareFeed) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.viewers--
	feed.viewers--
	if feed.viewers != 0 || s.byCode[key] != feed {
		return
	}
	// Briefly retain a live upstream for reloads and transient network changes.
	var timer *time.Timer
	timer = time.AfterFunc(3*time.Second, func() {
		s.mu.Lock()
		defer s.mu.Unlock()
		if feed.detachTimer == timer && feed.viewers == 0 {
			s.remove(key, feed)
		}
	})
	feed.detachTimer = timer
}

func (s *shareFeeds) reserve(key string, feed *shareFeed, route TaskShareRoute) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.byCode[key] != feed || s.devices[route.DeviceID] >= maxDeviceShareFeeds {
		return false
	}
	feed.route = route
	s.devices[route.DeviceID]++
	return true
}

func (s *shareFeeds) finish(key string, feed *shareFeed, status int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.byCode[key] != feed {
		return
	}
	feed.frames = nil
	feed.status = status
	feed.signal()
	s.remove(key, feed)
}

func (s *shareFeeds) revoke(key string, route TaskShareRoute) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if feed := s.byCode[key]; feed != nil && feed.route == route {
		feed.frames = nil
		feed.status = http.StatusNotFound
		feed.signal()
		s.remove(key, feed)
	}
}

type shareFrame struct {
	version uint64
	wire    []byte
}

// The desktop supplies complete SSE frames. The envelope is checked for framing
// and resource limits only; the payload is never parsed or rewritten here.
func (s *shareFeeds) publish(key string, feed *shareFeed, frame []byte) bool {
	checkpoint := bytes.HasPrefix(frame, []byte("event: snapshot\ndata: "))
	if !checkpoint && !bytes.HasPrefix(frame, []byte("event: patch\ndata: ")) {
		return false
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.byCode[key] != feed {
		return false
	}
	if checkpoint {
		feed.frames = nil
		feed.patchBytes = 0
	} else {
		if len(feed.frames) == 0 || len(feed.frames) > maxSharePatches || feed.patchBytes+len(frame) > len(feed.frames[0].wire) {
			return false
		}
		feed.patchBytes += len(frame)
	}
	feed.version++
	feed.frames = append(feed.frames, shareFrame{version: feed.version, wire: bytes.Clone(frame)})
	feed.signal()
	return true
}

func (s *shareFeeds) view(feed *shareFeed, version uint64) ([]shareFrame, int, <-chan struct{}) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(feed.frames) == 0 || version == feed.version {
		return nil, feed.status, feed.changed
	}
	// A viewer older than the current checkpoint starts at that checkpoint.
	first := feed.frames[0].version
	if version >= first {
		return feed.frames[version-first+1:], feed.status, feed.changed
	}
	return feed.frames, feed.status, feed.changed
}

func (r *relay) shareEvents(w http.ResponseWriter, req *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Robots-Tag", "noindex, nofollow")
	if req.Method != http.MethodGet {
		w.Header().Set("Allow", "GET")
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	if !r.shareLimiter.allow(r.clientIP(req)) {
		w.WriteHeader(http.StatusTooManyRequests)
		return
	}
	token := req.Header.Get("X-Naro-Share-Token")
	if req.URL.RawQuery != "" || req.ContentLength != 0 || len(req.Header.Values("X-Naro-Share-Token")) != 1 || !validShareCode(token) {
		w.WriteHeader(http.StatusNotFound)
		return
	}
	key := sha256Hex(token)
	feed, start := r.shareFeeds.subscribe(key)
	if feed == nil {
		w.WriteHeader(http.StatusServiceUnavailable)
		return
	}
	defer r.shareFeeds.unsubscribe(key, feed)
	if start {
		go r.runShareFeed(key, token, feed)
	}
	heartbeat := time.NewTicker(15 * time.Second)
	defer heartbeat.Stop()
	var version uint64
	opened := false
	control := http.NewResponseController(w)
	for {
		frames, status, changed := r.shareFeeds.view(feed, version)
		if status != 0 {
			if !opened {
				w.WriteHeader(status)
			} else if status == http.StatusNotFound {
				_ = writeShareFrame(w, control, []byte("event: revoked\ndata: {}\n\n"))
			}
			return
		}
		if len(frames) != 0 {
			if !opened {
				w.Header().Set("Content-Type", "text/event-stream")
				w.Header().Set("X-Accel-Buffering", "no")
				opened = true
			}
			// Recheck the current window after each write so slow viewers don't
			// retain an outdated queue, and revocation preempts pending frames.
			frame := frames[0]
			if !writeShareFrame(w, control, frame.wire) {
				return
			}
			version = frame.version
			continue
		}
		select {
		case <-req.Context().Done():
			return
		case <-changed:
		case <-heartbeat.C:
			if opened {
				_ = control.SetWriteDeadline(time.Now().Add(10 * time.Second))
				if _, err := w.Write([]byte(": keepalive\n\n")); err != nil || control.Flush() != nil {
					return
				}
			}
		}
	}
}

func writeShareFrame(w http.ResponseWriter, control *http.ResponseController, frame []byte) bool {
	_ = control.SetWriteDeadline(time.Now().Add(10 * time.Second))
	_, err := w.Write(frame)
	return err == nil && control.Flush() == nil
}

func (r *relay) runShareFeed(key, token string, feed *shareFeed) {
	status := http.StatusServiceUnavailable
	defer func() { r.shareFeeds.finish(key, feed, status) }()
	route, found, err := r.store.LookupTaskShare(key)
	if err != nil {
		return
	}
	if !found {
		status = http.StatusNotFound
		return
	}
	if !r.shareFeeds.reserve(key, feed, route) {
		return
	}
	target := r.findDevice(route.DeviceID)
	if target == nil || target.ownerID != route.OwnerID {
		return
	}
	ws := target.currentWS()
	if ws == nil {
		return
	}
	var id [16]byte
	if _, err := rand.Read(id[:]); err != nil {
		return
	}
	work := command{ID: hex.EncodeToString(id[:]), Method: http.MethodGet, Path: shareEventsPath, ShareToken: token, Stream: true}
	// Share feeds have separate admission limits on the relay and the host.
	job := &waiting{work: work, context: feed.ctx, session: ws, wsHead: make(chan wsResponseHead, 1),
		wsStreamStart: make(chan struct{}, 1), wsStream: make(chan []byte, 256), wsClosed: make(chan struct{})}
	target.mu.Lock()
	if target.ws != ws || !ws.isOpen() {
		target.mu.Unlock()
		return
	}
	target.waiting[work.ID] = job
	target.mu.Unlock()
	defer func() {
		ws.sendCancel(work.ID)
		target.mu.Lock()
		delete(target.waiting, work.ID)
		target.mu.Unlock()
	}()
	ctx, cancel := context.WithTimeout(feed.ctx, r.wsRequestTimeout)
	defer cancel()
	if err := ws.dispatch(ctx, job, id); err != nil {
		return
	}
	select {
	case <-job.wsStreamStart:
	case head := <-job.wsHead:
		if head.status == http.StatusNotFound {
			status = http.StatusNotFound
		}
		return
	case <-job.wsClosed:
		return
	case <-ctx.Done():
		return
	}
	idle := time.NewTimer(35 * time.Second)
	defer idle.Stop()
	var pending []byte
	ack := 0
	for {
		select {
		case <-feed.ctx.Done():
			return
		case <-idle.C:
			return
		case chunk, ok := <-job.wsStream:
			if !ok {
				return
			}
			idle.Reset(35 * time.Second)
			job.consumeWSStreamBytes(len(chunk))
			ack += len(chunk)
			if ack >= wsStreamAckStep {
				ws.sendAck(work.ID, ack)
				ack = 0
			}
			pending = append(pending, chunk...)
			for {
				end := bytes.Index(pending, []byte("\n\n"))
				if end < 0 {
					break
				}
				if end > maxShareEventBytes {
					return
				}
				frame := pending[:end+2]
				pending = pending[end+2:]
				if bytes.HasPrefix(frame, []byte(":")) {
					continue
				}
				if bytes.Equal(frame, []byte("event: revoked\ndata: {}\n\n")) {
					status = http.StatusNotFound
					return
				}
				if !r.shareFeeds.publish(key, feed, frame) {
					return
				}
			}
			if len(pending) > maxShareEventBytes {
				return
			}
			if len(pending) == 0 {
				pending = nil
			}
		}
	}
}
