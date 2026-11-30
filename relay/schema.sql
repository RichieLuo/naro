-- Minimal schema for Naro Go relay.
-- Deliberately omits email, display name, and avatar from user/identity tables.
-- Session prompts, replies, attachments, and file previews are never stored here.

CREATE TABLE IF NOT EXISTS naro_users (
    id         TEXT PRIMARY KEY,
    created_at BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS naro_identities (
    provider      TEXT NOT NULL CHECK (provider IN ('google', 'github', 'apple', 'x')),
    subject       TEXT NOT NULL,
    user_id       TEXT NOT NULL REFERENCES naro_users(id) ON DELETE CASCADE,
    created_at    BIGINT NOT NULL,
    last_login_at BIGINT NOT NULL,
    PRIMARY KEY (provider, subject)
);

CREATE INDEX IF NOT EXISTS idx_naro_identities_user_id ON naro_identities(user_id);

CREATE TABLE IF NOT EXISTS naro_sessions (
    token_hash   TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES naro_users(id) ON DELETE CASCADE,
    provider     TEXT NOT NULL,
    created_at   BIGINT NOT NULL,
    expires_at   BIGINT NOT NULL,
    last_used_at BIGINT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_naro_sessions_user_id ON naro_sessions(user_id);
CREATE INDEX IF NOT EXISTS idx_naro_sessions_expires_at ON naro_sessions(expires_at);

CREATE TABLE IF NOT EXISTS naro_devices (
    device_id        TEXT PRIMARY KEY,
    user_id          TEXT NOT NULL REFERENCES naro_users(id) ON DELETE CASCADE,
    name             TEXT NOT NULL,
    relay_token_hash TEXT NOT NULL,
    created_at       BIGINT NOT NULL,
    last_seen_at     BIGINT NOT NULL,
    revoked_at       BIGINT NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_naro_devices_user_id ON naro_devices(user_id);

CREATE TABLE IF NOT EXISTS naro_meta (
    key   TEXT PRIMARY KEY,
    value BYTEA NOT NULL
);
