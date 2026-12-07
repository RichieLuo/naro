package main

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"testing"
	"time"
)

type testWSClient struct {
	conn net.Conn
	br   *bufio.Reader
	mu   sync.Mutex
}

func dialTestWS(t *testing.T, serverURL, token, deviceID string, deviceKey [32]byte, name string, window ...int) (*testWSClient, wsTextMsg) {
	t.Helper()
	return dialTestWSWithPools(t, serverURL, token, deviceID, deviceKey, name, true, window...)
}

func dialTestWSWithPools(t *testing.T, serverURL, token, deviceID string, deviceKey [32]byte, name string, requestPools bool, window ...int) (*testWSClient, wsTextMsg) {
	t.Helper()
	u, err := url.Parse(serverURL)
	if err != nil {
		t.Fatal(err)
	}
	conn, err := net.DialTimeout("tcp", u.Host, 3*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	key := base64.StdEncoding.EncodeToString([]byte("0123456789abcdef"))
	req := fmt.Sprintf(
		"GET /relay/devices/%s/ws HTTP/1.1\r\n"+
			"Host: %s\r\n"+
			"Authorization: Bearer %s\r\n"+
			"X-Naro-Device-Key: %s\r\n"+
			"Connection: Upgrade\r\n"+
			"Upgrade: websocket\r\n"+
			"Sec-WebSocket-Version: 13\r\n"+
			"Sec-WebSocket-Key: %s\r\n\r\n",
		deviceID, u.Host, token, hex.EncodeToString(deviceKey[:]), key,
	)
	if _, err := conn.Write([]byte(req)); err != nil {
		conn.Close()
		t.Fatal(err)
	}
	br := bufio.NewReader(conn)
	resp, err := http.ReadResponse(br, &http.Request{Method: http.MethodGet})
	if err != nil {
		conn.Close()
		t.Fatal(err)
	}
	if resp.StatusCode != http.StatusSwitchingProtocols {
		conn.Close()
		t.Fatalf("expected 101 Switching Protocols, got %d", resp.StatusCode)
	}
	if resp.Header.Get("Sec-WebSocket-Accept") != wsAcceptKey(key) {
		conn.Close()
		t.Fatalf("bad Sec-WebSocket-Accept: %q", resp.Header.Get("Sec-WebSocket-Accept"))
	}
	c := &testWSClient{conn: conn, br: br}
	hello := wsTextMsg{Type: "hello", Name: name, Streaming: true, Protocol: 1, RequestPools: requestPools}
	if len(window) > 0 {
		hello.RequestWindow = window[0]
	}
	c.writeJSON(t, hello)
	op, payload, err := c.readFrame()
	if err != nil || op != wsOpText {
		conn.Close()
		t.Fatalf("failed to read hello_ack: op=%d err=%v", op, err)
	}
	var ack wsTextMsg
	if err := json.Unmarshal(payload, &ack); err != nil || ack.Type != "hello_ack" {
		conn.Close()
		t.Fatalf("unexpected hello_ack: %s", string(payload))
	}
	return c, ack
}

func (c *testWSClient) close() {
	_ = c.conn.Close()
}

func (c *testWSClient) writeMasked(opcode byte, payload []byte) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	mask := [4]byte{0x12, 0x34, 0x56, 0x78}
	var hdr [14]byte
	hdr[0] = 0x80 | (opcode & 0x0f)
	n := len(payload)
	hlen := 2
	switch {
	case n <= 125:
		hdr[1] = 0x80 | byte(n)
	case n <= 65535:
		hdr[1] = 0x80 | 126
		binary.BigEndian.PutUint16(hdr[2:4], uint16(n))
		hlen = 4
	default:
		hdr[1] = 0x80 | 127
		binary.BigEndian.PutUint64(hdr[2:10], uint64(n))
		hlen = 10
	}
	copy(hdr[hlen:hlen+4], mask[:])
	hlen += 4
	if _, err := c.conn.Write(hdr[:hlen]); err != nil {
		return err
	}
	if n > 0 {
		masked := make([]byte, n)
		for i := range payload {
			masked[i] = payload[i] ^ mask[i&3]
		}
		if _, err := c.conn.Write(masked); err != nil {
			return err
		}
	}
	return nil
}

func (c *testWSClient) writeJSON(t *testing.T, msg wsTextMsg) {
	t.Helper()
	raw, err := json.Marshal(msg)
	if err != nil {
		t.Fatal(err)
	}
	if err := c.writeMasked(wsOpText, raw); err != nil {
		t.Fatal(err)
	}
}

func (c *testWSClient) writeBin(kind, flags byte, hexID string, data []byte) error {
	rawID, err := hex.DecodeString(hexID)
	if err != nil || len(rawID) != 16 {
		return fmt.Errorf("bad id")
	}
	buf := make([]byte, wsBinHeaderLen+len(data))
	buf[0] = kind
	buf[1] = flags
	copy(buf[2:18], rawID)
	copy(buf[18:], data)
	return c.writeMasked(wsOpBinary, buf)
}

func (c *testWSClient) readFrame() (byte, []byte, error) {
	_ = c.conn.SetReadDeadline(time.Now().Add(5 * time.Second))
	var hdr [2]byte
	if _, err := io.ReadFull(c.br, hdr[:]); err != nil {
		return 0, nil, err
	}
	op := hdr[0] & 0x0f
	length := uint64(hdr[1] & 0x7f)
	if length == 126 {
		var ext [2]byte
		if _, err := io.ReadFull(c.br, ext[:]); err != nil {
			return 0, nil, err
		}
		length = uint64(binary.BigEndian.Uint16(ext[:]))
	} else if length == 127 {
		var ext [8]byte
		if _, err := io.ReadFull(c.br, ext[:]); err != nil {
			return 0, nil, err
		}
		length = binary.BigEndian.Uint64(ext[:])
	}
	payload := make([]byte, length)
	if length > 0 {
		if _, err := io.ReadFull(c.br, payload); err != nil {
			return 0, nil, err
		}
	}
	return op, payload, nil
}

