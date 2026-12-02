package main

import (
	"fmt"
	"io"
	"net/http"
	"slices"
	"strings"
	"sync"
	"time"
)

var (
	relayMetricOperations = [...]string{"run_start", "run_message", "other"}
	relayMetricOutcomes   = [...]string{
		"ok", "offline", "dispatch_timeout", "response_timeout", "transport_error",
		"desktop_error", "rejected", "client_canceled", "upload_timeout", "upload_error", "other",
	}
	relayMetricPhases  = [...]string{"upload", "dispatch", "response", "other"}
	relayMetricReasons = [...]string{
		"read_timeout", "read_closed", "read_error", "write_timeout", "write_closed", "write_error",
		"invalid_frame", "peer_closed", "replaced", "revoked",
		"peer_heartbeat_timeout", "peer_read_idle_timeout", "peer_reader_closed", "peer_local_stop", "peer_write_error",
		"other",
	}
	relayMetricDurationBounds = [...]time.Duration{
		5 * time.Millisecond, 10 * time.Millisecond, 25 * time.Millisecond, 50 * time.Millisecond,
		100 * time.Millisecond, 250 * time.Millisecond, 500 * time.Millisecond,
		time.Second, 2500 * time.Millisecond, 5 * time.Second, 10 * time.Second,
		20 * time.Second, 30 * time.Second, 45 * time.Second, 60 * time.Second,
	}
)

type relayMetricHistogram struct {
	buckets [len(relayMetricDurationBounds)]uint64
	count   uint64
	sum     float64
}

type relayMetricValues struct {
	sends       [len(relayMetricOperations)][len(relayMetricOutcomes)]uint64
	phases      [len(relayMetricPhases)]relayMetricHistogram
	disconnects [len(relayMetricReasons)]uint64
}

type relayMetrics struct {
	connected func() int
	mu        sync.Mutex
	values    relayMetricValues
}

func newRelayMetrics(connected func() int) *relayMetrics {
	return &relayMetrics{connected: connected}
}

func relayMetricLabelIndex(labels []string, value string) int {
	if index := slices.Index(labels, value); index >= 0 {
		return index
	}
	// All label sets end with the fixed fallback so inputs can never introduce labels.
	return len(labels) - 1
}

func (m *relayMetrics) recordSend(operation, outcome string) {
	op := relayMetricLabelIndex(relayMetricOperations[:], operation)
	result := relayMetricLabelIndex(relayMetricOutcomes[:], outcome)
	m.mu.Lock()
	m.values.sends[op][result]++
	m.mu.Unlock()
}

func (m *relayMetrics) observePhase(phase string, duration time.Duration) {
	index := relayMetricLabelIndex(relayMetricPhases[:], phase)
	duration = max(0, duration)
	m.mu.Lock()
	histogram := &m.values.phases[index]
	histogram.count++
	histogram.sum += duration.Seconds()
	for i, bound := range relayMetricDurationBounds {
		if duration <= bound {
			histogram.buckets[i]++
			break
		}
	}
	m.mu.Unlock()
}

func (m *relayMetrics) recordDisconnect(reason string) {
	index := relayMetricLabelIndex(relayMetricReasons[:], reason)
	m.mu.Lock()
	m.values.disconnects[index]++
	m.mu.Unlock()
}

func (m *relayMetrics) ServeHTTP(w http.ResponseWriter, req *http.Request) {
	if req.URL.Path != "/metrics" {
		http.NotFound(w, req)
		return
	}
	if req.Method != http.MethodGet {
		w.Header().Set("Allow", http.MethodGet)
		http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
		return
	}

	m.mu.Lock()
	values := m.values
	m.mu.Unlock()
	connected := 0
	if m.connected != nil {
		connected = m.connected()
	}

	var out strings.Builder
	out.WriteString("# HELP naro_relay_up Whether the Naro relay metrics endpoint is responding.\n")
	out.WriteString("# TYPE naro_relay_up gauge\nnaro_relay_up 1\n")
	out.WriteString("# HELP naro_relay_desktop_websockets Connected desktop WebSockets.\n")
	out.WriteString("# TYPE naro_relay_desktop_websockets gauge\n")
	fmt.Fprintf(&out, "naro_relay_desktop_websockets %d\n", connected)

	out.WriteString("# HELP naro_relay_desktop_sends_total Desktop send attempts by operation and outcome.\n")
	out.WriteString("# TYPE naro_relay_desktop_sends_total counter\n")
	for i, operation := range relayMetricOperations {
		for j, outcome := range relayMetricOutcomes {
			fmt.Fprintf(&out, "naro_relay_desktop_sends_total{operation=%q,outcome=%q} %d\n", operation, outcome, values.sends[i][j])
		}
	}

	out.WriteString("# HELP naro_relay_request_duration_seconds Request time by relay phase in seconds.\n")
	out.WriteString("# TYPE naro_relay_request_duration_seconds histogram\n")
	for i, phase := range relayMetricPhases {
		histogram := values.phases[i]
		var cumulative uint64
		for j, bound := range relayMetricDurationBounds {
			cumulative += histogram.buckets[j]
			fmt.Fprintf(&out, "naro_relay_request_duration_seconds_bucket{phase=%q,le=\"%g\"} %d\n", phase, bound.Seconds(), cumulative)
		}
		fmt.Fprintf(&out, "naro_relay_request_duration_seconds_bucket{phase=%q,le=\"+Inf\"} %d\n", phase, histogram.count)
		fmt.Fprintf(&out, "naro_relay_request_duration_seconds_sum{phase=%q} %g\n", phase, histogram.sum)
		fmt.Fprintf(&out, "naro_relay_request_duration_seconds_count{phase=%q} %d\n", phase, histogram.count)
	}

	out.WriteString("# HELP naro_relay_websocket_disconnects_total Desktop WebSocket disconnects by reason.\n")
	out.WriteString("# TYPE naro_relay_websocket_disconnects_total counter\n")
	for i, reason := range relayMetricReasons {
		fmt.Fprintf(&out, "naro_relay_websocket_disconnects_total{reason=%q} %d\n", reason, values.disconnects[i])
	}

	w.Header().Set("Content-Type", "text/plain; version=0.0.4; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	_, _ = io.WriteString(w, out.String())
}
