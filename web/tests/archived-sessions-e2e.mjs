import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {pathToFileURL} from "node:url";

const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const server = createServer(async (req, res) => {
  const pathname = new URL(req.url, "http://localhost").pathname;
  const file = pathname === "/" ? "index.html" : pathname.slice(1);
  const types = {".html": "text/html", ".js": "text/javascript", ".json": "application/json", ".css": "text/css"};
  try {
    const bytes = await readFile(new URL(file, root));
    res.writeHead(200, {"Content-Type": types[path.extname(file)] ?? "application/octet-stream"}).end(bytes);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = "http://127.0.0.1:" + server.address().port;
const browsers = [["Chrome", chromium, {channel: "chrome"}]];
if (process.env.WEBKIT_EXECUTABLE) browsers.push(["WebKit", webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}]);

async function verifyArchiveCache(browser, width) {
  const page = await browser.newPage({viewport: {width, height: 844}, serviceWorkers: "block"});
  const project = {id: "test", name: "Project", roots: ["/fixture"]};
  let active = {id: "active", title: "Active chat", project_id: project.id, cwd: "/fixture", last_provider: "codex"};
  const archive = {...active, id: "archived", title: "Cached archive", archived: true};
  let archiveResponse;
  const workspace = (conversations = [active]) => ({projects: [project], conversations});
  const requestsArchive = request => new URL(request.url()).searchParams.get("archived") === "true";
  const spinner = page.locator("#inventory-loading");
  const refresh = page.locator("#refresh");
  const refreshing = page.locator("#refresh.is-spinning");
  const row = title => page.locator("#session-list").getByText(title, {exact: true});
  const notice = page.locator("#inventory-notice");

  async function showArchive() {
    archiveResponse = Promise.withResolvers();
    const requested = page.waitForRequest(requestsArchive);
    await page.locator("#show-archive").click();
    await requested;
  }

  async function showProjects(title) {
    active = {...active, title};
    await page.locator("#show-projects").click();
    await row(title).waitFor();
  }

  try {
    await page.addInitScript(() => localStorage.setItem("narolink.language", "zh-CN"));
    await page.route("**/api/**", async route => {
      const url = new URL(route.request().url());
      let data = {};
      if (url.pathname === "/api/access") data = {paired: true, online: true, local: true};
      if (url.pathname === "/api/activity") data = {running: [], finished: [], attention: []};
      if (url.pathname === "/api/workspace") {
        if (requestsArchive(route.request())) {
          const result = await archiveResponse.promise;
          return route.fulfill(result);
        }
        data = workspace();
      }
      await route.fulfill({json: data});
    });
    await page.goto(origin);
    if (width < 740) await page.locator("#open-drawer").click();
    await row(active.title).waitFor();

    await showArchive();
    await spinner.waitFor();
    assert.equal(await refreshing.count(), 0);
    archiveResponse.resolve({json: workspace([active, archive])});
    await row(archive.title).waitFor();

    await showProjects("Projects refreshed");
    await showArchive();
    assert.equal(await row(archive.title).isVisible(), true);
    assert.equal(await spinner.isVisible(), false);
    assert.equal(await refreshing.count(), 0);
    archiveResponse.resolve({status: 502, json: {error: "Temporary archive failure"}});
    await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
    assert.equal(await row(archive.title).isVisible(), true);
    assert.equal(await notice.isVisible(), false);

    await showProjects("Projects refreshed again");
    await showArchive();
    assert.equal(await row(archive.title).isVisible(), true);
    archiveResponse.resolve({json: workspace()});
    await notice.getByText("暂无归档会话").waitFor();

    await showProjects("Projects with an empty archive");
    await showArchive();
    assert.equal(await notice.textContent(), "暂无归档会话");
    assert.equal(await spinner.isVisible(), false);
    archiveResponse.resolve({json: workspace()});
    await page.waitForFunction(() => !document.querySelector("#refresh").disabled);

    archiveResponse = Promise.withResolvers();
    const manual = page.waitForRequest(requestsArchive);
    await refresh.click();
    await manual;
    assert.equal(await refreshing.count(), 1);
    assert.equal(await spinner.isVisible(), false);
    archiveResponse.resolve({json: workspace()});
  } finally {
    archiveResponse?.resolve({json: workspace()});
    await page.close();
  }
}

try {
  for (const [name, engine, options] of browsers) {
    const browser = await engine.launch(options);
    try {
      for (const width of [390, 1280]) {
        await verifyArchiveCache(browser, width);
        console.log(name + " " + width + " archived list cache and refresh passed");
      }
    } finally {
      await browser.close();
    }
  }
} finally {
  server.close();
}
