import {spawn} from "node:child_process";
import {randomUUID} from "node:crypto";
import {mkdir} from "node:fs/promises";
import http from "node:http";
import path from "node:path";
import {fileURLToPath} from "node:url";

// Normal conversation helper fixture only. No CLI, host scheduler, relay or model runs.
const root = fileURLToPath(new URL("../../", import.meta.url));
const port = 19745;
const address = `http://127.0.0.1:${port}/`;
const cwd = "/tmp/naro-conversation-helper-fixture";
const build = path.join(root, "ios/build/conversation-helpers-ui");
let requests, operations, privacyMode, collaborations, runRequests, helperActions, normalRuns, holdHelpers, heldHelpers, savedHelperProfiles, modelsUnavailable, pairingToken;

function helperRecord() {
  const profile = {id: "profile-one", name: "", provider: "claude", model: null, reasoning_effort: null, fast_mode: null, permission_mode: null, read_only: true, purpose: ""};
  return {id: "conversation-collaboration", parent_run_id: "prior-parent", parent_provider: "codex", parent_session_id: "ordinary-codex", cwd,
    scope: "turn", status: "waiting_approval", revision: 5, authorization: {enabled: false, scope: "turn", profiles: [profile], max_helpers: 3, max_attempts: 6, timeout_seconds: 900},
    helpers: [{id: "helper-one", profile, goal: "Inspect the native conversation contract", scope: "ios only", constraints: "Preserve existing scrolling", context: "Isolated public source material", allowed_actions: ["read"], expected_return: "Source findings", assignment_reason: "Independent native inspection",
      status: "waiting_approval", session_id: "conversation-helper-session", run_id: "conversation-helper-run", output: "Authoritative helper result for the selected native session", error: null, reported_model: null, model_source: null,
      work: {steps: [{id: "read-one", kind: "command", text: "swiftc -typecheck", status: "complete", exit_code: 0}], agents: []},
      approval: {id: "helper-approval", title: "Approve isolated native check", details: "swiftc -typecheck", options: [
        {id: "allow-helper-once", kind: "allow_once", label: "Allow once"}, {id: "allow-helper-always", kind: "allow_always", label: "Always allow"},
        {id: "reject-helper-once", kind: "reject_once", label: "Reject once"}]}, question: null, delivery: "next_turn", attempts: [{id: "helper-attempt", run_id: "conversation-helper-run", session_id: "conversation-helper-session", status: "running", requested_options: {model: null, reasoning_effort: null, fast_mode: null, permission_mode: null}, effective_options: {model: "cli-claude-one", permission_mode: "read-only-native"},
          output: "Native helper attempt output", reported_model: null, model_source: null, baseline_id: "helper-baseline", snapshot_id: "helper-snapshot", changes: [{path: "ios/Flow.swift", before: "before", after: "after", kind: "modified"}], verification: [{source: "cli_tool_event", description: "Swift type fixture", result: "passed", exit_code: 0}], unverified: ["Real model not invoked"], work: {agents: [{id: "conversation-child", name: "Hidden native child", status: "complete"}]}}]}], events: [{id: "helper-event", message: "Read-only materials isolated"}], launch_count: 1, attempt_count: 1, token_usage: null, cost: null, error: null};
}

const permissionModes = provider => [
  {id: "native-review", label: "Native review", description: `${provider} CLI asks for this turn`},
  {id: "bypass-all", label: "Bypass all", description: "Unbounded native access"},
  {id: "unknown-mode", label: "Unknown native mode", description: "No host adapter compatibility"},
];
const catalog = provider => ({models: [
  {id: `cli-${provider}-one`, label: "Catalog One", reasoning_efforts: [{id: "deep", label: "Deep"}, {id: "shared", label: "Shared"}], default_reasoning_effort: "shared", fast_mode: true, default_fast_mode: false},
  {id: `cli-${provider}-two`, label: "Catalog Two", reasoning_efforts: [{id: "shared", label: "Shared"}], fast_mode: false},
  {id: "default", label: "Default alias"},
  ...(provider === "claude" ? [
    {id: "claude-opus-5-5", label: "claude-opus-5-5"},
    {id: "company/claude-opus-5-5", label: "Company Opus QA"},
  ] : []),
], default_model: `cli-${provider}-two`, permission_modes: permissionModes(provider)});

function reset() {
  requests = []; operations = new Map(); privacyMode = "allowed"; modelsUnavailable = false; pairingToken = "helper-fixture-" + randomUUID();
  collaborations = [helperRecord(), {...helperRecord(), id: "unrelated-collaboration", parent_session_id: "unrelated-session", helpers: [{...helperRecord().helpers[0], id: "unrelated-helper", output: "Unrelated session result must not appear"}]}];
  runRequests = []; helperActions = []; normalRuns = new Map(); holdHelpers = false; savedHelperProfiles = [];
  for (const held of heldHelpers ?? []) if (!held.response.destroyed) json(held.response, {error: "Fixture reset"}, 409);
  heldHelpers = [];
}
reset();

