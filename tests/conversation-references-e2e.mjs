import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {createHmac, randomUUID} from "node:crypto";
import {access, mkdtemp, readFile, rm, writeFile} from "node:fs/promises";
import {createServer} from "node:net";
import {tmpdir} from "node:os";
import path from "node:path";
import {createInterface} from "node:readline";
import {setTimeout as delay} from "node:timers/promises";
import {fileURLToPath, pathToFileURL} from "node:url";

const readTool = "naro_read_conversation_reference";
const secretText = "Source history only available through the read tool";
const targetPrompt = "Use the previous work if it is relevant";
const queuePrompt = "Read the reference after the current reply";

async function waitFor(read, description) {
  for (let attempt = 0; attempt < 160; ++attempt) {
    const result = await read();
    if (result) return result;
    await delay(75);
  }
  throw new Error("Timed out waiting for " + description);
}

async function readThroughMcp(prompt) {
  const config = JSON.parse(process.argv[process.argv.indexOf("--mcp-config") + 1]).mcpServers.naro_orchestration;
  assert.ok(process.argv.includes("mcp__naro_orchestration__" + readTool));
  const child = spawn(config.command, config.args, {
    env: {...process.env, ...config.env}, stdio: ["pipe", "pipe", "inherit"],
  });
  try {
    const replies = createInterface({input: child.stdout})[Symbol.asyncIterator]();
    let id = 0;
    async function rpc(method, params) {
      child.stdin.write(JSON.stringify({jsonrpc: "2.0", id: ++id, method, params}) + "\n");
      const frame = JSON.parse((await replies.next()).value);
      assert.equal(frame.id, id);
      assert.ok(!frame.error, JSON.stringify(frame.error));
      return frame.result;
    }
    await rpc("initialize", {protocolVersion: "2025-06-18"});
    child.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
    const {tools} = await rpc("tools/list", {});
    const names = tools.map(tool => tool.name);
    if (prompt.includes("Team reference")) {
      assert.ok(names.includes(readTool) && names.includes("naro_task_list"));
      assert.ok(!names.includes("naro_worker_done"));
      const team = await rpc("tools/call", {name: "naro_task_list", arguments: {}});
      assert.equal(team.isError, false, team.content[0].text);
      assert.deepEqual(JSON.parse(team.content[0].text).tasks, []);
    } else {
      assert.deepEqual(names, [readTool]);
    }
    const labels = JSON.parse(prompt.slice(0, prompt.indexOf("\n\n[用户最新消息]")).split("\n").at(-1));
    const call = conversation_id => rpc("tools/call", {name: readTool, arguments: {conversation_id}});
    const blocked = await call("unattached");
    assert.equal(blocked.isError, true);
    const result = await call(labels[0].id);
    assert.equal(result.isError, false, result.content[0].text);
    const page = JSON.parse(result.content[0].text);
    assert.ok(page.turns.length <= 3);
    assert.ok(page.turns.some(turn => turn.assistant.includes(secretText)));
    const truncated = page.turns.find(turn => turn.truncated);
    assert.ok(truncated);
    const detail = await rpc("tools/call", {name: readTool, arguments: {
      conversation_id: labels[0].id, turn: truncated.turn, offset: 2000,
    }});
    assert.equal(detail.isError, false, detail.content[0].text);
    assert.match(JSON.parse(detail.content[0].text).assistant, /Later finding/);
    if (page.next_before_turn) {
      const older = await rpc("tools/call", {name: readTool, arguments: {
        conversation_id: labels[0].id, before_turn: page.next_before_turn,
      }});
      assert.equal(older.isError, false);
      const previous = JSON.parse(older.content[0].text);
      assert.ok(previous.turns.at(-1).turn < page.turns[0].turn);
    }
  } finally {
    child.stdin.end();
    child.kill();
  }
}

async function mockClaude() {
  if (process.argv.includes("--version")) {
    console.log("2.1.325 (Claude Code)");
    return;
  }
  const resume = process.argv.indexOf("--resume");
  const session_id = resume < 0 ? randomUUID() : process.argv[resume + 1];
  const send = frame => process.stdout.write(JSON.stringify(frame) + "\n");
  for await (const line of createInterface({input: process.stdin})) {
    const frame = JSON.parse(line);
    if (frame.type === "control_request") {
      send({type: "control_response", response: {subtype: "success", request_id: frame.request_id, response: {}}});
    } else if (frame.type === "user") {
      const prompt = frame.message.content.filter(block => block.type === "text").map(block => block.text).join("\n");
      send({type: "system", subtype: "init", session_id, model: "reference-fixture"});
      let result = "Fixture turn complete";
      if (prompt.includes("Record source work")) result = secretText;
      if (prompt.includes("Record source work 4")) result += "字".repeat(2400) + "Later finding";
      if (prompt.includes("Hold for queued reference")) {
        const file = path.join(process.env.NAROLINK_STATE_DIR, "release-queue");
        await waitFor(() => access(file).then(() => true, () => false), "release file");
      }
      if (prompt.startsWith("[Naro 会话引用]")) {
        assert.ok(!prompt.includes(secretText), "Source transcript must not be inserted in the prompt");
        await readThroughMcp(prompt);
        result = "Optional reference read succeeded";
      }
      send({type: "result", subtype: "success", session_id, is_error: false, result});
    }
  }
}

