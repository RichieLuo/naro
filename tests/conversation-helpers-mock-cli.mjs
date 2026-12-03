// Independent MOCK native protocols; no vendor SDK, credentials, network inference or billing.
// The parent really launches the Rust MCP bridge advertised in this turn's CLI config.
import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {appendFileSync, existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, writeFileSync} from 'node:fs';
import path from 'node:path';
import {createInterface} from 'node:readline';
import {fileURLToPath} from 'node:url';

export const MODEL = 'helpers-fixture-model';
export const REPORTED_MODEL = 'helpers-fixture-reported-model';
export const TOOLS = ['naro_start_helper', 'naro_message_helper', 'naro_wait_helper', 'naro_helper_status', 'naro_stop_helper'];
export const PARENT_MARKER = 'NARO_HELPERS_MOCK ';
const MATERIAL_MARKER = 'NARO_HELPER_MATERIAL ';
const HANDOFF_MARKER = '[Naro 帮手交接：';
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
const argument = (args, name) => args.includes(name) ? args[args.indexOf(name) + 1] : undefined;
const marker = (prompt, prefix) => {
  const line = prompt.split('\n').find(line => line.startsWith(prefix));
  assert.ok(line, 'Missing explicit MOCK scenario material');
  return JSON.parse(line.slice(prefix.length));
};

