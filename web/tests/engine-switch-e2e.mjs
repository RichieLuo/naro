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
      {id: "gpt-5.4-mini", label: "GPT-5.4 Mini", reasoning_efforts: [{id: "medium", label: "中"}]},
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

test("Web switches engines, queues and retries turns, and reopens one conversation", async t => {
  const requests = {runs: [], messages: [], approvals: [], permissions: []};
  let failNextRun = false;
  let activeRunSnapshot = null;
  let staleInventory = false;
  let staleBindings = false;
  let staleActivity = false;
  const firstPrompt = "Start a new Codex conversation";
  const firstTurn = Promise.withResolvers();
  const session = {
    provider: "codex", id: "codex-s1", title: "Fix auth flow", cwd: "/work/repo",
    updated: 1700000000, model: "gpt-5.4", active_provider: "codex", conversation_id: "naro-conversation-1",
    linked_providers: ["codex", "claude"], bindings: {codex: "codex-s1"},
  };
  const legacyAlias = {
    provider: "antigravity", session_id: "agy-s1", title: "Native Antigravity session", id: "old-agy-run",
  };
  const searchOwner = {
    provider: "claude", id: "claude-search-primary", title: "Unified search conversation", cwd: session.cwd,
    active_provider: "codex", conversation_id: "naro-search", linked_providers: ["claude", "codex"],
    bindings: {claude: "claude-search-primary", codex: "codex-search-alias"},
  };
  const searchThread = {id: "codex-search-alias", name: "Native Codex search title", cwd: session.cwd};
  const searchText = "Found in Codex after switching engines";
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
    if (route === "/api/activity") return send({
      running: staleActivity ? [legacyAlias] : activeRunSnapshot?.status === "running" ? [activeRunSnapshot] : [],
      finished: [],
      attention: staleActivity ? [{...legacyAlias, run_id: legacyAlias.id, pending_approval: true}] : [],
    });
    if (route === "/api/search/codex") return send({data: [
      {thread: searchThread, snippet: searchText, naro_session: searchOwner},
      {thread: searchThread, snippet: "Another search hit", naro_session: searchOwner},
      {thread: {id: "codex-unbound", name: "Independent Codex conversation", cwd: session.cwd}, snippet: searchText},
    ]});
    if (route === "/api/sessions/claude/claude-search-primary") return send({
      session: searchOwner,
      transcript: {messages: [{role: "assistant", text: searchText, provider: "codex", model: "gpt-5.4"}]},
      active: null,
    });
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
    if (route === "/api/sessions/codex") return send({sessions: [staleInventory ? {
      ...session, model: "gpt-5.4", active_provider: "codex",
      bindings: staleBindings ? {codex: "codex-s1"} : session.bindings,
    } : session]});
    if (route === "/api/sessions/claude") return send({sessions: []});
    if (route === "/api/sessions/antigravity") return send({sessions: staleInventory ? [{
      provider: "antigravity", id: "agy-s1", title: "Native Antigravity session", cwd: session.cwd,
      updated: session.updated, model: "agy-pro",
    }] : []});
    if (route === "/api/sessions/codex/codex-s1" || route === "/api/sessions/antigravity/agy-s1") {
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
      const newConversation = body.prompt === firstPrompt;
      if (newConversation) await firstTurn.promise;
      activeRunSnapshot = {
        id: newConversation ? "run-new" : "run-1",
        client_message_id: body.client_message_id,
        provider: body.conversation_provider || body.provider,
        active_provider: body.provider,
        initial_provider: body.provider,
        initial_model: body.model,
        session_id: body.conversation_session_id || body.session_id || "codex-s2",
        title: newConversation ? firstPrompt : session.title,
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
    if (/^\/api\/runs\/(run-1|run-new)\/events$/.test(route)) {
      res.writeHead(200, {"Content-Type": "text/event-stream", "Cache-Control": "no-store"});
      res.write("event: snapshot\ndata: " + JSON.stringify(activeRunSnapshot) + "\n\n");
      const timer = setInterval(() => {
        if (!res.writableEnded) res.write("event: snapshot\ndata: " + JSON.stringify(activeRunSnapshot) + "\n\n");
      }, 150);
      timer.unref();
      req.on("close", () => clearInterval(timer));
      return;
    }
    if (route === "/api/runs/run-1" || route === "/api/runs/run-new") return send(activeRunSnapshot);
    if (route === "/api/runs/run-1/images/0") {
      res.writeHead(200, {"Content-Type": "image/png"});
      res.end(tinyPng);
      return;
    }
    if (/^\/api\/runs\/(run-1|run-new)\/messages$/.test(route) && req.method === "POST") {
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
      Object.assign(session, {
        active_provider: "antigravity", model: "agy-pro", linked_providers: ["codex", "claude", "antigravity"],
        bindings: {codex: "codex-s1", claude: "claude-s1", antigravity: "agy-s1"},
      });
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
    firstTurn.resolve();
    await context.close();
    server.closeAllConnections?.();
    await new Promise(resolve => server.close(resolve));
    assert.deepEqual(errors, [], "No uncaught browser errors");
  });

  await page.goto(origin + "/");
  await page.locator("#workspace").waitFor({state: "visible"});
  await page.locator("#refresh:not([disabled])").waitFor();

  // Sidebar shows 1 record for the multi-engine session and matches both Codex and Claude filters.
  assert.equal(await page.locator("#session-list .session").count(), 1);
  await page.locator("#filters").getByRole("button", {name: "Claude", exact: true}).click();
  assert.equal(await page.locator("#session-list .session").count(), 1);
  await page.locator("#filters").getByRole("button", {name: "全部", exact: true}).click();

  // The first recorded model establishes the baseline without adding a label.
  await page.locator("#session-list .session").first().click();
  await page.locator("#messages").getByText("Codex completed step 1.").waitFor();
  assert.equal(await page.locator(".message-meta, .model-change").count(), 0);

  // Type a draft + attach an image before switching engines!
  await page.locator("#prompt").fill("Continue with Claude and verify image");
  await page.locator("#image-files").setInputFiles({name: "shot.png", mimeType: "image/png", buffer: tinyPng});
  await page.locator("#draft-files .draft-file").waitFor();

  // Open Model Settings panel: engine dropdown lists Codex / Claude Code / Antigravity.
  await page.locator("#models").click();
  const chooseEngine = async id => {
    await page.locator("#conversation-model-choice-engine").click();
    await page.locator(`#conversation-model-choice-engine-options [data-value="${id}"]`).click();
  };
  await page.locator("#conversation-model-choice-engine").click();
  await page.locator('#conversation-model-choice-engine-options [data-value="codex"]').waitFor();
  await page.locator('#conversation-model-choice-engine-options [data-value="claude"]').waitFor();
  await page.locator('#conversation-model-choice-engine-options [data-value="antigravity"]').waitFor();
  await page.locator("#conversation-model-choice-engine").press("Escape");

  const chooseModel = async name => {
    await page.locator("#conversation-model-choice").click();
    await page.locator("#conversation-model-choice-options").getByRole("option", {name, exact: true}).click();
  };
  assert.equal(await page.locator("#model-options").getByText("协作模式").count(), 0);
  await chooseModel("GPT-5.4 Mini");
  await page.locator("#live .model-change").getByText("模型已从 GPT-5.4 切换为 GPT-5.4 Mini", {exact: true}).waitFor();
  await chooseModel("GPT-5.4");
  await page.locator("#live .model-change").waitFor({state: "detached"});

  // Switch to Claude Code -> stale preference triggers explicit re-select warning!
  await chooseEngine("claude");
  await page.locator("#model-options .model-reselect").waitFor();
  assert.match(await page.locator("#model-options .model-reselect").textContent(), /claude-retired-model/);
  // Draft & image MUST be preserved, and NO run was started yet!
  assert.equal(await page.locator("#prompt").inputValue(), "Continue with Claude and verify image");
  assert.equal(await page.locator("#draft-files .draft-file").count(), 1);
  assert.equal(requests.runs.length, 0);

  // Models without fast-mode support must not show the lightning toggle.
  await chooseModel("Claude Opus 4.6");
  assert.equal(await page.locator("#model-speed").isVisible(), false);

  // Pick a valid Claude model and effort in the panel; speed has only the composer lightning toggle.
  await page.evaluate(() => {
    window.effortPulses = [];
    navigator.vibrate = duration => { window.effortPulses.push(duration); return true; };
  });
  await chooseModel("Claude Sonnet 4.6");
  assert.equal(await page.locator("#model-options .model-reselect").count(), 0);
  const highEffort = page.locator('#model-options [data-effort="high"]');
  await highEffort.click();
  await highEffort.click();
  assert.deepEqual(await page.evaluate(() => window.effortPulses), [10]);
  await highEffort.press("Home");
  const rail = await page.locator(".effort-rail").boundingBox();
  const y = rail.y + rail.height / 2;
  await page.mouse.move(rail.x + 2, y);
  await page.mouse.down();
  await page.mouse.move(rail.x + rail.width - 2, y, {steps: 8});
  assert.deepEqual(await page.evaluate(() => window.effortPulses), [10, 10, 10]);
  await page.mouse.up();
  assert.deepEqual(await page.evaluate(() => window.effortPulses), [10, 10, 10]);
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
  const claudeChange = "模型已从 GPT-5.4 切换为 Claude Sonnet 4.6";
  const agyChange = "模型已从 Claude Sonnet 4.6 切换为 Agy Pro";
  await page.locator("#live .model-change").getByText(claudeChange, {exact: true}).waitFor();
  assert.equal(await page.locator(".model-change").count(), 1, "successive selections update one notice");

  // Simulate engine unavailable failure on send -> error displays on bubble, retry preserves image & same client_message_id!
  failNextRun = true;
  await page.locator("#compose-action").click();
  await page.locator("#live .message-delivery-error").waitFor();
  assert.equal(await page.locator(".model-change").count(), 0);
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
  await page.locator("#live .model-change").getByText(claudeChange, {exact: true}).waitFor();
  assert.match(await page.locator("#live .model-change + .message.user").textContent(), /Continue with Claude/);
  assert.equal(requests.runs.length, 2);
  assert.equal(requests.runs[1].client_message_id, failedCmid, "retry must reuse client_message_id for host dedup");
  assert.equal(requests.runs[1].images.length, 1, "retry must preserve attached image");
  await page.locator("#session-list .session.running").getByText(session.title).waitFor();
  assert.equal(await page.locator("#attention-list .session").count(), 0, "the original sidebar row already shows the run");

  // While running (and waiting on Claude approval), switch engine in model panel to Antigravity and send -> queues!
  await page.locator("#models").click();
  await chooseEngine("antigravity");
  const agySummary = await page.locator("#model-summary").textContent();
  assert.match(agySummary, /Agy Pro/);
  assert.doesNotMatch(agySummary, /Antigravity/);
  await page.locator("#live .model-change").getByText(agyChange, {exact: true}).waitFor();
  await page.locator("#prompt").fill("Queued check for Antigravity");
  await page.locator("#compose-action").click();
  await page.locator("#pending-messages .queue-row").waitFor();
  assert.equal(requests.messages.length, 1);
  assert.equal(requests.messages[0].mode, "queue", "cross-engine follow-up must force queue even when sendMode=steer");
  assert.equal(requests.messages[0].provider, "antigravity");
  assert.equal(requests.messages[0].options.model, "agy-pro");
  assert.match(await page.locator("#pending-messages .queue-status").textContent(), /Antigravity.*agy-pro/);
  assert.equal(await page.locator("#pending-messages .queue-steer").count(), 0, "cross-engine queued item must not offer Steer");
  assert.deepEqual(await page.locator(".model-change").allTextContents(), [claudeChange]);

  // Once executed, the switch appears once, immediately before the corresponding prompt.
  await page.locator("#live .approval button", {hasText: "允许一次"}).click();
  await page.locator("#messages .model-change").getByText(agyChange, {exact: true}).waitFor();
  assert.deepEqual(await page.locator(".model-change").allTextContents(), [claudeChange, agyChange]);
  const changedPrompts = await page.locator("#messages .model-change + .message.user .message-text").allTextContents();
  assert.deepEqual(changedPrompts, ["Continue with Claude and verify image", "Queued check for Antigravity"]);
  assert.equal(await page.locator(".message-meta").count(), 0);
  assert.equal(requests.approvals.length, 1);

  // An older inventory response can still include the bound Antigravity session.
  staleInventory = true;
  staleActivity = true;
  await page.reload();
  await page.locator("#refresh:not([disabled])").waitFor();
  const sidebarSessions = page.locator("#session-list .session");
  const parentRow = sidebarSessions.filter({hasText: session.title});
  await parentRow.locator(".running-spinner").waitFor();
  await parentRow.locator('[data-attention="pending_approval"]').waitFor();
  assert.equal(await page.locator("#attention-list .session").count(), 0);
  assert.equal(await page.getByText(legacyAlias.title, {exact: true}).count(), 0);
  staleActivity = false;
  await page.reload();
  await page.locator("#refresh:not([disabled])").waitFor();
  assert.equal(await sidebarSessions.count(), 1);
  await sidebarSessions.getByText(session.title, {exact: true}).click();
  await page.locator("#messages .model-change").getByText(agyChange, {exact: true}).waitFor();
  assert.deepEqual(await page.locator("#messages .model-change").allTextContents(), [claudeChange, agyChange]);
  assert.equal(await page.locator("#active-provider").textContent(), "Antigravity");
  await page.locator("#messages").getByText("Codex completed step 1.").waitFor();
  await page.locator("#messages").getByText("Claude finished step 2.").waitFor();

  // Reopen via a stale runner row when the inventory doesn't know its binding yet.
  staleBindings = true;
  await page.reload();
  await page.locator("#refresh:not([disabled])").waitFor();
  await sidebarSessions.getByText("Native Antigravity session", {exact: true}).click();
  await page.locator("#messages").getByText("Codex completed step 1.").waitFor();
  await sidebarSessions.filter({hasText: session.title}).and(page.locator('[aria-current="true"]')).waitFor();
  assert.equal(await sidebarSessions.count(), 1);
  await page.locator("#models").click();
  await chooseEngine("codex");
  await page.locator("#prompt").fill("Continue on the original Codex session");
  await Promise.all([
    page.waitForResponse(response => response.url().endsWith("/api/runs") && response.request().method() === "POST"),
    page.locator("#compose-action").click(),
  ]);
  const continued = requests.runs.at(-1);
  assert.equal(continued.provider, "codex");
  assert.equal(continued.conversation_provider, "codex");
  assert.equal(continued.conversation_session_id, "codex-s1");
  assert.equal(continued.session_id, "codex-s1");

  // Switching models before the first send returns retains the submitted turn and its owner.
  await page.locator("#new-chat").click();
  await page.locator("#prompt").fill(firstPrompt);
  const [firstRequest] = await Promise.all([
    page.waitForRequest(request => request.url().endsWith("/api/runs") && request.method() === "POST"),
    page.locator("#compose-action").click(),
  ]);
  assert.equal(firstRequest.postDataJSON().provider, "codex");
  await page.locator("#models").click();
  await chooseEngine("claude");
  await chooseModel("Claude Sonnet 4.6");
  await page.locator("#live").getByText(firstPrompt, {exact: true}).waitFor();
  firstTurn.resolve();
  await page.locator("#live .approval").waitFor();
  assert.equal(await page.locator("#chat-title").textContent(), firstPrompt);
  await page.locator("#prompt").fill("Switch this conversation to Claude");
  const [followUp] = await Promise.all([
    page.waitForRequest(request => request.url().endsWith("/api/runs/run-new/messages")),
    page.locator("#compose-action").click(),
  ]);
  assert.equal(followUp.postDataJSON().provider, "claude");
  assert.equal(followUp.postDataJSON().mode, "queue");

  await page.locator("#session-search").fill("after switching engines");
  await page.locator("#search-native").click();
  const hits = page.locator("#search-results .search-hit");
  const groupedHit = hits.filter({hasText: searchOwner.title});
  await groupedHit.waitFor();
  assert.equal(await hits.count(), 2);
  assert.equal(await hits.getByText(searchThread.name, {exact: true}).count(), 0);
  assert.equal(await hits.getByText("Independent Codex conversation", {exact: true}).count(), 1);
  await Promise.all([
    page.waitForRequest(request => request.url().endsWith("/api/sessions/claude/claude-search-primary")),
    groupedHit.click(),
  ]);
  await page.locator("#messages").getByText(searchText, {exact: true}).waitFor();
});
