package main

import (
	"bufio"
	"context"
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"
)

func TestTaskShareOneUpstreamFansOutAndRevokes(t *testing.T) {
	r, srv := liveRelayForTest(t)
	owner, _ := testUserAndSession(t, r, "google", "share-owner")
	id, key, credential := registerTestDevice(t, r, owner, "share-device", "Host")
	_, _, otherCredential := registerTestDevice(t, r, owner, "share-other-device", "Other host")
	ws, _ := dialTestWS(t, srv.URL, credential, id, key, "Host")
	defer ws.close()
	token := strings.Repeat("a", 64)
	codeHash := sha256Hex(token)
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	request := func(method, path, shareToken, bearer, hash string, want int) *http.Response {
		t.Helper()
		req, err := http.NewRequestWithContext(ctx, method, srv.URL+path, nil)
		if err != nil {
			t.Fatal(err)
		}
		if shareToken != "" {
			req.Header.Set("X-Naro-Share-Token", shareToken)
		}
		if bearer != "" {
			req.Header.Set("Authorization", "Bearer "+bearer)
		}
		if hash != "" {
			req.Header.Set("X-Naro-Share-Code-Hash", hash)
		}
		resp, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		if resp.StatusCode != want {
			resp.Body.Close()
			t.Fatalf("%s %s: got %d, want %d", method, path, resp.StatusCode, want)
		}
		if path == shareEventsPath && resp.Header.Get("Cache-Control") != "no-store" {
			t.Fatal("public share must not be cached")
		}
		if path != shareEventsPath || want != http.StatusOK {
			resp.Body.Close()
		}
		return resp
	}
	management := "/relay/devices/" + id + "/task-share"
	request("GET", "/share/", "", "", "", http.StatusOK)
	request("GET", "/api/share/progress", token, "", "", http.StatusUnauthorized)
	request("POST", management, "", "", codeHash, http.StatusUnauthorized)
	request("POST", management, "", otherCredential, codeHash, http.StatusUnauthorized)
	request("GET", shareEventsPath, token, "", "", http.StatusNotFound)
	request("POST", management, "", credential, codeHash, http.StatusNoContent)
	if _, found, err := r.store.LookupTaskShare(token); err != nil || found {
		t.Fatal("relay must store only the code hash")
	}
	request("GET", shareEventsPath, "", "", "", http.StatusNotFound)
	request("POST", shareEventsPath, token, "", "", http.StatusMethodNotAllowed)
	request("GET", shareEventsPath+"?x=1", token, "", "", http.StatusNotFound)
	request("GET", "/devices/"+id+"/api/runs", token, "", "", http.StatusUnauthorized)

	upstream := make(chan wsTextMsg, 8)
	updates := make(chan []byte, 1)
	go func() {
		for {
			op, payload, err := ws.readFrame()
			if err != nil {
				return
			}
			var msg wsTextMsg
			if op != wsOpText || json.Unmarshal(payload, &msg) != nil || msg.Type != "req_start" {
				continue
			}
			upstream <- msg
			ws.writeJSON(t, wsTextMsg{Type: "stream_start", ID: msg.ID, ContentType: "text/event-stream"})
			_ = ws.writeBin(wsBinStreamChunk, 0, msg.ID, []byte("event: snapshot\ndata: {\"status\":\"running\",\"title\":\"Shared conversation\",\"turns\":[{\"user\":\"first message\"}]}\n\n"))
			go func(id string) {
				select {
				case update := <-updates:
					_ = ws.writeBin(wsBinStreamChunk, 0, id, update)
				case <-ctx.Done():
				}
			}(msg.ID)
		}
	}()
	var readers []*bufio.Reader
	for range 12 {
		resp := request("GET", shareEventsPath, token, "", "", http.StatusOK)
		defer resp.Body.Close()
		if strings.Contains(resp.Header.Get("Location"), id) {
			t.Fatal("redirect leaked device ID")
		}
		reader := bufio.NewReader(resp.Body)
		if line, _ := reader.ReadString('\n'); line != "event: snapshot\n" {
			t.Fatalf("initial frame: %q", line)
		}
		_, _ = reader.ReadString('\n')
		_, _ = reader.ReadString('\n')
		readers = append(readers, reader)
	}
	if count := len(upstream); count != 1 {
		t.Fatalf("12 visitors should share one upstream, got %d", count)
	}
	msg := <-upstream
	if msg.Method != http.MethodGet || msg.Path != shareEventsPath || !msg.Stream || msg.ShareToken != token || msg.UserID != "" || msg.Cookie != "" {
		t.Fatal("share relay request was not confined to a cookie-free stream")
	}
	// Spacing is deliberately noncanonical: the exact desktop bytes must be broadcast.
	updates <- []byte("event: patch\ndata: { \"status\": \"complete\" }\n\n")
	for _, reader := range readers {
		if line, _ := reader.ReadString('\n'); line != "event: patch\n" {
			t.Fatalf("update frame: %q", line)
		}
		if line, _ := reader.ReadString('\n'); line != "data: { \"status\": \"complete\" }\n" {
			t.Fatalf("expected unchanged desktop patch: %q", line)
		}
		_, _ = reader.ReadString('\n')
	}
	late := request("GET", shareEventsPath, token, "", "", http.StatusOK)
	defer late.Body.Close()
	lateReader := bufio.NewReader(late.Body)
	for _, expected := range []string{"event: snapshot\n", "event: patch\n"} {
		if line, _ := lateReader.ReadString('\n'); line != expected {
			t.Fatalf("late viewer: got %q, want %q", line, expected)
		}
		_, _ = lateReader.ReadString('\n')
		_, _ = lateReader.ReadString('\n')
	}
	if len(upstream) != 0 {
		t.Fatal("late viewer started another upstream")
	}
	readers = append(readers, lateReader)
	request("DELETE", management, "", credential, codeHash, http.StatusNoContent)
	for _, reader := range readers {
		if line, _ := reader.ReadString('\n'); line != "event: revoked\n" {
			t.Fatalf("revocation frame: %q", line)
		}
	}
	request("GET", shareEventsPath, token, "", "", http.StatusNotFound)
}