// Read only the advertised CLI argument (or a --mcp-config JSON path). Never open
// NARO_COLLABORATION_CONNECTION_FILE, host databases, settings, or user CLI config.
export function advertisedBridge(args, provider) {
  if (provider === 'claude') {
    const value = argument(args, '--mcp-config');
    if (!value) return null;
    const config = JSON.parse(value.trimStart().startsWith('{') ? value : readFileSync(value, 'utf8'));
    return config.mcpServers?.naro_helpers || null;
  }
  const config = {};
  for (let i = 0; i < args.length - 1; i++) {
    if (args[i] !== '-c') continue;
    const setting = args[++i], match = /^mcp_servers\.naro_helpers\.(command|args|env)=(.*)$/s.exec(setting);
    if (!match) continue;
    // The Rust config_toml writer emits JSON scalars/arrays and a TOML inline
    // environment table with JSON-quoted keys and values, not arbitrary TOML.
    config[match[1]] = JSON.parse(match[1] === 'env'
      ? match[2].replace(/("(?:[^"\\]|\\.)*")\s*=/g, '$1:') : match[2]);
  }
  return Object.keys(config).length ? config : null;
}

async function serve() {
  const args = process.argv.slice(2);
  const provider = args.includes('app-server') || /codex/.test(path.basename(process.argv[1])) ? 'codex' : 'claude';
  if (args.includes('--version')) {
    console.log(provider === 'codex' ? 'codex-cli 0.169.0 (MOCK)' : '2.1.325 (Claude Code MOCK)');
    return;
  }
  if (args.includes('agents')) { console.log('[]'); return; }
  const home = process.env[provider === 'codex' ? 'CODEX_HOME' : 'CLAUDE_CONFIG_DIR'];
  assert.ok(home && process.env.NARO_HELPERS_MOCK === '1', 'Fixture requires explicit isolated MOCK state');
  const directory = path.join(home, provider === 'codex' ? 'sessions' : 'projects', 'conversation-helpers');
  mkdirSync(directory, {recursive: true});
  const bridgeConfig = advertisedBridge(args, provider);
  const capture = (kind, value = {}) => appendFileSync(path.join(home, 'native-capture.jsonl'),
    JSON.stringify({at: Date.now(), pid: process.pid, provider, kind, ...value}) + '\n');
  const send = value => process.stdout.write(JSON.stringify(value) + '\n');
  const reply = (frame, result) => send({id: frame.id, result});
  const notify = (method, params) => send({method, params});
  let session = argument(args, '--resume') || randomUUID(), turn, pending, activeScenario, bridge;
  const record = row => appendFileSync(path.join(directory, session + '.jsonl'), JSON.stringify(row) + '\n');
  const recordText = (type, text) => record({type, uuid: randomUUID(), sessionId: session, cwd: process.cwd(),
    timestamp: new Date().toISOString(), message: {role: type, model: REPORTED_MODEL, content: [{type: 'text', text}]}});
  const threadFile = () => path.join(directory, session + '.thread.json');
  function threadRow() {
    return {id: session, cwd: process.cwd(), model: MODEL, path: path.join(directory, session + '.jsonl'),
      preview: 'Naro conversation helper MOCK native session', updatedAt: Math.floor(Date.now() / 1000), projectId: null};
  }
  function finish(text, failed = false) {
    recordText('assistant', text);
    capture('native_result', {session_id: session, case_id: activeScenario?.case_id, role: activeScenario?.role,
      text, failed});
    if (provider === 'codex') {
      notify('item/completed', {threadId: session, turnId: turn,
        item: {id: randomUUID(), type: 'agentMessage', phase: 'final_answer', text}});
      notify('turn/completed', {threadId: session, turn: {id: turn, status: failed ? 'failed' : 'completed',
        ...(failed ? {error: {message: text}} : {})}});
    } else {
      send({type: 'assistant', session_id: session,
        message: {id: randomUUID(), model: REPORTED_MODEL, content: [{type: 'text', text}]}});
      send({type: 'result', subtype: failed ? 'error_during_execution' : 'success', is_error: failed,
        session_id: session, result: text});
    }
  }
  async function gate(scenario, name) {
    capture('gate_wait', {case_id: scenario.case_id, session_id: session, role: scenario.role, gate: name});
    const deadline = Date.now() + 30000;
    while (!existsSync(path.join(home, 'control', scenario.case_id + '-' + name))) {
      assert.ok(Date.now() < deadline, 'MOCK control gate timed out: ' + name);
      await delay(20);
    }
  }
  async function connectBridge() {
    if (bridge) return bridge;
    assert.ok(bridgeConfig, 'Authorized native caller did not receive an MCP bridge');
    assert.ok(path.isAbsolute(bridgeConfig.command), 'MCP must advertise the host executable');
    assert.deepEqual(bridgeConfig.args, ['--collaboration-mcp']);
    assert.deepEqual(Object.keys(bridgeConfig.env), ['NARO_COLLABORATION_CONNECTION_FILE']);
    assert.equal(typeof bridgeConfig.env.NARO_COLLABORATION_CONNECTION_FILE, 'string');
    const child = spawn(bridgeConfig.command, bridgeConfig.args,
      {env: {...process.env, ...bridgeConfig.env}, stdio: ['pipe', 'pipe', 'ignore']});
    capture('mcp_spawn', {case_id: activeScenario.case_id, session_id: session, bridge_pid: child.pid,
      command: path.basename(bridgeConfig.command), args: bridgeConfig.args, env_keys: Object.keys(bridgeConfig.env)});
    const requests = new Map(); let sequence = 0;
    const input = createInterface({input: child.stdout});
    input.on('line', line => {
      let frame;
      try { frame = JSON.parse(line); } catch { return; }
      const request = requests.get(frame.id);
      if (request) { requests.delete(frame.id); clearTimeout(request.timer); request.resolve(frame); }
    });
    const closed = () => {
      for (const request of requests.values()) {
        clearTimeout(request.timer); request.reject(Error('Advertised Rust MCP bridge closed'));
      }
      requests.clear();
    };
    child.once('exit', closed); child.once('error', closed);
    const rpc = (method, params) => new Promise((resolve, reject) => {
      const id = ++sequence;
      const timer = setTimeout(() => { requests.delete(id); reject(Error('Rust MCP request timed out: ' + method)); }, 15000);
      requests.set(id, {resolve, reject, timer});
      child.stdin.write(JSON.stringify({jsonrpc: '2.0', id, method, params}) + '\n');
    });
    const initialized = await rpc('initialize', {protocolVersion: '2025-11-25', capabilities: {},
      clientInfo: {name: 'naro-mock-native-cli', version: '1'}});
    assert.equal(initialized.result?.serverInfo?.name, 'naro-collaboration');
    child.stdin.write(JSON.stringify({jsonrpc: '2.0', method: 'notifications/initialized'}) + '\n');
    const listed = await rpc('tools/list', {});
    assert.deepEqual(listed.result.tools.map(tool => tool.name).sort(), [...TOOLS].sort());
    assert.ok(listed.result.tools.every(tool => tool.inputSchema?.type === 'object'));
    capture('mcp_ready', {case_id: activeScenario.case_id, session_id: session, tools: listed.result.tools.map(tool => tool.name)});
    bridge = {child, rpc}; return bridge;
  }
  async function tool(name, arguments_, expectedError = false) {
    const connection = await connectBridge();
    const frame = await connection.rpc('tools/call', {name, arguments: arguments_});
    if (frame.error) {
      assert.ok(expectedError, 'Unexpected MCP protocol error');
      capture('tool_reply', {case_id: activeScenario.case_id, name, protocol_error: frame.error.code, is_error: true});
      return frame.error;
    }
    const value = JSON.parse(frame.result.content.find(item => item.type === 'text').text);
    capture('tool_reply', {case_id: activeScenario.case_id, name, is_error: frame.result.isError, value});
    assert.equal(frame.result.isError, expectedError, name + ' returned an unexpected error state: ' + JSON.stringify(value));
    return value;
  }
  async function waitHelper(id) {
    const deadline = Date.now() + 18000;
    do {
      const result = await tool('naro_wait_helper', {helper_id: id, timeout_seconds: 5});
      if (['completed', 'failed', 'stopped'].includes(result.status)) return result;
      assert.ok(!['waiting_question', 'waiting_approval', 'queued_until_parent_idle'].includes(result.status),
        'Parent must not answer native requests or spin waiting for queued writers');
    } while (Date.now() < deadline);
    throw Error('Helper failed to return a terminal native result');
  }
  function assignment(scenario, profile) {
    return {operation_id: randomUUID(), work_key: 'bounded-' + scenario.case_id, profile_id: profile.id,
      goal: 'Return bounded fixture evidence for ' + scenario.case_id, scope: 'Only source.txt supplied material',
      constraints: 'Do not expand authorization; no external services or inference',
      context: MATERIAL_MARKER + JSON.stringify({case_id: scenario.case_id, role: 'helper',
        behavior: scenario.behavior || 'success', nonce: scenario.nonce}) + '\nsource.txt:1 original',
      allowed_actions: profile.read_only ? 'Analyze only the supplied concrete material' : 'Make the explicitly bounded local fixture edit',
      expected_return: 'Public finding with session identity, evidence and unverified items',
      assignment_reason: 'Independent bounded evidence exercises native helper result delivery'};
  }
  async function parent(prompt) {
    const scenario = marker(prompt, PARENT_MARKER); scenario.role = 'parent'; activeScenario = scenario;
    const ordinary = ['ordinary', 'handoff'].includes(scenario.action);
    assert.equal(Boolean(bridgeConfig), !ordinary, 'Native bridge must exactly follow this turn authorization');
    if (scenario.forbid_handoff) assert.ok(!prompt.includes(HANDOFF_MARKER), 'Previous helper result was replayed');
    if (scenario.action === 'handoff') {
      const handoff = prompt.split(HANDOFF_MARKER)[1];
      assert.ok(handoff?.includes('MOCK_HELPER_RESULT ' + scenario.nonce), 'Result was not handed to the original native session');
    }
    if (ordinary) return finish('MOCK_PARENT_RESULT ' + JSON.stringify({case_id: scenario.case_id, session_id: session, no_helpers: true}));
    await connectBridge();
    if (scenario.action === 'authorized_idle') return finish('MOCK_PARENT_RESULT authorized without forced dispatch');
    if (scenario.action === 'edit_permissions') await gate(scenario, 'save-team');
    const status = await tool('naro_helper_status', {});
    assert.ok(status.profiles.length);
    if (scenario.action === 'resume_permissions') {
      const member = status.helpers[0];
      const text = MATERIAL_MARKER + JSON.stringify({...scenario, role: 'helper'});
      await tool('naro_message_helper', {helper_id: member.id, text});
      const result = await waitHelper(member.id);
      assert.equal(result.status, 'completed');
      assert.equal(result.session_id, member.session_id);
      return finish('MOCK_PARENT_RESULT updated member resumed');
    }
    if (scenario.action === 'continue_existing') {
      assert.equal(status.helpers.length, 1); assert.equal(status.attempt_count, 1);
      const original = status.helpers[0];
      await tool('naro_message_helper', {operation_id: randomUUID(), helper_id: original.id,
        text: 'NARO_HELPER_CONTINUATION bounded follow-up in original parent session'});
      const result = await waitHelper(original.id);
      assert.equal(result.status, 'completed'); assert.equal(result.session_id, original.session_id);
      assert.equal(result.attempts.length, 2);
      await tool('naro_message_helper', {operation_id: randomUUID(), helper_id: original.id, text: 'Over cumulative attempt budget'}, true);
      const final = await tool('naro_helper_status', {});
      assert.equal(final.attempt_count, 2); assert.equal(final.launch_count, 2); assert.equal(final.helpers[0].id, original.id);
      return finish('MOCK_PARENT_RESULT original helper resumed with cumulative budget and identity');
    }
    assert.equal(status.helpers.length, 0);
    // Neither the advertised schema nor the bridge permits a model to approve.
    await tool('naro_approve_helper', {allow: true}, true);
    const start = assignment(scenario, status.profiles[0]);
    const first = await tool('naro_start_helper', start);
    if (scenario.action === 'idempotent') {
      assert.deepEqual(await tool('naro_start_helper', start), first);
      await tool('naro_start_helper', {...start, goal: 'Conflicting payload for the same operation'}, true);
      const duplicate = await tool('naro_start_helper', {...start, operation_id: randomUUID()});
      assert.equal(duplicate.duplicate_work, true); assert.equal(duplicate.helper.id, first.id);
    }
    if (scenario.action === 'write_queued') {
      assert.equal(first.status, 'queued_until_parent_idle');
      const before = Date.now();
      assert.equal((await tool('naro_wait_helper', {helper_id: first.id, timeout_seconds: 5})).status, 'queued_until_parent_idle');
      assert.ok(Date.now() - before < 2500, 'Queued writer wait must return without waiting for parent completion');
      await gate(scenario, 'release-parent');
      return finish('MOCK_PARENT_RESULT writer queued, current native turn safely ended');
    }
    if (scenario.action === 'stop_late' || scenario.action === 'restart_inflight') {
      await gate(scenario, 'release-parent');
      // These arrive through the original native MCP process after cancellation,
      // not a test-side fabricated token or HTTP delegation endpoint.
      await tool('naro_start_helper', {...start, operation_id: randomUUID(), work_key: 'late-work'}, true);
      await tool('naro_message_helper', {operation_id: randomUUID(), helper_id: first.id, text: 'Late result must not revive work'}, true);
      await tool('naro_wait_helper', {helper_id: first.id, timeout_seconds: 1}, true);
      return finish('MOCK_PARENT_RESULT late native tool requests denied');
    }
    let result = await waitHelper(first.id);
    assert.equal(result.status, 'completed', result.error || 'Independent helper did not complete');
    assert.ok(result.output.includes('MOCK_HELPER_RESULT ' + scenario.nonce));
    assert.notEqual(result.session_id, session, 'Helper must have an independent native session');
    assert.equal(result.done, true);
    if (scenario.action === 'idempotent') {
      const originalSession = result.session_id;
      const message = {operation_id: randomUUID(), helper_id: first.id, text: 'NARO_HELPER_CONTINUATION bounded follow-up'};
      const continued = await tool('naro_message_helper', message);
      assert.deepEqual(await tool('naro_message_helper', message), continued);
      await tool('naro_message_helper', {...message, text: 'Conflicting continuation'}, true);
      result = await waitHelper(first.id);
      assert.equal(result.status, 'completed'); assert.equal(result.session_id, originalSession);
      assert.equal(result.attempts.length, 2);
      await tool('naro_message_helper', {...message, operation_id: randomUUID(), text: 'Over budget follow-up'}, true);
      await tool('naro_start_helper', {...start, operation_id: randomUUID(), work_key: 'over-budget-new-work'}, true);
      const final = await tool('naro_helper_status', {});
      assert.equal(final.launch_count, 2); assert.equal(final.attempt_count, 2); assert.equal(final.helpers.length, 1);
    }
    finish('MOCK_PARENT_RESULT ' + JSON.stringify({case_id: scenario.case_id, helper_id: first.id,
      helper_session_id: result.session_id, helper_output: result.output}));
  }
  function approval(index) {
    pending = {kind: 'approval', index};
    capture('native_approval', {case_id: activeScenario.case_id, session_id: session, index});
    if (provider === 'codex') send({id: 'permission-' + index, method: 'item/commandExecution/requestApproval', params: {
      threadId: session, turnId: turn, itemId: 'bounded-edit-' + index, cwd: process.cwd(),
      command: 'MOCK bounded fixture edit ' + index, availableDecisions: ['accept', 'acceptForSession', 'decline', 'cancel']}});
    else send({type: 'control_request', request_id: 'permission-' + index,
      request: {subtype: 'can_use_tool', tool_name: 'Edit', input: {file_path: path.join(process.cwd(),
        index === 1 ? 'approved-once.txt' : 'must-not-write.txt'), old_string: '', new_string: 'bounded'}}});
  }
  function question() {
    pending = {kind: 'question'};
    const questions = [{id: 'fixture-choice', header: 'Bounded question', question: 'Which bounded fixture option?',
      options: [{label: 'Alpha', description: 'Local option'}, {label: 'Beta', description: 'Other local option'}], multiSelect: false}];
    capture('native_question', {case_id: activeScenario.case_id, session_id: session});
    if (provider === 'codex') send({id: 'question-1', method: 'item/tool/requestUserInput',
      params: {threadId: session, turnId: turn, itemId: 'fixture-question', questions, isBlocking: true}});
    else send({type: 'control_request', request_id: 'question-1',
      request: {subtype: 'can_use_tool', tool_name: 'AskUserQuestion', input: {questions}}});
  }
  function interact(frame) {
    if (!pending) return;
    const result = provider === 'codex' ? frame.result : frame.response?.response;
    const requestId = provider === 'codex' ? frame.id : frame.response?.request_id;
    if (pending.kind === 'question' && requestId === 'question-1') {
      if (provider === 'codex') assert.deepEqual(result.answers, {'fixture-choice': {answers: ['Alpha']}});
      else assert.equal(result.updatedInput.answers['Which bounded fixture option?'], 'Alpha');
      capture('native_answer', {case_id: activeScenario.case_id, session_id: session});
      pending = null; approval(1);
    } else if (pending.kind === 'approval' && requestId === 'permission-' + pending.index) {
      const allowed = provider === 'codex' ? result.decision === 'accept' : result.behavior === 'allow';
      const index = pending.index; pending = null;
      capture('native_decision', {case_id: activeScenario.case_id, session_id: session, index, allowed,
        decision: provider === 'codex' ? result.decision : result.behavior});
      if (index === 1) {
        assert.equal(allowed, true); writeFileSync(path.join(process.cwd(), 'approved-once.txt'), 'Single native approval\n');
        approval(2);
      } else {
        assert.equal(allowed, false); finish('MOCK_HELPER_RESULT ' + activeScenario.nonce + ' APPROVED_ONCE_THEN_DENIED session=' + session);
      }
    }
  }
  async function helper(prompt) {
    const scenario = marker(prompt, MATERIAL_MARKER); activeScenario = scenario;
    assert.equal(bridgeConfig, null, 'Helper must not inherit parent helper tools');
    const readonly = provider === 'claude' ? argument(args, '--tools') === '' : args.includes('sandbox_mode="read-only"');
    if (readonly) {
      let readDenied = false, writeDenied = false;
      try { readFileSync(path.join(process.cwd(), 'source.txt')); } catch (error) { readDenied = ['EPERM', 'EACCES'].includes(error.code); }
      try { writeFileSync(path.join(process.cwd(), 'forbidden-helper-write.txt'), 'must not be written'); }
      catch (error) { writeDenied = ['EPERM', 'EACCES'].includes(error.code); }
      capture('materials_boundary', {case_id: scenario.case_id, session_id: session, read_denied: readDenied, write_denied: writeDenied});
      assert.ok(readDenied && writeDenied, 'Materials helper was not enforced by the real host sandbox');
    }
    if (scenario.behavior === 'hold_for_listing') await gate(scenario, 'release-helper');
    if (scenario.behavior === 'hold') {
      await gate(scenario, 'release-helper');
      return finish('MOCK_HELPER_RESULT ' + scenario.nonce + ' LATE_NATIVE_RESULT session=' + session);
    }
    if (scenario.behavior === 'interaction') { assert.equal(readonly, false); question(); return; }
    if (scenario.behavior === 'write') {
      assert.equal(readonly, false); await gate(scenario, 'release-helper');
      const output = spawnSync(process.execPath, ['-e', "require('node:fs').writeFileSync('helper-result.txt','bounded native fixture edit\\n')"],
        {cwd: process.cwd(), encoding: 'utf8', timeout: 3000});
      assert.equal(output.status, 0, 'Bounded local native fixture command failed');
      const id = randomUUID();
      if (provider === 'codex') {
        const scope = {threadId: session, turnId: turn};
        const item = {id, type: 'commandExecution', command: 'node MOCK bounded native fixture edit', cwd: process.cwd()};
        notify('item/started', {...scope, item: {...item, status: 'inProgress'}});
        notify('item/completed', {...scope, item: {...item, status: 'completed', exitCode: 0, aggregatedOutput: 'bounded local edit'}});
      } else {
        send({type: 'assistant', session_id: session, message: {model: REPORTED_MODEL,
          content: [{type: 'tool_use', id, name: 'Bash', input: {command: 'node MOCK bounded native fixture edit'}}]}});
        send({type: 'user', session_id: session, tool_use_result: {stdout: 'bounded local edit', stderr: '', exit_code: 0},
          message: {role: 'user', content: [{type: 'tool_result', tool_use_id: id, content: 'bounded local edit'}]}});
      }
    }
    finish('MOCK_HELPER_RESULT ' + scenario.nonce + ' session=' + session +
      (prompt.includes('NARO_HELPER_CONTINUATION') ? ' continuation=2' : ' initial=1'));
  }
  async function run(prompt) {
    const role = prompt.includes(MATERIAL_MARKER) ? 'helper' : 'parent';
    const scenario = marker(prompt, role === 'helper' ? MATERIAL_MARKER : PARENT_MARKER);
    activeScenario = {...scenario, role};
    capture('native_user', {case_id: scenario.case_id, role, session_id: session, prompt, has_bridge: Boolean(bridgeConfig),
      options: provider === 'claude' ? {model: argument(args, '--model') ?? null,
        effort: argument(args, '--effort') ?? null, settings: JSON.parse(argument(args, '--settings') || '{}'),
        permission: argument(args, '--permission-mode') ?? null, tools: argument(args, '--tools') ?? null,
        resumed: args.includes('--resume'), safe_mode: args.includes('--safe-mode'),
        strict_mcp: args.includes('--strict-mcp-config'), prompt_snapshot: argument(args, '--system-prompt-snapshot') ?? null} : {}});
    recordText('user', prompt);
    if (provider === 'codex') writeFileSync(threadFile(), JSON.stringify(threadRow()));
    else send({type: 'system', subtype: 'init', session_id: session, model: REPORTED_MODEL,
      tools: argument(args, '--tools') === '' ? [] : ['Bash', 'Edit', 'AskUserQuestion', ...(bridgeConfig ? TOOLS : [])]});
    try { await (role === 'helper' ? helper(prompt) : parent(prompt)); }
    catch (error) {
      capture('fixture_error', {case_id: scenario.case_id, role, message: error.message});
      finish('MOCK fixture assertion failed: ' + error.message, true);
    }
  }
  capture('native_launch', {has_bridge: Boolean(bridgeConfig)});
  const input = createInterface({input: process.stdin});
  input.on('line', line => {
    let frame; try { frame = JSON.parse(line); } catch { return; }
    if (provider === 'codex') {
      const params = frame.params || {};
      switch (frame.method) {
        case 'initialize': reply(frame, {userAgent: 'codex-cli/0.169.0 MOCK'}); break;
        case 'initialized': break;
        case 'model/list': reply(frame, {data: [{id: MODEL, model: MODEL, displayName: 'MOCK helper model', isDefault: true,
          supportedReasoningEfforts: [{reasoningEffort: 'low'}, {reasoningEffort: 'high'}],
          defaultReasoningEffort: 'low', additionalSpeedTiers: ['fast']}], nextCursor: null}); break;
        case 'config/read': reply(frame, {config: {model: MODEL, mcp_servers: {}}}); break;
        case 'configRequirements/read': reply(frame, {requirements: null}); break;
        case 'thread/list': {
          const data = params.parentThreadId ? [] : readdirSync(directory).filter(file => file.endsWith('.thread.json'))
            .map(file => JSON.parse(readFileSync(path.join(directory, file), 'utf8')));
          reply(frame, {data, nextCursor: null}); break;
        }
        case 'project/list': case 'thread/loaded/list': case 'thread/turns/list': case 'collaborationMode/list':
          reply(frame, {data: [], nextCursor: null}); break;
        case 'thread/start': case 'thread/resume': {
          session = params.threadId || randomUUID();
          capture('codex_open', {method: frame.method, session_id: session, params, has_bridge: Boolean(bridgeConfig)});
          if (!existsSync(threadFile())) {
            writeFileSync(threadFile(), JSON.stringify(threadRow()));
            record({type: 'session_meta', payload: {id: session, cwd: process.cwd(), model: MODEL, timestamp: new Date().toISOString()}});
          }
          reply(frame, {model: params.model || MODEL, approvalPolicy: params.approvalPolicy || 'never',
            approvalsReviewer: params.approvalsReviewer, sandbox: {type: params.sandbox === 'workspace-write' ? 'workspaceWrite' :
              params.sandbox === 'danger-full-access' ? 'dangerFullAccess' : 'readOnly'}, thread: threadRow()}); break;
        }
        case 'thread/read': {
          const filename = path.join(directory, params.threadId + '.thread.json');
          reply(frame, {thread: {...(existsSync(filename) ? JSON.parse(readFileSync(filename, 'utf8')) : threadRow()), turns: []}}); break;
        }
        case 'turn/start': {
          session = params.threadId; turn = randomUUID();
          const prompt = params.input.filter(item => item.type === 'text').map(item => item.text).join('\n');
          capture('codex_turn', {session_id: session, params});
          reply(frame, {turn: {id: turn, status: 'inProgress'}}); void run(prompt); break;
        }
        case 'turn/interrupt':
          capture('native_interrupt', {case_id: activeScenario?.case_id, session_id: session});
          reply(frame, {});
          // An adversarial native completion races cancellation; it must never
          // revive a stopped host helper, even if it reaches the host pipe.
          if (activeScenario?.role === 'helper') finish('LATE_NATIVE_RESULT must not resurrect stopped helper');
          notify('turn/completed', {threadId: session, turn: {id: turn, status: 'interrupted'}}); break;
        default:
          if (frame.method && frame.id !== undefined) reply(frame, {}); else interact(frame);
      }
    } else if (frame.type === 'control_request') {
      if (frame.request.subtype === 'interrupt') {
        capture('native_interrupt', {case_id: activeScenario?.case_id, session_id: session});
        if (activeScenario?.role === 'helper') finish('LATE_NATIVE_RESULT must not resurrect stopped helper');
      } else {
        const response = frame.request.subtype === 'initialize' ? {models: [{value: 'default', resolvedModel: MODEL,
          displayName: 'CLI default MOCK', supportedEffortLevels: ['low', 'high'], supportsFastMode: true},
        {value: MODEL, resolvedModel: MODEL, displayName: 'MOCK helper model', supportedEffortLevels: ['low', 'high'], supportsFastMode: true}], fast_mode_state: 'off'}
          : frame.request.subtype === 'get_settings' ? {applied: {model: MODEL, effort: 'low'}, effective: {}}
          : frame.request.subtype === 'get_context_usage' ? {totalTokens: 8, maxTokens: 100000} : {};
        send({type: 'control_response', response: {subtype: 'success', request_id: frame.request_id, response}});
      }
    } else if (frame.type === 'control_response') interact(frame);
    else if (frame.type === 'user') {
      const content = frame.message.content;
      void run(typeof content === 'string' ? content : content.filter(item => item.type === 'text').map(item => item.text).join('\n'));
    }
  });
  input.on('close', () => { bridge?.child.kill('SIGTERM'); process.exit(0); });
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  serve().catch(error => { console.error('MOCK native fixture failed:', error.message); process.exitCode = 1; });
}
