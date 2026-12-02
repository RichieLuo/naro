package main

import (
	"crypto"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"io"
	"math/big"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"testing"
	"time"
)

type mockIDP struct {
	server        *httptest.Server
	rsaKey        *rsa.PrivateKey
	ecKey         *ecdsa.PrivateKey
	appleKeyPEM   string
	mu            sync.Mutex
	issuedCodes   map[string]mockIssuedCode
	nextSubject   string
	nextEmail     string
	forceBadAud   bool
	forceBadNonce bool
	forceBadSig   bool
}

type mockIssuedCode struct {
	provider      string
	nonce         string
	codeChallenge string
	subject       string
	email         string
}

func newMockIDP(t *testing.T) *mockIDP {
	t.Helper()
	rsaKey, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	ecKey, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	pkcs8, err := x509.MarshalPKCS8PrivateKey(ecKey)
	if err != nil {
		t.Fatal(err)
	}
	pemBytes := pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: pkcs8})

	m := &mockIDP{
		rsaKey:      rsaKey,
		ecKey:       ecKey,
		appleKeyPEM: string(pemBytes),
		issuedCodes: make(map[string]mockIssuedCode),
		nextSubject: "sub-default",
		nextEmail:   "same@example.com",
	}

	mux := http.NewServeMux()
	mux.HandleFunc("/jwks", func(w http.ResponseWriter, r *http.Request) {
		eBytes := big.NewInt(int64(m.rsaKey.PublicKey.E)).Bytes()
		xBytes := make([]byte, 32)
		yBytes := make([]byte, 32)
		rx := m.ecKey.PublicKey.X.Bytes()
		ry := m.ecKey.PublicKey.Y.Bytes()
		copy(xBytes[32-len(rx):], rx)
		copy(yBytes[32-len(ry):], ry)
		_ = json.NewEncoder(w).Encode(jwkSet{
			Keys: []jwkKey{
				{
					Kty: "RSA", Kid: "rsa-1", Alg: "RS256", Use: "sig",
					N: base64.RawURLEncoding.EncodeToString(m.rsaKey.PublicKey.N.Bytes()),
					E: base64.RawURLEncoding.EncodeToString(eBytes),
				},
				{
					Kty: "EC", Kid: "ec-1", Alg: "ES256", Use: "sig", Crv: "P-256",
					X: base64.RawURLEncoding.EncodeToString(xBytes),
					Y: base64.RawURLEncoding.EncodeToString(yBytes),
				},
			},
		})
	})

	mux.HandleFunc("/token/", func(w http.ResponseWriter, r *http.Request) {
		provider := strings.TrimPrefix(r.URL.Path, "/token/")
		_ = r.ParseForm()
		code := r.PostForm.Get("code")
		verifier := r.PostForm.Get("code_verifier")

		m.mu.Lock()
		issued, ok := m.issuedCodes[code]
		if ok {
			delete(m.issuedCodes, code)
		}
		badAud := m.forceBadAud
		badNonce := m.forceBadNonce
		badSig := m.forceBadSig
		m.mu.Unlock()

		if !ok || issued.provider != provider {
			http.Error(w, "invalid code", http.StatusBadRequest)
			return
		}
		if issued.codeChallenge != "" && pkceS256(verifier) != issued.codeChallenge {
			http.Error(w, "pkce mismatch", http.StatusBadRequest)
			return
		}
		switch provider {
		case "google":
			aud := "google-client-id"
			if badAud {
				aud = "wrong-audience"
			}
			nonce := issued.nonce
			if badNonce {
				nonce = "wrong-nonce"
			}
			idToken := m.signRS256(t, "https://accounts.google.com", issued.subject, aud, nonce, issued.email, badSig)
			_ = json.NewEncoder(w).Encode(map[string]any{"access_token": "ga-tok", "id_token": idToken})
		case "apple":
			if r.PostForm.Get("client_secret") == "" {
				http.Error(w, "missing apple client_secret jwt", http.StatusUnauthorized)
				return
			}
			aud := "apple-client-id"
			if badAud {
				aud = "wrong-apple-aud"
			}
			nonce := issued.nonce
			if badNonce {
				nonce = "wrong-nonce"
			}
			idToken := m.signES256(t, "https://appleid.apple.com", issued.subject, aud, nonce, issued.email, badSig)
			_ = json.NewEncoder(w).Encode(map[string]any{"access_token": "aa-tok", "id_token": idToken})
		case "github":
			_ = json.NewEncoder(w).Encode(map[string]any{"access_token": "gh-tok-" + issued.subject})
		case "x":
			user, pass, hasBasic := r.BasicAuth()
			if !hasBasic || user != "x-client-id" || pass != "x-client-secret" {
				http.Error(w, "x basic auth required", http.StatusUnauthorized)
				return
			}
			_ = json.NewEncoder(w).Encode(map[string]any{"access_token": "x-tok-" + issued.subject})
		}
	})

	mux.HandleFunc("/github/user", func(w http.ResponseWriter, r *http.Request) {
		tok := strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer ")
		sub := strings.TrimPrefix(tok, "gh-tok-")
		if sub == tok || sub == "" {
			http.Error(w, "unauthorized", http.StatusUnauthorized)
			return
		}
		// Return email/name/avatar too so tests verify relay NEVER stores them!
		_ = json.NewEncoder(w).Encode(map[string]any{
			"id":         100001,
			"login":      "spoofable-handle-" + sub,
			"email":      m.nextEmail,
			"name":       "GitHub Real Name",
			"avatar_url": "https://avatars.example/gh.png",
		})
	})

	mux.HandleFunc("/x/users/me", func(w http.ResponseWriter, r *http.Request) {
		tok := strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer ")
		sub := strings.TrimPrefix(tok, "x-tok-")
		if sub == tok || sub == "" {
			http.Error(w, "unauthorized", http.StatusUnauthorized)
			return
		}
		_ = json.NewEncoder(w).Encode(map[string]any{
			"data": map[string]any{
				"id":       sub,
				"username": "xhandle",
				"name":     "X Real Name",
			},
		})
	})

	m.server = httptest.NewServer(mux)
	t.Cleanup(m.server.Close)
	return m
}