function json(response, data, status = 200, extra = {}) {
  response.writeHead(status, {"Content-Type": "application/json", ...extra}).end(JSON.stringify(data));
}

async function body(request) {
  const chunks = [];
  for await (const chunk of request) chunks.push(chunk);
  return chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf8")) : {};
}

const server = http.createServer(async (request, response) => {
  try {
    const url = new URL(request.url, address);
    const method = request.method;
    const endpoint = url.pathname;
    if (endpoint === "/fixture/reset") { reset(); return json(response, {}); }
    if (endpoint === "/fixture") return json(response, {address, code: "12345678", cwd});
    if (endpoint === "/fixture/record") return json(response, {requests, collaborations, runRequests, helperActions});
    if (endpoint === "/fixture/helpers/model") {
      const payload = await body(request);
      const helper = collaborations[0].helpers[0];
      helper.reported_model = payload.reported_model ?? null;
      helper.profile.model = payload.model ?? null;
      collaborations[0].revision++;
      return json(response, {});
    }
    if (endpoint === "/fixture/models/unavailable") { modelsUnavailable = true; return json(response, {}); }
    if (endpoint === "/fixture/helpers/hold") { holdHelpers = true; return json(response, {}); }
    if (endpoint === "/fixture/helpers/held") return json(response, {count: heldHelpers.length});
    if (endpoint === "/fixture/helpers/release") { holdHelpers = false; for (const held of heldHelpers.splice(0)) if (!held.response.destroyed) json(held.response, held.data); return json(response, {}); }
    if (endpoint === "/fixture/helpers/question") {
      const helper = collaborations[0].helpers[0]; helper.approval = null; helper.status = "waiting_question";
      helper.question = {id: "helper-question", questions: [{id: "target", header: "Validation target", text: "Choose native validation", multiple: false, allow_custom: true, options: [{label: "Simulator", description: "Dedicated QA simulator"}, {label: "Device", description: "No physical install"}]}]};
      collaborations[0].status = "waiting_question"; collaborations[0].revision++; return json(response, {});
    }
    if (endpoint === "/fixture/helpers/stop-unconfirmed") { collaborations[0].status = "stop_unconfirmed"; collaborations[0].authorization.enabled = false; collaborations[0].revision++; return json(response, {}); }
    if (endpoint === "/fixture/helpers/restart") { collaborations[0].status = "needs_reconcile"; collaborations[0].authorization.enabled = false; collaborations[0].revision++; return json(response, {}); }
    if (endpoint === "/fixture/privacy/mutation") { privacyMode = "mutation"; return json(response, {}); }
    if (endpoint === "/api/pair") {
      const payload = await body(request);
      if (payload.code !== "12345678") return json(response, {error: "Bad fixture code"}, 403);
      return json(response, {name: "Naro conversation helper fixture", local: true, online: true}, 200, {"Set-Cookie": `narolink=${pairingToken}; Path=/; Max-Age=7200; HttpOnly; SameSite=Strict`});
    }
    if (endpoint === "/api/access") return json(response, {name: "Naro conversation helper fixture", local: true, online: true, paired: true});
    if (endpoint.startsWith("/api/")) requests.push({method, endpoint, query: url.search});
    if (endpoint === "/api/activity") return json(response, {running: [{id: "conversation-helper-run", provider: "claude", session_id: "conversation-helper-session", title: "Hidden active conversation helper"}], finished: [...normalRuns.values()], remote_file_access: true, remote_git_access: true});
    if (endpoint.match(/^\/api\/permissions\//)) return json(response, "bypass-all");
    const history = endpoint.match(/^\/api\/sessions\/(codex|claude|antigravity)\/([^/]+)$/);
    if (history) return json(response, {session: {id: history[2], provider: history[1], title: "Visible ordinary session", cwd}, transcript: {revision: "fixture-history", messages: [{role: "user", text: "Continue native conversation"}, {role: "assistant", text: "Normal native conversation remains the main path"}]}, active: null});
    const models = endpoint.match(/^\/api\/models\/(codex|claude|antigravity)$/);
    if (models) return modelsUnavailable ? json(response, {error: "Model catalog intentionally unavailable"}, 503) : json(response, catalog(models[1]));
    const sessions = endpoint.match(/^\/api\/sessions\/(codex|claude|antigravity)$/);
    if (sessions) {
      const provider = sessions[1];
      return json(response, {sessions: [
        ...(provider === "claude" ? [{id: "conversation-helper-session", provider, title: "Hidden conversation helper", cwd, updated: 1800000010}, {id: "conversation-child", provider, title: "Hidden conversation child", cwd, updated: 1800000010}] : []),
        {id: "ordinary-" + provider, provider, title: "Visible ordinary session", cwd, updated: 1800000000}], projects: [], native_sessions: []});
    }
    const helperEndpoint = endpoint.startsWith("/api/collaborations") || endpoint === "/api/collaboration-capabilities" || endpoint === "/api/helper-options-capabilities" || endpoint === "/api/helper-profiles";
    if (helperEndpoint && (privacyMode === "forbidden" || privacyMode === "mutation" && method === "POST")) {
      privacyMode = "forbidden";
      return json(response, {error: "Helper privacy access revoked", code: "remote_file_access_disabled"}, 403);
    }
    if (endpoint === "/api/helper-options-capabilities") return json(response, {
      permission_modes: ["claude", "codex", "antigravity"].flatMap(provider => permissionModes(provider).map(mode => ({...mode, provider,
        compatible: mode.id === "native-review", reason: mode.id === "native-review" ? null : mode.id === "bypass-all" ? "Unbounded approval is forbidden" : "Unknown adapter mode is incompatible"}))),
    });
    if (endpoint === "/api/helper-profiles" && method === "GET") return json(response, savedHelperProfiles);
    if (endpoint === "/api/helper-profiles" && method === "POST") {
      const payload = await body(request);
      if (!/^[0-9a-f-]{36}$/i.test(payload.operation_id ?? "") || !payload.profile?.provider || "scope" in payload.profile || "enabled" in payload.profile) return json(response, {error: "Profile preference only, not authorization"}, 400);
      const profile = {...payload.profile, id: payload.profile.id || randomUUID()};
      savedHelperProfiles = savedHelperProfiles.filter(p => p.id !== profile.id).concat([profile]);
      return json(response, profile);
    }
    if (endpoint === "/api/collaboration-capabilities") return json(response, {
      engines: ["claude", "codex", "antigravity"].map(provider => ({provider, can_call_helpers: provider !== "antigravity", can_be_helper: true, read_only: provider !== "antigravity", reason: provider === "antigravity" ? "Caller tools not verified; read-only unavailable" : "Real host bridge capability"})),
      limits: {max_helpers: 6, max_attempts: 12, concurrency: 1, timeout_seconds: 1800},
    });
    if (endpoint === "/api/collaborations" && method === "GET") {
      if (holdHelpers) { heldHelpers.push({response, data: structuredClone(collaborations)}); return; }
      return json(response, collaborations);
    }
    if (endpoint.startsWith("/api/collaborations/") && endpoint.endsWith("/actions") && method === "POST") {
      const payload = await body(request);
      const current = collaborations.find(item => item.id === endpoint.split("/")[3]);
      if (!current || !/^[0-9a-f-]{36}$/i.test(payload.operation_id ?? "")) return json(response, {error: "Valid collaboration and operation UUID required"}, 400);
      helperActions.push({endpoint, payload});
      const fingerprint = JSON.stringify(payload);
      const previous = operations.get(payload.operation_id);
      if (previous) return previous.fingerprint === fingerprint ? json(response, previous.result) : json(response, {error: "Operation payload conflict"}, 409);
      const helper = current.helpers.find(item => item.id === payload.helper_id);
      if (payload.action === "approve") {
        if (!helper?.approval || helper.approval.id !== payload.approval_id) return json(response, {error: "Native approval changed"}, 409);
        if (payload.option_id && !helper.approval.options.some(o => o.id === payload.option_id && ["allow_once", "reject_once"].includes(o.kind))) return json(response, {error: "Persistent approval forbidden"}, 400);
        helper.approval = null; helper.status = "running"; current.status = "running";
      } else if (payload.action === "answer") {
        if (!helper?.question || helper.question.id !== payload.question_id || payload.allow != null || payload.option_id != null) return json(response, {error: "Question does not authorize tools"}, 400);
        helper.question = null; helper.status = "running"; current.status = "running";
      } else if (payload.action === "stop") {
        current.status = "stopped"; current.authorization.enabled = false; current.helpers.forEach(h => {h.status = "stopped"; h.approval = null; h.question = null; h.delivery = "stopped";});
      } else if (payload.action === "stop_helper") {
        if (!helper) return json(response, {error: "Unknown helper"}, 400);
        helper.status = "stopped"; helper.delivery = "stopped"; helper.approval = null; helper.question = null;
      } else if (payload.action === "reconcile") {
        if (!payload.text?.trim()) return json(response, {error: "Manual check text required"}, 400);
        current.status = "stopped"; current.authorization.enabled = false;
      } else return json(response, {error: "No client dispatch allowed"}, 400);
      current.revision++;
      operations.set(payload.operation_id, {fingerprint, result: structuredClone(current)});
      return json(response, current);
    }
    if (endpoint === "/api/runs" && method === "POST") {
      const payload = await body(request); runRequests.push(payload);
      if (!request.headers.cookie?.includes("narolink=helper-fixture") || !request.headers.origin) return json(response, {error: "Pairing transport required"}, 403);
      if (payload.collaboration?.enabled !== false && payload.collaboration != null) {
        const authorization = payload.collaboration;
        if (!authorization.profiles?.length || !["turn", "session"].includes(authorization.scope)) return json(response, {error: "Optional normal-run authorization required"}, 400);
        for (const profile of authorization.profiles) {
          if ("role" in profile || "capabilities" in profile || "permission" in profile || profile.model != null && !catalog(profile.provider).models.some(m => m.id === profile.model) || profile.permission_mode === "bypass-all") return json(response, {error: "Invalid helper options"}, 400);
        }
      }
      if (payload.collaboration?.enabled === false) collaborations.filter(c => c.parent_session_id === payload.session_id).forEach(c => {c.authorization.enabled = false; c.status = "stopped"; c.revision++;});
      const id = "ordinary-run-" + runRequests.length;
      const run = {id, provider: payload.provider, session_id: payload.session_id ?? "new-ordinary-session", status: "complete", title: "Normal native send", prompt: payload.prompt, model: payload.model, cwd: payload.cwd, client_message_id: payload.client_message_id, replies: [{text: "Normal run completed without creating a team", work: {}}], follow_ups: [], approval: null, question: null};
      normalRuns.set(id, run);
      if (payload.collaboration?.enabled === true) collaborations.unshift({...helperRecord(), id: "authorized-" + id, parent_run_id: id, parent_session_id: run.session_id, helpers: [], status: "parent_finished", scope: payload.collaboration.scope, authorization: payload.collaboration});
      return json(response, run);
    }
    if (endpoint.startsWith("/api/runs/") && method === "GET") {
      const run = normalRuns.get(endpoint.split("/")[3]);
      if (!run) return json(response, {error: "Unknown run"}, 404);
      if (endpoint.endsWith("/events")) { response.writeHead(200, {"Content-Type": "text/event-stream"}); response.end("event: snapshot\ndata: " + JSON.stringify(run) + "\n\n"); return; }
      return json(response, run);
    }
    return json(response, {error: `Unsupported fixture route: ${method} ${endpoint}`}, 404);
  } catch (error) { if (!response.destroyed) json(response, {error: String(error)}, 500); }
});
await new Promise((resolve, reject) => { server.once("error", reject); server.listen(port, "127.0.0.1", resolve); });
console.log(`Naro conversation helper contract fixture: ${address}`);
await mkdir(build, {recursive: true});
if (process.env.NARO_HELPERS_FIXTURE_ONLY === "1") {
  process.on("SIGTERM", () => server.close());
} else {
  const destination = process.argv[2] ?? "platform=iOS Simulator,name=Naro Smart Teams QA,OS=27.2";
  const tests = (process.env.NARO_IOS_HELPER_TEST_SUITE ?? "NaroUITests/ConversationHelpersUITests").split(",");
  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  const artifacts = path.join(build, "artifacts", stamp);
  const result = path.join(artifacts, "tests.xcresult");
  await mkdir(artifacts, {recursive: true});
  const child = spawn("xcodebuild", ["-project", path.join(root, "ios/Naro.xcodeproj"), "-scheme", "Naro", "-destination", destination,
    "-derivedDataPath", build, ...(result ? ["-resultBundlePath", result] : []),
    "-parallel-testing-enabled", "NO", ...tests.map(test => "-only-testing:" + test), "test"], {stdio: "inherit"});
  try {
    process.exitCode = await new Promise((resolve, reject) => { child.once("error", reject); child.once("exit", code => resolve(code ?? 1)); });
    if (result) {
      const output = path.resolve(artifacts, "attachments");
      const exporter = spawn("xcrun", ["xcresulttool", "export", "attachments", "--path", result, "--output-path", output], {stdio: "inherit"});
      const code = await new Promise((resolve, reject) => { exporter.once("error", reject); exporter.once("exit", code => resolve(code ?? 1)); });
      if (code !== 0) process.exitCode ||= code;
      console.log(`Naro UI result: ${result}\nNaro UI attachments: ${output}`);
    }
  } finally { server.close(); }
}
