package main

import (
	"crypto"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"math/big"
	"net/http"
	"strings"
	"sync"
	"time"
)

type jwkKey struct {
	Kty string `json:"kty"`
	Kid string `json:"kid"`
	Use string `json:"use"`
	Alg string `json:"alg"`
	// RSA fields
	N string `json:"n"`
	E string `json:"e"`
	// EC fields
	Crv string `json:"crv"`
	X   string `json:"x"`
	Y   string `json:"y"`
}

type jwkSet struct {
	Keys []jwkKey `json:"keys"`
}

type cachedJWKS struct {
	keys      map[string]crypto.PublicKey
	fetchedAt time.Time
}

type jwksCache struct {
	mu      sync.Mutex
	entries map[string]cachedJWKS
}

func newJWKSCache() *jwksCache {
	return &jwksCache{entries: make(map[string]cachedJWKS)}
}

func (c *jwksCache) getKey(client *http.Client, jwksURL, kid string) (crypto.PublicKey, error) {
	c.mu.Lock()
	entry, ok := c.entries[jwksURL]
	if ok && time.Since(entry.fetchedAt) < 15*time.Minute {
		if pub, found := entry.keys[kid]; found {
			c.mu.Unlock()
			return pub, nil
		}
	}
	c.mu.Unlock()

	keys, err := fetchJWKS(client, jwksURL)
	if err != nil {
		return nil, err
	}
	c.mu.Lock()
	c.entries[jwksURL] = cachedJWKS{keys: keys, fetchedAt: time.Now()}
	c.mu.Unlock()

	pub, found := keys[kid]
	if !found {
		return nil, fmt.Errorf("jwks key %q not found", kid)
	}
	return pub, nil
}

