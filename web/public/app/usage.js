// Token usage & account quota page for Naro web client.
export function createUsageModule({
  $,
  api,
  button,
  createDropdown,
  chatPageVisible,
  closeComposerSettings,
  closePicker,
  deviceDialog,
  devicePrefix,
  drawer,
  element,
  engines,
  getUsageIdentity,
  narrowLayout,
  notice,
  providers,
  getAvailableProviders,
  reducedMotion,
  restoreChatPage,
  saveChatPage,
  setText,
  setProviderLogo,
  settingsDialog,
  syncRunningSpinners,
  t,
  getPaired,
  getProvider,
  getView,
}) {
  const quotaPage = $("quota-page");
  let usageSection = null;
  let tokenPeriod = "24h";
  let tokenRequest = 0;
  const usageReports = new Map();
  const usageRequests = new Map();
  const usagePaths = ["/usage", ...providers.map(id => "/quotas/" + id)];
  let usageStorageKey;
  let usagePairing;
  let quotaDate;
  let usageDate;
  let quotaAmount;
  let quotaProvider = "codex";
  let quotaRequest = 0;
  let quotaResetCount = null;
  let quotaLoadFailed = false;
  let quotaResetAttempt = null;
  let quotaResetNotice = "";
  const quotaResetKey = "narolink.quota-reset" + devicePrefix;

  function syncQuotaPage() {
    const section = getPaired() ? {"#usage": "tokens", "#quota": "quota"}[location.hash] ?? null : null;
    if (section === usageSection) return;
    const open = section !== null;
    const entering = open && !usageSection;
    usageSection = section;
    ++quotaRequest;
    ++tokenRequest;
    if (entering) {
      saveChatPage();
      const available = getAvailableProviders();
      const current = getView().provider;
      quotaProvider = available.includes(current) ? current : (available[0] ?? current);
      drawer(false);
      closePicker();
      closeComposerSettings();
      if (deviceDialog.open) deviceDialog.close();
      if (settingsDialog.open) settingsDialog.close();
    }
    quotaPage.hidden = !open;
    $("rail").hidden = open;
    $("chat-page").hidden = open;
    syncRunningSpinners();
    if (open) {
      $("token-usage").hidden = section !== "tokens";
      $("account-quota").hidden = section !== "quota";
      for (const choice of usageSections) {
        const selected = choice.dataset.usageSection === section;
        choice.setAttribute("aria-selected", String(selected));
        choice.tabIndex = selected ? 0 : -1;
      }
      labelUsageRefresh();
      $("quota-scroll").scrollTop = 0;
      if (entering) $("quota-heading").focus({preventScroll: true});
      if (section === "tokens") loadTokenUsage();
      else loadQuota();
      return;
    }
    quotaResetCount = null;
    if (quotaResetAttempt && !quotaResetAttempt.pending && !quotaResetAttempt.error) {
      quotaResetAttempt = null;
    }
    if (chatPageVisible()) {
      $(narrowLayout.matches ? "open-drawer" : "open-quota").focus({preventScroll: true});
      restoreChatPage();
    }
  }

  function refreshVisibleUsage() {
    if (!getPaired() || document.visibilityState !== "visible") return;
    if (usageSection === "tokens") loadTokenUsage();
    else if (usageSection === "quota") loadQuota();
  }

  document.addEventListener("visibilitychange", refreshVisibleUsage);
  window.addEventListener("online", refreshVisibleUsage);
  window.addEventListener("pageshow", event => {
    if (event.persisted) refreshVisibleUsage();
  });

  function labelUsageRefresh() {
    const label = t(usageSection === "tokens" ? "刷新用量" : "刷新额度");
    const refresh = $("refresh-quota");
    refresh.setAttribute("aria-label", label);
    refresh.title = label;
  }

  function usageKey(account) {
    return "narolink.usage-reports.v1:" + JSON.stringify([devicePrefix, account]);
  }

  function validReport(path, value) {
    return Array.isArray(path === "/usage" ? value?.windows : value?.limits);
  }

  function restoreUsageReports() {
    const {account, pairing} = getUsageIdentity();
    const key = usageKey(account);
    if (key === usageStorageKey && pairing === usagePairing) return;
    usageReports.clear();
    usageRequests.clear();
    usageStorageKey = key;
    usagePairing = pairing;
    for (const path of usagePaths) {
      const storageKey = key + ":" + path;
      try {
        const entry = JSON.parse(localStorage.getItem(storageKey));
        if (!entry) continue;
        if (entry.pairing !== pairing) localStorage.removeItem(storageKey);
        else if (Number.isFinite(entry.updated) && validReport(path, entry.value)) {
          usageReports.set(path, {value: entry.value, updated: entry.updated});
        }
      } catch {}
    }
  }

  function persistUsageReport(path) {
    if (!usageStorageKey) return;
    try {
      localStorage.setItem(usageStorageKey + ":" + path, JSON.stringify({
        pairing: usagePairing, ...usageReports.get(path),
      }));
    } catch {}
  }

  function refreshUsageReport(path, force) {
    const pending = usageRequests.get(path);
    if (pending) return pending;
    const cached = usageReports.get(path);
    const request = api(path, undefined, {quiet: Boolean(cached && !force)}).then(value => {
      if (usageRequests.get(path) !== request) return null;
      if (!validReport(path, value)) throw new Error(t("电脑端返回的数据无效，请更新目标电脑上的 Naro。"));
      const report = cached && JSON.stringify(cached.value) === JSON.stringify(value) ? cached.value : value;
      usageReports.set(path, {value: report, updated: Date.now()});
      persistUsageReport(path);
      return report;
    }).finally(() => {
      if (usageRequests.get(path) === request) usageRequests.delete(path);
    });
    usageRequests.set(path, request);
    return request;
  }

  function renderUsageUpdated(id, path) {
    const label = $(id);
    const updated = usageReports.get(path)?.updated;
    label.hidden = !(updated > 0);
    label.textContent = label.hidden ? "" : t("最近更新 {time}", {time: usageDate.format(updated)});
  }

  function setUsageRefreshing(refreshing) {
    const refresh = $("refresh-quota");
    refresh.disabled = Boolean(refreshing);
    refresh.classList.toggle("is-spinning", refresh.disabled);
  }

  async function loadTokenUsage(force = false) {
    const request = ++tokenRequest;
    const status = $("token-status");
    const cached = usageReports.get("/usage")?.value;
    const pending = refreshUsageReport("/usage", force);
    if (cached) renderTokenUsage();
    renderUsageUpdated("token-updated", "/usage");
    setUsageRefreshing(pending && (!cached || force));
    notice(status, !cached && pending ? "正在读取 Token 用量…" : "");
    if (!pending) return;
    try {
      const report = await pending;
      if (request === tokenRequest && report) {
        if (report !== cached) renderTokenUsage();
        renderUsageUpdated("token-updated", "/usage");
        notice(status, "");
      }
    } catch (problem) {
      if (request === tokenRequest) {
        notice(status, problem.status === 404 ? "请更新目标电脑上的 Naro 以查看 Token 用量。" : problem.message);
      }
    } finally {
      if (request === tokenRequest) setUsageRefreshing(false);
    }
  }

  function renderTokenUsage() {
    const details = $("token-details");
    const period = usageReports.get("/usage")?.value?.windows?.find(window => window.period === tokenPeriod);
    if (!period) {
      details.replaceChildren();
      return;
    }
    const grandTotal = tokenTotal(period.total);

    const hero = element("section", "", "token-hero");
    const total = element("strong", formatTokenCount(grandTotal), "token-total");
    total.title = quotaAmount.format(grandTotal) + " Tokens";
    total.append(element("small", "Tokens"));
    hero.append(element("h2", t("总消耗")), total);
    if (grandTotal > 0) {
      const bar = element("div", "", "token-share-bar");
      bar.setAttribute("aria-hidden", "true");
      for (const provider of period.providers) {
        const count = tokenTotal(provider.counts);
        if (count <= 0) continue;
        const seg = element("span", "", "token-share-seg");
        seg.dataset.provider = provider.provider;
        seg.style.flex = String(count);
        const share = formatTokenShare(count, grandTotal);
        seg.title = `${engines[provider.provider].label} · ${quotaAmount.format(count)} Tokens (${share})`;
        bar.append(seg);
      }
      hero.append(bar);
    }
    hero.append(element("div", "", "token-hero-divider"), tokenMetricsList(period.total));

    const sectionTitle = element("h2", t("各引擎明细"), "token-section-title");
    const breakdown = element("section", "", "token-breakdown");
    for (const provider of period.providers) {
      breakdown.append(tokenProviderRow(provider, grandTotal));
    }
    details.replaceChildren(hero, sectionTitle, breakdown);
  }

  function tokenTotal(counts) {
    return (counts?.input_tokens ?? 0) + (counts?.output_tokens ?? 0);
  }

  function formatTokenCount(count) {
    if (count < 1_000_000) return quotaAmount.format(count);
    // Use B when a value would round to 1,000M.
    const billions = count >= 999_995_000;
    const step = billions ? 10_000_000 : 10_000;
    const hundredths = Math.round(count / step);
    return quotaAmount.format(hundredths / 100) + (billions ? "B" : "M");
  }

  function formatTokenShare(part, total) {
    if (!total || !part) return "";
    const tenths = Math.round((part * 1000) / total);
    if (tenths === 0) return "<0.1%";
    return tenths % 10 === 0 ? `${tenths / 10}%` : `${(tenths / 10).toFixed(1)}%`;
  }

  function tokenMetricsList(counts) {
    const metrics = element("dl", "", "token-metrics");
    const fields = [
      ["输入 Token", "input_tokens"], ["输出 Token", "output_tokens"],
      ["缓存读取", "cache_read_tokens"], ["缓存写入", "cache_write_tokens"],
    ];
    for (const [name, field] of fields) {
      const count = counts?.[field] ?? 0;
      const item = element("div");
      const value = element("dd", formatTokenCount(count), count === 0 ? "is-zero" : "");
      value.title = quotaAmount.format(count) + " Tokens";
      item.append(element("dt", t(name)), value);
      metrics.append(item);
    }
    return metrics;
  }

  function tokenProviderRow(provider, grandTotal) {
    const row = element("div", "", "token-provider-row");
    const count = tokenTotal(provider.counts);
    const head = element("div", "", "token-provider-head");
    const name = element("span", "", "token-provider-name");
    const dot = element("span", "", count > 0 ? "token-dot" : "token-dot is-empty");
    dot.dataset.provider = provider.provider;
    dot.setAttribute("aria-hidden", "true");
    name.append(dot, engines[provider.provider].label);
    setProviderLogo(name, provider.provider);
    const right = element("span", "", "token-provider-total");
    const share = formatTokenShare(count, grandTotal);
    if (share) right.append(element("span", share, "token-share-pill"));
    const value = element("strong", formatTokenCount(count), count === 0 ? "is-zero" : "");
    value.title = quotaAmount.format(count) + " Tokens";
    right.append(value, element("small", "Tokens"));
    head.append(name, right);
    row.append(head);

    if (grandTotal > 0) {
      const bar = element("div", "", "token-row-bar");
      bar.setAttribute("aria-hidden", "true");
      if (count > 0) {
        const fill = element("div", "", "token-row-bar-fill");
        fill.dataset.provider = provider.provider;
        fill.style.width = `${Math.max(1.2, (count / grandTotal) * 100)}%`;
        bar.append(fill);
      }
      row.append(bar);
    }
    row.append(tokenMetricsList(provider.counts));
    return row;
  }

  async function loadQuota(force = false) {
    const request = ++quotaRequest;
    const available = getAvailableProviders();
    const status = $("quota-status");
    renderQuotaEnginePicker(available);
    if (!available.length) {
      setUsageRefreshing(false);
      $("quota-updated").hidden = true;
      $("quota-details").replaceChildren();
      notice(status, "未检测到可用 CLI，请在 Naro 桌面端安装或配置 CLI 路径。");
      renderQuotaReset();
      return;
    }
    if (!available.includes(quotaProvider)) {
      quotaProvider = available[0];
      renderQuotaEnginePicker(available);
    }
    const selected = quotaProvider;
    const path = "/quotas/" + selected;
    const cached = usageReports.get(path)?.value;
    const resetting = selected === "codex" && quotaResetAttempt?.pending;
    const pending = resetting ? null : refreshUsageReport(path, force);
    setUsageRefreshing(pending && (!cached || force));
    quotaLoadFailed = false;
    renderAccountQuota(cached);
    renderUsageUpdated("quota-updated", path);
    const initialStatus = cached
      ? (cached.limits?.length ? "" : "暂未返回用量窗口。")
      : (pending ? "正在读取额度…" : "");
    notice(status, initialStatus);
    renderQuotaReset();
    if (!pending) return;
    try {
      const quota = await pending;
      if (request !== quotaRequest || !quota) return;
      if (quota !== cached) renderAccountQuota(quota, !cached);
      renderUsageUpdated("quota-updated", path);
      notice(status, quota.limits?.length ? "" : "暂未返回用量窗口。");
    } catch (problem) {
      if (request === quotaRequest) {
        quotaLoadFailed = true;
        notice(status, problem.message);
      }
    } finally {
      if (request === quotaRequest) {
        setUsageRefreshing(false);
        renderQuotaReset();
      }
    }
  }

  function renderAccountQuota(quota, animate = false) {
    const details = $("quota-details");
    quotaResetCount = quota?.reset_credits ?? null;
    const rows = document.createDocumentFragment();
    const animatedMeters = [];
    const animateMeters = animate && !reducedMotion.matches;
    for (const limit of quota?.limits ?? []) {
      const group = element("section", "", "quota-group");
      group.append(element("h2", t(limit.name)));
      for (const window of limit.windows) {
        const row = element("div", "", "quota-window");
        const heading = element("div", "", "quota-row");
        const percent = window.remaining_percent;
        const remaining = percent == null ? quotaAmount.format(window.remaining_amount) : percent + "%";
        heading.append(element("span", quotaWindow(window.label)), element("strong", t("剩余 {amount}", {amount: remaining})));
        row.append(heading);
        if (percent != null) {
          const meter = element("progress");
          meter.max = 100;
          meter.value = animateMeters ? 0 : percent;
          meter.setAttribute("aria-hidden", "true");
          row.append(meter);
          if (animateMeters && percent > 0) animatedMeters.push([meter, percent]);
        }
        if (window.resets_at != null) {
          const reset = new Date(window.resets_at * 1000);
          if (!Number.isNaN(reset.getTime())) {
            const time = element("time", t("{time} 重置", {time: quotaDate.format(reset)}));
            time.dateTime = reset.toISOString();
            row.append(time);
          }
        }
        group.append(row);
      }
      rows.append(group);
    }
    const credits = quota?.unlimited_credits ? t("不限") : quota?.credit_balance;
    if (credits != null) rows.append(quotaSummary(t("积分余额"), credits));
    details.replaceChildren(rows);
    if (animatedMeters.length) {
      const start = performance.now();
      const step = now => {
        const elapsed = Math.min(1, (now - start) / 340);
        const eased = 1 - (1 - elapsed) ** 3;
        for (const [meter, target] of animatedMeters) meter.value = target * eased;
        if (elapsed < 1 && animatedMeters[0][0].isConnected) requestAnimationFrame(step);
      };
      requestAnimationFrame(step);
    }
  }

  function quotaWindow(label) {
    // Older hosts send display labels with the duration already interpolated.
    const parts = label.match(/^(?:(.+) · )?(\d+) (分钟|小时|天)$/);
    if (!parts) return t(label);
    const [, name, count, unit] = parts;
    const duration = t("{count} " + unit, {count});
    return name ? t(name) + " · " + duration : duration;
  }

  function renderQuotaReset() {
    const attempt = quotaResetAttempt;
    const refreshing = usageRequests.has("/quotas/codex");
    $("quota-reset").hidden = quotaProvider !== "codex" ||
      (quotaResetCount === null && !attempt && !quotaResetNotice);
    notice($("quota-reset-count"), quotaResetCount === null ? "" : t("可用重置次数 {count}", {count: quotaResetCount}));
    const start = $("start-quota-reset");
    start.disabled = !(quotaResetCount > 0) || quotaLoadFailed || attempt?.pending || refreshing;
    start.hidden = Boolean(attempt) || quotaResetCount === null;
    start.setAttribute("aria-expanded", String(Boolean(attempt)));
    $("quota-reset-confirm").hidden = !attempt;
    $("cancel-quota-reset").hidden = Boolean(attempt?.pending || attempt?.error);
    const confirm = $("confirm-quota-reset");
    confirm.disabled = Boolean(attempt?.pending || refreshing);
    setText(confirm, t(attempt?.pending ? "正在重置…" : attempt?.error ? "重试重置" : "确认重置"));
    notice($("quota-reset-status"), attempt?.error || quotaResetNotice);
  }

  function savedQuotaReset() {
    try { return sessionStorage.getItem(quotaResetKey); }
    catch { return null; }
  }

  function rememberQuotaReset(id) {
    try {
      if (id) sessionStorage.setItem(quotaResetKey, id);
      else sessionStorage.removeItem(quotaResetKey);
    } catch {}
  }

  async function submitQuotaReset() {
    const attempt = quotaResetAttempt;
    if (!attempt || attempt.pending || usageRequests.has("/quotas/codex")) return;
    rememberQuotaReset(attempt.id);
    attempt.pending = true;
    attempt.error = "";
    renderQuotaReset();
    try {
      const result = await api("/quotas/codex/reset", {idempotency_key: attempt.id});
      if (savedQuotaReset() === attempt.id) rememberQuotaReset(null);
      if (quotaResetAttempt !== attempt) return;
      quotaResetAttempt = null;
      quotaResetNotice = result.message;
      quotaResetCount = null;
      const path = "/quotas/codex";
      const cached = usageReports.get(path);
      usageRequests.delete(path);
      if (cached) {
        usageReports.set(path, {...cached, value: {...cached.value, reset_credits: null}});
        persistUsageReport(path);
      }
      if (usageSection === "quota" && quotaProvider === "codex") loadQuota(true);
    } catch (problem) {
      attempt.error = problem.message;
    } finally {
      attempt.pending = false;
      renderQuotaReset();
    }
  }

  function quotaSummary(label, value) {
    const row = element("div", "", "quota-row quota-summary");
    row.append(element("span", label), element("strong", value));
    return row;
  }


  const quotaEngineDropdown = createDropdown("quota-engine-choice", id => {
    if (!id || id === quotaProvider) return;
    quotaProvider = id;
    loadQuota();
  }, () => quotaPage);
  quotaEngineDropdown.trigger.setAttribute("aria-label", t("选择额度引擎"));
  $("quota-engines").replaceChildren(quotaEngineDropdown.node);

  function renderQuotaEnginePicker(available = getAvailableProviders()) {
    quotaEngineDropdown.trigger.setAttribute("aria-label", t("选择额度引擎"));
    if (!available.length) {
      quotaEngineDropdown.node.hidden = true;
      quotaEngineDropdown.close();
      return;
    }
    quotaEngineDropdown.node.hidden = false;
    quotaEngineDropdown.render(quotaProvider, {
      choices: available.map(id => [id, engines[id].label, id]),
      placeholder: engines[quotaProvider]?.label ?? t("选择引擎"),
      fallbackProvider: engines[quotaProvider] ? quotaProvider : null,
    });
  }
  renderQuotaEnginePicker();

  function onAvailableEnginesChanged() {
    renderQuotaEnginePicker();
    if (usageSection === "quota") void loadQuota();
  }
  $("open-quota").addEventListener("click", event => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    history.pushState({quotaEntry: true}, "", event.currentTarget.hash);
    syncQuotaPage();
  });
  const usageSections = [...$("usage-tabs").querySelectorAll("[role=tab]")];
  for (const [index, choice] of usageSections.entries()) {
    choice.addEventListener("click", () => {
      const hash = choice.dataset.usageSection === "tokens" ? "#usage" : "#quota";
      history.replaceState(history.state, "", hash);
      syncQuotaPage();
    });
    choice.addEventListener("keydown", event => {
      const last = usageSections.length - 1;
      const next = {"ArrowLeft": (index + last) % usageSections.length,
        "ArrowRight": (index + 1) % usageSections.length, Home: 0, End: last}[event.key];
      if (next === undefined) return;
      event.preventDefault();
      usageSections[next].focus();
      usageSections[next].click();
    });
  }
  for (const choice of $("token-periods").children) {
    choice.addEventListener("click", () => {
      tokenPeriod = choice.value;
      for (const option of $("token-periods").children) {
        option.setAttribute("aria-pressed", String(option === choice));
      }
      renderTokenUsage();
    });
  }
  $("back-quota").addEventListener("click", () => {
    if (history.state?.quotaEntry) {
      history.back();
    } else {
      history.replaceState(null, "", location.pathname + location.search);
      syncQuotaPage();
    }
  });

  $("refresh-quota").addEventListener("click", () => {
    if (usageSection === "tokens") loadTokenUsage(true);
    else if (usageSection === "quota") loadQuota(true);
  });

  $("start-quota-reset").addEventListener("click", () => {
    quotaResetAttempt = {id: crypto.randomUUID()};
    quotaResetNotice = "";
    renderQuotaReset();
    $("confirm-quota-reset").focus();
  });
  $("cancel-quota-reset").addEventListener("click", () => {
    quotaResetAttempt = null;
    renderQuotaReset();
    $("start-quota-reset").focus();
  });
  $("confirm-quota-reset").addEventListener("click", submitQuotaReset);

  function onTimeZoneChanged(language, timeZone) {
    quotaDate = new Intl.DateTimeFormat(language, {
      timeZone, month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false,
    });
    usageDate = new Intl.DateTimeFormat(language, {timeZone, dateStyle: "medium", timeStyle: "short"});
    if (usageSection === "tokens") {
      renderUsageUpdated("token-updated", "/usage");
    } else if (usageSection === "quota") {
      renderUsageUpdated("quota-updated", "/quotas/" + quotaProvider);
      const cached = usageReports.get("/quotas/" + quotaProvider);
      if (cached) renderAccountQuota(cached.value);
    }
  }

  function onLanguageChanged(language, timeZone) {
    quotaAmount = new Intl.NumberFormat(language, {maximumFractionDigits: 2});
    onTimeZoneChanged(language, timeZone);
    if (usageSection) labelUsageRefresh();
    if (usageSection === "tokens") renderTokenUsage();
    else if (usageSection === "quota") renderQuotaReset();
  }

  function onPairedChanged(paired) {
    if (paired) {
      restoreUsageReports();
      const retryId = savedQuotaReset();
      if (retryId) quotaResetAttempt = {id: retryId, error: "上一次重置结果尚未确认。"};
      syncQuotaPage();
    } else {
      syncQuotaPage();
      const key = usageStorageKey ?? usageKey(getUsageIdentity().account);
      for (const path of usagePaths) {
        try { localStorage.removeItem(key + ":" + path); } catch {}
      }
      usageStorageKey = undefined;
      usagePairing = undefined;
      usageReports.clear();
      usageRequests.clear();
      renderTokenUsage();
      quotaResetAttempt = null;
      quotaResetNotice = "";
    }
  }

  return {
    quotaPage,
    syncQuotaPage,
    rememberQuotaReset,
    onLanguageChanged,
    onTimeZoneChanged,
    onPairedChanged,
    onAvailableEnginesChanged,
  };
}
