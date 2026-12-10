package main

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"io/fs"
	"log"
	"net"
	"net/http"
	"net/url"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	"narolink/web"
)

const (
	webLimit         = 18 << 20
	maxWireBody      = 24 << 20
	cookieDuration   = 30 * 24 * 60 * 60
	scopedCookieV2   = "naro_device_v2"
	legacyCookieName = "narolink_device"
	desktopCookieV2  = "narolink_v2"

	relayWriteTimeout = 45 * time.Second
	wsRequestTimeout  = 33 * time.Second

	legacyDeviceSlotsLimit = 8
	maxTrackedDevices      = 4096
)

type command struct {
	ID            string          `json:"id"`
	Method        string          `json:"method"`
	Path          string          `json:"path"`
	Origin        string          `json:"origin,omitempty"`
	ContentType   string          `json:"content_type,omitempty"`
	Cookie        string          `json:"cookie,omitempty"`
	UserID        string          `json:"user_id,omitempty"`
	UserProvider  string          `json:"user_provider,omitempty"`
	ShareToken    string          `json:"share_token,omitempty"`
	ReferencePeer bool            `json:"reference_peer,omitempty"`
	Body          json.RawMessage `json:"body,omitempty"`
	Stream        bool            `json:"stream,omitempty"`
	RequestPool   requestPool     `json:"request_pool,omitempty"`
}

type waiting struct {
	work     command
	clientID string
	context  context.Context

	session          *wsSession
	wsHead           chan wsResponseHead
	wsChunks         chan wsChunk
	wsStreamStart    chan struct{}
	wsStream         chan []byte
	wsClosed         chan struct{}
	wsMu             sync.Mutex
	wsAborted        bool
	wsAbortReason    string
	wsTotalBytes     int
	wsBufferedBytes  int
	wsChunksClosed   bool
	wsStreamBuffered int
	wsStreamClosed   bool
}

type relayOptions struct {
	DatabaseURL      string
	AllowMemoryStore bool
	SessionSecret    string
	TrustProxy       bool
	RetentionNotice  string
}

type relay struct {
	origin          string
	host            string
	secure          bool
	sessionSecret   [32]byte
	trustProxy      bool
	retentionNotice string
	assets          fs.FS
	store           relayStore
	oauth           *oauthManager
	metrics         *relayMetrics

	authLimiter            *rateLimiter
	registerLimiter        *rateLimiter
	pairLimiter            *rateLimiter
	pairPollLimiter        *rateLimiter
	wsLimiter              *rateLimiter
	shareLimiter           *rateLimiter
	shareManagementLimiter *rateLimiter

	pools map[requestPool]requestSlots

	wsReadTimeout    time.Duration
	wsRequestTimeout time.Duration

	mu         sync.Mutex
	devices    map[string]*desktop
	shareFeeds shareFeeds
}

type desktop struct {
	key         [32]byte
	ownerID     string
	pools       map[requestPool]requestSlots
	legacySlots requestSlots

	mu        sync.Mutex
	name      string
	streaming bool
	lastSeen  time.Time
	ws        *wsSession
	waiting   map[string]*waiting
}

func newDesktop(key [32]byte, ownerID string) *desktop {
	return &desktop{
		key:         key,
		ownerID:     ownerID,
		pools:       newRequestPools(false),
		legacySlots: newRequestSlots(legacyDeviceSlotsLimit),
		lastSeen:    time.Now(),
		waiting:     make(map[string]*waiting),
	}
}

func envVar(primary, legacy string) string {
	if value := os.Getenv(primary); value != "" {
		return value
	}
	return os.Getenv(legacy)
}

func main() {
	if envVar("NARO_RELAY_TOKEN", "NAROLINK_RELAY_TOKEN") != "" {
		log.Printf("WARNING: shared NARO_RELAY_TOKEN is deprecated and rejected for desktop WS connections; bind computers via user login instead")
	}
	allowMemory := strings.EqualFold(strings.TrimSpace(os.Getenv("NARO_ALLOW_MEMORY_STORE")), "true") ||
		strings.TrimSpace(os.Getenv("NARO_ALLOW_MEMORY_STORE")) == "1"
	opts := relayOptions{
		DatabaseURL:      strings.TrimSpace(envVar("NARO_DATABASE_URL", "DATABASE_URL")),
		AllowMemoryStore: allowMemory,
		SessionSecret:    strings.TrimSpace(os.Getenv("NARO_SESSION_SECRET")),
		TrustProxy:       strings.EqualFold(strings.TrimSpace(os.Getenv("NARO_TRUST_PROXY")), "true") || strings.TrimSpace(os.Getenv("NARO_TRUST_PROXY")) == "1",
		RetentionNotice:  strings.TrimSpace(os.Getenv("NARO_LOG_RETENTION_NOTICE")),
	}
	gateway, err := newRelayWithOptions(envVar("NARO_PUBLIC_URL", "NAROLINK_PUBLIC_URL"), opts)
	if err != nil {
		log.Fatal(err)
	}
	defer gateway.store.Close()
	address := envVar("NARO_RELAY_ADDR", "NAROLINK_RELAY_ADDR")
	if address == "" {
		address = "127.0.0.1:7319"
	}
	server := &http.Server{
		Addr: address, Handler: gateway, ReadHeaderTimeout: 6 * time.Second,
		ReadTimeout: 40 * time.Second, WriteTimeout: relayWriteTimeout,
		IdleTimeout: 60 * time.Second, MaxHeaderBytes: 16 << 10,
	}
	cert, key := envVar("NARO_TLS_CERT", "NAROLINK_TLS_CERT"), envVar("NARO_TLS_KEY", "NAROLINK_TLS_KEY")
	if (cert == "") != (key == "") {
		log.Fatal("Supply both NARO_TLS_CERT and NARO_TLS_KEY")
	}
	if metricsAddr := strings.TrimSpace(os.Getenv("NARO_METRICS_ADDR")); metricsAddr != "" {
		listener, metricsServer, err := metricsListener(metricsAddr, os.Getenv("NARO_METRICS_TOKEN"), gateway.metrics)
		if err != nil {
			log.Fatal(err)
		}
		log.Printf("Naro metrics listening on %s", listener.Addr())
		go func() {
			if err := metricsServer.Serve(listener); err != nil && err != http.ErrServerClosed {
				log.Printf("Naro metrics listener stopped: %v", err)
			}
		}()
	}
	log.Printf("Naro relay listening on %s for %s", address, gateway.origin)
	if cert != "" {
		log.Fatal(server.ListenAndServeTLS(cert, key))
	}
	log.Fatal(server.ListenAndServe())
}