func liveRelayForTest(t *testing.T, readTimeout ...time.Duration) (*relay, *httptest.Server) {
	t.Helper()
	var r *relay
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		r.ServeHTTP(w, req)
	}))
	var err error
	r, err = newRelayWithOptions(srv.URL, relayOptions{AllowMemoryStore: true})
	if err != nil {
		srv.Close()
		t.Fatal(err)
	}
	t.Cleanup(r.store.Close)
	// Relax rate limits for high-concurrency stress tests unless specifically testing rate limiting.
	r.wsLimiter = newRateLimiter(1000, time.Minute)
	r.registerLimiter = newRateLimiter(1000, time.Minute)
	r.pairLimiter = newRateLimiter(1000, time.Minute)
	if len(readTimeout) > 0 {
		r.wsReadTimeout = readTimeout[0]
	}
	t.Cleanup(srv.Close)
	return r, srv
}

func testUserAndSession(t *testing.T, r *relay, provider, subject string) (string, *http.Cookie) {
	t.Helper()
	userID, _, err := r.store.FindOrCreateUserByIdentity(provider, subject)
	if err != nil {
		t.Fatal(err)
	}
	rawToken, _, err := r.store.CreateSession(userID, provider)
	if err != nil {
		t.Fatal(err)
	}
	return userID, &http.Cookie{Name: sessionCookieName, Value: rawToken}
}

func registerTestDevice(t *testing.T, r *relay, userID, seed, name string) (string, [32]byte, string) {
	t.Helper()
	devID, devKey := testDeviceIdentity(seed)
	relayToken, _, err := r.store.RegisterDevice(userID, devID, name)
	if err != nil {
		t.Fatal(err)
	}
	return devID, devKey, relayToken
}

func testDeviceIdentity(seed string) (string, [32]byte) {
	key := sha256.Sum256([]byte(seed))
	digest := sha256.Sum256(key[:])
	return hex.EncodeToString(digest[:16]), key
}

func testV2Inner(clientID string) string {
	return fmt.Sprintf("v2.%s.1.%d.nonce123.%s", clientID, time.Now().Add(time.Hour).Unix(), strings.Repeat("a", 64))
}

func TestAnonymousUploadDoesNotReachDesktop(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, userCookie := testUserAndSession(t, r, "github", "u-anon")
	devID, devKey, relayToken := registerTestDevice(t, r, userID, "anon-device", "主机")
	ws, _ := dialTestWS(t, srv.URL, relayToken, devID, devKey, "主机")
	defer ws.close()

	// Unauthenticated -> 401
	req, _ := http.NewRequest(http.MethodPost, srv.URL+"/devices/"+devID+"/api/runs", strings.NewReader("{}"))
	req.Header.Set("Origin", srv.URL)
	req.AddCookie(&http.Cookie{Name: scopedCookieV2, Value: "forged"})
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401 for unauthenticated request, got %d", resp.StatusCode)
	}

	// Authenticated owner but unpaired / forged device cookie -> 401
	req2, _ := http.NewRequest(http.MethodPost, srv.URL+"/devices/"+devID+"/api/runs", strings.NewReader("{}"))
	req2.Header.Set("Origin", srv.URL)
	req2.AddCookie(userCookie)
	req2.AddCookie(&http.Cookie{Name: scopedCookieV2, Value: "forged"})
	resp2, err := http.DefaultClient.Do(req2)
	if err != nil {
		t.Fatal(err)
	}
	resp2.Body.Close()
	if resp2.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401 for forged device cookie, got %d", resp2.StatusCode)
	}

	_ = ws.conn.SetReadDeadline(time.Now().Add(150 * time.Millisecond))
	var hdr [2]byte
	if _, err := io.ReadFull(ws.br, hdr[:]); err == nil {
		t.Fatal("unpaired request reached desktop WSS session")
	}
}

