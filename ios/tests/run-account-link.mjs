import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {createHash, randomUUID} from "node:crypto";
import {createServer} from "node:http";
import {fileURLToPath} from "node:url";

const repo = fileURLToPath(new URL("../..", import.meta.url));
const session = randomUUID();
const linked = new Set(["github"]);
const transactions = new Map();
let origin;
let logout = false;
const server = createServer(async (request, response) => {
  const json = (status, data) => response.writeHead(status, {"Content-Type": "application/json"}).end(JSON.stringify(data));
  try {
    const path = new URL(request.url, origin).pathname;
    const authenticated = request.headers.authorization === "Bearer " + session;
    if (path === "/api/auth/providers") {
      return json(200, {account_linking: true, providers: ["github", "google", "apple"].map(id => ({id, configured: true}))});
    }
    if (path === "/api/account") {
      if (!authenticated) return json(401, {});
      return json(200, {user_id: "fixture-user", provider: "github", providers: [...linked], devices: []});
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
    "-only-testing:NaroUITests/NaroSmokeTests/testLinkAnotherLoginAndLogout", "test"], {
    cwd: repo, stdio: "inherit", env: {...process.env, TEST_RUNNER_NARO_ACCOUNT_FIXTURE: origin},
  });
  process.exitCode = await new Promise((resolve, reject) => {
    test.once("error", reject);
    test.once("exit", code => resolve(code ?? 1));
  });
  if (!process.exitCode) assert.ok(linked.has("google") && logout);
} finally {
  server.close();
}
