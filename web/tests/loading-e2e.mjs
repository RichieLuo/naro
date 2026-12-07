import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import {pathToFileURL} from "node:url";
import path from "node:path";

const modulePath = process.env.PLAYWRIGHT_MODULE;
const {chromium, webkit} = await import(modulePath ? pathToFileURL(path.resolve(modulePath)).href : "playwright");
const publicDir = new URL("../public/", import.meta.url);
const types = {".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".json": "application/json"};
const server = createServer(async (request, response) => {
  const {pathname} = new URL(request.url, "http://localhost");
  const file = pathname === "/" ? "/index.html" : pathname;
  try {
    if (file.includes("..")) throw new Error();
    const bytes = await readFile(new URL(`.${file}`, publicDir));
    response.setHeader("Content-Type", types[path.extname(file)] ?? "application/octet-stream");
    response.end(bytes);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));

const session = {provider: "codex", id: "test", title: "Test session", cwd: "/workspace/naro", preview: "Transcript preview"};
const messages = [{role: "assistant", text: "Loaded transcript"}];
const browsers = [["Chrome", chromium, {channel: "chrome"}]];
if (process.env.WEBKIT_EXECUTABLE) browsers.push(["WebKit", webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}]);

async function expectCentered(page, id, viewport) {
  const spinner = page.locator(`#${id} .loading-spinner`);
  await spinner.waitFor({state: "visible"});
  const offset = await spinner.evaluate((node, viewport) => {
    const region = document.querySelector(viewport).getBoundingClientRect();
    const horizontal = node.closest(".rail")?.getBoundingClientRect() ?? region;
    const {x, y, width, height} = node.getBoundingClientRect();
    return [x + width / 2 - (horizontal.x + horizontal.width / 2), y + height / 2 - (region.y + region.height / 2)];
  }, viewport);
  assert.ok(offset.every(delta => Math.abs(delta) <= 1), `${id} is offset by ${offset.join(", ")} px`);
}

async function verifyLoading(browser, width, reducedMotion) {
  const timezoneId = width < 740 ? "Asia/Hong_Kong" : "America/Los_Angeles";
  const page = await browser.newPage({viewport: {width, height: 874}, serviceWorkers: "block", reducedMotion, timezoneId});
  const inventory = Promise.withResolvers();
  let history = Promise.withResolvers();
  const usage = {windows: [{period: "24h", providers: [],
    total: {input_tokens: 140, output_tokens: 55, cache_read_tokens: 0, cache_write_tokens: 0}}]};
  const quotas = new Map([
    ["codex", {limits: [{name: "Quota for Codex", windows: [{label: "5 小时", remaining_percent: 63}]}]}],
    ["claude", {limits: [{name: "Quota for Claude", windows: [{label: "7 天", remaining_percent: 28}]}]}],
  ]);
  const usageRequests = [];
  page.on("request", request => {
    const {pathname} = new URL(request.url());
    if (pathname === "/api/usage" || pathname.startsWith("/api/quotas/")) usageRequests.push(pathname);
  });
  let tokenRefresh;
  let quotaRefresh;
  let quotaRejected = false;
  let usageFailed = false;
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  try {
    await page.clock.setFixedTime(new Date("2026-12-02T17:30:00Z"));
    await page.route("**/api/**", async route => {
      const {pathname} = new URL(route.request().url());
      let json = null;
      if (pathname === "/api/access") json = {paired: true, online: true};
      else if (pathname === "/api/activity") json = {running: [], finished: []};
      else if (pathname === "/api/usage") {
        if (tokenRefresh) await tokenRefresh.promise;
        if (usageFailed) {
          await route.fulfill({status: 502, json: {error: "Usage temporarily unavailable"}});
          return;
        }
        json = usage;
      } else if (pathname.startsWith("/api/quotas/")) {
        if (quotaRejected) {
          await route.fulfill({status: 401, json: {code: "device_revoked"}});
          return;
        }
        if (quotaRefresh) await quotaRefresh.promise;
        if (usageFailed) {
          await route.fulfill({status: 502, json: {error: "Quota temporarily unavailable"}});
          return;
        }
        json = quotas.get(pathname.split("/").at(-1));
      }
      else if (pathname === "/api/conversations/test") {
        await history.promise;
        json = {conversation: session, transcript: {messages, revision: "1"}};
      } else if (pathname === "/api/workspace") {
        await inventory.promise;
        json = {conversations: [session], projects: []};
      } else if (pathname.startsWith("/api/models/")) json = {models: []};
      await route.fulfill({json});
    });
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    const mobile = width < 740;
    if (mobile) await page.locator("#open-drawer").click();
    await expectCentered(page, "inventory-loading", ".rail-list");
    inventory.resolve();
    await page.locator("#inventory-loading").waitFor({state: "hidden"});

    const row = page.locator("#session-list .session").getByText(session.title, {exact: true});
    await row.click();
    await expectCentered(page, "history-loading", "#conversation");
    if (reducedMotion === "reduce") {
      assert.equal(await page.locator("#history-loading .loading-spinner").evaluate(node => getComputedStyle(node).animationName), "none");
    }
    history.resolve();
    const transcript = page.locator("#messages").getByText(messages[0].text, {exact: true});
    await transcript.waitFor();
    assert.equal(await page.locator("#history-loading").isVisible(), false);

    await page.locator(mobile ? "#quick-new" : "#new-chat").click();
    if (mobile) await page.locator("#open-drawer").click();
    history = Promise.withResolvers();
    const refresh = page.waitForRequest(request => new URL(request.url()).searchParams.get("since") === "1");
    await row.click();
    await refresh;
    assert.equal(await transcript.isVisible(), true);
    assert.equal(await page.locator("#history-loading").isVisible(), false);
    history.resolve();

    async function openUsage() {
      if (mobile) await page.locator("#open-drawer").click();
      await page.locator("#open-quota").click();
    }
    await openUsage();
    const account = page.locator('[data-usage-section="quota"]');
    const tokenTab = page.locator('[data-usage-section="tokens"]');
    const quota = page.locator("#quota-details").getByText("Quota for Codex");
    await quota.waitFor();
    await tokenTab.click();
    const tokens = page.locator(".token-total");
    await tokens.waitFor();
    async function expectLocalUpdated(id) {
      const text = await page.locator(id).textContent();
      const localTime = new Intl.DateTimeFormat("zh-CN", {
        dateStyle: "medium", timeStyle: "short", timeZone: timezoneId,
      }).format(new Date("2026-12-02T17:30:00Z"));
      const utcTime = new Intl.DateTimeFormat("zh-CN", {
        dateStyle: "medium", timeStyle: "short", timeZone: "UTC",
      }).format(new Date("2026-12-02T17:30:00Z"));
      assert.equal(text, `最近更新 ${localTime}`);
      assert.notEqual(text, `最近更新 ${utcTime}`);
    }
    await expectLocalUpdated("#token-updated");
    await account.click();
    await quota.waitFor();
    await expectLocalUpdated("#quota-updated");
    const codexBounds = await page.locator("#quota-details").boundingBox();
    await page.locator("#quota-engine-choice").click();
    await page.locator('#quota-engine-choice-options [data-value="claude"]').click();
    await page.getByText("Quota for Claude", {exact: true}).waitFor();
    await page.locator("#quota-engine-choice").click();
    await page.locator('#quota-engine-choice-options [data-value="codex"]').click();
    assert.equal(await quota.isVisible(), true);
    assert.equal(await page.locator("#quota-status").isVisible(), false);

    await tokenTab.click();
    await page.locator("#back-quota").click();
    await openUsage();
    assert.equal(await quota.isVisible(), true);
    assert.equal(await tokens.isVisible(), false);
    assert.deepEqual(usageRequests, [
      "/api/quotas/codex", "/api/usage", "/api/quotas/codex", "/api/quotas/claude",
      "/api/quotas/codex", "/api/usage", "/api/quotas/codex",
    ]);

    quotaRefresh = Promise.withResolvers();
    const quotaRequest = page.waitForRequest(request => new URL(request.url()).pathname === "/api/quotas/codex");
    await page.locator("#refresh-quota").click();
    await quotaRequest;
    assert.equal(await quota.isVisible(), true);
    assert.equal(await page.locator("#quota-status").isVisible(), false);
    assert.deepEqual(await page.locator("#quota-details").boundingBox(), codexBounds);
    quotas.get("codex").limits[0].windows[0].remaining_percent = 72;
    quotaRefresh.resolve();
    await page.locator("#quota-details").getByText(/72%/).waitFor();

    // Reload the page to force restoration from IndexedDB.
    await page.locator("#back-quota").click();
    history = Promise.withResolvers();
    await page.reload();
    if (mobile) await page.locator("#open-drawer").click();
    const diskRefresh = page.waitForRequest(request => new URL(request.url()).searchParams.get("since") === "1");
    await row.click();
    await diskRefresh;
    assert.equal(await transcript.isVisible(), true);
    assert.equal(await page.locator("#history-loading").isVisible(), false);
    history.resolve();

    const requestsBeforeReopen = [...usageRequests];
    tokenRefresh = Promise.withResolvers();
    quotaRefresh = Promise.withResolvers();
    await openUsage();
    await page.locator("#quota-details").getByText(/72%/).waitFor();
    await page.waitForFunction(() => document.querySelector("#refresh-quota")?.disabled === false);
    assert.deepEqual(usageRequests, [...requestsBeforeReopen, "/api/quotas/codex"]);

    const oldQuotaDate = await page.locator("#quota-updated").textContent();
    assert.ok(oldQuotaDate.includes("最近更新"));
    await page.clock.setFixedTime(new Date("2027-12-02T17:30:00Z"));
    const restoredRequest = page.waitForRequest(request => new URL(request.url()).pathname === "/api/quotas/codex");
    await page.reload();
    await restoredRequest;
    await page.locator("#quota-details").getByText(/72%/).waitFor();
    assert.equal(await page.locator("#quota-updated").textContent(), oldQuotaDate);
    const refreshButton = page.locator("#refresh-quota");
    assert.equal(await refreshButton.isEnabled(), true);
    assert.equal(await page.locator("#quota-status").isVisible(), false);
    const requestsDuringRefresh = usageRequests.length;
    await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
    assert.equal(usageRequests.length, requestsDuringRefresh, "foreground must join an existing fetch");
    quotas.get("codex").limits[0].windows[0].remaining_percent = 75;
    quotaRefresh.resolve();
    await page.locator("#quota-details").getByText(/75%/).waitFor();
    assert.notEqual(await page.locator("#quota-updated").textContent(), oldQuotaDate);

    const tokenRequest = page.waitForRequest(request => new URL(request.url()).pathname === "/api/usage");
    await page.locator('[data-usage-section="tokens"]').click();
    await tokenRequest;
    await tokens.waitFor();
    assert.match(await tokens.textContent(), /195/);
    const oldTokenDate = await page.locator("#token-updated").textContent();
    assert.ok(oldTokenDate.includes("最近更新"));
    assert.equal(await refreshButton.isEnabled(), true);
    assert.equal(await page.locator("#token-status").isVisible(), false);
    usage.windows[0].total.output_tokens = 60;
    tokenRefresh.resolve();
    await page.waitForFunction(() => document.querySelector(".token-total")?.textContent.startsWith("200"));
    assert.notEqual(await page.locator("#token-updated").textContent(), oldTokenDate);

    // Returning to the foreground revalidates, even when the page has stayed open.
    await page.clock.setFixedTime(new Date("2027-12-02T18:30:00Z"));
    usage.windows[0].total.output_tokens = 65;
    const foregroundToken = page.waitForRequest(request => new URL(request.url()).pathname === "/api/usage");
    await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
    await foregroundToken;
    await page.waitForFunction(() => document.querySelector(".token-total")?.textContent.startsWith("205"));

    const requestsBeforeBackground = usageRequests.length;
    await page.evaluate(() => {
      Object.defineProperty(document, "visibilityState", {configurable: true, value: "hidden"});
      document.dispatchEvent(new Event("visibilitychange"));
      window.dispatchEvent(new Event("online"));
    });
    assert.equal(usageRequests.length, requestsBeforeBackground, "hidden pages must not refresh");
    usage.windows[0].total.output_tokens = 66;
    const restoredToken = page.waitForRequest(request => new URL(request.url()).pathname === "/api/usage");
    await page.evaluate(() => {
      delete document.visibilityState;
      window.dispatchEvent(new PageTransitionEvent("pageshow", {persisted: true}));
    });
    await restoredToken;
    await page.waitForFunction(() => document.querySelector(".token-total")?.textContent.startsWith("206"));

    quotas.get("codex").limits[0].windows[0].remaining_percent = 76;
    await account.click();
    await page.locator("#quota-details").getByText(/76%/).waitFor();
    const previousDate = await page.locator("#quota-updated").textContent();
    usageFailed = true;
    await page.clock.setFixedTime(new Date("2027-12-02T19:30:00Z"));
    const failedQuota = page.waitForRequest(request => new URL(request.url()).pathname === "/api/quotas/codex");
    await page.evaluate(() => window.dispatchEvent(new Event("online")));
    await failedQuota;
    await page.locator("#quota-status").getByText("Quota temporarily unavailable").waitFor();
    assert.equal(await page.locator("#quota-details").getByText(/76%/).isVisible(), true);
    assert.equal(await page.locator("#quota-updated").textContent(), previousDate);
    const tokenDateBeforeFailure = await page.locator("#token-updated").textContent();
    await page.locator('[data-usage-section="tokens"]').click();
    await page.locator("#token-status").getByText("Usage temporarily unavailable").waitFor();
    assert.match(await tokens.textContent(), /206/);
    assert.equal(await page.locator("#token-updated").textContent(), tokenDateBeforeFailure);
    usageFailed = false;
    quotas.get("codex").limits[0].windows[0].remaining_percent = 77;
    await account.click();
    await page.locator("#quota-details").getByText(/77%/).waitFor();
    await page.locator("#quota-status").waitFor({state: "hidden"});

    // Manual refresh still joins a pending background fetch instead of duplicating it.
    quotaRefresh = Promise.withResolvers();
    const newQuotaRequest = page.waitForRequest(request => new URL(request.url()).pathname === "/api/quotas/codex");
    await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
    await newQuotaRequest;
    const beforeManualRefresh = usageRequests.length;
    await refreshButton.click();
    assert.equal(usageRequests.length, beforeManualRefresh);
    assert.equal(await refreshButton.isEnabled(), false);
    quotas.get("codex").limits[0].windows[0].remaining_percent = 78;
    quotaRefresh.resolve();
    await page.locator("#quota-details").getByText(/78%/).waitFor();
    quotaRejected = true;
    await refreshButton.click();
    await page.locator("#gate").waitFor();
    assert.equal(await page.evaluate(() =>
      Object.keys(localStorage).some(key => key.startsWith("narolink.usage-reports.v1:"))), false);
    assert.deepEqual(errors, []);
  } finally {
    inventory.resolve();
    history.resolve();
    tokenRefresh?.resolve();
    quotaRefresh?.resolve();
    await page.close();
  }
}

async function verifyConversationRestore(browser, width) {
  const page = await browser.newPage({viewport: {width, height: 874}, serviceWorkers: "block"});
  const model = "test-model";
  const first = {...session, model};
  const second = {...first, id: "other", title: "Other conversation"};
  let transcript = {messages, model, reasoning_effort: "high", revision: "1"};
  let snapshot = null;
  let refreshGate;
  let streamGate;
  const speedValues = [];
  const efforts = [];
  try {
    await page.route("**/api/**", async route => {
      const url = new URL(route.request().url());
      let json = null;
      if (url.pathname === "/api/access") json = {paired: true, online: true};
      else if (url.pathname === "/api/activity") {
        json = {running: snapshot?.status === "running" ? [snapshot] : [], finished: []};
      } else if (url.pathname === "/api/models/codex") {
        json = {models: [{id: model, fast_mode: true, default_fast_mode: false, default_reasoning_effort: "medium",
          reasoning_efforts: ["medium", "high", "ultra"].map(id => ({id, label: id}))}], default_model: model};
      } else if (url.pathname === `/api/sessions/codex/${first.id}`) {
        if (refreshGate) await refreshGate.promise;
        json = {session: first, transcript, active: snapshot?.status === "running" ? snapshot : null};
      } else if (url.pathname === `/api/sessions/codex/${second.id}`) {
        json = {session: second, transcript: {messages: [], model, reasoning_effort: "medium", revision: "other"}};
      } else if (url.pathname.startsWith("/api/sessions/")) {
        json = {sessions: url.pathname.endsWith("/codex") ? [first, second] : []};
      } else if (url.pathname === "/api/runs" && route.request().method() === "POST") {
        const request = route.request().postDataJSON();
        speedValues.push(request.fast_mode);
        efforts.push(request.reasoning_effort);
        if (request.prompt === "Standard message") {
          await route.fulfill({status: 400, json: {error: "Test send failure"}});
          return;
        }
        const opening = speedValues.length === 1;
        snapshot = {id: `run-${speedValues.length}`, provider: "codex", session_id: first.id,
          title: first.title, model, status: opening ? "running" : "complete", prompt: request.prompt,
          client_message_id: request.client_message_id, follow_ups: [],
          replies: [{after: null, text: opening ? "Streaming reply" : "Reply to " + request.prompt}]};
        if (!opening) {
          transcript = {messages: [...transcript.messages, {role: "user", text: request.prompt},
            {role: "assistant", text: snapshot.replies[0].text}], model, revision: String(speedValues.length + 1)};
        }
        json = snapshot;
      } else if (url.pathname.endsWith("/events") && snapshot) {
        if (streamGate) await streamGate.promise;
        await route.fulfill({contentType: "text/event-stream", body: `event: snapshot\ndata: ${JSON.stringify(snapshot)}\n\n`});
        return;
      } else if (url.pathname === `/api/runs/${snapshot?.id}`) json = snapshot;
      await route.fulfill({json});
    });
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    async function open(target) {
      if (width < 740) await page.locator("#open-drawer").click();
      await page.locator("#session-list .session").getByText(target.title, {exact: true}).click();
    }
    async function send(prompt) {
      await page.locator("#prompt").fill(prompt);
      await page.locator("#compose-action").click();
    }

    await open(first);
    const past = page.locator("#messages").getByText(messages[0].text, {exact: true});
    await past.waitFor();
    const summary = page.locator("#model-summary");
    await page.getByText(model + " · high", {exact: true}).waitFor();
    await page.locator("#models").click();
    await page.locator('#model-options [data-effort="ultra"]').click();
    await page.locator("#models").click();
    const speed = page.locator("#model-speed");
    await speed.click();
    await send("Fast message");
    const live = page.locator("#live").getByText("Streaming reply", {exact: true});
    await live.waitFor();

    // Block both network refreshes so the old transcript, prompt and streaming text must come from memory.
    refreshGate = Promise.withResolvers();
    streamGate = Promise.withResolvers();
    await open(second);
    assert.equal(await speed.getAttribute("aria-pressed"), "false");
    assert.equal(await summary.textContent(), model + " · medium");
    // Changing only speed in a second conversation must preserve the new-chat effort.
    await speed.click();
    const savedEffort = await page.evaluate(() => {
      const key = Object.keys(localStorage).find(key => key.startsWith("narolink.model-preference") && key.endsWith(":codex"));
      return JSON.parse(localStorage.getItem(key)).effort;
    });
    assert.equal(savedEffort, "ultra");
    const historyRefresh = page.waitForRequest(request => new URL(request.url()).searchParams.get("since") === "1");
    await open(first);
    await historyRefresh;
    assert.equal(await summary.textContent(), model + " · ultra");
    assert.equal(await past.isVisible(), true);
    assert.equal(await live.isVisible(), true);
    assert.equal(await page.locator("#live").getByText("Fast message", {exact: true}).isVisible(), true);
    assert.equal(await page.locator("#history-loading").isVisible(), false);
    assert.equal(await speed.getAttribute("aria-pressed"), "true");
    await page.waitForFunction(() => getComputedStyle(document.querySelector("#model-speed path")).fill !== "none");

    snapshot = {...snapshot, status: "complete", replies: [{after: null, text: "Finished reply"}]};
    transcript = {messages: [...messages, {role: "user", text: "Fast message"}, {role: "assistant", text: "Finished reply"}],
      model, revision: "2"};
    refreshGate.resolve();
    streamGate.resolve();
    await page.locator("#messages").getByText("Finished reply", {exact: true}).waitFor();
    await page.locator("#live").getByText("Finished reply", {exact: true}).waitFor({state: "hidden"});

    await open(second);
    await open(first);
    assert.equal(await speed.getAttribute("aria-pressed"), "true");
    await send("Another fast message");
    await page.locator("#messages").getByText("Reply to Another fast message", {exact: true}).waitFor();
    await speed.click();
    await open(second);
    await open(first);
    assert.equal(await speed.getAttribute("aria-pressed"), "false");
    const submitted = page.waitForRequest(request => request.method() === "POST" && new URL(request.url()).pathname === "/api/runs");
    await send("Standard message");
    assert.equal((await submitted).postDataJSON().fast_mode, false);
    assert.deepEqual(speedValues.slice(0, 2), [true, true]);
    assert.deepEqual(efforts, ["ultra", "ultra", "ultra"]);
    await page.locator("#live .message-delivery-error").waitFor();
    await open(second);
    await open(first);
    assert.equal(await page.locator("#live").getByText("Standard message", {exact: true}).isVisible(), true);
    assert.equal(await page.locator("#live .message-delivery-error").isVisible(), true);
    await page.reload();
    await open(first);
    await page.getByText(model + " · ultra", {exact: true}).waitFor();
  } finally {
    refreshGate?.resolve();
    streamGate?.resolve();
    await page.close();
  }
}

async function verifyActiveRunHandoff(browser) {
  const page = await browser.newPage({viewport: {width: 1280, height: 874}, serviceWorkers: "block"});
  page.setDefaultTimeout(8000);
  const oldStream = Promise.withResolvers();
  const nextStream = Promise.withResolvers();
  const oldHistory = Promise.withResolvers();
  const older = {id: "old-run", provider: "codex", session_id: session.id, title: session.title,
    status: "running", prompt: "Earlier request", replies: [{after: null, text: "Earlier reply still streaming"}]};
  let next = {...older, id: "next-run", active_provider: "claude", prompt: "New Claude request",
    replies: [{after: null, provider: "claude", text: "Latest Claude reply"}],
    follow_ups: [{id: "queued-turn", provider: "antigravity", mode: "queue", delivery: "pending", prompt: "Queued request"}]};
  const oldTerminal = {...older, status: "complete", replies: [{after: null, text: "Delayed terminal reply"}]};
  let advanced = false;
  let oldConnections = 0;
  let historyRequested = false;
  try {
    await page.route("**/api/**", async route => {
      const pathname = new URL(route.request().url()).pathname;
      const active = advanced ? next : older;
      let json = null;
      if (pathname === "/api/access") json = {paired: true, online: true};
      else if (pathname === "/api/activity") json = {running: [active], finished: advanced ? [oldTerminal] : []};
      else if (pathname === `/api/sessions/codex/${session.id}`) {
        if (!historyRequested) {
          historyRequested = true;
          await oldHistory.promise;
          json = {session, transcript: {messages, revision: "1"}, active: older};
        } else json = {session, transcript: {messages, revision: "1"}, active};
      } else if (pathname.startsWith("/api/sessions/")) {
        json = {sessions: pathname.endsWith("/codex") ? [session] : []};
      } else if (pathname.startsWith("/api/models/")) json = {models: []};
      else if (pathname === "/api/runs/old-run") json = advanced ? oldTerminal : older;
      else if (pathname === "/api/runs/next-run") json = next;
      else if (pathname.endsWith("/events")) {
        let snapshot;
        if (pathname === "/api/runs/old-run/events") {
          if (++oldConnections > 1) await oldStream.promise;
          snapshot = advanced ? oldTerminal : older;
        } else {
          await nextStream.promise;
          snapshot = next;
        }
        await route.fulfill({contentType: "text/event-stream", body: `event: snapshot\ndata: ${JSON.stringify(snapshot)}\n\n`});
        return;
      }
      await route.fulfill({json});
    });
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    await page.locator("#session-list .session.running").getByText(session.title, {exact: true}).click();
    const live = page.locator("#live");
    await live.getByText("Earlier reply still streaming", {exact: true}).waitFor();
    advanced = true;
    await live.getByText("Latest Claude reply", {exact: true}).waitFor();
    assert.equal(await live.getByText(older.prompt, {exact: true}).count(), 0);
    assert.equal(await live.getByText(next.prompt, {exact: true}).count(), 1);
    await page.locator("#pending-messages").getByText("Queued request", {exact: true}).waitFor();

    // Neither delayed history nor the old stream can take ownership from the visible run.
    oldHistory.resolve();
    oldStream.resolve();
    await page.locator("#messages").getByText(messages[0].text, {exact: true}).waitFor();
    assert.equal(await live.getByText("Latest Claude reply", {exact: true}).count(), 1);
    next = {...next, active_provider: "antigravity", turn_elapsed_ms: 100,
      follow_ups: [{...next.follow_ups[0], delivery: "sent"}],
      replies: [{after: null, provider: "claude", text: "Claude reply completed"},
        {after: "queued-turn", provider: "antigravity", text: "Latest queued Antigravity reply"}]};
    nextStream.resolve();
    await live.getByText("Latest queued Antigravity reply", {exact: true}).waitFor();
    assert.equal(await live.getByText("Delayed terminal reply", {exact: true}).count(), 0);
    assert.equal(await live.getByText("Queued request", {exact: true}).count(), 1);
    assert.equal(await page.locator("#pending-messages").getByText("Queued request", {exact: true}).count(), 0);
  } finally {
    oldHistory.resolve();
    oldStream.resolve();
    nextStream.resolve();
    await page.close();
  }
}

try {
  for (const [name, engine, options] of browsers) {
    const browser = await engine.launch({headless: true, ...options});
    try {
      for (const [width, motion] of [[402, "no-preference"], [1280, "reduce"]]) {
        await verifyLoading(browser, width, motion);
        console.log(`${name} ${width}px: cached history, Token usage and quotas stay visible`);
        await verifyConversationRestore(browser, width);
        console.log(`${name} ${width}px: switching chats restores the live reply, speed and reasoning effort`);
      }
      await verifyActiveRunHandoff(browser);
      console.log(`${name}: active run supersedes a stale stream and advances to the queued turn`);
    } finally {
      await browser.close();
    }
  }
} finally {
  await new Promise(resolve => server.close(resolve));
}
