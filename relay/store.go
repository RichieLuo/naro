package main

import (
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"errors"
	"sort"
	"strings"
	"sync"
	"time"
)

const (
	userSessionDuration = 30 * 24 * time.Hour
)

var (
	errDeviceOwnedByOther = errors.New("device already registered to another account")
	errLinkSession        = errors.New("登录已失效，请重新发起绑定")
	errIdentityInUse      = errors.New("该登录方式已绑定其他 Naro 账号")
	errProviderInUse      = errors.New("当前账号已绑定该平台的其他账号")
	errInvalidProvider    = errors.New("unsupported identity provider")
)

type UserRecord struct {
	ID        string `json:"id"`
	CreatedAt int64  `json:"created_at"`
}

// IdentityRecord stores strictly the provider and server-verified immutable subject ID.
// Email, display name, and avatar are intentionally NOT stored.
type IdentityRecord struct {
	Provider    string `json:"provider"`
	Subject     string `json:"subject"`
	UserID      string `json:"user_id"`
	CreatedAt   int64  `json:"created_at"`
	LastLoginAt int64  `json:"last_login_at"`
}

type UserSessionRecord struct {
	TokenHash  string `json:"token_hash"`
	UserID     string `json:"user_id"`
	Provider   string `json:"provider"`
	CreatedAt  int64  `json:"created_at"`
	ExpiresAt  int64  `json:"expires_at"`
	LastUsedAt int64  `json:"last_used_at"`
}

type DeviceRecord struct {
	DeviceID       string `json:"device_id"`
	UserID         string `json:"user_id"`
	Name           string `json:"name"`
	RelayTokenHash string `json:"relay_token_hash"`
	CreatedAt      int64  `json:"created_at"`
	LastSeenAt     int64  `json:"last_seen_at"`
	RevokedAt      int64  `json:"revoked_at,omitempty"`
}

type TaskShareRoute struct {
	DeviceID string
	OwnerID  string
}

type AccountSummary struct {
	UserID    string   `json:"user_id"`
	Provider  string   `json:"provider"`
	Providers []string `json:"providers"`
	CreatedAt int64    `json:"created_at"`
}

// relayStore abstracts persistence for the Naro Go relay.
// Production deployments use PostgreSQL (pgRelayStore via NARO_DATABASE_URL);
// tests and ephemeral dev runs may use memRelayStore.
type relayStore interface {
	FindOrCreateUserByIdentity(provider, subject string) (userID string, created bool, err error)
	LinkIdentity(sessionHash, provider, subject string) (userID string, err error)
	CreateSession(userID, provider string) (rawToken string, sess UserSessionRecord, err error)
	LookupSession(rawToken string) (UserSessionRecord, bool)
	DeleteSession(rawToken string)
	GetAccount(userID, currentProvider string) (AccountSummary, bool)
	RegisterDevice(userID, deviceID, name string) (rawToken string, rec DeviceRecord, err error)
	AuthenticateDeviceWS(deviceID, rawRelayToken string) (DeviceRecord, bool)
	TouchDevice(deviceID, name string)
	GetDevice(deviceID string) (DeviceRecord, bool)
	RegisterTaskShare(codeHash string, route TaskShareRoute) (bool, error)
	LookupTaskShare(codeHash string) (TaskShareRoute, bool, error)
	RemoveTaskShare(codeHash string, route TaskShareRoute) error
	ListUserDevices(userID string) []DeviceRecord
	RevokeDevice(userID, deviceID string) (bool, error)
	DeleteAccount(userID string) (deviceIDs []string, err error)
	LoadOrCreateSessionSecret(envSecret string) ([32]byte, error)
	Close()
}

type memRelayStore struct {
	mu         sync.RWMutex
	users      map[string]UserRecord
	identities map[string]IdentityRecord
	sessions   map[string]UserSessionRecord
	devices    map[string]DeviceRecord
	shares     map[string]TaskShareRoute
}

func newMemoryRelayStore() *memRelayStore {
	return &memRelayStore{
		users:      make(map[string]UserRecord),
		identities: make(map[string]IdentityRecord),
		sessions:   make(map[string]UserSessionRecord),
		devices:    make(map[string]DeviceRecord),
		shares:     make(map[string]TaskShareRoute),
	}
}

func identityKey(provider, subject string) string {
	return provider + "\x00" + subject
}

func randomHex(nBytes int) (string, error) {
	buf := make([]byte, nBytes)
	if _, err := rand.Read(buf); err != nil {
		return "", err
	}
	return hex.EncodeToString(buf), nil
}

func sha256Hex(value string) string {
	sum := sha256.Sum256([]byte(value))
	return hex.EncodeToString(sum[:])
}

func validProviderName(provider string) bool {
	switch provider {
	case "google", "github", "apple", "x":
		return true
	default:
		return false
	}
}

