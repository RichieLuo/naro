package main

import (
	"context"
	"net/http"
	"strings"
	"time"
)

const deviceReadWait = 750 * time.Millisecond

type requestPool string

const (
	inventoryPool requestPool = "inventory"
	historyPool   requestPool = "history"
	settingsPool  requestPool = "settings"
	messagePool   requestPool = "message"
	uploadPool    requestPool = "upload"
	controlPool   requestPool = "control"
	filesPool     requestPool = "files"
	otherPool     requestPool = "other"
	streamPool    requestPool = "stream"
)

// Keep the device capacities in sync with DEVICE_REQUEST_LIMITS in desktop/src/web/remote.rs.
var requestLimits = map[requestPool]struct{ device, global int }{
	inventoryPool: {4, 16},
	historyPool:   {4, 16},
	settingsPool:  {3, 12},
	messagePool:   {6, 24},
	uploadPool:    {2, 4},
	controlPool:   {3, 12},
	filesPool:     {2, 8},
	otherPool:     {2, 8},
	streamPool:    {8, 64},
}

type requestSlots struct {
	active  chan struct{}
	waiting chan struct{}
}

func newRequestSlots(limit int) requestSlots {
	return requestSlots{active: make(chan struct{}, limit), waiting: make(chan struct{}, limit)}
}

func newRequestPools(global bool) map[requestPool]requestSlots {
	pools := make(map[requestPool]requestSlots, len(requestLimits))
	for kind, limits := range requestLimits {
		limit := limits.device
		if global {
			limit = limits.global
		}
		pools[kind] = newRequestSlots(limit)
	}
	return pools
}

// Match the complete route where a prefix would also accept a different operation.
func requestPoolFor(method, path string, contentLength int64) requestPool {
	parts := strings.Split(strings.TrimPrefix(path, "/api/"), "/")
	if method == http.MethodPost {
		if path == "/api/runs" || len(parts) == 3 && parts[0] == "runs" && parts[1] != "" && parts[2] == "messages" {
			if contentLength < 0 || contentLength > wsMaxChunkBytes {
				return uploadPool
			}
			return messagePool
		}
		if len(parts) >= 3 && parts[0] == "runs" && parts[1] != "" {
			if len(parts) == 3 {
				switch parts[2] {
				case "answer", "approval", "stop":
					return controlPool
				case "attention":
					return inventoryPool
				}
			}
			if len(parts) == 5 && parts[2] == "messages" && parts[3] != "" && (parts[4] == "steer" || parts[4] == "withdraw") {
				return controlPool
			}
		}
		if len(parts) == 3 && parts[0] == "conversations" && parts[2] == "attention" {
			return inventoryPool
		}
		if len(parts) == 4 && parts[0] == "sessions" && parts[3] == "attention" {
			return inventoryPool
		}
	}
	if method == http.MethodGet && runEventPath(path) {
		return streamPool
	}
	switch parts[0] {
	case "fs", "git", "previews", "file-previews":
		return filesPool
	}
	if method == http.MethodGet || method == http.MethodHead {
		switch path {
		case "/api/activity", "/api/workspace", "/api/projects", "/api/conversations", "/api/runs", "/api/orchestration/runs":
			return inventoryPool
		}
		switch parts[0] {
		case "conversation-references":
			return inventoryPool
		case "runs":
			if len(parts) == 4 && parts[2] == "images" {
				return filesPool
			}
			return historyPool
		case "sessions":
			if len(parts) == 2 {
				return inventoryPool
			}
			return historyPool
		case "conversations":
			return historyPool
		case "models", "routing", "permissions", "quotas", "usage", "agents", "orchestration":
			return settingsPool
		}
	}
	return otherPool
}

func trySlot(slots chan struct{}) bool {
	select {
	case slots <- struct{}{}:
		return true
	default:
		return false
	}
}

func (s requestSlots) acquire(ctx context.Context, waitBudget chan struct{}) bool {
	if trySlot(s.active) {
		return true
	}
	if waitBudget == nil || !trySlot(s.waiting) {
		return false
	}
	defer func() { <-s.waiting }()
	if !trySlot(waitBudget) {
		return false
	}
	defer func() { <-waitBudget }()

	timer := time.NewTimer(deviceReadWait)
	defer timer.Stop()
	select {
	case s.active <- struct{}{}:
		return true
	case <-ctx.Done():
		return false
	case <-timer.C:
		return false
	}
}

func (s requestSlots) release() {
	<-s.active
}

func failRelayBusy(w http.ResponseWriter, pool requestPool, scope string) {
	message := "电脑请求较多，请稍后重试"
	if scope == "device" {
		message = "该电脑请求较多，请稍后重试"
	}
	if pool == uploadPool {
		message = "其他消息正在上传"
		if scope == "device" {
			message = "该电脑有其他消息正在上传"
		}
	}
	writeJSON(w, http.StatusServiceUnavailable, map[string]string{
		"code": "relay_busy", "error": message, "request_pool": string(pool), "scope": scope,
	})
}
