// Rust host + actual advertised stdio MCP bridge + deterministic MOCK native CLIs.
// Not vendor/account-backed model acceptance. No inference, installation or user config writes.
// Run after compiling the host: node tests/conversation-helpers-e2e.mjs [host-binary] [--filter=substring]
// Each request/case and the complete suite are bounded. Failures are collected, never silently skipped.
import assert from 'node:assert/strict';
import {spawn, execFileSync} from 'node:child_process';
import {createHmac, randomUUID} from 'node:crypto';
import {copyFile, mkdtemp, mkdir, readFile, realpath, writeFile, access} from 'node:fs/promises';
import net from 'node:net';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {MODEL, REPORTED_MODEL, TOOLS, PARENT_MARKER, advertisedBridge} from './conversation-helpers-mock-cli.mjs';

const flags = process.argv.slice(2);
const filter = flags.find(value => value.startsWith('--filter='))?.slice(9);
const binary = path.resolve(flags.find(value => !value.startsWith('--')) ||
  fileURLToPath(new URL('../desktop/target/debug/narolink', import.meta.url)));
const root = await realpath(await mkdtemp(path.join(os.tmpdir(), 'naro-conversation-helpers-mock-')));
const state = path.join(root, 'state');
const homes = {claude: path.join(root, 'claude'), codex: path.join(root, 'codex')};
const fixture = fileURLToPath(new URL('./conversation-helpers-mock-cli.mjs', import.meta.url));
const codexFixture = path.join(root, 'conversation-helpers-codex-mock.mjs');
for (const directory of [state, ...Object.values(homes)]) {
  await mkdir(directory); await mkdir(path.join(directory, 'control'));
}
await copyFile(fixture, codexFixture);
// Obsolete team data is inert: startup must neither read/migrate it nor require
// it to be valid. Never touch a user's actual data; this sentinel is isolated.
const obsoleteDirectory = path.join(state, 'smart-teams');
const obsoletePayload = 'UNRELATED_OLD_TEAM_DATA_MUST_REMAIN_UNTOUCHED';
await mkdir(obsoleteDirectory);
await writeFile(path.join(obsoleteDirectory, 'teams.sqlite3'), obsoletePayload);
await writeFile(path.join(homes.codex, 'models_cache.json'), JSON.stringify({models: [{slug: MODEL,
  display_name: 'MOCK helper model', context_window: 100000, tool_mode: 'must-be-removed',
  experimental_supported_tools: ['must-be-removed']}]}));
const listener = net.createServer();
await new Promise(resolve => listener.listen(0, '127.0.0.1', resolve));
const port = listener.address().port;
await new Promise(resolve => listener.close(resolve));
const origin = 'http://127.0.0.1:' + port;
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
const terminal = helper => ['completed', 'failed', 'stopped', 'stop_unconfirmed', 'needs_reconcile'].includes(helper.status);
function stopNative(pid) {
  // A process may already have exited on stdin EOF when the host stopped. Some
  // macOS sandboxes return EPERM, not ESRCH, for an absent negative process group.
  try { process.kill(pid, 0); } catch (error) { if (error.code === 'ESRCH') return; throw error; }
  // Do not signal a PID that has been recycled since the protocol capture.
  let command;
  try { command = execFileSync('ps', ['-p', String(pid), '-o', 'command='], {encoding: 'utf8', timeout: 1000}); }
  catch (error) { if (error.status === 1) return; throw error; }
  if (!command.includes(fixture) && !command.includes(codexFixture)) return;
  try { process.kill(-pid, 'SIGKILL'); } catch (error) {
    if (!['ESRCH', 'EPERM'].includes(error.code)) throw error;
    try { process.kill(pid, 'SIGKILL'); } catch (direct) { if (direct.code !== 'ESRCH') throw direct; }
  }
}
const parentText = snapshot => snapshot.replies.map(reply => reply.text).join('\n');
const checks = [];
const report = {kind: 'MOCK_NATIVE_PROTOCOL_WITH_REAL_RUST_MCP_BRIDGE_NOT_VENDOR_INFERENCE', root, binary, checks,
  limitations: ['Paired remote relay file/Git privacy gating is not simulated; local auth, route isolation and helper-owned endpoint auth are tested.']};
let app, launchError, cookie = '', stderr = '', suiteTimedOut = false;
const environment = {...process.env, CLAUDECODE: '', NAROLINK_STATE_DIR: state, NAROLINK_PORT: String(port),
  NAROLINK_CLAUDE_CLI: fixture, NAROLINK_CODEX_CLI: codexFixture,
  NAROLINK_AGY_CLI: path.join(root, 'intentionally-disabled-antigravity'),
  CLAUDE_CONFIG_DIR: homes.claude, CODEX_HOME: homes.codex, NARO_HELPERS_MOCK: '1',
  NAROLINK_RELAY_URL: '', NAROLINK_RELAY_TOKEN: ''};
