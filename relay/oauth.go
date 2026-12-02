package main

import (
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"html"
	"io"
	"net/http"
	"net/url"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"
)

const (
	sessionCookieName    = "naro_session"
	oauthStateCookieName = "naro_oauth_state"
	oauthTxTTL           = 10 * time.Minute
	nativeExchangeTTL    = 2 * time.Minute
	maxPendingOAuthTx    = 4096
)

type oauthProviderConfig struct {
	Name            string
	ClientID        string
	ClientSecret    string
	AuthURL         string
	TokenURL        string
	UserInfoURL     string
	JWKSURL         string
	Issuers         []string
	ExtraAudiences  []string
	Scope           string
	AppleTeamID     string
	AppleKeyID      string
	ApplePrivateKey string
}

func (p oauthProviderConfig) configured() bool {
	if p.ClientID == "" {
		return false
	}
	switch p.Name {
	case "apple":
		return p.ClientSecret != "" || (p.AppleTeamID != "" && p.AppleKeyID != "" && p.ApplePrivateKey != "")
	default:
		return p.ClientSecret != ""
	}
}

type oauthTx struct {
	LinkSessionHash     string
	State               string
	Provider            string
	PKCEVerifier        string
	Nonce               string
	Mode                string // "web" | "native"
	ReturnTo            string
	BrowserBindingHash  string
	NativePollID        string
	NativeCodeChallenge string
	NativeCallbackURL   string
	ExpiresAt           time.Time
}

type nativeExchange struct {
	LinkSessionHash string
	LinkSubject     string
	PollID          string
	Code            string
	CodeChallenge   string
	Status          string // "pending" | "completed" | "error"
	UserID          string
	Provider        string
	ErrorMsg        string
	ExpiresAt       time.Time
}

type verifiedWebLink struct {
	SessionHash string
	Provider    string
	Subject     string
	ReturnTo    string
	ExpiresAt   time.Time
}

const webLinkFinishPath = "/api/account/link/web/finish"
const webLinkCookie = "naro_link_finish"

type oauthManager struct {
	origin     string
	secure     bool
	providers  map[string]oauthProviderConfig
	httpClient *http.Client
	jwks       *jwksCache

	mu        sync.Mutex
	webLinks  map[string]verifiedWebLink
	txs       map[string]oauthTx
	exchanges map[string]*nativeExchange // keyed by PollID
	codeIndex map[string]string          // Code -> PollID
}

func newOAuthManager(origin string, secure bool) *oauthManager {
	providers := map[string]oauthProviderConfig{
		"google": {
			Name:         "google",
			ClientID:     strings.TrimSpace(os.Getenv("NARO_OAUTH_GOOGLE_CLIENT_ID")),
			ClientSecret: strings.TrimSpace(os.Getenv("NARO_OAUTH_GOOGLE_CLIENT_SECRET")),
			AuthURL:      envOrDefault("NARO_OAUTH_GOOGLE_AUTH_URL", "https://accounts.google.com/o/oauth2/v2/auth"),
			TokenURL:     envOrDefault("NARO_OAUTH_GOOGLE_TOKEN_URL", "https://oauth2.googleapis.com/token"),
			JWKSURL:      envOrDefault("NARO_OAUTH_GOOGLE_JWKS_URL", "https://www.googleapis.com/oauth2/v3/certs"),
			Issuers:      []string{"https://accounts.google.com", "accounts.google.com"},
			Scope:        "openid",
		},
		"github": {
			Name:         "github",
			ClientID:     strings.TrimSpace(os.Getenv("NARO_OAUTH_GITHUB_CLIENT_ID")),
			ClientSecret: strings.TrimSpace(os.Getenv("NARO_OAUTH_GITHUB_CLIENT_SECRET")),
			AuthURL:      envOrDefault("NARO_OAUTH_GITHUB_AUTH_URL", "https://github.com/login/oauth/authorize"),
			TokenURL:     envOrDefault("NARO_OAUTH_GITHUB_TOKEN_URL", "https://github.com/login/oauth/access_token"),
			UserInfoURL:  envOrDefault("NARO_OAUTH_GITHUB_USER_URL", "https://api.github.com/user"),
			Scope:        "",
		},
		"apple": {
			Name:            "apple",
			ClientID:        strings.TrimSpace(os.Getenv("NARO_OAUTH_APPLE_CLIENT_ID")),
			ClientSecret:    strings.TrimSpace(os.Getenv("NARO_OAUTH_APPLE_CLIENT_SECRET")),
			AppleTeamID:     strings.TrimSpace(os.Getenv("NARO_OAUTH_APPLE_TEAM_ID")),
			AppleKeyID:      strings.TrimSpace(os.Getenv("NARO_OAUTH_APPLE_KEY_ID")),
			ApplePrivateKey: strings.TrimSpace(os.Getenv("NARO_OAUTH_APPLE_PRIVATE_KEY")),
			AuthURL:         envOrDefault("NARO_OAUTH_APPLE_AUTH_URL", "https://appleid.apple.com/auth/authorize"),
			TokenURL:        envOrDefault("NARO_OAUTH_APPLE_TOKEN_URL", "https://appleid.apple.com/auth/token"),
			JWKSURL:         envOrDefault("NARO_OAUTH_APPLE_JWKS_URL", "https://appleid.apple.com/auth/keys"),
			Issuers:         []string{"https://appleid.apple.com"},
			Scope:           "",
		},
		"x": {
			Name:         "x",
			ClientID:     strings.TrimSpace(os.Getenv("NARO_OAUTH_X_CLIENT_ID")),
			ClientSecret: strings.TrimSpace(os.Getenv("NARO_OAUTH_X_CLIENT_SECRET")),
			AuthURL:      envOrDefault("NARO_OAUTH_X_AUTH_URL", "https://x.com/i/oauth2/authorize"),
			TokenURL:     envOrDefault("NARO_OAUTH_X_TOKEN_URL", "https://api.x.com/2/oauth2/token"),
			UserInfoURL:  envOrDefault("NARO_OAUTH_X_USER_URL", "https://api.x.com/2/users/me"),
			Scope:        envOrDefault("NARO_OAUTH_X_SCOPE", "users.read"),
		},
	}
	if extraAppleAud := strings.TrimSpace(os.Getenv("NARO_OAUTH_APPLE_NATIVE_CLIENT_ID")); extraAppleAud != "" {
		cfg := providers["apple"]
		cfg.ExtraAudiences = []string{extraAppleAud}
		providers["apple"] = cfg
	}
	return &oauthManager{
		origin:    origin,
		secure:    secure,
		providers: providers,
		httpClient: &http.Client{
			Timeout: 12 * time.Second,
			CheckRedirect: func(*http.Request, []*http.Request) error {
				return http.ErrUseLastResponse
			},
		},
		jwks:      newJWKSCache(),
		txs:       make(map[string]oauthTx),
		webLinks:  make(map[string]verifiedWebLink),
		exchanges: make(map[string]*nativeExchange),
		codeIndex: make(map[string]string),
	}
}

