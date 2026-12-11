// Read-only presets, live snapshots and scoped actions for Naro conversations.
const liveStatuses = new Set(['starting', 'running', 'waiting_approval', 'waiting_answer', 'waiting_user']);
const attentionStatuses = new Set(['waiting_approval', 'waiting_answer', 'waiting_user', 'failed', 'circuit_broken']);
const waitingStatuses = new Set(['waiting_approval', 'waiting_answer', 'waiting_user']);
const executing = status => status === 'working' || status === 'reworking';
const undispatched = status => ['waiting_deps', 'ready', 'pending'].includes(status);
const returnDuration = 2200;
const layoutPreference = 'narolink.team-chart-layout';
const roleLinkKey = member => `role:${member}`;
const taskLinkKey = task => `task:${task}`;
const waitingForWork = status => status?.startsWith('waiting_');
const teamIdOf = snapshot => snapshot?.run?.team_id || snapshot?.team?.id || snapshot?.live_org?.team_id || snapshot?.pending_plan?.team_id;
const dispatches = snapshot => (snapshot?.dispatches || []).filter(dispatch => !dispatch.cleared).map(dispatch => {
  if (dispatch.worker_session_id) return dispatch;
  const role = snapshot.live_org?.roles.find(role => role.dispatch_id === dispatch.id && role.provider === dispatch.provider);
  return role?.conversation_id ? {...dispatch, worker_session_id: role.conversation_id} : dispatch;
});
const needsAttention = dispatch => attentionStatuses.has(dispatch.status) || Boolean(dispatch.approval || dispatch.question);
const sessionKey = (provider, id) => provider && id ? `${provider}:${id}` : null;
const node = (tag, text, cls) => {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (cls) element.className = cls;
  return element;
};
const svgNode = tag => document.createElementNS('http://www.w3.org/2000/svg', tag);
const record = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const id = value => typeof value === 'string' && value.length > 0;
const records = (value, key) => Array.isArray(value) ? value.filter(item => record(item) && id(item[key])) : [];
const strings = value => Array.isArray(value) ? value.filter(item => typeof item === 'string') : [];

function parseTeam(team) {
  return {id: team.id, name: team.name, description: team.description,
    members: records(team.members, 'id').map(({id, provider, model, is_manager, reasoning_effort, permission_mode, fast_mode}) =>
      ({id, provider, model, is_manager, reasoning_effort, permission_mode, fast_mode}))};
}

function parseSnapshots(list) {
  return list.filter(snapshot => record(snapshot?.run) && id(snapshot.run.id)).map(snapshot => {
    const plan = snapshot.pending_plan;
    const org = snapshot.live_org;
    return {
      run: {...snapshot.run, revision: Number.isSafeInteger(snapshot.run.revision) ? snapshot.run.revision : 0},
      team: record(snapshot.team) && id(snapshot.team.id) ? parseTeam(snapshot.team) : null,
      pending_plan: record(plan) && id(plan.id) ? {
        ...plan, items: records(plan.items, 'task_key').map(item => ({...item, deps: strings(item.deps)})),
      } : null,
      tasks: records(snapshot.tasks, 'id').map(task => ({...task, deps: strings(task.deps)})),
      dispatches: records(snapshot.dispatches, 'id').map(({
        id, task_id, title, provider, model, worker_session_id, worker_run_id, cleared, member_id, member_name,
        worktree_path, worktree_branch, status, updated_at, summary, spec, files_modified, approval, question,
      }) => ({
        id, task_id, title, provider, model, worker_session_id, worker_run_id, cleared, member_id, member_name,
        worktree_path, worktree_branch, status, updated_at, summary, spec, files_modified: strings(files_modified),
        approval: Boolean(approval), question: Boolean(question),
      })),
      live_org: record(org) ? {
        ...org,
        manager: record(org.manager) ? org.manager : null,
        roles: records(org.roles, 'member_id').map(role => ({
          ...role, tasks: records(role.tasks, 'task_id').map(task => ({
            ...task, deps_titles: strings(task.deps_titles), files_modified: strings(task.files_modified),
          })),
        })),
      } : null,
    };
  });
}

// One tab per persistent conversation. Prefer its live dispatch, then its latest delivery.
function memberSessions(snapshot) {
  const sessions = new Map();
  for (const dispatch of dispatches(snapshot)) {
    const key = sessionKey(dispatch.provider, dispatch.worker_session_id);
    if (!key) continue;
    const previous = sessions.get(key);
    const live = liveStatuses.has(dispatch.status);
    const wasLive = previous && liveStatuses.has(previous.status);
    if (!previous || (live && !wasLive) || (live === wasLive &&
      (dispatch.updated_at || 0) >= (previous.updated_at || 0))) sessions.set(key, dispatch);
  }
  return sessions;
}

const statusLabels = {
  starting: '正在启动', working: '工作中', running: '进行中', reworking: '返工中', waiting_approval: '待审批', pending_approval: '方案待审批',
  waiting_answer: '待回答', waiting_user: '待回答', waiting_deps: '等待前置', ready: '就绪', pending: '等待开始',
  failed: '异常', completed: '已完成', stopped: '已停止', idle: '空闲', coordinating: '协调推进中', planning: '需求沟通中',
};

function orgStatus(org, t) {
  const roles = org?.roles || [];
  const waiting = roles.filter(role => role.needs_attention || waitingStatuses.has(role.status)).length;
  if (waiting) return t('待处理 {count}', {count: waiting});
  if (org?.stage === 'completed') return t('已完成');
  const working = roles.filter(role => executing(role.status)).length;
  if (working) return t('{count} 执行中', {count: working});
  return t(roles.length ? '协调中' : '规划中');
}