func TestWSHandshakeAuthUpgradeAndLegacyEndpointsRemoved(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, userCookie := testUserAndSession(t, r, "google", "u-auth")
	devID, devKey, relayToken := registerTestDevice(t, r, userID, "auth-device", "主机 A")
	_, wrongKey := testDeviceIdentity("other-device")

	// Wrong/shared legacy bearer -> 401
	req, _ := http.NewRequest(http.MethodGet, srv.URL+"/relay/devices/"+devID+"/ws", nil)
	req.Header.Set("Authorization", "Bearer "+strings.Repeat("y", 64))
	req.Header.Set("X-Naro-Device-Key", hex.EncodeToString(devKey[:]))
	resp, err := http.DefaultClient.Do(req)
	if err != nil || resp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401, got err=%v resp=%v", err, resp)
	}
	resp.Body.Close()

	// Wrong device key -> 403
	req, _ = http.NewRequest(http.MethodGet, srv.URL+"/relay/devices/"+devID+"/ws", nil)
	req.Header.Set("Authorization", "Bearer "+relayToken)
	req.Header.Set("X-Naro-Device-Key", hex.EncodeToString(wrongKey[:]))
	resp, err = http.DefaultClient.Do(req)
	if err != nil || resp.StatusCode != http.StatusForbidden {
		t.Fatalf("expected 403, got err=%v resp=%v", err, resp)
	}
	resp.Body.Close()

	// Legacy long-polling routes must return 404 even with valid auth
	for _, route := range []string{
		"/relay/hello",
		"/relay/poll",
		"/relay/devices/" + devID + "/hello",
		"/relay/devices/" + devID + "/poll",
		"/relay/devices/" + devID + "/answer/" + strings.Repeat("a", 32),
		"/relay/devices/" + devID + "/stream/" + strings.Repeat("a", 32),
	} {
		legacyReq, _ := http.NewRequest(http.MethodPost, srv.URL+route, strings.NewReader("{}"))
		legacyReq.Header.Set("Authorization", "Bearer "+relayToken)
		legacyReq.Header.Set("X-Naro-Device-Key", hex.EncodeToString(devKey[:]))
		legacyResp, err := http.DefaultClient.Do(legacyReq)
		if err != nil || legacyResp.StatusCode != http.StatusNotFound {
			t.Fatalf("expected 404 for removed legacy route %s, got err=%v resp=%v", route, err, legacyResp)
		}
		legacyResp.Body.Close()
	}

	// Plain GET without Upgrade headers -> 426 + X-Naro-Relay-WS: 1
	req, _ = http.NewRequest(http.MethodGet, srv.URL+"/relay/devices/"+devID+"/ws", nil)
	req.Header.Set("Authorization", "Bearer "+relayToken)
	req.Header.Set("X-Naro-Device-Key", hex.EncodeToString(devKey[:]))
	resp, err = http.DefaultClient.Do(req)
	if err != nil || resp.StatusCode != http.StatusUpgradeRequired || resp.Header.Get("X-Naro-Relay-WS") != "1" {
		t.Fatalf("expected 426 with X-Naro-Relay-WS=1, got err=%v status=%d hdr=%q", err, resp.StatusCode, resp.Header.Get("X-Naro-Relay-WS"))
	}
	resp.Body.Close()

	// Valid WS upgrade + hello
	ws, ack := dialTestWS(t, srv.URL, relayToken, devID, devKey, "主机 A")
	defer ws.close()
	if ack.HeartbeatSec <= 0 || ack.MaxChunkBytes != wsMaxChunkBytes {
		t.Fatalf("unexpected hello_ack params: %+v", ack)
	}
	if r.activeWSCount() != 1 {
		t.Fatalf("expected 1 active WS, got %d", r.activeWSCount())
	}

	// Anonymous access check must NOT reveal online status
	anonResp, err := http.Get(srv.URL + "/devices/" + devID + "/api/access")
	if err != nil {
		t.Fatal(err)
	}
	anonResp.Body.Close()
	if anonResp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401 for anonymous /api/access, got %d", anonResp.StatusCode)
	}

	// Owner access check sees online=true
	accessReq, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+devID+"/api/access", nil)
	accessReq.AddCookie(userCookie)
	accessResp, err := http.DefaultClient.Do(accessReq)
	if err != nil {
		t.Fatal(err)
	}
	defer accessResp.Body.Close()
	var access map[string]any
	if err := json.NewDecoder(accessResp.Body).Decode(&access); err != nil {
		t.Fatal(err)
	}
	if access["online"] != true || access["authenticated"] != true {
		t.Fatalf("expected online=true authenticated=true, got %+v", access)
	}
}

