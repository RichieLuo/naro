// Cross-engine task model routing editor & turn routing badge formatting.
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
}) {
  let state = {
    config: {
      classifier: {provider: null, model: null, timeout_ms: 12000},
      rules: [],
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
    loading: false,
    saving: false,
    draft: null,
    editingCustomRuleIndex: null,
  };

  function cloneConfig(config) {
    return {
      classifier: {
        provider: config?.classifier?.provider ?? null,
        model: config?.classifier?.model ?? null,
        timeout_ms: Number(config?.classifier?.timeout_ms) || 12000,
      },
      rules: Array.isArray(config?.rules) ? config.rules.map(rule => ({...rule})) : [],
      custom_intents: Array.isArray(config?.custom_intents)
        ? config.custom_intents.map(item => ({...item}))
        : [],
    };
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
      if (!allowEmpty) placeholder.disabled = true;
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
    const classifierSelect = $("routing-classifier-model");
    const timeoutInput = $("routing-timeout");
    const list = $("routing-rules-list");
    const saveBtn = $("routing-save");
    const addBtn = $("routing-add-rule");
    if (!draft) {
      list.replaceChildren(element("p", t("正在加载路由配置…"), "model-hint"));
      saveBtn.disabled = true;
      addBtn.disabled = true;
      return;
    }
    saveBtn.disabled = state.saving;
    addBtn.disabled = state.saving;

    populateModelSelect(classifierSelect, draft.classifier.provider, draft.classifier.model, {
      allowEmpty: true,
      emptyLabel: "未配置（回退会话默认）",
    });
    if (document.activeElement !== timeoutInput) {
      timeoutInput.value = String(draft.classifier.timeout_ms || 12000);
    }

    list.replaceChildren();
    if (!draft.rules.length) {
      list.append(element("p", t("尚未添加路由规则。点击「添加规则」开始配置。"), "model-hint"));
    }

    draft.rules.forEach((rule, index) => {
      const row = element("div", "", "routing-rule-row");
      row.dataset.ruleIndex = String(index);

      const mainLine = element("div", "", "routing-rule-main");

      // Enable checkbox
      const enableToggle = element("input", "", "routing-rule-enabled");
      enableToggle.type = "checkbox";
      enableToggle.checked = rule.enabled !== false;
      enableToggle.setAttribute("aria-label", t("启用此规则"));
      enableToggle.addEventListener("change", () => {
        rule.enabled = enableToggle.checked;
      });

      // Left: Task or Intent selector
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
        }
      });

      const arrow = element("span", "→", "routing-arrow");
      arrow.setAttribute("aria-hidden", "true");

      // Right: Aggregated cross-engine model selector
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
        }
      });

      const removeBtn = button("×", "icon routing-rule-delete", () => {
        draft.rules.splice(index, 1);
        if (state.editingCustomRuleIndex === index) state.editingCustomRuleIndex = null;
        renderDialog();
      });
      removeBtn.setAttribute("aria-label", t("删除规则"));
      removeBtn.title = t("删除规则");

      mainLine.append(enableToggle, intentSelect, arrow, modelSelect, removeBtn);
      row.append(mainLine);

      // Inline custom intent creator when chosen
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

  async function loadRoutingSettings() {
    if (!getPaired()) return null;
    state.loading = true;
    try {
      const payload = await api("/routing", undefined, {quiet: true});
      if (payload?.config) state.config = cloneConfig(payload.config);
      if (Array.isArray(payload?.presets) && payload.presets.length) state.presets = payload.presets;
      state.loaded = true;
      return state.config;
    } catch {
      return null;
    } finally {
      state.loading = false;
    }
  }

  async function openRoutingDialog() {
    const dialog = $("routing-dialog");
    if (!dialog) return;
    notice($("routing-notice"), "");
    state.editingCustomRuleIndex = null;
    state.draft = state.loaded ? cloneConfig(state.config) : null;
    if (!dialog.open) dialog.showModal();
    renderDialog();
    // Ensure all 3 engines' model catalogs are loaded for the aggregated dropdown.
    const modelPromises = providers.map(id => loadModels(id).catch(() => {}));
    try {
      const payload = await api("/routing");
      if (payload?.config) state.config = cloneConfig(payload.config);
      if (Array.isArray(payload?.presets) && payload.presets.length) state.presets = payload.presets;
      state.loaded = true;
      state.draft = cloneConfig(state.config);
      renderDialog();
    } catch (problem) {
      notice($("routing-notice"), problem.message || "无法读取任务路由配置。");
      state.draft = cloneConfig(state.config);
      renderDialog();
    }
    await Promise.all(modelPromises);
    renderDialog();
  }

  function bindEvents() {
    const dialog = $("routing-dialog");
    if (!dialog) return;
    $("routing-close")?.addEventListener("click", () => dialog.close());
    $("routing-cancel")?.addEventListener("click", () => dialog.close());
    $("routing-classifier-model")?.addEventListener("change", event => {
      if (!state.draft) return;
      const decoded = decodeTarget(event.target.value);
      state.draft.classifier.provider = decoded.provider;
      state.draft.classifier.model = decoded.model;
    });
    $("routing-timeout")?.addEventListener("change", event => {
      if (!state.draft) return;
      const value = Number.parseInt(event.target.value, 10);
      if (Number.isFinite(value)) state.draft.classifier.timeout_ms = value;
    });
    $("routing-add-rule")?.addEventListener("click", () => {
      if (!state.draft) return;
      const usedPresets = new Set(state.draft.rules.map(r => r.preset_id).filter(Boolean));
      const nextPreset = state.presets.find(p => !usedPresets.has(p.id)) || state.presets[1] || state.presets[0];
      const target = firstAvailableTarget();
      state.draft.rules.push({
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
    });
    $("routing-form")?.addEventListener("submit", async event => {
      event.preventDefault();
      if (!state.draft || state.saving) return;
      const noticeEl = $("routing-notice");
      notice(noticeEl, "");
      const timeoutVal = Number.parseInt($("routing-timeout").value, 10);
      if (Number.isFinite(timeoutVal)) state.draft.classifier.timeout_ms = timeoutVal;
      state.saving = true;
      renderDialog();
      try {
        const saved = await api("/routing", state.draft);
        if (saved?.config) state.config = cloneConfig(saved.config);
        if (Array.isArray(saved?.presets) && saved.presets.length) state.presets = saved.presets;
        state.loaded = true;
        state.draft = cloneConfig(state.config);
        dialog.close();
      } catch (problem) {
        notice(noticeEl, problem.message || "无法保存任务路由规则。");
      } finally {
        state.saving = false;
        renderDialog();
      }
    });
  }

  function formatRoutingBadge(routing) {
    if (!routing || !routing.enabled) return null;
    const providerLabel = engines[routing.selected_provider]?.label || routing.selected_provider;
    const modelLabel = routing.selected_model
      ? (models.get(routing.selected_provider)?.models?.find(m => m.id === routing.selected_model)?.label || routing.selected_model)
      : "";
    const targetText = [providerLabel, modelLabel].filter(Boolean).join(" · ");
    let prefix = "";
    let isFallback = false;
    if (routing.outcome === "matched") {
      prefix = t("路由命中：{rule}", {rule: routing.rule_label || routing.rule_id || ""});
    } else if (routing.outcome === "direct_event") {
      prefix = t("事件命中：{rule}", {rule: routing.rule_label || t("压缩上下文")});
    } else {
      isFallback = true;
      const reasonMap = {
        no_match: t("未匹配规则"),
        classifier_timeout: t("分类超时"),
        classifier_error: t("分类失败"),
        target_unavailable: t("目标不可用"),
        no_candidate_rules: t("未配置规则"),
        classifier_not_configured: t("未配置判断模型"),
      };
      const reason = reasonMap[routing.outcome] || t("回退默认");
      prefix = t("路由回退（{reason}）", {reason});
    }
    const text = targetText ? `${prefix} → ${targetText}` : prefix;
    const details = [];
    if (routing.classifier_provider) {
      const cEngine = engines[routing.classifier_provider]?.label || routing.classifier_provider;
      details.push(t("判断模型：{model}", {model: [cEngine, routing.classifier_model].filter(Boolean).join(" · ")}));
    }
    if (Number.isFinite(routing.classifier_duration_ms)) {
      details.push(t("分类耗时：{ms}ms", {ms: String(routing.classifier_duration_ms)}));
    }
    if (routing.fallback_reason) details.push(routing.fallback_reason);
    return {text, title: details.join(" · "), isFallback};
  }

  return {
    bindEvents,
    formatRoutingBadge,
    getConfig: () => state.config,
    loadRoutingSettings,
    onCatalogChanged: () => renderDialog(),
    openRoutingDialog,
  };
}
