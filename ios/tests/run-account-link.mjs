import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {createHash, randomUUID} from "node:crypto";
import {createServer} from "node:http";
import {fileURLToPath} from "node:url";

const repo = fileURLToPath(new URL("../..", import.meta.url));
const suite = process.env.NARO_IOS_TEST_SUITE ?? "NaroUITests/NaroSmokeTests/testLinkAnotherLoginAndLogout";
const testsDeviceTabs = suite.endsWith("/testCloudDeviceTabsStayEnabledDuringAccountRefresh");
const devices = testsDeviceTabs ? [{id: "mac", name: "Fixture Mac"}, {id: "pc", name: "Fixture PC"}] : [];
const session = randomUUID();
const linked = new Set(["github"]);
const transactions = new Map();
let origin;
let logout = false;
let accountRefresh;
const server = createServer(async (request, response) => {
  const json = (status, data, headers) => response.writeHead(status, {"Content-Type": "application/json", ...headers}).end(JSON.stringify(data));
  try {
    const path = new URL(request.url, origin).pathname;
    const authenticated = request.headers.authorization === "Bearer " + session;
    if (path === "/api/auth/providers") {
      return json(200, {account_linking: true, providers: ["github", "google", "apple"].map(id => ({id, configured: true}))});
    }
    if (path === "/api/account") {
      if (!authenticated) return json(401, {});
      if (accountRefresh) {
        accountRefresh.started.resolve();
        await accountRefresh.released.promise;
      }
      return json(200, {user_id: "fixture-user", provider: "github", providers: [...linked], devices: devices.map(device => ({
        ...device, device_url: `${origin}/devices/${device.id}/`, online: true,
      }))});
    }
    if (testsDeviceTabs && path === "/fixture/hold-account") {
      accountRefresh = {started: Promise.withResolvers(), released: Promise.withResolvers()};
      return json(200, {});
    }
    if (testsDeviceTabs && path === "/fixture/wait-for-account") {
      await accountRefresh.started.promise;
      return json(200, {});
    }
    if (testsDeviceTabs && path === "/fixture/release-account") {
      accountRefresh.released.resolve();
      accountRefresh = undefined;
      return json(200, {});
    }
    const device = devices.find(({id}) => path.startsWith(`/devices/${id}/api/`));
    if (device && authenticated) {
      const cookie = `naro_device_v2=${device.id}`;
      const paired = request.headers.cookie === cookie;
      const endpoint = path.slice(`/devices/${device.id}/api/`.length);
      if (endpoint === "access") return json(200, {paired, online: true, name: device.name});
      if (endpoint === "pair/challenge") {
        return json(200, {request_id: randomUUID(), challenge_nonce: "fixture-nonce", device_id: device.id});
      }
      if (endpoint === "pair/request") return json(200, {verification_code: "123456"});
      if (endpoint === "pair/complete") {
        return json(200, {status: "paired", name: device.name, client_id: device.id}, {"Set-Cookie": cookie + "; Path=/"});
      }
      return paired ? json(200, {}) : json(401, {code: "pairing_required"});
    }
    if (path === "/api/auth/logout") {
      logout = authenticated;
      return json(authenticated ? 200 : 401, {});
    }
    if (path.startsWith("/authorize/")) {
      const id = path.split("/").pop();
      if (!transactions.has(id)) return json(404, {});
      return response.writeHead(302, {Location: "naro://auth-callback?code=" + id}).end();
    }
    let raw = "";
    for await (const chunk of request) raw += chunk;
    const body = JSON.parse(raw || "{}");
    if (["/api/auth/native/start", "/api/account/link/native/start"].includes(path)) {
      const link = path === "/api/account/link/native/start";
      assert.equal(authenticated, link);
      assert.equal(body.provider, link ? "google" : "github");
      const id = randomUUID();
      transactions.set(id, {link, challenge: body.code_challenge});
      return json(200, {poll_id: id, auth_url: origin + "/authorize/" + id});
    }
    if (path === "/api/auth/native/exchange") {
      const tx = transactions.get(body.poll_id);
      transactions.delete(body.poll_id);
      assert.ok(tx);
      assert.equal(body.code, body.poll_id);
      assert.equal(authenticated, tx.link);
      assert.equal(tx.challenge, createHash("sha256").update(body.code_verifier).digest("base64url"));
      if (tx.link) {
        linked.add("google");
        return json(200, {status: "linked", user_id: "fixture-user", provider: "google"});
      }
      return json(200, {session_token: session, user_id: "fixture-user", provider: "github"});
    }
    json(404, {});
  } catch (err) {
    json(400, {error: err.message});
  }
});

await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
origin = "http://127.0.0.1:" + server.address().port;
try {
  const test = spawn("xcodebuild", ["-project", "ios/Naro.xcodeproj", "-scheme", "Naro",
    "-destination", process.argv[2] ?? "platform=iOS Simulator,name=iPhone 18 Pro,OS=latest",
    "-derivedDataPath", process.env.NARO_IOS_BUILD_DIR ?? "ios/build", "-parallel-testing-enabled", "NO",
    `-only-testing:${suite}`, "test"], {
    cwd: repo, stdio: "inherit", env: {...process.env, TEST_RUNNER_NARO_ACCOUNT_FIXTURE: origin},
  });
  process.exitCode = await new Promise((resolve, reject) => {
    test.once("error", reject);
    test.once("exit", code => resolve(code ?? 1));
  });
  if (!process.exitCode && !testsDeviceTabs) assert.ok(linked.has("google") && logout);
} finally {
  accountRefresh?.started.resolve();
  accountRefresh?.released.resolve();
  server.close();
}