func envOrDefault(key, fallback string) string {
	if v := strings.TrimSpace(os.Getenv(key)); v != "" {
		return v
	}
	return fallback
}

func randomURLSafe(nBytes int) (string, error) {
	buf := make([]byte, nBytes)
	if _, err := rand.Read(buf); err != nil {
		return "", err
	}
	return base64.RawURLEncoding.EncodeToString(buf), nil
}

func pkceS256(verifier string) string {
	sum := sha256.Sum256([]byte(verifier))
	return base64.RawURLEncoding.EncodeToString(sum[:])
}

func (m *oauthManager) callbackURL(provider string) string {
	return m.origin + "/api/auth/callback/" + provider
}

func (m *oauthManager) providerMetaList() []map[string]any {
	order := []struct {
		id    string
		label string
	}{
		{"google", "Google"},
		{"github", "GitHub"},
		{"apple", "Apple"},
		{"x", "X"},
	}
	out := make([]map[string]any, 0, len(order))
	for _, item := range order {
		cfg := m.providers[item.id]
		out = append(out, map[string]any{
			"id":           item.id,
			"name":         item.label,
			"configured":   cfg.configured(),
			"callback_url": m.callbackURL(item.id),
		})
	}
	return out
}

func (m *oauthManager) cleanupLocked(now time.Time) {
	for key, link := range m.webLinks {
		if now.After(link.ExpiresAt) {
			delete(m.webLinks, key)
		}
	}
	for k, tx := range m.txs {
		if now.After(tx.ExpiresAt) {
			delete(m.txs, k)
		}
	}
	for pollID, ex := range m.exchanges {
		if now.After(ex.ExpiresAt) {
			if ex.Code != "" {
				delete(m.codeIndex, ex.Code)
			}
			delete(m.exchanges, pollID)
		}
	}
}

func (m *oauthManager) buildAuthURL(cfg oauthProviderConfig, tx oauthTx) (string, error) {
	u, err := url.Parse(cfg.AuthURL)
	if err != nil {
		return "", err
	}
	q := u.Query()
	q.Set("response_type", "code")
	q.Set("client_id", cfg.ClientID)
	q.Set("redirect_uri", m.callbackURL(cfg.Name))
	q.Set("state", tx.State)
	q.Set("code_challenge", pkceS256(tx.PKCEVerifier))
	q.Set("code_challenge_method", "S256")
	if cfg.Scope != "" {
		q.Set("scope", cfg.Scope)
	}
	if cfg.Name == "google" || cfg.Name == "apple" {
		q.Set("nonce", tx.Nonce)
	}
	if cfg.Name == "apple" {
		q.Set("response_mode", "form_post")
	}
	u.RawQuery = q.Encode()
	return u.String(), nil
}

func sanitizeReturnTo(raw string) string {
	raw = strings.TrimSpace(raw)
	if raw == "" || !strings.HasPrefix(raw, "/") || strings.HasPrefix(raw, "//") || strings.ContainsAny(raw, "\r\n\\") {
		return "/"
	}
	if strings.HasPrefix(raw, "/api/") || strings.HasPrefix(raw, "/relay/") {
		return "/"
	}
	return raw
}

func validNativeCallbackURL(raw string) bool {
	if raw == "" {
		return true
	}
	u, err := url.Parse(raw)
	if err != nil || u.User != nil || u.Fragment != "" || u.RawQuery != "" {
		return false
	}
	if u.Scheme == "naro" && strings.EqualFold(u.Host, "auth-callback") && (u.Path == "" || u.Path == "/") {
		return true
	}
	if u.Scheme == "http" && isLoopback(u.Hostname()) && u.Port() != "" && u.Path == "/naro-auth-callback" {
		return true
	}
	return false
}

func (r *relay) handleAuthProviders(w http.ResponseWriter, req *http.Request) {
	if req.Method != http.MethodGet && req.Method != http.MethodHead {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"relay_url":        r.origin,
		"providers":        r.oauth.providerMetaList(),
		"account_linking":  true,
		"privacy_notice":   "Naro 会保存你的登录方式和平台提供的用户标识，用于识别你。连接电脑后，还会保存这台电脑与你的关联。",
		"retention_notice": r.retentionNotice,
	})
}

func (r *relay) handlePrivacyInfo(w http.ResponseWriter, req *http.Request) {
	if req.Method != http.MethodGet && req.Method != http.MethodHead {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"relay_url": r.origin,
		"summary":   "Naro 会保存你的登录方式和平台提供的用户标识，用于识别你。连接电脑后，还会保存这台电脑与你的关联。",
		"stored_records": []string{
			"内部用户 ID、第三方登录方式与平台返回的稳定用户标识（默认不保存邮箱、姓名或头像）",
			"名下电脑的设备 ID、显示名称、归属关系及可撤销的中继接入凭证哈希",
			"活跃登录会话哈希与最近活跃时间",
		},
		"forwarded_content": "任务提示词、回复、附件与文件预览仅通过 WSS 在内存中转发，不写入中继数据存储；但中继服务器在转发过程中可读取明文流量（非端到端加密）。",
		"proxy_logs":        r.retentionNotice,
		"deletion_policy":   "删除账号会立即移除云端用户标识、登录绑定、设备归属与会话记录并切断远程连接；本机项目文件与 CLI 会话历史仍保留在你的电脑磁盘中。",
	})
}

