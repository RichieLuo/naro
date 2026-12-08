import assert from "node:assert/strict";
import {after, before, test} from "node:test";
import path from "node:path";
import {createServer} from "node:http";
import {pathToFileURL} from "node:url";

const {chromium} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const origin = process.env.NARO_SHARE_TEST_ORIGIN || "http://127.0.0.1:47319";
const token = "a".repeat(64);
let browser;
before(async () => { browser = await chromium.launch({headless:true, channel:"chrome"}); });
after(async () => { await browser?.close(); });

test("shared conversation and routing are read-only and disappear after revocation", async () => {
  const page = await browser.newPage({viewport:{width:1280, height:900}});
  const errors = [];
  page.on("pageerror", error => errors.push(error));
  let connections = 0;
  let stream;
  const event = (type, data) => `event: ${type}\ndata: ${JSON.stringify(data)}\n\n`;
  const server = createServer(async (req, res) => {
    if (req.url !== "/api/share/events") {
      try {
        const asset = await fetch(new URL(req.url, origin));
        res.writeHead(asset.status, {"content-type":asset.headers.get("content-type") || "text/plain"});
        res.end(Buffer.from(await asset.arrayBuffer()));
      } catch { res.writeHead(502).end(); }
      return;
    }
    assert.equal(req.method, "GET");
    assert.equal(req.headers["x-naro-share-token"], token);
    assert.equal(req.headers.cookie, undefined);
    connections++;
    stream = res;
    res.writeHead(200, {"content-type":"text/event-stream"});
    res.write(event("snapshot", {
      title:"测试分享", status:"running", operation:"running_tests", steps:["complete", "running"],
      content:{user:true, assistant:true, routing:true}, routing_visible:true, history_truncated:false,
      routing_panel:{mode:"group", default_provider:"codex", default_model:"Default model", group:{name:"检查组",
        rules:[{id:"test", kind:"intent", label:"构建检查", provider:"codex", model:"Test model"}]}},
      turns:[{user:"检查构建", assistant_html:"<h2>检查结果</h2><p>报告：文件</p><pre><code>cargo test</code></pre>", running:true, routing:{
          outcome:"matched", rule_id:"test", rule_label:"构建检查", selected_provider:"codex", selected_model:"Test model", group_name:"检查组", tasks:[
            {task:"运行测试", outcome:"matched", rule_id:"test", rule_label:"构建检查", provider:"codex", model:"Test model", status:"running", depends_on:[]},
          ],
        }}],
    }));
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/share/#t=${token}`);
    await page.locator("#chat-title").getByText("测试分享").waitFor();
    assert.equal(connections, 1);
    assert.equal(await page.locator(".message.user .message-bubble").innerText(), "检查构建");
    assert.equal(await page.locator(".message.assistant h2").innerText(), "检查结果");
    assert.equal(await page.locator(".message.assistant pre code").innerText(), "cargo test");
    assert.doesNotMatch(await page.locator("#messages").innerText(), /file:\/\//);
    assert.match(await page.locator(".rt-stage .rt-src").innerText(), /Naro 会话/);
    assert.equal(await page.locator(".rt-report-task").count(), 1);
    assert.equal(new URL(page.url()).pathname, "/share/");
    assert.equal(await page.locator('head link[rel="icon"]').getAttribute("href"), "/icons/192.png");
    assert.equal(await page.locator("header img.naro-brand").count(), 1);
    assert.equal(await page.locator("main a, main button, main input, main textarea, main summary, #conversation-panes img").count(), 0);
    const desktop = await page.locator("#conversation-panes").evaluate(el => Array.from(el.children, child => child.getBoundingClientRect().toJSON()));
    assert.ok(desktop[1].left >= desktop[0].right);
    await page.setViewportSize({width:390, height:844});
    const mobile = await page.locator("#conversation-panes").evaluate(el => Array.from(el.children, child => child.getBoundingClientRect().toJSON()));
    assert.ok(mobile[1].top >= mobile[0].bottom);
    if (process.env.NARO_SHARE_SCREENSHOT) {
      await page.setViewportSize({width:1280, height:900});
      await page.screenshot({path:process.env.NARO_SHARE_SCREENSHOT});
    }
    stream.write(event("patch", {status:"complete", operation:null,
      turn_tail:{from:0, items:[{user:"检查构建", assistant_html:"<p>已推送新回复</p>"}]}}));
    await page.getByText("已推送新回复").waitFor();
    assert.equal(connections, 1);
    stream.end(event("revoked", {}));
    await page.getByText("分享链接无效或已关闭。").waitFor({timeout:10000});
    assert.equal(await page.locator("#messages, #routing-monitor").allTextContents().then(parts => parts.join("")), "");
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
});

test("session menu opens sharing with all optional content off and can revoke it", async () => {
  const context = await browser.newContext({serviceWorkers:"block", locale:"zh-CN"});
  const page = await context.newPage();
  const project = {id:"p", name:"Share test", root_path:"/test", created_at:1, updated_at:1};
  const conversation = {id:"c", project_id:"p", title:"Private task", cwd:"/test", last_provider:"codex",
    linked_providers:["codex"], created_at:1, updated_at:1, turn_count:1};
  const changes = [];
  let active = null;
  await page.route(`${origin}/api/**`, async route => {
    const request = route.request();
    const pathname = new URL(request.url()).pathname;
    let data = null;
    if (pathname === "/api/access") data = {paired:true, local:true, remote:false};
    if (pathname === "/api/workspace") data = {projects:[project], conversations:[conversation]};
    if (pathname === "/api/activity") data = {running:[], finished:[], attention:[]};
    if (pathname === "/api/conversations/c") data = {conversation, active:null,
      transcript:{messages:[{role:"user", text:"Hello"}], revision:"1"}};
    if (pathname === "/api/conversations/c/share") {
      if (request.method() === "POST") {
        const body = request.postDataJSON();
        changes.push(body);
        active = body.action === "enable" ? {title:body.title, content:body.content, url:`${origin}/share/#t=${token}`} : null;
      }
      data = {active, relay_configured:true};
    }
    return route.fulfill({json:data});
  });
  try {
    await page.goto(origin);
    await page.locator(".session").first().click();
    await page.locator("#session-more").click();
    await page.getByRole("button", {name:"任务分享"}).click();
    const dialog = page.locator("#session-dialog");
    await dialog.getByLabel("公开标题").waitFor();
    assert.equal(await dialog.getByLabel("公开标题").inputValue(), "Private task");
    const options = dialog.getByRole("checkbox");
    assert.equal(await options.count(), 3);
    for (const box of await options.all()) assert.equal(await box.isChecked(), false);
    await dialog.getByLabel("公开标题").fill("公开测试标题");
    await dialog.getByLabel("智能体回复").check();
    await dialog.getByLabel("路由记录").check();
    await dialog.getByRole("button", {name:"开启分享"}).click();
    await dialog.getByText("分享已开启").waitFor();
    assert.equal(await dialog.getByLabel("分享链接").inputValue(), `${origin}/share/#t=${token}`);
    await dialog.getByRole("button", {name:"关闭分享"}).click();
    await dialog.getByRole("button", {name:"开启分享"}).waitFor();
    assert.deepEqual(changes, [{action:"enable", title:"公开测试标题", content:{user:false, assistant:true, routing:true}}, {action:"disable"}]);
  } finally {
    await context.close();
  }
});
