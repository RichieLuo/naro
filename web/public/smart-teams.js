// Naro Orchestration — Orca-grade floating Worker Dock, Approval Stack, and zero-config settings UI.
export function createConversationHelpers({api, getConversation, openConversation, privacyDenied, changed}) {
  const $ = id => document.getElementById(id);
  const el = (tag, text = "", className = "") => {
    const node = document.createElement(tag);
    if (text) node.textContent = text;
    if (className) node.className = className;
    return node;
  };
  const btn = (text, onClick, className = "secondary") => {
    const node = el("button", text, className);
    node.type = "button";
    node.addEventListener("click", onClick);
    return node;
  };

  const STATUS_LABELS = {
    starting: "启动中",
    running: "工作中",
    waiting_approval: "等待审批",
    waiting_answer: "等待协调者回复",
    waiting_user: "等待回答",
    completed: "已完成",
    failed: "执行失败",
    circuit_broken: "多次失败已熔断",
    stopped: "已停止",
  };
  const ENGINE_LABELS = {claude: "Claude Code", codex: "Codex", antigravity: "Antigravity", grok: "Grok Build", deepseek: "DeepSeek Harness", muse: "Muse Code"};
  const EXAMPLE_PROMPTS = [
    {
      title: "并行分工协作",
      desc: "拆分为多个独立子任务并行执行，完成后自动汇总结果",
      prompt: "请使用 Naro 智能编排，将这个需求拆分为多个独立的子任务并行派发给 Worker 执行，并汇总最终结果与改动文件：",
    },
    {
      title: "跨引擎独立审查",
      desc: "派发另一个引擎（如 Codex / Claude）独立审查当前改动并回报",
      prompt: "请使用 Naro 智能编排，派发一个独立 Worker 审查当前项目的代码改动、潜在 Bug 和边界条件，完成后向我汇报：",
    },
    {
      title: "独立 Worktree 分支实现",
      desc: "为每个并行改代码的任务创建独立 Git Worktree，互不覆盖",
      prompt: "请使用 Naro 智能编排，为以下子模块分别创建独立 Git Worktree 分支并行开发，完成后逐项汇报 Diff 供我合并：",
    },
  ];

  const isLive = d => ["starting", "running", "waiting_approval", "waiting_answer", "waiting_user"].includes(d.status);
  const needsAttention = d => ["waiting_approval", "waiting_user", "failed", "circuit_broken"].includes(d.status) || Boolean(d.approval) || Boolean(d.question);
  const ageText = ts => {
    if (!ts) return "";
    const diff = Math.max(0, Math.floor(Date.now() / 1000) - Number(ts));
    if (diff < 60) return diff + "s";
    if (diff < 3600) return Math.floor(diff / 60) + "m";
    return Math.floor(diff / 3600) + "h";
  };

  let paired = false;
  let epoch = 0;
  let accessDenied = false;
  let runs = [];
  let settings = {enabled: true, max_concurrent_workers: 4, max_nesting_depth: 2};
  let engines = [];
  let dockExpanded = false;
  let expandedReports = new Set();
  let pollTimer = null;
  let lastError = "";
  let sessionOverride = null;
  let lastRenderSig = "";

  const stripEl = $("smart-team-strip");
  const configureBtn = $("collaboration-configure");
  const activityEl = $("collaboration-activity");

  const dialog = el("dialog", "", "app-dialog orch-dialog");
  dialog.id = "collaboration-dialog";
  dialog.setAttribute("aria-label", "智能编排");
  document.body.append(dialog);
  dialog.addEventListener("close", () => dialog.replaceChildren());

  const diffDialog = el("dialog", "", "app-dialog orch-diff-dialog");
  diffDialog.id = "orch-diff-dialog";
  diffDialog.setAttribute("aria-label", "Worktree Diff");
  document.body.append(diffDialog);
  diffDialog.addEventListener("close", () => diffDialog.replaceChildren());

  configureBtn?.addEventListener("click", () => openSettingsDialog());

  async function hostApi(path, body) {
    const gen = epoch;
    try {
      return await api(path, body);
    } catch (err) {
      if (err?.status === 403 && paired && gen === epoch) {
        accessDenied = true;
        runs = [];
        lastError = err.message || "远程访问已关闭";
        privacyDenied();
        renderCollaboration();
        changed();
      }
      throw err;
    }
  }

  function workerSessionIds() {
    const set = new Set();
    for (const snap of runs) {
      for (const d of snap.dispatches || []) {
        if (d.worker_session_id) set.add(d.worker_session_id);
      }
    }
    return set;
  }

  function ownsSession(id) {
    return Boolean(id) && workerSessionIds().has(id);
  }

  function matchingRuns(target = getConversation()) {
    if (!target) return [];
    const runId = target.run || target.snapshot?.id || target.lastFinished;
    return runs.filter(snap =>
      snap.run?.coordinator_provider === target.provider &&
      ((target.sessionId && snap.run.coordinator_session_id === target.sessionId) ||
       (runId && snap.run.coordinator_run_id === runId))
    );
  }

  function matchingWorker(target = getConversation()) {
    if (!target) return null;
    const runId = target.run || target.snapshot?.id || target.lastFinished;
    for (const snap of runs) {
      for (const d of snap.dispatches || []) {
        if ((target.sessionId && d.provider === target.provider && d.worker_session_id === target.sessionId) ||
            (runId && d.worker_run_id === runId)) {
          return {snap, dispatch: d};
        }
      }
    }
    return null;
  }

  async function doAction(body) {
    try {
      const res = await hostApi("/orchestration/actions", body);
      lastError = "";
      if (body.action === "update_settings" && res && typeof res.enabled === "boolean") {
        settings = res;
      }
      await refresh();
      return res;
    } catch (err) {
      lastError = err.message || "操作失败";
      renderCollaboration();
      throw err;
    }
  }

  function openWorkerSession(snap, d) {
    if (!d.worker_session_id) return;
    openConversation({
      provider: d.provider,
      id: d.worker_session_id,
      title: d.title || "Worker",
      cwd: d.worktree_path || snap.run.cwd,
      model: d.reported_model || d.model || null,
    });
  }

  function openCoordinatorSession(snap) {
    if (!snap.run.coordinator_session_id) return;
    openConversation({
      provider: snap.run.coordinator_provider,
      id: snap.run.coordinator_session_id,
      title: snap.run.objective || "主协调会话",
      cwd: snap.run.cwd,
      model: snap.run.coordinator_model || null,
    });
  }

  async function showWorktreeDiff(d) {
    try {
      const diff = await hostApi("/orchestration/actions", {action: "worktree_diff", dispatch_id: d.id});
      diffDialog.replaceChildren();
      const head = el("div", "", "orch-dialog-head");
      const title = el("strong", `Worktree Diff · ${d.title} (+${diff.added || 0} / -${diff.removed || 0})`);
      const actions = el("div", "", "orch-inline-actions");
      actions.append(
        btn("合并到主分支", async () => {
          await doAction({action: "merge_worktree", dispatch_id: d.id});
          diffDialog.close();
        }, "primary"),
        btn("关闭", () => diffDialog.close(), "secondary")
      );
      head.append(title, actions);
      const body = el("div", "", "orch-diff-body");
      if (Array.isArray(diff.files) && diff.files.length) {
        body.append(el("p", "文件：" + diff.files.join("、"), "orch-muted"));
      }
      body.append(el("pre", diff.diff || "当前 Worktree 无文本差异。", "orch-diff-pre"));
      diffDialog.append(head, body);
      if (!diffDialog.open) diffDialog.showModal();
    } catch (err) {
      lastError = err.message || "读取 Diff 失败";
      renderCollaboration();
    }
  }

  function openSettingsDialog() {
    if (!paired || accessDenied) return;
    dialog.replaceChildren();
    const head = el("div", "", "orch-dialog-head");
    const titles = el("div", "", "orch-dialog-titles");
    titles.append(
      el("h2", "智能编排"),
      el("p", "零配置异步多 Agent 编排：派发后主 AI 自动等待唤醒，支持并行与可选 Git Worktree", "orch-muted")
    );
    head.append(titles, btn("×", () => dialog.close(), "orch-close"));

    const body = el("div", "", "orch-dialog-body");

    const toggleRow = el("label", "", "orch-setting-row");
    const toggleInput = document.createElement("input");
    toggleInput.type = "checkbox";
    toggleInput.checked = Boolean(settings.enabled);
    toggleInput.addEventListener("change", () => {
      settings = {...settings, enabled: toggleInput.checked};
      void doAction({action: "update_settings", settings});
    });
    toggleRow.append(el("span", "开启智能编排"), toggleInput);

    const concRow = el("label", "", "orch-setting-row");
    const concInput = document.createElement("input");
    concInput.type = "number";
    concInput.min = "1";
    concInput.max = "8";
    concInput.value = String(settings.max_concurrent_workers || 4);
    concInput.className = "orch-number-input";
    concInput.addEventListener("change", () => {
      const val = Math.max(1, Math.min(8, Number(concInput.value) || 4));
      settings = {...settings, max_concurrent_workers: val};
      void doAction({action: "update_settings", settings});
    });
    concRow.append(el("span", "最大并行 Worker 数"), concInput);

    body.append(toggleRow, concRow);

    if (engines.length) {
      const engWrap = el("div", "", "orch-engine-list");
      engWrap.append(el("span", "可调度引擎：", "orch-muted"));
      for (const eng of engines) {
        const label = el("span", eng.label || eng.id, `orch-engine-pill orch-engine-${eng.id}`);
        label.dataset.providerMark = eng.id;
        engWrap.append(label);
      }
      body.append(engWrap);
    }

    body.append(el("div", "", "orch-divider"));
    body.append(el("p", "快捷编排示例（点击填入输入框）", "orch-section-label"));
    for (const ex of EXAMPLE_PROMPTS) {
      const card = btn("", () => {
        const promptEl = $("prompt");
        if (promptEl) {
          promptEl.value = ex.prompt;
          promptEl.dispatchEvent(new Event("input", {bubbles: true}));
          promptEl.focus();
        }
        dialog.close();
      }, "orch-example-card");
      card.append(el("strong", ex.title), el("span", ex.desc, "orch-muted"));
      body.append(card);
    }

    dialog.append(head, body);
    if (!dialog.open) dialog.showModal();
  }

  function renderCollaboration() {
    const enabled = !accessDenied && (sessionOverride ?? settings.enabled);
    if (configureBtn) {
      configureBtn.setAttribute("aria-pressed", String(Boolean(enabled)));
      configureBtn.classList.toggle("active", Boolean(enabled));
      configureBtn.title = enabled ? "智能编排已就绪 · 点击设置" : "智能编排（已关闭）";
    }

    const target = getConversation();
    const coordRuns = matchingRuns(target);
    const workerView = matchingWorker(target);

    // 1. Inside conversation: Worker context banner when viewing a Worker session directly.
    if (activityEl) {
      if (workerView) {
        const {snap, dispatch: d} = workerView;
        activityEl.hidden = false;
        activityEl.replaceChildren();
        const banner = el("div", "", "orch-worker-banner");
        const left = el("div", "", "orch-worker-banner-info");
        left.append(
          el("strong", `编排 Worker · ${STATUS_LABELS[d.status] || d.status}`),
          d.worktree_branch ? el("code", d.worktree_branch, "orch-branch-pill") : ""
        );
        const right = el("div", "", "orch-inline-actions");
        if (d.worktree_branch && !isLive(d)) {
          right.append(
            btn("查看 Diff", () => void showWorktreeDiff(d), "secondary"),
            btn("合并分支", () => void doAction({action: "merge_worktree", dispatch_id: d.id}), "primary")
          );
        }
        right.append(btn("← 返回主协调会话", () => openCoordinatorSession(snap), "secondary"));
        banner.append(left, right);
        activityEl.append(banner);
      } else {
        activityEl.hidden = true;
        activityEl.replaceChildren();
      }
    }

    // 2. Above composer: Floating Approval Stack + Worker Dock Pill & Drawer.
    if (!stripEl) return;
    const items = coordRuns.flatMap(snap =>
      (snap.dispatches || []).filter(d => !d.cleared).map(d => ({snap, d}))
    );

    const sig = JSON.stringify({
      enabled,
      dockExpanded,
      expandedReports: [...expandedReports],
      lastError,
      items: items.map(({d}) => [d.id, d.status, d.progress_note, d.approval?.id, d.question?.id, d.worktree_branch, d.summary?.length, d.updated_at]),
    });
    if (sig === lastRenderSig) return;
    lastRenderSig = sig;

    if (!items.length) {
      stripEl.hidden = true;
      stripEl.replaceChildren();
      return;
    }

    stripEl.hidden = false;
    stripEl.replaceChildren();
    const wrap = el("div", "", "orch-dock-wrap");

    // 2a. Pinned Worker Approval Cards
    for (const {snap, d} of items) {
      if (d.approval) {
        const card = el("div", "", "orch-approval-card");
        const head = el("div", "", "orch-approval-head");
        head.append(
          el("strong", `${d.title} · 需要审批：${d.approval.title || ""}`),
          d.worker_session_id ? btn("查看会话", () => openWorkerSession(snap, d), "orch-link-btn") : ""
        );
        card.append(head);
        if (d.approval.details) {
          card.append(el("pre", d.approval.details, "orch-approval-details"));
        }
        const actions = el("div", "", "orch-inline-actions");
        const opts = Array.isArray(d.approval.options) ? d.approval.options : [];
        if (!opts.length) {
          actions.append(
            btn("允许", () => void doAction({action: "approve", dispatch_id: d.id, approval_id: d.approval.id, allow: true}), "primary"),
            btn("拒绝", () => void doAction({action: "approve", dispatch_id: d.id, approval_id: d.approval.id, allow: false}), "secondary")
          );
        } else {
          for (const opt of opts) {
            const reject = opt.kind === "reject_once" || opt.kind === "reject_always";
            actions.append(
              btn(opt.label, () => void doAction({action: "approve", dispatch_id: d.id, approval_id: d.approval.id, option_id: opt.id}), reject ? "secondary" : "primary")
            );
          }
        }
        card.append(actions);
        wrap.append(card);
      }
    }

    const liveCount = items.filter(({d}) => isLive(d)).length;
    const attnCount = items.filter(({d}) => needsAttention(d)).length;
    const total = items.length;

    // 2b. Expanded Drawer
    if (dockExpanded) {
      const drawer = el("div", "", "orch-dock-drawer");
      const dHead = el("div", "", "orch-dock-drawer-head");
      dHead.append(el("strong", `智能编排 · ${total} 个 Worker`));
      const headBtns = el("div", "", "orch-inline-actions");
      if (liveCount > 0) {
        headBtns.append(btn("全部停止", () => {
          for (const snap of coordRuns) {
            void doAction({action: "stop_run", run_id: snap.run.id});
          }
        }, "orch-danger-btn"));
      }
      headBtns.append(btn("收起", () => { dockExpanded = false; renderCollaboration(); }, "orch-link-btn"));
      dHead.append(headBtns);
      drawer.append(dHead);

      const listEl = el("div", "", "orch-dock-list");
      for (const {snap, d} of items) {
        const row = el("div", "", `orch-worker-row${needsAttention(d) ? " needs-attention" : ""}`);
        const top = el("div", "", "orch-worker-row-top");
        const dot = el("span", "", `orch-dot orch-dot-${d.status}`);
        const titleBtn = btn(d.title || "Worker", () => openWorkerSession(snap, d), "orch-worker-title");
        titleBtn.title = "点击直接进入该 Worker 的实时对话";
        const engPill = el("span", ENGINE_LABELS[d.provider] || d.provider, `orch-engine-pill orch-engine-${d.provider}`);
        engPill.dataset.providerMark = d.provider;
        top.append(dot, titleBtn, engPill);
        if (d.worktree_branch) {
          top.append(el("code", d.worktree_branch, "orch-branch-pill"));
        }
        const rowRight = el("div", "", "orch-worker-row-actions");
        rowRight.append(el("span", ageText(d.updated_at), "orch-age"));
        if (isLive(d)) {
          rowRight.append(btn("停止", () => void doAction({action: "stop_worker", dispatch_id: d.id}), "orch-danger-btn"));
        } else {
          if (d.summary) {
            const isOpen = expandedReports.has(d.id);
            rowRight.append(btn(isOpen ? "收起" : "报告", () => {
              if (isOpen) expandedReports.delete(d.id); else expandedReports.add(d.id);
              renderCollaboration();
            }, "orch-link-btn"));
          }
          if (d.worktree_branch) {
            rowRight.append(
              btn("Diff", () => void showWorktreeDiff(d), "orch-link-btn"),
              btn("合并", () => void doAction({action: "merge_worktree", dispatch_id: d.id}), "orch-link-btn"),
              btn("清理", () => void doAction({action: "cleanup_worktree", dispatch_id: d.id, delete_branch: true}), "orch-link-btn")
            );
          }
          rowRight.append(btn("清除", () => void doAction({action: "clear_worker", dispatch_id: d.id}), "orch-link-btn"));
        }
        top.append(rowRight);
        row.append(top);

        const detailText = d.error || d.progress_note || (d.status !== "running" ? (STATUS_LABELS[d.status] || d.status) : "");
        if (detailText) {
          row.append(el("div", detailText, `orch-worker-detail${d.error ? " is-error" : ""}`));
        }
        if (expandedReports.has(d.id) && d.summary) {
          const rep = el("div", "", "orch-worker-report");
          rep.append(el("p", d.summary));
          if (Array.isArray(d.files_modified) && d.files_modified.length) {
            rep.append(el("div", "改动文件：" + d.files_modified.join("、"), "orch-muted"));
          }
          row.append(rep);
        }
        listEl.append(row);
      }
      drawer.append(listEl);
      wrap.append(drawer);
    }

    // 2c. Compact Dock Pill
    const pillState = attnCount > 0 ? "attention" : liveCount > 0 ? "running" : "done";
    const pillText = attnCount > 0
      ? `${attnCount} 项待处理 · ${total} 个 Worker`
      : liveCount > 0
        ? `${liveCount} 运行中 · ${total} 个 Worker`
        : `${total} 项编排任务已完成`;
    const pill = btn("", () => {
      dockExpanded = !dockExpanded;
      renderCollaboration();
    }, `orch-dock-pill orch-pill-${pillState}`);
    pill.setAttribute("aria-expanded", String(dockExpanded));
    pill.append(
      el("span", "", `orch-dot orch-dot-${pillState}`),
      el("span", pillText, "orch-dock-pill-label"),
      el("span", dockExpanded ? "▾" : "▴", "orch-dock-chevron")
    );
    wrap.append(pill);

    if (lastError) {
      wrap.append(el("p", lastError, "orch-error"));
    }
    stripEl.append(wrap);
  }

  async function refresh() {
    if (!paired || accessDenied) return;
    const gen = epoch;
    try {
      const [runList, cfg] = await Promise.all([
        hostApi("/orchestration/runs"),
        hostApi("/orchestration/settings").catch(() => null),
      ]);
      if (!paired || gen !== epoch) return;
      if (Array.isArray(runList)) runs = runList;
      if (cfg?.settings) settings = cfg.settings;
      if (Array.isArray(cfg?.engines)) engines = cfg.engines;
      renderCollaboration();
      changed();
    } catch {
      // handled inside hostApi
    } finally {
      schedulePoll();
    }
  }

  function schedulePoll() {
    clearTimeout(pollTimer);
    if (!paired || accessDenied) return;
    const hasLive = runs.some(s => (s.dispatches || []).some(isLive));
    pollTimer = setTimeout(() => void refresh(), hasLive ? 1500 : 5000);
  }

  function setPaired(next) {
    paired = Boolean(next);
    epoch++;
    clearTimeout(pollTimer);
    if (!paired) {
      accessDenied = false;
      runs = [];
      lastError = "";
      dockExpanded = false;
      lastRenderSig = "";
      dialog.close();
      diffDialog.close();
      renderCollaboration();
      return;
    }
    accessDenied = false;
    void refresh();
  }

  function privacyChanged(allowed) {
    if (allowed === false) {
      accessDenied = true;
      runs = [];
      lastRenderSig = "";
      renderCollaboration();
      changed();
    } else if (allowed === true && accessDenied) {
      accessDenied = false;
      void refresh();
    }
  }

  function collaborationRequest() {
    return sessionOverride === null ? null : {enabled: sessionOverride};
  }

  return {
    setPaired,
    refresh,
    renderCollaboration,
    collaborationRequest,
    authorizationSent: () => {},
    privacyChanged,
    ownsSession,
  };
}