func newRelay(publicURL string) (*relay, error) {
	return newRelayWithOptions(publicURL, relayOptions{AllowMemoryStore: true})
}

func newRelayWithOptions(publicURL string, opts relayOptions) (*relay, error) {
	origin, err := url.Parse(publicURL)
	if err != nil || origin.Host == "" || origin.User != nil || (origin.Path != "" && origin.Path != "/") ||
		origin.RawQuery != "" || origin.Fragment != "" || origin.ForceQuery {
		return nil, fmt.Errorf("set NARO_PUBLIC_URL to a standalone HTTPS origin")
	}
	secure := origin.Scheme == "https"
	if !secure && (origin.Scheme != "http" || !isLoopback(origin.Hostname())) {
		return nil, fmt.Errorf("a public relay requires HTTPS")
	}
	origin.Host = strings.ToLower(origin.Host)
	if secure && origin.Port() == "443" {
		origin.Host = strings.TrimSuffix(origin.Host, ":443")
	}
	assets, err := web.Assets()
	if err != nil {
		return nil, err
	}
	var store relayStore
	if strings.TrimSpace(opts.DatabaseURL) != "" {
		store, err = newPostgresRelayStore(context.Background(), opts.DatabaseURL)
		if err != nil {
			return nil, err
		}
	} else if opts.AllowMemoryStore {
		store = newMemoryRelayStore()
	} else {
		return nil, fmt.Errorf("set NARO_DATABASE_URL to a PostgreSQL connection string (or set NARO_ALLOW_MEMORY_STORE=true for ephemeral testing)")
	}
	secret, err := store.LoadOrCreateSessionSecret(opts.SessionSecret)
	if err != nil {
		store.Close()
		return nil, err
	}
	retention := opts.RetentionNotice
	if retention == "" {
		retention = "反代与服务端访问日志的保留期限取决于当前部署配置；应用与代理不记录授权码、令牌、Cookie、邀请秘密、任务正文或附件内容。"
	}
	fullOrigin := origin.Scheme + "://" + origin.Host
	r := &relay{
		origin:                 fullOrigin,
		host:                   origin.Host,
		secure:                 secure,
		sessionSecret:          secret,
		trustProxy:             opts.TrustProxy,
		retentionNotice:        retention,
		assets:                 assets,
		store:                  store,
		oauth:                  newOAuthManager(fullOrigin, secure),
		authLimiter:            newRateLimiter(30, time.Minute),
		registerLimiter:        newRateLimiter(15, time.Minute),
		pairLimiter:            newRateLimiter(20, time.Minute),
		pairPollLimiter:        newRateLimiter(90, time.Minute),
		wsLimiter:              newRateLimiter(30, time.Minute),
		shareLimiter:           newRateLimiter(60, time.Minute),
		shareManagementLimiter: newRateLimiter(60, time.Minute),
		pools:                  newRequestPools(true),
		devices:                make(map[string]*desktop),

		wsReadTimeout:    wsReadTimeout,
		wsRequestTimeout: wsRequestTimeout,
	}
	r.metrics = newRelayMetrics(r.activeWSCount)
	return r, nil
}

func isLoopback(host string) bool {
	address := net.ParseIP(host)
	return address != nil && address.IsLoopback()
}

