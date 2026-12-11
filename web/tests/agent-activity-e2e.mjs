import assert from "node:assert/strict";
import {mkdir, readFile} from "node:fs/promises";
import {createServer} from "node:http";
import {pathToFileURL} from "node:url";
import path from "node:path";

const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const screenshots = process.env.NARO_UI_SCREENSHOTS;
if (screenshots) await mkdir(screenshots, {recursive: true});

const project = {id: "naro", name: "naro", root_path: "/workspace/naro"};
const session = {provider: "codex", id: "parent", project_id: project.id, title: "Naro 检查", cwd: project.root_path, updated: 1700000000};
const legacy = {...session, id: "legacy", title: "旧版智能体"};
const teamSession = {...session, id: "team", title: "已恢复智能体团队"};
const agents = [
  {id: "ios", name: "iOS", description: "核对手机界面。", status: "running"},
  {id: "web", name: "Web", description: "检查网页端。", status: "complete"},
  {id: "relay", name: "Relay", description: "分析中继连接。", status: "started"},
];
const transcript = (messages, revision) => ({messages, revision, model: "test-model"});
const longOutput = Array.from({length: 120}, (_, index) => `Line ${index + 1}`).join("\n\n");
const reply = {role: "assistant", turn_id: "turn", text: "先检查。随后汇总。", work: {
  agents,
  agent_activity: [{id: "spawn", action: "spawn", agent_ids: ["ios", "web", "relay"], text_offset: 4}],
}, rendered: {sections: [{offset: 0, rendered: {html: "<p>先检查。随后汇总。</p>"}}]}};
let detailRequests = 0;
let parentFinished = false;
const streams = new Set();
const quietStreams = new Set();
const run = {id: "test-run", conversation_id: session.id, session_id: session.id, provider: "codex", title: session.title, prompt: "实际进度", status: "running"};
const quietRun = {...run, id: "quiet-run", conversation_id: teamSession.id, session_id: teamSession.id, title: teamSession.title, prompt: "安装后重新核对"};
const quietReply = "正在核对安装结果。";
const thinkingStep = (id, start, end, status = "running") => ({id, kind: "reasoning", status,
  text_offset: [...quietReply].length,
  text: Array.from({length: end - start + 1}, (_, i) => `Thinking line ${start + i}`).join("\n\n"),
});
let quietSnapshot;
function updateThinking(...steps) {
  quietSnapshot = {...quietRun, replies: [{after: null, text: quietReply, work: {steps}}], follow_ups: []};
  for (const stream of quietStreams) stream.write(`event: snapshot\ndata: ${JSON.stringify(quietSnapshot)}\n\n`);
}
const followUp = {after: "next", text: "接着核对。", work: {
  steps: [{id: "earlier-thought", kind: "reasoning", text: longOutput, status: "complete", text_offset: 0},
    {id: "command", kind: "command", text: longOutput, status: "running", text_offset: 0}],
  agent_activity: [{id: "message", action: "message", agent_ids: ["ios"], text_offset: 0, step_index: 2}],
}};
const snapshot = {...run, turn_elapsed_ms: 24000, replies: [{...reply, after: null}, followUp],
  follow_ups: [{id: "next", prompt: "再检查一次", delivery: "sent", mode: "steer"}]};
const finishedFollowUp = {...followUp, work: {...followUp.work, steps: followUp.work.steps.map(step => ({...step, status: "complete"}))}};
const completed = {...snapshot, turn_elapsed_ms: 31000, replies: [{...reply, after: null, work: {...reply.work, agents: [
  {...agents[0], status: "complete"}, ...agents.slice(1),
]}}, finishedFollowUp]};
const finishedParent = {...completed, status: "complete", turn_elapsed_ms: 65000};
const recordedParent = transcript([
  {role: "user", text: snapshot.prompt}, completed.replies[0],
  {role: "user", text: snapshot.follow_ups[0].prompt}, {...finishedFollowUp, role: "assistant"},
], "4");

