// Presentation-only routing monitor shared by regular and read-only conversations.
export function createRoutingMonitor({element, button, engines, modelDisplay, t, readOnly = false}) {
  const SVG_NS = "http://www.w3.org/2000/svg";
  const DEFAULT_FLOW_RULE = "__default__";
  const state = {monitorKey: "", monitorResizeObserver: null, collapsedReportTurns: new Set()};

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
        provider: routing.selected_provider,
        text: `${groupPrefix}${t("路由命中")}：${routing.rule_label || ""} → ${targetText}`,
        title: routing.classifier_duration_ms ? `${t("意图判断耗时")} ${routing.classifier_duration_ms}ms` : "",
      };
    }
    if (routing.outcome === "direct_event") {
      return {
        isFallback: false,
        provider: routing.selected_provider,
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
      provider: routing.selected_provider,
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

  function render(container, {sessionId, resolved, reportRows, defaultProvider, defaultModel,
    pendingPrompt = "", isClassifying = false, hasTools = false, onConfigure}) {
    const activeRunningTurn = [...reportRows].reverse().find(r => r.running) || null;
    const latestTurn = reportRows[reportRows.length - 1] || null;
    const currentTurn = activeRunningTurn || latestTurn;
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
      ? (pendingPrompt)
      : ((activeRunningTurn && activeRoutes.length === 1 && activeRoute.task) || currentTurn?.task || "");

    const signature = JSON.stringify([
      sessionId,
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
        provider,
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
      const providerName = element("span", row.providerLabel, "rt-provider-name");
      providerName.dataset.providerMark = row.provider;
      main.append(element("strong", row.model, "rt-model-name"), providerName);
      const triggerText = isLive && row.activeCount > 1
        ? `×${row.activeCount} · ${row.triggerLabel}`
        : row.completedHits > 0 ? `${row.triggerLabel} · ✓${row.completedHits}` : row.triggerLabel;
      const trig = element("em", triggerText, "rt-trigger");
      li.append(indicator, main, trig);
      if (row.description) {
        li.append(element("small", row.description, "rt-desc"));
        if (!readOnly) li.addEventListener("click", () => {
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
        const details = taskCount && !readOnly ? element("details", "", "rt-report-group") : null;
        const group = taskCount ? details || element("div", "", "rt-report-group") : null;
        const summary = details ? element("summary", "", "rt-report-summary")
          : group ? element("div", "", "rt-report-item") : li;
        const stateClass = row.running ? "is-running" : (row.failed ? "is-failed" : (isMatched ? "is-done" : "is-fallback"));
        const stateText = row.running ? t("执行中") : (row.failed ? t("失败") : (isMatched ? t("已完成") : t("已回退")));
        const target = `${engines[row.decision.selected_provider]?.label || row.decision.selected_provider} · ${modelDisplay(row.decision.selected_provider, row.decision.selected_model)}`;
        const timing = row.decision.classifier_duration_ms != null
          ? `${(row.decision.classifier_duration_ms / 1000).toFixed(1)}s`
          : "";
        const route = taskCount ? t("{count} 个子任务", {count: taskCount}) : `${ruleShortLabel(row.decision)} → ${target}`;
        const routeText = element("span", route, "rt-rep-route");
        if (!taskCount) routeText.dataset.providerMark = row.decision.selected_provider;
        summary.append(
          element("span", `#${row.turnIndex}`, "rt-rep-idx"),
          element("span", stateText, `rt-rep-badge ${stateClass}`),
          routeText,
        );
        if (timing) summary.append(element("span", timing, "rt-rep-time"));
        if (details) {
          const key = JSON.stringify([sessionId || null, row.clientMessageId ?? row.turnIndex]);
          details.open = !state.collapsedReportTurns.has(key);
          summary.title = row.task;
          summary.addEventListener("click", () => {
            if (details.open) state.collapsedReportTurns.add(key);
            else state.collapsedReportTurns.delete(key);
          });
        }
        if (group) {
          group.append(summary);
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
            routeText.dataset.providerMark = task.provider;
            routeText.title = task.fallback_reason || "";
            item.append(element("span", t(label), `rt-rep-badge ${statusClass}`), taskText, routeText);
            if (task.depends_on?.length) {
              const prerequisites = task.depends_on.map(number => `#${number}`).join(", ");
              item.append(element("span", `${t("依赖")} ${prerequisites}`, "rt-rep-route"));
            }
            tasks.append(item);
          }
          group.append(tasks);
          li.append(group);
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

  function clear(container) {
    state.monitorResizeObserver?.disconnect();
    state.monitorResizeObserver = null;
    state.monitorKey = "";
    delete container.dataset.phase;
    container.replaceChildren();
  }

  return {render, formatRoutingBadge, clear, invalidate() { state.monitorKey = ""; }};
}