const wakeMarker = '[Naro Orchestration Wake — Incoming Worker Updates]';
const wakeMetadata = /^(?:[-*]\s+)?(?:\*\*)?(成员|改动文件|Files modified|Worktree changed files|Worktree 分支|Worktree branch|message_id|Dispatch ID|Status)(?:\*\*)?\s*[:：]\s*(?:\*\*)?(.*)$/i;
const wakeKinds = new Map([
  ['WORKER QUESTION', ['working', '成员提问']],
  ['WORKER ESCALATION', ['waiting_user', '异常上报']],
  ['PLAN REJECTED', ['waiting_user', '方案驳回']],
  ['USER INTERVENTION', ['working', '用户插话']],
  ['WATCHDOG ALERT', ['waiting_user', '超时提醒']],
]);
const cleanWakeText = text => text
  .replace(/\s*（member_id: `[^`]*`，dispatch_id: `[^`]*`）|\s*\(`(?:dispatch:)?(?:disp|member|mem|tm|task|msg)[_-][^`]*`\)|\s*\(`dispatch:[^`]*`\)/g, '')
  .replace(/^\s*#{1,6}\s+|`|\*\*/g, '').trim();
const readableMember = text => text && !/^(?:unknown member|user|coordinator|dispatch:.*|(?:member|mem|tm|disp)[_-][\w-]+)$/i.test(text) ? text : '';

export const isTeamWake = (role, text) => role === 'user' && typeof text === 'string' && text.startsWith(wakeMarker);

const masterInstructions = new Map([
  ['[Master 返工要求]', ['Master 打回返工', '请按上述要求修改，完成后重新调用 naro_worker_done 汇报。']],
  ['[Coordinator Message]', ['Master 追加指令', 'When finished, report via `naro_worker_done`.']],
  ['[Coordinator Answer to your question]', ['Master 回复提问', 'Continue your task and report via `naro_worker_done` when finished.']],
]);

export function parseMasterInstruction(role, text) {
  if (role !== 'user' || typeof text !== 'string' || text[0] !== '[') return null;
  const [marker, ...lines] = text.split(/\r?\n/);
  if (marker === '[Naro Dispatched Worker]') {
    const taskStart = lines.indexOf('=== TASK ===');
    const header = taskStart === -1 ? lines : lines.slice(0, taskStart);
    const task = header.find(line => line.startsWith('- Task: '))?.slice('- Task: '.length).trim() || '';
    const suffix = task.match(/\s+\(`([^`]+)`\)$/);
    return {label: 'Master 派发任务', taskId: suffix?.[1], title: suffix ? task.slice(0, suffix.index) : task,
      body: taskStart === -1 ? '' : lines.slice(taskStart + 1).join('\n').trim()};
  }
  const instruction = masterInstructions.get(marker);
  if (!instruction) return null;
  const [label, footer] = instruction;
  const body = lines.join('\n').trimEnd();
  const footerStart = body.lastIndexOf('\n') + 1;
  return {label, rework: marker === '[Master 返工要求]',
    body: (body.slice(footerStart) === footer ? body.slice(0, footerStart) : body).trim()};
}

export function parseTeamWake(text, members) {
  const reports = [], unlocked = [];
  let report, readingUnlocked = false;
  for (const raw of text.slice(wakeMarker.length).split(/\r?\n/)) {
    const line = raw.trim();
    if (/^(?:Still running \(|Handle any questions\/unblocked tasks above,|All dispatched workers have now settled\.)/.test(line)) break;
    if (line === '### Unblocked Ready DAG Tasks') {
      readingUnlocked = true;
      report = null;
      continue;
    }
    const heading = /^###\s+\[([^\]]+)\]\s+(.*?)\s+\(`([^`]*)`\)$/.exec(line);
    if (heading) {
      const [, label, subject, actor] = heading;
      const kind = label.split(' (')[0];
      const [status, stateLabel] = kind === 'WORKER DONE'
        ? (/^Failed:/i.test(subject) ? ['failed', '执行失败'] : ['completed', '已完成'])
        : wakeKinds.get(kind) || ['', '成员动态'];
      const title = subject.replace(/^Blocked \((.*)\):.*$/, '$1')
        .replace(/^(?:Completed:|Failed:|Question from\s+|Worker exited with error:|用户插话更新[:：]|静默巡检提醒[:：])\s*/i, '');
      report = {status, stateLabel, title: cleanWakeText(title), actor, member: '', files: new Set(), branch: '', body: []};
      reports.push(report);
      readingUnlocked = false;
      continue;
    }
    if (readingUnlocked) {
      const title = /^[-*]\s+`?task_[\w-]+`?\s*[:：]\s*(.+)$/.exec(line)?.[1];
      if (title) unlocked.push(cleanWakeText(title));
      continue;
    }
    if (!report || /^(?:```|~~~|请调用 `naro_member_inspect`)/.test(line)) continue;
    const metadata = wakeMetadata.exec(line);
    if (metadata) {
      const [, label, value] = metadata;
      switch (label.toLowerCase()) {
        case '成员': report.member ||= readableMember(cleanWakeText(value.replace(/\s*\(`[^`]*`\)$/, ''))); break;
        case 'worktree 分支':
        case 'worktree branch': report.branch ||= value.replace(/^`|`$/g, '').trim(); break;
        case '改动文件':
        case 'files modified':
        case 'worktree changed files':
          for (const path of value.split(/,\s*/)) {
            const file = path.trim().replace(/^`|`$/g, '');
            if (file) report.files.add(file);
          }
      }
      continue;
    }
    report.member ||= readableMember(/^成员「([^」]+)」（member_id:/.exec(line)?.[1]);
    report.body.push(cleanWakeText(line));
  }
  return {unlocked, reports: reports.map(({actor, member, files, body, ...report}) => ({
    ...report, member: member || readableMember(members.get(actor.replace(/^dispatch:/, ''))) || readableMember(actor),
    files: [...files], body: body.join('\n').trim(),
  }))};
}

