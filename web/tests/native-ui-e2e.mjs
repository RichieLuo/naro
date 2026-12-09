import assert from "node:assert/strict";
import {mkdir, readFile} from "node:fs/promises";
import {createServer} from "node:http";
import {fileURLToPath, pathToFileURL} from "node:url";
import path from "node:path";
const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public");
const screenshots = process.env.NARO_UI_SCREENSHOTS;
const dictionary = JSON.parse(await readFile(path.join(root,"i18n.json"),"utf8"));
if (screenshots) await mkdir(screenshots, {recursive:true});
const ids = {codex:"codex-native", claude:"claude-native", antigravity:"agy-native"};
const uuid = "949b40bc-2a83-4ac5-a625-36fa1f752ca2";
const sessions = Object.entries(ids).map(([provider,id]) => ({provider,id,title:provider === "codex" ? "改进会话加载体验" : provider === "claude" ? "整理文件变更" : "检查项目配置",cwd:"/workspace/naro",updated:1700000000}));
const work = {context:{used:12340,limit:200000,remaining:187660},plan:[{step:"Inspect files",status:"completed"},{step:"Implement fix",status:"inProgress"}],changes:[{path:"/workspace/naro/sample.txt",added:1,removed:1,diff:"@@ -1 +1 @@\n-before\n+after\n",truncated:false}]};
const calls = [];
let actionDelay = 40;
let names = new Map(), goal = {objective:"修复会话列表的加载问题",tokenBudget:5000,tokensUsed:120,status:"active"};
const csp = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self' blob:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
const server = createServer(async (req,res) => {
  const url = new URL(req.url,"http://localhost"), p = url.pathname;
  res.setHeader("Content-Security-Policy",csp);
  if (p.startsWith("/api/")) {
    let data = null;
    const provider = p.split("/")[3];
    if (p === "/api/access") data = {paired:true,online:true,name:"Naro UI acceptance"};
    else if (p === "/api/activity") data = {running:[],finished:[]};
    else if (p === "/api/fs/list") {
      const directory = url.searchParams.get("path") || "/private";
      data = {path:directory,parent:directory === "/private" ? "/" : "/private",home:"/private",truncated:false,
        entries:directory === "/workspace/naro" ? [{name:"extra-project",path:"/workspace/naro/extra-project",dir:true}] : []};
    }
    else if (p === "/api/fs/search") data = {items:[],truncated:false};
    else if (/^\/api\/sessions\/[^/]+$/.test(p)) data = {sessions:sessions.filter(s=>s.provider===provider).map(s=>({...s,title:names.get(s.id)||s.title}))};
    else if (p.endsWith("/actions")) {
      let text=""; for await (const part of req) text+=part;
      const action=JSON.parse(text), id=p.split("/")[4];calls.push({...action,id});
      if(action.action==="rename") { if(action.name==="fail"){res.statusCode=400;data={error:"无法保存名称，请重试。"};} else {names.set(id,action.name);data=null;} }
      else if(action.action==="goal_get") data={goal};
      else if(action.action==="goal_set") {goal={...goal,objective:action.objective,tokenBudget:action.token_budget};data={goal};}
      else if(action.action==="goal_clear") {goal=null;data={cleared:true};}
      else if(action.action==="checkpoint_preview") data={canRewind:true,filesChanged:["/workspace/naro/sample.txt"],insertions:1,deletions:1};
      else if(action.action==="checkpoint_rewind") data={canRewind:true};
      else if(action.action==="context") data={totalTokens:0,maxTokens:200000};
      else if(action.action==="extensions" || action.action==="mcp_status") data={mcp:{data:[{name:"Local tools",runtimeStatus:"connected",tools:{echo:{name:"echo"}}}]},hooks:{data:[{hooks:[]}]},plugins:{marketplaces:[]},apps:null,apps_error:"Apps 暂时无法连接"};
      else if(action.action==="fork")data={session_id:id};
      else data={};
      await new Promise(resolve=>setTimeout(resolve,actionDelay));
    } else if (p.endsWith("/occurrences")) data={data:[{turnId:"turn-test",snippet:"Changes ready"}]};
    else if (/^\/api\/sessions\/[^/]+\/[^/]+$/.test(p)) {
      const session=sessions.find(s=>s.id===p.split("/")[4]);
      data={session:{...session,title:names.get(session.id)||session.title},transcript:{messages:[{role:"user",text:"检查文件修改是否正确",turn_id:provider==="claude"?uuid:"turn-test"},{role:"assistant",text:"Changes ready",turn_id:"turn-test",work}],model:"test-model",revision:"1"},active:null};
    } else if (p.startsWith("/api/search/")) data={data:[{thread:{id:ids.codex,name:"改进会话加载体验",cwd:"/workspace/naro"},snippet:"Changes ready"}]};
    else if (p.startsWith("/api/models/")) data={models:[{id:"test-model",label:"Test model"}],default_model:"test-model"};
    else if(p==="/api/runs")data=[];
    res.setHeader("Content-Type","application/json");res.end(JSON.stringify(data));return;
  }
  try {
    const file=p==="/"||/^\/devices\/[a-f0-9]{32}\/$/.test(p)?"index.html":p.slice(1);if(file.includes(".."))throw Error();
    const bytes=await readFile(path.join(root,file));res.setHeader("Content-Type",({".html":"text/html",".js":"text/javascript",".json":"application/json",".css":"text/css",".webmanifest":"application/manifest+json",".png":"image/png"})[path.extname(file)]||"application/octet-stream");res.end(bytes);
  }catch{res.writeHead(404).end();}
});
await new Promise(resolve=>server.listen(0,"127.0.0.1",resolve));
const origin="http://127.0.0.1:"+server.address().port;
const browsers=[["chromium",chromium,{channel:"chrome"}]];
if(process.env.WEBKIT_EXECUTABLE)browsers.push(["webkit",webkit,{executablePath:process.env.WEBKIT_EXECUTABLE}]);
const devicesOnly = process.argv.includes("--devices-only");
const deviceWorkspacesOnly = process.argv.includes("--device-workspaces-only");
const swipeOnly = process.argv.includes("--swipe-only");
async function checkDeviceList(browser) {
  const accountId = "a".repeat(32), offlineId = "b".repeat(32), savedId = "c".repeat(32);
  const devicePath = id => `/devices/${id}/`;
  const page = await browser.newPage({serviceWorkers:"block", viewport:{width:1280,height:874}});
  try {
    await page.addInitScript(({accountPath, savedPath}) => {
      localStorage.setItem("narolink.devices", JSON.stringify({[accountPath]:"Old name", [savedPath]:"Saved computer"}));
    }, {accountPath:devicePath(accountId), savedPath:devicePath(savedId)});
    await page.route("**/api/access", route => route.fulfill({json:{remote:true,paired:true,online:true,name:"Current computer"}}));
    await page.route("**/api/account", route => route.fulfill({json:{provider:"github",devices:[
      {id:accountId,name:"Account computer",online:true},
      {id:offlineId,name:"Offline computer",online:false},
      {id:accountId,name:"Duplicate",online:false},
    ]}}));
    const busyMessage = "该电脑请求较多，请稍后重试";
    let workspaceReads = 0;
    await page.route("**" + devicePath(accountId) + "api/workspace", route => {
      workspaceReads++;
      if (workspaceReads === 1) return route.fulfill({status: 503, json: {error: busyMessage}});
      if (workspaceReads === 2) return route.fulfill({status: 503, json: {code: "relay_busy", error: busyMessage}});
      return route.fulfill({json: {projects: [{id: "target", name: "Target workspace", roots: ["/target"]}], conversations: []}});
    });
    await page.goto(origin);
    await page.locator("#switch-device").click();
    const rows = page.locator("#saved-devices .saved-device");
    assert.deepEqual(await rows.locator("small").allTextContents(), ["在线", "离线", "离线", "在线"]);
    assert.deepEqual(await rows.allTextContents(), ["Account computer在线", "Offline computer离线", "Saved computer离线", "Current computer在线"]);
    assert.equal(await rows.first().getAttribute("href"), devicePath(accountId));
    assert.equal(await rows.nth(1).isDisabled(), true);
    assert.equal(await rows.last().getAttribute("aria-current"), "page");
    await rows.first().click();
    await page.waitForURL(origin + devicePath(accountId));
    await page.locator(".project-title").getByText("Target workspace", {exact: true}).waitFor();
    assert.equal(workspaceReads, 3);
    assert.equal(await page.getByText(busyMessage, {exact: true}).count(), 0);
  } finally { await page.close(); }
}

