package main

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"slices"
	"strings"
	"testing"
)

func linkRequest(r *relay, method, path, body, origin, bearer string, cookies ...*http.Cookie) *httptest.ResponseRecorder {
	req := httptest.NewRequest(method, r.origin+path, strings.NewReader(body))
	if method == http.MethodPost {
		req.Header.Set("Content-Type", "application/json")
	}
	if strings.HasPrefix(path, "/api/auth/callback/apple") {
		req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	}
	req.Header.Set("Origin", origin)
	if bearer != "" {
		req.Header.Set("Authorization", "Bearer "+bearer)
	}
	for _, cookie := range cookies {
		req.AddCookie(cookie)
	}
	rec := httptest.NewRecorder()
	r.ServeHTTP(rec, req)
	return rec
}

func linkResponseCookie(t *testing.T, rec *httptest.ResponseRecorder, name string) *http.Cookie {
	t.Helper()
	for _, cookie := range rec.Result().Cookies() {
		if cookie.Name == sessionCookieName {
			t.Fatal("linking unexpectedly modified the sign-in session cookie")
		}
	}
	for _, cookie := range rec.Result().Cookies() {
		if cookie.Name == name && cookie.Value != "" {
			return cookie
		}
	}
	t.Fatalf("missing %s cookie", name)
	return nil
}

// Issue a provider code bound to the nonce and PKCE challenge from the actual start response.
func grantLink(t *testing.T, idp *mockIDP, start *httptest.ResponseRecorder, provider, subject string) (url.Values, string) {
	t.Helper()
	var result struct {
		AuthURL string `json:"auth_url"`
		PollID  string `json:"poll_id"`
	}
	if start.Code != http.StatusOK || json.Unmarshal(start.Body.Bytes(), &result) != nil {
		t.Fatalf("cannot start linking: %d %s", start.Code, start.Body.String())
	}
	authURL, err := url.Parse(result.AuthURL)
	if err != nil || authURL.Query().Get("state") == "" {
		t.Fatalf("invalid start URL: %s", result.AuthURL)
	}
	q := authURL.Query()
	code := "code-" + q.Get("state")
	idp.mu.Lock()
	idp.issuedCodes[code] = mockIssuedCode{provider: provider, subject: subject, nonce: q.Get("nonce"), codeChallenge: q.Get("code_challenge")}
	idp.mu.Unlock()
	return url.Values{"state": {q.Get("state")}, "code": {code}}, result.PollID
}

func TestWebAccountLink(t *testing.T) {
	r, _ := liveRelayForTest(t)
	idp := newMockIDP(t)
	idp.configureRelay(r)
	uid, session := testUserAndSession(t, r, "github", "owner")
	_, otherSession := testUserAndSession(t, r, "apple", "owned-by-other")
	returnTo := "/devices/chat/?tab=one#settings"
	path := "/api/account/link/web/start?return_to=" + url.QueryEscape(returnTo)
	body := `{"provider":"apple"}`
	if rec := linkRequest(r, "POST", path, body, "https://other.example", "", session); rec.Code != http.StatusForbidden {
		t.Fatalf("cross-origin start: %d", rec.Code)
	}
	if rec := linkRequest(r, "POST", path, body, r.origin, ""); rec.Code != http.StatusUnauthorized {
		t.Fatalf("unauthenticated start: %d", rec.Code)
	}

	for _, tc := range []struct {
		name, subject      string
		finishSession      *http.Cookie
		skipState, revoked bool
		wantError          bool
	}{
		{name: "missing browser cookie", subject: "new", skipState: true, wantError: true},
		{name: "different session at finish", subject: "new", finishSession: otherSession, wantError: true},
		{name: "identity belongs to another user", subject: "owned-by-other", finishSession: session, wantError: true},
		{name: "session revoked during authorization", subject: "new", revoked: true, wantError: true},
		{name: "return from Apple form post", subject: "new", finishSession: session},
	} {
		t.Run(tc.name, func(t *testing.T) {
			initiator, finisher := session, tc.finishSession
			if tc.revoked {
				_, initiator = testUserAndSession(t, r, "github", "owner")
				finisher = initiator
			}
			start := linkRequest(r, "POST", path, body, r.origin, "", initiator)
			form, _ := grantLink(t, idp, start, "apple", tc.subject)
			var stateCookies []*http.Cookie
			if !tc.skipState {
				stateCookies = append(stateCookies, linkResponseCookie(t, start, oauthStateCookieName))
			}
			// Apple's form_post does not carry the Lax session cookie.
			resp := linkRequest(r, "POST", "/api/auth/callback/apple", form.Encode(), "https://appleid.apple.com", "", stateCookies...)
			if !tc.skipState {
				if resp.Code != http.StatusSeeOther || resp.Header().Get("Location") != webLinkFinishPath {
					t.Fatalf("callback did not return to same-site completion: %d %s", resp.Code, resp.Header().Get("Location"))
				}
				k := linkResponseCookie(t, resp, webLinkCookie)
				before, _ := r.store.GetAccount(uid, "github")
				if !slices.Equal(before.Providers, []string{"github"}) {
					t.Fatalf("callback prematurely linked identity: %v", before.Providers)
				}
				if tc.revoked {
					r.store.DeleteSession(initiator.Value)
				}
				resp = linkRequest(r, "GET", webLinkFinishPath, "", "", "", k, finisher)
				replay := linkRequest(r, "GET", webLinkFinishPath, "", "", "", k, finisher)
				if replay.Code != http.StatusBadRequest {
					t.Fatalf("replayed web completion: %d", replay.Code)
				}
			}
			redirect, err := url.Parse(resp.Header().Get("Location"))
			if err != nil || redirect.Path != "/devices/chat/" || redirect.Query().Get("tab") != "one" || redirect.Fragment != "settings" || (redirect.Query().Get("auth_error") != "") != tc.wantError {
				t.Fatalf("unexpected return URL: %s", redirect)
			}
			got, _ := r.store.GetAccount(uid, "github")
			want := []string{"github"}
			if !tc.wantError {
				want = []string{"apple", "github"}
			}
			if !slices.Equal(got.Providers, want) {
				t.Fatalf("linked providers: %v, want %v", got.Providers, want)
			}
		})
	}
	if owner, created, err := r.store.FindOrCreateUserByIdentity("apple", "new"); err != nil || created || owner != uid {
		t.Fatalf("sign-in with linked Apple account: owner %q created %v err %v", owner, created, err)
	}
}

