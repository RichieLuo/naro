import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {createHmac, randomUUID} from "node:crypto";
import {chmod, mkdir, mkdtemp, readFile, rm, writeFile} from "node:fs/promises";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import {fileURLToPath, pathToFileURL} from "node:url";

const testDir = path.dirname(fileURLToPath(import.meta.url));
const project = path.resolve(testDir, "..");
const exe = path.resolve(process.argv[2] ?? path.join(project, "desktop", "target", "debug", "narolink"));
const root = await mkdtemp(path.join(os.tmpdir(), "naro-multi-engine-e2e-"));
const workspace = path.join(root, "repo");
const stateDir = path.join(root, "state");
const nativeDir = path.join(root, "native");
const logPath = path.join(nativeDir, "multi.jsonl");
const fixturePng = await readFile(path.join(project, "web", "public", "icons", "180.png"));

await Promise.all([
  mkdir(workspace, {recursive: true}),
  mkdir(stateDir, {recursive: true}),
  mkdir(nativeDir, {recursive: true}),
]);
await writeFile(path.join(nativeDir, "codex-rollout.jsonl"), JSON.stringify({
  type: "turn_context", payload: {turn_id: "t0", model: "gpt-5.4"},
}) + "\n");

// Standalone mock CLI supporting Codex, Claude Code, and Antigravity native protocols.
const mockCliPath = path.join(root, "mock-multi-cli.mjs");
await writeFile(mockCliPath, `#!/usr/bin/env node
import {createInterface} from 'node:readline';
import {appendFileSync, existsSync, mkdirSync, readFileSync} from 'node:fs';
import {randomUUID} from 'node:crypto';
const args = process.argv.slice(2);
const provider = args.includes('app-server') ? 'codex' : args.includes('acp') ? 'antigravity' : 'claude';
const log = value => appendFileSync(process.env.CODEX_HOME + '/multi.jsonl', JSON.stringify({provider, ...value}) + '\\n');
const send = value => process.stdout.write(JSON.stringify(value) + '\\n');
const rpc = (frame, result) => send({id: frame.id, result});
const notify = (method, params) => send({method, params});
const arg = name => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : null; };
log({args, cwd: process.cwd()});
if (args.includes('--version')) {
  console.log(provider === 'codex' ? 'codex-cli 0.169.0 (MOCK)' : '2.1.325 (MOCK)');
  process.exit(0);
}
if (args.includes('agents')) { console.log('[]'); process.exit(0); }
let sid = arg('--resume') || (provider === 'codex' ? 'codex-' + randomUUID() : provider === 'antigravity' ? 'agy-' + randomUUID() : randomUUID());
const codexRollout = process.env.CODEX_HOME + '/codex-rollout.jsonl';
const alternatePrompt = 'Continue this conversation with another model';
const alternateReply = 'Codex used the alternate model.';
let codexModel = 'gpt-5.4';
const nativeAgyID = 'agy-native-models';
const nativeAgyPath = process.env.CODEX_HOME + '/native-agy-models.jsonl';
const nativeAgyTurns = () => existsSync(nativeAgyPath)
  ? readFileSync(nativeAgyPath, 'utf8').split('\\n').filter(Boolean).map(line => JSON.parse(line)) : [];
let agyModel = 'agy-pro';
const finishWhenReleased = (prompt, finish) => {
  if (!prompt.includes('HOLD_LIVE_REPLY') || existsSync(process.env.CODEX_HOME + '/release-' + provider)) {
    finish();
  } else {
    setTimeout(() => finishWhenReleased(prompt, finish), 20);
  }
};
const finishClaude = (prompt) => {
  const projDir = process.env.CLAUDE_CONFIG_DIR + '/projects/test';
  mkdirSync(projDir, {recursive: true});
  appendFileSync(projDir + '/' + sid + '.jsonl', JSON.stringify({
    uuid: randomUUID(), type: 'user', cwd: process.cwd(), sessionId: sid, message: {content: prompt}
  }) + '\\n');
  appendFileSync(projDir + '/' + sid + '.jsonl', JSON.stringify({
    uuid: randomUUID(), type: 'assistant', cwd: process.cwd(), sessionId: sid,
    message: {model: arg('--model') || 'claude-sonnet-4-6', content: [{type: 'text', text: 'Claude completed: ' + prompt.slice(-40)}]}
  }) + '\\n');
  send({type: 'system', subtype: 'init', session_id: sid, model: arg('--model') || 'claude-sonnet-4-6',
    permissionMode: arg('--permission-mode') || 'default'});
  send({type: 'assistant', session_id: sid, message: {model: arg('--model') || 'claude-sonnet-4-6',
    content: [{type: 'text', text: 'Claude completed: ' + prompt.slice(-40)}]}});
  finishWhenReleased(prompt, () => {
    send({type: 'result', subtype: 'success', session_id: sid, is_error: false, result: 'Claude completed'});
    process.exit(0);
  });
};
let pendingApproval = null;
const rl = createInterface({input: process.stdin, crlfDelay: Infinity});
rl.on('line', line => {
  if (!line.trim()) return;
  const frame = JSON.parse(line);
  log({frame});
  if (provider === 'claude') {
    if (frame.type === 'control_request') {
      send({type: 'control_response', response: {subtype: 'success', request_id: frame.request_id, response: {
        models: [{value: 'claude-sonnet-4-6', displayName: 'Claude Sonnet 4.6', supportsEffort: true, supportedEffortLevels: ['low', 'high'], supportsFastMode: true}],
      }}});
      return;
    }
    if (frame.type === 'user') {
      const content = frame.message?.content;
      const text = Array.isArray(content) ? content.filter(b => b.type === 'text').map(b => b.text).join('\\n') : String(content || '');
      finishClaude(text);
    }
    return;
  }
  if (provider === 'codex') {
    if (frame.method === 'initialize') return rpc(frame, {userAgent: 'mock-codex'});
    if (frame.method === 'config/read') return rpc(frame, {config: {}});
    if (frame.method === 'configRequirements/read') return rpc(frame, {requirements: null});
    if (frame.method === 'collaborationMode/list') return rpc(frame, {data: [{mode: 'default', name: 'Default'}, {mode: 'plan', name: 'Plan'}]});
    if (frame.method === 'project/list') return rpc(frame, {data: []});
    if (frame.method === 'model/list') return rpc(frame, {data: [
      {id: 'gpt-5.4', displayName: 'GPT-5.4', isDefault: true, supportedReasoningEfforts: [{reasoningEffort: 'medium'}, {reasoningEffort: 'high'}], defaultReasoningEffort: 'medium'},
    ]});
    if (frame.method === 'thread/list') {
      if (frame.params?.parentThreadId) return rpc(frame, {data: []});
      return rpc(frame, {data: [
        {id: 'codex-hist-1', name: 'Existing Codex Task', cwd: process.env.NAROLINK_TEST_WORKSPACE, path: codexRollout,
          updatedAt: 1700000000, model: 'gpt-5.4', preview: 'Start auth fix'},
      ]});
    }
    if (frame.method === 'thread/turns/list') {
      return rpc(frame, {data: [{id: 't0', status: 'completed', startedAt: 1700000000, completedAt: 1700000004}]});
    }
    if (frame.method === 'thread/items/list') {
      const usedAlternate = readFileSync(codexRollout, 'utf8').includes('"alternate-turn"');
      return rpc(frame, {data: [
        ...(usedAlternate ? [
          {turnId: 'alternate-turn', item: {type: 'agentMessage', id: 'a1', phase: 'final_answer', text: alternateReply}},
          {turnId: 'alternate-turn', item: {type: 'userMessage', id: 'u1', content: [{type: 'text', text: alternatePrompt}]}},
        ] : []),
        {turnId: 't0', item: {type: 'agentMessage', id: 'a0', phase: 'final_answer', text: 'Codex finished initial patch.'}},
        {turnId: 't0', item: {type: 'userMessage', id: 'u0', content: [{type: 'text', text: 'Start auth fix'}]}},
      ]});
    }
    if (frame.method === 'thread/read') {
      return rpc(frame, {thread: {
        id: frame.params.threadId, name: 'Existing Codex Task', cwd: process.env.NAROLINK_TEST_WORKSPACE,
        updatedAt: 1700000000, model: 'gpt-5.4',
        turns: [{
          id: 't0', status: 'completed',
          items: [
            {type: 'userMessage', id: 'u0', content: [{type: 'text', text: 'Start auth fix'}]},
            {type: 'agentMessage', id: 'a0', text: 'Codex finished initial patch.'},
          ],
        }],
      }});
    }
    if (frame.method === 'thread/start') return rpc(frame, {thread: {id: sid, model: 'gpt-5.4'}, model: 'gpt-5.4', approvalPolicy: frame.params?.approvalPolicy, sandbox: {type: 'workspaceWrite'}});
    if (frame.method === 'thread/resume') {
      sid = frame.params.threadId;
      codexModel = frame.params.model || 'gpt-5.4';
      return rpc(frame, {thread: {id: sid, model: codexModel}, model: codexModel, approvalPolicy: frame.params?.approvalPolicy, sandbox: {type: 'workspaceWrite'}});
    }
    if (frame.method === 'turn/start') {
      const text = (frame.params?.input || []).filter(i => i.type === 'text').map(i => i.text).join('\\n');
      if (text === alternatePrompt) {
        const turnId = 'alternate-turn';
        appendFileSync(codexRollout, JSON.stringify({
          type: 'turn_context', payload: {turn_id: turnId, model: codexModel},
        }) + '\\n');
        rpc(frame, {turn: {id: turnId}});
        notify('turn/started', {threadId: sid, turn: {id: turnId}});
        notify('item/completed', {threadId: sid, item: {id: 'a1', type: 'agentMessage', text: alternateReply}});
        notify('turn/completed', {threadId: sid, turn: {id: turnId, status: 'completed'}});
        return;
      }
      rpc(frame, {turn: {id: 'turn-1'}});
      notify('turn/started', {threadId: sid, turn: {id: 'turn-1'}});
      if (text.includes('NEED_APPROVAL')) {
        pendingApproval = {id: 'apr-1', text};
        send({id: 'apr-1', method: 'item/commandExecution/requestApproval', params: {
          threadId: sid, turnId: 'turn-1', command: 'echo verify', availableDecisions: ['accept', 'decline'],
        }});
        return;
      }
      notify('item/completed', {threadId: sid, item: {id: 'answer', type: 'agentMessage', text: 'Codex replied: ' + text.slice(-30)}});
      notify('turn/completed', {threadId: sid, turn: {id: 'turn-1', status: 'completed'}});
      return;
    }
    if (frame.id && pendingApproval && String(frame.id) === pendingApproval.id) {
      const text = pendingApproval.text;
      pendingApproval = null;
      notify('item/completed', {threadId: sid, item: {id: 'answer', type: 'agentMessage', text: 'Codex approved reply: ' + text.slice(-30)}});
      notify('turn/completed', {threadId: sid, turn: {id: 'turn-1', status: 'completed'}});
      return;
    }
    return;
  }
  if (provider === 'antigravity') {
    const agyOptions = () => [
      {id: 'model', category: 'model', currentValue: agyModel,
        options: [{value: 'agy-pro', name: 'Agy Pro'}, {value: 'agy-fast', name: 'Agy Fast'}]},
      {id: 'mode', category: 'mode', currentValue: 'default', options: [
        {value: 'default', name: '需要批准'}, {value: 'accept-edits', name: '允许编辑'}
      ]},
    ];
    if (frame.method === 'initialize') return rpc(frame, {protocolVersion: 1, agentCapabilities: {loadSession: true}});
    if (frame.method === 'session/list') return rpc(frame, {sessions: existsSync(nativeAgyPath)
      ? [{sessionId: nativeAgyID, cwd: process.env.NAROLINK_TEST_WORKSPACE, title: 'Native model history'}] : []});
    if (frame.method === 'session/new') {
      return rpc(frame, {sessionId: sid, configOptions: agyOptions()});
    }
    if (frame.method === 'session/resume') {
      sid = frame.params.sessionId;
      if (sid === nativeAgyID) agyModel = nativeAgyTurns().at(-1).model;
      return rpc(frame, {sessionId: sid, configOptions: agyOptions()});
    }
    if (frame.method === 'session/load' && frame.params.sessionId === nativeAgyID) {
      const turns = nativeAgyTurns();
      agyModel = turns.at(-1).model;
      for (const {prompt, reply} of turns) {
        for (const [sessionUpdate, text] of [['user_message_chunk', prompt], ['agent_message_chunk', reply]]) {
          notify('session/update', {sessionId: nativeAgyID, update: {sessionUpdate, content: {type: 'text', text}}});
        }
      }
      return rpc(frame, {configOptions: agyOptions()});
    }
    if (frame.method === 'session/set_config_option' || frame.method === 'session/set_model') {
      if (frame.params.configId === 'model') agyModel = frame.params.value;
      return rpc(frame, {configOptions: agyOptions()});
    }
    if (frame.method === 'session/prompt') {
      const text = (frame.params?.prompt || []).filter(p => p.type === 'text').map(p => p.text).join('\\n');
      const reply = sid === nativeAgyID ? 'Same answer' : 'Antigravity replied: ' + text.slice(-30);
      if (sid === nativeAgyID) {
        appendFileSync(nativeAgyPath, JSON.stringify({prompt: text, reply, model: agyModel}) + '\\n');
      }
      notify('session/update', {sessionId: sid, update: {sessionUpdate: 'agent_message_chunk', content: {type: 'text', text: reply}}});
      finishWhenReleased(text, () => rpc(frame, {stopReason: 'end_turn'}));
      return;
    }
  }
});
`);
await chmod(mockCliPath, 0o755);

