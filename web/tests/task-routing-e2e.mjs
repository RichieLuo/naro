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

test("Web configures multiple routing groups, global vs session override, and renders Magpie-style live flow & report", async t => {
  const requests = {routingGlobal: [], routingUpserts: [], routingDeletes: [], patches: [], runs: []};
  let routingConfig = {
    active_group_id: null,
    groups: [],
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
    routing_mode: "inherit",
    routing_group_id: null,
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
    if (route === "/api/routing/global" && req.method === "PATCH") {
      requests.routingGlobal.push(body);
      routingConfig.active_group_id = body.active_group_id || null;
      return send({config: routingConfig, presets});
    }
    const groupMatch = route.match(/^\/api\/routing\/groups\/([^/]+)$/);
    if (groupMatch && req.method === "PUT") {
      requests.routingUpserts.push(body);
      if (Array.isArray(body.custom_intents)) {
        for (const item of body.custom_intents) {
          if (!routingConfig.custom_intents.some(c => c.id === item.id)) {
            routingConfig.custom_intents.push(item);
          }
        }
      }
      const idx = routingConfig.groups.findIndex(g => g.id === body.group.id);
      if (idx >= 0) routingConfig.groups[idx] = body.group;
      else routingConfig.groups.push(body.group);
      return send({config: routingConfig, presets});
    }
    if (groupMatch && req.method === "DELETE") {
      const id = decodeURIComponent(groupMatch[1]);
      requests.routingDeletes.push(id);
      routingConfig.groups = routingConfig.groups.filter(g => g.id !== id);
      if (routingConfig.active_group_id === id) routingConfig.active_group_id = null;
      return send({config: routingConfig, presets});
    }
    if (route === "/api/conversations/conv-route-1" && req.method === "PATCH") {
      requests.patches.push(body);
      Object.assign(conversation, body);
      conversation.routing_enabled = conversation.routing_mode === "group";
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
      const mode = body.routing_mode || "inherit";
      const activeGroup = mode === "off"
        ? null
        : mode === "group"
          ? routingConfig.groups.find(g => g.id === body.routing_group_id) || routingConfig.groups[0]
          : routingConfig.groups.find(g => g.id === routingConfig.active_group_id) || null;
      const isFallback = body.prompt.includes("fallback");
      const hardRule = activeGroup?.rules?.find(r => r.label === "难题") || activeGroup?.rules?.[0];
      const routing = !activeGroup
        ? null
        : isFallback
          ? {
            enabled: true, outcome: "classifier_timeout",
            group_id: activeGroup.id, group_name: activeGroup.name,
            selected_provider: "codex", selected_model: "gpt-5.4",
            default_provider: "codex", default_model: "gpt-5.4",
            classifier_provider: "codex", classifier_model: "gpt-5.4-mini",
            classifier_duration_ms: 12000, fallback_reason: "意图判断超时，已回退到默认模型",
          }
          : {
            enabled: true, outcome: "matched",
            group_id: activeGroup.id, group_name: activeGroup.name,
            rule_id: hardRule?.id || "r-hard", rule_label: hardRule?.label || "难题",
            selected_provider: hardRule?.provider || "claude", selected_model: hardRule?.model || "claude-opus-4-6",
            default_provider: "codex", default_model: "gpt-5.4",
            classifier_provider: "codex", classifier_model: "gpt-5.4-mini",
            classifier_duration_ms: 420,
          };
      const execProvider = routing ? routing.selected_provider : "codex";
      const execModel = routing ? routing.selected_model : "gpt-5.4";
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

  // Open model panel -> default is inherit (global off), routing monitor hidden.
  await page.locator("#models").click();
  const sessionSelect = page.locator("#model-options .routing-session-select");
  await sessionSelect.waitFor();
  assert.equal(await sessionSelect.inputValue(), "inherit");
  assert.equal(await page.locator("#routing-monitor").isHidden(), true);

  // Open routing groups dialog -> configure Group 1 ("难易分流-主组") + Group 2 ("轻量专线组") + set Global active!
  await page.locator("#model-options .routing-configure").click();
  await page.locator("#routing-dialog").waitFor({state: "visible"});
  await page.locator('#routing-classifier-model option[value="codex::gpt-5.4-mini"]').waitFor({state: "attached"});
  await page.locator('#routing-classifier-model option[value="claude::claude-opus-4-6"]').waitFor({state: "attached"});
  await page.locator('#routing-classifier-model option[value="antigravity::agy-pro"]').waitFor({state: "attached"});

  // Group 1: 难易分流-主组
  await page.locator("#routing-group-name").fill("难易分流-主组");
  await page.locator("#routing-classifier-model").selectOption("codex::gpt-5.4-mini");
  await page.locator("#routing-add-rule").click(); // compact_context
  await page.locator("#routing-add-rule").click(); // hard_task
  await page.locator('#routing-rules-list .routing-rule-row').nth(1).locator('.routing-model-select').selectOption("claude::claude-opus-4-6");
  await page.locator("#routing-add-rule").click(); // custom intent
  const row3 = page.locator('#routing-rules-list .routing-rule-row').nth(2);
  await row3.locator(".routing-intent-select").selectOption("__new_custom__");
  await row3.locator(".routing-custom-label").fill("前端样式审查");
  await row3.locator(".routing-custom-desc").fill("检查布局和间距");
  await row3.locator(".routing-custom-save").click();
  await row3.locator(".routing-model-select").selectOption("antigravity::agy-pro");

  // Create Group 2: 轻量专线组
  await page.locator("#routing-add-group").click();
  await page.locator("#routing-group-name").fill("轻量专线组");
  await page.locator("#routing-classifier-model").selectOption("codex::gpt-5.4-mini");
  await page.locator("#routing-add-rule").click(); // compact
  await page.locator("#routing-add-rule").click(); // hard_task -> Antigravity Agy Flash
  await page.locator('#routing-rules-list .routing-rule-row').nth(1).locator('.routing-model-select').selectOption("antigravity::agy-flash");

  // Enable Group 1 ("default") globally via PATCH /api/routing/global (independent of group PUTs, no success toast!).
  await page.locator("#routing-global-group").selectOption("default");
  await page.locator("#routing-done").click();
  await page.locator("#routing-dialog").waitFor({state: "hidden"});

  assert.equal(requests.routingGlobal.length, 1);
  assert.equal(requests.routingGlobal[0].active_group_id, "default");
  assert.ok(requests.routingUpserts.length >= 2);
  assert.equal(routingConfig.active_group_id, "default");
  assert.equal(routingConfig.groups.length, 2);
  assert.equal(routingConfig.groups[0].name, "难易分流-主组");
  assert.equal(routingConfig.groups[0].rules.length, 3);
  assert.equal(routingConfig.groups[1].name, "轻量专线组");
  assert.equal(routingConfig.custom_intents[0].label, "前端样式审查");

  // Because Group 1 is globally enabled and session is `inherit`, Magpie-style monitor appears automatically!
  await page.locator("#routing-monitor").waitFor({state: "visible"});
  await page.locator("#routing-monitor").getByText("路由组：难易分流-主组").waitFor();
  await page.locator("#routing-monitor .rt-scope-pill").getByText("全局启用").waitFor();
  assert.equal(await page.locator("#routing-monitor .rt-accts > li").count(), 4); // default + 3 rules
  assert.match(await page.locator("#model-summary").textContent(), /路由: 难易分流-主组.*GPT-5\.4/);

  // Turn 1 (via Global group) -> matches 难题 -> Claude Opus 4.6, updates live flow diagram + report!
  await page.locator("#prompt").fill("Design multi-engine architecture");
  await page.locator("#compose-action").click();
  await page.locator(".routing-meta").getByText(/\[难易分流-主组\] 路由命中：难题.*Claude Code.*Claude Opus 4\.6/).waitFor();
  await page.locator("#routing-monitor .rt-accts > li.on").getByText("Claude Opus 4.6").waitFor();
  await page.locator("#routing-monitor .rt-report").getByText("已完成").waitFor();
  assert.equal(requests.runs[0].routing_mode, "inherit");

  // Turn 2 (fallback timeout) -> default row highlighted + report shows 已回退!
  await page.locator("#prompt").fill("trigger fallback timeout");
  await page.locator("#compose-action").click();
  await page.locator(".routing-meta.is-fallback").getByText(/\[难易分流-主组\] 路由回退（分类超时）.*Codex.*GPT-5\.4/).waitFor();
  await page.locator("#routing-monitor .rt-report").getByText("已回退").waitFor();

  // Switch this session to dedicated Group 2 ("轻量专线组") via model panel!
  const group2Id = routingConfig.groups[1].id;
  await page.locator("#models").click();
  await page.locator("#model-options .routing-session-select").selectOption(`group:${group2Id}`);
  assert.equal(requests.patches.length, 1);
  assert.equal(requests.patches[0].routing_mode, "group");
  assert.equal(requests.patches[0].routing_group_id, group2Id);
  await page.locator("#routing-monitor").getByText("路由组：轻量专线组").waitFor();
  await page.locator("#routing-monitor .rt-scope-pill").getByText("本会话专属").waitFor();

  // Turn 3 (via dedicated Group 2) -> routes to Antigravity Agy Flash!
  await page.locator("#models").click(); // close model panel
  await page.locator("#prompt").fill("Route with dedicated group 2");
  await page.locator("#compose-action").click();
  await page.locator(".routing-meta").getByText(/\[轻量专线组\] 路由命中：难题.*Antigravity.*Agy Flash/).waitFor();
  assert.equal(requests.runs[2].routing_mode, "group");
  assert.equal(requests.runs[2].routing_group_id, group2Id);

  // Verify SVG wires were laid out cleanly in Magpie-style flow stage!
  const wireCount = await page.locator("#routing-monitor .rt-wires path").count();
  assert.ok(wireCount >= 3, `Expected >= 3 SVG wires, got ${wireCount}`);
  assert.equal(await page.locator("#routing-monitor .rt-report-item").count(), 3);

  // Optional visual inspection screenshot if requested via env var
  if (process.env.ROUTING_SCREENSHOT_PATH) {
    await page.locator("#routing-monitor").screenshot({path: process.env.ROUTING_SCREENSHOT_PATH});
  }
});
