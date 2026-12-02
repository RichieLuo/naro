import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {after, before, test} from "node:test";
import {fileURLToPath, pathToFileURL} from "node:url";

const {chromium} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const publicRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public");

const catalogs = {
  codex: {
    models: [
      {id: "gpt-5.4", label: "GPT-5.4", reasoning_efforts: [{id: "medium", label: "中"}, {id: "high", label: "高"}],
        default_reasoning_effort: "medium", fast_mode: true, default_fast_mode: false},
    ],
    default_model: "gpt-5.4",
    permission_modes: [{id: "request-approval", label: "需要批准", description: "每次操作都询问"}],
    default_permission_mode: "request-approval",
    collaboration_modes: ["default", "plan"],
  },
  claude: {
    models: [
      {id: "claude-sonnet-4-6", label: "Claude Sonnet 4.6", reasoning_efforts: [{id: "low", label: "低"}, {id: "high", label: "高"}],
        default_reasoning_effort: "low", fast_mode: true, default_fast_mode: false},
      {id: "claude-opus-4-6", label: "Claude Opus 4.6", reasoning_efforts: [{id: "high", label: "高"}],
        default_reasoning_effort: "high", fast_mode: false},
    ],
    default_model: "claude-sonnet-4-6",
    permission_modes: [{id: "acceptEdits", label: "自动接受编辑", description: "自动接受编辑"}],
  },
  antigravity: {
    models: [
      {id: "agy-pro", label: "Agy Pro", reasoning_efforts: [{id: "medium", label: "中"}, {id: "max", label: "最高"}],
        default_reasoning_effort: "medium", fast_mode: true, default_fast_mode: true},
    ],
    default_model: "agy-pro",
    permission_modes: [{id: "accept-edits", label: "允许编辑", description: "允许编辑"}],
  },
};

// Minimal valid 1x1 PNG bytes for draft attachment tests.
const tinyPng = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2dIAAAAASUVORK5CYII=",
  "base64",
);

let browser;
before(async () => { browser = await chromium.launch({headless: true, channel: "chrome"}); });
after(async () => { await browser?.close(); });