async function reservePort() {
  const srv = net.createServer();
  await new Promise(resolve => srv.listen(0, "127.0.0.1", resolve));
  const port = srv.address().port;
  await new Promise(resolve => srv.close(resolve));
  return port;
}
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function waitFor(read, valid, label, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  let lastVal;
  while (Date.now() < deadline) {
    try {
      const val = await read();
      lastVal = val;
      if (valid(val)) return val;
    } catch (err) {
      if (Date.now() >= deadline) throw err;
    }
    await sleep(80);
  }
  throw new Error("Timed out waiting for " + label + " (last=" + JSON.stringify(lastVal) + ")");
}

const port = await reservePort();
const origin = `http://127.0.0.1:${port}`;
let host = null;

function startHost() {
  const child = spawn(exe, ["--web-only"], {
    stdio: ["ignore", "ignore", "pipe"],
    env: {
      ...process.env,
      NAROLINK_PORT: String(port),
      NAROLINK_STATE_DIR: stateDir,
      NAROLINK_PUBLIC_URL: "",
      NAROLINK_RELAY_URL: "",
      NAROLINK_RELAY_TOKEN: "",
      NAROLINK_DEVICE_NAME: "MultiEngineHost",
      NAROLINK_CODEX_CLI: mockCliPath,
      NAROLINK_CLAUDE_CLI: mockCliPath,
      NAROLINK_AGY_CLI: mockCliPath,
      NAROLINK_TEST_WORKSPACE: workspace,
      CLAUDE_CONFIG_DIR: nativeDir,
      CODEX_HOME: nativeDir,
      ANTIGRAVITY_DATA_DIR: nativeDir,
    },
  });
  child.stderr.on("data", d => process.stderr.write(d));
  host = child;
  return child;
}

