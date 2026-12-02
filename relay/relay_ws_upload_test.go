package main

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"
)

func TestWSRequestWindowReleasesCanceledUpload(t *testing.T) {
	window := newWSUploadWindow(wsMaxChunkBytes)
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	first := window.start("first")
	if queued, err := first.wait(ctx, nil, nil, wsMaxChunkBytes); err != nil || !queued {
		t.Fatalf("reserve first upload: queued=%v err=%v", queued, err)
	}
	window.acknowledge("first", wsMaxChunkBytes)
	if window.inFlight != wsMaxChunkBytes {
		t.Fatal("acknowledgment released bytes before the writer sent them")
	}
	first.finish()
	if first.beginWrite(wsMaxChunkBytes) || window.inFlight != 0 {
		t.Fatal("canceled upload can still write or consumes its former credit")
	}

	second := window.start("second")
	defer second.finish()
	if queued, err := second.wait(ctx, nil, nil, wsMaxChunkBytes); err != nil || !queued {
		t.Fatalf("reserve second upload: queued=%v err=%v", queued, err)
	}
	window.responseStarted("second")
	if queued, err := second.wait(ctx, nil, nil, 0); err != nil || queued || second.beginWrite(wsMaxChunkBytes) {
		t.Fatalf("early response did not stop the upload: queued=%v err=%v", queued, err)
	}
}

func TestWSRequestWindowPrioritizesSmallRequestsDuringConcurrentUploads(t *testing.T) {
	r, srv := liveRelayForTest(t)
	r.wsRequestTimeout = 400 * time.Millisecond
	userID, userCookie := testUserAndSession(t, r, "github", "request-window-user")
	id, key, token := registerTestDevice(t, r, userID, "request-window-device", "Host")
	client, hello := dialTestWS(t, srv.URL, token, id, key, "Host", 2*wsRequestWindowMax)
	defer client.close()
	if hello.RequestWindow != wsRequestWindowMax {
		t.Fatalf("negotiated request window = %d, want %d", hello.RequestWindow, wsRequestWindowMax)
	}
	if err := client.writeMasked(wsOpPing, nil); err != nil {
		t.Fatal(err)
	}
	if opcode, _, err := client.readFrame(); err != nil || opcode != wsOpPong {
		t.Fatalf("waiting for desktop attachment: opcode=%d err=%v", opcode, err)
	}

	scope := "/devices/" + id + "/"
	device := r.findDevice(id)
	pairing := &http.Cookie{Name: scopedCookieV2, Value: device.wrapV2(testV2Inner("window"), scope)}
	ctx, cancel := context.WithTimeout(context.Background(), 7*time.Second)
	defer cancel()
	type result struct {
		method string
		status int
		err    error
	}
	responses := make(chan result, 3)
	request := func(method, path, body string) {
		t.Helper()
		req, err := http.NewRequestWithContext(ctx, method, srv.URL+scope+"api/"+path, strings.NewReader(body))
		if err != nil {
			t.Fatal(err)
		}
		req.AddCookie(userCookie)
		req.AddCookie(pairing)
		if method == http.MethodPost {
			req.Header.Set("Origin", srv.URL)
			req.Header.Set("Content-Type", "application/json")
		}
		go func() {
			resp, err := srv.Client().Do(req)
			got := result{method: method, err: err}
			if err == nil {
				got.status = resp.StatusCode
				resp.Body.Close()
			}
			responses <- got
		}()
	}
	readFrame := func() (byte, []byte) {
		t.Helper()
		opcode, payload, err := client.readFrame()
		if err != nil {
			t.Fatal(err)
		}
		return opcode, payload
	}
	decode := func(payload []byte) wsTextMsg {
		t.Helper()
		var msg wsTextMsg
		if err := json.Unmarshal(payload, &msg); err != nil {
			t.Fatal(err)
		}
		return msg
	}
	body := `{"prompt":"` + strings.Repeat("x", wsRequestWindowMax+1) + `"}`
	request(http.MethodPost, "runs", body)
	request(http.MethodPost, "runs", body)
	type frameCredit struct {
		id   string
		size int
	}
	var initial []frameCredit
	started := make(map[string]int)
	received := make(map[string]int)
	for len(started) < 2 || len(initial) < wsRequestWindowMax/wsMaxChunkBytes {
		opcode, payload := readFrame()
		if opcode == wsOpText {
			msg := decode(payload)
			if msg.Type != "req_start" || msg.Method != http.MethodPost || msg.BodyLen != len(body) {
				t.Fatalf("unexpected upload start: type=%s method=%s len=%d", msg.Type, msg.Method, msg.BodyLen)
			}
			started[msg.ID] = msg.BodyLen
			continue
		}
		if opcode != wsOpBinary || len(payload) != wsBinHeaderLen+wsMaxChunkBytes || payload[1] != 0 {
			t.Fatal("unexpected initial upload frame")
		}
		credit := frameCredit{hex.EncodeToString(payload[2:18]), len(payload) - wsBinHeaderLen}
		received[credit.id] += credit.size
		initial = append(initial, credit)
		if len(initial)*wsMaxChunkBytes > wsRequestWindowMax {
			t.Fatal("parallel uploads exceeded the connection's shared window")
		}
	}

	client.writeJSON(t, wsTextMsg{Type: "req_ack", ID: initial[0].id, Bytes: wsRequestWindowMax + 1})
	request(http.MethodGet, "activity", "")
	opcode, payload := readFrame()
	if opcode != wsOpText {
		t.Fatal("large uploads blocked the next small request or exceeded the window")
	}
	control := decode(payload)
	if control.Type != "req_start" || control.Path != "/api/activity" {
		t.Fatalf("expected prioritized activity request, got %s %s", control.Type, control.Path)
	}
	client.writeJSON(t, wsTextMsg{Type: "res_start", ID: control.ID, Status: http.StatusOK, EOF: true})
	select {
	case got := <-responses:
		if got.method != http.MethodGet || got.status != http.StatusOK || got.err != nil {
			t.Fatalf("small request did not finish independently: %+v", got)
		}
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
	select {
	case got := <-responses:
		t.Fatalf("response timer started before the uploads were delivered: %+v", got)
	case <-time.After(r.wsRequestTimeout + 50*time.Millisecond):
	}

	for _, credit := range initial {
		client.writeJSON(t, wsTextMsg{Type: "req_ack", ID: credit.id, Bytes: credit.size})
	}
	for completed := 0; completed < 2; {
		opcode, payload := readFrame()
		if opcode != wsOpBinary || len(payload) < wsBinHeaderLen || payload[0] != wsBinReqChunk {
			t.Fatal("expected queued upload data after acknowledgment")
		}
		id := hex.EncodeToString(payload[2:18])
		size := len(payload) - wsBinHeaderLen
		received[id] += size
		client.writeJSON(t, wsTextMsg{Type: "req_ack", ID: id, Bytes: size})
		if payload[1]&wsBinFlagEOF != 0 {
			if received[id] != started[id] {
				t.Fatalf("desktop received %d bytes, expected %d", received[id], started[id])
			}
			client.writeJSON(t, wsTextMsg{Type: "res_start", ID: id, Status: http.StatusOK, EOF: true})
			completed++
		}
	}
	for i := 0; i < 2; i++ {
		select {
		case got := <-responses:
			if got.method != http.MethodPost || got.status != http.StatusOK || got.err != nil {
				t.Fatalf("upload did not finish successfully: %+v", got)
			}
		case <-ctx.Done():
			t.Fatal(ctx.Err())
		}
	}
}