func (m *mockIDP) signRS256(t *testing.T, iss, sub, aud, nonce, email string, corrupt bool) string {
	t.Helper()
	hdr, _ := json.Marshal(map[string]string{"alg": "RS256", "kid": "rsa-1", "typ": "JWT"})
	now := time.Now().Unix()
	pay, _ := json.Marshal(map[string]any{
		"iss": iss, "sub": sub, "aud": aud, "nonce": nonce,
		"iat": now, "exp": now + 600,
		"email": email, "name": "Google Real Name", "picture": "https://img.example/g.png",
	})
	input := base64.RawURLEncoding.EncodeToString(hdr) + "." + base64.RawURLEncoding.EncodeToString(pay)
	digest := sha256.Sum256([]byte(input))
	sig, err := rsa.SignPKCS1v15(rand.Reader, m.rsaKey, crypto.SHA256, digest[:])
	if err != nil {
		t.Fatal(err)
	}
	if corrupt {
		sig[0] ^= 0xff
	}
	return input + "." + base64.RawURLEncoding.EncodeToString(sig)
}

func (m *mockIDP) signES256(t *testing.T, iss, sub, aud, nonce, email string, corrupt bool) string {
	t.Helper()
	hdr, _ := json.Marshal(map[string]string{"alg": "ES256", "kid": "ec-1", "typ": "JWT"})
	now := time.Now().Unix()
	pay, _ := json.Marshal(map[string]any{
		"iss": iss, "sub": sub, "aud": aud, "nonce": nonce,
		"iat": now, "exp": now + 600,
		"email": email,
	})
	input := base64.RawURLEncoding.EncodeToString(hdr) + "." + base64.RawURLEncoding.EncodeToString(pay)
	digest := sha256.Sum256([]byte(input))
	r, s, err := ecdsa.Sign(rand.Reader, m.ecKey, digest[:])
	if err != nil {
		t.Fatal(err)
	}
	sig := make([]byte, 64)
	rb, sb := r.Bytes(), s.Bytes()
	copy(sig[32-len(rb):32], rb)
	copy(sig[64-len(sb):64], sb)
	if corrupt {
		sig[0] ^= 0xff
	}
	return input + "." + base64.RawURLEncoding.EncodeToString(sig)
}

