// Model catalog cache, model/effort/permission selection & composer settings panels.
export function createModelsModule({
  $,
  activeRunProviderOf,
  activeTargetProvider,
  api,
  bindDropdown,
  button,
  composerNotice,
  composerSettings,
  createDropdown,
  showEffortText,
  element,
  engines,
  isNewView,
  teamEngineLocked,
  modelCatalogKey,
  modelPreferenceKey,
  defaultSessionModelKey,
  notice,
  onCatalogChanged,
  onOpenRouting,
  onChangeRouting,
  getRoutingConfig,
  resolveSessionRouting,
  providers,
  getAvailableProviders,
  renderControls,
  renderRun,
  selectTargetProvider,
  sessionSpeedKey,
  sessionEffortKey,
  setText,
  setProviderLogo,
  t,
  getView,
  getPaired,
  getLanguage,
}) {
  const models = new Map();
  const modelRequests = new Map();
  const modelLoading = new Set();
  const modelChecked = new Set();
  const modelRetryAt = new Map();
  const modelRetryDelay = 30_000;
  const modelErrors = new Map();
  let modelPanelKey = "";
  let permissionPanelKey = "";
  let defaultPanelKey = "";
  let defaultPickerEngine = null;
  const defaultTrigger = $("default-session-model");
  const defaultPanel = $("default-session-model-panel");
  let permissionWrite = Promise.resolve();

  const grokEffortOrder = new Map(["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra", "ultracode"]
    .map((id, index) => [id, index]));

  function modelCatalog(value, provider) {
    const catalog = Array.isArray(value) ? {models: value} : value;
    if (!Array.isArray(catalog?.models) ||
        !catalog.models.every(model => model && typeof model.id === "string")) return null;
    if (provider !== "grok") return catalog;
    const rank = choice => grokEffortOrder.get(choice?.id) ?? grokEffortOrder.size;
    return {...catalog, models: catalog.models.map(model => Array.isArray(model.reasoning_efforts)
      ? {...model, reasoning_efforts: [...model.reasoning_efforts].sort((a, b) => rank(a) - rank(b))}
      : model)};
  }

  function restoreModelCatalogs() {
    if (!getPaired()) return;
    // /access confirms pairing but exposes no auth identifier (the cookie is HttpOnly).
    // Match history's device scope, and discard catalogs on every known auth boundary.
    for (const id of providers) {
      if (models.has(id)) continue;
      try {
        const catalog = modelCatalog(JSON.parse(localStorage.getItem(modelCatalogKey(id))), id);
        if (catalog) models.set(id, catalog);
      } catch {}
    }
  }

  function forgetModelCatalogs() {
    models.clear();
    modelRequests.clear();
    modelLoading.clear();
    modelChecked.clear();
    modelRetryAt.clear();
    modelErrors.clear();
    for (const id of providers) {
      try { localStorage.removeItem(modelCatalogKey(id)); } catch {}
    }
  }

  function loadModels(id, refresh = false) {
    if (!getPaired()) return Promise.resolve();
    const pending = modelRequests;
    const previous = models.get(id);
    const active = pending.get(id);
    if (active) {
      // A manual refresh can join the startup comparison without issuing another read.
      if (refresh) modelLoading.add(id);
      renderCatalogUsers(id);
      return active;
    }
    if (!refresh && (modelChecked.has(id) || Date.now() < (modelRetryAt.get(id) ?? 0))) {
      renderCatalogUsers(id);
      return Promise.resolve();
    }
    if (refresh || !previous) modelLoading.add(id);
    modelErrors.delete(id);
    renderCatalogUsers(id);
    let changed = false;
    // Force only the startup comparison and explicit refresh, never session/panel opens.
    const request = api("/models/" + id + "?settings=true&refresh=true", undefined,
      {quiet: Boolean(previous) || activeTargetProvider(getView()) !== id}).then(catalog => {
      if (pending !== modelRequests) return;
      const listing = modelCatalog(catalog, id);
      if (!listing) throw new Error("无法读取模型列表。");
      modelChecked.add(id);
      modelRetryAt.delete(id);
      modelErrors.delete(id);
      // Keep the catalog (and existing controls) intact when the comparison is identical.
      changed = JSON.stringify(previous) !== JSON.stringify(listing);
      if (changed) {
        models.set(id, listing);
        try { localStorage.setItem(modelCatalogKey(id), JSON.stringify(listing)); } catch {}
      }
      if (changed) onCatalogChanged();
      const target = getView();
      const changedEngine = id !== target.provider;
      if (!previous && activeTargetProvider(target) === id && (isNewView(target) || changedEngine)) {
        retainSupportedModelSelection(target, listing, changedEngine || target.model === target.initialDefaultModel);
      }
    }).catch(problem => {
      if (pending !== modelRequests) return;
      if (previous) modelChecked.add(id);
      else {
        modelRetryAt.set(id, Date.now() + modelRetryDelay);
        modelErrors.set(id, problem.message);
      }
    }).finally(() => {
      pending.delete(id);
      if (pending === modelRequests) {
        const visibleLoading = modelLoading.delete(id);
        if (changed || visibleLoading || modelErrors.has(id)) renderCatalogUsers(id);
      }
    });
    pending.set(id, request);
    return request;
  }

  function renderCatalogUsers(id) {
    if (activeTargetProvider(getView()) === id) renderModels();
    if (defaultPickerEngine === id || readNewSessionDefaults().engine === id) renderDefaultModelSettings();
  }

  function selectedModel(target, catalog) {
    const engine = activeTargetProvider(target);
    catalog = catalog ?? models.get(engine);
    if (target.needsModelReselect) return null;
    if (target.model && target.model.toLowerCase() !== "default") return target.model;
    const routing = target.snapshot ? target.snapshot.routing : target.messages.at(-1)?.routing;
    if (routing?.enabled && engine === routing.default_provider) {
      return routing.default_model ?? catalog?.default_model ?? null;
    }
    const defaultEngine = target.data?.default_provider || target.data?.active_provider || target.provider;
    if (engine === defaultEngine && resolveSessionRouting?.(target.routingMode, target.routingGroupId)?.active &&
        target.data?.default_model && target.data.default_model.toLowerCase() !== "default") {
      return target.data.default_model;
    }
    const activeEngine = target.snapshot?.active_provider || target.data?.active_provider || target.provider;
    const matchesActive = engine === activeEngine;
    const initial = (!target.sessionId && !target.run) || !matchesActive ? catalog?.default_model : null;
    const candidates = matchesActive
      ? [target.runModel, target.historyModel, target.data?.model, initial]
      : [initial];
    return candidates.find(id => id && id.toLowerCase() !== "default") ?? null;
  }

  function setModel(id) {
    const target = getView();
    const catalog = models.get(activeTargetProvider(target));
    const current = selectedModel(target, catalog);
    const changed = id !== current;
    const previous = changed ? catalog?.models.find(model => model.id === current) : null;
    const effort = effectiveEffort(target, previous, catalog);
    target.targetProviderSelected = true;
    target.model = id;
    target.needsModelReselect = null;
    if (changed) {
      const next = catalog?.models.find(model => model.id === id);
      target.previewModelChange = true;
      target.effort = effort && next?.reasoning_efforts?.some(item => item.id === effort.id) ? effort.id : null;
      saveSessionEffort(target);
      target.fast = null;
      target.fastModel = null;
      saveSessionSpeed(target);
    }
    rememberModelPreference({preserveEffort: !changed});
    renderModels();
  }

  function rememberModelPreference({preserveEffort = false} = {}) {
    if (teamEngineLocked(getView())) return;
    const engine = activeTargetProvider(getView());
    const {model} = getView();
    let effort = selectedEffort(getView(), model);
    const fast = selectedFast(getView(), model);
    try {
      const key = modelPreferenceKey(engine);
      if (preserveEffort) {
        const previous = JSON.parse(localStorage.getItem(key));
        if (previous?.model === model) effort = previous.effort ?? null;
      }
      localStorage.setItem(key, JSON.stringify({model, effort, fast}));
    } catch {}
  }

  function restoreModelPreference(target, validateLoaded = false, configured = null) {
    const engine = activeTargetProvider(target);
    let saved;
    if (configured) saved = configured;
    else {
      try { saved = JSON.parse(localStorage.getItem(modelPreferenceKey(engine))); } catch {}
    }
    target.initialDefaultModel = configured?.model ?? null;
    target.model = typeof saved?.model === "string" && saved.model ? saved.model : null;
    target.effort = null;
    if (target.model) {
      target.effort = selectedEffort(target, target.model) ?? (typeof saved.effort === "string" ? saved.effort : null);
    }
    target.fast = target.model && typeof saved.fast === "boolean" ? saved.fast : null;
    target.fastModel = target.fast === null ? null : target.model;
    target.needsModelReselect = null;
    if (validateLoaded && models.has(engine)) {
      retainSupportedModelSelection(target, models.get(engine), true);
    }
  }

  function selectedEffort(target, model, catalog = models.get(activeTargetProvider(target))) {
    if (!model) return null;
    const engine = activeTargetProvider(target);
    let effort = target.model === model ? target.effort : null;
    if (!effort && target.sessionId && !target.editingWithdrawn) {
      try { effort = localStorage.getItem(sessionEffortKey(target.provider, target.sessionId, engine, model)); } catch {}
      if (!effort && engine === "codex" && target.historyModel === model &&
          (target.data?.active_provider || target.provider) === engine) effort = target.historyEffort;
    }
    const supported = catalog?.models?.find(item => item.id === model)?.reasoning_efforts;
    if (catalog && !supported?.some(item => item.id === effort)) return null;
    return effort || null;
  }

  function effectiveEffort(target, model, catalog) {
    const effort = selectedEffort(target, model?.id, catalog) ?? model?.default_reasoning_effort;
    return model?.reasoning_efforts?.find(item => item.id === effort);
  }

  function saveSessionEffort(target) {
    if (!target.sessionId || !target.model || !target.effort) return;
    try {
      localStorage.setItem(sessionEffortKey(target.provider, target.sessionId, activeTargetProvider(target), target.model), target.effort);
    } catch {}
  }

  function selectedFast(target, model, catalog) {
    if (!model || target.fastModel !== model) return null;
    if (catalog && !catalog.models?.find(item => item.id === model)?.fast_mode) return null;
    return target.fast;
  }

  function restoreSessionSpeed(target) {
    if (!target.sessionId) return;
    let selection;
    try {
      selection = JSON.parse(localStorage.getItem(sessionSpeedKey(target.provider, target.sessionId, activeTargetProvider(target))));
    } catch {}
    target.fast = typeof selection?.fast === "boolean" ? selection.fast : null;
    target.fastModel = target.fast === null ? null : selection.model;
  }

  function saveSessionSpeed(target) {
    if (!target.sessionId) return;
    const key = sessionSpeedKey(target.provider, target.sessionId, activeTargetProvider(target));
    try {
      if (target.fastModel && typeof target.fast === "boolean") {
        localStorage.setItem(key, JSON.stringify({model: target.fastModel, fast: target.fast}));
      } else {
        localStorage.removeItem(key);
      }
    } catch {}
  }

  function bindInitialSessionSettings(entry, sessionId) {
    if (entry.sessionId || !sessionId) return;
    const {model, fast_mode: fast, reasoning_effort: effort} = entry.options;
    const key = sessionSpeedKey(entry.provider, sessionId, entry.targetProvider);
    try {
      if (model && effort) {
        const effortKey = sessionEffortKey(entry.provider, sessionId, entry.targetProvider, model);
        if (localStorage.getItem(effortKey) === null) localStorage.setItem(effortKey, effort);
      }
      if (model && typeof fast === "boolean" && localStorage.getItem(key) === null) {
        localStorage.setItem(key, JSON.stringify({model, fast}));
      }
    } catch {}
  }

  function permissionTarget(target) {
    const engine = activeTargetProvider(target);
    if (target.sessionId) return {conversation_id: target.sessionId};
    return target.run ? {run_id: target.run} : {};
  }

  function restorePermissionMode(target, forSend = false) {
    const engine = activeTargetProvider(target);
    const query = new URLSearchParams(permissionTarget(target));
    const route = "/permissions/" + engine + (query.size ? "?" + query : "");
    target.permissionMode = undefined;
    const request = permissionWrite.then(() => api(route)).catch(problem => {
      // A newer relay can still serve a device with an older desktop app.
      if (problem.status !== 404) throw problem;
      return undefined;
    }).then(mode => {
      if (target.permissionLoad === request) {
        target.permissionPersistence = mode !== undefined;
        target.permissionMode = mode ?? null;
      }
      return true;
    }).catch(problem => {
      if (forSend) throw problem;
      if (getView() === target && target.permissionLoad === request) notice(composerNotice, problem.message);
      return false;
    }).finally(() => {
      if (target.permissionLoad === request) {
        target.permissionLoad = null;
        if (getView() === target) renderControls();
      }
    });
    target.permissionLoad = request;
    return request;
  }

  function savePermissionMode(target, mode) {
    if (!target.permissionPersistence || (teamEngineLocked(target) && !target.sessionId && !target.run)) {
      target.permissionMode = mode;
      return;
    }
    const engine = activeTargetProvider(target);
    const selection = {...permissionTarget(target), permission_mode: mode};
    target.permissionSaving = true;
    permissionWrite = permissionWrite.then(() => api("/permissions/" + engine, selection)).then(() => {
      if (activeTargetProvider(target) === engine) target.permissionMode = mode;
    }).catch(problem => {
      if (getView() === target) notice(composerNotice, problem.message);
    }).finally(() => {
      target.permissionSaving = false;
      if (getView() === target) renderControls();
    });
    renderControls();
  }

  function selectedPermission(target, catalog) {
    const mode = target.permissionMode;
    return !catalog || catalog.permission_modes?.some(choice => choice.id === mode) ? mode : null;
  }

  function retainSupportedModelSelection(target, catalog, markMissing = false) {
    if (!target.model) return;
    const model = catalog.models?.find(item => item.id === target.model);
    if (!model) {
      if (markMissing) target.needsModelReselect = target.model;
      target.model = null;
    } else {
      target.needsModelReselect = null;
    }
    if (!model?.reasoning_efforts?.some(item => item.id === target.effort)) target.effort = null;
    if (!model?.fast_mode) target.fast = target.fastModel = null;
  }

  function closeComposerSettings(restoreFocus = false) {
    const open = composerSettings.find(([, panel]) => !panel.hidden);
    if (!open) return false;
    const [trigger, panel] = open;
    if (panel === $("model-panel")) conversationModelPicker.close();
    panel.hidden = true;
    trigger.setAttribute("aria-expanded", "false");
    if (restoreFocus) trigger.focus();
    return true;
  }

  function modelChoices(label, choices, selected, choose, className = "") {
    const section = element("div", "", "model-section " + className);
    if (label) section.append(element("h3", label));
    const options = element("div", "", "model-choice-list");
    for (const [value, name] of choices) {
      const choice = button(name, "model-choice", () => {
        choose(value);
        renderModels();
      });
      choice.dataset.choice = (label ?? "") + ":" + String(value);
      choice.setAttribute("aria-pressed", String(value === selected));
      if (value === selected) {
        const check = element("span", "✓", "choice-check");
        check.setAttribute("aria-hidden", "true");
        choice.append(check);
      }
      options.append(choice);
    }
    section.append(options);
    return section;
  }

  const effortPalettes = [
    ["#0d645d", "#21a78d", "#83e6c3"],
    ["#164b91", "#3484e5", "#91cafa"],
    ["#322173", "#6450d6", "#ab9cf4"],
    ["#4c1687", "#8e2be4", "#c290f9"],
    ["#681580", "#af2deb", "#e0a0fb"],
    ["#863300", "#e87518", "#ffc480"],
    ["#890d3c", "#df3859", "#ff9a9f"],
  ];

  function effortPaletteIndex(id, index, count) {
    const known = {none: 0, minimal: 0, low: 0, medium: 1, high: 2, xhigh: 3, max: 4, ultra: 5, ultracode: 6};
    const lastColor = effortPalettes.length - 1;
    return Object.hasOwn(known, id) ? known[id] : Math.round(Math.max(index, 0) / Math.max(count - 1, 1) * lastColor);
  }

  function updateEffortSelection(section, selected, preview = false) {
    if (!section) return;
    if (!preview) {
      section.dataset.selected = selected ?? "";
      if (section.querySelector(".is-dragging")) return;
    }
    const choices = [...section.querySelectorAll(".model-choice")];
    const index = choices.findIndex(choice => choice.dataset.effort === selected);
    choices.forEach((choice, position) => choice.setAttribute("aria-pressed", String(position === index)));
    const position = choices.length > 1 ? Math.max(index, 0) / (choices.length - 1) * 100 : 100;
    const palette = effortPaletteIndex(selected, index, choices.length);
    section.style.setProperty("--effort-position", `${position}%`);
    ["--effort-dark", "--effort-color", "--effort-light"].forEach((name, part) => {
      section.style.setProperty(name, effortPalettes[palette][part]);
    });
    section.classList.toggle("has-selection", index >= 0);
    const caption = section.querySelector(".effort-value-label");
    if (caption) setText(caption, index >= 0 ? choices[index].textContent.replace("✓", "").trim() : "—");
  }

  function enableEffortControl(section, efforts, selected) {
    const labels = section.querySelector(".model-choice-list");
    const choices = [...labels.children];
    const lastIndex = choices.length - 1;
    choices.forEach((choice, index) => { choice.dataset.effort = efforts[index].id; });
    section.style.setProperty("--effort-count", choices.length);
    const heading = section.querySelector("h3");
    const header = element("div", "", "effort-heading");
    const value = element("span", "", "effort-value");
    value.setAttribute("aria-hidden", "true");
    value.append(element("span", "", "effort-value-label"));
    heading.replaceWith(header);
    header.append(heading, value);
    const control = element("div", "", "effort-control");
    control.setAttribute("role", "group");
    control.setAttribute("aria-label", t("思考强度"));
    const rail = element("div", "", "effort-rail");
    rail.setAttribute("aria-hidden", "true");
    const fill = element("span", "", "effort-fill");
    const particles = element("span", "", "effort-particles");
    const strip = element("span", "", "effort-particle-strip");
    particles.append(strip);
    if ("ResizeObserver" in window) {
      new ResizeObserver(([{contentRect}], observer) => {
        if (!particles.isConnected) {
          observer.disconnect();
          return;
        }
        // Adjust the speed without resetting the strip's current position.
        const playbackRate = 1 + 2 * Math.min(contentRect.width / 300, 1);
        strip.getAnimations?.()[0]?.updatePlaybackRate?.(playbackRate);
      }).observe(particles);
    }
    fill.append(particles);
    rail.append(fill);
    control.append(element("span", "", "effort-thumb"));
    labels.replaceWith(control);
    control.prepend(rail);
    control.append(labels);
    updateEffortSelection(section, selected);
    let pointer = null;
    let draggingRail = false;
    const selectAt = x => {
      const {left, width} = control.getBoundingClientRect();
      const index = draggingRail
        ? Math.round((x - left) / Math.max(width, 1) * lastIndex)
        : Math.floor((x - left) / width * choices.length);
      return Math.min(Math.max(index, 0), lastIndex);
    };
    const highlight = index => {
      if (choices[index].getAttribute("aria-pressed") === "true") return;
      navigator.vibrate?.(10);
      updateEffortSelection(section, efforts[index].id, true);
    };
    // Keyboard and accessibility clicks can select a level without a pointer preview.
    control.addEventListener("click", event => {
      const index = choices.indexOf(event.target.closest(".model-choice"));
      if (index >= 0) highlight(index);
    }, {capture: true});
    control.addEventListener("pointerdown", event => {
      if (pointer !== null || !event.isPrimary || event.button !== 0) return;
      event.preventDefault();
      control.classList.add("using-pointer", "is-dragging");
      draggingRail = !event.target.closest(".model-choice");
      pointer = event.pointerId;
      control.setPointerCapture(pointer);
      highlight(selectAt(event.clientX));
    });
    control.addEventListener("pointermove", event => {
      if (event.pointerId === pointer) highlight(selectAt(event.clientX));
    });
    control.addEventListener("pointerup", event => {
      if (event.pointerId !== pointer) return;
      pointer = null;
      control.classList.remove("is-dragging");
      control.releasePointerCapture(event.pointerId);
      const choice = choices[selectAt(event.clientX)];
      choice.focus({preventScroll: true});
      choice.click();
    });
    const cancel = event => {
      if (event.pointerId !== pointer) return;
      pointer = null;
      control.classList.remove("is-dragging");
      updateEffortSelection(section, section.dataset.selected);
    };
    control.addEventListener("pointercancel", cancel);
    control.addEventListener("lostpointercapture", cancel);
    control.addEventListener("keydown", event => {
      control.classList.remove("using-pointer");
      const index = choices.indexOf(event.target);
      if (index < 0) return;
      let next;
      if (event.key === "ArrowLeft" || event.key === "ArrowDown") next = Math.max(index - 1, 0);
      else if (event.key === "ArrowRight" || event.key === "ArrowUp") next = Math.min(index + 1, lastIndex);
      else if (event.key === "Home") next = 0;
      else if (event.key === "End") next = lastIndex;
      else return;
      event.preventDefault();
      choices[next].focus({preventScroll: true});
      choices[next].click();
    });
  }

  function permissionIcon(mode) {
    switch (mode) {
      case "request-approval": case "workspace-write": case "manual": case "default": return "lock";
      case "full-access": case "danger-full-access": case "bypassPermissions": case "turbo": return "unlock";
      case "approve-for-me": case "auto": return "shield";
      case "acceptEdits": case "accept-edits": return "edit";
      case "plan": return "plan";
      case "read-only": return "readonly";
      case "dontAsk": return "blocked";
      default: return "settings";
    }
  }

  function renderPermissions(catalog) {
    const engine = activeTargetProvider(getView());
    const modes = catalog?.permission_modes ?? [];
    const trigger = $("permissions");
    const panel = $("permission-panel");
    trigger.hidden = !modes.length || getView().permissionMode === undefined;
    if (trigger.hidden) {
      if (!panel.hidden) closeComposerSettings();
      return;
    }
    const category = t(engine === "antigravity" ? "CLI 执行模式" : "权限");
    const defaultMode = catalog.default_permission_mode ?? null;
    const selectedMode = selectedPermission(getView(), catalog) ?? defaultMode;
    const permission = modes.find(mode => mode.id === selectedMode);
    const running = getView().snapshot?.status === "running" && activeRunProviderOf(getView()) === engine
      ? getView().snapshot.active_permission_mode : null;
    const runningLabel = running ? t("当前回复使用{mode}。", {mode: t(running.label)}) : null;
    const followsSession = defaultMode === null && engine !== "codex";
    const label = permission ? t(permission.label) : (followsSession && selectedMode === null ? t("跟随会话") : null);
    const description = runningLabel ?? (label ? t("{category}：{mode}", {category, mode: label}) : category);
    if (trigger.title !== description) {
      trigger.title = description;
      trigger.setAttribute("aria-label", description);
    }
    const mode = running ?? permission;
    const icon = mode ? permissionIcon(mode.id) : "lock";
    if ($("permission-icon").dataset.icon !== icon) $("permission-icon").dataset.icon = icon;
    if (panel.hidden) return;

    const disabled = getView().permissionSaving || getView().sending;
    const key = JSON.stringify([getLanguage(), engine, category, modes, followsSession, selectedMode, runningLabel, getView().busy, disabled]);
    if (permissionPanelKey === key) return;
    permissionPanelKey = key;
    setText($("permission-heading"), category);
    const options = $("permission-options");
    const restore = options.contains(document.activeElement);
    const choiceItems = modes.map(mode => ({
      id: mode.id,
      label: t(mode.label),
      description: mode.description ? t(mode.description) : "",
      icon: permissionIcon(mode.id),
    }));
    if (followsSession) choiceItems.unshift({id: null, label: t("跟随会话"), description: "", icon: "settings"});

    const section = element("div", "", "model-section");
    const list = element("div", "", "model-choice-list");
    for (const item of choiceItems) {
      const isSelected = item.id === selectedMode;
      const choice = button("", "model-choice permission-choice", () => {
        savePermissionMode(getView(), item.id);
        renderModels();
      });
      choice.dataset.choice = ":" + String(item.id);
      if (item.icon === "unlock") choice.dataset.risk = "high";
      choice.setAttribute("aria-pressed", String(isSelected));
      if (disabled) choice.disabled = true;

      const badge = element("span", "", "permission-choice-badge");
      badge.setAttribute("aria-hidden", "true");
      const choiceIcon = element("span", "", "model-status-icon");
      choiceIcon.dataset.icon = item.icon;
      badge.append(choiceIcon);

      const copy = element("span", "", "permission-choice-copy");
      copy.append(element("span", item.label, "permission-choice-title"));
      if (item.description) copy.append(element("span", item.description, "permission-choice-desc"));

      choice.append(badge, copy);
      if (isSelected) {
        const check = element("span", "✓", "choice-check");
        check.setAttribute("aria-hidden", "true");
        choice.append(check);
      }
      list.append(choice);
    }
    section.append(list);

    options.replaceChildren();
    const notes = [runningLabel, getView().busy ? t("下条开启新回复的消息使用此设置。") : null].filter(Boolean);
    if (notes.length) {
      const noteBox = element("div", "", "permission-status-note");
      for (const text of notes) noteBox.append(element("p", text));
      options.append(noteBox);
    }
    options.append(section);
    if (restore) section.querySelector('[aria-pressed="true"]')?.focus({preventScroll: true});
  }

  function catalogChoices(catalog) {
    return (catalog?.models || []).filter(model => model.id && model.id.toLowerCase() !== "default");
  }

  function createModelPicker(options, controlId, onModel, {automatic = false, viewport} = {}) {
    let onEngineHandler = null;
    const engineSection = element("div", "", "model-section model-engine-section");
    const engineLabel = element("h3");
    engineLabel.id = controlId + "-engine-label";
    const engineChoice = createDropdown(controlId + "-engine", value => onEngineHandler?.(value), viewport);
    engineChoice.trigger.dataset.choice = "engine";
    engineChoice.trigger.setAttribute("aria-labelledby", engineLabel.id);
    engineChoice.list.setAttribute("aria-labelledby", engineLabel.id);
    engineSection.append(engineLabel, engineChoice.node);

    const engineHints = element("div", "", "model-options");
    const section = element("div", "", "model-section model-list-section");
    const label = element("h3");
    label.id = controlId + "-label";
    const choice = createDropdown(controlId, onModel, viewport);
    choice.trigger.dataset.choice = "model";
    choice.trigger.setAttribute("aria-labelledby", label.id);
    choice.list.setAttribute("aria-labelledby", label.id);
    section.append(label, choice.node);

    const details = element("div", "", "model-options model-picker-details");
    options.append(engineSection, engineHints, section, details);

    function render({choices, id, engine, problem, needsReselect, requireSelection, onEngine, engineLocked = false}) {
      onEngineHandler = engineLocked ? null : onEngine;
      engineSection.hidden = engineLocked;
      if (engineLocked) engineChoice.close();
      const available = getAvailableProviders();
      setText(engineLabel, t("引擎"));
      engineHints.replaceChildren();
      if (!available.length) {
        engineChoice.node.hidden = true;
        engineChoice.close();
        engineHints.append(element("p", t("未检测到可用 CLI，请在 Naro 桌面端安装或配置 CLI 路径。"), "model-hint model-error"));
      } else {
        engineChoice.node.hidden = false;
        const engineEntries = available.map(option => [option, engines[option].label, option]);
        const unavailablePlaceholder = engines[engine]
          ? `${engines[engine].label} (${t("不可用")})`
          : t("选择引擎");
        engineChoice.render(engine, {
          choices: engineEntries,
          placeholder: unavailablePlaceholder,
          fallbackProvider: engines[engine] ? engine : null,
        });
      }
      if (problem) engineHints.append(element("p", t(problem), "model-hint model-error"));
      if (needsReselect) {
        engineHints.append(element("p", t("模型「{model}」当前不可用，请重新选择模型。", {model: needsReselect}), "model-hint model-reselect"));
      } else if (requireSelection) {
        engineHints.append(element("p", t("请重新选择模型"), "model-hint model-reselect"));
      }
      details.replaceChildren();
      const models = new Map(choices.map(model => [model.id, model.label || model.id]));
      if (id && !models.has(id)) models.set(id, id);
      const entries = [...models];
      if (automatic) entries.unshift(["", t("自动选择")]);
      section.hidden = !available.length || !entries.length;
      setText(label, t("模型"));
      choice.render(id ?? (automatic ? "" : null), {choices: entries, placeholder: t("选择模型")});
    }
    return {
      render,
      close() {
        engineChoice.close();
        choice.close();
      },
      details,
    };
  }

  function readNewSessionDefaults() {
    try {
      const saved = JSON.parse(localStorage.getItem(defaultSessionModelKey));
      if (saved?.configs) return {engine: providers.includes(saved.engine) ? saved.engine : null, configs: saved.configs};
      if (providers.includes(saved?.provider) && typeof saved.model === "string" && saved.model.trim()) {
        return {engine: saved.provider, configs: {[saved.provider]: {model: saved.model}}};
      }
    } catch {}
    return {engine: null, configs: {}};
  }

  function saveNewSessionDefaults(defaults) {
    localStorage.setItem(defaultSessionModelKey, JSON.stringify(defaults));
    renderDefaultModelSettings();
  }

  function closeDefaultModelSettings() {
    defaultModelPicker.close();
    defaultPanel.hidden = true;
    defaultTrigger.setAttribute("aria-expanded", "false");
    defaultPickerEngine = null;
  }

  function renderDefaultModelSettings() {
    const defaults = readNewSessionDefaults();
    const available = getAvailableProviders();
    const defaultEngineChoices = [
      ["", t("自动选择")],
      ...available.map(id => [id, engines[id].label, id]),
    ];
    const savedEngine = defaults.engine ?? "";
    const unavailableEnginePlaceholder = savedEngine && engines[savedEngine]
      ? `${engines[savedEngine].label} (${t("不可用")})`
      : t("自动选择");
    renderDefaultEngineChoice(savedEngine, {
      disabled: !getPaired(),
      choices: defaultEngineChoices,
      placeholder: unavailableEnginePlaceholder,
      fallbackProvider: savedEngine && engines[savedEngine] ? savedEngine : null,
    });
    setText($("default-session-model-value"), t("模型和思考强度"));
    defaultTrigger.disabled = !getPaired();
    if (!getPaired()) closeDefaultModelSettings();
    if (defaultPanel.hidden) return;

    if (available.length && !available.includes(defaultPickerEngine)) {
      defaultPickerEngine = available[0];
    }
    const engine = defaultPickerEngine;
    const catalog = models.get(engine);
    const loading = modelLoading.has(engine);
    const refresh = $("refresh-default-models");
    refresh.disabled = loading;
    refresh.classList.toggle("is-spinning", loading);
    const choices = catalogChoices(catalog);
    const saved = defaults.configs[engine];
    const id = saved?.model ?? null;
    const selected = choices.find(model => model.id === id);
    const efforts = selected?.reasoning_efforts ?? [];
    const effort = efforts.find(item => item.id === saved?.effort)
      ?? efforts.find(item => item.id === selected?.default_reasoning_effort);
    const problem = modelErrors.get(engine);
    const key = JSON.stringify([getLanguage(), available, engine, catalog, id, saved?.effort, loading, problem]);
    if (defaultPanelKey === key) return;
    defaultPanelKey = key;
    const options = $("default-session-model-options");
    const focused = options.contains(document.activeElement) ? document.activeElement.dataset.choice : null;
    defaultModelPicker.render({
      engine, choices, id, problem,
      needsReselect: catalog && !loading && id && !choices.some(model => model.id === id) ? id : null,
      onEngine(value) {
        if (value === engine) return;
        defaultPickerEngine = value;
        void loadModels(value);
        renderDefaultModelSettings();
      },
    });
    if (efforts.length) {
      const setEffort = value => {
        const next = readNewSessionDefaults();
        next.configs[engine] = {model: id, effort: value};
        saveNewSessionDefaults(next);
      };
      const section = modelChoices(t("思考强度"), efforts.map(item => [item.id, t(item.label)]),
        effort?.id, setEffort, "model-effort");
      enableEffortControl(section, efforts, effort?.id);
      defaultModelPicker.details.append(section);
    }
    if (focused) {
      [...options.querySelectorAll("[data-choice]")].find(control => control.dataset.choice === focused)?.focus({preventScroll: true});
    }
  }

  const {render: renderDefaultEngineChoice} = bindDropdown($("default-session-engine"), engine => {
    const defaults = readNewSessionDefaults();
    defaults.engine = engine || null;
    saveNewSessionDefaults(defaults);
  });
  const defaultModelPicker = createModelPicker($("default-session-model-options"), "default-session-model-choice", value => {
    const engine = defaultPickerEngine;
    const next = readNewSessionDefaults();
    if (value) {
      const model = catalogChoices(models.get(engine)).find(model => model.id === value);
      if (!model) return;
      const effort = next.configs[engine]?.effort;
      next.configs[engine] = {model: value, effort: model.reasoning_efforts?.some(item => item.id === effort) ? effort : null};
    } else delete next.configs[engine];
    saveNewSessionDefaults(next);
  }, {automatic: true});
  const conversationModelPicker = createModelPicker($("model-options"), "conversation-model-choice", setModel, {
    viewport: () => $("model-panel"),
  });

  defaultTrigger.addEventListener("click", () => {
    if (!defaultPanel.hidden) {
      closeDefaultModelSettings();
      return;
    }
    const available = getAvailableProviders();
    const preferred = readNewSessionDefaults().engine ?? activeTargetProvider(getView());
    defaultPickerEngine = available.includes(preferred) ? preferred : (available[0] ?? preferred);
    defaultPanel.hidden = false;
    defaultTrigger.setAttribute("aria-expanded", "true");
    void loadModels(defaultPickerEngine);
    renderDefaultModelSettings();
  });
  $("refresh-default-models").addEventListener("click", () => {
    if (defaultPickerEngine) void loadModels(defaultPickerEngine, true);
  });
  window.addEventListener("storage", event => {
    if (event.key === defaultSessionModelKey) renderDefaultModelSettings();
  });

  function renderModels() {
    const engine = activeTargetProvider(getView());
    const catalog = models.get(engine);
    renderPermissions(catalog);
    const choices = catalogChoices(catalog);
    const id = selectedModel(getView(), catalog);
    const selected = choices.find(model => model.id === id);
    const efforts = selected?.reasoning_efforts || [];
    const effort = effectiveEffort(getView(), selected, catalog);
    const fast = selected?.fast_mode ? (selectedFast(getView(), id) ?? selected.default_fast_mode ?? false) : false;
    const loading = modelLoading.has(engine);
    const label = selected?.label || id || t((loading && !catalog) || getView().historyPending
      ? "正在读取模型…"
      : (getView().needsModelReselect ? "请重新选择模型" : "选择模型"));
    const routingConfig = getRoutingConfig?.() || {active_group_id: null, groups: []};
    const routingInfo = resolveSessionRouting
      ? resolveSessionRouting(getView().routingMode, getView().routingGroupId)
      : {active: false, mode: "inherit", group: null, globalGroup: null};
    const routingIndicator = $("routing-indicator");
    const engineLocked = teamEngineLocked(getView());
    routingIndicator.hidden = !routingInfo.active || engineLocked;
    if (!routingIndicator.hidden) {
      const routingLabel = t("路由组");
      const description = routingInfo.group ? `${routingLabel} · ${routingInfo.group.name}` : routingLabel;
      if (routingIndicator.title !== description) {
        routingIndicator.title = description;
        routingIndicator.setAttribute("aria-label", description);
      }
    }
    const summary = [label, effort && t(effort.label)].filter(Boolean).join(" · ");
    const textMode = showEffortText();
    const chat = $("chat-page");
    const effortColor = effort ? effortPalettes[effortPaletteIndex(effort.id, efforts.indexOf(effort), efforts.length)][1] : "";
    chat.style.setProperty("--home-playground-effort", effortColor);
    chat.style.setProperty("--composer-effort", textMode ? "" : effortColor);
    chat.classList.toggle("has-effort-wave", !textMode && Boolean(effort));
    const caption = textMode ? summary : label;
    setText($("model-summary"), caption);
    const trigger = $("models");
    const speedToggle = $("model-speed");
    speedToggle.hidden = !selected?.fast_mode;
    if (!speedToggle.hidden) {
      speedToggle.setAttribute("aria-pressed", String(fast));
      speedToggle.title = t(fast ? "快速模式" : "标准速度");
      speedToggle.setAttribute("aria-label", t("快速模式"));
    }
    const title = t("模型设置 · {summary}", {summary: caption});
    const description = t("模型设置 · {summary}", {summary});
    if (trigger.title !== title) trigger.title = title;
    if (trigger.getAttribute("aria-label") !== description) trigger.setAttribute("aria-label", description);
    if (getView().previewModelChange) renderRun();
    if ($("model-panel").hidden) return;
    const refresh = $("refresh-models");
    refresh.disabled = loading;
    refresh.classList.toggle("is-spinning", loading);
    const problem = modelErrors.get(engine);
    const needsReselect = getView().needsModelReselect || (catalog && !loading && choices.length && id && !selected ? id : null);
    const options = $("model-options");
    const groups = routingConfig.groups || [];
    const routingKey = [
      getView().routingMode || "inherit",
      getView().routingGroupId || "",
      routingConfig.active_group_id || "",
      groups.map(({id, name, rules = []}) => [id, name, rules.filter(rule => rule.enabled !== false).length]),
    ];
    const available = getAvailableProviders();
    const key = JSON.stringify([getLanguage(), available, engine, catalog, id, needsReselect,
      problem, getView().busy, routingKey, engineLocked]);
    if (modelPanelKey === key) {
      updateEffortSelection(options.querySelector(".model-effort"), effort?.id);
      return;
    }
    modelPanelKey = key;
    const restore = options.contains(document.activeElement);
    const focusedChoice = restore ? document.activeElement.dataset.choice : null;
    conversationModelPicker.render({
      engine, choices, id, problem, needsReselect,
      requireSelection: Boolean(catalog && !loading && choices.length && !selected),
      onEngine: selectTargetProvider, engineLocked,
    });
    if (efforts.length) {
      const section = modelChoices(t("思考强度"), efforts.map(item => [item.id, t(item.label)]),
        effort?.id, value => {
          getView().targetProviderSelected = true;
          getView().model = id;
          getView().effort = value;
          saveSessionEffort(getView());
          getView().needsModelReselect = null;
          rememberModelPreference();
        }, "model-effort");
      enableEffortControl(section, efforts, effort?.id);
      conversationModelPicker.details.append(section);
    }
    if (selected && !efforts.length && !selected.fast_mode) {
      conversationModelPicker.details.append(element("p", t("此模型由引擎管理思考强度和速度。"), "model-hint"));
    }
    // 会话模型面板中的路由组入口暂时屏蔽
    /*
    if (onChangeRouting || onOpenRouting) {
      const routingSection = element("div", "", "model-section model-routing-section");
      const routingRow = element("div", "", "model-routing-row");
      routingRow.append(element("h3", t("本会话路由组")));
      if (onOpenRouting) {
        const configure = button(t("配置路由组"), "routing-configure", () => {
          closeComposerSettings();
          onOpenRouting(routingInfo.group?.id || null);
        });
        configure.dataset.choice = "routing-configure";
        routingRow.append(configure);
      }
      routingSection.append(routingRow);
      if (onChangeRouting) {
        const select = element("select", "", "routing-session-select");
        select.dataset.choice = "routing-session-select";
        select.setAttribute("aria-label", t("本会话路由组"));
        const globalGroup = routingInfo.globalGroup;
        const inheritLabel = globalGroup ? t("跟随全局（{group}）", {group: globalGroup.name})
          : t("关闭（跟随全局）");
        const inherit = element("option", inheritLabel);
        inherit.value = "inherit";
        select.append(inherit);
        if (globalGroup) {
          const off = element("option", t("本会话关闭"));
          off.value = "off";
          select.append(off);
        }
        if (groups.length) {
          const groupOptions = element("optgroup");
          groupOptions.label = t("路由组");
          for (const group of groups) {
            const count = (group.rules || []).filter(rule => rule.enabled !== false).length;
            const option = element("option", t("{group}（{count} 条规则）", {group: group.name, count}));
            option.value = `group:${group.id}`;
            groupOptions.append(option);
          }
          select.append(groupOptions);
        }
        const mode = getView().routingMode;
        const groupId = getView().routingGroupId;
        const selectedValue = mode === "group" && groupId ? `group:${groupId}`
          : (mode === "off" && globalGroup ? "off" : "inherit");
        if (mode === "group" && groupId && !groups.some(group => group.id === groupId)) {
          const missing = element("option", t("{group}（已删除）", {group: groupId}));
          missing.value = selectedValue;
          select.append(missing);
        }
        select.value = selectedValue;
        select.addEventListener("change", () => {
          const value = select.value;
          if (value.startsWith("group:")) onChangeRouting("group", value.slice(6));
          else onChangeRouting(value === "off" ? "off" : "inherit", null);
        });
        routingSection.append(select);
      }
      conversationModelPicker.details.append(routingSection);
    }
    */
    if (restore) {
      const controls = [...options.querySelectorAll("button, select")];
      (controls.find(control => control.dataset.choice === focusedChoice && !control.closest("[hidden]")) || controls[0])
        ?.focus({preventScroll: true});
    }
  }


  return {
    models,
    modelCatalog,
    restoreModelCatalogs,
    forgetModelCatalogs,
    loadModels,
    selectedModel,
    setModel,
    rememberModelPreference,
    restoreModelPreference,
    selectedEffort,
    saveSessionEffort,
    selectedFast,
    restoreSessionSpeed,
    saveSessionSpeed,
    bindInitialSessionSettings,
    permissionTarget,
    restorePermissionMode,
    savePermissionMode,
    selectedPermission,
    retainSupportedModelSelection,
    readNewSessionDefaults,
    renderDefaultModelSettings,
    closeDefaultModelSettings,
    closeComposerSettings,
    renderPermissions,
    renderModels,
  };
}