async function checkSharedInvite(browser) {
  const deviceId = "c".repeat(32);
  const scope = `/devices/${deviceId}/`;
  const inviteId = "d".repeat(32);
  const secret = "s".repeat(43);
  const clientId = "shared-client";
  const page = await browser.newPage({serviceWorkers: "block", viewport: {width: 1280, height: 874}});
  let user = null;
  let approved = false;
  let renewals = 0;
  try {
    await page.route("**/api/account", route => user
      ? route.fulfill({json: {user_id: user, provider: "github", devices: [{id: "a".repeat(32), name: "My workstation", online: true}]}})
      : route.fulfill({status: 401, json: {code: "login_required"}}));
    await page.route("**/api/auth/providers", route => route.fulfill({json: {providers: [{id: "github", configured: true}]}}));
    await page.route("**/api/auth/login/github?*", route => {
      assert.equal(new URL(route.request().url()).searchParams.get("return_to"), scope);
      user = "recipient";
      return route.fulfill({status: 302, headers: {location: scope}});
    });
    await page.route(`**${scope}api/**`, async route => {
      const endpoint = new URL(route.request().url()).pathname.slice(scope.length);
      if (endpoint === "api/access") return route.fulfill({
        status: user ? 404 : 401,
        json: {code: user ? "device_not_found" : "login_required", protocol_version: 2},
      });
      if (endpoint === "api/pair/challenge") {
        const body = route.request().postDataJSON();
        assert.equal(body.invite_id, inviteId);
        assert.equal(body.invite_secret, secret);
        return route.fulfill({json: {device_id: deviceId, request_id: "request", challenge_nonce: "nonce"}});
      }
      if (endpoint === "api/pair/request") return route.fulfill({json: {request_id: "request", verification_code: "123-456"}});
      if (endpoint === "api/pair/complete") return route.fulfill({json: approved
        ? {status: "approved", owned: false, client_id: clientId, name: "Shared workstation"}
        : {status: "pending"}});
      if (endpoint === "api/auth/renew/challenge") {
        assert.equal(user, "recipient");
        assert.equal(route.request().postDataJSON().client_id, clientId);
        return route.fulfill({json: {challenge_id: "renew", challenge_nonce: "nonce"}});
      }
      if (endpoint === "api/auth/renew") {
        renewals++;
        return route.fulfill({json: {paired: true, owned: false, name: "Shared workstation"}});
      }
      return route.fulfill({response: await route.fetch({url: `${origin}/${endpoint}`})});
    });

    await page.goto(`${origin}${scope}#invite=v2.${inviteId}.${secret}`);
    await page.locator("#login-github").click();
    await page.locator("#pair-verify-code").getByText("123-456", {exact: true}).waitFor();
    approved = true;
    await page.locator("#workspace").waitFor();
    await page.locator("#switch-device").click();
    assert.deepEqual(await page.locator("#saved-devices h3").allTextContents(), ["我的电脑", "其他电脑"]);
    assert.equal(await page.locator("#saved-devices .saved-device").last().getAttribute("href"), scope);

    await page.reload();
    await page.locator("#workspace").waitFor();
    assert.equal(renewals, 1);

    user = "another-account";
    await page.reload();
    await page.locator("#invite-input").waitFor();
    assert.equal(await page.locator("#account-devices-list").getByText("Shared workstation").count(), 0);
    assert.equal(renewals, 1);
  } finally { await page.close(); }
}