test("Web model panel switches engines, preserves image draft, queues cross-engine, retries with same client_message_id, and renders reply meta", async t => {
  const requests = {runs: [], messages: [], approvals: [], permissions: []};
  let failNextRun = false;
  let activeRunSnapshot = null;
  const session = {
    provider: "codex", id: "codex-s1", title: "Fix auth flow", cwd: "/work/repo",
    updated: 1700000000, model: "gpt-5.4", active_provider: "codex",
    linked_providers: ["codex", "claude"], bindings: {codex: "codex-s1"},
  };
  let transcriptMessages = [
    {role: "user", text: "Initial codex task", provider: "codex"},
    {role: "assistant", text: "Codex completed step 1.", provider: "codex", model: "gpt-5.4"},
  ];
  const errors = [];

  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://localhost");
    const route = url.pathname;
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf8")) : null;
    const send = (data, status = 200) => {
      res.writeHead(status, {"Content-Type": "application/json", "Cache-Control": "no-store"});
      res.end(JSON.stringify(data));
    };
    if (route === "/api/access") return send({paired: true, online: true, name: "Naro test"});
    if (route === "/api/activity") return send({running: activeRunSnapshot?.status === "running" ? [activeRunSnapshot] : [], finished: []});
    if (route.startsWith("/api/models/")) {
      const id = route.split("/")[3];
      return send(catalogs[id]);
    }
    if (route.startsWith("/api/permissions/")) {
      const id = route.split("/")[3];
      requests.permissions.push({id, query: url.search});
      return send(id === "claude" ? "acceptEdits" : id === "antigravity" ? "accept-edits" : "request-approval");
    }
    if (route.startsWith("/api/agents/")) return send([]);
    if (route === "/api/sessions/codex") return send({sessions: [session]});
    if (route === "/api/sessions/claude" || route === "/api/sessions/antigravity") return send({sessions: []});
    if (route === "/api/sessions/codex/codex-s1") {
      return send({
        session,
        transcript: {messages: transcriptMessages, model: session.model, revision: String(transcriptMessages.length)},
        active: activeRunSnapshot?.status === "running" ? activeRunSnapshot : null,
      });
    }
    if (route === "/api/runs" && req.method === "POST") {
      requests.runs.push(body);
      if (failNextRun) {
        failNextRun = false;
        return send({error: "Claude Code 不可用：未找到 CLI"}, 400);
      }
      activeRunSnapshot = {
        id: "run-1",
        client_message_id: body.client_message_id,
        provider: body.conversation_provider || body.provider,
        active_provider: body.provider,
        initial_provider: body.provider,
        initial_model: body.model,
        session_id: body.conversation_session_id || body.session_id || "codex-s1",
        title: session.title,
        model: body.model,
        status: "running",
        prompt: body.prompt,
        output: "Claude working…",
        images: (body.images || []).map(i => i.name),
        activity: "正在回复",
        approval: {
          id: "apr-1", title: "Edit file", details: "src/auth.rs",
          options: [{id: "allow", label: "允许一次", kind: "allow_once"}, {id: "deny", label: "拒绝", kind: "reject_once"}],
        },
        follow_ups: [],
        replies: [{after: null, text: "Claude working…", work: {}, rendered: {}, provider: body.provider, model: body.model}],
      };
      return send(activeRunSnapshot);
    }
    if (route === "/api/runs/run-1/events") {
      res.writeHead(200, {"Content-Type": "text/event-stream", "Cache-Control": "no-store"});
      res.write("event: snapshot\ndata: " + JSON.stringify(activeRunSnapshot) + "\n\n");
      const timer = setInterval(() => {
        if (!res.writableEnded) res.write("event: snapshot\ndata: " + JSON.stringify(activeRunSnapshot) + "\n\n");
      }, 150);
      timer.unref();
      req.on("close", () => clearInterval(timer));
      return;
    }
    if (route === "/api/runs/run-1") return send(activeRunSnapshot);
    if (route === "/api/runs/run-1/images/0") {
      res.writeHead(200, {"Content-Type": "image/png"});
      res.end(tinyPng);
      return;
    }
    if (route === "/api/runs/run-1/messages" && req.method === "POST") {
      requests.messages.push(body);
      activeRunSnapshot.follow_ups.push({
        id: "fu-" + requests.messages.length,
        client_message_id: body.client_message_id,
        provider: body.provider,
        model: body.options?.model || null,
        mode: body.mode,
        delivery: "pending",
        prompt: body.prompt,
        images: (body.images || []).map(i => i.name),
        image_start: 0,
        output: "",
      });
      res.writeHead(204).end();
      return;
    }
    if (route === "/api/runs/run-1/approval" && req.method === "POST") {
      requests.approvals.push(body);
      activeRunSnapshot.approval = null;
      activeRunSnapshot.status = "complete";
      activeRunSnapshot.output = "Claude finished step 2.";
      activeRunSnapshot.follow_ups = activeRunSnapshot.follow_ups.map(fu => ({...fu, delivery: "sent"}));
      activeRunSnapshot.replies = [
        {after: null, text: "Claude finished step 2.", work: {}, rendered: {}, provider: "claude", model: "claude-sonnet-4-6"},
        ...activeRunSnapshot.follow_ups.map(fu => ({
          after: fu.id, text: "Antigravity finished queued check.", work: {}, rendered: {}, provider: fu.provider, model: fu.model,
        })),
      ];
      transcriptMessages = [
        ...transcriptMessages,
        {role: "user", text: activeRunSnapshot.prompt, provider: "claude"},
        {role: "assistant", text: "Claude finished step 2.", provider: "claude", model: "claude-sonnet-4-6"},
        ...activeRunSnapshot.follow_ups.flatMap(fu => [
          {role: "user", text: fu.prompt, provider: fu.provider},
          {role: "assistant", text: "Antigravity finished queued check.", provider: fu.provider, model: fu.model},
        ]),
      ];
      res.writeHead(204).end();
      return;
    }
    if (route.startsWith("/api/")) return send(null);
    try {
      const file = path.resolve(publicRoot, route === "/" ? "index.html" : "." + route);
      const bytes = await readFile(file);
      res.writeHead(200, {"Content-Type": ({".html": "text/html", ".js": "text/javascript", ".css": "text/css",
        ".json": "application/json", ".png": "image/png"})[path.extname(file)] ?? "application/octet-stream"});
      res.end(bytes);
    } catch { res.writeHead(404).end(); }
  });

  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const origin = "http://127.0.0.1:" + server.address().port;
  const context = await browser.newContext({viewport: {width: 1280, height: 900}, serviceWorkers: "block"});
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  page.on("pageerror", err => errors.push(err.message));
  // Seed a stale saved preference for Claude Code to verify the re-selection warning!
  await page.addInitScript(() => {
    localStorage.setItem("narolink.model-preference:claude", JSON.stringify({model: "claude-retired-model", effort: "high", fast: true}));
    localStorage.setItem("narolink.send-mode", "steer");
  });
  t.after(async () => {
    await context.close();
    server.closeAllConnections?.();
    await new Promise(resolve => server.close(resolve));
    assert.deepEqual(errors, [], "No uncaught browser errors");
  });

  await page.goto(origin + "/");
  await page.locator("#workspace").waitFor({state: "visible"});

  // Sidebar shows 1 record for the multi-engine session and matches both Codex and Claude filters.
  assert.equal(await page.locator("#session-list .session").count(), 1);
  await page.locator("#filters").getByRole("button", {name: "Claude", exact: true}).click();
  assert.equal(await page.locator("#session-list .session").count(), 1);
  await page.locator("#filters").getByRole("button", {name: "全部", exact: true}).click();

  // Open historical Codex session and verify assistant reply shows actual engine & model.
  await page.locator("#session-list .session").first().click();
  await page.locator("#messages .message-meta").getByText("Codex · gpt-5.4").waitFor();

  // Type a draft + attach an image before switching engines!
  await page.locator("#prompt").fill("Continue with Claude and verify image");
  await page.locator("#image-files").setInputFiles({name: "shot.png", mimeType: "image/png", buffer: tinyPng});
  await page.locator("#draft-files .draft-file").waitFor();

  // Open Model Settings panel: top shows Codex / Claude Code / Antigravity.
  await page.locator("#models").click();
  await page.locator('.model-engine-choice[data-engine="codex"]').waitFor();
  await page.locator('.model-engine-choice[data-engine="claude"]').waitFor();
  await page.locator('.model-engine-choice[data-engine="antigravity"]').waitFor();

  // Switch to Claude Code -> stale preference triggers explicit re-select warning!
  await page.locator('.model-engine-choice[data-engine="claude"]').click();
  await page.locator("#model-options .model-reselect").waitFor();
  assert.match(await page.locator("#model-options .model-reselect").textContent(), /claude-retired-model/);
  // Draft & image MUST be preserved, and NO run was started yet!
  assert.equal(await page.locator("#prompt").inputValue(), "Continue with Claude and verify image");
  assert.equal(await page.locator("#draft-files .draft-file").count(), 1);
  assert.equal(requests.runs.length, 0);

  // Models without fast-mode support must not show the lightning toggle.
  await page.locator("#model-options .model-list-section .model-choice", {hasText: "Claude Opus 4.6"}).click();
  assert.equal(await page.locator("#model-speed").isVisible(), false);

  // Pick a valid Claude model and effort in the panel; speed has only the composer lightning toggle.
  await page.locator("#model-options .model-list-section .model-choice", {hasText: "Claude Sonnet 4.6"}).click();
  assert.equal(await page.locator("#model-options .model-reselect").count(), 0);
  await page.locator('#model-options [data-effort="high"]').click();
  assert.equal(await page.locator("#model-options .model-speed-section, #model-options .model-speed-choice").count(), 0);
  const speed = page.locator("#model-speed");
  assert.equal(await speed.isVisible(), true);
  assert.equal(await speed.getAttribute("aria-pressed"), "false");
  await speed.click();
  assert.equal(await speed.getAttribute("aria-pressed"), "true");
  await speed.click();
  assert.equal(await speed.getAttribute("aria-pressed"), "false");
  await speed.click();
  assert.equal(await speed.getAttribute("aria-pressed"), "true");
  const claudeSummary = await page.locator("#model-summary").textContent();
  assert.match(claudeSummary, /Claude Sonnet 4\.6.*高/);
  assert.doesNotMatch(claudeSummary, /Claude Code/);
  assert.equal(requests.runs.length, 0, "selection alone must not start execution");

  // Simulate engine unavailable failure on send -> error displays on bubble, retry preserves image & same client_message_id!
  failNextRun = true;
  await page.locator("#compose-action").click();
  await page.locator("#live .message-delivery-error").waitFor();
  assert.match(await page.locator("#live .message-delivery-detail").textContent(), /Claude Code 不可用/);
  assert.equal(requests.runs.length, 1);
  const failedCmid = requests.runs[0].client_message_id;
  assert.equal(requests.runs[0].images.length, 1);
  assert.equal(requests.runs[0].provider, "claude");
  assert.equal(requests.runs[0].fast_mode, true, "the lightning selection must be sent to the engine");
  assert.equal(requests.runs[0].conversation_provider, "codex");
  assert.equal(requests.runs[0].conversation_session_id, "codex-s1");

  // Click Retry -> sends SAME client_message_id with preserved image!
  await page.locator("#live .message-retry").click();
  await page.locator("#live .approval").waitFor();
  assert.equal(requests.runs.length, 2);
  assert.equal(requests.runs[1].client_message_id, failedCmid, "retry must reuse client_message_id for host dedup");
  assert.equal(requests.runs[1].images.length, 1, "retry must preserve attached image");

  // While running (and waiting on Claude approval), switch engine in model panel to Antigravity and send -> queues!
  await page.locator("#models").click();
  await page.locator('.model-engine-choice[data-engine="antigravity"]').click();
  const agySummary = await page.locator("#model-summary").textContent();
  assert.match(agySummary, /Agy Pro/);
  assert.doesNotMatch(agySummary, /Antigravity/);
  await page.locator("#prompt").fill("Queued check for Antigravity");
  await page.locator("#compose-action").click();
  await page.locator("#pending-messages .queue-row").waitFor();
  assert.equal(requests.messages.length, 1);
  assert.equal(requests.messages[0].mode, "queue", "cross-engine follow-up must force queue even when sendMode=steer");
  assert.equal(requests.messages[0].provider, "antigravity");
  assert.equal(requests.messages[0].options.model, "agy-pro");
  assert.match(await page.locator("#pending-messages .queue-status").textContent(), /Antigravity.*agy-pro/);
  assert.equal(await page.locator("#pending-messages .queue-steer").count(), 0, "cross-engine queued item must not offer Steer");

  // Approve the active Claude turn -> completes and unified history shows Codex, Claude, and Antigravity replies with meta!
  await page.locator("#live .approval button", {hasText: "允许一次"}).click();
  await page.locator("#messages .message-meta").getByText("Claude Code · claude-sonnet-4-6").waitFor();
  await page.locator("#messages .message-meta").getByText("Antigravity · agy-pro").waitFor();
  assert.equal(requests.approvals.length, 1);
});
