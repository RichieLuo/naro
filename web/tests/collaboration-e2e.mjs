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
const solo = {id: "solo", title: "普通原生会话", last_provider: "codex", cwd: "/workspace/naro", project_id: "p"};
const preset = {id: "team", name: "只读团队", members: [{id: "master", is_manager: true, provider: "codex"}]};
const catalog = {default_model: "catalog/a", models: [{id: "catalog/a", label: "目录 A"}],
  permission_modes: [{id: "catalog/ask", label: "目录逐次审批"}], default_permission_mode: "catalog/ask"};

async function exercise(browser, width) {
  const page = await browser.newPage({viewport: {width, height: 900}, serviceWorkers: "block"});
  const errors = [];
  const writes = [];
  const unexpected = [];
  let permit = true, active;
  page.on("pageerror", error => errors.push(error.message));
  try {
    await page.route("**/api/**", async route => {
      const request = route.request();
      const {pathname: p} = new URL(request.url());
      const reply = (json, status = 200) => route.fulfill({status, json});
      if (p === "/api/access") return reply({paired: true, online: true, name: "Naro mock host"});
      if (p === "/api/activity") return reply({remote_file_access: permit, running: active ? [active] : [], finished: []});
      if (p === "/api/workspace") return reply({projects: [{id: "p", name: "Fixture", roots: [solo.cwd]}],
        conversations: [solo], available_engines: ["codex", "claude"]});
      if (p === "/api/conversations/solo") return reply({conversation: solo, active,
        transcript: {messages: [{role: "assistant", text: "原会话记录"}], revision: "1"}});
      if (p.startsWith("/api/models/")) return reply(catalog);
      if (p.startsWith("/api/permissions/")) return reply("catalog/ask");
      if (p.startsWith("/api/orchestration/") || /\/api\/(?:collaborations|helper-|team-templates)/.test(p)) {
        if (request.method() !== "GET" || !["/api/orchestration/teams", "/api/orchestration/runs"].includes(p)) {
          unexpected.push(p);
          return reply({error: "Unexpected team configuration request"}, 404);
        }
        if (!permit) return reply({error: "远程文件访问已关闭", code: "remote_file_access_disabled"}, 403);
        return reply(p.endsWith("/teams") ? {teams: [preset], bindings: []} : []);
      }
      if (p === "/api/runs" && request.method() === "POST") {
        const body = request.postDataJSON();
        writes.push(body);
        active = {id: "ordinary-run", conversation_id: solo.id, title: solo.title, provider: "codex",
          client_message_id: body.client_message_id, model: body.model, prompt: body.prompt, status: "running", replies: []};
        return reply(active);
      }
      if (p === "/api/runs/ordinary-run") return reply(active);
      if (p === "/api/runs/ordinary-run/events") return route.fulfill({contentType: "text/event-stream", body: ""});
      return reply({});
    });
    await page.goto(origin);
    await page.getByRole("button", {name: preset.name, exact: true}).waitFor();
    if (width <= 740) await page.locator("#open-drawer").click();
    await page.locator("#session-list .session").filter({hasText: solo.title}).click();
    await page.locator("#messages").getByText("原会话记录", {exact: true}).waitFor();
    await page.locator("#session-more").click();
    await page.locator("#session-menu").getByRole("button", {name: "团队接管", exact: true}).click();
    const takeover = page.locator(".team-detail");
    await takeover.getByRole("radio", {name: preset.name}).check();
    assert.equal(await takeover.locator("textarea, input[type=text]").count(), 0, "Desktop presets are read-only");
    permit = false;
    await takeover.waitFor({state: "hidden"});
    await page.locator("#session-more").click();
    assert.equal(await page.locator("#session-menu").getByRole("button", {name: "团队接管", exact: true}).count(), 0);
    await page.keyboard.press("Escape");

    await page.locator("#prompt").fill("继续普通会话");
    await Promise.all([
      page.waitForResponse(response => response.url().endsWith("/api/runs") && response.request().method() === "POST"),
      page.locator("#compose-action").click(),
    ]);
    assert.equal(writes.length, 1);
    assert.equal(writes[0].conversation_id, solo.id);
    assert.equal(writes[0].permission_mode, "catalog/ask");
    for (const field of ["collaboration", "orchestration", "team_id"]) assert.equal(Object.hasOwn(writes[0], field), false);
    assert.deepEqual(unexpected, []);
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
}

try {
  const browsers = [["Chrome", await chromium.launch({channel: "chrome"})]];
  if (process.env.WEBKIT_EXECUTABLE) browsers.push(["WebKit", await webkit.launch({executablePath: process.env.WEBKIT_EXECUTABLE})]);
  for (const [name, browser] of browsers) {
    try {
      for (const width of [320, 390, 1280]) {
        await exercise(browser, width);
        console.log(`${name} ${width}px: read-only takeover, access revocation, and ordinary turn passed`);
      }
    } finally {
      await browser.close();
    }
  }
} finally {
  server.closeAllConnections();
  await new Promise(resolve => server.close(resolve));
}