async function stopHost() {
  if (!host || host.exitCode !== null) return;
  const exiting = new Promise(resolve => host.once("exit", resolve));
  host.kill("SIGTERM");
  await exiting;
  host = null;
}

function makeClient() {
  let cookie = "";
  return {
    cookie: () => cookie,
    async pair(code) {
      const res = await fetch(origin + "/api/pair", {
        method: "POST",
        headers: {Origin: origin, "Content-Type": "application/json"},
        body: JSON.stringify({code}),
      });
      assert.equal(res.status, 200, "pair should succeed: " + await res.clone().text());
      cookie = res.headers.get("set-cookie").split(";")[0];
      return res.json();
    },
    async get(route) {
      const res = await fetch(origin + route, {headers: {Cookie: cookie}});
      assert.ok(res.ok, `GET ${route} failed: ${res.status} ${await res.clone().text()}`);
      return res.json();
    },
    async post(route, body) {
      const res = await fetch(origin + route, {
        method: "POST",
        headers: {Origin: origin, Cookie: cookie, "Content-Type": "application/json"},
        body: JSON.stringify(body),
      });
      return {status: res.status, ok: res.ok, text: await res.text()};
    },
  };
}

async function pairingCode() {
  const key = await waitFor(() => readFile(path.join(stateDir, "pairing.key")), buf => buf.length === 32, "pairing.key");
  const slot = Math.floor(Date.now() / 300000);
  return String(createHmac("sha256", key).update("pair:" + slot).digest().readBigUInt64BE() % 100000000n).padStart(8, "0");
}

