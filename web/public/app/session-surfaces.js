// Session action menu, native session forms/tasks, turn settings & native search.
export function createSessionSurfaces({
  $,
  api,
  applySessionChange,
  attentionFor,
  attentionLabels,
  attentionMarks,
  attentionMarksFor,
  button,
  closeComposerSettings,
  closePicker,
  composerNotice,
  drawer,
  element,
  feedback,
  folderName,
  getBoundSessionOwners,
  listedSessions,
  narrowLayout,
  notice,
  openHistory,
  openInNewTab,
  openRemotePathPicker,
  openSession,
  parsePathList,
  refreshHistories,
  isConversationPinned,
  toggleConversationPin,
  relativeDisplayPath,
  renderControls,
  renderDraftFiles,
  renderHeader,
  setText,
  startNew,
  t,
  getView,
  getFilter,
  getHistories,
  getLanguage,
  getShowingArchive,
  ownsHelperSession,
  canTakeover,
  openTakeover,
}) {
  let sessionSurface = null;
  const sessionPending = new Set();
  const sessionMenu = $("session-menu");
  const sessionDialog = $("session-dialog");
  const sessionKey = target => String(target.sessionId || "");
  const sameSession = target => target === getView() && target.sessionId === getView().sessionId;
  const sessionUnavailable = target => target.busy || target.sending || sessionPending.has(sessionKey(target));

  function closeSessionSurfaces(restore = false, force = false) {
    if (sessionSurface?.pending && !force) return false;
    const trigger = sessionSurface?.trigger || $("session-more");
    sessionSurface = null;
    sessionMenu.close(); sessionDialog.close();
    $("session-more").setAttribute("aria-expanded", "false");
    if (restore) (trigger.isConnected && !trigger.hidden ? trigger : $("prompt")).focus({preventScroll:true});
    return true;
  }

  function openSessionMenu() {
    if (!getView().sessionId || sessionSurface?.pending) return;
    closeComposerSettings(); closePicker(); drawer(false);
    const target = getView();
    const list = $("session-menu-list"); list.replaceChildren();
    const add = (label, kind, unavailable = false, description = "") => {
      const row = button("", "picker-option session-menu-option", () => {
        if (kind === "takeover") {
          closeSessionSurfaces();
          openTakeover(target);
        } else openSessionForm(kind, target);
      });
      const copy = element("span", "", "picker-option-copy");
      copy.append(element("strong", t(label)));
      if (description) copy.append(element("small", t(description)));
      row.append(copy); row.disabled = unavailable; list.append(row);
    };
    const busy = sessionUnavailable(target);
    add("上下文用量", "context");
    add("任务分享", "share");
    add("重命名", "rename", busy);
    add(isConversationPinned(target.sessionId) ? "取消置顶" : "置顶会话", "pin", busy);
    add(target.data?.archived ? "恢复归档" : "归档", target.data?.archived ? "unarchive" : "archive", busy);
    add("本轮设置", "setup", busy);
    if (canTakeover(target)) add("团队接管", "takeover", busy);
    add("删除会话", "delete", busy);
    if (busy) list.append(element("p", t("运行结束后可用"), "session-hint"));
    sessionSurface = {target, kind:"menu", trigger:$("session-more")};
    $("session-more").setAttribute("aria-expanded", "true");
    if (!narrowLayout.matches) {
      const rect = $("session-more").getBoundingClientRect();
      sessionMenu.style.setProperty("--menu-top", `${rect.bottom + 6}px`);
      sessionMenu.style.setProperty("--menu-right", `${Math.max(12, innerWidth - rect.right)}px`);
    }
    sessionMenu.showModal(); list.querySelector("button:not(:disabled)")?.focus();
  }

  function sessionField(body, label, input, help = "") {
    const group = element("div", "", "settings-field");
    input.id ||= `${body.id || "session"}-field-${body.querySelectorAll("input, textarea, select").length}`;
    const title = element("label", t(label)); title.htmlFor = input.id;
    group.append(title, input);
    if (help) group.append(element("p", t(help)));
    body.append(group); return input;
  }

  function sessionInput(value = "", type = "text") {
    const input = element("input"); input.type = type; input.value = value; return input;
  }

  function sessionFooter(state, label, submit, extra) {
    const footer = $("session-form-footer"); footer.replaceChildren();
    if (extra) footer.append(extra);
    if (state.kind !== "context" && state.kind !== "share") {
      footer.append(button(t("取消"), "secondary", () => closeSessionSurfaces(true)));
    }
    if (label) {
      const confirm = button(t(label), state.kind === "delete" ? "secondary danger-btn" : "primary");
      confirm.type = "submit";
      footer.append(confirm); state.confirm = confirm;
    }
    state.submit = submit;
    state.confirmLabel = label;
  }

  function sessionStatus(text, tone = "") {
    const node = element("p", t(text), `session-hint ${tone}`); node.setAttribute("role", "status"); return node;
  }

  function activeSurface(state) { return sessionSurface === state && sameSession(state.target); }

  async function mutateConversation(state, {method = "PATCH", body = undefined}, after) {
    if (!activeSurface(state) || state.pending || sessionUnavailable(state.target)) return;
    const target = state.target;
    state.pending = true; sessionPending.add(sessionKey(target));
    renderControls();
    $("session-error").hidden = true;
    for (const control of sessionDialog.querySelectorAll("button,input,textarea,select")) control.disabled = true;
    if (state.confirm) state.confirm.textContent = t("正在处理…");
    try {
      const result = await api(`/conversations/${encodeURIComponent(target.sessionId)}`, body, {method});
      await after(result, activeSurface(state));
    } catch (error) {
      if (activeSurface(state)) {
        if (sessionDialog.open) notice($("session-error"), error.message);
        else {
          closeSessionSurfaces(true, true);
          notice(composerNotice, error.message);
        }
      }
    } finally {
      state.pending = false; sessionPending.delete(sessionKey(target));
      if (target === getView()) {
        renderHeader();
        renderControls();
      }
      if (activeSurface(state)) {
        for (const control of sessionDialog.querySelectorAll("button,input,textarea,select")) control.disabled = false;
        if (state.confirm) state.confirm.textContent = t(state.confirmLabel);
      }
    }
  }

  const shareOptions = [["user", "我的消息"], ["assistant", "智能体回复"], ["routing", "路由记录"]];

  function defaultShareTitle(target) {
    const raw = (target?.data?.title || target?.title || target?.localSession?.title || "")
      .replace(/[\u0000-\u001f\u007f]/g, " ")
      .trim();
    const text = raw || t("未命名会话");
    return Array.from(text).slice(0, 80).join("").trim() || t("未命名会话");
  }

  async function requestShare(state, action) {
    if (!activeSurface(state) || state.pending) return;
    state.pending = true;
    notice($("session-error"), "");
    const body = $("session-form-body");
    if (!state.share) body.replaceChildren(sessionStatus("正在处理…"));
    const controls = [...sessionDialog.querySelectorAll("button,input")];
    for (const control of controls) control.disabled = true;
    try {
      state.share = await api(`/conversations/${encodeURIComponent(state.target.sessionId)}/share`, action);
      if (activeSurface(state)) renderShare(state);
    } catch (error) {
      if (activeSurface(state)) {
        if (!state.share) renderShare(state);
        notice($("session-error"), t(error.message));
      }
    } finally {
      state.pending = false;
      for (const control of controls) control.disabled = false;
    }
  }

  function renderShare(state) {
    const body = $("session-form-body");
    body.replaceChildren();
    if (!state.share) {
      sessionFooter(state, "重试", () => requestShare(state));
    } else if (state.share.active) {
      const {title, url, content} = state.share.active;
      body.append(sessionStatus("分享已开启"), element("strong", title),
        element("p", [t("任务进度"), ...shareOptions.filter(([key]) => content[key]).map(([, label]) => t(label))].join(" · ")));
      if (url) {
        const link = sessionField(body, "分享链接", sessionInput(url));
        link.readOnly = true;
        link.addEventListener("focus", () => link.select());
        const copy = button(t("复制链接"), "secondary", async () => {
          try {
            await navigator.clipboard.writeText(url);
            if (activeSurface(state)) copy.textContent = t("已复制");
          } catch {
            if (activeSurface(state)) link.focus();
          }
        });
        body.append(copy);
      } else {
        body.append(sessionStatus(state.share.relay_configured
          ? "无法在中继更新分享，请确认中继已更新且连接正常。"
          : "请先在目标电脑启用 Naro 远程连接。"));
        if (state.share.relay_configured) body.append(button(t("重试"), "secondary", () => requestShare(state)));
      }
      body.append(sessionStatus("关闭后旧链接失效；如需调整内容，请关闭后重新开启。"));
      sessionFooter(state, "关闭分享", () => requestShare(state, {action:"disable"}));
    } else if (!state.share.relay_configured) {
      body.append(sessionStatus("请先在目标电脑启用 Naro 远程连接。"));
      sessionFooter(state, "刷新", () => requestShare(state));
    } else {
      const title = sessionField(body, "公开标题", sessionInput(defaultShareTitle(state.target)));
      title.required = true;
      title.maxLength = 80;
      body.append(sessionStatus("链接持有者无需登录。任务进度始终可见，勾选的内容会持续更新，包括后续消息。"));
      const inputs = shareOptions.map(([key, label]) => {
        const control = sessionInput("", "checkbox");
        const row = element("label", "", "session-share-option");
        row.append(control, document.createTextNode(t(label)));
        body.append(row);
        return [key, control];
      });
      body.append(sessionStatus("路由记录可能包含任务描述。附件不公开，链接不可点击。"));
      sessionFooter(state, "开启分享", () => requestShare(state, {
        action:"enable", title:title.value.trim(),
        content:Object.fromEntries(inputs.map(([key, control]) => [key, control.checked])),
      }));
    }
  }

  function openSessionForm(kind, target = getView()) {
    if (target !== getView() || !target.sessionId) return;
    if (kind === "pin") {
      closeSessionSurfaces(false);
      toggleConversationPin(target.sessionId);
      return;
    }
    if (!closeSessionSurfaces(false)) return;
    closeComposerSettings(); closePicker(); drawer(false);
    const state = {target, kind, pending:false, trigger:$("session-more")};
    sessionSurface = state;
    if (kind === "archive" || kind === "unarchive") {
      const archiving = kind === "archive";
      void mutateConversation(state, {method: "PATCH", body: {archived: archiving}}, (updated, live) => {
        if (updated?.id) {
          applySessionChange(target, updated);
          target.data = {...target.data, ...updated};
        }
        if (live) {
          closeSessionSurfaces(true, true);
          if (archiving) startNew(target.provider, target.data?.cwd, target.data?.project_id);
          feedback(archiving ? "会话已归档" : "会话已恢复");
        }
        void refreshHistories();
      });
      return;
    }
    sessionDialog.classList.toggle("is-confirmation", kind === "delete");
    sessionDialog.classList.toggle("is-rename", kind === "rename");
    $("session-dialog-close").disabled = false;
    $("session-dialog-close").hidden = kind === "delete";
    const title = {rename:"重命名",delete:"删除会话",context:"上下文用量",share:"任务分享",setup:"本轮设置"}[kind] || "会话操作";
    const heading = $("session-dialog-title");
    setText(heading, t(title));
    const body = $("session-form-body"); body.replaceChildren(); notice($("session-error"), "");
    if (kind === "rename") {
      const input = sessionField(body, "会话名称", sessionInput(target.data?.title || target.title || ""));
      input.maxLength = 150;
      sessionFooter(state, "保存", async () => {
        const name = input.value.trim();
        if (!name) { notice($("session-error"), "请输入会话名称"); input.focus(); return; }
        await mutateConversation(state, {method: "PATCH", body: {title: name}}, (updated, live) => {
          if (updated?.id) {
            applySessionChange(target, updated);
            target.data = {...target.data, ...updated};
            target.title = updated.title;
          }
          if (live) { renderHeader(); closeSessionSurfaces(true, true); }
          void refreshHistories();
        });
      });
    } else if (kind === "delete") {
      const name = target.data?.title || target.title || t("未命名会话");
      body.append(element("p", t("「{title}」将从 Naro 中删除。", {title: name}), "session-hint"));
      sessionFooter(state, "确认删除", async () => {
        await mutateConversation(state, {method: "DELETE"}, (_, live) => {
          applySessionChange(target, null);
          if (live) {
            closeSessionSurfaces(true, true);
            startNew(target.provider, target.data?.cwd, target.data?.project_id);
          }
          void refreshHistories();
        });
      });
    } else if (kind === "context") {
      const usage = latestContext(target);
      if (usage?.used_tokens != null || usage?.total_tokens != null) {
        const used = usage.used_tokens ?? usage.total_tokens;
        const max = usage.max_tokens ?? usage.context_window;
        body.append(sessionStatus(max ? `${used.toLocaleString()} / ${max.toLocaleString()} tokens` : `${used.toLocaleString()} tokens`));
      } else {
        body.append(sessionStatus("当前暂无上下文用量记录"));
      }
      sessionFooter(state, "", null);
    } else if (kind === "share") {
      sessionFooter(state, "", null);
      void requestShare(state);
    } else if (kind === "setup") {
      const worktree = sessionField(body, "Worktree", sessionInput(target.turnSettings.get("worktree") || ""));
      sessionFooter(state, "保存", () => {
        target.turnSettings.set("worktree", worktree.value.trim());
        closeSessionSurfaces(true, true);
      });
    }
    sessionDialog.showModal();
    body.querySelector("input,textarea,select")?.focus();
  }

  function draftConfiguration(target) {
    target.turnSettings ||= new Map();
    const key = `${target.provider}:${target.data?.cwd || target.cwd}`;
    if (!target.turnSettings.has(key)) target.turnSettings.set(key, {directories:"",files:"",agent:"",worktree:""});
    return target.turnSettings.get(key);
  }

  function buildSetupFields(body, target, configuration) {
    const cwd = (target.data?.cwd || target.cwd || "").trim();

    const pathSelector = (label, key, mode, buttonLabel, help) => {
      const group = element("div", "", "settings-field");
      group.append(element("label", t(label)));
      const chips = element("div", "", "setup-path-chips");
      const pick = button(t(buttonLabel), "secondary setup-pick-trigger", () => {
        const currentDirs = parsePathList(configuration.directories);
        const roots = mode === "files" ? [cwd, ...currentDirs].filter(Boolean) : [];
        openRemotePathPicker({
          mode,
          cwd,
          roots,
          selected: parsePathList(configuration[key]),
          onChange: (next) => {
            configuration[key] = next.join("\n");
            renderChips();
          },
        });
      });
      pick.type = "button";

      const renderChips = () => {
        chips.replaceChildren();
        const items = parsePathList(configuration[key]);
        const displayRoots = mode === "files" ? [cwd, ...parsePathList(configuration.directories)].filter(Boolean) : [];
        for (const path of items) {
          const chip = element("div", "", "setup-path-chip");
          chip.title = path;
          const copy = element("span", "", "setup-path-copy");
          copy.append(element("strong", folderName(path) || path));
          copy.append(element("small", mode === "files" ? relativeDisplayPath(path, displayRoots) : path));
          const remove = button("×", "setup-path-remove", () => {
            const next = parsePathList(configuration[key]).filter(item => item !== path);
            configuration[key] = next.join("\n");
            renderChips();
          });
          remove.type = "button";
          remove.setAttribute("aria-label", t("移除"));
          chip.append(copy, remove);
          chips.append(chip);
        }
        chips.hidden = !items.length;
      };

      renderChips();
      group.append(chips, pick);
      if (help) group.append(element("p", t(help)));
      body.append(group);
    };

    pathSelector("附加目录", "directories", "directories", "选择电脑上的目录", "让引擎可访问当前工作区之外的电脑目录。");
    pathSelector("文件上下文", "files", "files", "选择电脑上的文件", "在电脑工作区中搜索或浏览文件作为上下文，单个不超过 1 MiB。");

    if (target.provider !== "codex") {
      const group = element("div", "", "settings-field");
      const select = element("select");
      const custom = sessionInput(configuration.agent);
      custom.placeholder = t("输入 CLI 中已配置的 Agent 名称");
      custom.autocomplete = "off";
      const id = `${body.id || "session"}-field-agent`;
      select.id = id;
      const title = element("label", t("Agent 名称"));
      title.htmlFor = id;
      const help = element("p", t("可选，使用 CLI 中已配置的名称"));
      group.append(title, select, custom, help);
      body.append(group);

      const populateAgents = (agents) => {
        select.replaceChildren();
        const none = element("option", t("默认（不指定）"));
        none.value = "";
        select.append(none);
        for (const item of agents) {
          const option = element("option", item.description ? `${item.name} · ${item.description}` : item.name);
          option.value = item.name;
          select.append(option);
        }
        const other = element("option", t("输入其他名称…"));
        other.value = "__custom__";
        select.append(other);

        const current = (configuration.agent || "").trim();
        const matched = agents.some(item => item.name === current);
        if (!current) {
          select.value = "";
          custom.hidden = true;
        } else if (matched) {
          select.value = current;
          custom.hidden = true;
        } else {
          select.value = "__custom__";
          custom.hidden = false;
        }
        select.hidden = !agents.length;
        if (!agents.length) custom.hidden = false;
      };

      populateAgents([]);
      select.addEventListener("change", () => {
        if (select.value === "__custom__") {
          custom.hidden = false;
          custom.focus();
        } else {
          custom.hidden = true;
          configuration.agent = select.value;
          custom.value = select.value;
        }
      });
      custom.addEventListener("input", () => {
        configuration.agent = custom.value;
      });

      const params = new URLSearchParams();
      if (cwd) params.set("cwd", cwd);
      api(`/agents/${encodeURIComponent(target.provider)}${params.toString() ? `?${params}` : ""}`)
        .then(data => {
          if (body.isConnected) populateAgents(data?.agents || []);
        })
        .catch(() => {});
    }
  }

  $("session-more").addEventListener("click", openSessionMenu);
  $("session-menu-close").addEventListener("click", () => closeSessionSurfaces(true));
  $("session-dialog-close").addEventListener("click", () => closeSessionSurfaces(true));
  $("session-form").addEventListener("submit", event => { event.preventDefault(); if (!sessionSurface?.pending) sessionSurface?.submit?.(); });
  sessionMenu.addEventListener("keydown", event => {
    if (!["ArrowDown","ArrowUp","Home","End"].includes(event.key)) return;
    const choices = [...sessionMenu.querySelectorAll(".session-menu-option:not(:disabled)")];
    const index = choices.indexOf(document.activeElement);
    const next = event.key === "Home" ? 0 : event.key === "End" ? choices.length-1 : (index + (event.key === "ArrowUp" ? -1 : 1) + choices.length) % choices.length;
    if (choices[next]) {event.preventDefault();choices[next].focus();}
  });
  for (const surface of [sessionMenu, sessionDialog]) {
    surface.addEventListener("cancel", event => { event.preventDefault(); closeSessionSurfaces(true); });
    surface.addEventListener("click", event => { if (event.target === surface) closeSessionSurfaces(true); });
  }

  const nativeSearch = {query:"",archiveOnly:false,active:false,pending:false,hits:[],error:"",revision:0};
  function renderNativeSearch() {
    const query = $("session-search").value.trim();
    const archiveOnly = getShowingArchive();
    if (nativeSearch.query !== query || nativeSearch.archiveOnly !== archiveOnly) {
      nativeSearch.revision++; nativeSearch.query = query; nativeSearch.active = false;
      nativeSearch.pending = false; nativeSearch.hits = []; nativeSearch.error = "";
      nativeSearch.archiveOnly = archiveOnly;
    }
    $("search-tools").hidden = !query;
    $("search-archived-row").hidden = !nativeSearch.active || archiveOnly;
    const area = $("search-results"); area.hidden = !nativeSearch.active || !query;
    if (area.hidden) return;
    area.replaceChildren(element("h3",t("全文搜索结果")));
    if (nativeSearch.pending) { area.append(sessionStatus("正在搜索…")); return; }
    if (nativeSearch.error) { area.append(sessionStatus(nativeSearch.error)); return; }
    const hits = nativeSearch.hits.filter(({conversation: conv}) =>
      conv && !ownsHelperSession(conv.id, conv.last_provider || conv.provider, conv.run_id));
    for (const hit of hits) {
      const conv = hit.conversation;
      const title = conv.title || t("未命名会话");
      const row = button("","search-hit",async () => {
        const term = nativeSearch.query;
        const target = await openSession(conv);
        if (target !== getView()) return;
        try {
          const occ = await api(`/conversations/${encodeURIComponent(conv.id)}/occurrences?q=${encodeURIComponent(term)}`);
          if (target !== getView()) return;
          const first = occ?.occurrences?.[0];
          const turnId = first ? `turn-${first.turn_seq}` : null;
          const index = target.messages.findIndex(message =>
            (turnId ? message.turn_id === turnId : true) && message.text.toLowerCase().includes(term.toLowerCase()));
          const node = $("messages").children[index];
          if (node) { node.scrollIntoView({block:"center"}); node.tabIndex = -1; node.focus({preventScroll:true}); }
        } catch (error) { if (target === getView()) notice(composerNotice,error.message); }
      });
      const kinds = attentionMarksFor(attentionFor(conv.last_provider, conv.id));
      const heading = element("span", "", "search-hit-heading");
      heading.append(element("strong", title), attentionMarks(kinds));
      const sub = [hit.project_name, hit.snippet].filter(Boolean).join(" · ");
      row.append(heading, element("small", sub));
      area.append(row);
    }
    if (!hits.length) area.append(sessionStatus("没有匹配的消息"));
  }
  async function searchNativeMessages() {
    const query = $("session-search").value.trim(); if (!query) return;
    const revision = ++nativeSearch.revision;
    const archiveOnly = getShowingArchive();
    Object.assign(nativeSearch,{query,archiveOnly,active:true,pending:true,error:""});
    renderNativeSearch();
    try {
      const includeArchived = archiveOnly || $("search-archived").checked;
      const result = await api(`/conversations/search?q=${encodeURIComponent(query)}&archived=${includeArchived}&archived_only=${archiveOnly}`);
      if (nativeSearch.revision !== revision) return;
      nativeSearch.hits = (result.hits || []).filter(hit => !archiveOnly || hit.conversation?.archived);
    } catch (error) { if (nativeSearch.revision === revision) nativeSearch.error = error.message; }
    finally { if (nativeSearch.revision === revision) { nativeSearch.pending = false; renderNativeSearch(); } }
  }
  $("search-native").addEventListener("click",searchNativeMessages);
  $("search-archived").addEventListener("change",searchNativeMessages);
  $("session-search").addEventListener("keydown",event => { if (event.key === "Enter") {event.preventDefault();searchNativeMessages();} });

  function latestContext(target) {
    const live = target.snapshot?.replies?.map(reply => reply.work?.context).filter(Boolean).at(-1);
    return target.contextOverride || live || target.messages?.map(message => message.work?.context).filter(Boolean).at(-1) || null;
  }

  function nativeAction() {
    return Promise.resolve({});
  }

  async function loadSessionSurface(state, load, render) {
    const body = $("session-form-body");
    body.replaceChildren(sessionStatus("正在读取…"));
    try {
      const data = await load();
      if (!activeSurface(state)) return;
      body.replaceChildren(); render(data, body);
      if ([sessionDialog,$("session-dialog-close")].includes(document.activeElement)) body.querySelector("input,textarea,select")?.focus({preventScroll:true});
    } catch (error) {
      if (!activeSurface(state)) return;
      body.replaceChildren(sessionStatus("暂时无法读取，请重试。"));
      notice($("session-error"), error.message);
      body.append(button(t("重试"), "secondary", () => loadSessionSurface(state,load,render)));
    }
  }

  function contextMetrics(usage) {
    const metrics = element("dl", "", "session-metrics");
    for (const [label,key] of [["已用","used"],["上限","limit"],["剩余","remaining"]]) {
      const row = element("div", "", "session-metric");
      row.append(element("dt",t(label)),element("dd",usage?.[key] == null ? t("引擎未报告") : usage[key].toLocaleString(getLanguage())));
      metrics.append(row);
    }
    return metrics;
  }

  function stageNativeCommand(state, command) {
    if (!activeSurface(state) || sessionUnavailable(state.target)) return;
    closeSessionSurfaces(false,true);
    const existing = $("prompt").value;
    if (existing.trim() || getView().files.length) {
      getView().otherDrafts.push({prompt:existing,files:getView().files,withdrawn:getView().editingWithdrawn,turnSettings:new Map([...getView().turnSettings || []].map(([key,value]) => [key,{...value}]))});
      getView().files = []; getView().editingWithdrawn = false;
    }
    $("prompt").value = command;
    renderDraftFiles();
    $("prompt").dispatchEvent(new Event("input",{bubbles:true}));
    feedback("已填入输入框，请确认后发送。");
    $("prompt").focus();
  }

  function renderSessionTask(state, body) {
    const target = state.target;
    if (state.kind === "context") {
      let metrics = contextMetrics(latestContext(target));
      body.append(metrics,sessionStatus("最近一次引擎报告"));
      if (target.provider === "claude" && !sessionUnavailable(target)) {
        const refresh = button(t("刷新上下文"),"secondary", async () => {
          if (sessionUnavailable(target)) return;
          refresh.disabled = true;
          notice($("session-error"), "");
          try {
            const data = await nativeAction(target,{action:"context"});
            if (!activeSurface(state)) return;
            const used = data.totalTokens ?? null, limit = data.maxTokens ?? null;
            const context = {used,limit,remaining:used != null && limit != null ? Math.max(0,limit-used) : null};
            target.contextOverride = context;
            const updated = contextMetrics(context);
            metrics.replaceWith(updated);
            metrics = updated;
          } catch (error) { if (activeSurface(state)) notice($("session-error"),error.message); }
          finally { refresh.disabled = false; }
        }); body.append(refresh);
      }
      sessionFooter(state,(target.provider === "codex" || target.provider === "claude") && !sessionUnavailable(target) ? "压缩上下文" : null,
        () => stageNativeCommand(state,"/compact"));
    } else if (state.kind === "setup") {
      const configuration = {...draftConfiguration(target)};
      body.append(sessionStatus("此设置仅用于下一次启动，不会改变正在运行的回复。"));
      buildSetupFields(body,target,configuration);
      sessionFooter(state,"保存",() => {
        Object.assign(draftConfiguration(target),configuration); closeSessionSurfaces(true);
        feedback("本轮设置已保存");
      });
    } else if (state.kind === "fork") {
      body.append(sessionStatus("从当前记录创建独立分支，原会话保持不变。"));
      sessionFooter(state,"创建分支",() => mutateSession(state,{action:"fork"},async result => {
        if (!result?.session_id) throw new Error(t("引擎未返回新会话，请刷新历史确认。"));
        await refreshHistories();
        if (!activeSurface(state)) return;
        const session = listedSessions().find(row => row.provider === target.provider && row.id === result.session_id) ||
          {provider:target.provider,id:result.session_id,title:t("会话分支"),cwd:target.data?.cwd || target.cwd,project_id:target.data?.project_id};
        closeSessionSurfaces(false,true); await openSession(session);
      }));
    } else if (state.kind === "goal") {
      sessionFooter(state,null);
      loadSessionSurface(state,() => nativeAction(target,{action:"goal_get"}),(data,area) => {
        const goal = data?.goal;
        const objective = element("textarea"); objective.rows = 4; objective.value = goal?.objective || ""; objective.required = true;
        sessionField(area,"目标",objective,"说明希望达成的结果");
        const budget = sessionInput(goal?.tokenBudget ?? "","number"); budget.min = "1"; budget.step = "1";
        sessionField(area,"Token 预算",budget,"可选，留空不设预算");
        if (goal) {
          const status = {active:"进行中",paused:"已暂停",blocked:"等待处理",usageLimited:"用量受限",budgetLimited:"预算已用完",complete:"已完成"}[goal.status] || "引擎未报告";
          area.append(sessionStatus(t("目标状态：{status}",{status:t(status)})));
          if (goal.tokensUsed != null) area.append(sessionStatus(t("已使用 {count} Token",{count:goal.tokensUsed.toLocaleString(getLanguage())})));
        }
        const clear = goal ? button(t("清除目标"),"secondary session-clear",() => mutateSession(state,{action:"goal_clear"},async (_result,current) => {
          if (current) { closeSessionSurfaces(false,true); feedback("目标已清除"); }
        })) : null;
        state.confirmLabel = "保存目标";
        sessionFooter(state,"保存目标",() => {
          if (!objective.value.trim()) { objective.focus(); return; }
          return mutateSession(state,{action:"goal_set",objective:objective.value.trim(),token_budget:budget.value ? Number(budget.value) : null},async (_result,current) => {
            if (current) { closeSessionSurfaces(false,true); feedback("目标已保存"); }
          });
        },clear);
      });
    } else if (state.kind === "review") {
      const choice = element("select");
      choice.append(new Option(t("未提交改动"),"working"),new Option(t("指定分支"),"branch"));
      sessionField(body,"审查范围",choice);
      const branch = sessionInput(); const group = element("div"); body.append(group);
      sessionField(group,"分支名称",branch,"与当前分支比较的基准分支"); group.hidden = true;
      choice.addEventListener("change",() => { group.hidden = choice.value !== "branch"; branch.required = !group.hidden; if (!group.hidden) branch.focus(); });
      body.append(sessionStatus("返回输入框确认发送"));
      sessionFooter(state,"准备审查",() => {
        if (choice.value === "branch" && !branch.value.trim()) { branch.focus(); return; }
        stageNativeCommand(state,choice.value === "branch" ? `/review ${branch.value.trim()}` : "/review");
      });
    } else if (state.kind === "rewind") {
      body.append(sessionStatus("仅回退文件，不回退对话"));
      const messages = target.messages.filter(message => message.role === "user" && /^[\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12}$/i.test(message.turn_id || ""));
      if (!messages.length) { body.append(sessionStatus("暂无可回退的用户消息")); sessionFooter(state,null); return; }
      const choice = element("select");
      const placeholder = new Option(t("选择一条用户消息"), "");
      placeholder.dataset.placeholder = "";
      choice.append(placeholder); choice.required = true;
      for (const [index,message] of messages.entries()) choice.append(new Option(`${index+1}. ${message.text.replace(/\s+/g," ").slice(0,90) || t("图片消息")}`,message.turn_id));
      sessionField(body,"回退到",choice);
      const preview = element("section","","session-rewind-preview"); body.append(preview);
      let previewId = null, previewRevision = 0;
      const showPreview = () => {
        if (!choice.value) { choice.focus(); return; }
        const id = choice.value, revision = ++previewRevision;
        state.confirmLabel = "预览文件回退";
        return mutateSession(state,{action:"checkpoint_preview",message_id:id},async (result,current) => {
          if (!current || revision !== previewRevision || choice.value !== id) return;
          if (!result?.canRewind) throw new Error(t("这条消息没有可用的文件检查点。"));
          previewId = id; preview.replaceChildren();
          preview.append(sessionStatus("文件列表与增删统计，不是完整差异。"));
          const files = element("ul","","session-list");
          for (const file of result.filesChanged || []) files.append(element("li",file));
          preview.append(files,sessionStatus(t("新增 {added} 行，删除 {removed} 行",{added:result.insertions ?? 0,removed:result.deletions ?? 0})));
          state.confirmLabel = "确认文件回退";
          sessionFooter(state,"确认文件回退",() => {
            if (!previewId || previewId !== choice.value) return;
            return mutateSession(state,{action:"checkpoint_rewind",message_id:previewId},async (_result,current) => {
              if (current) { closeSessionSurfaces(false,true); feedback("文件已回退，对话记录保留。"); await openHistory(target,true); }
            });
          });
        });
      };
      choice.addEventListener("change",() => {
        previewId = null; previewRevision++; preview.replaceChildren(); state.confirmLabel = "预览文件回退";
        sessionFooter(state,"预览文件回退",showPreview);
      });
      state.confirmLabel = "预览文件回退"; sessionFooter(state,"预览文件回退",showPreview);
    } else if (state.kind === "extensions") {
      sessionFooter(state,null);
      const method = target.provider === "codex" ? "extensions" : "mcp_status";
      loadSessionSurface(state,() => nativeAction(target,{action:method}),(data,area) => renderExtensionStatus(state,data,area));
    }
  }

  function renderExtensionStatus(state, data, area) {
    const servers = data?.mcp?.data || data?.data || data?.mcpServers || [];
    if (!servers.length) area.append(sessionStatus("当前引擎未报告可读条目"));
    for (const server of servers) {
      const card = element("section","","session-status-card");
      card.append(element("h3",server.name || server.serverName || t("MCP 服务器")));
      const status = server.runtimeStatus || server.status;
      const translated = {connected:"已连接",connecting:"连接中",failed:"连接失败",disconnected:"未连接",pending:"等待处理"}[status];
      card.append(sessionStatus(translated || "引擎未报告"));
      const tools = Array.isArray(server.tools) ? server.tools : Object.values(server.tools || {});
      if (tools.length) {
        const details = element("details"); details.append(element("summary",t("已加载 {count} 个工具",{count:tools.length})));
        const list = element("ul","","session-list");
        for (const tool of tools) list.append(element("li",typeof tool === "string" ? tool : tool.name || tool.title || ""));
        details.append(list); card.append(details);
      }
      if (server.toolsError) card.append(sessionStatus(server.toolsError));
      if (state.target.provider === "codex" && ["notLoggedIn","unauthenticated"].includes(server.authStatus)) {
        card.append(button(t("MCP 授权"),"secondary",() => {
          state.confirmLabel = "MCP 授权";
          mutateSession(state,{action:"mcp_authorize",name:server.name},async (result,current) => {
            if (!current) return;
            const url = result?.authorizationUrl;
            if (!url || !/^https?:\/\//.test(url)) throw new Error(t("引擎未返回授权地址"));
            const link = element("a",t("打开授权页面"),"session-authorize-link"); link.href = url; openInNewTab(link); card.append(link,sessionStatus("授权后刷新状态"));
          });
        }));
      }
      area.append(card);
    }
    for (const [key,label] of [["hooks","Hooks"],["plugins","Plugins"],["apps","Apps"]]) {
      if (!(key in (data || {})) && !data?.[`${key}_error`]) continue;
      const card = element("section","","session-status-card"); card.append(element("h3",label));
      if (data[`${key}_error`]) card.append(sessionStatus(data[`${key}_error`]));
      else {
        const value = data[key];
        const entries = key === "hooks" ? (value?.data || []).flatMap(row => row.hooks || []) : key === "plugins" ? (value?.marketplaces || []).flatMap(row => row.plugins || []) : value?.data || value?.apps || [];
        if (!entries.length) card.append(sessionStatus("未报告已加载条目"));
        for (const entry of entries) card.append(element("p",entry.name || entry.displayName || entry.eventName || t("已配置"),"session-hint"));
      }
      area.append(card);
    }
    if (state.target.provider === "codex") {
      state.confirmLabel = "重新加载 MCP";
      sessionFooter(state,"重新加载 MCP",() => mutateSession(state,{action:"mcp_reconnect"},async (_result,current) => {
        if (current) { closeSessionSurfaces(false,true); feedback("MCP 已重新加载"); }
      }));
    }
  }


  function getSessionSurface() {
    return sessionSurface;
  }

  return {
    sessionPending,
    sessionKey,
    sameSession,
    sessionInput,
    getSessionSurface,
    closeSessionSurfaces,
    openSessionMenu,
    openSessionForm,
    draftConfiguration,
    renderNativeSearch,
    searchNativeMessages,
    latestContext,
  };
}
