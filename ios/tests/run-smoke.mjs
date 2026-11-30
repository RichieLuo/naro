import {spawn, execFileSync} from "node:child_process";
import {createHash, createHmac, randomBytes} from "node:crypto";
import {mkdir, mkdtemp, readFile, rm, writeFile} from "node:fs/promises";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import {fileURLToPath} from "node:url";
import {setTimeout as delay} from "node:timers/promises";

const root = fileURLToPath(new URL("../../", import.meta.url));
const desktop = path.resolve(process.argv[2] ?? path.join(root, "desktop/target/debug/narolink"));
const relay = path.resolve(process.argv[3] ?? path.join(root, "relay/dist/naro-relay"));
const destination = process.argv[4] ?? "platform=iOS Simulator,name=iPhone 18 Pro,OS=latest";
const temporary = await mkdtemp(path.join(os.tmpdir(), "naro-ios-smoke-"));
const children = new Set();
let control;
const controlPort = 19743;
let releaseHistory;
let releaseSend;
let releaseModels;

function launch(program, args, env = {}) {
  const child = spawn(program, args, {env: {...process.env, ...env}, stdio: "inherit"});
  children.add(child);
  child.once("exit", () => children.delete(child));
  return child;
}

async function port() {
  const server = net.createServer();
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const port = server.address().port;
  await new Promise(resolve => server.close(resolve));
  return port;
}

async function waitFor(operation) {
  for (let attempt = 0; attempt < 100; attempt++) {
    try {
      const result = await operation();
      if (result) return result;
    } catch {}
    await delay(100);
  }
  throw new Error("The local test desktop did not come online");
}

function git(cwd, ...args) {
  execFileSync("git", ["-C", cwd, ...args], {stdio: "ignore"});
}

