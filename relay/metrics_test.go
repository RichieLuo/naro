package main

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestRelayMetricsExposition(t *testing.T) {
	var connected atomic.Int32
	metrics := newRelayMetrics(func() int { return int(connected.Load()) })
	connected.Store(2)
	metrics.recordSend("run_start", "offline")
	metrics.recordSend("run_start", "offline")
	metrics.recordSend("run_message", "ok")
	metrics.recordSend("unrecognized-operation", "unexpected-outcome")
	metrics.observePhase("dispatch", 2*time.Millisecond)
	metrics.observePhase("dispatch", 23*time.Millisecond)
	metrics.observePhase("dispatch", 61*time.Second)
	metrics.observePhase("unexpected-phase", time.Second)
	metrics.recordDisconnect("peer_heartbeat_timeout")
	metrics.recordDisconnect("write_timeout")
	metrics.recordDisconnect("unexpected-reason")

	rec := httptest.NewRecorder()
	metrics.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/metrics", nil))
	if rec.Code != http.StatusOK || rec.Header().Get("Content-Type") != "text/plain; version=0.0.4; charset=utf-8" {
		t.Fatalf("invalid metrics response: status %d, headers %v", rec.Code, rec.Header())
	}
	body := rec.Body.String()
	for _, line := range []string{
		"# TYPE naro_relay_up gauge\n",
		"naro_relay_up 1\n",
		"naro_relay_desktop_websockets 2\n",
		"# TYPE naro_relay_desktop_sends_total counter\n",
		"naro_relay_desktop_sends_total{operation=\"run_start\",outcome=\"offline\"} 2\n",
		"naro_relay_desktop_sends_total{operation=\"run_message\",outcome=\"ok\"} 1\n",
		"naro_relay_desktop_sends_total{operation=\"other\",outcome=\"other\"} 1\n",
		"# TYPE naro_relay_request_duration_seconds histogram\n",
		"naro_relay_request_duration_seconds_bucket{phase=\"dispatch\",le=\"0.005\"} 1\n",
		"naro_relay_request_duration_seconds_bucket{phase=\"dispatch\",le=\"0.025\"} 2\n",
		"naro_relay_request_duration_seconds_bucket{phase=\"dispatch\",le=\"60\"} 2\n",
		"naro_relay_request_duration_seconds_bucket{phase=\"dispatch\",le=\"+Inf\"} 3\n",
		"naro_relay_request_duration_seconds_sum{phase=\"dispatch\"} 61.025\n",
		"naro_relay_request_duration_seconds_count{phase=\"dispatch\"} 3\n",
		"naro_relay_request_duration_seconds_count{phase=\"other\"} 1\n",
		"naro_relay_websocket_disconnects_total{reason=\"peer_heartbeat_timeout\"} 1\n",
		"naro_relay_websocket_disconnects_total{reason=\"write_timeout\"} 1\n",
		"naro_relay_websocket_disconnects_total{reason=\"other\"} 1\n",
	} {
		if !strings.Contains(body, line) {
			t.Errorf("missing metric line %q", line)
		}
	}
	if strings.Contains(body, "unexpected-") || strings.Contains(body, "unrecognized-") {
		t.Error("unknown operation, outcome, phase, or reason appeared as a metric label")
	}

	connected.Store(0)
	rec = httptest.NewRecorder()
	metrics.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/metrics", nil))
	if !strings.Contains(rec.Body.String(), "naro_relay_desktop_websockets 0\n") {
		t.Error("scrape did not use the current connected WebSocket count")
	}
}

func TestRelayMetricsOnlyServesMetrics(t *testing.T) {
	metrics := newRelayMetrics(nil)
	for _, test := range []struct {
		method string
		path   string
		status int
	}{
		{http.MethodGet, "/", http.StatusNotFound},
		{http.MethodGet, "/api/access", http.StatusNotFound},
		{http.MethodPost, "/metrics", http.StatusMethodNotAllowed},
	} {
		rec := httptest.NewRecorder()
		metrics.ServeHTTP(rec, httptest.NewRequest(test.method, test.path, nil))
		if rec.Code != test.status {
			t.Errorf("%s %s returned %d, want %d", test.method, test.path, rec.Code, test.status)
		}
	}
}

func TestRelayMetricsConcurrentScrape(t *testing.T) {
	metrics := newRelayMetrics(nil)
	var wg sync.WaitGroup
	for range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for range 10 {
				metrics.recordSend("run_start", "ok")
				metrics.observePhase("response", time.Millisecond)
				metrics.recordDisconnect("read_closed")
				metrics.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest(http.MethodGet, "/metrics", nil))
			}
		}()
	}
	wg.Wait()
	rec := httptest.NewRecorder()
	metrics.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/metrics", nil))
	for _, line := range []string{
		"naro_relay_desktop_sends_total{operation=\"run_start\",outcome=\"ok\"} 40\n",
		"naro_relay_request_duration_seconds_count{phase=\"response\"} 40\n",
		"naro_relay_websocket_disconnects_total{reason=\"read_closed\"} 40\n",
	} {
		if !strings.Contains(rec.Body.String(), line) {
			t.Errorf("missing metric line %q", line)
		}
	}
}