func (r *relay) ServeHTTP(w http.ResponseWriter, req *http.Request) {
	if !strings.EqualFold(req.Host, r.host) {
		fail(w, http.StatusMisdirectedRequest, "此地址未配置")
		return
	}
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Referrer-Policy", "no-referrer")
	w.Header().Set("Cross-Origin-Resource-Policy", "same-origin")
	w.Header().Set("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self' blob:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'")
	if r.secure {
		w.Header().Set("Strict-Transport-Security", "max-age=86400")
	}
	path := req.URL.Path
	switch {
	case path == "/healthz":
		w.Header().Set("Cache-Control", "no-store")
		if req.Method != http.MethodGet && req.Method != http.MethodHead {
			w.Header().Set("Allow", "GET, HEAD")
			w.WriteHeader(http.StatusMethodNotAllowed)
			return
		}
		writeJSON(w, http.StatusOK, map[string]string{"status": "ok"})
	case strings.HasPrefix(path, "/relay/"):
		w.Header().Set("Cache-Control", "no-store")
		r.desktop(w, req)
	case path == "/api/privacy":
		w.Header().Set("Cache-Control", "no-store")
		r.handlePrivacyInfo(w, req)
	case path == "/api/auth/providers":
		w.Header().Set("Cache-Control", "no-store")
		r.handleAuthProviders(w, req)
	case strings.HasPrefix(path, "/api/auth/login/"):
		w.Header().Set("Cache-Control", "no-store")
		r.startWebAuth(w, req, strings.TrimPrefix(path, "/api/auth/login/"), "")
	case strings.HasPrefix(path, "/api/auth/callback/"):
		w.Header().Set("Cache-Control", "no-store")
		r.handleAuthCallback(w, req, strings.TrimPrefix(path, "/api/auth/callback/"))
	case path == "/api/auth/native/start":
		w.Header().Set("Cache-Control", "no-store")
		r.handleNativeAuthStart(w, req, "")
	case path == "/api/auth/native/exchange":
		w.Header().Set("Cache-Control", "no-store")
		r.handleNativeAuthExchange(w, req)
	case path == "/api/auth/logout":
		w.Header().Set("Cache-Control", "no-store")
		r.handleAuthLogout(w, req)
	case path == webLinkFinishPath:
		w.Header().Set("Cache-Control", "no-store")
		r.finishWebLink(w, req)
	case path == "/api/account" || strings.HasPrefix(path, "/api/account/"):
		w.Header().Set("Cache-Control", "no-store")
		r.handleAccount(w, req)
	case path == referenceRelayPath:
		w.Header().Set("Cache-Control", "no-store")
		r.readReferenceLink(w, req)
	case req.URL.EscapedPath() == shareEventsPath:
		r.shareEvents(w, req)
	case req.URL.EscapedPath() == "/share/":
		w.Header().Set("X-Robots-Tag", "noindex, nofollow")
		r.static(w, req, "task-share.html")
	case strings.HasPrefix(path, "/api/"):
		w.Header().Set("Cache-Control", "no-store")
		r.rootAPI(w, req)
	case strings.HasPrefix(path, "/devices/"):
		r.devicePage(w, req)
	default:
		r.static(w, req, strings.TrimPrefix(path, "/"))
	}
}

func (r *relay) rootAPI(w http.ResponseWriter, req *http.Request) {
	if req.URL.Path == "/api/access" && (req.Method == http.MethodGet || req.Method == http.MethodHead) {
		sess, _, authenticated := r.authenticateUser(req)
		resp := map[string]any{
			"remote":           true,
			"protocol_version": 2,
			"authenticated":    authenticated,
			"paired":           false,
			"online":           false,
			"relay_url":        r.origin,
		}
		if authenticated {
			resp["user_id"] = sess.UserID
			resp["provider"] = sess.Provider
		}
		writeJSON(w, http.StatusOK, resp)
		return
	}
	if req.URL.Path == "/api/pair" && req.Method == http.MethodPost {
		writeJSON(w, http.StatusUpgradeRequired, map[string]any{
			"code":  "upgrade_required",
			"error": "旧版配对方式已停用，请升级 Naro 客户端、登录账号并通过目标电脑确认配对。",
		})
		return
	}
	fail(w, http.StatusUnauthorized, "请先登录并选择名下电脑")
}

func (r *relay) devicePage(w http.ResponseWriter, req *http.Request) {
	id, path, ok := strings.Cut(strings.TrimPrefix(req.URL.EscapedPath(), "/devices/"), "/")
	if !ok || !validDeviceID(id) {
		http.NotFound(w, req)
		return
	}
	scope := "/devices/" + id + "/"
	switch {
	case path == "":
		r.static(w, req, "index.html")
	case strings.HasPrefix(path, "api/"):
		w.Header().Set("Cache-Control", "no-store")
		r.browser(w, req, id, scope)
	default:
		http.NotFound(w, req)
	}
}

func validDeviceID(id string) bool {
	_, err := hex.DecodeString(id)
	return len(id) == 32 && err == nil && id == strings.ToLower(id)
}

func (r *relay) findDevice(id string) *desktop {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.devices[id]
}

func (r *relay) registerDevice(id string, key [32]byte, ownerID string) *desktop {
	r.mu.Lock()
	defer r.mu.Unlock()
	target := r.devices[id]
	if target == nil || target.ownerID != ownerID {
		if len(r.devices) >= maxTrackedDevices {
			r.evictOldestOfflineLocked()
		}
		target = newDesktop(key, ownerID)
		r.devices[id] = target
	} else {
		target.mu.Lock()
		target.lastSeen = time.Now()
		target.mu.Unlock()
	}
	return target
}

func (r *relay) evictOldestOfflineLocked() {
	var victimID string
	var oldest time.Time
	for id, dev := range r.devices {
		dev.mu.Lock()
		offline := dev.ws == nil && len(dev.waiting) == 0
		seen := dev.lastSeen
		dev.mu.Unlock()
		if offline && (victimID == "" || seen.Before(oldest)) {
			victimID = id
			oldest = seen
		}
	}
	if victimID != "" {
		delete(r.devices, victimID)
	}
}

