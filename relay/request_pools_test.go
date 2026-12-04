package main

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestRequestPoolClassification(t *testing.T) {
	for _, tc := range []struct {
		method, path string
		bytes        int64
		pool         requestPool
	}{
		{"GET", "/api/activity", 0, inventoryPool},
		{"HEAD", "/api/workspace", 0, inventoryPool},
		{"GET", "/api/sessions/claude", 0, inventoryPool},
		{"GET", "/api/conversations/search", 0, historyPool},
		{"GET", "/api/conversations/thread", 0, historyPool},
		{"GET", "/api/runs/run", 0, historyPool},
		{"GET", "/api/runs/run/events", 0, streamPool},
		{"GET", "/api/runs/run/images/0", 0, filesPool},
		{"GET", "/api/models/codex", 0, settingsPool},
		{"GET", "/api/usage", 0, settingsPool},
		{"POST", "/api/runs", wsMaxChunkBytes, messagePool},
		{"POST", "/api/runs/run/messages", wsMaxChunkBytes + 1, uploadPool},
		{"POST", "/api/runs", -1, uploadPool},
		{"POST", "/api/runs/run/messages/message/withdraw", 20, controlPool},
		{"POST", "/api/runs/run/messages/message/steer", 20, controlPool},
		{"POST", "/api/runs/run/stop", 20, controlPool},
		{"POST", "/api/runs/run/approval", 20, controlPool},
		{"POST", "/api/runs/run/answer", 20, controlPool},
		{"POST", "/api/runs/run/attention", 20, inventoryPool},
		{"POST", "/api/conversations/thread/attention", 20, inventoryPool},
		{"POST", "/api/git/action", 20, filesPool},
		{"POST", "/api/pair/complete", 20, otherPool},
	} {
		if got := requestPoolFor(tc.method, tc.path, tc.bytes); got != tc.pool {
			t.Errorf("%s %s (%d bytes) uses pool %s, want %s", tc.method, tc.path, tc.bytes, got, tc.pool)
		}
	}
}

func TestRelayIsolatesDeviceAndGlobalRequestPools(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, session := testUserAndSession(t, r, "github", "request-pools")
	for _, modern := range []bool{true, false} {
		name := "negotiated"
		if !modern {
			name = "legacy"
		}
		t.Run(name, func(t *testing.T) {
			id, key, token := registerTestDevice(t, r, userID, name, name)
			ws, hello := dialTestWSWithPools(t, srv.URL, token, id, key, name, modern)
			defer ws.close()
			if hello.RequestPools != modern {
				t.Fatalf("request pool negotiation = %t, want %t", hello.RequestPools, modern)
			}
			go func() {
				for {
					op, data, err := ws.readFrame()
					if err != nil {
						return
					}
					var msg wsTextMsg
					if op != wsOpText || json.Unmarshal(data, &msg) != nil || msg.Type != "req_start" {
						continue
					}
					ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: msg.ID, Status: 200, ContentType: "application/json"})
					reply, _ := json.Marshal(map[string]requestPool{"pool": msg.RequestPool})
					_ = ws.writeBin(wsBinResChunk, wsBinFlagEOF, msg.ID, reply)
				}
			}()

			dev := r.findDevice(id)
			scope := "/devices/" + id + "/"
			cookie := &http.Cookie{Name: scopedCookieV2, Value: dev.wrapV2(testV2Inner("c1"), scope)}
			request := func(method, endpoint, body string) *httptest.ResponseRecorder {
				t.Helper()
				req := httptest.NewRequest(method, srv.URL+scope+"api"+endpoint, strings.NewReader(body))
				req.Header.Set("Origin", srv.URL)
				req.AddCookie(session)
				req.AddCookie(cookie)
				w := httptest.NewRecorder()
				r.ServeHTTP(w, req)
				return w
			}
			fill := func(slots requestSlots) {
				t.Helper()
				for range cap(slots.active) {
					if !trySlot(slots.active) {
						t.Fatal("request pool was already occupied")
					}
					t.Cleanup(slots.release)
				}
			}
			assertBusy := func(w *httptest.ResponseRecorder, pool requestPool, scope string) {
				t.Helper()
				var payload map[string]string
				if w.Code != http.StatusServiceUnavailable || json.Unmarshal(w.Body.Bytes(), &payload) != nil ||
					payload["code"] != "relay_busy" || payload["request_pool"] != string(pool) || payload["scope"] != scope {
					t.Fatalf("expected %s pool busy at %s, got %d: %s", pool, scope, w.Code, w.Body)
				}
			}
			assertForwarded := func(w *httptest.ResponseRecorder, pool requestPool) {
				t.Helper()
				var payload map[string]requestPool
				if w.Code != http.StatusOK || json.Unmarshal(w.Body.Bytes(), &payload) != nil || payload["pool"] != pool {
					t.Fatalf("expected forwarded request in pool %q, got %d: %s", pool, w.Code, w.Body)
				}
			}

			fill(dev.legacySlots)
			shortMessage := `{"prompt":"hello"}`
			if !modern {
				assertBusy(request("POST", "/runs", shortMessage), messagePool, "device")
				// Legacy peers receive the original wire shape after an ordinary slot opens.
				dev.legacySlots.release()
				defer func() { dev.legacySlots.active <- struct{}{} }()
				assertForwarded(request("POST", "/runs", shortMessage), "")
				return
			}

			fill(dev.pools[inventoryPool])
			fill(dev.pools[uploadPool])
			fill(r.pools[filesPool])
			largeMessage := `{"prompt":"` + strings.Repeat("a", wsMaxChunkBytes) + `"}`
			assertBusy(request("POST", "/runs/run/messages", largeMessage), uploadPool, "device")
			assertBusy(request("GET", "/git/status", ""), filesPool, "relay")
			assertForwarded(request("POST", "/runs", shortMessage), messagePool)
			assertForwarded(request("GET", "/conversations/thread", ""), historyPool)
			assertForwarded(request("POST", "/runs/run/approval", "{}"), controlPool)
			fill(dev.pools[messagePool])
			assertBusy(request("POST", "/runs", shortMessage), messagePool, "device")
			assertForwarded(request("POST", "/runs/run/stop", "{}"), controlPool)
		})
	}
}

func TestCanceledReadDoesNotKeepWaitSlots(t *testing.T) {
	slots := newRequestSlots(1)
	waitBudget := make(chan struct{}, 1)
	if !trySlot(slots.active) {
		t.Fatal("could not occupy request slot")
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if slots.acquire(ctx, waitBudget) || len(slots.waiting) != 0 || len(waitBudget) != 0 {
		t.Fatal("canceled request occupied a slot or left its wait budget reserved")
	}
}