func TestWSMultiplexingStopDuringStreamAndAttachments(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, userCookie := testUserAndSession(t, r, "github", "u-mux")
	devID, devKey, relayToken := registerTestDevice(t, r, userID, "mux-device", "多路电脑")
	ws, _ := dialTestWS(t, srv.URL, relayToken, devID, devKey, "多路电脑")
	defer ws.close()

	streamStop := make(chan struct{}, 1)
	streamStarted := make(chan struct{}, 1)
	var receivedUploadSize int
	var uploadMu sync.Mutex
	go func() {
		pendingBodies := make(map[string][]byte)
		pendingPaths := make(map[string]string)
		for {
			op, payload, err := ws.readFrame()
			if err != nil {
				return
			}
			if op == wsOpText {
				var msg wsTextMsg
				if json.Unmarshal(payload, &msg) != nil {
					continue
				}
				if msg.Type == "req_start" {
					if msg.UserID != userID {
						t.Errorf("expected forwarded user_id=%s, got %q", userID, msg.UserID)
					}
					if msg.BodyLen > 0 {
						pendingPaths[msg.ID] = msg.Path
						pendingBodies[msg.ID] = make([]byte, 0, msg.BodyLen)
						continue
					}
					if msg.Method == http.MethodDelete && msg.Path == "/api/conversations/session-1" {
						if msg.Cookie != desktopCookieV2+"="+testV2Inner("client-1") {
							t.Errorf("expected paired cookie on the conversation delete request")
						}
						ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: msg.ID, Status: 204, EOF: true})
					} else if msg.Stream {
						ws.writeJSON(t, wsTextMsg{Type: "stream_start", ID: msg.ID, ContentType: "text/event-stream"})
						go func(id string) {
							_ = ws.writeBin(wsBinStreamChunk, 0, id, []byte("event: snapshot\ndata: {\"status\":\"running\"}\n\n"))
							streamStarted <- struct{}{}
							<-streamStop
							_ = ws.writeBin(wsBinStreamChunk, wsBinFlagEOF, id, []byte("event: snapshot\ndata: {\"status\":\"stopped\"}\n\n"))
						}(msg.ID)
					} else {
						ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: msg.ID, Status: 200, ContentType: "application/json", EOF: false})
						_ = ws.writeBin(wsBinResChunk, wsBinFlagEOF, msg.ID, []byte(`{"ok":true}`))
					}
				}
			} else if op == wsOpBinary && len(payload) >= wsBinHeaderLen && payload[0] == wsBinReqChunk {
				id := hex.EncodeToString(payload[2:18])
				pendingBodies[id] = append(pendingBodies[id], payload[wsBinHeaderLen:]...)
				if payload[1]&wsBinFlagEOF != 0 {
					path := pendingPaths[id]
					body := pendingBodies[id]
					delete(pendingBodies, id)
					delete(pendingPaths, id)
					switch {
					case path == "/api/pair/complete":
						cookie := fmt.Sprintf("%s=%s; Path=/; HttpOnly", desktopCookieV2, testV2Inner("client-1"))
						ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: id, Status: 200, ContentType: "application/json", SetCookie: cookie, EOF: false})
						_ = ws.writeBin(wsBinResChunk, wsBinFlagEOF, id, []byte(`{"status":"approved","client_id":"client-1"}`))
					case strings.HasSuffix(path, "/stop"):
						select {
						case streamStop <- struct{}{}:
						default:
						}
						ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: id, Status: 204, EOF: true})
					case path == "/api/runs":
						uploadMu.Lock()
						receivedUploadSize = len(body)
						uploadMu.Unlock()
						ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: id, Status: 200, ContentType: "application/json", EOF: false})
						_ = ws.writeBin(wsBinResChunk, wsBinFlagEOF, id, []byte(`{"id":"run-1"}`))
					default:
						ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: id, Status: 204, EOF: true})
					}
				}
			}
		}
	}()

	// 1. Legacy /api/pair must be rejected with 426
	legacyPairReq, _ := http.NewRequest(http.MethodPost, srv.URL+"/devices/"+devID+"/api/pair", strings.NewReader(`{"code":"12345678"}`))
	legacyPairReq.Header.Set("Origin", srv.URL)
	legacyPairReq.Header.Set("Content-Type", "application/json")
	legacyPairReq.AddCookie(userCookie)
	legacyResp, err := http.DefaultClient.Do(legacyPairReq)
	if err != nil || legacyResp.StatusCode != http.StatusUpgradeRequired {
		t.Fatalf("expected 426 for legacy /api/pair, got err=%v resp=%v", err, legacyResp)
	}
	legacyResp.Body.Close()

	// 2. Complete v2 pairing -> receives scoped v2 cookie
	pairReq, _ := http.NewRequest(http.MethodPost, srv.URL+"/devices/"+devID+"/api/pair/complete", strings.NewReader(`{"request_id":"r1"}`))
	pairReq.Header.Set("Origin", srv.URL)
	pairReq.Header.Set("Content-Type", "application/json")
	pairReq.AddCookie(userCookie)
	pairResp, err := http.DefaultClient.Do(pairReq)
	if err != nil || pairResp.StatusCode != 200 {
		t.Fatalf("pair/complete failed: err=%v resp=%v", err, pairResp)
	}
	var deviceCookie *http.Cookie
	for _, c := range pairResp.Cookies() {
		if c.Name == scopedCookieV2 && c.Value != "" {
			deviceCookie = c
		}
	}
	pairResp.Body.Close()
	if deviceCookie == nil || !deviceCookie.HttpOnly || deviceCookie.SameSite != http.SameSiteStrictMode {
		t.Fatalf("expected scoped v2 HttpOnly Strict cookie, got %+v", deviceCookie)
	}
	for _, tc := range []struct {
		path, origin string
		paired       bool
		status       int
	}{
		{"/api/conversations/session-1", srv.URL, false, http.StatusUnauthorized},
		{"/api/conversations/session-1", "https://foreign.invalid", true, http.StatusForbidden},
		{"/api/projects/project-1", srv.URL, true, http.StatusMethodNotAllowed},
		{"/api/conversations/session-1", srv.URL, true, http.StatusNoContent},
	} {
		req, _ := http.NewRequest(http.MethodDelete, srv.URL+"/devices/"+devID+tc.path, nil)
		req.Header.Set("Origin", tc.origin)
		req.AddCookie(userCookie)
		if tc.paired {
			req.AddCookie(deviceCookie)
		}
		res, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		res.Body.Close()
		if res.StatusCode != tc.status {
			t.Errorf("DELETE %s: got %d, want %d", tc.path, res.StatusCode, tc.status)
		}
	}

	// 3. Open SSE stream
	sseReq, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+devID+"/api/runs/r1/events", nil)
	sseReq.Header.Set("Accept", "text/event-stream")
	sseReq.AddCookie(userCookie)
	sseReq.AddCookie(deviceCookie)
	sseResp, err := http.DefaultClient.Do(sseReq)
	if err != nil || sseResp.StatusCode != 200 {
		t.Fatalf("SSE failed: err=%v resp=%v", err, sseResp)
	}
	defer sseResp.Body.Close()
	<-streamStarted

	// 4. While SSE stream is open, upload a 200 KiB multi-chunk attachment AND send stop concurrently!
	largePayload := `{"prompt":"img","images":[{"name":"a.png","data":"` + strings.Repeat("A", 200*1024) + `"}]}`
	uploadReq, _ := http.NewRequest(http.MethodPost, srv.URL+"/devices/"+devID+"/api/runs", strings.NewReader(largePayload))
	uploadReq.Header.Set("Origin", srv.URL)
	uploadReq.Header.Set("Content-Type", "application/json")
	uploadReq.AddCookie(userCookie)
	uploadReq.AddCookie(deviceCookie)
	uploadResp, err := http.DefaultClient.Do(uploadReq)
	if err != nil || uploadResp.StatusCode != 200 {
		t.Fatalf("attachment upload failed: err=%v resp=%v", err, uploadResp)
	}
	uploadResp.Body.Close()
	uploadMu.Lock()
	gotSize := receivedUploadSize
	uploadMu.Unlock()
	if gotSize != len(largePayload) {
		t.Fatalf("attachment size mismatch: got %d want %d", gotSize, len(largePayload))
	}

	stopReq, _ := http.NewRequest(http.MethodPost, srv.URL+"/devices/"+devID+"/api/runs/r1/stop", strings.NewReader(`{}`))
	stopReq.Header.Set("Origin", srv.URL)
	stopReq.Header.Set("Content-Type", "application/json")
	stopReq.AddCookie(userCookie)
	stopReq.AddCookie(deviceCookie)
	stopResp, err := http.DefaultClient.Do(stopReq)
	if err != nil || stopResp.StatusCode != http.StatusNoContent {
		t.Fatalf("stop during stream failed: err=%v resp=%v", err, stopResp)
	}
	stopResp.Body.Close()

	sseData, err := io.ReadAll(sseResp.Body)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(sseData), `"running"`) || !strings.Contains(string(sseData), `"stopped"`) {
		t.Fatalf("SSE missed expected events: %q", string(sseData))
	}
}