func (m *mockIDP) configureRelay(r *relay) {
	base := m.server.URL
	r.oauth.providers["google"] = oauthProviderConfig{
		Name: "google", ClientID: "google-client-id", ClientSecret: "google-secret",
		AuthURL: base + "/auth/google", TokenURL: base + "/token/google", JWKSURL: base + "/jwks",
		Issuers: []string{"https://accounts.google.com"}, Scope: "openid",
	}
	r.oauth.providers["github"] = oauthProviderConfig{
		Name: "github", ClientID: "github-client-id", ClientSecret: "github-secret",
		AuthURL: base + "/auth/github", TokenURL: base + "/token/github", UserInfoURL: base + "/github/user",
	}
	r.oauth.providers["apple"] = oauthProviderConfig{
		Name: "apple", ClientID: "apple-client-id",
		AppleTeamID: "TEAM123", AppleKeyID: "KEY123", ApplePrivateKey: m.appleKeyPEM,
		AuthURL: base + "/auth/apple", TokenURL: base + "/token/apple", JWKSURL: base + "/jwks",
		Issuers: []string{"https://appleid.apple.com"},
	}
	r.oauth.providers["x"] = oauthProviderConfig{
		Name: "x", ClientID: "x-client-id", ClientSecret: "x-client-secret",
		AuthURL: base + "/auth/x", TokenURL: base + "/token/x", UserInfoURL: base + "/x/users/me",
		Scope: "users.read",
	}
}

func noRedirectClient() *http.Client {
	return &http.Client{
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}
}

