import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {
  createHash,
  createHmac,
  createSign,
  generateKeyPairSync,
  randomBytes,
  sign as cryptoSign,
} from "node:crypto";
import {mkdir, mkdtemp, readFile, rm, writeFile} from "node:fs/promises";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import {fileURLToPath} from "node:url";

const testDir = path.dirname(fileURLToPath(import.meta.url));
const project = path.resolve(testDir, "..");
const win = process.platform === "win32";
const exe = path.resolve(
  process.argv[2] ??
    path.join(project, "desktop", ...(win ? ["dist", "Naro.exe"] : ["target", "debug", "narolink"])),
);
const relayBin = path.resolve(
  process.argv[3] ?? path.join(project, "relay", "dist", win ? "naro-relay.exe" : "naro-relay"),
);
const cli = path.join(testDir, "mock-cli.mjs");

const root = await mkdtemp(path.join(os.tmpdir(), "naro-security-e2e-"));
const children = [];
let startError = null;
const servers = [];

function b64u(buf) {
  return Buffer.from(buf).toString("base64url");
}

async function reservePort() {
  const srv = net.createServer();
  await new Promise(resolve => srv.listen(0, "127.0.0.1", resolve));
  const port = srv.address().port;
  await new Promise(resolve => srv.close(resolve));
  return port;
}

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

async function waitFor(fn, valid, label, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  let lastErr;
  while (Date.now() < deadline) {
    if (startError) throw startError;
    try {
      const value = await fn();
      if (valid(value)) return value;
    } catch (err) {
      lastErr = err;
    }
    await sleep(60);
  }
  throw new Error(`Timed out waiting for ${label}${lastErr ? `: ${lastErr}` : ""}`);
}

function launch(program, args, env) {
  const child = spawn(program, args, {
    windowsHide: true,
    stdio: ["ignore", "ignore", "pipe"],
    env: {...process.env, ...env},
  });
  child.on("error", err => {
    startError = err;
  });
  child.stderr.on("data", chunk => {
    // Keep stderr visible only on failure debugging if needed.
    if (process.env.DEBUG_E2E) process.stderr.write(chunk);
  });
  children.push(child);
  return child;
}

async function stopChild(child) {
  if (!child || child.exitCode !== null) return;
  child.kill("SIGTERM");
  const deadline = Date.now() + 3000;
  while (child.exitCode === null && Date.now() < deadline) await sleep(50);
  if (child.exitCode === null) child.kill("SIGKILL");
}

// =========================================================================
// Mock 4-Provider OAuth/OIDC Identity Server (Google, GitHub, Apple, X)
// =========================================================================
function startMockIdP() {
  const rsa = generateKeyPairSync("rsa", {modulusLength: 2048});
  const ec = generateKeyPairSync("ec", {namedCurve: "P-256"});
  const rsaJwk = {...rsa.publicKey.export({format: "jwk"}), kid: "google-k1", alg: "RS256", use: "sig"};
  const ecJwk = {...ec.publicKey.export({format: "jwk"}), kid: "apple-k1", alg: "ES256", use: "sig"};

  let hitCount = 0;
  // Next login profile controlled by the test harness
  let nextProfile = {
    sub: "default-sub",
    githubId: 10001,
    xId: "90001",
    email: "shared@example.com",
    name: "Should Never Be Stored",
    avatar: "https://example.invalid/avatar.png",
  };
  const issuedCodes = new Map();
  const accessTokens = new Map();

  function signJwt(alg, key, kid, payload) {
    const header = b64u(JSON.stringify({alg, typ: "JWT", kid}));
    const body = b64u(JSON.stringify(payload));
    const signingInput = `${header}.${body}`;
    let sig;
    if (alg === "RS256") {
      const s = createSign("RSA-SHA256");
      s.update(signingInput);
      sig = s.sign(key);
    } else {
      const s = createSign("SHA256");
      s.update(signingInput);
      sig = s.sign({key, dsaEncoding: "ieee-p1363"});
    }
    return `${signingInput}.${b64u(sig)}`;
  }

  function readBody(req) {
    return new Promise((resolve, reject) => {
      const chunks = [];
      req.on("data", c => chunks.push(c));
      req.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
      req.on("error", reject);
    });
  }

  const server = http.createServer(async (req, res) => {
    hitCount += 1;
    const u = new URL(req.url, "http://127.0.0.1");
    const json = (status, obj) => {
      res.writeHead(status, {"Content-Type": "application/json"});
      res.end(JSON.stringify(obj));
    };

    if (u.pathname === "/google/jwks") return json(200, {keys: [rsaJwk]});
    if (u.pathname === "/apple/jwks") return json(200, {keys: [ecJwk]});

    if (u.pathname === "/google/token" || u.pathname === "/apple/token") {
      const raw = await readBody(req);
      const form = new URLSearchParams(raw);
      const code = form.get("code");
      const entry = issuedCodes.get(code);
      if (!entry) return json(400, {error: "invalid_grant"});
      issuedCodes.delete(code);
      const now = Math.floor(Date.now() / 1000);
      if (u.pathname === "/google/token") {
        const idToken = signJwt("RS256", rsa.privateKey, "google-k1", {
          iss: "https://accounts.google.com",
          aud: "google-cid",
          sub: entry.profile.sub,
          nonce: entry.nonce,
          email: entry.profile.email,
          name: entry.profile.name,
          picture: entry.profile.avatar,
          iat: now,
          exp: now + 300,
        });
        return json(200, {access_token: "g-tok", id_token: idToken, token_type: "Bearer"});
      } else {
        const hashedNonce = createHash("sha256").update(entry.nonce).digest("hex");
        const idToken = signJwt("ES256", ec.privateKey, "apple-k1", {
          iss: "https://appleid.apple.com",
          aud: "apple-cid",
          sub: entry.profile.sub,
          nonce: hashedNonce,
          email: entry.profile.email,
          iat: now,
          exp: now + 300,
        });
        return json(200, {access_token: "a-tok", id_token: idToken, token_type: "Bearer"});
      }
    }

    if (u.pathname === "/github/token") {
      const raw = await readBody(req);
      const form = new URLSearchParams(raw);
      const code = form.get("code");
      const entry = issuedCodes.get(code);
      if (!entry) return json(400, {error: "bad_verification_code"});
      issuedCodes.delete(code);
      const tok = "gh-" + randomBytes(12).toString("hex");
      accessTokens.set(tok, entry.profile);
      return json(200, {access_token: tok, token_type: "bearer"});
    }
    if (u.pathname === "/github/user") {
      const tok = (req.headers.authorization || "").replace(/^Bearer\s+/i, "");
      const prof = accessTokens.get(tok);
      if (!prof) return json(401, {message: "Bad credentials"});
      return json(200, {
        id: prof.githubId,
        login: "gh-user-" + prof.githubId,
        email: prof.email,
        name: prof.name,
        avatar_url: prof.avatar,
      });
    }

    if (u.pathname === "/x/token") {
      const raw = await readBody(req);
      const form = new URLSearchParams(raw);
      const code = form.get("code");
      const entry = issuedCodes.get(code);
      if (!entry) return json(400, {error: "invalid_grant"});
      issuedCodes.delete(code);
      const tok = "x-" + randomBytes(12).toString("hex");
      accessTokens.set(tok, entry.profile);
      return json(200, {access_token: tok, token_type: "bearer"});
    }
    if (u.pathname === "/x/users/me") {
      const tok = (req.headers.authorization || "").replace(/^Bearer\s+/i, "");
      const prof = accessTokens.get(tok);
      if (!prof) return json(401, {detail: "Unauthorized"});
      return json(200, {data: {id: prof.xId, username: "xuser", name: prof.name}});
    }

    res.writeHead(404);
    res.end("not found");
  });

  servers.push(server);
  return new Promise(resolve => {
    server.listen(0, "127.0.0.1", () => {
      const port = server.address().port;
      resolve({
        base: `http://127.0.0.1:${port}`,
        getHits: () => hitCount,
        setProfile: p => {
          nextProfile = {...nextProfile, ...p};
        },
        issueCode: ({nonce}) => {
          const code = "code-" + randomBytes(12).toString("hex");
          issuedCodes.set(code, {nonce: nonce || "", profile: {...nextProfile}});
          return code;
        },
      });
    });
  });
}