async function readLog() {
  const raw = await readFile(logPath, "utf8").catch(() => "");
  return raw.split("\n").filter(Boolean).map(line => JSON.parse(line));
}

try {
  // 1. Start host #1 and pair TWO independent clients (Client A & Client B).
  startHost();
  const code = await pairingCode();
  await waitFor(() => fetch(origin + "/api/access").then(r => r.json()), v => v && "paired" in v, "host ready");
  const clientA = makeClient();
  const clientB = makeClient();
  await clientA.pair(code);
  await clientB.pair(code);

  // Verify existing historical Codex session is visible & opens cleanly.
  const initialCodex = await clientA.get("/api/sessions/codex");
  assert.equal(initialCodex.sessions.length, 1);
  assert.equal(initialCodex.sessions[0].id, "codex-hist-1");
  assert.equal(initialCodex.sessions[0].conversation_id, undefined,
    "importing a native session leaves it ungrouped");
  const histDetail = await clientA.get("/api/sessions/codex/codex-hist-1");
  assert.equal(histDetail.transcript.messages.length, 2);

  // A conversation anchor is sufficient to switch models within the original engine.
  // The host must not silently create a native session when session_id is omitted.
  const beforeModelSwitch = (await readLog()).length;
  const modelSwitch = await clientA.post("/api/runs", {
    provider: "codex",
    conversation_provider: "codex",
    conversation_session_id: "codex-hist-1",
    client_message_id: randomUUID(),
    cwd: workspace,
    model: "gpt-5.4-mini",
    prompt: "Continue this conversation with another model",
    images: [],
  });
  assert.equal(modelSwitch.status, 200, modelSwitch.text);
  const modelSwitchRun = JSON.parse(modelSwitch.text);
  const modelSwitchDone = await waitFor(() => clientA.get("/api/runs/" + modelSwitchRun.id),
    s => s.status !== "running", "same-engine model switch complete");
  assert.equal(modelSwitchDone.status, "complete", JSON.stringify(modelSwitchDone));
  assert.equal(modelSwitchDone.session_id, "codex-hist-1", "switching models must preserve the native session");
  assert.equal(modelSwitchDone.replies[0].model, "gpt-5.4-mini");
  const modelSwitchLog = (await readLog()).slice(beforeModelSwitch);
  assert.ok(modelSwitchLog.some(row => row.frame?.method === "thread/resume"
    && row.frame.params.threadId === "codex-hist-1" && row.frame.params.model === "gpt-5.4-mini"),
  "the selected model must be applied while resuming the original thread");
  assert.ok(!modelSwitchLog.some(row => row.frame?.method === "thread/start"),
    "switching models must not start a new thread");
  const sameEngineSessions = (await clientA.get("/api/sessions/codex")).sessions;
  assert.equal(sameEngineSessions.length, 1,
    "switching models must not add a sidebar session");
  assert.equal(sameEngineSessions[0].conversation_id, undefined,
    "switching models within one engine leaves the session ungrouped");
  const modelHistory = (await clientA.get("/api/sessions/codex/codex-hist-1?refresh=true")).transcript;
  assert.deepEqual(modelHistory.messages.filter(message => message.role === "assistant").map(message => message.model),
    ["gpt-5.4", "gpt-5.4-mini"]);

  // 2. Client A switches to Claude Code on the existing Codex session with an attached PNG image!
  const cmid1 = randomUUID();
  const claudeReq = {
    provider: "claude",
    conversation_provider: "codex",
    conversation_session_id: "codex-hist-1",
    client_message_id: cmid1,
    cwd: workspace,
    model: "claude-sonnet-4-6",
    prompt: "HOLD_LIVE_REPLY Continue in Claude with screenshot",
    images: [{name: "shot.png", data: fixturePng.toString("base64")}],
  };
  const r1 = await clientA.post("/api/runs", claudeReq);
  assert.equal(r1.status, 200, r1.text);
  const run1 = JSON.parse(r1.text);
  assert.equal(run1.provider, "codex");
  assert.equal(run1.active_provider, "claude");
  const historyRoute = "/api/sessions/codex/codex-hist-1";
  await waitFor(() => clientA.get("/api/runs/" + run1.id),
    s => s.status === "running" && s.replies?.at(-1)?.text.includes("with screenshot"), "Claude live reply");
  const claudeActive = (await clientB.get(historyRoute)).active;
  assert.equal(claudeActive?.id, run1.id);
  assert.equal(claudeActive.active_provider, "claude");
  await writeFile(path.join(nativeDir, "release-claude"), "");
  const done1 = await waitFor(() => clientA.get("/api/runs/" + run1.id), s => s.status !== "running", "claude turn complete");
  assert.equal(done1.status, "complete", JSON.stringify(done1));

  // Retry deduplication over HTTP: submitting same client_message_id returns same run id!
  const r1Dup = await clientA.post("/api/runs", claudeReq);
  assert.equal(r1Dup.status, 200, r1Dup.text);
  assert.equal(JSON.parse(r1Dup.text).id, run1.id);

  // Sidebar shows 1 unified record under Codex; secondary Claude session is hidden!
  const codexList1 = await clientB.get("/api/sessions/codex");
  const claudeList1 = await clientB.get("/api/sessions/claude");
  assert.equal(codexList1.sessions.length, 1);
  assert.deepEqual(codexList1.sessions[0].linked_providers, ["codex", "claude"]);
  const conversationId = codexList1.sessions[0].conversation_id;
  assert.ok(conversationId, "the first cross-engine send creates a Naro group");
  assert.equal(claudeList1.sessions.length, 0, "secondary Claude native session must be hidden from sidebar");
  const reopenedCodex = await clientB.get(historyRoute + "?refresh=true");
  assert.equal(reopenedCodex.session.conversation_id, conversationId);
  assert.ok(reopenedCodex.transcript.messages.some(message => message.role === "user" && message.text === "Start auth fix"));
  assert.ok(reopenedCodex.transcript.messages.some(message =>
    message.role === "assistant" && message.provider === "claude" && message.text.includes("with screenshot")),
  "reopening the original Codex row must retain the Claude reply");

  // 3. Cross-client continuation: Client B opens the SAME conversation and switches back to Codex (with approval) + queues Antigravity!
  const detailB = await clientB.get("/api/sessions/codex/codex-hist-1?refresh=true");
  assert.equal(detailB.transcript.messages.filter(m => m.role === "assistant").length, 3);
  assert.equal(detailB.transcript.messages.filter(m => m.role === "assistant").at(-1).provider, "claude");
  assert.ok(detailB.transcript.revision);
  const revalidate = "/api/sessions/codex/codex-hist-1?since=" + encodeURIComponent(detailB.transcript.revision);
  assert.equal((await clientB.get(revalidate)).transcript, null);

  const claudeSession = detailB.session.bindings.claude;
  const r2 = await clientB.post("/api/runs", {
    provider: "codex",
    conversation_provider: "claude",
    conversation_session_id: claudeSession,
    client_message_id: randomUUID(),
    cwd: workspace,
    model: "gpt-5.4",
    permission_mode: "request-approval",
    prompt: "NEED_APPROVAL finish auth patch in Codex",
    images: [],
  });
  assert.equal(r2.status, 200, r2.text);
  const run2 = JSON.parse(r2.text);
  const waiting = await waitFor(() => clientB.get("/api/runs/" + run2.id), s => Boolean(s.approval), "codex approval");
  assert.equal((await clientA.get(revalidate)).active?.id, run2.id);
  const linkedHistory = await clientA.get("/api/sessions/claude/" + encodeURIComponent(claudeSession));
  assert.equal(linkedHistory.session.id, "codex-hist-1");
  assert.equal(linkedHistory.session.conversation_id, conversationId,
    "a grouped native session resolves to its existing Naro group");
  assert.equal(linkedHistory.active?.id, run2.id, "linked history must find the current run using the canonical conversation");
  assert.equal(linkedHistory.active.active_provider, "codex");

  // Queue an Antigravity follow-up while Codex is waiting on approval (sendMode=steer must be forced to queue!).
  const q1 = await clientB.post(`/api/runs/${run2.id}/messages`, {
    provider: "antigravity",
    mode: "steer",
    client_message_id: randomUUID(),
    prompt: "HOLD_LIVE_REPLY Antigravity final review",
    model: "agy-pro",
    images: [],
  });
  assert.equal(q1.status, 204, q1.text);
  const snapWithQueue = await clientB.get("/api/runs/" + run2.id);
  assert.equal(snapWithQueue.follow_ups.length, 1);
  assert.equal(snapWithQueue.follow_ups[0].mode, "queue");
  assert.equal(snapWithQueue.follow_ups[0].provider, "antigravity");

  // Approve Codex turn -> Codex finishes, then Antigravity runs automatically!
  const apr = await clientB.post(`/api/runs/${run2.id}/approval`, {approval_id: waiting.approval.id, option_id: "accept"});
  assert.equal(apr.status, 204, apr.text);
  const queuedReply = await waitFor(() => clientA.get("/api/runs/" + run2.id),
    s => s.status === "running" && s.replies?.at(-1)?.text.includes("Antigravity final review"), "Antigravity live reply");
  assert.equal(queuedReply.replies.at(-1).after, snapWithQueue.follow_ups[0].id);
  assert.equal(queuedReply.replies.at(-1).provider, "antigravity");
  const queuedActive = (await clientB.get(historyRoute)).active;
  assert.equal(queuedActive?.id, run2.id);
  assert.equal(queuedActive.active_provider, "antigravity");
  await writeFile(path.join(nativeDir, "release-antigravity"), "");
  const done2 = await waitFor(() => clientB.get("/api/runs/" + run2.id), s => s.status !== "running", "codex + queued agy complete");
  assert.equal(done2.status, "complete", JSON.stringify(done2));
  const updated = await clientB.get(revalidate);
  assert.equal(updated.active, null);
  assert.notEqual(updated.transcript.revision, detailB.transcript.revision);
  assert.equal(updated.transcript.messages.filter(m => m.role === "assistant").length, 5);

  // 4. Restart host cleanly! Verify persisted associations, unified transcript, and Antigravity resume!
  await stopHost();
  startHost();
  await waitFor(() => fetch(origin + "/api/access").then(r => r.json()), v => v && "paired" in v, "restarted host ready");

  const restoredSessions = await clientA.get("/api/sessions/codex");
  assert.equal(restoredSessions.sessions.length, 1);
  assert.equal(restoredSessions.sessions[0].conversation_id, conversationId);
  assert.deepEqual(Object.keys(restoredSessions.sessions[0].bindings).sort(), ["antigravity", "claude", "codex"]);
  const agySid = restoredSessions.sessions[0].bindings.antigravity;

  const restoredDetail = await clientA.get("/api/sessions/codex/codex-hist-1?refresh=true");
  const asstProviders = restoredDetail.transcript.messages.filter(m => m.role === "assistant").map(m => m.provider);
  assert.deepEqual(asstProviders, ["codex", "codex", "claude", "codex", "antigravity"]);

  // Resume Antigravity after restart and verify session/resume used persisted agySid!
  const logBeforeResume = (await readLog()).length;
  const r3 = await clientA.post("/api/runs", {
    provider: "antigravity",
    conversation_provider: "codex",
    conversation_session_id: "codex-hist-1",
    client_message_id: randomUUID(),
    cwd: workspace,
    model: "agy-pro",
    prompt: "Follow up after host restart",
    images: [],
  });
  assert.equal(r3.status, 200, r3.text);
  const run3 = JSON.parse(r3.text);
  const done3 = await waitFor(() => clientA.get("/api/runs/" + run3.id), s => s.status !== "running", "agy post-restart complete");
  assert.equal(done3.status, "complete", JSON.stringify(done3));
  const postLog = (await readLog()).slice(logBeforeResume);
  assert.ok(
    postLog.some(row => row.provider === "antigravity" && row.frame?.method === "session/resume" && row.frame?.params?.sessionId === agySid),
    "Antigravity must resume its persisted native session after restart",
  );

  // 5. Bonus: open the live Web UI against this REAL Rust host in Playwright and verify rendering + model panel switching!
  if (process.env.PLAYWRIGHT_MODULE) {
    const {chromium} = await import(pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href);
    const browser = await chromium.launch({headless: true, channel: "chrome"});
    try {
      const ctx = await browser.newContext({viewport: {width: 1280, height: 900}, serviceWorkers: "block"});
      const [cookieName, cookieVal] = clientA.cookie().split("=");
      await ctx.addCookies([{name: cookieName, value: cookieVal, url: origin}]);
      const page = await ctx.newPage();
      page.setDefaultTimeout(8000);
      const pageErrors = [];
      page.on("pageerror", err => pageErrors.push(err.message));
      await page.goto(origin + "/");
      await page.locator("#workspace").waitFor({state: "visible"});
      await page.locator("#session-list .session").first().waitFor();
      assert.equal(await page.locator("#session-list .session").count(), 1);
      await page.locator("#session-list .session").first().click();
      const changes = page.locator("#messages .model-change");
      await changes.getByText("模型已从 GPT-5.4 切换为 gpt-5.4-mini", {exact: true}).waitFor();
      await changes.getByText("模型已从 gpt-5.4-mini 切换为 Claude Sonnet 4.6", {exact: true}).waitFor();
      await changes.getByText("模型已从 GPT-5.4 切换为 Agy Pro", {exact: true}).waitFor();
      assert.equal(await changes.count(), 4);
      assert.equal(await page.locator(".message-meta").count(), 0);
      await page.locator("#models").click();
      await page.locator('.model-engine-choice[data-engine="codex"]').waitFor();
      await page.locator('.model-engine-choice[data-engine="claude"]').waitFor();
      await page.locator('.model-engine-choice[data-engine="antigravity"]').waitFor();
      await page.locator('.model-engine-choice[data-engine="codex"]').click();
      await page.locator("#model-options .model-list-section .model-choice").first().waitFor();
      const codexSummary = await page.locator("#model-summary").textContent();
      assert.match(codexSummary, /GPT-5\.4/);
      assert.doesNotMatch(codexSummary, /Codex/);
      assert.deepEqual(pageErrors, []);
      await ctx.close();
    } finally {
      await browser.close();
    }
  }

  // ACP history only includes the current model. Naro recovers the model of each
  // observed turn, including repeated prompts with an identical response.
  const repeatedPrompt = "Repeat this exact request";
  await writeFile(path.join(nativeDir, "native-agy-models.jsonl"),
    JSON.stringify({prompt: repeatedPrompt, reply: "Same answer", model: "agy-pro"}) + "\n");
  const nativeAgyHistory = "/api/sessions/antigravity/agy-native-models";
  const nativeHistoryModels = async () => (await clientA.get(nativeAgyHistory + "?refresh=true"))
    .transcript.messages.filter(message => message.role === "assistant").map(message => message.model);
  await clientA.get("/api/sessions/antigravity?refresh=true");
  assert.deepEqual(await nativeHistoryModels(), ["agy-pro"]);
  const agySwitch = await clientA.post("/api/runs", {
    provider: "antigravity",
    conversation_provider: "antigravity",
    conversation_session_id: "agy-native-models",
    model: "agy-fast",
    prompt: repeatedPrompt,
    cwd: workspace,
  });
  assert.equal(agySwitch.status, 200, agySwitch.text);
  const agySwitchId = JSON.parse(agySwitch.text).id;
  const agySwitchDone = await waitFor(() => clientA.get("/api/runs/" + agySwitchId),
    s => s.status !== "running", "Antigravity model switch");
  assert.equal(agySwitchDone.status, "complete", JSON.stringify(agySwitchDone));
  assert.deepEqual(await nativeHistoryModels(), ["agy-pro", "agy-fast"]);
  await stopHost();
  startHost();
  await waitFor(() => fetch(origin + "/api/access").then(r => r.json()), v => v && "paired" in v, "restarted host ready");
  assert.deepEqual(await nativeHistoryModels(), ["agy-pro", "agy-fast"]);

  const browserCheck = process.env.PLAYWRIGHT_MODULE ? ", Chrome UI" : "";
  console.log(`PASS: Multi-engine E2E (Naro host, simulated CLIs, active and queued turns, restart${browserCheck})`);
} finally {
  await stopHost();
  await rm(root, {recursive: true, force: true});
}
