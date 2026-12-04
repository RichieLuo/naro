package main

import (
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"strings"
	"time"
)

func metricsListener(addr, token string, metrics http.Handler) (net.Listener, *http.Server, error) {
	host, _, err := net.SplitHostPort(addr)
	if err != nil {
		return nil, nil, fmt.Errorf("NARO_METRICS_ADDR must be a host:port")
	}
	if !isLoopback(host) && token == "" {
		return nil, nil, fmt.Errorf("NARO_METRICS_TOKEN is required for non-loopback metrics addresses")
	}
	listener, err := net.Listen("tcp", addr)
	if err != nil {
		return nil, nil, err
	}
	digest := sha256.Sum256([]byte(token))
	handler := http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		w.Header().Set("Cache-Control", "no-store")
		if token != "" {
			got, found := strings.CutPrefix(req.Header.Get("Authorization"), "Bearer ")
			candidate := sha256.Sum256([]byte(got))
			if !found || subtle.ConstantTimeCompare(candidate[:], digest[:]) != 1 {
				w.Header().Set("WWW-Authenticate", "Bearer")
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
		}
		metrics.ServeHTTP(w, req)
	})
	return listener, &http.Server{
		Handler: handler, ReadHeaderTimeout: 3 * time.Second, WriteTimeout: 5 * time.Second,
		IdleTimeout: 15 * time.Second, MaxHeaderBytes: 4 << 10,
	}, nil
}

type requestObservation struct {
	metrics                     *relayMetrics
	pool                        requestPool
	started                     time.Time
	operation, outcome          string
	edgeID, bridgeID, sessionID string
	bodyBytes, status           int
	upload, dispatch, response  time.Duration
}

func (r *relay) observeRequest(req *http.Request, path string) requestObservation {
	operation := "other"
	switch {
	case req.Method == http.MethodPost && path == "/api/runs":
		operation = "run_start"
	case req.Method == http.MethodPost && strings.HasPrefix(path, "/api/runs/") && strings.HasSuffix(path, "/messages"):
		operation = "run_message"
	case req.Method == http.MethodGet && path == "/api/activity":
		operation = "activity"
	}
	var edgeID string
	if r.trustProxy {
		raw := req.Header.Get("X-Naro-Edge-ID")
		if len(raw) == 32 && strings.ToLower(raw) == raw {
			if _, err := hex.DecodeString(raw); err == nil {
				edgeID = raw
			}
		}
	}
	return requestObservation{
		metrics: r.metrics, started: time.Now(), operation: operation, outcome: "rejected", edgeID: edgeID,
	}
}

func (o *requestObservation) result(status int, outcome string) {
	o.status, o.outcome = status, outcome
}

func (o *requestObservation) readBody(start time.Time, size int, err error) {
	o.upload = time.Since(start)
	o.bodyBytes = size
	o.metrics.observePhase("upload", o.upload)
	var networkError net.Error
	var limitError *http.MaxBytesError
	switch {
	case err == nil:
	case errors.As(err, &limitError):
		o.result(http.StatusRequestEntityTooLarge, "rejected")
	case errors.As(err, &networkError) && networkError.Timeout():
		o.result(http.StatusRequestEntityTooLarge, "upload_timeout")
	default:
		o.result(http.StatusRequestEntityTooLarge, "upload_error")
	}
}

func (o *requestObservation) dispatched(start time.Time) {
	o.dispatch = time.Since(start)
	o.metrics.observePhase("dispatch", o.dispatch)
}

func (o *requestObservation) responded(start time.Time, status int, outcome string) {
	o.response = time.Since(start)
	o.metrics.observePhase("response", o.response)
	o.result(status, outcome)
}

func (o *requestObservation) fromDesktop(start time.Time, status int) {
	outcome := "ok"
	if status >= http.StatusInternalServerError {
		outcome = "desktop_error"
	} else if status >= http.StatusBadRequest {
		outcome = "rejected"
	}
	o.responded(start, status, outcome)
}

func (o *requestObservation) finish() {
	if o.operation == "run_start" || o.operation == "run_message" {
		o.metrics.recordSend(o.operation, o.outcome)
	}
	if o.status < http.StatusInternalServerError && o.outcome != "upload_timeout" && o.outcome != "upload_error" &&
		o.upload+o.dispatch+o.response < 2*time.Second {
		return
	}
	slog.Info("relay_request",
		"operation", o.operation, "outcome", o.outcome, "status", o.status,
		"request_pool", o.pool,
		"edge_id", o.edgeID, "bridge_id", o.bridgeID, "ws_session", o.sessionID,
		"body_bytes", o.bodyBytes, "total_ms", time.Since(o.started).Milliseconds(),
		"upload_ms", o.upload.Milliseconds(), "dispatch_ms", o.dispatch.Milliseconds(),
		"desktop_response_ms", o.response.Milliseconds())
}