func TestAllFourProvidersCallbacksFailuresDuplicatesAndNoEmailMerge(t *testing.T) {
	var r *relay
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		r.ServeHTTP(w, req)
	}))
	defer srv.Close()

	var err error
	r, err = newRelayWithOptions(srv.URL, relayOptions{AllowMemoryStore: true})
	if err != nil {
		t.Fatal(err)
	}
	r.authLimiter = newRateLimiter(1000, time.Minute)
	idp := newMockIDP(t)
	idp.configureRelay(r)

	client := noRedirectClient()
	userIDs := make(map[string]string)

	for _, provider := range []string{"google", "github", "apple", "x"} {
		t.Run(provider+"_normal_and_duplicate", func(t *testing.T) {
			loginResp, err := client.Get(srv.URL + "/api/auth/login/" + provider + "?return_to=/")
			if err != nil || loginResp.StatusCode != http.StatusFound {
				t.Fatalf("login start failed: err=%v resp=%v", err, loginResp)
			}
			stateCookie := loginResp.Cookies()[0]
			authLoc, err := url.Parse(loginResp.Header.Get("Location"))
			loginResp.Body.Close()
			if err != nil {
				t.Fatal(err)
			}
			q := authLoc.Query()
			state := q.Get("state")
			nonce := q.Get("nonce")
			challenge := q.Get("code_challenge")
			if state == "" || challenge == "" || q.Get("code_challenge_method") != "S256" {
				t.Fatalf("missing state or PKCE in %s auth URL: %s", provider, authLoc)
			}
			code := "code-" + provider + "-ok"
			idp.mu.Lock()
			idp.issuedCodes[code] = mockIssuedCode{
				provider: provider, nonce: nonce, codeChallenge: challenge,
				subject: "100001", email: "shared@example.com",
			}
			idp.mu.Unlock()

			// Complete callback (Apple uses form_post POST, others use GET)
			var cbResp *http.Response
			if provider == "apple" {
				form := url.Values{"state": {state}, "code": {code}}
				cbReq, _ := http.NewRequest(http.MethodPost, srv.URL+"/api/auth/callback/apple", strings.NewReader(form.Encode()))
				cbReq.Header.Set("Content-Type", "application/x-www-form-urlencoded")
				cbReq.AddCookie(stateCookie)
				cbResp, err = client.Do(cbReq)
			} else {
				cbReq, _ := http.NewRequest(http.MethodGet, srv.URL+"/api/auth/callback/"+provider+"?state="+url.QueryEscape(state)+"&code="+url.QueryEscape(code), nil)
				cbReq.AddCookie(stateCookie)
				cbResp, err = client.Do(cbReq)
			}
			if err != nil || cbResp.StatusCode != http.StatusFound {
				t.Fatalf("callback failed: err=%v resp=%v", err, cbResp)
			}
			loc := cbResp.Header.Get("Location")
			var sessCookie *http.Cookie
			for _, c := range cbResp.Cookies() {
				if c.Name == sessionCookieName && c.Value != "" {
					sessCookie = c
				}
			}
			cbResp.Body.Close()
			if sessCookie == nil || strings.Contains(loc, "auth_error") {
				t.Fatalf("%s expected session cookie and clean redirect, got loc=%q cookie=%v", provider, loc, sessCookie)
			}

			// Verify /api/account returns user_id and provider
			accReq, _ := http.NewRequest(http.MethodGet, srv.URL+"/api/account", nil)
			accReq.AddCookie(sessCookie)
			accResp, err := client.Do(accReq)
			if err != nil || accResp.StatusCode != 200 {
				t.Fatalf("account fetch failed: %v %v", err, accResp)
			}
			var acc struct {
				UserID   string `json:"user_id"`
				Provider string `json:"provider"`
			}
			_ = json.NewDecoder(accResp.Body).Decode(&acc)
			accResp.Body.Close()
			if acc.UserID == "" || acc.Provider != provider {
				t.Fatalf("unexpected account response: %+v", acc)
			}
			userIDs[provider] = acc.UserID

			// Duplicate callback with same state MUST fail!
			dupReq, _ := http.NewRequest(http.MethodGet, srv.URL+"/api/auth/callback/"+provider+"?state="+url.QueryEscape(state)+"&code="+url.QueryEscape(code), nil)
			dupReq.AddCookie(stateCookie)
			dupResp, err := client.Do(dupReq)
			if err != nil {
				t.Fatal(err)
			}
			dupLoc := dupResp.Header.Get("Location")
			dupResp.Body.Close()
			if !strings.Contains(dupLoc, "auth_error=") {
				t.Fatalf("%s duplicate callback was not rejected: loc=%q", provider, dupLoc)
			}
		})

		// Denied, cancelled, and server_error callbacks
		for _, errCode := range []string{"access_denied", "user_cancelled_authorize", "server_error"} {
			t.Run(provider+"_"+errCode, func(t *testing.T) {
				loginResp, err := client.Get(srv.URL + "/api/auth/login/" + provider)
				if err != nil {
					t.Fatal(err)
				}
				stateCookie := loginResp.Cookies()[0]
				authLoc, _ := url.Parse(loginResp.Header.Get("Location"))
				loginResp.Body.Close()
				state := authLoc.Query().Get("state")

				cbReq, _ := http.NewRequest(http.MethodGet, srv.URL+"/api/auth/callback/"+provider+"?state="+url.QueryEscape(state)+"&error="+errCode, nil)
				cbReq.AddCookie(stateCookie)
				cbResp, err := client.Do(cbReq)
				if err != nil {
					t.Fatal(err)
				}
				loc := cbResp.Header.Get("Location")
				for _, c := range cbResp.Cookies() {
					if c.Name == sessionCookieName && c.Value != "" {
						t.Fatalf("%s error callback unexpectedly issued session cookie", provider)
					}
				}
				cbResp.Body.Close()
				if !strings.Contains(loc, "auth_error=") {
					t.Fatalf("%s error callback did not redirect with auth_error: %q", provider, loc)
				}
			})
		}
	}

	// Verify all 4 providers created 4 DISTINCT internal user IDs even though all had identical email & subject!
	seen := make(map[string]string)
	for prov, uid := range userIDs {
		if other, dup := seen[uid]; dup {
			t.Fatalf("providers %s and %s were auto-merged into same user_id %s!", prov, other, uid)
		}
		seen[uid] = prov
	}

	// Verify stored records contain NO email, real name, or avatar URL (data minimization).
	mem := r.store.(*memRelayStore)
	mem.mu.RLock()
	rawState, err := json.Marshal(struct {
		Users      map[string]UserRecord
		Identities map[string]IdentityRecord
		Sessions   map[string]UserSessionRecord
		Devices    map[string]DeviceRecord
	}{mem.users, mem.identities, mem.sessions, mem.devices})
	mem.mu.RUnlock()
	if err != nil {
		t.Fatal(err)
	}
	stateText := string(rawState)
	for _, forbidden := range []string{"shared@example.com", "Google Real Name", "GitHub Real Name", "X Real Name", "avatars.example"} {
		if strings.Contains(stateText, forbidden) {
			t.Fatalf("relay store leaked minimized profile field %q", forbidden)
		}
	}
}