func TestWSDisconnectCleansUpWaitingWithoutRequeue(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, userCookie := testUserAndSession(t, r, "google", "u-drop")
	devID, devKey, relayToken := registerTestDevice(t, r, userID, "drop-device", "断线电脑")
	ws1, _ := dialTestWS(t, srv.URL, relayToken, devID, devKey, "断线电脑")

	dev := r.findDevice(devID)
	cookie := &http.Cookie{Name: scopedCookieV2, Value: dev.wrapV2(testV2Inner("c1"), "/devices/"+devID+"/")}

	gotReq := make(chan string, 1)
	go func() {
		for {
			op, payload, err := ws1.readFrame()
			if err != nil {
				return
			}
			if op == wsOpText {
				var msg wsTextMsg
				if json.Unmarshal(payload, &msg) == nil && msg.Type == "req_start" {
					gotReq <- msg.ID
					ws1.close()
					return
				}
			}
		}
	}()

	start := time.Now()
	req, _ := http.NewRequest(http.MethodPost, srv.URL+"/devices/"+devID+"/api/runs", strings.NewReader(`{"prompt":"once"}`))
	req.Header.Set("Origin", srv.URL)
	req.Header.Set("Content-Type", "application/json")
	req.AddCookie(userCookie)
	req.AddCookie(cookie)
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	elapsed := time.Since(start)
	<-gotReq
	if resp.StatusCode != http.StatusBadGateway {
		t.Fatalf("expected immediate 502 on mid-request disconnect, got %d", resp.StatusCode)
	}
	var result map[string]any
	if err := json.NewDecoder(resp.Body).Decode(&result); err != nil || result["online"] != false {
		t.Fatalf("expected an explicit offline response, got %v, %v", result, err)
	}
	if elapsed > 3*time.Second {
		t.Fatalf("waiting request did not fail promptly on disconnect: %v", elapsed)
	}

	ws2, _ := dialTestWS(t, srv.URL, relayToken, devID, devKey, "断线电脑")
	defer ws2.close()
	_ = ws2.conn.SetReadDeadline(time.Now().Add(200 * time.Millisecond))
	var hdr [2]byte
	if _, err := io.ReadFull(ws2.br, hdr[:]); err == nil {
		t.Fatal("aborted side-effecting request was re-dispatched to reconnected session")
	}
}

type writeDeadlineRecorder struct {
	*httptest.ResponseRecorder
	deadline time.Time
}

func (w *writeDeadlineRecorder) SetWriteDeadline(deadline time.Time) error {
	w.deadline = deadline
	return nil
}

func TestWSDispatchTimeoutCancelsPartialRequest(t *testing.T) {
	r, err := newRelay("http://127.0.0.1:7319")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(r.store.Close)
	r.wsRequestTimeout = 30 * time.Millisecond
	userID, userCookie := testUserAndSession(t, r, "github", "slow-upload")
	devID, devKey, _ := registerTestDevice(t, r, userID, "slow-upload-device", "Host")
	dev := r.registerDevice(devID, devKey, userID)
	ws := &wsSession{highCh: make(chan wsFrame, 2), dataCh: make(chan wsFrame, 1), done: make(chan struct{})}
	dev.attachWS(ws, "Host", true)

	scope := "/devices/" + devID + "/"
	body := `{"prompt":"` + strings.Repeat("a", wsMaxChunkBytes) + `"}`
	req := httptest.NewRequest(http.MethodPost, r.origin+scope+"api/runs", strings.NewReader(body))
	req.Header.Set("Origin", r.origin)
	req.AddCookie(userCookie)
	req.AddCookie(&http.Cookie{Name: scopedCookieV2, Value: dev.wrapV2(testV2Inner("slow"), scope)})
	w := &writeDeadlineRecorder{ResponseRecorder: httptest.NewRecorder()}
	before := time.Now()
	r.ServeHTTP(w, req)

	if w.Code != http.StatusGatewayTimeout || !strings.Contains(w.Body.String(), "向电脑转发请求超时") {
		t.Fatalf("expected forwarding timeout, got %d: %s", w.Code, w.Body)
	}
	if w.deadline.Before(before.Add(relayWriteTimeout)) || w.deadline.After(time.Now().Add(relayWriteTimeout)) {
		t.Fatalf("expected a new write deadline, got %v", w.deadline)
	}
	if dev.currentWS() != ws {
		t.Fatal("timed-out dispatch disconnected the desktop")
	}
	if len(ws.highCh) != 2 || len(ws.dataCh) != 1 {
		t.Fatalf("expected request start, one chunk and cancellation, got high=%d data=%d", len(ws.highCh), len(ws.dataCh))
	}
	var start, cancel wsTextMsg
	if err := json.Unmarshal((<-ws.highCh).payload, &start); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal((<-ws.highCh).payload, &cancel); err != nil {
		t.Fatal(err)
	}
	if start.Type != "req_start" || start.ID == "" || cancel.Type != "req_cancel" || cancel.ID != start.ID {
		t.Fatalf("expected cancellation of the partially dispatched request, got %s and %s", start.Type, cancel.Type)
	}
	if chunk := <-ws.dataCh; chunk.payload[1]&wsBinFlagEOF != 0 {
		t.Fatal("the request was fully dispatched before cancellation")
	}
	metrics := httptest.NewRecorder()
	r.metrics.ServeHTTP(metrics, httptest.NewRequest(http.MethodGet, "/metrics", nil))
	for _, line := range []string{
		`naro_relay_desktop_sends_total{operation="run_start",outcome="dispatch_timeout"} 1`,
		`naro_relay_request_duration_seconds_count{phase="upload"} 1`,
		`naro_relay_request_duration_seconds_count{phase="dispatch"} 1`,
		`naro_relay_request_duration_seconds_count{phase="response"} 0`,
	} {
		if !strings.Contains(metrics.Body.String(), line+"\n") {
			t.Fatalf("expected metrics line %q", line)
		}
	}
}

