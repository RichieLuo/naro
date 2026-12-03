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
async function modelTexts(page) { return page.locator("#model-options .model-list-section .model-choice").allTextContents(); }
async function cached(page, id = "codex", scope = "/") {
  return page.evaluate(key => JSON.parse(localStorage.getItem(key)), cacheKey(id, scope));
}
async function assertWarm(page) {
  assert.equal(await page.locator("#refresh-models").evaluate(node => node.classList.contains("is-spinning")), false);
  assert.doesNotMatch(await page.locator("#model-summary").textContent(), /正在读取/);
}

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

  const select = f.page.locator("#model-options .model-select");
  await openModels(f.page);
  await f.page.locator('[data-effort="high"][aria-pressed="true"]').waitFor();
  for (const [model, selected, submitted] of [["model-b", "high", "high"], ["model-c", "low", null]]) {
    await openModels(f.page);
    await select.selectOption(model);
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
  await f.page.evaluate(() => { window.naroModelChoice = document.querySelector("#model-options .model-choice"); });
  await f.release("codex");
  assert.equal(await f.page.evaluate(() => window.naroModelChoice === document.querySelector("#model-options .model-choice")), true,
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
  await f.page.evaluate(() => { window.naroModelChoice = document.querySelector("#model-options .model-choice"); });
  await f.release("codex", {status: 500, data: {error: "catalog unavailable", online: false}});
  assert.deepEqual(await cached(f.page), catalog);
  assert.doesNotMatch(await f.page.locator("#model-options").textContent(), /catalog unavailable|正在读取/);
  assert.equal(await f.page.locator("#network-status").evaluate(node => node.classList.contains("offline")), false);
  assert.equal(await f.page.evaluate(() => window.naroModelChoice === document.querySelector("#model-options .model-choice")), true);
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
  await f.page.getByRole("button", {name: "Model Two", exact: true}).click();
  await f.page.locator('[data-effort="high"]').click();
  await f.page.locator("#model-speed").click();
  await openModels(f.page);
  f.held.add("codex");
  await f.page.evaluate(() => { window.naroModelChoice = document.querySelector("#model-options .model-choice"); });
  await f.page.locator("#refresh-models").click();
  await eventually(() => f.count("codex") === 2, "manual refresh");
  assert.equal(await f.page.locator("#refresh-models").isDisabled(), true);
  assert.equal(await f.page.locator("#refresh-models").evaluate(node => node.classList.contains("is-spinning")), true);
  assert.equal(await f.page.evaluate(() => window.naroModelChoice === document.querySelector("#model-options .model-choice")), true);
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
  assert.deepEqual(await modelTexts(f.page), ["First device✓"]);
  await f.open(otherScope);
  await openModels(f.page);
  assert.deepEqual(await modelTexts(f.page), ["Second device✓"]);
  await f.page.locator("#models").click();
  await f.page.locator("#new-engines").getByRole("button", {name: "Claude Code", exact: true}).click();
  await openModels(f.page);
  assert.deepEqual(await modelTexts(f.page), ["Second Claude✓"]);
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
  await f.page.getByRole("button", {name: "Model One", exact: true}).waitFor();
  await assertWarm(f.page);
  await f.page.locator("#models").click();
  await openModels(f.page);
  assert.equal(f.count("codex"), 1, "in-memory reuse must not depend on disk writes");
});