func TestOIDCRejectsTamperedSignatureAudienceAndNonce(t *testing.T) {
	r, srv := liveRelayForTest(t)
	r.authLimiter = newRateLimiter(1000, time.Minute)
	idp := newMockIDP(t)
	idp.configureRelay(r)
	client := noRedirectClient()

	for _, tc := range []struct {
		name     string
		provider string
		badSig   bool
		badAud   bool
		badNonce bool
	}{
		{"google_bad_sig", "google", true, false, false},
		{"google_bad_aud", "google", false, true, false},
		{"google_bad_nonce", "google", false, false, true},
		{"apple_bad_sig", "apple", true, false, false},
		{"apple_bad_aud", "apple", false, true, false},
		{"apple_bad_nonce", "apple", false, false, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			idp.mu.Lock()
			idp.forceBadSig = tc.badSig
			idp.forceBadAud = tc.badAud
			idp.forceBadNonce = tc.badNonce
			idp.mu.Unlock()

			loginResp, _ := client.Get(srv.URL + "/api/auth/login/" + tc.provider)
			stateCookie := loginResp.Cookies()[0]
			authLoc, _ := url.Parse(loginResp.Header.Get("Location"))
			loginResp.Body.Close()

			code := "code-" + tc.name
			idp.mu.Lock()
			idp.issuedCodes[code] = mockIssuedCode{
				provider: tc.provider, nonce: authLoc.Query().Get("nonce"),
				codeChallenge: authLoc.Query().Get("code_challenge"), subject: "u-bad",
			}
			idp.mu.Unlock()

			cbReq, _ := http.NewRequest(http.MethodGet, srv.URL+"/api/auth/callback/"+tc.provider+"?state="+url.QueryEscape(authLoc.Query().Get("state"))+"&code="+code, nil)
			cbReq.AddCookie(stateCookie)
			cbResp, err := client.Do(cbReq)
			if err != nil {
				t.Fatal(err)
			}
			loc := cbResp.Header.Get("Location")
			cbResp.Body.Close()
			if !strings.Contains(loc, "auth_error=") {
				t.Fatalf("%s was not rejected: loc=%q", tc.name, loc)
			}
		})
	}
}

