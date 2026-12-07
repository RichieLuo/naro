import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {fileURLToPath, pathToFileURL} from "node:url";

// Use an existing Playwright installation without adding a runtime dependency to Naro.
const playwright = process.env.PLAYWRIGHT_MODULE;
const {chromium, webkit} = await import(playwright ? pathToFileURL(path.resolve(playwright)).href : "playwright");
const publicDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public");
const csp = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self' blob:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
const server = createServer(async (request, response) => {
  const requestURL = new URL(request.url, "http://localhost");
  const pathname = requestURL.pathname;
  response.setHeader("Content-Security-Policy", csp);
  if (pathname === "/mock-link/google" || pathname === "/mock-link/x") {
    const back = new URL(requestURL.searchParams.get("return_to"), requestURL);
    if (pathname.endsWith("/x")) back.searchParams.set("auth_error", "该登录方式已绑定其他 Naro 账号");
    response.writeHead(303, {Location: back.pathname + back.search + back.hash}).end();
    return;
  }
  if (pathname.startsWith("/api/")) {
    const unpaired = request.headers.cookie?.includes("settings-fixture-unpaired=1");
    const data = pathname === "/api/access" ? {paired: !unpaired, online: true, name: "Theme fixture"}
      : pathname === "/api/activity" ? {running: [], finished: []}
      : pathname.startsWith("/api/sessions/") ? {sessions: []}
      : pathname.startsWith("/api/models/") ? {models: []} : null;
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify(data));
    return;
  }
  const file = pathname === "/" ? "index.html" : pathname.slice(1);
  if (file.includes("..")) return response.writeHead(404).end();
  try {
    const data = await readFile(path.join(publicDir, file));
    const type = path.extname(file);
    response.setHeader("Content-Type", {".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".png": "image/png", ".webmanifest": "application/manifest+json"}[type] ?? "application/octet-stream");
    response.end(data);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = "http://127.0.0.1:" + server.address().port;
const artifacts = process.env.NARO_THEME_SCREENSHOTS;

async function expectTheme(page, theme, preference) {
  await page.waitForFunction(({theme, preference}) =>
    document.documentElement.dataset.theme === theme && document.documentElement.dataset.appearance === preference,
  {theme, preference});
  assert.equal(await page.locator("html").evaluate(node => getComputedStyle(node).colorScheme), theme);
  assert.equal(await page.locator('meta[name="theme-color"]').getAttribute("content"), theme === "dark" ? "#000000" : "#ffffff");
  assert.equal(await page.locator("body").evaluate(node => getComputedStyle(node).backgroundColor),
    theme === "dark" ? "rgb(0, 0, 0)" : "rgb(255, 255, 255)");
  const logos = await page.locator(".naro-brand").evaluateAll(images => images.map(image => ({
    source: image.getAttribute("src"),
    dark: getComputedStyle(image).content.includes("/icons/brand-dark.png"),
  })));
  assert.deepEqual(logos, Array(3).fill({source: "/icons/192.png", dark: theme === "dark"}));
}
async function verifyDarkSurfaces(page) {
  await page.locator("#compose-action[data-glass-host]").waitFor({state: "visible"});
  const surfaces = await page.evaluate(() => {
    const background = selector => getComputedStyle(document.querySelector(selector)).backgroundColor;
    return ["#gate", "#chat-page .topbar", ".composer-wrap", ".rail", "#composer", "#settings-dialog"].map(background);
  });
  assert.deepEqual(surfaces, [
    "rgb(0, 0, 0)", "rgb(0, 0, 0)", "rgb(0, 0, 0)",
    "rgb(18, 18, 18)", "rgb(26, 26, 26)", "rgb(26, 26, 26)",
  ]);
}

async function verifyGlassFallback(browser) {
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, reducedMotion: "reduce"});
  try {
    await context.addInitScript(() => {
      const getContext = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (type, ...options) {
        return type === "webgl2" ? null : getContext.call(this, type, ...options);
      };
    });
    const page = await context.newPage();
    await page.goto(origin);
    const toolbar = page.locator("#conversation-actions[data-glass-host]");
    await toolbar.waitFor({state: "visible"});
    assert.equal(await toolbar.locator("button[data-glass-host]").count(), 0);
    const composerGlass = page.locator("#compose-action[data-glass-host]");
    await composerGlass.waitFor({state: "visible"});
    assert.equal(await composerGlass.getAttribute("data-glass-ready"), null);
    assert.ok(await composerGlass.evaluate(node => {
      const style = getComputedStyle(node);
      return style.backgroundColor !== "rgba(0, 0, 0, 0)" && parseFloat(style.borderTopLeftRadius) > 0;
    }));
    await page.locator("#compose-tools").click();
    await page.locator("#open-draft-directory").click();
    const picker = page.locator("#project-select");
    await picker.focus();
    await page.keyboard.press("Enter");
    await page.locator("#destination-picker[open] > [data-glass-host]").waitFor({state: "visible"});
    await page.keyboard.press("Escape");
    await page.locator("#destination-picker").waitFor({state: "hidden"});
    assert.equal(await picker.evaluate(node => node === document.activeElement), true);
    await page.keyboard.press("Escape");
    await page.locator("#open-drawer").click();
    await page.locator("#open-quota").click();
    const usageTab = page.locator("#shows-token-usage");
    const quotaTab = page.locator("#shows-account-quota");
    assert.equal(await quotaTab.getAttribute("aria-selected"), "true");
    assert.equal(await page.locator("#account-quota").isVisible(), true);
    await quotaTab.press("End");
    assert.equal(await usageTab.getAttribute("aria-selected"), "true");
    assert.equal(await page.locator("#token-usage").isVisible(), true);
    await usageTab.press("Home");
    assert.equal(await quotaTab.getAttribute("aria-selected"), "true");
  } finally {
    await context.close();
  }
}
async function choose(page, value) {
  await page.locator("#appearance").click();
  await page.locator("#appearance-" + value).click();
  assert.equal(await page.locator("#appearance-" + value).getAttribute("aria-selected"), "true");
}
async function verifyContrast(page) {
  const ratios = await page.evaluate(() => {
    const css = getComputedStyle(document.documentElement);
    const color = name => {
      const value = css.getPropertyValue(name).trim().slice(1);
      return [0, 2, 4].map(index => parseInt(value.slice(index, index + 2), 16) / 255.)
        .map(channel => channel <= .04045 ? channel / 12.92 : ((channel + .055) / 1.055) ** 2.4)
        .reduce((sum, channel, index) => sum + channel * [.2126, .7152, .0722][index], 0);
    };
    return [["--ink", "--paper"], ["--ink", "--surface"], ["--muted", "--soft"], ["--accent", "--paper"],
      ["--on-accent", "--accent"], ["--danger", "--danger-surface"],
      ["--diff-added-ink", "--diff-added-bg"], ["--diff-removed-ink", "--diff-removed-bg"]]
      .map(([foreground, background]) => {
        const a = color(foreground), b = color(background);
        return {foreground, background, ratio: (Math.max(a, b) + .05) / (Math.min(a, b) + .05)};
      });
  });
  for (const item of ratios) assert.ok(item.ratio >= 4.5, JSON.stringify(item));
}

async function verifyAccountSettings(browser) {
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, serviceWorkers: "block"});
  const linked = new Set(["github"]);
  let returnTo;
  let supportsLinking = true;
  let signOutRequests = 0;
  await context.route("**/api/**", async route => {
    const url = new URL(route.request().url());
    if (url.pathname === "/api/access") return route.fulfill({json: {paired: true, online: true, remote: true}});
    if (url.pathname === "/api/auth/providers") return route.fulfill({json: {account_linking: supportsLinking,
      providers: ["google", "github", "x"].map(id => ({id, configured: true}))}});
    if (url.pathname === "/api/account") return route.fulfill({json: {
      user_id: "existing-account", provider: "github", providers: [...linked], devices: [],
    }});
    if (url.pathname === "/api/auth/logout") {
      assert.equal(route.request().method(), "POST");
      signOutRequests++;
      return route.fulfill({status: 204});
    }
    if (url.pathname === "/api/account/link/web/start") {
      assert.equal(route.request().method(), "POST");
      const {provider} = route.request().postDataJSON();
      assert.ok(["google", "x"].includes(provider));
      returnTo = url.searchParams.get("return_to");
      assert.equal(new URL(returnTo, origin).hash, "#settings");
      assert.equal(new URL(returnTo, origin).pathname, "/");
      return route.fulfill({json: {auth_url: "https://provider.example/" + provider}});
    }
    return route.continue();
  });
  await context.route("https://provider.example/*", route => {
    const provider = new URL(route.request().url()).pathname.slice(1);
    return route.fulfill({contentType: "text/html", headers: {"Cross-Origin-Opener-Policy": "same-origin"},
      body: '<a href="' + origin + '/mock-link/' + provider + '?return_to=' + encodeURIComponent(returnTo) + '">Continue</a>'});
  });
  await context.route("**/mock-link/*", route => {
    const provider = new URL(route.request().url()).pathname.split("/").at(-1);
    if (provider === "google") linked.add(provider);
    return route.continue();
  });
  try {
    const page = await context.newPage();
    await page.goto(origin);
    await page.locator("#prompt").fill("draft before linking");
    await page.locator("#image-files").setInputFiles({
      name: "draft.png", mimeType: "image/png",
      buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a3XcAAAAASUVORK5CYII=", "base64"),
    });
    await page.locator("#open-drawer").click();
    await page.locator("#open-settings").click();
    const logout = page.locator("#settings-logout");
    await logout.waitFor({state: "visible"});
    for (const colorScheme of ["light", "dark"]) {
      await page.emulateMedia({colorScheme});
      await expectTheme(page, colorScheme, "system");
      const [privacy, signOut, deletion, content] = await Promise.all(
        ["#settings-privacy", "#settings-logout", "#settings-delete-start", "#account-settings-group .settings-field"]
          .map(selector => page.locator(selector).boundingBox())
      );
      assert.ok(privacy.y + privacy.height <= deletion.y && deletion.y + deletion.height < signOut.y);
      assert.equal(signOut.x, content.x);
      assert.equal(signOut.x + signOut.width, content.x + content.width);
      assert.ok(signOut.height >= 44);
      await page.waitForFunction(() => {
        const style = id => getComputedStyle(document.getElementById(id));
        const logout = style("settings-logout");
        return logout.color === style("settings-delete-start").color && logout.color !== style("settings-privacy").color
          && logout.borderTopStyle === "solid" && parseFloat(logout.borderTopWidth) >= 1 && logout.borderTopColor === logout.color
          && logout.textAlign === "center" && parseFloat(logout.borderTopLeftRadius) > 0;
      });
    }
    for (const [provider, label] of [["google", "Google"], ["x", "X"]]) {
      await page.locator("#settings-link-accounts summary").click();
      assert.equal(await page.getByRole("button", {name: "绑定 GitHub", exact: true}).count(), 0);
      assert.equal(await page.getByRole("button", {name: "绑定 Apple", exact: true}).count(), 0);
      const opened = context.waitForEvent("page");
      await page.getByRole("button", {name: "绑定 " + label, exact: true}).click();
      const popup = await opened;
      await popup.waitForURL("https://provider.example/" + provider);
      assert.equal(await popup.evaluate(() => window.opener), null);
      const closed = popup.waitForEvent("close");
      await popup.getByRole("link", {name: "Continue"}).click();
      await closed;
      await page.locator("#settings-linked-providers").getByText(/GitHub.*Google/).waitFor({state: "visible"});
    }
    const conflict = "该登录方式已绑定其他 Naro 账号";
    await page.locator("#account-settings-notice").filter({hasText: conflict}).waitFor();
    await page.evaluate(() => { window.open = () => null; });
    await page.getByRole("button", {name: "绑定 X", exact: true}).click();
    const manualAuth = context.waitForEvent("page");
    await page.getByRole("link", {name: "使用 X 继续"}).click();
    const authTab = await manualAuth;
    await authTab.getByRole("link", {name: "Continue"}).click();
    await authTab.locator("#account-settings-notice").filter({hasText: conflict}).waitFor();
    await page.locator("#account-settings-notice").filter({hasText: conflict}).waitFor();
    await page.getByRole("button", {name: "绑定 X", exact: true}).waitFor();
    assert.equal(authTab.url(), origin + "/#settings");
    await authTab.close();
    await page.locator("#back-settings").click();
    await page.locator("#close-drawer").click();
    assert.equal(await page.locator("#prompt").inputValue(), "draft before linking");
    await page.locator("#draft-files .draft-file img").waitFor({state: "visible"});
    supportsLinking = false;
    await page.goto(origin + "/#settings");
    await page.reload();
    await logout.waitFor({state: "visible"});
    assert.equal(await page.locator("#settings-link-accounts").isVisible(), false);
    await logout.scrollIntoViewIfNeeded();
    const button = await logout.boundingBox();
    await page.touchscreen.tap(button.x + button.width - 4, button.y + button.height / 2);
    await logout.waitFor({state: "hidden"});
    assert.equal(signOutRequests, 1);
  } finally {
    await context.close();
  }
}

