import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {pathToFileURL} from "node:url";

const {chromium} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const csp = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self' blob:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
const conversations = [
  {id: "codex", title: "OpenAI conversation", last_provider: "codex", updated_at: 1733270400, pinned: true},
  {id: "claude", title: "Claude conversation", last_provider: "claude"},
  {id: "antigravity", title: "Antigravity conversation", last_provider: "antigravity"},
  {id: "linked", title: "Multiple providers", last_provider: "claude", linked_providers: ["claude", "codex", "antigravity", "claude"], updated_at: 1733270400},
].map(session => ({...session, project_id: "project", cwd: "/workspace"}));
const server = createServer(async (req, res) => {
  const pathname = new URL(req.url, "http://localhost").pathname;
  res.setHeader("Content-Security-Policy", csp);
  res.setHeader("X-Content-Type-Options", "nosniff");
  if (pathname.startsWith("/api/")) {
    const data = {
      "/api/access": {paired: true, online: true, name: "Logo fixture"},
      "/api/workspace": {projects: [{id: "project", name: "Naro", roots: ["/workspace"]}], conversations},
      "/api/activity": {running: [], finished: [], attention: [{provider: "claude", conversation_id: "unlisted", run_id: "unlisted-run", title: "Needs attention", unread_reply: "unlisted-run"}]},
    };
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify(data[pathname] ?? {}));
    return;
  }
  try {
    const file = pathname === "/" ? "index.html" : pathname.slice(1);
    const types = {".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".png": "image/png", ".webmanifest": "application/manifest+json"};
    res.setHeader("Content-Type", types[path.extname(file)] ?? "application/octet-stream");
    res.end(await readFile(new URL(file, root)));
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({channel: "chrome"});
try {
  for (const width of [390, 1280]) {
    const page = await browser.newPage({viewport: {width, height: 844}});
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.goto(origin);
    if (width === 390) await page.locator("#open-drawer").click();
    const row = title => page.locator("#session-list .session").filter({hasText: title});
    for (const session of conversations) {
      const item = row(session.title);
      await item.waitFor();
      const expected = [...new Set(session.linked_providers || [session.last_provider])];
      assert.deepEqual(await item.locator(".provider-logo").evaluateAll(logos => logos.map(logo => logo.dataset.provider)), expected);
      assert.equal(await item.locator(".session-date").count(), session.updated_at ? 1 : 0);
      for (const provider of expected) {
        const logo = item.locator(`img[data-provider="${provider}"]`);
        const label = {codex: "Codex", claude: "Claude Code", antigravity: "Antigravity"}[provider];
        assert.equal(await logo.getAttribute("title"), label);
        assert.ok((await item.getAttribute("aria-label")).includes(label));
        await logo.evaluate(image => image.decode());
        assert.deepEqual(await logo.evaluate(image => [image.naturalWidth, image.naturalHeight]), [96, 96]);
        const bounds = await logo.boundingBox();
        assert.equal(bounds.width, 14);
        assert.equal(bounds.height, 14);
        const titleBounds = await item.locator("strong").boundingBox();
        assert.ok(bounds.y > titleBounds.y + titleBounds.height, "Logo occupies the subtitle line");
      }
      assert.ok(!(await item.locator(".session-subtitle").textContent()).match(/Claude|Codex|Antigravity/));
    }
    const attention = page.locator("#attention-list .session");
    await attention.locator('img[data-provider="claude"]').waitFor();
    assert.ok((await attention.getAttribute("aria-label")).includes("Claude Code"));
    assert.equal(await row(conversations[0].title).locator(".session-pin").count(), 1);
    for (const theme of ["dark", "light"]) {
      await page.evaluate(theme => window.naroAppearance.set(theme), theme);
      for (const provider of ["codex", "claude", "antigravity"]) {
        const logo = page.locator(`#session-list img[data-provider="${provider}"]`).first();
        const filter = await logo.evaluate(image => getComputedStyle(image).filter);
        assert.equal(filter, provider === "codex" && theme === "dark" ? "invert(1)" : "none");
      }
    }
    // The shell includes all marks, so they remain available without a network.
    await page.evaluate(async () => {
      await navigator.serviceWorker.ready;
      if (!navigator.serviceWorker.controller) await new Promise(resolve => navigator.serviceWorker.addEventListener("controllerchange", resolve, {once: true}));
    });
    await page.context().setOffline(true);
    for (const logo of ["claude", "openai", "antigravity"]) {
      assert.equal(await page.evaluate(async logo => (await fetch(`/providers/${logo}.png`)).ok, logo), true);
    }
    await page.context().setOffline(false);
    assert.deepEqual(errors, []);
    await page.close();
    console.log(`Chrome ${width}px: provider logos, linked providers, dates, themes, accessibility, CSP and offline cache passed`);
  }
} finally {
  await browser.close();
  server.close();
}
