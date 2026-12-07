// Agent activity summary, overview popover & detail modal for Naro web client.
export function createAgentsModule({
  $,
  agentDialog,
  api,
  button,
  closeComposerSettings,
  disclosure,
  elapsedLabel,
  element,
  engines,
  folderName,
  markup,
  message,
  narrowLayout,
  renderList,
  setText,
  t,
  workStatuses,
  getView,
  getDeviceName,
}) {
  const agentActionLabels = {
    spawn: "已创建 {count} 个智能体", message: "已发送消息给 {count} 个智能体",
    resume: "已恢复 {count} 个智能体", wait: "等待 {count} 个智能体", close: "已关闭 {count} 个智能体",
  };
  const agentStatusLabels = {...workStatuses, running: "正在处理", started: "已启动"};
  const agentToggle = $("agent-toggle");
  const agentPopover = $("agent-popover");
  let agentSelection = null;
  let agentOverviewView = null;

  function agentActivities(work, agents, length) {
    const end = (work.steps?.length || 0) * 2;
    const byId = new Map(agents.map(agent => [agent.id, agent]));
    const mentioned = new Set();
    const activity = (work.agent_activity || []).flatMap(agentEvent => {
      const ids = [...new Set(agentEvent.agent_ids)];
      const targets = ids.map(id => byId.get(id));
      for (const id of ids) mentioned.add(id);
      return targets.length ? [{agentEvent, agents: targets, offset: agentEvent.text_offset ?? 0,
        order: (agentEvent.step_index ?? work.steps?.length ?? 0) * 2}] : [];
    });
    const missing = agents.filter(agent => !mentioned.has(agent.id));
    if (missing.length) activity.push({agentEvent: {}, agents: missing, offset: length, order: end});
    return activity;
  }

  function agentActivity({agentEvent, agents}, key, previous) {
    const label = t(agentActionLabels[agentEvent.action] || "{count} 个智能体活动", {count: agents.length});
    if (agents.length === 1) {
      const action = previous?.tagName === "BUTTON" ? previous : button("", "agent-activity-action", event => {
        openAgentDetail(event.currentTarget.agent, 0, event.currentTarget);
      });
      action.agent = agents[0];
      action.setAttribute("aria-haspopup", "dialog");
      action.replaceChildren(agentMark(), element("span", label, "agent-summary-label"), agentChevron());
      return action;
    }
    if (previous?.tagName !== "DETAILS") previous = null;
    const panel = previous || disclosure("turn-agents", key, "", false);
    const summary = panel.firstElementChild;
    if (!previous) {
      summary.append(agentMark(), element("span", "", "agent-summary-label"), agentChevron());
      panel.append(element("ul", "", "agent-list"));
      summary.addEventListener("click", () => { if (narrowLayout.matches && !panel.open) getView().followLatest = false; });
    }
    setText(summary.children[1], label);
    renderAgentRows(panel.lastElementChild, agents);
    return panel;
  }

  function agentMark() {
    return agentToggle.querySelector(".agent-mark").cloneNode(true);
  }

  function agentChevron() {
    const chevron = element("span", "", "chevron");
    chevron.setAttribute("aria-hidden", "true");
    return chevron;
  }

  function agentName(agent, index) {
    return agent.name || t("子代理 {count}", {count: index + 1});
  }

  function agentStatus(agent) {
    return t(agentStatusLabels[agent.status] || "状态待确认");
  }

  function agentStatusMark(agent) {
    const mark = element("span", "", "agent-state-mark");
    mark.dataset.status = agent.status || "unknown";
    mark.setAttribute("aria-hidden", "true");
    return mark;
  }

  function renderAgentRows(list, agents) {
    renderList(list, agents.map((agent, index) => [agent.id, [agent, index], previous => {
      const item = previous || element("li");
      if (!previous) {
        const action = button("", "agent-task", event => openAgentDetail(item.agent, item.agentIndex, event.currentTarget));
        action.setAttribute("aria-haspopup", "dialog");
        item.append(action);
      }
      item.agent = agent;
      item.agentIndex = index;
      const content = element("span", "", "agent-task-content");
      content.append(element("span", agentName(agent, index), "agent-task-name"),
        element("span", agentStatus(agent), "agent-task-status"));
      item.firstElementChild.replaceChildren(agentStatusMark(agent), content, agentChevron());
      return item;
    }]));
  }

  function currentAgents(catalog = agentCatalog()) {
    const replies = currentAgentReplies();
    if (getView().provider === "codex") {
      const ids = new Set(getView().historyAgents?.map(agent => agent.id));
      return agentsIn(getView().historyAgents ? replies : [...getView().messages, ...replies], catalog, ids);
    }
    if (getView().snapshot || getView().busy) return agentsIn(replies, catalog);
    const latest = getView().messages.findLastIndex(entry => entry.work?.agents?.length || entry.work?.agent_activity?.length);
    if (latest < 0) return [];
    const last = getView().messages[latest];
    return agentsIn(last.turn_id ? getView().messages.filter(entry => entry.turn_id === last.turn_id) : [last], catalog);
  }

  function currentAgentReplies() {
    if (getView().busy && getView().snapshot?.id !== getView().run) return [];
    return getView().snapshot?.replies || [];
  }

  function indexAgents(entries, catalog = new Map()) {
    for (const entry of entries) {
      mergeAgents(catalog, entry.work?.agents);
    }
    return catalog;
  }

  function mergeAgents(catalog, agents = []) {
    for (const agent of agents) catalog.set(agent.id, {...catalog.get(agent.id), ...agent});
  }

  const historyAgentCatalogs = new WeakMap();
  function agentCatalog(replies = currentAgentReplies()) {
    if (!historyAgentCatalogs.has(getView().messages)) historyAgentCatalogs.set(getView().messages, indexAgents(getView().messages));
    const catalog = new Map(historyAgentCatalogs.get(getView().messages));
    mergeAgents(catalog, getView().historyAgents ?? undefined);
    return indexAgents(replies, catalog);
  }

  function agentsIn(entries, catalog, ids = new Set()) {
    for (const {work} of entries) {
      for (const agent of work?.agents || []) ids.add(agent.id);
      for (const event of work?.agent_activity || []) for (const id of event.agent_ids) ids.add(id);
    }
    return [...ids].map(id => catalog.get(id) || {id});
  }

  function closeAgentOverview(restoreFocus = false) {
    if (agentPopover.hidden) return false;
    agentPopover.hidden = true;
    agentToggle.setAttribute("aria-expanded", "false");
    if (restoreFocus) agentToggle.focus({preventScroll: true});
    return true;
  }

  function renderAgentOverview(catalog) {
    if (agentOverviewView !== getView()) {
      agentOverviewView = getView();
      closeAgentOverview();
      if (agentDialog.open) agentDialog.close();
    }
    const agents = currentAgents(catalog);
    $("agent-overview").hidden = !agents.length;
    if (!agents.length) closeAgentOverview();
    else {
      setText($("agent-count"), t("{count} 个智能体", {count: agents.length}));
      if (!agentPopover.hidden) renderAgentRows($("agent-overview-list"), agents);
    }
    if (agentDialog.open && agentSelection?.target === getView()) {
      const state = agentSelection;
      const current = catalog.get(state.agent.id);
      const ended = liveAgent(state.agent) && current && !liveAgent(current);
      if (current) state.agent = current;
      renderAgentDetail(state);
      if (ended && state.loading) state.loadFinal = true;
      else if (ended || !state.requested) void loadAgentDetail(state);
    }
  }

  function liveAgent(agent) {
    return agent.status === "running" || agent.status === "started";
  }

  function agentDetailAgent({agent, detail}) {
    const reported = detail?.agent;
    const status = liveAgent(agent) && reported?.status && !liveAgent(reported)
      ? reported.status : agent.status || reported?.status;
    return {...agent, status, name: agent.name || reported?.name, description: agent.description || reported?.description};
  }

  function openAgentDetail(agent, index, trigger) {
    const fromOverview = agentPopover.contains(trigger);
    closeAgentOverview();
    closeComposerSettings();
    const state = {target: getView(), agent, index, trigger: fromOverview ? agentToggle : trigger, detail: null,
      loading: false, unavailable: false, requested: false, timer: null};
    agentSelection = state;
    $("agent-detail-body").scrollTop = 0;
    void loadAgentDetail(state);
    renderAgentDetail(state);
    agentDialog.showModal();
    $("agent-detail-title").focus({preventScroll: true});
  }

  async function loadAgentDetail(state) {
    const {target, agent} = state;
    if (!target.sessionId || state.loading || state.unavailable) return;
    const path = [target.sessionId, "agents", agent.id].map(encodeURIComponent).join("/");
    clearTimeout(state.timer);
    state.requested = state.loading = true;
    renderAgentDetail(state);
    try {
      const detail = await api(`/conversations/${path}`, undefined, {quiet: true});
      if (agentSelection !== state || getView() !== target || !agentDialog.open) return;
      if (Array.isArray(detail?.messages)) state.detail = detail;
      else state.unavailable = true;
    } catch (error) {
      if (error.status === 404 || error.status === 405 || error.status === 501) state.unavailable = true;
      state.failed = true;
    } finally {
      if (agentSelection === state && getView() === target && agentDialog.open) {
        state.loading = false;
        renderAgentDetail(state);
        if (state.loadFinal) {
          state.loadFinal = false;
          void loadAgentDetail(state);
        } else if (!state.unavailable && liveAgent(agentDetailAgent(state))) {
          state.timer = setTimeout(() => loadAgentDetail(state), 2500);
        }
      }
    }
  }

  function renderAgentDetail(state) {
    const {target, detail} = state;
    const agent = agentDetailAgent(state);
    setText($("agent-detail-title"), agentName(agent, state.index));
    const context = [folderName(target.snapshot?.cwd || target.data?.cwd || target.cwd), getDeviceName()].filter(Boolean).join(" · ");
    const contextLabel = $("agent-detail-context");
    setText(contextLabel, context || engines[target.provider].label);
    if (context) delete contextLabel.dataset.providerMark;
    else contextLabel.dataset.providerMark = target.provider;
    const elapsed = detail?.elapsed_seconds ?? (detail?.started_at && liveAgent(agent)
      ? Math.max(0, Math.floor(Date.now() / 1000 - detail.started_at)) : null);
    const progress = $("agent-detail-progress");
    setText(progress, [agentStatus(agent), Number.isFinite(elapsed) && elapsedLabel(Math.floor(elapsed), true)].filter(Boolean).join(" · "));
    progress.dataset.status = agent.status || "unknown";

    const entries = (detail?.messages || []).map((entry, index) => {
      const key = `agent:${agent.id}:${entry.id || index}`;
      return [key, entry, row => message(entry.role, entry.text || "", {...entry, key, running: liveAgent(agent)}, row)];
    });
    if (!entries.length && agent.description) entries.push(["assigned-task", agent.description, () => {
      const task = element("section", "", "agent-detail-task");
      task.append(element("h3", t("委派任务")), markup(agent.description));
      return task;
    }]);
    renderList($("agent-detail-messages"), entries);
    const readState = $("agent-detail-state");
    const readLabel = detail?.messages?.length ? "" : detail ? "暂无对话记录" :
      target.provider !== "codex" ? "该引擎未提供智能体对话" :
      state.loading ? "正在读取智能体对话…" : state.unavailable || state.failed ? "暂时无法读取智能体对话" :
      agent.description ? "" : "暂无对话记录";
    setText(readState, t(readLabel));
    readState.hidden = !readLabel;
  }

  agentToggle.addEventListener("click", () => {
    if (closeAgentOverview()) return;
    closeComposerSettings();
    agentToggle.setAttribute("aria-expanded", "true");
    agentPopover.hidden = false;
    renderAgentRows($("agent-overview-list"), currentAgents());
    agentPopover.querySelector("button")?.focus({preventScroll: true});
  });
  document.addEventListener("pointerdown", event => {
    if (!$("agent-overview").contains(event.target)) closeAgentOverview();
  });
  $("agent-detail-close").addEventListener("click", () => agentDialog.close());
  agentDialog.addEventListener("click", event => { if (event.target === agentDialog) agentDialog.close(); });
  agentDialog.addEventListener("close", () => {
    if (agentDialog.open || !agentSelection) return;
    const {timer, target, trigger} = agentSelection;
    clearTimeout(timer);
    agentSelection = null;
    if (getView() === target) trigger.focus({preventScroll: true});
  });


  function clearAgentSelection() {
    agentSelection = null;
  }

  return {
    agentActivity,
    agentActivities,
    agentCatalog,
    agentsIn,
    closeAgentOverview,
    renderAgentOverview,
    clearAgentSelection,
  };
}