func (r *relay) activeWSCount() int {
	r.mu.Lock()
	defer r.mu.Unlock()
	count := 0
	for _, dev := range r.devices {
		dev.mu.Lock()
		if dev.ws != nil && dev.ws.isOpen() {
			count++
		}
		dev.mu.Unlock()
	}
	return count
}

func (r *relay) desktop(w http.ResponseWriter, req *http.Request) {
	if route, scoped := strings.CutPrefix(req.URL.EscapedPath(), "/relay/devices/"); scoped {
		if id, operation, ok := strings.Cut(route, "/"); ok && validDeviceID(id) && operation == "task-share" {
			r.manageTaskShare(w, req, id)
			return
		}
	}
	if !r.wsLimiter.allow(r.clientIP(req)) {
		fail(w, http.StatusTooManyRequests, "设备连接过于频繁，请稍后再试")
		return
	}
	route, scoped := strings.CutPrefix(req.URL.Path, "/relay/devices/")
	if !scoped {
		http.NotFound(w, req)
		return
	}
	id, operation, ok := strings.Cut(route, "/")
	if !ok || !validDeviceID(id) || operation != "ws" {
		http.NotFound(w, req)
		return
	}
	bearer, hasBearer := strings.CutPrefix(req.Header.Get("Authorization"), "Bearer ")
	if !hasBearer || bearer == "" {
		fail(w, http.StatusUnauthorized, "缺少设备接入凭证，请重新登录并绑定本机")
		return
	}
	rec, validToken := r.store.AuthenticateDeviceWS(id, strings.TrimSpace(bearer))
	if !validToken {
		fail(w, http.StatusUnauthorized, "设备接入凭证无效或已撤销，请重新登录并启用远程连接")
		return
	}
	deviceKey, err := hex.DecodeString(req.Header.Get("X-Naro-Device-Key"))
	digest := sha256.Sum256(deviceKey)
	if err != nil || len(deviceKey) != 32 || id != hex.EncodeToString(digest[:16]) {
		fail(w, http.StatusForbidden, "设备连接密钥不匹配")
		return
	}
	r.desktopWS(w, req, id, [32]byte(deviceKey), rec.UserID)
}

func (d *desktop) currentWS() *wsSession {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.ws != nil && !d.ws.isOpen() {
		return nil
	}
	return d.ws
}

func (d *desktop) abortClientJobs(clientID, reason string) {
	if clientID == "" {
		return
	}
	d.mu.Lock()
	var victim []*waiting
	for id, job := range d.waiting {
		if job.clientID == clientID {
			victim = append(victim, job)
			delete(d.waiting, id)
		}
	}
	d.mu.Unlock()
	for _, job := range victim {
		job.abortWS(reason)
	}
}

func extractClientIDFromInner(inner string) string {
	// Format: v2.<client_id>.<epoch>.<expires>.<nonce>.<sig>
	parts := strings.Split(inner, ".")
	if len(parts) == 6 && parts[0] == "v2" {
		return parts[1]
	}
	return ""
}

func isPairingFlowPath(path string) bool {
	switch path {
	case "/api/pair/challenge", "/api/pair/request", "/api/pair/complete",
		"/api/auth/renew/challenge", "/api/auth/renew":
		return true
	default:
		return false
	}
}

func isCookieIssuingPath(path string) bool {
	return path == "/api/pair/complete" || path == "/api/auth/renew"
}

func deviceNotFound(w http.ResponseWriter) {
	writeJSON(w, http.StatusNotFound, map[string]any{
		"code":  "device_not_found",
		"error": "找不到这台电脑",
	})
}

// These tags allow routing only. The desktop checks the active invitation,
// client key and approval before issuing or accepting a pairing credential.
func (d *desktop) pairRouteTag(kind, userID, nonce string) string {
	mac := hmac.New(sha256.New, d.key[:])
	mac.Write([]byte("naro-pair-route-v1\x00" + kind + "\x00" + d.ownerID + "\x00" + userID + "\x00" + nonce))
	return base64.RawURLEncoding.EncodeToString(mac.Sum(nil))
}

func (d *desktop) validPairRouteID(kind, userID, id string) bool {
	nonce, tag, ok := strings.Cut(id, "~")
	return ok && hmac.Equal([]byte(tag), []byte(d.pairRouteTag(kind, userID, nonce)))
}

func (d *desktop) validInvite(id, secret string) bool {
	expires, tag, ok := strings.Cut(secret, "_")
	if !ok || !validDeviceID(id) {
		return false
	}
	deadline, err := strconv.ParseInt(expires, 10, 64)
	return err == nil && deadline >= time.Now().Unix() &&
		hmac.Equal([]byte(tag), []byte(d.pairRouteTag("invite", "", id+"/"+expires)))
}