func fetchJWKS(client *http.Client, jwksURL string) (map[string]crypto.PublicKey, error) {
	req, err := http.NewRequest(http.MethodGet, jwksURL, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Accept", "application/json")
	resp, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("jwks http status %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, 512<<10))
	if err != nil {
		return nil, err
	}
	var set jwkSet
	if err := json.Unmarshal(body, &set); err != nil {
		return nil, err
	}
	out := make(map[string]crypto.PublicKey, len(set.Keys))
	for _, k := range set.Keys {
		if k.Kid == "" {
			continue
		}
		pub, err := parseJWK(k)
		if err == nil && pub != nil {
			out[k.Kid] = pub
		}
	}
	return out, nil
}

func parseJWK(k jwkKey) (crypto.PublicKey, error) {
	switch k.Kty {
	case "RSA":
		nBytes, err := base64.RawURLEncoding.DecodeString(k.N)
		if err != nil || len(nBytes) == 0 {
			return nil, errors.New("invalid rsa n")
		}
		eBytes, err := base64.RawURLEncoding.DecodeString(k.E)
		if err != nil || len(eBytes) == 0 || len(eBytes) > 8 {
			return nil, errors.New("invalid rsa e")
		}
		var e int
		for _, b := range eBytes {
			e = (e << 8) | int(b)
		}
		if e < 3 {
			return nil, errors.New("invalid rsa exponent")
		}
		return &rsa.PublicKey{
			N: new(big.Int).SetBytes(nBytes),
			E: e,
		}, nil
	case "EC":
		if k.Crv != "P-256" {
			return nil, fmt.Errorf("unsupported curve %q", k.Crv)
		}
		xBytes, err := base64.RawURLEncoding.DecodeString(k.X)
		if err != nil || len(xBytes) == 0 {
			return nil, errors.New("invalid ec x")
		}
		yBytes, err := base64.RawURLEncoding.DecodeString(k.Y)
		if err != nil || len(yBytes) == 0 {
			return nil, errors.New("invalid ec y")
		}
		x := new(big.Int).SetBytes(xBytes)
		y := new(big.Int).SetBytes(yBytes)
		if !elliptic.P256().IsOnCurve(x, y) {
			return nil, errors.New("ec point not on P-256")
		}
		return &ecdsa.PublicKey{Curve: elliptic.P256(), X: x, Y: y}, nil
	default:
		return nil, fmt.Errorf("unsupported kty %q", k.Kty)
	}
}

type jwtHeader struct {
	Alg string `json:"alg"`
	Kid string `json:"kid"`
	Typ string `json:"typ"`
}

type idTokenClaims struct {
	Iss   string          `json:"iss"`
	Sub   string          `json:"sub"`
	Aud   json.RawMessage `json:"aud"`
	Exp   int64           `json:"exp"`
	Iat   int64           `json:"iat"`
	Nbf   int64           `json:"nbf"`
	Nonce string          `json:"nonce"`
}

func (c *jwksCache) verifyIDToken(
	client *http.Client,
	token string,
	jwksURL string,
	expectedIssuers []string,
	expectedAudiences []string,
	expectedNonce string,
) (string, error) {
	parts := strings.Split(token, ".")
	if len(parts) != 3 {
		return "", errors.New("malformed jwt")
	}
	hdrBytes, err := base64.RawURLEncoding.DecodeString(parts[0])
	if err != nil {
		return "", errors.New("invalid jwt header encoding")
	}
	var hdr jwtHeader
	if err := json.Unmarshal(hdrBytes, &hdr); err != nil {
		return "", errors.New("invalid jwt header json")
	}
	if hdr.Alg != "RS256" && hdr.Alg != "ES256" {
		return "", fmt.Errorf("unsupported jwt alg %q", hdr.Alg)
	}
	if hdr.Kid == "" {
		return "", errors.New("missing jwt kid")
	}
	payloadBytes, err := base64.RawURLEncoding.DecodeString(parts[1])
	if err != nil {
		return "", errors.New("invalid jwt payload encoding")
	}
	sigBytes, err := base64.RawURLEncoding.DecodeString(parts[2])
	if err != nil {
		return "", errors.New("invalid jwt signature encoding")
	}

	pub, err := c.getKey(client, jwksURL, hdr.Kid)
	if err != nil {
		return "", err
	}
	signingInput := parts[0] + "." + parts[1]
	digest := sha256.Sum256([]byte(signingInput))

	switch hdr.Alg {
	case "RS256":
		rsaPub, ok := pub.(*rsa.PublicKey)
		if !ok {
			return "", errors.New("jwt key type mismatch for RS256")
		}
		if err := rsa.VerifyPKCS1v15(rsaPub, crypto.SHA256, digest[:], sigBytes); err != nil {
			return "", errors.New("invalid RS256 signature")
		}
	case "ES256":
		ecPub, ok := pub.(*ecdsa.PublicKey)
		if !ok || ecPub.Curve != elliptic.P256() {
			return "", errors.New("jwt key type mismatch for ES256")
		}
		if len(sigBytes) != 64 {
			return "", errors.New("invalid ES256 signature length")
		}
		r := new(big.Int).SetBytes(sigBytes[:32])
		s := new(big.Int).SetBytes(sigBytes[32:])
		if !ecdsa.Verify(ecPub, digest[:], r, s) {
			return "", errors.New("invalid ES256 signature")
		}
	}

	var claims idTokenClaims
	if err := json.Unmarshal(payloadBytes, &claims); err != nil {
		return "", errors.New("invalid jwt claims json")
	}
	now := time.Now().Unix()
	const skew = 60
	if claims.Exp <= 0 || now > claims.Exp+skew {
		return "", errors.New("id_token expired")
	}
	if claims.Nbf > 0 && now+skew < claims.Nbf {
		return "", errors.New("id_token not yet valid")
	}
	if claims.Iat > 0 && claims.Iat > now+300 {
		return "", errors.New("id_token issued in future")
	}
	if !stringInSlice(claims.Iss, expectedIssuers) {
		return "", fmt.Errorf("unexpected issuer %q", claims.Iss)
	}
	if !audienceMatches(claims.Aud, expectedAudiences) {
		return "", errors.New("id_token audience mismatch")
	}
	if expectedNonce != "" {
		hashed := sha256.Sum256([]byte(expectedNonce))
		hashedHex := hex.EncodeToString(hashed[:])
		if claims.Nonce != expectedNonce && !strings.EqualFold(claims.Nonce, hashedHex) {
			return "", errors.New("id_token nonce mismatch")
		}
	}
	sub := strings.TrimSpace(claims.Sub)
	if sub == "" {
		return "", errors.New("id_token missing subject")
	}
	return sub, nil
}

func stringInSlice(target string, allowed []string) bool {
	for _, item := range allowed {
		if target == item {
			return true
		}
	}
	return false
}

func audienceMatches(raw json.RawMessage, allowed []string) bool {
	if len(raw) == 0 || len(allowed) == 0 {
		return false
	}
	var single string
	if err := json.Unmarshal(raw, &single); err == nil {
		return stringInSlice(single, allowed)
	}
	var list []string
	if err := json.Unmarshal(raw, &list); err == nil {
		for _, aud := range list {
			if stringInSlice(aud, allowed) {
				return true
			}
		}
	}
	return false
}

func signAppleClientSecret(teamID, clientID, keyID, privateKeyPEM string) (string, error) {
	block, _ := pem.Decode([]byte(strings.ReplaceAll(privateKeyPEM, `\n`, "\n")))
	if block == nil {
		return "", errors.New("invalid Apple private key PEM")
	}
	parsed, err := x509.ParsePKCS8PrivateKey(block.Bytes)
	if err != nil {
		ecKey, ecErr := x509.ParseECPrivateKey(block.Bytes)
		if ecErr != nil {
			return "", fmt.Errorf("parse Apple private key: %w", err)
		}
		parsed = ecKey
	}
	ecKey, ok := parsed.(*ecdsa.PrivateKey)
	if !ok || ecKey.Curve != elliptic.P256() {
		return "", errors.New("Apple private key must be P-256 ECDSA")
	}
	headerJSON, _ := json.Marshal(map[string]string{
		"alg": "ES256",
		"kid": keyID,
		"typ": "JWT",
	})
	now := time.Now().Unix()
	payloadJSON, _ := json.Marshal(map[string]any{
		"iss": teamID,
		"iat": now,
		"exp": now + 300,
		"aud": "https://appleid.apple.com",
		"sub": clientID,
	})
	signingInput := base64.RawURLEncoding.EncodeToString(headerJSON) + "." +
		base64.RawURLEncoding.EncodeToString(payloadJSON)
	digest := sha256.Sum256([]byte(signingInput))
	r, s, err := ecdsa.Sign(rand.Reader, ecKey, digest[:])
	if err != nil {
		return "", err
	}
	sig := make([]byte, 64)
	rBytes := r.Bytes()
	sBytes := s.Bytes()
	copy(sig[32-len(rBytes):32], rBytes)
	copy(sig[64-len(sBytes):64], sBytes)
	return signingInput + "." + base64.RawURLEncoding.EncodeToString(sig), nil
}