func deriveEnvSessionSecret(envSecret string) ([32]byte, bool, error) {
	trimmed := strings.TrimSpace(envSecret)
	if trimmed == "" {
		return [32]byte{}, false, nil
	}
	if len(trimmed) < 32 {
		return [32]byte{}, false, errors.New("NARO_SESSION_SECRET must be at least 32 characters")
	}
	return sha256.Sum256([]byte(trimmed)), true, nil
}

// FindOrCreateUserByIdentity maps (provider, verifiedSubject) to an internal user ID.
// It never merges identities across providers, even if external emails happen to match.
func (s *memRelayStore) FindOrCreateUserByIdentity(provider, subject string) (string, bool, error) {
	if !validProviderName(provider) {
		return "", false, errInvalidProvider
	}
	subject = strings.TrimSpace(subject)
	if subject == "" || len(subject) > 256 {
		return "", false, errors.New("invalid provider subject")
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	now := time.Now().Unix()
	key := identityKey(provider, subject)
	if existing, ok := s.identities[key]; ok {
		if _, userExists := s.users[existing.UserID]; userExists {
			existing.LastLoginAt = now
			s.identities[key] = existing
			return existing.UserID, false, nil
		}
	}

	userID, err := randomHex(16)
	if err != nil {
		return "", false, err
	}
	s.users[userID] = UserRecord{
		ID:        userID,
		CreatedAt: now,
	}
	s.identities[key] = IdentityRecord{
		Provider:    provider,
		Subject:     subject,
		UserID:      userID,
		CreatedAt:   now,
		LastLoginAt: now,
	}
	return userID, true, nil
}

// LinkIdentity verifies the initiating session in the same critical section as the write.
func (s *memRelayStore) LinkIdentity(sessionHash, provider, subject string) (string, error) {
	subject = strings.TrimSpace(subject)
	if !validProviderName(provider) || subject == "" || len(subject) > 256 {
		return "", errInvalidProvider
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	now := time.Now().Unix()
	sess, ok := s.sessions[sessionHash]
	if !ok || sess.ExpiresAt <= now {
		return "", errLinkSession
	}
	key := identityKey(provider, subject)
	if existing, ok := s.identities[key]; ok {
		if existing.UserID != sess.UserID {
			return "", errIdentityInUse
		}
		return sess.UserID, nil
	}
	for _, existing := range s.identities {
		if existing.UserID == sess.UserID && existing.Provider == provider {
			return "", errProviderInUse
		}
	}
	s.identities[key] = IdentityRecord{Provider: provider, Subject: subject, UserID: sess.UserID, CreatedAt: now, LastLoginAt: now}
	return sess.UserID, nil
}

func (s *memRelayStore) CreateSession(userID, provider string) (string, UserSessionRecord, error) {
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

	s.mu.Lock()
	defer s.mu.Unlock()
	if _, ok := s.users[userID]; !ok {
		return "", UserSessionRecord{}, errors.New("user does not exist")
	}
	for k, existing := range s.sessions {
		if existing.ExpiresAt <= now {
			delete(s.sessions, k)
		}
	}
	s.sessions[sess.TokenHash] = sess
	return rawToken, sess, nil
}

func (s *memRelayStore) LookupSession(rawToken string) (UserSessionRecord, bool) {
	if len(rawToken) < 32 || len(rawToken) > 256 {
		return UserSessionRecord{}, false
	}
	hash := sha256Hex(rawToken)
	now := time.Now().Unix()

	s.mu.RLock()
	sess, ok := s.sessions[hash]
	if ok {
		_, userExists := s.users[sess.UserID]
		if !userExists || sess.ExpiresAt <= now {
			ok = false
		}
	}
	s.mu.RUnlock()
	if !ok {
		return UserSessionRecord{}, false
	}
	if now-sess.LastUsedAt >= 300 {
		s.mu.Lock()
		if current, exists := s.sessions[hash]; exists && current.ExpiresAt > now {
			current.LastUsedAt = now
			s.sessions[hash] = current
		}
		s.mu.Unlock()
	}
	return sess, true
}

func (s *memRelayStore) DeleteSession(rawToken string) {
	if rawToken == "" {
		return
	}
	hash := sha256Hex(rawToken)
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.sessions, hash)
}

func (s *memRelayStore) GetAccount(userID, currentProvider string) (AccountSummary, bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	user, ok := s.users[userID]
	if !ok {
		return AccountSummary{}, false
	}
	providerSet := make(map[string]struct{})
	for _, ident := range s.identities {
		if ident.UserID == userID {
			providerSet[ident.Provider] = struct{}{}
		}
	}
	providers := make([]string, 0, len(providerSet))
	for p := range providerSet {
		providers = append(providers, p)
	}
	sort.Strings(providers)
	return AccountSummary{
		UserID:    user.ID,
		Provider:  currentProvider,
		Providers: providers,
		CreatedAt: user.CreatedAt,
	}, true
}

func (s *memRelayStore) RegisterDevice(userID, deviceID, name string) (string, DeviceRecord, error) {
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

	s.mu.Lock()
	defer s.mu.Unlock()
	if _, ok := s.users[userID]; !ok {
		return "", DeviceRecord{}, errors.New("user not found")
	}
	if existing, exists := s.devices[deviceID]; exists && existing.RevokedAt == 0 && existing.UserID != userID {
		return "", DeviceRecord{}, errDeviceOwnedByOther
	}
	createdAt := now
	if existing, exists := s.devices[deviceID]; exists && existing.UserID == userID && existing.CreatedAt > 0 {
		createdAt = existing.CreatedAt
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
	s.devices[deviceID] = rec
	return rawToken, rec, nil
}

func (s *memRelayStore) AuthenticateDeviceWS(deviceID, rawRelayToken string) (DeviceRecord, bool) {
	if !validDeviceID(deviceID) || len(rawRelayToken) < 32 || len(rawRelayToken) > 512 {
		return DeviceRecord{}, false
	}
	presentedHash := sha256Hex(rawRelayToken)

	s.mu.RLock()
	rec, ok := s.devices[deviceID]
	if ok {
		_, userExists := s.users[rec.UserID]
		if !userExists || rec.RevokedAt != 0 || rec.RelayTokenHash == "" {
			ok = false
		} else if subtle.ConstantTimeCompare([]byte(presentedHash), []byte(rec.RelayTokenHash)) != 1 {
			ok = false
		}
	}
	s.mu.RUnlock()
	return rec, ok
}

func (s *memRelayStore) TouchDevice(deviceID, name string) {
	now := time.Now().Unix()
	name = sanitizeLabel(name, 80)

	s.mu.Lock()
	defer s.mu.Unlock()
	rec, ok := s.devices[deviceID]
	if !ok || rec.RevokedAt != 0 {
		return
	}
	changed := false
	if name != "" && name != rec.Name {
		rec.Name = name
		changed = true
	}
	if now-rec.LastSeenAt >= 60 {
		rec.LastSeenAt = now
		changed = true
	}
	if changed {
		s.devices[deviceID] = rec
	}
}

func (s *memRelayStore) GetDevice(deviceID string) (DeviceRecord, bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rec, ok := s.devices[deviceID]
	if !ok || rec.RevokedAt != 0 {
		return DeviceRecord{}, false
	}
	return rec, true
}

func (s *memRelayStore) ListUserDevices(userID string) []DeviceRecord {
	s.mu.RLock()
	defer s.mu.RUnlock()
	out := make([]DeviceRecord, 0)
	for _, rec := range s.devices {
		if rec.UserID == userID && rec.RevokedAt == 0 {
			out = append(out, rec)
		}
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].LastSeenAt != out[j].LastSeenAt {
			return out[i].LastSeenAt > out[j].LastSeenAt
		}
		return out[i].DeviceID < out[j].DeviceID
	})
	return out
}