function connectChart(chart, master, cards, deadlines) {
  const svg = svgNode('svg');
  svg.classList.add('team-links');
  svg.setAttribute('aria-hidden', 'true');
  chart.prepend(svg);
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  let frame = 0;
  let links = [];

  function animate(now) {
    frame = 0;
    if (document.hidden || reduced.matches || !chart.getClientRects().length) return;
    let pending = false;
    for (const {key, status, index, period, path, length, pulse} of links) {
      const remaining = deadlines.get(key) - now;
      if (!length || (!executing(status) && !(remaining > 0))) {
        pulse.setAttribute('visibility', 'hidden');
        continue;
      }
      const progress = executing(status)
        ? (now / period + index * 0.19) % 1
        : 1 - ((1 - remaining / returnDuration) * 2) % 1;
      const point = path.getPointAtLength(length * progress);
      pulse.setAttribute('visibility', 'visible');
      pulse.setAttribute('cx', point.x);
      pulse.setAttribute('cy', point.y);
      pending = true;
    }
    if (pending) frame = requestAnimationFrame(animate);
  }

  function syncMotion() {
    cancelAnimationFrame(frame);
    frame = 0;
    for (const {pulse} of links) pulse.setAttribute('visibility', 'hidden');
    animate(performance.now());
  }

  function layout() {
    const bounds = chart.getBoundingClientRect();
    const top = master.getBoundingClientRect();
    const mobile = matchMedia('(max-width: 759px)').matches;
    const vertical = !mobile && chart.dataset.layout === 'vertical';
    const measured = cards.map(entry => ({...entry, rect: entry.card.getBoundingClientRect()}));
    svg.replaceChildren();
    links = [];
    function addLink(key, status, index, period, kind, geometry) {
      const path = svgNode('path');
      path.classList.add(`team-${kind}-link`);
      path.setAttribute('d', geometry);
      const pulse = svgNode('circle');
      pulse.setAttribute('r', '3.5');
      pulse.setAttribute('class', `team-pulse team-${kind}-pulse ${executing(status) ? status : 'returning'}`);
      svg.append(path, pulse);
      links.push({key, status, index, period, path, length: path.getTotalLength(), pulse});
    }
    for (const [index, {rect, role, taskRows}] of measured.entries()) {
      const roleLeft = rect.left - bounds.left;
      const roleMidY = rect.top + rect.height / 2 - bounds.top;
      const roleCenter = roleLeft + rect.width / 2;
      const roleTop = rect.top - bounds.top;
      const offset = (index - (measured.length - 1) / 2) * Math.min(8, top.width / Math.max(1, measured.length));
      let startX, startY, geometry;
      if (mobile) {
        startX = top.left - bounds.left;
        const spread = measured.length > 1 ? index / (measured.length - 1) : 0;
        startY = top.bottom - bounds.top - spread * Math.min(12, top.height * .2);
        const bendX = Math.max(4, Math.min(startX, roleLeft) * (.55 - .30 * spread));
        geometry = `M ${startX} ${startY} C ${bendX} ${startY}, ${bendX} ${roleMidY}, ${roleLeft} ${roleMidY}`;
      } else if (vertical) {
        if (index === 0) {
          startX = top.right - bounds.left;
          startY = Math.max(top.top - bounds.top + 12, Math.min(roleMidY, top.bottom - bounds.top - 12));
          const reach = Math.max(24, (roleLeft - startX) * .6);
          geometry = `M ${startX} ${startY} C ${startX + reach} ${startY}, ${roleLeft - reach} ${roleMidY}, ${roleLeft} ${roleMidY}`;
        } else {
          startX = top.right - bounds.left - Math.min(10 + (index - 1) * 6, top.width * .45);
          startY = top.bottom - bounds.top;
          const bend = Math.max(24, (roleLeft - startX) * .48);
          geometry = `M ${startX} ${startY} C ${startX + 2} ${startY + (roleMidY - startY) * .62}, ${roleLeft - bend} ${roleMidY}, ${roleLeft} ${roleMidY}`;
        }
      } else {
        startX = top.left + top.width / 2 - bounds.left + offset;
        startY = top.bottom - bounds.top;
        const bend = Math.max(20, (roleTop - startY) * .5);
        geometry = `M ${startX} ${startY} C ${startX} ${startY + bend}, ${roleCenter} ${roleTop - bend}, ${roleCenter} ${roleTop}`;
      }
      addLink(roleLinkKey(role.member_id), role.status, index, 1400, 'role', geometry);
      const roleBottom = rect.bottom - bounds.top;
      for (const [taskIndex, {button, task}] of taskRows.entries()) {
        const taskRect = button.getBoundingClientRect();
        const taskMidY = taskRect.top + taskRect.height / 2 - bounds.top;
        const taskLeft = taskRect.left - bounds.left;
        if (vertical) {
          const sx = rect.right - bounds.left;
          const sy = Math.max(rect.top - bounds.top + 10, Math.min(rect.bottom - bounds.top - 10,
            roleMidY + (taskIndex - (taskRows.length - 1) / 2) * 4));
          const bend = Math.max(12, (taskLeft - sx) * .5);
          geometry = `M ${sx} ${sy} C ${sx + bend} ${sy}, ${taskLeft - bend} ${taskMidY}, ${taskLeft} ${taskMidY}`;
        } else {
          const sx = roleLeft + 10 + taskIndex * 2;
          const channel = roleLeft + 6;
          geometry = `M ${sx} ${roleBottom} C ${channel} ${roleBottom + 12}, ${channel} ${taskMidY}, ${taskLeft} ${taskMidY}`;
        }
        addLink(taskLinkKey(task.task_id), task.status, taskIndex, 1300, 'task', geometry);
      }
    }
    svg.append(...links.map(({pulse}) => pulse));
    syncMotion();
  }

  const resize = new ResizeObserver(layout);
  resize.observe(chart);
  resize.observe(master);
  for (const {card, taskRows} of cards) {
    resize.observe(card);
    for (const {button} of taskRows) resize.observe(button);
  }
  window.addEventListener('resize', layout);
  reduced.addEventListener('change', syncMotion);
  document.addEventListener('visibilitychange', syncMotion);
  layout();
  return () => {
    cancelAnimationFrame(frame);
    resize.disconnect();
    window.removeEventListener('resize', layout);
    reduced.removeEventListener('change', syncMotion);
    document.removeEventListener('visibilitychange', syncMotion);
  };
}