// Do not inherit a capability accidentally supplied by the outer harness.
delete environment.NARO_COLLABORATION_CONNECTION_FILE;
delete environment.NARO_COLLABORATION_TOKEN;
const suiteTimer = setTimeout(() => {
  suiteTimedOut = true; app?.kill('SIGKILL');
}, Number(process.env.NARO_HELPERS_MOCK_TIMEOUT_MS || 240000));
async function save() {
  await writeFile(path.join(root, 'report.json'), JSON.stringify(report, null, 2));
  await writeFile(path.join(root, 'stderr.log'), stderr);
}
async function raw(route, body, headers = {}) {
  const response = await fetch(origin + '/api' + route, {method: body === undefined ? 'GET' : 'POST',
    signal: AbortSignal.timeout(6000), headers: {Origin: origin, Cookie: cookie,
      ...(body === undefined ? {} : {'Content-Type': 'application/json'}), ...headers},
    body: body === undefined ? undefined : JSON.stringify(body)});
  const text = await response.text();
  let data; try { data = JSON.parse(text); } catch { data = text; }
  return {status: response.status, data};
}
async function foreignHostToolStatus(body) {
  // Undici/fetch deliberately ignores Host overrides, so use the HTTP client
  // for this boundary probe rather than accidentally re-testing loopback auth.
  return new Promise((resolve, reject) => {
    const request = http.request(origin + '/api/local/collaboration-tools', {method: 'POST',
      headers: {Host: 'foreign.invalid', Origin: origin, 'Content-Type': 'application/json'}}, response => {
      response.resume(); response.once('end', () => resolve(response.statusCode));
    });
    request.setTimeout(6000, () => request.destroy(Error('Foreign-host boundary probe timed out')));
    request.once('error', reject); request.end(JSON.stringify(body));
  });
}
async function api(route, body) {
  const result = await raw(route, body);
  assert.equal(result.status, 200, route + ' ' + JSON.stringify(result)); return result.data;
}
function startHost() {
  launchError = null;
  app = spawn(binary, ['--web-only'], {env: environment, stdio: ['ignore', 'ignore', 'pipe']});
  app.once('error', error => { launchError = error; });
  app.stderr.on('data', chunk => { stderr += chunk; });
}
async function stopHost() {
  if (!app?.pid || app.exitCode !== null || app.signalCode) return;
  const process_ = app;
  const done = new Promise(resolve => process_.once('exit', resolve));
  process_.kill('SIGTERM'); const force = setTimeout(() => process_.kill('SIGKILL'), 3000);
  await done; clearTimeout(force);
}
async function ready() {
  for (let index = 0; index < 120; index++) {
    if (launchError) throw launchError;
    assert.ok(app.exitCode === null && !app.signalCode, 'Rust host exited during startup');
    try { if ((await raw('/access')).status === 200) return; } catch {}
    await delay(50);
  }
  throw Error('Rust host failed to become ready within 6 seconds');
}
async function pair() {
  // This isolated browser pairing key is not an MCP capability. Native parent
  // tools are accessible exclusively through passed MCP configuration and stdio.
  const key = await readFile(path.join(state, 'pairing.key'));
  const code = String(createHmac('sha256', key).update('pair:' + Math.floor(Date.now() / 300000))
    .digest().readBigUInt64BE() % 100000000n).padStart(8, '0');
  const response = await fetch(origin + '/api/pair', {method: 'POST', signal: AbortSignal.timeout(6000),
    headers: {Origin: origin, 'Content-Type': 'application/json'}, body: JSON.stringify({code})});
  assert.equal(response.status, 200, 'Isolated browser pairing failed');
  cookie = response.headers.get('set-cookie').split(';')[0];
}
async function records() {
  const rows = [];
  for (const home of Object.values(homes)) {
    let text = ''; try { text = await readFile(path.join(home, 'native-capture.jsonl'), 'utf8'); } catch (error) {
      if (error.code !== 'ENOENT') throw error;
    }
    for (const line of text.split('\n').filter(Boolean)) {
      try { rows.push(JSON.parse(line)); } catch { /* Ignore a single append currently in flight. */ }
    }
  }
  return rows.sort((a, b) => a.at - b.at);
}
async function until(description, read, predicate, milliseconds = 18000) {
  const deadline = Date.now() + milliseconds; let value;
  while (Date.now() < deadline) {
    assert.ok(!suiteTimedOut, 'Bounded MOCK suite exceeded its time budget');
    value = await read(); if (predicate(value)) return value; await delay(45);
  }
  const summary = Array.isArray(value) ? value.map(row => ({kind: row.kind, role: row.role, status: row.status})) : value;
  throw Error(description + ' timed out: ' + JSON.stringify(summary));
}
async function workspace() {
  const cwd = path.join(root, 'workspace-' + randomUUID()); await mkdir(cwd);
  execFileSync('git', ['init', '-q', cwd], {timeout: 3000});
  await writeFile(path.join(cwd, 'source.txt'), 'original\n'); return cwd;
}
function profile(provider, selected = false, readOnly = true) {
  return {id: randomUUID(), name: 'Bounded ' + provider, provider,
    model: selected ? MODEL : null, reasoning_effort: selected ? (provider === 'codex' ? 'low' : 'high') : null,
    fast_mode: selected ? provider !== 'codex' : null, permission_mode: null, read_only: readOnly,
    purpose: 'Independent concrete fixture evidence, not a planner or classifier'};
}
function authorization(profiles, extra = {}) {
  return {scope: 'turn', profiles, max_helpers: 3, max_attempts: 6, timeout_seconds: 60, ...extra};
}
async function run(provider, action, options = {}) {
  const case_id = options.case_id || randomUUID(), nonce = options.nonce || randomUUID();
  const scenario = {case_id, action, nonce, ...options.scenario};
  const cwd = options.cwd || await workspace();
  const request = {provider, cwd, prompt: PARENT_MARKER + JSON.stringify(scenario),
    ...(options.session_id ? {session_id: options.session_id} : {}), ...options.request};
  if (options.authorization) request.collaboration = options.authorization;
  const summary = await api('/runs', request);
  return {summary, case_id, nonce, cwd, provider, request};
}
const snapshot = run => api('/runs/' + run.summary.id);
async function finished(run) {
  const result = await until('Parent native completion', () => snapshot(run), value => value.status !== 'running');
  assert.equal(result.status, 'complete', JSON.stringify({status: result.status, error: result.error, replies: result.replies}));
  return result;
}
async function collaboration(run, predicate = () => true) {
  return until('Collaboration state for parent run', () => api('/collaborations?run_id=' + run.summary.id),
    values => values.length === 1 && predicate(values[0])).then(values => values[0]);
}
async function control(run, name, provider = run.provider) {
  await writeFile(path.join(homes[provider], 'control', run.case_id + '-' + name), 'release\n');
}
async function frame(run, predicate, milliseconds) {
  return until('Native fixture protocol evidence', async () => (await records()).filter(row => row.case_id === run.case_id),
    rows => rows.some(predicate), milliseconds).then(rows => rows.find(predicate));
}
const action = (record, request) => api('/collaborations/' + record.id + '/actions', {operation_id: randomUUID(), ...request});
const denied = result => assert.equal(result.status, 400, 'Expected host rejection: ' + JSON.stringify(result));
async function check(name, test) {
  if (filter && !name.includes(filter)) return;
  const entry = {name, result: 'RUNNING'}; checks.push(entry); await save();
  try {
    await test(); entry.result = 'PASS'; console.log('CONVERSATION_HELPERS_MOCK_PASS', name);
  } catch (error) {
    entry.result = 'FAIL'; entry.error = error.message;
    console.error('CONVERSATION_HELPERS_MOCK_FAIL', name, error.message);
    // Stop only the workflows owned by this isolated host before continuing.
    try {
      for (const record of await api('/collaborations')) {
        if (record.authorization.enabled) await action(record, {action: 'stop'});
      }
      for (const running of await api('/runs')) await api('/runs/' + running.id + '/stop', {});
    } catch {}
  }
  await save();
}
function nativeOptions(rows, helper, selected) {
  const users = rows.filter(row => row.kind === 'native_user' && row.session_id === helper.session_id);
  assert.ok(users.length, 'Missing independent helper native user frames');
  assert.ok(users.every(row => row.role === 'helper' && !row.has_bridge), 'Helper inherited caller dispatch tools');
  for (const attempt of helper.attempts) {
    assert.equal(attempt.requested_options.model, selected.model);
    assert.equal(attempt.requested_options.reasoning_effort, selected.reasoning_effort);
    assert.equal(attempt.requested_options.fast_mode, selected.fast_mode);
    assert.equal(attempt.requested_options.permission_mode, selected.permission_mode);
    assert.equal(attempt.effective_options.reasoning_effort, selected.reasoning_effort);
    assert.equal(attempt.effective_options.fast_mode, selected.fast_mode);
    assert.equal(attempt.effective_options.permission_mode, selected.read_only ?
      (selected.provider === 'codex' ? 'read-only' : 'dontAsk') : (selected.provider === 'codex' ? 'request-approval' : 'manual'));
  }
  if (selected.provider === 'claude') {
    for (const user of users) {
      assert.equal(user.options.model, selected.model);
      assert.equal(user.options.effort, selected.reasoning_effort);
      assert.equal(user.options.settings.fastMode ?? null, selected.fast_mode);
      assert.equal(user.options.permission, selected.read_only ? 'dontAsk' : 'manual');
      assert.equal(user.options.tools, selected.read_only ? '' : 'default');
      if (selected.read_only) assert.ok(user.options.safe_mode && user.options.strict_mcp);
    }
  } else {
    const turns = rows.filter(row => row.kind === 'codex_turn' && row.session_id === helper.session_id);
    assert.equal(turns.length, helper.attempts.length);
    for (const turn of turns) {
      assert.equal(turn.params.effort ?? null, selected.reasoning_effort);
      assert.equal(turn.params.serviceTier, selected.fast_mode ? 'priority' : 'default');
      assert.equal(turn.params.sandboxPolicy.type, selected.read_only ? 'readOnly' : 'workspaceWrite');
      assert.equal(turn.params.approvalPolicy, selected.read_only ? 'never' : 'on-request');
      if (selected.model) assert.equal(turn.params.model, selected.model);
    }
    const opened = rows.filter(row => row.kind === 'codex_open' && row.session_id === helper.session_id);
    for (const entry of opened) {
      assert.equal(entry.has_bridge, false);
      assert.equal(entry.params.serviceTier, selected.fast_mode ? 'priority' : 'default');
      if (selected.read_only) {
        assert.deepEqual(entry.params.dynamicTools, []);
        assert.deepEqual(entry.params.config.mcp_servers, {});
      }
    }
  }
}

