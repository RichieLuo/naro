import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {pathToFileURL} from "node:url";

const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const csp = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self' blob:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
const projects = Array.from({length: 10}, (_, i) => ({id: `project-${i}`, name: `Project ${i}`, roots: [`/workspace/${i}`]}));
const conversation = {id: "no-model", project_id: projects[0].id, cwd: projects[0].roots[0], title: "Choose a model", last_provider: "codex"};
const run = {id: "question-run", provider: "codex", conversation_id: conversation.id, project_id: projects[0].id,
  title: conversation.title, status: "running", prompt: "Ask a question", replies: [], follow_ups: [],
  question: {id: "question", questions: [false, true].map(secret => ({id: String(secret), text: secret ? "Secret answer" : "Answer",
    allow_custom: true, secret, options: []}))}};
const server = createServer(async (req, res) => {
  const pathname = new URL(req.url, "http://localhost").pathname;
  res.setHeader("Content-Security-Policy", csp);
  if (pathname.startsWith("/api/")) {
    if (pathname.endsWith("/events")) {
      res.writeHead(204).end();
      return;
    }
    const data = pathname === "/api/access" ? {paired: true, online: true, name: "Placeholder fixture"}
      : pathname === "/api/workspace" ? {projects, conversations: [conversation]}
      : pathname === "/api/activity" ? {running: [], finished: [], attention: []}
      : pathname.startsWith("/api/models/") ? {models: [{id: "test-model", label: "Test model"}]}
      : pathname === "/api/routing" ? {config: {classifier: {provider: null, model: null, timeout_ms: 12000},
        rules: [{id: "empty", kind: "intent", label: "Choose target", provider: null, model: null}], custom_intents: []}}
      : pathname === "/api/git/status" ? {is_repo: true, branch: "main", staged: [], unstaged: [], untracked: [], branches: [], remotes: []}
      : pathname === `/api/conversations/${conversation.id}` ? {conversation, transcript: {messages: [], revision: "1"}, active: null}
      : pathname === "/api/runs" || pathname === `/api/runs/${run.id}` ? run : null;
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify(data));
    return;
  }
  // Exercise the shipped but currently hidden remote-picker/Smart Teams modules
  // independently, without enabling these features in the application.
  if (pathname === "/module-fixture") {
    res.setHeader("Content-Type", "text/html");
    res.end('<!doctype html><html><head><meta name="theme-color" content="#ffffff"><script src="/theme.js"></script><link rel="stylesheet" href="/style.css"><link rel="stylesheet" href="/smart-teams.css"></head><body><button id="collaboration-configure">Configure</button><div id="smart-team-strip"></div><div id="collaboration-activity"></div><textarea id="prompt"></textarea><div class="session-form-body"><select id="rewind-fixture"><option value="" data-placeholder>Choose a message</option><option value="message">Actual message</option></select></div></body></html>');
    return;
  }
  try {
    const file = pathname === "/" ? "index.html" : pathname.slice(1);
    if (file.includes("..")) throw new Error("Invalid path");
    const types = {".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".png": "image/png"};
    res.setHeader("Content-Type", types[path.extname(file)] ?? "application/octet-stream");
    res.end(await readFile(new URL(file, root)));
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const colors = {light: {placeholder: "rgb(110, 110, 117)", ink: "rgb(11, 11, 12)"},
  dark: {placeholder: "rgb(139, 139, 139)", ink: "rgb(235, 235, 235)"}};

async function verifyInputs(page, theme) {
  // WebKit defers restyling display:none subtrees; check each surface when shown.
  const styles = await page.locator("input[placeholder], textarea[placeholder]").evaluateAll(nodes => nodes.filter(node => node.getClientRects().length).map(node => {
    const original = node.value;
    node.value = "";
    const hint = getComputedStyle(node, "::placeholder");
    const empty = {color: hint.color, opacity: hint.opacity, shown: node.matches(":placeholder-shown")};
    node.value = node.type === "number" ? "12" : "Actual input";
    const ink = getComputedStyle(node).color;
    const filled = node.matches(":placeholder-shown");
    node.value = original;
    return {id: node.id || node.className || node.placeholder, ...empty, ink, filled};
  }));
  for (const item of styles) {
    assert.equal(item.color, colors[theme].placeholder, JSON.stringify(item));
    assert.equal(item.opacity, "1", JSON.stringify(item));
    assert.equal(item.ink, colors[theme].ink, JSON.stringify(item));
    assert.equal(item.shown, true, JSON.stringify(item));
    assert.equal(item.filled, false, JSON.stringify(item));
  }
  assert.ok(styles.length > 0);
}
async function setTheme(page, theme) {
  await page.evaluate(async theme => {
    window.naroAppearance.set(theme);
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
  }, theme);
}
async function verifyThemes(page) {
  for (const theme of ["light", "dark"]) {
    await setTheme(page, theme);
    await verifyInputs(page, theme);
  }
}
async function expectColor(locator, expected, property = "color") {
  const color = await locator.evaluate(async (node, {expected, property}) => {
    const deadline = performance.now() + 2000;
    while (getComputedStyle(node)[property] !== expected && performance.now() < deadline) {
      await new Promise(requestAnimationFrame);
    }
    return getComputedStyle(node)[property];
  }, {expected, property});
  assert.equal(color, expected);
}
async function verifyPaletteContrast(page) {
  const ratios = await page.evaluate(() => {
    const css = getComputedStyle(document.documentElement);
    const luminance = name => {
      const raw = css.getPropertyValue(name).trim().slice(1);
      const value = raw.length === 3 ? [...raw].map(c => c + c).join("") : raw;
      return [0, 2, 4].map(i => parseInt(value.slice(i, i + 2), 16) / 255)
        .map(c => c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4)
        .reduce((sum, c, i) => sum + c * [.2126, .7152, .0722][i], 0);
    };
    const a = luminance("--placeholder");
    return ["--paper", "--surface", "--canvas", "--soft"].map(background => {
      const b = luminance(background);
      return {background, ratio: (Math.max(a, b) + .05) / (Math.min(a, b) + .05)};
    });
  });
  for (const item of ratios) assert.ok(item.ratio >= 4.5, JSON.stringify(item));
}
async function verifyApplication(browser, width) {
  const page = await browser.newPage({viewport: {width, height: 900}, serviceWorkers: "block"});
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  page.setDefaultTimeout(8000);
  try {
    await page.goto(origin);
    await page.locator("#workspace").waitFor();
    assert.equal(await page.locator("[contenteditable=true]").count(), 0);
    await page.locator("#compose-tools").click();
    await page.locator("#open-draft-directory").click();
    for (const theme of ["light", "dark"]) {
      await setTheme(page, theme);
      await verifyInputs(page, theme);
      await verifyPaletteContrast(page);
      await expectColor(page.locator("#project-value"), colors[theme].placeholder);
    }
    await page.locator("#project-select").click();
    await page.locator("#picker-search").waitFor();
    await verifyThemes(page);
    await page.locator('#picker-options button[value="custom"]').click();
    await page.locator("#directory").waitFor();
    await verifyThemes(page);
    await page.locator("#project-select").click();
    await page.locator('#picker-options button[value="project:project-0"]').click();
    for (const theme of ["light", "dark"]) {
      await setTheme(page, theme);
      await expectColor(page.locator("#project-value"), colors[theme].ink);
    }
    await page.locator("#draft-directory-close").click();
    await page.locator("#git-toggle").click();
    await page.locator(".git-commit-input").waitFor();
    await verifyThemes(page);
    await page.locator("#git-tab-branches").click();
    await page.locator(".git-branch-form input").waitFor();
    await verifyThemes(page);
    await page.locator("#git-close").click();
    if (width < 740) {
      await page.locator("#open-drawer").click();
      await page.locator("#open-session-search").click();
    }
    await page.locator("#session-search").waitFor();
    await verifyThemes(page);
    if (width < 740) await page.locator("#cancel-session-search").click();
    await page.locator(width < 740 ? "#add-device" : "#switch-device").click();
    await page.locator("#device-address").waitFor();
    await verifyThemes(page);
    await page.locator("#device-close").click();
    await page.locator(".session").filter({hasText: conversation.title}).click();
    await page.locator("#models").click();
    const model = page.locator("#conversation-model-choice");
    await model.and(page.locator("[data-placeholder]")).waitFor();
    const option = page.locator("#conversation-model-choice-options").getByRole("option", {name: "Test model", exact: true});
    for (const theme of ["light", "dark"]) {
      await setTheme(page, theme);
      await expectColor(model, colors[theme].placeholder);
      await expectColor(model, theme === "dark" ? "rgb(18, 18, 18)" : "rgb(251, 251, 252)", "backgroundColor");
      await model.click();
      await expectColor(option, colors[theme].ink);
      await model.press("Escape");
    }
    await model.click();
    await option.click();
    // A real selection immediately returns to the normal text color.
    for (const theme of ["light", "dark"]) {
      await setTheme(page, theme);
      await expectColor(model, colors[theme].ink);
    }
    await page.locator(".routing-configure").click();
    const routingModel = page.locator(".routing-model-select[data-placeholder]");
    await routingModel.waitFor();
    await page.locator(".routing-intent-select").selectOption("__new_custom__");
    await page.locator(".routing-custom-label").waitFor();
    for (const theme of ["light", "dark"]) {
      await setTheme(page, theme);
      await verifyInputs(page, theme);
      await expectColor(page.locator(".routing-model-select"), colors[theme].placeholder);
      // An empty value that means an effective default is NOT a placeholder.
      await expectColor(page.locator("#routing-classifier-model"), colors[theme].ink);
      await expectColor(page.locator("#routing-timeout"), colors[theme].ink);
    }
    await routingModel.click();
    await page.locator('#routing-rule-model-0-options [data-value="codex::test-model"]').click();
    await expectColor(page.locator(".routing-model-select"), colors.dark.ink);
    await page.locator("#routing-done").click();
    await page.locator("#models").click();
    await page.locator("#prompt").fill(run.prompt);
    await page.locator("#compose-action").click();
    await page.locator("#question-dialog .question-custom").first().waitFor();
    assert.equal(await page.locator('#question-dialog input[type="password"]').count(), 1);
    await verifyThemes(page);
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
}
async function verifyPairing(browser, width) {
  const page = await browser.newPage({viewport: {width, height: 900}, serviceWorkers: "block"});
  try {
    for (const remote of [false, true]) {
      await page.route("**/api/access", route => route.fulfill({json: {paired: false, online: true, remote}}));
      await page.route("**/api/account", route => route.fulfill({json: remote ? {user_id: "owner", devices: []} : null}));
      await page.goto(origin);
      if (remote) {
        await page.locator("#remote-pair-section").waitFor();
        // Legacy invite entry is currently hidden by the product; inspect its styling only.
        await page.locator("#remote-invite-controls").evaluate(node => { node.hidden = false; });
      }
      await page.locator(remote ? "#invite-input" : "#pair-code").waitFor();
      await verifyThemes(page);
      await page.unroute("**/api/access");
      await page.unroute("**/api/account");
    }
  } finally {
    await page.close();
  }
}
async function verifyHiddenModules(browser, width) {
  const page = await browser.newPage({viewport: {width, height: 900}, serviceWorkers: "block"});
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  try {
    await page.goto(origin + "/module-fixture");
    await page.evaluate(async () => {
      const element = (tag, text = "", className = "") => Object.assign(document.createElement(tag), {textContent: text, className});
      const button = (text, className, action) => {
        const node = element("button", text, className);
        if (action) node.addEventListener("click", action);
        return node;
      };
      const sessionInput = (value = "", type = "text") => Object.assign(element("input"), {value, type});
      const {createRemotePicker} = await import("/app/remote-picker.js");
      window.pickerFixture = createRemotePicker({api: async () => ({items: [], entries: [], path: "/workspace", parent: "/"}),
        element, button, sessionInput, t: text => text, folderName: text => text, listedSessions: () => [], nativeProjects: () => []});
    });
    for (const mode of ["directories", "files"]) {
      await page.evaluate(mode => window.pickerFixture.openRemotePathPicker({mode, cwd: "/workspace", roots: ["/workspace"], onChange() {}}), mode);
      await verifyThemes(page);
      await page.locator(".remote-picker-tabs button").nth(1).click();
      await page.locator(".remote-picker-body input[placeholder]").waitFor();
      await verifyThemes(page);
      await page.locator(".remote-path-dialog .dialog-head button").click();
    }
    const rewind = page.locator("#rewind-fixture");
    for (const theme of ["light", "dark"]) {
      await setTheme(page, theme);
      await rewind.selectOption("");
      await expectColor(rewind, colors[theme].placeholder);
      await rewind.selectOption("message");
      await expectColor(rewind, colors[theme].ink);
    }
    await page.evaluate(async () => {
      const {createConversationHelpers} = await import("/smart-teams.js");
      window.teamFixture = createConversationHelpers({api: async () => null, getConversation: () => null,
        openConversation() {}, privacyDenied() {}, changed() {}});
      window.teamFixture.setPaired(true);
    });
    await page.locator("#collaboration-configure").click();
    for (const theme of ["light", "dark"]) {
      await setTheme(page, theme);
      const workers = page.locator(".orch-number-input");
      assert.equal(await workers.inputValue(), "4");
      assert.equal(await workers.getAttribute("placeholder"), null);
      await expectColor(workers, colors[theme].ink);
    }
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
}
const browsers = [["Chrome", chromium, {channel: "chrome"}]];
if (process.env.WEBKIT_EXECUTABLE) browsers.push(["WebKit", webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}]);
try {
  for (const [name, engine, launch] of browsers) {
    const browser = await engine.launch(launch);
    try {
      for (const width of [390, 1280]) {
        await verifyApplication(browser, width);
        await verifyPairing(browser, width);
        await verifyHiddenModules(browser, width);
        console.log(`${name} ${width}px: light/dark placeholders, actual input, empty/valid selections, Git, routing, questions, remote pickers, team settings and contrast passed`);
      }
    } finally {
      await browser.close();
    }
  }
} finally {
  server.closeAllConnections?.();
  await new Promise(resolve => server.close(resolve));
}
