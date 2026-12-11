import {spawn, execFileSync} from "node:child_process";
import {createHash, createHmac, randomBytes} from "node:crypto";
import {mkdir, mkdtemp, readFile, rm, writeFile} from "node:fs/promises";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import {fileURLToPath} from "node:url";
import {setTimeout as delay} from "node:timers/promises";

const root = fileURLToPath(new URL("../../", import.meta.url));
const desktop = path.resolve(process.argv[2] ?? path.join(root, "desktop/target/debug/narolink"));
const relay = path.resolve(process.argv[3] ?? path.join(root, "relay/dist/naro-relay"));
const destination = process.argv[4] ?? "platform=iOS Simulator,name=iPhone 18 Pro,OS=latest";
const localOnly = process.env.NARO_IOS_SMOKE_LOCAL === "1";
const temporary = await mkdtemp(path.join(os.tmpdir(), "naro-ios-smoke-"));
const children = new Set();
let control;
let stickyProjectsControl;
let stickyProjectsUpdated = false;
let stickyProjectsRefreshServed = false;
const controlPort = Number(process.env.NARO_IOS_FIXTURE_PORT ?? 19743);
let releaseSessionList;
let releaseHistory;
let releaseSend;
let releaseModels;
let releaseUsage;

function launch(program, args, env = {}) {
  const child = spawn(program, args, {env: {...process.env, ...env}, stdio: "inherit"});
  children.add(child);
  child.once("exit", () => children.delete(child));
  return child;
}

async function port() {
  const server = net.createServer();
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const port = server.address().port;
  await new Promise(resolve => server.close(resolve));
  return port;
}

async function waitFor(operation) {
  for (let attempt = 0; attempt < 100; attempt++) {
    try {
      const result = await operation();
      if (result) return result;
    } catch {}
    await delay(100);
  }
  throw new Error("The local test desktop did not come online");
}

function git(cwd, ...args) {
  execFileSync("git", ["-C", cwd, ...args], {stdio: "ignore"});
}

