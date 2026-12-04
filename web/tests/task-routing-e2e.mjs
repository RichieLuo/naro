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
      {id: "gpt-5.4", label: "GPT-5.4"},
      {id: "gpt-5.4-mini", label: "GPT-5.4 Mini"},
    ],
    default_model: "gpt-5.4",
    permission_modes: [{id: "request-approval", label: "需要批准", description: "每次操作都询问"}],
    default_permission_mode: "request-approval",
  },
  claude: {
    models: [
      {id: "claude-sonnet-4-6", label: "Claude Sonnet 4.6"},
      {id: "claude-opus-4-6", label: "Claude Opus 4.6"},
    ],
    default_model: "claude-sonnet-4-6",
    permission_modes: [{id: "acceptEdits", label: "自动接受编辑", description: "自动接受编辑"}],
  },
  antigravity: {
    models: [
      {id: "agy-pro", label: "Agy Pro"},
      {id: "agy-flash", label: "Agy Flash"},
    ],
    default_model: "agy-pro",
    permission_modes: [{id: "accept-edits", label: "允许编辑", description: "允许编辑"}],
  },
};

const presets = [
  {id: "compact_context", kind: "event", event: "compact_context", label: "压缩上下文", description: "压缩当前会话上下文"},
  {id: "hard_task", kind: "intent", event: null, label: "难题", description: "方案设计与根因排查"},
  {id: "simple_task", kind: "intent", event: null, label: "简单任务", description: "快问快答和小改动"},
];

let browser;
before(async () => { browser = await chromium.launch({headless: true, channel: "chrome"}); });
after(async () => { await browser?.close(); });

