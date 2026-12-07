import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {pathToFileURL} from "node:url";

const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const instant = new Date("2026-12-02T17:30:00Z");
const seconds = instant.getTime() / 1000;
const codexCounts = {input_tokens: 140, output_tokens: 55, cache_read_tokens: 80};
const emptyProviders = ["codex", "claude", "antigravity"].map(provider => ({provider, counts: null, partial: false}));
const api = {
  "/api/access": {paired: true, online: true},
  "/api/activity": {running: [], finished: []},
  "/api/workspace": {projects: [], conversations: [
    {id: "session", title: "Timezone fixture", cwd: "/workspace/naro", updated_at: seconds},
  ]},
  "/api/usage": {windows: [
    {period: "24h", total: codexCounts, providers: [
      {provider: "codex", counts: codexCounts, partial: true}, ...emptyProviders.slice(1),
    ]},
    {period: "7d", total: null, providers: emptyProviders},
  ]},
  "/api/quotas/codex": {limits: [{name: "Codex quota", windows: [
    {label: "5 小时", remaining_percent: 63, resets_at: seconds},
  ]}]},
};
const types = {".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".json": "application/json"};
const server = createServer(async (request, response) => {
  const {pathname} = new URL(request.url, "http://localhost");
  if (pathname.startsWith("/api/")) {
    response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(api[pathname] ?? {}));
    return;
  }
  try {
    const file = pathname === "/" ? "index.html" : pathname.slice(1);
    const bytes = await readFile(new URL(file, root));
    response.writeHead(200, {"Content-Type": types[path.extname(file)] ?? "application/octet-stream"}).end(bytes);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;

const hongKong = "Asia/Hong_Kong";
const losAngeles = "America/Los_Angeles";
const updatedFormat = {dateStyle: "medium", timeStyle: "short"};
const quotaFormat = {month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false};
const sessionFormat = {month: "short", day: "numeric"};

async function verifyTimes(browser, width) {
  const mobile = width < 740;
  const engine = browser.browserType().name();
  const initialZone = engine === "chromium" ? losAngeles : hongKong;
  const page = await browser.newPage({viewport: {width, height: 844}, serviceWorkers: "block",
    timezoneId: engine === "chromium" ? undefined : initialZone});
  const errors = [];
  let usageRequests = 0;
  page.on("pageerror", error => errors.push(error.message));
  page.on("request", request => {
    if (/\/api\/(usage|quotas\/)/.test(new URL(request.url()).pathname)) usageRequests++;
  });
  try {
    const cdp = engine === "chromium" ? await page.context().newCDPSession(page) : null;
    async function setTimeZone(timezoneId) {
      await cdp.send("Emulation.setTimezoneOverride", {timezoneId});
      await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    }
    async function expectTime(selector, timeZone, format, pattern = "{time}") {
      const expected = await page.evaluate(({timeZone, format, millis}) =>
        new Intl.DateTimeFormat("zh-CN", {...format, timeZone}).format(millis),
      {timeZone, format, millis: instant.getTime()});
      await page.locator(selector).and(page.getByText(pattern.replace("{time}", expected), {exact: true}))
        .waitFor({state: "attached"});
    }
    page.setDefaultTimeout(8000);
    if (cdp) await setTimeZone(initialZone);
    await page.clock.setFixedTime(instant);
    await page.goto(origin);
    if (mobile) await page.locator("#open-drawer").click();
    await expectTime(".session-date", initialZone, sessionFormat);
    await page.locator("#open-quota").click();
    await page.locator('[data-usage-section="tokens"]').click();
    await expectTime("#token-updated", initialZone, updatedFormat, "最近更新 {time}");
    const tokenDetails = page.locator("#token-details");
    const tokens = tokenDetails.locator(".token-total");
    const metrics = tokenDetails.locator(".token-hero .token-metrics dd");
    const claude = tokenDetails.locator(".token-provider-row").filter({hasText: "Claude Code"});
    assert.equal(await tokens.getAttribute("title"), "195 Tokens");
    assert.deepEqual(await metrics.allTextContents(), ["140", "55", "80", "0"]);
    assert.equal(await claude.locator(".token-provider-total strong").textContent(), "0");
    assert.deepEqual(await claude.locator(".token-metrics dd").allTextContents(), ["0", "0", "0", "0"]);
    assert.equal(await tokenDetails.getByText(/Token 记录/).count(), 0);
    await page.locator('#token-periods [value="7d"]').click();
    assert.equal(await tokens.getAttribute("title"), "0 Tokens");
    assert.deepEqual(await metrics.allTextContents(), ["0", "0", "0", "0"]);
    assert.deepEqual(await tokenDetails.locator(".token-provider-total strong").allTextContents(), ["0", "0", "0"]);
    assert.equal(await tokenDetails.locator(".token-share-bar").count(), 0);
    await page.locator('#token-periods [value="24h"]').click();
    await page.locator('[data-usage-section="quota"]').click();
    await expectTime("#quota-updated", initialZone, updatedFormat, "最近更新 {time}");
    await expectTime("#quota-details time", initialZone, quotaFormat, "{time} 重置");
    assert.equal(await page.locator("#quota-details time").getAttribute("datetime"), instant.toISOString());
    if (cdp) {
      const reads = usageRequests;
      await setTimeZone(hongKong);
      await expectTime("#quota-updated", hongKong, updatedFormat, "最近更新 {time}");
      await expectTime("#quota-details time", hongKong, quotaFormat, "{time} 重置");
      await expectTime(".session-date", hongKong, sessionFormat);
      assert.equal(usageRequests, reads, "Changing time zone only reformats the cached report");

      await page.locator('[data-usage-section="tokens"]').click();
      await expectTime("#token-updated", hongKong, updatedFormat, "最近更新 {time}");
      await setTimeZone(losAngeles);
      await expectTime("#token-updated", losAngeles, updatedFormat, "最近更新 {time}");
    }
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
}

try {
  const browsers = [[chromium, {channel: "chrome"}, 1280]];
  if (process.env.WEBKIT_EXECUTABLE) browsers.push([webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}, 402]);
  for (const [engine, options, width] of browsers) {
    const browser = await engine.launch(options);
    try {
      await verifyTimes(browser, width);
      console.log(`${engine.name()} ${width}px: session dates, usage updates, and quota resets use the browser time zone`);
    } finally {
      await browser.close();
    }
  }
} finally {
  await new Promise(resolve => server.close(resolve));
}