async function start() {
  const relayPort = await port();
  const base = "http://127.0.0.1:" + relayPort;
  const token = randomBytes(32).toString("hex");
  launch(relay, [], {
    NARO_PUBLIC_URL: base, NARO_RELAY_ADDR: "127.0.0.1:" + relayPort, NARO_RELAY_TOKEN: token,
    NARO_TLS_CERT: "", NARO_TLS_KEY: "", NAROLINK_TLS_CERT: "", NAROLINK_TLS_KEY: "",
  });

  const icon = await readFile(path.join(root, "web/public/icons/180.png"));
  const devices = await Promise.all(["Simulator Mac", "Second Simulator Mac"].map(async (label, index) => {
    const name = label + " " + relayPort;
    const deviceRoot = path.join(temporary, String(index));
    const cwd = path.join(deviceRoot, "worktree");
    const state = path.join(deviceRoot, "state");
    const remoteFileAccess = path.join(state, "remote-file-access");
    const remoteGitAccess = path.join(state, "remote-git-access");
    const codexHome = path.join(deviceRoot, "codex");
    await Promise.all([mkdir(cwd, {recursive: true}), mkdir(state, {recursive: true}), mkdir(path.join(codexHome, "sessions"), {recursive: true}),
      mkdir(path.join(deviceRoot, "shared workspace"), {recursive: true})]);
    const readme = path.join(cwd, "README.md");
    await Promise.all([
      writeFile(readme, "# Native workspace\n\nTest file preview.\n"),
      writeFile(path.join(cwd, "mock-rollout.jsonl"), "history\n"),
      writeFile(path.join(cwd, "preview file.png"), icon),
      writeFile(path.join(codexHome, "sessions", "rollout-usage.jsonl"), JSON.stringify({
        timestamp: new Date().toISOString(), type: "token_usage_record",
        payload: {response_id: "simulator", usage: {input_tokens: 140, output_tokens: 55}}
      }) + "\n"),
    ]);
    git(cwd, "init");
    git(cwd, "add", "README.md");
    git(cwd, "-c", "user.name=Naro Tests", "-c", "user.email=naro@example.invalid", "-c", "commit.gpgsign=false", "commit", "-m", "Seed workspace");
    await writeFile(readme, "# Native workspace\n\nUpdated preview.\n");
    if (index === 0) await Promise.all([writeFile(remoteFileAccess, "true"), writeFile(remoteGitAccess, "true")]);

    const cli = path.join(root, "tests/mock-cli.mjs");
    launch(desktop, ["--web-only"], {
      NAROLINK_PORT: String(await port()),
      NAROLINK_PUBLIC_URL: "", NAROLINK_STATE_DIR: state,
      NAROLINK_RELAY_URL: base, NAROLINK_RELAY_TOKEN: token, NAROLINK_DEVICE_NAME: name,
      NAROLINK_CODEX_CLI: cli, NAROLINK_CLAUDE_CLI: cli, NAROLINK_AGY_CLI: cli,
      NAROLINK_TEST_WORKSPACE: cwd, NAROLINK_TEST_PROXY: "",
      NAROLINK_TEST_SESSION_TITLE: "验证 Naro 的长会话标题在 iPhone 上会在末尾截断并为两侧按钮留出空间",
      NAROLINK_TEST_QUOTA_DELAY_MS: "3500",
      CLAUDE_CONFIG_DIR: path.join(deviceRoot, "claude"), CODEX_HOME: codexHome,
      ANTIGRAVITY_DATA_DIR: path.join(deviceRoot, "antigravity"),
    });
    const key = await waitFor(async () => {
      const contents = await readFile(path.join(state, "pairing.key"));
      return contents.length === 32 ? contents : null;
    });
    const deviceKey = createHmac("sha256", key).update("relay-device-key:v1").digest();
    const id = createHash("sha256").update(deviceKey).digest("hex").slice(0, 32);
    const address = base + "/devices/" + id + "/";
    await waitFor(async () => (await (await fetch(address + "api/access")).json()).online);
    return {
      name, address, cwd, deviceRoot, remoteFileAccess, remoteGitAccess,
      code: () => String(createHmac("sha256", key).update("pair:" + Math.floor(Date.now() / 300000))
        .digest().readBigUInt64BE() % 100000000n).padStart(8, "0"),
    };
  }));

  async function startRun(device, options = {}) {
    const headers = {Origin: base, "Content-Type": "application/json"};
    const pair = await fetch(device.address + "api/pair", {
      method: "POST", headers, body: JSON.stringify({code: device.code()}),
    });
    if (!pair.ok) throw new Error(await pair.text());
    headers.Cookie = pair.headers.get("Set-Cookie").split(";")[0];
    const result = await fetch(device.address + "api/runs", {
      method: "POST", headers, body: JSON.stringify({
        provider: "codex", cwd: device.cwd, session_id: "d637f227-050d-484d-bfa7-d43678be869a",
        prompt: "wait until cancelled", model: "model-two", reasoning_effort: "high", fast_mode: true,
        images: [{name: "smoke.png", data: icon.toString("base64")}],
        ...options,
      }),
    });
    if (!result.ok) throw new Error(await result.text());
    return result.json();
  }

  const historyDevice = devices[0];
  const devicePath = new URL(historyDevice.address).pathname;
  const codexHistoryPath = devicePath + "api/sessions/codex/d637f227-050d-484d-bfa7-d43678be869a";
  const previewPath = devicePath + "api/previews/";
  let historyGate;
  let heldRevisions = [];
  let sendGate;
  let heldSends = 0;
  let modelsGate;
  let heldModels = 0;
  let modelRequests = 0;
  let previewRequests = 0;
  let blockPreviews = false;

  control = http.createServer(async (request, response) => {
    try {
      const url = new URL(request.url, base);
      if (url.origin === base && url.pathname.startsWith(devicePath)) {
        if (request.method === "GET" && url.pathname.startsWith(previewPath) &&
            !url.pathname.startsWith(previewPath + "inline-")) {
          previewRequests++;
          if (blockPreviews) {
            response.writeHead(404, {"Content-Type": "application/json"})
              .end(JSON.stringify({error: "The test host no longer serves this image"}));
            return;
          }
        }
        if (request.method === "GET" && url.pathname.startsWith(devicePath + "api/models/")) {
          modelRequests++;
          if (modelsGate) {
            heldModels++;
            await modelsGate;
            if (response.destroyed) return;
          }
        }
        if (request.method === "POST" && sendGate && url.pathname.startsWith(devicePath + "api/") &&
            /^runs(?:\/[^/]+\/messages)?$/.test(url.pathname.slice((devicePath + "api/").length))) {
          heldSends++;
          const rejected = await sendGate;
          if (response.destroyed) return;
          if (rejected) {
            request.resume();
            response.writeHead(400, {"Content-Type": "application/json"})
              .end(JSON.stringify({error: "The test host rejected this message"}));
            return;
          }
        }
        if (request.method === "GET" && url.pathname === codexHistoryPath && historyGate) {
          heldRevisions.push(url.searchParams.get("since") ?? "");
          await historyGate;
          if (response.destroyed) return;
        }
        const headers = {...request.headers, host: url.host};
        if (headers.origin) headers.origin = url.origin;
        const upstream = http.request(url, {method: request.method, headers}, reply => {
          response.writeHead(reply.statusCode, reply.headers);
          reply.pipe(response);
        });
        upstream.on("error", () => { if (!response.destroyed) response.destroy(); });
        response.on("close", () => upstream.destroy());
        request.pipe(upstream);
        return;
      }
      let data;
      if (request.method === "GET" && request.url === "/fixture") {
        data = devices.map(({name, address, cwd, code}) => ({name, address, cwd, code: code()}));
      } else if (request.method === "POST" && request.url === "/second-device/enable-file-access") {
        await writeFile(devices[1].remoteFileAccess, "true");
        data = {};
      } else if (request.method === "POST" && request.url === "/second-device/enable-git-access") {
        await writeFile(devices[1].remoteGitAccess, "true");
        data = {};
      } else if (request.method === "GET" && request.url === "/history/fixture") {
        data = {address: "http://127.0.0.1:" + controlPort + devicePath, code: historyDevice.code()};
      } else if (request.method === "GET" && request.url === "/models/count") {
        data = modelRequests;
      } else if (request.method === "GET" && request.url === "/previews/count") {
        data = previewRequests;
      } else if (request.method === "POST" && ["/previews/block", "/previews/allow"].includes(request.url)) {
        blockPreviews = request.url.endsWith("/block");
        if (!blockPreviews) await writeFile(historyDevice.remoteFileAccess, "true");
        data = {};
      } else if (request.method === "POST" && request.url === "/previews/revoke-file-access") {
        await writeFile(historyDevice.remoteFileAccess, "false");
        data = {};
      } else if (request.method === "POST" && request.url === "/models/hold") {
        heldModels = 0;
        modelsGate ??= new Promise(resolve => { releaseModels = resolve; });
        data = {};
      } else if (request.method === "GET" && request.url === "/models/held") {
        data = heldModels;
      } else if (request.method === "POST" && request.url === "/models/release") {
        releaseModels?.();
        releaseModels = undefined;
        modelsGate = undefined;
        data = {};
      } else if (request.method === "POST" && ["/history/long", "/history/long/update"].includes(request.url)) {
        const count = request.url.endsWith("/update") ? 37 : 36;
        await writeFile(path.join(historyDevice.deviceRoot, "ios-long-history"), String(count));
        await writeFile(path.join(historyDevice.cwd, "mock-rollout.jsonl"), `long history ${count}\n`);
        data = {};
      } else if (request.method === "POST" && request.url === "/history/long/clear") {
        releaseHistory?.();
        releaseHistory = undefined;
        historyGate = undefined;
        await rm(path.join(historyDevice.deviceRoot, "ios-long-history"), {force: true});
        await rm(path.join(historyDevice.deviceRoot, "ios-resumed-reply-finish"), {force: true});
        await writeFile(path.join(historyDevice.cwd, "mock-rollout.jsonl"), "history\n");
        data = {};
      } else if (request.method === "POST" && request.url === "/history/hold") {
        heldRevisions = [];
        if (!historyGate) historyGate = new Promise(resolve => { releaseHistory = resolve; });
        data = {};
      } else if (request.method === "GET" && request.url === "/history/held") {
        data = heldRevisions;
      } else if (request.method === "POST" && request.url === "/send/hold") {
        heldSends = 0;
        sendGate ??= new Promise(resolve => { releaseSend = resolve; });
        data = {};
      } else if (request.method === "GET" && request.url === "/send/held") {
        data = heldSends;
      } else if (request.method === "POST" && (request.url === "/send/reject" || request.url === "/send/accept")) {
        releaseSend?.(request.url === "/send/reject");
        releaseSend = undefined;
        sendGate = undefined;
        data = {};
      } else if (request.method === "POST" && request.url === "/history/update-and-release") {
        await writeFile(path.join(historyDevice.cwd, "mock-rollout.jsonl"), "history\nexternal update\n");
        releaseHistory?.();
        releaseHistory = undefined;
        historyGate = undefined;
        data = {};
      } else if (request.method === "POST" && request.url === "/run") {
        data = await startRun(devices[0]);
      } else if (request.method === "POST" && request.url === "/run/antigravity-approval") {
        data = await startRun(devices[0], {
          provider: "antigravity", prompt: "Check the Git status", fast_mode: null, permission_mode: "accept-edits",
        });
      } else if (request.method === "POST" && request.url === "/delta") {
        await writeFile(path.join(devices[0].deviceRoot, "codex-stream-next"), "");
        data = {};
      } else if (request.method === "POST" &&
                 ["/ios-short-reply-first", "/ios-short-reply-second", "/ios-short-reply-finish", "/ios-resumed-reply-finish"].includes(url.pathname)) {
        await writeFile(path.join(devices[0].deviceRoot, url.pathname.slice(1)), "");
        data = {};
      } else {
        response.writeHead(404).end();
        return;
      }
      response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(data));
    } catch (error) {
      response.writeHead(500).end(String(error));
    }
  });
  await new Promise((resolve, reject) => {
    control.once("error", reject);
    control.listen(controlPort, "127.0.0.1", resolve);
  });

  const test = launch("xcodebuild", [
    "-project", path.join(root, "ios/Naro.xcodeproj"),
    "-scheme", "Naro", "-destination", destination,
    "-derivedDataPath", path.join(root, "ios/build"),
    "-parallel-testing-enabled", "NO",
    "-only-testing:" + (process.env.NARO_IOS_TEST_SUITE ?? "NaroUITests"), "test",
  ]);
  process.exitCode = await new Promise((resolve, reject) => {
    test.once("error", reject);
    test.once("exit", (code) => resolve(code ?? 1));
  });
}

try {
  await start();
} finally {
  releaseHistory?.();
  releaseSend?.();
  releaseModels?.();
  control?.close();
  await Promise.all([...children].map(child => new Promise(resolve => {
    if (child.exitCode !== null || child.signalCode !== null) return resolve();
    child.once("exit", resolve);
    child.kill();
  })));
  await rm(temporary, {recursive: true, force: true});
}
