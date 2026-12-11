import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createServer} from "node:http";
import path from "node:path";
import {pathToFileURL} from "node:url";

const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const replySession = {provider: "codex", id: "reply-thread", title: "构建报告", cwd: "/workspace/report", updated: 1700000001};
const errorSession = {provider: "codex", id: "failed-thread", title: "发布记录", cwd: "/workspace/release", updated: 1700000000};
const approvalRun = {provider: "codex", id: "approval-run", session_id: null, title: "核对变更", cwd: replySession.cwd};
const detachedRun = {provider: "codex", id: "detached-run", session_id: null, title: "独立会话"};
const expiredReplyRun = {provider: "codex", id: "expired-success", session_id: null, title: "未保存的会话"};
const delayedRun = {provider: "codex", id: "delayed-end", session_id: replySession.id, title: replySession.title,
  prompt: "请核对最终结果", status: "running", replies: [{after: null, text: "正在核对结果"}], follow_ups: []};
const finalText = "核对完成，最终结果已保存。";
const previousTurn = [
  {role: "user", text: delayedRun.prompt, turn_id: "old-turn"},
  {role: "assistant", text: "上一轮保存的回复", turn_id: "old-turn"},
];
let delayedState, delayedHistory;
const command = "git status --short -- " + "Sources/a-long-directory-name/ ".repeat(12) + "last-fixture-argument";
const approval = {id: "approval-a", title: command, details: JSON.stringify({
  kind: "execute", name: "run_command", rawInput: {CommandLine: command, BypassSandbox: true, toolSummary: "Inspect the Git status"},
  title: command,
}, null, 2)};
const exactReply = "本次构建和自动检查均已完成。";
const runSnapshot = {id: "reply-run", session_id: replySession.id, provider: "codex", title: replySession.title,
  prompt: "请运行构建。", status: "complete", replies: [{after: null, text: exactReply}], follow_ups: []};
const snapshot = () => ({...approvalRun, status: "running", prompt: "确认报告", replies: [], follow_ups: [],
  approval: markers.get(approvalRun.id)?.pending_approval ? approval : null});
const sessions = [replySession, errorSession];
const attention = (run, session_id, flags) => ({provider: run.provider, run_id: run.id, title: run.title, session_id, ...flags});
let markers, reads, rejectApproval, historyReply, receiptGate, historyGate, rejectRead;

function reset() {
  delayedState = null;
  delayedHistory = "old";
  markers = new Map([
    [replySession.id, attention(runSnapshot, replySession.id, {unread_reply: runSnapshot.id})],
    [errorSession.id, attention({...errorSession, id: "old-run"}, errorSession.id,
      {unread_error: {run_id: "old-run", message: "上次发布失败，找不到发布目录。"}})],
    [approvalRun.id, attention(approvalRun, null, {pending_approval: {run_id: approvalRun.id, approval_id: approval.id}})],
    [detachedRun.id, attention(detachedRun, null, {unread_error: {run_id: detachedRun.id, message: "启动时找不到项目。"}})],
    [expiredReplyRun.id, attention(expiredReplyRun, null, {unread_reply: expiredReplyRun.id})],
  ]);
  reads = [];
  rejectApproval = true;
  historyReply = "上一次构建记录。";
  receiptGate = historyGate = undefined;
  rejectRead = false;
}

