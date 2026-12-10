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
  {id: "grok", title: "Grok Build conversation", last_provider: "grok"},
  {id: "deepseek", title: "DeepSeek Harness conversation", last_provider: "deepseek"},
  {id: "muse", title: "Muse Code conversation", last_provider: "muse"},
  {id: "linked", title: "Multiple providers", last_provider: "claude", linked_providers: ["claude", "codex", "antigravity", "grok", "deepseek", "muse", "claude"], updated_at: 1733270400},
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
    const catalog = {models: [{id: "logo-model", label: "Logo model"}], default_model: "logo-model"};
    res.end(JSON.stringify(data[pathname] ?? (pathname.startsWith("/api/models/") ? catalog : {})));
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
    await page.addInitScript(() => localStorage.setItem("narolink.sidebar-pins:v1:/:conversations", '["codex"]'));
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.goto(origin);
    const providers = ["codex", "claude", "antigravity", "grok", "deepseek", "muse"];
    async function checkMarks(scope, expected) {
      const logos = scope.locator("img.provider-logo");
      await logos.first().waitFor();
      assert.deepEqual(await logos.evaluateAll(items => items.map(item => item.dataset.provider)), expected);
      for (const logo of await logos.all()) {
        await logo.evaluate(image => image.decode());
        assert.equal(await logo.getAttribute("aria-hidden"), "true");
      }
    }
    async function checkEngineDropdown(trigger, options, expected) {
      await trigger.click();
      await checkMarks(options, expected);
      const names = await options.locator('[role="option"]').evaluateAll(items =>
        items.map(item => item.textContent.trim())
      );
      assert.deepEqual(names, expected.map(id => ({
        codex: "Codex", claude: "Claude Code", antigravity: "Antigravity", grok: "Grok Build", deepseek: "DeepSeek Harness", muse: "Muse Code",
      }[id])));
    }
    const greetings = [
      "想让什么跑起来？", "来，把点子做成第一版。", "卡住了？一起看看。",
      "给我一句话，我们开工。", "有个大胆的想法？说来听听。",
      "这次想从哪儿落笔？", "最棘手的是哪一块？", "遇到报错了？从第一行看起。",
      "哪段代码值得再读一遍？", "换个写法试试？", "有张草图？一起做成原型。",
      "哪一步慢了？一起找原因。", "哪件重复的事可以自动做？", "先试个最小的办法。",
      "把需求摊开，我们理一理。", "要不要先写个测试？", "从你最想改的那处开始。",
      "想给项目添点什么？", "有个猜想？来验证一下。", "把没做完的接着做吧。",
    ];
    const welcome = page.locator("#welcome-greeting");
    await welcome.getByText(greetings[0], {exact: true}).waitFor();
    assert.equal(await page.locator("#new-view button, #new-view input").count(), 0);
    for (const greeting of [...greetings.slice(1), greetings[0]]) {
      await page.locator(width === 390 ? "#quick-new" : "#new-chat").click();
      await welcome.getByText(greeting, {exact: true}).waitFor();
    }
    await page.locator("#prompt").fill("Keep this draft");
    await page.locator("#compose-action").click();
    await page.locator("#draft-directory[open]").waitFor();
    await page.locator("#project-select").click();
    await page.locator('#picker-options [value="project:project"]').click();
    await page.locator("#draft-directory-close").click();
    assert.equal(await page.locator("#prompt").inputValue(), "Keep this draft");
    assert.equal(await welcome.textContent(), greetings[0]);
    await page.locator("#compose-tools").click();
    await page.locator("#open-draft-directory").click();
    assert.equal(await page.locator("#project-value").textContent(), "Naro");
    await page.locator("#draft-directory-close").click();
    assert.equal(await page.locator("#models .provider-logo").count(), 0);
    await page.locator("#models").click();
    const engineTrigger = page.locator("#conversation-model-choice-engine");
    const engineOptions = page.locator("#conversation-model-choice-engine-options");
    await checkMarks(engineTrigger, ["codex"]);
    await checkEngineDropdown(engineTrigger, engineOptions, providers);
    await engineOptions.getByRole("option", {name: "Muse Code", exact: true}).click();
    await checkMarks(engineTrigger, ["muse"]);
    const conversationModel = page.locator("#conversation-model-choice");
    await conversationModel.getByText("Logo model").waitFor();
    await conversationModel.click();
    const conversationModels = page.locator("#conversation-model-choice-options");
    await conversationModels.getByRole("option", {name: "Logo model"}).waitFor();
    assert.equal(await conversationModel.locator(".provider-logo").count(), 0);
    assert.equal(await conversationModels.locator(".provider-logo").count(), 0);
    await conversationModel.press("Escape");
    await page.locator("#models").click();
    await page.route("**/api/runs", route => route.request().method() === "POST"
      ? route.fulfill({status: 400, json: {error: "Fixture stopped the submission"}}) : route.continue());
    const outgoing = page.waitForRequest(request => request.method() === "POST" && request.url().endsWith("/api/runs"));
    await page.locator("#compose-action").click();
    const submitted = (await outgoing).postDataJSON();
    assert.equal(submitted.prompt, "Keep this draft");
    assert.equal(submitted.provider, "muse");
    assert.equal(submitted.cwd, "/workspace");
    assert.equal(submitted.project_id, "project");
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
        const label = {codex: "Codex", claude: "Claude Code", antigravity: "Antigravity", grok: "Grok Build", deepseek: "DeepSeek Harness", muse: "Muse Code"}[provider];
        assert.equal(await logo.getAttribute("title"), label);
        assert.ok((await item.getAttribute("aria-label")).includes(label));
        await logo.evaluate(image => image.decode());
        assert.deepEqual(await logo.evaluate(image => [image.naturalWidth, image.naturalHeight]), [96, 96]);
        const bounds = await logo.boundingBox();
        assert.ok(Math.abs(bounds.width - 14) < 0.1);
        assert.ok(Math.abs(bounds.height - 14) < 0.1);
        const titleBounds = await item.locator("strong").boundingBox();
        assert.ok(bounds.y > titleBounds.y + titleBounds.height, "Logo occupies the subtitle line");
      }
      assert.ok(!(await item.locator(".session-subtitle").textContent()).match(/Claude|Codex|Antigravity|Grok|DeepSeek|Muse/));
    }
    const attention = page.locator("#attention-list .session");
    await attention.locator('img[data-provider="claude"]').waitFor();
    assert.ok((await attention.getAttribute("aria-label")).includes("Claude Code"));
    assert.equal(await row(conversations[0].title).locator(".session-pin").count(), 1);
    await page.locator("#open-settings").click();
    const defaultEngine = page.getByRole("combobox", {name: "默认引擎"});
    await defaultEngine.press("ArrowDown");
    const options = page.locator("#default-session-engine-options");
    await checkMarks(options, providers);
    assert.equal(await options.getByRole("option", {name: "自动选择"}).locator(".provider-logo").count(), 0);
    await defaultEngine.press("End");
    await defaultEngine.press("Enter");
    await checkMarks(defaultEngine, ["muse"]);
    await page.locator("#default-session-model").click();
    const defaultEngineTrigger = page.locator("#default-session-model-choice-engine");
    const defaultEngineOptions = page.locator("#default-session-model-choice-engine-options");
    await checkEngineDropdown(defaultEngineTrigger, defaultEngineOptions, providers);
    await defaultEngineTrigger.press("Escape");
    const defaultModel = page.locator("#default-session-model-choice");
    const defaultModels = page.locator("#default-session-model-choice-options");
    await defaultModels.locator('[data-value="logo-model"]').waitFor({state: "attached"});
    await defaultModel.click();
    await defaultModels.getByRole("option", {name: "Logo model"}).click();
    assert.equal(await defaultModel.locator(".provider-logo").count(), 0);
    assert.equal(await defaultModels.locator(".provider-logo").count(), 0);
    await page.locator(width === 390 ? "#back-settings" : "#settings-close").click();
    for (const theme of ["dark", "light"]) {
      await page.evaluate(theme => window.naroAppearance.set(theme), theme);
      for (const provider of providers) {
        const logo = page.locator(`#session-list img[data-provider="${provider}"]`).first();
        const filter = await logo.evaluate(image => getComputedStyle(image).filter);
        assert.equal(filter, ["codex", "grok"].includes(provider) && theme === "dark" ? "invert(1)" : "none");
      }
    }
    // The shell includes all marks, so they remain available without a network.
    await page.evaluate(async () => {
      await navigator.serviceWorker.ready;
      if (!navigator.serviceWorker.controller) await new Promise(resolve => navigator.serviceWorker.addEventListener("controllerchange", resolve, {once: true}));
    });
    await page.context().setOffline(true);
    for (const logo of ["claude", "openai", "antigravity", "grok", "deepseek", "muse"]) {
      assert.equal(await page.evaluate(async logo => (await fetch(`/providers/${logo}.png`)).ok, logo), true);
    }
    await page.context().setOffline(false);
    await page.goto(origin + "/#quota");
    const quotaEngineTrigger = page.locator("#quota-engine-choice");
    const quotaEngineOptions = page.locator("#quota-engine-choice-options");
    await checkEngineDropdown(quotaEngineTrigger, quotaEngineOptions, providers);
    await quotaEngineOptions.getByRole("option", {name: "Claude Code", exact: true}).click();
    await checkMarks(quotaEngineTrigger, ["claude"]);
    assert.deepEqual(errors, []);
    await page.close();
    console.log(`Chrome ${width}px: greeting rotation, draft directory, engine switch, provider logos and offline cache passed`);
  }
} finally {
  await browser.close();
  server.close();
}