func TestNativePKCEExchangeFlow(t *testing.T) {
	r, srv := liveRelayForTest(t)
	idp := newMockIDP(t)
	idp.configureRelay(r)
	client := noRedirectClient()

	verifier := strings.Repeat("v", 48)
	challenge := pkceS256(verifier)

	startBody := `{"provider":"github","client_type":"desktop","code_challenge":"` + challenge + `"}`
	startResp, err := client.Post(srv.URL+"/api/auth/native/start", "application/json", strings.NewReader(startBody))
	if err != nil || startResp.StatusCode != 200 {
		t.Fatalf("native start failed: %v %v", err, startResp)
	}
	var startData struct {
		AuthURL string `json:"auth_url"`
		PollID  string `json:"poll_id"`
	}
	_ = json.NewDecoder(startResp.Body).Decode(&startData)
	startResp.Body.Close()

	// Polling before callback returns 202 pending
	pollBody := `{"poll_id":"` + startData.PollID + `","code_verifier":"` + verifier + `"}`
	pendingResp, err := client.Post(srv.URL+"/api/auth/native/exchange", "application/json", strings.NewReader(pollBody))
	if err != nil || pendingResp.StatusCode != http.StatusAccepted {
		t.Fatalf("expected 202 pending, got %v %v", err, pendingResp)
	}
	pendingResp.Body.Close()

	// Complete provider callback
	authLoc, _ := url.Parse(startData.AuthURL)
	idp.mu.Lock()
	idp.issuedCodes["native-code-1"] = mockIssuedCode{
		provider: "github", codeChallenge: authLoc.Query().Get("code_challenge"), subject: "native-1",
	}
	idp.mu.Unlock()
	cbResp, err := client.Get(srv.URL + "/api/auth/callback/github?state=" + url.QueryEscape(authLoc.Query().Get("state")) + "&code=native-code-1")
	if err != nil || cbResp.StatusCode != 200 {
		t.Fatalf("native callback failed: %v %v", err, cbResp)
	}
	callbackHTML, err := io.ReadAll(cbResp.Body)
	cbResp.Body.Close()
	if err != nil {
		t.Fatal(err)
	}
	if cbResp.Header.Get("Cache-Control") != "no-store" ||
		!strings.Contains(string(callbackHTML), `<link rel="stylesheet" href="/auth-result.css">`) {
		t.Fatal("native callback must be uncached and link its same-origin stylesheet")
	}
	if !strings.Contains(string(callbackHTML), `<meta name="theme-color" content="#000000" media="(prefers-color-scheme: dark)">`) {
		t.Fatal("native callback must use black browser chrome in dark mode")
	}
	styleResp, err := client.Get(srv.URL + "/auth-result.css")
	if err != nil {
		t.Fatal(err)
	}
	styleResp.Body.Close()
	if styleResp.StatusCode != http.StatusOK || !strings.HasPrefix(styleResp.Header.Get("Content-Type"), "text/css") {
		t.Fatalf("native result stylesheet unavailable: %d %q", styleResp.StatusCode, styleResp.Header.Get("Content-Type"))
	}

	// Wrong PKCE verifier rejected
	badPoll := `{"poll_id":"` + startData.PollID + `","code_verifier":"` + strings.Repeat("w", 48) + `"}`
	badResp, _ := client.Post(srv.URL+"/api/auth/native/exchange", "application/json", strings.NewReader(badPoll))
	if badResp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401 for wrong verifier, got %d", badResp.StatusCode)
	}
	badResp.Body.Close()

	// Correct PKCE verifier succeeds and returns bearer session token
	okResp, err := client.Post(srv.URL+"/api/auth/native/exchange", "application/json", strings.NewReader(pollBody))
	if err != nil || okResp.StatusCode != 200 {
		t.Fatalf("native exchange failed: %v %v", err, okResp)
	}
	var exData struct {
		SessionToken string `json:"session_token"`
		UserID       string `json:"user_id"`
	}
	_ = json.NewDecoder(okResp.Body).Decode(&exData)
	okResp.Body.Close()
	if exData.SessionToken == "" || exData.UserID == "" {
		t.Fatalf("unexpected exchange data: %+v", exData)
	}

	// Second exchange attempt fails (single-use)
	replayResp, _ := client.Post(srv.URL+"/api/auth/native/exchange", "application/json", strings.NewReader(pollBody))
	if replayResp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401 for replayed native exchange, got %d", replayResp.StatusCode)
	}
	replayResp.Body.Close()
}

