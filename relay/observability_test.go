package main

import (
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestRelayHealthAndPrivateMetrics(t *testing.T) {
	r, err := newRelay("http://127.0.0.1:7319")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(r.store.Close)
	for _, check := range []struct {
		method, path string
		status       int
	}{
		{http.MethodGet, "/healthz", http.StatusOK},
		{http.MethodHead, "/healthz", http.StatusOK},
		{http.MethodPost, "/healthz", http.StatusMethodNotAllowed},
		{http.MethodGet, "/metrics", http.StatusNotFound},
	} {
		w := httptest.NewRecorder()
		r.ServeHTTP(w, httptest.NewRequest(check.method, r.origin+check.path, nil))
		if w.Code != check.status {
			t.Fatalf("%s %s = %d, expected %d", check.method, check.path, w.Code, check.status)
		}
		if check.path == "/healthz" && check.method == http.MethodGet &&
			strings.TrimSpace(w.Body.String()) != `{"status":"ok"}` {
			t.Fatalf("invalid health response: %q", w.Body.String())
		}
	}

	if listener, _, err := metricsListener("0.0.0.0:0", "", r.metrics); err == nil {
		listener.Close()
		t.Fatal("non-loopback metrics listener allowed without auth")
	}
	listener, server, err := metricsListener("127.0.0.1:0", "test-metrics-token", r.metrics)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = server.Close() })
	go func() { _ = server.Serve(listener) }()
	client := &http.Client{Timeout: 2 * time.Second}
	for _, authorization := range []string{"", "Bearer incorrect", "Bearer test-metrics-token"} {
		req, err := http.NewRequest(http.MethodGet, "http://"+listener.Addr().String()+"/metrics", nil)
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("Authorization", authorization)
		res, err := client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		body, err := io.ReadAll(res.Body)
		res.Body.Close()
		if err != nil {
			t.Fatal(err)
		}
		if authorization == "Bearer test-metrics-token" {
			if res.StatusCode != http.StatusOK || !strings.Contains(string(body), "naro_relay_up 1") {
				t.Fatalf("authorized metrics request failed: %d %q", res.StatusCode, body)
			}
		} else if res.StatusCode != http.StatusUnauthorized || len(body) != 0 {
			t.Fatalf("metrics were served to an unauthorized client: %d %q", res.StatusCode, body)
		}
	}
}

func TestRelayWebSocketCloseUpdatesMetrics(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, _ := testUserAndSession(t, r, "github", "ws-metrics-user")
	id, key, token := registerTestDevice(t, r, userID, "ws-metrics-desktop", "Test Desktop")
	ws, _ := dialTestWS(t, srv.URL, token, id, key, "Test Desktop")
	defer ws.close()
	_ = ws.conn.SetReadDeadline(time.Now().Add(2 * time.Second))
	if err := ws.writeMasked(wsOpPing, nil); err != nil {
		t.Fatal(err)
	}
	if opcode, _, err := ws.readFrame(); err != nil || opcode != wsOpPong {
		t.Fatalf("expected pong after attaching desktop, got opcode %d, error %v", opcode, err)
	}
	if r.activeWSCount() != 1 {
		t.Fatal("connected desktop was missing from the gauge")
	}
	if err := ws.writeMasked(wsOpClose, append([]byte{0x03, 0xe8}, "heartbeat_timeout"...)); err != nil {
		t.Fatal(err)
	}
	if opcode, _, err := ws.readFrame(); err != nil || opcode != wsOpClose {
		t.Fatalf("expected server close after reported heartbeat timeout, got opcode %d, error %v", opcode, err)
	}
	w := httptest.NewRecorder()
	r.metrics.ServeHTTP(w, httptest.NewRequest(http.MethodGet, "/metrics", nil))
	for _, line := range []string{
		"naro_relay_desktop_websockets 0\n",
		`naro_relay_websocket_disconnects_total{reason="peer_heartbeat_timeout"} 1` + "\n",
	} {
		if !strings.Contains(w.Body.String(), line) {
			t.Fatalf("expected metrics line %q", line)
		}
	}
}
