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

test("Web moves and closes conversation tabs with shared chat and routing state", async t => {
  const requests = {routingGlobal: [], routingUpserts: [], routingDeletes: [], patches: [], runs: [], reads: []};
  const firstRun = Promise.withResolvers();
  let unreadReply = null;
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
      if (first) {
        unreadReply = {provider: execProvider, run_id: snap.id, conversation_id: conversation.id,
          title: conversation.title, unread_reply: snap.id};
      }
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
    firstRun.resolve();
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

  // Open model panel -> default is inherit (global off), routing monitor hidden.
  await page.locator("#models").click();
  const sessionSelect = page.locator("#model-options .routing-session-select");
  await sessionSelect.waitFor();
  assert.equal(await sessionSelect.inputValue(), "inherit");
  assert.equal(await routingTab.count(), 0);
  assert.equal(await layoutMenu.isHidden(), true);
  assert.equal(await monitor.isHidden(), true);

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

  // With a global group, chat stays selected and the graph is a separate panel.
  await routingTab.waitFor();
  assert.equal(await chatTab.getAttribute("aria-selected"), "true");
  assert.equal(await chatTab.locator("#chat-path").isHidden(), true);
  assert.equal(await monitor.isHidden(), true);
  assert.match(await page.locator("#model-summary").textContent(), /路由: 难易分流-主组.*GPT-5\.4/);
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
  await monitor.locator(".rt-accts > li.on").getByText("Claude Opus 4.6").waitFor();
  await monitor.locator(".rt-report").getByText("已完成").waitFor();
  const unread = page.locator('.session [data-attention="unread_reply"]');
  await unread.waitFor();
  assert.deepEqual(requests.reads, []);
  await chatTab.click();
  await page.locator(".routing-meta").getByText(/\[难易分流-主组\] 路由命中：难题.*Claude Code.*Claude Opus 4\.6/).waitFor();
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
  await monitor.locator(".rt-report").getByText("已回退").waitFor();
  await routingTab.dragTo(chatTab);
  await paneSplit("");
  assert.equal(await chat.isHidden(), true);
  await chatTab.click();

  // Switch this session to dedicated Group 2 ("轻量专线组") via model panel!
  const group2Id = routingConfig.groups[1].id;
  await page.locator("#models").click();
  const routingSaved = () => page.waitForResponse(response =>
    response.url() === `${origin}/api/conversations/${conversation.id}` && response.request().method() === "PATCH" && response.ok());
  await Promise.all([routingSaved(), sessionSelect.selectOption(`group:${group2Id}`)]);
  assert.equal(requests.patches.length, 1);
  assert.equal(requests.patches[0].routing_mode, "group");
  assert.equal(requests.patches[0].routing_group_id, group2Id);
  await routingTab.click();
  await monitor.locator(".rt-monitor-title").getByText("轻量专线组").waitFor();
  await monitor.locator(".rt-scope-pill").getByText("本会话").waitFor();
  await chatTab.click();

  // Turn 3 (via dedicated Group 2) -> routes to Antigravity Agy Flash!
  await page.locator("#prompt").fill("Route with dedicated group 2");
  await page.locator("#compose-action").click();
  await page.locator(".routing-meta").getByText(/\[轻量专线组\] 路由命中：难题.*Antigravity.*Agy Flash/).waitFor();
  assert.equal(requests.runs[2].routing_mode, "group");
  assert.equal(requests.runs[2].routing_group_id, group2Id);

  await dockRouting("right");
  await monitor.locator(".rt-report-item").getByText(/Antigravity · Agy Flash/).waitFor();
  assert.ok(Math.abs((await routingPane.boundingBox()).width - 240) <= 2);
  await monitor.locator(".rt-wires path").first().waitFor({state: "attached"});
  const wireCount = await monitor.locator(".rt-wires path").count();
  assert.ok(wireCount >= 3, `Expected >= 3 SVG wires, got ${wireCount}`);
  assert.equal(await page.locator("#routing-monitor .rt-report-item").count(), 3);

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
  await page.locator("#models").click();
  await Promise.all([routingSaved(), sessionSelect.selectOption("off")]);
  await routingTab.click();
  await monitor.locator(".rt-scope-pill").getByText("已关闭").waitFor();
  assert.equal(await monitor.locator(".rt-report-item").count(), 3);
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
