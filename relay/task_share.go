package main

import (
	"encoding/hex"
	"net/http"
	"strings"
)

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
		r.shareFeeds.revoke(codeHash, route)
	} else if saved, err := r.store.RegisterTaskShare(codeHash, route); err != nil {
		w.WriteHeader(http.StatusServiceUnavailable)
		return
	} else if !saved {
		w.WriteHeader(http.StatusConflict)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}