async function start() {
  const relayPort = await port();
  const base = "http://127.0.0.1:" + relayPort;
  const token = randomBytes(32).toString("hex");
  if (!localOnly) launch(relay, [], {
    NARO_PUBLIC_URL: base, NARO_RELAY_ADDR: "127.0.0.1:" + relayPort, NARO_RELAY_TOKEN: token,
    NARO_TLS_CERT: "", NARO_TLS_KEY: "", NAROLINK_TLS_CERT: "", NAROLINK_TLS_KEY: "",
  });

  const icon = await readFile(path.join(root, "web/public/icons/180.png"));
  const devices = await Promise.all(["Simulator Mac", "Second Simulator Mac"].map(async (label, index) => {
    const name = label + " " + relayPort;
    const deviceRoot = path.join(temporary, String(index));
    const cwd = path.join(deviceRoot, "worktree");
    const state = path.join(deviceRoot, "state");
    const remoteFileAccess = path.join(state, "remote-file-access");
    const remoteGitAccess = path.join(state, "remote-git-access");
    const codexHome = path.join(deviceRoot, "codex");
    await Promise.all([mkdir(cwd, {recursive: true}), mkdir(state, {recursive: true}), mkdir(path.join(codexHome, "sessions"), {recursive: true}),
      mkdir(path.join(deviceRoot, "claude", "projects", "workspace"), {recursive: true}),
      mkdir(path.join(deviceRoot, "shared workspace"), {recursive: true})]);
    const readme = path.join(cwd, "README.md");
    await Promise.all([
      writeFile(readme, "# Native workspace\n\nTest file preview.\n"),
      writeFile(path.join(cwd, "mock-rollout.jsonl"), "history\n"),
      writeFile(path.join(cwd, "preview file.png"), icon),
      writeFile(path.join(codexHome, "sessions", "rollout-usage.jsonl"), JSON.stringify({
        timestamp: new Date().toISOString(), type: "token_usage_record",
        payload: {response_id: "simulator", usage: {input_tokens: 140, output_tokens: 55}}
      }) + "\n"),
    ]);
    git(cwd, "init");
    git(cwd, "add", "README.md");
    git(cwd, "-c", "user.name=Naro Tests", "-c", "user.email=naro@example.invalid", "-c", "commit.gpgsign=false", "commit", "-m", "Seed workspace");
    await writeFile(readme, "# Native workspace\n\nUpdated preview.\n");
    if (index === 0) await Promise.all([writeFile(remoteFileAccess, "true"), writeFile(remoteGitAccess, "true")]);

    // Optional local-only replay of public user/assistant text. Never copy tools,
    // private reasoning, attachments or credentials into a regression fixture.
    if (index === 0 && process.env.NARO_IOS_REPLAY_TRANSCRIPT) {
      const source = await readFile(path.resolve(process.env.NARO_IOS_REPLAY_TRANSCRIPT), "utf8");
      const sessionId = "d637f227-050d-484d-bfa7-d43678be8610";
      const records = [];
      let parentUuid = null;
      for (const line of source.split("\n")) {
        let row;
        try { row = JSON.parse(line); } catch { continue; }
        if (["user", "assistant"].includes(row.type) && !row.isMeta && !row.isSidechain) {
          const content = row.message?.content;
          const text = typeof content === "string" ? content : Array.isArray(content)
            ? content.filter(block => block.type === "text").map(block => block.text).join("\n") : "";
          if (text && !text.trimStart().startsWith("<task-notification>")) {
            records.push({type: row.type, uuid: row.uuid, parentUuid, cwd, sessionId,
              message: {role: row.type, content: [{type: "text", text}]}});
            parentUuid = row.uuid;
          }
        }
        if (row.uuid === process.env.NARO_IOS_REPLAY_UNTIL) break;
      }
      const project = path.join(deviceRoot, "claude/projects/replay");
      await mkdir(project, {recursive: true});
      await writeFile(path.join(project, sessionId + ".jsonl"), records.map(row => JSON.stringify(row)).join("\n") + "\n");
      console.log(`Local conversation replay: ${records.length} public text records`);
    }
    const cli = path.join(root, "tests/mock-cli.mjs");
    const desktopPort = await port();
    launch(desktop, ["--web-only"], {
      NAROLINK_PORT: String(desktopPort),
      NAROLINK_PUBLIC_URL: "", NAROLINK_STATE_DIR: state,
      NAROLINK_RELAY_URL: localOnly ? "" : base, NAROLINK_RELAY_TOKEN: localOnly ? "" : token, NAROLINK_DEVICE_NAME: name,
      NAROLINK_CODEX_CLI: cli, NAROLINK_CLAUDE_CLI: cli, NAROLINK_AGY_CLI: cli,
      NAROLINK_TEST_WORKSPACE: cwd, NAROLINK_TEST_PROXY: "",
      NAROLINK_TEST_SESSION_TITLE: "验证 Naro 的长会话标题在 iPhone 上会在末尾截断并为两侧按钮留出空间",
      NAROLINK_TEST_QUOTA_DELAY_MS: "3500",
      CLAUDE_CONFIG_DIR: path.join(deviceRoot, "claude"), CODEX_HOME: codexHome,
      ANTIGRAVITY_DATA_DIR: path.join(deviceRoot, "antigravity"),
    });
    const key = await waitFor(async () => {
      const contents = await readFile(path.join(state, "pairing.key"));
      return contents.length === 32 ? contents : null;
    });
    const deviceKey = createHmac("sha256", key).update("relay-device-key:v1").digest();
    const id = createHash("sha256").update(deviceKey).digest("hex").slice(0, 32);
    const address = localOnly ? "http://127.0.0.1:" + desktopPort + "/" : base + "/devices/" + id + "/";
    await waitFor(async () => {
      const access = await (await fetch(address + "api/access")).json();
      return localOnly ? access.local === true : access.online === true;
    });
    return {
      name, address, cwd, deviceRoot, remoteFileAccess, remoteGitAccess,
      code: () => String(createHmac("sha256", key).update("pair:" + Math.floor(Date.now() / 300000))
        .digest().readBigUInt64BE() % 100000000n).padStart(8, "0"),
    };
  }));

  async function hostRequest(device, endpoint, body, method = body === undefined ? "GET" : "POST") {
    const headers = {Origin: new URL(device.address).origin, "Content-Type": "application/json"};
    const pair = await fetch(device.address + "api/pair", {
      method: "POST", headers, body: JSON.stringify({code: device.code()}),
    });
    if (!pair.ok) throw new Error(await pair.text());
    headers.Cookie = pair.headers.get("Set-Cookie").split(";")[0];
    const result = await fetch(device.address + "api" + endpoint, {
      method, headers, body: JSON.stringify(body),
    });
    if (!result.ok) throw new Error(await result.text());
    return result.status === 204 ? null : result.json();
  }

  const runRequest = (device, endpoint, body) => hostRequest(device, "/runs" + endpoint, body);

  async function startRun(device, options = {}) {
    return runRequest(device, "", {
      provider: "codex", cwd: device.cwd, session_id: "d637f227-050d-484d-bfa7-d43678be869a",
      prompt: "wait until cancelled", model: "model-two", reasoning_effort: "high", fast_mode: true,
      images: [{name: "smoke.png", data: icon.toString("base64")}],
      ...options,
    });
  }

  const historyDevice = devices[0];
  const upstreamAddress = new URL(historyDevice.address);
  const devicePath = upstreamAddress.pathname;
  const codexHistoryPath = devicePath + "api/sessions/codex/d637f227-050d-484d-bfa7-d43678be869a";
  const previewPath = devicePath + "api/previews/";
  let sessionListGate;
  let archiveFixture;
  let historyGate;
  let heldRun;
  let heldRevisions = [];
  let sendGate;
  let heldSends = 0;
  let acceptedFirstSend;
  let heldQueuedSpeed;
  let modelsGate;
  let usageGate;
  let heldUsage = [];
  let heldModels = 0;
  let modelRequests = 0;
  let previewRequests = 0;
  let blockPreviews = false;
  let imageStripFixture = false;
  const imageStripConversations = [1, 8].map(count => ({
    count,
    conversation: {id: "image-strip-" + count, title: "Image strip (" + count + ")", cwd: historyDevice.cwd, last_provider: "codex"},
  }));
  let linkedListFixture = false;
  let providerLogosFixture = false;
  let rejectNextWorkspace = false;
  let rejectNextClaudeList = false;

  let longWorkFixture = false;
  let tallTurnFixture = false;
  let tailCommandsFixture = false;
  let shortOscillationRun = null;
  let longRunningThinkingRun = null;
  let thinkingStage = null;
  const thinkingStreams = new Set();
  const thinkingRun = {id: "thinking-scroll-run", conversation_id: "thinking-scroll", provider: "codex",
    title: "Thinking scroll", prompt: "Review the work", status: "running"};
  function thinkingSnapshot() {
    const step = (id, start, end, status) => ({id, kind: "reasoning", status, text_offset: 0,
      text: Array.from({length: end - start + 1}, (_, index) => `Thinking line ${start + index}`).join("\n\n"),
    });
    const appended = thinkingStage === 3;
    const steps = [step("thought", 1, 24 + 12 * Math.min(thinkingStage, 2), appended ? "complete" : "running")];
    if (appended) steps.push(step("next", 49, 60, "running"));
    return {...thinkingRun, activity: "正在思考", replies: [{after: null, text: "", work: {steps}}], follow_ups: []};
  }
  let silentRun;
  let expiredAttention;

  function serveSilentRun(endpoint, url, response) {
    const {id, result, ended} = silentRun;
    const sessionID = codexHistoryPath.split("/").at(-1);
    const prompt = "Recover " + result;
    const answer = "Recovered reply from " + result;
    const summary = {id, provider: "codex", session_id: sessionID, title: prompt};
    const snapshot = {
      ...summary, prompt, status: ended ? "complete" : "running",
      activity: "正在回复", replies: [{text: ended ? answer : "Working on " + result}],
      follow_ups: result === "history" ? [{id: "follow", prompt, delivery: "sent", mode: "queue"}] : [],
    };
    let payload;
    if (endpoint === "activity") {
      payload = {running: ended ? [] : [summary], finished: [], attention: []};
    } else if (endpoint === "runs/" + id + "/events") {
      response.writeHead(200, {"Content-Type": "text/event-stream"});
      response.write(`event: snapshot\ndata: ${JSON.stringify(snapshot)}\n\n`);
      const heartbeat = setInterval(() => response.write(": heartbeat\n\n"), 500);
      response.on("close", () => clearInterval(heartbeat));
      return true;
    } else if (endpoint === "runs/" + id) {
      if (ended && result === "history") {
        response.writeHead(404, {"Content-Type": "application/json"}).end(JSON.stringify({error: "任务已经结束或不存在"}));
        return true;
      }
      payload = snapshot;
    } else if (endpoint === "sessions/codex/" + sessionID) {
      const messages = [{role: "user", text: "Previous turn"}, {role: "assistant", text: ended ? "Previous reply reloaded" : "Previous reply"},
        {role: "user", text: prompt}];
      if (result === "history") messages.push({role: "assistant", text: "Before the follow-up"}, {role: "user", text: prompt});
      if (silentRun.published) messages.push({role: "assistant", text: answer});
      payload = {session: {id: sessionID, provider: "codex", title: prompt, cwd: historyDevice.cwd},
        active: ended ? null : summary, transcript: url.searchParams.get("since") === id + ended
          ? null : {revision: id + ended, messages}};
    } else { return false; }
    response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
    return true;
  }

  function linkedListResponse(endpoint) {
    const source = "d637f227-050d-484d-bfa7-d43678be869a";
    const secondary = "native-claude-fixture";
    const cwd = historyDevice.cwd;
    switch (endpoint) {
      case "sessions/codex":
        return {sessions: [{
          provider: "codex", id: source, title: "Original task", cwd, conversation_id: "fixture-group",
          linked_providers: ["codex", "claude"], bindings: {codex: source, claude: secondary},
        }]};
      case "sessions/claude":
        return {sessions: [
          {provider: "claude", id: secondary, title: "Linked native session", cwd},
          {provider: "claude", id: "independent-claude-fixture", title: "Independent Claude session", cwd},
        ]};
      case "sessions/antigravity":
        return {sessions: []};
      case "activity":
        return {running: [{id: "active-fixture", provider: "claude", session_id: secondary}], finished: []};
    }
  }

  let memberFixture;
  async function serveMemberFixture(endpoint, request, response) {
    const fixture = memberFixture;
    const cwd = historyDevice.cwd;
    const master = {id: "team-fixture-master", title: "Team fixture Master", last_provider: "codex", cwd};
    const member = {id: "team-fixture-member", title: "Builder", last_provider: "codex", cwd};
    const olderTask = {task_id: "task-older", title: "Build the first feature", status: "completed"};
    const latestTask = {task_id: "task-latest", title: "Build the second feature", status: "completed"};
    const dispatch = {
      id: "dispatch-reused", run_id: "team-fixture-run", task_id: latestTask.task_id, status: fixture.status,
      title: latestTask.title, provider: "codex", member_id: "builder", member_name: "Builder",
      spec: "Implement and verify the archived feature",
      summary: "Archived delivery verified",
      output: "Archived build output",
      files_modified: ["Sources/ArchivedFeature.swift"],
      worker_session_id: fixture.legacy ? null : member.id,
      worker_run_id: fixture.legacy ? "team-legacy-turn" : fixture.prompt ? "team-member-turn" : null,
      worktree_mode: "new", worktree_path: fixture.cleaned ? null : cwd,
      worktree_branch: fixture.cleaned ? null : "team-builder",
    };
    const approval = {id: "member-approval", title: "Inspect project", summary: "Read a file"};
    const question = {id: "member-question", questions: [
      {id: "target", text: "Which target?", options: [{label: "Simulator"}]},
    ]};
    const snapshot = () => ({
      id: dispatch.worker_run_id, conversation_id: member.id, provider: "codex", prompt: fixture.prompt,
      status: fixture.status === "stopped" ? "stopped" : "running",
      approval: fixture.status === "waiting_approval" ? approval : null,
      question: fixture.status === "waiting_user" ? question : null,
      replies: [{text: "Reviewing the build"}], follow_ups: [],
    });
    let payload;
    if (endpoint === "workspace") {
      payload = {projects: [], conversations: fixture.legacy ? [master] : [master, member]};
    } else if (endpoint === "activity") {
      payload = {running: [], finished: [], remote_file_access: true, remote_git_access: true};
    } else if (endpoint === "conversations/" + master.id) {
      const messages = [{role: "user", text: "Start the team"}];
      if (!fixture.legacy && !fixture.pendingPlan) {
        messages.push({role: "user", text: [
          "[Naro Orchestration Wake — Incoming Worker Updates]",
          "### [WORKER DONE] Completed: Simulator build (`dispatch:dispatch-reused`)",
          "- 成员: Builder",
          "### Build evidence",
          "- The simulator build passed.",
        ].join("\n")});
      }
      if (fixture.denseMasterTranscript) {
        messages.push({role: "assistant", text: "Master review notes. " +
          "The team reviewed the architecture, traced the session flow, and verified the implementation. ".repeat(30).trim()});
      }
      payload = {conversation: master, transcript: {revision: "master", messages}};
    } else if (endpoint === "conversations/" + member.id && !fixture.legacy) {
      payload = {conversation: member, transcript: {revision: "member", messages: [
        {role: "user", text: [
          "[Naro Dispatched Worker]",
          "- Task: First handoff (`task-older`)",
          "- Dispatch ID: `dispatch-reused`",
          "- Workspace: shared project directory (`current`).",
          "## Worker Protocol",
          "=== 角色设定 ===",
          "You are an iOS engineer.",
          "=== TASK ===",
          "### Delivery checklist",
          "- Build and verify the first feature.",
        ].join("\n")},
        {role: "assistant", text: "First delivery complete"},
        ...Array.from({length: 24}, (_, index) => ({role: "assistant", text: "Transcript entry " + index})),
        {role: "user", text: "Second handoff (`task-latest`)"},
      ]}};
    } else if (endpoint === "runs/team-member-turn/events") {
      response.writeHead(200, {"Content-Type": "text/event-stream"});
      let previous;
      const update = () => {
        const current = JSON.stringify(snapshot());
        if (current !== previous) {
          response.write(`event: snapshot\ndata: ${current}\n\n`);
          if (fixture.status === "running") {
            const delta = JSON.stringify({text: " with the selected target.", activity: "Working"});
            response.write(`event: delta\ndata: ${delta}\n\n`);
          }
          previous = current;
        }
      };
      update();
      const timer = setInterval(update, 200);
      response.on("close", () => clearInterval(timer));
      return true;
    } else if (endpoint === "runs/team-legacy-turn" && fixture.legacy) {
      fixture.snapshotReads++;
      if (fixture.legacy === "expired") {
        response.writeHead(404, {"Content-Type": "application/json"}).end(JSON.stringify({error: "Run expired"}));
        return true;
      }
      payload = {
        id: dispatch.worker_run_id, provider: "codex", prompt: [
          "[Coordinator Message]",
          "### Recovered instructions",
          "Verify the archived result.",
          "",
          "When finished, report via `naro_worker_done`.",
        ].join("\n"),
        status: "complete", replies: [{text: "Recovered member reply"}], follow_ups: [],
      };
    } else if (endpoint === "runs/team-member-turn") {
      payload = snapshot();
    } else if (endpoint === "orchestration/runs") {
      payload = [{
        run: {id: dispatch.run_id, cwd, team_id: "team-fixture", revision: fixture.actions.length + 1,
          coordinator_conversation_id: master.id, coordinator_provider: "codex"},
        pending_plan: fixture.pendingPlan ? {
          id: "team-fixture-plan", status: "pending", summary: "Review the build plan",
          items: [{task_key: "build", member_id: "builder", title: "Build the feature"}],
        } : null,
        dispatches: [dispatch],
        live_org: {
          team_id: "team-fixture", team_name: "Fixture team", stage: "completed",
          manager: {name: "Master", provider: "codex", status: "idle"},
          roles: [{member_id: "builder", name: "Builder", provider: "codex", status: fixture.pendingPlan ? "waiting_approval" : "completed",
            dispatch_id: dispatch.id, conversation_id: dispatch.worker_session_id, tasks: [olderTask, latestTask]}],
        },
      }];
    } else if (endpoint === "orchestration/actions" && request.method === "POST") {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const action = JSON.parse(Buffer.concat(chunks));
      fixture.actions.push(action);
      if (action.action === "approve_plan") {
        await new Promise(resolve => { fixture.finishPlanApproval = resolve; });
        fixture.pendingPlan = false;
      } else if (action.action === "send_message") {
        fixture.prompt = action.message;
        fixture.status = "waiting_approval";
      } else if (action.action === "approve") {
        fixture.status = "waiting_user";
      } else if (action.action === "answer_question") {
        fixture.status = "running";
      } else if (action.action === "stop_worker") {
        fixture.status = "stopped";
      } else if (action.action === "cleanup_worktree") {
        fixture.cleaned = true;
      }
      payload = action.action === "worktree_diff"
        ? {files: ["Builder.swift"], added: 2, removed: 1, diff: "+struct Builder {}", truncated: false}
        : {ok: true};
    } else {
      return false;
    }
    response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
    return true;
  }

  const handleRequest = async (request, response) => {
    try {
      const url = new URL(request.url, upstreamAddress);
      if (url.origin === upstreamAddress.origin && url.pathname.startsWith(devicePath + "api/")) {
        const endpoint = url.pathname.slice((devicePath + "api/").length);
        if (memberFixture && await serveMemberFixture(endpoint, request, response)) return;
        if (archiveFixture && request.method === "GET" && ["workspace", "activity"].includes(endpoint)) {
          let payload = {running: [], finished: [], attention: []};
          if (endpoint === "workspace") {
            const includeArchived = url.searchParams.get("archived") === "true";
            const active = {id: "active-fixture", last_provider: "codex", cwd: historyDevice.cwd};
            active.title = "Projects snapshot " + (includeArchived ? archiveFixture.projects : ++archiveFixture.projects);
            payload = {projects: [], conversations: [active]};
            if (includeArchived) {
              const revision = ++archiveFixture.reads;
              if (sessionListGate) await sessionListGate;
              if (response.destroyed) return;
              payload.conversations.push({...active, id: "archive-fixture", archived: true,
                title: "Archive snapshot " + revision});
            }
          }
          response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
          return;
        }
        if (expiredAttention) {
          const id = "expired-attention";
          const run = {id: "expired-reply", provider: "codex", conversation_id: id};
          const conversation = {id, title: "Expired reply fixture", last_provider: "codex", cwd: historyDevice.cwd};
          let payload;
          if (endpoint === "workspace") {
            payload = {projects: [], conversations: [conversation]};
          } else if (endpoint === "activity") {
            payload = {running: [], finished: [], attention: expiredAttention.published && !expiredAttention.received
              ? [{...conversation, conversation_id: id, provider: "codex", run_id: run.id, unread_reply: run.id}] : []};
          } else if (endpoint === "conversations/" + id) {
            if (expiredAttention.published && historyGate) await historyGate;
            if (response.destroyed || !expiredAttention) return;
            const messages = [{role: "user", text: "Read the saved reply"}];
            if (expiredAttention.published) messages.push({role: "assistant", text: "Saved reply after run expiry"});
            payload = {conversation, active: expiredAttention.checked ? null : run, transcript: {messages}};
          } else if (endpoint === "runs/" + run.id || endpoint === "runs/" + run.id + "/events") {
            expiredAttention.checked = true;
            response.writeHead(404, {"Content-Type": "application/json"})
              .end(JSON.stringify({error: "任务已经结束或不存在"}));
            return;
          } else if (endpoint === "conversations/" + id + "/attention" && request.method === "POST") {
            const chunks = [];
            for await (const chunk of request) chunks.push(chunk);
            expiredAttention.received = JSON.parse(Buffer.concat(chunks)).unread_reply === run.id;
            payload = {};
          }
          if (payload) {
            response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
            return;
          }
        }
        if (imageStripFixture && request.method === "GET") {
          const strip = imageStripConversations.find(({conversation}) => endpoint === "conversations/" + conversation.id);
          let payload;
          if (endpoint === "workspace") {
            payload = {projects: [], conversations: imageStripConversations.map(({conversation}) => conversation)};
          } else if (endpoint === "activity") {
            payload = {running: [], finished: [], attention: []};
          } else if (strip) {
            const previews = Array.from({length: strip.count}, (_, index) => ({
              name: `Image ${index + 1}.png`, url: `/api/previews/inline-image-strip-${index + 1}`,
            }));
            payload = {conversation: strip.conversation, active: null, transcript: {revision: strip.conversation.id,
              messages: [{role: "assistant", text: "Image previews", rendered: {previews}}]}};
          } else if (url.pathname.startsWith(previewPath + "inline-image-strip-")) {
            response.writeHead(200, {"Content-Type": "image/png"}).end(icon);
            return;
          }
          if (payload) {
            response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
            return;
          }
        }
        if (request.method === "GET" && endpoint === "workspace" && rejectNextWorkspace) {
          rejectNextWorkspace = false;
          response.writeHead(503, {"Content-Type": "application/json"}).end(JSON.stringify({
            error: "该电脑请求较多，请稍后重试",
          }));
          return;
        }
        if (request.socket.localPort === stickyProjectsControl?.address()?.port &&
            request.method === "GET" && ["workspace", "activity"].includes(endpoint)) {
          const projects = ["First", "Second"].map((name, index) => ({id: "sticky-" + name.toLowerCase(),
            name: name + " project", roots: [historyDevice.cwd], updated_at: 2 - index}));
          const conversations = projects.flatMap(project => Array.from({length: 24}, (_, index) => ({
            id: `${project.id}-${index}`, title: `${project.name} chat ${index}`, cwd: historyDevice.cwd,
            project_id: project.id, last_provider: "codex", updated: 24 - index,
          })));
          if (stickyProjectsUpdated) {
            conversations.push(...Array.from({length: 24}, (_, index) => ({
              id: `sticky-new-${index}`, title: `New second project chat ${index}`, cwd: historyDevice.cwd,
              project_id: "sticky-second", last_provider: "codex", updated: 100 - index,
            })));
          }
          const payload = endpoint === "activity"
            ? {running: [], finished: [], attention: [], title_revision: stickyProjectsUpdated ? 1 : 0}
            : {projects, conversations};
          response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
          if (endpoint === "workspace" && stickyProjectsUpdated) stickyProjectsRefreshServed = true;
          return;
        }
        if (providerLogosFixture && request.method === "GET" && ["workspace", "activity"].includes(endpoint)) {
          const cwd = historyDevice.cwd;
          const project_id = "provider-logos";
          const payload = endpoint === "activity" ? {running: [], finished: [], attention: []} : {
            projects: [{id: project_id, name: "Provider logos", roots: [cwd]}],
            conversations: [
              {id: "brands", title: "Multi-brand chat", cwd, project_id, last_provider: "claude",
                linked_providers: ["claude", "codex", "claude", "antigravity"], updated: 100},
              {id: "active", title: "Active provider chat", cwd, project_id, last_provider: "antigravity",
                provider: "codex", linked_providers: ["claude"]},
              {id: "no-date", title: "No date chat", cwd, project_id, last_provider: "codex"},
              {id: "unknown", title: "Unknown provider chat", cwd, project_id, last_provider: "custom-provider"},
            ],
          };
          response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
          return;
        }
        if (tallTurnFixture && request.method === "GET") {
          const primary = {id: "tall-turn", title: "Tall first turn", last_provider: "deepseek", cwd: historyDevice.cwd};
          const other = {id: "tall-turn-alt", title: "Other short turn", last_provider: "deepseek", cwd: historyDevice.cwd};
          let payload;
          if (endpoint === "workspace") {
            payload = {projects: [], conversations: [primary, other]};
          } else if (endpoint === "activity") {
            payload = {running: [], finished: []};
          } else if (endpoint === "conversations/tall-turn") {
            const firstReply = Array.from({length: 48}, (_, i) =>
              `Section ${i + 1}: Detailed multi-screen analysis paragraph covering implementation constraints, verification paths, and edge cases.`
            ).join("\n\n");
            const steps = [80, 480, 960, 1440].flatMap((offset, group) =>
              Array.from({length: 6}, (_, item) => ({
                id: `tall-step-${group}-${item}`,
                kind: item % 2 === 0 ? "thinking" : "tool",
                status: "complete",
                text_offset: offset,
                text: `Step ${group + 1}.${item + 1}`,
              }))
            );
            const messages = [
              {role: "user", text: "Please implement both prediction features using the configured model."},
              {role: "assistant", text: firstReply, work: {steps}},
              {role: "user", text: "Did all tests pass?"},
              {
                role: "assistant",
                text: "Tail reply visible immediately",
                work: {steps: [{id: "tail-step", kind: "tool", status: "complete", text_offset: 0, text: "Checked tests"}]},
              },
            ];
            payload = {
              conversation: primary,
              active: null,
              transcript: url.searchParams.get("since") === "tall-turn" ? null : {revision: "tall-turn", messages},
            };
          } else if (endpoint === "conversations/tall-turn-alt") {
            payload = {
              conversation: other,
              active: null,
              transcript: url.searchParams.get("since") === "tall-turn-alt" ? null : {
                revision: "tall-turn-alt",
                messages: [
                  {role: "user", text: "Short check"},
                  {role: "assistant", text: "Short reply"},
                ],
              },
            };
          }
          if (payload) {
            response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
            return;
          }
        }
        if (tailCommandsFixture && request.method === "GET") {
          const conversation = {id: "tail-commands", title: "打包上传 ipa", last_provider: "codex", cwd: historyDevice.cwd};
          let payload;
          if (endpoint === "workspace") {
            payload = {projects: [], conversations: [conversation]};
          } else if (endpoint === "activity") {
            payload = {running: [], finished: []};
          } else if (endpoint === "conversations/tail-commands") {
            const lead = "我会重新打包当前 Naro 代码并上传，随后核对下载文件。\n\n";
            const messages = Array.from({length: 30}, (_, index) => {
              const build = index + 28;
              return [
                {role: "user", text: "传"},
                {
                  role: "assistant",
                  text: lead + `Naro 无签名 IPA 已打包上传，下载站已显示，文件校验一致。\n\n下载 Naro 构建 ${build}`,
                  work: {
                    steps: [
                      {id: `cmd-${build}-1`, kind: "command", status: "complete", text_offset: lead.length, text: `xcodebuild -scheme Naro build ${build}`},
                      {id: `cmd-${build}-2`, kind: "command", status: "complete", text_offset: lead.length, text: `curl -F file=@Naro-${build}.ipa https://example.invalid/upload`},
                    ],
                  },
                },
              ];
            }).flat();
            payload = {
              conversation,
              active: null,
              transcript: url.searchParams.get("since") === "tail-commands" ? null : {revision: "tail-commands", messages},
            };
          }
          if (payload) {
            response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
            return;
          }
        }
        if (longRunningThinkingRun && request.method === "GET") {
          const conversation = {id: longRunningThinkingRun.conversation_id, title: longRunningThinkingRun.title, last_provider: "codex", cwd: historyDevice.cwd};
          const historyMessages = Array.from({length: 14}, (_, i) => [
            {role: "user", text: `历史问题 ${i + 1}：请检查会话滚动稳定性`},
            {role: "assistant", text: `历史回复 ${i + 1}：已完成检查，内容足够长以让会话列表超过一个屏幕高度。`},
          ]).flat();
          const buildSnapshot = () => {
            const lines = Array.from({length: 14 + longRunningThinkingRun.tick * 2}, (_, i) =>
              `正在分析步骤 ${i + 1}：检查 SwiftUI 嵌套 ScrollView 的滚动位置和布局高度变化。`
            ).join("\n\n");
            const steps = [
              {id: "lrt-cmd-1", kind: "command", status: "complete", text_offset: 0, text: "git status -s"},
              {id: "lrt-think", kind: "reasoning", status: "running", text_offset: 0, text: lines},
            ];
            return {
              ...longRunningThinkingRun,
              activity: "正在思考",
              replies: [{after: null, text: "", work: {steps}}],
              follow_ups: [],
            };
          };
          let payload;
          if (endpoint === "workspace") {
            payload = {projects: [], conversations: [conversation]};
          } else if (endpoint === "activity") {
            payload = {running: [longRunningThinkingRun], finished: []};
          } else if (endpoint === "runs/" + longRunningThinkingRun.id + "/events") {
            response.writeHead(200, {"Content-Type": "text/event-stream"});
            response.write(`event: snapshot\ndata: ${JSON.stringify(buildSnapshot())}\n\n`);
            const timer = setInterval(() => {
              if (!longRunningThinkingRun) { clearInterval(timer); return; }
              longRunningThinkingRun.tick += 1;
              longRunningThinkingRun.turn_elapsed_ms += 300;
              response.write(`event: snapshot\ndata: ${JSON.stringify(buildSnapshot())}\n\n`);
            }, 300);
            response.on("close", () => clearInterval(timer));
            return;
          } else if (endpoint === "runs/" + longRunningThinkingRun.id) {
            payload = buildSnapshot();
          } else if (endpoint === "conversations/" + conversation.id) {
            payload = {
              conversation,
              active: longRunningThinkingRun,
              transcript: url.searchParams.get("since") === "long-running-thinking" ? null : {revision: "long-running-thinking", messages: historyMessages},
            };
          }
          if (payload) {
            response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
            return;
          }
        }
        if (shortOscillationRun && request.method === "GET") {
          const conversation = {id: shortOscillationRun.conversation_id, title: shortOscillationRun.title, last_provider: "antigravity", cwd: historyDevice.cwd};
          const buildSnapshot = () => {
            const steps = Array.from({length: 18}, (_, i) => ({
              id: `osc-cmd-${i}`,
              kind: i % 3 === 1 ? "tool" : "command",
              status: "complete",
              text_offset: 0,
              text: i % 3 === 1 ? `File ios/Naro/Conversation/File${i}.swift` : `git grep -n "item_${i}"`,
            }));
            steps.push({id: "osc-think", kind: "reasoning", status: "running", text_offset: 0, text: `Checking step ${shortOscillationRun.tick}`});
            return {
              ...shortOscillationRun,
              activity: "正在思考",
              replies: [{after: null, text: "", work: {steps}}],
              follow_ups: [],
            };
          };
          let payload;
          if (endpoint === "workspace") {
            payload = {projects: [], conversations: [conversation]};
          } else if (endpoint === "activity") {
            payload = {running: [shortOscillationRun], finished: []};
          } else if (endpoint.startsWith("runs/" + shortOscillationRun.id + "/images/")) {
            response.writeHead(200, {"Content-Type": "image/png"}).end(icon);
            return;
          } else if (endpoint === "runs/" + shortOscillationRun.id + "/events") {
            response.writeHead(200, {"Content-Type": "text/event-stream"});
            response.write(`event: snapshot\ndata: ${JSON.stringify(buildSnapshot())}\n\n`);
            const timer = setInterval(() => {
              if (!shortOscillationRun) { clearInterval(timer); return; }
              shortOscillationRun.tick += 1;
              shortOscillationRun.turn_elapsed_ms += 1000;
              response.write(`event: snapshot\ndata: ${JSON.stringify(buildSnapshot())}\n\n`);
            }, 1000);
            response.on("close", () => clearInterval(timer));
            return;
          } else if (endpoint === "runs/" + shortOscillationRun.id) {
            payload = buildSnapshot();
          } else if (endpoint === "conversations/" + conversation.id) {
            payload = {conversation, active: shortOscillationRun, transcript: {revision: "short-osc", messages: []}};
          }
          if (payload) {
            response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
            return;
          }
        }
        if ((longWorkFixture || thinkingStage !== null) && request.method === "GET") {
          const conversation = thinkingStage === null
            ? {id: "long-work", title: "Review work", last_provider: "codex", cwd: historyDevice.cwd}
            : {id: thinkingRun.conversation_id, title: thinkingRun.title, last_provider: "codex", cwd: historyDevice.cwd};
          const active = thinkingStage === null ? null : thinkingRun;
          let payload;
          if (endpoint === "workspace") {
            payload = {projects: [], conversations: [conversation]};
          } else if (endpoint === "activity") {
            payload = {running: active ? [active] : [], finished: []};
          } else if (active && endpoint === "runs/" + active.id + "/events") {
            response.writeHead(200, {"Content-Type": "text/event-stream"});
            response.write(`event: snapshot\ndata: ${JSON.stringify(thinkingSnapshot())}\n\n`);
            thinkingStreams.add(response);
            response.on("close", () => thinkingStreams.delete(response));
            return;
          } else if (active && endpoint === "runs/" + active.id) {
            payload = thinkingSnapshot();
          } else if (endpoint === "conversations/" + conversation.id) {
            if (active) {
              payload = {conversation, active, transcript: {revision: "thinking-scroll", messages: []}};
            } else {
              const steps = [
                {id: "summary", kind: "reasoning", text: Array.from({length: 24}, (_, i) => "Reviewing item " + (i + 1)).join("\n\n")},
                {id: "command", kind: "command", text: "echo review-complete"},
              ].map(step => ({...step, status: "complete", text_offset: 0}));
              const messages = [
                {role: "user", text: "Review these items"},
                {role: "assistant", text: "Review complete.", work: {steps}},
              ];
              payload = {conversation, active,
                transcript: url.searchParams.get("since") === "long-work" ? null : {revision: "long-work", messages}};
            }
          }
          if (payload) {
            response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(payload));
            return;
          }
        }
        if (request.method === "GET" && silentRun && serveSilentRun(endpoint, url, response)) return;
        const linkedList = request.method === "GET" && linkedListFixture && linkedListResponse(endpoint);
        if (linkedList && endpoint === "sessions/claude" && rejectNextClaudeList) {
          rejectNextClaudeList = false;
          response.writeHead(503, {"Content-Type": "application/json"}).end(JSON.stringify({error: "该电脑请求较多，请稍后重试"}));
          return;
        }
        if (linkedList) {
          response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(linkedList));
          return;
        }
        if (request.method === "GET" && usageGate && (endpoint === "usage" || endpoint.startsWith("quotas/"))) {
          heldUsage.push(endpoint);
          await usageGate;
          if (response.destroyed) return;
        }
        if (request.method === "GET" && sessionListGate &&
            /^sessions\/(codex|claude|antigravity)$/.test(url.pathname.slice((devicePath + "api/").length))) {
          await sessionListGate;
          if (response.destroyed) return;
        }
        if (request.method === "GET" && url.pathname.startsWith(previewPath) &&
            !url.pathname.startsWith(previewPath + "inline-")) {
          previewRequests++;
          if (blockPreviews) {
            response.writeHead(404, {"Content-Type": "application/json"})
              .end(JSON.stringify({error: "The test host no longer serves this image"}));
            return;
          }
        }
        if (request.method === "GET" && url.pathname.startsWith(devicePath + "api/models/")) {
          modelRequests++;
          if (modelsGate) {
            heldModels++;
            await modelsGate;
            if (response.destroyed) return;
          }
        }
        const heldSend = request.method === "POST" && sendGate && /^runs(?:\/[^/]+\/messages)?$/.test(endpoint);
        if (heldSend) {
          heldSends++;
          const rejected = await sendGate;
          if (response.destroyed) return;
          if (rejected) {
            if (endpoint.endsWith("/messages")) {
              let body = "";
              for await (const chunk of request) body += chunk;
              heldQueuedSpeed = JSON.parse(body).options?.fast_mode;
            } else {
              request.resume();
            }
            response.writeHead(400, {"Content-Type": "application/json"})
              .end(JSON.stringify({error: "The test host rejected this message"}));
            return;
          }
        }
        if (request.method === "GET" && url.pathname === codexHistoryPath && historyGate) {
          heldRevisions.push(url.searchParams.get("since") ?? "");
          await historyGate;
          if (response.destroyed) return;
        }
        if (request.method === "GET" && heldRun && historyGate &&
            (endpoint === `runs/${heldRun}` || endpoint === `runs/${heldRun}/events`)) {
          await historyGate;
          if (response.destroyed) return;
        }
        const headers = {...request.headers, host: url.host};
        if (headers.origin) headers.origin = url.origin;
        const upstream = http.request(url, {method: request.method, headers}, reply => {
          response.writeHead(reply.statusCode, reply.headers);
          if (heldSend && endpoint === "runs" && reply.statusCode < 300) {
            const chunks = [];
            reply.on("data", chunk => chunks.push(chunk));
            reply.on("end", () => {
              try { acceptedFirstSend = JSON.parse(Buffer.concat(chunks)); } catch {}
            });
          }
          reply.pipe(response);
        });
        upstream.on("error", () => { if (!response.destroyed) response.destroy(); });
        response.on("close", () => upstream.destroy());
        request.pipe(upstream);
        return;
      }
      let data;
      if (request.method === "GET" && request.url === "/fixture") {
        data = devices.map(({name, address, cwd, code}) => ({name, address, cwd, code: code()}));
      } else if (request.method === "POST" && request.url === "/second-device/enable-file-access") {
        await writeFile(devices[1].remoteFileAccess, "true");
        data = {};
      } else if (request.method === "POST" && request.url === "/second-device/enable-git-access") {
        await writeFile(devices[1].remoteGitAccess, "true");
        data = {};
      } else if (request.method === "GET" && request.url === "/history/replay") {
        data = Boolean(process.env.NARO_IOS_REPLAY_TRANSCRIPT);
      } else if (request.method === "POST" && ["/history/work/enable", "/history/work/disable"].includes(request.url)) {
        longWorkFixture = request.url.endsWith("/enable");
        data = {};
      } else if (request.method === "POST" && ["/history/tall-turn/enable", "/history/tall-turn/disable"].includes(request.url)) {
        tallTurnFixture = request.url.endsWith("/enable");
        data = {};
      } else if (request.method === "POST" && ["/history/tail-commands/enable", "/history/tail-commands/disable"].includes(request.url)) {
        tailCommandsFixture = request.url.endsWith("/enable");
        data = {};
      } else if (request.method === "POST" && request.url === "/run/short-oscillation") {
        shortOscillationRun = {
          id: "short-osc-run",
          conversation_id: "short-oscillation",
          provider: "antigravity",
          title: "界面滚动异常反馈",
          prompt: "我点击最后面的一条运行了命令，想看看，却自己往上跳了",
          images: ["shot1.png", "shot2.png"],
          turn_elapsed_ms: 54000,
          status: "running",
          tick: 1,
        };
        data = shortOscillationRun;
      } else if (request.method === "POST" && request.url === "/run/short-oscillation/clear") {
        shortOscillationRun = null;
        data = {};
      } else if (request.method === "POST" && request.url === "/run/long-running-thinking") {
        longRunningThinkingRun = {
          id: "long-running-thinking-run",
          conversation_id: "long-running-thinking",
          provider: "codex",
          title: "长会话运行中展开测试",
          prompt: "展开正在思考标签后继续流式更新",
          turn_elapsed_ms: 5000,
          status: "running",
          tick: 1,
        };
        data = longRunningThinkingRun;
      } else if (request.method === "POST" && request.url === "/run/long-running-thinking/clear") {
        longRunningThinkingRun = null;
        data = {};
      } else if (request.method === "POST" && ["/history/image-strip/enable", "/history/image-strip/disable"].includes(request.url)) {
        imageStripFixture = request.url.endsWith("/enable");
        data = {};
      } else if (request.method === "POST" && url.pathname === "/team-member/enable") {
        memberFixture = {actions: [], status: "completed", legacy: url.searchParams.get("legacy"), snapshotReads: 0,
          pendingPlan: url.searchParams.has("plan"), denseMasterTranscript: url.searchParams.has("dense-master")};
        data = {};
      } else if (request.method === "POST" && request.url === "/team-member/finish-plan-approval") {
        memberFixture?.finishPlanApproval?.();
        data = {};
      } else if (request.method === "GET" && request.url === "/team-member/snapshot-reads") {
        data = memberFixture?.snapshotReads ?? 0;
      } else if (request.method === "GET" && request.url === "/team-member/actions") {
        data = memberFixture?.actions ?? [];
      } else if (request.method === "POST" && request.url === "/team-member/disable") {
        memberFixture?.finishPlanApproval?.();
        memberFixture = undefined;
        data = {};
      } else if (request.method === "GET" && request.url === "/history/fixture") {
        data = {address: "http://127.0.0.1:" + controlPort + devicePath, code: historyDevice.code()};
      } else if (localOnly && request.method === "POST" && request.url === "/conversation-reference-fixture") {
        async function seed(provider, prompt, title, cwd = historyDevice.cwd) {
          const run = await startRun(historyDevice, {
            provider, prompt, cwd, session_id: undefined, images: [], fast_mode: undefined, reasoning_effort: "medium",
          });
          const finished = await waitFor(async () => {
            const result = await runRequest(historyDevice, "/" + run.id);
            return result.status !== "running" ? result : null;
          });
          if (finished.status !== "complete") throw new Error(finished.error);
          await hostRequest(historyDevice, "/conversations/" + run.conversation_id, {title}, "PATCH");
          return run;
        }
        const source = await seed("claude", "Record work in source", "Earlier conversation");
        const target = await seed("antigravity", "Open the current work", "Current conversation");
        await hostRequest(historyDevice, "/projects/" + target.project_id, {name: "Naro"}, "PATCH");
        const otherProject = path.join(historyDevice.deviceRoot, "我们是一家人");
        await mkdir(otherProject, {recursive: true});
        const other = await seed("claude", "改进图片预览的加载速度", "优化图片预览速度", otherProject);
        data = {address: historyDevice.address, code: historyDevice.code(), source: source.conversation_id, target,
          other_project: other.project_id};
      } else if (localOnly && request.method === "DELETE" && /^\/conversation-reference-fixture\/[a-f0-9-]+$/.test(url.pathname)) {
        await hostRequest(historyDevice, "/conversations/" + url.pathname.split("/").at(-1), undefined, "DELETE");
        data = {};
      } else if (request.method === "POST" && request.url === "/sessions/archive/fixture") {
        archiveFixture = {reads: 0, projects: 0};
        data = {address: "http://127.0.0.1:" + controlPort + devicePath, code: historyDevice.code()};
      } else if (request.method === "GET" && request.url === "/sessions/archive/reads") {
        data = archiveFixture?.reads ?? 0;
      } else if (request.method === "POST" && request.url === "/sessions/archive/clear") {
        archiveFixture = undefined;
        data = {};
      } else if (request.method === "POST" && request.url === "/attention/expired") {
        expiredAttention = {checked: false, published: false, received: false};
        data = {address: "http://127.0.0.1:" + controlPort + devicePath, code: historyDevice.code()};
      } else if (request.method === "POST" && request.url === "/attention/expired/publish") {
        await waitFor(() => expiredAttention.checked);
        expiredAttention.published = true;
        data = {};
      } else if (request.method === "GET" && request.url === "/attention/expired/received") {
        data = expiredAttention.received;
      } else if (request.method === "POST" && request.url === "/attention/expired/clear") {
        expiredAttention = undefined;
        data = {};
      } else if (localOnly && request.method === "POST" && request.url === "/sessions/management/fixture") {
        const run = await startRun(historyDevice, {
          provider: "antigravity", session_id: undefined, prompt: "Session management fixture",
          reasoning_effort: "medium", fast_mode: undefined,
        });
        const finished = await waitFor(async () => {
          const result = await runRequest(historyDevice, "/" + run.id);
          return result.status !== "running" ? result : null;
        });
        if (finished.status !== "complete") throw new Error(finished.error || "The test session failed");
        data = {address: historyDevice.address, code: historyDevice.code(), id: run.conversation_id};
      } else if (request.method === "GET" && request.url === "/sessions/sticky-projects/fixture") {
        if (!stickyProjectsControl) {
          stickyProjectsControl = http.createServer(handleRequest);
          await new Promise((resolve, reject) => {
            stickyProjectsControl.once("error", reject);
            stickyProjectsControl.listen(0, "127.0.0.1", resolve);
          });
        }
        data = {address: `http://127.0.0.1:${stickyProjectsControl.address().port}${devicePath}`, code: historyDevice.code()};
      } else if (request.method === "POST" && ["/sessions/sticky-projects/update", "/sessions/sticky-projects/reset"].includes(request.url)) {
        stickyProjectsUpdated = request.url.endsWith("/update");
        stickyProjectsRefreshServed = false;
        data = {};
      } else if (request.method === "GET" && request.url === "/sessions/sticky-projects/refreshed") {
        data = stickyProjectsRefreshServed;
      } else if (request.method === "POST" && ["/sessions/provider-logos/enable", "/sessions/provider-logos/disable"].includes(request.url)) {
        providerLogosFixture = request.url.endsWith("/enable");
        rejectNextWorkspace = providerLogosFixture;
        data = {};
      } else if (request.method === "POST" && ["/sessions/linked-fixture/enable", "/sessions/linked-fixture/disable"].includes(request.url)) {
        linkedListFixture = request.url.endsWith("/enable");
        rejectNextClaudeList = linkedListFixture;
        data = {};
      } else if (request.method === "POST" && request.url === "/sessions/hold") {
        sessionListGate ??= new Promise(resolve => { releaseSessionList = resolve; });
        data = {};
      } else if (request.method === "POST" && request.url === "/sessions/release") {
        releaseSessionList?.();
        releaseSessionList = undefined;
        sessionListGate = undefined;
        data = {};
      } else if (request.method === "GET" && request.url === "/models/count") {
        data = modelRequests;
      } else if (request.method === "GET" && request.url === "/previews/count") {
        data = previewRequests;
      } else if (request.method === "POST" && ["/previews/block", "/previews/allow"].includes(request.url)) {
        blockPreviews = request.url.endsWith("/block");
        if (!blockPreviews) await writeFile(historyDevice.remoteFileAccess, "true");
        data = {};
      } else if (request.method === "POST" && request.url === "/previews/revoke-file-access") {
        await writeFile(historyDevice.remoteFileAccess, "false");
        data = {};
      } else if (request.method === "POST" && request.url === "/models/hold") {
        heldModels = 0;
        modelsGate ??= new Promise(resolve => { releaseModels = resolve; });
        data = {};
      } else if (request.method === "GET" && request.url === "/models/held") {
        data = heldModels;
      } else if (request.method === "POST" && request.url === "/models/release") {
        releaseModels?.();
        releaseModels = undefined;
        modelsGate = undefined;
        data = {};
      } else if (request.method === "POST" && ["/history/long", "/history/long/update"].includes(request.url)) {
        const count = request.url.endsWith("/update") ? 37 : 36;
        await writeFile(path.join(historyDevice.deviceRoot, "ios-long-history"), String(count));
        await writeFile(path.join(historyDevice.cwd, "mock-rollout.jsonl"), `long history ${count}\n`);
        data = {};
      } else if (request.method === "POST" && request.url === "/history/long/clear") {
        releaseHistory?.();
        releaseHistory = undefined;
        historyGate = undefined;
        heldRun = undefined;
        await rm(path.join(historyDevice.deviceRoot, "ios-long-history"), {force: true});
        await rm(path.join(historyDevice.deviceRoot, "ios-resumed-reply-finish"), {force: true});
        await writeFile(path.join(historyDevice.cwd, "mock-rollout.jsonl"), "history\n");
        data = {};
      } else if (request.method === "POST" && url.pathname === "/history/hold") {
        heldRevisions = [];
        heldRun = url.searchParams.get("run");
        if (!historyGate) historyGate = new Promise(resolve => { releaseHistory = resolve; });
        data = {};
      } else if (request.method === "GET" && request.url === "/history/held") {
        data = heldRevisions;
      } else if (request.method === "POST" && request.url === "/usage/hold") {
        heldUsage = [];
        usageGate ??= new Promise(resolve => { releaseUsage = resolve; });
        data = {};
      } else if (request.method === "GET" && request.url === "/usage/held") {
        data = heldUsage;
      } else if (request.method === "POST" && request.url === "/usage/release") {
        releaseUsage?.();
        releaseUsage = undefined;
        usageGate = undefined;
        data = {};
      } else if (request.method === "POST" && request.url === "/send/hold") {
        heldSends = 0;
        heldQueuedSpeed = undefined;
        acceptedFirstSend = undefined;
        sendGate ??= new Promise(resolve => { releaseSend = resolve; });
        data = {};
      } else if (request.method === "GET" && request.url === "/send/held") {
        data = heldSends;
      } else if (request.method === "GET" && request.url === "/send/accepted-first") {
        data = acceptedFirstSend ?? null;
      } else if (request.method === "GET" && request.url === "/send/queued-speed") {
        data = heldQueuedSpeed ?? null;
      } else if (request.method === "POST" && (request.url === "/send/reject" || request.url === "/send/accept")) {
        releaseSend?.(request.url === "/send/reject");
        releaseSend = undefined;
        sendGate = undefined;
        data = {};
      } else if (request.method === "POST" && ["/history/release", "/history/update-and-release"].includes(request.url)) {
        if (request.url === "/history/update-and-release") {
          await writeFile(path.join(historyDevice.cwd, "mock-rollout.jsonl"), "history\nexternal update\n");
        }
        releaseHistory?.();
        releaseHistory = undefined;
        historyGate = undefined;
        heldRun = undefined;
        data = {};
      } else if (request.method === "POST" && request.url === "/history/external-final") {
        await writeFile(path.join(historyDevice.cwd, "mock-rollout.jsonl"), "history\nexternal update\nexternal final answer\n");
        data = {};
      } else if (request.method === "POST" && ["/silent-run/snapshot", "/silent-run/history"].includes(request.url)) {
        const result = request.url.split("/").at(-1);
        silentRun = {id: "silent-" + result, result, ended: false};
        data = {id: silentRun.id};
      } else if (request.method === "POST" && request.url === "/silent-run/finish") {
        silentRun.ended = true;
        data = {};
      } else if (request.method === "POST" && request.url === "/silent-run/publish") {
        silentRun.published = true;
        data = {};
      } else if (request.method === "POST" && request.url === "/silent-run/clear") {
        silentRun = undefined;
        data = {};
      } else if (request.method === "POST" && request.url === "/run") {
        data = await startRun(devices[0]);
      } else if (request.method === "POST" && /^\/run\/[0-9a-f-]+\/stop$/.test(url.pathname)) {
        const id = url.pathname.split("/")[2];
        await runRequest(devices[0], `/${id}/stop`, {});
        await waitFor(async () => (await runRequest(devices[0], `/${id}`)).status === "stopped");
        data = {};
      } else if (request.method === "POST" && /^\/run\/[0-9a-f-]+\/queue$/.test(url.pathname)) {
        const id = url.pathname.split("/")[2];
        await runRequest(devices[0], `/${id}/messages`, {mode: "queue", prompt: "Keep the parked follow-up", images: []});
        data = {};
      } else if (request.method === "POST" && request.url === "/run/attention-reply") {
        data = await startRun(devices[0], {prompt: "Reply while the sidebar is open"});
      } else if (request.method === "POST" && request.url === "/run/attention-error") {
        data = await startRun(devices[0], {prompt: "fail this conversation"});
      } else if (request.method === "POST" && request.url === "/run/thinking-scroll") {
        thinkingStage = 0;
        data = thinkingRun;
      } else if (request.method === "POST" && /^\/thinking-scroll\/[1-3]$/.test(url.pathname)) {
        thinkingStage = Number(url.pathname.split("/").at(-1));
        for (const stream of thinkingStreams) stream.write(`event: snapshot\ndata: ${JSON.stringify(thinkingSnapshot())}\n\n`);
        data = {};
      } else if (request.method === "POST" && request.url === "/thinking-scroll/clear") {
        thinkingStage = null;
        for (const stream of thinkingStreams) stream.end();
        data = {};
      } else if (request.method === "POST" && request.url === "/run/long-code") {
        await Promise.all(["ios-long-code-stage", "ios-long-code-ready", "ios-long-code-slow"].map(name =>
          rm(path.join(devices[0].deviceRoot, name), {force: true})));
        data = await startRun(devices[0], {prompt: "stream a long fenced prompt"});
      } else if (request.method === "POST" && /^\/long-code\/stage\/[1-4]$/.test(url.pathname)) {
        const stage = url.pathname.split("/").at(-1);
        const writeStage = () => writeFile(path.join(devices[0].deviceRoot, "ios-long-code-stage"), stage);
        const wait = Math.min(5000, Math.max(0, Number(url.searchParams.get("delay_ms")) || 0));
        if (wait) setTimeout(() => { void writeStage().catch(() => {}); }, wait).unref();
        else await writeStage();
        data = {};
      } else if (request.method === "POST" && request.url === "/long-code/slow") {
        await writeFile(path.join(devices[0].deviceRoot, "ios-long-code-slow"), "");
        data = {};
      } else if (request.method === "GET" && request.url === "/long-code/ready") {
        data = Number(await readFile(path.join(devices[0].deviceRoot, "ios-long-code-ready"), "utf8").catch(() => "0"));
      } else if (request.method === "POST" && ["/run/antigravity-file", "/run/antigravity-approval"].includes(request.url)) {
        data = await startRun(devices[0], {
          provider: "antigravity", fast_mode: null, permission_mode: "accept-edits",
          prompt: request.url === "/run/antigravity-file" ? "Read the desktop file" : "Check the Git status",
        });
      } else if (request.method === "POST" && request.url === "/delta") {
        await writeFile(path.join(devices[0].deviceRoot, "codex-stream-next"), "");
        data = {};
      } else if (request.method === "POST" &&
                 ["/ios-short-reply-first", "/ios-short-reply-second", "/ios-short-reply-finish", "/ios-resumed-reply-finish"].includes(url.pathname)) {
        await writeFile(path.join(devices[0].deviceRoot, url.pathname.slice(1)), "");
        data = {};
      } else {
        response.writeHead(404).end();
        return;
      }
      response.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(data));
    } catch (error) {
      response.writeHead(500).end(String(error));
    }
  };
  control = http.createServer(handleRequest);
  await new Promise((resolve, reject) => {
    control.once("error", reject);
    control.listen(controlPort, "127.0.0.1", resolve);
  });

  const test = launch("xcodebuild", [
    "-project", path.join(root, "ios/Naro.xcodeproj"),
    "-scheme", "Naro", "-destination", destination,
    "-derivedDataPath", process.env.NARO_IOS_SMOKE_BUILD_DIR ?? path.join(root, "ios/build"),
    "-parallel-testing-enabled", "NO",
    ...(process.env.NARO_IOS_TEST_SUITE ?? "NaroUITests").split(",").map(suite => "-only-testing:" + suite.trim()), "test",
  ], {TEST_RUNNER_NARO_IOS_FIXTURE_PORT: String(controlPort)});
  process.exitCode = await new Promise((resolve, reject) => {
    test.once("error", reject);
    test.once("exit", (code) => resolve(code ?? 1));
  });
}

try {
  await start();
} finally {
  releaseSessionList?.();
  releaseHistory?.();
  releaseSend?.();
  releaseModels?.();
  releaseUsage?.();
  control?.close();
  stickyProjectsControl?.close();
  await Promise.all([...children].map(child => new Promise(resolve => {
    if (child.exitCode !== null || child.signalCode !== null) return resolve();
    child.once("exit", resolve);
    child.kill();
  })));
  await rm(temporary, {recursive: true, force: true});
}
