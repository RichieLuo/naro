import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {after, before, test} from "node:test";
import {fileURLToPath, pathToFileURL} from "node:url";

const {chromium} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const publicRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../web/public");
const providers = ["codex", "claude", "antigravity"];
const otherScope = "/devices/0123456789abcdef0123456789abcdef/";
const cacheKey = (id, scope = "/") => `narolink.model-catalog:v1:${scope}:${id}`;
const preferenceKey = (id, scope = "/") => `narolink.model-preference${scope.slice(0, -1)}:${id}`;
const catalog = {
  models: [
    {id: "model-one", label: "Model One"},
    {id: "model-two", label: "Model Two", reasoning_efforts: [{id: "low", label: "Low"}, {id: "high", label: "High"}],
      default_reasoning_effort: "low", fast_mode: true},
  ],
  default_model: "model-one",
};
let browser;
before(async () => { browser = await chromium.launch({headless: true, channel: "chrome"}); });
after(async () => { await browser?.close(); });

async function eventually(check, description) {
  const deadline = Date.now() + 5_000;
  while (!check()) {
    if (Date.now() > deadline) throw new Error("Timed out: " + description);
    await new Promise(resolve => setTimeout(resolve, 10));
  }
}

async function fixture(t, {seed = {}, hold = false, paired = true, online = true} = {}) {
  const calls = [];
  const pending = [];
  const held = new Set(hold ? providers : []);
  const pairedScopes = new Map([["/", paired], [otherScope, paired]]);
  const catalogs = new Map();
  const errors = [];
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://localhost");
    const scope = url.pathname.match(/^\/devices\/[a-f0-9]{32}\//)?.[0] ?? "/";
    const route = url.pathname.slice(scope.length - 1);
    res.setHeader("Cache-Control", "no-store");
    const send = (data, status = 200) => {
      res.writeHead(status, {"Content-Type": "application/json"});
      res.end(JSON.stringify(data));
    };
    if (route.startsWith("/api/")) {
      const id = route.split("/")[3];
      const session = {provider: id, id: id + "-session", title: id + " history", cwd: "/work", updated: 1700000000};
      if (route === "/api/access") return send({paired: pairedScopes.get(scope), online, name: "Naro test"});
      if (route === "/api/pair") { pairedScopes.set(scope, true); return send({paired: true}); }
      if (route === "/api/logout") { pairedScopes.set(scope, false); res.writeHead(204).end(); return; }
      if (route === "/api/activity") return send({running: [], finished: []});
      if (route.startsWith("/api/permissions/")) return send(null);
      if (route.startsWith("/api/agents/")) return send([]);
      if (/^\/api\/sessions\/[^/]+$/.test(route)) return send({sessions: [session]});
      if (/^\/api\/sessions\/[^/]+\/[^/]+$/.test(route)) {
        return send({session, transcript: {messages: [{role: "user", text: id + " history prompt"}],
          model: "custom-unlisted", revision: "1"}, active: null});
      }
      if (route.startsWith("/api/models/")) {
        const call = {scope, id, refresh: url.searchParams.get("refresh"), send};
        calls.push(call);
        if (held.has(id)) pending.push(call);
        else send(catalogs.get(cacheKey(id, scope)) ?? catalog);
        return;
      }
      return send(null);
    }
    try {
      const file = path.resolve(publicRoot, route === "/" ? "index.html" : "." + route);
      if (!file.startsWith(publicRoot + path.sep)) throw new Error("Invalid asset path");
      const bytes = await readFile(file);
      res.writeHead(200, {"Content-Type": ({".html": "text/html", ".js": "text/javascript", ".css": "text/css",
        ".json": "application/json", ".png": "image/png"})[path.extname(file)] ?? "application/octet-stream"});
      res.end(bytes);
    } catch { res.writeHead(404).end(); }
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const origin = "http://127.0.0.1:" + server.address().port;
  let context = await browser.newContext({viewport: {width: 1280, height: 900}, serviceWorkers: "block"});
  const contexts = [context];
  async function prepare(page, initial = {}) {
    page.on("pageerror", problem => errors.push(problem.message));
    await page.addInitScript(initial => {
      window.naroTestNow = Date.now();
      Date.now = () => window.naroTestNow;
      if (!sessionStorage.getItem("naro-model-test-seeded")) {
        for (const [key, value] of Object.entries(initial)) localStorage.setItem(key, JSON.stringify(value));
        sessionStorage.setItem("naro-model-test-seeded", "true");
      }
    }, initial);
    return page;
  }
  let page = await prepare(await context.newPage(), seed);
  t.after(async () => {
    for (const call of pending.splice(0)) call.send(catalog);
    await Promise.all(contexts.map(context => context.close()));
    await new Promise(resolve => server.close(resolve));
    assert.deepEqual(errors, [], "Naro should have no browser exceptions");
  });
  return {
    get page() { return page; }, origin, calls, held, catalogs, pairedScopes,
    count: (id, scope = "/") => calls.filter(call => call.id === id && call.scope === scope).length,
    async open(scope = "/") {
      await page.goto(origin + scope);
      await page.locator(pairedScopes.get(scope) ? "#workspace" : "#gate").waitFor({state: "visible"});
    },
    async restart() {
      const storageState = await context.storageState();
      await context.close();
      context = await browser.newContext({storageState, viewport: {width: 1280, height: 900}, serviceWorkers: "block"});
      contexts.push(context);
      page = await prepare(await context.newPage());
    },
    async release(id, {scope = "/", data = catalogs.get(cacheKey(id, scope)) ?? catalog, status = 200} = {}) {
      await eventually(() => pending.some(call => call.id === id && call.scope === scope), "pending " + id);
      const call = pending.splice(pending.findIndex(call => call.id === id && call.scope === scope), 1)[0];
      const response = page.waitForResponse(response => response.url() === origin + scope.slice(0, -1) +
        `/api/models/${id}?settings=true&refresh=true`);
      call.send(data, status);
      await (await response).finished();
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    },
  };
}

async function openModels(page) {
  if (!await page.locator("#model-panel").isVisible()) await page.locator("#models").click();
}
const conversationChoices = "#conversation-model-choice-options";
async function modelTexts(page) { return page.locator(conversationChoices + ' [role="option"]').allTextContents(); }
async function chooseConversationModel(page, model) {
  await page.locator("#conversation-model-choice").click();
  await page.locator(conversationChoices + ' [data-value="' + model + '"]').click();
}
async function cached(page, id = "codex", scope = "/") {
  return page.evaluate(key => JSON.parse(localStorage.getItem(key)), cacheKey(id, scope));
}
async function assertWarm(page) {
  assert.equal(await page.locator("#refresh-models").evaluate(node => node.classList.contains("is-spinning")), false);
  assert.doesNotMatch(await page.locator("#model-summary").textContent(), /正在读取/);
}

test("Grok effort slider orders cached and refreshed tiers from low to high", async t => {
  const unsorted = {default_model: "grok-4.7", models: [{id: "grok-4.7", label: "Grok 4.7",
    default_reasoning_effort: "high",
    reasoning_efforts: ["xhigh", "high", "medium", "low"].map(id => ({id, label: id}))}]};
  const f = await fixture(t, {seed: {[cacheKey("grok")]: unsorted}});
  f.held.add("grok");
  const {page} = f;
  page.setDefaultTimeout(6_000);
  await f.open();
  await page.locator("#open-settings").click();
  await page.locator("#default-session-model").click();
  const panel = page.locator("#default-session-model-options");
  await panel.getByRole("combobox", {name: "引擎", exact: true}).click();
  await panel.getByRole("option", {name: "Grok Build", exact: true}).click();
  await panel.getByRole("combobox", {name: "模型", exact: true}).click();
  await panel.getByRole("option", {name: "Grok 4.7", exact: true}).click();
  const labels = panel.locator("[data-effort]");
  const ids = () => labels.evaluateAll(choices => choices.map(choice => choice.dataset.effort));
  assert.deepEqual(await ids(), ["low", "medium", "high", "xhigh"]);
  assert.equal(await panel.locator('[data-effort="high"]').getAttribute("aria-pressed"), "true");
  await f.release("grok", {data: unsorted});
  assert.deepEqual(await ids(), ["low", "medium", "high", "xhigh"]);
});

test("default session model applies to new chats on the configured computer", async t => {
  const f = await fixture(t);
  const {page} = f;
  page.setDefaultTimeout(5_000);
  const project = {id: "default-model-project", name: "Default model project", roots: ["/work"]};
  const session = {id: "existing", title: "Existing conversation", last_provider: "codex",
    last_model: "model-one", project_id: project.id, cwd: "/work"};
  await page.route("**/api/workspace", route => route.fulfill({json: {projects: [project], conversations: [session]}}));
  await page.route("**/api/conversations/existing*", route => route.fulfill({json: {
    conversation: session, transcript: {model: "model-one", messages: [{role: "assistant", text: "Existing reply"}], revision: "1"},
  }}));
  await page.route("**/api/runs", route => route.fulfill({status: 400, json: {error: "Fixture stops after submission"}}));
  await page.route("**/api/account", route => route.fulfill({json: {user_id: "model-test", devices: []}}));

  await f.open();
  await page.locator("#model-summary").filter({hasText: "Model One"}).waitFor();
  await page.locator("#prompt").fill("Keep this draft");
  await page.locator("#open-settings").click();
  await page.locator("#default-session-model").click();
  const picker = page.locator("#default-session-model-options");
  const defaultModel = picker.getByRole("combobox", {name: "模型", exact: true});
  const modelList = picker.getByRole("listbox", {name: "模型", exact: true});
  await picker.locator('[data-engine="claude"]').click();
  await page.locator("#refresh-default-models:enabled").waitFor();
  await defaultModel.press("ArrowDown");
  const modelTwo = modelList.getByRole("option", {name: "Model Two", exact: true});
  await modelTwo.waitFor();
  assert.equal(await modelList.getByRole("option", {name: "自动选择"}).getAttribute("aria-selected"), "true");
  assert.equal(await modelList.evaluate(list => list.offsetWidth), await defaultModel.evaluate(button => button.offsetWidth));
  await defaultModel.press("End");
  await defaultModel.press("Enter");
  assert.equal(await defaultModel.getAttribute("aria-expanded"), "false");
  assert.equal(await defaultModel.locator("span[id]").textContent(), "Model Two");
  await picker.locator('[data-effort="high"]').click();
  assert.equal(await page.locator("#default-session-engine-value").textContent(), "自动选择");
  assert.equal(await picker.getByRole("button", {name: "使用默认强度"}).count(), 0);
  await picker.locator('[data-engine="codex"]').click();
  await page.locator("#refresh-default-models:enabled").waitFor();
  await defaultModel.click();
  await modelList.getByRole("option", {name: "Model One", exact: true}).click();
  const defaultEngine = page.getByRole("combobox", {name: "默认引擎"});
  await defaultEngine.press("ArrowDown");
  await defaultEngine.press("ArrowDown");
  await defaultEngine.press("ArrowDown");
  await defaultEngine.press("Enter");
  assert.equal(await page.locator("#default-session-engine-value").textContent(), "Claude Code");
  assert.equal(await defaultEngine.getAttribute("aria-expanded"), "false");
  await picker.locator('[data-engine="claude"]').click();
  await defaultModel.click();
  assert.equal(await modelTwo.getAttribute("aria-selected"), "true");
  await defaultModel.press("Escape");
  assert.equal(await defaultModel.getAttribute("aria-expanded"), "false");
  assert.equal(await defaultModel.locator("span[id]").textContent(), "Model Two");
  assert.equal(await picker.locator('[data-effort="high"]').getAttribute("aria-pressed"), "true");
  await page.locator("#settings-close").click();
  assert.equal(await page.locator("#prompt").inputValue(), "Keep this draft");
  assert.equal(await page.locator("#model-summary").textContent(), "Model One");

  await page.getByRole("button", {name: "在 Default model project 新建会话"}).click();
  assert.equal(await page.locator('#new-engines [aria-pressed="true"]').textContent(), "Claude Code");
  assert.match(await page.locator("#model-summary").textContent(), /^Model Two/);
  await page.locator("#new-engines").getByRole("button", {name: "Codex", exact: true}).click();
  assert.equal(await page.locator("#model-summary").textContent(), "Model One");
  await page.locator("#new-engines").getByRole("button", {name: "Claude Code", exact: true}).click();
  await page.locator("#prompt").fill("Start with the saved model");
  const request = page.waitForRequest(req => req.method() === "POST" && req.url().endsWith("/api/runs"));
  await page.locator("#compose-action").click();
  const body = (await request).postDataJSON();
  assert.equal(body.provider, "claude");
  assert.equal(body.model, "model-two");
  assert.equal(body.reasoning_effort, "high");
  assert.equal(body.project_id, project.id);
  await page.getByText("Fixture stops after submission", {exact: true}).last().waitFor();

  await openModels(page);
  const conversationModel = page.locator("#conversation-model-choice");
  const conversationList = page.locator(conversationChoices);
  await conversationModel.press("ArrowDown");
  assert.equal(await conversationList.locator('[aria-selected="true"]').textContent(), "Model Two");
  assert.equal(await conversationList.getByRole("option", {name: "自动选择"}).count(), 0);
  assert.equal(await conversationList.evaluate(list => list.offsetWidth), await conversationModel.evaluate(button => button.offsetWidth));
  await conversationModel.press("Escape");
  assert.equal(await conversationList.isVisible(), false);
  assert.equal(await page.locator("#model-panel").isVisible(), true);
  await conversationModel.press("ArrowDown");
  await conversationModel.press("Home");
  await conversationModel.press("Enter");
  assert.equal(await conversationList.isVisible(), false);
  assert.equal(await conversationModel.evaluate(button => button === document.activeElement), true);
  assert.equal(await page.locator("#model-summary").textContent(), "Model One");
  await page.locator("#new-chat").click();
  assert.match(await page.locator("#model-summary").textContent(), /^Model Two/);

  await page.locator(".session").filter({hasText: session.title}).click();
  await page.getByText("Existing reply").waitFor();
  assert.equal(await page.locator("#model-summary").textContent(), "Model One");

  await f.open(otherScope);
  await page.locator("#model-summary").filter({hasText: "Model One"}).waitFor();
  await f.open();
  await page.locator("#model-summary").filter({hasText: "Model Two"}).waitFor();

  await page.setViewportSize({width: 390, height: 840});
  await page.locator("#open-drawer").click();
  await page.locator("#open-settings").click();
  await page.locator("#default-session-model").click();
  await picker.locator('[data-engine="claude"]').click();
  await page.locator("#refresh-default-models:enabled").waitFor();
  await defaultModel.click();
  await modelList.getByRole("option", {name: "自动选择"}).click();
  assert.equal(await page.locator("#default-session-engine-value").textContent(), "Claude Code");
  await defaultEngine.click();
  await page.locator("#default-session-engine-automatic").click();
  assert.equal(await page.locator("#default-session-engine-value").textContent(), "自动选择");
  await page.locator("#back-settings").click();
  await f.open();
  await page.locator("#model-summary").filter({hasText: "Model One"}).waitFor();
  await openModels(page);
  await chooseConversationModel(page, "model-two");
  assert.match(await page.locator("#model-summary").textContent(), /^Model Two/);
  const extraModels = Array.from({length: 12}, (_, index) => ({id: "extra-" + index, label: "Extra " + index}));
  f.catalogs.set(cacheKey("codex"), {...catalog, models: [...catalog.models, ...extraModels]});
  await page.locator("#refresh-models").click();
  await conversationList.locator('[data-value="extra-11"]').waitFor({state: "attached"});
  await conversationModel.click();
  assert.equal(await conversationList.evaluate(list => list.scrollHeight > list.clientHeight), true);
  await conversationModel.press("End");
  await conversationModel.press("Enter");
  assert.equal(await page.locator("#model-summary").textContent(), "Extra 11");
});

test("composer uses the slider color by default and remembers text display", async t => {
  const f = await fixture(t);
  const {page} = f;
  page.setDefaultTimeout(5_000);
  const paletteTiers = [
    ["xhigh", "#8e2be4"],
    ["max", "#af2deb"],
    ["ultra", "#e87518"],
    ["ultracode", "#df3859"],
  ];
  const [modelOne, modelTwo] = catalog.models;
  f.catalogs.set(cacheKey("codex"), {...catalog, models: [modelOne, {
    ...modelTwo,
    reasoning_efforts: [...modelTwo.reasoning_efforts, ...paletteTiers.map(([id]) => ({id, label: id}))],
  }]});
  await f.open();
  await openModels(page);
  await chooseConversationModel(page, "model-two");
  const chat = page.locator("#chat-page");
  const summary = page.locator("#model-summary");
  const low = page.locator('[data-effort="low"][aria-pressed="true"]');
  await low.waitFor();
  assert.equal(await summary.textContent(), "Model Two");
  const waveColor = () => chat.evaluate(node => node.style.getPropertyValue("--composer-effort"));
  const sliderColor = () => page.locator(".effort-control").evaluate(node =>
    node.parentElement.style.getPropertyValue("--effort-color"));
  const composerFill = () => page.locator("#composer").evaluate(node => getComputedStyle(node).backgroundColor);
  assert.equal(await waveColor(), "#21a78d");
  assert.equal(await waveColor(), await sliderColor());
  const surface = await composerFill();
  assert.match(surface, /^rgb\(/, "the wave must stay outside the opaque composer");

  for (const [id, expectedColor] of [["high", "#6450d6"], ...paletteTiers]) {
    await page.locator(`[data-effort="${id}"]`).click();
    await page.locator(`[data-effort="${id}"][aria-pressed="true"]`).waitFor();
    assert.equal(await waveColor(), expectedColor, id);
    assert.equal(await sliderColor(), expectedColor, id);
    assert.equal(await composerFill(), surface);
  }

  const crests = chat.locator(".composer-effort-wave > span");
  const periods = await crests.evaluateAll(nodes => nodes.map(node => parseFloat(getComputedStyle(node).animationDuration)));
  assert.equal(new Set(periods).size, 3);
  assert.ok(periods.every(period => period >= 40));
  await page.emulateMedia({reducedMotion: "reduce"});
  const motion = await crests.evaluateAll(nodes => nodes.map(node => getComputedStyle(node).animationName));
  assert.deepEqual(motion, ["none", "none", "none"]);
  assert.ok(await chat.locator(".composer-effort-wave").isVisible());

  await page.locator("#open-settings").click();
  await page.locator("#effort-display").click();
  assert.equal(await page.locator("#effort-display-color").textContent(), "颜色");
  assert.equal(await page.locator("#effort-display-text").textContent(), "文字");
  await page.locator("#effort-display-text").click();
  assert.match(await summary.textContent(), /^Model Two · .+$/);
  assert.equal(await waveColor(), "");
  assert.equal(await chat.evaluate(node => node.classList.contains("has-effort-wave")), false);
  assert.equal(await composerFill(), surface);

  await page.reload();
  await summary.waitFor();
  assert.match(await summary.textContent(), /^Model Two · .+$/);
  assert.equal(await waveColor(), "");
});

test("same-engine model switches retain supported effort in the next turn", async t => {
  const conversation = {id: "effort-session", title: "Effort session", last_provider: "codex",
    last_model: "model-a", project_id: "effort-project", cwd: "/work"};
  const savedEffort = "narolink.session-effort:" + JSON.stringify(["codex", conversation.id, "codex", "model-b"]);
  const f = await fixture(t, {seed: {[savedEffort]: "low"}});
  const high = {id: "high", label: "High"};
  const low = {id: "low", label: "Low"};
  f.catalogs.set(cacheKey("codex"), {default_model: "model-a", models: [
    {id: "model-a", label: "Model A", reasoning_efforts: [low, high], default_reasoning_effort: high.id},
    {id: "model-b", label: "Model B", reasoning_efforts: [low, high], default_reasoning_effort: low.id},
    {id: "model-c", label: "Model C", reasoning_efforts: [low], default_reasoning_effort: low.id},
  ]});
  await f.page.route("**/api/workspace", route => route.fulfill({json: {
    projects: [{id: conversation.project_id, name: "Effort project", roots: [conversation.cwd]}],
    conversations: [conversation],
  }}));
  await f.page.route("**/api/conversations/effort-session*", route => route.fulfill({json: {
    conversation, transcript: {model: conversation.last_model, messages: [{role: "assistant", text: "Ready"}], revision: "1"},
  }}));
  await f.page.route("**/api/runs", route => route.fulfill({status: 400, json: {error: "Fixture stops after submission"}}));

  await f.open();
  const project = f.page.locator(".project-heading").filter({hasText: "Effort project"});
  await project.waitFor();
  if (await project.getAttribute("aria-expanded") === "false") await project.click();
  await f.page.locator(".session").filter({hasText: conversation.title}).click();
  await f.page.locator("#messages").getByText("Ready", {exact: true}).waitFor();

  await openModels(f.page);
  await f.page.locator('[data-effort="high"][aria-pressed="true"]').waitFor();
  for (const [model, selected, submitted] of [["model-b", "high", "high"], ["model-c", "low", null]]) {
    await openModels(f.page);
    await chooseConversationModel(f.page, model);
    await f.page.locator(`[data-effort="${selected}"][aria-pressed="true"]`).waitFor();
    await f.page.locator("#prompt").fill(`Continue with ${model}`);
    const request = f.page.waitForRequest(req => req.method() === "POST" && req.url().endsWith("/api/runs"));
    await f.page.locator("#compose-action").click();
    const body = (await request).postDataJSON();
    assert.equal(body.model, model);
    assert.equal(body.reasoning_effort, submitted);
    await f.page.getByText("Fixture stops after submission", {exact: true}).last().waitFor();
  }
});

test("one startup read per provider; panel, session and engine switches never reread", async t => {
  const f = await fixture(t, {hold: true});
  await f.open();
  await eventually(() => f.calls.length === 3, "provider prewarming");
  await openModels(f.page);
  assert.equal(await f.page.locator("#refresh-models").isDisabled(), true, "cold load shows small loading icon");
  for (let index = 0; index < 3; index++) {
    await f.page.locator("#models").click();
    await f.page.locator("#models").click();
  }
  assert.equal(f.count("codex"), 1, "cold concurrent opens coalesce");
  for (const id of providers) await f.release(id);
  await assertWarm(f.page);
  await f.page.locator("#models").click();
  for (let index = 0; index < 2; index++) {
    await f.page.locator(".session").filter({hasText: "codex history"}).click();
    await f.page.locator("#messages").getByText("codex history prompt", {exact: true}).waitFor();
    await openModels(f.page);
    assert.match(await f.page.locator("#model-summary").textContent(), /custom-unlisted/);
    await f.page.locator("#models").click();
    await f.page.locator("#new-chat").click();
    await openModels(f.page);
    await f.page.locator("#models").click();
  }
  for (const name of ["Claude Code", "Antigravity", "Codex"]) {
    await f.page.locator("#new-engines").getByRole("button", {name, exact: true}).click();
    await openModels(f.page);
    await assertWarm(f.page);
    await f.page.locator("#models").click();
  }
  await f.page.evaluate(() => {
    window.naroTestNow += 16 * 60_000;
    document.dispatchEvent(new Event("visibilitychange"));
    window.dispatchEvent(new Event("online"));
  });
  await openModels(f.page);
  assert.deepEqual(providers.map(id => f.count(id)), [1, 1, 1], "no TTL rereads within a page run");
  assert.ok(f.calls.every(call => call.refresh === "true"), "startup comparison bypasses the service cache");
});

test("history updates switch notices when each provider's catalog arrives", async t => {
  const f = await fixture(t, {hold: true});
  await f.page.route("**/api/sessions/codex/codex-session", route => route.fulfill({json: {
    session: {id: "codex-session", provider: "codex", title: "codex history", cwd: "/work"},
    transcript: {messages: [
      {role: "assistant", text: "First", provider: "codex", model: "archived"},
      {role: "assistant", text: "Second", provider: "claude", model: "model-two"},
      {role: "assistant", text: "Third", provider: "codex", model: "model-one"},
    ], revision: "1"},
  }}));
  await f.open();
  await f.page.locator(".session").filter({hasText: "codex history"}).click();
  const notices = f.page.locator("#messages .model-change");
  await notices.getByText("模型已从 archived 切换为 model-two", {exact: true}).waitFor();
  await f.release("codex");
  await notices.getByText("模型已从 model-two 切换为 Model One", {exact: true}).waitFor();
  await f.release("claude", {data: {models: [{id: "model-two", label: "Claude display name"}]}});
  assert.deepEqual(await notices.allTextContents(), [
    "模型已从 archived 切换为 Claude display name",
    "模型已从 Claude display name 切换为 Model One",
  ]);
});

test("persistent cache survives reload and a new browser context, with silent startup comparison", async t => {
  const f = await fixture(t);
  await f.open();
  await f.page.waitForFunction(key => localStorage.getItem(key), cacheKey("antigravity"));
  for (const id of providers) f.held.add(id);
  await f.page.reload();
  await f.page.locator("#workspace").waitFor({state: "visible"});
  await openModels(f.page);
  assert.match((await modelTexts(f.page)).join(" "), /Model One.*Model Two/);
  await assertWarm(f.page);
  for (const id of providers) await f.release(id);
  await f.restart();
  await f.open();
  await openModels(f.page);
  assert.match((await modelTexts(f.page)).join(" "), /Model One.*Model Two/);
  await assertWarm(f.page);
  await eventually(() => f.calls.length === 9, "one comparison per subsequent startup");
  assert.deepEqual(providers.map(id => f.count(id)), [3, 3, 3]);
});

test("cached restoration preserves model, effort and speed; identical results keep control nodes", async t => {
  const old = {...catalog, models: [catalog.models[0]]};
  const f = await fixture(t, {hold: true, seed: {
    [cacheKey("codex")]: old,
    [preferenceKey("codex")]: {model: "model-two", effort: "high", fast: true},
  }});
  await f.open();
  await openModels(f.page);
  assert.match(await f.page.locator("#model-summary").textContent(), /model-two/,
    "the cached catalog must not clear a selection it does not know");
  await assertWarm(f.page);
  await f.release("codex");
  assert.match(await f.page.locator("#model-summary").textContent(), /Model Two/);
  assert.equal(await f.page.locator('[data-effort="high"]').getAttribute("aria-pressed"), "true");
  assert.equal(await f.page.locator("#model-speed").getAttribute("aria-pressed"), "true");
  await f.page.reload();
  await f.page.locator("#workspace").waitFor({state: "visible"});
  await openModels(f.page);
  await f.page.evaluate(selector => { window.naroModelChoice = document.querySelector(selector + " [data-value]"); }, conversationChoices);
  await f.release("codex");
  assert.equal(await f.page.evaluate(selector => window.naroModelChoice === document.querySelector(selector + " [data-value]"), conversationChoices), true,
    "unchanged background comparison should not replace controls");
  await f.page.reload();
  await f.page.locator("#workspace").waitFor({state: "visible"});
  await openModels(f.page);
  await f.release("codex", {data: old});
  assert.match(await f.page.locator("#model-summary").textContent(), /model-two/,
    "background removal must not clear the active selection");
  await f.page.locator("#models").click();
  await f.page.locator("#new-chat").click();
  await openModels(f.page);
  assert.match(await f.page.locator("#model-summary").textContent(), /model-two/,
    "a new view must not validate against an old or incomplete cached catalog");
});

test("warm startup errors are silent and keep the old catalog for this page run", async t => {
  const f = await fixture(t, {hold: true, seed: Object.fromEntries(providers.map(id => [cacheKey(id), catalog]))});
  await f.open();
  await openModels(f.page);
  await assertWarm(f.page);
  await f.page.evaluate(selector => { window.naroModelChoice = document.querySelector(selector + " [data-value]"); }, conversationChoices);
  await f.release("codex", {status: 500, data: {error: "catalog unavailable", online: false}});
  assert.deepEqual(await cached(f.page), catalog);
  assert.doesNotMatch(await f.page.locator("#model-options").textContent(), /catalog unavailable|正在读取/);
  assert.equal(await f.page.locator("#network-status").evaluate(node => node.classList.contains("offline")), false);
  assert.equal(await f.page.evaluate(selector => window.naroModelChoice === document.querySelector(selector + " [data-value]"), conversationChoices), true);
  await f.page.locator("#new-chat").click();
  await openModels(f.page);
  assert.equal(f.count("codex"), 1, "opens must not retry a warm failure");
  await f.page.evaluate(() => { window.naroTestNow += 60 * 60_000; });
  await f.page.locator("#models").click();
  await openModels(f.page);
  await assertWarm(f.page);
  assert.equal(f.count("codex"), 1, "warm failures wait for manual refresh or the next startup");
});

test("cold failures can retry after 30 seconds and manual refresh bypasses backoff", async t => {
  const f = await fixture(t, {hold: true});
  await f.open();
  await openModels(f.page);
  await f.release("codex", {status: 500, data: {error: "cold catalog unavailable"}});
  assert.match(await f.page.locator("#model-options").textContent(), /cold catalog unavailable/);
  await f.page.locator("#models").click();
  await openModels(f.page);
  assert.equal(f.count("codex"), 1, "cold reads respect retry backoff");
  await f.page.evaluate(() => { window.naroTestNow += 30_001; });
  await f.page.locator("#models").click();
  await openModels(f.page);
  await eventually(() => f.count("codex") === 2, "cold retry after backoff");
  await f.release("codex", {status: 500, data: {error: "cold catalog still unavailable"}});
  await f.page.locator("#refresh-models").click();
  await eventually(() => f.count("codex") === 3, "manual retry bypasses backoff");
  await f.release("codex");
  assert.match((await modelTexts(f.page)).join(" "), /Model One/);
  await assertWarm(f.page);
});

test("manual refresh coalesces, keeps controls usable, updates models and hides warm errors", async t => {
  const f = await fixture(t);
  await f.open();
  await f.page.waitForFunction(key => localStorage.getItem(key), cacheKey("codex"));
  await openModels(f.page);
  await chooseConversationModel(f.page, "model-two");
  await f.page.locator('[data-effort="high"]').click();
  await f.page.locator("#model-speed").click();
  await openModels(f.page);
  f.held.add("codex");
  await f.page.evaluate(selector => { window.naroModelChoice = document.querySelector(selector + " [data-value]"); }, conversationChoices);
  await f.page.locator("#refresh-models").click();
  await eventually(() => f.count("codex") === 2, "manual refresh");
  assert.equal(await f.page.locator("#refresh-models").isDisabled(), true);
  assert.equal(await f.page.locator("#refresh-models").evaluate(node => node.classList.contains("is-spinning")), true);
  assert.equal(await f.page.evaluate(selector => window.naroModelChoice === document.querySelector(selector + " [data-value]"), conversationChoices), true);
  assert.equal(await f.page.locator('[data-effort="high"]').isEnabled(), true);
  await f.page.locator('[data-effort="low"]').click();
  await f.page.locator("#models").click();
  await openModels(f.page);
  assert.equal(f.count("codex"), 2, "reopening during manual refresh shares the in-flight read");
  const updated = {...catalog, models: [...catalog.models, {id: "model-three", label: "Model Three"}]};
  await f.release("codex", {data: updated});
  await assertWarm(f.page);
  assert.match((await modelTexts(f.page)).join(" "), /Model Three/);
  assert.equal(await f.page.locator('[data-effort="low"]').getAttribute("aria-pressed"), "true");
  assert.equal(await f.page.locator("#model-speed").getAttribute("aria-pressed"), "true");
  assert.deepEqual(await cached(f.page), updated);
  await f.page.locator("#refresh-models").click();
  await f.release("codex", {status: 500, data: {error: "manual unavailable"}});
  await assertWarm(f.page);
  assert.match((await modelTexts(f.page)).join(" "), /Model Three/);
  assert.doesNotMatch(await f.page.locator("#model-options").textContent(), /manual unavailable/);
});

test("device/provider scopes do not mix; unpair discards catalogs and late in-flight writes", async t => {
  const scoped = label => ({models: [{id: label, label}], default_model: label});
  const f = await fixture(t, {hold: true, seed: {
    [cacheKey("codex")]: scoped("First device"),
    [cacheKey("codex", otherScope)]: scoped("Second device"),
    [cacheKey("claude", otherScope)]: scoped("Second Claude"),
    [cacheKey("antigravity", otherScope)]: catalog,
  }});
  await f.open();
  await openModels(f.page);
  assert.deepEqual(await modelTexts(f.page), ["First device"]);
  await f.open(otherScope);
  await openModels(f.page);
  assert.deepEqual(await modelTexts(f.page), ["Second device"]);
  await f.page.locator("#models").click();
  await f.page.locator("#new-engines").getByRole("button", {name: "Claude Code", exact: true}).click();
  await openModels(f.page);
  assert.deepEqual(await modelTexts(f.page), ["Second Claude"]);
  await f.page.locator("#switch-device").click();
  await f.page.locator("#disconnect").click();
  await f.page.locator("#gate").waitFor({state: "visible"});
  for (const id of providers) assert.equal(await cached(f.page, id, otherScope), null);
  assert.deepEqual(await cached(f.page), scoped("First device"), "unpair only clears the current device");
  await f.release("codex", {scope: otherScope});
  await f.release("claude", {scope: otherScope});
  for (const id of providers) assert.equal(await cached(f.page, id, otherScope), null, "late replies must not restore unpaired data");
});

test("confirmed unauthenticated startup and new pairing cannot restore an older auth catalog", async t => {
  const f = await fixture(t, {hold: true, paired: false, online: false, seed: {
    [cacheKey("codex", otherScope)]: catalog,
    [cacheKey("codex")]: catalog,
  }});
  await f.open(otherScope);
  await f.page.waitForFunction(key => localStorage.getItem(key) === null, cacheKey("codex", otherScope));
  assert.equal(f.calls.length, 0, "unauthenticated startup must not prewarm");
  assert.deepEqual(await cached(f.page), catalog);
  await f.page.evaluate(([key, catalog]) => localStorage.setItem(key, JSON.stringify(catalog)), [cacheKey("codex", otherScope), catalog]);
  await f.page.locator("#pair-code").fill("12345678");
  await f.page.locator("#pair-submit").click();
  await f.page.locator("#workspace").waitFor({state: "visible"});
  await openModels(f.page);
  assert.deepEqual(await modelTexts(f.page), [], "new pairing starts without the previous auth catalog");
  await f.release("codex", {scope: otherScope});
  assert.match((await modelTexts(f.page)).join(" "), /Model One/);
});

test("401 during a quiet cached comparison still unpairs and clears storage", async t => {
  const f = await fixture(t, {hold: true, seed: Object.fromEntries(providers.map(id => [cacheKey(id), catalog]))});
  await f.open();
  await openModels(f.page);
  await f.release("codex", {status: 401, data: {error: "Pair again"}});
  await f.page.locator("#gate").waitFor({state: "visible"});
  for (const id of providers) assert.equal(await cached(f.page, id), null);
  await f.release("claude");
  assert.equal(await cached(f.page, "claude"), null);
});

test("unavailable or invalid persistence cannot prevent a fresh catalog load", async t => {
  const f = await fixture(t, {seed: {[cacheKey("codex")]: {models: "not a list"}}});
  await f.page.addInitScript(() => {
    const set = Storage.prototype.setItem;
    Storage.prototype.setItem = function(key, value) {
      if (key.startsWith("narolink.model-catalog:")) throw new DOMException("Full", "QuotaExceededError");
      return set.call(this, key, value);
    };
  });
  await f.open();
  await openModels(f.page);
  await f.page.locator("#conversation-model-choice-value").filter({hasText: "Model One"}).waitFor();
  await assertWarm(f.page);
  await f.page.locator("#models").click();
  await openModels(f.page);
  assert.equal(f.count("codex"), 1, "in-memory reuse must not depend on disk writes");
});
