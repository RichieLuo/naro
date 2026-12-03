import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {pathToFileURL} from "node:url";

const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const projects = [
  {id: "first", name: "First project", roots: ["/first"]},
  {id: "second", name: "Second project", roots: ["/second"]},
];
const existing = {id: "existing", title: "Existing conversation", project_id: "second", last_provider: "codex", cwd: "/second"};
const recent = {id: "recent", title: "New conversation", project_id: "second", last_provider: "claude", cwd: "/second"};
const active = {id: "existing-run", conversation_id: existing.id, project_id: "second", provider: "codex", title: existing.title};
const newRun = {id: "recent-run", conversation_id: recent.id, project_id: "second", provider: "claude", title: recent.title};
let catalog, conversations, running;

const server = createServer(async (req, res) => {
  const pathname = new URL(req.url, "http://localhost").pathname;
  if (pathname.startsWith("/api/")) {
    const data = {
      "/api/access": {paired: true, online: true, name: "Test host"},
      "/api/workspace": {projects: catalog, conversations},
      "/api/activity": {running, finished: [], attention: []},
    };
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify(data[pathname] ?? {}));
    return;
  }
  try {
    const file = pathname === "/" ? "index.html" : pathname.slice(1);
    const mime = {".html": "text/html", ".js": "text/javascript", ".json": "application/json", ".css": "text/css"};
    res.setHeader("Content-Type", mime[path.extname(file)] ?? "application/octet-stream");
    res.end(await readFile(new URL(file, root)));
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browsers = [["Chrome", chromium, {channel: "chrome"}]];
if (process.env.WEBKIT_EXECUTABLE) browsers.push(["WebKit", webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}]);

try {
  for (const [name, engine, options] of browsers) {
    const browser = await engine.launch(options);
    try {
      for (const width of [390, 1280]) {
        catalog = projects;
        conversations = [existing];
        running = [active, newRun];
        const page = await browser.newPage({viewport: {width, height: 844}, serviceWorkers: "block"});
        await page.goto(origin);
        const mobile = width === 390;
        if (mobile) await page.locator("#open-drawer").click();
        const project = page.locator(".project").filter({has: page.getByText("Second project", {exact: true})});
        const heading = project.locator(".project-heading");
        const summary = heading.locator(".running-spinner");
        const existingRow = project.locator(".session").filter({hasText: existing.title});
        const recentRow = project.locator(".session").filter({hasText: recent.title});
        const shortcuts = page.locator("#running-list .session.running");

        if (mobile) await summary.waitFor();
        else await shortcuts.filter({hasText: existing.title}).waitFor();
        assert.equal(await heading.getAttribute("aria-expanded"), "false");
        assert.equal(await existingRow.isVisible(), false);
        assert.equal(await shortcuts.count(), mobile ? 0 : 2);
        await heading.click();
        await existingRow.locator(".running-spinner").waitFor();
        assert.equal(await summary.count(), 0);
        if (mobile) {
          await recentRow.locator(".running-spinner").waitFor();
          await page.locator("#open-session-search").click();
          await page.locator("#session-search").fill(existing.title);
          await recentRow.waitFor({state: "detached"});
          assert.equal(await shortcuts.count(), 0);
          await page.locator("#session-search").fill("");
          await recentRow.waitFor();
          await page.locator("#cancel-session-search").click();

          conversations = [existing, recent];
          running = [];
          await page.locator("#refresh").click();
          await recentRow.locator(".running-spinner").waitFor({state: "detached"});
          assert.equal(await recentRow.count(), 1);
          assert.equal(await existingRow.locator(".running-spinner").count(), 0);

          catalog = [...projects, {id: "third", name: "New project", roots: ["/third"]}];
          running = [{...newRun, id: "third-run", conversation_id: "third-chat", project_id: "third"}];
          const newProject = page.locator(".project-heading").filter({hasText: "New project"});
          await newProject.locator(".running-spinner").waitFor();
        } else {
          assert.equal(await shortcuts.count(), 1);
          assert.equal(await recentRow.count(), 0);
        }
        console.log(`${name} ${width}px: running conversations stay discoverable within the sidebar`);
        await page.close();
      }
    } finally {
      await browser.close();
    }
  }
} finally {
  server.close();
}