// Helper: parse Set-Cookie headers into a simple Cookie header jar
function makeJar() {
  const cookies = new Map();
  return {
    capture(res) {
      const setCookies = res.headers.getSetCookie ? res.headers.getSetCookie() : [];
      for (const sc of setCookies) {
        const pair = sc.split(";")[0];
        const idx = pair.indexOf("=");
        if (idx > 0) {
          const k = pair.slice(0, idx).trim();
          const v = pair.slice(idx + 1).trim();
          if (v === "" || /Max-Age=0/i.test(sc)) cookies.delete(k);
          else cookies.set(k, v);
        }
      }
    },
    header() {
      return [...cookies.entries()].map(([k, v]) => `${k}=${v}`).join("; ");
    },
    get(name) {
      return cookies.get(name);
    },
    set(name, val) {
      cookies.set(name, val);
    },
  };
}

// Helper: perform full web OAuth flow for any of the 4 providers against real relay + mock IdP
async function webOAuthLogin(relayOrigin, idp, provider, profile) {
  idp.setProfile(profile);
  const jar = makeJar();
  const start = await fetch(`${relayOrigin}/api/auth/login/${provider}`, {redirect: "manual"});
  assert.equal(start.status, 302, `${provider} start should redirect`);
  jar.capture(start);
  const loc = new URL(start.headers.get("location"));
  const state = loc.searchParams.get("state");
  const nonce = loc.searchParams.get("nonce") || "";
  assert.ok(state, `${provider} auth redirect should carry state`);
  const code = idp.issueCode({nonce});

  let cb;
  if (provider === "apple") {
    const body = new URLSearchParams({code, state});
    cb = await fetch(`${relayOrigin}/api/auth/callback/apple`, {
      method: "POST",
      headers: {"Content-Type": "application/x-www-form-urlencoded", Cookie: jar.header()},
      body: body.toString(),
      redirect: "manual",
    });
  } else {
    cb = await fetch(
      `${relayOrigin}/api/auth/callback/${provider}?code=${encodeURIComponent(code)}&state=${encodeURIComponent(state)}`,
      {headers: {Cookie: jar.header()}, redirect: "manual"},
    );
  }
  assert.equal(cb.status, 302, `${provider} callback should redirect on success`);
  jar.capture(cb);
  assert.ok(jar.get("naro_session"), `${provider} login must issue naro_session cookie`);

  // Verify duplicate callback replay is rejected (4xx or redirect with auth_error and no new session)!
  let replay;
  if (provider === "apple") {
    replay = await fetch(`${relayOrigin}/api/auth/callback/apple`, {
      method: "POST",
      headers: {"Content-Type": "application/x-www-form-urlencoded", Cookie: jar.header()},
      body: new URLSearchParams({code, state}).toString(),
      redirect: "manual",
    });
  } else {
    replay = await fetch(
      `${relayOrigin}/api/auth/callback/${provider}?code=${encodeURIComponent(code)}&state=${encodeURIComponent(state)}`,
      {headers: {Cookie: jar.header()}, redirect: "manual"},
    );
  }
  const replayJar = makeJar();
  replayJar.capture(replay);
  assert.ok(
    replay.status >= 400 || (replay.status === 302 && (replay.headers.get("location") || "").includes("auth_error")),
    `${provider} duplicate callback must be rejected (got ${replay.status} ${replay.headers.get("location")})`,
  );
  assert.equal(replayJar.get("naro_session"), undefined, `${provider} duplicate callback must not issue session`);

  const acctRes = await fetch(`${relayOrigin}/api/account`, {headers: {Cookie: jar.header()}});
  assert.equal(acctRes.status, 200);
  const acct = await acctRes.json();
  return {jar, account: acct};
}

// Helper: test denied/cancelled/error OAuth callback for a provider
async function verifyOAuthErrorCases(relayOrigin, provider) {
  const jar = makeJar();
  const start = await fetch(`${relayOrigin}/api/auth/login/${provider}`, {redirect: "manual"});
  assert.equal(start.status, 302);
  jar.capture(start);
  const loc = new URL(start.headers.get("location"));
  const state = loc.searchParams.get("state");

  const denied = await fetch(
    `${relayOrigin}/api/auth/callback/${provider}?error=access_denied&state=${encodeURIComponent(state)}`,
    {headers: {Cookie: jar.header()}, redirect: "manual"},
  );
  assert.ok(denied.status >= 400 || (denied.status === 302 && denied.headers.get("location").includes("auth_error")),
    `${provider} denied callback should fail without session`);
  jar.capture(denied);
  assert.equal(jar.get("naro_session"), undefined, `${provider} denied must not create session`);

  // Missing code / bad state (cancelled or forged)
  const bad = await fetch(
    `${relayOrigin}/api/auth/callback/${provider}?code=fake&state=forged-state`,
    {redirect: "manual"},
  );
  const badJar = makeJar();
  badJar.capture(bad);
  assert.ok(
    bad.status >= 400 || (bad.status === 302 && (bad.headers.get("location") || "").includes("auth_error")),
    `${provider} forged state must fail (got ${bad.status} ${bad.headers.get("location")})`,
  );
  assert.equal(badJar.get("naro_session"), undefined, `${provider} forged state must not issue session`);
}