func (r *relay) startWebAuth(w http.ResponseWriter, req *http.Request, provider, linkSessionHash string) {
	if linkSessionHash == "" && req.Method != http.MethodGet {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	if !r.authLimiter.allow(r.clientIP(req)) {
		fail(w, http.StatusTooManyRequests, "登录请求过于频繁，请稍后再试")
		return
	}
	cfg, ok := r.oauth.providers[provider]
	if !ok {
		http.NotFound(w, req)
		return
	}
	if !cfg.configured() {
		fail(w, http.StatusServiceUnavailable, fmt.Sprintf("此中继尚未配置 %s 登录", provider))
		return
	}
	state, err := randomURLSafe(24)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法启动登录流程")
		return
	}
	verifier, err := randomURLSafe(32)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法启动登录流程")
		return
	}
	nonce, err := randomURLSafe(24)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法启动登录流程")
		return
	}
	binding, err := randomURLSafe(24)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法启动登录流程")
		return
	}
	tx := oauthTx{
		State:              state,
		Provider:           provider,
		PKCEVerifier:       verifier,
		Nonce:              nonce,
		Mode:               "web",
		LinkSessionHash:    linkSessionHash,
		ReturnTo:           sanitizeReturnTo(req.URL.Query().Get("return_to")),
		BrowserBindingHash: sha256Hex(binding),
		ExpiresAt:          time.Now().Add(oauthTxTTL),
	}
	authURL, err := r.oauth.buildAuthURL(cfg, tx)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法构造第三方授权地址")
		return
	}

	r.oauth.mu.Lock()
	r.oauth.cleanupLocked(time.Now())
	if len(r.oauth.txs)+len(r.oauth.webLinks) >= maxPendingOAuthTx {
		r.oauth.mu.Unlock()
		fail(w, http.StatusServiceUnavailable, "登录请求较多，请稍后重试")
		return
	}
	r.oauth.txs[state] = tx
	r.oauth.mu.Unlock()

	sameSite := http.SameSiteLaxMode
	if provider == "apple" && r.secure {
		// Apple returns via cross-site POST (form_post), which requires SameSite=None; Secure.
		sameSite = http.SameSiteNoneMode
	}
	http.SetCookie(w, &http.Cookie{
		Name:     oauthStateCookieName,
		Value:    binding,
		Path:     "/api/auth/callback/",
		MaxAge:   int(oauthTxTTL / time.Second),
		HttpOnly: true,
		Secure:   r.secure,
		SameSite: sameSite,
	})
	if linkSessionHash != "" {
		writeJSON(w, http.StatusOK, map[string]string{"auth_url": authURL})
		return
	}
	http.Redirect(w, req, authURL, http.StatusFound)
}

func (r *relay) handleNativeAuthStart(w http.ResponseWriter, req *http.Request, linkSessionHash string) {
	if req.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	if !r.authLimiter.allow(r.clientIP(req)) {
		fail(w, http.StatusTooManyRequests, "登录请求过于频繁，请稍后再试")
		return
	}
	var payload struct {
		Provider      string `json:"provider"`
		ClientType    string `json:"client_type"`
		CodeChallenge string `json:"code_challenge"`
		CallbackURL   string `json:"callback_url"`
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, req.Body, 8192))
	if err != nil || json.Unmarshal(body, &payload) != nil {
		fail(w, http.StatusBadRequest, "登录请求参数无效")
		return
	}
	cfg, ok := r.oauth.providers[payload.Provider]
	if !ok {
		fail(w, http.StatusBadRequest, "不支持的登录方式")
		return
	}
	if !cfg.configured() {
		fail(w, http.StatusServiceUnavailable, fmt.Sprintf("此中继尚未配置 %s 登录", payload.Provider))
		return
	}
	if len(payload.CodeChallenge) < 43 || len(payload.CodeChallenge) > 128 {
		fail(w, http.StatusBadRequest, "缺少有效的 PKCE 校验参数")
		return
	}
	if !validNativeCallbackURL(payload.CallbackURL) || (linkSessionHash != "" && payload.CallbackURL == "") {
		fail(w, http.StatusBadRequest, "回调地址无效")
		return
	}
	state, err := randomURLSafe(24)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法启动登录流程")
		return
	}
	verifier, err := randomURLSafe(32)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法启动登录流程")
		return
	}
	nonce, err := randomURLSafe(24)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法启动登录流程")
		return
	}
	pollID, err := randomURLSafe(24)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法启动登录流程")
		return
	}
	tx := oauthTx{
		State:               state,
		Provider:            payload.Provider,
		PKCEVerifier:        verifier,
		Nonce:               nonce,
		Mode:                "native",
		LinkSessionHash:     linkSessionHash,
		NativePollID:        pollID,
		NativeCodeChallenge: payload.CodeChallenge,
		NativeCallbackURL:   payload.CallbackURL,
		ExpiresAt:           time.Now().Add(oauthTxTTL),
	}
	authURL, err := r.oauth.buildAuthURL(cfg, tx)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法构造第三方授权地址")
		return
	}
	r.oauth.mu.Lock()
	r.oauth.cleanupLocked(time.Now())
	if len(r.oauth.txs)+len(r.oauth.webLinks) >= maxPendingOAuthTx {
		r.oauth.mu.Unlock()
		fail(w, http.StatusServiceUnavailable, "登录请求较多，请稍后重试")
		return
	}
	r.oauth.txs[state] = tx
	r.oauth.exchanges[pollID] = &nativeExchange{
		LinkSessionHash: linkSessionHash,
		PollID:          pollID,
		CodeChallenge:   payload.CodeChallenge,
		Status:          "pending",
		Provider:        payload.Provider,
		ExpiresAt:       time.Now().Add(oauthTxTTL),
	}
	r.oauth.mu.Unlock()

	writeJSON(w, http.StatusOK, map[string]any{
		"auth_url":   authURL,
		"poll_id":    pollID,
		"expires_in": int(oauthTxTTL / time.Second),
	})
}

