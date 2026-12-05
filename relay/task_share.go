package main

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"net/http"
	"strings"
)

const shareProgressPath = "/api/share/progress"

// Route tags are separate from pairing credentials. The relay checks the tag
// before spending a bridge slot; only the desktop can check revocation.
func validShareRoute(key [32]byte, owner, capability string) (string, bool) {
	token, tag, ok := strings.Cut(capability, ".")
	if !ok || len(token) != 64 || len(tag) != 43 || token != strings.ToLower(token) {
		return "", false
	}
	if _, err := hex.DecodeString(token); err != nil {
		return "", false
	}
	mac := hmac.New(sha256.New, key[:])
	mac.Write([]byte("naro-task-share-v1\x00" + owner + "\x00" + token))
	expected := base64.RawURLEncoding.EncodeToString(mac.Sum(nil))
	return token, hmac.Equal([]byte(tag), []byte(expected))
}

func (r *relay) shareProgress(w http.ResponseWriter, req *http.Request, deviceID, scope string) {
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Robots-Tag", "noindex, nofollow")
	if req.Method != http.MethodGet && req.Method != http.MethodHead {
		w.Header().Set("Allow", "GET, HEAD")
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	if !r.shareLimiter.allow(r.clientIP(req)) {
		fail(w, http.StatusTooManyRequests, "请稍后再试")
		return
	}
	missing := func() { fail(w, http.StatusNotFound, "分享不可用") }
	if req.URL.RawQuery != "" || req.ContentLength != 0 || len(req.Header.Values("X-Naro-Share-Token")) != 1 {
		missing()
		return
	}
	capability := req.Header.Get("X-Naro-Share-Token")
	if len(capability) != 108 {
		missing()
		return
	}
	target := r.findDevice(deviceID)
	if target == nil {
		missing()
		return
	}
	token, ok := validShareRoute(target.key, target.ownerID, capability)
	if !ok {
		missing()
		return
	}
	ws := target.currentWS()
	if ws == nil {
		fail(w, http.StatusServiceUnavailable, "分享暂时不可用")
		return
	}
	// Do not contend with session history, control or file requests.
	pool := otherPool
	deviceSlots, globalSlots := target.pools[pool], r.pools[pool]
	if !trySlot(deviceSlots.active) {
		failRelayBusy(w, pool, "device")
		return
	}
	defer deviceSlots.release()
	if !ws.requestPools {
		if !trySlot(target.legacySlots.active) {
			failRelayBusy(w, pool, "device")
			return
		}
		defer target.legacySlots.release()
	}
	if !trySlot(globalSlots.active) {
		failRelayBusy(w, pool, "relay")
		return
	}
	defer globalSlots.release()
	var id [16]byte
	if _, err := rand.Read(id[:]); err != nil {
		fail(w, http.StatusInternalServerError, "无法创建设备请求")
		return
	}
	work := command{ID: hex.EncodeToString(id[:]), Method: req.Method, Path: shareProgressPath, ShareToken: token}
	if ws.requestPools {
		work.RequestPool = pool
	}
	observation := r.observeRequest(req, shareProgressPath)
	observation.pool, observation.bridgeID, observation.sessionID = pool, work.ID, ws.logID
	defer observation.finish()
	r.browserWS(w, req, target, ws, scope, false, "", id, work, &observation)
}