func TestShareFeedsDropObsoleteUpdatesAndBoundViewerCount(t *testing.T) {
	var feeds shareFeeds
	feed, start := feeds.subscribe("share")
	defer feed.cancel()
	if !start {
		t.Fatal("first viewer must start a feed")
	}
	for i := 1; i < maxShareViewers; i++ {
		got, start := feeds.subscribe("share")
		if got != feed || start {
			t.Fatal("additional viewer started another upstream")
		}
	}
	if got, _ := feeds.subscribe("share"); got != nil {
		t.Fatal("feed exceeded viewer limit")
	}
	checkpoint := []byte("event: snapshot\ndata: {\"title\":\"" + strings.Repeat("a", 100) + "\"}\n\n")
	patch := []byte("event: patch\ndata: {\"operation\":\"second\"}\n\n")
	if feeds.publish("share", feed, patch) {
		t.Fatal("patch without checkpoint was accepted")
	}
	if !feeds.publish("share", feed, checkpoint) || !feeds.publish("share", feed, patch) {
		t.Fatal("valid frame was rejected")
	}
	window, _, _ := feeds.view(feed, 0)
	if len(window) != 2 || string(window[0].wire) != string(checkpoint) || string(window[1].wire) != string(patch) {
		t.Fatal("new viewers must receive the original checkpoint and patch")
	}
	window, _, _ = feeds.view(feed, 1)
	if len(window) != 1 || window[0].version != 2 || string(window[0].wire) != string(patch) {
		t.Fatal("current viewers must receive only the new patch")
	}
	fresh := []byte("event: snapshot\ndata: {\"title\":\"new checkpoint\"}\n\n")
	if !feeds.publish("share", feed, fresh) {
		t.Fatal("next checkpoint was rejected")
	}
	window, _, _ = feeds.view(feed, 1)
	if len(window) != 1 || window[0].version != 3 || string(window[0].wire) != string(fresh) {
		t.Fatal("slow viewers must resume from the latest checkpoint, not a backlog")
	}
}

func TestShareFeedReleasesUpstreamAfterLastViewer(t *testing.T) {
	var feeds shareFeeds
	feed, _ := feeds.subscribe("share")
	defer feed.cancel()
	feeds.unsubscribe("share", feed)
	select {
	case <-feed.ctx.Done():
	case <-time.After(5 * time.Second):
		t.Fatal("upstream still running after the last viewer left")
	}
	feeds.mu.Lock()
	defer feeds.mu.Unlock()
	if len(feeds.byCode) != 0 || feeds.viewers != 0 {
		t.Fatal("idle feed retained viewer admission slots")
	}
}