async function checkDeviceWorkspaces(browser) {
  names.clear();
  const devices = ["a", "b"].map(letter => ({id: letter.repeat(32), name: "Computer " + letter.toUpperCase(), online: true}));
  const scopes = devices.map(device => "/devices/" + device.id + "/");
  const [first, second] = scopes;
  const page = await browser.newPage({serviceWorkers: "block", viewport: {width: 402, height: 874}});
  const tasks = new Map();
  const sent = [];
  let acceptFirst;
  const firstSubmission = new Promise(resolve => { acceptFirst = resolve; });
  try {
    await page.route("**/api/account", route => route.fulfill({json: {user_id: "owner", provider: "github", devices}}));
    await page.route("**/devices/**", async route => {
      const path = new URL(route.request().url()).pathname;
      const scope = scopes.find(prefix => path.startsWith(prefix));
      if (!scope) return route.abort();
      const api = "/" + path.slice(scope.length);
      const task = tasks.get(scope);
      if (api === "/api/access") return route.fulfill({json: {remote: true, paired: true, online: true, name: devices[scopes.indexOf(scope)].name}});
      if (api === "/api/activity") return route.fulfill({json: {running: task ? [task] : [], finished: []}});
      if (api === "/api/workspace") return route.fulfill({json: {
        projects: [{id: "native", name: "Naro", roots: ["/workspace/naro"]}],
        conversations: sessions.map(session => ({...session, project_id: "native", last_provider: session.provider})),
      }});
      if (api.startsWith("/api/conversations/")) {
        const session = sessions.find(item => item.id === api.split("/").at(-1));
        if (session) return route.fulfill({json: {
          conversation: {...session, project_id: "native", last_provider: session.provider},
          transcript: {messages: [], revision: "1"}, active: null,
        }});
      }
      if (api === "/api/runs" && route.request().method() === "POST") {
        const body = route.request().postDataJSON();
        sent.push([scope, body.prompt]);
        if (scope === first) await firstSubmission;
        const run = {id: "run-" + scope[9], provider: body.provider, session_id: body.session_id, title: body.prompt,
          prompt: body.prompt, status: "running", client_message_id: body.client_message_id, replies: [], follow_ups: [],
          images: [], started: Date.now() / 1000};
        tasks.set(scope, run);
        return route.fulfill({json: run});
      }
      if (api.includes("/events")) return route.fulfill({status: 204});
      if (task && api === "/api/runs/" + task.id) return route.fulfill({json: task});
      const upstream = await route.fetch({url: origin + api});
      return route.fulfill({response: upstream});
    });
    await page.goto(origin + first);
    const open = page.locator("#open-drawer");
    const tab = scope => page.locator('.device-tab[data-device="' + scope + '"]');
    await open.click();
    assert.equal(await page.locator("#filters").isVisible(), false);
    assert.equal(await page.locator("#switch-device").isVisible(), false);
    assert.equal(await tab(first).getAttribute("aria-pressed"), "true");
    const rows = page.locator(".project-sessions .session");
    for (const title of sessions.map(session => session.title)) await rows.filter({hasText: title}).waitFor();
    assert.ok(!(await rows.locator("small").allTextContents()).some(value => /Codex|Claude|Antigravity/.test(value)));
    if (screenshots) {
      await page.waitForFunction(() => document.querySelector("#rail").getBoundingClientRect().left === 0);
      await page.screenshot({path: path.join(screenshots, browser.browserType().name() + "-phone-device-switcher.png")});
    }
    await rows.filter({hasText: sessions[0].title}).click();
    await page.locator("#prompt").fill("Run on A");
    const smallPNG = await readFile(path.join(root, "icons/180.png"));
    await page.locator("#image-files").setInputFiles({name: "small.png", mimeType: "image/png", buffer: smallPNG});
    await page.evaluate(async () => {
      const canvas = document.createElement("canvas");
      canvas.width = 1400;
      canvas.height = 900;
      const context = canvas.getContext("2d");
      const image = context.createImageData(canvas.width, canvas.height);
      let seed = 132;
      for (let offset = 0; offset < image.data.length; offset++) {
        seed = Math.imul(seed, 1664525) + 1013904223 | 0;
        image.data[offset] = offset % 4 === 3 ? 255 : seed >>> 24;
      }
      const clipboard = new DataTransfer();
      for (const [name, alpha] of [["photo.png", 255], ["transparent.png", 165]]) {
        for (let offset = 3; offset < image.data.length; offset += 4) image.data[offset] = alpha;
        context.putImageData(image, 0, 0);
        const blob = await new Promise(resolve => canvas.toBlob(resolve, "image/png"));
        if (!blob || blob.size <= 1_000_000) throw new Error("Test image must exceed the upload limit");
        clipboard.items.add(new File([blob], name, {type: "image/png"}));
      }
      document.getElementById("prompt").dispatchEvent(new ClipboardEvent("paste", {clipboardData: clipboard, bubbles: true}));
    });
    await page.locator("#draft-files").getByText("transparent.png", {exact: true}).waitFor();
    const firstRequest = page.waitForRequest(req => req.method() === "POST" && req.url() === origin + first + "api/runs");
    await page.locator("#compose-action").click();
    const images = (await firstRequest).postDataJSON().images;
    assert.equal(images.length, 3);
    assert.equal(images[0].name, "small.png");
    assert.deepEqual(Buffer.from(images[0].data, "base64"), smallPNG);
    assert.equal(images[1].display_name, "photo.png");
    assert.equal(images[1].name, "image.jpg");
    assert.equal(images[2].display_name, "transparent.png");
    assert.equal(images[2].name, "image.png");
    const packedUploads = images.slice(1).map(image => Buffer.from(image.data, "base64"));
    assert.ok(packedUploads.every(buffer => buffer.length > 0 && buffer.length < 1_000_000));
    assert.deepEqual([...packedUploads[0].subarray(0, 3)], [255, 216, 255]);
    assert.deepEqual(packedUploads[1].subarray(0, 8), smallPNG.subarray(0, 8));
    await open.click();
    await tab(second).click();
    assert.equal(new URL(page.url()).pathname, first);
    acceptFirst();
    await page.waitForURL(url => url.pathname === second);
    await rows.filter({hasText: sessions[1].title}).click();
    await page.locator("#prompt").fill("Run on B");
    await page.locator("#compose-action").click();
    await page.waitForFunction(() => document.querySelector("#compose-action").classList.contains("compose-stop"));
    assert.equal(tasks.size, 2);
    await page.locator("#prompt").fill("Draft on B");
    await page.locator("#image-files").setInputFiles({
      name: "b-device.png", mimeType: "image/png", buffer: await readFile(path.join(root, "icons/180.png")),
    });
    await open.click();
    await tab(first).click();
    await page.waitForURL(url => url.pathname === first);
    await page.locator("#close-drawer").click();
    await page.waitForFunction(() => document.querySelector("#compose-action").classList.contains("compose-stop"));
    assert.equal(await page.locator("#prompt").inputValue(), "");
    assert.equal(await page.locator("#chat-title").textContent(), "Run on A");
    await open.click();
    await tab(second).click();
    await page.waitForURL(url => url.pathname === second);
    await page.locator("#close-drawer").click();
    assert.equal(await page.locator("#prompt").inputValue(), "Draft on B");
    await page.locator("#draft-files").getByText("b-device.png", {exact: true}).waitFor();
    assert.deepEqual(sent, [[first, "Run on A"], [second, "Run on B"]]);
  } finally { acceptFirst(); await page.close(); }
}
async function checkMobilePageSwipe(page) {
  const chat = page.locator("#chat-page");
  const rail = page.locator("#rail");
  const width = page.viewportSize().width;
  async function touch(target, type, x, y) {
    await target.evaluate((node, {type, x, y}) => {
      const event = new Event(type, {bubbles: true, cancelable: true});
      const point = {identifier: 1, clientX: x, clientY: y};
      Object.assign(event, {touches: type === "touchstart" || type === "touchmove" ? [point] : [], changedTouches: [point]});
      node.dispatchEvent(event);
    }, {type, x, y});
  }
  const content = page.locator("#conversation");
  const close = page.locator("#close-drawer");
  await page.locator("#prompt").fill("保留输入草稿");
  await touch(content, "touchstart", 50, 200);
  await touch(content, "touchmove", 170, 205);
  assert.equal((await chat.boundingBox()).x, 0);
  const partial = await rail.boundingBox();
  assert.equal(partial.x + partial.width, 120);
  await touch(content, "touchend", 170, 205);
  await page.waitForFunction(() => document.querySelector("#rail").getBoundingClientRect().left === 0);
  assert.equal((await rail.boundingBox()).width, width);
  assert.equal((await chat.boundingBox()).x, 0);
  assert.equal(await chat.evaluate(node => node.inert), true);
  assert.ok(await rail.evaluate(node => node.contains(document.elementFromPoint(innerWidth / 2, innerHeight / 2))));
  await touch(close, "touchstart", 280, 260);
  await touch(close, "touchmove", 260, 263);
  await touch(close, "touchcancel", 260, 263);
  await page.waitForFunction(() => document.querySelector("#rail").getBoundingClientRect().left === 0);
  await touch(close, "touchstart", 280, 260);
  await touch(close, "touchmove", 130, 263);
  assert.equal((await rail.boundingBox()).x, -150);
  assert.equal((await chat.boundingBox()).x, 0);
  await touch(close, "touchend", 130, 263);
  await settled(page);
  assert.equal((await chat.boundingBox()).x, 0);
  assert.equal(await rail.evaluate(node => node.inert), true);
  assert.equal(await page.locator("#prompt").inputValue(), "保留输入草稿");
  await touch(content, "touchstart", 50, 200);
  await touch(content, "touchmove", 55, 245);
  await touch(content, "touchend", 180, 250);
  assert.equal(await chat.evaluate(node => node.inert), false);
  for (const y of [100, 300]) {
    await touch(content, "touchstart", 50, 200);
    await touch(content, "touchmove", 75, 201);
    await touch(content, "touchmove", 125, y);
    assert.equal(await page.locator("#workspace").evaluate(node => node.classList.contains("is-paging")), false);
    await touch(content, "touchend", 125, y);
    assert.equal(await chat.evaluate(node => node.inert), false);
  }
  await touch(content, "touchstart", 50, 200);
  await touch(content, "touchmove", 75, 201);
  await touch(content, "touchend", 125, 300);
  assert.equal(await chat.evaluate(node => node.inert), false);
  await page.locator("#prompt").fill("");
}

