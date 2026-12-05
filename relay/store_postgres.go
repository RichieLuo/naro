package main

import (
	"context"
	"crypto/rand"
	"crypto/subtle"
	_ "embed"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

//go:embed schema.sql
var postgresSchemaSQL string

const (
	pgQueryTimeout = 10 * time.Second
)

type pgRelayStore struct {
	pool *pgxpool.Pool
}

func newPostgresRelayStore(ctx context.Context, databaseURL string) (*pgRelayStore, error) {
	dsn := strings.TrimSpace(databaseURL)
	if dsn == "" {
		return nil, errors.New("NARO_DATABASE_URL must not be empty")
	}
	cfg, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		return nil, fmt.Errorf("parse NARO_DATABASE_URL: %w", err)
	}
	if cfg.MaxConns == 0 || cfg.MaxConns > 32 {
		cfg.MaxConns = 16
	}
	cfg.MinConns = 1
	cfg.MaxConnLifetime = 30 * time.Minute
	cfg.MaxConnIdleTime = 5 * time.Minute
	cfg.HealthCheckPeriod = 30 * time.Second

	pool, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		return nil, fmt.Errorf("connect postgresql: %w", err)
	}

	pingCtx, cancel := context.WithTimeout(ctx, pgQueryTimeout)
	defer cancel()
	if err := pool.Ping(pingCtx); err != nil {
		pool.Close()
		return nil, fmt.Errorf("ping postgresql: %w", err)
	}

	store := &pgRelayStore{pool: pool}
	if err := store.migrate(ctx); err != nil {
		pool.Close()
		return nil, fmt.Errorf("migrate postgresql schema: %w", err)
	}
	return store, nil
}

func (s *pgRelayStore) migrate(ctx context.Context) error {
	mctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	tx, err := s.pool.Begin(mctx)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback(mctx) }()
	if _, err := tx.Exec(mctx, postgresSchemaSQL); err != nil {
		return err
	}
	return tx.Commit(mctx)
}

func (s *pgRelayStore) Close() {
	if s.pool != nil {
		s.pool.Close()
	}
}

func (s *pgRelayStore) FindOrCreateUserByIdentity(provider, subject string) (string, bool, error) {
	if !validProviderName(provider) {
		return "", false, errInvalidProvider
	}
	subject = strings.TrimSpace(subject)
	if subject == "" || len(subject) > 256 {
		return "", false, errors.New("invalid provider subject")
	}

	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	now := time.Now().Unix()
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return "", false, err
	}
	defer func() { _ = tx.Rollback(ctx) }()

	var existingUserID string
	err = tx.QueryRow(ctx, `
		SELECT i.user_id
		FROM naro_identities i
		JOIN naro_users u ON u.id = i.user_id
		WHERE i.provider = $1 AND i.subject = $2
		FOR UPDATE OF i
	`, provider, subject).Scan(&existingUserID)
	if err == nil {
		_, _ = tx.Exec(ctx, `
			UPDATE naro_identities SET last_login_at = $1
			WHERE provider = $2 AND subject = $3
		`, now, provider, subject)
		if err := tx.Commit(ctx); err != nil {
			return "", false, err
		}
		return existingUserID, false, nil
	}
	if !errors.Is(err, pgx.ErrNoRows) {
		return "", false, err
	}

	userID, err := randomHex(16)
	if err != nil {
		return "", false, err
	}
	if _, err := tx.Exec(ctx, `INSERT INTO naro_users (id, created_at) VALUES ($1, $2)`, userID, now); err != nil {
		return "", false, err
	}
	tag, err := tx.Exec(ctx, `
		INSERT INTO naro_identities (provider, subject, user_id, created_at, last_login_at)
		VALUES ($1, $2, $3, $4, $4)
		ON CONFLICT (provider, subject) DO NOTHING
	`, provider, subject, userID, now)
	if err != nil {
		return "", false, err
	}
	if tag.RowsAffected() == 0 {
		// Another concurrent first-time login inserted this identity first; clean up orphan user and use winner.
		_, _ = tx.Exec(ctx, `DELETE FROM naro_users WHERE id = $1`, userID)
		if err := tx.QueryRow(ctx, `
			SELECT user_id FROM naro_identities WHERE provider = $1 AND subject = $2
		`, provider, subject).Scan(&existingUserID); err != nil {
			return "", false, err
		}
		_, _ = tx.Exec(ctx, `
			UPDATE naro_identities SET last_login_at = $1
			WHERE provider = $2 AND subject = $3
		`, now, provider, subject)
		if err := tx.Commit(ctx); err != nil {
			return "", false, err
		}
		return existingUserID, false, nil
	}

	if err := tx.Commit(ctx); err != nil {
		return "", false, err
	}
	return userID, true, nil
}