const server = createServer(async (req, res) => {
  const pathname = new URL(req.url, "http://localhost").pathname;
  if (pathname.startsWith("/api/")) {
    let body;
    if (pathname === "/api/access") body = {paired: true, online: true, name: "测试电脑"};
    else if (pathname === "/api/workspace") body = {projects: [project], conversations: [session, legacy, teamSession]};
    else if (pathname === "/api/activity") body = {running: parentFinished ? [quietRun] : [run, quietRun], finished: []};
    else if (pathname === "/api/runs/test-run/events" || pathname === "/api/runs/quiet-run/events") {
      const quiet = pathname.includes("quiet-run");
      res.writeHead(200, {"Content-Type": "text/event-stream", "Cache-Control": "no-cache"});
      res.write(`event: snapshot\ndata: ${JSON.stringify(quiet ? quietSnapshot : snapshot)}\n\n`);
      const receivers = quiet ? quietStreams : streams;
      receivers.add(res);
      req.on("close", () => receivers.delete(res));
      return;
    } else if (pathname === "/api/runs/test-run") body = parentFinished ? finishedParent : snapshot;
    else if (pathname === "/api/runs/quiet-run") body = quietSnapshot;
    else if (pathname === "/api/sessions/codex") body = {sessions: [session, legacy, teamSession]};
    else if (pathname === "/api/conversations/parent") body = {conversation: session, active: parentFinished ? null : run,
      transcript: parentFinished ? recordedParent : transcript([], "1")};
    else if (pathname === "/api/conversations/legacy") body = {conversation: legacy, active: null,
      transcript: transcript([
        {role: "assistant", turn_id: "legacy-first", text: "已检查手机端。", work: {agents: [agents[0]],
          steps: [{id: "reasoning", kind: "reasoning", text: longOutput, status: "complete"}]}},
        {role: "assistant", turn_id: "legacy-last", text: "已委派整理工作。", work: {agents: [{...agents[1], id: "legacy-web"}]}},
      ], "2")};
    else if (pathname === "/api/conversations/team") body = {conversation: teamSession, active: quietRun, transcript: {
      ...transcript([{role: "assistant", turn_id: "install", text: "两位智能体参与本轮安装。",
        work: {agents: [agents[0], agents[2]]}}], "3"),
      agents,
    }};
    else if (pathname === "/api/conversations/parent/agents/ios") {
      detailRequests++;
      body = {agent: agents[0], elapsed_seconds: 6, messages: [
        {id: "task", role: "user", text: "核对手机界面。"},
        {id: "reply", role: "assistant", text: detailRequests > 1 ? "已看到更新。" : "正在核对可见状态。"},
      ]};
    } else if (pathname === "/api/conversations/legacy/agents/legacy-web") {
      res.statusCode = 404;
      body = {error: "Not found"};
    } else if (pathname.startsWith("/api/sessions/")) body = {sessions: []};
    else if (pathname.startsWith("/api/models/")) body = {models: [{id: "test-model", label: "Test model"}], default_model: "test-model"};
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify(body ?? null));
    return;
  }
  try {
    const name = pathname === "/" ? "index.html" : pathname.slice(1);
    const contentType = {".html": "text/html", ".js": "text/javascript", ".json": "application/json", ".css": "text/css"};
    res.setHeader("Content-Type", contentType[path.extname(name)] || "application/octet-stream");
    res.end(await readFile(new URL(name, root)));
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;

async function capture(page, name) {
  if (screenshots) await page.screenshot({path: path.join(screenshots, `${name}.png`), animations: "disabled"});
}

async function checkLongWorkPanel(page, panel, name, {borderVisible = true} = {}) {
  const summary = panel.locator("summary");
  const {borderTopWidth, borderTopColor, backgroundColor} = await summary.evaluate(node => {
    const {borderTopWidth, borderTopColor, backgroundColor} = getComputedStyle(node);
    return {borderTopWidth, borderTopColor, backgroundColor};
  });
  const transparent = "rgba(0, 0, 0, 0)";
  assert.equal(parseFloat(borderTopWidth) > 0 && borderTopColor !== transparent, borderVisible, "work header outline visibility");
  if (!borderVisible) assert.equal(backgroundColor, transparent, "mobile running work header has no capsule fill");
  assert.equal(await panel.evaluate(node => node.open), false);
  await summary.click();
  const list = panel.locator(".turn-steps");
  await list.hover();
  const headerTop = await summary.evaluate(node => node.getBoundingClientRect().top);
  const height = await list.evaluate(node => node.clientHeight);
  const contentHeight = await list.evaluate(node => node.scrollHeight);
  const limit = await list.evaluate(node => parseFloat(getComputedStyle(node).maxHeight));
  assert.ok(height > 0 && height <= limit && contentHeight > height * 2);
  assert.equal(await panel.getByRole("button", {name: "回到底部"}).isVisible(), false);
  await page.mouse.wheel(0, contentHeight);
  await page.waitForFunction(() => {
    const list = document.querySelector(".turn-work[open] .turn-steps");
    return list && list.scrollHeight - list.scrollTop - list.clientHeight <= 1;
  });
  assert.equal(await summary.evaluate(node => node.getBoundingClientRect().top), headerTop);
  await capture(page, name);
  await summary.click();
  assert.equal(await list.isVisible(), false);
}

async function checkThinkingScroll(page, name) {
  const panel = page.locator("#live .turn-work");
  const summary = panel.locator("summary");
  const list = panel.locator(".turn-steps");
  const jump = panel.getByRole("button", {name: "回到底部"});
  async function expectBottom(line) {
    await list.getByText(`Thinking line ${line}`, {exact: true}).waitFor({state: "attached"});
    await page.waitForFunction(() => {
      const scroll = document.querySelector('#live .turn-work[open] .turn-steps');
      return scroll && scroll.scrollHeight - scroll.clientHeight - scroll.scrollTop <= 1;
    });
    await jump.waitFor({state: "hidden"});
  }
  await summary.getByText("正在思考", {exact: true}).waitFor();
  assert.equal(await list.isVisible(), false);
  await summary.click();
  await expectBottom(24);
  updateThinking(thinkingStep("thought", 1, 36));
  await expectBottom(36);

  await list.hover({position: {x: 30, y: 120}});
  await page.mouse.wheel(0, -165);
  await jump.waitFor();
  const reading = await list.evaluate(node => node.scrollTop);
  updateThinking(thinkingStep("thought", 1, 48));
  await list.getByText("Thinking line 48", {exact: true}).waitFor({state: "attached"});
  assert.equal(await list.evaluate(node => node.scrollTop), reading);
  await jump.scrollIntoViewIfNeeded();
  const outerOffset = await page.locator("#conversation").evaluate(node => node.scrollTop);
  await capture(page, name);
  await jump.click();
  await expectBottom(48);
  assert.equal(await page.locator("#conversation").evaluate(node => node.scrollTop), outerOffset);

  const completed = thinkingStep("thought", 1, 48, "complete");
  updateThinking(completed, thinkingStep("next", 49, 60));
  await expectBottom(60);
  await list.evaluate(node => { node.scrollTop -= 120; });
  await jump.waitFor();
  await summary.click();
  await jump.waitFor({state: "hidden"});
  await summary.click();
  await expectBottom(60);

  await list.evaluate(node => { node.scrollTop -= 120; });
  await jump.waitFor();
  await list.evaluate(node => { node.scrollTop = node.scrollHeight; });
  await expectBottom(60);
  updateThinking(completed, thinkingStep("next", 49, 72));
  await expectBottom(72);
  updateThinking(completed, thinkingStep("next", 49, 72, "complete"));
  await summary.getByText("思考", {exact: true}).waitFor();
  await list.evaluate(node => { node.scrollTop = 0; });
  assert.equal(await jump.isVisible(), false);
}

const browsers = [["chrome", chromium, {channel: "chrome"}]];
if (process.env.WEBKIT_EXECUTABLE) browsers.push(["webkit", webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}]);
try {
  for (const [name, engine, options] of browsers) {
    const browser = await engine.launch(options);
    try {
      for (const width of [390, 1280]) {
        detailRequests = 0;
        parentFinished = false;
        updateThinking(thinkingStep("thought", 1, 24));
        const page = await browser.newPage({viewport: {width, height: 844}, serviceWorkers: "block", reducedMotion: "reduce"});
        const errors = [];
        page.on("pageerror", error => errors.push(error.message));
        await page.goto(origin);
        await page.locator("#workspace").waitFor();
        if (width < 740) await page.locator("#open-drawer").click();
        await page.locator(".project-sessions .session").filter({hasText: session.title}).click();

        const activity = page.locator("#live .turn-agents");
        const spawn = activity.getByText("已创建 3 个智能体", {exact: true});
        const messageAgent = page.locator("#live").getByRole("button", {name: "已发送消息给 1 个智能体", exact: true});
        await spawn.waitFor();
        const timer = page.locator("#live").getByRole("timer");
        await timer.waitFor();
        const initialTime = await timer.textContent();
        assert.match(initialTime, /^已运行 \d+ 秒$/);
        assert.ok(Number(initialTime.match(/\d+/)[0]) >= 24, "opening a running turn resumes from the host's elapsed time");
        await page.waitForFunction(before => {
          const current = document.querySelector("#live [role=timer]")?.textContent;
          return current && current !== before;
        }, initialTime);
        assert.equal(await activity.count(), 1);
        assert.equal(await activity.first().evaluate(el => el.open), false);
        assert.deepEqual(await activity.first().evaluate(el => [el.previousElementSibling.textContent, el.nextElementSibling.textContent]),
          ["先检查。", "随后汇总。"], "agent activity follows the matching reply text only once");
        assert.ok(await messageAgent.evaluate(el => el.previousElementSibling.classList.contains("turn-work")),
          "same-offset collaboration and tools retain their execution order");
        const liveWork = page.locator("#live .turn-work");
        await liveWork.locator("summary").getByText("正在运行命令", {exact: true}).waitFor();
        await liveWork.locator("summary").getByText("2 项", {exact: true}).waitFor();
        await checkLongWorkPanel(page, liveWork, `${name}-${width}-long-work`, {borderVisible: width > 740});
        assert.equal(await page.locator("#agent-count").textContent(), "3 个智能体", "agents with the same id in follow-ups count once");
        const toggle = page.locator("#agent-toggle");
        const capsule = await toggle.evaluate(async button => {
          await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
          const surface = button.firstElementChild;
          const style = getComputedStyle(surface);
          const canvas = surface.querySelector("canvas");
          const painted = surface.hasAttribute("data-glass-ready") && canvas.width > 0 && canvas.height > 0 &&
            canvas.getContext("2d").getImageData(Math.floor(canvas.width / 2), Math.floor(canvas.height / 2), 1, 1).data[3] > 0;
          return {target: button.offsetHeight, visual: surface.offsetHeight, painted,
            blur: style.backdropFilter || style.webkitBackdropFilter,
            overlap: document.querySelector("#conversation").getBoundingClientRect().bottom - surface.getBoundingClientRect().top};
        });
        assert.ok(capsule.visual >= 27 && capsule.visual <= 31 && capsule.target >= 44);
        assert.ok(capsule.painted || /blur\(/.test(capsule.blur), "the upstream canvas or its CSS fallback is visible");
        assert.ok(capsule.overlap > capsule.visual * .75, "the glass samples the scrolling conversation under the capsule");
        await capture(page, `${name}-${width}-activity`);

        await toggle.click();
        const list = page.locator("#agent-popover");
        await list.waitFor();
        assert.deepEqual(await list.locator(".agent-task-status").allTextContents(), ["正在处理", "已完成", "已启动"]);
        assert.ok(await toggle.evaluate(el => {
          const style = getComputedStyle(el.firstElementChild);
          return style.color !== style.backgroundColor;
        }));
        await capture(page, `${name}-${width}-agents`);
        await page.keyboard.press("Escape");
        assert.equal(await list.isVisible(), false);
        await toggle.click();
        await list.getByRole("button", {name: /iOS/}).click();

        const dialog = page.locator("#agent-detail");
        await dialog.getByText("正在核对可见状态。", {exact: true}).waitFor();
        assert.equal(await dialog.getByText("核对手机界面。", {exact: true}).count(), 1);
        assert.match(await dialog.locator("#agent-detail-progress").textContent(), /正在处理.*已运行 6 秒/);
        assert.equal(await dialog.locator("#agent-detail-context").textContent(), "naro · 测试电脑");
        await page.waitForFunction(() => {
          const transform = getComputedStyle(document.querySelector("#agent-detail")).transform;
          return transform === "none" || new DOMMatrix(transform).isIdentity;
        });
        const bounds = await dialog.boundingBox();
        assert.ok(bounds.x >= 0 && bounds.x + bounds.width <= width + 1);
        if (width < 740) {
          assert.ok(Math.abs(bounds.y + bounds.height - 844) < 1, "mobile detail is a bottom sheet");
          assert.ok(Math.abs(bounds.width - width) < 1, "mobile detail spans the viewport");
        }
        await capture(page, `${name}-${width}-detail`);
        await dialog.getByText("已看到更新。", {exact: true}).waitFor();
        for (const stream of streams) stream.write(`event: snapshot\ndata: ${JSON.stringify(completed)}\n\n`);
        await dialog.locator("#agent-detail-progress").filter({hasText: "已完成"}).waitFor();
        await page.locator("#agent-detail-close").click();
        assert.equal(await list.isVisible(), false);
        await messageAgent.click();
        await dialog.getByRole("heading", {name: "iOS"}).waitFor();
        await page.locator("#agent-detail-close").click();
        await spawn.click();
        await activity.first().getByRole("button", {name: /iOS/}).click();
        await dialog.getByText("已看到更新。", {exact: true}).waitFor();
        await page.locator("#agent-detail-close").click();

        parentFinished = true;
        for (const stream of streams) stream.write(`event: snapshot\ndata: ${JSON.stringify(finishedParent)}\n\n`);
        await page.locator("#messages").getByText(followUp.text, {exact: true}).waitFor();
        await page.locator("#messages .turn-work summary").getByText("工作过程", {exact: true}).waitFor();
        await page.locator("#live").getByText("用时 1 分钟 5 秒", {exact: true}).waitFor();
        assert.equal(await timer.count(), 0, "history replacement preserves the final time without a live timer");

        if (width < 740) await page.locator("#open-drawer").click();
        await page.locator(".project-sessions .session").filter({hasText: legacy.title}).click();
        await page.locator("#messages").getByText("1 个智能体活动", {exact: true}).last().waitFor();
        const historyWork = page.locator("#messages .turn-work");
        await historyWork.locator("summary").getByText("思考", {exact: true}).waitFor();
        assert.equal(await historyWork.locator(".work-count").isVisible(), false);
        await checkLongWorkPanel(page, historyWork, `${name}-${width}-long-thinking`);
        await page.getByRole("button", {name: "2 个智能体", exact: true}).waitFor();
        await toggle.click();
        await list.getByRole("button", {name: /Web/}).click();
        await dialog.getByText("暂时无法读取智能体对话", {exact: true}).waitFor();
        await dialog.getByText("检查网页端。", {exact: true}).waitFor();
        await page.locator("#agent-detail-close").click();

        if (width < 740) await page.locator("#open-drawer").click();
        await page.locator(".project-sessions .session").filter({hasText: teamSession.title}).click();
        await page.locator("#live").getByText("正在核对安装结果。", {exact: true}).waitFor();
        assert.equal(await timer.count(), 0, "older hosts can omit timing data");
        await page.getByRole("button", {name: "3 个智能体", exact: true}).waitFor();
        await toggle.click();
        assert.deepEqual(await list.locator(".agent-task-name").allTextContents(), ["iOS", "Web", "Relay"],
          "the full roster remains available while a turn runs without any new agent activity");
        await page.keyboard.press("Escape");
        await checkThinkingScroll(page, `${name}-${width}-thinking-scroll`);
        assert.deepEqual(errors, []);
        await page.close();
        console.log(`${name} ${width}px: agent activity, detail, live refresh, full roster and thinking scroll passed`);
      }
    } finally {
      await browser.close();
    }
  }
} finally {
  for (const stream of [...streams, ...quietStreams]) stream.end();
  await new Promise(resolve => server.close(resolve));
}