async function settled(page) {
  await page.waitForFunction(() => !document.querySelector("#rail").classList.contains("open") && getComputedStyle(document.querySelector("#rail")).visibility === "hidden" || innerWidth > 740);
  await page.evaluate(async () => { await document.fonts.ready; await Promise.all(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished.catch(()=>{}))); });
}
const capture=async(page,name)=>{await settled(page);if(screenshots)await page.screenshot({path:path.join(screenshots,name+".png")});};
async function geometry(page) {
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),"document must not scroll sideways");
  const invalid=await page.locator("dialog[open]").evaluateAll(dialogs=>dialogs.flatMap(d=>{
    const r=d.getBoundingClientRect();const out=[];if(r.left<0||r.right>innerWidth+1||r.top<0||r.bottom>innerHeight+1)out.push("dialog offscreen");
    for(const n of d.querySelectorAll("input,textarea,select,footer button")){const q=n.getBoundingClientRect();if(q.width && (q.left<r.left||q.right>r.right+1))out.push(n.tagName+" clipped");}return out;
  }));assert.deepEqual(invalid,[]);
}
async function keyboardArea(page) {
  await page.evaluate(() => {
    const area=document.querySelector('.session-form-body');
    if (area) area.scrollTop=area.scrollHeight;
  });
  await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
  const footer=await page.locator('#session-form-footer').boundingBox();
  assert.ok(footer.y+footer.height<=480.5,'dialog actions remain reachable at reduced height');
}

