// Run with an installed Chrome for Testing (or an Edge build accepting --load-extension).
import assert from "node:assert/strict";
import { test } from "node:test";
import { createServer } from "node:http";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
const { chromium } = await import(
  process.env.PLAYWRIGHT_MODULE
    ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href
    : "playwright"
);
const extension = fileURLToPath(
  new URL("../browser-extension", import.meta.url),
);
const extOrigin = "chrome-extension://fjgbiifcfbeaggdcjnheekfneipdcnia";

test("loaded MV3 extension confines reads, confirms each mutation and stops on navigation", async (t) => {
  let pending,
    complete,
    paired = false;
  const site = createServer((_, res) => {
    res.setHeader("content-type", "text/html");
    res.end(`<button data-naro-test="buy" data-naro-public>Submit test</button>
    <input data-naro-test="quantity" type="number" autocomplete="off">
    <input data-naro-test="pin" type="password" value="private-test-value">
    <p id="legacy">Legacy public text</p><p data-naro-test="notice" data-naro-public>Ready</p>
    <p data-naro-test="hidden" hidden>Hidden</p><button data-naro-test="disabled" disabled>Disabled</button>
    <iframe sandbox srcdoc='<button data-naro-test="framed">inner</button>'></iframe>
    <span data-naro-test="closed-host" data-naro-public id="closedHost"></span><div id="shadow"></div><script>closedHost.attachShadow({mode:'closed'}).innerHTML='<span>private shadow</span>';shadow.attachShadow({mode:'open'}).innerHTML='<button data-naro-test="shadowed">inner</button>';
    window.orders=0;document.querySelector('button').onclick=()=>window.orders++;</script>`);
  });
  const host = createServer(async (req, res) => {
    assert.equal(req.url, "/api/local/browser-extension");
    assert.equal(req.headers.origin, extOrigin);
    assert.equal(req.headers.cookie, undefined);
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const msg = JSON.parse(Buffer.concat(chunks));
    let reply = null;
    if (msg.action === "pair") {
      assert.equal(req.headers.authorization, "Bearer test-ticket");
      assert.equal(msg.site, origin);
      paired = true;
      reply = { secret: "test-secret" };
    } else {
      assert.equal(req.headers.authorization, "Bearer test-secret");
      if (msg.action === "poll") {
        reply = pending || null;
        pending = undefined;
      }
      if (msg.action === "finish") complete(msg.result);
      if (msg.action === "revoke") paired = false;
    }
    res.setHeader("content-type", "application/json");
    res.end(JSON.stringify(reply));
  });
  await Promise.all(
    [site, host].map((s) => new Promise((r) => s.listen(0, "127.0.0.1", r))),
  );
  t.after(() => {
    site.close();
    host.close();
  });
  const origin = "http://127.0.0.1:" + site.address().port;
  const ctx = await chromium.launchPersistentContext("", {
    channel: process.env.BROWSER_CHANNEL || "chromium",
    executablePath: process.env.CHROME_FOR_TESTING,
    headless: true,
    ignoreDefaultArgs: ["--disable-extensions"],
    args: ["--load-extension=" + extension],
  });
  t.after(() => ctx.close());
  const page = ctx.pages()[0];
  await page.goto(origin);
  const worker =
    ctx.serviceWorkers()[0] ||
    (await ctx.waitForEvent("serviceworker", { timeout: 8000 }));
  assert.equal(worker.url(), extOrigin + "/launch.js");
  const opened = ctx.waitForEvent("page");
  await worker.evaluate(async (origin) => {
    const [tab] = await chrome.tabs.query({ url: origin + "/*" });
    await chrome.windows.create({
      url: chrome.runtime.getURL("popup.html?tab=" + tab.id),
      type: "popup",
    });
  }, origin);
  const panel = await opened;
  await panel.locator("#port").fill(String(host.address().port));
  await panel.locator("#ids").fill("legacy");
  await panel.locator("summary").click();
  await panel.locator("#fixtures").fill("quantity=3");
  await panel.locator("#ticket").fill("test-ticket");
  await panel.locator("#connect button").click();
  await panel.waitForFunction(
    () => document.querySelector("#status").textContent.startsWith("已连接"),
    {},
    { timeout: 5000 },
  );
  function send(op, selector) {
    pending = { op, selector: selector ?? null, id: randomUUID() };
    return Promise.race([
      new Promise((r) => {
        complete = r;
      }),
      sleep(6500, null, { ref: false }).then(() => {
        throw Error("operation timeout: " + op);
      }),
    ]);
  }
  const summary = await send("summary");
  assert.deepEqual(
    summary.elements.map((r) => r.selector),
    ["buy", "quantity", "legacy", "notice"],
  );
  assert.equal(summary.elements[3].text, "Ready");
  for (const selector of [
    "pin",
    "hidden",
    "disabled",
    "framed",
    "shadowed",
    "closed-host",
  ]) {
    assert.deepEqual(await send("read", selector), {
      error: "target_unavailable",
    });
  }
  const wait = send("wait", "later");
  await sleep(700);
  await page.evaluate(() =>
    document.body.insertAdjacentHTML(
      "afterbegin",
      '<p data-naro-test="later">Later</p>',
    ),
  );
  assert.deepEqual(await wait, { ready: true });
  await page.evaluate(() =>
    document.body.insertAdjacentHTML(
      "afterbegin",
      '<button data-naro-test="buy">Other</button>',
    ),
  );
  assert.deepEqual(await send("click", "buy"), { error: "ambiguous" });
  await page.evaluate(() =>
    document.querySelector('[data-naro-test="buy"]').remove(),
  );
  const reject = send("click", "buy");
  await panel.locator("#deny").click();
  assert.deepEqual(await reject, { error: "denied" });
  const stale = send("click", "buy");
  await panel.locator("#approve").waitFor();
  await page.evaluate(() =>
    document
      .querySelector("button")
      .replaceWith(document.querySelector("button").cloneNode(true)),
  );
  await panel.locator("#approve").click();
  assert.deepEqual(await stale, { error: "changed" });
  await page.evaluate(() => {
    document.querySelector("button").onclick = () => window.orders++;
  });
  const accept = send("click", "buy");
  await panel.locator("#approve").waitFor();
  await panel.evaluate(() => document.querySelector("#approve").click()); // untrusted, ignores synthetic approval
  assert.equal(await page.evaluate(() => window.orders), 0);
  await panel.locator("#approve").click();
  assert.deepEqual(await accept, { performed: true });
  assert.equal(await page.evaluate(() => window.orders), 1);
  const fill = send("fill", "quantity");
  await panel.locator("#value").waitFor();
  assert.equal(await panel.locator("#value").inputValue(), "3");
  await panel.locator("#approve").click();
  assert.deepEqual(await fill, { performed: true });
  assert.equal(
    await page.locator('[data-naro-test="quantity"]').inputValue(),
    "3",
  );
  assert.deepEqual(await send("read", "quantity"), {
    selector: "quantity",
    type: "field",
  });
  pending = { id: randomUUID(), op: "click", selector: "buy" };
  await panel.locator("#approve").waitFor();
  await page.reload();
  await panel.locator("#connect button").waitFor();
  assert.equal(await page.evaluate(() => window.orders), 0);
  for (let i = 0; i < 20 && paired; i++) await sleep(50);
  assert.equal(paired, false);
});