func (d *desktop) canRouteSharedPairing(path, userID string, body json.RawMessage) bool {
	var request struct {
		InviteID     string `json:"invite_id"`
		InviteSecret string `json:"invite_secret"`
		RequestID    string `json:"request_id"`
		ClientID     string `json:"client_id"`
	}
	if json.Unmarshal(body, &request) != nil {
		return false
	}
	switch path {
	case "/api/pair/challenge", "/api/pair/request":
		return d.validInvite(request.InviteID, request.InviteSecret) &&
			(path == "/api/pair/challenge" || d.validPairRouteID("request", userID, request.RequestID))
	case "/api/pair/complete":
		return d.validPairRouteID("request", userID, request.RequestID)
	case "/api/auth/renew/challenge", "/api/auth/renew":
		return d.validPairRouteID("client", userID, request.ClientID)
	default:
		return false
	}
}

func (r *relay) browser(w http.ResponseWriter, req *http.Request, deviceID, scope string) {
	prefix := strings.TrimSuffix(scope, "/")
	path := strings.TrimPrefix(req.URL.Path, prefix)
	conversationID, conversationRoute := strings.CutPrefix(path, "/api/conversations/")
	conversationRoute = conversationRoute && conversationID != "" && !strings.Contains(conversationID, "/")
	deleteConversation := req.Method == http.MethodDelete && conversationRoute
	read := req.Method == http.MethodGet || req.Method == http.MethodHead
	post := req.Method == http.MethodPost
	if !read && !post && req.Method != http.MethodPatch && !deleteConversation {
		allow := "GET, HEAD, POST, PATCH"
		if conversationRoute {
			allow += ", DELETE"
		}
		w.Header().Set("Allow", allow)
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	if !read && !r.verifyWriteOrigin(req) {
		fail(w, http.StatusForbidden, "请求来源不匹配")
		return
	}

	// Strictly enforce user login FIRST before checking device existence or online status.
	sess, _, authenticated := r.authenticateUser(req)
	if !authenticated {
		if path == "/api/access" && read {
			writeJSON(w, http.StatusUnauthorized, map[string]any{
				"code":             "login_required",
				"error":            "请先登录 Naro 账号",
				"authenticated":    false,
				"paired":           false,
				"protocol_version": 2,
			})
			return
		}
		writeJSON(w, http.StatusUnauthorized, map[string]any{
			"code":  "login_required",
			"error": "请先登录 Naro 账号",
		})
		return
	}

	rec, exists := r.store.GetDevice(deviceID)
	if !exists {
		deviceNotFound(w)
		return
	}
	owned := rec.UserID == sess.UserID

	// Reject legacy narolink_device cookie if no valid v2 cookie is present.
	hasLegacyCookie := false
	if legacy, err := req.Cookie(legacyCookieName); err == nil && legacy.Value != "" {
		hasLegacyCookie = true
	}

	target := r.findDevice(deviceID)
	var inner, name string
	var paired, online, streaming bool
	if target != nil && target.ownerID != rec.UserID {
		target = nil
	}
	if target != nil {
		inner, paired = target.unwrapV2(req, scopedCookieV2, scope)
		if paired {
			clientID := extractClientIDFromInner(inner)
			if !owned || strings.Contains(clientID, "~") {
				paired = target.validPairRouteID("client", sess.UserID, clientID)
			}
		}
		online, name, streaming = target.info()
	}

	pairFlow := post && isPairingFlowPath(path)
	const pairingBodyLimit = 16 * 1024
	var body json.RawMessage
	if !owned {
		if pairFlow && target != nil {
			data, err := io.ReadAll(http.MaxBytesReader(w, req.Body, pairingBodyLimit))
			if err != nil || !target.canRouteSharedPairing(path, sess.UserID, data) {
				deviceNotFound(w)
				return
			}
			body = data
		} else if !paired {
			deviceNotFound(w)
			return
		}
	}

	// Reject legacy 8-digit pairing endpoint cleanly.
	if path == "/api/pair" && post {
		writeJSON(w, http.StatusUpgradeRequired, map[string]any{
			"code":  "upgrade_required",
			"error": "当前客户端版本过旧，请升级 Naro 并通过目标电脑确认重新配对。",
		})
		return
	}

	if name == "" {
		name = rec.Name
	}

	if path == "/api/access" && read {
		access := map[string]any{
			"authenticated":    true,
			"user_id":          sess.UserID,
			"provider":         sess.Provider,
			"owned":            owned,
			"paired":           paired,
			"online":           online,
			"protocol_version": 2,
		}
		if name != "" {
			access["name"] = name
		}
		if !paired && hasLegacyCookie {
			access["reauth_required"] = true
		}
		writeJSON(w, http.StatusOK, access)
		return
	}

	if path == "/api/logout" && post {
		http.SetCookie(w, &http.Cookie{Name: scopedCookieV2, Path: scope, MaxAge: -1, HttpOnly: true, Secure: r.secure, SameSite: http.SameSiteStrictMode})
		http.SetCookie(w, &http.Cookie{Name: legacyCookieName, Path: scope, MaxAge: -1, HttpOnly: true, Secure: r.secure, SameSite: http.SameSiteStrictMode})
		w.WriteHeader(http.StatusNoContent)
		return
	}

	if pairFlow {
		limiter := r.pairLimiter
		if path == "/api/pair/complete" {
			// Clients poll about once per second while the host checks the code.
			limiter = r.pairPollLimiter
		}
		if !limiter.allow(sess.UserID + ":" + deviceID) {
			fail(w, http.StatusTooManyRequests, "配对请求过于频繁，请稍后再试")
			return
		}
	}

	if !paired && !pairFlow {
		if hasLegacyCookie {
			writeJSON(w, http.StatusUnauthorized, map[string]any{
				"code":  "reauth_required",
				"error": "旧版配对凭证已失效，请升级客户端并在目标电脑重新配对授权。",
			})
			return
		}
		writeJSON(w, http.StatusUnauthorized, map[string]any{
			"code":  "pairing_required",
			"error": "此设备尚未获得目标电脑授权，请先在目标电脑添加设备并确认配对。",
		})
		return
	}

	observation := r.observeRequest(req, path)
	defer observation.finish()
	if !online || target == nil {
		observation.result(http.StatusServiceUnavailable, "offline")
		writeJSON(w, http.StatusServiceUnavailable, map[string]any{
			"error": "电脑未连接。请打开 Naro。", "online": false,
		})
		return
	}

	// Never allow local-only desktop management routes over relay.
	if strings.HasPrefix(path, "/api/local/") {
		observation.result(http.StatusForbidden, "rejected")
		fail(w, http.StatusForbidden, "此操作仅允许在目标电脑本机执行")
		return
	}
	if req.URL.Path == prefix+referencePeerPath {
		observation.result(http.StatusNotFound, "rejected")
		http.NotFound(w, req)
		return
	}

	ws := target.currentWS()
	if ws == nil {
		observation.result(http.StatusServiceUnavailable, "offline")
		writeJSON(w, http.StatusServiceUnavailable, map[string]any{
			"error": "电脑未连接。请打开 Naro。", "online": false,
		})
		return
	}
	kind := requestPoolFor(req.Method, path, req.ContentLength)
	observation.pool = kind
	stream := kind == streamPool
	if stream && !streaming {
		observation.result(http.StatusNotImplemented, "rejected")
		fail(w, http.StatusNotImplemented, "电脑端需要更新才能推送实时回复")
		return
	}
	deviceSlots := target.pools[kind]
	globalSlots := r.pools[kind]
	var waitBudget chan struct{}
	if read && !stream {
		waitBudget = globalSlots.waiting
	}
	deviceBusy := func() {
		if req.Context().Err() != nil {
			observation.result(0, "client_canceled")
			return
		}
		observation.result(http.StatusServiceUnavailable, "rejected")
		failRelayBusy(w, kind, "device")
	}
	if !deviceSlots.acquire(req.Context(), waitBudget) {
		deviceBusy()
		return
	}
	defer deviceSlots.release()
	if !stream && !ws.requestPools {
		// Older desktops still enforce a shared cap for ordinary requests.
		if !target.legacySlots.acquire(req.Context(), waitBudget) {
			deviceBusy()
			return
		}
		defer target.legacySlots.release()
	}
	if req.Context().Err() != nil {
		observation.result(0, "client_canceled")
		return
	}
	if !trySlot(globalSlots.active) {
		observation.result(http.StatusServiceUnavailable, "rejected")
		failRelayBusy(w, kind, "relay")
		return
	}
	defer globalSlots.release()
	limit := int64(4096)
	if pairFlow {
		limit = pairingBodyLimit
	}
	if post && (strings.HasPrefix(path, "/api/runs/") && strings.HasSuffix(path, "/answer") ||
		path == "/api/git/action" || path == "/api/git/commit-message") {
		limit = 64 * 1024
	}
	switch kind {
	case messagePool:
		limit = wsMaxChunkBytes
	case uploadPool:
		limit = webLimit
	}
	if !read && body == nil {
		start := time.Now()
		data, err := io.ReadAll(http.MaxBytesReader(w, req.Body, limit))
		observation.readBody(start, len(data), err)
		if err != nil {
			fail(w, http.StatusRequestEntityTooLarge, "传输内容过大")
			return
		}
		// The server starts its write deadline at the request headers, before the upload.
		_ = http.NewResponseController(w).SetWriteDeadline(time.Now().Add(relayWriteTimeout))
		if !(deleteConversation && len(data) == 0) && !json.Valid(data) {
			observation.result(http.StatusBadRequest, "rejected")
			fail(w, http.StatusBadRequest, "JSON 内容无效")
			return
		}
		body = data
	}
	var id [16]byte
	if _, err := rand.Read(id[:]); err != nil {
		observation.result(http.StatusInternalServerError, "transport_error")
		fail(w, 500, "无法创建设备请求")
		return
	}
	key := hex.EncodeToString(id[:])
	observation.bridgeID = key
	work := command{
		ID:           key,
		Method:       req.Method,
		Path:         strings.TrimPrefix(req.URL.RequestURI(), prefix),
		Origin:       r.origin,
		ContentType:  req.Header.Get("Content-Type"),
		UserID:       sess.UserID,
		UserProvider: sess.Provider,
		Body:         body,
		Stream:       stream,
	}
	if ws.requestPools {
		work.RequestPool = kind
	}
	clientID := ""
	if paired {
		work.Cookie = desktopCookieV2 + "=" + inner
		clientID = extractClientIDFromInner(inner)
	}

	observation.sessionID = ws.logID
	r.browserWS(w, req, target, ws, scope, post && isCookieIssuingPath(path), clientID, id, work, &observation)
}

func (r *relay) browserWS(
	w http.ResponseWriter,
	req *http.Request,
	target *desktop,
	ws *wsSession,
	scope string,
	expectCookie bool,
	clientID string,
	rawID [16]byte,
	work command,
	observation *requestObservation,
) {
	key := work.ID
	job := &waiting{
		work:     work,
		clientID: clientID,
		context:  req.Context(),
		session:  ws,
		wsHead:   make(chan wsResponseHead, 1),
		wsChunks: make(chan wsChunk, 256),
		wsClosed: make(chan struct{}),
	}
	if work.Stream {
		job.wsStreamStart = make(chan struct{}, 1)
		job.wsStream = make(chan []byte, 256)
	}
	target.mu.Lock()
	if target.ws != ws || !ws.isOpen() {
		target.mu.Unlock()
		observation.result(http.StatusServiceUnavailable, "offline")
		writeJSON(w, http.StatusServiceUnavailable, map[string]any{
			"error": "电脑未连接。请打开 Naro。", "online": false,
		})
		return
	}
	target.waiting[key] = job
	target.mu.Unlock()
	defer func() {
		target.mu.Lock()
		delete(target.waiting, key)
		target.mu.Unlock()
	}()

	dispatchTimeout := r.wsRequestTimeout
	bulk := ws.usesUploadWindow(len(work.Body))
	if bulk {
		dispatchTimeout = wsRequestTransferTimeout(len(work.Body))
		writeWindow := dispatchTimeout + relayWriteTimeout
		_ = http.NewResponseController(w).SetWriteDeadline(time.Now().Add(writeWindow))
	}
	ctx, cancel := context.WithTimeout(req.Context(), dispatchTimeout)
	defer cancel()

	dispatchStart := time.Now()
	err := ws.dispatch(ctx, job, rawID)
	observation.dispatched(dispatchStart)
	if err != nil {
		ws.sendCancel(key)
		if req.Context().Err() != nil {
			observation.result(0, "client_canceled")
			return
		}
		if ctx.Err() == context.DeadlineExceeded && target.currentWS() == ws {
			observation.result(http.StatusGatewayTimeout, "dispatch_timeout")
			fail(w, http.StatusGatewayTimeout, "向电脑转发请求超时")
			return
		}
		observation.result(http.StatusBadGateway, "transport_error")
		writeJSON(w, http.StatusBadGateway, map[string]any{
			"error": "电脑连接已断开，请确认状态后再重试", "online": false,
		})
		return
	}

	if bulk {
		cancel()
		ctx, cancel = context.WithTimeout(req.Context(), r.wsRequestTimeout)
		defer cancel()
	}
	responseStart := time.Now()
	disconnected := func() {
		observation.responded(responseStart, http.StatusBadGateway, "transport_error")
		writeJSON(w, http.StatusBadGateway, map[string]any{
			"error": "电脑连接已断开，请确认状态后再重试", "online": false,
		})
	}
	waitExpired := func() {
		ws.sendCancel(key)
		if req.Context().Err() != nil {
			observation.responded(responseStart, 0, "client_canceled")
			return
		}
		observation.responded(responseStart, http.StatusGatewayTimeout, "response_timeout")
		fail(w, http.StatusGatewayTimeout, "等待电脑响应超时")
	}
	if work.Stream {
		select {
		case <-job.wsStreamStart:
			observation.fromDesktop(responseStart, http.StatusOK)
			serveWSStream(w, req, job)
		case head := <-job.wsHead:
			observation.fromDesktop(responseStart, head.status)
			serveWSResponse(w, req, job, head)
		case <-job.wsClosed:
			disconnected()
		case <-ctx.Done():
			waitExpired()
		}
		return
	}

	select {
	case head := <-job.wsHead:
		observation.fromDesktop(responseStart, head.status)
		if expectCookie && head.status == http.StatusOK && head.setCookie != "" {
			cookie, err := http.ParseSetCookie(head.setCookie)
			if err == nil && cookie.Name == desktopCookieV2 && cookie.Value != "" {
				http.SetCookie(w, &http.Cookie{
					Name:     scopedCookieV2,
					Value:    target.wrapV2(cookie.Value, scope),
					Path:     scope,
					MaxAge:   cookieDuration,
					HttpOnly: true,
					Secure:   r.secure,
					SameSite: http.SameSiteStrictMode,
				})
				// Clear legacy cookie if present.
				http.SetCookie(w, &http.Cookie{
					Name:     legacyCookieName,
					Value:    "",
					Path:     scope,
					MaxAge:   -1,
					HttpOnly: true,
					Secure:   r.secure,
					SameSite: http.SameSiteStrictMode,
				})
			}
		} else if head.status == http.StatusUnauthorized && clientID != "" {
			// If desktop explicitly rejected/revoked the v2 credential, clear the scoped cookie.
			http.SetCookie(w, &http.Cookie{
				Name:     scopedCookieV2,
				Value:    "",
				Path:     scope,
				MaxAge:   -1,
				HttpOnly: true,
				Secure:   r.secure,
				SameSite: http.SameSiteStrictMode,
			})
		}
		serveWSResponse(w, req, job, head)
	case <-job.wsClosed:
		disconnected()
	case <-ctx.Done():
		waitExpired()
	}
}

func (d *desktop) info() (bool, string, bool) {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.ws != nil && d.ws.isOpen(), d.name, d.streaming
}

func (d *desktop) signV2(value []byte, scope string) []byte {
	tag := hmac.New(sha256.New, d.key[:])
	tag.Write([]byte("narolink/device/v2\x00"))
	tag.Write([]byte(d.ownerID))
	tag.Write([]byte{0})
	if scope != "/" {
		tag.Write([]byte(scope))
	}
	tag.Write(value)
	return tag.Sum(nil)
}

func (d *desktop) wrapV2(inner, scope string) string {
	value := []byte(inner)
	return base64.RawURLEncoding.EncodeToString(append(value, d.signV2(value, scope)...))
}

func (d *desktop) unwrapV2(req *http.Request, name, scope string) (string, bool) {
	cookie, err := req.Cookie(name)
	if err != nil || len(cookie.Value) > 512 {
		return "", false
	}
	decoded, err := base64.RawURLEncoding.DecodeString(cookie.Value)
	if err != nil || len(decoded) <= sha256.Size {
		return "", false
	}
	value, tag := decoded[:len(decoded)-sha256.Size], decoded[len(decoded)-sha256.Size:]
	if !hmac.Equal(d.signV2(value, scope), tag) {
		return "", false
	}
	// Format: v2.<client_id>.<epoch>.<expires>.<nonce>.<sig>
	inner := string(value)
	parts := strings.Split(inner, ".")
	if len(parts) != 6 || parts[0] != "v2" {
		return "", false
	}
	deadline, err := strconv.ParseInt(parts[3], 10, 64)
	if err != nil || deadline < time.Now().Unix() {
		return "", false
	}
	return inner, true
}

func (r *relay) static(w http.ResponseWriter, req *http.Request, name string) {
	if req.Method != http.MethodGet && req.Method != http.MethodHead {
		w.WriteHeader(405)
		return
	}
	if name == "" {
		name = "index.html"
	}
	contentTypes := map[string]string{
		"visualization-frame.html": "text/html; charset=utf-8",

		"index.html": "text/html; charset=utf-8", "app.js": "text/javascript; charset=utf-8", "style.css": "text/css; charset=utf-8",
		"app/agents.js":           "text/javascript; charset=utf-8",
		"app/crypto.js":           "text/javascript; charset=utf-8",
		"app/effort-wave.js":      "text/javascript; charset=utf-8",
		"app/git.js":              "text/javascript; charset=utf-8",
		"app/history-store.js":    "text/javascript; charset=utf-8",
		"app/home-playground.js":  "text/javascript; charset=utf-8",
		"app/markdown-preview.js": "text/javascript; charset=utf-8",
		"app/models.js":           "text/javascript; charset=utf-8",
		"app/remote-picker.js":    "text/javascript; charset=utf-8",
		"app/routing.js":          "text/javascript; charset=utf-8",
		"app/routing-monitor.js":  "text/javascript; charset=utf-8",
		"app/run-indicator.js":    "text/javascript; charset=utf-8",
		"app/scanner.js":          "text/javascript; charset=utf-8",
		"app/session-surfaces.js": "text/javascript; charset=utf-8",
		"app/thinking-fidget.js":  "text/javascript; charset=utf-8",
		"app/usage.js":            "text/javascript; charset=utf-8",
		"auth-result.css":         "text/css; charset=utf-8",
		"task-share.html":         "text/html; charset=utf-8",
		"task-share.css":          "text/css; charset=utf-8",
		"task-share.js":           "text/javascript; charset=utf-8",
		"smart-teams.js":          "text/javascript; charset=utf-8", "smart-teams.css": "text/css; charset=utf-8",
		"theme.js": "text/javascript; charset=utf-8", "qr-worker.js": "text/javascript; charset=utf-8", "vendor/jsqr.js": "text/javascript; charset=utf-8",
		"vendor/liquid-glass.css": "text/css; charset=utf-8",
		"vendor/liquid-glass.js":  "text/javascript; charset=utf-8",
		"i18n.json":               "application/json; charset=utf-8",
		"manifest.webmanifest":    "application/manifest+json", "sw.js": "text/javascript; charset=utf-8",
		"icons/180.png": "image/png", "icons/192.png": "image/png", "icons/512.png": "image/png",
		"icons/brand-dark.png": "image/png",
		"providers/claude.png": "image/png", "providers/openai.png": "image/png", "providers/antigravity.png": "image/png", "providers/grok.png": "image/png",
		"providers/deepseek.png": "image/png", "providers/muse.png": "image/png",
	}
	contentType, okay := contentTypes[name]
	if !okay {
		http.NotFound(w, req)
		return
	}
	content, err := fs.ReadFile(r.assets, name)
	if err != nil {
		http.NotFound(w, req)
		return
	}
	w.Header().Set("Content-Type", contentType)
	if name == "visualization-frame.html" {
		w.Header().Set("Content-Security-Policy", web.VisualizationFramePolicy())
	}
	w.Header().Set("Cache-Control", "no-cache")
	http.ServeContent(w, req, name, time.Time{}, bytes.NewReader(content))
}

func fail(w http.ResponseWriter, status int, message string) {
	writeJSON(w, status, map[string]string{"error": message})
}

func writeJSON(w http.ResponseWriter, status int, body any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(body)
}