func TestWSPerDeviceConcurrencyDoesNotStarveOtherDevices(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, userCookie := testUserAndSession(t, r, "google", "u-conc")
	idA, keyA, tokA := registerTestDevice(t, r, userID, "noisy-device", "忙碌电脑")
	idB, keyB, tokB := registerTestDevice(t, r, userID, "quiet-device", "正常电脑")
	wsA, _ := dialTestWS(t, srv.URL, tokA, idA, keyA, "忙碌电脑")
	defer wsA.close()
	wsB, _ := dialTestWS(t, srv.URL, tokB, idB, keyB, "正常电脑")
	defer wsB.close()

	go func() {
		for {
			op, payload, err := wsA.readFrame()
			if err != nil {
				return
			}
			var msg wsTextMsg
			if op == wsOpText && json.Unmarshal(payload, &msg) == nil && msg.Type == "req_start" && msg.Path == "/api/workspace" {
				wsA.writeJSON(t, wsTextMsg{Type: "res_start", ID: msg.ID, Status: 200, ContentType: "application/json"})
				_ = wsA.writeBin(wsBinResChunk, wsBinFlagEOF, msg.ID, []byte(`{"conversations":[]}`))
			}
		}
	}()
	go func() {
		for {
			op, payload, err := wsB.readFrame()
			if err != nil {
				return
			}
			if op == wsOpText {
				var msg wsTextMsg
				if json.Unmarshal(payload, &msg) == nil && msg.Type == "req_start" {
					wsB.writeJSON(t, wsTextMsg{Type: "res_start", ID: msg.ID, Status: 200, ContentType: "application/json", EOF: false})
					_ = wsB.writeBin(wsBinResChunk, wsBinFlagEOF, msg.ID, []byte(`{"device":"B"}`))
				}
			}
		}
	}()

	inner := testV2Inner("c1")
	cookieA := &http.Cookie{Name: scopedCookieV2, Value: r.findDevice(idA).wrapV2(inner, "/devices/"+idA+"/")}
	cookieB := &http.Cookie{Name: scopedCookieV2, Value: r.findDevice(idB).wrapV2(inner, "/devices/"+idB+"/")}

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	firstRequest, releaseFirst := context.WithCancel(ctx)
	defer releaseFirst()
	deviceA := r.findDevice(idA)
	inventory := deviceA.pools[inventoryPool]
	inventoryLimit := cap(inventory.active)
	for i := range inventoryLimit {
		requestContext := ctx
		if i == 0 {
			requestContext = firstRequest
		}
		go func() {
			req, _ := http.NewRequestWithContext(requestContext, http.MethodGet, srv.URL+"/devices/"+idA+"/api/activity", nil)
			req.AddCookie(userCookie)
			req.AddCookie(cookieA)
			resp, err := http.DefaultClient.Do(req)
			if err == nil {
				resp.Body.Close()
			}
		}()
	}
	deadline := time.Now().Add(3 * time.Second)
	for len(inventory.active) < inventoryLimit && time.Now().Before(deadline) {
		time.Sleep(15 * time.Millisecond)
	}
	if len(inventory.active) != inventoryLimit {
		t.Fatalf("expected Device A inventory slots full (%d), got %d", inventoryLimit, len(inventory.active))
	}

	reqA, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+idA+"/api/activity", nil)
	reqA.AddCookie(userCookie)
	reqA.AddCookie(cookieA)
	respA, err := http.DefaultClient.Do(reqA)
	if err != nil || respA.StatusCode != http.StatusServiceUnavailable {
		t.Fatalf("expected 503 when Device A slots full, got err=%v resp=%v", err, respA)
	}
	var problem struct {
		Code string `json:"code"`
	}
	err = json.NewDecoder(respA.Body).Decode(&problem)
	respA.Body.Close()
	if err != nil || problem.Code != "relay_busy" {
		t.Fatalf("expected a relay_busy response, got %+v (error %v)", problem, err)
	}

	waitingContext, cancelWaiting := context.WithTimeout(ctx, 3*time.Second)
	defer cancelWaiting()
	workspaceStatus := make(chan int, 1)
	go func() {
		req, _ := http.NewRequestWithContext(waitingContext, http.MethodGet, srv.URL+"/devices/"+idA+"/api/workspace", nil)
		req.AddCookie(userCookie)
		req.AddCookie(cookieA)
		resp, err := http.DefaultClient.Do(req)
		if err != nil {
			workspaceStatus <- 0
			return
		}
		resp.Body.Close()
		workspaceStatus <- resp.StatusCode
	}()
	deadline = time.Now().Add(deviceReadWait)
	for len(inventory.waiting) == 0 && time.Now().Before(deadline) {
		time.Sleep(time.Millisecond)
	}
	if len(inventory.waiting) != 1 {
		t.Fatal("workspace read did not wait for a device slot")
	}

	reqB, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+idB+"/api/activity", nil)
	reqB.AddCookie(userCookie)
	reqB.AddCookie(cookieB)
	respB, err := http.DefaultClient.Do(reqB)
	if err != nil || respB.StatusCode != http.StatusOK {
		t.Fatalf("Device B was starved by Device A: err=%v resp=%v", err, respB)
	}
	respB.Body.Close()

	releaseFirst()
	if status := <-workspaceStatus; status != http.StatusOK {
		t.Fatalf("waiting workspace read did not reuse the released slot, got %d", status)
	}
}

