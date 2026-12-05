package main

import (
	"encoding/json"
	"net/http"
	"strings"
	"testing"
)

func TestTaskShareRoutesOnlyReadOnlyProgress(t *testing.T) {
	r, srv := liveRelayForTest(t)
	owner, _ := testUserAndSession(t, r, "google", "share-owner")
	id, key, credential := registerTestDevice(t, r, owner, "share-device", "Host")
	_, _, otherCredential := registerTestDevice(t, r, owner, "share-other-device", "Other host")
	ws, _ := dialTestWS(t, srv.URL, credential, id, key, "Host")
	defer ws.close()
	token := strings.Repeat("a", 64)
	codeHash := sha256Hex(token)
	request := func(method, path, shareToken, bearer, hash string, want int) *http.Response {
		t.Helper()
		req, err := http.NewRequest(method, srv.URL+path, nil)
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
		resp.Body.Close()
		if resp.StatusCode != want {
			t.Fatalf("%s %s: got %d, want %d", method, path, resp.StatusCode, want)
		}
		if strings.HasPrefix(path, shareProgressPath) && resp.Header.Get("Cache-Control") != "no-store" {
			t.Fatal("public progress must not be cached")
		}
		return resp
	}
	management := "/relay/devices/" + id + "/task-share"
	request("GET", "/share/", "", "", "", http.StatusOK)
	request("GET", "/devices/"+id+"/share/", "", "", "", http.StatusNotFound)
	request("POST", management, "", "", codeHash, http.StatusUnauthorized)
	request("POST", management, "", otherCredential, codeHash, http.StatusUnauthorized)
	request("GET", shareProgressPath, token, "", "", http.StatusNotFound)
	request("POST", management, "", credential, codeHash, http.StatusNoContent)
	request("POST", management, "", credential, codeHash, http.StatusNoContent)
	if _, found, err := r.store.LookupTaskShare(token); err != nil || found {
		t.Fatal("relay must store only the code hash")
	}
	request("GET", shareProgressPath, "", "", "", http.StatusNotFound)
	request("GET", shareProgressPath, strings.Repeat("b", 64), "", "", http.StatusNotFound)
	request("POST", shareProgressPath, token, "", "", http.StatusMethodNotAllowed)
	request("GET", shareProgressPath+"?x=1", token, "", "", http.StatusNotFound)
	request("GET", "/devices/"+id+"/api/runs", token, "", "", http.StatusUnauthorized)
	request("GET", "/devices/"+id+"/api/conversations/example/share", token, "", "", http.StatusUnauthorized)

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
	response := request("GET", shareProgressPath, token, "", "", http.StatusOK)
	if strings.Contains(response.Header.Get("Location"), id) {
		t.Fatal("redirect leaked device ID")
	}
	msg := <-requests
	if msg.Method != http.MethodGet || msg.Path != shareProgressPath || msg.ShareToken != token || msg.UserID != "" || msg.Cookie != "" {
		t.Fatal("share relay request was not confined to a cookie-free progress read")
	}
	request("DELETE", management, "", credential, codeHash, http.StatusNoContent)
	request("GET", shareProgressPath, token, "", "", http.StatusNotFound)
}