func TestTwoUsersStrictIsolationAndAccountDeletion(t *testing.T) {
	r, srv := liveRelayForTest(t)
	userA, cookieA := testUserAndSession(t, r, "google", "user-a")
	userB, cookieB := testUserAndSession(t, r, "github", "user-b")

	devA, keyA, tokA := registerTestDevice(t, r, userA, "host-a", "A 的电脑")
	devB, keyB, tokB := registerTestDevice(t, r, userB, "host-b", "B 的电脑")

	wsA, _ := dialTestWS(t, srv.URL, tokA, devA, keyA, "A 的电脑")
	defer wsA.close()
	wsB, _ := dialTestWS(t, srv.URL, tokB, devB, keyB, "B 的电脑")
	defer wsB.close()

	// User A knowing User B's device ID gets 404 on /access, /pair/challenge, /sessions (no online leak!)
	for _, tc := range []struct {
		method string
		path   string
		body   string
	}{
		{http.MethodGet, "/devices/" + devB + "/api/access", ""},
		{http.MethodPost, "/devices/" + devB + "/api/pair/challenge", `{}`},
		{http.MethodGet, "/devices/" + devB + "/api/sessions/codex", ""},
		{http.MethodPost, "/devices/" + devB + "/api/runs", `{"prompt":"hack"}`},
	} {
		req, _ := http.NewRequest(tc.method, srv.URL+tc.path, strings.NewReader(tc.body))
		req.AddCookie(cookieA)
		if tc.method == http.MethodPost {
			req.Header.Set("Origin", srv.URL)
			req.Header.Set("Content-Type", "application/json")
		}
		resp, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		resp.Body.Close()
		if resp.StatusCode != http.StatusNotFound {
			t.Fatalf("user A accessing B's %s %s expected 404, got %d", tc.method, tc.path, resp.StatusCode)
		}
	}

	// User A cannot hijack B's device_id via /api/account/devices/register
	hijackReq, _ := http.NewRequest(http.MethodPost, srv.URL+"/api/account/devices/register", strings.NewReader(`{"device_id":"`+devB+`","name":"hijack"}`))
	hijackReq.Header.Set("Origin", srv.URL)
	hijackReq.AddCookie(cookieA)
	hijackResp, _ := http.DefaultClient.Do(hijackReq)
	hijackResp.Body.Close()
	if hijackResp.StatusCode != http.StatusForbidden {
		t.Fatalf("expected 403 on device hijack, got %d", hijackResp.StatusCode)
	}

	// User B deletes their account -> B's WSS is disconnected, B's session and relay token stop working, A is unaffected!
	delReq, _ := http.NewRequest(http.MethodPost, srv.URL+"/api/account/delete", strings.NewReader(`{"confirm":true}`))
	delReq.Header.Set("Origin", srv.URL)
	delReq.AddCookie(cookieB)
	delResp, err := http.DefaultClient.Do(delReq)
	if err != nil || delResp.StatusCode != 200 {
		t.Fatalf("delete account failed: %v %v", err, delResp)
	}
	delResp.Body.Close()

	// B's session is immediately invalid
	checkB, _ := http.NewRequest(http.MethodGet, srv.URL+"/api/account", nil)
	checkB.AddCookie(cookieB)
	checkBResp, err := http.DefaultClient.Do(checkB)
	if err != nil {
		t.Fatal(err)
	}
	checkBResp.Body.Close()
	if checkBResp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401 after account deletion, got %d", checkBResp.StatusCode)
	}

	// B's desktop relay token is immediately revoked
	wsRetry, _ := http.NewRequest(http.MethodGet, srv.URL+"/relay/devices/"+devB+"/ws", nil)
	wsRetry.Header.Set("Authorization", "Bearer "+tokB)
	wsRetry.Header.Set("X-Naro-Device-Key", hex.EncodeToString(keyB[:]))
	wsRetryResp, err := http.DefaultClient.Do(wsRetry)
	if err != nil {
		t.Fatal(err)
	}
	wsRetryResp.Body.Close()
	if wsRetryResp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401 for deleted user's desktop relay token, got %d", wsRetryResp.StatusCode)
	}

	// User A is completely unaffected
	checkA, _ := http.NewRequest(http.MethodGet, srv.URL+"/devices/"+devA+"/api/access", nil)
	checkA.AddCookie(cookieA)
	checkAResp, err := http.DefaultClient.Do(checkA)
	if err != nil {
		t.Fatal(err)
	}
	defer checkAResp.Body.Close()
	if checkAResp.StatusCode != 200 {
		t.Fatalf("expected User A still working after B deleted account, got %d", checkAResp.StatusCode)
	}
}

func TestPublicPrivacyAndProvidersEndpointsAccessibleWithoutLogin(t *testing.T) {
	_, srv := liveRelayForTest(t)

	for _, path := range []string{"/api/privacy", "/api/auth/providers"} {
		resp, err := http.Get(srv.URL + path)
		if err != nil || resp.StatusCode != 200 {
			t.Fatalf("expected public 200 on %s, got err=%v resp=%v", path, err, resp)
		}
		var body map[string]any
		if err := json.NewDecoder(resp.Body).Decode(&body); err != nil {
			t.Fatal(err)
		}
		resp.Body.Close()
		if body["relay_url"] != srv.URL {
			t.Fatalf("missing relay_url in %s: %+v", path, body)
		}
	}
}