func (s *memRelayStore) RevokeDevice(userID, deviceID string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rec, ok := s.devices[deviceID]
	if !ok || rec.UserID != userID || rec.RevokedAt != 0 {
		return false, nil
	}
	rec.RevokedAt = time.Now().Unix()
	rec.RelayTokenHash = ""
	s.devices[deviceID] = rec
	for hash, route := range s.shares {
		if route.DeviceID == deviceID && route.OwnerID == userID {
			delete(s.shares, hash)
		}
	}
	return true, nil
}

func (s *memRelayStore) DeleteAccount(userID string) ([]string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, ok := s.users[userID]; !ok {
		return nil, nil
	}
	delete(s.users, userID)
	for k, ident := range s.identities {
		if ident.UserID == userID {
			delete(s.identities, k)
		}
	}
	for k, sess := range s.sessions {
		if sess.UserID == userID {
			delete(s.sessions, k)
		}
	}
	for hash, route := range s.shares {
		if route.OwnerID == userID {
			delete(s.shares, hash)
		}
	}
	var deviceIDs []string
	for id, dev := range s.devices {
		if dev.UserID == userID {
			deviceIDs = append(deviceIDs, id)
			delete(s.devices, id)
		}
	}
	return deviceIDs, nil
}

func (s *memRelayStore) LoadOrCreateSessionSecret(envSecret string) ([32]byte, error) {
	if derived, ok, err := deriveEnvSessionSecret(envSecret); err != nil || ok {
		return derived, err
	}
	var ephemeral [32]byte
	if _, err := rand.Read(ephemeral[:]); err != nil {
		return [32]byte{}, err
	}
	return ephemeral, nil
}

func (s *memRelayStore) Close() {}

func sanitizeLabel(value string, maxRunes int) string {
	trimmed := strings.TrimSpace(value)
	var b strings.Builder
	count := 0
	for _, r := range trimmed {
		if r < 0x20 || r == 0x7f {
			continue
		}
		b.WriteRune(r)
		count++
		if count >= maxRunes {
			break
		}
	}
	return strings.TrimSpace(b.String())
}