try {
  // This parser regression uses no connection files, processes or fake HTTP tools.
  assert.deepEqual(advertisedBridge(['-c', 'mcp_servers.naro_helpers.command="/tmp/host"', '-c',
    'mcp_servers.naro_helpers.args=["--collaboration-mcp"]', '-c',
    'mcp_servers.naro_helpers.env={"NARO_COLLABORATION_CONNECTION_FILE"="/tmp/private-unused"}'], 'codex'),
  {command: '/tmp/host', args: ['--collaboration-mcp'], env: {NARO_COLLABORATION_CONNECTION_FILE: '/tmp/private-unused'}});
  startHost(); await ready(); await pair();
  const capabilities = await api('/collaboration-capabilities');
  report.capabilities = capabilities;
  await check('obsolete team routes and workflow contracts are absent while helper option capabilities remain usable', async () => {
    for (const route of ['/teams', '/teams/obsolete', '/teams/obsolete/actions', '/team-templates', '/team-capabilities']) {
      const response = await raw(route, route.endsWith('/actions') ? {operation_id: randomUUID(), action: 'stop'} : undefined);
      assert.equal(response.status, 404, route + ' must be removed rather than kept as a compatibility route');
    }
    const options = await api('/helper-options-capabilities');
    assert.ok(Array.isArray(options.permission_modes));
    assert.ok(Array.isArray(options.permission_errors));
    assert.ok(options.permission_modes.some(mode => mode.provider === 'claude' && mode.id === 'manual' && mode.compatible));
    for (const field of ['strategies', 'member_capabilities', 'schema_version', 'templates']) assert.equal(field in options, false, field + ' is an obsolete workflow contract');
    assert.deepEqual(await api('/collaborations'), []);
    assert.equal(await readFile(path.join(obsoleteDirectory, 'teams.sqlite3'), 'utf8'), obsoletePayload,
      'Removed team storage must stay inert: no read/migrate/overwrite requirement');
  });
  await check('saved helper profiles are idempotent preferences only; loading activates helpers only with explicit turn authorization', async () => {
    const before = await api('/collaborations');
    const usersBefore = (await records()).filter(row => row.kind === 'native_user').length;
    const selected = profile('claude', true);
    const request = {operation_id: randomUUID(), profile: selected};
    const saved = await api('/helper-profiles', request);
    assert.deepEqual(saved, selected);
    assert.deepEqual(await api('/helper-profiles', request), saved);
    denied(await raw('/helper-profiles', {...request, profile: {...selected, name: 'Conflicting preference'}}));
    const loaded = (await api('/helper-profiles')).filter(value => value.id === saved.id);
    assert.deepEqual(loaded, [saved]);
    assert.deepEqual(await api('/collaborations'), before);
    assert.equal((await records()).filter(row => row.kind === 'native_user').length, usersBefore,
      'Saving a preference dispatched a native turn or hidden classifier');
    const ordinary = await run('claude', 'ordinary'); await finished(ordinary);
    assert.deepEqual(await api('/collaborations?run_id=' + ordinary.summary.id), []);
    const parent = await run('claude', 'start_wait', {authorization: authorization([loaded[0]])});
    await finished(parent);
    const record = await collaboration(parent, value => value.helpers[0]?.status === 'completed');
    assert.deepEqual(record.helpers[0].profile, saved);
    assert.equal(record.launch_count, 1); assert.equal(record.attempt_count, 1);
    nativeOptions(await records(), record.helpers[0], saved);
  });
  for (const provider of ['claude', 'codex']) {
    await check(provider + ' ordinary turn has no authorization, helper tools, helper launch or hidden planner', async () => {
      const before = await api('/collaborations');
      const ordinary = await run(provider, 'ordinary', {request: {materials_only: true,
        helper_tools: {endpoint: 'http://127.0.0.1:1/never-used', token: 'untrusted-not-a-host-capability'}}});
      const done = await finished(ordinary);
      assert.ok(parentText(done).includes('no_helpers'));
      assert.deepEqual(await api('/collaborations?run_id=' + ordinary.summary.id), []);
      assert.equal((await api('/collaborations')).length, before.length);
      const users = (await records()).filter(row => row.case_id === ordinary.case_id && row.kind === 'native_user');
      assert.equal(users.length, 1); assert.equal(users[0].role, 'parent'); assert.equal(users[0].has_bridge, false);
      if (provider === 'claude') assert.equal(users[0].options.tools, 'default');
      assert.ok(!(await records()).some(row => row.case_id === ordinary.case_id && row.kind.startsWith('mcp_')));
    });
    await check(provider + ' authorization only advertises five real MCP tools; it does not force dispatch/classify/plan', async () => {
      const idle = await run(provider, 'authorized_idle', {authorization: authorization([profile(provider)])});
      const done = await finished(idle), record = await collaboration(idle, value => value.status === 'parent_finished');
      assert.equal(record.parent_session_id, done.session_id);
      assert.deepEqual(record.helpers, []); assert.equal(record.launch_count, 0); assert.equal(record.attempt_count, 0);
      assert.equal(record.token_usage, null); assert.equal(record.cost, null);
      assert.deepEqual(record.events.map(event => event.kind), ['authorized', 'parent_finished']);
      const rows = (await records()).filter(row => row.case_id === idle.case_id);
      assert.equal(rows.filter(row => row.kind === 'native_user').length, 1);
      assert.equal(rows.filter(row => row.kind === 'mcp_spawn').length, 1);
      assert.deepEqual(rows.find(row => row.kind === 'mcp_ready').tools.sort(), [...TOOLS].sort());
      assert.equal(rows.filter(row => row.kind === 'tool_reply').length, 0);
      if (provider === 'codex') {
        const open = (await records()).find(row => row.kind === 'codex_open' && row.session_id === done.session_id);
        assert.equal(open.params.dynamicTools, undefined, 'Dispatch schemas must not persist on native Codex threads');
      }
    });
  }
  await check('saving member permissions reaches the active team and the resumed native member', async () => {
    const selected = profile('claude', false, false);
    const parent = await run('claude', 'edit_permissions', {
      authorization: authorization([selected], {scope: 'session', max_attempts: 2}),
    });
    await frame(parent, row => row.kind === 'gate_wait' && row.gate === 'save-team');
    const team = await collaboration(parent);
    const updated = {...selected, permission_mode: 'bypassPermissions'};
    await action(team, {action: 'update_profiles', profiles: [updated]});
    await control(parent, 'save-team');
    const first = await finished(parent);
    const initial = await collaboration(parent);
    const member = initial.helpers[0];
    const launches = () => records().then(rows => rows.filter(row => row.kind === 'native_user' &&
      row.role === 'helper' && row.session_id === member.session_id));
    assert.equal((await launches())[0].options.permission, 'bypassPermissions');
    await action(initial, {action: 'update_profiles', profiles: [{...updated, permission_mode: 'acceptEdits'}]});
    const continuation = await run('claude', 'resume_permissions', {cwd: parent.cwd, session_id: first.session_id});
    await finished(continuation);
    assert.deepEqual((await launches()).map(row => row.options.permission), ['bypassPermissions', 'acceptEdits']);
  });
  await check('team members belong to their parent and stay out of the session list', async () => {
    const parent = await run('claude', 'start_wait', {
      authorization: authorization([profile('claude', false, false)]), scenario: {behavior: 'hold_for_listing'},
    });
    await frame(parent, row => row.kind === 'gate_wait' && row.role === 'helper');
    const live = await collaboration(parent, team => team.helpers[0]?.session_id);
    const member = live.helpers[0];
    const running = await api('/runs');
    assert.ok(running.some(run => run.id === parent.summary.id));
    assert.ok(!running.some(run => run.id === member.run_id));
    assert.ok(!(await api('/activity')).running.some(run => run.id === member.run_id));
    assert.ok(!(await api('/sessions/claude?refresh=true')).sessions.some(row => row.id === member.session_id));
    await control(parent, 'release-helper');
    const done = await finished(parent);
    const record = await collaboration(parent, value => value.helpers[0]?.status === 'completed');
    const helper = record.helpers[0];
    assert.ok(helper.session_id && helper.session_id !== done.session_id);
    const inventory = await api('/sessions/claude?refresh=true');
    assert.ok(inventory.sessions.some(session => session.id === done.session_id));
    assert.ok(!inventory.sessions.some(session => session.id === helper.session_id));
    const activity = await api('/activity');
    assert.ok(![...activity.running, ...activity.finished].some(run => run.id === helper.run_id));
    assert.equal((await api('/runs/' + helper.run_id)).session_id, helper.session_id);
    await stopHost(); startHost(); await ready(); await pair();
    const restored = await api('/sessions/claude?refresh=true');
    assert.ok(restored.sessions.some(session => session.id === done.session_id));
    assert.ok(!restored.sessions.some(session => session.id === helper.session_id));
    assert.equal((await collaboration(parent)).helpers[0].session_id, helper.session_id);
    assert.equal((await api('/sessions/claude/' + helper.session_id)).session.id, helper.session_id);
  });
  await check('read-only start + wait returns independent native helper output through actual Rust MCP to this parent turn', async () => {
    const selected = profile('claude');
    const parent = await run('claude', 'start_wait', {authorization: authorization([selected])});
    const done = await finished(parent);
    const record = await collaboration(parent, value => value.helpers[0]?.status === 'completed');
    assert.equal(record.helpers.length, 1); assert.equal(record.launch_count, 1); assert.equal(record.attempt_count, 1);
    const helper = record.helpers[0];
    assert.notEqual(helper.session_id, done.session_id); assert.notEqual(helper.run_id, parent.summary.id);
    assert.ok(parentText(done).includes('MOCK_HELPER_RESULT ' + parent.nonce));
    assert.equal(helper.delivery, 'tool_result'); assert.equal(helper.reported_model, REPORTED_MODEL);
    const rows = await records(); nativeOptions(rows, helper, selected);
    assert.ok(rows.some(row => row.kind === 'materials_boundary' && row.session_id === helper.session_id && row.read_denied && row.write_denied));
    await assert.rejects(access(path.join(parent.cwd, 'forbidden-helper-write.txt')));
    assert.ok(helper.attempts[0].unverified.length); assert.deepEqual(helper.attempts[0].verification, []);
    assert.equal(record.events.some(event => /planner|classifier|review/.test(event.kind)), false);
  });
  for (const [caller, callee] of [['claude', 'codex'], ['codex', 'claude']]) {
    await check(caller + ' → ' + callee + ' selected native options, operation/work-key dedupe, original-session continuation and shared attempt budget', async () => {
      const selected = profile(callee, true);
      const parent = await run(caller, 'idempotent', {authorization: authorization([selected], {max_attempts: 2})});
      const done = await finished(parent);
      const record = await collaboration(parent, value => value.attempt_count === 2 && value.helpers[0]?.status === 'completed');
      assert.equal(record.helpers.length, 1); assert.equal(record.launch_count, 2); assert.equal(record.attempt_count, 2);
      const helper = record.helpers[0];
      assert.equal(helper.attempts.length, 2);
      assert.equal(helper.attempts[0].session_id, helper.attempts[1].session_id);
      assert.notEqual(helper.attempts[0].run_id, helper.attempts[1].run_id);
      assert.notEqual(helper.session_id, done.session_id);
      assert.ok(helper.output.includes('continuation=2')); assert.ok(record.error, 'Budget denial must remain visible');
      const rows = await records(); nativeOptions(rows, helper, selected);
      const users = rows.filter(row => row.kind === 'native_user' && row.session_id === helper.session_id);
      assert.equal(users.length, 2);
      assert.ok(users[1].prompt.includes('NARO_HELPER_CONTINUATION'));
      if (callee === 'claude') assert.deepEqual(users.map(row => row.options.resumed), [false, true]);
      else assert.deepEqual(rows.filter(row => row.kind === 'codex_open' && row.session_id === helper.session_id)
        .map(row => row.method), ['thread/start', 'thread/resume']);
      const calls = rows.filter(row => row.case_id === parent.case_id && row.kind === 'tool_reply');
      assert.ok(calls.some(row => row.value?.duplicate_work));
      assert.ok(calls.filter(row => row.is_error && row.name === 'naro_message_helper').length >= 2);
      assert.ok(calls.some(row => row.protocol_error === -32602 && row.name === 'naro_approve_helper'));
    });
  }
  for (const provider of ['claude', 'codex']) {
    await check(provider + ' turn/session grants resume the same native session, disable revokes MCP without persisting tools', async () => {
      const initial = await run(provider, 'authorized_idle', {authorization: authorization([profile(provider)], {scope: 'session'})});
      const first = await finished(initial), session = first.session_id;
      const resumed = await run(provider, 'authorized_idle', {cwd: initial.cwd, session_id: session});
      const next = await finished(resumed); assert.equal(next.session_id, session);
      const grant = await collaboration(resumed); assert.equal(grant.scope, 'session'); assert.equal(grant.helpers.length, 0);
      const disabled = await run(provider, 'ordinary', {cwd: initial.cwd, session_id: session,
        authorization: {enabled: false, scope: 'session', profiles: []}});
      assert.equal((await finished(disabled)).session_id, session);
      const noGrant = await run(provider, 'ordinary', {cwd: initial.cwd, session_id: session}); await finished(noGrant);
      const turnScoped = await run(provider, 'authorized_idle', {authorization: authorization([profile(provider)])});
      const turnDone = await finished(turnScoped);
      await finished(await run(provider, 'ordinary', {cwd: turnScoped.cwd, session_id: turnDone.session_id}));
      const users = (await records()).filter(row => row.kind === 'native_user' && row.session_id === session);
      assert.deepEqual(users.map(row => row.has_bridge), [true, true, false, false]);
      if (provider === 'claude') assert.equal(users[1].options.prompt_snapshot, 'off');
      else {
        const opens = (await records()).filter(row => row.kind === 'codex_open' && row.session_id === session);
        assert.deepEqual(opens.map(row => row.method), ['thread/start', 'thread/resume', 'thread/resume', 'thread/resume']);
        assert.ok(opens.every(row => row.params.dynamicTools === undefined));
      }
    });
  }
  await check('session-scoped subsequent parent turn preserves original helper session, helper identity and cumulative attempt budget', async () => {
    const selected = profile('claude', true);
    const parent = await run('codex', 'start_wait', {authorization: authorization([selected], {scope: 'session', max_attempts: 2})});
    const first = await finished(parent);
    const initial = await collaboration(parent);
    const helper = initial.helpers[0];
    assert.equal(initial.attempt_count, 1); assert.equal(initial.launch_count, 1);
    const continuation = await run('codex', 'continue_existing', {cwd: parent.cwd, session_id: first.session_id});
    assert.equal((await finished(continuation)).session_id, first.session_id);
    const continued = await collaboration(continuation);
    assert.equal(continued.id, initial.id); assert.equal(continued.helpers.length, 1);
    assert.equal(continued.helpers[0].id, helper.id); assert.equal(continued.helpers[0].session_id, helper.session_id);
    assert.equal(continued.helpers[0].attempts.length, 2); assert.equal(continued.attempt_count, 2); assert.equal(continued.launch_count, 2);
    assert.ok(continued.error, 'Attempt cap must not reset at the next user turn');
    nativeOptions(await records(), continued.helpers[0], selected);
    await action(continued, {action: 'stop'});
  });
  for (const provider of ['claude', 'codex']) {
    await check(provider + ' native question answers + user-only approvals are single-use, no session-wide permission, stale IDs denied', async () => {
      const selected = profile(provider, false, false);
      const parent = await run(provider, 'write_queued', {authorization: authorization([selected]),
        request: {permission_mode: provider === 'claude' ? 'bypassPermissions' : 'full-access'}, scenario: {behavior: 'interaction'}});
      await frame(parent, row => row.kind === 'gate_wait' && row.role === 'parent');
      let record = await collaboration(parent, value => value.helpers[0]?.status === 'queued_until_parent_idle');
      const helperId = record.helpers[0].id;
      assert.equal(record.launch_count, 0); assert.equal(record.attempt_count, 0);
      await control(parent, 'release-parent'); await finished(parent);
      record = await collaboration(parent, value => value.helpers[0]?.status === 'waiting_question');
      const question = record.helpers[0].question;
      assert.ok(question); assert.equal(record.helpers[0].approval, null);
      denied(await raw('/collaborations/' + record.id + '/actions', {operation_id: randomUUID(), action: 'answer',
        helper_id: helperId, question_id: question.id, answers: {'wrong-question': ['Alpha']}}));
      const answer = {operation_id: randomUUID(), action: 'answer', helper_id: helperId,
        question_id: question.id, answers: Object.fromEntries(question.questions.map(row => [row.id, ['Alpha']]))};
      await api('/collaborations/' + record.id + '/actions', answer);
      await api('/collaborations/' + record.id + '/actions', answer); // identical operation, not a second native answer
      denied(await raw('/collaborations/' + record.id + '/actions', {...answer, operation_id: randomUUID()}));
      record = await collaboration(parent, value => value.helpers[0]?.status === 'waiting_approval');
      const firstApproval = record.helpers[0].approval;
      const persistent = firstApproval.options?.find(option => option.kind === 'allow_session');
      if (persistent) denied(await raw('/collaborations/' + record.id + '/actions', {operation_id: randomUUID(), action: 'approve',
        helper_id: helperId, approval_id: firstApproval.id, option_id: persistent.id}));
      const approve = {operation_id: randomUUID(), action: 'approve', helper_id: helperId, approval_id: firstApproval.id, allow: true};
      await api('/collaborations/' + record.id + '/actions', approve);
      await api('/collaborations/' + record.id + '/actions', approve);
      record = await collaboration(parent, value => value.helpers[0]?.approval && value.helpers[0].approval.id !== firstApproval.id);
      const secondApproval = record.helpers[0].approval;
      denied(await raw('/collaborations/' + record.id + '/actions', {...approve, operation_id: randomUUID()}));
      denied(await raw('/collaborations/' + record.id + '/actions', {...approve, allow: false}));
      await action(record, {action: 'approve', helper_id: helperId, approval_id: secondApproval.id, allow: false});
      record = await collaboration(parent, value => terminal(value.helpers[0]));
      const helper = record.helpers[0];
      assert.equal(helper.status, 'completed', helper.error); assert.ok(helper.output.includes('APPROVED_ONCE_THEN_DENIED'));
      assert.equal(helper.question, null); assert.equal(helper.approval, null);
      denied(await raw('/collaborations/' + record.id + '/actions', {...approve, approval_id: secondApproval.id, operation_id: randomUUID()}));
      assert.equal(await readFile(path.join(parent.cwd, 'approved-once.txt'), 'utf8'), 'Single native approval\n');
      await assert.rejects(access(path.join(parent.cwd, 'must-not-write.txt')));
      const rows = await records(); nativeOptions(rows, helper, selected);
      assert.equal(rows.filter(row => row.case_id === parent.case_id && row.kind === 'native_answer').length, 1);
      assert.deepEqual(rows.filter(row => row.case_id === parent.case_id && row.kind === 'native_decision').map(row => row.allowed), [true, false]);
    });
  }
  await check('writer stays queued until parent is done, exclusive lease rejects conflicting normal runs, result hands off once to original session', async () => {
    const selected = profile('codex', true, false);
    const parent = await run('claude', 'write_queued', {authorization: authorization([selected]), scenario: {behavior: 'write'}});
    await frame(parent, row => row.kind === 'gate_wait' && row.role === 'parent');
    const queued = await collaboration(parent, value => value.helpers[0]?.status === 'queued_until_parent_idle');
    assert.equal((await snapshot(parent)).status, 'running'); assert.equal(queued.launch_count, 0);
    await delay(250);
    assert.ok(!(await records()).some(row => row.case_id === parent.case_id && row.role === 'helper' && row.kind === 'native_user'));
    await control(parent, 'release-parent'); const parentDone = await finished(parent);
    await frame(parent, row => row.kind === 'gate_wait' && row.role === 'helper');
    let record = await collaboration(parent, value => value.helpers[0]?.status === 'running');
    const child = path.join(parent.cwd, 'nested'); await mkdir(child);
    for (const cwd of [parent.cwd, child, root]) {
      const result = await raw('/runs', {provider: 'claude', cwd, prompt: PARENT_MARKER + JSON.stringify({case_id: randomUUID(), action: 'ordinary'})});
      denied(result); assert.ok(/lease|leased/i.test(JSON.stringify(result.data)), 'Normal run denial was not the workspace lease');
    }
    await control(parent, 'release-helper', 'codex');
    record = await collaboration(parent, value => value.helpers[0]?.status === 'completed' && value.helpers[0]?.attempts[0]?.snapshot_id);
    const helper = record.helpers[0];
    assert.equal(helper.delivery, 'next_turn'); assert.equal(record.parent_session_id, parentDone.session_id);
    assert.equal(await readFile(path.join(parent.cwd, 'helper-result.txt'), 'utf8'), 'bounded native fixture edit\n');
    assert.ok(helper.attempts[0].changes.some(change => change.path === 'helper-result.txt'));
    assert.ok(helper.attempts[0].verification.some(evidence => evidence.exit_code === 0 && evidence.source === 'cli_command_event'));
    const resumed = await run('claude', 'handoff', {cwd: parent.cwd, session_id: parentDone.session_id, nonce: parent.nonce});
    assert.equal((await finished(resumed)).session_id, parentDone.session_id);
    const third = await run('claude', 'ordinary', {cwd: parent.cwd, session_id: parentDone.session_id, scenario: {forbid_handoff: true}});
    await finished(third);
    assert.equal((await collaboration(parent)).launch_count, 1);
    const rows = await records(); nativeOptions(rows, helper, selected);
    const returnedAt = rows.find(row => row.case_id === parent.case_id && row.role === 'parent' && row.kind === 'native_result').at;
    assert.ok(rows.find(row => row.case_id === parent.case_id && row.role === 'helper' && row.kind === 'native_user').at >= returnedAt);
  });
  await check('stop revokes native MCP, rejects late tool results/mutations, retains files and stopped history across host restart without replay', async () => {
    const selected = profile('codex');
    const parent = await run('claude', 'stop_late', {authorization: authorization([selected], {scope: 'session'}), scenario: {behavior: 'hold'}});
    await frame(parent, row => row.kind === 'gate_wait' && row.role === 'parent');
    await frame(parent, row => row.kind === 'gate_wait' && row.role === 'helper');
    let record = await collaboration(parent, value => value.helpers[0]?.status === 'running');
    const stop = {operation_id: randomUUID(), action: 'stop'};
    await api('/collaborations/' + record.id + '/actions', stop);
    await api('/collaborations/' + record.id + '/actions', stop);
    denied(await raw('/collaborations/' + record.id + '/actions', {...stop, action: 'stop_helper', helper_id: record.helpers[0].id}));
    record = await collaboration(parent, value => ['stopped', 'stop_unconfirmed'].includes(value.helpers[0]?.status));
    await frame(parent, row => row.kind === 'native_result' && row.role === 'helper' && row.text.includes('LATE_NATIVE_RESULT'));
    const outputAtStop = record.helpers[0].output;
    await control(parent, 'release-parent'); const done = await finished(parent);
    const late = (await records()).filter(row => row.case_id === parent.case_id && row.kind === 'tool_reply' && row.is_error);
    assert.ok(late.some(row => row.name === 'naro_start_helper'));
    assert.ok(late.some(row => row.name === 'naro_message_helper'));
    assert.ok(late.some(row => row.name === 'naro_wait_helper'));
    await control(parent, 'release-helper', 'codex'); await delay(200);
    record = await collaboration(parent);
    assert.equal(record.authorization.enabled, false); assert.equal(record.launch_count, 1); assert.equal(record.attempt_count, 1);
    assert.equal(record.helpers[0].output, outputAtStop); assert.equal(record.helpers[0].delivery, 'stopped');
    assert.ok(!record.helpers[0].output.includes('LATE_NATIVE_RESULT'));
    assert.equal(record.helpers[0].approval, null); assert.equal(record.helpers[0].question, null);
    assert.equal(await readFile(path.join(parent.cwd, 'source.txt'), 'utf8'), 'original\n');
    const before = (await records()).filter(row => row.kind === 'native_user').length;
    await stopHost(); startHost(); await ready(); await pair(); await delay(250);
    record = await collaboration(parent);
    assert.equal(record.launch_count, 1); assert.equal(record.attempt_count, 1); assert.equal(record.authorization.enabled, false);
    assert.equal(record.helpers[0].delivery, 'stopped');
    assert.equal((await records()).filter(row => row.kind === 'native_user').length, before, 'Restart replayed a previous native launch');
    const next = await run('claude', 'ordinary', {cwd: parent.cwd, session_id: done.session_id, scenario: {forbid_handoff: true}});
    await finished(next);
  });
  await check('in-flight host restart requires reconciliation, clears approvals/grants and never replays unknown native commands', async () => {
    const parent = await run('codex', 'restart_inflight', {authorization: authorization([profile('claude')], {scope: 'session'}), scenario: {behavior: 'hold'}});
    await frame(parent, row => row.kind === 'gate_wait' && row.role === 'parent');
    await frame(parent, row => row.kind === 'gate_wait' && row.role === 'helper');
    const before = await collaboration(parent, value => value.helpers[0]?.status === 'running');
    const pids = [...new Set((await records()).filter(row => row.case_id === parent.case_id && row.kind === 'native_user').map(row => row.pid))];
    const launches = (await records()).filter(row => row.kind === 'native_user').length;
    await stopHost();
    // Real orphaned mock process groups cannot be adopted by a restarted host.
    // Clean this test's known native process groups only; never touch vendor CLIs.
    for (const pid of pids) {
      stopNative(pid);
    }
    startHost(); await ready(); await pair(); await delay(300);
    const after = await collaboration(parent);
    assert.equal(after.id, before.id); assert.equal(after.status, 'needs_reconcile'); assert.equal(after.authorization.enabled, false);
    assert.equal(after.helpers[0].status, 'needs_reconcile'); assert.equal(after.helpers[0].delivery, 'unknown_after_restart');
    assert.equal(after.helpers[0].approval, null); assert.equal(after.helpers[0].question, null);
    assert.equal(after.helpers[0].attempts[0].status, 'unknown_after_restart');
    assert.equal(after.launch_count, before.launch_count); assert.equal(after.attempt_count, before.attempt_count);
    assert.equal((await records()).filter(row => row.kind === 'native_user').length, launches);
    await action(after, {action: 'reconcile', text: 'MOCK native process groups removed; original files and effects inspected, no work replayed'});
    const next = await run('codex', 'ordinary', {cwd: parent.cwd, session_id: after.parent_session_id, scenario: {forbid_handoff: true}});
    assert.equal((await finished(next)).session_id, after.parent_session_id);
    assert.equal((await collaboration(parent)).launch_count, before.launch_count);
  });
  await check('helper activity/run/session reads require pairing; native local tools reject cookies, forged capability and remote/foreign-host access', async () => {
    const body = {name: 'naro_helper_status', arguments: {}};
    assert.equal((await raw('/local/collaboration-tools', body)).status, 401, 'Browser cookie must not authorize native tools');
    denied(await raw('/local/collaboration-tools', body, {Authorization: 'Bearer ' + '0'.repeat(64)}));
    assert.equal((await raw('/local/collaboration-tools', body, {'X-Naro-Relay-Bridge': 'not-a-bridge-secret'})).status, 403);
    assert.equal(await foreignHostToolStatus(body), 403);
    assert.equal((await raw('/collaborations', undefined, {Cookie: ''})).status, 401);
    assert.equal((await raw('/collaboration-capabilities', undefined, {Cookie: ''})).status, 401);
    const parent = await run('claude', 'start_wait', {authorization: authorization([profile('claude')])});
    await finished(parent);
    const record = await collaboration(parent, value => value.helpers[0]?.status === 'completed');
    const helper = record.helpers[0];
    // Use a currently existing helper run/session, not an obsolete ID whose
    // missing-resource response could mask an authorization regression.
    await api('/runs/' + helper.run_id);
    await api('/sessions/' + helper.profile.provider + '/' + helper.session_id);
    assert.equal((await raw('/runs/' + helper.run_id, undefined, {Cookie: ''})).status, 401);
    assert.equal((await raw('/sessions/' + helper.profile.provider + '/' + helper.session_id, undefined, {Cookie: ''})).status, 401);
    assert.equal((await raw('/collaborations/' + record.id + '/actions', {operation_id: randomUUID(), action: 'stop'}, {Cookie: ''})).status, 401);
    const visible = await api('/collaborations?provider=' + record.parent_provider + '&session_id=' + record.parent_session_id);
    assert.ok(visible.some(value => value.id === record.id));
    assert.deepEqual(await api('/collaborations?run_id=' + randomUUID()), []);
  });
  if (!checks.length) throw Error('No MOCK test cases matched filter');
  const fixtureErrors = (await records()).filter(row => row.kind === 'fixture_error');
  report.fixture_errors = fixtureErrors.map(row => ({case_id: row.case_id, role: row.role, message: row.message}));
  report.result = checks.every(entry => entry.result === 'PASS') && !fixtureErrors.length ? 'PASS' : 'FAIL';
  if (report.result !== 'PASS') process.exitCode = 1;
} catch (error) {
  report.result = 'FAILED_OR_INCOMPLETE'; report.error = error.message; process.exitCode = 1;
  console.error('CONVERSATION_HELPERS_MOCK_FATAL', error.message);
} finally {
  clearTimeout(suiteTimer); await stopHost();
  // Cleanup also covers a failed restart case. Only PIDs recorded by these new
  // isolated mock fixtures are eligible, never user's existing native sessions.
  for (const pid of new Set((await records()).filter(row => row.kind === 'native_user').map(row => row.pid))) {
    stopNative(pid);
  }
  if (suiteTimedOut) { report.result = 'TIMEOUT'; process.exitCode = 1; }
  await save();
  console.log('CONVERSATION_HELPERS_MOCK_REPORT', path.join(root, 'report.json'),
    JSON.stringify({result: report.result, passed: checks.filter(entry => entry.result === 'PASS').length, total: checks.length}));
}