func TestNativeAccountLinkRequiresCallbackProofAndOriginalSession(t *testing.T) {
	r, _ := liveRelayForTest(t)
	idp := newMockIDP(t)
	idp.configureRelay(r)
	uid, session := testUserAndSession(t, r, "github", "owner")
	_, otherSession := testUserAndSession(t, r, "github", "owner")
	verifier := strings.Repeat("v", 48)
	startBody := `{"provider":"google","code_challenge":"` + pkceS256(verifier) + `","callback_url":"naro://auth-callback"}`
	start := linkRequest(r, "POST", "/api/account/link/native/start", startBody, "", session.Value)
	form, pollID := grantLink(t, idp, start, "google", "linked")
	cb := linkRequest(r, "GET", "/api/auth/callback/google?"+form.Encode(), "", "", "")
	callback, err := url.Parse(cb.Header().Get("Location"))
	if err != nil || callback.Scheme != "naro" || callback.Host != "auth-callback" || callback.Query().Get("poll_id") != pollID || callback.Query().Get("code") == "" {
		t.Fatalf("unexpected native callback: %s", callback)
	}
	code := callback.Query().Get("code")
	exchange := func(token, callbackCode, verifier string) *httptest.ResponseRecorder {
		exBody, _ := json.Marshal(map[string]string{"code": callbackCode, "poll_id": pollID, "code_verifier": verifier})
		return linkRequest(r, "POST", "/api/auth/native/exchange", string(exBody), "", token)
	}
	for _, tc := range []struct {
		name, token, code, verifier string
		status                      int
	}{
		{"poll alone", session.Value, "", verifier, http.StatusBadRequest},
		{"wrong proof", session.Value, "wrong-code", verifier, http.StatusUnauthorized},
		{"missing bearer", "", code, verifier, http.StatusForbidden},
		{"different session of same user", otherSession.Value, code, verifier, http.StatusForbidden},
		{"wrong PKCE verifier", session.Value, code, strings.Repeat("w", 48), http.StatusUnauthorized},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if resp := exchange(tc.token, tc.code, tc.verifier); resp.Code != tc.status {
				t.Fatalf("exchange: %d, want %d", resp.Code, tc.status)
			}
			account, _ := r.store.GetAccount(uid, "github")
			if !slices.Equal(account.Providers, []string{"github"}) {
				t.Fatalf("linked prematurely: %v", account.Providers)
			}
		})
	}
	ok := exchange(session.Value, code, verifier)
	var result map[string]string
	if ok.Code != http.StatusOK || json.Unmarshal(ok.Body.Bytes(), &result) != nil || result["status"] != "linked" || result["provider"] != "google" || result["session_token"] != "" || result["user_id"] != uid {
		t.Fatalf("unexpected successful exchange: %d %s", ok.Code, ok.Body.String())
	}
	if resp := exchange(session.Value, code, verifier); resp.Code != http.StatusUnauthorized {
		t.Fatalf("replayed native exchange: %d", resp.Code)
	}
	sessionInfo, valid := r.store.LookupSession(session.Value)
	account, _ := r.store.GetAccount(uid, sessionInfo.Provider)
	if !valid || account.Provider != "github" || !slices.Equal(account.Providers, []string{"github", "google"}) {
		t.Fatalf("native link changed current login or failed to bind identity: %+v", account)
	}
}