func TestWSSingleConnectionPerDeviceAndIdlePingPong(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, _ := testUserAndSession(t, r, "github", "u-idle")
	const count = 48
	clients := make([]*testWSClient, 0, count)
	var id0 string
	var key0 [32]byte
	var tok0 string
	for i := range count {
		id, key, tok := registerTestDevice(t, r, userID, fmt.Sprintf("idle-host-%d", i), fmt.Sprintf("Idle-%d", i))
		if i == 0 {
			id0, key0, tok0 = id, key, tok
		}
		c, _ := dialTestWS(t, srv.URL, tok, id, key, fmt.Sprintf("Idle-%d", i))
		clients = append(clients, c)
	}
	if got := r.activeWSCount(); got != count {
		t.Fatalf("expected %d active WSS connections, got %d", count, got)
	}
	for i, c := range clients {
		ping := []byte(fmt.Sprintf("p%d", i))
		if err := c.writeMasked(wsOpPing, ping); err != nil {
			t.Fatalf("ping %d failed: %v", i, err)
		}
		op, payload, err := c.readFrame()
		if err != nil || op != wsOpPong || string(payload) != string(ping) {
			t.Fatalf("pong %d mismatch: op=%d payload=%q err=%v", i, op, string(payload), err)
		}
	}
	replacement, _ := dialTestWS(t, srv.URL, tok0, id0, key0, "Idle-0-reconnected")
	defer replacement.close()
	deadline := time.Now().Add(2 * time.Second)
	for r.activeWSCount() != count && time.Now().Before(deadline) {
		time.Sleep(10 * time.Millisecond)
	}
	if got := r.activeWSCount(); got != count {
		t.Fatalf("expected replacement to keep activeWSCount=%d, got %d", count, got)
	}
	for _, c := range clients {
		c.close()
	}
}

func TestWSSlowStreamBufferLimitProtectsOtherRequests(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, userCookie := testUserAndSession(t, r, "apple", "u-slow")
	devID, devKey, relayToken := registerTestDevice(t, r, userID, "slow-stream-device", "慢连接电脑")
	ws, _ := dialTestWS(t, srv.URL, relayToken, devID, devKey, "慢连接电脑")
	defer ws.close()

	gotCancel := make(chan string, 1)
	streamOpened := make(chan struct{}, 1)
	go func() {
		for {
			op, payload, err := ws.readFrame()
			if err != nil {
				return
			}
			if op != wsOpText {
				continue
			}
			var msg wsTextMsg
			if json.Unmarshal(payload, &msg) != nil {
				continue
			}
			switch msg.Type {
			case "req_start":
				if msg.Stream {
					ws.writeJSON(t, wsTextMsg{Type: "stream_start", ID: msg.ID, ContentType: "text/event-stream"})
					streamOpened <- struct{}{}
					bigChunk := bytes.Repeat([]byte("a"), 32*1024)
					go func(id string) {
						for range 160 {
							if ws.writeBin(wsBinStreamChunk, 0, id, bigChunk) != nil {
								return
							}
						}
					}(msg.ID)
				} else {
					ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: msg.ID, Status: 200, ContentType: "application/json", EOF: false})
					_ = ws.writeBin(wsBinResChunk, wsBinFlagEOF, msg.ID, []byte(`{"fast":true}`))
				}
			case "req_cancel":
				select {
				case gotCancel <- msg.ID:
				default:
				}
			}
		}
	}()

	dev := r.findDevice(devID)
	cookie := &http.Cookie{Name: scopedCookieV2, Value: dev.wrapV2(testV2Inner("c-slow"), "/devices/"+devID+"/")}

	u, _ := url.Parse(srv.URL)
	rawConn, err := net.DialTimeout("tcp", u.Host, 3*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	defer rawConn.Close()
	_, _ = fmt.Fprintf(rawConn, "GET /devices/%s/api/runs/slow1/events HTTP/1.1\r\nHost: %s\r\nAccept: text/event-stream\r\nCookie: %s=%s; %s=%s\r\n\r\n",
		devID, u.Host, sessionCookieName, userCookie.Value, scopedCookieV2, cookie.Value)
	<-streamOpened

	select {
	case <-gotCancel:
	case <-time.After(3 * time.Second):
		t.Fatal("relay did not send req_cancel when stream buffer exceeded wsStreamWindow")
	}

	fastReq, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+devID+"/api/activity", nil)
	fastReq.AddCookie(userCookie)
	fastReq.AddCookie(cookie)
	fastResp, err := http.DefaultClient.Do(fastReq)
	if err != nil || fastResp.StatusCode != http.StatusOK {
		t.Fatalf("normal request blocked by slow stream: err=%v resp=%v", err, fastResp)
	}
	fastResp.Body.Close()
}

func TestWSMultiDeviceCookieIsolation(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, userCookie := testUserAndSession(t, r, "x", "u-multi")
	id1, key1, tok1 := registerTestDevice(t, r, userID, "ws-device-1", "电脑 1")
	id2, key2, tok2 := registerTestDevice(t, r, userID, "ws-device-2", "电脑 2")

	ws1, _ := dialTestWS(t, srv.URL, tok1, id1, key1, "电脑 1")
	defer ws1.close()
	ws2, _ := dialTestWS(t, srv.URL, tok2, id2, key2, "电脑 2")
	defer ws2.close()

	respond := func(c *testWSClient, body string) {
		for {
			op, payload, err := c.readFrame()
			if err != nil {
				return
			}
			if op == wsOpText {
				var msg wsTextMsg
				if json.Unmarshal(payload, &msg) == nil && msg.Type == "req_start" {
					c.writeJSON(t, wsTextMsg{Type: "res_start", ID: msg.ID, Status: 200, ContentType: "application/json", EOF: false})
					_ = c.writeBin(wsBinResChunk, wsBinFlagEOF, msg.ID, []byte(body))
				}
			}
		}
	}
	go respond(ws1, `{"host":1}`)
	go respond(ws2, `{"host":2}`)

	inner := testV2Inner("c1")
	cookie1 := &http.Cookie{Name: scopedCookieV2, Value: r.findDevice(id1).wrapV2(inner, "/devices/"+id1+"/")}
	cookie2 := &http.Cookie{Name: scopedCookieV2, Value: r.findDevice(id2).wrapV2(inner, "/devices/"+id2+"/")}

	for _, tc := range []struct {
		id     string
		cookie *http.Cookie
		want   string
	}{
		{id1, cookie1, `{"host":1}`},
		{id2, cookie2, `{"host":2}`},
	} {
		req, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+tc.id+"/api/activity", nil)
		req.AddCookie(userCookie)
		req.AddCookie(tc.cookie)
		resp, err := http.DefaultClient.Do(req)
		if err != nil || resp.StatusCode != http.StatusOK {
			t.Fatalf("device %s request failed: err=%v resp=%v", tc.id, err, resp)
		}
		body, _ := io.ReadAll(resp.Body)
		resp.Body.Close()
		if string(body) != tc.want {
			t.Fatalf("device %s body mismatch: got %s want %s", tc.id, string(body), tc.want)
		}
	}

	crossReq, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+id2+"/api/activity", nil)
	crossReq.AddCookie(userCookie)
	crossReq.AddCookie(cookie1)
	crossResp, err := http.DefaultClient.Do(crossReq)
	if err != nil || crossResp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401 for cross-device cookie, got err=%v resp=%v", err, crossResp)
	}
	crossResp.Body.Close()
}