export function createConversationHelpers({
  api, getConversation, openConversation, changed, accessLost, isNew, selectTeam, logo, t, feedback,
}) {
  const $ = id => document.getElementById(id);
  const button = (label, fn, cls = 'secondary') => {
    const element = node('button', label, cls);
    element.type = 'button';
    element.onclick = fn;
    return element;
  };
  const dialog = node('dialog', '', 'app-dialog team-detail');
  dialog.setAttribute('aria-labelledby', 'team-dialog-title');
  document.body.append(dialog);
  let paired = false, denied = false, unsupported = false, suspended = false;
  let request, access = 0, bindingRevision = 0, nextPoll = 0, failures = 0;
  let snapshots = [], teams = [], bindings = new Map(), members = new Set(), memberRuns = new Set();
  let lastRender, disposeChart, dialogTarget;
  const tabs = new Map(), approvals = new Map(), expanded = new Set(), pulses = new Map();
  const writes = new Set(), startupBindings = new Map();
  const knownMembers = new Map();
  const pendingActions = new Set();

  function ownsSession(id, provider, runId) {
    return members.has(sessionKey(provider, id)) || memberRuns.has(sessionKey(provider, runId));
  }

  function matches(snapshot, provider, id, runId) {
    const run = snapshot.run;
    return run.coordinator_provider === provider &&
      Boolean((id && [run.coordinator_conversation_id, run.coordinator_session_id].includes(id)) ||
        (runId && run.coordinator_run_id === runId));
  }

  function snapshotFor(provider, id, runId) {
    return snapshots.find(snapshot => teamIdOf(snapshot) && matches(snapshot, provider, id, runId))
      || (id && snapshots.find(snapshot => teamIdOf(snapshot) && snapshot.run.coordinator_conversation_id === id));
  }

  function bindingFor(provider, id) {
    if (!id) return null;
    const exact = bindings.get(sessionKey(provider, id));
    if (exact) return exact;
    // A Naro conversation anchor survives a change of engine.
    const candidates = new Set([...bindings.values()].filter(binding => binding.session_id === id).map(binding => binding.team_id));
    return candidates.size === 1 ? {team_id: candidates.values().next().value} : null;
  }

  function teamInfo(provider, id, runId) {
    const snapshot = snapshotFor(provider, id, runId);
    const binding = bindingFor(provider, id);
    const teamId = binding?.team_id || teamIdOf(snapshot);
    if (!teamId) return null;
    const team = teams.find(team => team.id === teamId) || snapshot?.team;
    const workers = dispatches(snapshot);
    const roles = snapshot?.live_org?.roles || [];
    return {
      teamId, team, snapshot,
      provider: snapshot?.run.coordinator_provider || binding?.provider || provider,
      name: team?.name || snapshot?.live_org?.team_name || t('智能团队'),
      running: Boolean(snapshot?.run.coordinator_run_id || workers.some(worker => liveStatuses.has(worker.status))
        || roles.some(role => executing(role.status))),
      attention: snapshot?.pending_plan?.status === 'pending' || workers.some(needsAttention) || roles.some(role => role.needs_attention),
    };
  }

  function currentTeam(target = getConversation()) {
    if (!target || !paired || denied || unsupported) return null;
    const selected = teams.find(team => team.id === target.selectedTeamId);
    const info = teamInfo(target.provider, target.sessionId, target.run || target.attentionRun);
    return info || (selected ? {teamId: selected.id, team: selected, name: selected.name, provider: target.provider} : null);
  }

  function currentMember(target = getConversation(), runId) {
    if (!paired || denied || unsupported) return null;
    const key = sessionKey(target.provider, target.sessionId);
    for (const snapshot of snapshots) {
      if (!teamIdOf(snapshot)) continue;
      const dispatch = runId
        ? dispatches(snapshot).find(item => item.worker_run_id === runId && item.provider === target.provider)
        : memberSessions(snapshot).get(key);
      if (dispatch) return {snapshot, dispatch};
    }
    return null;
  }

  async function memberAction(member, action, fields = {}) {
    if (!paired || denied || unsupported || suspended) throw new Error(t('智能团队访问已关闭。'));
    const generation = access;
    const controller = new AbortController();
    const key = JSON.stringify([member.snapshot.run.id, member.dispatch.id, action === 'worktree_diff']);
    if (pendingActions.has(key)) throw new Error(t('操作正在进行。'));
    pendingActions.add(key);
    writes.add(controller);
    try {
      const result = await api('/orchestration/actions', {
        action, run_id: member.snapshot.run.id, dispatch_id: member.dispatch.id, ...fields,
      }, {quiet: true, signal: controller.signal});
      if (generation !== access) throw new Error(t('智能团队访问已关闭。'));
      if (action !== 'worktree_diff') void refresh(true);
      return result;
    } catch (problem) {
      if (generation === access && problem.status === 403) privacyChanged(false);
      throw problem;
    } finally {
      writes.delete(controller);
      if (generation === access) pendingActions.delete(key);
    }
  }

  function openMember(snapshot, dispatch, task) {
    const active = memberSessions(snapshot).get(sessionKey(dispatch.provider, dispatch.worker_session_id)) || dispatch;
    const role = snapshot.live_org?.roles.find(role => role.member_id === active.member_id || role.dispatch_id === active.id);
    openConversation({
      provider: active.provider, id: active.worker_session_id,
      runId: liveStatuses.has(active.status) ? active.worker_run_id : null,
      title: active.member_name || role?.name || active.title || t('成员'),
      cwd: active.worktree_path || snapshot.run.cwd, model: active.model,
      task: task && {id: task.task_id, title: task.title},
    });
  }

  function showMemberAction(member, action, label) {
    startDialog(label);
    const target = dialogTarget;
    const error = node('p', '', 'orch-error');
    error.setAttribute('role', 'alert');
    const cancel = button(t('关闭'), closeDialog);
    const footer = node('footer', '', 'team-dialog-actions');
    footer.append(cancel);
    let input;
    if (action === 'reject_member') {
      input = node('textarea');
      input.placeholder = t('修改意见');
      input.setAttribute('aria-label', input.placeholder);
      dialog.append(input);
    }
    if (action === 'cleanup_worktree') dialog.append(node('p', t('将永久删除独立 Worktree 和分支。')));
    if (member.dispatch.worktree_branch && action !== 'reject_member') {
      dialog.append(node('code', member.dispatch.worktree_branch));
    }
    const body = node('div', '', 'team-action-result');
    dialog.append(body, error, footer);
    const confirm = button(t('确认'), () => void submit(), 'primary');
    if (action !== 'worktree_diff') footer.append(confirm);
    async function submit() {
      if (confirm.disabled || target !== getConversation() || dialogTarget !== target) return;
      const current = currentMember(target);
      if (current?.dispatch.id !== member.dispatch.id ||
        (action !== 'worktree_diff' && (target.busy || target.sending || liveStatuses.has(current.dispatch.status)))) {
        error.textContent = t('成员状态已变化，请重新打开操作。');
        return;
      }
      let fields = {};
      if (input) fields = {message: input.value.trim() || t('请重新与用户确认需求。')};
      if (action === 'cleanup_worktree') fields = {delete_branch: true};
      confirm.disabled = true;
      if (input) input.readOnly = true;
      error.textContent = '';
      try {
        const result = await memberAction(current, action, fields);
        if (!body.isConnected) return;
        if (action === 'worktree_diff') {
          const files = node('ul', '', 'team-files');
          for (const file of strings(result?.files)) files.append(node('li', file));
          body.replaceChildren(files, node('pre', result?.diff || t('无改动')));
          if (result?.truncated) body.append(node('p', t('Diff 已截断')));
        } else {
          feedback(result?.message || t('操作成功'));
          closeDialog();
        }
      } catch (problem) {
        error.textContent = problem.message || t('操作失败');
      } finally {
        confirm.disabled = false;
        if (input) input.readOnly = false;
      }
    }
    dialog.showModal();
    if (action === 'worktree_diff') {
      body.textContent = t('加载中');
      void submit().finally(() => {
        if (error.textContent) body.replaceChildren();
      });
    }
  }

  function canTakeover(target) {
    return paired && !denied && !unsupported && Boolean(target.sessionId && !target.data?.archived
      && !ownsSession(target.sessionId, target.provider, target.run) && !currentTeam(target) && teams.length);
  }

  async function bind(provider, id, teamId) {
    if (!paired || denied || unsupported || suspended || !provider || !id) return false;
    const generation = access;
    const controller = new AbortController();
    writes.add(controller);
    try {
      const reply = await api('/orchestration/teams/bind',
        {provider, session_id: id, conversation_id: id, team_id: teamId}, {quiet: true, signal: controller.signal});
      if (generation !== access) return false;
      if (reply?.binding?.team_id !== teamId) throw new Error(t('电脑端未确认团队绑定。'));
      ++bindingRevision;
      bindings.set(sessionKey(provider, id), {provider, session_id: id, team_id: teamId});
      changed();
      return true;
    } catch (problem) {
      if (generation !== access) return false;
      if (problem.status === 403) privacyChanged(false);
      throw problem;
    } finally {
      writes.delete(controller);
    }
  }

  function bindStarted(provider, id, teamId) {
    const key = sessionKey(provider, id);
    if (!key || !teamId || !paired || denied || unsupported || startupBindings.has(key) || bindings.get(key)?.team_id === teamId) return;
    startupBindings.set(key, {provider, id, teamId, pending: false});
    syncStartupBindings();
  }

  function syncStartupBindings() {
    if (!canRead()) return;
    for (const [key, entry] of startupBindings) {
      if (entry.pending) continue;
      entry.pending = true;
      void bind(entry.provider, entry.id, entry.teamId).then(success => {
        if (success && startupBindings.get(key) === entry) startupBindings.delete(key);
      }).catch(problem => {
        if (problem.status && problem.status < 500 && problem.status !== 429 && startupBindings.get(key) === entry) {
          startupBindings.delete(key);
        }
      }).finally(() => { entry.pending = false; });
    }
  }

  function closeDialog() {
    dialogTarget = null;
    if (dialog.open) dialog.close();
    dialog.replaceChildren();
  }
  dialog.addEventListener('close', () => { if (!dialog.open) closeDialog(); });

  function startDialog(title) {
    const heading = node('h2', t(title));
    heading.id = 'team-dialog-title';
    dialog.replaceChildren(heading);
    dialogTarget = getConversation();
  }

  function openTakeover(target) {
    if (!canTakeover(target) || target !== getConversation()) return;
    startDialog('团队接管');
    const form = node('form', '', 'team-takeover');
    const list = node('fieldset');
    list.append(node('legend', t('选择团队')));
    for (const team of teams) {
      const label = node('label', '', 'team-preset');
      const choice = node('input');
      choice.type = 'radio';
      choice.name = 'team';
      choice.value = team.id;
      choice.required = true;
      const copy = node('span');
      copy.append(node('strong', team.name));
      if (team.description) copy.append(node('small', team.description));
      label.append(choice, copy);
      list.append(label);
    }
    const error = node('p', '', 'orch-error');
    error.setAttribute('role', 'alert');
    const cancel = button(t('取消'), closeDialog);
    const confirm = button(t('确认接管'), null, 'primary');
    confirm.type = 'submit';
    form.append(list, error, node('footer', '', 'team-dialog-actions'));
    form.lastElementChild.append(cancel, confirm);
    form.onsubmit = async event => {
      event.preventDefault();
      if (list.disabled || target !== getConversation() || !canTakeover(target) || target.busy || target.sending) return;
      const selected = new FormData(form).get('team');
      if (!teams.some(team => team.id === selected)) return;
      list.disabled = confirm.disabled = true;
      error.textContent = '';
      try {
        if (await bind(target.provider, target.sessionId, selected) && dialogTarget === target) closeDialog();
      } catch (problem) {
        error.textContent = problem.message;
      } finally {
        list.disabled = confirm.disabled = false;
      }
    };
    dialog.append(form);
    dialog.showModal();
  }

  function statePill(status, label = statusLabels[status] || '空闲') {
    const pill = node('span', t(label), 'team-status');
    pill.dataset.status = status;
    return pill;
  }

  function showTask(snapshot, role, task) {
    startDialog('任务交付详情');
    const title = node('div', '', 'team-task-heading');
    title.append(node('h3', task.title || t('任务')), statePill(task.status));
    dialog.append(title, node('p', [role.name, task.task_id].filter(Boolean).join(' · '), 'orch-muted'));
    const workers = dispatches(snapshot);
    const taskDispatch = workers.findLast(dispatch => dispatch.task_id === task.task_id);
    const graphTask = snapshot.tasks.find(item => item.id === task.task_id);
    const dependencies = task.deps_titles.length ? task.deps_titles
      : graphTask?.deps.map(id => snapshot.tasks.find(item => item.id === id)?.title || id) || [];
    const details = node('dl', '', 'team-task-details');
    for (const [label, value] of [
      ['前置依赖', dependencies.join(t('、'))], ['任务说明', task.spec || graphTask?.spec || taskDispatch?.spec],
      ['交付摘要', task.result_summary || graphTask?.result_summary || taskDispatch?.summary],
    ]) details.append(node('dt', t(label)), node('dd', value || '—'));
    const files = node('ul', '', 'team-files');
    for (const file of task.files_modified.length ? task.files_modified : taskDispatch?.files_modified || []) {
      files.append(node('li', file));
    }
    const changes = node('dd');
    changes.append(files.childElementCount ? files : document.createTextNode('—'));
    details.append(node('dt', t('改动文件')), changes);
    dialog.append(details);
    const exact = workers.findLast(dispatch => dispatch.task_id === task.task_id && dispatch.worker_session_id);
    const destination = exact || workers.find(dispatch => dispatch.id === role.dispatch_id);
    const locate = button(t('在会话中定位此任务'), () => {
      closeDialog();
      openMember(snapshot, destination, task);
    }, 'primary');
    locate.disabled = undispatched(task.status) || !destination?.worker_session_id;
    const footer = node('footer', '', 'team-dialog-actions');
    footer.append(button(t('关闭'), closeDialog), locate);
    dialog.append(footer);
    dialog.showModal();
  }

  function roleCard(name, provider, model, status, label, attention, branch, rework, click) {
    const card = click ? button('', click, 'team-role') : node('section', '', 'team-role');
    const heading = node('span', '', 'team-role-heading');
    const icon = logo(provider);
    if (icon) heading.append(icon);
    heading.append(node('strong', name));
    card.append(heading, statePill(attention && !waitingStatuses.has(status) && status !== 'failed' ? 'waiting_approval' : status, label));
    if (model) card.append(node('span', model, 'team-role-model'));
    if (branch) card.append(node('code', branch, 'team-role-branch'));
    if (rework) card.append(node('span', t('返工 {count} 次', {count: rework}), 'team-rework'));
    return card;
  }

  function renderOrg(area, info, identity, switchTab) {
    const snapshot = info.snapshot;
    const org = snapshot?.live_org;
    const manager = org?.manager;
    const preset = info.team?.members?.find(member => member.is_manager);
    const chart = node('div', '', 'team-org');
    let selectedLayout;
    try { selectedLayout = localStorage.getItem(layoutPreference); } catch {}
    chart.dataset.layout = selectedLayout === 'vertical' ? 'vertical' : 'horizontal';
    const layoutControls = node('div', '', 'team-layout-controls');
    for (const [layout, label] of [['horizontal', '横向布局'], ['vertical', '纵向布局']]) {
      const control = button('', () => {
        chart.dataset.layout = layout;
        for (const item of layoutControls.children) item.setAttribute('aria-pressed', String(item.dataset.layout === layout));
        try { localStorage.setItem(layoutPreference, layout); } catch {}
      }, 'team-layout-button');
      control.dataset.layout = layout;
      control.title = t(label);
      control.setAttribute('aria-label', t(label));
      control.setAttribute('aria-pressed', String(chart.dataset.layout === layout));
      const icon = svgNode('svg');
      icon.setAttribute('viewBox', '0 0 20 20');
      icon.setAttribute('aria-hidden', 'true');
      const path = svgNode('path');
      path.setAttribute('d', layout === 'horizontal' ? 'M10 3v4M4 12V9h12v3M10 9v3M7 3h6M2 15h4M8 15h4M14 15h4' : 'M3 10h4M12 4H9v12h3M9 10h3M3 7v6M15 2v4M15 8v4M15 14v4');
      icon.append(path);
      control.append(icon);
      layoutControls.append(control);
    }
    chart.append(layoutControls);
    const master = roleCard('Master', manager?.provider || preset?.provider || info.provider, manager?.model || preset?.model,
      manager?.status || 'planning', statusLabels[manager?.status] || (info.running ? '需求沟通中' : '等待开始'),
      false, null, 0, () => switchTab('master'));
    master.classList.add('team-master');
    chart.append(master);
    const roles = node('div', '', 'team-roles');
    const cards = [];
    for (const role of org?.roles || []) {
      const column = node('div', '', 'team-role-column');
      const worker = dispatches(snapshot).find(dispatch => dispatch.id === role.dispatch_id && dispatch.worker_session_id);
      const card = roleCard(role.name || t('成员'), role.provider, role.model, role.status, statusLabels[role.status],
        role.needs_attention, role.worktree_branch, role.rework_count, worker ? () => openMember(snapshot, worker) : null);
      const taskRows = [];
      cards.push({card, role, taskRows});
      column.append(card);
      const tasks = role.tasks || [];
      if (tasks.length) {
        const key = JSON.stringify([identity, role.member_id]);
        const open = expanded.has(key);
        const list = node('div', '', 'team-tasks');
        for (const task of open ? tasks : tasks.slice(0, 3)) {
          const taskButton = button('', () => showTask(snapshot, role, task), 'team-task');
          taskButton.append(node('span', task.title || t('任务')), statePill(task.status));
          list.append(taskButton);
          taskRows.push({button: taskButton, task});
        }
        if (tasks.length > 3) {
          const toggle = button(t(open ? '收起' : '查看更多 (+{count})', {count: tasks.length - 3}), () => {
            if (open) expanded.delete(key);
            else expanded.add(key);
            lastRender = null;
            renderCollaboration();
            [...area.querySelectorAll('.team-task-toggle')].find(control => control.dataset.role === role.member_id)?.focus();
          }, 'team-task-toggle');
          toggle.dataset.role = role.member_id;
          toggle.setAttribute('aria-expanded', String(open));
          list.append(toggle);
        }
        column.append(list);
      }
      roles.append(column);
    }
    chart.append(roles);
    area.append(chart);
    if (cards.length && !suspended) disposeChart = connectChart(chart, master, cards, pulses.get(snapshot.run.id) || new Map());
  }

  function renderPlan(strip, snapshot, plan) {
    const key = JSON.stringify([snapshot.run.id, plan.id]);
    if (!approvals.has(key)) approvals.set(key, {draft: '', selection: [0, 0], pending: false, submitted: false});
    const state = approvals.get(key);
    if (state.submitted) return;
    strip.hidden = false;
    const card = node('section', '', 'team-plan');
    card.append(node('h3', t('方案审批卡')), node('p', plan.summary));
    const list = node('ol', '', 'team-plan-items');
    const names = new Map((plan.items || []).map(item => [item.task_key, item.title]));
    for (const item of plan.items || []) {
      const row = node('li');
      row.append(node('strong', item.title));
      const deps = (item.deps || []).map(id => names.get(id) || id);
      if (deps.length) row.append(node('small', t('依赖 {tasks}', {tasks: deps.join(t('、'))})));
      list.append(row);
    }
    card.append(list);
    const input = node('textarea');
    input.placeholder = t('驳回意见');
    input.setAttribute('aria-label', input.placeholder);
    input.value = state.draft;
    input.dataset.plan = key;
    input.oninput = () => { state.draft = input.value; };
    const actions = node('div', '', 'team-dialog-actions');
    const error = node('p', state.error, 'orch-error');
    error.setAttribute('role', 'alert');
    const approve = button(t('通过'), () => void submit('approve_plan'), 'primary');
    const reject = button(t('驳回'), () => void submit('reject_plan'));
    actions.append(reject, approve);
    const sync = () => {
      approve.disabled = reject.disabled = state.pending;
      input.readOnly = state.pending;
      error.textContent = state.error || '';
    };
    async function submit(action) {
      if (state.pending || state.submitted || !paired || denied || suspended) return;
      const rejecting = action === 'reject_plan';
      if (rejecting && !state.draft.trim()) {
        state.error = t('请填写驳回意见');
        sync();
        input.focus();
        return;
      }
      const generation = access;
      const controller = new AbortController();
      writes.add(controller);
      state.selection = [input.selectionStart, input.selectionEnd];
      state.pending = true;
      state.error = '';
      sync();
      try {
        await api('/orchestration/actions', {
          action, run_id: snapshot.run.id, plan_id: plan.id, ...(rejecting ? {message: state.draft.trim()} : {}),
        }, {quiet: true, signal: controller.signal});
        if (generation !== access) return;
        state.submitted = true;
        state.draft = '';
        lastRender = null;
        renderCollaboration();
        void refresh(true);
      } catch (problem) {
        if (generation !== access) return;
        if (problem.status === 403) privacyChanged(false);
        else {
          state.error = problem.message || t('操作失败');
          if (rejecting) {
            const currentInput = strip.querySelector('textarea');
            if (currentInput?.dataset.plan === key) {
              currentInput.focus();
              currentInput.setSelectionRange(...state.selection);
            }
          }
        }
      } finally {
        writes.delete(controller);
        state.pending = false;
        sync();
        if (!input.isConnected && generation === access && !state.submitted) {
          lastRender = null;
          renderCollaboration();
        }
      }
    }
    sync();
    const feedback = node('div', '', 'team-reject');
    feedback.append(input, error, actions);
    card.append(feedback);
    strip.append(card);
  }

  function renderCollaboration() {
    const strip = $('smart-team-strip'), activity = $('collaboration-activity');
    const nav = $('team-view-switch'), orgView = $('team-org-view');
    const target = getConversation();
    if (dialogTarget && target !== dialogTarget) closeDialog();
    const available = paired && !denied && !unsupported;
    const fresh = isNew(target);
    const member = available ? currentMember(target) : null;
    const masterRun = member?.snapshot.run;
    const masterId = masterRun?.coordinator_conversation_id || masterRun?.coordinator_session_id;
    const info = available && (member ? teamInfo(masterRun.coordinator_provider, masterId, masterRun.coordinator_run_id)
      : currentTeam(target));
    const activationId = target.sessionId || target.run || target.attentionRun;
    const identity = target.sessionId || (activationId ? sessionKey(target.provider, activationId) : target.draftId);
    const tab = tabs.get(identity) || 'master';
    const key = JSON.stringify([available, fresh, identity, tab, info, member, member && (target.busy || target.sending),
      fresh ? teams : null, t('团队架构')]);
    if (key === lastRender) return;
    lastRender = key;
    const input = strip.contains(document.activeElement) && document.activeElement.matches('textarea') ? document.activeElement : null;
    const selection = input ? [input.selectionStart, input.selectionEnd] : null;
    disposeChart?.();
    disposeChart = null;
    for (const area of [strip, activity, nav, orgView]) {
      area.hidden = true;
      area.replaceChildren();
    }
    const chat = $('chat-group');
    chat.toggleAttribute('data-team', Boolean(info && !fresh));
    chat.toggleAttribute('data-team-org', Boolean(info && !fresh && !member && tab === 'org'));
    if (!available) return;
    if (fresh) {
      const options = teams.filter(team => team.members?.some(member => member.is_manager && member.provider));
      if (!options.length) return;
      strip.hidden = false;
      const chips = node('div', '', 'team-chips');
      chips.setAttribute('aria-label', t('智能团队'));
      for (const team of options) {
        const selected = target.selectedTeamId === team.id;
        const chip = button(team.name, () => selectTeam(selected ? null : team), 'team-chip');
        chip.setAttribute('aria-pressed', String(selected));
        if (team.description) chip.title = team.description;
        chips.append(chip);
      }
      strip.append(chips);
      return;
    }
    if (member) {
      const worker = member.dispatch;
      activity.hidden = false;
      activity.append(node('p', t('对「{member}」发言 · 完成后自动汇报 Master', {member: worker.member_name || worker.title || t('成员')})));
      if (masterId) activity.append(button(t('返回 Master'), () => openConversation({
        provider: masterRun.coordinator_provider, id: masterId, runId: masterRun.coordinator_run_id,
        title: masterRun.objective, cwd: masterRun.cwd,
      })));
      const actions = node('div', '', 'team-member-actions');
      const busy = target.busy || target.sending || liveStatuses.has(worker.status);
      const add = (label, action, disabled = false) => {
        const control = button(t(label), () => showMemberAction(member, action, label));
        control.disabled = disabled;
        actions.append(control);
      };
      if (!busy) add('打回重做', 'reject_member');
      if (worker.worktree_path) {
        add('查看 Worktree Diff', 'worktree_diff');
        add('合并分支', 'merge_worktree', busy);
        add('清理 Worktree', 'cleanup_worktree', busy);
      }
      if (actions.childElementCount) activity.append(actions);
    }
    if (!info || !activationId) return;
    const switchTab = next => {
      if (member) {
        if (!masterId) return;
        tabs.set(masterId, next);
        openConversation({provider: masterRun.coordinator_provider, id: masterId, runId: masterRun.coordinator_run_id,
          title: masterRun.objective, cwd: masterRun.cwd});
        return;
      }
      tabs.set(identity, next);
      renderCollaboration();
      nav.querySelector('[aria-pressed="true"]')?.focus({preventScroll: true});
    };
    const master = button('Master', () => switchTab('master'), 'team-segment');
    const plan = info.snapshot?.pending_plan;
    if ((plan?.status === 'pending' && !approvals.get(JSON.stringify([info.snapshot.run.id, plan.id]))?.submitted) ||
        dispatches(info.snapshot).some(dispatch => waitingStatuses.has(dispatch.status) || dispatch.question || dispatch.approval)) {
      const dot = node('span', '', 'team-attention-dot');
      dot.setAttribute('aria-label', t('待处理'));
      master.append(dot);
    }
    const org = button(t('团队架构'), () => switchTab('org'), 'team-segment');
    org.append(node('span', orgStatus(info.snapshot?.live_org, t), 'team-org-status'));
    master.setAttribute('aria-pressed', String(!member && tab === 'master'));
    org.setAttribute('aria-pressed', String(!member && tab === 'org'));
    master.disabled = org.disabled = Boolean(member && !masterId);
    nav.hidden = false;
    nav.append(master, org);
    for (const [key, worker] of memberSessions(member?.snapshot || info.snapshot)) {
      const alias = worker.member_name || worker.title || t('成员');
      const control = button(alias, () => openMember(member?.snapshot || info.snapshot, worker), 'team-segment');
      control.setAttribute('aria-pressed', String(Boolean(member && key === sessionKey(target.provider, target.sessionId))));
      control.append(statePill(worker.status));
      if (needsAttention(worker)) {
        const dot = node('span', '', 'team-attention-dot');
        dot.setAttribute('aria-label', t('待处理'));
        control.append(dot);
      }
      nav.append(control);
    }
    if (member) return;
    if (tab === 'org') {
      orgView.hidden = false;
      renderOrg(orgView, info, identity, switchTab);
    } else if (plan?.status === 'pending') {
      renderPlan(strip, info.snapshot, plan);
      if (selection) {
        const next = strip.querySelector('textarea');
        next?.focus({preventScroll: true});
        next?.setSelectionRange(...selection);
      }
    }
  }

  function clearState(keepMembership = false) {
    ++access;
    request?.abort();
    request = null;
    for (const write of writes) write.abort();
    writes.clear();
    pendingActions.clear();
    snapshots = [];
    teams = [];
    if (!keepMembership) {
      members.clear();
      memberRuns.clear();
      knownMembers.clear();
    }
    bindings.clear();
    approvals.clear();
    tabs.clear();
    expanded.clear();
    pulses.clear();
    startupBindings.clear();
    closeDialog();
    renderCollaboration();
  }

  function applySnapshots(list) {
    const previous = new Map(snapshots.map(snapshot => [snapshot.run.id, snapshot]));
    const now = performance.now();
    const nextPulses = new Map();
    snapshots = list.filter(snapshot => snapshot?.run?.id).map(snapshot => {
      const prior = previous.get(snapshot.run.id);
      if (prior && Number(prior.run.revision || 0) > Number(snapshot.run.revision || 0)) snapshot = prior;
      const deadlines = new Map();
      const previousDeadlines = pulses.get(snapshot.run.id);
      const priorRoles = prior?.live_org?.roles || [];
      const priorTasks = new Map(priorRoles.flatMap(role => role.tasks.map(task => [task.task_id, task.status])));
      function trackCompletion(key, status, before, waiting) {
        if (status !== 'completed') return;
        const deadline = executing(before) || waiting(before) ? now + returnDuration : previousDeadlines?.get(key);
        if (deadline > now) deadlines.set(key, deadline);
      }
      for (const role of snapshot.live_org?.roles || []) {
        const before = priorRoles.find(item => item.member_id === role.member_id);
        trackCompletion(roleLinkKey(role.member_id), role.status, before?.status, waitingForWork);
        for (const task of role.tasks) {
          trackCompletion(taskLinkKey(task.task_id), task.status, priorTasks.get(task.task_id),
            status => waitingForWork(status) || undispatched(status));
        }
      }
      if (deadlines.size) nextPulses.set(snapshot.run.id, deadlines);
      return snapshot;
    });
    pulses.clear();
    for (const [id, deadlines] of nextPulses) pulses.set(id, deadlines);
    for (const snapshot of snapshots.filter(teamIdOf)) {
      const cleared = new Set(snapshot.dispatches.filter(dispatch => dispatch.cleared).map(dispatch => dispatch.id));
      for (const id of cleared) knownMembers.delete(id);
      for (const worker of dispatches(snapshot)) {
        const previous = knownMembers.get(worker.id);
        knownMembers.set(worker.id, {
          session: sessionKey(worker.provider, worker.worker_session_id) || previous?.session,
          run: sessionKey(worker.provider, worker.worker_run_id) || previous?.run,
        });
      }
      for (const role of snapshot.live_org?.roles || []) {
        const session = sessionKey(role.provider, role.conversation_id);
        if (session && role.dispatch_id && !cleared.has(role.dispatch_id) && !knownMembers.get(role.dispatch_id)?.session) {
          knownMembers.set(role.dispatch_id, {...knownMembers.get(role.dispatch_id), session});
        }
      }
    }
    members = new Set([...knownMembers.values()].map(member => member.session).filter(Boolean));
    memberRuns = new Set([...knownMembers.values()].map(member => member.run).filter(Boolean));
  }

  const canRead = () => paired && !denied && !unsupported && !suspended && !document.hidden;
  async function refresh(force = false) {
    // The host activity poll calls this. There is no second polling timer.
    if (!canRead() || request || (!force && Date.now() < nextPoll)) return;
    const controller = new AbortController();
    request = controller;
    const generation = access, readBindings = bindingRevision;
    const options = {quiet: true, signal: controller.signal};
    try {
      const [list, presets] = await Promise.all([
        api('/orchestration/runs', undefined, options), api('/orchestration/teams', undefined, options),
      ]);
      if (!canRead() || generation !== access || request !== controller) return;
      if (!Array.isArray(list) || !Array.isArray(presets?.teams)) throw new Error('Unsupported team response');
      const before = JSON.stringify([snapshots, teams, [...bindings]]);
      applySnapshots(parseSnapshots(list));
      teams = records(presets.teams, 'id').map(parseTeam);
      if (readBindings === bindingRevision && Array.isArray(presets.bindings)) {
        bindings = new Map(presets.bindings.filter(binding => record(binding) && id(binding.provider) && id(binding.team_id)
          && id(binding.conversation_id || binding.session_id)).map(binding => {
          const sessionId = binding.conversation_id || binding.session_id;
          return [sessionKey(binding.provider, sessionId), {...binding, session_id: sessionId}];
        }));
      }
      failures = 0;
      nextPoll = 0;
      syncStartupBindings();
      if (before !== JSON.stringify([snapshots, teams, [...bindings]])) {
        renderCollaboration();
        changed();
      }
    } catch (problem) {
      if (generation !== access || request !== controller) return;
      if (problem.status === 403) privacyChanged(false);
      else if (problem.status === 404) {
        unsupported = true;
        accessLost();
        clearState();
        changed();
      } else {
        failures += 1;
        nextPoll = Date.now() + Math.min(60000, 2000 * 2 ** failures);
      }
    } finally {
      if (request === controller) request = null;
      controller.abort();
    }
  }

  function privacyChanged(allowed) {
    if (allowed === false && !denied) {
      denied = true;
      accessLost(members);
      clearState(true);
      changed();
    } else if (allowed === true && denied) {
      denied = false;
      nextPoll = 0;
      void refresh();
    }
  }

  function setPaired(value) {
    if (paired === Boolean(value)) return;
    paired = Boolean(value);
    denied = unsupported = false;
    nextPoll = failures = 0;
    clearState();
    if (paired) void refresh();
  }

  function suspend() {
    request?.abort();
    request = null;
  }
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) suspend();
    else void refresh();
  });
  window.addEventListener('pagehide', () => {
    suspended = true;
    suspend();
    disposeChart?.();
    disposeChart = null;
    lastRender = null;
  });
  window.addEventListener('pageshow', () => {
    suspended = false;
    lastRender = null;
    renderCollaboration();
    void refresh();
  });

  return {setPaired, refresh, renderCollaboration, privacyChanged, ownsSession, currentTeam, currentMember, memberAction,
    teamInfo, canTakeover, openTakeover, bindStarted};
}
