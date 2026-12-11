import assert from "node:assert/strict";
import {createServer} from "node:http";
import {readFile} from "node:fs/promises";
import path from "node:path";
import {pathToFileURL} from "node:url";

const {chromium, webkit} = await import(process.env.PLAYWRIGHT_MODULE
  ? pathToFileURL(path.resolve(process.env.PLAYWRIGHT_MODULE)).href : "playwright");
const root = new URL("../public/", import.meta.url);
const csp = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'";
const team = {
  id: "team", name: "开发团队", description: "按任务协作",
  members: [{id: "manager", name: "Master", is_manager: true, provider: "claude", model: "claude-team",
    reasoning_effort: "high", permission_mode: "acceptEdits"}],
};
const project = {id: "project", name: "Fixture project", roots: ["/workspace"]};
const conversation = (id, title, provider = "claude", archived = false) => ({
  id, title, last_provider: provider, project_id: project.id, cwd: project.roots[0], archived,
});
const master = conversation("master", "Master session");
const worker = conversation("member", "Hidden member");
const otherEngine = conversation("member", "Other engine with same ID", "codex");
const solo = conversation("solo", "Solo session", "codex");
const archived = conversation("archived", "Archived session", "codex", true);
const started = conversation("new-team-session", "Start with a preset");
const task = {task_id: "task-1", title: "实现任务", status: "working", spec: "任务说明", deps_titles: ["需求澄清"]};
const historical = {task_id: "task-0", title: "历史交付", status: "completed", result_summary: "历史交付摘要", files_modified: ["web/public/app.js"]};
const memberInstructions = (assigned, prefix, newline = "\n") => [
  {label: "Master 派发任务", task: assigned, body: `${prefix}任务说明\n\n保留正文段落。`, header: [
    "[Naro Dispatched Worker]", "You are a dispatched worker agent inside Naro.",
    `- Task: ${assigned.title} (\`${assigned.task_id}\`)`, "- Dispatch ID: `disp_private`", "- Workspace: shared project directory",
    "", "## Worker Protocol", "Internal worker protocol", "", "## After Calling `naro_worker_done`", "Internal follow-up",
    "", "=== 角色设定 ===", "Internal role description", "", "=== TASK ===",
  ]},
  {label: "Master 打回返工", body: `${prefix}请补齐失败场景。`, header: ["[Master 返工要求]"],
    footer: "请按上述要求修改，完成后重新调用 naro_worker_done 汇报。"},
  {label: "Master 追加指令", body: `${prefix}请附上测试结果。`, header: ["[Coordinator Message]"],
    footer: "When finished, report via `naro_worker_done`."},
  {label: "Master 回复提问", body: `${prefix}需要覆盖窄屏。`, header: ["[Coordinator Answer to your question]"],
    footer: "Continue your task and report via `naro_worker_done` when finished."},
].map(({header, footer, ...entry}) => ({...entry,
  text: [...header, entry.body, ...(footer ? ["", footer] : [])].join("\n").replaceAll("\n", newline),
}));
const historicalInstructions = memberInstructions(historical, "历史", "\r\n");
const liveInstructions = memberInstructions(task, "实时");
const directMessage = "请先查看设计稿。";
let memberRun = {id: "member-run", provider: "claude", title: "Hidden running member", prompt: liveInstructions[0].text, status: "running",
  replies: [{after: null, text: "成员实时回复"}],
  follow_ups: liveInstructions.slice(1).map(({text}, index) => ({id: `master-instruction-${index}`, prompt: text, delivery: "sent"}))};
const historyWake = [
  "[Naro Orchestration Wake — Incoming Worker Updates]", "",
  "### [WORKER DONE] Completed: 修复布局 (`dispatch:dispatch`)",
  "- 成员: 前端开发 (`mem_12345678`)", "- 改动文件: web/layout.js, web/layout.css",
  "- Worktree 分支: `fixture/wake`", "", "已验证布局。", "",
  "Files modified: web/layout.js, web/layout.css", "Worktree branch: `fixture/wake`",
  "### [WORKER DONE] Failed: 补充截图 (`dispatch:unknown`)", "浏览器未启动。", "",
  "### [WORKER QUESTION (reply with naro_reply)] Question from 复核布局 (`dispatch:dispatch`)",
  "- message_id: `msg_private`", "需要覆盖平板吗？", "",
  "### [WORKER ESCALATION] Blocked (复核接口): 权限不足 (`dispatch:dispatch`)", "权限不足。", "",
  "### [PLAN REJECTED (revise and re-propose with naro_team_propose_plan)] 方案被用户驳回 (`user`)", "请缩小范围。", "",
  "### [USER INTERVENTION (user steered a member sub-session directly)] 用户插话更新：复核交互 (`user`)",
  "成员「设计」（member_id: `mem_123`，dispatch_id: `disp_123`）已回复。", "",
  "### [WATCHDOG ALERT (member silent — inspect with naro_member_inspect)] 静默巡检提醒：检查平板 (`user`)",
  "成员「设计」（member_id: `mem_123`，dispatch_id: `disp_123`）刚刚超时。",
  "请调用 `naro_member_inspect` 查看该成员的会话。", "",
  "### Unblocked Ready DAG Tasks", "- `task_private`: 联调布局", "",
  "Still running (1): 实现任务 [running]",
  "Handle any questions/unblocked tasks above, then end your turn; Naro will wake you when remaining workers finish.",
].join("\n");
const liveWake = [
  "[Naro Orchestration Wake — Incoming Worker Updates]", "",
  "### [WORKER DONE] Completed: 实时交付 (`dispatch:dispatch`)", "可以开始复核。", "Files modified: web/live.js", "",
  "All dispatched workers have now settled. Synthesize outcomes, evidence, modified files, and any blockers concisely for the user.",
].join("\n");
let masterWakeRun;
const waiting = {task_id: "task-2", title: "等待任务", status: "waiting_deps"};
const extra = {task_id: "task-3", title: "附加任务", status: "reworking"};
const role = {member_id: "worker", name: "开发", provider: "claude", model: "claude-team", dispatch_id: "dispatch",
  status: "working", tasks: [task, historical, waiting, extra], worktree_branch: "fixture/team", rework_count: 1};