try {
  const browsers = [["chromium", chromium, {channel: "chrome"}]];
  if (process.env.WEBKIT_EXECUTABLE) browsers.push(["webkit", webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}]);
  for (const [name, engine, launch] of browsers) {
    const browser = await engine.launch({headless: true, ...launch});
    try {
      const context = await browser.newContext({colorScheme: "dark", viewport: {width: 1200, height: 900}});
      const page = await context.newPage();
      const errors = [];
      let takingScreenshot = false;
      page.on("pageerror", error => errors.push(error.message));
      page.on("console", message => {
        // Playwright injects temporary screenshot styles in WebKit; the production CSP
        // correctly rejects those. Keep all warnings from normal page operation fatal.
        if (/Content Security Policy|Refused to/.test(message.text()) && !takingScreenshot) errors.push(message.text());
      });
      await page.goto(origin);
      await page.locator("#workspace").waitFor({state: "visible"});
      const darkLogo = await page.request.get(origin + "/icons/brand-dark.png");
      assert.equal(darkLogo.status(), 200);
      assert.equal(darkLogo.headers()["content-type"], "image/png");
      await expectTheme(page, "dark", "system");
      await verifyDarkSurfaces(page);
      await verifyContrast(page);
      await page.locator("#open-settings").click();
      await choose(page, "light");
      await expectTheme(page, "light", "light");
      await page.emulateMedia({colorScheme: "light"});
      await page.emulateMedia({colorScheme: "dark"});
      await expectTheme(page, "light", "light");
      await page.reload();
      await expectTheme(page, "light", "light");
      await page.locator("#open-settings").click();
      assert.equal(await page.locator("#appearance-value").textContent(), "浅色");
      await choose(page, "dark");
      await page.emulateMedia({colorScheme: "light"});
      await expectTheme(page, "dark", "dark");
      await choose(page, "system");
      await expectTheme(page, "light", "system");
      await page.emulateMedia({colorScheme: "dark"});
      await expectTheme(page, "dark", "system");
      await page.locator("#interface-language").waitFor({state: "visible"});
      await page.waitForFunction(() => !document.getElementById("interface-language").disabled);
      for (const [locale, caption] of [["en", "System"], ["ja", "システムに合わせる"], ["zh", "跟随系统"]]) {
        await page.locator("#interface-language").click();
        await page.locator("#interface-language-" + locale).click();
        assert.equal(await page.locator("#appearance-value").textContent(), caption);
      }
      // Keyboard selection uses the same accessible combobox behavior as the other settings.
      await page.locator("#appearance").focus();
      await page.keyboard.press("ArrowDown");
      await page.keyboard.press("End");
      await page.keyboard.press("Enter");
      await expectTheme(page, "dark", "dark");
      const other = await context.newPage();
      await other.goto(origin);
      await expectTheme(other, "dark", "dark");
      await choose(page, "light");
      await expectTheme(other, "light", "light");
      await choose(page, "dark");
      await expectTheme(other, "dark", "dark");
      await page.evaluate(() => localStorage.clear());
      await expectTheme(other, "dark", "system");
      await other.close();
      // The inline-free bootstrap runs even while the main module is delayed.
      await page.evaluate(() => localStorage.setItem("narolink.appearance", "dark"));
      await page.route("**/app.js", route => new Promise(resolve => setTimeout(resolve, 300)).then(() => route.continue()));
      await page.reload({waitUntil: "commit"});
      await expectTheme(page, "dark", "dark");
      await page.waitForLoadState();
      await page.unroute("**/app.js");
      const draft = "Keep this draft while changing settings";
      await page.locator("#prompt").fill(draft);
      assert.equal(await page.locator("#open-settings").getAttribute("aria-haspopup"), "dialog");
      await page.locator("#open-settings").click();
      await page.locator("#settings-dialog:modal").waitFor({state: "visible"});
      for (const width of [1200, 390, 320]) {
        const height = width === 320 ? 568 : 844;
        const mobile = width <= 740;
        const settings = page.locator(mobile ? "#settings-page" : "#settings-dialog");
        await page.setViewportSize({width, height});
        await settings.waitFor({state: "visible"});
        if (mobile) {
          await page.waitForURL("**/#settings");
          assert.equal(await page.getByRole("main", {name: "设置"}).count(), 1);
          assert.equal(await page.locator("#workspace").isVisible(), false);
          assert.equal(await page.locator("#settings-dialog:modal").count(), 0);
          assert.equal(await page.locator("#open-settings").getAttribute("aria-haspopup"), null);
        }
        for (const value of ["light", "dark"]) {
          await choose(page, value);
          const geometry = await settings.evaluate(node => {
            const bounds = node.getBoundingClientRect();
            return {left: bounds.left, top: bounds.top, width: bounds.width, height: bounds.height, scroll: node.scrollWidth, client: node.clientWidth};
          });
          assert.ok(geometry.width > 0 && geometry.left >= 0 && geometry.left + geometry.width <= width &&
            geometry.scroll <= geometry.client + 1, JSON.stringify(geometry));
          if (mobile) {
            assert.deepEqual([geometry.left, geometry.top, geometry.width, geometry.height], [0, 0, width, height]);
          }
          await page.waitForFunction(value => [...document.querySelectorAll("#settings-content .settings-dropdown .picker-trigger")]
            .filter(node => node.getClientRects().length).every(node => {
              const style = getComputedStyle(node);
              const [background, color] = value === "dark"
                ? ["rgb(18, 18, 18)", "rgb(235, 235, 235)"]
                : ["rgb(251, 251, 252)", "rgb(11, 11, 12)"];
              return style.backgroundColor === background && style.color === color && style.opacity === "1";
            }), value);
          if (value === "dark") {
            await verifyContrast(page);
            await page.locator("#interface-language").evaluate(node => { node.disabled = true; });
            await page.waitForFunction(() => {
              const style = getComputedStyle(document.getElementById("interface-language"));
              return style.opacity === "1" && style.color === "rgb(171, 171, 171)";
            });
            await page.locator("#interface-language").evaluate(node => { node.disabled = false; });
            await page.waitForFunction(() => getComputedStyle(document.getElementById("interface-language")).color === "rgb(235, 235, 235)");
          }
          if (artifacts) {
            takingScreenshot = true;
            try { await page.screenshot({caret: "initial", path: path.join(artifacts, `${name}-${width}-${value}.png`)}); }
            finally { takingScreenshot = false; }
          }
        }
      }
      await page.locator("#settings-privacy").scrollIntoViewIfNeeded();
      assert.ok(await page.locator("#settings-scroll").evaluate(node => node.scrollTop > 0));
      assert.equal((await page.locator("#settings-page header").boundingBox()).y, 0);
      await page.locator("#back-settings").click();
      await page.locator("#chat-page").waitFor({state: "visible"});
      await page.locator("#open-drawer").click();
      await page.locator("#open-settings").click();
      await page.waitForURL("**/#settings");
      await page.goBack();
      await page.locator("#chat-page").waitFor({state: "visible"});
      assert.equal(await page.locator("#open-drawer").getAttribute("aria-expanded"), "true");
      await page.goForward();
      await page.locator("#appearance").click();
      await page.keyboard.press("Escape");
      assert.equal(await page.locator("#appearance").getAttribute("aria-expanded"), "false");
      await page.locator("#back-settings").click();
      await page.locator("#chat-page").waitFor({state: "visible"});
      await page.locator("#close-drawer").click();
      assert.equal(await page.locator("#prompt").inputValue(), draft);
      await context.close();

      const phone = await browser.newContext({hasTouch: true, isMobile: true, viewport: {width: 844, height: 390}});
      await phone.addCookies([{name: "settings-fixture-unpaired", value: "1", url: origin}]);
      const unpaired = await phone.newPage();
      await unpaired.goto(origin);
      await unpaired.locator("#gate-settings").tap();
      await unpaired.waitForURL("**/#settings");
      assert.equal(await unpaired.locator("#gate").isVisible(), false);
      await unpaired.locator("#settings-privacy").tap();
      await unpaired.locator("#privacy-dialog:modal").waitFor({state: "visible"});
      await unpaired.locator("#privacy-close").tap();
      await unpaired.locator("#back-settings").tap();
      await unpaired.locator("#gate").waitFor({state: "visible"});
      assert.equal(await unpaired.locator("#settings-page").isVisible(), false);
      await unpaired.goto(origin + "/?from=fixture#settings");
      await unpaired.locator("#back-settings").tap();
      await unpaired.waitForURL("**/?from=fixture");
      await unpaired.locator("#gate").waitFor({state: "visible"});
      await phone.close();
      await verifyAccountSettings(browser);
      await verifyGlassFallback(browser);

      const blocked = await browser.newContext({colorScheme: "dark"});
      await blocked.addInitScript(() => Object.defineProperty(window, "localStorage", {get() { throw new DOMException("Blocked", "SecurityError"); }}));
      const blockedPage = await blocked.newPage();
      await blockedPage.goto(origin);
      assert.equal(await blockedPage.evaluate(() => window.naroAppearance.preference), "system");
      assert.equal(await blockedPage.locator("html").getAttribute("data-theme"), "dark");
      await blockedPage.evaluate(() => window.naroAppearance.set("light"));
      await expectTheme(blockedPage, "light", "light");
      await blocked.close();
      assert.deepEqual(errors, []);
      console.log(`${name}: themes, translations, accessibility, and mobile settings navigation passed`);
    } finally {
      await browser.close();
    }
  }
} finally {
  await new Promise(resolve => server.close(resolve));
}