// Helper: generate Ed25519 client identity + PoP signatures matching desktop/src/web/auth.rs
function makeClientKeypair() {
  const {publicKey, privateKey} = generateKeyPairSync("ed25519");
  // Raw 32-byte Ed25519 public key (SPKI DER has 12-byte prefix before the 32 raw bytes)
  const spki = publicKey.export({format: "der", type: "spki"});
  const rawPub = spki.subarray(spki.length - 32);
  const publicKeyB64 = b64u(rawPub);
  return {
    alg: "ed25519",
    rawPub,
    publicKeyB64,
    signBytes(buf) {
      const sig = cryptoSign(null, Buffer.from(buf), privateKey);
      return b64u(sig);
    },
    signPairSubmit(deviceId, inviteId, challengeNonce) {
      return this.signBytes(
        Buffer.concat([
          Buffer.from("naro-pair-v2\0", "utf8"),
          Buffer.from(deviceId, "utf8"),
          Buffer.from([0]),
          Buffer.from(inviteId, "utf8"),
          Buffer.from([0]),
          Buffer.from(challengeNonce, "utf8"),
          Buffer.from([0]),
          rawPub,
        ]),
      );
    },
    signPairComplete(requestId, timestamp) {
      return this.signBytes(Buffer.from(`naro-pair-complete-v2\0${requestId}\0${timestamp}`, "utf8"));
    },
    signRenew(deviceId, clientId, challengeNonce) {
      return this.signBytes(Buffer.from(`naro-renew-v2\0${deviceId}\0${clientId}\0${challengeNonce}`, "utf8"));
    },
  };
}

// Helper: local loopback client for desktop management APIs
async function makeLocalAdmin(localOrigin, stateDir) {
  const key = await waitFor(
    () => readFile(path.join(stateDir, "pairing.key")),
    b => b.length === 32,
    "local pairing.key",
  );
  const slot = Math.floor(Date.now() / 300000);
  const code = String(
    createHmac("sha256", key).update("pair:" + slot).digest().readBigUInt64BE() % 100000000n,
  ).padStart(8, "0");

  // Local Host/Origin/Auth sanity checks
  const unauth = await fetch(`${localOrigin}/api/workspace`);
  assert.equal(unauth.status, 401, "local API must require local pairing cookie");
  const badOrigin = await fetch(`${localOrigin}/api/pair`, {
    method: "POST",
    headers: {Origin: "https://evil.invalid", "Content-Type": "application/json"},
    body: JSON.stringify({code}),
  });
  assert.equal(badOrigin.status, 403, "local API must enforce Origin");

  const pairRes = await fetch(`${localOrigin}/api/pair`, {
    method: "POST",
    headers: {Origin: localOrigin, "Content-Type": "application/json"},
    body: JSON.stringify({code}),
  });
  assert.equal(pairRes.status, 200, "local 8-digit pairing must still work on loopback");
  const jar = makeJar();
  jar.capture(pairRes);
  return {
    get: route => fetch(`${localOrigin}${route}`, {headers: {Cookie: jar.header()}}),
    post: (route, body = {}) =>
      fetch(`${localOrigin}${route}`, {
        method: "POST",
        headers: {Origin: localOrigin, "Content-Type": "application/json", Cookie: jar.header()},
        body: JSON.stringify(body),
      }),
  };
}

// Helper: pair a remote client (Phone) to a target desktop via v2 challenge + submit + local approval + complete
async function pairRemoteClient({relayOrigin, deviceScope, userJar, localAdmin, clientName, clientType}) {
  const openRes = await localAdmin.post("/api/local/pairing/open", {});
  assert.equal(openRes.status, 200);
  const opened = await openRes.json();
  assert.ok(opened.invite_id && opened.invite_secret, "invite must contain high-entropy id & secret");

  const keypair = makeClientKeypair();
  const chRes = await fetch(`${relayOrigin}${deviceScope}/api/pair/challenge`, {
    method: "POST",
    headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userJar.header()},
    body: JSON.stringify({
      invite_id: opened.invite_id,
      invite_secret: opened.invite_secret,
      client_name: clientName,
      client_type: clientType,
      public_key_alg: keypair.alg,
      public_key: keypair.publicKeyB64,
    }),
  });
  assert.equal(chRes.status, 200, `pair/challenge failed: ${chRes.status}`);
  const ch = await chRes.json();

  const reqRes = await fetch(`${relayOrigin}${deviceScope}/api/pair/request`, {
    method: "POST",
    headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userJar.header()},
    body: JSON.stringify({
      request_id: ch.request_id,
      invite_id: opened.invite_id,
      invite_secret: opened.invite_secret,
      signature: keypair.signPairSubmit(ch.device_id, opened.invite_id, ch.challenge_nonce),
    }),
  });
  assert.equal(reqRes.status, 200, `pair/request failed: ${reqRes.status}`);
  const reqData = await reqRes.json();
  assert.match(reqData.verification_code, /^\d{3}-\d{3}$/, "verification code must be xxx-xxx");

  async function complete() {
    const ts = Math.floor(Date.now() / 1000);
    return fetch(`${relayOrigin}${deviceScope}/api/pair/complete`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userJar.header()},
      body: JSON.stringify({
        request_id: reqData.request_id,
        timestamp: ts,
        signature: keypair.signPairComplete(reqData.request_id, ts),
      }),
    });
  }
  const pending = await complete();
  assert.equal(pending.status, 200);
  assert.equal((await pending.json()).status, "pending");
  assert.equal(pending.headers.get("set-cookie"), null, "Pending pairing must not issue a cookie");

  const approveRes = await localAdmin.post("/api/local/pairing/approve", {request_id: reqData.request_id});
  assert.equal(approveRes.status, 200);

  const completeRes = await complete();
  assert.equal(completeRes.status, 200, `pair/complete failed: ${completeRes.status}`);
  const clientJar = makeJar();
  clientJar.set("naro_session", userJar.get("naro_session"));
  clientJar.capture(completeRes);
  assert.ok(clientJar.get("naro_device_v2"), "v2 pairing must set naro_device_v2 cookie");
  const completed = await completeRes.json();
  return {clientId: completed.client_id, owned: completed.owned, deviceId: ch.device_id, jar: clientJar, keypair};
}