test("Web configures task routing rules, toggles per-session routing, and renders routing history", async t => {
  const requests = {routingSaves: [], patches: [], runs: []};
  let routingConfig = {
    classifier: {provider: null, model: null, timeout_ms: 12000},
    rules: [],
    custom_intents: [],
  };
  const project = {id: "proj-1", name: "naro-link", root_path: "/work/repo", pinned: false, archived: false, created_at: 1, updated_at: 1};
  const conversation = {
    id: "conv-route-1",
    project_id: "proj-1",
    title: "Cross-engine routed session",
    named: true,
    cwd: "/work/repo",
    last_provider: "codex",
    linked_providers: ["codex"],
    last_model: "gpt-5.4",
    routing_enabled: false,
    default_provider: "codex",
    default_model: "gpt-5.4",
    pinned: false,
    archived: false,
    turn_count: 1,
    created_at: 1700000000,
    updated_at: 1700000000,
  };
  let transcriptMessages = [
    {role: "user", text: "Hello", provider: "codex", model: "gpt-5.4"},
    {role: "assistant", text: "Hi there!", provider: "codex", model: "gpt-5.4"},
  ];
  const runsById = new Map();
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

    if (route === "/api/access") return send({paired: true, local: true, remote: false});
    if (route === "/api/activity") return send({running: [], finished: [], title_revision: 1, attention: [], remote_file_access: true});
    if (route === "/api/workspace") return send({projects: [project], conversations: [conversation]});
    if (route.startsWith("/api/models/")) return send(catalogs[route.split("/")[3]]);
    if (route.startsWith("/api/permissions/")) return send("request-approval");
    if (route.startsWith("/api/agents/")) return send([]);
    if (route === "/api/routing" && req.method === "GET") return send({config: routingConfig, presets});
    if (route === "/api/routing" && req.method === "POST") {
      requests.routingSaves.push(body);
      routingConfig = body;
      return send({config: routingConfig, presets});
    }
    if (route === "/api/conversations/conv-route-1" && req.method === "PATCH") {
      requests.patches.push(body);
      Object.assign(conversation, body);
      return send(conversation);
    }
    if (route === "/api/conversations/conv-route-1" && req.method === "GET") {
      return send({
        conversation,
        transcript: {messages: transcriptMessages, model: conversation.last_model, revision: String(transcriptMessages.length)},
        active: null,
      });
    }
    if (route === "/api/runs" && req.method === "POST") {
      requests.runs.push(body);
      const isFallback = body.prompt.includes("fallback");
      const routing = isFallback
        ? {
          enabled: true, outcome: "classifier_timeout",
          selected_provider: "codex", selected_model: "gpt-5.4",
          default_provider: "codex", default_model: "gpt-5.4",
          classifier_provider: "codex", classifier_model: "gpt-5.4-mini",
          classifier_duration_ms: 12000, fallback_reason: "意图判断超时，已回退到默认模型",
        }
        : {
          enabled: true, outcome: "matched",
          rule_id: "r-hard", rule_label: "难题",
          selected_provider: "claude", selected_model: "claude-opus-4-6",
          default_provider: "codex", default_model: "gpt-5.4",
          classifier_provider: "codex", classifier_model: "gpt-5.4-mini",
          classifier_duration_ms: 420,
        };
      const execProvider = routing.selected_provider;
      const execModel = routing.selected_model;
      conversation.last_provider = execProvider;
      conversation.last_model = execModel;
      transcriptMessages = [
        ...transcriptMessages,
        {role: "user", text: body.prompt, provider: execProvider, model: execModel, routing},
        {role: "assistant", text: `Reply from ${execProvider}/${execModel}`, provider: execProvider, model: execModel, routing},
      ];
      const snap = {
        id: "run-" + requests.runs.length,
        client_message_id: body.client_message_id,
        conversation_id: conversation.id,
        project_id: project.id,
        provider: execProvider,
        model: execModel,
        routing,
        title: conversation.title,
        initial_provider: execProvider,
        initial_model: execModel,
        initial_routing: routing,
        status: "complete",
        prompt: body.prompt,
        output: `Reply from ${execProvider}/${execModel}`,
        images: [],
        activity: "",
        follow_ups: [],
        replies: [{after: null, text: `Reply from ${execProvider}/${execModel}`, work: {}, rendered: {}, provider: execProvider, model: execModel, routing}],
      };
      runsById.set(snap.id, snap);
      return send(snap);
    }
    const eventsMatch = route.match(/^\/api\/runs\/([^/]+)\/events$/);
    if (eventsMatch) {
      const snap = runsById.get(eventsMatch[1]);
      res.writeHead(200, {"Content-Type": "text/event-stream", "Cache-Control": "no-store"});
      if (snap) res.write("event: snapshot\ndata: " + JSON.stringify(snap) + "\n\n");
      res.end();
      return;
    }
    const runMatch = route.match(/^\/api\/runs\/([^/]+)$/);
    if (runMatch && runsById.has(runMatch[1])) {
      return send(runsById.get(runMatch[1]));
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
  t.after(async () => {
    await context.close();
    server.closeAllConnections?.();
    await new Promise(resolve => server.close(resolve));
    assert.deepEqual(errors, [], "No uncaught browser errors");
  });

  await page.goto(origin + "/");
  await page.locator("#workspace").waitFor({state: "visible"});
  await page.locator(".session").first().click();
  await page.locator("#messages").getByText("Hi there!").waitFor();

  // Open model panel -> routing switch must be OFF by default.
  await page.locator("#models").click();
  const toggle = page.locator("#model-options .routing-toggle");
  await toggle.waitFor();
  assert.equal(await toggle.getAttribute("aria-checked"), "false");

  // Open routing configuration dialog -> aggregated models from all 3 engines!
  await page.locator("#model-options .routing-configure").click();
  await page.locator("#routing-dialog").waitFor({state: "visible"});
  await page.locator('#routing-classifier-model option[value="codex::gpt-5.4-mini"]').waitFor({state: "attached"});
  await page.locator('#routing-classifier-model option[value="claude::claude-opus-4-6"]').waitFor({state: "attached"});
  await page.locator('#routing-classifier-model option[value="antigravity::agy-pro"]').waitFor({state: "attached"});

  // Configure independent classifier model & add rules (preset + custom intent).
  await page.locator("#routing-classifier-model").selectOption("codex::gpt-5.4-mini");
  await page.locator("#routing-add-rule").click(); // adds compact_context first
  await page.locator("#routing-add-rule").click(); // adds hard_task second
  await page.locator('#routing-rules-list .routing-rule-row').nth(1).locator('.routing-model-select').selectOption("claude::claude-opus-4-6");
  await page.locator("#routing-add-rule").click(); // adds 3rd row, turn into custom intent
  const row3 = page.locator('#routing-rules-list .routing-rule-row').nth(2);
  await row3.locator(".routing-intent-select").selectOption("__new_custom__");
  await row3.locator(".routing-custom-label").fill("前端样式审查");
  await row3.locator(".routing-custom-desc").fill("检查布局和间距");
  await row3.locator(".routing-custom-save").click();
  await row3.locator(".routing-model-select").selectOption("antigravity::agy-pro");

  await page.locator("#routing-save").click();
  await page.locator("#routing-dialog").waitFor({state: "hidden"});
  assert.equal(requests.routingSaves.length, 1);
  assert.equal(requests.routingSaves[0].classifier.provider, "codex");
  assert.equal(requests.routingSaves[0].classifier.model, "gpt-5.4-mini");
  assert.equal(requests.routingSaves[0].rules.length, 3);
  assert.equal(requests.routingSaves[0].rules[1].provider, "claude");
  assert.equal(requests.routingSaves[0].rules[1].model, "claude-opus-4-6");
  assert.equal(requests.routingSaves[0].custom_intents[0].label, "前端样式审查");
  assert.equal(requests.routingSaves[0].rules[2].provider, "antigravity");
  assert.equal(requests.routingSaves[0].rules[2].model, "agy-pro");

  // Enable routing in session model panel -> persists via PATCH and passes routing_enabled: true on send!
  await page.locator("#models").click();
  await page.locator("#model-options .routing-toggle").click();
  assert.equal(await page.locator("#model-options .routing-toggle").getAttribute("aria-checked"), "true");
  assert.equal(requests.patches.length, 1);
  assert.equal(requests.patches[0].routing_enabled, true);

  await page.locator("#prompt").fill("Design multi-engine architecture");
  await page.locator("#compose-action").click();
  await page.locator(".routing-meta").getByText(/路由命中：难题.*Claude Code.*Claude Opus 4\.6/).waitFor();
  assert.equal(requests.runs[0].routing_enabled, true);

  // Fallback turn renders fallback badge cleanly and session default stays Codex / GPT-5.4!
  await page.locator("#prompt").fill("trigger fallback timeout");
  await page.locator("#compose-action").click();
  await page.locator(".routing-meta.is-fallback").getByText(/路由回退（分类超时）.*Codex.*GPT-5\.4/).waitFor();
  assert.match(await page.locator("#model-summary").textContent(), /路由.*GPT-5\.4/);
});
