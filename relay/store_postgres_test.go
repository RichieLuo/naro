package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"sync"
	"testing"
)

func TestPostgresSchemaDataMinimization(t *testing.T) {
	var ddlLines []string
	for _, line := range strings.Split(postgresSchemaSQL, "\n") {
		trimmed := strings.TrimSpace(line)
		if trimmed == "" || strings.HasPrefix(trimmed, "--") {
			continue
		}
		ddlLines = append(ddlLines, strings.ToLower(trimmed))
	}
	lower := strings.Join(ddlLines, "\n")
	for _, required := range []string{
		"create table if not exists naro_users",
		"create table if not exists naro_identities",
		"create table if not exists naro_sessions",
		"create table if not exists naro_devices",
		"create table if not exists naro_meta",
		"on delete cascade",
		"primary key (provider, subject)",
	} {
		if !strings.Contains(lower, required) {
			t.Fatalf("PostgreSQL schema missing %q", required)
		}
	}
	// Data minimization: user/identity tables must never define email, avatar, or display name columns.
	for _, forbiddenCol := range []string{"email", "avatar", "picture", "display_name", "full_name"} {
		if strings.Contains(lower, forbiddenCol) {
			t.Fatalf("PostgreSQL schema must not store minimized profile column %q", forbiddenCol)
		}
	}
}

func TestRelayRequiresDatabaseURLUnlessMemoryAllowed(t *testing.T) {
	if _, err := newRelayWithOptions("https://naro.example.com", relayOptions{}); err == nil {
		t.Fatal("expected error when NARO_DATABASE_URL is empty and AllowMemoryStore is false")
	}
	if _, err := newRelayWithOptions("https://naro.example.com", relayOptions{DatabaseURL: "://bad-dsn"}); err == nil {
		t.Fatal("expected error for malformed PostgreSQL DSN")
	}
}

