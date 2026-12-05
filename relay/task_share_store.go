package main

import (
	"context"
	"errors"

	"github.com/jackc/pgx/v5"
)

func (s *memRelayStore) RegisterTaskShare(hash string, route TaskShareRoute) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	dev, ok := s.devices[route.DeviceID]
	if !ok || dev.UserID != route.OwnerID || dev.RevokedAt != 0 {
		return false, nil
	}
	if existing, ok := s.shares[hash]; ok {
		return existing == route, nil
	}
	s.shares[hash] = route
	return true, nil
}

func (s *memRelayStore) LookupTaskShare(hash string) (TaskShareRoute, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	route, ok := s.shares[hash]
	dev, active := s.devices[route.DeviceID]
	return route, ok && active && dev.UserID == route.OwnerID && dev.RevokedAt == 0, nil
}

func (s *memRelayStore) RemoveTaskShare(hash string, route TaskShareRoute) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.shares[hash] == route {
		delete(s.shares, hash)
	}
	return nil
}

func (s *pgRelayStore) RegisterTaskShare(hash string, route TaskShareRoute) (bool, error) {
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()
	result, err := s.pool.Exec(ctx, `
		INSERT INTO naro_task_share_routes (code_hash, device_id, owner_id)
		SELECT $1, device_id, user_id FROM naro_devices WHERE device_id=$2 AND user_id=$3 AND revoked_at=0 FOR SHARE
		ON CONFLICT (code_hash) DO UPDATE SET code_hash=EXCLUDED.code_hash
		WHERE naro_task_share_routes.device_id=EXCLUDED.device_id AND naro_task_share_routes.owner_id=EXCLUDED.owner_id`,
		hash, route.DeviceID, route.OwnerID)
	return err == nil && result.RowsAffected() != 0, err
}

func (s *pgRelayStore) LookupTaskShare(hash string) (TaskShareRoute, bool, error) {
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()
	var route TaskShareRoute
	err := s.pool.QueryRow(ctx, `
		SELECT s.device_id, s.owner_id FROM naro_task_share_routes s
		JOIN naro_devices d ON d.device_id=s.device_id AND d.user_id=s.owner_id
		WHERE s.code_hash=$1 AND d.revoked_at=0`, hash).Scan(&route.DeviceID, &route.OwnerID)
	if errors.Is(err, pgx.ErrNoRows) {
		return TaskShareRoute{}, false, nil
	}
	return route, err == nil, err
}

func (s *pgRelayStore) RemoveTaskShare(hash string, route TaskShareRoute) error {
	ctx, cancel := context.WithTimeout(context.Background(), pgQueryTimeout)
	defer cancel()
	_, err := s.pool.Exec(ctx, `DELETE FROM naro_task_share_routes WHERE code_hash=$1 AND device_id=$2 AND owner_id=$3`,
		hash, route.DeviceID, route.OwnerID)
	return err
}
