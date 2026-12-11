import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {pathToFileURL} from "node:url";

const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const projects = [
  {id: "other", name: "Other project", roots: ["/other"], pinned: false},
  {id: "pinned", name: "Pinned project", roots: ["/pinned"], pinned: true},
];
const ordinary = {id: "ordinary", title: "Recent ordinary conversation", updated_at: 30, pinned: false};
const active = {id: "active", title: "Pinned running conversation " + "long title ".repeat(12), updated_at: 20, pinned: true};
const idle = {id: "idle", title: "Pinned idle conversation", updated_at: 10, pinned: true};
let conversations;
let pinRequests, activityRevision, pinGate, pinResponseGate, rejectPin;
const run = {id: "active-run", conversation_id: active.id, project_id: "pinned", provider: "codex", title: active.title};
const labels = {
  "zh-CN": {pinned: "已置顶", unpin: "取消置顶", pin: "置顶会话", running: "正在运行", unread: "未读回复"},
  en: {pinned: "Pinned", unpin: "Unpin", pin: "Pin session", running: "Running", unread: "Unread reply"},
  ja: {pinned: "ピン留め済み", unpin: "ピン留めを外す", pin: "セッションをピン留め", running: "実行中", unread: "未読の返信"},
};

const server = createServer(async (req, res) => {
  const pathname = new URL(req.url, "http://localhost").pathname;
  if (pathname.startsWith("/api/")) {
    if (req.method === "PATCH" && /^\/api\/(projects|conversations)\//.test(pathname)) {
      const [, , kind, id] = pathname.split("/");
      let body = "";
      for await (const chunk of req) body += chunk;
      const {pinned} = JSON.parse(body);
      pinRequests.push([id, pinned]);
      await pinGate;
      res.setHeader("Content-Type", "application/json");
      if (rejectPin) {
        rejectPin = false;
        res.writeHead(500).end(JSON.stringify({error: "Could not save fixture pin"}));
        return;
      }
      const row = (kind === "projects" ? projects : conversations).find(row => row.id === id);
      row.pinned = pinned;
      activityRevision++;
      const saved = JSON.stringify(row);
      await pinResponseGate;
      res.end(saved);
      return;
    }
    const selected = conversations.find(row => pathname === `/api/conversations/${row.id}`);
    const data = {
      "/api/access": {paired: true, online: true, name: "Test host"},
      "/api/workspace": {projects, conversations},
      "/api/activity": {running: [run], finished: [], title_revision: activityRevision, attention: [{provider: "codex", conversation_id: active.id,
        run_id: run.id, title: active.title, unread_reply: "previous-run"}]},
    };
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify(selected
      ? {conversation: selected, transcript: {messages: [], revision: "1"}, active: null}
      : data[pathname] ?? {}));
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
        for (const [locale, text] of Object.entries(labels)) {
          projects[1].pinned = false;
          conversations = [ordinary, active, idle].map(session => ({...session, pinned: session.id === active.id,
            project_id: "pinned", cwd: "/pinned", last_provider: "codex"}));
          pinRequests = [];
          activityRevision = 0;
          pinGate = pinResponseGate = undefined;
          rejectPin = false;
          const page = await browser.newPage({viewport: {width, height: 844}, serviceWorkers: "block"});
          const errors = [];
          page.on("pageerror", error => errors.push(error.message));
          await page.addInitScript(locale => {
            localStorage.setItem("narolink.language", locale);
            localStorage.setItem("narolink.sidebar-pins:v1:/:conversations", '["ordinary"]');
          }, locale);
          await page.goto(origin);
          await page.waitForFunction(locale => document.documentElement.lang === locale, locale);
          if (width === 390) await page.locator("#open-drawer").click();
          const project = page.locator(".project").filter({has: page.locator(".project-heading strong", {hasText: "Pinned project"})});
          const rows = project.locator(".project-sessions > .session");
          const heading = project.locator(".project-heading");
          await heading.waitFor();
          assert.deepEqual(await page.locator(".project-heading strong").allTextContents(), ["Other project", "Pinned project"]);
          if ((await heading.getAttribute("aria-expanded")) === "false") await heading.click();
          await rows.nth(2).waitFor();
          assert.deepEqual(await rows.locator(".session-title").allTextContents(), [active.title, ordinary.title, idle.title]);
          assert.equal(await rows.nth(0).locator(".session-pin").count(), 1);
          assert.equal(await rows.nth(1).locator(".session-pin").count(), 0);

          const patchResponse = id => page.waitForResponse(response =>
            response.request().method() === "PATCH" && response.url().endsWith("/" + id));
          let releasePin;
          if (locale === "zh-CN") pinGate = new Promise(resolve => { releasePin = resolve; });
          const projectPinResponse = patchResponse("pinned");
          await project.locator(".project-actions summary").click();
          await project.locator(".project-pin-action").click();
          if (releasePin) {
            try {
              await heading.locator(".project-pin").waitFor();
              assert.equal(projects[1].pinned, false, "Project pin moves before the PATCH returns");
            } finally { releasePin(); }
          }
          assert.equal((await projectPinResponse).status(), 200);
          await rows.nth(2).waitFor();
          await rows.nth(2).click();
          const sessionPinResponse = patchResponse(idle.id);
          await page.locator("#session-more").click();
          await page.locator("#session-menu-list").getByRole("button", {name: text.pin, exact: true}).click();
          assert.equal((await sessionPinResponse).status(), 200);
          if (width === 390) await page.locator("#open-drawer").click();
          await rows.nth(2).waitFor();
          assert.deepEqual(await rows.locator(".session-title").allTextContents(), [active.title, idle.title, ordinary.title]);
          assert.equal(await page.locator("#session-list > :not(.project)").count(), 0, "Projects have no extra pin group headings");
          assert.deepEqual(await page.locator(".project-heading strong").allTextContents(), ["Pinned project", "Other project"]);
          const otherHeading = page.locator(".project-heading").filter({hasText: "Other project"});
          assert.equal(await heading.locator(".project-pin").count(), 1);
          assert.equal(await otherHeading.locator(".project-pin").count(), 0);
          assert.ok((await heading.getAttribute("aria-label")).includes(text.pinned));
          const projectLayout = await heading.evaluate(header => {
            const pin = header.querySelector(".project-pin").getBoundingClientRect();
            const title = header.querySelector(".project-name").getBoundingClientRect();
            const folder = header.querySelector(".folder-mark").getBoundingClientRect();
            const chevron = header.querySelector(".chevron").getBoundingClientRect();
            return {pinLeft: pin.left, pinRight: pin.right, folderLeft: folder.left, folderRight: folder.right,
              chevronRight: chevron.right, titleLeft: title.left,
              centerDelta: Math.abs((pin.top + pin.bottom - title.top - title.bottom) / 2)};
          });
          assert.ok(projectLayout.chevronRight <= projectLayout.pinLeft, "The chevron precedes the project pin");
          assert.ok(projectLayout.pinRight < projectLayout.folderLeft, "The project pin precedes the folder");
          assert.ok(projectLayout.folderRight < projectLayout.titleLeft, "The folder precedes the project name");
          assert.ok(projectLayout.centerDelta <= .5, "The project pin is vertically aligned with its title");
          await heading.click();
          assert.equal(await heading.getAttribute("aria-expanded"), "false");
          assert.ok((await heading.getAttribute("aria-label")).includes(text.pinned));
          await heading.locator(".running-spinner").waitFor();
          assert.equal(await heading.locator(".project-pin").count(), 1);
          await heading.click();
          await rows.nth(2).waitFor();
          assert.equal(await project.locator(".project-sessions > :not(.session)").count(), 0, "Sessions have no pin subgroup headings or wrappers");
          assert.equal(await rows.nth(0).locator(".session-pin").count(), 1);
          assert.equal(await rows.nth(1).locator(".session-pin").count(), 1);
          assert.equal(await rows.nth(2).locator(".session-pin").count(), 0);
          const fills = await project.locator(".project-pin path, .session-pin path")
            .evaluateAll(paths => paths.map(path => getComputedStyle(path).fill));
          assert.deepEqual(fills, ["none", "none", "none"], "Project and session pins are outlines");
          assert.equal(await rows.nth(1).locator(".session-meta").isVisible(), false, "An idle pin does not reserve trailing status space");
          await rows.nth(0).locator(".running-spinner").waitFor();
          await rows.nth(0).locator('[data-attention="unread_reply"]').waitFor();
          const accessible = await rows.nth(0).getAttribute("aria-label");
          for (const label of [active.title, text.pinned, text.running, text.unread]) assert.ok(accessible.includes(label), `${locale}: ${label}`);
          assert.ok((await rows.nth(1).getAttribute("aria-label")).includes(text.pinned));
          const layout = await rows.nth(0).evaluate(row => {
            const pin = row.querySelector(".session-pin").getBoundingClientRect();
            const title = row.querySelector(".session-title");
            const titleRect = title.getBoundingClientRect();
            const meta = row.querySelector(".session-meta").getBoundingClientRect();
            return {pinRight: pin.right, titleLeft: titleRect.left, titleRight: titleRect.right, metaLeft: meta.left,
              clipped: title.scrollWidth > title.clientWidth, overflow: getComputedStyle(title).textOverflow};
          });
          assert.ok(layout.pinRight < layout.titleLeft, "The pin precedes the title");
          assert.ok(layout.titleRight <= layout.metaLeft, "The title does not overlap status markers");
          assert.ok(layout.clipped, "Long pinned titles still truncate");
          assert.equal(layout.overflow, "ellipsis");

          if (width === 390) await page.locator("#open-session-search").click();
          await page.locator("#session-search").fill(idle.title);
          await rows.nth(1).waitFor({state: "detached"});
          assert.equal(await rows.count(), 1);
          assert.equal(await rows.locator(".session-pin").count(), 1);
          await page.locator("#session-search").fill("");
          await rows.nth(2).waitFor();
          if (width === 390) await page.locator("#cancel-session-search").click();

          // A separately paired page follows changes through activity polling.
          const observer = locale === "zh-CN" ? await browser.newPage({viewport: {width: 1280, height: 844}, serviceWorkers: "block"}) : null;
          const observedProject = observer?.locator(".project").filter({hasText: "Pinned project"});
          const observedIdle = observedProject?.locator(".session").filter({hasText: idle.title});
          if (observer) {
            await observer.goto(origin);
            await observedProject.locator(".project-pin").waitFor();
            await observedIdle.locator(".session-pin").waitFor();
          }

          await rows.nth(1).click();
          if (locale === "zh-CN") pinGate = new Promise(resolve => { releasePin = resolve; });
          else releasePin = null;
          const unpinSessionResponse = patchResponse(idle.id);
          await page.locator("#session-more").click();
          await page.locator("#session-menu-list").getByRole("button", {name: text.unpin, exact: true}).click();
          try {
            if (width === 390) await page.locator("#open-drawer").click();
            assert.deepEqual(await rows.locator(".session-title").allTextContents(), [active.title, ordinary.title, idle.title]);
            if (releasePin) assert.equal(conversations.find(row => row.id === idle.id).pinned, true,
              "Session pin moves before the PATCH returns");
          } finally { releasePin?.(); }
          assert.equal((await unpinSessionResponse).status(), 200);
          if (observer) {
            await observedIdle.locator(".session-pin").waitFor({state: "detached"});
            await observer.close();
          }
          assert.equal(await rows.nth(2).locator(".session-pin").count(), 0);
          const unpinnedLabel = await rows.nth(2).getAttribute("aria-label");
          assert.ok(unpinnedLabel.includes("Codex"), "Provider names remain accessible when represented by logos");
          assert.ok(!unpinnedLabel.split(" · ").includes(text.pinned), "Unpinning removes the pinned accessibility state");

          const unpinProjectResponse = patchResponse("pinned");
          await project.locator(".project-actions summary").click();
          await project.locator(".project-pin-action").click();
          await heading.locator(".project-pin").waitFor({state: "detached"});
          assert.equal((await unpinProjectResponse).status(), 200);
          assert.deepEqual(await page.locator(".project-heading strong").allTextContents(), ["Other project", "Pinned project"]);
          await page.reload();
          if (width === 390) await page.locator("#open-drawer").click();
          await heading.waitFor();
          assert.equal(await heading.locator(".project-pin").count(), 0);
          if ((await heading.getAttribute("aria-expanded")) === "false") await heading.click();
          await rows.nth(2).waitFor();
          assert.deepEqual(await rows.locator(".session-title").allTextContents(), [active.title, ordinary.title, idle.title]);

          const toggleProject = async () => {
            await project.locator(".project-actions summary").click();
            await project.locator(".project-pin-action").click();
          };
          if (locale === "zh-CN") {
            pinGate = new Promise(resolve => { releasePin = resolve; });
            const previousRequests = pinRequests.length;
            try {
              await toggleProject();
              await heading.locator(".project-pin").waitFor();
              await toggleProject();
              await heading.locator(".project-pin").waitFor({state: "detached"});
              assert.ok(pinRequests.length <= previousRequests + 1, "Writes to the same pin are serialized");
            } finally { releasePin(); }
            await page.waitForResponse(response => response.request().method() === "PATCH" &&
              response.url().endsWith("/projects/pinned") && response.request().postDataJSON()?.pinned === false);
            assert.deepEqual(pinRequests.slice(-2), [["pinned", true], ["pinned", false]]);
            assert.equal(projects[1].pinned, false);

            rejectPin = true;
            const failed = patchResponse("pinned");
            await toggleProject();
            assert.equal((await failed).status(), 500);
            await heading.locator(".project-pin").waitFor({state: "detached"});
            assert.equal(projects[1].pinned, false);

            if (width === 1280) {
              pinResponseGate = new Promise(resolve => { releasePin = resolve; });
              const lateAck = patchResponse("pinned");
              try {
                const receivedPin = page.waitForResponse(async response => response.url().endsWith("/api/workspace") &&
                  (await response.json()).projects.find(row => row.id === "pinned")?.pinned === true);
                await toggleProject();
                await receivedPin;
                const receivedUnpin = page.waitForResponse(async response => response.url().endsWith("/api/workspace") &&
                  (await response.json()).projects.find(row => row.id === "pinned")?.pinned === false);
                projects[1].pinned = false;
                activityRevision++;
                await receivedUnpin;
                await page.locator("#refresh:enabled").waitFor();
                assert.equal(await heading.locator(".project-pin").count(), 1, "Pending intent stays visible during polling");
              } finally { releasePin(); }
              assert.equal((await lateAck).status(), 200);
              await heading.locator(".project-pin").waitFor({state: "detached"});
            }
          }
          assert.deepEqual(pinRequests.slice(0, 4), [["pinned", true], [idle.id, true], [idle.id, false], ["pinned", false]]);
          assert.deepEqual(errors, []);
          await page.close();
          console.log(`${name} ${width}px ${locale}: projects and sessions use inline pin markers without extra headings`);
        }
      }
    } finally {
      await browser.close();
    }
  }
} finally {
  server.close();
}