func (s *pgRelayStore) LinkIdentity(sessionHash, provider, subject string) (string, error) {
	subject = strings.TrimSpace(subject)
	if !validProviderName(provider) || subject == "" || len(subject) > 256 {
		return "", errInvalidProvider
	}
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return "", err
	}
	defer tx.Rollback(ctx)
	now := time.Now().Unix()
	var userID string
	// Serialize links for this account, including links from different sessions.
	err = tx.QueryRow(ctx, `
		SELECT s.user_id FROM naro_sessions s JOIN naro_users u ON u.id = s.user_id
		WHERE s.token_hash = $1 AND s.expires_at > $2 FOR UPDATE OF u, s
	`, sessionHash, now).Scan(&userID)
	if errors.Is(err, pgx.ErrNoRows) {
		return "", errLinkSession
	}
	if err != nil {
		return "", err
	}
	tag, err := tx.Exec(ctx, `
		INSERT INTO naro_identities (provider, subject, user_id, created_at, last_login_at)
		SELECT $1, $2, $3, $4::bigint, $4::bigint WHERE NOT EXISTS (
			SELECT 1 FROM naro_identities WHERE provider = $1 AND user_id = $3
		) ON CONFLICT (provider, subject) DO NOTHING
	`, provider, subject, userID, now)
	if err != nil {
		return "", err
	}
	if tag.RowsAffected() == 0 {
		var owner string
		err = tx.QueryRow(ctx, `SELECT user_id FROM naro_identities WHERE provider = $1 AND subject = $2`, provider, subject).Scan(&owner)
		if errors.Is(err, pgx.ErrNoRows) {
			return "", errProviderInUse
		}
		if err != nil {
			return "", err
		}
		if owner != userID {
			return "", errIdentityInUse
		}
	}
	return userID, tx.Commit(ctx)
}

func (s *pgRelayStore) CreateSession(userID, provider string) (string, UserSessionRecord, error) {
	rawToken, err := randomHex(32)
	if err != nil {
		return "", UserSessionRecord{}, err
	}
	now := time.Now().Unix()
	sess := UserSessionRecord{
		TokenHash:  sha256Hex(rawToken),
		UserID:     userID,
		Provider:   provider,
		CreatedAt:  now,
		ExpiresAt:  now + int64(userSessionDuration/time.Second),
		LastUsedAt: now,
	}

	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	// Opportunistically purge expired sessions.
	_, _ = s.pool.Exec(ctx, `DELETE FROM naro_sessions WHERE expires_at <= $1`, now)

	_, err = s.pool.Exec(ctx, `
		INSERT INTO naro_sessions (token_hash, user_id, provider, created_at, expires_at, last_used_at)
		VALUES ($1, $2, $3, $4, $5, $6)
	`, sess.TokenHash, sess.UserID, sess.Provider, sess.CreatedAt, sess.ExpiresAt, sess.LastUsedAt)
	if err != nil {
		return "", UserSessionRecord{}, err
	}
	return rawToken, sess, nil
}

func (s *pgRelayStore) LookupSession(rawToken string) (UserSessionRecord, bool) {
	if len(rawToken) < 32 || len(rawToken) > 256 {
		return UserSessionRecord{}, false
	}
	hash := sha256Hex(rawToken)
	now := time.Now().Unix()

	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	var sess UserSessionRecord
	err := s.pool.QueryRow(ctx, `
		SELECT s.token_hash, s.user_id, s.provider, s.created_at, s.expires_at, s.last_used_at
		FROM naro_sessions s
		JOIN naro_users u ON u.id = s.user_id
		WHERE s.token_hash = $1 AND s.expires_at > $2
	`, hash, now).Scan(
		&sess.TokenHash,
		&sess.UserID,
		&sess.Provider,
		&sess.CreatedAt,
		&sess.ExpiresAt,
		&sess.LastUsedAt,
	)
	if err != nil {
		return UserSessionRecord{}, false
	}
	if now-sess.LastUsedAt >= 300 {
		_, _ = s.pool.Exec(ctx, `
			UPDATE naro_sessions SET last_used_at = $1
			WHERE token_hash = $2 AND expires_at > $1
		`, now, hash)
	}
	return sess, true
}

func (s *pgRelayStore) DeleteSession(rawToken string) {
	if rawToken == "" {
		return
	}
	hash := sha256Hex(rawToken)
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()
	_, _ = s.pool.Exec(ctx, `DELETE FROM naro_sessions WHERE token_hash = $1`, hash)
}

