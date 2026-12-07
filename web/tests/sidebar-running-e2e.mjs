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

async function verifyStickyProjectHeaders(page) {
  catalog = projects;
  running = [];
  conversations = projects.flatMap(project => Array.from({length: 24}, (_, index) => ({
    id: `${project.id}-${index}`, title: `${project.name} chat ${index}`, project_id: project.id,
    last_provider: "codex", cwd: project.roots[0],
  })));
  await page.locator("#refresh").click();
  await page.getByText("First project chat 23", {exact: true}).waitFor({state: "attached"});
  const headings = page.locator("#session-list .project-heading");
  for (const heading of await headings.all()) {
    if (await heading.getAttribute("aria-expanded") === "false") await heading.click();
  }
  const positions = await page.locator(".rail-list").evaluate(list => {
    const [first, second] = list.querySelectorAll(".project-bar");
    const top = list.getBoundingClientRect().top;
    list.scrollTop = 0;
    const nextOffset = second.getBoundingClientRect().top - top;
    const row = first.parentElement.querySelector(".session");
    const rowTop = row.getBoundingClientRect().top;
    list.scrollTop = 120;
    const firstPinned = first.getBoundingClientRect();
    const scrolledRow = row.getBoundingClientRect().top;
    const hit = document.elementFromPoint(firstPinned.left + 12, firstPinned.top + firstPinned.height / 2);
    list.scrollTop = nextOffset - 12;
    const handoff = [first.getBoundingClientRect().bottom, second.getBoundingClientRect().top];
    list.scrollTop = nextOffset + 60;
    const secondPinned = second.getBoundingClientRect().top;
    list.scrollTop = 120;
    return {top, firstPinned: firstPinned.top, firstRestored: first.getBoundingClientRect().top, secondPinned,
      rowTop, scrolledRow, hitHeader: first.contains(hit), handoff};
  });
  assert.ok(Math.abs(positions.firstPinned - positions.top) < 1, "The first project stays in view");
  assert.ok(positions.scrolledRow < positions.rowTop - 100, "Conversations still scroll");
  assert.ok(positions.hitHeader, "The sticky header receives clicks instead of the covered session");
  assert.ok(positions.handoff[0] <= positions.handoff[1] + 1, "Headers do not overlap at the handoff");
  assert.ok(Math.abs(positions.secondPinned - positions.top) < 1, "The next project takes over");
  assert.ok(Math.abs(positions.firstRestored - positions.top) < 1, "Scrolling back restores the first title");
  await headings.first().click();
  assert.equal(await headings.first().getAttribute("aria-expanded"), "false");
}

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
    const mime = {".html": "text/html", ".js": "text/javascript", ".json": "application/json", ".css": "text/css", ".png": "image/png"};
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
        const shortcuts = page.locator("#attention-list .session.running");

        await summary.waitFor();
        assert.equal(await heading.getAttribute("aria-expanded"), "false");
        assert.equal(await existingRow.isVisible(), false);
        assert.equal(await shortcuts.count(), 0);
        await heading.click();
        await existingRow.locator(".running-spinner").waitFor();
        assert.equal(await summary.count(), 0);
        await recentRow.locator(".running-spinner").waitFor();
        for (const [row, provider, label] of [[existingRow, "codex", "Codex"], [recentRow, "claude", "Claude Code"]]) {
          const logo = row.locator(`img.provider-logo[data-provider="${provider}"]`);
          await logo.waitFor();
          assert.equal(await logo.getAttribute("title"), label);
          assert.match(await row.getAttribute("aria-label"), new RegExp(label));
          assert.equal(await row.locator(".session-subtitle").textContent(), "", "Provider names are replaced by logos");
          await logo.evaluate(image => image.decode());
          const bounds = await logo.boundingBox();
          assert.equal(bounds.width, 14);
          assert.equal(bounds.height, 14);
        }
        await page.evaluate(() => window.naroAppearance.set("dark"));
        assert.equal(await existingRow.locator(".provider-logo").evaluate(image => getComputedStyle(image).filter), "invert(1)");
        assert.equal(await recentRow.locator(".provider-logo").evaluate(image => getComputedStyle(image).filter), "none");
        await page.evaluate(() => window.naroAppearance.set("light"));
        assert.equal(await existingRow.locator(".provider-logo").evaluate(image => getComputedStyle(image).filter), "none");
        if (mobile) {
          const search = page.locator("#open-session-search");
          const searchBounds = await search.boundingBox();
          const backBounds = await page.locator("#close-drawer").boundingBox();
          assert.ok(searchBounds.x + searchBounds.width <= backBounds.x, "Search sits to the left of Back");
          await search.click();
        }
        await page.locator("#session-search").fill(existing.title);
        await recentRow.waitFor({state: "detached"});
        assert.equal(await shortcuts.count(), 0);
        await page.locator("#session-search").fill("");
        await recentRow.waitFor();
        if (mobile) await page.locator("#cancel-session-search").click();

        conversations = [existing, recent];
        running = [];
        await page.locator("#refresh").click();
        await recentRow.locator(".running-spinner").waitFor({state: "detached"});
        assert.equal(await recentRow.count(), 1);
        assert.equal(await existingRow.locator(".running-spinner").count(), 0);

        // Delay the first POST, switch chats, and reject it. Retrying should
        // keep the same local row until the project catalog confirms it.
        const prompt = "Start in the selected project";
        const submitted = {...newRun, id: "submitted-run", conversation_id: "submitted", title: prompt};
        let snapshot = {...submitted, prompt, status: "running", replies: [], follow_ups: []};
        const rejectSend = Promise.withResolvers();
        const acceptRetry = Promise.withResolvers();
        let sends = 0;
        await page.route("**/api/runs", async route => {
          if (++sends === 1) {
            await rejectSend.promise;
            await route.fulfill({status: 400, json: {error: "The test host rejected this message"}});
          } else {
            await acceptRetry.promise;
            await route.fulfill({json: submitted});
          }
        });
        await page.route("**/api/runs/submitted-run*", route => route.fulfill({json: snapshot}));
        await project.locator("button.project-new").click();
        await page.locator("#models").click();
        await page.locator("#conversation-model-choice-engine").click();
        await page.locator('#conversation-model-choice-engine-options [data-value="claude"]').click();
        await page.locator("#models").click();
        await page.locator("#prompt").fill(prompt);
        const pendingCatalog = Promise.withResolvers();
        const releaseCatalog = Promise.withResolvers();
        await page.route("**/api/workspace", async route => {
          pendingCatalog.resolve();
          await releaseCatalog.promise;
          await route.continue();
        }, {times: 1});
        try {
          const request = page.waitForRequest(req => req.method() === "POST" && req.url().endsWith("/api/runs"));
          await page.locator("#compose-action").click();
          assert.equal((await request).postDataJSON().project_id, "second");
          if (mobile) await page.locator("#open-drawer").click();
          const submittedRow = project.locator(".session").filter({hasText: prompt});
          await submittedRow.locator(".running-spinner").waitFor();
          assert.equal(await submittedRow.getAttribute("aria-current"), "true");
          assert.match(await submittedRow.getAttribute("aria-label"), /发送中/);
          assert.equal(await shortcuts.count(), 0);
          await existingRow.click();
          const bubble = page.locator(".message.user").filter({hasText: prompt});
          assert.equal(await bubble.count(), 0);
          if (mobile) await page.locator("#open-drawer").click();
          await submittedRow.click();
          await bubble.getByText("发送中", {exact: true}).waitFor();
          if (mobile) await page.locator("#open-drawer").click();
          await existingRow.click();
          rejectSend.resolve();
          if (mobile) await page.locator("#open-drawer").click();
          await submittedRow.click();
          await bubble.getByText("发送失败", {exact: true}).waitFor();
          assert.equal(await bubble.count(), 1);

          const retry = page.waitForRequest(req => req.method() === "POST" && req.url().endsWith("/api/runs"));
          await bubble.locator(".message-retry").click();
          assert.equal((await retry).postDataJSON().client_message_id, (await request).postDataJSON().client_message_id);
          if (mobile) await page.locator("#open-drawer").click();
          await existingRow.click();
          acceptRetry.resolve();
          await Promise.race([pendingCatalog.promise, page.waitForTimeout(5000).then(() => {
            throw new Error("Starting the run did not refresh the project catalog");
          })]);
          conversations = [...conversations, {...recent, id: submitted.conversation_id, title: prompt}];
          running = [submitted];
          releaseCatalog.resolve();
          if (mobile) await page.locator("#open-drawer").click();
          await page.waitForFunction(() => !document.getElementById("refresh").disabled);
          assert.equal(await submittedRow.count(), 1);
          await submittedRow.locator(".running-spinner").waitFor();
          await submittedRow.click();
          await bubble.waitFor();
          assert.equal(await bubble.count(), 1);
          if (mobile) await page.locator("#open-drawer").click();
          snapshot = {...snapshot, status: "complete"};
          running = [];
          await submittedRow.locator(".running-spinner").waitFor({state: "detached"});
          assert.equal(await submittedRow.count(), 1);
        } finally {
          rejectSend.resolve();
          acceptRetry.resolve();
          releaseCatalog.resolve();
        }

        catalog = [...projects, {id: "third", name: "New project", roots: ["/third"]}];
        running = [{...newRun, id: "third-run", conversation_id: "third-chat", project_id: "third"}];
        const newProject = page.locator(".project-heading").filter({hasText: "New project"});
        await newProject.locator(".running-spinner").waitFor();
        await verifyStickyProjectHeaders(page);
        if (mobile) {
          await page.locator("#close-drawer").click();
          assert.equal(await page.locator("#open-drawer").getAttribute("aria-expanded"), "false");
        }
        console.log(`${name} ${width}px: running conversations and sticky project headers passed`);
        await page.close();
      }
    } finally {
      await browser.close();
    }
  }
} finally {
  server.close();
}
