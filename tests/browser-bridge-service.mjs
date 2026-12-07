// End-to-end through a normal local task, a fixture Claude CLI, the real stdio MCP
// child and the real loopback API. Uses an isolated Naro state directory.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHmac } from "node:crypto";
import { createServer } from "node:net";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createInterface } from "node:readline";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { setTimeout as sleep } from "node:timers/promises";

async function mockAgent() {
  const send = (frame) => process.stdout.write(JSON.stringify(frame) + "\n");
  for await (const line of createInterface({ input: process.stdin })) {
    const frame = JSON.parse(line);
    if (frame.type === "control_request") {
      send({
        type: "control_response",
        response: {
          subtype: "success",
          request_id: frame.request_id,
          response: {},
        },
      });
    } else if (frame.type === "user") {
      const i = process.argv.indexOf("--mcp-config");
      if (i < 0) {
        send({
          type: "result",
          subtype: "success",
          is_error: false,
          result: "Auxiliary call",
        });
        continue;
      }
      const config = JSON.parse(process.argv[i + 1]).mcpServers
        .naro_orchestration;
      const child = spawn(config.command, config.args, {
        env: { ...process.env, ...config.env },
        stdio: ["pipe", "pipe", "inherit"],
      });
      try {
        const replies = createInterface({ input: child.stdout })[
          Symbol.asyncIterator
        ]();
        let next = 0;
        async function rpc(method, params) {
          child.stdin.write(
            JSON.stringify({ jsonrpc: "2.0", id: ++next, method, params }) +
              "\n",
          );
          const frame = JSON.parse((await replies.next()).value);
          assert.equal(frame.id, next);
          return frame.result;
        }
        await rpc("initialize", { protocolVersion: "2025-06-18" });
        child.stdin.write(
          '{"jsonrpc":"2.0","method":"notifications/initialized"}\n',
        );
        const { tools } = await rpc("tools/list", {});
        assert.equal(tools.length, 6);
        assert.ok(tools.every((t) => t.name.startsWith("naro_browser_")));
        async function call(name, args) {
          const out = await rpc("tools/call", { name, arguments: args });
          assert.equal(out.isError, false);
          return JSON.parse(out.content[0].text);
        }
        const { lease } = await call("naro_browser_status", {});
        assert.deepEqual(
          await call("naro_browser_click", { lease, selector: "submit-order" }),
          { performed: true },
        );
        send({
          type: "result",
          subtype: "success",
          is_error: false,
          result: "Browser MCP verified",
        });
      } finally {
        child.stdin.end();
        child.kill();
      }
    }
  }
}
async function verify() {
  const root = await mkdtemp(path.join(tmpdir(), "naro-browser-test-"));
  const socket = createServer();
  await new Promise((r) => socket.listen(0, "127.0.0.1", r));
  const port = socket.address().port;
  await new Promise((r) => socket.close(r));
  const base = "http://127.0.0.1:" + port;
  const cli = fileURLToPath(import.meta.url);
  const host = spawn(
    path.resolve(process.argv[2] || "desktop/target/debug/narolink"),
    ["--web-only"],
    {
      env: {
        ...process.env,
        NAROLINK_STATE_DIR: root,
        NAROLINK_PORT: String(port),
        NAROLINK_RELAY_URL: "",
        NAROLINK_PUBLIC_URL: "",
        NAROLINK_CLAUDE_CLI: cli,
        NAROLINK_AGY_CLI: cli,
        NAROLINK_CODEX_CLI: cli,
        NARO_BROWSER_TEST_CLI: "1",
        CLAUDE_CONFIG_DIR: path.join(root, "claude"),
        CODEX_HOME: path.join(root, "codex"),
        ANTIGRAVITY_DATA_DIR: path.join(root, "agy"),
      },
      stdio: "ignore",
    },
  );
  let cookie = "";
  async function post(route, body, headers = {}) {
    return fetch(base + route, {
      method: "POST",
      headers: {
        Origin: base,
        "Content-Type": "application/json",
        Cookie: cookie,
        ...headers,
      },
      body: JSON.stringify(body),
    });
  }
  try {
    for (let i = 0; i < 100; i++) {
      if (
        await fetch(base + "/api/access").then(
          (r) => r.ok,
          () => false,
        )
      )
        break;
      await sleep(100);
    }
    assert.equal((await fetch(base + "/api/local/browser")).status, 401);
    // Only the ephemeral test host's own key, as in tests/e2e.mjs.
    const key = await readFile(path.join(root, "pairing.key"));
    const code = String(
      createHmac("sha256", key)
        .update("pair:" + Math.floor(Date.now() / 300000))
        .digest()
        .readBigUInt64BE() % 100000000n,
    ).padStart(8, "0");
    const paired = await post("/api/pair", { code });
    assert.ok(paired.ok);
    cookie = paired.headers.getSetCookie()[0].split(";")[0];
    const site = "https://orders.example";
    const invite = await fetch(base + "/api/local/browser/invite", {
      method: "POST",
      headers: { Origin: base, Cookie: cookie },
      body: new URLSearchParams({ site }),
    });
    assert.ok(invite.ok);
    const ticket = (await invite.text()).match(/<code>([a-f0-9-]+)<\/code>/)[1];
    let secret = ticket;
    async function exchange(msg) {
      const r = await post("/api/local/browser-extension", msg, {
        Cookie: "",
        Origin: "chrome-extension://fjgbiifcfbeaggdcjnheekfneipdcnia",
        Authorization: "Bearer " + secret,
      });
      assert.ok(r.ok, "extension response " + r.status);
      return r.json();
    }
    secret = (await exchange({ action: "pair", site })).secret;
    const r = await post("/api/runs", {
      provider: "claude",
      cwd: root,
      prompt: "Browser bridge fixture",
      images: [],
    });
    assert.ok(r.ok, "task creation " + r.status);
    const run = await r.json();
    let clicks = 0;
    for (let i = 0; i < 200; i++) {
      const job = await exchange({ action: "poll" });
      if (job) {
        assert.equal(job.op, "click");
        assert.equal(job.selector, "submit-order");
        // Browser UI tests separately exercise the actual human confirmation.
        await exchange({ action: "claim", id: job.id });
        clicks++;
        await exchange({
          action: "finish",
          id: job.id,
          result: { performed: true },
        });
      }
      const state = await (
        await fetch(base + "/api/runs/" + run.id, {
          headers: { Cookie: cookie },
        })
      ).json();
      if (state.status !== "running") {
        assert.equal(clicks, 1, state.error || state.output);
        assert.match(
          state.output,
          /Browser MCP verified/,
          state.error ||
            JSON.stringify({ status: state.status, activity: state.activity }),
        );
        return;
      }
      await sleep(100);
    }
    throw Error("normal task did not complete");
  } finally {
    const exited = new Promise((r) => host.once("exit", r));
    if (host.exitCode === null && host.signalCode === null) {
      host.kill();
      await exited;
    }
    await rm(root, { recursive: true, force: true });
  }
}
if (process.env.NARO_BROWSER_TEST_CLI) await mockAgent();
else {
  await verify();
  console.log("Normal task → CLI → stdio MCP → loopback bridge verified");
}