func (s *pgRelayStore) GetAccount(userID, currentProvider string) (AccountSummary, bool) {
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	var createdAt int64
	if err := s.pool.QueryRow(ctx, `SELECT created_at FROM naro_users WHERE id = $1`, userID).Scan(&createdAt); err != nil {
		return AccountSummary{}, false
	}
	rows, err := s.pool.Query(ctx, `
		SELECT DISTINCT provider FROM naro_identities
		WHERE user_id = $1
		ORDER BY provider ASC
	`, userID)
	if err != nil {
		return AccountSummary{}, false
	}
	defer rows.Close()

	providers := make([]string, 0, 4)
	for rows.Next() {
		var p string
		if err := rows.Scan(&p); err == nil {
			providers = append(providers, p)
		}
	}
	return AccountSummary{
		UserID:    userID,
		Provider:  currentProvider,
		Providers: providers,
		CreatedAt: createdAt,
	}, true
}

func (s *pgRelayStore) RegisterDevice(userID, deviceID, name string) (string, DeviceRecord, error) {
	if !validDeviceID(deviceID) {
		return "", DeviceRecord{}, errors.New("invalid device id")
	}
	name = sanitizeLabel(name, 80)
	if name == "" {
		name = "Naro 电脑"
	}

	rawToken, err := randomHex(32)
	if err != nil {
		return "", DeviceRecord{}, err
	}
	tokenHash := sha256Hex(rawToken)
	now := time.Now().Unix()

	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return "", DeviceRecord{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()

	var exists int
	if err := tx.QueryRow(ctx, `SELECT 1 FROM naro_users WHERE id = $1`, userID).Scan(&exists); err != nil {
		return "", DeviceRecord{}, errors.New("user not found")
	}

	createdAt := now
	var existingUserID string
	var existingCreatedAt, existingRevokedAt int64
	err = tx.QueryRow(ctx, `
		SELECT user_id, created_at, revoked_at
		FROM naro_devices
		WHERE device_id = $1
		FOR UPDATE
	`, deviceID).Scan(&existingUserID, &existingCreatedAt, &existingRevokedAt)
	if err == nil {
		if existingRevokedAt == 0 && existingUserID != userID {
			return "", DeviceRecord{}, errDeviceOwnedByOther
		}
		if existingUserID == userID && existingCreatedAt > 0 {
			createdAt = existingCreatedAt
		}
	} else if !errors.Is(err, pgx.ErrNoRows) {
		return "", DeviceRecord{}, err
	}

	rec := DeviceRecord{
		DeviceID:       deviceID,
		UserID:         userID,
		Name:           name,
		RelayTokenHash: tokenHash,
		CreatedAt:      createdAt,
		LastSeenAt:     now,
		RevokedAt:      0,
	}
	_, err = tx.Exec(ctx, `
		INSERT INTO naro_devices (device_id, user_id, name, relay_token_hash, created_at, last_seen_at, revoked_at)
		VALUES ($1, $2, $3, $4, $5, $6, 0)
		ON CONFLICT (device_id) DO UPDATE SET
			user_id          = EXCLUDED.user_id,
			name             = EXCLUDED.name,
			relay_token_hash = EXCLUDED.relay_token_hash,
			created_at       = EXCLUDED.created_at,
			last_seen_at     = EXCLUDED.last_seen_at,
			revoked_at       = 0
	`, rec.DeviceID, rec.UserID, rec.Name, rec.RelayTokenHash, rec.CreatedAt, rec.LastSeenAt)
	if err != nil {
		return "", DeviceRecord{}, err
	}
	if err := tx.Commit(ctx); err != nil {
		return "", DeviceRecord{}, err
	}
	return rawToken, rec, nil
}

func (s *pgRelayStore) AuthenticateDeviceWS(deviceID, rawRelayToken string) (DeviceRecord, bool) {
	if !validDeviceID(deviceID) || len(rawRelayToken) < 32 || len(rawRelayToken) > 512 {
		return DeviceRecord{}, false
	}
	presentedHash := sha256Hex(rawRelayToken)

	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	var rec DeviceRecord
	err := s.pool.QueryRow(ctx, `
		SELECT d.device_id, d.user_id, d.name, d.relay_token_hash, d.created_at, d.last_seen_at, d.revoked_at
		FROM naro_devices d
		JOIN naro_users u ON u.id = d.user_id
		WHERE d.device_id = $1 AND d.revoked_at = 0
	`, deviceID).Scan(
		&rec.DeviceID,
		&rec.UserID,
		&rec.Name,
		&rec.RelayTokenHash,
		&rec.CreatedAt,
		&rec.LastSeenAt,
		&rec.RevokedAt,
	)
	if err != nil || rec.RelayTokenHash == "" {
		return DeviceRecord{}, false
	}
	if subtle.ConstantTimeCompare([]byte(presentedHash), []byte(rec.RelayTokenHash)) != 1 {
		return DeviceRecord{}, false
	}
	return rec, true
}

func (s *pgRelayStore) TouchDevice(deviceID, name string) {
	now := time.Now().Unix()
	name = sanitizeLabel(name, 80)

	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	if name != "" {
		_, _ = s.pool.Exec(ctx, `
			UPDATE naro_devices
			SET name = $1,
			    last_seen_at = CASE WHEN $2 - last_seen_at >= 60 THEN $2 ELSE last_seen_at END
			WHERE device_id = $3 AND revoked_at = 0 AND (name <> $1 OR $2 - last_seen_at >= 60)
		`, name, now, deviceID)
	} else {
		_, _ = s.pool.Exec(ctx, `
			UPDATE naro_devices
			SET last_seen_at = $1
			WHERE device_id = $2 AND revoked_at = 0 AND $1 - last_seen_at >= 60
		`, now, deviceID)
	}
}

func (s *pgRelayStore) GetDevice(deviceID string) (DeviceRecord, bool) {
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	var rec DeviceRecord
	err := s.pool.QueryRow(ctx, `
		SELECT device_id, user_id, name, relay_token_hash, created_at, last_seen_at, revoked_at
		FROM naro_devices
		WHERE device_id = $1 AND revoked_at = 0
	`, deviceID).Scan(
		&rec.DeviceID,
		&rec.UserID,
		&rec.Name,
		&rec.RelayTokenHash,
		&rec.CreatedAt,
		&rec.LastSeenAt,
		&rec.RevokedAt,
	)
	if err != nil {
		return DeviceRecord{}, false
	}
	return rec, true
}

func (s *pgRelayStore) ListUserDevices(userID string) []DeviceRecord {
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	rows, err := s.pool.Query(ctx, `
		SELECT device_id, user_id, name, relay_token_hash, created_at, last_seen_at, revoked_at
		FROM naro_devices
		WHERE user_id = $1 AND revoked_at = 0
		ORDER BY last_seen_at DESC, device_id ASC
	`, userID)
	if err != nil {
		return []DeviceRecord{}
	}
	defer rows.Close()

	out := make([]DeviceRecord, 0)
	for rows.Next() {
		var rec DeviceRecord
		if err := rows.Scan(
			&rec.DeviceID,
			&rec.UserID,
			&rec.Name,
			&rec.RelayTokenHash,
			&rec.CreatedAt,
			&rec.LastSeenAt,
			&rec.RevokedAt,
		); err == nil {
			out = append(out, rec)
		}
	}
	return out
}

func (s *pgRelayStore) RevokeDevice(userID, deviceID string) (bool, error) {
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	var revokedID string
	err := s.pool.QueryRow(ctx, `
		WITH revoked AS (
			UPDATE naro_devices
			SET revoked_at = $1, relay_token_hash = ''
			WHERE device_id = $2 AND user_id = $3 AND revoked_at = 0
			RETURNING device_id, user_id
		), removed AS (
			DELETE FROM naro_task_share_routes s USING revoked d
			WHERE s.device_id = d.device_id AND s.owner_id = d.user_id
		)
		SELECT device_id FROM revoked
	`, time.Now().Unix(), deviceID, userID).Scan(&revokedID)
	if errors.Is(err, pgx.ErrNoRows) {
		return false, nil
	}
	return err == nil, err
}

func (s *pgRelayStore) DeleteAccount(userID string) ([]string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return nil, err
	}
	defer func() { _ = tx.Rollback(ctx) }()

	rows, err := tx.Query(ctx, `SELECT device_id FROM naro_devices WHERE user_id = $1`, userID)
	if err != nil {
		return nil, err
	}
	var deviceIDs []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err == nil {
			deviceIDs = append(deviceIDs, id)
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}

	// Cascading delete removes naro_identities, naro_sessions, and naro_devices atomically.
	if _, err := tx.Exec(ctx, `DELETE FROM naro_users WHERE id = $1`, userID); err != nil {
		return nil, err
	}
	if err := tx.Commit(ctx); err != nil {
		return nil, err
	}
	return deviceIDs, nil
}

func (s *pgRelayStore) LoadOrCreateSessionSecret(envSecret string) ([32]byte, error) {
	if derived, ok, err := deriveEnvSessionSecret(envSecret); err != nil || ok {
		return derived, err
	}
	var generated [32]byte
	if _, err := rand.Read(generated[:]); err != nil {
		return [32]byte{}, err
	}
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()

	_, err := s.pool.Exec(ctx, `
		INSERT INTO naro_meta (key, value) VALUES ('session_secret', $1)
		ON CONFLICT (key) DO NOTHING
	`, generated[:])
	if err != nil {
		return [32]byte{}, err
	}
	var stored []byte
	if err := s.pool.QueryRow(ctx, `SELECT value FROM naro_meta WHERE key = 'session_secret'`).Scan(&stored); err != nil {
		return [32]byte{}, err
	}
	if len(stored) != 32 {
		return [32]byte{}, errors.New("stored session_secret has invalid length")
	}
	return [32]byte(stored), nil
}