const server = createServer(async (req, res) => {
  const pathname = new URL(req.url, "http://localhost").pathname;
  if (pathname.startsWith("/api/")) {
    let data;
    if (pathname === "/api/access") data = {paired: true, online: true, name: "测试电脑"};
    else if (pathname === "/api/activity") data = {
      running: delayedState === "running" ? [approvalRun, delayedRun] : [approvalRun],
      finished: delayedState === "complete" ? [delayedRun] : [], attention: [...markers.values()]};
    else if (pathname === `/api/runs/${delayedRun.id}/events`) {
      // Keep the SSE connection open without delivering the terminal notification.
      res.writeHead(200, {"Content-Type": "text/event-stream", "Cache-Control": "no-cache"});
      res.write(`event: snapshot\ndata: ${JSON.stringify(delayedRun)}\n\n`);
      return;
    } else if (pathname === `/api/runs/${delayedRun.id}`) {
      if (delayedState === "expired") {
        res.statusCode = 404;
        data = {error: "任务已经结束或不存在"};
      } else if (delayedState === "complete") {
        data = {...delayedRun, status: "complete", replies: [{after: null, text: finalText}]};
      } else data = delayedRun;
    } else if (pathname === "/api/workspace") data = {conversations: sessions, projects: []};
    else if (sessions.some(session => pathname === "/api/conversations/" + session.id)) {
      if (pathname.endsWith(replySession.id)) await historyGate;
      if (pathname.endsWith(replySession.id) && delayedState) {
        if (delayedHistory === "error") {
          res.statusCode = 503;
          data = {error: "会话历史暂时不可用"};
        } else {
          const messages = delayedHistory === "final" ? [...previousTurn,
            {role: "user", text: delayedRun.prompt, turn_id: "new-turn"},
            {role: "assistant", text: finalText, turn_id: "new-turn"},
          ] : previousTurn;
          data = {conversation: replySession, active: delayedState === "running" ? delayedRun : null,
            transcript: {revision: delayedHistory, messages}};
        }
      } else data = {conversation: sessions.find(session => pathname.endsWith(session.id)), active: null,
        transcript: {revision: "old", messages: [{role: "assistant", text: `${historyReply}\n\n${"历史记录。\n\n".repeat(80)}`}]}};
    } else if (pathname === `/api/runs/${approvalRun.id}/events`) {
      res.writeHead(200, {"Content-Type": "text/event-stream", "Cache-Control": "no-cache"});
      res.write(`event: snapshot\ndata: ${JSON.stringify(snapshot())}\n\n`);
      return;
    } else if (pathname === `/api/runs/${approvalRun.id}/approval`) {
      if (rejectApproval) {
        rejectApproval = false;
        res.statusCode = 400;
        data = {error: "请再次确认。"};
      } else {
        markers.delete(approvalRun.id);
        data = {};
      }
    } else if (pathname === `/api/runs/${runSnapshot.id}`) data = runSnapshot;
    else if (pathname.endsWith("/attention") && req.method === "POST") {
      let body = "";
      for await (const chunk of req) body += chunk;
      const key = pathname.split("/").at(-2);
      const observed = JSON.parse(body);
      reads.push([key, observed]);
      await receiptGate;
      if (rejectRead) {
        rejectRead = false;
        res.writeHead(500, {"Content-Type": "application/json"}).end(JSON.stringify({error: "Could not acknowledge fixture"}));
        return;
      }
      const item = markers.get(key);
      if (item?.unread_reply && item.unread_reply === observed.unread_reply) delete item.unread_reply;
      if (item?.unread_error?.run_id && item.unread_error.run_id === observed.unread_error) delete item.unread_error;
      if (item && !item.unread_reply && !item.unread_error && !item.pending_approval) markers.delete(key);
      data = {};
    } else if (pathname.startsWith("/api/sessions/")) data = {sessions: []};
    else if (pathname.startsWith("/api/models/")) data = {models: [{id: "test-model", label: "Test model"}], default_model: "test-model"};
    else if (pathname.startsWith("/api/runs/")) {
      res.statusCode = 404;
      data = {error: "任务已经结束或不存在"};
    }
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify(data ?? null));
    return;
  }
  try {
    const name = pathname === "/" ? "index.html" : pathname.slice(1);
    const mime = {".html": "text/html", ".js": "text/javascript", ".json": "application/json", ".css": "text/css"};
    res.setHeader("Content-Type", mime[path.extname(name)] || "application/octet-stream");
    res.end(await readFile(new URL(name, root)));
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browsers = [["chrome", chromium, {channel: "chrome"}]];
if (process.env.WEBKIT_EXECUTABLE) browsers.push(["webkit", webkit, {executablePath: process.env.WEBKIT_EXECUTABLE}]);

try {
  for (const [name, engine, options] of browsers) {
    const browser = await engine.launch(options);
    try {
      for (const width of [390, 1280]) {
        reset();
        const page = await browser.newPage({viewport: {width, height: 844}, serviceWorkers: "block"});
        const errors = [];
        page.on("pageerror", error => errors.push(error.message));
        await page.goto(origin);
        await page.locator("#workspace").waitFor();
        const drawer = async () => {
          if (width < 740) await page.locator("#open-drawer").click();
        };
        const row = title => page.locator(".session").filter({hasText: title});
        const mark = kind => `[data-attention="${kind}"]`;
        await drawer();
        const replyRow = row(replySession.title);
        const approvalRow = row(approvalRun.title);
        const errorProject = page.locator(".project-heading").filter({hasText: "release"});
        await replyRow.locator(mark("unread_reply")).waitFor();
        await approvalRow.locator(mark("pending_approval")).waitFor();
        await errorProject.locator(mark("unread_error")).waitFor();
        assert.match(await approvalRow.getAttribute("aria-label"), /权限待确认/);
        assert.deepEqual(reads, [], "list visibility does not acknowledge any marker");

        await approvalRow.click();
        const card = page.locator(".approval");
        const approve = card.getByRole("button", {name: "允许一次"});
        await approve.waitFor();
        const summary = card.locator(".approval-summary");
        const details = page.getByRole("dialog", {name: "审批详情"});
        assert.equal(await card.locator("strong").textContent(), "运行命令");
        assert.match(await summary.textContent(), /^git status --short/);
        assert.doesNotMatch(await card.textContent(), /CommandLine|last-fixture-argument/);
        assert.ok((await card.boundingBox()).height < 155, "long command fits in a compact card");
        await summary.focus();
        await page.keyboard.press("Enter");
        await details.waitFor();
        assert.equal(await details.locator("pre").textContent(), approval.details);
        await page.keyboard.press("Escape");
        await details.waitFor({state: "hidden"});
        assert.equal(await summary.evaluate(button => document.activeElement === button), true);
        await summary.click();
        await details.getByRole("button", {name: "关闭"}).click();
        await details.waitFor({state: "hidden"});
        assert.equal(await approvalRow.locator(mark("pending_approval")).count(), 1, "opening an approval keeps its marker");
        await approve.click();
        await page.getByText("请再次确认。", {exact: true}).waitFor();
        assert.equal(await approvalRow.locator(mark("pending_approval")).count(), 1, "rejected decision keeps its marker");
        await approve.click();
        await approvalRow.locator(mark("pending_approval")).waitFor({state: "detached"});

        await drawer();
        let releaseHistory, releaseReceipt;
        historyGate = new Promise(resolve => { releaseHistory = resolve; });
        receiptGate = new Promise(resolve => { releaseReceipt = resolve; });
        rejectRead = true;
        const receiptPath = `/api/conversations/${replySession.id}/attention`;
        const retry = page.waitForResponse(response => response.url().endsWith(receiptPath) && response.ok());
        try {
          const posted = page.waitForRequest(request => request.url().endsWith(receiptPath));
          await replyRow.click();
          await posted;
          await replyRow.locator(mark("unread_reply")).waitFor({state: "detached"});
          assert.equal(markers.get(replySession.id).unread_reply, runSnapshot.id, "The local dot clears before acknowledgement");
          assert.equal(await page.locator("#live").getByText(exactReply, {exact: true}).count(), 0,
            "Opening acknowledges the reply even while history is loading");
          await page.waitForResponse(response => response.url().endsWith("/api/activity"));
          assert.equal(await replyRow.locator(mark("unread_reply")).count(), 0, "Polling with the old reply cannot restore the dot");
        } finally {
          releaseReceipt();
          releaseHistory();
        }
        await retry;
        await page.locator("#live").getByText(exactReply, {exact: true}).waitFor();
        await replyRow.locator(mark("unread_reply")).waitFor({state: "detached"});
        assert.deepEqual(reads, Array(2).fill([replySession.id, {unread_reply: runSnapshot.id}]));

        const history = page.locator("#conversation");
        await history.evaluate(node => node.scrollTop = 0);
        const agedReply = "aged-reply";
        historyReply = "保存在原生历史中的最新构建记录。";
        markers.set(replySession.id, attention({...runSnapshot, id: agedReply}, replySession.id, {unread_reply: agedReply}));
        await replyRow.locator(mark("unread_reply")).waitFor({state: "attached"});
        assert.equal(reads.length, 2, "a newer marker remains while the user reads earlier history");
        await history.evaluate(node => node.scrollTop = node.scrollHeight);
        await page.locator("#messages").getByText(historyReply, {exact: true}).waitFor();
        await replyRow.locator(mark("unread_reply")).waitFor({state: "detached"});
        assert.deepEqual(reads.at(-1), [replySession.id, {unread_reply: agedReply}]);

        await drawer();
        await errorProject.click();
        const errorRow = row(errorSession.title);
        await errorRow.locator(mark("unread_error")).waitFor();
        await errorRow.click();
        const message = page.locator("#live .attention-error");
        await message.getByText("上次发布失败，找不到发布目录。", {exact: true}).waitFor();
        await errorRow.locator(mark("unread_error")).waitFor({state: "detached"});
        assert.equal(await message.isVisible(), true, "error detail remains visible after acknowledgement");
        assert.deepEqual(reads.at(-1), [errorSession.id, {unread_error: "old-run"}]);

        await drawer();
        await row(detachedRun.title).click();
        await message.getByText("启动时找不到项目。", {exact: true}).waitFor();
        await row(detachedRun.title).waitFor({state: "detached"});
        assert.equal(await page.locator("#chat-title").textContent(), detachedRun.title);
        assert.deepEqual(reads.at(-1), [detachedRun.id, {unread_error: detachedRun.id}]);

        await drawer();
        await row(expiredReplyRun.title).click();
        await page.locator("#live").getByText("回复已完成，原会话未保存", {exact: true}).waitFor();
        await row(expiredReplyRun.title).waitFor({state: "detached"});
        assert.deepEqual(reads.at(-1), [expiredReplyRun.id, {unread_reply: expiredReplyRun.id}]);
        delayedState = "before";
        await drawer();
        await replyRow.click();
        await page.locator("#messages").getByText(previousTurn[1].text, {exact: true}).waitFor();
        delayedState = "running";
        const partial = page.locator("#live").getByText(delayedRun.replies[0].text, {exact: true});
        await partial.waitFor();
        // A retained run can return a terminal snapshot. An evicted run requires the transcript.
        markers.set(replySession.id, attention(delayedRun, replySession.id, {unread_reply: delayedRun.id}));
        delayedState = width < 740 ? "complete" : "expired";
        if (delayedState === "expired") {
          delayedHistory = "error";
          const historyResponse = () => page.waitForResponse(response =>
            new URL(response.url()).pathname === `/api/conversations/${replySession.id}`);
          await historyResponse();
          await page.locator("#compose-action.compose-stop").waitFor({state: "detached"});
          assert.equal(await partial.isVisible(), true);
          assert.equal(await page.locator("#live .activity-label:not([hidden])").count(), 0);
          delayedHistory = "old";
          await historyResponse();
          // Observe a full extra activity cycle while only the identically prompted previous turn is saved.
          await historyResponse();
          assert.equal(await partial.isVisible(), true);
          assert.equal(reads.some(([, observed]) => observed.unread_reply === delayedRun.id), false);
        }
        delayedHistory = "final";
        await page.locator("#conversation").getByText(finalText, {exact: true}).waitFor();
        await partial.waitFor({state: "detached"});
        await replyRow.locator(mark("unread_reply")).waitFor({state: "detached"});
        await page.locator("#compose-action.compose-stop").waitFor({state: "detached"});
        assert.equal(await page.locator("#conversation").getByText(finalText, {exact: true}).count(), 1);
        if (delayedState === "expired") assert.deepEqual(reads.at(-1), [replySession.id, {unread_reply: delayedRun.id}]);
        assert.equal(await page.locator("#composer-notice").isVisible(), false);
        assert.deepEqual(errors, []);
        await page.close();
        console.log(`${name} ${width}px: reply, expired error, approval indicators, and missed terminal events passed`);
      }
    } finally { await browser.close(); }
  }
} finally { server.close(); }
