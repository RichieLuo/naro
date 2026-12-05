// Cross-engine task model routing groups editor, Magpie-style live flow monitor & execution report.
export function createRoutingModule({
  $,
  api,
  button,
  element,
  engines,
  loadModels,
  models,
  notice,
  providers,
  setText,
  t,
  getPaired,
  onConfigChanged,
}) {
  const SVG_NS = "http://www.w3.org/2000/svg";
  const DEFAULT_FLOW_RULE = "__default__";
  const MAX_GROUP_JSON_BYTES = 256 * 1024;
  let configRevision = 0;
  let state = {
    config: {
      active_group_id: null,
      groups: [],
      custom_intents: [],
    },
    presets: [
      {
        id: "compact_context",
        kind: "event",
        event: "compact_context",
        label: "压缩上下文",
        description: "压缩当前会话上下文（/compact），按已知事件直接匹配",
      },
      {
        id: "hard_task",
        kind: "intent",
        event: null,
        label: "难题",
        description: "方案设计、排查根因、需要协调多个文件的改动或制定计划；症状虽短但需要定位根因也归入难题",
      },
      {
        id: "simple_task",
        kind: "intent",
        event: null,
        label: "简单任务",
        description: "快问快答、范围明确且位置清楚的小改动、查资料或运行指定命令",
      },
    ],
    loaded: false,
    saving: false,
    opening: false,
    importing: false,
    saveDirty: false,
    draft: null,
    selectedGroupId: null,
    editingCustomRuleIndex: null,
    monitorKey: "",
    monitorResizeObserver: null,
    collapsedReportTurns: new Set(),
  };

  function makeDefaultGroup(name = "默认路由组", id = "default") {
    return {
      id,
      name,
      split_tasks: false,
      classifier: {provider: null, model: null, timeout_ms: 12000},
      rules: [],
    };
  }

  function cloneGroup(group) {
    return {
      id: group?.id || `group-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
      name: group?.name || "默认路由组",
      split_tasks: group?.split_tasks === true,
      classifier: {
        provider: group?.classifier?.provider ?? null,
        model: group?.classifier?.model ?? null,
        timeout_ms: Number(group?.classifier?.timeout_ms) || 12000,
      },
      rules: Array.isArray(group?.rules) ? group.rules.map(rule => ({...rule})) : [],
    };
  }

  function cloneConfig(config) {
    let groups = Array.isArray(config?.groups) ? config.groups.map(cloneGroup) : [];
    // Back-compat migration if a legacy single-group payload arrives.
    if (!groups.length && (config?.classifier || (Array.isArray(config?.rules) && config.rules.length))) {
      groups = [cloneGroup({
        id: "default",
        name: "默认路由组",
        classifier: config.classifier,
        rules: config.rules,
      })];
    }
    const activeGroupId = config?.active_group_id && groups.some(g => g.id === config.active_group_id)
      ? config.active_group_id
      : null;
    return {
      active_group_id: activeGroupId,
      groups,
      custom_intents: Array.isArray(config?.custom_intents)
        ? config.custom_intents.map(item => ({...item}))
        : [],
    };
  }

  function getConfig() {
    return state.config;
  }

  function findGroup(config, id) {
    if (!id) return null;
    return (config?.groups || []).find(g => g.id === id) || null;
  }

  function resolveSessionRouting(routingMode = "inherit", routingGroupId = null, config = state.config) {
    const mode = routingMode === "off" || routingMode === "group" ? routingMode : "inherit";
    const globalGroup = findGroup(config, config?.active_group_id);
    if (mode === "off") {
      return {active: false, mode, group: null, missingGroupId: null, scopeLabel: "当前已关闭", globalGroup};
    }
    if (mode === "inherit") {
      if (globalGroup) {
        return {active: true, mode, group: globalGroup, missingGroupId: null, scopeLabel: "全局启用", globalGroup};
      }
      return {active: false, mode, group: null, missingGroupId: null, scopeLabel: "跟随全局（已关闭）", globalGroup: null};
    }
    if (routingGroupId) {
      const dedicated = findGroup(config, routingGroupId);
      if (dedicated) {
        return {active: true, mode, group: dedicated, missingGroupId: null, scopeLabel: "本会话专属", globalGroup};
      }
      return {active: true, mode, group: null, missingGroupId: routingGroupId, scopeLabel: "专属组缺失", globalGroup};
    }
    const fallbackGroup = globalGroup || (config?.groups?.[0] ?? null);
    if (fallbackGroup) {
      return {active: true, mode, group: fallbackGroup, missingGroupId: null, scopeLabel: "本会话专属", globalGroup};
    }
    return {active: false, mode, group: null, missingGroupId: null, scopeLabel: "未配置路由组", globalGroup};
  }

  function currentDraftGroup() {
    if (!state.draft) return null;
    if (!state.draft.groups.length) {
      const g = makeDefaultGroup();
      state.draft.groups.push(g);
      state.selectedGroupId = g.id;
    }
    let group = findGroup(state.draft, state.selectedGroupId);
    if (!group) {
      group = findGroup(state.draft, state.draft.active_group_id) || state.draft.groups[0];
      state.selectedGroupId = group.id;
    }
    return group;
  }

  function allAvailableModels() {
    const groups = [];
    for (const provider of providers) {
      const catalog = models.get(provider);
      const list = (catalog?.models || [])
        .filter(item => item && typeof item.id === "string" && item.id.toLowerCase() !== "default")
        .map(item => ({
          provider,
          id: item.id,
          label: item.label || item.id,
          engineLabel: engines[provider]?.label || provider,
        }));
      groups.push({
        provider,
        engineLabel: engines[provider]?.label || provider,
        models: list,
      });
    }
    return groups;
  }

  function modelDisplay(provider, modelId) {
    if (!modelId) return t("默认模型");
    const catalog = models.get(provider);
    const match = catalog?.models?.find(item => item.id === modelId);
    return match?.label || modelId;
  }

  function encodeTarget(provider, model) {
    return provider && model ? `${provider}::${model}` : "";
  }

  function decodeTarget(value) {
    if (!value || !value.includes("::")) return {provider: null, model: null};
    const index = value.indexOf("::");
    return {provider: value.slice(0, index), model: value.slice(index + 2)};
  }

  function firstAvailableTarget() {
    for (const group of allAvailableModels()) {
      if (group.models.length) {
        return {provider: group.provider, model: group.models[0].id};
      }
    }
    return {provider: "codex", model: ""};
  }

  function populateModelSelect(select, selectedProvider, selectedModel, {allowEmpty = false, emptyLabel = "选择模型"} = {}) {
    select.replaceChildren();
    const selectedKey = encodeTarget(selectedProvider, selectedModel);
    if (allowEmpty || !selectedKey) {
      const placeholder = element("option", t(emptyLabel));
      placeholder.value = "";
      placeholder.selected = !selectedKey;
      if (!allowEmpty) {
        placeholder.disabled = true;
        placeholder.dataset.placeholder = "";
      }
      select.append(placeholder);
    }
    let foundSelected = false;
    for (const group of allAvailableModels()) {
      if (!group.models.length) continue;
      const optgroup = document.createElement("optgroup");
      optgroup.label = group.engineLabel;
      for (const item of group.models) {
        const key = encodeTarget(item.provider, item.id);
        const option = element("option", `${group.engineLabel} · ${item.label}`);
        option.value = key;
        if (key === selectedKey) {
          option.selected = true;
          foundSelected = true;
        }
        optgroup.append(option);
      }
      select.append(optgroup);
    }
    if (selectedKey && !foundSelected) {
      const engineLabel = engines[selectedProvider]?.label || selectedProvider;
      const fallback = element("option", `${engineLabel} · ${selectedModel} (${t("当前不可用")})`);
      fallback.value = selectedKey;
      fallback.selected = true;
      select.append(fallback);
    }
  }

  function intentOptionValue(rule) {
    if (rule.preset_id && state.presets.some(p => p.id === rule.preset_id)) {
      return `preset:${rule.preset_id}`;
    }
    if (rule.preset_id && state.draft?.custom_intents?.some(c => c.id === rule.preset_id)) {
      return `custom:${rule.preset_id}`;
    }
    const matchingCustom = state.draft?.custom_intents?.find(c => c.label === rule.label);
    if (matchingCustom) return `custom:${matchingCustom.id}`;
    return "__inline__";
  }

  function renderDialog() {
    const dialog = $("routing-dialog");
    if (!dialog?.open) return;
    const draft = state.draft;
    const noticeEl = $("routing-notice");
    const globalSelect = $("routing-global-group");
    const groupTabs = $("routing-group-tabs");
    const detailHeading = $("routing-detail-heading");
    const groupNameInput = $("routing-group-name");
    const delGroupBtn = $("routing-del-group");
    const classifierSelect = $("routing-classifier-model");
    const timeoutInput = $("routing-timeout");
    const splitTasksInput = $("routing-split-tasks");
    const list = $("routing-rules-list");
    const addBtn = $("routing-add-rule");
    updateTransferButtons();
    if (!draft) {
      list.replaceChildren(element("p", t("正在加载路由配置…"), "model-hint"));
      if (addBtn) addBtn.disabled = true;
      if (splitTasksInput) splitTasksInput.disabled = true;
      return;
    }
    const group = currentDraftGroup();
    if (splitTasksInput) {
      splitTasksInput.disabled = false;
      splitTasksInput.checked = group.split_tasks;
    }
    if (addBtn) addBtn.disabled = false;
    if (delGroupBtn) delGroupBtn.disabled = draft.groups.length <= 1;
    if (detailHeading) {
      setText(detailHeading, `${t("路由组配置")} · ${group.name || group.id}`);
    }

    // Global active group selector
    if (globalSelect) {
      globalSelect.replaceChildren();
      const offOpt = element("option", t("关闭（不全局启用）"));
      offOpt.value = "";
      offOpt.selected = !draft.active_group_id;
      globalSelect.append(offOpt);
      for (const g of draft.groups) {
        const opt = element("option", g.name || g.id);
        opt.value = g.id;
        opt.selected = draft.active_group_id === g.id;
        globalSelect.append(opt);
      }
    }

    // Group switcher tabs
    if (groupTabs) {
      groupTabs.replaceChildren();
      for (const g of draft.groups) {
        const isSelected = g.id === group.id;
        const isGlobal = draft.active_group_id === g.id;
        const label = isGlobal ? `★ ${g.name}` : g.name;
        const tab = button(label, "routing-group-tab" + (isSelected ? " is-selected" : ""), () => {
          state.selectedGroupId = g.id;
          state.editingCustomRuleIndex = null;
          renderDialog();
        });
        tab.setAttribute("role", "tab");
        tab.setAttribute("aria-selected", String(isSelected));
        tab.dataset.groupId = g.id;
        groupTabs.append(tab);
      }
    }

    if (groupNameInput && document.activeElement !== groupNameInput) {
      groupNameInput.value = group.name || "";
    }

    populateModelSelect(classifierSelect, group.classifier.provider, group.classifier.model, {
      allowEmpty: true,
      emptyLabel: "未配置（回退会话默认）",
    });
    if (document.activeElement !== timeoutInput) {
      timeoutInput.value = String(group.classifier.timeout_ms || 12000);
    }

    list.replaceChildren();
    if (!group.rules.length) {
      list.append(element("p", t("当前路由组尚未添加规则。点击「添加规则」开始配置。"), "model-hint"));
    }

    group.rules.forEach((rule, index) => {
      const row = element("div", "", "routing-rule-row");
      row.dataset.ruleIndex = String(index);

      const mainLine = element("div", "", "routing-rule-main");

      const enableToggle = element("input", "", "routing-rule-enabled");
      enableToggle.type = "checkbox";
      enableToggle.checked = rule.enabled !== false;
      enableToggle.setAttribute("aria-label", t("启用此规则"));
      enableToggle.addEventListener("change", () => {
        rule.enabled = enableToggle.checked;
        void saveCurrentGroup();
      });

      const intentSelect = element("select", "", "routing-intent-select");
      intentSelect.setAttribute("aria-label", t("任务或意图"));

      const presetGroup = document.createElement("optgroup");
      presetGroup.label = t("预设任务与事件");
      for (const preset of state.presets) {
        const opt = element("option", t(preset.label));
        opt.value = `preset:${preset.id}`;
        presetGroup.append(opt);
      }
      intentSelect.append(presetGroup);

      if (draft.custom_intents.length) {
        const customGroup = document.createElement("optgroup");
        customGroup.label = t("已保存的自定义意图");
        for (const item of draft.custom_intents) {
          const opt = element("option", item.label);
          opt.value = `custom:${item.id}`;
          customGroup.append(opt);
        }
        intentSelect.append(customGroup);
      }

      const selectedIntent = intentOptionValue(rule);
      if (selectedIntent === "__inline__" && rule.label) {
        const currentOpt = element("option", rule.label);
        currentOpt.value = "__inline__";
        intentSelect.append(currentOpt);
      }
      const newCustomOpt = element("option", t("+ 自定义意图…"));
      newCustomOpt.value = "__new_custom__";
      intentSelect.append(newCustomOpt);
      intentSelect.value = selectedIntent;

      intentSelect.addEventListener("change", () => {
        const val = intentSelect.value;
        if (val === "__new_custom__") {
          state.editingCustomRuleIndex = index;
          renderDialog();
          dialog.querySelector(".routing-custom-label")?.focus();
          return;
        }
        if (val.startsWith("preset:")) {
          const preset = state.presets.find(p => p.id === val.slice(7));
          if (preset) {
            rule.preset_id = preset.id;
            rule.kind = preset.kind;
            rule.event = preset.event || null;
            rule.label = preset.label;
            rule.description = preset.description;
          }
          if (state.editingCustomRuleIndex === index) state.editingCustomRuleIndex = null;
          renderDialog();
          void saveCurrentGroup();
          return;
        }
        if (val.startsWith("custom:")) {
          const custom = draft.custom_intents.find(c => c.id === val.slice(7));
          if (custom) {
            rule.preset_id = custom.id;
            rule.kind = "intent";
            rule.event = null;
            rule.label = custom.label;
            rule.description = custom.description || custom.label;
          }
          if (state.editingCustomRuleIndex === index) state.editingCustomRuleIndex = null;
          renderDialog();
          void saveCurrentGroup();
        }
      });

      const arrow = element("span", "→", "routing-arrow");
      arrow.setAttribute("aria-hidden", "true");

      const modelSelect = element("select", "", "routing-model-select");
      modelSelect.setAttribute("aria-label", t("目标模型"));
      populateModelSelect(modelSelect, rule.provider, rule.model, {
        allowEmpty: false,
        emptyLabel: "选择模型",
      });
      modelSelect.addEventListener("change", () => {
        const decoded = decodeTarget(modelSelect.value);
        if (decoded.provider && decoded.model) {
          rule.provider = decoded.provider;
          rule.model = decoded.model;
          void saveCurrentGroup();
        }
      });

      const removeBtn = button("×", "icon routing-rule-delete", () => {
        group.rules.splice(index, 1);
        if (state.editingCustomRuleIndex === index) state.editingCustomRuleIndex = null;
        renderDialog();
        void saveCurrentGroup();
      });
      removeBtn.setAttribute("aria-label", t("删除规则"));
      removeBtn.title = t("删除规则");

      mainLine.append(enableToggle, intentSelect, arrow, modelSelect, removeBtn);
      row.append(mainLine);

      if (state.editingCustomRuleIndex === index) {
        const editor = element("div", "", "routing-custom-editor");
        const labelInput = element("input", "", "routing-custom-label");
        labelInput.type = "text";
        labelInput.placeholder = t("输入自定义意图名称，例如：前端样式审查");
        labelInput.maxLength = 120;
        const descInput = element("input", "", "routing-custom-desc");
        descInput.type = "text";
        descInput.placeholder = t("可选：补充判断条件（留空则按名称判断）");
        descInput.maxLength = 400;
        const actions = element("div", "", "routing-custom-actions");
        const saveCustomBtn = button(t("保存自定义意图"), "secondary routing-custom-save", () => {
          const label = labelInput.value.trim();
          if (!label) {
            notice(noticeEl, "请输入自定义意图名称。");
            labelInput.focus();
            return;
          }
          const description = descInput.value.trim();
          const customId = `custom-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
          draft.custom_intents.push({id: customId, label, description});
          rule.preset_id = customId;
          rule.kind = "intent";
          rule.event = null;
          rule.label = label;
          rule.description = description || label;
          state.editingCustomRuleIndex = null;
          notice(noticeEl, "");
          renderDialog();
          void saveCurrentGroup();
        });
        const cancelCustomBtn = button(t("取消"), "secondary", () => {
          state.editingCustomRuleIndex = null;
          renderDialog();
        });
        actions.append(saveCustomBtn, cancelCustomBtn);
        editor.append(labelInput, descInput, actions);
        row.append(editor);
      }

      list.append(row);
    });
  }

  function rememberRoutingSettings(payload) {
    if (payload?.config) {
      state.config = cloneConfig(payload.config);
      configRevision += 1;
    }
    if (Array.isArray(payload?.presets) && payload.presets.length) state.presets = payload.presets;
    state.loaded = true;
  }

  async function loadRoutingSettings() {
    if (!getPaired()) return null;
    const revision = ++configRevision;
    try {
      const payload = await api("/routing", undefined, {quiet: true});
      if (revision === configRevision && getPaired()) {
        rememberRoutingSettings(payload);
        onConfigChanged?.();
      }
      return state.config;
    } catch {
      return null;
    }
  }

  function updateTransferButtons() {
    const busy = state.opening || state.saving || state.importing;
    $("routing-import-group").disabled = busy || !state.draft;
    $("routing-export-group").disabled = busy || !findGroup(state.config, state.selectedGroupId);
    $("routing-import-submit").disabled = busy || !$("routing-import-json").value.trim();
  }

  async function importGroup() {
    const dialog = $("routing-import-dialog");
    const input = $("routing-import-json");
    const file = $("routing-import-file");
    const status = $("routing-import-notice");
    const json = input.value;
    if (state.opening || state.saving || state.importing || !json.trim()) return;
    if (new TextEncoder().encode(json).length > MAX_GROUP_JSON_BYTES) {
      notice(status, "路由组 JSON 不能超过 256 KiB。");
      return;
    }
    state.importing = true;
    updateTransferButtons();
    input.readOnly = true;
    file.disabled = true;
    $("routing-import-cancel").disabled = true;
    notice(status, "正在导入…");
    try {
      const {group_id, config} = await api("/routing/import", json);
      rememberRoutingSettings({config});
      state.draft = cloneConfig(state.config);
      state.selectedGroupId = group_id;
      state.editingCustomRuleIndex = null;
      dialog.close();
      renderDialog();
      $("routing-group-tabs")?.querySelector('[aria-selected="true"]')?.focus();
      notice($("routing-notice"), "已导入路由组。全局启用状态未改变。");
      onConfigChanged?.();
    } catch (problem) {
      notice(status, problem.message || "无法导入路由组 JSON。");
    } finally {
      state.importing = false;
      input.readOnly = false;
      file.disabled = false;
      $("routing-import-cancel").disabled = false;
      updateTransferButtons();
    }
  }

  async function exportGroup() {
    const group = findGroup(state.config, state.selectedGroupId);
    if (!group || state.saving) return;
    const status = $("routing-notice");
    try {
      const documentJson = await api("/routing/groups/" + encodeURIComponent(group.id));
      const blob = new Blob([JSON.stringify(documentJson, null, 2) + "\n"], {type: "application/json"});
      const url = URL.createObjectURL(blob);
      const link = element("a");
      link.href = url;
      link.download = "naro-routing-group.json";
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
      notice(status, "已导出路由组 JSON。");
    } catch (problem) {
      notice(status, problem.message || "无法导出路由组 JSON。");
    }
  }

  async function saveGlobalActiveGroup(activeGroupId) {
    const noticeEl = $("routing-notice");
    notice(noticeEl, "");
    try {
      const saved = await api("/routing/global", {active_group_id: activeGroupId || null}, {method: "PATCH"});
      rememberRoutingSettings(saved);
      onConfigChanged?.();
    } catch (problem) {
      notice(noticeEl, problem.message || "无法保存全局路由组设置。");
    }
  }

  async function saveGroup(group) {
    if (!group || !state.draft) return;
    const noticeEl = $("routing-notice");
    if (!String(group.name || "").trim()) {
      notice(noticeEl, "路由组名称不能为空。");
      return;
    }
    if ((group.rules || []).some(r => !String(r.model || "").trim())) {
      notice(noticeEl, "请为每条规则选择目标模型。");
      return;
    }
    if (state.saving) {
      state.saveDirty = true;
      return;
    }
    notice(noticeEl, "");
    state.saving = true;
    state.saveDirty = false;
    updateTransferButtons();
    try {
      const saved = await api(
        "/routing/groups/" + encodeURIComponent(group.id),
        {group: cloneGroup(group), custom_intents: state.draft.custom_intents},
        {method: "PUT"},
      );
      rememberRoutingSettings(saved);
      onConfigChanged?.();
    } catch (problem) {
      notice(noticeEl, problem.message || "无法保存路由组配置。");
    } finally {
      state.saving = false;
      updateTransferButtons();
      if (state.saveDirty) {
        state.saveDirty = false;
        void saveCurrentGroup();
      }
    }
  }

  async function deleteGroupById(groupId) {
    const noticeEl = $("routing-notice");
    notice(noticeEl, "");
    try {
      const saved = await api("/routing/groups/" + encodeURIComponent(groupId), undefined, {method: "DELETE"});
      rememberRoutingSettings(saved);
      onConfigChanged?.();
    } catch (problem) {
      notice(noticeEl, problem.message || "无法删除路由组。");
    }
  }

  async function saveCurrentGroup() {
    const group = currentDraftGroup();
    if (!group) return;
    const noticeEl = $("routing-notice");
    const timeoutInput = $("routing-timeout");
    if (timeoutInput) {
      const timeoutVal = Number.parseInt(timeoutInput.value, 10);
      if (!Number.isFinite(timeoutVal) || timeoutVal < 100 || timeoutVal > 60000) {
        notice(noticeEl, "分类超时需在 100 到 60000 毫秒之间。");
        return;
      }
      group.classifier.timeout_ms = timeoutVal;
    }
    const nameInput = $("routing-group-name");
    if (nameInput) group.name = nameInput.value;
    await saveGroup(group);
  }

  async function openRoutingDialog(preferredGroupId = null) {
    const dialog = $("routing-dialog");
    if (!dialog) return;
    notice($("routing-notice"), "");
    state.editingCustomRuleIndex = null;
    state.selectedGroupId = preferredGroupId || state.config.active_group_id || state.config.groups[0]?.id || null;
    state.opening = true;
    state.draft = state.loaded ? cloneConfig(state.config) : null;
    if (!dialog.open) dialog.showModal();
    renderDialog();
    const modelPromises = providers.map(id => loadModels(id).catch(() => {}));
    try {
      const payload = await api("/routing");
      rememberRoutingSettings(payload);
      state.draft = cloneConfig(state.config);
      if (!state.draft.groups.length) {
        state.draft.groups.push(makeDefaultGroup());
      }
      if (!preferredGroupId || !findGroup(state.draft, preferredGroupId)) {
        state.selectedGroupId = state.draft.active_group_id || state.draft.groups[0]?.id || null;
      } else {
        state.selectedGroupId = preferredGroupId;
      }
      onConfigChanged?.();
      renderDialog();
    } catch (problem) {
      notice($("routing-notice"), problem.message || "无法读取任务路由配置。");
      state.draft = cloneConfig(state.config);
      if (!state.draft.groups.length) state.draft.groups.push(makeDefaultGroup());
      renderDialog();
    } finally {
      state.opening = false;
      updateTransferButtons();
    }
    await Promise.all(modelPromises);
    renderDialog();
  }

  function bindEvents() {
    const dialog = $("routing-dialog");
    if (!dialog) return;
    $("routing-close")?.addEventListener("click", () => dialog.close());
    $("routing-done")?.addEventListener("click", () => dialog.close());
    const importDialog = $("routing-import-dialog");
    const importInput = $("routing-import-json");
    const importFile = $("routing-import-file");
    const importNotice = $("routing-import-notice");
    let fileRead = 0;
    $("routing-import-group").addEventListener("click", () => {
      importInput.value = "";
      importFile.value = "";
      notice(importNotice, "");
      updateTransferButtons();
      importDialog.showModal();
      importInput.focus();
    });
    importDialog.addEventListener("cancel", event => {
      if (state.importing) event.preventDefault();
    });
    importDialog.addEventListener("close", () => { fileRead += 1; });
    importInput.addEventListener("input", () => {
      fileRead += 1;
      notice(importNotice, "");
      updateTransferButtons();
    });
    importFile.addEventListener("change", async () => {
      const revision = ++fileRead;
      const file = importFile.files[0];
      importFile.value = "";
      if (!file) return;
      if (file.size > MAX_GROUP_JSON_BYTES) {
        notice(importNotice, "路由组 JSON 不能超过 256 KiB。");
        return;
      }
      try {
        const json = new TextDecoder("utf-8", {fatal: true}).decode(await file.arrayBuffer());
        if (revision !== fileRead || !importDialog.open || state.importing) return;
        importInput.value = json;
        notice(importNotice, "");
        updateTransferButtons();
      } catch {
        if (revision === fileRead && importDialog.open && !state.importing) {
          notice(importNotice, "无法读取路由组 JSON 文件。");
        }
      }
    });
    $("routing-import-cancel").addEventListener("click", () => importDialog.close());
    $("routing-import-form").addEventListener("submit", event => {
      event.preventDefault();
      void importGroup();
    });
    $("routing-export-group").addEventListener("click", () => void exportGroup());
    $("routing-global-group")?.addEventListener("change", event => {
      if (!state.draft) return;
      state.draft.active_group_id = event.target.value || null;
      renderDialog();
      void saveGlobalActiveGroup(state.draft.active_group_id);
    });
    $("routing-group-name")?.addEventListener("input", event => {
      const group = currentDraftGroup();
      if (!group) return;
      group.name = event.target.value;
      const tab = $("routing-group-tabs")?.querySelector(`[data-group-id="${CSS.escape(group.id)}"]`);
      if (tab) {
        const isGlobal = state.draft?.active_group_id === group.id;
        tab.textContent = isGlobal ? `★ ${group.name || group.id}` : (group.name || group.id);
      }
      const globalOpt = $("routing-global-group")?.querySelector(`option[value="${CSS.escape(group.id)}"]`);
      if (globalOpt) globalOpt.textContent = group.name || group.id;
      const detailHeading = $("routing-detail-heading");
      if (detailHeading) setText(detailHeading, `${t("路由组配置")} · ${group.name || group.id}`);
    });
    $("routing-group-name")?.addEventListener("change", () => {
      void saveCurrentGroup();
    });
    $("routing-add-group")?.addEventListener("click", () => {
      if (!state.draft) return;
      const num = state.draft.groups.length + 1;
      const newGroup = makeDefaultGroup(
        `路由组 ${num}`,
        `group-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
      );
      state.draft.groups.push(newGroup);
      state.selectedGroupId = newGroup.id;
      state.editingCustomRuleIndex = null;
      renderDialog();
      $("routing-group-name")?.focus();
      void saveGroup(newGroup);
    });
    $("routing-dup-group")?.addEventListener("click", () => {
      if (!state.draft) return;
      const group = currentDraftGroup();
      if (!group) return;
      const copy = cloneGroup(group);
      copy.id = `group-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
      copy.name = `${group.name} 副本`;
      copy.rules = copy.rules.map(r => ({
        ...r,
        id: `rule-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
      }));
      state.draft.groups.push(copy);
      state.selectedGroupId = copy.id;
      state.editingCustomRuleIndex = null;
      renderDialog();
      void saveGroup(copy);
    });
    $("routing-del-group")?.addEventListener("click", () => {
      if (!state.draft || state.draft.groups.length <= 1) return;
      const group = currentDraftGroup();
      if (!group) return;
      const idx = state.draft.groups.findIndex(g => g.id === group.id);
      if (idx < 0) return;
      state.draft.groups.splice(idx, 1);
      if (state.draft.active_group_id === group.id) state.draft.active_group_id = null;
      const next = state.draft.groups[Math.min(idx, state.draft.groups.length - 1)];
      state.selectedGroupId = next?.id || null;
      state.editingCustomRuleIndex = null;
      renderDialog();
      void deleteGroupById(group.id);
    });
    $("routing-classifier-model")?.addEventListener("change", event => {
      const group = currentDraftGroup();
      if (!group) return;
      const decoded = decodeTarget(event.target.value);
      group.classifier.provider = decoded.provider;
      group.classifier.model = decoded.model;
      void saveCurrentGroup();
    });
    $("routing-timeout")?.addEventListener("change", event => {
      const group = currentDraftGroup();
      if (!group) return;
      const value = Number.parseInt(event.target.value, 10);
      if (Number.isFinite(value)) group.classifier.timeout_ms = value;
      void saveCurrentGroup();
    });
    $("routing-split-tasks")?.addEventListener("change", event => {
      const group = currentDraftGroup();
      if (!group) return;
      group.split_tasks = event.target.checked;
      void saveCurrentGroup();
    });
    $("routing-add-rule")?.addEventListener("click", () => {
      const group = currentDraftGroup();
      if (!group) return;
      const usedPresets = new Set(group.rules.map(r => r.preset_id).filter(Boolean));
      const nextPreset = state.presets.find(p => !usedPresets.has(p.id)) || state.presets[1] || state.presets[0];
      const target = firstAvailableTarget();
      group.rules.push({
        id: `rule-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
        kind: nextPreset.kind,
        event: nextPreset.event || null,
        preset_id: nextPreset.id,
        label: nextPreset.label,
        description: nextPreset.description,
        provider: target.provider,
        model: target.model,
        enabled: true,
      });
      renderDialog();
      if (target.model) void saveCurrentGroup();
    });
    $("routing-form")?.addEventListener("submit", async event => {
      event.preventDefault();
      await saveCurrentGroup();
    });
  }

  function formatRoutingBadge(routing) {
    if (!routing || !routing.enabled) return null;
    const providerLabel = engines[routing.selected_provider]?.label || routing.selected_provider;
    const modelLabel = routing.selected_model ? modelDisplay(routing.selected_provider, routing.selected_model) : "";
    const targetText = modelLabel ? `${providerLabel} · ${modelLabel}` : providerLabel;
    const groupPrefix = routing.group_name ? `[${routing.group_name}] ` : "";
    const isMatched = routing.outcome === "matched" || routing.outcome === "direct_event";
    if (routing.outcome === "matched") {
      return {
        isFallback: false,
        text: `${groupPrefix}${t("路由命中")}：${routing.rule_label || ""} → ${targetText}`,
        title: routing.classifier_duration_ms ? `${t("意图判断耗时")} ${routing.classifier_duration_ms}ms` : "",
      };
    }
    if (routing.outcome === "direct_event") {
      return {
        isFallback: false,
        text: `${groupPrefix}${t("事件命中")}：${routing.rule_label || t("压缩上下文")} → ${targetText}`,
        title: t("按已知事件直接匹配"),
      };
    }
    const reasonMap = {
      no_match: t("未匹配规则"),
      classifier_timeout: t("分类超时"),
      classifier_error: t("分类失败"),
      target_unavailable: t("目标不可用"),
      no_candidate_rules: t("未配置规则"),
      classifier_not_configured: t("未配置判断模型"),
      group_not_found: t("路由组不存在"),
    };
    const reason = reasonMap[routing.outcome] || t("已回退");
    return {
      isFallback: !isMatched,
      text: `${groupPrefix}${t("路由回退")}（${reason}）→ ${targetText}`,
      title: routing.fallback_reason || "",
    };
  }

  function ruleShortLabel(decision) {
    if (!decision) return t("默认回退");
    if (decision.outcome === "matched") return `意图 · ${decision.rule_label || t("规则")}`;
    if (decision.outcome === "direct_event") return `事件 · ${decision.rule_label || t("压缩上下文")}`;
    const map = {
      no_match: "默认回退（未匹配）",
      classifier_timeout: "默认回退（分类超时）",
      classifier_error: "默认回退（分类失败）",
      target_unavailable: "默认回退（目标不可用）",
      no_candidate_rules: "默认回退（无规则）",
      classifier_not_configured: "默认回退（未配分类器）",
      group_not_found: "默认回退（路由组不存在）",
    };
    return map[decision.outcome] || "默认回退";
  }

  function excerpt(text, max = 32) {
    const clean = String(text || "").replace(/\s+/g, " ").trim();
    if (clean.length <= max) return clean;
    return clean.slice(0, max - 1) + "…";
  }

  function hasRoutingMonitor(view) {
    return Boolean(resolveSessionRouting(view.routingMode, view.routingGroupId).group)
      || !routingTurns(view).next().done;
  }

  function* routingTurns(view) {
    const savedSeqs = new Set(view.snapshot?.saved_turn_seqs || []);
    for (let i = 0; i < (view.messages || []).length; i++) {
      const entry = view.messages[i];
      if (entry.turn_seq && savedSeqs.has(entry.turn_seq)) continue;
      if (entry.role !== "user") continue;
      const next = view.messages[i + 1]?.role === "assistant" ? view.messages[i + 1] : null;
      const decision = next?.routing || entry.routing;
      if (!decision?.enabled) continue;
      yield {
        task: entry.text || "",
        decision,
        clientMessageId: entry.client_message_id,
        running: false,
        failed: false,
      };
    }
    const snap = view.snapshot;
    if (!snap) return;
    const liveRunning = snap.status === "running";
    const liveFailed = snap.status === "failed";
    const followUps = snap.follow_ups || [];
    const lastSentFollowUp = followUps.findLastIndex(f => f.delivery === "sent");
    const hasSentFollowUps = lastSentFollowUp >= 0;
    const initDecision = snap.initial_routing || (!hasSentFollowUps ? snap.routing : null);
    if (initDecision?.enabled) {
      yield {
        task: snap.prompt || "",
        decision: initDecision,
        clientMessageId: snap.client_message_id,
        running: liveRunning && !hasSentFollowUps,
        failed: liveFailed && !hasSentFollowUps,
      };
    }
    for (const [index, followUp] of followUps.entries()) {
      if (!followUp.routing?.enabled) continue;
      const isLastSent = index === lastSentFollowUp;
      yield {
        task: followUp.prompt || "",
        decision: followUp.routing,
        clientMessageId: followUp.client_message_id,
        running: liveRunning && isLastSent,
        failed: liveFailed && isLastSent,
      };
    }
  }

  function flowRoutes(row, running) {
    const decision = row.decision;
    if (decision.tasks?.length) {
      const status = running ? "running" : "complete";
      return decision.tasks.filter(task => task.status === status);
    }
    if (row.running !== running || row.failed) return [];
    return [{...decision, provider: decision.selected_provider, model: decision.selected_model}];
  }

  function flowRuleKey(route) {
    return (route.outcome === "matched" || route.outcome === "direct_event") && route.rule_id
      ? route.rule_id : DEFAULT_FLOW_RULE;
  }

  function layoutStageWires(stage, isLive, isCompleted) {
    if (!stage) return;
    const wiresSvg = stage.querySelector(".rt-wires");
    const skySvg = stage.querySelector(".rt-sky");
    const srcEl = stage.querySelector(".rt-src");
    const hubEl = stage.querySelector(".rt-hub");
    const rowEls = [...stage.querySelectorAll(".rt-accts > li")];
    if (!wiresSvg || !srcEl || !hubEl || !rowEls.length) return;
    const r = stage.getBoundingClientRect();
    if (!r.width || !r.height) return;
    const box = el => {
      const b = el.getBoundingClientRect();
      return {
        l: b.left - r.left,
        r: b.right - r.left,
        t: b.top - r.top,
        b: b.bottom - r.top,
        cx: (b.left + b.right) / 2 - r.left,
        cy: (b.top + b.bottom) / 2 - r.top,
      };
    };
    wiresSvg.setAttribute("viewBox", `0 0 ${r.width} ${r.height}`);
    if (skySvg) skySvg.setAttribute("viewBox", `0 0 ${r.width} ${r.height}`);
    wiresSvg.replaceChildren();
    if (skySvg) skySvg.replaceChildren();

    const s = box(srcEl);
    const h = box(hubEl);
    const srcD = h.l > s.r
      ? `M${s.r} ${s.cy} L${h.l} ${h.cy}`
      : `M${s.cx} ${s.b} L${h.cx} ${h.t}`;
    const srcPath = document.createElementNS(SVG_NS, "path");
    srcPath.setAttribute("d", srcD);
    if (isLive) srcPath.classList.add("live");
    else if (isCompleted) srcPath.classList.add("done");
    wiresSvg.append(srcPath);

    const activeBranches = [];
    const orderedRows = [...rowEls.filter(row => !row.classList.contains("on")),
      ...rowEls.filter(row => row.classList.contains("on"))];
    for (const rowEl of orderedRows) {
      const b = box(rowEl);
      let d;
      if (b.l > h.r) {
        const m = (h.r + b.l) / 2;
        d = `M${h.r} ${h.cy} C${m} ${h.cy} ${m} ${b.cy} ${b.l} ${b.cy}`;
      } else {
        const lx = Math.max(8, b.l - 14);
        d = `M${h.cx} ${h.b} C${h.cx} ${h.b + 24} ${lx} ${h.b + 2} ${lx} ${h.b + 26} L${lx} ${b.cy - 10} Q${lx} ${b.cy} ${b.l} ${b.cy}`;
      }
      const p = document.createElementNS(SVG_NS, "path");
      p.setAttribute("d", d);
      p.setAttribute("data-rule-row", rowEl.dataset.ruleRow);
      if (rowEl.classList.contains("on")) {
        if (isLive) p.classList.add("live");
        else if (isCompleted) p.classList.add("done");
        activeBranches.push(d);
      }
      wiresSvg.append(p);
    }

    // Animated signal dot traveling along active path when live!
    if (skySvg && isLive) {
      for (const wire of activeBranches.length ? activeBranches : [srcD]) {
        const circle = document.createElementNS(SVG_NS, "circle");
        circle.setAttribute("r", "4");
        circle.setAttribute("class", "pkt");
        const anim = document.createElementNS(SVG_NS, "animateMotion");
        anim.setAttribute("dur", activeBranches.length ? "1.6s" : "0.9s");
        anim.setAttribute("repeatCount", "indefinite");
        anim.setAttribute("path", wire);
        circle.append(anim);
        skySvg.append(circle);
      }
    }
  }

  function renderRoutingMonitor(container, {view, defaultProvider, defaultModel, pendingPrompt = "", onConfigure}) {
    const resolved = resolveSessionRouting(view.routingMode, view.routingGroupId);
    const reportRows = Array.from(routingTurns(view), (row, index) => ({...row, turnIndex: index + 1}));

    const snap = view.snapshot;
    const isClassifying = resolved.active && (
      view.sending
      || (snap?.status === "running" && snap?.activity === "正在判断任务路由")
    );
    const activeRunningTurn = [...reportRows].reverse().find(r => r.running) || null;
    const latestTurn = reportRows[reportRows.length - 1] || null;
    const currentTurn = activeRunningTurn || latestTurn;
    const hasTools = snap?.status === "running" && (
      (snap.work?.steps?.length || 0) > 0
      || (snap.follow_ups || []).some(f => (f.work?.steps?.length || 0) > 0)
    );
    const phase = isClassifying
      ? "classifying"
      : activeRunningTurn
        ? (hasTools ? "tool" : "running")
        : latestTurn
          ? "completed"
          : "idle";

    const group = resolved.group;
    const groupName = group?.name || latestTurn?.decision?.group_name || t("路由组");
    const scope = t(group ? (resolved.mode === "group" ? "本会话" : "全局")
      : (resolved.mode === "off" ? "已关闭" : "历史"));
    const activeRoutes = currentTurn && !isClassifying ? flowRoutes(currentTurn, currentTurn.running) : [];
    const activeRoute = activeRoutes[0];
    const completedRoutes = reportRows.flatMap(row => flowRoutes(row, false));
    const activeTask = isClassifying
      ? (pendingPrompt || snap?.follow_ups?.at(-1)?.prompt || snap?.prompt || "")
      : ((activeRunningTurn && activeRoutes.length === 1 && activeRoute.task) || currentTurn?.task || "");

    const signature = JSON.stringify([
      view.sessionId,
      phase,
      group?.id,
      groupName,
      scope,
      defaultProvider,
      defaultModel,
      activeTask,
      group?.rules?.map(r => [r.id, r.enabled, r.label, r.provider, r.model]),
      reportRows.map(r => [r.turnIndex, r.clientMessageId, r.running, r.failed, r.decision.outcome, r.decision.rule_id, r.decision.selected_provider, r.decision.selected_model, r.decision.classifier_duration_ms, r.decision.tasks]),
    ]);
    if (state.monitorKey === signature) return;
    state.monitorKey = signature;

    container.replaceChildren();
    container.dataset.phase = phase;

    // Minimal header bar
    const header = element("div", "", "rt-monitor-head");
    const headLeft = element("div", "", "rt-monitor-title");
    const dot = element("span", "", `rt-status-dot is-${phase}`);
    const titleText = element("strong", groupName);
    const scopePill = element("span", scope, "rt-scope-pill");
    headLeft.append(dot, titleText, scopePill);
    header.append(headLeft);
    if (onConfigure) {
      header.append(button(t("配置"), "rt-mini-btn", () => onConfigure(group?.id || null)));
    }
    container.append(header);

    // Build rows (Row 0 = Default fallback, Rows 1.. = enabled rules)
    const rows = [];
    function addRow(key, provider, model, triggerLabel, description = "") {
      const routes = activeRoutes.filter(route => flowRuleKey(route) === key);
      if (routes.length) {
        provider = routes[0].provider;
        model = routes[0].reported_model || routes[0].model;
      }
      rows.push({
        key,
        model: modelDisplay(provider, model),
        providerLabel: engines[provider]?.label || provider,
        triggerLabel,
        description,
        activeCount: routes.length,
        completedHits: completedRoutes.filter(route => flowRuleKey(route) === key).length,
      });
    }
    addRow(DEFAULT_FLOW_RULE, defaultProvider, defaultModel, t("默认 · 规则都不匹配时用它"),
      t("当没有规则匹配、分类超时/失败或目标模型不可用时，自动回退到会话默认引擎与模型。"));

    if (group) {
      for (const rule of (group.rules || []).filter(r => r.enabled !== false)) {
        const prefix = rule.kind === "event" ? "事件" : "意图";
        addRow(rule.id, rule.provider, rule.model, `${prefix} · ${rule.label}`, rule.description);
      }
    }
    for (const route of activeRoutes) {
      const key = flowRuleKey(route);
      if (rows.some(row => row.key === key)) continue;
      const prefix = route.outcome === "direct_event" ? "事件" : "意图";
      addRow(key, route.provider, route.model, `${prefix} · ${route.rule_label || t("规则")}`);
    }

    const isLive = phase === "classifying" || phase === "running" || phase === "tool";

    // Magpie-style 3-column flow stage
    const stage = element("div", "", "rt-stage");
    const wiresSvg = document.createElementNS(SVG_NS, "svg");
    wiresSvg.setAttribute("class", "rt-wires");
    wiresSvg.setAttribute("aria-hidden", "true");
    const skySvg = document.createElementNS(SVG_NS, "svg");
    skySvg.setAttribute("class", "rt-sky");
    skySvg.setAttribute("aria-hidden", "true");

    // Left source node
    const srcNode = element("div", "", "rt-node rt-src" + (isLive ? " is-live" : ""));
    const srcSubText = phase === "classifying"
      ? t("新一轮")
      : phase === "running"
        ? t("新一轮")
        : phase === "tool"
          ? t("工具 · 同轮")
          : phase === "completed"
            ? t("已返回结果")
            : t("等待输入");
    srcNode.append(
      element("b", t("Naro 会话")),
      element("small", srcSubText),
    );
    if (activeTask) {
      const taskChip = element("span", excerpt(activeTask, 14), "rt-src-task");
      taskChip.title = activeTask;
      srcNode.append(taskChip);
    }

    // Center Hub node
    const hubNode = element("div", "", "rt-node rt-hub" + (isLive ? " is-live" : ""));
    let hubPillText = t("规则就绪");
    if (phase === "classifying") hubPillText = t("分类中...");
    else if (isLive && activeRoutes.length > 1) hubPillText = t("并行 {count} 项", {count: activeRoutes.length});
    else if (phase === "completed" && currentTurn?.decision.tasks?.length) {
      hubPillText = t("完成 {count} 项", {count: activeRoutes.length});
    }
    else if (phase === "tool") hubPillText = t("同轮工具");
    else if (activeRoute) {
      if (activeRoute.outcome === "direct_event") hubPillText = t("事件命中");
      else if (activeRoute.outcome === "matched") {
        const ruleNum = Math.max(1, rows.findIndex(row => row.activeCount > 0));
        hubPillText = phase === "completed" ? `✓ 规则 ${ruleNum}` : `规则 ${ruleNum}`;
      } else {
        hubPillText = t("默认回退");
      }
    }
    hubNode.append(
      element("b", t("Naro 路由")),
      element("small", groupName),
      element("i", hubPillText),
    );

    // Right stacked rule cards
    const listEl = element("ol", "", "rt-accts");
    for (const row of rows) {
      const active = row.activeCount > 0;
      const li = element("li", "", active ? "on" : (row.completedHits > 0 ? "done" : ""));
      li.dataset.ruleRow = row.key;
      const indicator = element("span", "", "rt-dot");
      const main = element("div", "", "rt-model-cell");
      main.append(
        element("strong", row.model, "rt-model-name"),
        element("span", row.providerLabel, "rt-provider-name"),
      );
      const triggerText = isLive && row.activeCount > 1
        ? `×${row.activeCount} · ${row.triggerLabel}`
        : row.completedHits > 0 ? `${row.triggerLabel} · ✓${row.completedHits}` : row.triggerLabel;
      const trig = element("em", triggerText, "rt-trigger");
      li.append(indicator, main, trig);
      if (row.description) {
        li.append(element("small", row.description, "rt-desc"));
        li.addEventListener("click", () => {
          li.classList.toggle("open");
          requestAnimationFrame(() => layoutStageWires(stage, isLive, phase === "completed"));
        });
      }
      if (active && isLive) {
        const tag = element("span", t("执行中"), "rt-tag");
        li.append(tag);
      } else if (active && phase === "completed") {
        const tag = element("span", t("✓ 已完成"), "rt-tag is-done");
        li.append(tag);
      }
      listEl.append(li);
    }

    stage.append(wiresSvg, srcNode, hubNode, listEl, skySvg);
    container.append(stage);

    // Compact execution report
    if (reportRows.length) {
      const report = element("div", "", "rt-report");
      const ul = element("ul", "", "rt-report-list");
      for (const row of reportRows.slice(-8)) {
        const taskCount = row.decision.tasks?.length || 0;
        const isMatched = taskCount > 0 || row.decision.outcome === "matched" || row.decision.outcome === "direct_event";
        const li = element("li", "", "rt-report-item");
        const details = taskCount ? element("details", "", "rt-report-group") : null;
        const summary = details ? element("summary", "", "rt-report-summary") : li;
        const stateClass = row.running ? "is-running" : (row.failed ? "is-failed" : (isMatched ? "is-done" : "is-fallback"));
        const stateText = row.running ? t("执行中") : (row.failed ? t("失败") : (isMatched ? t("已完成") : t("已回退")));
        const target = `${engines[row.decision.selected_provider]?.label || row.decision.selected_provider} · ${modelDisplay(row.decision.selected_provider, row.decision.selected_model)}`;
        const timing = row.decision.classifier_duration_ms != null
          ? `${(row.decision.classifier_duration_ms / 1000).toFixed(1)}s`
          : "";
        const route = taskCount ? t("{count} 个子任务", {count: taskCount}) : `${ruleShortLabel(row.decision)} → ${target}`;
        summary.append(
          element("span", `#${row.turnIndex}`, "rt-rep-idx"),
          element("span", stateText, `rt-rep-badge ${stateClass}`),
          element("span", route, "rt-rep-route"),
        );
        if (timing) summary.append(element("span", timing, "rt-rep-time"));
        if (details) {
          const key = JSON.stringify([view.sessionId || snap?.conversation_id || null, row.clientMessageId ?? row.turnIndex]);
          details.open = !state.collapsedReportTurns.has(key);
          summary.title = row.task;
          summary.addEventListener("click", () => {
            if (details.open) state.collapsedReportTurns.add(key);
            else state.collapsedReportTurns.delete(key);
          });
          details.append(summary);
          const tasks = element("ul", "", "rt-report-list rt-report-tasks");
          for (const [index, task] of row.decision.tasks.entries()) {
            const [label, statusClass] = {
              running: ["执行中", "is-running"],
              complete: ["已完成", "is-done"],
              failed: ["失败", "is-failed"],
              interrupted: ["已停止", "is-fallback"],
              blocked: ["前置任务未完成", "is-failed"],
            }[task.status] || ["待执行", "is-fallback"];
            const item = element("li", "", "rt-report-task");
            const rule = task.rule_label || t("默认模型");
            const provider = engines[task.provider]?.label || task.provider;
            const model = modelDisplay(task.provider, task.reported_model || task.model);
            const taskText = element("span", `#${index + 1} ${excerpt(task.task, 100)}`, "rt-rep-task");
            taskText.title = task.task;
            const routeText = element("span", `${rule} → ${provider} · ${model}`, "rt-rep-route");
            routeText.title = task.fallback_reason || "";
            item.append(element("span", t(label), `rt-rep-badge ${statusClass}`), taskText, routeText);
            if (task.depends_on?.length) {
              const prerequisites = task.depends_on.map(number => `#${number}`).join(", ");
              item.append(element("span", `${t("依赖")} ${prerequisites}`, "rt-rep-route"));
            }
            tasks.append(item);
          }
          details.append(tasks);
          li.append(details);
        }
        ul.append(li);
      }
      report.append(ul);
      container.append(report);
    }

    // Layout SVG Bezier wires immediately + after paint + on resize
    if (state.monitorResizeObserver) {
      state.monitorResizeObserver.disconnect();
      state.monitorResizeObserver = null;
    }
    const draw = () => layoutStageWires(stage, isLive, phase === "completed");
    draw();
    requestAnimationFrame(draw);
    if (typeof ResizeObserver !== "undefined") {
      state.monitorResizeObserver = new ResizeObserver(draw);
      state.monitorResizeObserver.observe(stage);
    }
  }

  return {
    bindEvents,
    getConfig,
    resolveSessionRouting,
    loadRoutingSettings,
    openRoutingDialog,
    formatRoutingBadge,
    hasRoutingMonitor,
    renderRoutingMonitor,
    onCatalogChanged() {
      renderDialog();
      state.monitorKey = "";
    },
  };
}