// TestPostgresRelayStoreIntegration runs against a temporary PostgreSQL database when
// NARO_TEST_DATABASE_URL is set (never run against production).
func TestPostgresRelayStoreIntegration(t *testing.T) {
	dsn := strings.TrimSpace(os.Getenv("NARO_TEST_DATABASE_URL"))
	if dsn == "" {
		t.Skip("NARO_TEST_DATABASE_URL not set; skipping live PostgreSQL integration test")
	}
	ctx := context.Background()
	store, err := newPostgresRelayStore(ctx, dsn)
	if err != nil {
		t.Fatalf("newPostgresRelayStore: %v", err)
	}
	defer store.Close()

	// Verify schema columns in information_schema enforce data minimization.
	rows, err := store.pool.Query(ctx, `
		SELECT table_name, column_name
		FROM information_schema.columns
		WHERE table_schema = current_schema()
		  AND table_name IN ('naro_users', 'naro_identities')
	`)
	if err != nil {
		t.Fatal(err)
	}
	for rows.Next() {
		var tbl, col string
		if err := rows.Scan(&tbl, &col); err != nil {
			t.Fatal(err)
		}
		if col == "email" || col == "name" || col == "avatar" || col == "picture" {
			t.Fatalf("unexpected minimized column %s.%s in PostgreSQL", tbl, col)
		}
	}
	rows.Close()

	// Concurrent first-time login for the same (provider, subject) must resolve to one single user_id.
	subject := "pg-concurrent-sub-" + mustHex(t, 8)
	const workers = 6
	ids := make([]string, workers)
	var wg sync.WaitGroup
	for i := 0; i < workers; i++ {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			uid, _, err := store.FindOrCreateUserByIdentity("google", subject)
			if err != nil {
				t.Errorf("worker %d FindOrCreateUserByIdentity: %v", idx, err)
				return
			}
			ids[idx] = uid
		}(i)
	}
	wg.Wait()
	for i := 1; i < workers; i++ {
		if ids[i] == "" || ids[i] != ids[0] {
			t.Fatalf("concurrent login produced divergent user IDs: %v", ids)
		}
	}
	userA := ids[0]

	// Same subject on a different provider must create a distinct user_id (never auto-merge).
	userB, created, err := store.FindOrCreateUserByIdentity("github", subject)
	if err != nil || !created || userB == userA {
		t.Fatalf("expected distinct user for github, got userB=%s created=%v err=%v", userB, created, err)
	}

	// Sessions
	rawSess, _, err := store.CreateSession(userA, "google")
	if err != nil {
		t.Fatal(err)
	}
	if got, ok := store.LookupSession(rawSess); !ok || got.UserID != userA {
		t.Fatalf("LookupSession failed: ok=%v got=%+v", ok, got)
	}

	// Only one subject per provider can win a concurrent bind from this account.
	hash := sha256Hex(rawSess)
	if _, err := store.LinkIdentity(hash, "github", subject); !errors.Is(err, errIdentityInUse) {
		t.Fatalf("linking an identity owned by B: %v", err)
	}
	results := make(chan string, workers)
	for i := 0; i < workers; i++ {
		wg.Add(1)
		go func(index int) {
			defer wg.Done()
			candidate := fmt.Sprintf("%s-link-%d", subject, index)
			owner, err := store.LinkIdentity(hash, "apple", candidate)
			if err == nil && owner == userA {
				results <- candidate
			} else if !errors.Is(err, errProviderInUse) {
				t.Errorf("concurrent link returned owner %q, error %v", owner, err)
			}
		}(i)
	}
	wg.Wait()
	close(results)
	if len(results) != 1 {
		t.Fatalf("expected one successful link, got %d", len(results))
	}
	linked := <-results
	if id, err := store.LinkIdentity(hash, "apple", linked); err != nil || id != userA {
		t.Fatalf("retrying same link: %s, %v", id, err)
	}
	if id, created, err := store.FindOrCreateUserByIdentity("apple", linked); err != nil || created || id != userA {
		t.Fatalf("login with linked identity: %s, %v, %v", id, created, err)
	}
	// Device registration, ownership conflict, WS auth, and revocation
	devID := mustHex(t, 16)
	rawDevToken, rec, err := store.RegisterDevice(userA, devID, "PG Test Mac")
	if err != nil || rec.UserID != userA {
		t.Fatalf("RegisterDevice failed: %v", err)
	}
	if _, _, err := store.RegisterDevice(userB, devID, "Hijack"); err != errDeviceOwnedByOther {
		t.Fatalf("expected errDeviceOwnedByOther, got %v", err)
	}
	if _, ok := store.AuthenticateDeviceWS(devID, rawDevToken); !ok {
		t.Fatal("AuthenticateDeviceWS should succeed with valid token")
	}
	if _, ok := store.AuthenticateDeviceWS(devID, strings.Repeat("0", 64)); ok {
		t.Fatal("AuthenticateDeviceWS should reject invalid token")
	}
	if rec, ok := store.GetDevice(devID); !ok || rec.UserID != userA {
		t.Fatal("device lookup must identify the registered owner")
	}
	if list := store.ListUserDevices(userB); len(list) != 0 {
		t.Fatalf("userB must not list userA device: %+v", list)
	}
	if list := store.ListUserDevices(userA); len(list) != 1 || list[0].DeviceID != devID {
		t.Fatalf("unexpected ListUserDevices: %+v", list)
	}
	share := TaskShareRoute{DeviceID: devID, OwnerID: userA}
	codeHash := mustHex(t, 32)
	if ok, err := store.RegisterTaskShare(codeHash, share); err != nil || !ok {
		t.Fatalf("register task share: %v, %v", ok, err)
	}
	if got, ok, err := store.LookupTaskShare(codeHash); err != nil || !ok || got != share {
		t.Fatalf("look up task share: %v, %v, %v", got, ok, err)
	}
	if revoked, err := store.RevokeDevice(userA, devID); err != nil || !revoked {
		t.Fatalf("RevokeDevice failed: revoked=%v err=%v", revoked, err)
	}
	if _, ok := store.AuthenticateDeviceWS(devID, rawDevToken); ok {
		t.Fatal("revoked device must fail AuthenticateDeviceWS")
	}
	if _, ok, err := store.LookupTaskShare(codeHash); err != nil || ok {
		t.Fatalf("revoked device must not resolve its share: %v, %v", ok, err)
	}

	// Session secret persistence in naro_meta
	s1, err := store.LoadOrCreateSessionSecret("")
	if err != nil {
		t.Fatal(err)
	}
	s2, err := store.LoadOrCreateSessionSecret("")
	if err != nil || s1 != s2 {
		t.Fatalf("LoadOrCreateSessionSecret must return stable key from naro_meta: err=%v", err)
	}

	// Cascading DeleteAccount cleans up user, identities, sessions, and devices.
	if _, err := store.DeleteAccount(userA); err != nil {
		t.Fatal(err)
	}
	if _, ok := store.LookupSession(rawSess); ok {
		t.Fatal("session should be deleted on DeleteAccount cascade")
	}
	if _, ok := store.GetAccount(userA, "google"); ok {
		t.Fatal("account should be deleted")
	}
	if _, err := store.LinkIdentity(hash, "x", subject); !errors.Is(err, errLinkSession) {
		t.Fatalf("link after deletion: %v", err)
	}
	_, _ = store.DeleteAccount(userB)
}

func mustHex(t *testing.T, n int) string {
	t.Helper()
	h, err := randomHex(n)
	if err != nil {
		t.Fatal(err)
	}
	return h
}
