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
      name, address, cwd, deviceRoot,
      code: () => String(createHmac("sha256", key).update("pair:" + Math.floor(Date.now() / 300000))
        .digest().readBigUInt64BE() % 100000000n).padStart(8, "0"),
    };
  }));

  async function startRun(device) {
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
      }),
    });
    if (!result.ok) throw new Error(await result.text());
    return result.json();
  }

  control = http.createServer(async (request, response) => {
    try {
      let data;
      if (request.method === "GET" && request.url === "/fixture") {
        data = devices.map(({name, address, code}) => ({name, address, code: code()}));
      } else if (request.method === "POST" && request.url === "/run") {
        data = await startRun(devices[0]);
      } else if (request.method === "POST" && request.url === "/delta") {
        await writeFile(path.join(devices[0].deviceRoot, "codex-stream-next"), "");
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
    control.listen(19743, "127.0.0.1", resolve);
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
  control?.close();
  await Promise.all([...children].map(child => new Promise(resolve => {
    if (child.exitCode !== null || child.signalCode !== null) return resolve();
    child.once("exit", resolve);
    child.kill();
  })));
  await rm(temporary, {recursive: true, force: true});
}
