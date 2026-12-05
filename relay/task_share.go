package main

import (
	"crypto/rand"
	"encoding/hex"
	"net/http"
	"strings"
)

const shareProgressPath = "/api/share/progress"

func validShareCode(value string) bool {
	if len(value) != 64 || value != strings.ToLower(value) {
		return false
	}
	_, err := hex.DecodeString(value)
	return err == nil
}

// This internal operation uses the device's existing relay credential, never browser cookies.
// Only a hash is registered; the public capability stays on the host until copied.
func (r *relay) manageTaskShare(w http.ResponseWriter, req *http.Request, deviceID string) {
	if req.Method != http.MethodPost && req.Method != http.MethodDelete {
		w.Header().Set("Allow", "POST, DELETE")
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	bearer, ok := strings.CutPrefix(req.Header.Get("Authorization"), "Bearer ")
	if !ok {
		w.WriteHeader(http.StatusUnauthorized)
		return
	}
	if !r.shareManagementLimiter.allow(r.clientIP(req)) {
		w.WriteHeader(http.StatusTooManyRequests)
		return
	}
	record, valid := r.store.AuthenticateDeviceWS(deviceID, strings.TrimSpace(bearer))
	if !valid {
		w.WriteHeader(http.StatusUnauthorized)
		return
	}
	codeHash := req.Header.Get("X-Naro-Share-Code-Hash")
	if req.ContentLength != 0 || !validShareCode(codeHash) {
		w.WriteHeader(http.StatusBadRequest)
		return
	}
	route := TaskShareRoute{DeviceID: deviceID, OwnerID: record.UserID}
	if req.Method == http.MethodDelete {
		if err := r.store.RemoveTaskShare(codeHash, route); err != nil {
			w.WriteHeader(http.StatusServiceUnavailable)
			return
		}
	} else if saved, err := r.store.RegisterTaskShare(codeHash, route); err != nil {
		w.WriteHeader(http.StatusServiceUnavailable)
		return
	} else if !saved {
		w.WriteHeader(http.StatusConflict)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (r *relay) shareProgress(w http.ResponseWriter, req *http.Request) {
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
	token := req.Header.Get("X-Naro-Share-Token")
	if !validShareCode(token) {
		missing()
		return
	}
	route, found, err := r.store.LookupTaskShare(sha256Hex(token))
	if err != nil {
		fail(w, http.StatusServiceUnavailable, "分享暂时不可用")
		return
	}
	if !found {
		missing()
		return
	}
	target := r.findDevice(route.DeviceID)
	if target == nil || target.ownerID != route.OwnerID {
		fail(w, http.StatusServiceUnavailable, "分享暂时不可用")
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
	r.browserWS(w, req, target, ws, "", false, "", id, work, &observation)
}
