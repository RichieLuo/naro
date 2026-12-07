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
      {id: "gpt-5.4", label: "GPT-5.4", reasoning_efforts: [{id: "medium", label: "中"}],
        default_reasoning_effort: "medium", fast_mode: true, default_fast_mode: false},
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

test("Web moves and closes conversation tabs with shared chat and routing state", async t => {
  const requests = {routingGlobal: [], routingUpserts: [], routingDeletes: [], routingImports: [], patches: [], runs: [], reads: []};
  const firstRun = Promise.withResolvers();
  const finishFirstRun = Promise.withResolvers();
  let unreadReply = null;
  let routingConfig = {
    active_group_id: null,
    groups: [{id: "default", name: "GPT省Token路由", rules: []}],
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
    ...Array.from({length: 12}, (_, index) => [
      {role: "user", text: `Previous request ${index + 1}`},
      {role: "assistant", text: `Previous reply ${index + 1}`},
    ]).flat(),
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
    if (route === "/api/activity") return send({running: [], finished: [], title_revision: 1,
      attention: unreadReply ? [unreadReply] : [], remote_file_access: true});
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
    if (route === "/api/routing/import" && req.method === "POST") {
      requests.routingImports.push(body);
      let document;
      try { document = JSON.parse(body); }
      catch { return send({error: "路由组 JSON 格式无效。"}, 400); }
      assert.equal(document.naro, "routing-group");
      assert.equal(document.version, 1);
      const group = {...document.group};
      if (routingConfig.groups.some(existing => existing.id === group.id)) {
        group.id = `imported-${requests.routingImports.length}`;
      }
      routingConfig.groups.push(group);
      return send({config: routingConfig, group_id: group.id});
    }
    const groupMatch = route.match(/^\/api\/routing\/groups\/([^/]+)$/);
    if (groupMatch && req.method === "GET") {
      const group = structuredClone(routingConfig.groups.find(g => g.id === decodeURIComponent(groupMatch[1])));
      for (const rule of group.rules) {
        if (!presets.some(p => p.id === rule.preset_id)) delete rule.preset_id;
      }
      return send({naro: "routing-group", version: 1, group});
    }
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
    if (route === "/api/conversations/conv-route-1/attention" && req.method === "POST") {
      requests.reads.push(body);
      if (body.unread_reply === unreadReply?.unread_reply) unreadReply = null;
      return send({});
    }
    if (route === "/api/runs" && req.method === "POST") {
      requests.runs.push(body);
      const first = requests.runs.length === 1;
      if (first) await firstRun.promise;
      const mode = body.routing_mode || "inherit";
      const activeGroup = mode === "off"
        ? null
        : mode === "group"
          ? routingConfig.groups.find(g => g.id === body.routing_group_id) || routingConfig.groups[0]
          : routingConfig.groups.find(g => g.id === routingConfig.active_group_id) || null;
      const isFallback = body.prompt.includes("fallback");
      const event = body.prompt.startsWith("Compact context") ? "compact_context" : null;
      const rule = activeGroup?.rules?.find(r => event ? r.event === event : r.label === "难题");
      const defaultProvider = body.provider;
      const defaultModel = body.model ?? conversation.default_model;
      const routing = !activeGroup
        ? null
        : isFallback
          ? {
            enabled: true, outcome: "classifier_timeout",
            group_id: activeGroup.id, group_name: activeGroup.name,
            selected_provider: defaultProvider, selected_model: defaultModel,
            default_provider: defaultProvider, default_model: defaultModel,
            classifier_provider: "codex", classifier_model: "gpt-5.4-mini",
            classifier_duration_ms: 12000, fallback_reason: "意图判断超时，已回退到默认模型",
          }
          : {
            enabled: true, outcome: event ? "direct_event" : "matched", event,
            group_id: activeGroup.id, group_name: activeGroup.name,
            rule_id: rule?.id || "r-hard", rule_label: rule?.label || "难题",
            selected_provider: rule?.provider || "claude", selected_model: rule?.model || "claude-opus-4-6",
            default_provider: defaultProvider, default_model: defaultModel,
            classifier_provider: "codex", classifier_model: "gpt-5.4-mini",
            classifier_duration_ms: 420,
          };
      if (routing?.outcome === "matched" && activeGroup.split_tasks) {
        routing.tasks = [
          {task: "Read project notes", status: "complete", outcome: "matched", rule_id: "r-read", rule_label: "读文件、查数据", provider: "codex", model: "gpt-5.4-mini"},
          {task: "design multi-engine architecture", status: "complete", outcome: "matched", rule_id: routing.rule_id, rule_label: "难题", provider: routing.selected_provider, model: routing.selected_model, depends_on: [1]},
          {task: "Look up official docs", status: "complete", outcome: "matched", rule_id: "r-web", rule_label: "查询网页", provider: "codex", model: "gpt-5.4-mini"},
        ];
      }
      const execProvider = routing?.selected_provider ?? defaultProvider;
      const execModel = routing?.selected_model ?? defaultModel;
      conversation.last_provider = execProvider;
      conversation.last_model = execModel;
      conversation.default_provider = defaultProvider;
      conversation.default_model = defaultModel;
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
      const saveCompletion = () => {
        transcriptMessages = [
          ...transcriptMessages,
          {role: "user", text: body.prompt, client_message_id: body.client_message_id, provider: execProvider, model: execModel, routing},
          {role: "assistant", text: snap.output, provider: execProvider, model: execModel, routing},
        ];
        runsById.set(snap.id, snap);
        if (first) {
          unreadReply = {provider: execProvider, run_id: snap.id, conversation_id: conversation.id,
            title: conversation.title, unread_reply: snap.id};
        }
      };
      if (first) {
        const activeRouting = {...routing, tasks: routing.tasks.map(task => ({...task,
          status: task.depends_on?.length ? null : "running",
        }))};
        const work = {steps: [{id: "route-tool", kind: "tool", status: "running", text: "Read project notes"}]};
        const active = {...snap, routing: activeRouting, initial_routing: activeRouting,
          status: "running", activity: "正在使用工具", output: "", work,
          replies: [{...snap.replies[0], text: "", work, routing: activeRouting}]};
        runsById.set(snap.id, active);
        void finishFirstRun.promise.then(saveCompletion);
        return send(active);
      }
      saveCompletion();
      return send(snap);
    }
    const eventsMatch = route.match(/^\/api\/runs\/([^/]+)\/events$/);
    if (eventsMatch) {
      const snap = runsById.get(eventsMatch[1]);
      res.writeHead(200, {"Content-Type": "text/event-stream", "Cache-Control": "no-store"});
      if (snap) res.write("event: snapshot\ndata: " + JSON.stringify(snap) + "\n\n");
      if (snap?.status === "running") {
        await finishFirstRun.promise;
        if (!res.destroyed) res.write("event: snapshot\ndata: " + JSON.stringify(runsById.get(snap.id)) + "\n\n");
      }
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
  await context.addInitScript(() => localStorage.setItem("narolink.effort-display", "text"));
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  page.on("pageerror", err => errors.push(err.message));
  t.after(async () => {
    firstRun.resolve();
    finishFirstRun.resolve();
    await context.close();
    server.closeAllConnections?.();
    await new Promise(resolve => server.close(resolve));
    assert.deepEqual(errors, [], "No uncaught browser errors");
  });

  await page.goto(origin + "/");
  await page.locator("#workspace").waitFor({state: "visible"});
  await page.locator(".session").first().click();
  await page.locator("#messages").getByText("Hi there!").waitFor();
  const chat = page.locator("#conversation");
  const chatTab = page.locator("#chat-tab");
  const routingTab = page.getByRole("tab", {name: "路由组"});
  const panes = page.locator("#conversation-panes");
  const layoutMenu = page.locator("#conversation-layout");
  const paneSplit = axis => page.waitForFunction(value =>
    (document.querySelector("#conversation-panes").dataset.split || "") === value, axis);
  const dockRouting = async side => {
    const bounds = await panes.boundingBox();
    const point = side === "right" ? {x: bounds.width - 25, y: bounds.height / 2}
      : {x: bounds.width / 2, y: bounds.height - 25};
    await routingTab.dragTo(panes, {targetPosition: point});
    await paneSplit(side === "right" ? "horizontal" : "vertical");
  };
  const routingPane = page.locator("#routing-view");
  const divider = page.getByRole("separator", {name: "调整分屏大小"});
  const monitor = page.locator("#routing-monitor");
  const prompt = page.locator("#prompt");
  const modelSummary = page.locator("#model-summary");
  const routingIndicator = page.locator("#routing-indicator");

  // Open model panel -> default is inherit (global off), routing monitor hidden.
  const modelButton = page.locator("#models");
  const sessionSelect = page.locator("#model-options .routing-session-select");
  const groupOptions = sessionSelect.locator("optgroup option");
  await modelButton.click();
  await groupOptions.first().waitFor({state: "attached"});
  assert.equal(await sessionSelect.inputValue(), "inherit");
  assert.deepEqual(await groupOptions.allTextContents(), ["GPT省Token路由（0 条规则）"]);

  // A second client saves two groups while this page still has the old configuration.
  await modelButton.click();
  const [originalGroup] = routingConfig.groups;
  routingConfig.groups.push(
    {id: "shared-claude", name: "Claude 开发路由", rules: []},
    {id: "shared-gpt", name: "GPT 开发路由", rules: []},
  );
  await modelButton.click();
  await groupOptions.nth(2).waitFor({state: "attached"});
  assert.deepEqual(await groupOptions.allTextContents(), [
    "GPT省Token路由（0 条规则）", "Claude 开发路由（0 条规则）", "GPT 开发路由（0 条规则）",
  ]);
  assert.equal(await sessionSelect.inputValue(), "inherit");
  assert.equal(await routingTab.count(), 0);
  assert.equal(await layoutMenu.isHidden(), true);
  assert.equal(await monitor.isHidden(), true);
  assert.equal(await routingIndicator.isHidden(), true);
  const initialModelSummary = await modelSummary.textContent();
  assert.equal(initialModelSummary, "GPT-5.4 · 中");

  // Open routing groups dialog -> configure Group 1 ("难易分流-主组") + Group 2 ("轻量专线组") + set Global active!
  routingConfig.groups = [originalGroup];
  await page.locator("#model-options .routing-configure").click();
  await page.locator("#routing-dialog").waitFor({state: "visible"});
  const chooseRoutingModel = async (trigger, value) => {
    const options = page.locator("#" + await trigger.getAttribute("aria-controls"));
    const option = options.locator('[data-value="' + value + '"]');
    await option.waitFor({state: "attached"});
    await trigger.click();
    assert.equal(await option.locator(".provider-logo").count(), 0);
    await option.click();
    assert.equal(await trigger.locator(".provider-logo").count(), 0);
  };
  const classifier = page.locator("#routing-classifier-model");
  const classifierChoices = page.locator("#routing-classifier-model-options");
  await classifierChoices.locator('[data-value="codex::gpt-5.4-mini"]').waitFor({state: "attached"});
  await classifierChoices.locator('[data-value="claude::claude-opus-4-6"]').waitFor({state: "attached"});
  await classifierChoices.locator('[data-value="antigravity::agy-pro"]').waitFor({state: "attached"});

  // Group 1: 难易分流-主组
  await page.locator("#routing-group-name").fill("难易分流-主组");
  await chooseRoutingModel(classifier, "codex::gpt-5.4-mini");
  await page.locator("#routing-split-tasks").check();
  await page.locator("#routing-add-rule").click(); // compact_context
  await chooseRoutingModel(page.locator("#routing-rules-list .routing-model-select").first(), "codex::gpt-5.4");
  await page.locator("#routing-add-rule").click(); // hard_task
  await chooseRoutingModel(page.locator("#routing-rules-list .routing-model-select").nth(1), "claude::claude-opus-4-6");
  await page.locator("#routing-add-rule").click(); // custom intent
  const row3 = page.locator('#routing-rules-list .routing-rule-row').nth(2);
  await row3.locator(".routing-intent-select").selectOption("__new_custom__");
  await row3.locator(".routing-custom-label").fill("前端样式审查");
  await row3.locator(".routing-custom-desc").fill("检查布局和间距");
  await row3.locator(".routing-custom-save").click();
  await chooseRoutingModel(row3.locator(".routing-model-select"), "antigravity::agy-pro");

  // Create Group 2: 轻量专线组
  await page.locator("#routing-add-group").click();
  assert.equal(await page.locator("#routing-split-tasks").isChecked(), false);
  await page.locator("#routing-group-name").fill("轻量专线组");
  await chooseRoutingModel(classifier, "codex::gpt-5.4-mini");
  await page.locator("#routing-add-rule").click(); // compact
  await page.locator("#routing-add-rule").click(); // hard_task -> Antigravity Agy Flash
  await chooseRoutingModel(page.locator("#routing-rules-list .routing-model-select").nth(1), "antigravity::agy-flash");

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
  assert.equal(routingConfig.groups[0].split_tasks, true);
  assert.equal(routingConfig.groups[0].rules.length, 3);
  assert.equal(routingConfig.groups[1].name, "轻量专线组");
  assert.equal(routingConfig.custom_intents[0].label, "前端样式审查");

  // Download the active group and reimport by paste and by file without replacing it.
  await page.locator("#settings-routing").evaluate(button => button.click());
  await page.locator('#routing-group-tabs [data-group-id="default"][aria-selected="true"]').waitFor();
  const [download] = await Promise.all([
    page.waitForEvent("download"), page.locator("#routing-export-group").click(),
  ]);
  assert.equal(download.suggestedFilename(), "naro-routing-group.json");
  const exportedBytes = await readFile(await download.path());
  const exported = JSON.parse(exportedBytes);
  assert.equal(exported.naro, "routing-group");
  assert.equal(exported.version, 1);
  assert.equal(exported.group.id, "default");
  assert.equal(exported.group.split_tasks, true);
  assert.equal(exported.group.rules[2].label, "前端样式审查");
  assert.equal(exported.group.rules[2].preset_id, undefined);
  assert.equal(exported.active_group_id, undefined);

  const importer = page.locator("#routing-import-dialog");
  const importInput = page.locator("#routing-import-json");
  const submitImport = page.locator("#routing-import-submit");
  await page.locator("#routing-import-group").click();
  await importInput.fill("not JSON");
  await submitImport.click();
  await page.locator("#routing-import-notice").getByText("路由组 JSON 格式无效。").waitFor();
  assert.equal(await importInput.inputValue(), "not JSON");
  assert.equal(routingConfig.groups.length, 2);
  await importInput.fill(JSON.stringify(exported));
  await submitImport.click();
  await importer.waitFor({state: "hidden"});
  await page.locator('#routing-group-tabs [data-group-id="imported-2"][aria-selected="true"]').waitFor();
  assert.equal(await page.locator("#routing-global-group").inputValue(), "default");
  assert.equal(await page.locator("#routing-group-name").inputValue(), "难易分流-主组");
  assert.equal(await page.locator("#routing-split-tasks").isChecked(), true);
  assert.equal(await page.locator(".routing-rule-row").count(), 3);
  await Promise.all([
    page.waitForResponse(response => response.request().method() === "DELETE" && response.url().endsWith("/routing/groups/imported-2")),
    page.locator("#routing-del-group").click(),
  ]);

  await page.locator("#routing-import-group").click();
  await page.locator("#routing-import-file").setInputFiles({
    name: download.suggestedFilename(), mimeType: "application/json", buffer: exportedBytes,
  });
  await submitImport.click();
  await importer.waitFor({state: "hidden"});
  await page.locator('#routing-group-tabs [data-group-id="imported-3"][aria-selected="true"]').waitFor();
  await Promise.all([
    page.waitForResponse(response => response.request().method() === "DELETE" && response.url().endsWith("/routing/groups/imported-3")),
    page.locator("#routing-del-group").click(),
  ]);
  await page.locator("#routing-done").click();
  assert.equal(routingConfig.groups.length, 2);
  assert.equal(requests.routingGlobal.length, 1);

  // With a global group, chat stays selected and the graph is a separate panel.
  await routingTab.waitFor();
  assert.equal(await chatTab.getAttribute("aria-selected"), "true");
  assert.equal(await chatTab.locator("#chat-path").isHidden(), true);
  assert.equal(await monitor.isHidden(), true);
  await routingIndicator.waitFor();
  assert.equal(await routingIndicator.getAttribute("title"), "路由组 · 难易分流-主组");
  assert.equal(await modelSummary.textContent(), initialModelSummary);
  assert.equal(await page.locator("#model-speed").isVisible(), true);
  await prompt.fill("Design multi-engine architecture");
  await chat.evaluate(node => new Promise(resolve => {
    node.addEventListener("scroll", () => requestAnimationFrame(resolve), {once: true});
    node.scrollTop = 140;
  }));
  assert.equal(await chat.evaluate(node => node.scrollTop), 140);
  await chatTab.focus();
  await chatTab.press("ArrowRight");
  await monitor.locator(".rt-monitor-title").getByText("难易分流-主组").waitFor();
  await monitor.locator(".rt-scope-pill").getByText("全局").waitFor();
  assert.equal(await monitor.locator(".rt-accts > li").count(), 4);
  assert.equal(await chat.isHidden(), true);
  assert.equal(await prompt.isVisible(), true);
  assert.equal(await prompt.inputValue(), "Design multi-engine architecture");
  assert.equal(await monitor.getByRole("button", {name: "收起"}).count(), 0);
  await routingTab.press("Home");
  assert.equal(await prompt.inputValue(), "Design multi-engine architecture");
  assert.equal(await chat.evaluate(node => node.scrollTop), 140);
  assert.equal(await monitor.isHidden(), true);

  // The shared composer can send directly from the routing tab.
  await routingTab.click();
  await page.locator("#compose-action").click();
  await page.locator('#routing-monitor[data-phase="classifying"]').waitFor();
  firstRun.resolve();
  await page.locator('#routing-monitor[data-phase="tool"]').waitFor();
  await monitor.locator(".rt-hub").getByText("并行 2 项").waitFor();
  for (const rule of ["r-read", "r-web"]) {
    await monitor.locator(`.rt-accts > li.on[data-rule-row="${rule}"]`).waitFor();
    await monitor.locator(`.rt-wires path.live[data-rule-row="${rule}"]`).waitFor({state: "attached"});
  }
  assert.equal(await monitor.locator(".rt-accts > li.on").count(), 2);
  assert.equal(await monitor.locator(".rt-sky circle.pkt").count(), 2);
  const questionGroup = monitor.locator("details.rt-report-group").first();
  const questionSummary = questionGroup.locator("summary");
  assert.match(await questionSummary.textContent(), /执行中.*3 个子任务/);
  assert.equal(await questionGroup.locator(".rt-report-task").first().isVisible(), true);
  await questionSummary.click();
  await questionGroup.locator(".rt-report-task").first().waitFor({state: "hidden"});
  finishFirstRun.resolve();
  await monitor.locator(".rt-accts > li.on").getByText("Claude Opus 4.6").waitFor();
  await questionSummary.getByText("已完成").waitFor();
  assert.equal(await questionGroup.locator(".rt-report-task").first().isVisible(), false);
  assert.equal(await monitor.locator(".rt-accts > li.on").count(), 3);
  await questionSummary.press("Enter");
  await questionGroup.locator(".rt-report-task").first().waitFor();
  const unread = page.locator('.session [data-attention="unread_reply"]');
  await unread.waitFor();
  assert.deepEqual(requests.reads, []);
  await chatTab.click();
  await page.locator(".routing-meta").getByText(/\[难易分流-主组\] 路由命中：难题.*Claude Code.*Claude Opus 4\.6/).waitFor();
  const modelChanges = page.locator(".model-change");
  assert.equal(await modelChanges.count(), 0);
  await unread.waitFor({state: "detached"});
  assert.deepEqual(requests.reads, [{unread_reply: "run-1"}]);
  assert.equal(requests.runs[0].routing_mode, "inherit");

  // Split mode keeps both panes live and uses the same draft and send action.
  await page.locator("#prompt").fill("trigger fallback timeout");
  await routingTab.dragTo(chatTab);
  assert.equal(await page.locator("#conversation-tabs .conversation-tab-item").first().getAttribute("id"), "routing-tab-item");
  await dockRouting("right");
  assert.equal(await page.locator("#conversation-routing-tabs #routing-tab").count(), 1);
  assert.equal(await page.locator("#chat-group-tabs #chat-tab").count(), 1);
  assert.equal(await prompt.inputValue(), "trigger fallback timeout");
  await chat.waitFor();
  await monitor.waitFor();
  const [leftBefore, rightBefore, handle] = await Promise.all(
    [chat, routingPane, divider].map(locator => locator.boundingBox()));
  assert.ok(leftBefore.x + leftBefore.width <= handle.x + 1);
  assert.ok(handle.x + handle.width <= rightBefore.x + 1);
  const handleX = handle.x + handle.width / 2;
  const handleY = handle.y + handle.height / 2;
  await page.mouse.move(handleX, handleY);
  await page.mouse.down();
  await page.mouse.move(handleX - 155, handleY, {steps: 5});
  await page.mouse.up();
  await page.waitForFunction(() => Number(localStorage.getItem("narolink.conversation-split")) < 0.49
    && Number(localStorage.getItem("narolink.conversation-split")) > 0);
  const [leftAfter, rightAfter] = await Promise.all([chat.boundingBox(), routingPane.boundingBox()]);
  assert.ok(leftAfter.width < leftBefore.width - 120 && rightAfter.width > rightBefore.width + 120);
  await divider.focus();
  await divider.press("Home");
  assert.ok(Math.abs((await chat.boundingBox()).width - 220) <= 1);
  await divider.press("End");
  assert.ok(Math.abs((await routingPane.boundingBox()).width - 220) <= 1);
  assert.ok(await routingPane.evaluate(node => node.scrollWidth <= node.clientWidth + 1));
  await divider.press("ArrowLeft");
  assert.ok((await routingPane.boundingBox()).width >= 238);

  await dockRouting("bottom");
  const [upper, lower] = await Promise.all([chat.boundingBox(), routingPane.boundingBox()]);
  assert.ok(upper.y + upper.height < lower.y);
  await divider.focus();
  await divider.press("ArrowUp");
  assert.ok((await routingPane.boundingBox()).height > lower.height);

  await page.locator("#compose-action").click();
  await page.locator(".routing-meta.is-fallback").getByText(/\[难易分流-主组\] 路由回退（分类超时）.*Codex.*GPT-5\.4/).waitFor();
  assert.equal(await modelChanges.count(), 0);
  await monitor.locator(".rt-report").getByText("已回退").waitFor();
  await routingTab.dragTo(chatTab);
  await paneSplit("");
  assert.equal(await chat.isHidden(), true);
  await chatTab.click();

  // Switch this session to dedicated Group 2 ("轻量专线组") via model panel!
  const group2Id = routingConfig.groups[1].id;
  await modelButton.click();
  const routingSaved = () => page.waitForResponse(response =>
    response.url() === `${origin}/api/conversations/${conversation.id}` && response.request().method() === "PATCH" && response.ok());
  await Promise.all([routingSaved(), sessionSelect.selectOption(`group:${group2Id}`)]);
  assert.equal(requests.patches.length, 1);
  assert.equal(requests.patches[0].routing_mode, "group");
  assert.equal(requests.patches[0].routing_group_id, group2Id);
  await routingIndicator.waitFor();
  assert.equal(await routingIndicator.getAttribute("title"), "路由组 · 轻量专线组");
  assert.equal(await modelSummary.textContent(), initialModelSummary);
  await routingTab.click();
  await monitor.locator(".rt-monitor-title").getByText("轻量专线组").waitFor();
  await monitor.locator(".rt-scope-pill").getByText("本会话").waitFor();
  await chatTab.click();

  // Turn 3 (via dedicated Group 2) -> routes to Antigravity Agy Flash!
  await page.locator("#prompt").fill("Route with dedicated group 2");
  await page.locator("#compose-action").click();
  await page.locator(".routing-meta").getByText(/\[轻量专线组\] 路由命中：难题.*Antigravity.*Agy Flash/).waitFor();
  assert.equal(await modelChanges.count(), 0);
  assert.equal(requests.runs[2].routing_mode, "group");
  assert.equal(requests.runs[2].routing_group_id, group2Id);

  await dockRouting("right");
  await monitor.locator(".rt-report-item").getByText(/Antigravity · Agy Flash/).waitFor();
  assert.ok(Math.abs((await routingPane.boundingBox()).width - 240) <= 2);
  await monitor.locator(".rt-wires path").first().waitFor({state: "attached"});
  const wireCount = await monitor.locator(".rt-wires path").count();
  assert.ok(wireCount >= 3, `Expected >= 3 SVG wires, got ${wireCount}`);
  assert.equal(await page.locator("#routing-monitor .rt-report-item").count(), 3);
  const routedTasks = monitor.locator(".rt-report-task");
  assert.equal(await routedTasks.count(), 3);
  assert.match(await routedTasks.nth(0).textContent(), /Read project notes.*GPT-5\.4 Mini/);
  assert.match(await routedTasks.nth(1).textContent(), /design multi-engine architecture.*Claude Opus 4\.6/);
  assert.match(await routedTasks.nth(1).textContent(), /依赖 #1/);

  await page.getByRole("button", {name: "关闭路由组标签"}).click();
  assert.equal(await routingTab.count(), 0);
  await paneSplit("");
  await layoutMenu.locator("summary").click();
  await layoutMenu.getByRole("button", {name: "打开路由组标签"}).click();
  await monitor.waitFor();
  await dockRouting("right");

  // Optional visual inspection screenshot if requested via env var
  if (process.env.ROUTING_SCREENSHOT_PATH) {
    await page.screenshot({path: process.env.ROUTING_SCREENSHOT_PATH});
  }

  // Both tabs stay usable on a narrow screen, and turning routing off retains the report.
  await page.setViewportSize({width: 320, height: 700});
  await paneSplit("");
  assert.equal(await routingTab.getAttribute("aria-selected"), "true");
  assert.equal(await prompt.isVisible(), true);
  const [titleBounds, routeBounds, menuBounds] = await Promise.all(
    [chatTab, routingTab, page.locator("#session-more")].map(tab => tab.boundingBox()));
  assert.ok(titleBounds.width > 0 && titleBounds.x + titleBounds.width <= routeBounds.x);
  assert.ok(routeBounds.x + routeBounds.width <= menuBounds.x);
  await layoutMenu.locator("summary").click();
  await layoutMenu.getByRole("button", {name: "关闭当前标签"}).click();
  assert.equal(await routingTab.count(), 0);
  await layoutMenu.locator("summary").click();
  await layoutMenu.getByRole("button", {name: "打开路由组标签"}).click();
  await monitor.waitFor();
  await chatTab.click();
  await modelButton.click();
  await Promise.all([routingSaved(), sessionSelect.selectOption("off")]);
  await routingIndicator.waitFor({state: "hidden"});
  assert.equal(await modelSummary.textContent(), initialModelSummary);
  await routingTab.click();
  await monitor.locator(".rt-scope-pill").getByText("已关闭").waitFor();
  assert.equal(await monitor.locator(".rt-report-item").count(), 3);

  await chatTab.click();
  await page.keyboard.press("Escape");
  await modelButton.click();
  await Promise.all([routingSaved(), sessionSelect.selectOption("inherit")]);
  await page.locator("#conversation-model-choice").click();
  await page.locator('#conversation-model-choice-options [data-value="gpt-5.4-mini"]').click();
  const manualChange = "模型已从 GPT-5.4 切换为 GPT-5.4 Mini";
  await page.locator("#live .model-change").getByText(manualChange, {exact: true}).waitFor();
  await prompt.fill("Compact context after changing the session model");
  await page.locator("#compose-action").click();
  await page.locator("#messages .model-change").getByText(manualChange, {exact: true}).waitFor();
  assert.deepEqual(await modelChanges.allTextContents(), [manualChange]);
  const compactBadge = /事件命中：压缩上下文.*Codex.*GPT-5\.4/;
  await page.locator("#messages .model-change + .routing-meta").getByText(compactBadge).waitFor();
  assert.equal(requests.runs[3].model, "gpt-5.4-mini");

  await page.setViewportSize({width: 1280, height: 820});
  await page.reload();
  await page.locator("#session-list .session").getByText(conversation.title, {exact: true}).click();
  await page.locator("#messages .routing-meta").getByText(compactBadge).waitFor();
  assert.deepEqual(await modelChanges.allTextContents(), [manualChange]);
  assert.equal(await modelSummary.textContent(), "GPT-5.4 Mini");

  await page.setViewportSize({width: 320, height: 700});
  await page.locator("#quick-new").click();
  await page.locator("#new-view").waitFor();
  assert.equal(await monitor.isHidden(), true);
  await routingTab.click();
  await monitor.locator(".rt-scope-pill").getByText("全局").waitFor();
  assert.equal(await monitor.locator(".rt-report-item").count(), 0);
  await monitor.getByRole("button", {name: "配置"}).click();
  await page.locator("#routing-global-group").selectOption("");
  await routingTab.waitFor({state: "hidden"});
  await page.locator("#routing-done").click();
  await chat.waitFor();
  assert.equal(await monitor.isHidden(), true);
});
