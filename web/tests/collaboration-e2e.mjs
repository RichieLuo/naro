import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import {pathToFileURL} from "node:url";
import path from "node:path";

// Mock host only: no CLI subprocesses, billed models, or real project writes.
const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const publicDir = new URL("../public/", import.meta.url);
const csp = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self' blob:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
const server = createServer(async (req, res) => {
  res.setHeader("Content-Security-Policy", csp);
  try {
    const pathname = new URL(req.url, "http://localhost").pathname;
    const file = pathname === "/" ? "index.html" : pathname.slice(1);
    if (file.includes("..")) throw Error("invalid path");
    const bytes = await readFile(new URL(file, publicDir));
    res.setHeader("Content-Type", ({".html": "text/html", ".js": "text/javascript", ".json": "application/json", ".css": "text/css"})[path.extname(file)] || "application/octet-stream");
    res.end(bytes);
  } catch { res.writeHead(404).end(); }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = "http://127.0.0.1:" + server.address().port;
const parent = {provider: "codex", id: "parent", title: "普通原生会话", cwd: "/workspace/naro", updated: 10};
const other = {...parent, id: "other", title: "另一普通会话"};
const profile = {id: "saved-profile", name: "", purpose: "", provider: "codex", model: null, reasoning_effort: null, fast_mode: null, permission_mode: null, read_only: true};
const clone = value => structuredClone(value);
const uuid = /^[\da-f]{8}-[\da-f]{4}-4[\da-f]{3}-[89ab][\da-f]{3}-[\da-f]{12}$/i;
const capabilities = {engines: [
  {provider: "codex", can_call_helpers: true, can_be_helper: true, read_only: true},
  {provider: "claude", can_call_helpers: true, can_be_helper: true, read_only: true},
  {provider: "antigravity", can_call_helpers: false, can_be_helper: true, read_only: false, reason: "调用方接入未核实；不支持材料只读"},
], limits: {max_helpers: 6, max_attempts: 12, concurrency: 1, timeout_seconds: 1800}};
const catalogs = {
  codex: {models: [{id: "catalog/a", label: "目录 A", reasoning_efforts: [{id: "catalog/deep", label: "目录深入"}], fast_mode: true}, {id: "catalog/b", label: "目录 B", reasoning_efforts: [], fast_mode: false}],
    permission_modes: [{id: "catalog/prompt", label: "目录逐次审批"}, {id: "catalog/bypass", label: "目录跳过审批"}], default_model: "catalog/a", default_permission_mode: "catalog/bypass"},
  claude: {models: [{id: "catalog/claude", label: "目录 C"}], permission_modes: [{id: "catalog/once", label: "CLI 逐次确认"}], default_model: "catalog/claude"},
  antigravity: {models: [], permission_modes: []},
};
const permissionCaps = {permission_modes: [
  {provider: "codex", id: "catalog/prompt", compatible: true},
  {provider: "codex", id: "catalog/bypass", compatible: false, reason: "不允许跳过原生审批"},
  {provider: "claude", id: "catalog/once", compatible: true},
]};
function helper(id, extra = {}) {
  return {id, profile: {...profile}, goal: "核对必要材料", scope: "只检查测试", constraints: "不得修改源码", context: "必要片段", allowed_actions: "read", expected_return: "核对结果", assignment_reason: "需要一次独立调查",
    status: "running", session_id: id + "-session", run_id: id + "-run", attempts: [], output: "", error: null, reported_model: null, model_source: null, work: {}, approval: null, question: null, delivery: "awaiting_tool", ...extra};
}
function collaboration(extra = {}) {
  return {id: "collab-1", parent_run_id: "parent-run", parent_provider: "codex", parent_session_id: "parent", cwd: parent.cwd, scope: "session", status: "running", revision: 1,
    authorization: {enabled: true, scope: "session", profiles: [clone(profile)], max_helpers: 3, max_attempts: 6, timeout_seconds: 900}, helpers: [], events: [], launch_count: 0, attempt_count: 0, token_usage: null, cost: null, error: null, created_at: 1, updated_at: 1, ...extra};
}
async function fixture(browser, width = 1280) {
  const page = await browser.newPage({viewport: {width, height: 900}, serviceWorkers: "block", reducedMotion: "reduce"});
  const state = {collaborations: [], preferences: [], posts: [], runs: [], active: null, denied: false, revoked: false, offline: false, actionFailure: false,
    delayRead: null, delayAction: null, redactedAction: false, listReads: 0, modelsRead: 0, errors: []};
  page.on("pageerror", error => state.errors.push(error.message));
  await page.route("**/api/**", async route => {
    const req = route.request(), url = new URL(req.url()), p = url.pathname;
    const body = req.method() === "POST" ? req.postDataJSON() : null;
    if (body) state.posts.push({path: p, body});
    const reply = (json, status = 200) => route.fulfill({status, json});
    if (p === "/api/access") return reply({paired: true, online: true, name: "Naro mock host"});
    if (p === "/api/activity") return reply({running: state.active ? [state.active] : [], finished: []});
    if (p === "/api/collaboration-capabilities") return reply(capabilities);
    if (/^\/api\/(?:teams(?:\/|$)|team-templates|team-capabilities)/.test(p)) {
      state.errors.push("Removed team API requested: " + p);
      return reply({error: "Removed API"}, 410);
    }
    if (p === "/api/helper-options-capabilities") return state.denied
      ? reply({error: "远程 Git 访问已关闭", code: "remote_git_access_disabled"}, 403) : reply(permissionCaps);
    if (p === "/api/helper-profiles") {
      if (body) {
        assert.match(body.operation_id, uuid);
        state.preferences = [...state.preferences.filter(profile => profile.id !== body.profile.id), clone(body.profile)];
        return reply(body.profile);
      }
      return reply(state.preferences);
    }
    if (p.startsWith("/api/models/")) { state.modelsRead++; return reply(catalogs[p.split("/")[3]]); }
    if (p === "/api/collaborations") {
      state.listReads++;
      const result = clone(state.collaborations);
      const delay = state.delayRead; state.delayRead = null;
      if (delay) { delay.started.resolve(); await delay.release.promise; return reply(result); }
      if (state.revoked) return reply({error: "设备授权已撤销", code: "device_revoked"}, 401);
      if (state.denied) return reply({error: "远程文件访问已关闭", code: "remote_file_access_disabled"}, 403);
      if (state.offline) return reply({error: "mock offline"}, 502);
      return reply(result);
    }
    if (/^\/api\/collaborations\/[^/]+\/actions$/.test(p)) {
      assert.match(body.operation_id, uuid);
      const run = state.collaborations.find(run => run.id === p.split("/")[3]);
      const result = clone(run);
      if (body.action === "stop") { result.status = "stopping"; result.authorization.enabled = false; }
      else if (body.action === "stop_helper") result.helpers.find(helper => helper.id === body.helper_id).status = "stopping";
      else if (body.action === "approve") result.helpers.find(helper => helper.id === body.helper_id).approval = null;
      else if (body.action === "answer") result.helpers.find(helper => helper.id === body.helper_id).question = null;
      else assert.equal(body.action, "reconcile");
      result.revision++;
      if (state.actionFailure) { state.actionFailure = false; return reply({error: "传输结果未确认"}, 502); }
      state.collaborations[state.collaborations.indexOf(run)] = result;
      const delay = state.delayAction; state.delayAction = null;
      if (delay) { delay.started.resolve(); await delay.release.promise; }
      // Deliberately return a full snapshot after privacy denial. The browser
      // must ignore it, even if an older host accidentally violates redaction.
      if (state.redactedAction) return reply({...result, redacted: true, cwd: "", helpers: [], authorization: {...result.authorization, profiles: []}, events: []});
      return reply(result);
    }
    if (/^\/api\/sessions\/[^/]+$/.test(p)) {
      const provider = p.split("/")[3];
      return reply({sessions: [parent, other, {provider: "antigravity", id: "agy", title: "未核实调用方", cwd: parent.cwd},
        {provider: "codex", id: "approval-session", title: "HELPER_NATIVE_DUPLICATE", cwd: parent.cwd},
        {provider: "codex", id: "past-session", title: "PAST_HELPER_DUPLICATE", cwd: parent.cwd},
        {provider: "codex", id: "native-child", title: "HELPER_CHILD_DUPLICATE", cwd: parent.cwd}].filter(session => session.provider === provider)});
    }
    if (/^\/api\/sessions\/[^/]+\/[^/]+$/.test(p)) {
      const id = p.split("/")[4], session = [parent, other].find(session => session.id === id) || {...parent, id, title: "帮手原生历史"};
      return reply({session, transcript: {messages: [{role: "user", text: "原会话记录"}, {role: "assistant", text: id === "approval-session" ? "SENSITIVE_HELPER_HISTORY" : "普通回复"}], revision: "1"}, active: state.active?.session_id === id ? state.active : null});
    }
    if (p.endsWith("/actions") && p.startsWith("/api/sessions/")) return reply({});
    if (p === "/api/runs" && body) {
      const run = {id: "run-" + (state.runs.length + 1), session_id: body.session_id || "new-native", title: "普通会话继续", provider: body.provider, client_message_id: body.client_message_id, model: body.model, status: "running"};
      state.runs.push({...run, body}); state.active = run;
      if (body.collaboration?.enabled) {
        state.collaborations.push(collaboration({id: "collab-" + run.id, parent_run_id: run.id, parent_session_id: run.session_id, scope: body.collaboration.scope, authorization: clone(body.collaboration), created_at: state.runs.length + 10}));
      }
      return reply(run);
    }
    if (/\/api\/runs\/[^/]+\/events$/.test(p)) return route.fulfill({contentType: "text/event-stream", body: ""});
    if (/^\/api\/runs\/[^/]+$/.test(p)) {
      const run = state.runs.find(run => run.id === p.split("/")[3]) || state.active;
      return reply({...run, prompt: "普通消息", output: "", replies: [], follow_ups: []});
    }
    if (/\/api\/runs\/[^/]+\/messages$/.test(p)) return reply({id: "queued"});
    if (p === "/api/logout") return reply({});
    return reply(null);
  });
  await page.goto(origin);
  await page.locator("#workspace").waitFor();
  return {page, state, width};
}
async function sidebar({page, width}) { if (width <= 740 && await page.locator("#open-drawer").getAttribute("aria-expanded") !== "true") await page.locator("#open-drawer").click(); }
async function open(f, title = parent.title) {
  await sidebar(f);
  await f.page.locator("#session-list .session").filter({hasText: title}).click();
  await f.page.locator("#messages").getByText("原会话记录", {exact: true}).waitFor();
}
async function authorization(page) {
  await page.locator("#collaboration-configure").click();
  await page.locator("#collaboration-dialog [name=member-model] option").filter({hasText: "CLI 默认（不覆盖）"}).waitFor({state: "attached"});
  await page.locator("#collaboration-dialog .helper-member-options").evaluateAll(panels => panels.forEach(panel => { panel.open = true; }));
  return page.locator("#collaboration-dialog");
}
async function confirm(page) {
  await page.locator("#collaboration-confirm").click();
  await page.locator("#collaboration-dialog").waitFor({state: "hidden"});
}
async function send(page, prompt) { await page.locator("#prompt").fill(prompt); await page.locator("#compose-action").click(); }
async function featureBar(page, enabled = false) {
  const bar = page.locator("#collaboration-configure");
  assert.equal(await bar.getAttribute("data-enabled"), String(enabled));
  assert.equal(await bar.getAttribute("aria-label"), enabled ? "智能团队：协作设置" : "智能团队：启用协作");
  assert.equal(await bar.locator("strong").textContent(), "智能团队");
  assert.equal(await page.locator(".collaboration-controls #collaboration-disable").count(), 0, "disable belongs in settings, not a stray chip");
  const layout = await bar.evaluate(el => {
    const rect = el.getBoundingClientRect(), panel = el.closest(".composer").getBoundingClientRect();
    const input = document.querySelector("#prompt").getBoundingClientRect(), actions = document.querySelector(".compose-actions").getBoundingClientRect();
    return {height: rect.height, width: rect.width / panel.width, gap: input.top - rect.bottom,
      inputVisible: input.height >= 40 && input.bottom <= actions.top + 1, within: rect.left >= panel.left && rect.right <= panel.right};
  });
  assert.ok(layout.height >= 48 && layout.height <= 64 && layout.width > .92 && layout.within, "first-class bar fills composer width at a comfortable height");
  assert.ok(layout.gap >= 0 && layout.inputVisible, "feature bar doesn't overlap message input or actions");
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "feature bar stays within mobile viewport");
}
async function geometry(page) {
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "no horizontal document overflow");
  const clipped = await page.locator("#collaboration-dialog[open] input, #collaboration-dialog[open] select, #collaboration-dialog[open] button").evaluateAll(items => items.filter(item => {
    const r = item.getBoundingClientRect(); return r.width && (r.left < 0 || r.right > innerWidth + 1);
  }).map(item => item.name || item.textContent));
  assert.deepEqual(clipped, [], "helper controls stay within viewport");
}
const browsers = [["Chrome", chromium, {channel: "chrome"}]];
if (process.env.WEBKIT_EXECUTABLE) browsers.push(["WebKit", webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}]);
try {
  for (const [name, engine, options] of browsers) {
    const browser = await engine.launch({headless: true, ...options});
    try {
      for (const width of [320, 390, 1280]) {
        const f = await fixture(browser, width), {page, state} = f;
        try {
          assert.equal(await page.locator("#new-team, #team-history, #team-sidebar, #team-view").count(), 0, "no legacy team entry or separate create path");
          await open(f);
          await featureBar(page);
          if (process.env.NARO_COLLABORATION_SCREENSHOT) await page.screenshot({path: process.env.NARO_COLLABORATION_SCREENSHOT.replace(/\.png$/, "-" + name.toLowerCase() + "-" + width + "-off.png"), animations: "disabled"});
          await send(page, "不需要帮手的普通消息");
          await page.waitForFunction(() => document.querySelector("#compose-action-label").textContent !== "发送中");
          assert.equal(state.runs.length, 1);
          assert.equal(Object.hasOwn(state.runs[0].body, "collaboration"), false, "normal /runs keeps its original shape");
          state.active = null;
          await open(f, other.title); await open(f);
          const defaults = await page.evaluate(() => Object.fromEntries(Object.entries(localStorage).filter(([key]) => /model-preference|send-mode/.test(key))));
          let dialog = await authorization(page);
          assert.equal(await dialog.locator("[name=member-name]").inputValue(), "", "name is optional");
          assert.equal(await dialog.locator("[name=member-capability]").count(), 0, "no roles/capabilities/plans");
          assert.equal(await dialog.locator("[name=member-model]").inputValue(), "");
          assert.equal(await dialog.locator("[name=member-reasoning-effort]").inputValue(), "");
          assert.equal(await dialog.locator("[name=member-fast-mode]").inputValue(), "");
          assert.equal(await dialog.locator("[name=member-permission]").inputValue(), "read_only");
          assert.match(await dialog.locator("#collaboration-confirmation").textContent(), /CLI 默认.*账号.*原生权限.*bypass/s);
          assert.equal(state.posts.filter(call => call.path.startsWith("/api/collaborations")).length, 0, "authorization never dispatches");
          await geometry(page); await confirm(page);
          await featureBar(page, true);
          if (process.env.NARO_COLLABORATION_SCREENSHOT) await page.screenshot({path: process.env.NARO_COLLABORATION_SCREENSHOT.replace(/\.png$/, "-" + name.toLowerCase() + "-" + width + "-active.png"), animations: "disabled"});
          await send(page, "原会话里允许帮手");
          await page.locator('[data-collaboration-id="collab-run-2"]').waitFor();
          assert.equal(state.runs[1].body.session_id, "parent");
          assert.deepEqual(state.runs[1].body.collaboration.profiles[0], {...profile, id: state.runs[1].body.collaboration.profiles[0].id});
          assert.equal(state.runs[1].body.collaboration.scope, "turn");
          assert.equal(state.runs[1].body.permission_mode, "catalog/bypass", "helper null never rewrites ordinary permission preference");
          assert.equal(await page.locator("#team-view").count(), 0);
          state.active = null;
          await open(f, other.title); await open(f);
          await send(page, "后续普通轮次不延续 turn 授权");
          await page.waitForFunction(() => document.querySelector("#compose-action-label").textContent !== "发送中");
          assert.equal(Object.hasOwn(state.runs[2].body, "collaboration"), false);
          state.active = null;
          await open(f, other.title); await open(f);
          dialog = await authorization(page);
          await dialog.locator("[name=member-model]").selectOption("catalog/a");
          await dialog.locator("[name=member-reasoning-effort]").selectOption("catalog/deep");
          await dialog.locator("[name=member-fast-mode]").selectOption("false");
          assert.equal(await dialog.locator('[name=member-permission] option[value="native:catalog/bypass"]').evaluate(option => option.disabled), true);
          await dialog.locator("[name=member-permission]").selectOption("native:catalog/prompt");
          await dialog.locator("[name=helper-scope]").selectOption("session");
          await confirm(page);
          await send(page, "保存当前原生会话授权");
          await page.locator('[data-collaboration-id="collab-run-4"]').waitFor();
          const chosen = state.runs[3].body.collaboration.profiles[0];
          assert.deepEqual([chosen.model, chosen.reasoning_effort, chosen.fast_mode, chosen.permission_mode, chosen.read_only], ["catalog/a", "catalog/deep", false, "catalog/prompt", false]);
          state.active = null;
          await open(f, other.title); await open(f);
          assert.match(await page.locator("#collaboration-summary").innerText(), /当前原生会话已授权/);
          dialog = await authorization(page);
          await dialog.locator("[name=member-model]").selectOption("catalog/b");
          assert.equal(await dialog.locator("[name=member-reasoning-effort]").inputValue(), "");
          assert.equal(await dialog.locator("[name=member-fast-mode]").inputValue(), "");
          await dialog.getByRole("button", {name: "取消", exact: true}).click();
          await authorization(page);
          await page.locator("#collaboration-dialog #collaboration-disable").click();
          await page.locator('[data-collaboration-id="collab-run-4"] .helper-status').filter({hasText: "正在停止"}).waitFor();
          await send(page, "禁用后的普通轮次");
          await page.waitForFunction(() => document.querySelector("#compose-action-label").textContent !== "发送中");
          assert.deepEqual(state.runs[4].body.collaboration, {enabled: false, scope: "session", profiles: []});
          assert.deepEqual(await page.evaluate(() => Object.fromEntries(Object.entries(localStorage).filter(([key]) => /model-preference|send-mode/.test(key)))), defaults, "helper settings don't change normal saved defaults");
          assert.equal(state.posts.filter(call => ["/api/teams", "/api/team-templates"].includes(call.path)).length, 0);
          assert.deepEqual(state.errors, []);
          console.log(`${name} ${width}px: ordinary /runs, optional authorization, real catalog options, scope and disable`);
        } finally { await page.close(); }
      }
      // Inline pending, evidence, per-session isolation, history access and races.
      const f = await fixture(browser), {page, state} = f;
      try {
        state.collaborations = [collaboration({helpers: [
          helper("approval", {status: "waiting_approval", approval: {id: "approve-1", title: "检查命令", details: "SENSITIVE_SOURCE", options: [{id: "once", kind: "allow_once", label: "只允许一次"}, {id: "forever", kind: "allow_always", label: "永远允许"}]}, attempts: [{id: "past", status: "completed", session_id: "past-session", requested_options: {model: "requested-model", fast_mode: false}, effective_options: {model: "sent-model", permission_mode: "catalog/prompt"}, reported_model: "cli-reported-model", model_source: "cli", output: "必要结果", work: {agents: [{id: "native-child"}]}, changes: [{path: "proof.txt", before: "before", after: "after"}], verification: [{description: "mock test", result: "not verified"}], unverified: ["未运行真实测试"]}]}),
          helper("question", {status: "waiting_question", question: {id: "question-1", questions: [{id: "answer-key", text: "先检查哪里", allow_custom: true, options: []}]}}),
          helper("delivery", {status: "completed", output: "安全边界后的结果", delivery: "next_turn"}),
        ]})];
        await open(f);
        await page.locator('[data-helper-id="approval"]').waitFor();
        assert.equal(await page.locator("#session-list").getByText(/HELPER.*DUPLICATE/).count(), 0);
        assert.match(await page.locator("#collaboration-activity").innerText(), /原生会话下一轮交接/);
        assert.equal(await page.getByRole("button", {name: "永远允许", exact: true}).count(), 0);
        if (process.env.NARO_COLLABORATION_SCREENSHOT) await page.screenshot({path: process.env.NARO_COLLABORATION_SCREENSHOT.replace(/\.png$/, "-" + name.toLowerCase() + ".png"), animations: "disabled"});
        await page.locator('[data-helper-id="approval"] > details').evaluate(panel => { panel.open = true; });
        const attempt = page.locator('[data-helper-id="approval"] .helper-disclosure').filter({hasText: "尝试 ·"}).last();
        await attempt.locator("summary").first().click();
        assert.match(await attempt.innerText(), /requested-model.*sent-model.*cli-reported-model|cli-reported-model.*requested-model.*sent-model/s);
        assert.match(await attempt.innerText(), /before.*after.*未运行真实测试/s);
        assert.match(await page.locator("#collaboration-activity").textContent(), /Token未知费用未知/);
        const answer = page.getByRole("textbox", {name: "先检查哪里 自定义答案"});
        await answer.fill("我的草稿答案");
        state.collaborations[0].revision++;
        state.collaborations[0].events.push({kind: "progress", message: "host update"});
        await page.waitForResponse(res => new URL(res.url()).pathname === "/api/collaborations");
        assert.equal(await answer.inputValue(), "我的草稿答案", "polling preserves pending drafts and focus");
        state.actionFailure = true;
        await page.getByRole("button", {name: "只允许一次", exact: true}).click();
        await page.getByText(/传输结果未确认.*operation_id/).waitFor();
        await page.getByRole("button", {name: "只允许一次", exact: true}).click();
        await page.getByRole("button", {name: "只允许一次", exact: true}).waitFor({state: "hidden"});
        const approvals = state.posts.filter(call => call.body.action === "approve");
        assert.equal(approvals[0].body.operation_id, approvals[1].body.operation_id, "explicit retry reuses UUID");
        assert.deepEqual([approvals[1].body.helper_id, approvals[1].body.approval_id, approvals[1].body.option_id], ["approval", "approve-1", "once"]);
        await page.getByRole("button", {name: "提交帮手答案", exact: true}).click();
        await page.getByRole("button", {name: "提交帮手答案", exact: true}).waitFor({state: "hidden"});
        assert.deepEqual(state.posts.find(call => call.body.action === "answer").body.answers, {"answer-key": ["我的草稿答案"]});
        await open(f, other.title);
        assert.equal(await page.locator("#collaboration-activity").isVisible(), false, "activity never leaks across selected sessions");
        await open(f);
        await page.locator('[data-helper-id="approval"] > details').evaluate(panel => { panel.open = true; });
        await page.getByRole("button", {name: "查看帮手原生会话历史", exact: true}).first().click();
        await page.getByText("SENSITIVE_HELPER_HISTORY", {exact: true}).waitFor();
        await open(f);
        // Reintroduce an approval so rejection remains actionable under denial.
        state.collaborations[0].helpers[0].approval = {id: "approval-sensitive", title: "敏感操作", details: "SENSITIVE_APPROVAL"};
        state.collaborations[0].helpers[1].question = {id: "secret-question", questions: [{id: "secret", text: "敏感问题", allow_custom: true, secret: true, options: []}]};
        state.collaborations[0].revision++;
        await page.getByRole("textbox", {name: "敏感问题 自定义答案"}).waitFor();
        await page.getByRole("textbox", {name: "敏感问题 自定义答案"}).fill("SENSITIVE_DRAFT");
        const delay = {started: Promise.withResolvers(), release: Promise.withResolvers()}; state.delayRead = delay;
        await delay.started.promise;
        state.denied = true;
        // An options read denies access while an earlier collaboration read is in flight.
        await page.locator("#collaboration-configure").click();
        await page.getByText(/旧结果、源码、差异和答案草稿已清除/).waitFor();
        assert.equal(await page.getByRole("textbox", {name: "敏感问题 自定义答案"}).count(), 0);
        assert.equal(await page.locator("#collaboration-configure").isDisabled(), true);
        delay.release.resolve();
        await page.waitForResponse(res => new URL(res.url()).pathname === "/api/collaborations");
        assert.doesNotMatch(await page.locator("#collaboration-activity").textContent(), /SENSITIVE|必要片段|proof.txt|安全边界后的结果/);
        assert.equal(await page.locator("#session-list").getByText(/HELPER.*DUPLICATE/).count(), 0, "opaque helper IDs remain deduplicated after cache clearing");
        await page.getByRole("button", {name: "拒绝帮手本次审批", exact: true}).click();
        await page.getByRole("button", {name: "拒绝帮手本次审批", exact: true}).waitFor({state: "hidden"});
        assert.equal(state.posts.filter(call => call.body.action === "approve").at(-1).body.allow, false);
        assert.doesNotMatch(await page.locator("#collaboration-activity").textContent(), /SENSITIVE|必要片段|proof.txt/);
        await page.getByRole("button", {name: "停止帮手并撤销授权", exact: true}).click();
        await page.locator("#collaboration-activity").getByText(/已请求停止/).waitFor();
        assert.match(await page.locator("#collaboration-activity").textContent(), /文件与历史保留/);
        assert.deepEqual(state.errors, []);
        console.log(`${name}: inline pending/evidence/history, UUID retry, privacy clearing and late read/action rejection`);
      } finally { await page.close(); }
      const redacted = await fixture(browser);
      try {
        redacted.state.collaborations = [collaboration({helpers: [helper("approval", {approval: {id: "redacted-approval", title: "单次操作", details: "SECRET_MARKER_200"}})]})];
        await open(redacted);
        await redacted.page.getByText("SECRET_MARKER_200", {exact: true}).waitFor();
        const delay = {started: Promise.withResolvers(), release: Promise.withResolvers()}; redacted.state.delayRead = delay;
        await delay.started.promise;
        redacted.state.redactedAction = true; redacted.state.denied = true;
        await redacted.page.getByRole("button", {name: "拒绝", exact: true}).click();
        await redacted.page.locator("#collaboration-configure").waitFor({state: "visible"});
        await redacted.page.getByText(/旧结果、源码、差异和答案草稿已清除/).waitFor();
        assert.equal(await redacted.page.locator("#collaboration-configure").isDisabled(), true, "HTTP 200 redacted is a privacy boundary");
        assert.doesNotMatch(await redacted.page.locator("#collaboration-activity").textContent(), /SECRET_MARKER_200/);
        assert.equal(await redacted.page.getByRole("button", {name: "拒绝帮手本次审批", exact: true}).count(), 0, "redacted successful reject clears opaque approval");
        delay.release.resolve();
        await redacted.page.waitForResponse(res => new URL(res.url()).pathname === "/api/collaborations");
        assert.doesNotMatch(await redacted.page.locator("#collaboration-activity").textContent(), /SECRET_MARKER_200/);
        assert.deepEqual(redacted.state.errors, []);
        console.log(`${name}: successful redacted actions invalidate cached content and in-flight reads`);
      } finally { await redacted.page.close(); }
      const revocation = await fixture(browser);
      try {
        revocation.state.collaborations = [collaboration({helpers: [helper("approval", {output: "SECRET_REVOKED"})]})];
        await open(revocation);
        await revocation.page.getByText("SECRET_REVOKED", {exact: true}).first().waitFor();
        const dialog = await authorization(revocation.page);
        await dialog.locator("[name=member-name]").fill("SECRET_CONFIG_DRAFT");
        revocation.state.revoked = true;
        await revocation.page.locator("#gate").waitFor();
        assert.equal(await revocation.page.locator("#collaboration-dialog").textContent(), "");
        assert.equal(await revocation.page.locator("#collaboration-activity").textContent(), "");
        assert.equal(await revocation.page.locator("#collaboration-summary").textContent(), "当前 AI 主导，按需协作");
        assert.deepEqual(revocation.state.errors, []);
        console.log(`${name}: device revocation clears authorization, snapshots and drafts`);
      } finally { await revocation.page.close(); }
      const saved = await fixture(browser);
      try {
        await open(saved);
        const dialog = await authorization(saved.page);
        const member = dialog.locator(".helper-member-editor").first();
        await member.locator("[name=member-name]").fill("我的帮手偏好");
        await member.locator("[name=member-model]").selectOption("catalog/a");
        await member.locator("[name=member-reasoning-effort]").selectOption("catalog/deep");
        await member.locator("[name=member-fast-mode]").selectOption("false");
        await member.locator("[name=member-permission]").selectOption("native:catalog/prompt");
        assert.equal(saved.state.posts.length, 0, "draft helper options neither save nor authorize");
        await member.getByRole("button", {name: "保存配置偏好（不授权）", exact: true}).click();
        await dialog.getByText(/已保存到此电脑，仅配置偏好/).waitFor();
        const preference = clone(saved.state.preferences[0]);
        assert.equal(preference.name, "我的帮手偏好");
        assert.equal(saved.state.runs.length, 0, "saving preferences never starts a run or grants authorization");
        assert.equal(saved.state.posts.filter(call => call.path !== "/api/helper-profiles").length, 0);
        await dialog.getByRole("button", {name: "取消", exact: true}).click();
        const reload = await authorization(saved.page);
        await reload.getByText("复用帮手配置偏好（可选，不代表授权）", {exact: true}).click();
        await reload.getByRole("button", {name: "读取帮手配置偏好", exact: true}).click();
        await reload.locator("[name=helper-preference]").selectOption("0");
        await reload.getByRole("button", {name: "载入配置（仍需确认授权）", exact: true}).click();
        const restored = reload.locator(".helper-member-editor").last();
        await restored.locator('[name=member-model] option[value="catalog/a"]').waitFor({state: "attached"});
        assert.equal(await restored.getAttribute("data-member-id"), preference.id, "reusable preferences keep stable IDs");
        assert.equal(await restored.locator("[name=member-reasoning-effort]").inputValue(), "catalog/deep");
        assert.equal(await restored.locator("[name=member-fast-mode]").inputValue(), "false");
        assert.equal(await restored.locator("[name=member-permission]").inputValue(), "native:catalog/prompt");
        await reload.getByRole("button", {name: "取消", exact: true}).click();
        assert.equal(await saved.page.locator("#collaboration-summary").textContent(), "当前 AI 主导，按需协作", "neither saving nor loading preferences authorizes helpers");
        await open(saved, "未核实调用方");
        await saved.page.locator("#collaboration-configure").click();
        await saved.page.getByText(/调用方接入未核实；不支持材料只读/).waitFor();
        assert.equal(await saved.page.locator("#collaboration-confirm").count(), 0);
        assert.deepEqual(saved.state.errors, []);
        console.log(`${name}: helper preference save/load without authorization and unsupported caller gating`);
      } finally { await saved.page.close(); }
    } finally { await browser.close(); }
  }
} finally { await new Promise(resolve => server.close(resolve)); }
