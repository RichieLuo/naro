import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {pathToFileURL} from "node:url";

const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const mac = {id: "1".repeat(32), name: "Fixture Mac", online: true};
const pc = {id: "2".repeat(32), name: "Fixture PC", online: true};
const devicePath = device => `/devices/${device.id}/`;
const account = {user_id: "fixture", devices: [mac, pc]};
const mime = {".html": "text/html", ".js": "text/javascript", ".json": "application/json", ".css": "text/css", ".png": "image/png"};
const server = createServer(async (req, res) => {
  const pathname = new URL(req.url, "http://localhost").pathname;
  const json = (status, data) => res.writeHead(status, {"Content-Type": "application/json"}).end(JSON.stringify(data));
  if (pathname === "/api/account") return json(200, account);
  if (/\/api\//.test(pathname)) {
    const device = pathname.startsWith(devicePath(pc)) ? pc : mac;
    return json(200, pathname.endsWith("/api/access")
      ? {paired: true, remote: true, online: true, name: device.name} : {});
  }
  try {
    const file = pathname === "/" || [devicePath(mac), devicePath(pc)].includes(pathname) ? "index.html" : pathname.slice(1);
    const data = await readFile(new URL(file, root));
    res.writeHead(200, {"Content-Type": mime[path.extname(file)] ?? "application/octet-stream"}).end(data);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browsers = [["Chrome", chromium, {channel: "chrome"}]];
if (process.env.WEBKIT_EXECUTABLE) browsers.push(["WebKit", webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}]);

async function verifyDeviceRefresh(browser, width) {
  const mobile = width < 740;
  const page = await browser.newPage({viewport: {width, height: 844}, serviceWorkers: "block", reducedMotion: "reduce"});
  try {
    const open = page.locator(mobile ? "#open-drawer" : "#switch-device");
    const close = page.locator(mobile ? "#close-drawer" : "#device-close");
    const selector = mobile ? ".device-tab" : "#saved-devices .saved-device";
    const computer = page.locator(selector).filter({hasText: pc.name});
    const appearance = () => page.evaluate(({selector, name}) => {
      const row = [...document.querySelectorAll(selector)].find(row => row.textContent.includes(name));
      if (!row) return null;
      const style = getComputedStyle(row);
      return {text: row.textContent, color: style.color, background: style.backgroundColor,
        opacity: style.opacity, disabled: row.matches(":disabled")};
    }, {selector, name: pc.name});
    await page.goto(origin + devicePath(mac));
    await open.click();
    await computer.waitFor();
    const initial = await appearance();
    assert.equal(initial.disabled, false);
    await close.click();

    const accountURL = origin + "/api/account";
    const releaseRefresh = Promise.withResolvers();
    await page.route(accountURL, async route => {
      await releaseRefresh.promise;
      await route.fulfill({status: 503, json: {error: "fixture temporary outage"}});
    }, {times: 1});
    const request = page.waitForRequest(req => req.url() === accountURL);
    const response = page.waitForResponse(res => res.url() === accountURL && res.status() === 503);
    void Promise.allSettled([request, response]);
    try {
      await open.click();
      await request;
      assert.deepEqual(await appearance(), initial, "The device stays clickable while the directory request is pending");
    } finally {
      releaseRefresh.resolve();
    }
    await (await response).finished();
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    assert.deepEqual(await appearance(), initial, "A temporary refresh failure preserves the known device");

    await close.click();
    await page.route(accountURL, route => route.fulfill({status: 401, json: {code: "login_required"}}), {times: 1});
    await open.click();
    await computer.waitFor({state: "detached"});
    await close.click();
    await open.click();
    await computer.waitFor();
    await Promise.all([page.waitForURL(url => url.pathname === devicePath(pc)), computer.click()]);
    await open.waitFor();
  } finally {
    await page.close();
  }
}

try {
  for (const [name, engine, options] of browsers) {
    const browser = await engine.launch(options);
    try {
      for (const width of [390, 1280]) {
        await verifyDeviceRefresh(browser, width);
        console.log(`${name} ${width}px: device stays visible and switchable during a slow or failed refresh`);
      }
    } finally {
      await browser.close();
    }
  }
} finally {
  await new Promise(resolve => server.close(resolve));
}