func (r *relay) handleNativeAuthExchange(w http.ResponseWriter, req *http.Request) {
	if req.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	if !r.authLimiter.allow(r.clientIP(req)) {
		fail(w, http.StatusTooManyRequests, "登录校验过于频繁，请稍后再试")
		return
	}
	var payload struct {
		Code         string `json:"code"`
		PollID       string `json:"poll_id"`
		CodeVerifier string `json:"code_verifier"`
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, req.Body, 8192))
	if err != nil || json.Unmarshal(body, &payload) != nil {
		fail(w, http.StatusBadRequest, "参数无效")
		return
	}
	if len(payload.CodeVerifier) < 43 || len(payload.CodeVerifier) > 128 {
		fail(w, http.StatusBadRequest, "缺少 PKCE verifier")
		return
	}
	computed := pkceS256(payload.CodeVerifier)

	r.oauth.mu.Lock()
	now := time.Now()
	r.oauth.cleanupLocked(now)

	pollID := strings.TrimSpace(payload.PollID)
	if pollID == "" && payload.Code != "" {
		pollID = r.oauth.codeIndex[payload.Code]
	}
	ex, ok := r.oauth.exchanges[pollID]
	if !ok || now.After(ex.ExpiresAt) {
		r.oauth.mu.Unlock()
		fail(w, http.StatusUnauthorized, "登录凭证无效或已过期，请重新登录")
		return
	}
	if subtle.ConstantTimeCompare([]byte(computed), []byte(ex.CodeChallenge)) != 1 {
		r.oauth.mu.Unlock()
		fail(w, http.StatusUnauthorized, "PKCE 校验失败")
		return
	}
	if ex.LinkSessionHash != "" {
		token := requestSessionToken(req)
		if token == "" || sha256Hex(token) != ex.LinkSessionHash || !r.verifyWriteOrigin(req) {
			r.oauth.mu.Unlock()
			fail(w, http.StatusForbidden, "请使用发起绑定的登录会话")
			return
		}
		if payload.Code == "" {
			r.oauth.mu.Unlock()
			fail(w, http.StatusBadRequest, "缺少绑定回调凭证")
			return
		}
	}
	if ex.Status == "pending" {
		r.oauth.mu.Unlock()
		writeJSON(w, http.StatusAccepted, map[string]any{"status": "pending"})
		return
	}
	if ex.Status == "error" {
		msg := ex.ErrorMsg
		delete(r.oauth.exchanges, pollID)
		if ex.Code != "" {
			delete(r.oauth.codeIndex, ex.Code)
		}
		r.oauth.mu.Unlock()
		fail(w, http.StatusUnauthorized, msg)
		return
	}
	if payload.Code != "" && subtle.ConstantTimeCompare([]byte(payload.Code), []byte(ex.Code)) != 1 {
		r.oauth.mu.Unlock()
		fail(w, http.StatusUnauthorized, "登录交换码无效")
		return
	}
	// Consume single-use exchange record immediately.
	userID := ex.UserID
	provider := ex.Provider
	linkHash, linkSubject := ex.LinkSessionHash, ex.LinkSubject
	if ex.Code != "" {
		delete(r.oauth.codeIndex, ex.Code)
	}
	delete(r.oauth.exchanges, pollID)
	r.oauth.mu.Unlock()

	if linkHash != "" {
		id, err := r.store.LinkIdentity(linkHash, provider, linkSubject)
		if err != nil {
			status, msg := linkError(err)
			fail(w, status, msg)
			return
		}
		writeJSON(w, http.StatusOK, map[string]string{"status": "linked", "user_id": id, "provider": provider})
		return
	}
	rawToken, sess, err := r.store.CreateSession(userID, provider)
	if err != nil {
		fail(w, http.StatusInternalServerError, "无法创建登录会话")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"status":        "ok",
		"session_token": rawToken,
		"user_id":       sess.UserID,
		"provider":      sess.Provider,
		"expires_at":    sess.ExpiresAt,
	})
}

