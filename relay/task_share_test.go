package main

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"strings"
	"testing"
)

func TestTaskShareRoutesOnlyReadOnlyProgress(t *testing.T) {
	r, srv := liveRelayForTest(t)
	owner, _ := testUserAndSession(t, r, "google", "share-owner")
	id, key, credential := registerTestDevice(t, r, owner, "share-device", "Host")
	ws, _ := dialTestWS(t, srv.URL, credential, id, key, "Host")
	defer ws.close()
	token := strings.Repeat("a", 64)
	mac := hmac.New(sha256.New, key[:])
	mac.Write([]byte("naro-task-share-v1\x00" + owner + "\x00" + token))
	capability := token + "." + base64.RawURLEncoding.EncodeToString(mac.Sum(nil))
	requests := make(chan wsTextMsg, 1)
	go func() {
		for {
			op, payload, err := ws.readFrame()
			if err != nil {
				return
			}
			var msg wsTextMsg
			if op == wsOpText && json.Unmarshal(payload, &msg) == nil && msg.Type == "req_start" {
				requests <- msg
				ws.writeJSON(t, wsTextMsg{Type: "res_start", ID: msg.ID, Status: http.StatusOK, ContentType: "application/json", EOF: true})
				return
			}
		}
	}()
	base := srv.URL + "/devices/" + id
	for _, tc := range []struct {
		method, path, token string
		want                int
	}{
		{"GET", "/share/", "", http.StatusOK},
		{"GET", shareProgressPath, "", http.StatusNotFound},
		{"GET", shareProgressPath, token + "." + strings.Repeat("b", 43), http.StatusNotFound},
		{"POST", shareProgressPath, capability, http.StatusMethodNotAllowed},
		{"GET", shareProgressPath + "?x=1", capability, http.StatusNotFound},
		{"GET", "/api/runs", capability, http.StatusUnauthorized},
		{"GET", "/api/conversations/example/share", capability, http.StatusUnauthorized},
		{"GET", shareProgressPath, capability, http.StatusOK},
	} {
		req, err := http.NewRequest(tc.method, base+tc.path, nil)
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("X-Naro-Share-Token", tc.token)
		if tc.path == shareProgressPath && tc.want == http.StatusOK {
			req.AddCookie(&http.Cookie{Name: scopedCookieV2, Value: "cookie-not-forwarded"})
		}
		resp, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		resp.Body.Close()
		if resp.StatusCode != tc.want {
			t.Fatalf("%s %s: got %d, want %d", tc.method, tc.path, resp.StatusCode, tc.want)
		}
		if strings.HasPrefix(tc.path, shareProgressPath) && resp.Header.Get("Cache-Control") != "no-store" {
			t.Fatal("public progress must not be cached")
		}
	}
	msg := <-requests
	if msg.Method != http.MethodGet || msg.Path != shareProgressPath || msg.ShareToken != token || msg.UserID != "" || msg.Cookie != "" {
		t.Fatal("share relay request was not confined to a cookie-free progress read")
	}
}
