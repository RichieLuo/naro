package main

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"io"
	"net/http"
	"strings"
)

const (
	referenceRelayPath = "/api/reference-link/read"
	referencePeerPath  = "/api/conversation-references/peer"
)

func validReferenceGrant(grant string, key [32]byte) bool {
	if len(grant) > 2048 || strings.Count(grant, ".") != 2 {
		return false
	}
	end := strings.LastIndexByte(grant, '.')
	signature, err := base64.RawURLEncoding.DecodeString(grant[end+1:])
	if err != nil {
		return false
	}
	mac := hmac.New(sha256.New, key[:])
	mac.Write([]byte("naro-reference-relay:v1\x00"))
	mac.Write([]byte(grant[:end]))
	return hmac.Equal(signature, mac.Sum(nil))
}

func (r *relay) readReferenceLink(w http.ResponseWriter, req *http.Request) {
	if req.Method != http.MethodPost {
		w.Header().Set("Allow", "POST")
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	destination := req.Header.Get("X-Naro-Device-Id")
	token, ok := strings.CutPrefix(req.Header.Get("Authorization"), "Bearer ")
	if !ok || !validDeviceID(destination) {
		fail(w, http.StatusUnauthorized, "设备接入凭证无效或已撤销")
		return
	}
	if _, valid := r.store.AuthenticateDeviceWS(destination, strings.TrimSpace(token)); !valid {
		fail(w, http.StatusUnauthorized, "设备接入凭证无效或已撤销")
		return
	}
	var input struct {
		DeviceID string          `json:"device_id"`
		Grant    string          `json:"grant"`
		Query    json.RawMessage `json:"query"`
	}
	decoder := json.NewDecoder(http.MaxBytesReader(w, req.Body, 4096))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&input); err != nil || decoder.Decode(new(json.RawMessage)) != io.EOF ||
		!validDeviceID(input.DeviceID) || input.DeviceID == destination {
		fail(w, http.StatusBadRequest, "会话引用请求无效")
		return
	}

	observation := r.observeRequest(req, referencePeerPath)
	defer observation.finish()
	observation.pool = historyPool
	target := r.findDevice(input.DeviceID)
	var ws *wsSession
	if target != nil {
		ws = target.currentWS()
	}
	if ws == nil {
		observation.result(http.StatusServiceUnavailable, "offline")
		writeJSON(w, http.StatusServiceUnavailable, map[string]any{"online": false, "error": "来源设备离线"})
		return
	}
	if !validReferenceGrant(input.Grant, target.key) {
		observation.result(http.StatusForbidden, "rejected")
		fail(w, http.StatusForbidden, "会话引用授权已失效")
		return
	}
	deviceSlots := target.pools[historyPool]
	if !trySlot(deviceSlots.active) {
		observation.result(http.StatusServiceUnavailable, "rejected")
		failRelayBusy(w, historyPool, "device")
		return
	}
	defer deviceSlots.release()
	if !ws.requestPools {
		if !trySlot(target.legacySlots.active) {
			observation.result(http.StatusServiceUnavailable, "rejected")
			failRelayBusy(w, historyPool, "device")
			return
		}
		defer target.legacySlots.release()
	}
	globalSlots := r.pools[historyPool]
	if !trySlot(globalSlots.active) {
		observation.result(http.StatusServiceUnavailable, "rejected")
		failRelayBusy(w, historyPool, "relay")
		return
	}
	defer globalSlots.release()

	var id [16]byte
	if _, err := rand.Read(id[:]); err != nil {
		observation.result(http.StatusInternalServerError, "transport_error")
		fail(w, http.StatusInternalServerError, "无法创建会话引用请求")
		return
	}
	body, err := json.Marshal(struct {
		Destination string          `json:"destination_device_id"`
		Grant       string          `json:"grant"`
		Query       json.RawMessage `json:"query"`
	}{destination, input.Grant, input.Query})
	if err != nil {
		observation.result(http.StatusBadRequest, "rejected")
		fail(w, http.StatusBadRequest, "会话引用请求无效")
		return
	}
	work := command{
		ID:            hex.EncodeToString(id[:]),
		Method:        http.MethodPost,
		Path:          referencePeerPath,
		ContentType:   "application/json",
		ReferencePeer: true,
		Body:          body,
	}
	if ws.requestPools {
		work.RequestPool = historyPool
	}
	observation.bridgeID = work.ID
	observation.sessionID = ws.logID
	r.browserWS(w, req, target, ws, "", false, "", id, work, &observation)
}