async function verify() {
  const state = await mkdtemp(path.join(tmpdir(), "naro-reference-test-"));
  const listener = createServer();
  await new Promise(resolve => listener.listen(0, "127.0.0.1", resolve));
  const port = listener.address().port;
  await new Promise(resolve => listener.close(resolve));
  const origin = "http://127.0.0.1:" + port;
  const host = spawn(path.resolve(process.argv[2] || "desktop/target/debug/narolink"), ["--web-only"], {
    env: {
      ...process.env, NAROLINK_STATE_DIR: state, NAROLINK_PORT: String(port),
      NAROLINK_RELAY_URL: "", NAROLINK_PUBLIC_URL: "",
      NAROLINK_CLAUDE_CLI: fileURLToPath(import.meta.url),
      NAROLINK_CODEX_CLI: path.join(state, "unavailable"),
      NAROLINK_AGY_CLI: path.join(state, "unavailable"),
      NAROLINK_GROK_CLI: path.join(state, "unavailable"),
      NAROLINK_DEEPSEEK_CLI: path.join(state, "unavailable"),
      CLAUDE_CONFIG_DIR: path.join(state, "claude"),
      NARO_REFERENCE_FIXTURE: "1",
    }, stdio: ["ignore", "ignore", "inherit"],
  });
  let cookie = "";
  const request = (route, method = "GET", body) => fetch(origin + "/api" + route, {
    method, headers: {Origin: origin, Cookie: cookie, "Content-Type": "application/json"},
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  async function api(route, method, body) {
    const response = await request(route, method, body);
    assert.ok(response.ok, `${method || "GET"} ${route} failed: ${response.status} ${response.ok ? "" : await response.text()}`);
    return response.status === 204 ? null : response.json();
  }
  async function start(prompt, options = {}) {
    return api("/runs", "POST", {provider: "claude", cwd: state, prompt, ...options});
  }
  async function finished(id) {
    const result = await waitFor(async () => {
      const report = await api("/runs/" + id);
      return report.status !== "running" ? report : null;
    }, "run " + id);
    assert.equal(result.status, "complete", result.error);
    return result;
  }
  try {
    await waitFor(() => request("/access").then(response => response.ok, () => false), "host");
    assert.equal((await request("/conversation-references")).status, 401);
    const key = await readFile(path.join(state, "pairing.key"));
    const code = String(createHmac("sha256", key).update("pair:" + Math.floor(Date.now() / 300000))
      .digest().readBigUInt64BE() % 100000000n).padStart(8, "0");
    const paired = await request("/pair", "POST", {code});
    assert.ok(paired.ok);
    cookie = paired.headers.getSetCookie()[0].split(";")[0];

    const original = await start("Record source work 1");
    const source = original.conversation_id;
    await finished(original.id);
    for (let index = 1; index < 4; ++index) {
      const run = await start("Record source work " + (index + 1), {conversation_id: source});
      await finished(run.id);
    }
    const label = {id: source, title: "Previous work"};
    await api("/conversations/" + source, "PATCH", {title: label.title, archived: true});
    const refs = {conversation_reference_ids: [source]};
    const candidate = (await api("/conversation-references")).items[0];
    assert.equal(candidate.id, source);
    assert.equal(candidate.project_id, original.project_id);
    assert.equal((await request("/runs", "POST", {
      provider: "claude", cwd: state, prompt: "Self reference", conversation_id: source, ...refs,
    })).status, 400);

    const run = await start(targetPrompt, refs);
    const destination = run.conversation_id;
    const snapshot = await finished(run.id);
    assert.equal(snapshot.prompt, targetPrompt);
    assert.deepEqual(snapshot.conversation_references, [label]);
    assert.equal(snapshot.output, "Optional reference read succeeded");
    await api("/conversations/" + destination, "PATCH", {title: "Current work"});

    const active = await start("Hold for queued reference", {conversation_id: destination});
    const route = "/runs/" + active.id + "/messages";
    await api(route, "POST", {mode: "steer", prompt: queuePrompt, ...refs});
    const queued = (await api("/runs/" + active.id)).follow_ups[0];
    assert.equal(queued.mode, "queue");
    assert.equal((await request(route + "/" + queued.id + "/steer", "POST", {})).status, 409);
    const withdrawn = await api(route + "/" + queued.id + "/withdraw", "POST", {});
    assert.deepEqual(withdrawn.conversation_references, [label]);
    await api(route, "POST", {mode: "queue", prompt: queuePrompt, ...refs});
    await writeFile(path.join(state, "release-queue"), "");
    const completed = await finished(active.id);
    assert.equal(completed.follow_ups[0].output, "Optional reference read succeeded");
    const messages = (await api("/conversations/" + destination)).transcript.messages;
    assert.deepEqual(messages.filter(message => message.conversation_references).map(message => message.text),
      [targetPrompt, queuePrompt]);
    assert.ok(!JSON.stringify(messages).includes(secretText));
    assert.equal((await api("/conversation-references/" + source)).id, source);

    const team = await api("/orchestration/teams/save", "POST", {
      name: "Reference test team",
      members: [
        {name: "Master", provider: "claude", is_manager: true},
        {name: "Reviewer", provider: "claude", is_manager: false},
      ],
    });
    const orchestration = {enabled: true, team_id: team.id};
    const teamPrompt = "Team reference on the first turn";
    const teamRun = await start(teamPrompt, {orchestration, ...refs});
    assert.equal((await finished(teamRun.id)).output, "Optional reference read succeeded");

    const teamConversation = teamRun.conversation_id;
    const release = path.join(state, "release-queue");
    await rm(release);
    const teamActive = await start("Hold for queued reference", {conversation_id: teamConversation, orchestration});
    const teamQueuePrompt = "Team reference in the next queued turn";
    await api("/runs/" + teamActive.id + "/messages", "POST", {mode: "steer", prompt: teamQueuePrompt, ...refs});
    assert.equal((await api("/runs/" + teamActive.id)).follow_ups[0].mode, "queue");
    await writeFile(release, "");
    assert.equal((await finished(teamActive.id)).follow_ups[0].output, "Optional reference read succeeded");
    const teamMessages = (await api("/conversations/" + teamConversation)).transcript.messages;
    assert.deepEqual(teamMessages.filter(message => message.conversation_references).map(message => message.text),
      [teamPrompt, teamQueuePrompt]);
    assert.ok((await api("/conversation-references")).items.some(item => item.id === teamConversation));

    if (process.env.PLAYWRIGHT_MODULE) {
      await verifyWeb({origin, cookie, request, source, title: label.title});
    } else {
      await api("/conversations/" + source, "DELETE");
    }
    assert.equal((await request("/conversation-references/" + source)).status, 404);
    assert.equal((await request("/runs", "POST", {provider: "claude", cwd: state, prompt: "Missing source", ...refs})).status, 400);
  } finally {
    if (host.exitCode === null && host.signalCode === null) {
      const exited = new Promise(resolve => host.once("exit", resolve));
      host.kill();
      await exited;
    }
    await rm(state, {recursive: true, force: true});
  }
}

async function verifyWeb({origin, cookie, request, source, title}) {
  const {chromium} = await import(pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href);
  const browser = await chromium.launch({channel: "chrome"});
  try {
    const context = await browser.newContext({serviceWorkers: "block", viewport: {width: 1280, height: 900}});
    const index = cookie.indexOf("=");
    await context.addCookies([{name: cookie.slice(0, index), value: cookie.slice(index + 1), url: origin}]);
    const page = await context.newPage();
    await page.goto(origin);
    const current = page.locator("#session-list").getByText("Current work", {exact: true});
    await current.click();
    await page.locator("#compose-tools").click();
    await page.locator("#draft-add-reference").click();
    await page.locator("#conversation-reference-search").fill("Previous work");
    await page.locator("#conversation-reference-results").getByText(title, {exact: true}).click();
    await page.locator(".draft-reference").getByText(title, {exact: true}).waitFor();
    const link = page.locator(".conversation-reference-link").first();
    await link.click();
    await page.locator("#chat-title").getByText(title, {exact: true}).waitFor();
    await current.click();
    await page.locator(".draft-reference").getByText(title, {exact: true}).waitFor();
    await page.locator(".draft-reference button").click();
    assert.equal(await page.locator(".draft-reference").count(), 0);
    assert.ok((await request("/conversations/" + source, "DELETE")).ok);
    await link.click();
    await page.locator("#composer-notice").getByText("引用的会话已删除或不可用。", {exact: true}).waitFor();
    assert.equal(await link.isDisabled(), true);
    assert.equal(await page.locator("#chat-title").textContent(), "Current work");
  } finally {
    await browser.close();
  }
}

if (process.env.NARO_REFERENCE_FIXTURE) {
  await mockClaude();
} else {
  await verify();
  console.log("Ordinary and team conversation references, optional MCP read, queue, and deletion verified");
}