const secondRole = {member_id: "review", name: "审阅", provider: "codex", status: "reworking", tasks: []};
const plan = {id: "plan", status: "pending", summary: "测试方案", items: [
  {task_key: "requirements", title: "需求澄清"},
  {task_key: "implementation", title: "实现任务", deps: ["requirements"]},
]};

function snapshot(revision, {workerStatus = "working", stage = "active", approval = plan, needsAttention = false,
  workerTasks = role.tasks} = {}) {
  return {
    run: {id: "orch", coordinator_provider: "claude", coordinator_conversation_id: master.id, team_id: team.id,
      revision, cwd: project.roots[0]},
    team, pending_plan: approval,
    dispatches: [{id: "dispatch", provider: "claude", worker_session_id: worker.id, worker_run_id: memberRun.id,
      task_id: task.task_id, member_name: role.name, status: workerStatus === "working" ? "running" : workerStatus}],
    live_org: {team_name: team.name, stage, manager: {provider: "claude", status: "coordinating"},
      roles: [{...role, tasks: workerTasks, status: workerStatus, needs_attention: needsAttention},
        {...secondRole, status: stage === "completed" ? "completed" : secondRole.status}]},
  };
}

let listed = [master, worker, otherEngine, solo, archived];
let current = snapshot(2);
let accessStatus = 200, paired = true, remoteFileAccess = true, startedRun, worktreeRemoved = false;
let orchestrationReads = 0;
const requests = {bind: [], runs: [], actions: [], permissions: [], messages: []};
let bindRecords = [];
let actionGate;
const server = createServer(async (req, res) => {
  const route = new URL(req.url, "http://localhost").pathname;
  if (route.startsWith("/api/")) {
    const send = (data, status = 200) => res.writeHead(status, {
      "Content-Type": "application/json", "Cache-Control": "no-store",
    }).end(JSON.stringify(data));
    if (route === "/api/access") return send({paired, online: true, name: "Naro fixture"});
    if (route === "/api/workspace") return send({projects: [project], conversations: listed, available_engines: ["codex", "claude"]});
    if (route === "/api/activity") return send({remote_file_access: remoteFileAccess, running: memberRun.status === "running" ? [memberRun] : [],
      finished: memberRun.status === "running" ? [] : [memberRun],
      attention: [
        {provider: "claude", run_id: memberRun.id, title: "Hidden member attention", pending_approval: true},
        {provider: "codex", run_id: "other-engine-run", title: "Other engine attention", pending_approval: true},
      ]});
    if (route === "/api/orchestration/runs" || route === "/api/orchestration/teams") {
      orchestrationReads++;
      if (accessStatus !== 200) return send({error: "Team endpoint unavailable"}, accessStatus);
      return send(route.endsWith("/runs") ? [current] : {teams: [team], bindings: bindRecords});
    }
    if (route.startsWith("/api/models/")) {
      const engine = route.split("/").at(-1);
      const options = engine === "claude" ? ["claude-team", "claude-alternate"] : ["codex-model"];
      return send({default_model: options[0], models: options.map(id => ({
        id, label: id, default_reasoning_effort: "medium", reasoning_efforts: [{id: "medium", label: "中"}, {id: "high", label: "高"}],
      })), permission_modes: [{id: "default", label: "默认"}, {id: "acceptEdits", label: "自动接受编辑"}]});
    }
    if (route === "/api/conversations/search") return send({hits: [worker, otherEngine].map(conversation => ({conversation, snippet: "team query"}))});
    if (req.method === "POST") {
      let raw = "";
      for await (const part of req) raw += part;
      const body = raw ? JSON.parse(raw) : null;
      if (route === "/api/orchestration/actions") {
        requests.actions.push(body);
        if (body.action.endsWith("_plan")) {
          if (actionGate) await actionGate.promise;
          if (requests.actions.length === 1) return send({error: "网络错误"}, 500);
          current = {...current, run: {...current.run, revision: current.run.revision + 1}, pending_plan: null};
        }
        if (body.action === "worktree_diff") return send({files: ["web/file.js"], added: 1, removed: 0, diff: "+fixture line"});
        if (body.action === "approve") memberRun = {...memberRun, approval: null};
        if (body.action === "answer_question") memberRun = {...memberRun, question: null};
        if (body.action === "cleanup_worktree") {
          worktreeRemoved = true;
          current = {...current, run: {...current.run, revision: current.run.revision + 1},
            dispatches: current.dispatches.map(dispatch => ({...dispatch, worktree_path: null, worktree_branch: null}))};
        }
        return send({ok: true});
      }
      if (route === "/api/runs/member-run/messages") {
        requests.messages.push(body);
        return send({id: "member-message", delivery: "pending"});
      }
      if (route === "/api/orchestration/teams/bind") {
        requests.bind.push(body);
        bindRecords.push({...body});
        return send({binding: body});
      }
      if (route.startsWith("/api/permissions/")) {
        requests.permissions.push(body);
        return send(body.permission_mode);
      }
      if (route === "/api/runs") {
        requests.runs.push(body);
        listed = [...listed, started];
        startedRun = {id: "started-run", conversation_id: started.id, provider: started.last_provider,
          status: "running", title: started.title, prompt: body.prompt, replies: [], client_message_id: body.client_message_id};
        return send(startedRun);
      }
    }
    if (route.startsWith("/api/permissions/")) return send("default");
    if (route === "/api/runs/started-run") return send(startedRun);
    if (route === "/api/runs/member-run") return send(memberRun);
    if (route === "/api/runs/master-wake-run") return send(masterWakeRun);
    if (route.startsWith("/api/runs/") && route.endsWith("/events")) {
      const run = route.includes("started-run") ? startedRun : route.includes("master-wake-run") ? masterWakeRun : memberRun;
      return res.writeHead(200, {"Content-Type": "text/event-stream"})
        .end(`event: snapshot\ndata: ${JSON.stringify(run)}\n\n`);
    }
    const selected = listed.find(item => route === `/api/conversations/${item.id}`);
    if (selected) return send({conversation: selected,
      active: selected === master ? masterWakeRun : selected === worker && memberRun.status === "running" ? memberRun : null, transcript: {
      revision: "1", messages: selected === worker ? [
        {role: "user", text: "请复查历史交付 (\`task-0\`)。"},
        ...historicalInstructions.map(({text}) => ({role: "user", text})),
        {role: "assistant", text: "历史交付已完成"},
        {role: "user", text: directMessage},
        ...Array.from({length: 16}, (_, index) => ({role: "assistant", text: "后续消息 " + index})),
      ] : [{role: "assistant", text: "现有聊天记录"}, ...(selected === master ? [{role: "user", text: historyWake}] : [])],
    }});
    return send({});
  }
  try {
    const file = route === "/" ? "index.html" : route.slice(1);
    const mime = {".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".png": "image/png"};
    const content = await readFile(new URL(file, root));
    res.writeHead(200, {"Content-Type": mime[path.extname(file)] ?? "application/octet-stream", "Content-Security-Policy": csp});
    res.end(content);
  } catch {
    res.writeHead(404).end();
  }
});

await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
let browser;
try {
  browser = process.env.SMART_TEAM_BROWSER === "webkit" ? await webkit.launch({executablePath: process.env.WEBKIT_EXECUTABLE})
    : await chromium.launch(process.env.CHROMIUM_EXECUTABLE
      ? {executablePath: process.env.CHROMIUM_EXECUTABLE} : {channel: "chrome"});
  const page = await browser.newPage({viewport: {width: 1440, height: 900}, serviceWorkers: "block"});
  page.setDefaultTimeout(9000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.stack || error.message));
  await page.goto(origin);
  const chip = page.locator(".team-chip");
  const row = title => page.locator("#session-list .session").filter({has: page.getByText(title, {exact: true})});
  const roleCards = page.locator(".team-role-column > .team-role");
  const org = page.locator("#team-view-switch").getByRole("button", {name: /^团队架构/});
  const masterTab = page.locator("#team-view-switch").getByRole("button", {name: /^Master/});
  const dialog = page.locator(".team-detail");
  const feature = name => dialog.getByRole("button", {name, exact: true});

  await chip.waitFor();
  assert.equal(await org.isVisible(), false);
  assert.equal(await row(worker.title).count(), 0);
  assert.equal(await row(otherEngine.title).count(), 1, "A shared ID across providers does not suppress the other engine");
  assert.equal(await page.getByText(memberRun.title, {exact: true}).count(), 0);
  assert.equal(await page.getByText("Hidden member attention", {exact: true}).count(), 0);
  await page.getByText("Other engine attention", {exact: true}).waitFor();
  const masterRow = row(master.title);
  await masterRow.locator(".team-sidebar-badge").getByText(team.name).waitFor();
  assert.match(await masterRow.getAttribute("aria-label"), /正在运行.*待处理/);
  const projectHeader = page.locator(".project-heading").filter({hasText: project.name});
  await projectHeader.click();
  assert.equal(await projectHeader.getAttribute("aria-expanded"), "false");
  await projectHeader.locator(".team-sidebar-badge").getByText(team.name).waitFor();
  assert.match(await projectHeader.getAttribute("aria-label"), /正在运行.*待处理/);
  await projectHeader.click();

  await page.locator("#session-search").fill("Hidden member");
  assert.equal(await row(worker.title).count(), 0);
  await page.locator("#search-native").click();
  await page.locator("#search-results").getByText(otherEngine.title).waitFor();
  assert.equal(await page.locator("#search-results").getByText(worker.title, {exact: true}).count(), 0);
  await page.locator("#session-search").fill("");

  await masterRow.click();
  const historyReport = page.locator("#messages .team-wake-card");
  await historyReport.getByText("成员汇报 → Master", {exact: true}).waitFor();
  assert.equal(await historyReport.getAttribute("open"), null);
  assert.equal(await historyReport.getByText("已验证布局。", {exact: true}).isVisible(), false);
  await historyReport.getByText("前端开发 · 修复布局", {exact: true}).first().waitFor();
  await historyReport.getByText("已解锁：联调布局", {exact: true}).waitFor();
  await historyReport.locator("summary").click();
  await historyReport.getByText("已验证布局。", {exact: true}).waitFor();
  await historyReport.getByText("Worktree 分支：fixture/wake", {exact: true}).waitFor();
  assert.deepEqual(await historyReport.locator(".team-wake-files code").allTextContents(), ["web/layout.js", "web/layout.css"]);
  assert.deepEqual(await historyReport.locator(".team-wake-heading .team-status").allTextContents(),
    ["已完成", "执行失败", "成员提问", "异常上报", "方案驳回", "用户插话", "超时提醒"]);
  await historyReport.getByText("开发 · 复核布局", {exact: true}).waitFor();
  assert.doesNotMatch(await historyReport.textContent(), /\[WORKER|Incoming Worker Updates|Unblocked Ready DAG|Files modified:|message_id|dispatch_id|task_private|naro_|Still running|Handle any questions/);
  assert.equal(await page.locator("#messages .message.user .message-bubble").count(), 0);
  await historyReport.locator("summary").click();
  const approval = page.locator(".team-plan");
  await approval.getByText("测试方案").waitFor();
  await approval.getByText("依赖 需求澄清", {exact: true}).waitFor();
  assert.equal(await masterTab.locator(".team-attention-dot").count(), 1);
  await org.getByText("2 执行中", {exact: true}).waitFor();
  const input = approval.locator("textarea");
  await input.fill("请完善测试");
  await input.evaluate(element => element.setSelectionRange(1, 3));
  actionGate = Promise.withResolvers();
  const reject = approval.getByRole("button", {name: "驳回", exact: true});
  try {
    await reject.click();
    assert.equal(await reject.isDisabled(), true);
    assert.equal(await approval.getByRole("button", {name: "通过", exact: true}).isDisabled(), true);
    await page.waitForFunction(() => document.querySelector(".team-plan textarea")?.readOnly);
  } finally {
    actionGate.resolve();
    actionGate = null;
  }
  await approval.getByText("网络错误").waitFor();
  assert.equal(await input.inputValue(), "请完善测试");
  assert.deepEqual(await input.evaluate(element => [element === document.activeElement, element.selectionStart, element.selectionEnd]), [true, 1, 3]);

  await org.click();
  assert.equal(await page.locator("#conversation").isVisible(), false);
  assert.equal(await approval.isVisible(), false);
  assert.equal(await roleCards.count(), 2);
  assert.deepEqual(await roleCards.locator("img").evaluateAll(nodes => nodes.map(node => node.dataset.provider)), ["claude", "codex"]);
  assert.equal(await page.locator(".team-roles").evaluate(roles => {
    const chart = roles.parentElement;
    const originalWidth = chart.style.width;
    chart.style.width = "720px";
    const clones = Array.from({length: 3}, () => roles.firstElementChild.cloneNode(true));
    roles.append(...clones);
    const boxes = [...roles.children].map(child => child.getBoundingClientRect());
    const centered = Math.abs((boxes[3].left + boxes[4].right) / 2 - (boxes[0].left + boxes[2].right) / 2) < 2;
    const wraps = boxes[0].top === boxes[2].top && boxes[3].top > boxes[2].bottom && boxes[3].top === boxes[4].top;
    clones.forEach(clone => clone.remove());
    chart.style.width = originalWidth;
    return centered && wraps;
  }), true, "Five roles wrap into centered rows of three and two");
  await roleCards.first().getByText("fixture/team").waitFor();
  await roleCards.first().getByText("返工 1 次").waitFor();
  assert.equal(await page.locator(".team-role-link").count(), 2);
  assert.equal(await page.locator(".team-task-link").count(), 3);
  assert.equal(await page.locator(".team-role-link").first().evaluate(path => {
    const master = document.querySelector(".team-master").getBoundingClientRect();
    const chart = document.querySelector(".team-org").getBoundingClientRect();
    const point = path.getPointAtLength(0);
    return Math.abs(point.x - (master.left + master.width / 2 - chart.left)) < 10
      && Math.abs(point.y - (master.bottom - chart.top)) < 1;
  }), true, "Wide mode leaves near the bottom center of Master");
  await page.locator('.team-role-pulse.working[visibility="visible"]').waitFor({state: "attached"});
  await page.locator('.team-pulse.reworking[visibility="visible"]').waitFor({state: "attached"});
  const workingTask = page.locator('.team-task-pulse.working[visibility="visible"]');
  await workingTask.waitFor({state: "attached"});
  assert.equal(await page.locator('.team-task-pulse.returning[visibility="visible"]').count(), 0,
    "Previously completed tasks do not replay a return pulse");
  assert.equal(await page.locator(".team-task").count(), 3);
  await page.getByRole("button", {name: "查看更多 (+1)", exact: true}).click();
  assert.equal(await page.locator(".team-task").count(), 4);
  assert.equal(await page.locator(".team-task-link").count(), 4);
  await page.locator('.team-task-pulse.reworking[visibility="visible"]').waitFor({state: "attached"});
  const verticalLayout = page.getByRole("button", {name: "纵向布局"});
  await verticalLayout.click();
  assert.equal(await page.evaluate(() => localStorage.getItem("narolink.team-chart-layout")), "vertical");
  await page.waitForFunction(() => {
    const role = document.querySelector(".team-role-column > .team-role").getBoundingClientRect();
    const tasks = document.querySelector(".team-tasks").getBoundingClientRect();
    const next = document.querySelectorAll(".team-role-column")[1].getBoundingClientRect();
    return tasks.left > role.right && next.top >= tasks.bottom;
  });
  assert.equal(await page.locator(".team-links path").evaluateAll(paths => paths.every(path => /^M [^C]+ C /.test(path.getAttribute("d")))), true);
  await page.waitForFunction(() => {
    const path = document.querySelector(".team-task-link");
    const chart = document.querySelector(".team-org").getBoundingClientRect();
    const role = document.querySelector(".team-role-column > .team-role").getBoundingClientRect();
    return Math.abs(path.getPointAtLength(0).x - (role.right - chart.left)) < 1;
  });
  await page.getByRole("button", {name: "横向布局"}).click();
  assert.equal(await page.evaluate(() => localStorage.getItem("narolink.team-chart-layout")), "horizontal");
  await page.getByRole("button", {name: "收起", exact: true}).click();
  assert.equal(await page.locator(".team-task").count(), 3);

  await page.getByRole("button", {name: /等待任务/}).click();
  assert.equal(await feature("在会话中定位此任务").isDisabled(), true);
  await feature("关闭").click();
  await page.getByRole("button", {name: /实现任务/}).click();
  await dialog.getByText("需求澄清", {exact: true}).waitFor();
  await dialog.getByText("任务说明", {exact: true}).first().waitFor();
  assert.equal(await feature("在会话中定位此任务").isEnabled(), true);
  await feature("在会话中定位此任务").click();
  await page.locator('#live .team-instruction-card.team-task-highlight[data-task-id="task-1"]').waitFor();
  await page.getByRole("button", {name: "返回 Master", exact: true}).click();
  await page.getByRole("button", {name: /历史交付/}).click();
  await dialog.getByText("历史交付摘要", {exact: true}).waitFor();
  await dialog.getByText("web/public/app.js", {exact: true}).waitFor();
  await dialog.getByText("开发 · task-0", {exact: true}).waitFor();
  await feature("在会话中定位此任务").click();
  const memberTab = page.locator("#team-view-switch").getByRole("button", {name: /^开发/});
  await memberTab.waitFor();
  assert.equal(await memberTab.getAttribute("aria-pressed"), "true");
  const highlighted = page.locator('#messages .team-instruction-card.team-task-highlight[data-task-id="task-0"]');
  await highlighted.getByText(historical.title, {exact: true}).waitFor();
  assert.equal(await page.locator("#messages .message.user.team-task-highlight").count(), 0);
  for (const [area, instructions] of [["#messages", historicalInstructions], ["#live", liveInstructions]]) {
    const cards = page.locator(`${area} .team-instruction-card`);
    await cards.last().waitFor();
    assert.equal(await cards.count(), 4);
    assert.equal(await page.locator(`${area} .message.user .team-instruction-card`).count(), 0);
    for (const [index, instruction] of instructions.entries()) {
      const card = cards.nth(index);
      await card.getByText(instruction.label, {exact: true}).waitFor();
      await card.getByText("Master → 成员", {exact: true}).waitFor();
      assert.equal(await card.getAttribute("open"), null);
      assert.equal(await card.locator(".team-instruction-body").isVisible(), false);
      if (instruction.task) {
        await card.getByText(instruction.task.title, {exact: true}).waitFor();
        assert.equal(await card.getAttribute("data-task-title"), instruction.task.title);
      }
      const summary = card.locator("summary");
      const body = card.locator(".team-instruction-body");
      await summary.click();
      await body.waitFor();
      assert.equal(await body.textContent(), instruction.body);
      assert.doesNotMatch(await card.textContent(), /\[Naro Dispatched Worker\]|Dispatch ID|Workspace|Worker Protocol|After Calling|角色设定|=== TASK ===|\[Master 返工要求\]|\[Coordinator|naro_worker_done|task-[01]/);
      await summary.click();
    }
    assert.equal(await cards.nth(1).evaluate(card => card.classList.contains("team-instruction-rework")), true);
  }
  await page.locator("#messages .message.user .message-bubble").getByText(directMessage, {exact: true}).waitFor();
  await page.getByText("成员实时回复", {exact: true}).waitFor();
  await page.getByText("对「开发」发言 · 完成后自动汇报 Master", {exact: true}).waitFor();
  await page.locator("#prompt").fill("请补齐边界用例");
  await Promise.all([
    page.waitForResponse(response => response.url().endsWith("/api/runs/member-run/messages")),
    page.locator("#compose-action").click(),
  ]);
  assert.equal(requests.messages.at(-1).prompt, "请补齐边界用例");
  assert.equal(requests.messages.at(-1).routing_mode, "off");
  await page.getByRole("button", {name: "返回 Master", exact: true}).click();
  await page.locator("#team-org-view").waitFor();
  assert.equal(await org.getAttribute("aria-pressed"), "true", "The tab is remembered per conversation");

  await page.setViewportSize({width: 390, height: 844});
  assert.equal(await page.getByRole("button", {name: "横向布局"}).isVisible(), false);
  await page.waitForFunction(() => {
    const [first, second] = [...document.querySelectorAll(".team-role-column")];
    const commands = document.querySelector(".team-role-link")?.getAttribute("d").match(/[A-Z]/g).join("");
    return second?.getBoundingClientRect().top > first?.getBoundingClientRect().bottom && commands === "MC";
  });
  assert.equal(await page.locator(".team-links path").evaluateAll(paths => paths.every(path => {
    const coordinates = path.getAttribute("d").match(/-?\d+(?:\.\d+)?/g).map(Number);
    return coordinates.every((value, index) => index % 2 !== 0 || value >= 0);
  })), true, "Narrow curves keep all X coordinates inside the SVG");
  assert.equal(await page.locator(".team-role-link").first().evaluate(path => {
    const chart = document.querySelector(".team-org").getBoundingClientRect();
    const master = document.querySelector(".team-master").getBoundingClientRect();
    const role = document.querySelector(".team-role-column > .team-role").getBoundingClientRect();
    const start = path.getPointAtLength(0);
    const direction = path.getPointAtLength(5);
    const end = path.getPointAtLength(path.getTotalLength());
    const close = (actual, expected) => Math.abs(actual - expected) < 1;
    return close(start.x, master.left - chart.left) && close(start.y, master.bottom - chart.top)
      && direction.x < start.x
      && close(end.x, role.left - chart.left) && close(end.y, role.top + role.height / 2 - chart.top)
      && path.getAttribute("d").match(/[A-Z]/g).join("") === "MC";
  }), true, "Narrow mode connects Master to roles with a cubic curve");
  assert.equal(await page.locator(".team-task-link").first().evaluate(path => {
    const chart = document.querySelector(".team-org").getBoundingClientRect();
    const role = document.querySelector(".team-role-column > .team-role").getBoundingClientRect();
    const task = document.querySelector(".team-task").getBoundingClientRect();
    const start = path.getPointAtLength(0);
    const end = path.getPointAtLength(path.getTotalLength());
    const close = (actual, expected) => Math.abs(actual - expected) < 1;
    return close(start.y, role.bottom - chart.top) && start.x < end.x
      && close(end.x, task.left - chart.left) && close(end.y, task.top + task.height / 2 - chart.top)
      && path.getAttribute("d").match(/[A-Z]/g).join("") === "MC";
  }), true, "Task curves run from the role bottom to the task left midpoint");
  function travels(locator, down) {
    return locator.evaluate(async (pulse, down) => {
      const path = document.querySelector(".team-task-link");
      const start = path.getPointAtLength(0);
      const progress = () => (Number(pulse.getAttribute("cy")) - start.y + Number(pulse.getAttribute("cx")) - start.x) / path.getTotalLength();
      const before = progress();
      await new Promise(resolve => setTimeout(resolve, 120));
      const after = progress();
      const delta = ((down ? after - before : before - after) + 1) % 1;
      return delta > 0 && delta < .5;
    }, down);
  }
  assert.equal(await travels(workingTask, true), true, "The executing task pulse moves downstream");
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.locator('.team-pulse[visibility="visible"]').first().waitFor({state: "detached"});
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.locator('.team-role-pulse.working[visibility="visible"]').waitFor({state: "attached"});
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", {configurable: true, value: true});
    document.dispatchEvent(new Event("visibilitychange"));
  });
  assert.equal(await page.locator('.team-pulse[visibility="visible"]').count(), 0);
  current = snapshot(1, {workerStatus: "completed", stage: "completed", approval: null});
  const stale = page.waitForResponse(async response => response.url().endsWith("/api/orchestration/runs")
    && (await response.json())[0].run.revision === 1);
  await page.evaluate(() => {
    Reflect.deleteProperty(document, "hidden");
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await stale;
  await page.setViewportSize({width: 1440, height: 900});
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert.equal(await org.getByText("2 执行中", {exact: true}).count(), 1, "Stale revisions cannot replace the chart");
  current = snapshot(3, {workerStatus: "waiting_answer", needsAttention: true, approval: null});
  await org.getByText("待处理 1", {exact: true}).waitFor();
  assert.equal(await masterTab.locator(".team-attention-dot").count(), 1);
  assert.equal(await masterRow.locator(".team-attention-dot").count(), 1);
  current = snapshot(4, {workerStatus: "completed", stage: "completed",
    workerTasks: role.tasks.map(task => ({...task, status: "completed"}))});
  await org.getByText("已完成", {exact: true}).waitFor();
  await page.locator('.team-role-pulse.returning[visibility="visible"]').first().waitFor({state: "attached"});
  const returningTask = page.locator('.team-task-pulse.returning[visibility="visible"]');
  await returningTask.first().waitFor({state: "attached"});
  assert.equal(await returningTask.count(), 2, "Executing and waiting tasks return, but old completions stay still");
  assert.equal(await travels(returningTask.first(), false), true, "The completion pulse moves upstream");
  await page.locator('.team-pulse[visibility="visible"]').first().waitFor({state: "detached"});
  await page.locator(".team-master").click();
  await input.waitFor();
  assert.equal(await input.inputValue(), "请完善测试");
  await reject.click();
  await approval.waitFor({state: "hidden"});
  assert.deepEqual(requests.actions.slice(0, 2), Array(2).fill({
    action: "reject_plan", run_id: "orch", plan_id: "plan", message: "请完善测试",
  }));
  current = snapshot(6, {approval: {...plan, id: "next-plan"}});
  await approval.getByRole("button", {name: "通过", exact: true}).click();
  await approval.waitFor({state: "hidden"});
  assert.deepEqual(requests.actions.at(-1), {action: "approve_plan", run_id: "orch", plan_id: "next-plan"});

  memberRun = {...memberRun, approval: {id: "member-approval", title: "成员操作", details: "确认测试范围"}};
  current = {...current, run: {...current.run, revision: current.run.revision + 1},
    dispatches: [{...current.dispatches[0], status: "waiting_approval", approval: memberRun.approval}]};
  await memberTab.locator(".team-attention-dot").waitFor();
  await memberTab.click();
  await page.getByRole("button", {name: "允许一次", exact: true}).click();
  await page.getByRole("button", {name: "允许一次", exact: true}).waitFor({state: "hidden"});
  assert.deepEqual(requests.actions.at(-1), {action: "approve", run_id: "orch", dispatch_id: "dispatch",
    approval_id: "member-approval", allow: true});
  memberRun = {...memberRun, question: {id: "member-question",
    questions: [{id: "scope", text: "覆盖哪个平台？", options: [], allow_custom: true}]}};
  await page.locator("#question-fields .question-custom").fill("浏览器");
  await page.locator("#question-submit").click();
  await page.locator("#question-dialog").waitFor({state: "hidden"});
  assert.deepEqual(requests.actions.at(-1), {action: "answer_question", run_id: "orch", dispatch_id: "dispatch",
    question_id: "member-question", answers: {scope: ["浏览器"]}});
  await page.locator("#models").click();
  assert.equal(await page.locator(".model-engine-section").first().isVisible(), false);
  await page.locator("#conversation-model-choice").click();
  await page.getByRole("option", {name: "claude-alternate", exact: true}).click();
  assert.equal(await page.evaluate(() => localStorage.getItem("narolink.model-preference:claude")), null);
  await page.locator("#permissions").click();
  await page.locator("#permission-options").getByRole("button", {name: /自动接受编辑/}).click();
  assert.deepEqual(requests.permissions.pop(), {conversation_id: worker.id, permission_mode: "acceptEdits"});
  await page.locator("#permissions").click();

  memberRun = {...memberRun, status: "completed"};
  current = {...snapshot(current.run.revision + 1, {workerStatus: "completed", approval: null}),
    dispatches: [{...current.dispatches[0], status: "completed", worktree_path: "/workspace/member", worktree_branch: role.worktree_branch}]};
  await memberTab.getByText("已完成", {exact: true}).waitFor();
  const memberActions = page.locator(".team-member-actions");
  const memberButton = name => memberActions.getByRole("button", {name, exact: true});
  await memberButton("打回重做").click();
  await dialog.getByRole("textbox").fill("请补充回归验证");
  await feature("确认").click();
  await dialog.waitFor({state: "hidden"});
  assert.deepEqual(requests.actions.at(-1), {action: "reject_member", run_id: "orch", dispatch_id: "dispatch", message: "请补充回归验证"});
  await memberButton("查看 Worktree Diff").click();
  await dialog.getByText("+fixture line", {exact: true}).waitFor();
  await feature("关闭").click();
  await memberButton("合并分支").click();
  await feature("确认").click();
  await dialog.waitFor({state: "hidden"});
  assert.equal(requests.actions.at(-1).action, "merge_worktree");
  await memberButton("清理 Worktree").click();
  assert.equal(worktreeRemoved, false, "Cleanup requires the dialog confirmation");
  await feature("确认").click();
  await dialog.waitFor({state: "hidden"});
  assert.deepEqual(requests.actions.at(-1), {action: "cleanup_worktree", run_id: "orch", dispatch_id: "dispatch", delete_branch: true});
  await memberButton("清理 Worktree").waitFor({state: "hidden"});

  await row(solo.title).click();
  assert.equal(await org.isVisible(), false);
  await page.locator("#session-more").click();
  await page.locator("#session-menu").getByRole("button", {name: "团队接管", exact: true}).click();
  await dialog.getByRole("radio", {name: /开发团队/}).check();
  await feature("确认接管").click();
  await dialog.waitFor({state: "hidden"});
  assert.deepEqual(requests.bind[0], {provider: "codex", session_id: solo.id, conversation_id: solo.id, team_id: team.id});
  await org.getByText("规划中", {exact: true}).waitFor();
  await page.locator("#models").click();
  assert.equal(await page.locator(".model-engine-section").first().isVisible(), false);
  assert.equal(await page.locator("#conversation-model-choice").isVisible(), true);

  await page.locator("#show-archive").click();
  await row(archived.title).click();
  await page.locator("#session-more").click();
  assert.equal(await page.locator("#session-menu").getByRole("button", {name: "团队接管", exact: true}).count(), 0);
  await page.keyboard.press("Escape");
  await page.locator("#show-projects").click();

  await page.locator(".project-new").first().click();
  await chip.click();
  assert.equal(await chip.getAttribute("aria-pressed"), "true");
  assert.equal(await page.locator("#model-summary").textContent(), "claude-team");
  await page.locator("#models").click();
  assert.equal(await page.locator(".model-engine-section").first().isVisible(), false);
  await page.locator("#conversation-model-choice").click();
  await page.getByRole("option", {name: "claude-alternate", exact: true}).click();
  await page.locator("#permissions").click();
  await page.locator("#permission-options").getByRole("button", {name: /默认/}).click();
  assert.deepEqual(requests.permissions, [], "A team draft does not change host-wide permissions");
  assert.equal(await page.evaluate(() => localStorage.getItem("narolink.model-preference:claude")), null,
    "Team model choices are never saved as global defaults");
  await chip.click();
  assert.equal(await chip.getAttribute("aria-pressed"), "false");
  assert.equal(await page.locator("#model-summary").textContent(), "codex-model");
  await chip.click();
  await page.locator("#prompt").fill(started.title);
  await page.locator("#compose-action").click();
  await chip.waitFor({state: "hidden"});
  await org.waitFor();
  assert.deepEqual(requests.runs[0].orchestration, {enabled: true, team_id: team.id});
  assert.equal(requests.runs[0].team_id, team.id);
  assert.equal(requests.runs[0].provider, "claude");
  assert.equal(requests.runs[0].model, "claude-team");
  assert.equal(requests.runs[0].reasoning_effort, "high");
  assert.equal(requests.runs[0].permission_mode, "acceptEdits");
  assert.equal(requests.runs[0].routing_enabled, false);
  assert.equal(requests.runs[0].routing_mode, "off");
  await page.waitForFunction(id => document.querySelector("#session-list")?.textContent.includes(id), started.title);
  assert.deepEqual(requests.bind[1], {provider: "claude", session_id: started.id, conversation_id: started.id, team_id: team.id});

  masterWakeRun = {id: "master-wake-run", provider: "claude", conversation_id: master.id, status: "running", prompt: liveWake, replies: []};
  await masterRow.click();
  const liveReport = page.locator("#live .team-wake-card");
  await liveReport.getByText("开发 · 实时交付", {exact: true}).first().waitFor();
  assert.equal(await page.locator("#live .message.user .message-bubble").count(), 0);
  await liveReport.locator("summary").click();
  await liveReport.getByText("web/live.js", {exact: true}).waitFor();
  assert.doesNotMatch(await liveReport.textContent(), /Incoming Worker Updates|All dispatched workers|Files modified:|dispatch:/);
  await memberTab.click();
  await page.locator("#messages").getByText("历史交付已完成", {exact: true}).waitFor();
  await page.locator("#prompt").fill("成员会话草稿");
  await page.evaluate(() => Object.defineProperty(document, "hidden", {configurable: true, value: true}));
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  let reads = orchestrationReads;
  await page.waitForTimeout(2200);
  assert.equal(orchestrationReads, reads, "Hidden pages do not poll team data");
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide")));
  await page.evaluate(() => {
    Reflect.deleteProperty(document, "hidden");
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await page.waitForTimeout(2200);
  assert.equal(orchestrationReads, reads, "A pagehide remains suspended until pageshow");
  accessStatus = 403;
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pageshow")));
  await org.waitFor({state: "hidden"});
  assert.equal(await page.locator(".team-sidebar-badge").count(), 0);
  assert.equal(await row(worker.title).count(), 0, "Only opaque membership keys survive access revocation");
  assert.equal(await page.locator("#messages").getByText("历史交付已完成", {exact: true}).count(), 0);
  assert.equal(await page.locator("#prompt").inputValue(), "");
  assert.equal(await dialog.isVisible(), false);
  reads = orchestrationReads;
  await page.waitForTimeout(2200);
  assert.equal(orchestrationReads, reads, "Revoked pages stop reading orchestration data");
  assert.deepEqual(errors, []);
  await page.close();

  accessStatus = 404;
  const legacy = await browser.newPage({serviceWorkers: "block"});
  await legacy.goto(origin);
  await legacy.getByText(project.name, {exact: true}).waitFor();
  reads = orchestrationReads;
  await legacy.waitForTimeout(2200);
  assert.equal(orchestrationReads, reads, "Non-orchestration hosts are not polled repeatedly");
  assert.equal(await legacy.locator(".team-chip").count(), 0);
  await legacy.close();

  paired = false;
  const guest = await browser.newPage({serviceWorkers: "block"});
  reads = orchestrationReads;
  await guest.goto(origin);
  await guest.waitForTimeout(2200);
  assert.equal(orchestrationReads, reads, "An unpaired page never reads orchestration data");
  await guest.close();
  console.log("Web team launch, takeover, approvals, wake reports, Master instructions, chart pulses, member sessions, Worktree actions and task location passed");
} finally {
  await browser?.close();
  server.closeAllConnections();
  await new Promise(resolve => server.close(resolve));
}