try {
  for(const [engineName,engine,options] of browsers) {
    const browser=await engine.launch({headless:true,...options});
    try {
      if (deviceWorkspacesOnly) {
        await checkDeviceWorkspaces(browser);
        console.log(`${engineName}: device workspace navigation and bounded image uploads passed`);
        continue;
      }
      if (swipeOnly) {
        const page = await browser.newPage({viewport: {width: 402, height: 874}, serviceWorkers: "block"});
        await page.goto(origin);
        await page.locator("#workspace").waitFor({state: "visible"});
        await checkMobilePageSwipe(page);
        console.log(`${engineName}: mobile sidebar swipe passed`);
        continue;
      }
      await checkDeviceList(browser);
      await checkSharedInvite(browser);
      await checkDeviceWorkspaces(browser);
      console.log(`${engineName}: device deduplication, availability and navigation passed`);
      if (devicesOnly) continue;
      for(const width of [402,1280]) {
        names=new Map();goal={objective:"修复会话列表的加载问题",tokenBudget:5000,tokensUsed:120,status:"active"};
        const page=await browser.newPage({viewport:{width,height:874},serviceWorkers:"block",colorScheme:"light"});
        const errors=[];page.on("pageerror",e=>errors.push(e.message));
        await page.goto(origin);await page.locator("#workspace").waitFor({state:"visible"});
        assert.equal(await page.locator("#session-more").isVisible(),false,"new chat has no session manager");
        assert.ok((await page.locator("#chat-page > .topbar").boundingBox()).height<80,"header stays one compact row");
        await geometry(page);await capture(page,`${engineName}-${width}-new`);
        if (width < 740) await checkMobilePageSwipe(page);
        const composerHeight=(await page.locator(".composer-wrap").boundingBox()).height;
        assert.equal(await page.locator("#new-view").getByText("更多设置",{exact:true}).count(),0);
        await page.getByRole("button",{name:"Claude Code",exact:true}).click();
        assert.equal(await page.locator("#new-view").getByText("更多设置",{exact:true}).count(),0);
        if(width<740)await page.locator("#open-drawer").click();
        await page.locator(".project-sessions .session").filter({hasText:"改进会话加载体验"}).click();
        await page.locator("#messages").getByText("Changes ready",{exact:true}).waitFor();
        assert.equal((await page.locator(".composer-wrap").boundingBox()).height,composerHeight,"context does not add a composer row");
        const plan=page.locator(".turn-plan");
        assert.equal(await plan.locator("li").first().isVisible(),false,"plans are collapsed initially");
        await plan.locator("summary").click();await plan.getByText("已完成 · Inspect files",{exact:true}).waitFor();
        await plan.locator("summary").click();
        await capture(page,`${engineName}-${width}-chat`);
        await page.locator("#session-more").click();
        await page.locator("#session-menu-list").getByRole("button",{name:"本轮设置",exact:true}).click();
        await page.locator("#session-form-body").getByRole("button",{name:"选择电脑上的目录",exact:true}).click();
        const directoryPicker = page.locator(".remote-path-dialog");
        await directoryPicker.getByRole("button",{name:"浏览电脑文件夹",exact:true}).click();
        await directoryPicker.getByRole("button",{name:"extra-project"}).click();
        await directoryPicker.getByRole("button",{name:"添加当前目录",exact:true}).click();
        await directoryPicker.getByRole("button",{name:"完成",exact:true}).click();
        await page.locator("#session-form-body .setup-path-chip").getByText("/workspace/naro/extra-project",{exact:true}).waitFor();
        await page.locator("#session-form-footer").getByRole("button",{name:"保存",exact:true}).click();
        await page.locator("#session-more").click();await geometry(page);await capture(page,`${engineName}-${width}-menu`);
        await page.locator("#session-menu-list").getByRole("button",{name:"重命名",exact:true}).click();
        await geometry(page);assert.equal(await page.locator("#session-dialog").isVisible(),true);await capture(page,`${engineName}-${width}-rename`);
        const name=page.getByLabel("会话名称",{exact:true});assert.equal(await name.inputValue(),"改进会话加载体验");
        await name.fill("改进手机会话体验");await page.locator("#session-form-footer").getByRole("button",{name:"保存",exact:true}).click();
        await page.waitForFunction(()=>!document.querySelector("#session-dialog").open);assert.equal(await page.locator("#chat-title").textContent(),"改进手机会话体验");
        await page.locator("#session-more").click();await page.locator("#session-menu-list").getByRole("button",{name:"目标",exact:true}).click();
        await page.getByLabel("目标",{exact:true}).waitFor();await geometry(page);await capture(page,`${engineName}-${width}-goal`);
        assert.equal(await page.getByLabel("Token 预算",{exact:true}).inputValue(),"5000");await page.locator("#session-dialog-close").click();
        await page.locator("#session-more").click();
        await page.locator("#session-menu-list").getByRole("button",{name:"上下文用量",exact:true}).click();
        await capture(page,`${engineName}-${width}-context`);
        assert.deepEqual(await page.locator(".session-metric dd").allTextContents(),["12,340","200,000","187,660"]);
        await page.locator("#session-form-footer").getByRole("button",{name:"压缩上下文",exact:true}).click();
        assert.equal(await page.locator("#prompt").inputValue(),"/compact");
        if(width<740)await page.locator("#open-drawer").click();await page.locator(".project-sessions .session").filter({hasText:"整理文件变更"}).click();
        await page.locator("#messages").getByText("Changes ready",{exact:true}).waitFor();await page.locator("#session-more").click();await page.locator("#session-menu-list").getByRole("button",{name:"回退文件",exact:true}).click();
        await page.getByLabel("回退到",{exact:true}).selectOption(uuid);await page.locator("#session-form-footer").getByRole("button",{name:"预览文件回退",exact:true}).click();
        await page.locator(".session-rewind-preview li").getByText("/workspace/naro/sample.txt",{exact:true}).waitFor();await page.getByRole("button",{name:"确认文件回退",exact:true}).waitFor();await page.waitForFunction(()=>!document.querySelector("#session-dialog-close").disabled);await geometry(page);await capture(page,`${engineName}-${width}-rewind`);assert.ok(!(await page.locator("#session-dialog").innerText()).includes(uuid));
        await page.locator("#session-dialog-close").click();
        await page.locator("#session-more").click();
        await page.locator("#session-menu-list").getByRole("button",{name:"上下文用量",exact:true}).click();
        const refreshContext=page.getByRole("button",{name:"刷新上下文",exact:true});
        await refreshContext.click();await page.locator(".session-metric dd").getByText("0",{exact:true}).waitFor();
        assert.equal(await refreshContext.isEnabled(),true);
        await page.locator("#session-dialog-close").click();
        assert.equal(await page.locator("#session-more").evaluate(node=>node===document.activeElement),true);
        // The sidebar owns full-text search; results open the originating engine session.
        if(width<740)await page.locator("#open-drawer").click();
        if(width<740) {
          assert.equal(await page.locator("#session-search").isVisible(), false);
          await page.locator("#open-session-search").click();
          assert.ok(await page.locator("#session-search").evaluate(node => document.activeElement === node));
          await page.locator("#cancel-session-search").click();
          await page.locator("#open-session-search").click();
        }
        await page.locator("#session-search").fill("Changes");await page.locator("#search-native").click();
        await page.locator("#search-results .search-hit").first().waitFor();await page.locator("#search-results .search-hit").first().click();
        await page.locator("#messages").getByText("Changes ready",{exact:true}).waitFor();await settled(page);
        // Error is local to the focused rename form; cancel makes no mutation.
        await page.locator("#session-more").click();await page.locator("#session-menu-list").getByRole("button",{name:"重命名",exact:true}).click();
        await page.getByLabel("会话名称",{exact:true}).fill("fail");await page.locator("#session-form-footer").getByRole("button",{name:"保存",exact:true}).click();
        await page.locator("#session-error").waitFor({state:"visible"});assert.equal(await page.getByLabel("会话名称",{exact:true}).inputValue(),"fail");
        await page.locator("#session-dialog-close").click();assert.equal(await page.locator("#chat-title").textContent(),"改进手机会话体验");
        // Unsupported Antigravity management controls do not appear as dead buttons.
        if(width<740)await page.locator("#open-drawer").click();else await page.locator("#session-search").fill("");await page.locator(".project-sessions .session").filter({hasText:"检查项目配置"}).click();
        await page.locator("#messages").getByText("Changes ready",{exact:true}).waitFor();await page.locator("#session-more").click();
        assert.equal(await page.locator("#session-menu-list").getByRole("button",{name:"重命名",exact:true}).count(),0);
        await page.locator("#session-menu-list").getByRole("button",{name:"上下文用量",exact:true}).click();
        assert.equal(await page.locator("#session-form-footer").getByRole("button",{name:"压缩上下文",exact:true}).count(),0);
        await page.locator("#session-dialog-close").click();
        // A late mutation stays attached to its source session and cannot steal navigation.
        if(width<740)await page.locator("#open-drawer").click();await page.locator(".project-sessions .session").filter({hasText:"改进手机会话体验"}).click();
        await page.locator("#messages").getByText("Changes ready",{exact:true}).waitFor();await page.locator("#session-more").click();await page.locator("#session-menu-list").getByRole("button",{name:"重命名",exact:true}).click();
        actionDelay=700;const before=calls.length;await page.getByLabel("会话名称",{exact:true}).fill("迟到的重命名");await page.locator("#session-form-footer").getByRole("button",{name:"保存",exact:true}).click();
        await page.waitForFunction(()=>document.querySelector("#session-dialog-close").disabled);
        assert.equal(await page.locator("#session-form-footer .primary").isDisabled(),true);
        await page.locator("#quick-new").evaluate(node=>node.click());
        await page.waitForFunction(()=>!document.querySelector("#session-dialog").open);await new Promise(resolve=>setTimeout(resolve,800));actionDelay=40;
        assert.equal(await page.locator("#chat-title").textContent(),"Naro");assert.equal(calls.length,before+1);assert.equal(await page.locator("#session-more").isVisible(),false);
        // Reset only this deterministic fixture's name for the next viewport.
        names.set(ids.codex,"改进手机会话体验");
        assert.deepEqual(errors,[]);await page.close();
        console.log(`${engineName} ${width}px: new chat, menu, forms, turn settings, context and checkpoint preview passed`);
      }
      // Visual matrix: long translations, dark surfaces, narrow and keyboard-height bounds.
      for(const locale of ["en","ja"]) for(const theme of ["light","dark"]) {
        const width=locale==="en"?390:320;
        const page=await browser.newPage({viewport:{width,height:874},serviceWorkers:"block",colorScheme:theme});
        await page.addInitScript(({locale,theme})=>{localStorage.setItem("narolink.language",locale);localStorage.setItem("narolink.appearance",theme);},{locale,theme});
        await page.goto(origin);await page.locator("#workspace").waitFor({state:"visible"});await page.waitForFunction(code=>document.documentElement.lang===code,locale);
        const tr=key=>dictionary[key]?.[locale==="en"?0:1]||key;
        assert.equal(await page.locator("#session-more").isVisible(),false);await geometry(page);await capture(page,`${engineName}-${width}-${locale}-${theme}-new`);
        await page.locator("#open-drawer").click();await page.locator(".project-sessions .session").filter({hasText:"改进手机会话体验"}).click();
        await page.locator("#messages").getByText("Changes ready",{exact:true}).waitFor();await page.locator("#session-more").click();await geometry(page);await capture(page,`${engineName}-${width}-${locale}-${theme}-menu`);
        await page.locator("#session-menu-list").getByRole("button",{name:tr("上下文用量"),exact:true}).click();
        await geometry(page);await capture(page,`${engineName}-${width}-${locale}-${theme}-context`);
        await page.locator("#session-dialog-close").click();await page.locator("#session-more").click();
        await page.locator("#session-menu-list").getByRole("button",{name:tr("目标"),exact:true}).click();await page.getByLabel(tr("Token 预算"),{exact:true}).waitFor();
        await geometry(page);await capture(page,`${engineName}-${width}-${locale}-${theme}-goal`);
        await page.setViewportSize({width,height:480});await geometry(page);await keyboardArea(page);await capture(page,`${engineName}-${width}-${locale}-${theme}-reduced-height`);
        await page.close();
      }
    }finally{await browser.close();}
  }
  if (!devicesOnly && !deviceWorkspacesOnly && !swipeOnly) {
    assert.ok(calls.some(c=>c.action==="rename"));assert.ok(calls.some(c=>c.action==="checkpoint_preview"));
  }
}finally{await new Promise(resolve=>server.close(resolve));}