func (r *relay) handleAuthCallback(w http.ResponseWriter, req *http.Request, provider string) {
	if req.Method != http.MethodGet && !(provider == "apple" && req.Method == http.MethodPost) {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	if !r.authLimiter.allow(r.clientIP(req)) {
		fail(w, http.StatusTooManyRequests, "登录回调过于频繁，请稍后再试")
		return
	}
	cfg, ok := r.oauth.providers[provider]
	if !ok || !cfg.configured() {
		fail(w, http.StatusNotFound, "登录提供方未配置")
		return
	}

	var state, code, oauthErr, oauthErrDesc string
	if req.Method == http.MethodPost {
		req.Body = http.MaxBytesReader(w, req.Body, 16<<10)
		if err := req.ParseForm(); err != nil {
			fail(w, http.StatusBadRequest, "回调表单无效")
			return
		}
		state = req.PostForm.Get("state")
		code = req.PostForm.Get("code")
		oauthErr = req.PostForm.Get("error")
		oauthErrDesc = req.PostForm.Get("error_description")
	} else {
		q := req.URL.Query()
		state = q.Get("state")
		code = q.Get("code")
		oauthErr = q.Get("error")
		oauthErrDesc = q.Get("error_description")
	}

	// Clear state cookie immediately.
	http.SetCookie(w, &http.Cookie{
		Name:     oauthStateCookieName,
		Value:    "",
		Path:     "/api/auth/callback/",
		MaxAge:   -1,
		HttpOnly: true,
		Secure:   r.secure,
		SameSite: http.SameSiteLaxMode,
	})

	if state == "" {
		r.finishAuthFailure(w, req, oauthTx{Mode: "web", ReturnTo: "/"}, "登录状态参数缺失，请重新发起登录")
		return
	}

	// Atomically take and consume the OAuth transaction so duplicate callbacks always fail.
	r.oauth.mu.Lock()
	r.oauth.cleanupLocked(time.Now())
	tx, exists := r.oauth.txs[state]
	if exists {
		delete(r.oauth.txs, state)
	}
	r.oauth.mu.Unlock()

	if !exists || tx.Provider != provider || time.Now().After(tx.ExpiresAt) {
		r.finishAuthFailure(w, req, oauthTx{Mode: "web", ReturnTo: "/"}, "登录请求已失效或已被使用，请重新登录")
		return
	}

	if tx.Mode == "web" {
		cookie, err := req.Cookie(oauthStateCookieName)
		if err != nil || subtle.ConstantTimeCompare([]byte(sha256Hex(cookie.Value)), []byte(tx.BrowserBindingHash)) != 1 {
			r.finishAuthFailure(w, req, tx, "浏览器登录状态校验失败，请重新登录")
			return
		}
	}

	if oauthErr != "" {
		msg := friendlyOAuthError(oauthErr, oauthErrDesc)
		r.finishAuthFailure(w, req, tx, msg)
		return
	}
	if code == "" {
		r.finishAuthFailure(w, req, tx, "第三方未返回授权码，请重试")
		return
	}

	subject, err := r.oauth.exchangeAndVerify(cfg, code, tx)
	if err != nil {
		r.finishAuthFailure(w, req, tx, "身份验证失败，请重新登录")
		return
	}

	var userID string
	if tx.LinkSessionHash == "" {
		userID, _, err = r.store.FindOrCreateUserByIdentity(provider, subject)
		if err != nil {
			r.finishAuthFailure(w, req, tx, "无法保存登录状态，请稍后重试")
			return
		}
	} else if tx.Mode == "web" {
		r.redirectToWebLinkFinish(w, req, tx, subject)
		return
	}

	if tx.Mode == "native" {
		exCode, err := randomURLSafe(24)
		if err != nil {
			r.finishAuthFailure(w, req, tx, "无法完成客户端登录")
			return
		}
		r.oauth.mu.Lock()
		if ex, ok := r.oauth.exchanges[tx.NativePollID]; ok {
			ex.Status = "completed"
			ex.Code = exCode
			if tx.LinkSessionHash != "" {
				ex.LinkSubject = subject
			}
			ex.UserID = userID
			ex.Provider = provider
			ex.ExpiresAt = time.Now().Add(nativeExchangeTTL)
			r.oauth.codeIndex[exCode] = tx.NativePollID
		}
		r.oauth.mu.Unlock()

		if tx.NativeCallbackURL != "" {
			u, err := url.Parse(tx.NativeCallbackURL)
			if err == nil {
				q := u.Query()
				q.Set("code", exCode)
				q.Set("poll_id", tx.NativePollID)
				u.RawQuery = q.Encode()
				http.Redirect(w, req, u.String(), http.StatusFound)
				return
			}
		}
		renderNativeAuthResult(w, true, "现在可以关闭此页面，返回 Naro 应用。")
		return
	}

	rawToken, _, err := r.store.CreateSession(userID, provider)
	if err != nil {
		r.finishAuthFailure(w, req, tx, "无法创建登录会话")
		return
	}
	http.SetCookie(w, &http.Cookie{
		Name:     sessionCookieName,
		Value:    rawToken,
		Path:     "/",
		MaxAge:   int(userSessionDuration / time.Second),
		HttpOnly: true,
		Secure:   r.secure,
		SameSite: http.SameSiteLaxMode,
	})
	http.Redirect(w, req, tx.ReturnTo, http.StatusFound)
}

func linkError(err error) (int, string) {
	switch {
	case errors.Is(err, errIdentityInUse), errors.Is(err, errProviderInUse):
		return http.StatusConflict, err.Error()
	case errors.Is(err, errLinkSession):
		return http.StatusUnauthorized, err.Error()
	default:
		return http.StatusInternalServerError, "无法绑定登录方式，请稍后重试"
	}
}

// A top-level GET can recheck the original Lax session cookie even when Apple
// submitted a cross-site POST. Only the browser holding this short-lived cookie can finish.
func (r *relay) redirectToWebLinkFinish(w http.ResponseWriter, req *http.Request, tx oauthTx, subject string) {
	proof, err := randomURLSafe(32)
	if err != nil {
		r.finishAuthFailure(w, req, tx, "无法完成账号绑定")
		return
	}
	r.oauth.mu.Lock()
	r.oauth.webLinks[sha256Hex(proof)] = verifiedWebLink{
		SessionHash: tx.LinkSessionHash, Provider: tx.Provider, Subject: subject,
		ReturnTo: tx.ReturnTo, ExpiresAt: time.Now().Add(nativeExchangeTTL),
	}
	r.oauth.mu.Unlock()
	http.SetCookie(w, &http.Cookie{Name: webLinkCookie, Value: proof, Path: webLinkFinishPath,
		HttpOnly: true, Secure: r.secure, SameSite: http.SameSiteLaxMode, MaxAge: int(nativeExchangeTTL.Seconds())})
	http.Redirect(w, req, webLinkFinishPath, http.StatusSeeOther)
}

func (r *relay) finishWebLink(w http.ResponseWriter, req *http.Request) {
	if req.Method != http.MethodGet {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	cookie, err := req.Cookie(webLinkCookie)
	if err != nil {
		fail(w, http.StatusBadRequest, "绑定请求已失效")
		return
	}
	http.SetCookie(w, &http.Cookie{Name: webLinkCookie, Path: webLinkFinishPath, MaxAge: -1,
		HttpOnly: true, Secure: r.secure, SameSite: http.SameSiteLaxMode})
	key := sha256Hex(cookie.Value)
	r.oauth.mu.Lock()
	r.oauth.cleanupLocked(time.Now())
	link, ok := r.oauth.webLinks[key]
	delete(r.oauth.webLinks, key)
	r.oauth.mu.Unlock()
	if !ok {
		fail(w, http.StatusBadRequest, "绑定请求已失效")
		return
	}
	sess, err := req.Cookie(sessionCookieName)
	if err != nil || sha256Hex(sess.Value) != link.SessionHash {
		r.finishAuthFailure(w, req, oauthTx{ReturnTo: link.ReturnTo}, "请使用发起绑定的登录会话")
		return
	}
	if _, err := r.store.LinkIdentity(link.SessionHash, link.Provider, link.Subject); err != nil {
		_, msg := linkError(err)
		r.finishAuthFailure(w, req, oauthTx{ReturnTo: link.ReturnTo}, msg)
		return
	}
	http.Redirect(w, req, link.ReturnTo, http.StatusSeeOther)
}

func (r *relay) finishAuthFailure(w http.ResponseWriter, req *http.Request, tx oauthTx, message string) {
	if tx.Mode == "native" {
		r.oauth.mu.Lock()
		if ex, ok := r.oauth.exchanges[tx.NativePollID]; ok {
			ex.Status = "error"
			ex.ErrorMsg = message
			ex.ExpiresAt = time.Now().Add(nativeExchangeTTL)
		}
		r.oauth.mu.Unlock()
		if tx.NativeCallbackURL != "" {
			if u, err := url.Parse(tx.NativeCallbackURL); err == nil {
				q := u.Query()
				q.Set("error", message)
				q.Set("poll_id", tx.NativePollID)
				u.RawQuery = q.Encode()
				http.Redirect(w, req, u.String(), http.StatusFound)
				return
			}
		}
		renderNativeAuthResult(w, false, message)
		return
	}
	target, err := url.Parse(sanitizeReturnTo(tx.ReturnTo))
	if err != nil {
		target = &url.URL{Path: "/"}
	}
	q := target.Query()
	q.Set("auth_error", message)
	target.RawQuery = q.Encode()
	http.Redirect(w, req, target.String(), http.StatusFound)
}

func renderNativeAuthResult(w http.ResponseWriter, ok bool, message string) {
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	status := http.StatusOK
	title := "登录完成"
	result := "success"
	if !ok {
		status = http.StatusBadRequest
		title = "登录未完成"
		result = "failure"
	}
	w.WriteHeader(status)
	escapedTitle := html.EscapeString(title)
	_, _ = fmt.Fprintf(w, `<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
  <meta name="theme-color" content="#f3f6fb" media="(prefers-color-scheme: light)">
  <meta name="theme-color" content="#000000" media="(prefers-color-scheme: dark)">
  <title>Naro %s</title>
  <link rel="icon" href="/icons/192.png">
  <link rel="stylesheet" href="/auth-result.css">
</head>
<body>
  <main class="auth-result-card auth-result-%s">
    <div class="auth-result-brand">
      <img src="/icons/192.png" width="36" height="36" alt="">
      <span>Naro</span>
    </div>
    <div class="auth-result-mark" aria-hidden="true"></div>
    <h1>%s</h1>
    <p>%s</p>
  </main>
</body>
</html>`, escapedTitle, result, escapedTitle, html.EscapeString(message))
}

func friendlyOAuthError(code, _ string) string {
	switch strings.ToLower(strings.TrimSpace(code)) {
	case "access_denied", "user_cancelled_authorize", "consent_required":
		return "已取消第三方登录授权"
	default:
		return "第三方登录返回错误，请重试"
	}
}

func (m *oauthManager) exchangeAndVerify(cfg oauthProviderConfig, code string, tx oauthTx) (string, error) {
	switch cfg.Name {
	case "google":
		return m.exchangeOIDC(cfg, code, tx, cfg.ClientSecret)
	case "apple":
		secret := cfg.ClientSecret
		if secret == "" {
			var err error
			secret, err = signAppleClientSecret(cfg.AppleTeamID, cfg.ClientID, cfg.AppleKeyID, cfg.ApplePrivateKey)
			if err != nil {
				return "", err
			}
		}
		return m.exchangeOIDC(cfg, code, tx, secret)
	case "github":
		return m.exchangeGitHub(cfg, code, tx)
	case "x":
		return m.exchangeX(cfg, code, tx)
	default:
		return "", errInvalidProvider
	}
}

func (m *oauthManager) exchangeOIDC(cfg oauthProviderConfig, code string, tx oauthTx, clientSecret string) (string, error) {
	form := url.Values{}
	form.Set("grant_type", "authorization_code")
	form.Set("code", code)
	form.Set("redirect_uri", m.callbackURL(cfg.Name))
	form.Set("client_id", cfg.ClientID)
	form.Set("client_secret", clientSecret)
	form.Set("code_verifier", tx.PKCEVerifier)

	req, err := http.NewRequest(http.MethodPost, cfg.TokenURL, strings.NewReader(form.Encode()))
	if err != nil {
		return "", err
	}
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	req.Header.Set("Accept", "application/json")
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("oidc token endpoint returned %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, 256<<10))
	if err != nil {
		return "", err
	}
	var tokenResp struct {
		IDToken string `json:"id_token"`
	}
	if err := json.Unmarshal(body, &tokenResp); err != nil || tokenResp.IDToken == "" {
		return "", errors.New("missing id_token")
	}
	audiences := append([]string{cfg.ClientID}, cfg.ExtraAudiences...)
	return m.jwks.verifyIDToken(m.httpClient, tokenResp.IDToken, cfg.JWKSURL, cfg.Issuers, audiences, tx.Nonce)
}

func (m *oauthManager) exchangeGitHub(cfg oauthProviderConfig, code string, tx oauthTx) (string, error) {
	form := url.Values{}
	form.Set("client_id", cfg.ClientID)
	form.Set("client_secret", cfg.ClientSecret)
	form.Set("code", code)
	form.Set("redirect_uri", m.callbackURL(cfg.Name))
	form.Set("code_verifier", tx.PKCEVerifier)

	req, err := http.NewRequest(http.MethodPost, cfg.TokenURL, strings.NewReader(form.Encode()))
	if err != nil {
		return "", err
	}
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	req.Header.Set("Accept", "application/json")
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("github token endpoint returned %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, 256<<10))
	if err != nil {
		return "", err
	}
	var tokenResp struct {
		AccessToken string `json:"access_token"`
		Error       string `json:"error"`
	}
	if err := json.Unmarshal(body, &tokenResp); err != nil || tokenResp.AccessToken == "" || tokenResp.Error != "" {
		return "", errors.New("github token exchange failed")
	}

	userReq, err := http.NewRequest(http.MethodGet, cfg.UserInfoURL, nil)
	if err != nil {
		return "", err
	}
	userReq.Header.Set("Authorization", "Bearer "+tokenResp.AccessToken)
	userReq.Header.Set("Accept", "application/vnd.github+json")
	userReq.Header.Set("X-GitHub-Api-Version", "2022-11-28")
	userReq.Header.Set("User-Agent", "Naro-Relay")
	userResp, err := m.httpClient.Do(userReq)
	if err != nil {
		return "", err
	}
	defer userResp.Body.Close()
	if userResp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("github user api returned %d", userResp.StatusCode)
	}
	userBody, err := io.ReadAll(io.LimitReader(userResp.Body, 256<<10))
	if err != nil {
		return "", err
	}
	var ghUser struct {
		ID int64 `json:"id"`
	}
	if err := json.Unmarshal(userBody, &ghUser); err != nil || ghUser.ID <= 0 {
		return "", errors.New("github user id missing")
	}
	return strconv.FormatInt(ghUser.ID, 10), nil
}

func (m *oauthManager) exchangeX(cfg oauthProviderConfig, code string, tx oauthTx) (string, error) {
	form := url.Values{}
	form.Set("grant_type", "authorization_code")
	form.Set("code", code)
	form.Set("redirect_uri", m.callbackURL(cfg.Name))
	form.Set("code_verifier", tx.PKCEVerifier)
	form.Set("client_id", cfg.ClientID)

	req, err := http.NewRequest(http.MethodPost, cfg.TokenURL, strings.NewReader(form.Encode()))
	if err != nil {
		return "", err
	}
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	req.Header.Set("Accept", "application/json")
	req.SetBasicAuth(cfg.ClientID, cfg.ClientSecret)
	resp, err := m.httpClient.Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("x token endpoint returned %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, 256<<10))
	if err != nil {
		return "", err
	}
	var tokenResp struct {
		AccessToken string `json:"access_token"`
	}
	if err := json.Unmarshal(body, &tokenResp); err != nil || tokenResp.AccessToken == "" {
		return "", errors.New("x token exchange failed")
	}

	userReq, err := http.NewRequest(http.MethodGet, cfg.UserInfoURL, nil)
	if err != nil {
		return "", err
	}
	userReq.Header.Set("Authorization", "Bearer "+tokenResp.AccessToken)
	userReq.Header.Set("Accept", "application/json")
	userResp, err := m.httpClient.Do(userReq)
	if err != nil {
		return "", err
	}
	defer userResp.Body.Close()
	if userResp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("x user api returned %d", userResp.StatusCode)
	}
	userBody, err := io.ReadAll(io.LimitReader(userResp.Body, 256<<10))
	if err != nil {
		return "", err
	}
	var xUser struct {
		Data struct {
			ID string `json:"id"`
		} `json:"data"`
	}
	if err := json.Unmarshal(userBody, &xUser); err != nil || strings.TrimSpace(xUser.Data.ID) == "" {
		return "", errors.New("x user id missing")
	}
	return strings.TrimSpace(xUser.Data.ID), nil
}

func requestSessionToken(req *http.Request) string {
	if bearer, ok := strings.CutPrefix(req.Header.Get("Authorization"), "Bearer "); ok && bearer != "" {
		return strings.TrimSpace(bearer)
	}
	if cookie, err := req.Cookie(sessionCookieName); err == nil {
		return cookie.Value
	}
	return ""
}

func (r *relay) authenticateUser(req *http.Request) (UserSessionRecord, string, bool) {
	token := requestSessionToken(req)
	if token != "" {
		if sess, ok := r.store.LookupSession(token); ok {
			return sess, token, true
		}
	}
	return UserSessionRecord{}, "", false
}

func (r *relay) verifyWriteOrigin(req *http.Request) bool {
	// Native clients authenticating via Authorization: Bearer are not vulnerable to cookie CSRF.
	if strings.HasPrefix(req.Header.Get("Authorization"), "Bearer ") && req.Header.Get("Origin") == "" {
		return true
	}
	return req.Header.Get("Origin") == r.origin
}

func (r *relay) handleAuthLogout(w http.ResponseWriter, req *http.Request) {
	if req.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	if !r.verifyWriteOrigin(req) {
		fail(w, http.StatusForbidden, "请求来源不匹配")
		return
	}
	if _, rawToken, ok := r.authenticateUser(req); ok {
		r.store.DeleteSession(rawToken)
	}
	http.SetCookie(w, &http.Cookie{
		Name:     sessionCookieName,
		Value:    "",
		Path:     "/",
		MaxAge:   -1,
		HttpOnly: true,
		Secure:   r.secure,
		SameSite: http.SameSiteLaxMode,
	})
	w.WriteHeader(http.StatusNoContent)
}

func (r *relay) handleAccount(w http.ResponseWriter, req *http.Request) {
	rest := strings.TrimPrefix(req.URL.Path, "/api/account")
	sess, _, ok := r.authenticateUser(req)
	if !ok {
		writeJSON(w, http.StatusUnauthorized, map[string]any{
			"code":  "login_required",
			"error": "请先登录 Naro 账号",
		})
		return
	}
	switch {
	case rest == "" && req.Method == http.MethodGet:
		summary, exists := r.store.GetAccount(sess.UserID, sess.Provider)
		if !exists {
			fail(w, http.StatusUnauthorized, "登录已失效，请重新登录")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{
			"user_id":    summary.UserID,
			"provider":   summary.Provider,
			"providers":  summary.Providers,
			"created_at": summary.CreatedAt,
			"relay_url":  r.origin,
			"devices":    r.userDeviceSnapshots(sess.UserID),
		})
	case (rest == "/link/web/start" || rest == "/link/native/start") && req.Method == http.MethodPost:
		if !r.verifyWriteOrigin(req) {
			fail(w, http.StatusForbidden, "请求来源不匹配")
			return
		}
		if rest == "/link/native/start" {
			r.handleNativeAuthStart(w, req, sess.TokenHash)
			return
		}
		var payload struct {
			Provider string `json:"provider"`
		}
		if err := json.NewDecoder(http.MaxBytesReader(w, req.Body, 4096)).Decode(&payload); err != nil {
			fail(w, http.StatusBadRequest, "绑定请求参数无效")
			return
		}
		r.startWebAuth(w, req, payload.Provider, sess.TokenHash)
	case rest == "/devices" && req.Method == http.MethodGet:
		writeJSON(w, http.StatusOK, map[string]any{
			"devices": r.userDeviceSnapshots(sess.UserID),
		})
	case rest == "/devices/register" && req.Method == http.MethodPost:
		if !r.verifyWriteOrigin(req) {
			fail(w, http.StatusForbidden, "请求来源不匹配")
			return
		}
		if !r.registerLimiter.allow(sess.UserID + ":" + r.clientIP(req)) {
			fail(w, http.StatusTooManyRequests, "设备注册过于频繁，请稍后再试")
			return
		}
		var payload struct {
			DeviceID string `json:"device_id"`
			Name     string `json:"name"`
		}
		body, err := io.ReadAll(http.MaxBytesReader(w, req.Body, 4096))
		if err != nil || json.Unmarshal(body, &payload) != nil {
			fail(w, http.StatusBadRequest, "设备注册参数无效")
			return
		}
		rawToken, rec, err := r.store.RegisterDevice(sess.UserID, payload.DeviceID, payload.Name)
		if err != nil {
			if errors.Is(err, errDeviceOwnedByOther) {
				fail(w, http.StatusForbidden, "该设备标识已绑定到其他账号")
				return
			}
			fail(w, http.StatusBadRequest, "无法绑定这台电脑")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{
			"device_id":   rec.DeviceID,
			"device_url":  r.origin + "/devices/" + rec.DeviceID + "/",
			"relay_token": rawToken,
			"user_id":     sess.UserID,
			"name":        rec.Name,
		})
	case strings.HasPrefix(rest, "/devices/") && strings.HasSuffix(rest, "/revoke") && req.Method == http.MethodPost:
		if !r.verifyWriteOrigin(req) {
			fail(w, http.StatusForbidden, "请求来源不匹配")
			return
		}
		deviceID := strings.TrimSuffix(strings.TrimPrefix(rest, "/devices/"), "/revoke")
		if !validDeviceID(deviceID) {
			http.NotFound(w, req)
			return
		}
		revoked, err := r.store.RevokeDevice(sess.UserID, deviceID)
		if err != nil {
			fail(w, http.StatusInternalServerError, "无法撤销设备接入")
			return
		}
		if !revoked {
			fail(w, http.StatusNotFound, "找不到这台电脑")
			return
		}
		r.disconnectDevice(deviceID)
		w.WriteHeader(http.StatusNoContent)
	case rest == "/delete" && (req.Method == http.MethodPost || req.Method == http.MethodDelete):
		if !r.verifyWriteOrigin(req) {
			fail(w, http.StatusForbidden, "请求来源不匹配")
			return
		}
		var payload struct {
			Confirm bool `json:"confirm"`
		}
		body, err := io.ReadAll(http.MaxBytesReader(w, req.Body, 2048))
		if err != nil || json.Unmarshal(body, &payload) != nil || !payload.Confirm {
			fail(w, http.StatusBadRequest, "请确认删除 Naro 账号及云端数据")
			return
		}
		deviceIDs, err := r.store.DeleteAccount(sess.UserID)
		if err != nil {
			fail(w, http.StatusInternalServerError, "删除账号失败，请稍后重试")
			return
		}
		for _, id := range deviceIDs {
			r.disconnectDevice(id)
		}
		http.SetCookie(w, &http.Cookie{
			Name:     sessionCookieName,
			Value:    "",
			Path:     "/",
			MaxAge:   -1,
			HttpOnly: true,
			Secure:   r.secure,
			SameSite: http.SameSiteLaxMode,
		})
		writeJSON(w, http.StatusOK, map[string]any{
			"deleted":              true,
			"disconnected_devices": len(deviceIDs),
		})
	default:
		http.NotFound(w, req)
	}
}

func (r *relay) userDeviceSnapshots(userID string) []map[string]any {
	records := r.store.ListUserDevices(userID)
	out := make([]map[string]any, 0, len(records))
	for _, rec := range records {
		online := false
		liveName := rec.Name
		if dev := r.findDevice(rec.DeviceID); dev != nil {
			devOnline, name, _ := dev.info()
			online = devOnline
			if name != "" {
				liveName = name
			}
		}
		out = append(out, map[string]any{
			"id":           rec.DeviceID,
			"name":         liveName,
			"device_url":   r.origin + "/devices/" + rec.DeviceID + "/",
			"online":       online,
			"created_at":   rec.CreatedAt,
			"last_seen_at": rec.LastSeenAt,
		})
	}
	return out
}

func (r *relay) disconnectDevice(deviceID string) {
	r.mu.Lock()
	dev := r.devices[deviceID]
	delete(r.devices, deviceID)
	r.mu.Unlock()
	if dev == nil {
		return
	}
	if ws := dev.currentWS(); ws != nil {
		dev.detachWS(ws)
		ws.close("revoked")
	}
}