func TestWSIdlePingRefreshesReadDeadline(t *testing.T) {
	r, srv := liveRelayForTest(t, 180*time.Millisecond)
	userID, _ := testUserAndSession(t, r, "google", "u-ping")
	id, key, tok := registerTestDevice(t, r, userID, "idle-ping-deadline", "Idle Host")
	ws, _ := dialTestWS(t, srv.URL, tok, id, key, "Idle Host")
	defer ws.close()

	for i := range 5 {
		time.Sleep(70 * time.Millisecond)
		ping := []byte(fmt.Sprintf("beat-%d", i))
		if err := ws.writeMasked(wsOpPing, ping); err != nil {
			t.Fatalf("ping %d write failed: %v", i, err)
		}
		op, payload, err := ws.readFrame()
		if err != nil || op != wsOpPong || string(payload) != string(ping) {
			t.Fatalf("ping %d pong mismatch: op=%d payload=%q err=%v", i, op, string(payload), err)
		}
	}
	if got := r.activeWSCount(); got != 1 {
		t.Fatalf("expected idle connection to stay alive across read timeout via pings, active=%d", got)
	}
}

func TestWSClientRevokedAbortsOnlyRevokedClientStream(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userID, userCookie := testUserAndSession(t, r, "google", "u-revoke-stream")
	devID, devKey, tok := registerTestDevice(t, r, userID, "rev-stream-dev", "撤销测试机")
	ws, _ := dialTestWS(t, srv.URL, tok, devID, devKey, "撤销测试机")
	defer ws.close()

	started := make(chan string, 2)
	go func() {
		for {
			op, payload, err := ws.readFrame()
			if err != nil {
				return
			}
			if op != wsOpText {
				continue
			}
			var msg wsTextMsg
			if json.Unmarshal(payload, &msg) != nil || msg.Type != "req_start" {
				continue
			}
			if msg.Stream {
				ws.writeJSON(t, wsTextMsg{Type: "stream_start", ID: msg.ID, ContentType: "text/event-stream"})
				_ = ws.writeBin(wsBinStreamChunk, 0, msg.ID, []byte("event: snapshot\ndata: {\"ok\":true}\n\n"))
				started <- msg.ID
			} else {
				ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: msg.ID, Status: 200, ContentType: "application/json", EOF: false})
				_ = ws.writeBin(wsBinResChunk, wsBinFlagEOF, msg.ID, []byte(`{"alive":true}`))
			}
		}
	}()

	dev := r.findDevice(devID)
	cookiePhoneA := &http.Cookie{Name: scopedCookieV2, Value: dev.wrapV2(testV2Inner("phone-a"), "/devices/"+devID+"/")}
	cookiePhoneB := &http.Cookie{Name: scopedCookieV2, Value: dev.wrapV2(testV2Inner("phone-b"), "/devices/"+devID+"/")}

	reqA, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+devID+"/api/runs/r1/events", nil)
	reqA.Header.Set("Accept", "text/event-stream")
	reqA.AddCookie(userCookie)
	reqA.AddCookie(cookiePhoneA)
	respA, err := http.DefaultClient.Do(reqA)
	if err != nil || respA.StatusCode != 200 {
		t.Fatalf("stream A failed: %v %v", err, respA)
	}
	defer respA.Body.Close()

	reqB, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+devID+"/api/runs/r2/events", nil)
	reqB.Header.Set("Accept", "text/event-stream")
	reqB.AddCookie(userCookie)
	reqB.AddCookie(cookiePhoneB)
	respB, err := http.DefaultClient.Do(reqB)
	if err != nil || respB.StatusCode != 200 {
		t.Fatalf("stream B failed: %v %v", err, respB)
	}
	defer respB.Body.Close()

	<-started
	<-started

	// Desktop notifies relay that phone-a was revoked.
	ws.writeJSON(t, wsTextMsg{Type: "client_revoked", ClientID: "phone-a"})

	doneA := make(chan struct{})
	go func() {
		_, _ = io.ReadAll(respA.Body)
		close(doneA)
	}()
	select {
	case <-doneA:
	case <-time.After(2 * time.Second):
		t.Fatal("revoked client phone-a SSE stream was not closed")
	}

	// phone-b still works fine!
	checkB, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+devID+"/api/activity", nil)
	checkB.AddCookie(userCookie)
	checkB.AddCookie(cookiePhoneB)
	checkBResp, err := http.DefaultClient.Do(checkB)
	if err != nil || checkBResp.StatusCode != 200 {
		t.Fatalf("non-revoked client phone-b failed: err=%v resp=%v", err, checkBResp)
	}
	checkBResp.Body.Close()
}
