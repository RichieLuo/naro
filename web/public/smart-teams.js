// Naro Smart Teams — clean in-conversation multi-agent collaboration UI.
export function createConversationHelpers({api, engines, getConversation, openConversation, privacyDenied, changed, renderReply}) {
  const $ = id => document.getElementById(id);
  const node = (tag, text = "", className = "") => {
    const el = document.createElement(tag);
    el.textContent = text;
    if (className) el.className = className;
    return el;
  };
  const button = (text, action, className = "secondary") => {
    const el = node("button", text, className);
    el.type = "button";
    el.addEventListener("click", action);
    return el;
  };
  const list = value => Array.isArray(value) ? value : [];
  const statusLabels = {
    active: "协作中",
    parent_finished: "已完成",
    queued_until_parent_idle: "准备中",
    starting: "启动中",
    running: "工作中",
    collecting_evidence: "整理结果",
    waiting_approval: "等待审批",
    waiting_question: "等待回答",
    completed: "已完成",
    failed: "执行失败",
    stopping: "停止中",
    stopped: "已停止",
  };
  const statusText = value => statusLabels[value] || value || "";
  const badge = value => {
    const el = node("span", statusText(value), "helper-status");
    el.dataset.status = value || "unknown";
    return el;
  };
  const errorNode = () => {
    const el = node("p", "", "helper-error");
    el.hidden = true;
    el.setAttribute("role", "alert");
    return el;
  };
  const field = (label, control, full = false) => {
    const wrap = node("label", "", full ? "helper-field smart-team-grid-full" : "helper-field");
    wrap.append(node("span", label), control);
    return wrap;
  };

  let paired = false, epoch = 0, hostRevision = 0, memberSessionRevision = -1;
  let accessDenied = false, privacyLocked = false;
  let helperCapabilities = null, savedProfiles = [], profilesLoaded = false;
  let collaborations = new Map(), safeCollaborations = new Map();
  let grants = new WeakMap();
  let helperPolling = null, helperSetup = null, helperForm = null;
  let activitySignature = "", activityTarget = null, helperError = "";
  const withheldSessionIds = new Set();
  let memberSessionIds = new Set();
  const catalogs = new Map(), catalogRequests = new Map(), operations = new Map();

  const stripEl = $("smart-team-strip");
  const bar = $("smart-team-bar");
  const configureBtn = $("collaboration-configure");
  const manageBtn = $("collaboration-manage");
  const countEl = $("collaboration-count");
  const toggleBtn = $("collaboration-toggle");
  const chipsEl = $("collaboration-chips");
  const activity = $("collaboration-activity");

  const helperDialog = node("dialog", "", "app-dialog helper-dialog collaboration-dialog");
  helperDialog.id = "collaboration-dialog";
  helperDialog.setAttribute("aria-label", "智能团队");
  document.body.append(helperDialog);
  helperDialog.addEventListener("close", () => { helperForm = null; helperDialog.replaceChildren(); });

  configureBtn?.addEventListener("click", () => void openTeamDialog());
  manageBtn?.addEventListener("click", () => void openTeamDialog());
  toggleBtn?.addEventListener("click", () => void quickToggle());

  function denyAccess(error) {
    for (const id of memberSessions()) withheldSessionIds.add(id);
    accessDenied = true; epoch++;
    clearCollaborations(true);
    savedProfiles = []; profilesLoaded = false;
    catalogs.clear(); catalogRequests.clear(); operations.clear();
    helperError = error.message;
    privacyDenied(); renderCollaboration(); changed();
  }

  async function hostApi(path, body) {
    const generation = epoch;
    try {
      const result = await api(path, body);
      if (result?.redacted === true && paired && generation === epoch) {
        denyAccess(new Error("远程文件访问已关闭。"));
      }
      return result;
    } catch (error) {
      if (error.status === 403 && paired && generation === epoch) denyAccess(error);
      throw error;
    }
  }

  function memberSessions() {
    if (memberSessionRevision !== hostRevision) {
      memberSessionIds = new Set([...withheldSessionIds, ...[...collaborations.values()].flatMap(run =>
        list(run.helpers).flatMap(helper => [
          helper.session_id,
          ...list(helper.work?.agents).map(agent => agent.id),
          ...list(helper.attempts).flatMap(attempt => [attempt.session_id, ...list(attempt.work?.agents).map(agent => agent.id)]),
        ])
      ).filter(Boolean)]);
      memberSessionRevision = hostRevision;
    }
    return memberSessionIds;
  }

  function ownsSession(id) { return Boolean(id) && memberSessions().has(id); }

  async function catalog(provider, refresh = false) {
    if (!provider) return null;
    if (catalogRequests.has(provider)) return catalogRequests.get(provider);
    if (!refresh && catalogs.has(provider)) return catalogs.get(provider);
    const generation = epoch;
    const request = hostApi("/models/" + encodeURIComponent(provider) + "?settings=true" + (refresh ? "&refresh=true" : ""))
      .then(value => {
        if (!paired || generation !== epoch) return null;
        if (!Array.isArray(value?.models)) throw new Error("无法读取模型列表");
        catalogs.set(provider, value);
        return value;
      });
    catalogRequests.set(provider, request);
    try { return await request; } finally { if (catalogRequests.get(provider) === request) catalogRequests.delete(provider); }
  }

  async function loadTeamData(force = false) {
    if (!paired || accessDenied) return;
    if (!force && helperCapabilities && profilesLoaded) return;
    if (helperSetup && !force) return helperSetup;
    const generation = epoch;
    const request = Promise.all([
      hostApi("/collaboration-capabilities"),
      hostApi("/helper-profiles").catch(() => []),
    ]).then(([caps, profiles]) => {
      if (!paired || generation !== epoch) return;
      helperCapabilities = caps;
      if (Array.isArray(profiles)) {
        savedProfiles = profiles;
        profilesLoaded = true;
      }
    });
    helperSetup = request;
    try { await request; } finally { if (helperSetup === request) helperSetup = null; }
  }

  const ended = value => ["completed", "failed", "stopped"].includes(value);
  const revoked = run => run.authorization?.enabled === false || ["stopping", "stopped"].includes(run.status);

  function related(target = getConversation(), source = collaborations) {
    const runId = target.run || target.snapshot?.id || target.lastFinished;
    return [...source.values()]
      .filter(run => run.parent_provider === target.provider &&
        (target.sessionId ? run.parent_session_id === target.sessionId || run.parent_run_id === runId : Boolean(runId) && run.parent_run_id === runId))
      .sort((a, b) => Number(a.created_at || 0) - Number(b.created_at || 0));
  }

  function currentGrant(target) {
    const draft = grants.get(target);
    if (draft) return draft.authorization;
    const rows = related(target);
    const runId = target.run || target.snapshot?.id || target.lastFinished;
    const run = rows.findLast(item => item.parent_run_id === runId) || rows.at(-1);
    return run?.scope === "session" && !revoked(run) ? run.authorization : null;
  }

  function clearCollaborations(keepActions = false) {
    if (keepActions) {
      for (const run of collaborations.values()) {
        safeCollaborations.set(run.id, {
          id: run.id, parent_provider: run.parent_provider, parent_session_id: run.parent_session_id,
          parent_run_id: run.parent_run_id, status: run.status,
          helpers: list(run.helpers).map(h => ({id: h.id, status: h.status, approval: h.approval ? {id: h.approval.id} : null})),
        });
      }
    } else safeCollaborations.clear();
    collaborations.clear();
    grants = new WeakMap();
    helperCapabilities = null;
    helperPolling = helperSetup = helperForm = null;
    activitySignature = ""; activityTarget = null; helperError = "";
    helperDialog.close(); helperDialog.replaceChildren();
    if (activity) { activity.replaceChildren(); activity.hidden = true; }
  }

  function acceptCollaboration(run) {
    if (!run || typeof run.id !== "string" || !Array.isArray(run.helpers)) return;
    const before = collaborations.get(run.id);
    if (before?.revision != null && run.revision != null && Number(run.revision) < Number(before.revision)) return;
    if (JSON.stringify(before) === JSON.stringify(run)) return;
    collaborations.set(run.id, run);
    hostRevision++;
    const target = getConversation(), draft = grants.get(target);
    if (draft?.submittedRunId === run.parent_run_id) grants.delete(target);
  }

  async function refreshCollaborations() {
    if (!paired || privacyLocked || helperPolling) return helperPolling;
    const generation = epoch;
    const request = (async () => {
      try {
        const [runs, profiles] = await Promise.all([
          hostApi("/collaborations"),
          profilesLoaded ? Promise.resolve(null) : hostApi("/helper-profiles").catch(() => null),
        ]);
        if (!paired || generation !== epoch) return;
        if (Array.isArray(runs)) for (const run of runs) acceptCollaboration(run);
        if (Array.isArray(profiles)) { savedProfiles = profiles; profilesLoaded = true; }
        accessDenied = false; safeCollaborations.clear(); helperError = "";
      } catch (error) {
        if (!paired || generation !== epoch) return;
        helperError = error.message;
      } finally {
        if (paired && generation === epoch) { renderCollaboration(); changed(); }
      }
    })();
    helperPolling = request;
    try { await request; } finally { if (helperPolling === request) helperPolling = null; }
  }

  async function quickToggle() {
    if (!paired || accessDenied) return;
    const target = getConversation();
    const grant = currentGrant(target);
    if (grant && grant.enabled !== false) {
      await disableHelpers(target);
      return;
    }
    await loadTeamData();
    if (savedProfiles.length > 0) {
      grants.set(target, {
        authorization: {
          enabled: true,
          scope: "session",
          profiles: savedProfiles.map(p => ({...p})),
          max_helpers: 6,
          max_attempts: 24,
          timeout_seconds: 1200,
        },
      });
      renderCollaboration();
    } else {
      await openTeamDialog();
    }
  }

  function defaultProviderForNewMember(existingProviders, currentProvider) {
    const order = ["claude", "codex", "antigravity"].filter(id => engines[id]);
    const unused = order.find(id => id !== currentProvider && !existingProviders.includes(id));
    return unused || order.find(id => id !== currentProvider) || order[0] || "claude";
  }

  function memberEditor(member, onRemove, onChange) {
    const card = node("div", "", "smart-team-member-card");
    const editorEpoch = epoch;
    const state = {
      id: member.id || crypto.randomUUID(),
      name: member.name || "",
      provider: member.provider || "claude",
      model: member.model || null,
      reasoning_effort: member.reasoning_effort || null,
      fast_mode: member.fast_mode ?? null,
      permission_mode: member.permission_mode || null,
      read_only: Boolean(member.read_only),
      purpose: member.purpose || "",
    };

    const dot = node("span", "", "smart-team-engine-dot");
    const titleText = node("span", state.name || engines[state.provider]?.label || state.provider);
    const badgeWrap = node("span", "", "smart-team-member-badge");
    badgeWrap.append(dot, titleText);
    const head = node("div", "", "smart-team-member-head");
    head.append(badgeWrap);
    if (onRemove) head.append(button("移除", () => onRemove(), "secondary helper-remove"));

    const providerSel = node("select");
    for (const [id, info] of Object.entries(engines)) {
      providerSel.append(new Option(info.label, id));
    }
    providerSel.value = state.provider;

    const modelSel = node("select");
    modelSel.append(new Option("CLI 默认", ""));

    const nameInput = node("input");
    nameInput.type = "text";
    nameInput.placeholder = "例如：代码审查 / 后端开发";
    nameInput.value = state.name;

    const purposeInput = node("input");
    purposeInput.type = "text";
    purposeInput.placeholder = "例如：负责独立审查改动与边界排查";
    purposeInput.value = state.purpose;

    const permSel = node("select");
    permSel.append(new Option("跟随 CLI 默认", ""));

    const readOnlyCheck = node("input");
    readOnlyCheck.type = "checkbox";
    readOnlyCheck.checked = state.read_only;
    const readOnlyLabel = node("label");
    readOnlyLabel.append(readOnlyCheck, node("span", "仅分析 / 审查（只读模式，仍可读项目文件）"));
    const readOnlyRow = node("div", "", "smart-team-toggle-row smart-team-grid-full");
    readOnlyRow.append(readOnlyLabel);

    const effortSel = node("select");
    effortSel.append(new Option("CLI 默认", ""));
    const fastSel = node("select");
    fastSel.append(new Option("CLI 默认", ""), new Option("开启", "true"), new Option("关闭", "false"));

    const advanced = node("details", "", "smart-team-advanced");
    advanced.append(node("summary", "更多参数（思考强度、快速模式）"));
    const advGrid = node("div", "", "smart-team-grid");
    advGrid.append(field("思考强度", effortSel), field("快速模式", fastSel));
    advanced.append(advGrid);

    const grid = node("div", "", "smart-team-grid");
    grid.append(
      field("引擎", providerSel),
      field("模型", modelSel),
      field("成员名称", nameInput),
      field("权限模式", permSel),
      field("擅长 / 职责（可选）", purposeInput, true),
      readOnlyRow,
    );

    card.append(head, grid, advanced);

    let reqSeq = 0;
    function syncHeader() {
      dot.dataset.provider = state.provider;
      titleText.textContent = state.name.trim() || engines[state.provider]?.label || state.provider;
    }

    function syncModelDependent(cat) {
      const models = list(cat?.models);
      const selected = models.find(m => m.id === state.model)
        || models.find(m => m.id === cat?.default_model);
      effortSel.replaceChildren(new Option("CLI 默认", ""));
      for (const item of list(selected?.reasoning_efforts)) {
        effortSel.append(new Option(item.label || item.id, item.id));
      }
      effortSel.value = state.reasoning_effort || "";
      effortSel.disabled = !list(selected?.reasoning_efforts).length;

      fastSel.disabled = selected?.fast_mode !== true;
      fastSel.value = state.fast_mode === null ? "" : String(state.fast_mode);

      permSel.replaceChildren(new Option("跟随 CLI 默认", ""));
      for (const mode of list(cat?.permission_modes)) {
        permSel.append(new Option(mode.label || mode.id, mode.id));
      }
      permSel.value = state.permission_mode || "";
      permSel.disabled = state.read_only;
    }

    async function loadProviderCatalog(force = false) {
      const p = state.provider;
      const seq = ++reqSeq;
      modelSel.disabled = true;
      try {
        const cat = await catalog(p, force);
        if (seq !== reqSeq || editorEpoch !== epoch || !paired) return;
        modelSel.replaceChildren(new Option("CLI 默认", ""));
        for (const m of list(cat?.models)) {
          modelSel.append(new Option(m.label || m.id, m.id));
        }
        if (state.model && !list(cat?.models).some(m => m.id === state.model)) {
          modelSel.append(new Option(state.model, state.model));
        }
        modelSel.value = state.model || "";
        syncModelDependent(cat);
      } catch {
        // Keep CLI default usable even if catalog fetch fails
      } finally {
        if (seq === reqSeq && editorEpoch === epoch) modelSel.disabled = false;
      }
    }

    providerSel.addEventListener("change", () => {
      state.provider = providerSel.value;
      state.model = null;
      state.reasoning_effort = null;
      state.fast_mode = null;
      state.permission_mode = null;
      syncHeader();
      void loadProviderCatalog();
      onChange();
    });
    modelSel.addEventListener("change", () => {
      state.model = modelSel.value || null;
      state.reasoning_effort = null;
      state.fast_mode = null;
      syncModelDependent(catalogs.get(state.provider));
      onChange();
    });
    nameInput.addEventListener("input", () => { state.name = nameInput.value; syncHeader(); onChange(); });
    purposeInput.addEventListener("input", () => { state.purpose = purposeInput.value; onChange(); });
    permSel.addEventListener("change", () => { state.permission_mode = permSel.value || null; onChange(); });
    readOnlyCheck.addEventListener("change", () => {
      state.read_only = readOnlyCheck.checked;
      if (state.read_only) state.permission_mode = null;
      permSel.value = state.permission_mode || "";
      permSel.disabled = state.read_only;
      onChange();
    });
    effortSel.addEventListener("change", () => { state.reasoning_effort = effortSel.value || null; onChange(); });
    fastSel.addEventListener("change", () => {
      state.fast_mode = fastSel.value === "" ? null : fastSel.value === "true";
      onChange();
    });

    syncHeader();
    void loadProviderCatalog();
    return {
      card,
      value: () => ({
        id: state.id,
        name: state.name.trim() || engines[state.provider]?.label || state.provider,
        provider: state.provider,
        model: state.model || null,
        reasoning_effort: state.reasoning_effort || null,
        fast_mode: state.fast_mode,
        permission_mode: state.read_only ? null : (state.permission_mode || null),
        read_only: state.read_only,
        purpose: state.purpose.trim(),
      }),
    };
  }

  async function openTeamDialog() {
    if (!paired || accessDenied) return;
    const target = getConversation(), generation = epoch;
    const form = node("form", "", "helper-action-form");
    helperForm = form; form.conversationTarget = target;
    const error = errorNode();

    const head = node("div", "", "smart-team-dialog-head");
    const headCopy = node("div");
    headCopy.append(node("h2", "智能团队"), node("p", "当前 AI 担任主控，按需并行或串行调用团队成员完成编码、调研与审查。", "smart-team-subtitle"));
    head.append(headCopy);

    form.append(head, node("p", "正在加载团队配置…", "helper-hint"), error);
    helperDialog.replaceChildren(form);
    helperDialog.showModal();

    try {
      await loadTeamData(true);
      if (!paired || generation !== epoch || helperForm !== form || target !== getConversation()) return;

      const existing = currentGrant(target);
      const initialProfiles = list(existing?.profiles).length
        ? existing.profiles
        : savedProfiles.length
          ? savedProfiles
          : [{
              id: crypto.randomUUID(),
              name: "",
              provider: defaultProviderForNewMember([], target.provider),
              model: null,
              reasoning_effort: null,
              fast_mode: null,
              permission_mode: null,
              read_only: false,
              purpose: "",
            }];

      const originalSavedIds = new Set(savedProfiles.map(p => p.id));
      let scopeValue = existing?.scope || "session";
      const editorsArea = node("div", "", "helper-editors");
      let editors = [];

      function addMember(profile) {
        let ed;
        const remove = () => {
          if (editors.length <= 1) return;
          editors = editors.filter(item => item !== ed);
          ed.card.remove();
          refreshControls();
        };
        ed = memberEditor(profile, remove, refreshControls);
        editors.push(ed);
        editorsArea.append(ed.card);
        refreshControls();
      }

      const addBtn = button("+ 添加团队成员", () => {
        const used = editors.map(e => e.value().provider);
        addMember({
          id: crypto.randomUUID(),
          name: "",
          provider: defaultProviderForNewMember(used, target.provider),
          model: null,
          reasoning_effort: null,
          fast_mode: null,
          permission_mode: null,
          read_only: false,
          purpose: "",
        });
      });

      function refreshControls() {
        const max = helperCapabilities?.limits?.max_profiles || 12;
        addBtn.disabled = editors.length >= max;
      }

      const scopeWrap = node("div", "", "smart-team-scope");
      const btnSession = button("当前会话", () => { scopeValue = "session"; syncScope(); }, "");
      const btnTurn = button("仅本轮", () => { scopeValue = "turn"; syncScope(); }, "");
      function syncScope() {
        btnSession.setAttribute("aria-pressed", String(scopeValue === "session"));
        btnTurn.setAttribute("aria-pressed", String(scopeValue === "turn"));
      }
      syncScope();
      scopeWrap.append(btnSession, btnTurn);

      const footerActions = node("div", "", "smart-team-footer-actions");
      if (existing && existing.enabled !== false) {
        footerActions.append(button("关闭协作", () => {
          helperDialog.close();
          void disableHelpers(target);
        }, "secondary helper-remove"));
      }
      footerActions.append(button("取消", () => helperDialog.close()));
      const submitBtn = node("button", "保存并启用", "primary");
      submitBtn.type = "submit";
      submitBtn.id = "collaboration-confirm";
      footerActions.append(submitBtn);

      const footer = node("div", "", "smart-team-footer");
      footer.append(scopeWrap, footerActions);

      form.replaceChildren(head, editorsArea, addBtn, error, footer);
      for (const p of initialProfiles) addMember(p);

      form.addEventListener("submit", async event => {
        event.preventDefault();
        if (target !== getConversation() || generation !== epoch || !paired || accessDenied) return;
        const profiles = editors.map(e => e.value());
        if (!profiles.length) {
          error.textContent = "请至少保留一位团队成员。";
          error.hidden = false;
          return;
        }
        submitBtn.disabled = true;
        error.hidden = true;
        try {
          // Persist roster to host so it stays ready across sessions and restarts.
          const persisted = [];
          for (const profile of profiles) {
            const saved = await hostApi("/helper-profiles", {operation_id: crypto.randomUUID(), profile});
            persisted.push(saved);
          }
          const keptIds = new Set(persisted.map(p => p.id));
          for (const oldId of originalSavedIds) {
            if (!keptIds.has(oldId)) {
              await hostApi("/helper-profiles/" + encodeURIComponent(oldId) + "/delete", {}).catch(() => {});
            }
          }
          savedProfiles = persisted;
          profilesLoaded = true;
          grants.set(target, {
            authorization: {
              enabled: true,
              scope: scopeValue,
              profiles: persisted,
              max_helpers: 6,
              max_attempts: 24,
              timeout_seconds: 1200,
            },
          });
          helperDialog.close();
          renderCollaboration();
        } catch (err) {
          error.textContent = err.message || "保存失败";
          error.hidden = false;
        } finally {
          submitBtn.disabled = false;
        }
      });
    } catch (problem) {
      if (generation === epoch && helperForm === form) {
        error.textContent = problem.message;
        error.hidden = false;
      }
    }
  }

  function collaborationRequest(target) {
    if (accessDenied) return {enabled: false, scope: "session", profiles: []};
    return grants.get(target)?.authorization;
  }

  function authorizationSent(target, runId) {
    const draft = grants.get(target);
    if (!draft) return;
    if (draft.authorization.scope === "turn" || draft.authorization.enabled === false) grants.delete(target);
    else draft.submittedRunId = runId;
    void refreshCollaborations();
  }

  async function disableHelpers(target) {
    grants.set(target, {authorization: {enabled: false, scope: "session", profiles: []}});
    renderCollaboration();
    for (const run of related(target, accessDenied ? safeCollaborations : collaborations)) {
      if (run.status === "stopped") continue;
      const controls = activity?.querySelector('[data-collaboration-id="' + CSS.escape(run.id) + '"]') || activity || document.body;
      const err = errorNode();
      await collaborationAction(run.id, {action: "stop"}, controls, err);
    }
    renderCollaboration();
  }

  async function collaborationAction(id, payload, controls, error) {
    if (!paired) return;
    const key = JSON.stringify([id, payload]);
    const operation = operations.get(key) || {id: crypto.randomUUID(), pending: false};
    if (operation.pending) return;
    operations.set(key, operation);
    operation.pending = true;
    const generation = epoch;
    const disabled = [...controls.querySelectorAll("input, textarea, select, button")].map(el => [el, el.disabled]);
    for (const [el] of disabled) el.disabled = true;
    error.hidden = true;
    try {
      const result = await hostApi("/collaborations/" + encodeURIComponent(id) + "/actions", {...payload, operation_id: operation.id});
      if (!paired || generation !== epoch) return;
      if (!accessDenied && result?.id === id) acceptCollaboration(result);
      operations.delete(key);
      renderCollaboration();
      changed();
    } catch (problem) {
      if (paired && generation === epoch) {
        error.textContent = problem.message;
        error.hidden = false;
      }
    } finally {
      operation.pending = false;
      for (const [el, was] of disabled) el.disabled = was;
    }
  }

  function renderPending(run, helper, kind) {
    const request = helper[kind];
    const card = node("form", "", "helper-pending-card collaboration-pending");
    card.dataset.pendingId = [run.id, helper.id, kind, request.id].join(":");
    card.dataset.requestSignature = JSON.stringify(request);
    card.append(node("h4", kind === "approval" ? (request.title || "需要审批") : "成员提问"));
    if (request.details) card.append(node("pre", String(request.details)));
    const err = errorNode();
    const act = payload => collaborationAction(run.id, {helper_id: helper.id, ...payload}, card, err);
    if (kind === "approval") {
      const actions = node("div", "", "helper-pending-actions");
      const opts = list(request.options);
      if (opts.length) {
        for (const opt of opts) {
          const isDeny = opt.kind === "reject_once" || opt.kind === "reject_always";
          actions.append(button(opt.label || opt.id, () => void act({action: "approve", approval_id: request.id, option_id: opt.id}), isDeny ? "secondary" : "primary"));
        }
      } else {
        actions.append(
          button("允许", () => void act({action: "approve", approval_id: request.id, allow: true}), "primary"),
          button("拒绝", () => void act({action: "approve", approval_id: request.id, allow: false})),
        );
      }
      card.append(actions);
      card.addEventListener("submit", e => e.preventDefault());
    } else {
      const fields = list(request.questions).map((q, idx) => {
        const group = node("fieldset", "", "helper-question");
        group.append(node("legend", q.text || q.header || q.id));
        const choices = list(q.options).map(opt => {
          const input = node("input");
          input.type = q.multiple ? "checkbox" : "radio";
          input.name = "hq-" + helper.id + "-" + idx;
          input.value = opt.label;
          const lbl = node("label", "", "helper-checkbox");
          lbl.append(input, node("span", [opt.label, opt.description].filter(Boolean).join(" · ")));
          group.append(lbl);
          return input;
        });
        let customInput = null;
        if (q.allow_custom) {
          customInput = node("input");
          customInput.type = q.secret ? "password" : "text";
          customInput.placeholder = "自定义回答…";
          group.append(field("其他", customInput));
        }
        card.append(group);
        return {
          id: q.id,
          answer() {
            const vals = choices.filter(c => c.checked).map(c => c.value);
            if (customInput?.value.trim()) vals.push(customInput.value.trim());
            return [...new Set(vals)];
          },
        };
      });
      const submit = node("button", "提交回答", "primary");
      submit.type = "submit";
      card.append(submit);
      card.addEventListener("submit", e => {
        e.preventDefault();
        const answers = Object.fromEntries(fields.map(f => [f.id, f.answer()]));
        if (Object.values(answers).some(v => !v.length)) {
          err.textContent = "请完成所有问题后再提交。";
          err.hidden = false;
          return;
        }
        void act({action: "answer", question_id: request.id, answers});
      });
    }
    card.append(err);
    return card;
  }

  function renderChanges(changes) {
    if (!changes.length) return null;
    const wrap = node("div", "", "smart-team-changes");
    for (const diff of changes) {
      const det = node("details", "", "smart-team-diff-item");
      const sum = node("summary");
      const tag = node("span", diff.kind === "added" ? "新增" : diff.kind === "deleted" ? "删除" : "修改", "smart-team-diff-tag");
      tag.dataset.kind = diff.kind;
      sum.append(tag, node("span", diff.path));
      det.append(sum);
      if (diff.before || diff.after) {
        const body = node("div", "", "smart-team-diff-body");
        if (diff.before) body.append(node("span", "修改前", "helper-hint"), node("pre", diff.before));
        if (diff.after) body.append(node("span", "修改后", "helper-hint"), node("pre", diff.after));
        det.append(body);
      }
      wrap.append(det);
    }
    return wrap;
  }

  function renderHelperCard(run, helper) {
    const card = node("article", "", "collaboration-helper");
    card.dataset.helperId = helper.id;

    const head = node("div", "", "collaboration-helper-head");
    const dot = node("span", "", "smart-team-engine-dot");
    dot.dataset.provider = helper.profile?.provider || "";
    const memberName = helper.profile?.name || engines[helper.profile?.provider]?.label || "团队成员";
    const modelLabel = helper.reported_model || helper.profile?.model || engines[helper.profile?.provider]?.short || helper.profile?.provider || "";
    head.append(dot, node("span", memberName, "collaboration-helper-name"));
    if (modelLabel) head.append(node("span", modelLabel, "collaboration-helper-model"));
    head.append(badge(helper.status));
    card.append(head);

    if (helper.goal) card.append(node("p", helper.goal, "collaboration-helper-goal"));
    if (helper.error) card.append(node("p", String(helper.error), "helper-error"));

    if (!revoked(run)) {
      if (helper.approval) card.append(renderPending(run, helper, "approval"));
      if (helper.question) card.append(renderPending(run, helper, "question"));
    }

    if (helper.output || helper.work?.steps?.length || helper.work?.agents?.length) {
      const replyWrap = node("div", "", "collaboration-helper-reply");
      replyWrap.append(renderReply({...helper, id: "helper:" + helper.id}));
      card.append(replyWrap);
    }

    const lastChanges = list(helper.attempts).at(-1)?.changes || [];
    const changesEl = renderChanges(lastChanges);
    if (changesEl) card.append(changesEl);

    const foot = node("div", "", "collaboration-helper-foot");
    const err = errorNode();
    if (!ended(helper.status) && helper.status !== "stopping") {
      foot.append(button("停止", () => void collaborationAction(run.id, {action: "stop_helper", helper_id: helper.id}, card, err), "secondary helper-remove"));
    }
    if (helper.session_id) {
      foot.append(button("查看完整会话", () => openConversation({
        provider: helper.profile.provider,
        id: helper.session_id,
        title: memberName,
        cwd: run.cwd,
      })));
    }
    if (foot.childElementCount) card.append(foot);
    card.append(err);
    return card;
  }

  function renderCollaboration() {
    const target = getConversation();
    const grant = currentGrant(target);
    const enabled = Boolean(grant && grant.enabled !== false);
    const activeProfiles = enabled ? list(grant?.profiles) : savedProfiles;

    if (stripEl) stripEl.hidden = !enabled;
    if (bar) bar.dataset.enabled = String(enabled);
    if (configureBtn) {
      configureBtn.disabled = !paired || accessDenied;
      configureBtn.setAttribute("aria-pressed", String(enabled));
      configureBtn.title = accessDenied
        ? "智能团队（远程访问已关闭）"
        : enabled
          ? "智能团队已开启 · 点击管理"
          : "智能团队";
    }
    if (manageBtn) manageBtn.disabled = !paired || accessDenied;
    if (toggleBtn) toggleBtn.disabled = !paired || accessDenied;
    if (countEl) {
      countEl.hidden = !enabled;
      countEl.textContent = enabled ? String(Math.max(activeProfiles.length, 1)) : "";
    }

    if (chipsEl) {
      chipsEl.replaceChildren();
      for (const p of activeProfiles.slice(0, 4)) {
        chipsEl.append(node("span", p.name || engines[p.provider]?.short || p.provider, "smart-team-chip"));
      }
      if (activeProfiles.length > 4) {
        chipsEl.append(node("span", "+" + (activeProfiles.length - 4), "smart-team-chip"));
      }
    }

    if (helperDialog.open && helperForm?.conversationTarget !== target) helperDialog.close();

    const rows = related(target, accessDenied ? safeCollaborations : collaborations);
    const visibleRuns = rows.filter(run => list(run.helpers).length > 0 || run.error);
    const signature = JSON.stringify([accessDenied, visibleRuns, helperError]);
    if (signature === activitySignature && activityTarget === target) return;
    activitySignature = signature;
    activityTarget = target;

    if (!activity) return;
    if (!visibleRuns.length && !helperError) {
      activity.replaceChildren();
      activity.hidden = true;
      return;
    }

    const fragment = document.createDocumentFragment();
    if (helperError) fragment.append(node("p", helperError, "helper-error"));

    for (const run of visibleRuns) {
      const wrap = node("div", "", "collaboration-run-group");
      wrap.dataset.collaborationId = run.id;
      const activeCount = list(run.helpers).filter(h => !ended(h.status)).length;
      const header = node("div", "", "smart-team-activity-header");
      header.append(node("span", activeCount > 0 ? `智能团队 · ${activeCount} 项进行中` : `智能团队 · ${list(run.helpers).length} 项记录`, "smart-team-activity-title"));
      const runErr = errorNode();
      if (activeCount > 0 && run.status !== "stopped") {
        header.append(button("全部停止", () => void collaborationAction(run.id, {action: "stop"}, wrap, runErr), "secondary helper-remove"));
      }
      wrap.append(header);
      if (run.error) wrap.append(node("p", String(run.error), "helper-error"));
      for (const helper of list(run.helpers)) wrap.append(renderHelperCard(run, helper));
      wrap.append(runErr);
      fragment.append(wrap);
    }

    const oldPending = new Map([...activity.querySelectorAll(".collaboration-pending")].map(el => [el.dataset.pendingId, el]));
    for (const form of fragment.querySelectorAll(".collaboration-pending")) {
      const old = oldPending.get(form.dataset.pendingId);
      if (old?.dataset.requestSignature === form.dataset.requestSignature) form.replaceWith(old);
    }

    activity.replaceChildren(fragment);
    activity.hidden = false;
  }

  return {
    ownsSession,
    collaborationRequest,
    authorizationSent,
    disableHelpers,
    renderCollaboration,
    refresh: refreshCollaborations,
    privacyChanged(allowed) {
      privacyLocked = allowed === false;
      if (privacyLocked && !accessDenied) denyAccess(new Error("远程文件访问已关闭。"));
      if (allowed === true && paired) void refreshCollaborations();
    },
    setPaired(value) {
      paired = value; epoch++;
      if (!value) {
        clearCollaborations();
        savedProfiles = []; profilesLoaded = false;
        hostRevision++; accessDenied = privacyLocked = false;
        withheldSessionIds.clear();
        catalogs.clear(); catalogRequests.clear(); operations.clear();
      } else {
        void loadTeamData();
      }
      renderCollaboration();
    },
  };
}