try {
  const idp = await startMockIdP();
  const [relayPort, pcAPort, pcBPort, offlinePort, legacyPort] = await Promise.all([
    reservePort(),
    reservePort(),
    reservePort(),
    reservePort(),
    reservePort(),
  ]);
  const relayOrigin = `http://127.0.0.1:${relayPort}`;
  const relayDataDir = path.join(root, "relay-data");
  await mkdir(relayDataDir, {recursive: true});

  // =========================================================================
  // 1. Fresh Install, Logged-Out, Unreachable IdP -> Local Workbench Works + 0 IdP Requests
  // =========================================================================
  const offlineDir = path.join(root, "offline-desktop");
  const offlineWs = path.join(root, "offline-ws");
  await Promise.all([mkdir(offlineDir, {recursive: true}), mkdir(offlineWs, {recursive: true})]);
  const offlineChild = launch(exe, ["--web-only"], {
    NAROLINK_PORT: String(offlinePort),
    NAROLINK_STATE_DIR: offlineDir,
    NAROLINK_PUBLIC_URL: "",
    NAROLINK_RELAY_URL: "",
    NAROLINK_RELAY_TOKEN: "",
    NAROLINK_CODEX_CLI: cli,
    NAROLINK_CLAUDE_CLI: cli,
    NAROLINK_AGY_CLI: cli,
    NAROLINK_TEST_WORKSPACE: offlineWs,
  });
  const offlineOrigin = `http://127.0.0.1:${offlinePort}`;
  await waitFor(
    () => fetch(`${offlineOrigin}/api/access`).then(r => r.json()),
    j => j && j.paired === false,
    "offline desktop ready",
  );
  // Check Host protection (421)
  const evilHost = await new Promise((resolve, reject) => {
    const sock = net.connect(offlinePort, "127.0.0.1", () =>
      sock.end("GET / HTTP/1.1\r\nHost: attacker.invalid\r\nConnection: close\r\n\r\n"),
    );
    sock.once("data", chunk => resolve(chunk.toString()));
    sock.once("error", reject);
  });
  assert.match(evilHost, /421/, "local desktop must preserve Host check");
  const offlineAdmin = await makeLocalAdmin(offlineOrigin, offlineDir);
  const offlineRemote = await (await offlineAdmin.get("/api/local/remote/status")).json();
  assert.equal(offlineRemote.connected, false);
  assert.equal(idp.getHits(), 0, "fresh local desktop must make ZERO requests to any IdP");
  await stopChild(offlineChild);
  console.log("PASS [1/7]: Fresh offline local workbench works without login, keeps local protections, 0 IdP requests");

  // =========================================================================
  // 2. Real Go Relay + All 4 OAuth Providers (Normal, Denied, Forged, Duplicate, No Email Merge, Minimal Storage)
  // =========================================================================
  const relayStoreEnv = process.env.NARO_TEST_DATABASE_URL
    ? {NARO_DATABASE_URL: process.env.NARO_TEST_DATABASE_URL}
    : {NARO_ALLOW_MEMORY_STORE: "true"};
  launch(relayBin, [], {
    NARO_PUBLIC_URL: relayOrigin,
    NARO_RELAY_ADDR: `127.0.0.1:${relayPort}`,
    ...relayStoreEnv,
    NARO_SESSION_SECRET: randomBytes(32).toString("hex"),
    NARO_OAUTH_GOOGLE_CLIENT_ID: "google-cid",
    NARO_OAUTH_GOOGLE_CLIENT_SECRET: "google-sec",
    NARO_OAUTH_GOOGLE_AUTH_URL: `${idp.base}/google/auth`,
    NARO_OAUTH_GOOGLE_TOKEN_URL: `${idp.base}/google/token`,
    NARO_OAUTH_GOOGLE_JWKS_URL: `${idp.base}/google/jwks`,
    NARO_OAUTH_GITHUB_CLIENT_ID: "github-cid",
    NARO_OAUTH_GITHUB_CLIENT_SECRET: "github-sec",
    NARO_OAUTH_GITHUB_AUTH_URL: `${idp.base}/github/auth`,
    NARO_OAUTH_GITHUB_TOKEN_URL: `${idp.base}/github/token`,
    NARO_OAUTH_GITHUB_USER_URL: `${idp.base}/github/user`,
    NARO_OAUTH_APPLE_CLIENT_ID: "apple-cid",
    NARO_OAUTH_APPLE_CLIENT_SECRET: "apple-sec",
    NARO_OAUTH_APPLE_AUTH_URL: `${idp.base}/apple/auth`,
    NARO_OAUTH_APPLE_TOKEN_URL: `${idp.base}/apple/token`,
    NARO_OAUTH_APPLE_JWKS_URL: `${idp.base}/apple/jwks`,
    NARO_OAUTH_X_CLIENT_ID: "x-cid",
    NARO_OAUTH_X_CLIENT_SECRET: "x-sec",
    NARO_OAUTH_X_AUTH_URL: `${idp.base}/x/auth`,
    NARO_OAUTH_X_TOKEN_URL: `${idp.base}/x/token`,
    NARO_OAUTH_X_USER_URL: `${idp.base}/x/users/me`,
  });

  // Pre-login /api/privacy and /api/auth/providers must work without auth
  const privacy = await waitFor(
    () => fetch(`${relayOrigin}/api/privacy`).then(r => (r.ok ? r.json() : null)),
    j => j && typeof j.summary === "string",
    "relay /api/privacy",
  );
  assert.ok(privacy.stored_records.length > 0, "/api/privacy must describe stored records");
  const providersRes = await (await fetch(`${relayOrigin}/api/auth/providers`)).json();
  assert.equal(providersRes.providers.filter(p => p.configured).length, 4, "all 4 providers configured");

  for (const prov of ["google", "github", "apple", "x"]) {
    await verifyOAuthErrorCases(relayOrigin, prov);
  }
  const userAGoogle = await webOAuthLogin(relayOrigin, idp, "google", {
    sub: "g-alice-001",
    email: "same@example.com",
    name: "Alice Google",
    avatar: "https://example.invalid/alice.png",
  });
  const userAGithubSameEmail = await webOAuthLogin(relayOrigin, idp, "github", {
    githubId: 555001,
    email: "same@example.com",
    name: "Alice GitHub",
    avatar: "https://example.invalid/alice-gh.png",
  });
  const userApple = await webOAuthLogin(relayOrigin, idp, "apple", {
    sub: "apple-user-001",
    email: "same@example.com",
  });
  const userX = await webOAuthLogin(relayOrigin, idp, "x", {
    xId: "x-user-001",
    email: "same@example.com",
  });
  assert.notEqual(
    userAGoogle.account.user_id,
    userAGithubSameEmail.account.user_id,
    "Different providers with identical email MUST NOT auto-merge",
  );
  assert.notEqual(userApple.account.user_id, userX.account.user_id);

  // Verify PostgreSQL schema enforces data minimization (no email, real name, or avatar columns)
  const schemaSql = (await readFile(path.join(project, "relay", "schema.sql"), "utf8"))
    .split("\n")
    .map(l => l.trim())
    .filter(l => l && !l.startsWith("--"))
    .join("\n")
    .toLowerCase();
  assert.ok(schemaSql.includes("create table if not exists naro_users"), "PostgreSQL schema must define naro_users");
  assert.ok(schemaSql.includes("on delete cascade"), "PostgreSQL schema must cascade delete on account deletion");
  assert.ok(!schemaSql.includes("email"), "PostgreSQL schema must not store email");
  assert.ok(!schemaSql.includes("avatar"), "PostgreSQL schema must not store avatar");
  assert.ok(!schemaSql.includes("display_name"), "PostgreSQL schema must not store display_name");
  console.log("PASS [2/7]: All 4 OAuth providers (normal/denied/forged/duplicate), no email merge, minimal PostgreSQL schema");

  // =========================================================================
  // 3. Two Users (A & B), Two Target Desktops, Strict Ownership Isolation
  // =========================================================================
  const userA = userAGoogle;
  const userB = userAGithubSameEmail;

  const fixture = await readFile(path.join(project, "web", "public", "icons", "180.png"));
  const fixtureB64 = fixture.toString("base64");
  const wsA = path.join(root, "ws-a");
  const dirA = path.join(root, "desktop-a");
  const wsB = path.join(root, "ws-b");
  const dirB = path.join(root, "desktop-b");
  await Promise.all([
    mkdir(wsA, {recursive: true}),
    mkdir(dirA, {recursive: true}),
    mkdir(wsB, {recursive: true}),
    mkdir(dirB, {recursive: true}),
  ]);
  await Promise.all([
    writeFile(path.join(wsA, "mock-rollout.jsonl"), "history A\n"),
    writeFile(path.join(wsB, "mock-rollout.jsonl"), "history B\n"),
  ]);

  const desktopAEnv = {
    NAROLINK_PORT: String(pcAPort),
    NAROLINK_STATE_DIR: dirA,
    NAROLINK_PUBLIC_URL: "",
    NAROLINK_RELAY_URL: "",
    NAROLINK_RELAY_TOKEN: "",
    NAROLINK_DEVICE_NAME: "Alice Mac",
    NAROLINK_CODEX_CLI: cli,
    NAROLINK_CLAUDE_CLI: cli,
    NAROLINK_AGY_CLI: cli,
    NAROLINK_TEST_WORKSPACE: wsA,
  };
  let desktopAChild = launch(exe, ["--web-only"], desktopAEnv);
  launch(exe, ["--web-only"], {
    ...desktopAEnv,
    NAROLINK_PORT: String(pcBPort),
    NAROLINK_STATE_DIR: dirB,
    NAROLINK_DEVICE_NAME: "Bob Mac",
    NAROLINK_TEST_WORKSPACE: wsB,
  });

  const localAOrigin = `http://127.0.0.1:${pcAPort}`;
  const localBOrigin = `http://127.0.0.1:${pcBPort}`;
  await Promise.all([
    waitFor(() => fetch(`${localAOrigin}/api/access`).then(r => r.ok), Boolean, "desktop A"),
    waitFor(() => fetch(`${localBOrigin}/api/access`).then(r => r.ok), Boolean, "desktop B"),
  ]);
  const adminA = await makeLocalAdmin(localAOrigin, dirA);
  const adminB = await makeLocalAdmin(localBOrigin, dirB);

  async function bindDesktopToUser(user, localAdmin, name) {
    const status = await (await localAdmin.get("/api/local/remote/status")).json();
    const regRes = await fetch(`${relayOrigin}/api/account/devices/register`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: user.jar.header()},
      body: JSON.stringify({device_id: status.device_id, name}),
    });
    assert.equal(regRes.status, 200, `register failed: ${regRes.status}`);
    const reg = await regRes.json();
    const connRes = await localAdmin.post("/api/local/remote/bind", {
      relay_url: relayOrigin,
      user_id: user.account.user_id,
      provider: user.account.provider,
      session_token: "",
      device_id: reg.device_id,
      device_url: reg.device_url,
      relay_token: reg.relay_token,
    });
    assert.equal(connRes.status, 200, `bind failed: ${connRes.status}`);
    return reg;
  }

  const devA = await bindDesktopToUser(userA, adminA, "Alice Mac");
  const devB = await bindDesktopToUser(userB, adminB, "Bob Mac");
  const scopeA = `/devices/${devA.device_id}`;
  const scopeB = `/devices/${devB.device_id}`;

  // Wait until both desktops are online on the relay
  await waitFor(
    () => fetch(`${relayOrigin}${scopeA}/api/access`, {headers: {Cookie: userA.jar.header()}}).then(r => r.json()),
    j => j && j.online === true,
    "Desktop A online on relay",
  );
  await waitFor(
    () => fetch(`${relayOrigin}${scopeB}/api/access`, {headers: {Cookie: userB.jar.header()}}).then(r => r.json()),
    j => j && j.online === true,
    "Desktop B online on relay",
  );

  // The device ID alone grants no access to another account's computer.
  for (const [method, route, body] of [
    ["GET", `${scopeB}/api/access`, null],
    ["GET", `${scopeB}/api/activity`, null],
    ["POST", `${scopeB}/api/pair/challenge`, {invite_id: "", invite_secret: ""}],
    ["POST", `${scopeB}/api/pair/request`, {invite_id: "x", invite_secret: "y"}],
    ["POST", `${scopeB}/api/runs`, {provider: "codex", cwd: wsB, prompt: "hi"}],
  ]) {
    const r = await fetch(`${relayOrigin}${route}`, {
      method,
      headers: {
        Cookie: userA.jar.header(),
        ...(method === "POST" ? {Origin: relayOrigin, "Content-Type": "application/json"} : {}),
      },
      ...(body ? {body: JSON.stringify(body)} : {}),
    });
    assert.equal(r.status, 404, `User A accessing User B ${method} ${route} must return 404, got ${r.status}`);
  }
  {
    const shared = await pairRemoteClient({
      relayOrigin, deviceScope: scopeB, userJar: userA.jar, localAdmin: adminB,
      clientName: "Alice’s Naro", clientType: "desktop",
    });
    assert.equal(shared.owned, false);
    const get = (route, jar = shared.jar) => fetch(`${relayOrigin}${scopeB}/api${route}`, {
      headers: {Cookie: jar.header()},
    });
    assert.equal((await (await get("/access")).json()).owned, false);
    assert.equal((await get("/activity")).status, 200);
    const unrelated = makeJar();
    unrelated.set("naro_session", userApple.jar.get("naro_session"));
    unrelated.set("naro_device_v2", shared.jar.get("naro_device_v2"));
    assert.equal((await get("/access", unrelated)).status, 404);
    const account = await fetch(`${relayOrigin}/api/account`, {headers: {Cookie: userA.jar.header()}});
    assert.deepEqual((await account.json()).devices.map(device => device.id), [devA.device_id]);

    const renew = (path, body, jar = userA.jar) => fetch(`${relayOrigin}${scopeB}/api/auth/renew${path}`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: jar.header()},
      body: JSON.stringify(body),
    });
    const challenge = await renew("/challenge", {client_id: shared.clientId});
    assert.equal(challenge.status, 200, "The approved account can renew without its old cookie");
    const ch = await challenge.json();
    const renewed = await renew("", {
      client_id: shared.clientId,
      challenge_id: ch.challenge_id,
      signature: shared.keypair.signRenew(shared.deviceId, shared.clientId, ch.challenge_nonce),
    });
    assert.equal(renewed.status, 200);
    shared.jar.capture(renewed);
    assert.equal((await renewed.json()).owned, false);
    assert.equal((await get("/activity")).status, 200);
    assert.equal((await renew("/challenge", {client_id: shared.clientId}, unrelated)).status, 404);

    const revoked = await adminB.post(`/api/local/clients/${shared.clientId}/revoke`, {});
    assert.equal(revoked.status, 200);
    assert.equal((await get("/activity")).status, 401);
    assert.equal((await renew("/challenge", {client_id: shared.clientId})).status, 401);
  }
  console.log("PASS [3/7]: Cross-account invitation, local approval, scoped renewal and revocation");

  // =========================================================================
  // 4. Pairing Security: Unapproved Has Zero Control, Concurrency (<=1 Winner), Deny, Cancel, Restart, Remote Cannot Approve
  // =========================================================================
  // Logged-in User A without an approved client has ZERO control over Desktop A
  assert.equal(
    (await fetch(`${relayOrigin}${scopeA}/api/activity`, {headers: {Cookie: userA.jar.header()}})).status,
    401,
    "Logged-in but unapproved client must not read sessions",
  );
  assert.equal(
    (
      await fetch(`${relayOrigin}${scopeA}/api/runs`, {
        method: "POST",
        headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
        body: JSON.stringify({provider: "codex", cwd: wsA, prompt: "unauthorized"}),
      })
    ).status,
    401,
    "Logged-in but unapproved client must not start runs",
  );

  // Pairing closed by default -> 403
  {
    const kp = makeClientKeypair();
    const r = await fetch(`${relayOrigin}${scopeA}/api/pair/challenge`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
      body: JSON.stringify({
        invite_id: "closed",
        invite_secret: "closed",
        client_name: "Intruder",
        client_type: "web",
        public_key_alg: kp.alg,
        public_key: kp.publicKeyB64,
      }),
    });
    assert.equal(r.status, 403, "Pairing must be rejected when window is closed");
  }

  // Concurrent redeem of the SAME invite -> at most 1 winner!
  {
    const opened = await (await adminA.post("/api/local/pairing/open", {})).json();
    const k1 = makeClientKeypair();
    const k2 = makeClientKeypair();
    const [c1Res, c2Res] = await Promise.all([
      fetch(`${relayOrigin}${scopeA}/api/pair/challenge`, {
        method: "POST",
        headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
        body: JSON.stringify({
          invite_id: opened.invite_id,
          invite_secret: opened.invite_secret,
          client_name: "Racer 1",
          client_type: "web",
          public_key_alg: k1.alg,
          public_key: k1.publicKeyB64,
        }),
      }),
      fetch(`${relayOrigin}${scopeA}/api/pair/challenge`, {
        method: "POST",
        headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
        body: JSON.stringify({
          invite_id: opened.invite_id,
          invite_secret: opened.invite_secret,
          client_name: "Racer 2",
          client_type: "web",
          public_key_alg: k2.alg,
          public_key: k2.publicKeyB64,
        }),
      }),
    ]);
    assert.equal(c1Res.status, 200);
    assert.equal(c2Res.status, 200);
    const [c1, c2] = await Promise.all([c1Res.json(), c2Res.json()]);

    const [r1, r2] = await Promise.all([
      fetch(`${relayOrigin}${scopeA}/api/pair/request`, {
        method: "POST",
        headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
        body: JSON.stringify({
          request_id: c1.request_id,
          invite_id: opened.invite_id,
          invite_secret: opened.invite_secret,
          signature: k1.signPairSubmit(c1.device_id, opened.invite_id, c1.challenge_nonce),
        }),
      }),
      fetch(`${relayOrigin}${scopeA}/api/pair/request`, {
        method: "POST",
        headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
        body: JSON.stringify({
          request_id: c2.request_id,
          invite_id: opened.invite_id,
          invite_secret: opened.invite_secret,
          signature: k2.signPairSubmit(c2.device_id, opened.invite_id, c2.challenge_nonce),
        }),
      }),
    ]);
    const okIdx = r1.status === 200 ? 0 : r2.status === 200 ? 1 : -1;
    const okCount = [r1, r2].filter(r => r.status === 200).length;
    assert.equal(okCount, 1, `Concurrent invite redeem must have exactly 1 winner, got ${r1.status}/${r2.status}`);
    const winner = await (okIdx === 0 ? r1 : r2).json();
    const winnerKey = okIdx === 0 ? k1 : k2;

    // Remote client CANNOT invoke local approval!
    const remoteApprove = await fetch(`${relayOrigin}${scopeA}/api/local/pairing/approve`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
      body: JSON.stringify({request_id: winner.request_id}),
    });
    assert.ok(remoteApprove.status === 403 || remoteApprove.status === 401, "Remote must never approve locally");

    // Deny flow -> no authorized client created
    assert.equal((await adminA.post("/api/local/pairing/deny", {request_id: winner.request_id})).status, 204);
    const ts = Math.floor(Date.now() / 1000);
    const completeDenied = await fetch(`${relayOrigin}${scopeA}/api/pair/complete`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
      body: JSON.stringify({
        request_id: winner.request_id,
        timestamp: ts,
        signature: winnerKey.signPairComplete(winner.request_id, ts),
      }),
    });
    assert.equal(completeDenied.status, 403, "Denied pairing must not issue credentials");
  }

  // Cancel flow invalidates invite
  {
    const opened = await (await adminA.post("/api/local/pairing/open", {})).json();
    assert.equal((await adminA.post("/api/local/pairing/cancel", {})).status, 204);
    const kp = makeClientKeypair();
    const r = await fetch(`${relayOrigin}${scopeA}/api/pair/challenge`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
      body: JSON.stringify({
        invite_id: opened.invite_id,
        invite_secret: opened.invite_secret,
        client_name: "Late Client",
        client_type: "web",
        public_key_alg: kp.alg,
        public_key: kp.publicKeyB64,
      }),
    });
    assert.equal(r.status, 403, "Cancelled invite must fail immediately");
  }

  // Restart invalidates open invite (memory-only invite!)
  {
    const opened = await (await adminA.post("/api/local/pairing/open", {})).json();
    await stopChild(desktopAChild);
    desktopAChild = launch(exe, ["--web-only"], desktopAEnv);
    await waitFor(() => fetch(`${localAOrigin}/api/access`).then(r => r.ok), Boolean, "desktop A restarted");
    const adminARestarted = await makeLocalAdmin(localAOrigin, dirA);
    // Desktop A auto-reconnects to relay from remote-account.json!
    await waitFor(
      () => fetch(`${relayOrigin}${scopeA}/api/access`, {headers: {Cookie: userA.jar.header()}}).then(r => r.json()),
      j => j && j.online === true,
      "Desktop A back online after restart",
    );
    const kp = makeClientKeypair();
    const r = await fetch(`${relayOrigin}${scopeA}/api/pair/challenge`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
      body: JSON.stringify({
        invite_id: opened.invite_id,
        invite_secret: opened.invite_secret,
        client_name: "Post-Restart Client",
        client_type: "web",
        public_key_alg: kp.alg,
        public_key: kp.publicKeyB64,
      }),
    });
    assert.equal(r.status, 403, "Open invite must not survive desktop restart");
    // Refresh adminA handle after restart
    adminA.get = adminARestarted.get;
    adminA.post = adminARestarted.post;
  }

  // Check zero authorized clients were created by any of the failed flows above
  const beforeClients = await (await adminA.get("/api/local/clients")).json();
  assert.equal(beforeClients.length, 0, "Failed/denied/cancelled/restarted flows must produce 0 clients");
  console.log("PASS [4/7]: Unapproved blocked, concurrent redeem <=1 winner, deny/cancel/restart/remote-approve all safe");

  // =========================================================================
  // 5. Pair Phone A & Phone B -> Live SSE Stream + Queued Follow-Up + Revoke Phone A -> Phone B Unaffected
  // =========================================================================
  const phoneA = await pairRemoteClient({
    relayOrigin,
    deviceScope: scopeA,
    userJar: userA.jar,
    localAdmin: adminA,
    clientName: "Alice iPhone A",
    clientType: "ios",
  });
  const phoneB = await pairRemoteClient({
    relayOrigin,
    deviceScope: scopeA,
    userJar: userA.jar,
    localAdmin: adminA,
    clientName: "Alice iPad B",
    clientType: "web",
  });

  // Verify seamless keypair renewal works for Phone B without needing host approval
  {
    const chRes = await fetch(`${relayOrigin}${scopeA}/api/auth/renew/challenge`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
      body: JSON.stringify({client_id: phoneB.clientId}),
    });
    assert.equal(chRes.status, 200);
    const ch = await chRes.json();
    const renewRes = await fetch(`${relayOrigin}${scopeA}/api/auth/renew`, {
      method: "POST",
      headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
      body: JSON.stringify({
        client_id: phoneB.clientId,
        challenge_id: ch.challenge_id,
        signature: phoneB.keypair.signRenew(phoneB.deviceId, phoneB.clientId, ch.challenge_nonce),
      }),
    });
    assert.equal(renewRes.status, 200, "Seamless keypair renewal must succeed for authorized client");
  }

  // Phone A starts a long-running Codex task, opens SSE stream, and queues a follow-up message
  const runRes = await fetch(`${relayOrigin}${scopeA}/api/runs`, {
    method: "POST",
    headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: phoneA.jar.header()},
    body: JSON.stringify({
      provider: "codex",
      cwd: wsA,
      session_id: "d637f227-050d-484d-bfa7-d43678be869a",
      prompt: "wait until cancelled",
      model: "model-two",
      reasoning_effort: "high",
      fast_mode: true,
      approval_policy: "never",
      sandbox: "workspace-write",
      images: [{name: "shot.png", data: fixtureB64}],
    }),
  });
  assert.equal(runRes.status, 200, `Phone A start run failed: ${runRes.status}`);
  const run = await runRes.json();
  assert.ok(run.id);

  const patchPin = (route, pinned, cookie = phoneA.jar.header(), origin = relayOrigin) =>
    fetch(`${relayOrigin}${scopeA}/api${route}`, {
      method: "PATCH",
      headers: {Origin: origin, "Content-Type": "application/json", Cookie: cookie},
      body: JSON.stringify({pinned}),
    });
  for (const [collection, id] of [["projects", run.project_id], ["conversations", run.conversation_id]]) {
    assert.ok(id, `The run must have a record in ${collection}`);
    const route = `/${collection}/${id}`;
    assert.equal((await patchPin(route, true, userA.jar.header())).status, 401, "Pinning requires pairing");
    assert.equal((await patchPin(route, true, phoneA.jar.header(), "https://foreign.invalid")).status, 403,
      "Pinning requires the relay origin");
    const readFromPhoneB = async endpoint => {
      const response = await fetch(`${relayOrigin}${scopeA}/api/${endpoint}`, {headers: {Cookie: phoneB.jar.header()}});
      assert.equal(response.status, 200);
      return response.json();
    };
    const {updated_at} = (await readFromPhoneB("workspace"))[collection].find(record => record.id === id);
    let revision = (await readFromPhoneB("activity")).title_revision;
    for (const pinned of [true, false]) {
      const updated = await patchPin(route, pinned);
      assert.equal(updated.status, 200, `Updating ${route} pinned=${pinned} must succeed through the relay`);
      const saved = await updated.json();
      assert.equal(saved.pinned, pinned);
      assert.equal(saved.updated_at, updated_at, "Changing a pin keeps its original recent activity order");
      const nextRevision = (await readFromPhoneB("activity")).title_revision;
      assert.ok(nextRevision > revision, "Other clients are prompted to refresh the workspace");
      revision = nextRevision;
      assert.equal((await readFromPhoneB("workspace"))[collection].find(record => record.id === id)?.pinned, pinned);
    }
  }
  console.log("PASS: Remote project and conversation pinning, unpinning and workspace synchronization");

  // Open Phone A SSE stream and wait for the initial snapshot frame
  const sseRes = await fetch(`${relayOrigin}${scopeA}/api/runs/${run.id}/events`, {
    headers: {Accept: "text/event-stream", Cookie: phoneA.jar.header()},
  });
  assert.equal(sseRes.status, 200);
  const sseReader = sseRes.body.pipeThrough(new TextDecoderStream()).getReader();
  const firstChunk = await sseReader.read();
  assert.equal(firstChunk.done, false, "SSE stream should emit initial snapshot");

  // Queue a follow-up message from Phone A while the turn is running
  const queueRes = await fetch(`${relayOrigin}${scopeA}/api/runs/${run.id}/messages`, {
    method: "POST",
    headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: phoneA.jar.header()},
    body: JSON.stringify({mode: "queue", prompt: "queued after revoke"}),
  });
  assert.ok(queueRes.status === 200 || queueRes.status === 204, `Queue follow-up failed: ${queueRes.status}`);

  // Start watching for Phone A's SSE stream to close BEFORE revoking
  const streamClosedPromise = (async () => {
    try {
      for (;;) {
        const {done} = await sseReader.read();
        if (done) return true;
      }
    } catch {
      return true;
    }
  })();

  // Desktop A revokes Phone A!
  const revokeRes = await adminA.post(`/api/local/clients/${phoneA.clientId}/revoke`, {});
  assert.equal(revokeRes.status, 200);
  const report = await revokeRes.json();
  assert.equal(report.revoked_clients, 1);
  assert.ok(report.closed_streams >= 1, `Expected >=1 closed stream, got ${JSON.stringify(report)}`);
  assert.ok(report.cancelled_queued >= 1, `Expected >=1 cancelled queued message, got ${JSON.stringify(report)}`);
  assert.ok(
    Array.isArray(report.stopped_runs) && report.stopped_runs.some(r => r.stop_requested),
    `Expected >=1 stopped_runs with stop_requested=true, got ${JSON.stringify(report)}`,
  );

  // Verify Phone A's SSE stream actually closes promptly!
  const closedInTime = await Promise.race([
    streamClosedPromise,
    sleep(4000).then(() => false),
  ]);
  assert.equal(closedInTime, true, "Phone A SSE stream must close immediately upon revocation");

  // Verify Phone A's new request & renewal both fail!
  const phoneAAfter = await fetch(`${relayOrigin}${scopeA}/api/activity`, {
    headers: {Cookie: phoneA.jar.header()},
  });
  assert.equal(phoneAAfter.status, 401, "Revoked Phone A must be rejected with 401");
  const phoneARenew = await fetch(`${relayOrigin}${scopeA}/api/auth/renew/challenge`, {
    method: "POST",
    headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
    body: JSON.stringify({client_id: phoneA.clientId}),
  });
  assert.equal(phoneARenew.status, 401, "Revoked Phone A renewal must be rejected");

  // Verify Phone B (second authorized client) is completely unaffected & sees the queued message cancelled!
  const phoneBActivity = await fetch(`${relayOrigin}${scopeA}/api/activity`, {
    headers: {Cookie: phoneB.jar.header()},
  });
  assert.equal(phoneBActivity.status, 200, "Phone B must remain working after Phone A is revoked");
  const runSnap = await (
    await fetch(`${relayOrigin}${scopeA}/api/runs/${run.id}`, {headers: {Cookie: phoneB.jar.header()}})
  ).json();
  assert.ok(
    runSnap.follow_ups.some(f => f.delivery === "unsent"),
    `Expected queued follow-up marked unsent after revocation, got ${JSON.stringify(runSnap.follow_ups)}`,
  );
  console.log("PASS [5/7]: Live revocation closed Phone A SSE stream, cancelled queued follow-up, stopped run, blocked renew, left Phone B working");

  // =========================================================================
  // 6. Legacy Rejection & Safe Migration (Legacy 8-digit Code, Legacy Cookie, Shared Token)
  // =========================================================================
  const legacyPair = await fetch(`${relayOrigin}${scopeA}/api/pair`, {
    method: "POST",
    headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
    body: JSON.stringify({code: "12345678"}),
  });
  assert.equal(legacyPair.status, 426, "Remote legacy /api/pair must return 426 upgrade_required");

  const legacyCookieRes = await fetch(`${relayOrigin}${scopeA}/api/activity`, {
    headers: {Cookie: `${userA.jar.header()}; narolink_device=old-cookie-value`},
  });
  assert.equal(legacyCookieRes.status, 401, "Legacy narolink_device cookie must be rejected with 401");
  const legacyCookieBody = await legacyCookieRes.json();
  assert.equal(legacyCookieBody.code, "reauth_required");

  // Legacy shared NARO_RELAY_TOKEN on desktop closes remote access safely with migration notice
  const legacyDir = path.join(root, "legacy-desktop");
  await mkdir(legacyDir, {recursive: true});
  const legacyChild = launch(exe, ["--web-only"], {
    NAROLINK_PORT: String(legacyPort),
    NAROLINK_STATE_DIR: legacyDir,
    NAROLINK_RELAY_URL: relayOrigin,
    NAROLINK_RELAY_TOKEN: randomBytes(32).toString("hex"),
    NAROLINK_CODEX_CLI: cli,
    NAROLINK_CLAUDE_CLI: cli,
    NAROLINK_AGY_CLI: cli,
    NAROLINK_TEST_WORKSPACE: wsA,
  });
  const legacyOrigin = `http://127.0.0.1:${legacyPort}`;
  await waitFor(() => fetch(`${legacyOrigin}/api/access`).then(r => r.ok), Boolean, "legacy desktop");
  const legacyAdmin = await makeLocalAdmin(legacyOrigin, legacyDir);
  const legacyStatus = await (await legacyAdmin.get("/api/local/remote/status")).json();
  assert.equal(legacyStatus.connected, false, "Legacy shared token must NOT auto-connect remote access");
  assert.ok(legacyStatus.migration_notice && legacyStatus.migration_notice.length > 0, "Must provide clear migration notice");
  // Local history/sessions still accessible on legacy desktop!
  assert.equal((await legacyAdmin.get("/api/workspace")).status, 200);
  await stopChild(legacyChild);
  console.log("PASS [6/7]: Legacy 8-digit remote code (426), legacy cookie (401 reauth_required), and legacy shared token migration verified");

  // =========================================================================
  // 7. Cloud Account Deletion Cuts Off Remote Access Immediately
  // =========================================================================
  const delRes = await fetch(`${relayOrigin}/api/account/delete`, {
    method: "POST",
    headers: {Origin: relayOrigin, "Content-Type": "application/json", Cookie: userA.jar.header()},
    body: JSON.stringify({confirm: true}),
  });
  assert.equal(delRes.status, 200);
  assert.equal((await fetch(`${relayOrigin}/api/account`, {headers: {Cookie: userA.jar.header()}})).status, 401);
  assert.equal((await fetch(`${relayOrigin}${scopeA}/api/access`, {headers: {Cookie: phoneB.jar.header()}})).status, 401);
  console.log("PASS [7/7]: Cloud account deletion cut off remote sessions & device access immediately");

  console.log("\nALL 7 SECURITY ACCEPTANCE SUITES PASSED!");
} finally {
  for (const child of children) await stopChild(child);
  for (const srv of servers) srv.close();
  await rm(root, {recursive: true, force: true}).catch(() => {});
}
