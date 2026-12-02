import {createConversationHelpers} from "/smart-teams.js";

const engines = {
  codex: {label: "Codex", short: "Codex", steering: true},
  claude: {label: "Claude Code", short: "Claude", steering: true},
  antigravity: {label: "Antigravity", short: "Antigravity", steering: true},
};
const providers = Object.keys(engines);
const $ = id => document.getElementById(id);
const devicePath = /^\/devices\/[\da-f]{32}\/$/;
const deviceScope = devicePath.test(location.pathname) ? location.pathname : "/";
const devicePrefix = deviceScope.slice(0, -1);
const devicesKey = "narolink.devices";
const bySession = (session, view) => session.provider === view.provider && session.id === view.sessionId;
const isNewView = view => !view.sessionId && !view.run && !view.snapshot && !view.attentionRun;
const emptyView = provider => ({
  provider, targetProvider: provider, needsModelReselect: null,
  sessionId: null, data: null, messages: [], warning: "", run: null, busy: false, snapshot: null, lastFinished: null, files: [],
  earlierRuns: [], runEpoch: 0,
  model: null, runModel: null, runProvider: null, historyModel: null, effort: null, fast: null, fastModel: null,
  permissionMode: undefined, permissionLoad: null, permissionSaving: false, permissionPersistence: true,
  collaborationMode: null, stopping: false,
  replyReveal: null, turnClockStartedAt: null, finishedTurnElapsed: null,
  location: "", cwd: "", sending: false, draftId: Symbol(),
  withdrawing: null, editingWithdrawn: false, otherDrafts: [],
  historyRevision: null, historyAgents: null, historyWarning: "", historyRestore: null, historyEpoch: 0,
  historyOpening: false, historyPending: false, historyLoaded: false, followLatest: true,
});
const activeTargetProvider = (target = view) => target.targetProvider || target.provider;
const activeRunProviderOf = (target = view) => target.snapshot?.active_provider || target.runProvider || target.provider;

let paired = false;
let filter = "all";
let provider = "codex";
let view = emptyView(provider);
let histories = new Map();
let models = new Map();
let modelRequests = new Map();
let modelLoading = new Set();
const modelChecked = new Set();
const modelRetryAt = new Map();
const modelRetryDelay = 30_000;
const modelErrors = new Map();
const projectsOpen = new Map();
const recoveredWithdrawals = new Map();
const outgoingMessages = new Map();
const recentHistory = new Map();
const historyMemoryLimit = 8;
const historyDiskLimit = 24;
const historyMemoryEntryBytes = 2 * 1024 * 1024;
const historyDiskEntryBytes = 24 * 1024 * 1024;
const historyDiskBytes = 96 * 1024 * 1024;
let historyDatabase;
let modelPanelKey = "";
let permissionPanelKey = "";
let permissionWrite = Promise.resolve();
let running = [];
const finishedRuns = new Set();
let attention = new Map();
let attentionReads = new Set();
let attentionVersion = 0;
let attentionFrame = null;
let lastCompleted = null;
let lastTitleRevision = 0;
let syncing = false;
let pairNotice = $("pair-notice");
let composerNotice = $("composer-notice");
let runWatcher = null;
let historyLoading = false;
let inventoryEpoch = 0;
let liveKey = "";
let runClockTimer;
let pendingKey = "";
const folderKey = "narolink.last-folder" + devicePrefix;
const projectKey = "narolink.last-project" + devicePrefix;
const modelPreferenceKey = id => "narolink.model-preference" + devicePrefix + ":" + id;
const sessionSpeedKey = (provider, sessionId, engine) =>
  "narolink.session-speed" + devicePrefix + ":" + JSON.stringify([provider, sessionId, engine]);
const modelCatalogKey = id => "narolink.model-catalog:v1:" + deviceScope + ":" + id;
const sendModeKey = "narolink.send-mode";
let sendMode = localStorage.getItem(sendModeKey) === "steer" ? "steer" : "queue";
const languageKey = "narolink.language";
const languageTrigger = $("interface-language");
const defaultLanguage = "zh-CN";
const translationIndex = new Map([["en", 0], ["ja", 1]]);
let language = defaultLanguage;
let translations = {};
const staticText = [...document.querySelectorAll("[data-i18n]")].map(node => [node, node.textContent]);
const staticAttributes = [...document.querySelectorAll("[data-i18n-attrs]")].flatMap(node =>
  node.dataset.i18nAttrs.split(" ").map(name => [node, name, node.getAttribute(name)]));
const notices = new Map();
const narrowLayout = matchMedia("(max-width: 740px)");
const settingsLayout = matchMedia("(max-width: 740px), (pointer: coarse) and (max-height: 600px)");
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
const composerSettings = [[$("models"), $("model-panel")], [$("permissions"), $("permission-panel")]];
const picker = $("destination-picker");
const questionDialog = $("question-dialog");
const deviceDialog = $("device-dialog");
const scanDialog = $("scan-dialog");
const scanVideo = $("scan-video");
const scanStatus = $("scan-status");
let scanSession = null;
const privacyDialog = $("privacy-dialog");
const agentDialog = $("agent-detail");
const clientIdsKey = "narolink.client-ids.v2";
let remoteRelayMode = false;
let cloudAccount = null;
let configuredProviders = null;
const accountProviderNames = {google: "Google", github: "GitHub", apple: "Apple", x: "X"};
const accountLinkKey = "narolink.account-link";
const accountLinkChannel = typeof BroadcastChannel === "function" ? new BroadcastChannel(accountLinkKey) : null;
let supportsAccountLinking = false;
let startingAccountLink = false;
let pendingAccountLink = null;
let activePairingPoll = null;
let webCryptoDb = null;

function isLoopbackOrigin() {
  return location.protocol === "http:" && ["127.0.0.1", "[::1]", "localhost"].includes(location.hostname);
}

function savedClientIds() {
  try {
    return new Map(Object.entries(JSON.parse(localStorage.getItem(clientIdsKey) || "{}")));
  } catch {
    return new Map();
  }
}

function rememberClientId(scope, clientId) {
  const map = savedClientIds();
  if (!clientId) map.delete(scope);
  else map.set(scope, clientId);
  localStorage.setItem(clientIdsKey, JSON.stringify(Object.fromEntries(map)));
}

function toBase64Url(bytes) {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function openCryptoDb() {
  webCryptoDb ??= new Promise(resolve => {
    const req = indexedDB.open("naro-client-crypto-v2", 1);
    req.onupgradeneeded = () => { req.result.createObjectStore("keys"); };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => resolve(null);
  }).catch(() => null);
  return webCryptoDb;
}

async function getOrCreateWebKeypair() {
  if (!crypto?.subtle) throw new Error("当前浏览器环境不支持 Web Crypto 安全密钥（需要 HTTPS）。");
  const db = await openCryptoDb();
  if (db) {
    const existing = await new Promise(resolve => {
      const tx = db.transaction("keys", "readonly");
      const req = tx.objectStore("keys").get("p256");
      req.onsuccess = () => resolve(req.result || null);
      req.onerror = () => resolve(null);
    });
    if (existing?.privateKey && existing?.publicKeyRaw instanceof Uint8Array) {
      return existing;
    }
  }
  const pair = await crypto.subtle.generateKey(
    {name: "ECDSA", namedCurve: "P-256"},
    false,
    ["sign", "verify"]
  );
  const rawPub = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
  const record = {privateKey: pair.privateKey, publicKeyRaw: rawPub, publicKeyB64: toBase64Url(rawPub)};
  if (db) {
    await new Promise(resolve => {
      const tx = db.transaction("keys", "readwrite");
      tx.objectStore("keys").put(record, "p256");
      tx.oncomplete = tx.onerror = tx.onabort = () => resolve();
    });
  }
  return record;
}

async function signWebMessage(messageBytes) {
  const {privateKey} = await getOrCreateWebKeypair();
  const sig = await crypto.subtle.sign({name: "ECDSA", hash: "SHA-256"}, privateKey, messageBytes);
  return toBase64Url(new Uint8Array(sig));
}

function concatBytes(...parts) {
  const total = parts.reduce((acc, p) => acc + p.length, 0);
  const out = new Uint8Array(total);
  let offset = 0;
  for (const p of parts) {
    out.set(p, offset);
    offset += p.length;
  }
  return out;
}

function parseV2Invite(raw) {
  const text = (raw || "").trim();
  const fromToken = (scopePath, token) => {
    const parts = token.split(".");
    if (parts.length !== 3 || parts[0] !== "v2" || !/^[\da-f]{32}$/.test(parts[1]) || parts[2].length < 32) {
      return null;
    }
    return {scope: scopePath, invite_id: parts[1], invite_secret: parts[2]};
  };
  if (text.startsWith("v2.")) {
    return devicePrefix ? fromToken(deviceScope, text) : null;
  }
  const url = connectionAddress(text);
  if (!url || !url.hash.startsWith("#invite=")) return null;
  if (url.origin !== location.origin) return null;
  const parsed = fromToken(url.pathname, url.hash.slice(8));
  return parsed ? {...parsed, url} : null;
}

function browserClientName() {
  const ua = navigator.userAgent || "";
  if (/iPhone/i.test(ua)) return "iPhone 浏览器";
  if (/iPad/i.test(ua)) return "iPad 浏览器";
  if (/Android/i.test(ua)) return "Android 浏览器";
  if (/Macintosh/i.test(ua)) return "Mac 浏览器";
  if (/Windows/i.test(ua)) return "Windows 浏览器";
  return "网页浏览器";
}

async function openPrivacyDialog() {
  privacyDialog.showModal();
  try {
    const resp = await fetch("/api/privacy", {cache: "no-store"});
    if (resp.ok) {
      const info = await resp.json();
      if (info.relay_url) setText($("privacy-relay-url"), t("中继服务器：{url}", {url: info.relay_url}));
      if (info.forwarded_content) setText($("privacy-forwarded"), info.forwarded_content);
      if (info.proxy_logs) setText($("privacy-logs"), info.proxy_logs);
      if (info.deletion_policy) setText($("privacy-deletion"), info.deletion_policy);
    }
  } catch {}
}

function updateGateMode() {
  const loginSection = $("auth-login-section");
  const remoteSection = $("remote-pair-section");
  const localSection = $("local-pair-section");
  const gateActions = $("gate-actions");
  const gateDevices = $("gate-devices");
  const showLogin = remoteRelayMode && !cloudAccount;
  const showRemotePair = remoteRelayMode && !!cloudAccount;
  loginSection.hidden = !showLogin;
  remoteSection.hidden = !showRemotePair;
  localSection.hidden = remoteRelayMode;
  if (gateActions) gateActions.hidden = showLogin;
  if (gateDevices) gateDevices.hidden = remoteRelayMode;
  if (showLogin) {
    const ret = encodeURIComponent(location.pathname + (location.hash === "#settings" ? "" : location.hash));
    let visibleCount = 0;
    for (const id of Object.keys(accountProviderNames)) {
      const link = $("login-" + id);
      if (!link) continue;
      link.href = `/api/auth/login/${id}?return_to=${ret}`;
      const enabled = configuredProviders ? configuredProviders.has(id) : false;
      link.hidden = !enabled;
      if (enabled) visibleCount++;
    }
    const emptyNote = $("oauth-empty-note");
    if (emptyNote) emptyNote.hidden = !configuredProviders || visibleCount > 0;
  }
  renderPairInstructions();
  renderAccountSettings();
}

function renderAccountDevices(devices = []) {
  const wrap = $("account-devices-wrap");
  const list = $("account-devices-list");
  const empty = $("account-devices-empty");
  if (!wrap || !list) return;
  wrap.hidden = false;
  const rows = deviceRows(devices);
  if (!rows.size) {
    list.replaceChildren();
    if (empty) empty.hidden = false;
    return;
  }
  if (empty) empty.hidden = true;
  list.replaceChildren(...Array.from(rows, ([targetScope, dev]) => {
    const btn = element("button", displayDeviceName(dev.name, targetScope), "saved-device");
    btn.type = "button";
    btn.disabled = !dev.online;
    btn.append(element("small", t(dev.online ? "在线" : "离线")));
    btn.addEventListener("click", async () => {
      if (targetScope === deviceScope) {
        if (await tryRenewAuthorizedClient()) return;
        await startRemoteInvitePairing({scope: deviceScope, invite_id: "", invite_secret: ""});
      } else {
        location.assign(`${targetScope}#connect`);
      }
    });
    return btn;
  }));
}

function renderAccountSettings() {
  const summary = $("account-settings-summary");
  const linkedText = $("settings-linked-providers");
  const choices = $("settings-link-accounts");
  $("settings-logout").hidden = !cloudAccount;
  $("settings-delete-wrap").hidden = !cloudAccount;
  if (!cloudAccount) {
    setText(summary, t(remoteRelayMode ? "尚未登录 Naro 账号。" : "当前为本机模式，无需云端登录。"));
    linkedText.hidden = true;
    choices.hidden = true;
    return;
  }
  const linked = new Set([cloudAccount.provider, ...(cloudAccount.providers || [])]);
  const provider = accountProviderNames[cloudAccount.provider] || cloudAccount.provider;
  setText(summary, t("已通过 {provider} 登录", {provider}));
  linkedText.hidden = linked.size < 2;
  if (!linkedText.hidden) {
    const labels = Array.from(linked, id => accountProviderNames[id] || id);
    setText(linkedText, t("已绑定：{providers}", {providers: new Intl.ListFormat(language).format(labels)}));
  }
  const available = Object.keys(accountProviderNames).filter(id => configuredProviders?.has(id) && !linked.has(id));
  choices.hidden = !supportsAccountLinking || !available.length;
  $("settings-link-providers").replaceChildren(...available.map(id => {
    if (pendingAccountLink?.provider === id && pendingAccountLink.continueURL && !pendingAccountLink.opened) {
      const entry = element("a", t("使用 " + accountProviderNames[id] + " 继续"), "secondary");
      entry.href = pendingAccountLink.continueURL;
      entry.target = "_blank";
      entry.rel = "noopener";
      entry.addEventListener("click", () => {
        pendingAccountLink.opened = true;
        setTimeout(renderAccountSettings, 0);
      });
      return entry;
    }
    const entry = button(t("绑定 {provider}", {provider: accountProviderNames[id]}), "secondary", () => linkAccount(id));
    entry.disabled = startingAccountLink;
    return entry;
  }));
}

async function linkAccount(provider) {
  if (!cloudAccount || startingAccountLink) return;
  const userID = cloudAccount.user_id;
  const id = crypto.randomUUID?.();
  let popup = id && accountLinkChannel && window.open("about:blank", "_blank");
  if (popup) {
    popup.opener = null;
    try {
      popup.sessionStorage.setItem(accountLinkKey, id);
    } catch {
      popup.close();
      popup = null;
    }
  }
  pendingAccountLink = {id, userID, provider};
  startingAccountLink = true;
  renderAccountSettings();
  notice($("account-settings-notice"), "");
  try {
    const back = new URL(location.href);
    if (!popup && id && accountLinkChannel) back.searchParams.set("account_link", id);
    const returnTo = encodeURIComponent(back.pathname + back.search + "#settings");
    const resp = await fetch("/api/account/link/web/start?return_to=" + returnTo, {
      method: "POST", headers: {"Content-Type": "application/json"}, body: JSON.stringify({provider}), cache: "no-store",
    });
    const data = await resp.json().catch(() => ({}));
    if (!resp.ok || !data.auth_url) throw new Error(data.error || "账号绑定失败，请重试。");
    const url = new URL(data.auth_url);
    if (url.protocol !== "https:" && !(isLoopbackOrigin() && url.protocol === "http:" && url.hostname === location.hostname)) {
      throw new Error("账号绑定失败，请重试。");
    }
    if (cloudAccount?.user_id !== userID) {
      popup?.close();
      return;
    }
    if (popup) {
      if (!popup.closed) popup.location.replace(url.href);
    } else {
      // An ordinary link lets popup-restricted browsers keep the chat and its attachments in this tab.
      pendingAccountLink.continueURL = url.href;
    }
  } catch (problem) {
    popup?.close();
    notice($("account-settings-notice"), problem.message || "账号绑定失败，请重试。");
  } finally {
    startingAccountLink = false;
    renderAccountSettings();
    $("settings-link-providers").querySelector("a")?.focus();
  }
}

accountLinkChannel?.addEventListener("message", async ({data}) => {
  if (!pendingAccountLink || data?.id !== pendingAccountLink.id || pendingAccountLink.userID !== cloudAccount?.user_id) return;
  const {userID} = pendingAccountLink;
  pendingAccountLink = null;
  if (data.error) {
    renderAccountSettings();
    notice($("account-settings-notice"), data.error);
    return;
  }
  const account = await fetchCloudAccount();
  if (cloudAccount?.user_id !== userID) return;
  if (account?.user_id !== userID) {
    notice($("account-settings-notice"), "账号绑定失败，请重试。");
    return;
  }
  cloudAccount = account;
  $("settings-link-accounts").open = false;
  renderAccountSettings();
});

window.addEventListener("focus", async () => {
  const attempt = pendingAccountLink;
  if (!attempt?.opened || (accountLinkChannel && attempt.id)) return;
  const account = await fetchCloudAccount();
  if (pendingAccountLink !== attempt || account?.user_id !== attempt.userID || cloudAccount?.user_id !== attempt.userID) return;
  if (!account.providers?.includes(attempt.provider)) return;
  pendingAccountLink = null;
  cloudAccount = account;
  renderAccountSettings();
});

function cancelRemotePairing() {
  if (activePairingPoll) {
    clearTimeout(activePairingPoll.timer);
    activePairingPoll.cancelled = true;
    activePairingPoll = null;
  }
  $("pair-verify-card").hidden = true;
  if ($("account-devices-wrap")) $("account-devices-wrap").hidden = false;
}

async function startRemoteInvitePairing(parsed) {
  cancelRemotePairing();
  if (!parsed) {
    notice(pairNotice, "请扫描二维码或粘贴目标电脑「添加设备」生成的完整邀请链接。");
    return false;
  }
  if (parsed.scope !== deviceScope) {
    location.assign(`${parsed.scope}#invite=v2.${parsed.invite_id}.${parsed.invite_secret}`);
    return true;
  }
  const encoder = new TextEncoder();
  notice(pairNotice, "");
  try {
    const kp = await getOrCreateWebKeypair();
    const ch = await api("/pair/challenge", {
      invite_id: parsed.invite_id,
      invite_secret: parsed.invite_secret,
      client_name: browserClientName(),
      client_type: "web",
      public_key_alg: "p256",
      public_key: kp.publicKeyB64,
    });
    const signMsg = concatBytes(
      encoder.encode(`naro-pair-v2\0${ch.device_id}\0${parsed.invite_id}\0${ch.challenge_nonce}\0`),
      kp.publicKeyRaw
    );
    const signature = await signWebMessage(signMsg);
    const req = await api("/pair/request", {
      request_id: ch.request_id,
      invite_id: parsed.invite_id,
      invite_secret: parsed.invite_secret,
      signature,
    });
    setText($("pair-verify-code"), req.verification_code);
    $("pair-verify-card").hidden = false;
    if ($("account-devices-wrap")) $("account-devices-wrap").hidden = true;

    const session = {cancelled: false, timer: null};
    activePairingPoll = session;
    const poll = async () => {
      if (session.cancelled) return;
      try {
        const ts = Math.floor(Date.now() / 1000);
        const compSig = await signWebMessage(encoder.encode(`naro-pair-complete-v2\0${req.request_id}\0${ts}`));
        const res = await api("/pair/complete", {
          request_id: req.request_id,
          timestamp: ts,
          signature: compSig,
        });
        if (session.cancelled) return;
        if (res.status === "pending") {
          session.timer = setTimeout(poll, 1200);
          return;
        }
        cancelRemotePairing();
        if (res.client_id) rememberClientId(deviceScope, res.client_id);
        if (!paired) forgetHistory();
        forgetModelCatalogs();
        setPaired(true, res.name);
      } catch (problem) {
        if (session.cancelled) return;
        cancelRemotePairing();
        notice(pairNotice, problem.message);
      }
    };
    session.timer = setTimeout(poll, 900);
    return true;
  } catch (problem) {
    cancelRemotePairing();
    notice(pairNotice, problem.message);
    return false;
  }
}

async function tryRenewAuthorizedClient() {
  const clientId = savedClientIds().get(deviceScope);
  if (!clientId || !devicePrefix) return false;
  const deviceId = deviceScope.slice(9, -1);
  const encoder = new TextEncoder();
  try {
    const ch = await api("/auth/renew/challenge", {client_id: clientId});
    const sig = await signWebMessage(encoder.encode(`naro-renew-v2\0${deviceId}\0${clientId}\0${ch.challenge_nonce}`));
    const res = await api("/auth/renew", {
      client_id: clientId,
      challenge_id: ch.challenge_id,
      signature: sig,
    });
    if (res.paired) {
      setPaired(true, res.name);
      return true;
    }
  } catch (problem) {
    if (problem.code === "device_revoked" || problem.status === 401) {
      rememberClientId(deviceScope, null);
      if (problem.code === "device_revoked") notice(pairNotice, problem.message);
    }
  }
  return false;
}

const settingsDialog = $("settings-dialog");
const settingsPage = $("settings-page");
const settingsContent = $("settings-content");
const settingsScroll = $("settings-scroll");
let dismissSettingsMenu = null;
const filePreviewDialog = $("file-preview");
let filePreview = null;
// A page is bound to one device. Keep image bytes in memory for its pairing only.
const chatImages = new Map();
const chatImageRequests = new Map();
const chatImageLimit = 64;
const chatImageByteLimit = 48 * 1024 * 1024;
let chatImageBytes = 0;
let remoteFileAccess;
const workspaceImageThumbnails = new WeakMap();
const pendingThumbnails = new WeakMap();
const thumbnailUrls = new WeakMap();
const thumbnailObserver = new IntersectionObserver(entries => {
  for (const {target, isIntersecting} of entries) {
    if (!isIntersecting) continue;
    const load = pendingThumbnails.get(target);
    stopObservingThumbnail(target);
    if (target.isConnected) load?.();
  }
}, {rootMargin: "240px"});
const quotaPage = $("quota-page");
let usageSection = null;
let tokenPeriod = "24h";
let tokenRequest = 0;
const usageReports = new Map();
const usageRequests = new Map();
const usageRefreshInterval = 30_000;
let quotaDate;
let quotaAmount;
let quotaProvider = "codex";
let quotaRequest = 0;
let chatScroll = null;
let quotaResetCount = null;
let quotaLoadFailed = false;
let quotaResetAttempt = null;
let quotaResetNotice = "";
const quotaResetKey = "narolink.quota-reset" + devicePrefix;
let deviceName = savedDevices().get(deviceScope) || "";
let questionForm = null;
let promptComposing = false;
const conversation = $("conversation");
const runningList = $("running-list");
const runningSpinnerPeriod = 900;
let runningSpinnerFrame = null;
const destinationOptions = new Map();
const renderedLists = new WeakMap();
let pickerTrigger = null;

function t(source, values) {
  const pattern = Object.hasOwn(translations, source) ? translations[source][translationIndex.get(language)] : undefined;
  const text = pattern ?? source;
  return values ? text.replace(/\{(\w+)\}/g, (match, name) => Object.hasOwn(values, name) ? values[name] : match) : text;
}

function elapsedLabel(seconds, running) {
  const duration = [[Math.floor(seconds / 3600), "{count} 小时"],
    [Math.floor(seconds / 60 % 60), "{count} 分钟"], [seconds % 60, "{count} 秒"]]
    .filter(([count, unit]) => count || seconds === 0 && unit === "{count} 秒")
    .map(([count, unit]) => t(unit, {count})).join(" ");
  return t(running ? "已运行 {duration}" : "用时 {duration}", {duration});
}

function applyLanguage(selected) {
  language = translationIndex.has(selected) ? selected : defaultLanguage;
  document.documentElement.lang = language;
  for (const btn of document.querySelectorAll(".gate-lang-btn")) {
    btn.setAttribute("aria-pressed", String(btn.dataset.lang === language));
  }
  quotaDate = new Intl.DateTimeFormat(language, {
    month: "long", day: "numeric", hour: "2-digit", minute: "2-digit", hourCycle: "h23",
  });
  quotaAmount = new Intl.NumberFormat(language, {maximumFractionDigits: 2});
  for (const [node, source] of staticText) setText(node, t(source));
  for (const [node, name, source] of staticAttributes) node.setAttribute(name, t(source));
  renderLanguageChoice(language);
  renderSendModeChoice(sendMode);
  renderAppearanceChoice(window.naroAppearance.preference);
  renderAccountSettings();
  for (const [node, source] of notices) setText(node, t(source));
  renderPairInstructions();
  if (paired) {
    setConnection(!$("network-status").classList.contains("offline"));
    for (const field of questionForm?.fields ?? []) field.translate();
    paint();
    if (typeof renderGit === "function") renderGit();
    if (usageSection) labelUsageRefresh();
    if (usageSection === "tokens") renderTokenUsage();
    else if (usageSection === "quota") {
      const cached = usageReports.get("/quotas/" + quotaProvider);
      if (cached) renderAccountQuota(cached.value);
      renderQuotaReset();
    }
  }
}

function renderPairInstructions() {
  let source;
  if (remoteRelayMode && !cloudAccount) {
    source = "登录你的 Naro 账号以访问名下远程电脑。";
  } else if (remoteRelayMode) {
    source = "点击下方电脑即可连接；首次连接会在目标电脑弹出授权确认。";
  } else if ($("pair-submit").hidden) {
    source = "扫描电脑「设备连接」中的二维码，或从设备列表选择已配对的电脑。";
  } else {
    source = "扫描电脑「设备连接」中的二维码，或输入配对码。";
  }
  setText($("pair-instructions"), t(source));
}

function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

function scrollToLatest() {
  if ((isNewView(view) && $("live").hidden) || !view.followLatest || !chatPageVisible()) return;
  const bottom = Math.max(0, conversation.scrollHeight - conversation.clientHeight);
  if (Math.abs(conversation.scrollTop - bottom) > 0.5) conversation.scrollTop = bottom;
}

function notice(node, text) {
  if (node === composerNotice) node.classList.remove("is-feedback");
  if (text) notices.set(node, text);
  else notices.delete(node);
  setText(node, text ? t(text) : "");
  node.hidden = !text;
}

function feedback(text) {
  notice(composerNotice,text);
  composerNotice.classList.add("is-feedback");
}

function element(tag, text = "", className = "") {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function renderList(parent, items) {
  const previous = renderedLists.get(parent) || new Map();
  const next = new Map();
  for (const [key, value, render] of items) {
    const signature = JSON.stringify([language, value]);
    const cached = previous.get(key);
    const node = cached && cached.signature === signature ? cached.node : render(cached?.node);
    next.set(key, {signature, node});
  }
  for (const [key, {node}] of previous) {
    if (next.get(key)?.node !== node) {
      releaseThumbnails(node);
      node.remove();
    }
  }
  let cursor = parent.firstElementChild;
  for (const {node} of next.values()) {
    if (cursor !== node) parent.insertBefore(node, cursor);
    cursor = node.nextElementSibling;
  }
  renderedLists.set(parent, next);
}

function savedDevices() {
  try {
    return new Map(Object.entries(JSON.parse(localStorage.getItem(devicesKey) || "{}"))
      .filter(([path, name]) => (path === "/" || devicePath.test(path)) && typeof name === "string"));
  } catch {
    return new Map();
  }
}

function rememberDevice(name) {
  const devices = savedDevices();
  if (name === null) devices.delete(deviceScope);
  else devices.set(deviceScope, name);
  localStorage.setItem(devicesKey, JSON.stringify(Object.fromEntries(devices)));
}

function deviceRows(accountDevices, saved = new Map()) {
  const rows = new Map();
  for (const dev of accountDevices) {
    const path = `/devices/${dev.id}/`;
    if (devicePath.test(path) && !rows.has(path)) {
      rows.set(path, {name: dev.name || saved.get(path) || defaultDeviceName(path), online: dev.online});
    }
  }
  for (const [path, name] of saved) {
    if (!rows.has(path)) rows.set(path, {name: name || defaultDeviceName(path), online: false});
  }
  return rows;
}

function openHistoryDatabase() {
  historyDatabase ??= new Promise(resolve => {
    const request = indexedDB.open("narolink-conversation-history", 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore("transcripts");
      request.result.createObjectStore("entries");
    };
    request.onsuccess = () => {
      const database = request.result;
      database.onversionchange = () => database.close();
      resolve(database);
    };
    request.onerror = request.onblocked = () => resolve(null);
  }).catch(() => null);
  return historyDatabase;
}

async function withHistoryStore(action) {
  try {
    const database = await openHistoryDatabase();
    if (!database) return;
    return await new Promise((resolve, reject) => {
      const transaction = database.transaction(["transcripts", "entries"], "readwrite");
      const request = action(transaction.objectStore("transcripts"), transaction.objectStore("entries"));
      transaction.oncomplete = () => resolve(request?.result);
      transaction.onabort = () => reject(transaction.error);
    });
  } catch {
    // History remains available from the computer when browser storage is unavailable.
  }
}

function historyKey(target) {
  return [deviceScope, target.provider, target.sessionId];
}

function recentHistoryKey(target) {
  return JSON.stringify(target.sessionId ? historyKey(target) : [deviceScope, target.provider, "run", target.run]);
}

function updateRecentHistory(key, update) {
  const entry = {...recentHistory.get(key), ...update};
  recentHistory.delete(key);
  if (entry.transcript || entry.live) recentHistory.set(key, entry);
  if (recentHistory.size > historyMemoryLimit) recentHistory.delete(recentHistory.keys().next().value);
}

function rememberRecentHistory(target, transcript) {
  updateRecentHistory(recentHistoryKey(target), {transcript});
}

function rememberVisibleRun(target) {
  if (!target.sessionId && !target.run) return;
  const {snapshot, earlierRuns, turnClockStartedAt} = target;
  const live = (snapshot || earlierRuns.length) && new Blob([JSON.stringify([snapshot, earlierRuns])]).size <= historyMemoryEntryBytes
    ? {snapshot, earlierRuns, turnClockStartedAt, engine: activeTargetProvider(target), fast: target.fast, fastModel: target.fastModel}
    : null;
  updateRecentHistory(recentHistoryKey(target), {live});
}

function restoreHistory(target, transcript) {
  const revision = transcript.revision ?? null;
  if (target.historyRevision !== revision || target.messages.length !== transcript.messages.length) {
    target.finishedTurnElapsed = null;
  }
  target.messages = transcript.messages;
  if (Array.isArray(transcript.agents)) target.historyAgents = transcript.agents;
  target.historyRevision = revision;
  target.historyModel = transcript.model ?? null;
  target.historyWarning = target.warning = transcript.warning ?? "";
  target.historyLoaded = true;
}

function saveHistory(target, transcript) {
  const key = historyKey(target);
  const payload = JSON.stringify(transcript);
  const bytes = payload.length > historyDiskEntryBytes ? Infinity : new Blob([payload]).size;
  rememberRecentHistory(target, bytes <= historyMemoryEntryBytes ? transcript : null);
  if (bytes > historyDiskEntryBytes) {
    forgetHistory(target);
    return;
  }
  void withHistoryStore((records, entries) => {
    const stored = records.get(key);
    stored.onsuccess = () => {
      if (stored.result?.payload === payload) return;
      records.put({payload, bytes}, key);
      entries.put({key, bytes, touched: Date.now()}, key);
      const all = entries.getAll();
      all.onsuccess = () => {
        const ordered = all.result.sort((a, b) => b.touched - a.touched);
        let total = 0;
        for (const [index, entry] of ordered.entries()) {
          total += entry.bytes;
          if (index >= historyDiskLimit || total > historyDiskBytes) {
            records.delete(entry.key);
            entries.delete(entry.key);
          }
        }
      };
    };
  });
}

function touchHistoryEntry(entries, key) {
  const request = entries.get(key);
  request.onsuccess = () => {
    if (request.result) entries.put({...request.result, touched: Date.now()}, key);
  };
}

async function readHistory(target) {
  const key = historyKey(target);
  const record = await withHistoryStore((records, entries) => {
    touchHistoryEntry(entries, key);
    return records.get(key);
  });
  if (record) {
    try {
      const transcript = JSON.parse(record.payload);
      if (Array.isArray(transcript?.messages)) return {transcript, bytes:record.bytes};
    } catch {}
  }
}

function restoreRecentHistory(target) {
  const key = recentHistoryKey(target);
  const cached = recentHistory.get(key);
  if (!cached) return;
  updateRecentHistory(key);
  if (cached.transcript) restoreHistory(target, cached.transcript);
  const live = cached.live;
  if (!live) return;
  target.earlierRuns = live.earlierRuns.slice();
  if (!live.snapshot) return;
  if (live.snapshot.status === "running" && finishedRuns.has(live.snapshot.id)) return;
  if (target.run && target.run !== live.snapshot.id) {
    retainEarlierRun(target, live.snapshot);
    return;
  }
  target.snapshot = live.snapshot;
  target.runModel = live.snapshot.model ?? target.runModel;
  target.runProvider = live.snapshot.active_provider ?? target.runProvider;
  target.turnClockStartedAt = live.turnClockStartedAt;
  if (!target.sessionId && activeTargetProvider(target) === live.engine) {
    target.fast = live.fast;
    target.fastModel = live.fastModel;
  }
  if (live.snapshot.status === "running") {
    target.run = live.snapshot.id;
    target.busy = true;
    target.restoringRun = true;
  } else {
    target.run = null;
    target.busy = false;
    target.lastFinished = live.snapshot.id;
  }
}

function forgetHistory(target = null) {
  if (target) {
    const key = historyKey(target);
    recentHistory.delete(JSON.stringify(key));
  } else {
    recentHistory.clear();
  }
  void withHistoryStore((records, entries) => {
    const selector = target ? historyKey(target) : IDBKeyRange.bound([deviceScope], [deviceScope, []]);
    records.delete(selector);
    entries.delete(selector);
  });
}

function showDevices() {
  const render = () => {
    const saved = savedDevices();
    const rows = deviceRows(cloudAccount?.devices || [], saved);
    const devices = Array.from(rows, ([path, dev]) => {
      const current = paired && path === deviceScope;
      const online = current ? !$("network-status").classList.contains("offline") : dev.online;
      const row = element(saved.has(path) || online ? "a" : "button", displayDeviceName(dev.name, path), "saved-device");
      if (row.tagName === "A") row.href = saved.has(path) ? path : `${path}#connect`;
      else { row.type = "button"; row.disabled = true; }
      if (current) row.setAttribute("aria-current", "page");
      row.append(element("small", t(online ? "在线" : "离线")));
      return row;
    });
    $("saved-devices").replaceChildren(...devices);
    $("saved-devices").hidden = devices.length === 0;
  };
  render();
  $("disconnect").hidden = !paired;
  notice($("device-notice"), "");
  deviceDialog.showModal();
  if (remoteRelayMode) void loadCloudAccount().then(() => { if (deviceDialog.open) render(); });
}

function connectionAddress(value) {
  try {
    const url = new URL(value.trim());
    const allowed = url.protocol === "https:" ||
      (url.protocol === "http:" && ["127.0.0.1", "[::1]"].includes(url.hostname));
    if (allowed && (url.pathname === "/" || devicePath.test(url.pathname)) &&
        !url.username && !url.password && !url.search) return url;
  } catch {}
  return null;
}

function stopScanner() {
  const session = scanSession;
  if (!session) return;
  scanSession = null;
  clearTimeout(session.timer);
  session.worker?.terminate();
  scanVideo.srcObject?.getTracks().forEach(track => track.stop());
  scanVideo.srcObject = null;
}

function closeScanner() {
  stopScanner();
  scanDialog.close();
}

async function startScanner() {
  if (scanDialog.open) return;
  scanDialog.showModal();
  if (!navigator.mediaDevices?.getUserMedia) {
    notice(scanStatus, "此浏览器无法使用相机。可以使用手机系统相机扫码，或手动连接。");
    return;
  }

  const session = {worker: null, timer: null};
  scanSession = session;
  const fail = message => {
    if (scanSession !== session) return;
    stopScanner();
    notice(scanStatus, message);
  };
  notice(scanStatus, "正在打开相机…");
  try {
    const stream = await navigator.mediaDevices.getUserMedia({video: {facingMode: {ideal: "environment"}}, audio: false});
    if (scanSession !== session) {
      stream.getTracks().forEach(track => track.stop());
      return;
    }
    scanVideo.srcObject = stream;
    await scanVideo.play();
    if (scanSession !== session) return;
    for (const track of stream.getVideoTracks()) {
      track.addEventListener("ended", () => fail("相机已关闭，请关闭扫码窗口后重试。"));
    }

    const canvas = document.createElement("canvas");
    const context = canvas.getContext("2d", {willReadFrequently: true});
    if (!context) throw new Error("Camera frames are unavailable");
    const worker = new Worker("/qr-worker.js");
    session.worker = worker;
    const nextFrame = () => { session.timer = setTimeout(readFrame, 120); };
    function readFrame() {
      if (scanSession !== session) return;
      const {videoWidth, videoHeight, readyState} = scanVideo;
      if (readyState < 2 || !videoWidth || !videoHeight) return nextFrame();
      const scale = Math.min(1, 720 / Math.max(videoWidth, videoHeight));
      const width = Math.max(1, Math.round(videoWidth * scale));
      const height = Math.max(1, Math.round(videoHeight * scale));
      if (canvas.width !== width || canvas.height !== height) {
        canvas.width = width;
        canvas.height = height;
      }
      context.drawImage(scanVideo, 0, 0, width, height);
      const {data} = context.getImageData(0, 0, width, height);
      worker.postMessage({width, height, data}, [data.buffer]);
    }
    worker.addEventListener("message", ({data}) => {
      if (scanSession !== session) return;
      if (data) {
        const url = connectionAddress(data);
        if (url && (/^#pair=\d{8}$/.test(url.hash) || /^#invite=v2\.[\da-f]{32}\.[A-Za-z0-9_-]{32,}$/.test(url.hash))) {
          closeScanner();
          if (deviceDialog.open) deviceDialog.close();
          if (url.hash.startsWith("#invite=")) {
            if (url.origin === location.origin && url.pathname === location.pathname) {
              void startRemoteInvitePairing(parseV2Invite(url.href));
            } else {
              location.assign(url.href);
            }
            return;
          }
          if (!(paired && url.origin === location.origin && url.pathname === location.pathname)) {
            location.assign(url.href);
          }
          return;
        }
        notice(scanStatus, "请扫描 Naro 电脑端「设备连接」里的配对二维码。");
      }
      nextFrame();
    });
    worker.addEventListener("error", () => fail("扫码功能未能加载，请关闭扫码窗口后重试。"));
    notice(scanStatus, "将电脑「设备连接」里的二维码对准取景框。");
    readFrame();
  } catch (problem) {
    fail(problem.name === "NotAllowedError"
      ? "请允许浏览器使用相机，或关闭扫码窗口后手动连接。"
      : "无法打开相机。可以使用手机系统相机扫码，或手动连接。");
  }
}

function scopedAsset(path) {
  return path?.startsWith("/api/") ? devicePrefix + path : path;
}

const OFFLINE_NOTICES = new Set([
  "电脑未连接。请打开 Naro。",
  "无法连接电脑。请确认 Naro 和远程网络仍在运行。",
  "电脑连接已断开，请确认状态后再重试",
]);
const REMOTE_FILE_ACCESS_NOTICE = "远程文件访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问文件」。";
const REMOTE_GIT_ACCESS_NOTICE = "远程 Git 访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问 Git」。";
const REMOTE_ACCESS_NOTICES = new Map([
  ["remote_file_access_disabled", REMOTE_FILE_ACCESS_NOTICE],
  ["remote_git_access_disabled", REMOTE_GIT_ACCESS_NOTICE],
]);

async function api(path, body, {quiet = false, binary = false} = {}) {
  const retryDelays = path === "/access" || path === "/logout" ? [] : [700, 1200];
  let attempt = 0;
  while (true) {
    let response;
    try {
      response = await fetch(devicePrefix + "/api" + path, body === undefined
        ? {cache: "no-store"}
        : {method: "POST", cache: "no-store", headers: {"Content-Type": "application/json"}, body: JSON.stringify(body)});
    } catch {
      if (body === undefined && attempt === 0) {
        attempt += 1;
        await new Promise((resolve) => setTimeout(resolve, 300));
        continue;
      }
      if (!quiet) setConnection(false);
      throw new Error("无法连接电脑。请确认 Naro 和远程网络仍在运行。");
    }
    const json = response.status === 204 || (binary && response.ok) ? null : await response.json().catch(() => ({}));
    if (response.status === 503 && json?.online === false && attempt < retryDelays.length) {
      const delay = retryDelays[attempt];
      attempt += 1;
      await new Promise((resolve) => setTimeout(resolve, delay));
      continue;
    }
    if (!quiet) setConnection(json?.online !== false);
    if (!response.ok) {
      if (response.status === 401 && !path.startsWith("/pair") && !path.startsWith("/auth/")) {
        if (json?.code === "device_revoked") rememberClientId(deviceScope, null);
        setPaired(false);
        if (json?.error) notice(pairNotice, json.error);
      }
      const accessNotice = response.status === 403 ? REMOTE_ACCESS_NOTICES.get(json?.code) : undefined;
      const error = accessNotice || json?.error;
      const problem = new Error(error || t("电脑端返回错误（{status}）", {status: response.status}));
      problem.status = response.status;
      problem.code = json?.code;
      throw problem;
    }
    return binary ? response.blob() : json;
  }
}

function defaultDeviceName(path) {
  return path === "/" ? "当前电脑" : "设备 " + path.slice(9, 15);
}

function displayDeviceName(name, path) {
  if (name === defaultDeviceName(path)) {
    return path === "/" ? t("当前电脑") : t("设备 {id}", {id: path.slice(9, 15)});
  }
  return name === "Naro 电脑" ? t(name) : name;
}

function setConnection(online) {
  const label = $("network-status");
  const status = t(online ? "已连接" : "未连接");
  const name = displayDeviceName(deviceName, deviceScope);
  setText(label, name || t(online ? "已连接电脑" : "电脑未连接"));
  label.title = name ? name + " · " + status : "";
  label.setAttribute("aria-label", label.title || label.textContent);
  label.classList.toggle("offline", !online);
  if (online && OFFLINE_NOTICES.has(notices.get(composerNotice))) {
    notice(composerNotice, "");
  }
}

function syncHomeVisibility() {
  $("gate").hidden = paired || !settingsPage.hidden;
  $("workspace").hidden = !paired || !settingsPage.hidden;
}

function setPaired(value, name) {
  paired = value;
  syncHomeVisibility();
  if (value) {
    restoreModelCatalogs();
    void openHistoryDatabase();
    deviceName = name || deviceName || defaultDeviceName(deviceScope);
    rememberDevice(deviceName);
    setConnection(!$("network-status").classList.contains("offline"));
    notice(pairNotice, "");
    $("pair-code").value = "";
    startNew(provider);
    // Compare once per provider on startup, then reuse throughout this page's lifetime.
    for (const id of providers) if (id !== provider) void loadModels(id);
    const retryId = savedQuotaReset();
    if (retryId) quotaResetAttempt = {id: retryId, error: "上一次重置结果尚未确认。"};
    syncQuotaPage();
    helperUI.setPaired(true);
    refreshHistories(false);
    syncRunning();
  } else {
    helperUI.setPaired(false);
    forgetHistory();
    clearChatImages();
    releaseThumbnails($("workspace"));
    remoteFileAccess = undefined;
    stopWatchingRun();
    drawer(false);
    closePicker();
    if (settingsDialog.open) settingsDialog.close();
    if (filePreviewDialog.open) filePreviewDialog.close();
    closeAgentOverview();
    if (agentDialog.open) agentDialog.close();
    syncQuotaPage();
    chatScroll = null;
    usageReports.clear();
    usageRequests.clear();
    renderTokenUsage();
    $("quota-details").replaceChildren();
    quotaResetAttempt = null;
    quotaResetNotice = "";
    ++inventoryEpoch;
    historyLoading = false;
    clearFiles(view);
    for (const entry of outgoingMessages.values()) releaseFiles(entry.draft.files);
    outgoingMessages.clear();
    for (const {draft} of recoveredWithdrawals.values()) releaseFiles(draft.files);
    recoveredWithdrawals.clear();
    view = emptyView(provider);
    histories = new Map();
    forgetModelCatalogs();
    closeComposerSettings();
    closeSessionSurfaces(false,true);
    running = [];
    finishedRuns.clear();
    attention = new Map();
    attentionReads = new Set();
    ++attentionVersion;
    renderQuestion();
  }
}

function chatPageVisible() {
  return paired && quotaPage.hidden && settingsPage.hidden;
}

function saveChatPage() {
  if (chatPageVisible()) chatScroll = {view, top: conversation.scrollTop};
  if (questionDialog.open) {
    questionDialog.close();
    if (questionForm) questionForm.deferred = true;
  }
}

function restoreChatPage() {
  if (!chatPageVisible()) return;
  if (view.followLatest) scrollToLatest();
  else if (view === chatScroll?.view) conversation.scrollTop = chatScroll.top;
  chatScroll = null;
  if (questionForm?.deferred) {
    questionForm.deferred = false;
    openQuestion();
  }
  scheduleAttentionRead();
}

function syncQuotaPage() {
  const section = paired ? {"#usage": "tokens", "#quota": "quota"}[location.hash] ?? null : null;
  if (section === usageSection) return;
  const open = section !== null;
  const entering = open && !usageSection;
  usageSection = section;
  ++quotaRequest;
  ++tokenRequest;
  if (entering) {
    saveChatPage();
    quotaProvider = view.provider;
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
    for (const choice of $("usage-tabs").children) {
      choice.setAttribute("aria-pressed", String(choice.dataset.usageSection === section));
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

function labelUsageRefresh() {
  const label = t(usageSection === "tokens" ? "刷新用量" : "刷新额度");
  const refresh = $("refresh-quota");
  refresh.setAttribute("aria-label", label);
  refresh.title = label;
}

function refreshUsageReport(path, force) {
  const pending = usageRequests.get(path);
  if (pending) return pending;
  const cached = usageReports.get(path);
  if (!force && cached && performance.now() - cached.updated < usageRefreshInterval) return null;
  const request = api(path).then(value => {
    if (usageRequests.get(path) !== request) return null;
    const report = cached && JSON.stringify(cached.value) === JSON.stringify(value) ? cached.value : value;
    usageReports.set(path, {value: report, updated: performance.now()});
    return report;
  }).finally(() => {
    if (usageRequests.get(path) === request) usageRequests.delete(path);
  });
  usageRequests.set(path, request);
  return request;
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
  setUsageRefreshing(pending);
  notice(status, !cached && pending ? "正在读取 Token 用量…" : "");
  if (!pending) return;
  try {
    const report = await pending;
    if (request === tokenRequest && report) {
      if (report !== cached) renderTokenUsage();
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
  const grandTotal = period.total ? period.total.input_tokens + period.total.output_tokens : 0;
  const anyPartial = period.providers.some(provider => provider.partial);

  const hero = element("section", "", "token-hero");
  const heroHead = element("div", "", "token-hero-head");
  heroHead.append(element("h2", t("总消耗")));
  if (anyPartial) {
    heroHead.append(element("p", t("部分 Token 记录暂不可用。"), "token-note"));
  }
  hero.append(heroHead);
  if (period.total) {
    const total = element("strong", formatTokenCount(grandTotal), "token-total");
    total.title = quotaAmount.format(grandTotal) + " Tokens";
    total.append(element("small", "Tokens"));
    hero.append(total);
    if (grandTotal > 0) {
      const bar = element("div", "", "token-share-bar");
      bar.setAttribute("aria-hidden", "true");
      for (const provider of period.providers) {
        const count = provider.counts ? provider.counts.input_tokens + provider.counts.output_tokens : 0;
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
  } else {
    hero.append(element("p", t("暂无 Token 记录。"), "token-note"));
  }

  const sectionTitle = element("h2", t("各引擎明细"), "token-section-title");
  const breakdown = element("section", "", "token-breakdown");
  for (const provider of period.providers) {
    breakdown.append(tokenProviderRow(provider, grandTotal));
  }
  details.replaceChildren(hero, sectionTitle, breakdown);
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
    ["输入 Token", counts.input_tokens], ["输出 Token", counts.output_tokens],
    ["缓存读取", counts.cache_read_tokens], ["缓存写入", counts.cache_write_tokens],
  ];
  for (const [name, count] of fields) {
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
  const counts = provider.counts;
  const count = counts ? counts.input_tokens + counts.output_tokens : null;
  const head = element("div", "", "token-provider-head");
  const name = element("span", "", "token-provider-name");
  const dot = element("span", "", count && count > 0 ? "token-dot" : "token-dot is-empty");
  dot.dataset.provider = provider.provider;
  dot.setAttribute("aria-hidden", "true");
  name.append(dot, engines[provider.provider].label);
  head.append(name);

  if (count !== null) {
    const right = element("span", "", "token-provider-total");
    const share = formatTokenShare(count, grandTotal);
    if (share) right.append(element("span", share, "token-share-pill"));
    const value = element("strong", formatTokenCount(count), count === 0 ? "is-zero" : "");
    value.title = quotaAmount.format(count) + " Tokens";
    right.append(value, element("small", "Tokens"));
    head.append(right);
  } else {
    head.append(element("span", t("暂无 Token 记录。"), "token-note"));
  }
  row.append(head);

  if (counts) {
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
    row.append(tokenMetricsList(counts));
  }
  if (provider.partial) {
    row.append(element("p", t("部分 Token 记录暂不可用。"), "token-note"));
  }
  return row;
}

async function loadQuota(force = false) {
  const request = ++quotaRequest;
  const selected = quotaProvider;
  const path = "/quotas/" + selected;
  const status = $("quota-status");
  const cached = usageReports.get(path)?.value;
  const resetting = selected === "codex" && quotaResetAttempt?.pending;
  const pending = resetting ? null : refreshUsageReport(path, force);
  setUsageRefreshing(pending);
  for (const choice of $("quota-engines").children) {
    choice.setAttribute("aria-pressed", String(choice.value === selected));
  }
  quotaLoadFailed = false;
  renderAccountQuota(cached);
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
  $("quota-reset").hidden = quotaProvider !== "codex" ||
    (quotaResetCount === null && !attempt && !quotaResetNotice);
  notice($("quota-reset-count"), quotaResetCount === null ? "" : t("可用重置次数 {count}", {count: quotaResetCount}));
  const start = $("start-quota-reset");
  start.disabled = !(quotaResetCount > 0) || quotaLoadFailed || attempt?.pending || $("refresh-quota").disabled;
  start.hidden = Boolean(attempt) || quotaResetCount === null;
  start.setAttribute("aria-expanded", String(Boolean(attempt)));
  $("quota-reset-confirm").hidden = !attempt;
  $("cancel-quota-reset").hidden = Boolean(attempt?.pending || attempt?.error);
  const confirm = $("confirm-quota-reset");
  confirm.disabled = Boolean(attempt?.pending);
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
  if (!attempt || attempt.pending || quotaProvider === "codex" && $("refresh-quota").disabled) return;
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
    if (cached) usageReports.set(path, {value: {...cached.value, reset_credits: null}, updated: -Infinity});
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

async function pair(code) {
  const submit = $("pair-submit");
  if (!/^\d{8}$/.test(code) || submit.disabled) return false;
  submit.disabled = true;
  notice(pairNotice, "");
  try {
    const access = await api("/pair", {code});
    if (!paired) forgetHistory();
    forgetModelCatalogs();
    setPaired(true, access.name);
    return true;
  } catch (problem) {
    notice(pairNotice, problem.message);
    return false;
  } finally {
    submit.disabled = false;
  }
}

function button(text, className, action) {
  const node = element("button", text, className);
  node.type = "button";
  if (action) node.addEventListener("click", action);
  return node;
}

function runningSpinner() {
  const spinner = element("span", "", "running-spinner");
  spinner.setAttribute("aria-hidden", "true");
  return spinner;
}

const attentionKey = (provider, sessionId, runId) => sessionId ? `${provider}:${sessionId}` : `run:${runId}`;
const attentionFor = (provider, sessionId, runId) => attention.get(attentionKey(provider, sessionId, runId));
const attentionLabels = {pending_approval: "权限待确认", unread_error: "会话出错", unread_reply: "未读回复"};
const attentionMarksFor = status => Object.keys(attentionLabels).filter(kind => status?.[kind]);

function attentionMarks(kinds) {
  const marks = element("span", "", "session-attention");
  marks.setAttribute("aria-hidden", "true");
  for (const kind of kinds) {
    const mark = element("span", "", "attention-mark");
    mark.dataset.attention = kind;
    mark.title = t(attentionLabels[kind]);
    if (kind === "pending_approval") {
      mark.classList.add("model-status-icon");
      mark.dataset.icon = "lock";
    }
    if (kind === "unread_error") mark.textContent = "!";
    marks.append(mark);
  }
  return marks;
}

function updateSessionRowStatus(row, title, subtitle, status, isRunning) {
  const kinds = attentionMarksFor(status);
  const labels = kinds.map(kind => t(attentionLabels[kind]));
  if (isRunning) labels.push(t("正在运行"));
  const meta = row.querySelector(".session-meta");
  meta.firstElementChild.replaceWith(attentionMarks(kinds));
  meta.hidden = !labels.length;
  if (labels.length) row.setAttribute("aria-label", [title, subtitle, ...labels].filter(Boolean).join(" · "));
  else row.removeAttribute("aria-label");
}

function scheduleAttentionRead() {
  if (!paired || !attention.size || attentionFrame !== null) return;
  attentionFrame = requestAnimationFrame(() => {
    attentionFrame = null;
    void readVisibleAttention();
  });
}

async function loadAttentionReply(target, token) {
  if (target.loadingAttentionReply || target.historyOpening) return;
  target.loadingAttentionReply = token;
  try {
    const snapshot = await api("/runs/" + encodeURIComponent(token), undefined, {quiet: true});
    if (view !== target || snapshot?.id !== token || snapshot.status === "running") return;
    const recorded = appearsInHistory(snapshot, target.messages);
    if (!recorded && target.snapshot?.id !== token) target.attentionReply = {token, snapshot};
    target.readableReply = token;
    renderRun();
    scheduleAttentionRead();
  } catch (problem) {
    if (view !== target || ![400, 404, 410].includes(problem.status)) return;
    if (target.sessionId && !(await openHistory(target, true))) return;
    if (view !== target) return;
    if (!target.sessionId) target.attentionReply = {token};
    target.readableReply = token;
    renderRun();
    scheduleAttentionRead();
  } finally {
    target.loadingAttentionReply = null;
  }
}

async function readVisibleAttention() {
  if (!chatPageVisible() || document.hidden || !document.hasFocus() || !$("scrim").hidden ||
      document.querySelector("dialog[open]")) return;
  const target = view;
  const runId = target.run || target.lastFinished || target.attentionRun;
  const key = attentionKey(target.provider, target.sessionId, runId);
  const item = attention.get(key);
  if (!item) return;
  const {unread_reply: reply, unread_error: failure} = item;
  if (failure && target.attentionError?.run_id !== failure.run_id) {
    target.attentionError = failure;
    renderRun();
    scheduleAttentionRead();
    return;
  }
  if (!target.followLatest || conversation.scrollHeight - conversation.clientHeight - conversation.scrollTop >= 16) return;
  const read = {};
  if (reply && target.readableReply === reply) read.unread_reply = reply;
  else if (reply) void loadAttentionReply(target, reply);
  if (failure) read.unread_error = failure.run_id;
  const requests = attentionReads;
  if (!Object.keys(read).length || requests.has(key)) return;
  const path = item.session_id ? `/sessions/${item.provider}/${encodeURIComponent(item.session_id)}/attention`
    : `/runs/${encodeURIComponent(item.run_id)}/attention`;
  requests.add(key);
  try {
    await api(path, read, {quiet: true});
    if (requests !== attentionReads) return;
    updateReadAttention(key, current => {
      if (read.unread_reply && current.unread_reply === read.unread_reply) delete current.unread_reply;
      if (read.unread_error && current.unread_error?.run_id === read.unread_error) delete current.unread_error;
    });
  } catch {} finally {
    requests.delete(key);
  }
}

function updateReadAttention(key, mutate) {
  // A GET that started before a successful acknowledgement may carry the old marker.
  ++attentionVersion;
  if (!attention.has(key)) return;
  const item = {...attention.get(key)};
  mutate(item);
  if (attentionMarksFor(item).length) attention.set(key, item);
  else attention.delete(key);
  renderSidebar();
}

function rotateRunningSpinners(now) {
  // Use the page clock so a newly attached row starts at the current angle.
  const angle = (now % runningSpinnerPeriod) / runningSpinnerPeriod;
  $("rail").style.setProperty("--running-angle", `${angle}turn`);
  runningSpinnerFrame = requestAnimationFrame(rotateRunningSpinners);
}

function syncRunningSpinners() {
  const visible = chatPageVisible() && !document.hidden && runningList.firstElementChild &&
    (!narrowLayout.matches || $("rail").classList.contains("open"));
  if (visible && !reducedMotion.matches) {
    if (runningSpinnerFrame === null) rotateRunningSpinners(performance.now());
  } else if (runningSpinnerFrame !== null) {
    cancelAnimationFrame(runningSpinnerFrame);
    runningSpinnerFrame = null;
  }
}

function drawer(open) {
  open = open && narrowLayout.matches;
  if (!open && narrowLayout.matches && $("rail").classList.contains("open")) {
    $("rail").classList.add("closing");
    setTimeout(() => $("rail").classList.remove("closing"),450);
  }
  $("rail").classList.toggle("open", open);
  $("scrim").hidden = !open;
  $("open-drawer").setAttribute("aria-expanded", String(open));
  document.querySelector(".main").inert = open;
  syncRunningSpinners();
  if (open) $("close-drawer").focus({preventScroll: true});
  else scheduleAttentionRead();
}

function setupRailResize() {
  const workspace = $("workspace");
  const rail = $("rail");
  const handle = $("rail-resizer");
  const storageKey = "narolink.rail-width";
  const style = getComputedStyle(workspace);
  const minimum = parseFloat(style.getPropertyValue("--rail-min-width"));
  const maximum = parseFloat(style.getPropertyValue("--rail-max-width"));
  const mainMinimum = parseFloat(style.getPropertyValue("--main-min-width"));
  let preferredWidth = 0;
  let drag = null;

  const maxWidth = () => Math.max(minimum, Math.min(maximum, workspace.clientWidth - mainMinimum));
  const clampWidth = width => Math.round(Math.max(minimum, Math.min(maxWidth(), width)));
  const drawWidth = width => workspace.style.setProperty("--rail-width", width ? `${width}px` : "");
  try {
    const saved = Number(localStorage.getItem(storageKey));
    if (Number.isFinite(saved) && saved > 0) preferredWidth = Math.round(Math.max(minimum, Math.min(maximum, saved)));
  } catch {}
  drawWidth(preferredWidth);

  function rememberWidth(width) {
    preferredWidth = width;
    drawWidth(width);
    try { localStorage.setItem(storageKey, String(width)); } catch {}
  }

  function endDrag() {
    if (!drag) return;
    const {pointerId} = drag;
    drag = null;
    drawWidth(preferredWidth);
    workspace.classList.remove("is-resizing-rail");
    if (handle.hasPointerCapture(pointerId)) handle.releasePointerCapture(pointerId);
  }

  handle.addEventListener("pointerdown", event => {
    if (event.button !== 0 || drag) return;
    drag = {pointerId: event.pointerId, startX: event.clientX, width: rail.offsetWidth};
    handle.setPointerCapture(event.pointerId);
    workspace.classList.add("is-resizing-rail");
  });
  handle.addEventListener("pointermove", event => {
    if (event.pointerId === drag?.pointerId) drawWidth(clampWidth(drag.width + event.clientX - drag.startX));
  });
  handle.addEventListener("pointerup", event => {
    if (event.pointerId !== drag?.pointerId) return;
    const width = clampWidth(drag.width + event.clientX - drag.startX);
    if (width !== drag.width) rememberWidth(width);
    endDrag();
  });
  handle.addEventListener("lostpointercapture", event => {
    if (event.pointerId === drag?.pointerId) endDrag();
  });
  narrowLayout.addEventListener("change", endDrag);

  handle.addEventListener("keydown", event => {
    const adjustments = {ArrowLeft: -16, ArrowRight: 16, Home: -Infinity, End: Infinity};
    if (!Object.hasOwn(adjustments, event.key)) return;
    event.preventDefault();
    const current = rail.offsetWidth;
    const width = clampWidth(current + adjustments[event.key]);
    if (width !== current) rememberWidth(width);
  });

  const updateValues = () => {
    if (narrowLayout.matches || rail.offsetWidth === 0) return;
    handle.setAttribute("aria-valuemax", String(maxWidth()));
    handle.setAttribute("aria-valuenow", String(rail.offsetWidth));
  };
  handle.setAttribute("aria-valuemin", String(minimum));
  window.addEventListener("resize", updateValues);
  if ("ResizeObserver" in window) new ResizeObserver(updateValues).observe(rail);
}

function enableConversationSwipe() {
  let start = null;
  const canOpenDrawer = () => narrowLayout.matches && chatPageVisible() && $("scrim").hidden &&
    !document.querySelector("dialog[open]") && (window.visualViewport?.scale ?? 1) < 1.05 &&
    window.getSelection()?.isCollapsed !== false;

  document.addEventListener("touchstart", event => {
    start = null;
    if (event.touches.length !== 1 || !conversation.contains(event.target) || !canOpenDrawer() ||
        event.target.closest("button, a, input, textarea, select, label, summary, [contenteditable], pre, table")) return;
    const {identifier, clientX, clientY} = event.touches[0];
    start = {identifier, x: clientX, y: clientY};
  }, {passive: true});
  conversation.addEventListener("touchmove", event => {
    if (!start) return;
    const touch = event.touches[0];
    if (event.touches.length !== 1 || touch.identifier !== start.identifier) {
      start = null;
      return;
    }
    const dx = touch.clientX - start.x;
    const dy = Math.abs(touch.clientY - start.y);
    // Once the drag goes vertically, keep it a scroll even if it turns to the right.
    if (dx <= -12 || (dy >= 12 && dy >= dx)) start = null;
  }, {passive: true});
  conversation.addEventListener("touchend", event => {
    const origin = start;
    start = null;
    if (!origin || event.touches.length || !canOpenDrawer()) return;
    const {identifier, clientX, clientY} = event.changedTouches[0];
    const dx = clientX - origin.x;
    const dy = Math.abs(clientY - origin.y);
    if (identifier === origin.identifier && dx >= 64 && dx >= 1.5 * dy) drawer(true);
  }, {passive: true});
  conversation.addEventListener("touchcancel", () => { start = null; }, {passive: true});
}

function renderFilters() {
  $("filters").replaceChildren(...["all", ...providers].map(id => {
    const node = button(id === "all" ? t("全部") : engines[id].short, "", () => {
      filter = id;
      renderFilters();
      renderSidebar();
    });
    node.setAttribute("aria-pressed", String(filter === id));
    return node;
  }));
}

function selectTargetProvider(next, {closePanel = false} = {}) {
  const current = activeTargetProvider(view);
  if (current === next) return;
  if (closePanel) closeComposerSettings();
  view.targetProvider = next;
  if (isNewView(view)) {
    provider = next;
    view.provider = next;
    if (next !== "codex" && view.location.startsWith("project:")) {
      view.location = view.cwd ? "folder:" + view.cwd : "";
    }
  }
  if (next !== "codex") view.collaborationMode = null;
  restoreModelPreference(view, true);
  restoreSessionSpeed(view);
  restorePermissionMode(view);
  renderHeader();
  if (isNewView(view)) {
    renderEngineChoices();
    renderDestinations();
  }
  renderControls();
  loadModels(next);
}

function renderEngineChoices() {
  $("new-engines").replaceChildren(...providers.map(id => {
    const node = button(engines[id].label, "provider-choice", () => {
      if (view.busy || id === activeTargetProvider(view)) return;
      selectTargetProvider(id, {closePanel: true});
    });
    node.setAttribute("aria-pressed", String(id === activeTargetProvider(view)));
    return node;
  }));
}

function listedSessions() {
  return [...histories.values()].flatMap(list => list.sessions || []).sort((a, b) => b.updated - a.updated);
}

function folderName(path) {
  return path?.split(/[\\/]/).filter(Boolean).at(-1) || "";
}

function nativeProjects() {
  return histories.get("codex")?.projects || [];
}

function projectsByRoot(catalog) {
  const byRoot = new Map();
  for (const project of catalog) {
    for (const root of new Set(project.roots)) {
      byRoot.set(root, byRoot.has(root) ? null : project);
    }
  }
  return byRoot;
}

function setPicker(trigger, options, selected) {
  const [value, label] = options.find(([value]) => value === selected) || options[0] || ["", ""];
  const key = JSON.stringify([options, value]);
  if (destinationOptions.get(trigger)?.key === key) return;
  destinationOptions.set(trigger, {options, key});
  trigger.value = value;
  trigger.querySelector("[id]").textContent = label;
  if (pickerTrigger === trigger) renderPickerOptions();
}

function renderPickerOptions() {
  const trigger = pickerTrigger;
  const options = destinationOptions.get(trigger).options;
  const search = $("picker-search");
  const searchable = options.length > 8;
  $("picker-search-row").hidden = !searchable;
  const query = searchable ? search.value.trim().toLowerCase() : "";
  const list = $("picker-options");
  const focused = list.contains(document.activeElement) ? document.activeElement.value : null;
  const rows = options.flatMap(([value, label, path = ""]) => {
    if (!value && (!trigger.value || query)) return [];
    const title = value ? label : t("清空选择");
    if (query && ![title, path].some(text => text.toLowerCase().includes(query))) return [];
    const row = button("", "picker-option", () => chooseDestination(trigger, value));
    row.value = value;
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", String(value === trigger.value));
    row.tabIndex = -1;
    const text = element("span", "", "picker-option-copy");
    text.append(element("strong", title));
    if (path) {
      text.append(element("small", path));
      row.title = path;
    }
    row.append(text);
    if (value === trigger.value) {
      const check = element("span", "", "picker-check");
      check.setAttribute("aria-hidden", "true");
      row.append(check);
    }
    return [row];
  });
  list.replaceChildren(...rows);
  $("picker-empty").hidden = rows.length > 0;
  const active = rows.find(row => row.value === focused) ||
    rows.find(row => row.value === trigger.value) || rows[0];
  if (active) {
    active.tabIndex = 0;
    if (focused !== null) active.focus();
  }
}

function positionPicker() {
  if (!pickerTrigger || narrowLayout.matches) return;
  const rect = pickerTrigger.getBoundingClientRect();
  const below = window.innerHeight - rect.bottom - 14;
  const above = rect.top - 14;
  const openAbove = below < 230 && above > below;
  picker.classList.toggle("above", openAbove);
  picker.style.setProperty("--picker-left", rect.left + "px");
  picker.style.setProperty("--picker-edge", (openAbove ? window.innerHeight - rect.top + 6 : rect.bottom + 6) + "px");
  picker.style.setProperty("--picker-width", rect.width + "px");
  picker.style.setProperty("--picker-room", (openAbove ? above : below) + "px");
}

function openPicker(trigger) {
  if (trigger.disabled || pickerTrigger) return;
  closeComposerSettings();
  pickerTrigger = trigger;
  $("picker-heading").textContent = $(trigger.dataset.label).textContent;
  $("picker-search").value = "";
  renderPickerOptions();
  positionPicker();
  trigger.setAttribute("aria-expanded", "true");
  picker.showModal();
  $("picker-options").querySelector('[tabindex="0"]')?.focus();
}

function closePicker(restoreFocus = false) {
  if (!pickerTrigger) return;
  const trigger = pickerTrigger;
  pickerTrigger = null;
  trigger.setAttribute("aria-expanded", "false");
  picker.close();
  if (restoreFocus) trigger.focus({preventScroll: true});
}

function chooseDestination(trigger, value) {
  const custom = trigger.id === "project-select" && value === "custom";
  closePicker(!custom);
  if (trigger.id === "project-select") {
    if (value !== trigger.value) {
      view.location = value;
      if (value.startsWith("folder:")) view.cwd = value.slice(7);
      else if (!value.startsWith("project:")) view.cwd = "";
      renderDestinations();
      renderHeader();
    }
    if (custom) $("directory").focus();
  } else {
    view.cwd = value;
    renderDestinations();
  }
  renderControls();
}

function renderDestinations() {
  const projects = view.provider === "codex" ? nativeProjects().filter(project => project.roots.length) : [];
  const roots = new Set(projects.flatMap(project => project.roots));
  if (view.location.startsWith("project:") && histories.has("codex") &&
      !projects.some(project => "project:" + project.id === view.location)) {
    view.location = "";
  }
  if (!view.location && view.cwd) {
    const matches = projects.filter(project => project.roots.includes(view.cwd));
    if (matches.length === 1 || !roots.has(view.cwd)) {
      view.location = matches.length ? "project:" + matches[0].id : "folder:" + view.cwd;
    }
  }
  const folders = new Set(listedSessions().map(session => session.cwd).filter(Boolean).slice(0, 150));
  if (view.location.startsWith("folder:")) folders.add(view.cwd);
  const options = [["", t("选择项目或文件夹")], ...projects.map(project => ["project:" + project.id, project.name, project.roots[0]]),
    ...[...folders].filter(path => !roots.has(path) || view.location === "folder:" + path)
      .map(path => ["folder:" + path, folderName(path) || path, path]), ["custom", t("输入其他路径…")]];
  setPicker($("project-select"), options, view.location);
  const selected = projects.find(project => "project:" + project.id === view.location);
  if (selected && !selected.roots.includes(view.cwd)) view.cwd = selected.roots[0];
  $("project-root-row").hidden = !selected || selected.roots.length <= 1;
  setPicker($("project-root"), (selected?.roots || []).map(path => [path, folderName(path) || path, path]), view.cwd);
  $("custom-project").hidden = view.location !== "custom";
  if (view.location === "custom" && $("directory").value !== view.cwd) $("directory").value = view.cwd;
}

function renderSidebar() {
  renderNativeSearch();
  const query = $("session-search").value.trim().toLowerCase();
  const visibleProvider = id => filter === "all" || id === filter;
  const runningTasks = running.filter(task => !helperUI.ownsSession(task.session_id) &&
    visibleProvider(task.provider));
  const sessions = listedSessions();
  const inventoryKeys = new Set(sessions.map(session => attentionKey(session.provider, session.id)));
  const activeKeys = new Set(runningTasks.map(task => attentionKey(task.provider, task.session_id, task.id)));
  const otherAttention = [...attention].filter(([key, item]) => !inventoryKeys.has(key) && !activeKeys.has(key) &&
    visibleProvider(item.provider) && !helperUI.ownsSession(item.session_id) &&
    (!query || item.title.toLowerCase().includes(query) || engines[item.provider].label.toLowerCase().includes(query)));
  const catalog = nativeProjects();
  const native = new Map(catalog.map(project => [project.id, project]));
  const byRoot = projectsByRoot(catalog);
  const errors = (filter === "all" ? providers : [filter]).map(id => {
    const data = histories.get(id);
    return data?.error ? engines[id].label + " · " + t(data.error) : data?.warning;
  }).filter(Boolean);
  const projects = new Map();
  for (const session of sessions) {
    if (helperUI.ownsSession(session.id)) continue;
    if (filter !== "all" && session.provider !== filter && !(session.linked_providers || []).includes(filter)) continue;
    const useRoot = !session.project_id && (session.provider === "codex" || filter === "all");
    const project = useRoot ? byRoot.get(session.cwd) : native.get(session.project_id);
    if (query && ![session.title, session.cwd, project?.name, engines[session.provider]?.label,
      ...(session.linked_providers || []).map(id => engines[id]?.label)]
      .some(text => text?.toLowerCase().includes(query))) continue;
    const path = project?.roots[0] || session.cwd || "";
    const key = project ? "project:" + project.id : "folder:" + path;
    if (!projects.has(key)) projects.set(key, {project, path, rows: []});
    projects.get(key).rows.push(session);
  }
  if (filter === "all" || filter === "codex") {
    for (const project of catalog) {
      const key = "project:" + project.id;
      if (!projects.has(key) && project.roots.length && (!query || project.name.toLowerCase().includes(query))) {
        projects.set(key, {project, path: project.roots[0], rows: []});
      }
    }
  }
  const empty = !projects.size && !otherAttention.length && !running.some(task => !helperUI.ownsSession(task.session_id));
  $("inventory-loading").hidden = !historyLoading || !empty || errors.length > 0;
  notice($("inventory-notice"), errors[0] || (empty && !historyLoading &&
    (query ? "没有匹配的项目或会话" : "暂无本机项目或会话")));
  const names = new Map();
  for (const {project, path} of projects.values()) {
    const name = project?.name || folderName(path);
    if (!names.has(name)) names.set(name, new Map());
    const paths = names.get(name);
    paths.set(path, (paths.get(path) || 0) + 1);
  }
  const groups = [...projects].map(([key, {project, path, rows}], index) => {
    const name = project?.name || folderName(path);
    const paths = names.get(name);
    const kind = paths.get(path) > 1 ? t(project ? "Codex 项目" : "目录会话") : "";
    const description = [kind, path].filter(Boolean).join(" · ");
    const active = rows.some(session => bySession(session, view));
    const expanded = projectsOpen.get(key) ?? (index === 0 || active || Boolean(query));
    const statuses = [...new Set(rows.flatMap(session => attentionMarksFor(attentionFor(session.provider, session.id))))];
    const group = element("section", "", "project");
    const list = element("div", "", "project-sessions");
    list.id = "project-sessions-" + index;
    list.hidden = !expanded;
    const projectTitle = name || path || t("会话");
    const updateHeaderStatus = () => {
      if (statuses.length && list.hidden) {
        header.setAttribute("aria-label", [projectTitle, rows.length, ...statuses.map(kind => t(attentionLabels[kind]))].join(" · "));
      } else header.removeAttribute("aria-label");
    };
    const header = button("", "project-heading", () => {
      const open = list.hidden;
      projectsOpen.set(key, open);
      list.hidden = !open;
      header.setAttribute("aria-expanded", String(open));
      updateHeaderStatus();
    });
    header.title = path;
    header.setAttribute("aria-expanded", String(expanded));
    header.setAttribute("aria-controls", list.id);
    updateHeaderStatus();
    const title = element("span", "", "project-title");
    title.append(element("strong", projectTitle));
    if (name && (paths.size > 1 || kind)) {
      title.append(element("small", description, "project-path"));
    }
    const projectMeta = element("span", "", "project-meta");
    if (statuses.length) projectMeta.append(attentionMarks(statuses));
    projectMeta.append(element("span", String(rows.length), "project-count"));
    header.append(element("span", "", "chevron"), element("span", "", "folder-mark"), title, projectMeta);
    list.append(...rows.map(session => {
      const task = runningTasks.find(task => task.provider === session.provider && task.session_id === session.id);
      const row = button("", task ? "session running" : "session", () => {
        projectsOpen.set(key, true);
        openSession(session, task);
      });
      row.setAttribute("aria-current", String(bySession(session, view)));
      row.title = session.title + "\n" + session.cwd;
      const copy = element("span", "", "session-copy");
      const date = session.updated ? new Date(session.updated * 1000).toLocaleDateString(language, {month: "short", day: "numeric"}) : "";
      const engineLabel = session.linked_providers?.length > 1
        ? session.linked_providers.map(id => engines[id]?.label || id).join(" · ")
        : (engines[session.active_provider || session.provider]?.label || engines[session.provider].label);
      const subtitle = [engineLabel, date].filter(Boolean).join(" · ");
      copy.append(element("strong", session.title), element("small", subtitle));
      const meta = element("span", "", "session-meta");
      meta.append(attentionMarks([]));
      if (task) meta.append(runningSpinner());
      row.append(copy, meta);
      updateSessionRowStatus(row, session.title, subtitle, attentionFor(session.provider, session.id), Boolean(task));
      return row;
    }));
    const heading = element("div", "", "project-bar");
    heading.append(header);
    if (path) {
      const newChat = button("", "project-new", () => {
        projectsOpen.set(key, true);
        startNew(project ? "codex" : filter === "all" ? view.provider : filter, project?.roots[0] || path, project?.id);
        $("prompt").focus({preventScroll: true});
      });
      const destination = paths.size > 1 || kind ? path : name || path;
      const label = kind ? t("在 {project} 新建会话（{kind}）", {project: destination, kind})
        : t("在 {project} 新建会话", {project: destination});
      newChat.setAttribute("aria-label", label);
      newChat.title = label;
      newChat.append(element("span", "", "plus-mark"));
      heading.append(newChat);
    }
    group.append(heading, list);
    return group;
  });
  $("session-list").replaceChildren(...groups);
  const tasks = runningTasks.map(task => {
    const current = view.run === task.id;
    const status = attentionFor(task.provider, task.session_id, task.id);
    return [task.id, [task, current, status], row => {
      if (!row) {
        row = button("", "session running");
        const copy = element("span", "", "session-copy");
        copy.append(element("strong"), element("small"));
        const meta = element("span", "", "session-meta");
        meta.append(attentionMarks([]), runningSpinner());
        row.append(copy, meta);
      }
      const engine = engines[task.active_provider || task.provider]?.label || engines[task.provider].label;
      row.onclick = () => openRunning(task);
      row.setAttribute("aria-current", String(current));
      updateSessionRowStatus(row, task.title, engine, status, true);
      const copy = row.firstElementChild;
      setText(copy.firstElementChild, task.title);
      setText(copy.lastElementChild, engine);
      return row;
    }];
  });
  for (const [key, item] of otherAttention) {
    const current = item.session_id ? item.provider === view.provider && item.session_id === view.sessionId
      : item.run_id === view.attentionRun;
    tasks.push(["attention:" + key, [item, current], () => {
      const row = button("", "session", () => openAttention(item));
      const copy = element("span", "", "session-copy");
      const engine = engines[item.provider].label;
      copy.append(element("strong", item.title), element("small", engine));
      const meta = element("span", "", "session-meta");
      meta.append(attentionMarks([]));
      row.append(copy, meta);
      row.setAttribute("aria-current", String(current));
      updateSessionRowStatus(row, item.title, engine, item, false);
      return row;
    }]);
  }
  renderList(runningList, tasks);
  syncRunningSpinners();
  if (!view.sessionId && !view.run) {
    renderDestinations();
    renderHeader();
    renderControls();
  }
}

async function refreshHistories(force) {
  const epoch = ++inventoryEpoch;
  historyLoading = true;
  $("refresh").disabled = true;
  $("refresh").classList.add("is-spinning");
  renderSidebar();
  await Promise.all(providers.map(async id => {
    let data;
    try {
      data = await api("/sessions/" + id + (force ? "?refresh=true" : ""));
    } catch (problem) {
      data = {sessions: histories.get(id)?.sessions || [], error: problem.message};
    }
    if (epoch === inventoryEpoch) {
      histories.set(id, data);
      if (view.provider === id && view.sessionId && !view.busy) {
        const session = data.sessions.find(session => session.id === view.sessionId);
        if (session && session.title !== view.data?.title) {
          view.data = {...(view.data ?? session), title: session.title};
          renderHeader();
        }
      }
      renderSidebar();
    }
  }));
  if (epoch === inventoryEpoch) {
    historyLoading = false;
    $("refresh").disabled = false;
    $("refresh").classList.remove("is-spinning");
    renderSidebar();
  }
}

function modelCatalog(value) {
  const catalog = Array.isArray(value) ? {models: value} : value;
  if (!Array.isArray(catalog?.models) ||
      !catalog.models.every(model => model && typeof model.id === "string")) return null;
  return catalog;
}

function restoreModelCatalogs() {
  if (!paired) return;
  // /access confirms pairing but exposes no auth identifier (the cookie is HttpOnly).
  // Match history's device scope, and discard catalogs on every known auth boundary.
  for (const id of providers) {
    if (models.has(id)) continue;
    try {
      const catalog = modelCatalog(JSON.parse(localStorage.getItem(modelCatalogKey(id))));
      if (catalog) models.set(id, catalog);
    } catch {}
  }
}

function forgetModelCatalogs() {
  models = new Map();
  modelRequests = new Map();
  modelLoading = new Set();
  modelChecked.clear();
  modelRetryAt.clear();
  modelErrors.clear();
  for (const id of providers) {
    try { localStorage.removeItem(modelCatalogKey(id)); } catch {}
  }
}

function loadModels(id, refresh = false) {
  if (!paired) return Promise.resolve();
  const pending = modelRequests;
  const previous = models.get(id);
  const active = pending.get(id);
  if (active) {
    // A manual refresh can join the startup comparison without issuing another read.
    if (refresh) modelLoading.add(id);
    if (activeTargetProvider(view) === id) renderModels();
    return active;
  }
  if (!refresh && (modelChecked.has(id) || Date.now() < (modelRetryAt.get(id) ?? 0))) {
    if (activeTargetProvider(view) === id) renderModels();
    return Promise.resolve();
  }
  if (refresh || !previous) modelLoading.add(id);
  modelErrors.delete(id);
  if (activeTargetProvider(view) === id) renderModels();
  let changed = false;
  // Force only the startup comparison and explicit refresh, never session/panel opens.
  const request = api("/models/" + id + "?settings=true&refresh=true", undefined,
    {quiet: Boolean(previous) || activeTargetProvider(view) !== id}).then(catalog => {
    if (pending !== modelRequests) return;
    const listing = modelCatalog(catalog);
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
    if (!previous && activeTargetProvider(view) === id && (isNewView(view) || activeTargetProvider(view) !== view.provider)) {
      retainSupportedModelSelection(view, listing, activeTargetProvider(view) !== view.provider);
    }
  }).catch(problem => {
    if (pending !== modelRequests) return;
    if (previous) modelChecked.add(id);
    else {
      modelRetryAt.set(id, Date.now() + modelRetryDelay);
      if (activeTargetProvider(view) === id) modelErrors.set(id, problem.message);
    }
  }).finally(() => {
    pending.delete(id);
    if (pending === modelRequests) {
      const visibleLoading = modelLoading.delete(id);
      if (activeTargetProvider(view) === id && (changed || visibleLoading || modelErrors.has(id))) renderModels();
    }
  });
  pending.set(id, request);
  return request;
}

function selectedModel(target, catalog) {
  const engine = activeTargetProvider(target);
  catalog = catalog ?? models.get(engine);
  if (target.needsModelReselect) return null;
  if (target.model && target.model.toLowerCase() !== "default") return target.model;
  const activeEngine = target.snapshot?.active_provider || target.data?.active_provider || target.provider;
  const matchesActive = engine === activeEngine;
  const initial = (!target.sessionId && !target.run) || !matchesActive ? catalog?.default_model : null;
  const candidates = matchesActive
    ? [target.runModel, target.historyModel, target.data?.model, initial]
    : [initial];
  return candidates.find(id => id && id.toLowerCase() !== "default") ?? null;
}

function setModel(id) {
  const changed = id !== selectedModel(view);
  view.model = id;
  view.needsModelReselect = null;
  if (changed) {
    view.effort = null;
    view.fast = null;
    view.fastModel = null;
    saveSessionSpeed(view);
  }
  rememberModelPreference();
}

function rememberModelPreference() {
  const engine = activeTargetProvider(view);
  const {model, effort} = view;
  const fast = selectedFast(view, model);
  try {
    localStorage.setItem(modelPreferenceKey(engine), JSON.stringify({model, effort, fast}));
  } catch {}
}

function restoreModelPreference(target, validateLoaded = false) {
  const engine = activeTargetProvider(target);
  let saved;
  try { saved = JSON.parse(localStorage.getItem(modelPreferenceKey(engine))); } catch {}
  target.model = typeof saved?.model === "string" && saved.model ? saved.model : null;
  target.effort = target.model && typeof saved.effort === "string" ? saved.effort : null;
  target.fast = target.model && typeof saved.fast === "boolean" ? saved.fast : null;
  target.fastModel = target.fast === null ? null : target.model;
  target.needsModelReselect = null;
  if (validateLoaded && models.has(engine)) {
    retainSupportedModelSelection(target, models.get(engine), true);
  }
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

function bindInitialSessionSpeed(entry, sessionId) {
  if (entry.sessionId || !sessionId) return;
  const {model, fast_mode: fast} = entry.options;
  const key = sessionSpeedKey(entry.provider, sessionId, entry.targetProvider);
  try {
    if (model && typeof fast === "boolean" && localStorage.getItem(key) === null) {
      localStorage.setItem(key, JSON.stringify({model, fast}));
    }
  } catch {}
}

function permissionTarget(target) {
  const engine = activeTargetProvider(target);
  const bound = target.data?.bindings?.[engine];
  if (bound) return {session_id: bound};
  if (engine !== target.provider) return {};
  if (target.sessionId) return {session_id: target.sessionId};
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
    if (view === target && target.permissionLoad === request) notice(composerNotice, problem.message);
    return false;
  }).finally(() => {
    if (target.permissionLoad === request) {
      target.permissionLoad = null;
      if (view === target) renderControls();
    }
  });
  target.permissionLoad = request;
  return request;
}

function savePermissionMode(target, mode) {
  if (!target.permissionPersistence) {
    target.permissionMode = mode;
    return;
  }
  const engine = activeTargetProvider(target);
  const selection = {...permissionTarget(target), permission_mode: mode};
  target.permissionSaving = true;
  permissionWrite = permissionWrite.then(() => api("/permissions/" + engine, selection)).then(() => {
    if (activeTargetProvider(target) === engine) target.permissionMode = mode;
  }).catch(problem => {
    if (view === target) notice(composerNotice, problem.message);
  }).finally(() => {
    target.permissionSaving = false;
    if (view === target) renderControls();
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
];

function effortPaletteIndex(id, index, count) {
  const known = {none: 0, minimal: 0, low: 0, medium: 1, high: 2, xhigh: 3, max: 4};
  return Object.hasOwn(known, id) ? known[id] : Math.round(Math.max(index, 0) / Math.max(count - 1, 1) * 4);
}

function updateEffortSelection(section, selected, preview = false) {
  if (!section) return;
  if (!preview) section.dataset.selected = selected ?? "";
  const choices = [...section.querySelectorAll(".model-choice")];
  const index = choices.findIndex(choice => choice.dataset.effort === selected);
  choices.forEach((choice, position) => choice.setAttribute("aria-pressed", String(position === index)));
  const position = choices.length > 1 ? Math.max(index, 0) / (choices.length - 1) * 100 : 100;
  const palette = effortPaletteIndex(selected, index, choices.length);
  section.style.setProperty("--effort-position", `${position}%`);
  ["--effort-dark", "--effort-color", "--effort-light"].forEach((name, part) => {
    section.style.setProperty(name, effortPalettes[palette][part]);
  });
  section.style.setProperty("--effort-flow-time", `${5.6 - palette * .6}s`);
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
  for (let index = 0; index < 22; index++) {
    const particle = element("span", "", "effort-particle");
    particle.style.setProperty("--particle-y", `${18 + (index * 37 % 65)}%`);
    particle.style.setProperty("--particle-size", `${index % 5 === 0 ? 2.8 : 1.5}px`);
    particle.style.setProperty("--particle-phase", -index / 22);
    particles.append(particle);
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
  const highlight = index => updateEffortSelection(section, efforts[index]?.id, true);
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
    case "request-approval": case "manual": case "default": return "lock";
    case "full-access": case "bypassPermissions": return "unlock";
    case "approve-for-me": case "auto": return "shield";
    case "acceptEdits": case "accept-edits": return "edit";
    case "plan": return "plan";
    case "dontAsk": return "blocked";
    default: return "settings";
  }
}

function renderPermissions(catalog) {
  const engine = activeTargetProvider(view);
  const modes = catalog?.permission_modes ?? [];
  const trigger = $("permissions");
  const panel = $("permission-panel");
  trigger.hidden = !modes.length || view.permissionMode === undefined;
  if (trigger.hidden) {
    if (!panel.hidden) closeComposerSettings();
    return;
  }
  const category = t(engine === "antigravity" ? "CLI 执行模式" : "权限");
  const defaultMode = catalog.default_permission_mode ?? null;
  const selectedMode = selectedPermission(view, catalog) ?? defaultMode;
  const permission = modes.find(mode => mode.id === selectedMode);
  const running = view.snapshot?.status === "running" && activeRunProviderOf(view) === engine
    ? view.snapshot.active_permission_mode : null;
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

  const disabled = view.permissionSaving || view.sending;
  const key = JSON.stringify([language, engine, category, modes, followsSession, selectedMode, runningLabel, view.busy, disabled]);
  if (permissionPanelKey === key) return;
  permissionPanelKey = key;
  setText($("permission-heading"), category);
  const options = $("permission-options");
  const restore = options.contains(document.activeElement);
  const choices = modes.map(mode => [mode.id, t(mode.label)]);
  if (followsSession) choices.unshift([null, t("跟随会话")]);
  const section = modelChoices(null, choices, selectedMode, value => savePermissionMode(view, value));
  if (disabled) for (const choice of section.querySelectorAll("button")) choice.disabled = true;
  if (permission?.description) section.append(element("p", t(permission.description), "model-hint"));
  options.replaceChildren();
  if (runningLabel) options.append(element("p", runningLabel, "model-hint"));
  if (view.busy) options.append(element("p", t("下条开启新回复的消息使用此设置。"), "model-hint"));
  options.append(section);
  if (restore) section.querySelector('[aria-pressed="true"]')?.focus({preventScroll: true});
}

function renderModels() {
  const engine = activeTargetProvider(view);
  const catalog = models.get(engine);
  renderPermissions(catalog);
  const choices = (catalog?.models || []).filter(model => model.id && model.id.toLowerCase() !== "default");
  const id = selectedModel(view, catalog);
  const selected = choices.find(model => model.id === id);
  const efforts = selected?.reasoning_efforts || [];
  const effort = efforts.find(item => item.id === (view.effort ?? selected?.default_reasoning_effort));
  const fast = selected?.fast_mode ? (selectedFast(view, id) ?? selected.default_fast_mode ?? false) : false;
  const loading = modelLoading.has(engine);
  const label = selected?.label || id || t((loading && !catalog) || view.historyPending
    ? "正在读取模型…"
    : (view.needsModelReselect ? "请重新选择模型" : "选择模型"));
  const summary = [label, effort && t(effort.label),
    engine === "codex" && view.collaborationMode === "plan" ? t("计划模式") : null]
    .filter(Boolean).join(" · ");
  setText($("model-summary"), summary);
  const speedToggle = $("model-speed");
  speedToggle.hidden = !selected?.fast_mode;
  if (!speedToggle.hidden) {
    speedToggle.setAttribute("aria-pressed", String(fast));
    speedToggle.title = t(fast ? "快速模式" : "标准速度");
    speedToggle.setAttribute("aria-label", t("快速模式"));
  }
  const trigger = $("models");
  const description = t("模型设置 · {summary}", {summary});
  if (trigger.title !== description) {
    trigger.title = description;
    trigger.setAttribute("aria-label", description);
  }
  if ($("model-panel").hidden) return;
  const refresh = $("refresh-models");
  refresh.disabled = loading;
  refresh.classList.toggle("is-spinning", loading);
  const problem = modelErrors.get(engine);
  const needsReselect = view.needsModelReselect || (catalog && !loading && choices.length && id && !selected ? id : null);
  const options = $("model-options");
  const key = JSON.stringify([language, engine, catalog, id, needsReselect,
    view.collaborationMode, problem, view.busy]);
  if (modelPanelKey === key) {
    updateEffortSelection(options.querySelector(".model-effort"), effort?.id);
    return;
  }
  modelPanelKey = key;
  const restore = options.contains(document.activeElement);
  const focusedChoice = restore ? document.activeElement.dataset.choice : null;
  const unique = new Map(choices.map(model => [model.id, model.label || model.id]));
  if (id && !unique.has(id)) unique.set(id, id);
  options.replaceChildren();
  const engineSection = element("div", "", "model-section model-engine-section");
  engineSection.append(element("h3", t("引擎")));
  const engineList = element("div", "", "model-engine-list");
  for (const option of providers) {
    const choice = button(engines[option].label, "model-engine-choice", () => selectTargetProvider(option));
    choice.dataset.engine = option;
    choice.dataset.choice = "engine:" + option;
    choice.setAttribute("aria-pressed", String(option === engine));
    engineList.append(choice);
  }
  engineSection.append(engineList);
  options.append(engineSection);
  if (problem) options.append(element("p", t(problem), "model-hint model-error"));
  if (needsReselect) {
    options.append(element("p", t("模型「{model}」当前不可用，请重新选择模型。", {model: needsReselect}), "model-hint model-reselect"));
  } else if (catalog && !loading && choices.length && !selected) {
    options.append(element("p", t("请重新选择模型"), "model-hint model-reselect"));
  }
  if (unique.size) options.append(modelChoices(t("模型"), [...unique], id, setModel, "model-list-section"));
  if (catalog?.collaboration_modes?.length) {
    options.append(modelChoices(t("协作模式"), catalog.collaboration_modes.map(mode => [mode, t(mode === "plan" ? "计划模式" : "执行")]),
      view.collaborationMode ?? "default", value => { view.collaborationMode = value; }, "model-pills"));
  }
  if (efforts.length) {
    const section = modelChoices(t("思考强度"), efforts.map(item => [item.id, t(item.label)]),
      effort?.id, value => {
        view.model = id;
        view.effort = value;
        view.needsModelReselect = null;
        rememberModelPreference();
      }, "model-effort");
    enableEffortControl(section, efforts, effort?.id);
    options.append(section);
  }
  if (selected && !efforts.length && !selected.fast_mode) {
    options.append(element("p", t("此模型由引擎管理思考强度和速度。"), "model-hint"));
  }
  if (restore) {
    const buttons = [...options.querySelectorAll("button")];
    (buttons.find(button => button.dataset.choice === focusedChoice) || buttons[0])?.focus();
  }
}

function startNew(engine, path = null, projectId = null) {
  closeComposerSettings();
  closePicker();
  rememberVisibleRun(view);
  stopWatchingRun();
  provider = engine;
  clearFiles(view);
  view = emptyView(engine);
  restoreModelPreference(view);
  restorePermissionMode(view);
  view.cwd = path ?? (localStorage.getItem(folderKey) || "");
  const lastProject = path === null && engine === "codex" ? localStorage.getItem(projectKey) : null;
  if (projectId || lastProject) view.location = "project:" + (projectId || lastProject);
  $("directory").value = "";
  $("prompt").value = "";
  notice(composerNotice, "");
  drawer(false);
  paint();
  conversation.scrollTop = 0;
  loadModels(engine);
}

function startNewFromCurrent() {
  if (view.data) startNew(view.provider, view.data.cwd, view.data.project_id);
  else startNew(view.provider);
}

async function openSession(session, task = null) {
  closeComposerSettings();
  rememberVisibleRun(view);
  stopWatchingRun();
  provider = session.provider;
  clearFiles(view);
  if (finishedRuns.has(task?.id)) task = null;
  const initialTarget = task?.active_provider || session.active_provider || provider;
  view = {...emptyView(provider), targetProvider: initialTarget, sessionId: session.id, data: session, historyOpening: true,
    run: task?.id || null, runModel: task?.model ?? null, runProvider: task?.active_provider ?? null, busy: Boolean(task)};
  const target = view;
  restoreRecentHistory(target);
  restoreSessionSpeed(target);
  restorePermissionMode(target);
  $("prompt").value = "";
  notice(composerNotice, "");
  drawer(false);
  const history = openSessionHistory(target);
  paint();
  loadModels(initialTarget);
  if (target.run) watchRun(target);
  await history;
}

function openAttention(item) {
  if (item.session_id) {
    return openSession({provider: item.provider, id: item.session_id, title: item.title, cwd: ""});
  }
  closeComposerSettings();
  rememberVisibleRun(view);
  stopWatchingRun();
  clearFiles(view);
  provider = item.provider;
  view = {...emptyView(provider), attentionRun: item.run_id, title: item.title};
  $("prompt").value = "";
  notice(composerNotice, "");
  drawer(false);
  paint();
}

function openSessionHistory(target) {
  if (target.historyLoaded) {
    const key = historyKey(target);
    void withHistoryStore((_, entries) => touchHistoryEntry(entries, key));
  } else {
    target.historyRestore = readHistory(target).then(cached => {
      target.historyRestore = null;
      if (view !== target) return;
      if (!cached) {
        renderMessages();
        return;
      }
      restoreHistory(target, cached.transcript);
      if (cached.bytes <= historyMemoryEntryBytes) rememberRecentHistory(target, cached.transcript);
      renderHistory();
    });
  }
  return openHistory(target);
}

function renderHistory() {
  renderHeader();
  renderMessages();
  renderRun();
  renderControls();
  scrollToLatest();
  scheduleAttentionRead();
}

function invalidateHistory(target) {
  forgetHistory(target);
  target.historyLoaded = false;
  target.historyRevision = target.historyModel = null;
  target.historyAgents = null;
  target.historyWarning = "";
  target.finishedTurnElapsed = null;
  target.messages = [];
}

async function openHistory(target, refresh = false) {
  if (target.historyRestore) await target.historyRestore;
  if (view !== target || !target.sessionId || (target.historyPending && !refresh)) return;
  const epoch = ++target.historyEpoch;
  const runEpoch = target.runEpoch;
  target.historyPending = true;
  const query = refresh ? "?refresh=true" : target.historyRevision ? "?since=" + encodeURIComponent(target.historyRevision) : "";
  let changed = false;
  let hasLatestReply = false;
  try {
    const result = await api("/sessions/" + target.provider + "/" + encodeURIComponent(target.sessionId) + query);
    if (view !== target || epoch !== target.historyEpoch) return;
    changed = result.session.model !== target.data?.model || result.session.title !== target.data?.title;
    target.data = {...result.session,archived:target.data?.archived || false};
    // The durable transcript can include turns already shown by the live stream.
    const awaitingRunCompletion = target.snapshot?.status === "running" && target.busy &&
      (target.historyLoaded || !result.active);
    if (result.transcript && !awaitingRunCompletion) {
      const history = result.transcript;
      const {messages, warning, revision} = history;
      const active = target.busy || Boolean(result.active);
      const afterRun = target.snapshot?.status !== "running" && target.snapshot;
      changed = true;
      if (Array.isArray(history.agents)) target.historyAgents = history.agents;
      // The computer may return an empty placeholder while a run is live or the engine cannot read history.
      const available = Array.isArray(messages) && (messages.length > 0 || !warning && (!active || revision));
      if (warning === "Claude Code 的原始会话文件已经移动或清理") {
        invalidateHistory(target);
        target.warning = warning;
      } else if (available &&
        (!afterRun || appearsInHistory(afterRun, messages.slice(target.messages.length)))) {
        const added = messages.slice(target.messages.length);
        target.earlierRuns = target.earlierRuns.filter(snapshot => !appearsInHistory(snapshot, added));
        restoreHistory(target, history);
        if (target.attentionReply?.snapshot && appearsInHistory(target.attentionReply.snapshot, messages)) {
          target.attentionReply = null;
        }
        if (afterRun) {
          target.finishedTurnElapsed = afterRun.turn_elapsed_ms;
          target.snapshot = null;
          target.runModel = null;
        }
        if (messages.length || revision || target.historyAgents?.length) {
          saveHistory(target, {...history, agents: target.historyAgents ?? undefined});
        } else if (!active) forgetHistory(target);
        if (!active) hasLatestReply = messages.some(entry => entry.role === "assistant");
      } else if (warning || !target.historyLoaded) {
        target.warning = warning;
      }
    } else if (target.historyLoaded && target.warning !== target.historyWarning) {
      target.warning = target.historyWarning;
      changed = true;
    }
    if (result.active && runEpoch === target.runEpoch && !hasDifferentStartup(target, result.active)) {
      changed = followActiveRun(target, result.active) || changed;
    }
  } catch (problem) {
    if (view === target && epoch === target.historyEpoch) {
      changed = true;
      if (problem.status === 404 || problem.status === 410 ||
        problem.status === 400 && problem.message === "找不到这个原始会话，请刷新历史") invalidateHistory(target);
      target.warning = problem.message;
    }
  } finally {
    if (epoch === target.historyEpoch) {
      changed ||= target.historyOpening;
      target.historyOpening = target.historyPending = false;
    }
  }
  if (view === target && changed) renderHistory();
  return hasLatestReply;
}

function appearsInHistory(snapshot, messages) {
  const followUps = snapshot.follow_ups || [];
  if (followUps.some(entry => entry.delivery !== "sent")) return false;
  const prompts = [snapshot, ...followUps];
  let next = 0;
  for (const entry of messages) {
    const prompt = prompts[next];
    if (entry.role !== "user" || !prompt) continue;
    const text = entry.text.trim();
    if (text === prompt.prompt || (prompt.images?.length && text.replace(/(?:\n?\[图片\])+$/, "").trim() === prompt.prompt)) next++;
  }
  if (next !== prompts.length) return false;
  const visible = messages.filter(entry => entry.role === "assistant");
  const agents = visible.flatMap(entry => entry.work?.agents || []);
  if (snapshot.replies?.some(reply => reply.work?.agents?.some(agent =>
    !agents.some(recorded => recorded.id === agent.id &&
      (!agent.status || snapshot.status === "stopped" || agent.status === recorded.status))))) return false;
  if (snapshot.provider !== "codex" || !snapshot.replies?.length) return true;
  const actions = visible.flatMap(entry => entry.work?.agent_activity || []);
  const actionRecorded = event => actions.some(recorded => {
    if (recorded.action !== event.action) return false;
    return recorded.id === event.id || (recorded.agent_ids.length === event.agent_ids.length &&
      event.agent_ids.every(id => recorded.agent_ids.includes(id)));
  });
  if (!snapshot.replies.every(reply => (reply.work?.agent_activity || []).every(actionRecorded))) return false;
  const recordedReplies = new Map();
  for (const [index, entry] of visible.entries()) {
    if (!entry.text) continue;
    const turn = entry.turn_id ?? index;
    const previous = recordedReplies.get(turn);
    recordedReplies.set(turn, previous ? previous + "\n\n" + entry.text : entry.text);
  }
  const replies = [...recordedReplies.values()];
  const notes = new Set(visible.flatMap(entry => (entry.work?.steps || []).filter(step => step.kind === "note").map(step => step.text)));
  return snapshot.replies.every(reply =>
    (!reply.text || replies.some(text => text.includes(reply.text))) &&
    (reply.work?.steps || []).every(step => step.kind !== "note" || notes.has(step.text)));
}

function openRunning(task) {
  const known = listedSessions().find(session => session.provider === task.provider && session.id === task.session_id);
  if (known) {
    openSession(known, task);
    return;
  }
  closeComposerSettings();
  rememberVisibleRun(view);
  stopWatchingRun();
  clearFiles(view);
  const initialTarget = task.active_provider || task.provider;
  view = {...emptyView(task.provider), targetProvider: initialTarget, sessionId: task.session_id, run: task.id, runModel: task.model ?? null,
    runProvider: task.active_provider ?? null, historyOpening: Boolean(task.session_id), busy: true, title: task.title};
  const target = view;
  restoreRecentHistory(target);
  if (!target.sessionId && !target.fastModel) {
    const starting = outgoingFor(target).find(entry => !entry.followUp && entry.targetProvider === initialTarget);
    if (typeof starting?.options.fast_mode === "boolean") {
      target.fast = starting.options.fast_mode;
      target.fastModel = starting.options.model;
    }
  }
  restoreSessionSpeed(target);
  restorePermissionMode(target);
  drawer(false);
  if (target.sessionId) void openSessionHistory(target);
  paint();
  loadModels(initialTarget);
  watchRun(target);
}

// Session controls deliberately separate actions from per-draft configuration.
let sessionSurface = null;
const sessionPending = new Set();
const sessionMenu = $("session-menu");
const sessionDialog = $("session-dialog");
const sessionKey = target => `${target.provider}:${target.sessionId}`;
const sameSession = target => target === view && target.sessionId === view.sessionId;
const sessionUnavailable = target => target.busy || target.sending || sessionPending.has(sessionKey(target)) ||
  histories.get(target.provider)?.native_sessions?.some(row => row.sessionId === target.sessionId && row.status === "busy");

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
  if (!view.sessionId || sessionSurface?.pending) return;
  closeComposerSettings(); closePicker(); drawer(false);
  const target = view;
  const list = $("session-menu-list"); list.replaceChildren();
  const add = (label, kind, unavailable = false, description = "") => {
    const row = button("", "picker-option session-menu-option", () => openSessionForm(kind, target));
    const copy = element("span", "", "picker-option-copy");
    copy.append(element("strong", t(label)));
    if (description) copy.append(element("small", t(description)));
    row.append(copy); row.disabled = unavailable; list.append(row);
  };
  const busy = sessionUnavailable(target);
  add("上下文用量", "context");
  if (target.provider !== "antigravity") {
    add("重命名", "rename", busy); add("创建分支", "fork", busy);
    if (target.provider === "codex") {
      add("目标", "goal", busy); add("审查改动", "review", busy);
      add(target.data?.archived ? "恢复归档" : "归档", target.data?.archived ? "unarchive" : "archive", busy);
    }
    if (target.provider === "claude") add("回退文件", "rewind", busy);
  }
  add("本轮设置", "setup", busy);
  if (target.provider !== "antigravity") {
    list.append(element("div", t("高级操作"), "session-menu-section"));
    add("MCP 与扩展", "extensions", busy);
  }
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
  if (state.kind !== "context") {
    footer.append(button(t("取消"), "secondary", () => closeSessionSurfaces(true)));
  }
  if (label) {
    const confirm = button(t(label), "primary"); confirm.type = "submit";
    footer.append(confirm); state.confirm = confirm;
  }
  state.submit = submit;
  state.confirmLabel = label;
}

function sessionStatus(text, tone = "") {
  const node = element("p", t(text), `session-hint ${tone}`); node.setAttribute("role", "status"); return node;
}

function activeSurface(state) { return sessionSurface === state && sameSession(state.target); }

async function mutateSession(state, action, after) {
  if (!activeSurface(state) || state.pending || sessionUnavailable(state.target)) return;
  const target = state.target;
  state.pending = true; sessionPending.add(sessionKey(target));
  renderControls();
  $("session-error").hidden = true;
  for (const control of sessionDialog.querySelectorAll("button,input,textarea,select")) control.disabled = true;
  if (state.confirm) state.confirm.textContent = t("正在处理…");
  try {
    const result = await api(`/sessions/${target.provider}/${target.sessionId}/actions`, action);
    await after(result, activeSurface(state));
  } catch (error) {
    if (activeSurface(state)) notice($("session-error"), error.message);
  } finally {
    state.pending = false; sessionPending.delete(sessionKey(target));
    if (target === view) renderControls();
    if (activeSurface(state)) {
      for (const control of sessionDialog.querySelectorAll("button,input,textarea,select")) control.disabled = false;
      if (state.confirm) state.confirm.textContent = t(state.confirmLabel);
    }
  }
}

function openSessionForm(kind, target = view) {
  if (target !== view || (!target.sessionId && kind !== "setup")) return;
  if (!closeSessionSurfaces(false)) return;
  closeComposerSettings(); closePicker(); drawer(false);
  const state = {target, kind, pending:false, trigger:$("session-more")};
  sessionSurface = state;
  $("session-dialog-close").disabled = false;
  const title = {rename:"重命名",fork:"创建分支",goal:"目标",review:"审查改动",archive:"归档",unarchive:"恢复归档",rewind:"回退文件",context:"上下文用量",extensions:"MCP 与扩展",setup:"本轮设置"}[kind];
  const heading = $("session-dialog-title");
  setText(heading, t(title));
  const body = $("session-form-body"); body.replaceChildren(); notice($("session-error"), "");
  if (kind === "rename") {
    const input = sessionField(body, "会话名称", sessionInput(target.data?.title || target.title || ""));
    input.required = true; input.maxLength = 150; input.autocomplete = "off";
    state.confirmLabel = "保存";
    sessionFooter(state, "保存", () => {
      const name = input.value.trim(); if (!name) { input.focus(); return; }
      return mutateSession(state, {action:"rename",name}, async (_result, current) => {
        if (target.data) target.data = {...target.data, title:name}; target.title = name;
        if (current) { closeSessionSurfaces(false, true); renderHeader(); feedback("会话名称已更新"); }
        await refreshHistories(true);
      });
    });
  } else {
    renderSessionTask(state, body);
  }
  sessionDialog.showModal();
  const focus = kind === "context" ? heading : body.querySelector("input,textarea,select");
  focus?.focus({preventScroll:true});
}

function draftConfiguration(target) {
  target.turnSettings ||= new Map();
  const key = `${target.provider}:${target.data?.cwd || target.cwd}`;
  if (!target.turnSettings.has(key)) target.turnSettings.set(key, {directories:"",files:"",agent:"",worktree:""});
  return target.turnSettings.get(key);
}

function parsePathList(raw) {
  const seen = new Set();
  const list = [];
  for (const line of String(raw || "").split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    list.push(trimmed);
    if (list.length >= 16) break;
  }
  return list;
}

function formatByteCount(bytes) {
  if (!Number.isFinite(bytes) || bytes < 1024) return `${bytes || 0} B`;
  const kb = bytes / 1024;
  return kb < 1024 ? `${kb.toFixed(1)} KB` : `${(kb / 1024).toFixed(1)} MB`;
}

function knownRecentFolders() {
  const seen = new Set();
  const folders = [];
  for (const session of listedSessions()) {
    const cwd = session.cwd?.trim();
    if (cwd && !seen.has(cwd)) { seen.add(cwd); folders.push(cwd); }
    if (folders.length >= 100) break;
  }
  return folders;
}

function relativeDisplayPath(fullPath, roots) {
  for (const root of roots) {
    if (!root) continue;
    const prefix = root.endsWith("/") || root.endsWith("\\") ? root : `${root}/`;
    if (fullPath.startsWith(prefix)) return fullPath.slice(prefix.length);
  }
  return fullPath;
}

function openRemotePathPicker({mode, cwd = "", roots = [], selected = [], onChange}) {
  const maxSelection = 16;
  const dialog = element("dialog", "", "app-dialog session-dialog remote-path-dialog");
  const picked = [...parsePathList(selected.join("\n"))];
  let tab = mode === "directories" ? "known" : "search";
  let currentDir = (cwd || roots[0] || "").trim();
  let parentDir = null;
  let homeDir = null;
  let includeHidden = false;
  let browserFilter = "";
  let searchQuery = "";
  let searchTimer = 0;
  let revision = 0;

  const header = element("div", "", "dialog-head");
  const title = element("h2", t(mode === "directories" ? "选择电脑上的目录" : "选择电脑上的文件"));
  const closeBtn = button(t("完成"), "primary", () => finish());
  closeBtn.type = "button";
  header.append(title, closeBtn);

  const tabs = element("div", "", "remote-picker-tabs");
  const primaryTab = button(
    t(mode === "directories" ? "已知目录" : "搜索工作区"),
    "secondary",
    () => { tab = mode === "directories" ? "known" : "search"; renderBody(); }
  );
  primaryTab.type = "button";
  const browseTab = button(
    t(mode === "directories" ? "浏览电脑文件夹" : "按目录浏览"),
    "secondary",
    () => { tab = "browse"; renderBody(); }
  );
  browseTab.type = "button";
  tabs.append(primaryTab, browseTab);

  const summary = element("div", "", "remote-picker-summary");
  const content = element("div", "", "remote-picker-body");

  dialog.append(header, tabs, summary, content);
  document.body.append(dialog);

  const sync = () => {
    onChange([...picked]);
    renderSummary();
  };

  const togglePath = (path) => {
    const idx = picked.indexOf(path);
    if (idx >= 0) picked.splice(idx, 1);
    else if (picked.length < maxSelection) picked.push(path);
    sync();
  };

  const renderSummary = () => {
    summary.textContent = mode === "directories"
      ? t("已选目录 ({count}/{max})", {count: String(picked.length), max: String(maxSelection)})
      : t("已选文件 ({count}/{max})", {count: String(picked.length), max: String(maxSelection)});
  };

  const updateTabs = () => {
    const onPrimary = tab !== "browse";
    primaryTab.classList.toggle("is-active", onPrimary);
    browseTab.classList.toggle("is-active", !onPrimary);
  };

  const showPathError = (list, error, retry) => {
    const status = element("p", t(error.message), "session-hint");
    status.setAttribute("role", "status");
    list.replaceChildren(status);
    if (error.message === REMOTE_FILE_ACCESS_NOTICE) {
      const retryButton = button(t("重试"), "secondary", retry);
      retryButton.type = "button";
      list.append(retryButton);
    }
  };

  const renderKnownDirectories = () => {
    content.replaceChildren();
    const filter = sessionInput("", "search");
    filter.placeholder = t("搜索已知项目和文件夹");
    const list = element("div", "", "remote-picker-list");
    content.append(filter, list);

    const projects = nativeProjects().filter(p => p.roots?.length);
    const projectRoots = new Set(projects.flatMap(p => p.roots));
    const recents = knownRecentFolders().filter(folder => folder !== cwd && !projectRoots.has(folder));

    const draw = () => {
      list.replaceChildren();
      const q = filter.value.trim().toLowerCase();
      const rows = [];
      for (const project of projects) {
        for (const root of project.roots) {
          if (root === cwd) continue;
          const label = project.roots.length > 1 ? `${project.name} · ${folderName(root)}` : project.name;
          if (!q || label.toLowerCase().includes(q) || root.toLowerCase().includes(q)) {
            rows.push({label, path: root});
          }
        }
      }
      for (const folder of recents) {
        const label = folderName(folder) || folder;
        if (!q || label.toLowerCase().includes(q) || folder.toLowerCase().includes(q)) {
          rows.push({label, path: folder});
        }
      }
      if (!rows.length) {
        list.append(element("p", t("没有匹配项。"), "session-hint"));
        return;
      }
      for (const item of rows) {
        const checked = picked.includes(item.path);
        const disabled = !checked && picked.length >= maxSelection;
        const row = button("", `picker-option remote-picker-row${checked ? " is-selected" : ""}`, () => {
          togglePath(item.path);
          draw();
        });
        row.type = "button";
        row.disabled = disabled;
        const copy = element("span", "", "picker-option-copy");
        copy.append(element("strong", item.label), element("small", item.path));
        row.append(copy);
        if (checked) row.append(element("span", "✓", "picker-check"));
        list.append(row);
      }
    };
    filter.addEventListener("input", draw);
    draw();
  };

  const renderFileSearch = () => {
    content.replaceChildren();
    const validRoots = parsePathList(roots.join("\n"));
    const search = sessionInput(searchQuery, "search");
    search.placeholder = t("搜索工作区中的文件名或路径");
    const list = element("div", "", "remote-picker-list");
    content.append(search, list);

    if (!validRoots.length) {
      list.append(element("p", t("尚未选择工作目录，可直接按目录浏览电脑文件。"), "session-hint"));
      return;
    }

    const load = async () => {
      const current = ++revision;
      list.replaceChildren(element("p", t("正在搜索电脑文件…"), "session-hint"));
      try {
        const params = new URLSearchParams({
          roots: validRoots.join("\n"),
          q: searchQuery.trim(),
          limit: "80",
        });
        const data = await api(`/fs/search?${params}`);
        if (current !== revision) return;
        const items = data.items || [];
        const drawItems = () => {
          list.replaceChildren();
          if (!items.length) {
            list.append(element("p", t(searchQuery.trim() ? "没有找到匹配的文件。" : "当前工作区没有可选文件。"), "session-hint"));
            return;
          }
          for (const item of items) {
            const checked = picked.includes(item.path);
            const disabled = Boolean(item.too_large) || (!checked && picked.length >= maxSelection);
            const row = button("", `picker-option remote-picker-row${checked ? " is-selected" : ""}`, () => {
              togglePath(item.path);
              drawItems();
            });
            row.type = "button";
            row.disabled = disabled;
            const prefix = validRoots.length > 1 ? `${folderName(item.root)}/` : "";
            const copy = element("span", "", "picker-option-copy");
            copy.append(element("strong", item.name));
            copy.append(element("small", `${prefix}${item.relative} · ${item.too_large ? t("超过 1 MiB") : formatByteCount(item.size)}`));
            row.append(copy);
            if (checked) row.append(element("span", "✓", "picker-check"));
            list.append(row);
          }
          if (data.truncated) list.append(element("p", t("结果较多，输入关键词可进一步筛选。"), "session-hint"));
        };
        drawItems();
      } catch (error) {
        if (current !== revision) return;
        showPathError(list, error, load);
      }
    };

    search.addEventListener("input", () => {
      searchQuery = search.value;
      clearTimeout(searchTimer);
      searchTimer = setTimeout(load, 200);
    });
    load();
  };

  const renderBrowser = () => {
    content.replaceChildren();
    const pathBar = element("div", "", "remote-browser-head");
    const pathLabel = element("code", currentDir || t("主目录"));
    const nav = element("div", "", "session-inline-actions");
    const filter = sessionInput(browserFilter, "search");
    filter.placeholder = t("筛选当前目录");
    const list = element("div", "", "remote-picker-list");
    pathBar.append(pathLabel, nav);
    content.append(pathBar, filter, list);

    let entries = [];
    let truncated = false;

    const drawEntries = () => {
      list.replaceChildren();
      const q = browserFilter.trim().toLowerCase();
      const visible = q ? entries.filter(e => e.name.toLowerCase().includes(q)) : entries;
      if (!visible.length) {
        list.append(element("p", t(q ? "没有匹配项。" : (mode === "directories" ? "此目录下没有子文件夹。" : "空文件夹")), "session-hint"));
        return;
      }
      for (const entry of visible) {
        if (entry.dir) {
          const wrap = element("div", "", "remote-browser-row");
          const open = button("", "picker-option remote-picker-row", () => {
            currentDir = entry.path;
            browserFilter = "";
            filter.value = "";
            loadDir();
          });
          open.type = "button";
          const copy = element("span", "", "picker-option-copy");
          copy.append(element("strong", `📁 ${entry.name}`));
          open.append(copy, element("span", "›", "remote-browser-chevron"));
          wrap.append(open);
          if (mode === "directories") {
            const checked = picked.includes(entry.path);
            const pickBtn = button(checked ? "✓" : "+", checked ? "primary remote-pick-btn" : "secondary remote-pick-btn", () => {
              togglePath(entry.path);
              drawNav();
              drawEntries();
            });
            pickBtn.type = "button";
            pickBtn.disabled = !checked && picked.length >= maxSelection;
            pickBtn.title = t(checked ? "移除" : "添加");
            wrap.append(pickBtn);
          }
          list.append(wrap);
        } else if (mode === "files") {
          const checked = picked.includes(entry.path);
          const disabled = Boolean(entry.too_large) || (!checked && picked.length >= maxSelection);
          const row = button("", `picker-option remote-picker-row${checked ? " is-selected" : ""}`, () => {
            togglePath(entry.path);
            drawEntries();
          });
          row.type = "button";
          row.disabled = disabled;
          const copy = element("span", "", "picker-option-copy");
          copy.append(element("strong", entry.name));
          copy.append(element("small", entry.too_large ? t("超过 1 MiB") : formatByteCount(entry.size)));
          row.append(copy);
          if (checked) row.append(element("span", "✓", "picker-check"));
          list.append(row);
        }
      }
      if (truncated) list.append(element("p", t("内容较多，仅显示前 500 项。"), "session-hint"));
    };

    const drawNav = () => {
      nav.replaceChildren();
      if (parentDir) {
        const up = button(t("上一级"), "secondary", () => { currentDir = parentDir; browserFilter = ""; filter.value = ""; loadDir(); });
        up.type = "button";
        nav.append(up);
      }
      if (homeDir && homeDir !== currentDir) {
        const home = button(t("主目录"), "secondary", () => { currentDir = homeDir; browserFilter = ""; filter.value = ""; loadDir(); });
        home.type = "button";
        nav.append(home);
      }
      if (cwd && cwd !== currentDir) {
        const ws = button(t("工作区"), "secondary", () => { currentDir = cwd; browserFilter = ""; filter.value = ""; loadDir(); });
        ws.type = "button";
        nav.append(ws);
      }
      const hiddenBtn = button(t("显示隐藏项"), includeHidden ? "primary" : "secondary", () => {
        includeHidden = !includeHidden;
        loadDir();
      });
      hiddenBtn.type = "button";
      nav.append(hiddenBtn);
      if (mode === "directories" && currentDir) {
        const checked = picked.includes(currentDir);
        const addHere = button(
          t(checked ? "已添加当前目录（点击移除）" : "添加当前目录"),
          checked ? "secondary" : "primary",
          () => { togglePath(currentDir); drawNav(); }
        );
        addHere.type = "button";
        addHere.disabled = !checked && picked.length >= maxSelection;
        nav.append(addHere);
      }
    };

    const loadDir = async () => {
      const current = ++revision;
      nav.replaceChildren();
      filter.disabled = true;
      list.replaceChildren(element("p", t("正在读取电脑目录…"), "session-hint"));
      try {
        const params = new URLSearchParams({
          only_dirs: mode === "directories" ? "true" : "false",
          include_hidden: includeHidden ? "true" : "false",
        });
        if (currentDir) params.set("path", currentDir);
        const data = await api(`/fs/list?${params}`);
        if (current !== revision) return;
        currentDir = data.path || currentDir;
        parentDir = data.parent || null;
        homeDir = data.home || null;
        entries = data.entries || [];
        truncated = Boolean(data.truncated);
        pathLabel.textContent = currentDir;
        filter.disabled = false;
        drawNav();
        drawEntries();
      } catch (error) {
        if (current !== revision) return;
        showPathError(list, error, loadDir);
        if (currentDir && error.message !== REMOTE_FILE_ACCESS_NOTICE) {
          const reset = button(t("回到主目录"), "secondary", () => { currentDir = ""; loadDir(); });
          reset.type = "button";
          list.append(reset);
        }
      }
    };

    filter.addEventListener("input", () => {
      browserFilter = filter.value;
      drawEntries();
    });
    loadDir();
  };

  const renderBody = () => {
    clearTimeout(searchTimer);
    revision += 1;
    updateTabs();
    renderSummary();
    if (tab === "browse") renderBrowser();
    else if (mode === "directories") renderKnownDirectories();
    else renderFileSearch();
  };

  const finish = () => {
    clearTimeout(searchTimer);
    revision += 1;
    if (dialog.open) dialog.close();
    dialog.remove();
  };

  dialog.addEventListener("cancel", event => { event.preventDefault(); finish(); });
  dialog.addEventListener("click", event => { if (event.target === dialog) finish(); });
  renderBody();
  dialog.showModal();
}

function buildSetupFields(body, target, configuration, update = () => {}) {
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
          update();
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
          update();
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
        update();
      }
    });
    custom.addEventListener("input", () => {
      configuration.agent = custom.value;
      update();
    });

    const params = new URLSearchParams();
    if (cwd) params.set("cwd", cwd);
    api(`/agents/${encodeURIComponent(target.provider)}${params.toString() ? `?${params}` : ""}`)
      .then(data => {
        if (body.isConnected) populateAgents(data?.agents || []);
      })
      .catch(() => {});
  }
  if (target.provider === "claude" && isNewView(target)) {
    const worktree = sessionField(body, "独立 Worktree", sessionInput(configuration.worktree), "可选，输入新 Worktree 名称");
    worktree.addEventListener("input", () => { configuration.worktree = worktree.value; update(); });
  }
}

let draftSettingsKey = "";
let draftSettingsTarget = null;
let draftSettingsConfiguration = null;
function renderDraftSettings() {
  const key = `${language}:${view.provider}:${view.data?.cwd || view.cwd}:${isNewView(view)}`;
  const configuration = draftConfiguration(view);
  if (draftSettingsKey === key && draftSettingsTarget === view && draftSettingsConfiguration === configuration) return;
  draftSettingsTarget = view;
  draftSettingsConfiguration = configuration;
  draftSettingsKey = key; $("draft-settings").open = false;
  const body = $("draft-settings-fields"); body.replaceChildren();
  buildSetupFields(body, view, configuration);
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

const nativeSearch = {query:"",archived:false,active:false,pending:false,hits:[],error:"",revision:0};
function renderNativeSearch() {
  const query = $("session-search").value.trim();
  const allowed = filter === "all" || filter === "codex";
  if (nativeSearch.query !== query || !allowed) {
    nativeSearch.revision++; nativeSearch.query = query; nativeSearch.active = false;
    nativeSearch.pending = false; nativeSearch.hits = []; nativeSearch.error = "";
  }
  $("search-tools").hidden = !query || !allowed;
  $("search-archived-row").hidden = !nativeSearch.active;
  const area = $("search-results"); area.hidden = !nativeSearch.active || !allowed || !query;
  if (area.hidden) return;
  area.replaceChildren(element("h3",t("Codex 原生全文搜索")));
  if (nativeSearch.pending) { area.append(sessionStatus("正在搜索…")); return; }
  if (nativeSearch.error) { area.append(sessionStatus(nativeSearch.error)); return; }
  if (!nativeSearch.hits.length) { area.append(sessionStatus("没有匹配的消息")); return; }
  for (const hit of nativeSearch.hits) {
    if (helperUI.ownsSession(hit.thread.id)) continue;
    const row = button("","search-hit",async () => {
      const thread = hit.thread, term = nativeSearch.query, archived = nativeSearch.archived;
      await openSession({provider:"codex",id:thread.id,title:thread.name || thread.preview || t("未命名会话"),cwd:thread.cwd,project_id:thread.projectId,archived});
      const target = view;
      if (target.sessionId !== thread.id) return;
      try {
        const occurrences = await api(`/sessions/codex/${thread.id}/occurrences?q=${encodeURIComponent(term)}`);
        if (target !== view) return;
        const turn = occurrences.data?.[0]?.turnId;
        const index = target.messages.findIndex(message => message.turn_id === turn && message.text.toLowerCase().includes(term.toLowerCase()));
        const node = $("messages").children[index];
        if (node) { node.scrollIntoView({block:"center"}); node.tabIndex = -1; node.focus({preventScroll:true}); }
        else feedback("匹配消息尚未载入，可在原会话中继续查看。");
      } catch (error) { if (target === view) notice(composerNotice,error.message); }
    });
    const title = hit.thread.name || hit.thread.preview || t("未命名会话");
    const kinds = attentionMarksFor(attentionFor("codex", hit.thread.id));
    const heading = element("span", "", "search-hit-heading");
    heading.append(element("strong", title), attentionMarks(kinds));
    row.append(heading, element("small", hit.snippet || ""));
    if (kinds.length) row.setAttribute("aria-label", [title, hit.snippet, ...kinds.map(kind => t(attentionLabels[kind]))].filter(Boolean).join(" · "));
    area.append(row);
  }
}
async function searchNativeMessages() {
  const query = $("session-search").value.trim(); if (!query) return;
  const revision = ++nativeSearch.revision;
  Object.assign(nativeSearch,{query,active:true,pending:true,error:"",archived:$("search-archived").checked});
  renderNativeSearch();
  try {
    const result = await api(`/search/codex?q=${encodeURIComponent(query)}&archived=${nativeSearch.archived}`);
    if (nativeSearch.revision !== revision) return;
    nativeSearch.hits = result.data || [];
  } catch (error) { if (nativeSearch.revision === revision) nativeSearch.error = error.message; }
  finally { if (nativeSearch.revision === revision) { nativeSearch.pending = false; renderNativeSearch(); } }
}
$("search-native").addEventListener("click",searchNativeMessages);
$("search-archived").addEventListener("change",searchNativeMessages);
$("session-search").addEventListener("keydown",event => { if (event.key === "Enter" && (filter === "all" || filter === "codex")) {event.preventDefault();searchNativeMessages();} });

function latestContext(target) {
  const live = target.snapshot?.replies?.map(reply => reply.work?.context).filter(Boolean).at(-1);
  return target.contextOverride || live || target.messages?.map(message => message.work?.context).filter(Boolean).at(-1) || null;
}

function nativeAction(target, action) {
  return api(`/sessions/${target.provider}/${target.sessionId}/actions`, action);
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
    row.append(element("dt",t(label)),element("dd",usage?.[key] == null ? t("引擎未报告") : usage[key].toLocaleString(language)));
    metrics.append(row);
  }
  return metrics;
}

function stageNativeCommand(state, command) {
  if (!activeSurface(state) || sessionUnavailable(state.target)) return;
  closeSessionSurfaces(false,true);
  const existing = $("prompt").value;
  if (existing.trim() || view.files.length) {
    view.otherDrafts.push({prompt:existing,files:view.files,withdrawn:view.editingWithdrawn,turnSettings:new Map([...view.turnSettings || []].map(([key,value]) => [key,{...value}]))});
    view.files = []; view.editingWithdrawn = false;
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
    sessionFooter(state,target.provider !== "antigravity" && !sessionUnavailable(target) ? "压缩上下文" : null,
      () => stageNativeCommand(state,"/compact"));
  } else if (state.kind === "setup") {
    const configuration = {...draftConfiguration(target)};
    body.append(sessionStatus("此设置仅用于下一次启动，不会改变正在运行的回复。"));
    buildSetupFields(body,target,configuration);
    sessionFooter(state,"保存",() => {
      Object.assign(draftConfiguration(target),configuration); closeSessionSurfaces(true);
      feedback("本轮设置已保存");
    });
  } else if (["fork","archive","unarchive"].includes(state.kind)) {
    body.append(sessionStatus(({fork:"从当前记录创建独立分支，原会话保持不变。",archive:"归档后可从侧栏的 Codex 搜索中找到并恢复。",unarchive:"恢复后，此会话将重新出现在历史列表中。"})[state.kind]));
    state.confirmLabel = ({fork:"创建分支",archive:"归档",unarchive:"恢复归档"})[state.kind];
    sessionFooter(state,state.confirmLabel,() => mutateSession(state,{action:state.kind},async (result,current) => {
      if (state.kind === "fork") {
        if (!result?.session_id) throw new Error(t("引擎未返回新会话，请刷新历史确认。"));
        await refreshHistories(true);
        if (!activeSurface(state)) return;
        const session = listedSessions().find(row => row.provider === target.provider && row.id === result.session_id) ||
          {...target.data,provider:target.provider,id:result.session_id,title:t("会话分支"),cwd:target.data?.cwd || target.cwd};
        closeSessionSurfaces(false,true); await openSession(session);
      } else {
        if (current) closeSessionSurfaces(false,true);
        await refreshHistories(true);
        if (view === target && state.kind === "archive") startNew(target.provider,target.data?.cwd || target.cwd);
        else if (view === target) { target.data = {...target.data,archived:false}; renderHeader(); }
      }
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
        if (goal.tokensUsed != null) area.append(sessionStatus(t("已使用 {count} Token",{count:goal.tokensUsed.toLocaleString(language)})));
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
    const choice = element("select"); choice.append(new Option(t("选择一条用户消息"),"")); choice.required = true;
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

function renderHeader() {
  const isNew = isNewView(view);
  if (sessionSurface && sessionSurface.target !== view) closeSessionSurfaces(false, true);
  if (sessionSurface?.pending) $("session-more").disabled = true;
  else $("session-more").disabled = false;
  $("session-more").hidden = !view.sessionId;
  renderDraftSettings();
  const title = view.run ? view.title : view.data?.title || view.title;
  setText($("chat-title"), isNew ? "Naro" : title || view.data?.title || t("未命名会话"));
  const projectId = view.data?.project_id || (view.location.startsWith("project:") ? view.location.slice(8) : null);
  const path = view.data?.cwd || view.cwd;
  const catalog = nativeProjects();
  const project = projectId ? catalog.find(project => project.id === projectId) :
    view.provider === "codex" ? projectsByRoot(catalog).get(path) : null;
  const projectName = project?.name || folderName(path);
  setText($("chat-path"), projectName);
  $("chat-path").hidden = !projectName;
  setText($("active-provider"), engines[activeTargetProvider(view)]?.label || engines[view.provider].label);
  $("chat-details").hidden = isNew;
  $("new-view").hidden = !isNew;
  if (!isNew) closePicker();
  if (typeof syncGitCwd === "function") syncGitCwd();
}

function appendInline(node, text) {
  for (const part of text.split(/(`[^`\r\n]+`|\*\*[^*\r\n]+\*\*)/)) {
    if (part.startsWith("`") && part.endsWith("`") && part.length > 2) {
      node.append(element("code", part.slice(1, -1)));
    } else if (part.startsWith("**") && part.endsWith("**") && part.length > 4) {
      node.append(element("strong", part.slice(2, -2)));
    } else {
      node.append(part);
    }
  }
}

function markup(text) {
  const wrapper = element("div", "", "message-text");
  for (const [index, block] of text.split(/^ {0,3}```[^\r\n]*\r?$/m).entries()) {
    if (index % 2) {
      const pre = element("pre");
      pre.append(element("code", block.replace(/^\r?\n/, "")));
      wrapper.append(pre);
      continue;
    }
    let paragraph = null;
    let list = null;
    for (const line of block.split(/\r?\n/)) {
      const heading = line.match(/^ {0,3}(#{1,6})[ \t]+(.+)$/);
      const item = line.match(/^ {0,3}([-+*]|\d{1,9}[.)])[ \t]+(.+)$/);
      if (heading || !line.trim()) {
        paragraph = list = null;
        if (heading) {
          const title = element("h" + Math.min(heading[1].length + 1, 5));
          appendInline(title, heading[2]);
          wrapper.append(title);
        }
      } else if (item) {
        paragraph = null;
        const type = item[1].length > 1 ? "ol" : "ul";
        if (list?.localName !== type) {
          list = element(type);
          if (type === "ol") list.start = parseInt(item[1], 10);
          wrapper.append(list);
        }
        const row = element("li");
        appendInline(row, item[2]);
        list.append(row);
      } else {
        list = null;
        if (!paragraph) {
          paragraph = element("p");
          wrapper.append(paragraph);
        } else {
          paragraph.append("\n");
        }
        appendInline(paragraph, line);
      }
    }
  }
  return addCodeCopyButtons(wrapper);
}

function renderedMarkup(text, html) {
  if (typeof html !== "string") return markup(text);
  const body = element("div", "", "message-text rendered-message");
  body.innerHTML = html;
  for (const link of body.querySelectorAll("a")) {
    const href = link.getAttribute("href");
    if (href?.startsWith("/api/")) link.href = scopedAsset(href);
    configurePreviewLink(link, href, link.textContent.trim());
  }
  return addCodeCopyButtons(body);
}

function localFilePreviewPath(href) {
  return href?.match(/^\/api(\/file-previews\/[a-f0-9]{64})$/)?.[1];
}

function chatImagePath(href) {
  return href?.match(/^\/api(\/previews\/(?:[a-f0-9]{64}|inline-[a-f0-9]{32}(?:[a-f0-9]{32})?)|\/runs\/[\w-]+\/images\/\d+)$/)?.[1];
}

function isWorkspaceImage(path) {
  return path?.startsWith("/previews/") && !path.startsWith("/previews/inline-");
}

function cachedChatImage(path) {
  const image = chatImages.get(path);
  if (image) {
    chatImages.delete(path);
    chatImages.set(path, image);
  }
  return image;
}

function removeChatImage(path) {
  chatImageBytes -= chatImages.get(path)?.size ?? 0;
  chatImages.delete(path);
}

function clearChatImages(matches = () => true) {
  for (const path of chatImages.keys()) if (matches(path)) removeChatImage(path);
  for (const path of chatImageRequests.keys()) if (matches(path)) chatImageRequests.delete(path);
}

function requestChatImage(path, {refresh = false, quiet = false} = {}) {
  if (refresh) removeChatImage(path);
  const pending = chatImageRequests.get(path);
  if (pending) return pending;

  const request = api(path, undefined, {binary: true, quiet}).then(image => {
    if (chatImageRequests.get(path) !== request) return;
    if (!image.type.startsWith("image/") || !image.size) throw new Error("原图不存在或暂时无法预览");
    if (image.size <= chatImageByteLimit) {
      while (chatImages.size >= chatImageLimit || chatImageBytes + image.size > chatImageByteLimit) {
        removeChatImage(chatImages.keys().next().value);
      }
      chatImages.set(path, image);
      chatImageBytes += image.size;
    }
    return image;
  }).finally(() => {
    if (chatImageRequests.get(path) === request) chatImageRequests.delete(path);
  });
  chatImageRequests.set(path, request);
  return request;
}

function updateRemoteFileAccess(allowed) {
  if (typeof allowed !== "boolean" || allowed === remoteFileAccess) return;
  const previous = remoteFileAccess;
  remoteFileAccess = allowed;
  helperUI.privacyChanged(allowed);
  if (!allowed) {
    clearChatImages(isWorkspaceImage);
    if (isWorkspaceImage(filePreview?.path)) filePreviewDialog.close();
  }
  if (!allowed || previous === false) {
    for (const link of $("workspace").querySelectorAll("a[data-workspace-image]")) {
      workspaceImageThumbnails.get(link)?.();
    }
  }
}

function configurePreviewLink(link, href, name) {
  const image = chatImagePath(href);
  const path = image || localFilePreviewPath(href);
  if (!path || image) openInNewTab(link);
  if (!path) return;
  link.setAttribute("aria-haspopup", "dialog");
  link.addEventListener("click", event => {
    if (image && (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey)) return;
    event.preventDefault();
    // A touch tap can leave the conversation focused. Avoid restoring it on close.
    if (!filePreviewDialog.open && event.detail > 0 && document.activeElement === conversation) {
      conversation.blur();
    }
    loadFilePreview(path, false, name);
  });
}

async function loadFilePreview(path, source = false, name = "", force = false) {
  if (filePreview?.imageUrl) URL.revokeObjectURL(filePreview.imageUrl);
  const preview = {path, source, name, file: null, imageUrl: null};
  filePreview = preview;
  const image = !path.startsWith("/file-previews/");
  const cached = image && !force && cachedChatImage(path);
  const status = $("file-preview-notice");
  const refresh = $("file-preview-refresh");
  setText($("file-preview-title"), (image && name) || t("文件预览"));
  $("file-preview-content").replaceChildren();
  $("file-preview-copy").replaceChildren();
  $("file-preview-modes").hidden = true;
  refresh.disabled = true;
  notice(status, cached ? "" : "正在读取文件…");
  if (!filePreviewDialog.open) filePreviewDialog.showModal();
  try {
    const file = image ? cached || await requestChatImage(path, {refresh: force}) : await api(path);
    if (!file || filePreview !== preview || !filePreviewDialog.open) return;
    notice(status, "");
    if (image) {
      const img = element("img", "", "file-preview-image");
      img.alt = name;
      img.addEventListener("error", () => {
        if (chatImages.get(path) === file) removeChatImage(path);
        if (filePreview === preview && filePreviewDialog.open) notice(status, "原图不存在或暂时无法预览");
      }, {once: true});
      preview.imageUrl = URL.createObjectURL(file);
      img.src = preview.imageUrl;
      $("file-preview-content").replaceChildren(img);
      $("file-preview-scroll").scrollTo(0, 0);
      return;
    }
    preview.file = file;
    setText($("file-preview-title"), file.name);
    $("file-preview-copy").append(copyTextButton(file.text, "复制文件内容", () =>
      notice(status, "选中文件内容即可复制。")));
    showFilePreview(source);
  } catch (error) {
    if (filePreview === preview && filePreviewDialog.open) notice(status, error.message);
  } finally {
    if (filePreview === preview) refresh.disabled = false;
  }
}

function showFilePreview(source) {
  const {file} = filePreview;
  if (!file) return;
  filePreview.source = source;
  const canRender = typeof file.html === "string";
  $("file-preview-modes").hidden = !canRender;
  $("file-preview-rendered").setAttribute("aria-pressed", String(!source));
  $("file-preview-source").setAttribute("aria-pressed", String(source));
  const content = $("file-preview-content");
  if (canRender && !source) {
    content.replaceChildren(renderedMarkup(file.text, file.html));
  } else if (typeof file.code_html === "string") {
    const pre = element("pre", "", "file-preview-raw");
    const code = document.createElement("code");
    code.innerHTML = file.code_html;
    pre.append(code);
    content.replaceChildren(pre);
  } else {
    content.replaceChildren(element("pre", file.text, "file-preview-raw"));
  }
  $("file-preview-scroll").scrollTo(0, 0);
}

$("file-preview-close").addEventListener("click", () => filePreviewDialog.close());
$("file-preview-refresh").addEventListener("click", () => loadFilePreview(filePreview.path, filePreview.source, filePreview.name, true));
$("file-preview-rendered").addEventListener("click", () => showFilePreview(false));
$("file-preview-source").addEventListener("click", () => showFilePreview(true));
filePreviewDialog.addEventListener("close", () => {
  if (filePreviewDialog.open) return;
  if (filePreview?.imageUrl) URL.revokeObjectURL(filePreview.imageUrl);
  filePreview = null;
  $("file-preview-content").replaceChildren();
  $("file-preview-copy").replaceChildren();
  notice($("file-preview-notice"), "");
});

function addCodeCopyButtons(body) {
  for (const code of body.querySelectorAll("pre > code")) {
    const pre = code.parentElement;
    const block = element("div", "", "code-block");
    const toolbar = element("div", "", "code-block-toolbar");
    toolbar.append(copyTextButton(code.textContent.replace(/\r?\n$/, ""), "复制代码"));
    pre.replaceWith(block);
    block.append(toolbar, pre);
  }
  return body;
}

function message(role, text, {rendered, work, key, running = false, attachments, local_files: localFiles, delivery,
  includeNotes = true, relatedAgents, streamingText = false, provider: msgProvider, model: msgModel} = {},
  row = element("article", "", "message " + role)) {
  const parts = [];
  if (role !== "assistant") {
    const display = text.trimEnd();
    const sending = delivery?.label === "发送中";
    const bubbleDelivery = sending ? null : delivery;
    if (attachments?.length) parts.push(["images", attachments, () => sentImages(attachments)]);
    if (localFiles?.length) parts.push(["files", localFiles, () => sentFiles(localFiles)]);
    if (display || bubbleDelivery) {
      parts.push(["bubble", [display, bubbleDelivery], () => {
        const bubble = element("div", "", "message-bubble");
        if (display) bubble.append(element("div", display, "message-text"));
        if (bubbleDelivery) {
          const status = element("div", "", "message-delivery");
          status.classList.toggle("message-delivery-error", Boolean(bubbleDelivery.error) || bubbleDelivery.label === "发送失败" || bubbleDelivery.label === "发送未确认");
          const label = element("span", t(bubbleDelivery.label));
          label.setAttribute("role", "status");
          status.append(label);
          if (bubbleDelivery.error) status.append(element("span", t(bubbleDelivery.error), "message-delivery-detail"));
          if (bubbleDelivery.retryId) status.append(button(t("重试"), "message-retry", () => retryOutgoing(bubbleDelivery.retryId)));
          if (bubbleDelivery.editId) status.append(button(t("编辑消息"), "message-edit", () => editOutgoing(bubbleDelivery.editId)));
          bubble.append(status);
        }
        return bubble;
      }]);
    }
    if (display || sending) parts.push(["actions", [text, sending], (actions = element("div", "", "message-actions")) => {
      const controls = [];
      if (sending) controls.push(["sending", true, () => {
        const status = element("span", t("发送中"), "message-delivery");
        status.setAttribute("role", "status");
        return status;
      }]);
      if (display) controls.push(["copy", text, () => copyTextButton(text)]);
      renderList(actions, controls);
      return actions;
    }]);
    renderList(row, parts);
    return row;
  }
  const metaLabel = [engines[msgProvider]?.label, msgModel].filter(Boolean).join(" · ");
  if (metaLabel) parts.push(["meta", metaLabel, () => element("div", metaLabel, "message-meta")]);
  if (work?.plan?.length) parts.push(["plan", work.plan, previous => {
    const label = t("计划");
    const panel = previous || disclosure("turn-plan", key + ":plan", label, false);
    if (!previous) panel.append(element("ul", "", "plan-steps"));
    setText(panel.firstElementChild, label);
    const statuses = {pending:"待办", inProgress:"进行中", completed:"已完成"};
    panel.lastElementChild.replaceChildren(...work.plan.map(step =>
      element("li", `${t(statuses[step.status] || step.status)} · ${step.step}`)));
    return panel;
  }]);
  const steps = work?.steps || [];
  if (includeNotes) {
    for (const step of steps) {
      if (step.kind === "note" && step.text) parts.push(["note:" + step.id, step.text, () => markup(step.text)]);
    }
  }
  const characters = [...text];
  const activity = steps.flatMap((step, index) => visibleWorkStep(step)
    ? [{step, offset: step.text_offset ?? 0, order: index * 2 + 1}] : []);
  if (relatedAgents?.length) {
    activity.push(...agentActivities(work, relatedAgents, characters.length));
    activity.sort((a, b) => a.offset - b.offset || a.order - b.order);
  }
  let offset = 0;
  const appendBody = end => {
    const start = offset;
    const content = characters.slice(start, end).join("");
    offset = end;
    if (!content.trim()) return;
    const tail = end === characters.length;
    const section = rendered?.sections?.find(section => section.offset === start)?.rendered;
    const nextSection = rendered?.sections?.find(section => section.offset > start);
    const sectionHtml = end === (nextSection?.offset ?? characters.length) ? section?.html : undefined;
    const html = streamingText && tail ? undefined : sectionHtml ?? (start === 0 && tail ? rendered?.html : undefined);
    parts.push(["body:" + start, [content, html], () => renderedMarkup(content, html)]);
  };
  for (let index = 0; index < activity.length;) {
    const current = activity[index++];
    const end = Math.min(Math.max(current.offset, offset), characters.length);
    appendBody(end);
    if (current.agentEvent) {
      const eventKey = current.agentEvent.id ? `${key}:agents:${current.agentEvent.id}` : `${key}:agent-summary`;
      parts.push([eventKey, [current.agentEvent.action, current.agents], panel => agentActivity(current, eventKey, panel)]);
      continue;
    }
    const group = [current.step];
    while (activity[index]?.step && activity[index].offset <= end) group.push(activity[index++].step);
    const groupKey = key + ":work:" + group[0].id;
    const html = group.map(step => rendered?.work_steps?.[step.id]);
    parts.push(["work:" + group[0].id, [group, html, running], panel => workSteps(group, html, groupKey, running, panel)]);
  }
  appendBody(characters.length);
  if (work?.changes?.length) parts.push(["files", work.changes, panel => fileChanges(work.changes, key, panel)]);
  if (rendered?.previews?.length) {
    parts.push(["previews", rendered.previews, gallery => previewImages(rendered.previews, gallery)]);
  }
  if (text.trim()) parts.push(["copy", text, () => copyTextButton(text)]);
  renderList(row, parts);
  return row;
}

function copyTextButton(text, label = "复制", onFailure = () => notice(composerNotice, "可选中消息文字后复制。")) {
  const control = button("", "message-copy", async () => {
    try {
      await navigator.clipboard.writeText(text);
      showCopied(true);
      clearTimeout(timer);
      timer = setTimeout(() => showCopied(false), 3000);
    } catch {
      onFailure();
    }
  });
  let timer;
  function showCopied(copied) {
    const title = t(copied ? "已复制" : label);
    control.classList.toggle("copied", copied);
    control.title = title;
    control.setAttribute("aria-label", title);
  }
  showCopied(false);
  return control;
}

function openInNewTab(link) {
  link.target = "_blank";
  link.rel = "noopener noreferrer";
}

function disclosure(className, key, label, open) {
  const details = element("details", "", className);
  details.dataset.panel = key;
  details.open = open;
  const summary = element("summary", label);
  summary.addEventListener("click", () => { details.dataset.userOpen = String(!details.open); });
  details.append(summary);
  return details;
}

function restorePanels(area, previous) {
  const saved = new Map([previous, ...previous.querySelectorAll("[data-panel][data-user-open]")]
    .map(panel => [panel.dataset.panel, panel.dataset.userOpen]));
  for (const panel of [area, ...area.querySelectorAll("[data-panel]")]) {
    const open = saved.get(panel.dataset.panel);
    if (open !== undefined) {
      panel.dataset.userOpen = open;
      panel.open = open === "true";
    }
  }
}

const workLabels = {reasoning: "思考", thinking: "思考", command: "命令", tool: "工具"};
const workStatuses = {running: "进行中", complete: "已完成", failed: "未成功", interrupted: "已中断"};

function thinkingWorkStep(step) {
  return step.kind === "reasoning" || step.kind === "thinking";
}

function visibleWorkStep(step) {
  return step.kind !== "note" && (!thinkingWorkStep(step) || Boolean(step.text?.trim()));
}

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
    summary.addEventListener("click", () => { if (narrowLayout.matches && !panel.open) view.followLatest = false; });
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
  if (view.provider === "codex") {
    const ids = new Set(view.historyAgents?.map(agent => agent.id));
    return agentsIn(view.historyAgents ? replies : [...view.messages, ...replies], catalog, ids);
  }
  if (view.snapshot || view.busy) return agentsIn(replies, catalog);
  const latest = view.messages.findLastIndex(entry => entry.work?.agents?.length || entry.work?.agent_activity?.length);
  if (latest < 0) return [];
  const last = view.messages[latest];
  return agentsIn(last.turn_id ? view.messages.filter(entry => entry.turn_id === last.turn_id) : [last], catalog);
}

function currentAgentReplies() {
  if (view.busy && view.snapshot?.id !== view.run) return [];
  return view.snapshot?.replies || [];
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
  if (!historyAgentCatalogs.has(view.messages)) historyAgentCatalogs.set(view.messages, indexAgents(view.messages));
  const catalog = new Map(historyAgentCatalogs.get(view.messages));
  mergeAgents(catalog, view.historyAgents ?? undefined);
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
  if (agentOverviewView !== view) {
    agentOverviewView = view;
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
  if (agentDialog.open && agentSelection?.target === view) {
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
  const state = {target: view, agent, index, trigger: fromOverview ? agentToggle : trigger, detail: null,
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
  if (target.provider !== "codex" || !target.sessionId || state.loading || state.unavailable) return;
  const path = [target.provider, target.sessionId, "agents", agent.id].map(encodeURIComponent).join("/");
  clearTimeout(state.timer);
  state.requested = state.loading = true;
  renderAgentDetail(state);
  try {
    const detail = await api(`/sessions/${path}`, undefined, {quiet: true});
    if (agentSelection !== state || view !== target || !agentDialog.open) return;
    if (Array.isArray(detail?.messages)) state.detail = detail;
    else state.unavailable = true;
  } catch (error) {
    if (error.status === 404 || error.status === 405 || error.status === 501) state.unavailable = true;
    state.failed = true;
  } finally {
    if (agentSelection === state && view === target && agentDialog.open) {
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
  const context = [folderName(target.snapshot?.cwd || target.data?.cwd || target.cwd), deviceName].filter(Boolean).join(" · ");
  setText($("agent-detail-context"), context || engines[target.provider].label);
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
  if (view === target) trigger.focus({preventScroll: true});
});

function workSteps(steps, html, key, running, previous) {
  const label = t((steps.every(thinkingWorkStep) && "思考") ||
    (steps.every(step => step.kind === "command") && (running ? "命令" : "运行了命令")) || "工作过程");
  const panel = previous || disclosure("turn-work", key + ":work", label, false);
  const list = previous ? panel.lastElementChild : element("ol", "", "turn-steps");
  const height = list.scrollHeight;
  const follow = !previous || height - list.scrollTop - list.clientHeight < 16;
  if (!previous) {
    panel.append(list);
    panel.firstElementChild.addEventListener("click", () => {
      if (narrowLayout.matches && !panel.open) view.followLatest = false;
    });
  }
  setText(panel.firstElementChild, label);
  renderList(list, steps.map((step, index) => [step.id, [step, html[index]], previous => {
    const item = previous || element("li", "", "work-step");
    const status = workStatuses[step.status];
    const parts = [element("span", t(workLabels[step.kind] || "进度"), "step-kind")];
    if (status) parts.push(element("span", t(status) + (step.exit_code ? " · " + step.exit_code : ""), "step-status " + step.status));
    if (step.text) {
      const body = thinkingWorkStep(step)
        ? renderedMarkup(step.text, html[index])
        : element(step.kind === "command" ? "code" : "div", step.text);
      body.classList.add("step-text");
      parts.push(body);
    }
    item.replaceChildren(...parts);
    return item;
  }]));
  if (running && !narrowLayout.matches && panel.open && follow) {
    if (list.isConnected) {
      if (list.scrollHeight !== height) list.scrollTop = list.scrollHeight;
    } else requestAnimationFrame(() => {
      if (list.isConnected && panel.open) list.scrollTop = list.scrollHeight;
    });
  }
  return panel;
}

function changeCounts(added, removed) {
  const counts = element("span", "", "change-counts");
  counts.append(element("span", "+" + added, "lines-added"), element("span", "−" + removed, "lines-removed"));
  return counts;
}

function fileDiff(file) {
  const diff = element("pre", "", "file-diff");
  const code = element("code");
  const lines = file.diff.match(/[^\n]*\n|[^\n]+$/g) || [];
  const hasHunks = lines.some(line => line.startsWith("@@ "));
  let wholeFileClass = "";
  if (!hasHunks) {
    if (file.added && !file.removed) wholeFileClass = "diff-added";
    if (file.removed && !file.added) wholeFileClass = "diff-removed";
  }

  const fileHeader = /^(?:--- |\+\+\+ |index |(?:old|new|deleted)(?: file)? mode |(?:rename|copy) (?:from|to) |(?:dis)?similarity index |Binary files |\*\*\* )/;
  let inHunk = false;
  for (const line of lines) {
    let kind = wholeFileClass;
    if (!kind) {
      if (line.startsWith("@@ ")) {
        inHunk = true;
        kind = "diff-meta";
      } else if (line.startsWith("diff --git ")) {
        inHunk = false;
        kind = "diff-meta";
      } else if (line.startsWith("\\ ") || (!inHunk && fileHeader.test(line))) {
        kind = "diff-meta";
      } else if (line.startsWith("+")) {
        kind = "diff-added";
      } else if (line.startsWith("-")) {
        kind = "diff-removed";
      }
    }
    code.append(element("span", line, kind ? "diff-line " + kind : "diff-line"));
  }
  if (file.truncated) {
    if (!file.diff.endsWith("\n")) code.append("\n");
    code.append(element("span", "… " + t("仅显示部分变更"), "diff-line diff-meta"));
  }
  diff.append(code);
  return diff;
}

function fileChanges(files, key, previous) {
  const panel = disclosure("turn-changes", key + ":files", t("已更改 {count} 个文件", {count: files.length}), true);
  panel.firstChild.append(changeCounts(files.reduce((sum, file) => sum + file.added, 0),
    files.reduce((sum, file) => sum + file.removed, 0)));
  const visibleCount = 3;
  let list = panel;
  for (const [index, file] of files.entries()) {
    if (index === visibleCount) {
      const remaining = files.length - visibleCount;
      list = disclosure("file-changes-more", key + ":more-files", "", false);
      list.firstChild.append(element("span", t("查看另外 {count} 个文件", {count: remaining}), "show-more-files"),
        element("span", t("收起另外 {count} 个文件", {count: remaining}), "hide-more-files"));
      panel.append(list);
    }
    const counts = changeCounts(file.added, file.removed);
    if (!file.diff) {
      const row = element("div", "", "file-change-row");
      row.append(element("span", file.path, "changed-path"), counts);
      list.append(row);
      continue;
    }
    const item = disclosure("file-change", key + ":diff:" + file.path, "", false);
    item.firstChild.append(element("span", file.path, "changed-path"), counts);
    item.addEventListener("toggle", () => {
      if (item.open && !item.lastElementChild.matches(".file-diff")) item.append(fileDiff(file));
    });
    list.append(item);
  }
  if (previous) restorePanels(panel, previous);
  return panel;
}

function previewImages(previews, gallery = element("div", "", "reply-previews")) {
  renderList(gallery, previews.map(preview => [preview.url, preview.name, () => {
    const link = element("a", "", "reply-preview");
    link.href = scopedAsset(preview.url);
    configurePreviewLink(link, preview.url, preview.name);
    loadImageThumbnail(link, preview.url, preview.name);
    return link;
  }]));
  return gallery;
}

function stopObservingThumbnail(image) {
  thumbnailObserver.unobserve(image);
  pendingThumbnails.delete(image);
}

function releaseThumbnails(root) {
  for (const image of root.querySelectorAll("img[data-chat-thumbnail]")) {
    stopObservingThumbnail(image);
    const url = thumbnailUrls.get(image);
    if (url) {
      thumbnailUrls.delete(image);
      URL.revokeObjectURL(url);
      image.removeAttribute("src");
    }
    delete image.dataset.chatThumbnail;
  }
}

function loadImageThumbnail(link, href, name, unavailable) {
  const path = chatImagePath(href);
  const title = link.getAttribute("title");
  const className = link.className;
  const render = () => {
    releaseThumbnails(link);
    link.className = className;
    if (title !== null) link.title = title;
    const image = element("img");
    image.alt = name;
    link.replaceChildren(image);
    const failed = error => {
      if (image.parentNode !== link) return;
      if (isWorkspaceImage(path) && error?.status === 403) {
        link.removeAttribute("title");
        link.className = "sent-image-unavailable remote-image-access-notice";
        const status = element("span", t(REMOTE_FILE_ACCESS_NOTICE));
        status.setAttribute("role", "status");
        link.replaceChildren(status, element("span", t("重试"), "remote-image-access-retry"));
      } else if (unavailable) {
        link.replaceWith(unavailable());
      }
    };
    if (!path) {
      image.loading = "lazy";
      image.addEventListener("error", failed, {once: true});
      image.src = scopedAsset(href);
      return;
    }
    image.dataset.chatThumbnail = "";
    const show = blob => {
      if (!blob || !image.hasAttribute("data-chat-thumbnail")) return;
      const url = URL.createObjectURL(blob);
      thumbnailUrls.set(image, url);
      image.addEventListener("error", () => {
        if (thumbnailUrls.get(image) !== url) return;
        releaseThumbnails(link);
        if (chatImages.get(path) === blob) removeChatImage(path);
        failed();
      }, {once: true});
      image.src = url;
    };
    const cached = cachedChatImage(path);
    if (cached) show(cached);
    else {
      pendingThumbnails.set(image, () => {
        const ready = cachedChatImage(path);
        if (ready) show(ready);
        else void requestChatImage(path, {quiet: true}).then(show, failed);
      });
      thumbnailObserver.observe(image);
    }
  };
  if (isWorkspaceImage(path)) {
    link.dataset.workspaceImage = "";
    workspaceImageThumbnails.set(link, render);
  }
  render();
}

function renderMessages() {
  const area = $("messages");
  const opening = view.historyOpening && !view.historyLoaded && !view.snapshot;
  $("history-loading").hidden = !opening || Boolean(view.historyRestore);
  const preview = !opening && !view.messages.length && !view.busy && !view.snapshot ? view.data?.preview : "";
  notice($("history-notice"), view.warning || (preview && "原会话预览") || "");
  if (view.renderedHistory === view.messages && view.renderedHistoryAgents === view.historyAgents &&
    view.renderedPreview === preview && view.renderedLanguage === language) return;
  view.renderedHistory = view.messages;
  view.renderedHistoryAgents = view.historyAgents;
  view.renderedPreview = preview;
  view.renderedLanguage = language;
  const session = `${view.provider}:${view.sessionId}`;
  const catalog = agentCatalog([]);
  const rows = view.messages.map((entry, index) => {
    const key = `${session}:${entry.role}:${index}`;
    const relatedAgents = agentsIn([entry], catalog);
    return [key, [entry, relatedAgents], row => message(entry.role, entry.text,
      {...entry, provider: entry.provider || view.provider, key, relatedAgents}, row)];
  });
  if (preview) rows.push([session + ":preview", preview, () => message("user", preview)]);
  renderList(area, rows);
}

function renderRun() {
  const snap = view.snapshot;
  const approvalDialog = $("approval-details");
  if (approvalDialog.open && approvalDialog.dataset.approval !== snap?.approval?.id) approvalDialog.close();
  const earlier = view.earlierRuns;
  const token = view.attentionReply?.token;
  const recovered = token && (snap?.id === token || earlier.some(run => run.id === token)) ? null : view.attentionReply;
  const failure = view.attentionError;
  const starting = view.busy && view.run && !snap;
  const finishedElapsed = !snap && !recovered && !view.run ? view.finishedTurnElapsed : null;
  const catalog = agentCatalog();
  renderAgentOverview(catalog);
  const followUps = snap?.follow_ups || [];
  const sent = followUps.filter(entry => entry.delivery === "sent");
  const outgoing = outgoingFor(view).filter(entry => entry.label);
  const undelivered = followUps.filter(entry => entry.delivery === "unsent" || entry.mode === "steer" && entry.delivery === "pending");
  const timing = snap?.status === "running" ? Number.isFinite(snap.turn_elapsed_ms) : snap?.turn_elapsed_ms;
  const key = snap ? JSON.stringify([snap.id, snap.session_id, snap.output, snap.activity, snap.status, timing, snap.approval?.id, snap.error,
    snap.active_permission_mode?.id, sent.map(entry => [entry.id, entry.output]), snap.replies, view.replyReveal?.end]) : "";
  const referencedAgents = snap?.replies ? agentsIn(snap.replies, catalog) : [];
  const deliveryKey = JSON.stringify([language, key, earlier.map(run => run.id), starting, recovered?.token, failure,
    finishedElapsed, referencedAgents, undelivered,
    outgoing.map(entry => [entry.id, entry.label, entry.error])]);
  if (deliveryKey === liveKey) return;
  liveKey = deliveryKey;
  const area = $("live");
  area.hidden = !snap && !earlier.length && !starting && !outgoing.length && !recovered && !failure && !Number.isFinite(finishedElapsed);
  const rows = [];
  for (const run of earlier) {
    rows.push(...liveReplyRows(run, (run.follow_ups || []).filter(entry => entry.delivery === "sent"), [],
      agentCatalog(run.replies || [])));
  }
  if (recovered?.snapshot) {
    const reply = recovered.snapshot;
    rows.push(...liveReplyRows(reply, (reply.follow_ups || []).filter(entry => entry.delivery === "sent"), [],
      agentCatalog(reply.replies || [])));
  } else if (recovered) {
    rows.push(["completed:" + recovered.token, recovered.token,
      () => element("div", t("回复已完成，原会话未保存"), "notice")]);
  }
  if (snap) rows.push(...liveReplyRows(snap, sent, outgoing, catalog));
  if (Number.isFinite(finishedElapsed)) rows.push(runActivityRow("finished:activity", "", finishedElapsed, false));
  for (const entry of undelivered) {
    if (outgoing.some(local => local.runId === snap.id && local.serverId === entry.id)) continue;
    const delivery = {label: entry.delivery === "pending" ? "正在引导" : entry.mode === "steer" ? "发送未确认" : "发送失败", error: entry.error};
    rows.push([runPromptKey(snap.id, entry), [entry, delivery], row => runPrompt(snap.id, entry, row, delivery)]);
  }
  for (const entry of outgoing) {
    if (snap?.id === entry.runId && !entry.followUp) continue;
    const options = outgoingPrompt(entry);
    rows.push(["outgoing:" + entry.id, [entry.prompt, options], row => message("user", entry.prompt, options, row)]);
  }
  if (starting) rows.push(runActivityRow(view.run + ":activity", "正在回复", null, true));
  if (failure && (snap?.id !== failure.run_id || !snap.session_id || !snap.error)) {
    rows.push(["failure:" + failure.run_id, failure, () => element("div", t(failure.message), "notice attention-error")]);
  }
  renderList(area, rows);
  refreshRunClock();
  scrollToLatest();
}

function runActivityRow(key, activity, elapsed, running) {
  const timing = Number.isFinite(elapsed) ? (running ? 0 : elapsed) : null;
  return [key, [activity, timing, running], row => {
    const status = row ?? element("div", "", "activity");
    if (!row) {
      const label = element("span", "", "activity-label");
      label.setAttribute("role", "status");
      status.append(label, element("span", "", "activity-elapsed"));
    }
    const [label, timer] = status.children;
    const translated = t(activity);
    label.hidden = !activity;
    label.title = translated;
    setText(label, translated);
    timer.hidden = timing === null;
    if (running && timing !== null) {
      timer.setAttribute("role", "timer");
      timer.setAttribute("aria-live", "off");
    } else {
      timer.removeAttribute("role");
      timer.removeAttribute("aria-live");
      setText(timer, timing === null ? "" : elapsedLabel(Math.floor(timing / 1000), false));
    }
    return status;
  }];
}

function refreshRunClock() {
  clearTimeout(runClockTimer);
  if (!Number.isFinite(view.turnClockStartedAt)) return;
  const timer = $("live").querySelector(".activity-elapsed[role=timer]");
  if (!timer) return;
  const elapsed = Math.max(0, performance.now() - view.turnClockStartedAt);
  setText(timer, elapsedLabel(Math.floor(elapsed / 1000), true));
  if (!document.hidden) runClockTimer = setTimeout(refreshRunClock, Math.ceil(1000 - elapsed % 1000));
}

function renderPendingQueue() {
  const snap = view.snapshot;
  const pending = snap?.follow_ups?.filter(entry => entry.mode === "queue" && entry.delivery === "pending") || [];
  const queueKey = pending.length ? JSON.stringify([language, snap.id, snap.status,
    view.sending, view.stopping, view.withdrawing, pending]) : "";
  if (queueKey === pendingKey) return;
  pendingKey = queueKey;
  renderPendingMessages(snap, pending);
  scrollToLatest();
}

function approvalPreview(approval) {
  const details = (approval.details || "").trim();
  const structured = details.startsWith("{") || details.startsWith("[");
  let input;
  if (structured) {
    try { input = JSON.parse(details); } catch {}
  }
  const raw = input?.rawInput;
  const firstText = (...values) => values.find(value => typeof value === "string" && value.trim())?.trim();
  const command = firstText(raw?.CommandLine, raw?.command, input?.CommandLine, input?.command);
  const isCommand = Boolean(command) || input?.kind === "execute" || input?.name === "run_command"
    || approval.title === "Bash" || approval.title === "Codex 请求执行命令";
  const plain = details.replace(/^命令\r?\n/, "").split(/\r?\n\r?\n/, 1)[0];
  const summary = command || firstText(raw?.toolSummary, raw?.description, input?.description, input?.file_path,
    input?.path, input?.pattern, input?.url, input?.plan) || (!structured && plain) || t("查看审批详情");
  const chars = Array.from(summary);
  return {isCommand, summary: chars.length > 240 ? chars.slice(0, 240).join("") + "…" : summary};
}

function showApprovalDetails(approval, mode) {
  const dialog = $("approval-details");
  const details = approval.details || "";
  setText($("approval-details-action"), approval.title && !details.includes(approval.title) ? t(approval.title) : "");
  setText($("approval-details-mode"), mode ? t("当前回复使用{mode}。", {mode: t(mode.label)}) : "");
  setText($("approval-details-content"), details);
  dialog.dataset.approval = approval.id;
  if (!dialog.open) dialog.showModal();
  $("approval-details-body").scrollTop = 0;
}

function liveReplyRows(snap, sent, outgoing, catalog) {
  const replies = snap.replies || [{after: null, text: snap.output}, ...sent.map(entry => ({after: entry.id, text: entry.output}))]
    .filter(entry => entry.text);
  const byPrompt = new Map(replies.map(reply => [reply.after, reply]));
  const notes = new Map();
  for (const reply of replies) {
    for (const step of reply.work?.steps || []) {
      if (step.kind !== "note" || !step.text) continue;
      const after = Object.hasOwn(step, "after") ? step.after : reply.after;
      if (!notes.has(after)) notes.set(after, []);
      notes.get(after).push(step);
    }
  }
  const lastPrompt = sent.at(-1)?.id ?? null;
  const rows = [];
  const failedStart = outgoing.find(entry => !entry.followUp && entry.runId === snap.id);
  for (const [id, entry] of [[null, snap], ...sent.map(entry => [entry.id, entry])]) {
    const key = `${snap.id}:${id || "first"}`;
    const local = !id && failedStart ? outgoingPrompt(failedStart) : null;
    rows.push([runPromptKey(snap.id, entry), [entry.prompt, entry.images, entry.image_start, entry.local_files, local], row =>
      local ? message("user", failedStart.prompt, local, row) : runPrompt(snap.id, entry, row)]);
    for (const step of notes.get(id) || []) {
      rows.push([`${key}:note:${step.id}`, step.text, () => markup(step.text)]);
    }
    const reply = byPrompt.get(id);
    const running = id === lastPrompt && snap.status === "running";
    const end = running && view.replyReveal?.after === id ? view.replyReveal.end : null;
    const text = end === null ? reply?.text : reply?.text.slice(0, end);
    const relatedAgents = reply ? agentsIn([reply], catalog) : [];
    if (reply && (text || reply.rendered?.previews?.length || reply.work?.changes?.length || relatedAgents.length ||
      reply.work?.steps?.some(visibleWorkStep))) {
      const replyKey = key + ":reply";
      rows.push([replyKey, [reply, running, end, relatedAgents], row => message("assistant", text,
        {...reply, key: replyKey, running, includeNotes: false, relatedAgents, streamingText: end !== null || reply.streamingText}, row)]);
    }
  }
  const running = snap.status === "running";
  const activity = running ? snap.activity || "正在回复" : snap.status === "stopped" ? "已停止" : "";
  if (activity || Number.isFinite(snap.turn_elapsed_ms)) {
    rows.push(runActivityRow(snap.id + ":activity", activity, snap.turn_elapsed_ms, running));
  }
  if (snap.error && !(snap.status === "failed" && !snap.session_id)) {
    rows.push([snap.id + ":error", snap.error, () => element("div", t(snap.error), "notice attention-error")]);
  }
  if (snap.approval) {
    const approval = snap.approval;
    const mode = snap.active_permission_mode;
    rows.push([snap.id + ":approval", [approval, mode], () => {
      const box = element("div", "", "approval");
      const preview = approvalPreview(approval);
      const title = element("strong", preview.isCommand ? t("运行命令")
        : t("确认操作 · {title}", {title: t(approval.title)}), "approval-title");
      const summary = button("", "approval-summary", () => showApprovalDetails(approval, mode));
      summary.setAttribute("aria-haspopup", "dialog");
      summary.setAttribute("aria-controls", "approval-details");
      summary.append(element("span", preview.summary, preview.isCommand ? "approval-command" : ""));
      const actions = element("div", "", "approval-actions");
      const choices = approval.options?.length
        ? approval.options.map(({id, label, kind}) => [label, kind === "allow_once", {option_id: id}])
        : [["允许一次", true, {allow: true}], ["拒绝", false, {allow: false}]];
      for (const [label, prominent, decision] of choices) {
        actions.append(button(t(label), prominent ? "primary" : "secondary", async () => {
          const buttons = [...actions.querySelectorAll("button")];
          for (const item of buttons) item.disabled = true;
          await decide(snap, decision);
          for (const item of buttons) item.disabled = false;
        }));
      }
      box.append(title, summary, actions);
      return box;
    }]);
  }
  return rows;
}

function renderPendingMessages(snap, pending) {
  const area = $("pending-messages");
  $("message-queue").hidden = !pending.length;
  const running = snap?.status === "running" && !view.stopping;
  const activeEngine = snap?.active_provider || snap?.provider || view.provider;
  const canSteer = Boolean(engines[activeEngine]?.steering);
  const rows = pending.map(entry => {
    const key = `${snap.id}:${entry.id}`;
    const entryEngine = entry.provider || activeEngine;
    const entryCanSteer = canSteer && entryEngine === activeEngine;
    return [key, [entry, running, entryCanSteer, view.sending, view.withdrawing], () => {
      const row = element("li", "", "queue-row");
      const content = element("div", "", "queue-content");
      const preview = element("div", entry.prompt.trim().replace(/\s+/g, " "), "queue-preview");
      preview.title = entry.prompt;
      const statusText = [engines[entryEngine]?.label, entry.model, t("队列中")].filter(Boolean).join(" · ");
      const status = element("div", statusText, "queue-status");
      content.append(preview, status);
      const attachments = runAttachments(snap.id, entry);
      if (attachments?.length) content.append(sentImages(attachments));
      row.append(content);
      if (running) {
        const actions = element("div", "", "queue-actions");
        const withdraw = button(t("撤回修改"), "queue-withdraw", () => withdrawQueued(snap.id, entry.id));
        withdraw.disabled = view.sending || Boolean(view.withdrawing);
        actions.append(withdraw);
        if (entryCanSteer) {
          const steer = button(t("引导会话"), "queue-steer", event => steerQueued(snap.id, entry.id, event.currentTarget));
          steer.disabled = view.withdrawing === entry.id;
          actions.append(steer);
        }
        row.append(actions);
      }
      return row;
    }];
  });
  renderList(area, rows);
}

async function withdrawQueued(runId, messageId) {
  const target = view;
  if (target.run !== runId || target.stopping || target.sending || target.withdrawing) return;
  target.withdrawing = messageId;
  renderControls();
  notice(composerNotice, "");
  try {
    const result = await api(`/runs/${encodeURIComponent(runId)}/messages/${encodeURIComponent(messageId)}/withdraw`, {});
    const files = result.images.map(image => {
      const binary = atob(image.data);
      const bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
      const file = new File([bytes], image.name, {type: "image/png"});
      return {file, preview: URL.createObjectURL(file), normalized: true};
    });
    const draft = {
      prompt: result.prompt, files, withdrawn: true,
      provider: result.provider || null, options: result.options || null,
    };
    const submitted = outgoingFor(target).find(entry => entry.runId === runId && entry.serverId === messageId);
    if (submitted) forgetOutgoing(submitted);
    if (view !== target) {
      if (paired) {
        recoveredWithdrawals.set(messageId, {runId, provider: target.provider, sessionId: target.sessionId, draft});
        if (restoreWithdrawals()) {
          renderDraftFiles();
          renderControls();
        }
      } else {
        releaseFiles(files);
      }
      return;
    }
    showDraft(draft);
    if (target.snapshot?.id === runId && target.snapshot.follow_ups) {
      target.snapshot.follow_ups = target.snapshot.follow_ups.filter(entry => entry.id !== messageId);
    }
    $("prompt").focus();
  } catch (problem) {
    if (view === target) notice(composerNotice, problem.message);
  } finally {
    target.withdrawing = null;
    if (view === target) {
      renderDraftFiles();
      renderControls();
    }
  }
}

async function steerQueued(runId, messageId, action) {
  if (view.run !== runId || view.stopping) return;
  action.disabled = true;
  notice(composerNotice, "");
  try {
    await api("/runs/" + encodeURIComponent(runId) + "/messages/" + encodeURIComponent(messageId) + "/steer", {});
  } catch (problem) {
    action.disabled = false;
    if (view.run === runId) notice(composerNotice, problem.message);
  }
}

function sentImages(attachments) {
  const files = element("div", "", "sent-images");
  for (const {name, url} of attachments) {
    const unavailable = () => element("span", t("{name} · 暂不可预览", {name}), "sent-image-unavailable");
    if (!url) {
      files.append(unavailable());
      continue;
    }
    const link = element("a");
    link.href = scopedAsset(url);
    link.title = name;
    configurePreviewLink(link, url, name);
    loadImageThumbnail(link, url, name, unavailable);
    files.append(link);
  }
  return files;
}

function sentFiles(files) {
  const list = element("div", "", "sent-files");
  for (const {name, directory} of files) {
    const chip = element("span", "", "sent-file");
    chip.title = name;
    chip.append(element("span", "", directory ? "folder-mark" : "document-mark"),
      element("span", name, "sent-file-name"));
    list.append(chip);
  }
  return list;
}

function runAttachments(id, entry) {
  const path = "/api/runs/" + encodeURIComponent(id) + "/images/";
  return entry.images?.map((name, index) => ({name, url: path + ((entry.image_start || 0) + index)}));
}

function runPromptKey(id, entry) {
  return entry.client_message_id ? "outgoing:" + entry.client_message_id : `${id}:${entry.id}:prompt`;
}

function runPrompt(id, entry, row, delivery) {
  if (!delivery && entry.id === id && !entry.session_id && entry.status === "failed") {
    delivery = {label: "发送失败", error: entry.error};
  }
  return message("user", entry.prompt, {attachments: runAttachments(id, entry), local_files: entry.local_files, delivery}, row);
}

function outgoingFor(target) {
  return [...outgoingMessages.values()].filter(entry => entry.provider === target.provider &&
    (entry.draftId === target.draftId || entry.sessionId && entry.sessionId === target.sessionId || entry.runId && entry.runId === target.run));
}

function forgetOutgoing(entry, release = true) {
  if (!outgoingMessages.delete(entry.id)) return;
  if (release) releaseFiles(entry.draft.files);
}

function outgoingPrompt(entry) {
  const actionable = entry.label && entry.label !== "发送中";
  return {
    attachments: entry.draft.files.map(({file, preview}) => ({name: file.name, url: preview})),
    delivery: {
      label: entry.label, error: entry.error,
      retryId: actionable ? entry.id : null,
      editId: actionable ? entry.id : null,
    },
  };
}

function editOutgoing(id) {
  if (view.sending || view.withdrawing) return;
  const entry = outgoingFor(view).find(entry => entry.id === id && entry.label && entry.label !== "发送中");
  if (!entry) return;
  forgetOutgoing(entry, false);
  showDraft(entry.draft);
  renderDraftFiles();
  renderRun();
  renderControls();
  $("prompt").focus();
}

async function retryOutgoing(id) {
  const target = view;
  if (target.sending || target.withdrawing || target.stopping) return;
  const entry = outgoingFor(target).find(item => item.id === id && item.label && item.label !== "发送中");
  if (!entry) return;
  const activeRun = target.run;
  const targetProvider = entry.targetProvider || activeTargetProvider(target);
  const activeRunProvider = activeRunProviderOf(target);
  const mode = activeRun && targetProvider === activeRunProvider && engines[targetProvider]?.steering && !entry.draft.withdrawn
    ? sendMode : "queue";
  const catalog = models.get(targetProvider);
  const options = {...(entry.options || {})};
  if (targetProvider !== "codex") options.collaboration_mode = null;
  const directory = (target.data?.cwd || target.cwd).trim();
  const projectId = !target.sessionId && targetProvider === "codex" && target.location.startsWith("project:")
    ? target.location.slice(8) : null;
  const targetSessionId = targetProvider === target.provider
    ? target.sessionId : (target.data?.bindings?.[targetProvider] ?? null);
  entry.runId = activeRun;
  entry.followUp = Boolean(activeRun);
  entry.mode = mode;
  entry.label = "发送中";
  entry.error = null;
  entry.requestPending = true;
  entry.accepted = false;
  entry.serverId = null;
  entry.previousIds = new Set(target.snapshot?.follow_ups?.map(message => message.id));
  target.sending = true;
  if (!activeRun) {
    ++target.runEpoch;
    target.busy = true;
  }
  renderRun();
  renderControls();
  notice(composerNotice, "");
  let requested = false;
  try {
    if (options.permission_mode === undefined) {
      const defaultPermission = targetProvider === "codex" ? catalog?.default_permission_mode : null;
      options.permission_mode = selectedPermission(target, catalog) ?? defaultPermission ?? null;
    }
    const images = await Promise.all(entry.draft.files.map(upload));
    if (!paired || !outgoingMessages.has(entry.id)) return;
    requested = true;
    const run = activeRun
      ? await api("/runs/" + activeRun + "/messages", {
        mode, provider: targetProvider, prompt: entry.prompt, images,
        client_message_id: entry.id, options: mode === "queue" ? options : undefined,
      })
      : await api("/runs", {
        provider: targetProvider,
        conversation_provider: target.sessionId ? target.provider : undefined,
        conversation_session_id: target.sessionId || undefined,
        session_id: targetSessionId,
        client_message_id: entry.id,
        ...options,
        cwd: directory, project_id: projectId, prompt: entry.prompt, images,
        ...(entry.turnConfiguration || {}),
      });
    entry.accepted = true;
    if (activeRun) view.checkedDeliveries?.delete(activeRun);
    if (activeRun && view.snapshot?.id === activeRun) reconcileOutgoing(view, view.snapshot);
    if (!activeRun && !run?.id) throw new Error();
    if (!activeRun && paired && outgoingMessages.has(entry.id)) {
      if (!running.some(task => task.id === run.id)) running.push(run);
      renderSidebar();
      followSubmittedRun(entry, run, options.model);
    }
  } catch (problem) {
    if (outgoingMessages.has(entry.id) && !entry.serverId && (!entry.runId || activeRun)) {
      const uncertain = requested && (!problem.status || problem.status === 502 || problem.status === 504);
      entry.label = uncertain ? "发送未确认" : "发送失败";
      entry.error = problem.message;
      if (!activeRun && !target.run) target.busy = false;
    }
  } finally {
    entry.requestPending = false;
    target.sending = false;
    if (view === target || outgoingFor(view).includes(entry)) {
      renderRun();
      renderControls();
    }
  }
}

function messageId() {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = [...bytes].map(byte => byte.toString(16).padStart(2, "0")).join("");
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join("-");
}

function legacyFollowUp(entry, entries, claimed) {
  if (!entry.accepted || entry.serverId) return null;
  const names = entry.draft.files.map(({file}) => [...file.name.split(/[\\/]/).at(-1).replace(/[\u0000-\u001f\u007f-\u009f]/g, "")]
    .slice(0, 160).join("").trim() || "image");
  const prompt = entry.prompt || "请查看所附图片。";
  const matching = entries.filter(record => !record.client_message_id && !claimed.has(record.id) &&
    !entry.previousIds.has(record.id) && record.mode === entry.mode && record.prompt === prompt &&
    JSON.stringify(record.images || []) === JSON.stringify(names));
  return matching.length === 1 ? matching[0] : null;
}

function reconcileOutgoing(target, snap) {
  const local = outgoingFor(target);
  const entries = snap.follow_ups || [];
  const claimed = new Set(local.filter(entry => entry.runId === snap.id && entry.serverId).map(entry => entry.serverId));
  for (const entry of local) {
    if (!entry.followUp) {
      if (snap.client_message_id !== entry.id && entry.runId !== snap.id) continue;
      entry.runId = snap.id;
      bindInitialSessionSpeed(entry, snap.session_id);
      entry.sessionId ||= snap.session_id;
      if (snap.session_id || snap.status === "complete") forgetOutgoing(entry);
      else if (snap.status === "running") entry.label = "";
      else {
        entry.label = snap.status === "failed" ? "发送失败" : "发送未确认";
        entry.error = snap.error;
        entry.settled = true;
      }
      continue;
    }
    if (entry.runId !== snap.id) continue;
    const recorded = entries.find(record => record.client_message_id === entry.id || record.id === entry.serverId) ||
      legacyFollowUp(entry, entries, claimed);
    if (!recorded) {
      if (entry.serverId) forgetOutgoing(entry);
      else if (entry.accepted && snap.status !== "running") entry.label = "发送未确认";
      continue;
    }
    claimed.add(recorded.id);
    entry.serverId = recorded.id;
    entry.sessionId ||= snap.session_id;
    if (recorded.delivery === "sent") forgetOutgoing(entry);
    else if (recorded.delivery === "unsent") {
      entry.label = recorded.mode === "steer" ? "发送未确认" : "发送失败";
      entry.error = recorded.error;
      entry.settled = true;
    } else {
      entry.label = "";
      entry.error = null;
    }
  }
}

function showDraft(draft) {
  const editor = $("prompt");
  if (editor.value.trim() || view.files.length) {
    view.otherDrafts.push({
      prompt: editor.value, files: view.files, withdrawn: view.editingWithdrawn,
      provider: activeTargetProvider(view),
      options: {model: view.model, reasoning_effort: view.effort, fast_mode: selectedFast(view, view.model), collaboration_mode: view.collaborationMode},
      turnSettings: new Map([...view.turnSettings || []].map(([key, value]) => [key, {...value}])),
    });
  }
  editor.value = draft.prompt;
  view.files = draft.files;
  view.editingWithdrawn = draft.withdrawn;
  view.turnSettings = draft.turnSettings || new Map();
  if (draft.provider && engines[draft.provider]) {
    view.targetProvider = draft.provider;
    if (isNewView(view)) {
      provider = draft.provider;
      view.provider = draft.provider;
    }
    loadModels(draft.provider);
  }
  if (draft.options) {
    view.model = draft.options.model ?? null;
    view.effort = draft.options.reasoning_effort ?? null;
    view.fast = typeof draft.options.fast_mode === "boolean" ? draft.options.fast_mode : null;
    view.fastModel = view.fast === null ? null : view.model;
    view.collaborationMode = draft.options.collaboration_mode ?? null;
    view.needsModelReselect = null;
  }
  renderDraftSettings();
}

function restoreWithdrawals() {
  if (view.sending || view.withdrawing) return false;
  let restored = false;
  for (const [id, {runId, provider, sessionId, draft}] of recoveredWithdrawals) {
    if (view.run === runId || (sessionId && view.provider === provider && view.sessionId === sessionId)) {
      recoveredWithdrawals.delete(id);
      showDraft(draft);
      restored = true;
    }
  }
  return restored;
}

function releaseFiles(files) {
  for (const entry of files) URL.revokeObjectURL(entry.preview);
}

function clearFiles(target) {
  releaseFiles(target.files);
  target.files = [];
  for (const draft of target.otherDrafts) releaseFiles(draft.files);
  target.otherDrafts = [];
}

function addImages(files) {
  if (view.sending) return;
  notice(composerNotice, "");
  for (const file of files) {
    if (!/\.(png|jpe?g|gif|webp)$/i.test(file.name) && !/^image\/(png|jpeg|gif|webp)$/.test(file.type)) {
      notice(composerNotice, "请选择 PNG、JPEG、GIF 或 WebP 图片。");
      continue;
    }
    if (view.files.length >= 4) {
      notice(composerNotice, "最多可以附加四张图片。");
      break;
    }
    if (view.files.reduce((size, entry) => size + entry.file.size, 0) + file.size > 12 * 1024 * 1024) {
      notice(composerNotice, "图片总大小不能超过 12 MiB。");
      continue;
    }
    view.files.push({file, preview: URL.createObjectURL(file)});
  }
  renderDraftFiles();
  renderControls();
}

function renderDraftFiles() {
  const area = $("draft-files");
  const files = view.sending ? [] : view.files;
  area.hidden = !files.length;
  renderList(area, files.map(entry => [entry.preview, null, () => {
    const node = element("div", "", "draft-file");
    const img = new Image();
    img.src = entry.preview;
    img.alt = "";
    const remove = button("×","icon",() => {
      if (view.sending) return;
      view.files = view.files.filter(item => item !== entry);
      URL.revokeObjectURL(entry.preview);
      renderDraftFiles();
      renderControls();
    });
    remove.setAttribute("aria-label", t("移除 {name}", {name: entry.file.name}));
    node.append(img, element("span",entry.file.name),remove);
    return node;
  }]));
}

function upload(entry) {
  return new Promise((resolve,reject) => {
    const reader = new FileReader();
    reader.addEventListener("load", () => {
      const data = String(reader.result).split(",")[1];
      resolve(entry.normalized
        ? {name: "image.png", display_name: entry.file.name, data}
        : {name: entry.file.name, data});
    }, {once: true});
    reader.addEventListener("error", () => reject(new Error(t("无法读取图片 {name}", {name: entry.file.name}))), {once: true});
    reader.readAsDataURL(entry.file);
  });
}
function renderControls() {
  helperUI.renderCollaboration();
  renderQuestion();
  renderPendingQueue();
  const sending = view.sending || outgoingFor(view).some(entry => entry.requestPending);
  const hasProject = view.sessionId || ($("project-select").value && view.cwd.trim());
  const active = view.busy && Boolean(view.run);
  const draft = $("prompt").value;
  const hasDraft = Boolean(draft.trim() || view.files.length);
  const canSend = hasDraft && (active || hasProject) && !view.permissionLoad && !view.permissionSaving && !sessionPending.has(sessionKey(view));
  const showStop = active && !hasDraft && !sending;
  const action = $("compose-action");
  action.type = showStop ? "button" : "submit";
  action.title = t(showStop ? "停止" : "Enter 发送 · Shift+Enter 换行");
  action.classList.toggle("compose-stop", showStop);
  action.disabled = sending || view.stopping || Boolean(view.withdrawing) || !(showStop || canSend);
  $("compose-action-icon").className = showStop ? "stop-mark" : "send-mark";
  setText($("compose-action-label"), t(showStop
    ? (view.stopping ? "停止中" : "停止")
    : (sending ? "发送中" : "发送")));

  $("compose-editor").dataset.text = draft;
  $("draft-status").hidden = !view.editingWithdrawn && !view.otherDrafts.length;
  $("withdrawn-draft-label").hidden = !view.editingWithdrawn;
  $("switch-draft").hidden = !view.otherDrafts.length;
  $("switch-draft").disabled = view.sending || Boolean(view.withdrawing);
  $("add-images").disabled = view.sending || view.files.length >= 4;
  $("project-select").disabled = view.busy;
  $("project-root").disabled = view.busy;
  $("directory").disabled = view.busy;
  for (const option of $("new-engines").children) option.disabled = view.busy;
  renderModels();
}

function paint() {
  restoreWithdrawals();
  renderFilters();
  renderEngineChoices();
  renderHeader();
  renderSidebar();
  renderMessages();
  renderDraftFiles();
  renderRun();
  renderControls();
  scrollToLatest();
}

async function send() {
  const target = view;
  const action = $("compose-action");
  if (promptComposing || action.disabled || action.type !== "submit") return;
  const targetProvider = activeTargetProvider(target);
  if (target.needsModelReselect && !target.model) {
    notice(composerNotice, "请先在模型设置面板中重新选择可用模型。");
    const panel = $("model-panel");
    if (panel.hidden) {
      panel.hidden = false;
      $("models").setAttribute("aria-expanded", "true");
      renderModels();
    }
    return;
  }
  const editor = $("prompt");
  const prompt = editor.value.trim();
  const activeRun = target.run;
  const activeRunProvider = activeRunProviderOf(target);
  const mode = activeRun && targetProvider === activeRunProvider && engines[targetProvider].steering && !target.editingWithdrawn
    ? sendMode : "queue";
  const catalog = models.get(targetProvider);
  const defaultPermission = targetProvider === "codex" ? catalog?.default_permission_mode : null;
  const model = selectedModel(target, catalog);
  const options = {
    model, reasoning_effort: target.effort, fast_mode: selectedFast(target, model, catalog),
    collaboration_mode: targetProvider === "codex" ? target.collaborationMode : null,
  };
  const directory = (target.data?.cwd || target.cwd).trim();
  const projectId = !target.sessionId && targetProvider === "codex" && target.location.startsWith("project:")
    ? target.location.slice(8) : null;
  const targetSessionId = targetProvider === target.provider
    ? target.sessionId : (target.data?.bindings?.[targetProvider] ?? null);
  const configuration = draftConfiguration(target);
  const paths = value => value.split("\n").map(s => s.trim()).filter(Boolean);
  const turnConfiguration = {
    additional_directories: paths(configuration.directories), context_files: paths(configuration.files),
    agent: targetProvider !== "codex" ? configuration.agent.trim() || null : null,
    worktree: !target.sessionId && !activeRun && targetProvider === "claude" ? configuration.worktree.trim() || null : null,
  };
  const entry = {
    id: messageId(), draftId: target.draftId, provider: target.provider, targetProvider, options, turnConfiguration,
    sessionId: target.sessionId, runId: activeRun,
    followUp: Boolean(activeRun), mode, prompt, label: "发送中", error: null, requestPending: true,
    historyLength: target.historyLoaded ? target.messages.length : null,
    previousIds: new Set(target.snapshot?.follow_ups?.map(message => message.id)),
    draft: {
      prompt: editor.value, files: target.files, withdrawn: target.editingWithdrawn,
      provider: targetProvider, options: {...options},
      turnSettings: new Map([...target.turnSettings].map(([key, value]) => [key, {...value}])),
    },
  };
  outgoingMessages.set(entry.id, entry);
  target.sending = true;
  if (!activeRun) {
    ++target.runEpoch;
    target.busy = true;
  }
  editor.value = "";
  target.files = [];
  target.editingWithdrawn = false;
  target.followLatest = true;
  renderRun();
  renderDraftFiles();
  renderControls();
  notice(composerNotice, "");
  let requested = false;
  try {
    if (target.permissionMode === undefined) await restorePermissionMode(target, true);
    options.permission_mode = selectedPermission(target, catalog) ?? defaultPermission ?? null;
    const images = await Promise.all(entry.draft.files.map(upload));
    if (!paired || !outgoingMessages.has(entry.id)) return;
    requested = true;
    const run = activeRun
      ? await api("/runs/" + activeRun + "/messages", {
        mode, provider: targetProvider, prompt, images,
        client_message_id: entry.id, options: mode === "queue" ? options : undefined,
      })
      : await api("/runs", {
        provider: targetProvider,
        conversation_provider: target.sessionId ? target.provider : undefined,
        conversation_session_id: target.sessionId || undefined,
        session_id: targetSessionId,
        client_message_id: entry.id, ...options,
        cwd: directory, project_id: projectId, prompt, images,
        ...turnConfiguration, collaboration: helperUI.collaborationRequest(target),
      });
    entry.accepted = true;
    if (activeRun) view.checkedDeliveries?.delete(activeRun);
    if (activeRun && view.snapshot?.id === activeRun) reconcileOutgoing(view, view.snapshot);
    if (!activeRun && !run?.id) throw new Error();
    if (!activeRun && paired && outgoingMessages.has(entry.id)) helperUI.authorizationSent(target, run.id);
    if (!activeRun && !entry.sessionId) {
      localStorage.setItem(folderKey, directory);
      if (projectId) localStorage.setItem(projectKey, projectId);
      else localStorage.removeItem(projectKey);
    }
    if (!activeRun && paired && outgoingMessages.has(entry.id)) {
      if (!running.some(task => task.id === run.id)) running.push(run);
      renderSidebar();
      followSubmittedRun(entry, run, options.model);
    }
    if (view === target && !editor.value.trim() && target.otherDrafts.length) showDraft(target.otherDrafts.shift());
  } catch (problem) {
    if (outgoingMessages.has(entry.id) && !entry.serverId && (!entry.runId || activeRun)) {
      const uncertain = requested && (!problem.status || problem.status === 502 || problem.status === 504);
      entry.label = uncertain ? "发送未确认" : "发送失败";
      entry.error = problem.message;
      if (!activeRun && !target.run) target.busy = false;
    }
  } finally {
    entry.requestPending = false;
    target.sending = false;
    if (view === target || outgoingFor(view).includes(entry)) {
      restoreWithdrawals();
      renderDraftFiles();
      renderRun();
      renderControls();
    }
  }
}

function followSubmittedRun(entry, run, fallbackModel = null) {
  entry.runId = run.id;
  bindInitialSessionSpeed(entry, run.session_id);
  entry.sessionId ||= run.session_id;
  if (!outgoingFor(view).includes(entry)) return;
  const target = view;
  if (target.run || hasDifferentStartup(target, run) || !followActiveRun(target, run, fallbackModel)) return;
  renderHeader();
  renderRun();
  renderControls();
}

function retainEarlierRun(target, snap) {
  if (snap.status !== "running" && !target.earlierRuns.some(run => run.id === snap.id)) {
    target.earlierRuns.push(snap);
  }
}

function rememberFinishedRun(id) {
  finishedRuns.add(id);
  if (finishedRuns.size > 64) finishedRuns.delete(finishedRuns.values().next().value);
}

function followActiveRun(target, run, fallbackModel = null) {
  if (target.run === run.id || finishedRuns.has(run.id)) return false;
  if (target.run) rememberFinishedRun(target.run);
  if (target.snapshot && target.snapshot.id !== run.id) {
    retainEarlierRun(target, target.snapshot);
    target.snapshot = null;
  }
  ++target.runEpoch;
  target.run = run.id;
  target.runModel = run.model ?? fallbackModel;
  target.runProvider = run.active_provider ?? null;
  target.title = run.title;
  target.busy = true;
  target.stopping = false;
  target.restoringRun = false;
  target.turnClockStartedAt = target.finishedTurnElapsed = null;
  watchRun(target);
  return true;
}

function hasDifferentStartup(target, run) {
  return outgoingFor(target).some(entry => !entry.followUp && entry.requestPending &&
    entry.id !== run.client_message_id && entry.runId !== run.id);
}

async function recoverFinishedDelivery(target, run, submissions, latest) {
  if (target.run || target.deliveryRecovery || target.checkedDeliveries?.has(run.id) || hasDifferentStartup(target, run)) return;
  target.deliveryRecovery = run.id;
  const epoch = target.runEpoch;
  const current = () => view === target && target.runEpoch === epoch && !target.run && !hasDifferentStartup(target, run);
  try {
    const snap = await api("/runs/" + encodeURIComponent(run.id));
    if (!current() || snap?.id !== run.id || snap.status === "running") return;
    if (target.sessionId) await openHistory(target, true);
    if (!current()) return;
    const historyStart = Math.min(...submissions.map(entry => entry.historyLength ?? 0));
    const sent = (snap.follow_ups || []).filter(entry => entry.delivery === "sent");
    target.checkedDeliveries ||= new Set();
    target.checkedDeliveries.add(run.id);
    if (!latest || target.lastFinished === run.id || appearsInHistory({...snap, follow_ups: sent}, target.messages.slice(historyStart))) {
      if (latest) {
        target.lastFinished = run.id;
        target.busy = false;
      }
      reconcileOutgoing(target, snap);
      renderRun();
      renderControls();
    } else {
      applyRunSnapshot(target, snap);
    }
  } catch (problem) {
    if (current() && problem.status === 404) {
      for (const entry of submissions) {
        if (entry.label === "发送中" || !entry.label) entry.label = "发送未确认";
      }
      target.checkedDeliveries ||= new Set();
      target.checkedDeliveries.add(run.id);
      renderRun();
    }
  } finally {
    target.deliveryRecovery = null;
  }
}

function stopWatchingRun() {
  runWatcher?.close();
  runWatcher = null;
}

function watchRun(target) {
  const runId = target.run;
  if (!paired || view !== target || !runId || (runWatcher?.target === target && runWatcher.runId === runId)) return;
  stopWatchingRun();
  const path = "/runs/" + encodeURIComponent(runId);
  let timer, primeTimer, source, redraw, retryStreamAt;
  let received = false;
  let failures = 0;
  const watcher = {target, runId, close() {
    clearTimeout(timer);
    clearTimeout(primeTimer);
    cancelAnimationFrame(redraw);
    source?.close();
    target.replyReveal = null;
  }};
  runWatcher = watcher;
  const current = () => paired && runWatcher === watcher && view === target && target.run === runId;

  function drawReply(now) {
    redraw = null;
    if (!current()) return;
    const reveal = target.replyReveal;
    if (reveal) {
      const text = target.snapshot.replies.find(reply => reply.after === reveal.after).text;
      const frames = Math.max(1, Math.ceil((reveal.deadline - now) / 16));
      const step = Math.ceil((text.length - reveal.end) / frames);
      let end = reveal.end + step;
      // Keep an emoji's UTF-16 surrogate pair together.
      const next = text.charCodeAt(end);
      if (next >= 0xdc00 && next <= 0xdfff) end++;
      if (end < text.length) reveal.end = end;
      else target.replyReveal = null;
    }
    renderRun();
    if (target.replyReveal) redraw = requestAnimationFrame(drawReply);
  }

  function paceReply(reply, previousEnd) {
    const previous = target.replyReveal?.after === reply.after ? target.replyReveal : null;
    const end = previous?.end ?? previousEnd;
    const pending = reply.text.length - end;
    const duration = Math.min(480, Math.max(64, pending * 4));
    target.replyReveal = !reducedMotion.matches && pending > (previous ? 0 : 8)
      ? previous ?? {after: reply.after, end, deadline: performance.now() + duration}
      : null;
  }

  function receiveSnapshot(snap, animate) {
    if (snap?.id !== runId) return;
    const reply = snap.replies?.at(-1);
    if (animate && reply && snap.status === "running" && target.snapshot?.id === snap.id) {
      const before = target.snapshot.replies?.find(entry => entry.after === reply.after)?.text ?? "";
      if (reply.text.startsWith(before)) paceReply(reply, before.length);
      else target.replyReveal = null;
    } else {
      target.replyReveal = null;
    }
    applyRunSnapshot(target, snap);
    if (target.replyReveal && !redraw) redraw = requestAnimationFrame(drawReply);
  }

  async function pollSnapshot() {
    if (!current()) return;
    try {
      const snap = await api(path);
      if (current()) receiveSnapshot(snap, true);
    } catch (problem) {
      if (current() && problem.status === 404 && target.restoringRun) {
        stopWatchingRun();
        target.snapshot = target.run = target.runModel = null;
        target.runProvider = null;
        target.busy = target.restoringRun = false;
        target.turnClockStartedAt = null;
        renderHistory();
        if (target.sessionId) void openHistory(target, true);
      } else if (current()) notice(composerNotice, problem.message);
    }
    if (current()) {
      timer = setTimeout(retryStreamAt && Date.now() >= retryStreamAt ? connect : pollSnapshot, 450);
    }
  }

  function connect() {
    if (!current()) return;
    if (typeof EventSource !== "function") {
      void pollSnapshot();
      return;
    }
    const connection = new EventSource(devicePrefix + "/api" + path + "/events");
    source = connection;
    let ready = false;
    function disconnected() {
      if (!current() || source !== connection) return;
      clearTimeout(timer);
      connection.close();
      source = null;
      if (received && failures < 2) {
        failures++;
        timer = setTimeout(connect, failures * 400);
      } else {
        if (received) retryStreamAt = Date.now() + 10000;
        void pollSnapshot();
      }
    }
    timer = setTimeout(disconnected, 3500);
    connection.onerror = disconnected;
    connection.addEventListener("snapshot", event => {
      if (!current() || source !== connection) return;
      const snap = JSON.parse(event.data);
      if (snap.id !== runId) return;
      clearTimeout(timer);
      const animate = ready;
      ready = received = true;
      failures = 0;
      setConnection(true);
      receiveSnapshot(snap, animate);
    });
    connection.addEventListener("delta", event => {
      if (!ready || !current() || source !== connection) return;
      const delta = JSON.parse(event.data);
      const reply = applyRunDelta(target.snapshot, delta);
      if (reply) paceReply(reply, reply.text.length - delta.text.length);
      if (!redraw) redraw = requestAnimationFrame(drawReply);
    });
  }
  connect();
  // Read once during a slow stream handshake so a remote send becomes visible promptly.
  if (typeof EventSource === "function" && target.snapshot?.id !== runId) {
    primeTimer = setTimeout(async () => {
      if (!current() || received) return;
      try {
        const snap = await api(path, undefined, {quiet: true});
        if (current() && !received) receiveSnapshot(snap, false);
      } catch {}
    }, 250);
  }
}

function applyRunDelta(snap, delta) {
  snap.activity = delta.activity;
  if (!delta.text) return;
  let reply = snap.replies.find(entry => entry.after === delta.after);
  if (!reply) {
    reply = {after: delta.after, text: ""};
    snap.replies.push(reply);
  }
  reply.text += delta.text;
  reply.streamingText = true;
  return reply;
}

function applyRunSnapshot(target, snap) {
  target.restoringRun = false;
  if (target.snapshot && target.snapshot.id !== snap.id) retainEarlierRun(target, target.snapshot);
  target.snapshot = snap;
  target.contextOverride = null;
  target.title = snap.title;
  target.runModel = snap.model ?? target.runModel;
  target.runProvider = snap.active_provider ?? target.runProvider;
  const acquiredSession = !target.sessionId && snap.session_id;
  if (acquiredSession) {
    target.sessionId = snap.session_id;
    if (target.fastModel) saveSessionSpeed(target);
  }
  target.busy = snap.status === "running";
  target.turnClockStartedAt = target.busy && Number.isFinite(snap.turn_elapsed_ms) ? performance.now() - snap.turn_elapsed_ms : null;
  target.finishedTurnElapsed = null;
  reconcileOutgoing(target, snap);
  if (acquiredSession && !target.fastModel) restoreSessionSpeed(target);
  if (!target.busy) {
    ++target.runEpoch;
    rememberFinishedRun(snap.id);
    stopWatchingRun();
    if (target.data) target.data = {...target.data, title: snap.title};
    target.run = null;
    target.stopping = false;
    target.lastFinished = snap.id;
    target.readableReply = snap.id;
  }
  renderHeader();
  renderRun();
  renderControls();
  scheduleAttentionRead();
  if (!target.busy) {
    running = running.filter(run => run.id !== snap.id);
    renderSidebar();
    if (target.sessionId) openHistory(target, true);
    if (!historyLoading) refreshHistories(false);
  }
}

async function syncRunning() {
  if (!paired || syncing) return;
  // Helper snapshots share the ordinary host polling / reconnect clock.
  void helperUI.refresh();
  syncing = true;
  const attentionAtRequest = attentionVersion;
  const requests = attentionReads;
  const observed = view;
  const runEpoch = view.runEpoch;
  try {
    const activity = await api("/activity");
    if (!paired || requests !== attentionReads) return;
    updateRemoteFileAccess(activity.remote_file_access);
    // Preserve the order of existing rows so their spinners stay attached.
    const order = new Map(running.map(({id}, index) => [id, index]));
    const activeIds = new Set(activity.running.map(run => run.id));
    for (const task of activity.finished) if (!activeIds.has(task.id)) rememberFinishedRun(task.id);
    const list = activity.running.filter(run => !finishedRuns.has(run.id))
      .sort((a, b) => (order.get(a.id) ?? order.size) - (order.get(b.id) ?? order.size));
    let changed = JSON.stringify(list) !== JSON.stringify(running);
    running = list;
    if (attentionAtRequest === attentionVersion) {
      const next = new Map((activity.attention ?? []).map(item => [attentionKey(item.provider, item.session_id, item.run_id), item]));
      changed ||= next.size !== attention.size || [...next].some(([key, item]) => JSON.stringify(item) !== JSON.stringify(attention.get(key)));
      attention = next;
    }
    if (changed) renderSidebar();
    const latest = activity.finished[0]?.id;
    for (const task of list) {
      const entry = outgoingMessages.get(task.client_message_id) || outgoingFor(view).find(entry => !entry.followUp && entry.runId === task.id);
      if (entry && !entry.followUp) followSubmittedRun(entry, task);
    }
    const sameSession = run => run.provider === view.provider && run.session_id === view.sessionId;
    const finished = activity.finished.find(sameSession);
    if (view === observed && view.runEpoch === runEpoch && view.sessionId && !list.some(run => run.id === view.run)) {
      const task = list.find(sameSession);
      if (task && !hasDifferentStartup(view, task) && followActiveRun(view, task)) renderHistory();
    }
    for (const task of activity.finished) {
      const start = outgoingMessages.get(task.client_message_id);
      if (start && !start.followUp) {
        start.runId = task.id;
        bindInitialSessionSpeed(start, task.session_id);
        start.sessionId ||= task.session_id;
      }
      const submissions = outgoingFor(view).filter(entry => entry.runId === task.id && !entry.settled &&
        (!entry.followUp || entry.accepted || entry.serverId || entry.requestPending || entry.label === "发送未确认"));
      if (submissions.length) void recoverFinishedDelivery(view, task, submissions, !view.sessionId || task.id === finished?.id);
    }
    const titleRevision = activity.title_revision ?? 0;
    if (!historyLoading && ((latest && lastCompleted !== latest) || lastTitleRevision !== titleRevision)) {
      lastCompleted = latest;
      lastTitleRevision = titleRevision;
      refreshHistories(false);
    }
    if (!view.run && !view.busy && view.sessionId && !view.deliveryRecovery) {
      if (finished && view.lastFinished !== finished.id && view === observed && view.runEpoch === runEpoch) {
        view.lastFinished = finished.id;
        openHistory(view,true);
      } else if ((view.provider === "codex" || view.snapshot || view.earlierRuns.length) && view.historyRevision &&
        document.visibilityState === "visible") {
        openHistory(view);
      }
    }
    scheduleAttentionRead();
  } catch {} finally {
    syncing = false;
  }
}

async function decide(snap, decision) {
  try {
    await api("/runs/" + snap.id + "/approval", {approval_id: snap.approval.id, ...decision});
    updateReadAttention(attentionKey(snap.provider, snap.session_id, snap.id), current => {
      if (current.pending_approval?.run_id === snap.id && current.pending_approval.approval_id === snap.approval.id) {
        delete current.pending_approval;
      }
    });
    if (view.run === snap.id && view.snapshot?.approval?.id === snap.approval.id) {
      view.snapshot = {...view.snapshot, approval: null};
      renderRun();
    }
    void syncRunning();
  } catch (problem) {
    notice(composerNotice, problem.message);
  }
}

function questionField(question, index) {
  const field = element("fieldset", "", "question-group");
  const legend = element("legend");
  if (question.header && question.header !== question.text) {
    legend.append(element("span", question.header, "question-header"));
  }
  legend.append(element("span", question.text));
  field.append(legend);

  function choice(title, description) {
    const label = element("label", "", "question-choice");
    const input = element("input");
    input.type = question.multiple ? "checkbox" : "radio";
    input.name = "question-" + index;
    const copy = element("span");
    copy.append(element("strong", title));
    if (description) copy.append(element("small", description));
    label.append(input, copy);
    field.append(label);
    return input;
  }

  const choices = question.options.map(option => [choice(option.label, option.description), option.label]);
  let customChoice, custom;
  if (question.allow_custom) {
    if (choices.length) customChoice = choice(t("自定义答案"));
    custom = element("input", "", "question-custom");
    custom.type = question.secret ? "password" : "text";
    custom.autocomplete = "off";
    custom.hidden = Boolean(customChoice);
    field.append(custom);
  }
  const customTitle = customChoice?.parentElement.querySelector("strong");
  function translate() {
    if (!custom) return;
    if (customTitle) setText(customTitle, t("自定义答案"));
    custom.placeholder = t("输入答案");
    custom.setAttribute("aria-label", t("{question} 自定义答案", {question: question.header || question.text}));
  }
  translate();
  field.addEventListener("change", () => {
    if (customChoice) custom.hidden = !customChoice.checked;
    updateQuestionSubmit();
  });
  custom?.addEventListener("input", updateQuestionSubmit);
  return {field, translate, answer() {
    const values = choices.filter(([input]) => input.checked).map(([, label]) => label);
    if (custom && !custom.hidden) {
      if (!custom.value.trim()) return [];
      values.push(custom.value.trim());
    }
    return [...new Set(values)];
  }};
}

function updateQuestionSubmit() {
  $("question-submit").disabled = !questionForm || questionForm.sending || questionForm.submitted ||
    questionForm.fields.some(({answer}) => !answer().length);
}

function openQuestion() {
  if (!questionForm || questionForm.submitted || questionDialog.open || !chatPageVisible()) return;
  closePicker();
  closeComposerSettings();
  questionDialog.showModal();
}

function renderQuestion() {
  const snap = view.snapshot;
  const request = paired && snap?.status === "running" && !view.stopping ? snap.question : null;
  if (!request) {
    if (questionForm) {
      questionDialog.close();
      $("question-fields").replaceChildren();
      questionForm = null;
    }
    $("question-reopen").hidden = true;
    return;
  }
  if (questionForm?.id !== request.id) {
    questionForm = {
      run: snap.id, id: request.id, questions: request.questions,
      fields: request.questions.map(questionField), sending: false, submitted: false,
      deferred: !chatPageVisible(),
    };
    $("question-fields").replaceChildren(...questionForm.fields.map(({field}) => field));
    $("question-fields").scrollTop = 0;
    notice($("question-error"), "");
    updateQuestionSubmit();
    openQuestion();
  }
  $("question-reopen").hidden = questionForm.submitted;
}

async function answerQuestion(event) {
  event.preventDefault();
  const form = questionForm;
  if (!form || $("question-submit").disabled) return;
  form.sending = true;
  updateQuestionSubmit();
  notice($("question-error"), "");
  try {
    const answers = Object.fromEntries(form.questions.map((question, index) => [question.id, form.fields[index].answer()]));
    await api("/runs/" + form.run + "/answer", {question_id: form.id, answers});
    form.submitted = true;
    if (questionForm === form) {
      questionDialog.close();
      $("question-reopen").hidden = true;
    }
  } catch (problem) {
    if (questionForm === form) notice($("question-error"), problem.message);
  } finally {
    form.sending = false;
    updateQuestionSubmit();
  }
}

$("question-form").addEventListener("submit", answerQuestion);
$("question-reopen").addEventListener("click", openQuestion);
$("question-later").addEventListener("click", () => questionDialog.close());

$("pair-form").addEventListener("submit", event => {
  event.preventDefault();
  pair($("pair-code").value.trim());
});
$("gate-devices").addEventListener("click", showDevices);
for (const id of providers) {
  const choice = button(engines[id].label, "provider-choice", () => {
    if (id === quotaProvider) return;
    quotaProvider = id;
    loadQuota();
  });
  choice.value = id;
  $("quota-engines").append(choice);
}
$("open-quota").addEventListener("click", event => {
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  event.preventDefault();
  history.pushState({quotaEntry: true}, "", "#usage");
  syncQuotaPage();
});
for (const choice of $("usage-tabs").children) {
  choice.addEventListener("click", () => {
    const hash = choice.dataset.usageSection === "tokens" ? "#usage" : "#quota";
    history.replaceState(history.state, "", hash);
    syncQuotaPage();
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
function syncWorkspaceLocation() {
  if (location.hash === "#settings") {
    syncSettingsPage();
    syncQuotaPage();
  } else {
    syncQuotaPage();
    syncSettingsPage();
  }
}
window.addEventListener("popstate", syncWorkspaceLocation);
window.addEventListener("hashchange", () => {
  const code = takePairingCode();
  if (code && !paired) initialize(code);
  syncWorkspaceLocation();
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
function bindSettingsDropdown(trigger, choose) {
  const list = $(trigger.getAttribute("aria-controls"));
  const caption = $(trigger.id + "-value");
  const options = [...list.children];
  let selectedIndex = 0;
  let activeIndex = 0;

  function highlight(index) {
    options[activeIndex].classList.remove("is-active");
    activeIndex = index;
    const option = options[index];
    option.classList.add("is-active");
    trigger.setAttribute("aria-activedescendant", option.id);
    option.scrollIntoView({block: "nearest"});
  }

  function position() {
    list.classList.remove("is-up");
    const viewport = settingsPage.hidden ? settingsDialog : settingsScroll;
    const visibleRect = viewport.getBoundingClientRect();
    const triggerRect = trigger.getBoundingClientRect();
    const spaceBelow = visibleRect.bottom - triggerRect.bottom;
    const spaceAbove = triggerRect.top - visibleRect.top;
    if (spaceBelow < list.offsetHeight + 12 && spaceAbove > spaceBelow) {
      list.classList.add("is-up");
    }
  }

  function open() {
    dismissSettingsMenu?.();
    dismissSettingsMenu = close;
    trigger.focus({preventScroll: true});
    list.hidden = false;
    position();
    trigger.setAttribute("aria-expanded", "true");
    highlight(selectedIndex);
  }

  function close() {
    if (list.hidden) return;
    dismissSettingsMenu = null;
    list.hidden = true;
    list.classList.remove("is-up");
    trigger.setAttribute("aria-expanded", "false");
    trigger.removeAttribute("aria-activedescendant");
    options[activeIndex].classList.remove("is-active");
  }

  function commit(option) {
    close();
    if (option !== options[selectedIndex]) choose(option.dataset.value);
    trigger.focus({preventScroll: true});
  }

  trigger.addEventListener("click", () => list.hidden ? open() : close());
  trigger.addEventListener("keydown", event => {
    if (event.key === "Tab") {
      close();
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (list.hidden) open();
      else {
        const step = event.key === "ArrowDown" ? 1 : -1;
        highlight(Math.min(options.length - 1, Math.max(0, activeIndex + step)));
      }
    } else if (!list.hidden && event.key === "Escape" && !settingsPage.hidden) {
      event.preventDefault();
      close();
    } else if (!list.hidden && (event.key === "Home" || event.key === "End")) {
      event.preventDefault();
      highlight(event.key === "Home" ? 0 : options.length - 1);
    } else if (!list.hidden && (event.key === "Enter" || event.key === " ")) {
      event.preventDefault();
      commit(options[activeIndex]);
    }
  });
  list.addEventListener("click", event => {
    const option = event.target.closest('[role="option"]');
    if (option) commit(option);
  });
  for (const surface of [settingsDialog, settingsPage]) {
    surface.addEventListener("click", event => {
      if (!trigger.parentElement.contains(event.target) && ![...(trigger.labels ?? [])].some(label => label.contains(event.target))) close();
    });
  }
  settingsDialog.addEventListener("cancel", event => {
    if (list.hidden) return;
    event.preventDefault();
    close();
    trigger.focus({preventScroll: true});
  });
  settingsDialog.addEventListener("close", () => {
    if (!settingsDialog.open) close();
  });

  return value => {
    selectedIndex = options.findIndex(option => option.dataset.value === value);
    const selected = options[selectedIndex];
    for (const option of options) option.setAttribute("aria-selected", String(option === selected));
    setText(caption, selected.textContent);
    if (selected.lang) caption.lang = selected.lang;
  };
}

const renderLanguageChoice = bindSettingsDropdown(languageTrigger, value => {
  applyLanguage(value);
  localStorage.setItem(languageKey, language);
});
for (const btn of document.querySelectorAll(".gate-lang-btn")) {
  btn.addEventListener("click", () => {
    const value = btn.dataset.lang;
    if (!value) return;
    applyLanguage(value);
    localStorage.setItem(languageKey, language);
  });
}
const renderSendModeChoice = bindSettingsDropdown($("send-mode"), value => {
  sendMode = value;
  renderSendModeChoice(sendMode);
  localStorage.setItem(sendModeKey, sendMode);
});
const renderAppearanceChoice = bindSettingsDropdown($("appearance"), value => {
  window.naroAppearance.set(value);
});
window.addEventListener("naro-appearance-change", () => {
  renderAppearanceChoice(window.naroAppearance.preference);
});
function resetSettings() {
  renderAccountSettings();
  $("settings-link-accounts").open = false;
  $("settings-delete-confirm").hidden = true;
  notice($("account-settings-notice"), "");
}

function syncSettingsPage() {
  const open = location.hash === "#settings";
  if (open === !settingsPage.hidden) return;
  dismissSettingsMenu?.();
  if (open) {
    saveChatPage();
    closePicker();
    closeComposerSettings();
    if (settingsDialog.open) settingsDialog.close();
    else resetSettings();
    settingsScroll.append(settingsContent);
  } else {
    if (privacyDialog.open) privacyDialog.close();
    settingsDialog.append(settingsContent);
  }
  settingsPage.hidden = !open;
  syncHomeVisibility();
  syncRunningSpinners();
  if (open) {
    settingsScroll.scrollTop = 0;
    $("settings-page-heading").focus({preventScroll: true});
  } else {
    if (chatPageVisible()) {
      const entry = narrowLayout.matches && $("scrim").hidden ? "open-drawer" : "open-settings";
      $(entry).focus({preventScroll: true});
    } else if (!paired) {
      $("gate-settings").focus({preventScroll: true});
    }
    restoreChatPage();
  }
}

function openSettingsPage() {
  history.pushState({settingsEntry: true}, "", "#settings");
  syncSettingsPage();
}

function closeSettings() {
  if (settingsPage.hidden) {
    settingsDialog.close();
  } else if (history.state?.settingsEntry) {
    history.back();
  } else {
    history.replaceState(null, "", location.pathname + location.search);
    syncSettingsPage();
  }
}

const settingsEntries = [$("open-settings"), $("gate-settings")];
function syncSettingsLayout() {
  for (const entry of settingsEntries) {
    entry.setAttribute("aria-controls", settingsLayout.matches ? settingsPage.id : settingsDialog.id);
    if (settingsLayout.matches) entry.removeAttribute("aria-haspopup");
    else entry.setAttribute("aria-haspopup", "dialog");
  }
  if (settingsLayout.matches && settingsDialog.open) openSettingsPage();
}

for (const entry of settingsEntries) {
  entry.addEventListener("click", () => {
    if (settingsLayout.matches) {
      openSettingsPage();
    } else {
      resetSettings();
      settingsDialog.showModal();
    }
  });
}
settingsLayout.addEventListener("change", syncSettingsLayout);
$("settings-close").addEventListener("click", closeSettings);
$("back-settings").addEventListener("click", closeSettings);
settingsPage.addEventListener("keydown", event => {
  if (event.key !== "Escape" || event.defaultPrevented || privacyDialog.open) return;
  event.preventDefault();
  closeSettings();
});
$("gate-privacy").addEventListener("click", openPrivacyDialog);
$("settings-privacy").addEventListener("click", openPrivacyDialog);
$("privacy-close").addEventListener("click", () => privacyDialog.close());
$("gate-scan-remote").addEventListener("click", startScanner);
$("pair-verify-cancel").addEventListener("click", cancelRemotePairing);
$("invite-submit").addEventListener("click", () => {
  void startRemoteInvitePairing(parseV2Invite($("invite-input").value));
});
$("settings-logout").addEventListener("click", async event => {
  const btn = event.currentTarget;
  btn.disabled = true;
  notice($("account-settings-notice"), "");
  try {
    const resp = await fetch("/api/auth/logout", {method: "POST", cache: "no-store", headers: {"Content-Type": "application/json"}, body: "{}"});
    if (!resp.ok && resp.status !== 401) throw new Error();
    cloudAccount = null;
    pendingAccountLink = null;
    closeSettings();
    setPaired(false);
    updateGateMode();
  } catch {
    notice($("account-settings-notice"), "退出登录失败，请重试。");
  } finally {
    btn.disabled = false;
  }
});
$("settings-delete-start").addEventListener("click", () => {
  $("settings-delete-confirm").hidden = false;
});
$("settings-delete-cancel").addEventListener("click", () => {
  $("settings-delete-confirm").hidden = true;
});
$("settings-delete-submit").addEventListener("click", async () => {
  const btn = $("settings-delete-submit");
  btn.disabled = true;
  notice($("account-settings-notice"), "");
  try {
    const resp = await fetch("/api/account/delete", {
      method: "POST", cache: "no-store",
      headers: {"Content-Type": "application/json"},
      body: JSON.stringify({confirm: true}),
    });
    const data = await resp.json().catch(() => ({}));
    if (!resp.ok) throw new Error(data.error || "删除账号失败");
    cloudAccount = null;
    localStorage.removeItem(clientIdsKey);
    closeSettings();
    setPaired(false);
    updateGateMode();
    notice(pairNotice, "已删除 Naro 账号及云端数据。本机项目与 CLI 历史不受影响。");
  } catch (problem) {
    notice($("account-settings-notice"), problem.message);
  } finally {
    btn.disabled = false;
  }
});
$("switch-device").addEventListener("click", showDevices);
$("device-close").addEventListener("click", () => deviceDialog.close());
for (const entry of [$("gate-scan"), $("device-scan")]) entry.addEventListener("click", startScanner);
$("scan-close").addEventListener("click", closeScanner);
scanDialog.addEventListener("cancel", event => {
  event.preventDefault();
  closeScanner();
});
scanDialog.addEventListener("close", () => { if (!scanDialog.open) stopScanner(); });
window.addEventListener("pagehide", closeScanner);
$("device-form").addEventListener("submit", event => {
  event.preventDefault();
  const url = connectionAddress($("device-address").value);
  if (url && !url.hash) {
    location.assign(url.href);
    return;
  }
  notice($("device-notice"), "请粘贴目标电脑上的设备地址。");
});
$("composer").addEventListener("submit", event => {
  event.preventDefault();
  send();
});
$("compose-action").addEventListener("click", event => {
  if (event.currentTarget.type === "button") stop();
});
$("add-images").addEventListener("click", () => $("image-files").click());
$("switch-draft").addEventListener("click", () => {
  const draft = view.otherDrafts.shift();
  if (!draft) return;
  showDraft(draft);
  renderDraftFiles();
  renderControls();
  $("prompt").focus();
});
$("image-files").addEventListener("change", () => {
  addImages($("image-files").files);
  $("image-files").value = "";
});
const promptEditor = $("prompt");
promptEditor.addEventListener("paste", event => {
  const clipboard = event.clipboardData;
  if (!clipboard) return;
  const isImage = file => file && (file.type.startsWith("image/") || /\.(png|jpe?g|gif|webp)$/i.test(file.name));
  let files = Array.from(clipboard.files || []).filter(isImage);
  if (!files.length) {
    files = Array.from(clipboard.items || [], item => item.kind === "file" ? item.getAsFile() : null).filter(isImage);
  }
  if (!files.length) return;
  event.preventDefault();
  if (view.sending) {
    notice(composerNotice, "消息正在发送，请稍后再粘贴图片。");
    return;
  }
  addImages(files);
});
promptEditor.addEventListener("input", renderControls);
promptEditor.addEventListener("compositionstart", () => { promptComposing = true; });
promptEditor.addEventListener("compositionend", () => { promptComposing = false; });
promptEditor.addEventListener("blur", () => { promptComposing = false; });
promptEditor.addEventListener("keydown", event => {
  // Safari can report the Enter that confirms an IME candidate with keyCode 229.
  if (event.key !== "Enter" || promptComposing || event.isComposing || event.keyCode === 229 ||
      event.shiftKey || event.ctrlKey || event.metaKey || event.altKey) return;
  event.preventDefault();
  if (!event.repeat) send();
});
for (const trigger of [$("project-select"), $("project-root")]) {
  trigger.addEventListener("click", () => openPicker(trigger));
  trigger.addEventListener("keydown", event => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    openPicker(trigger);
  });
}
$("picker-search").addEventListener("input", renderPickerOptions);
$("picker-close").addEventListener("click", () => closePicker(true));
picker.addEventListener("cancel", event => {
  event.preventDefault();
  closePicker(true);
});
picker.addEventListener("click", event => {
  if (event.target === picker) closePicker(true);
});
picker.addEventListener("keydown", event => {
  if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
  const list = $("picker-options");
  const fromSearch = event.target === $("picker-search") && event.key === "ArrowDown";
  if (!list.contains(event.target) && !fromSearch) return;
  const rows = [...list.children];
  if (!rows.length) return;
  const index = rows.indexOf(event.target);
  const previous = list.querySelector('[tabindex="0"]');
  let next = 0;
  if (event.key === "End") next = rows.length - 1;
  if (event.key === "ArrowDown") next = Math.min(index + 1, rows.length - 1);
  if (event.key === "ArrowUp") next = Math.max(index - 1, 0);
  event.preventDefault();
  if (previous) previous.tabIndex = -1;
  rows[next].tabIndex = 0;
  rows[next].focus();
});
window.addEventListener("resize", positionPicker);
$("directory").addEventListener("input", () => {
  view.cwd = $("directory").value;
  renderControls();
  if (typeof syncGitCwd === "function") syncGitCwd();
});
for (const [trigger, panel] of composerSettings) {
  trigger.addEventListener("click", () => {
    const opening = panel.hidden;
    closeComposerSettings(!opening);
    if (!opening) return;
    panel.hidden = false;
    trigger.setAttribute("aria-expanded", "true");
    if (trigger.id === "models") loadModels(activeTargetProvider(view));
    else renderModels();
    const choice = panel.querySelector('[aria-pressed="true"]') ?? panel.querySelector("button");
    choice?.focus({preventScroll: true});
  });
}
document.addEventListener("pointerdown", event => {
  if (!composerSettings.some(([trigger, panel]) => trigger.contains(event.target) || panel.contains(event.target))) {
    closeComposerSettings();
  }
});
$("model-speed").addEventListener("click", event => {
  const toggle = event.currentTarget;
  if (toggle.hidden) return;
  view.model = selectedModel(view);
  view.fast = toggle.getAttribute("aria-pressed") !== "true";
  view.fastModel = view.model;
  view.needsModelReselect = null;
  saveSessionSpeed(view);
  rememberModelPreference();
  renderModels();
});
$("refresh-models").addEventListener("click", () => loadModels(activeTargetProvider(view), true));
$("session-search").addEventListener("input", renderSidebar);
$("new-chat").addEventListener("click", startNewFromCurrent);
$("quick-new").addEventListener("click", startNewFromCurrent);
$("refresh").addEventListener("click", () => refreshHistories(true));
enableConversationSwipe();
$("open-drawer").addEventListener("click", () => drawer(true));
$("close-drawer").addEventListener("click", () => { drawer(false); $("open-drawer").focus(); });
$("scrim").addEventListener("click", () => { drawer(false); $("open-drawer").focus(); });
document.addEventListener("keydown", event => {
  if (event.key !== "Escape" || agentDialog.open || deviceDialog.open || scanDialog.open || settingsDialog.open || !chatPageVisible()) return;
  if (closeAgentOverview(true)) {
    event.preventDefault();
  } else if (typeof gitState !== "undefined" && gitState.open) {
    closeGitDrawer();
    $("git-toggle").focus();
    event.preventDefault();
  } else if (closeComposerSettings(true)) {
    event.preventDefault();
  } else if (!$("scrim").hidden) {
    drawer(false);
    $("open-drawer").focus();
  }
});
$("disconnect").addEventListener("click", async () => {
  try { await api("/logout", {}); }
  catch (problem) { notice($("device-notice"), problem.message); return; }
  rememberDevice(null);
  rememberQuotaReset(null);
  deviceName = "";
  deviceDialog.close();
  setPaired(false);
});
window.addEventListener("storage", event => {
  if (event.key === devicesKey && paired && !savedDevices().has(deviceScope)) setPaired(false);
});
async function stop() {
  const target = view;
  if (!target.run || target.stopping) return;
  target.stopping = true;
  renderControls();
  try {
    await api("/runs/" + target.run + "/stop", {});
  } catch (problem) {
    if (view !== target) return;
    target.stopping = false;
    notice(composerNotice, problem.message);
    renderControls();
  }
}
setInterval(syncRunning, 2000);
conversation.addEventListener("scroll", () => {
  if (isNewView(view) || !chatPageVisible()) return;
  view.followLatest = conversation.scrollHeight - conversation.clientHeight - conversation.scrollTop < 16;
  if (view.followLatest) scheduleAttentionRead();
}, {passive: true});
if ("ResizeObserver" in window) {
  const followResize = new ResizeObserver(scrollToLatest);
  followResize.observe(conversation);
  followResize.observe(conversation.firstElementChild);
}
document.addEventListener("visibilitychange", () => {
  syncRunningSpinners();
  refreshRunClock();
  if (document.visibilityState === "visible") {
    loadModels(view.provider);
    syncRunning();
    scheduleAttentionRead();
  } else if (scanDialog.open) closeScanner();
});
window.addEventListener("focus", scheduleAttentionRead);
reducedMotion.addEventListener("change", syncRunningSpinners);
window.addEventListener("online", () => {
  loadModels(view.provider);
  syncRunning();
});
narrowLayout.addEventListener("change", () => drawer(false));
setupRailResize();

// On iOS the keyboard shrinks the visual viewport while the layout viewport can stay the same.
const viewport = window.visualViewport;
if (viewport) {
  const fitKeyboard = () => {
    const style = document.documentElement.style;
    if (narrowLayout.matches && viewport.scale < 1.05 && window.innerHeight - viewport.height > 90) {
      style.setProperty("--viewport-height", Math.round(viewport.height) + "px");
      style.setProperty("--bottom-space", ".45rem");
    } else {
      style.removeProperty("--viewport-height");
      style.removeProperty("--bottom-space");
    }
  };
  viewport.addEventListener("resize", fitKeyboard);
  narrowLayout.addEventListener("change", fitKeyboard);
  fitKeyboard();
}

async function initializeLanguage() {
  try {
    const response = await fetch("/i18n.json");
    if (response.ok) {
      translations = await response.json();
      const selected = localStorage.getItem(languageKey);
      if (translationIndex.has(selected)) applyLanguage(selected);
      languageTrigger.disabled = false;
    }
  } catch {}
}

function takePairingCode() {
  const params = new URLSearchParams(location.hash.slice(1));
  const invite = params.get("invite");
  if (invite !== null) {
    history.replaceState(null, "", location.pathname + location.search);
    return {type: "invite", value: parseV2Invite(location.origin + location.pathname + "#invite=" + invite)};
  }
  const code = params.get("pair");
  if (code === null) return null;
  history.replaceState(null, "", location.pathname + location.search);
  return /^\d{8}$/.test(code) ? {type: "local", value: code} : null;
}

function takeAuthError() {
  const params = new URLSearchParams(location.search);
  const err = params.get("auth_error");
  if (!err) return "";
  params.delete("auth_error");
  const qs = params.toString();
  history.replaceState(null, "", location.pathname + (qs ? "?" + qs : "") + location.hash);
  return err;
}

async function loadAuthProviders() {
  supportsAccountLinking = false;
  try {
    const resp = await fetch("/api/auth/providers", {cache: "no-store"});
    if (!resp.ok) {
      configuredProviders = null;
      return null;
    }
    const data = await resp.json();
    supportsAccountLinking = data.account_linking === true;
    configuredProviders = new Set(
      (data.providers || []).filter(p => p.configured).map(p => p.id)
    );
    return configuredProviders;
  } catch {
    configuredProviders = null;
    return null;
  }
}

async function fetchCloudAccount() {
  try {
    const resp = await fetch("/api/account", {cache: "no-store"});
    return resp.ok ? await resp.json() : null;
  } catch {
    return null;
  }
}

async function loadCloudAccount() {
  cloudAccount = await fetchCloudAccount();
  if (cloudAccount) renderAccountDevices(cloudAccount.devices || []);
  return cloudAccount;
}

async function initialize(token = takePairingCode()) {
  const authError = takeAuthError();
  if (location.hash === "#settings" && accountLinkChannel) {
    const back = new URL(location.href);
    const manual = back.searchParams.get("account_link");
    if (manual) {
      back.searchParams.delete("account_link");
      history.replaceState(history.state, "", back.pathname + back.search + back.hash);
      accountLinkChannel.postMessage({id: manual, error: authError});
    }
    try {
      const id = sessionStorage.getItem(accountLinkKey);
      if (id) {
        sessionStorage.removeItem(accountLinkKey);
        accountLinkChannel.postMessage({id, error: authError});
        window.close();
      }
    } catch {}
  }
  if (authError) notice(location.hash === "#settings" ? $("account-settings-notice") : pairNotice, authError);

  if (token?.type === "local" && isLoopbackOrigin() && !devicePrefix) {
    if (await pair(token.value)) return;
  }

  try {
    const accessResp = await fetch(devicePrefix + "/api/access", {cache: "no-store"});
    const access = await accessResp.json().catch(() => ({}));
    remoteRelayMode = access.remote === true || access.protocol_version === 2 || !!devicePrefix || accessResp.status === 401;

    if (remoteRelayMode) {
      await Promise.all([loadCloudAccount(), loadAuthProviders()]);
      updateGateMode();
      if (!cloudAccount) {
        if (token?.type === "invite" && token.value) {
          // Preserve invite across OAuth redirect via return_to hash
          const ret = encodeURIComponent(`${token.value.scope}#invite=v2.${token.value.invite_id}.${token.value.invite_secret}`);
          for (const id of Object.keys(accountProviderNames)) {
            const link = $("login-" + id);
            if (link) link.href = `/api/auth/login/${id}?return_to=${ret}`;
          }
        }
        return;
      }
      if (accessResp.status === 404) {
        notice(pairNotice, access.error || "找不到这台电脑，请从设备列表中选择。");
        return;
      }
      if (access.paired) {
        setConnection(access.online !== false);
        setPaired(true, access.name);
        return;
      }
      if (access.reauth_required) {
        notice(pairNotice, "旧版配对凭证已失效，请在目标电脑点击「添加设备」重新确认配对。");
      }
      if (token?.type === "invite" && token.value) {
        await startRemoteInvitePairing(token.value);
        return;
      }
      if (devicePrefix && access.online !== false && await tryRenewAuthorizedClient()) {
        return;
      }
      if (devicePrefix && access.online !== false && location.hash === "#connect") {
        history.replaceState(null, "", location.pathname + location.search);
        await startRemoteInvitePairing({scope: deviceScope, invite_id: "", invite_secret: ""});
        return;
      }
      if (devicePrefix && access.online === false) {
        notice(pairNotice, "目标电脑未连接，请在目标电脑上打开 Naro。");
      }
      return;
    }

    // Local loopback mode (no cloud login needed)
    updateGateMode();
    if (paired) return;
    if (access.paired) {
      setPaired(true, access.name);
    } else {
      if (access.paired === false) forgetModelCatalogs();
      if (access.paired === false && access.online !== false) forgetHistory();
      if (!devicePrefix && access.online === false) {
        for (const id of ["pair-label", "pair-code", "pair-submit"]) $(id).hidden = true;
        renderPairInstructions();
      } else if (access.online === false) {
        notice(pairNotice, "目标电脑未连接，请在目标电脑上打开 Naro。");
      }
    }
  } catch (problem) {
    if (!token) notice(pairNotice, problem.message);
  }
}

if ("serviceWorker" in navigator) navigator.serviceWorker.register("/sw.js").catch(() => {});

// Git workspace drawer
const gitState = {
  open: false,
  cwd: "",
  tab: "changes",
  status: null,
  loading: false,
  pending: false,
  generatingMessage: false,
  serial: 0,
  diffSerial: 0,
  generateSerial: 0,
  error: "",
  notice: "",
  commitMessage: "",
  amend: false,
  newBranch: "",
  selectedDiff: null,
  diff: null,
  diffLoading: false,
  diffError: "",
  confirmDiscard: null,
};

function currentGitCwd() {
  return (view.data?.cwd || view.cwd || "").trim();
}

function updateGitTrigger() {
  const trigger = $("git-toggle");
  const cwd = currentGitCwd();
  trigger.hidden = !cwd;
  trigger.setAttribute("aria-expanded", String(gitState.open));
  let label = "Git";
  if (gitState.status?.is_repo && gitState.cwd === cwd) {
    const st = gitState.status;
    const branch = st.branch || st.head_short || "Git";
    const total = (st.staged?.length || 0) + (st.unstaged?.length || 0) + (st.untracked?.length || 0) + (st.conflicted?.length || 0);
    const shortBranch = branch.length > 16 ? branch.slice(0, 15) + "…" : branch;
    label = total > 0 ? `${shortBranch} · ${total}` : shortBranch;
  }
  setText($("git-toggle-label"), label);
}

function syncGitCwd() {
  const cwd = currentGitCwd();
  if (gitState.cwd !== cwd) {
    gitState.cwd = cwd;
    gitState.status = null;
    gitState.error = "";
    gitState.notice = "";
    gitState.selectedDiff = null;
    gitState.diff = null;
    gitState.diffError = "";
    gitState.diffLoading = false;
    gitState.confirmDiscard = null;
    gitState.generatingMessage = false;
    gitState.serial += 1;
    gitState.diffSerial += 1;
    gitState.generateSerial += 1;
    if (gitState.open) {
      if (cwd) refreshGitStatus();
      else renderGit();
    }
  }
  updateGitTrigger();
}

function openGitDrawer() {
  const cwd = currentGitCwd();
  if (!cwd) return;
  gitState.open = true;
  gitState.cwd = cwd;
  $("git-drawer").hidden = false;
  $("git-backdrop").hidden = false;
  updateGitTrigger();
  refreshGitStatus();
}

function closeGitDrawer() {
  gitState.open = false;
  gitState.confirmDiscard = null;
  $("git-drawer").hidden = true;
  $("git-backdrop").hidden = true;
  updateGitTrigger();
}

async function refreshGitStatus() {
  const cwd = currentGitCwd();
  if (!cwd) {
    renderGit();
    return;
  }
  gitState.cwd = cwd;
  const serial = ++gitState.serial;
  gitState.loading = true;
  gitState.error = "";
  renderGit();
  try {
    const query = new URLSearchParams({cwd}).toString();
    const status = await api("/git/status?" + query);
    if (serial !== gitState.serial) return;
    gitState.loading = false;
    gitState.status = status;
    pruneGitSelectedDiff(status);
    renderGit();
    updateGitTrigger();
  } catch (problem) {
    if (serial !== gitState.serial) return;
    gitState.loading = false;
    if (!clearGitOnAccessDenied(problem)) gitState.error = problem.message || t("无法读取 Git 状态");
    renderGit();
  }
}

function clearGitOnAccessDenied(problem) {
  if (problem.status !== 403 ||
      ![REMOTE_GIT_ACCESS_NOTICE, REMOTE_FILE_ACCESS_NOTICE].includes(problem.message)) return false;
  gitState.status = null;
  gitState.selectedDiff = null;
  gitState.diff = null;
  gitState.diffError = "";
  gitState.diffLoading = false;
  gitState.loading = false;
  gitState.pending = false;
  gitState.generatingMessage = false;
  gitState.confirmDiscard = null;
  gitState.serial += 1;
  gitState.diffSerial += 1;
  gitState.generateSerial += 1;
  gitState.error = problem.message;
  return true;
}

function pruneGitSelectedDiff(status) {
  const sel = gitState.selectedDiff;
  if (!sel || !status?.is_repo) {
    gitState.selectedDiff = null;
    gitState.diff = null;
    return;
  }
  const keep = sel.scope === "staged"
    ? (status.staged || []).some(item => item.path === sel.path)
    : sel.scope === "unstaged"
      ? (status.unstaged || []).some(item => item.path === sel.path) || (status.conflicted || []).some(item => item.path === sel.path)
      : sel.scope === "untracked"
        ? (status.untracked || []).some(item => item.path === sel.path)
        : (status.commits || []).some(item => item.hash === sel.commit);
  if (!keep) {
    gitState.selectedDiff = null;
    gitState.diff = null;
    gitState.diffError = "";
    gitState.diffLoading = false;
  }
}

async function loadGitDiff(selection) {
  const cwd = gitState.cwd || currentGitCwd();
  if (!cwd) return;
  gitState.selectedDiff = selection;
  const serial = ++gitState.diffSerial;
  gitState.diffLoading = true;
  gitState.diffError = "";
  gitState.diff = null;
  renderGit();
  try {
    const params = new URLSearchParams({cwd, scope: selection.scope});
    if (selection.path) params.set("path", selection.path);
    if (selection.commit) params.set("commit", selection.commit);
    const diff = await api("/git/diff?" + params.toString());
    if (serial !== gitState.diffSerial) return;
    gitState.diffLoading = false;
    gitState.diff = diff;
    renderGit();
  } catch (problem) {
    if (serial !== gitState.diffSerial) return;
    gitState.diffLoading = false;
    if (!clearGitOnAccessDenied(problem)) {
      gitState.diffError = problem.message || t("无法读取文件差异");
    }
    renderGit();
  }
}

async function runGitAction(action) {
  if (gitState.pending || gitState.generatingMessage) return;
  const cwd = gitState.cwd || currentGitCwd();
  if (!cwd) return;
  const serial = ++gitState.serial;
  gitState.pending = true;
  gitState.error = "";
  gitState.notice = "";
  renderGit();
  try {
    const result = await api("/git/action", {cwd, ...action});
    if (serial !== gitState.serial) return;
    gitState.pending = false;
    gitState.confirmDiscard = null;
    gitState.notice = result.summary || "";
    if (action.action === "commit") {
      gitState.commitMessage = "";
      gitState.amend = false;
    }
    if (action.action === "create_branch") {
      gitState.newBranch = "";
    }
    gitState.status = result.status;
    pruneGitSelectedDiff(result.status);
    renderGit();
    updateGitTrigger();
    if (gitState.selectedDiff) loadGitDiff(gitState.selectedDiff);
  } catch (problem) {
    if (serial !== gitState.serial) return;
    gitState.pending = false;
    if (!clearGitOnAccessDenied(problem)) gitState.error = problem.message || t("操作失败");
    renderGit();
  }
}

async function generateGitCommitMessage() {
  if (gitState.pending || gitState.generatingMessage) return;
  const cwd = gitState.cwd || currentGitCwd();
  if (!cwd) return;
  const serial = ++gitState.generateSerial;
  gitState.generatingMessage = true;
  gitState.error = "";
  gitState.notice = "";
  renderGit();
  try {
    const result = await api("/git/commit-message", {
      cwd,
      amend: gitState.amend,
      provider: view.provider,
      model: selectedModel(view) || null,
      language,
    });
    if (serial !== gitState.generateSerial) return;
    gitState.generatingMessage = false;
    gitState.commitMessage = result.message || "";
    gitState.notice = "已生成提交信息";
    renderGit();
  } catch (problem) {
    if (serial !== gitState.generateSerial) return;
    gitState.generatingMessage = false;
    if (!clearGitOnAccessDenied(problem)) gitState.error = problem.message || t("操作失败");
    renderGit();
  }
}

function gitStatusClass(code) {
  if (code === "A" || code === "?") return "is-added";
  if (code === "D") return "is-removed";
  if (code.length > 1) return "is-conflict";
  return "is-modified";
}

function renderGitDiffCard() {
  const card = element("section", "", "git-diff-card");
  const head = element("div", "", "git-diff-head");
  const title = gitState.diff?.title || gitState.selectedDiff?.path || gitState.selectedDiff?.commit?.slice(0, 12) || "";
  head.append(element("span", title, "git-diff-title"));
  const meta = element("div", "", "git-diff-meta");
  if (gitState.diff) {
    if (gitState.diff.added > 0) meta.append(element("span", "+" + gitState.diff.added, "change-added"));
    if (gitState.diff.removed > 0) meta.append(element("span", "-" + gitState.diff.removed, "change-removed"));
  }
  const closeBtn = element("button", "×", "git-icon-btn");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", t("关闭差异"));
  closeBtn.addEventListener("click", () => {
    gitState.selectedDiff = null;
    gitState.diff = null;
    gitState.diffError = "";
    gitState.diffLoading = false;
    renderGit();
  });
  meta.append(closeBtn);
  head.append(meta);
  card.append(head);

  if (gitState.diffLoading) {
    card.append(element("p", t("正在加载差异…"), "session-hint"));
  } else if (gitState.diffError) {
    card.append(element("p", t(gitState.diffError), "notice"));
  } else if (gitState.diff?.binary) {
    card.append(element("p", t("二进制文件，无法显示文本差异。"), "session-hint"));
  } else if (!gitState.diff?.diff) {
    card.append(element("p", t("没有文本差异。"), "session-hint"));
  } else {
    card.append(fileDiff({
      diff: gitState.diff.diff,
      added: gitState.diff.added,
      removed: gitState.diff.removed,
      truncated: gitState.diff.truncated,
    }));
  }
  return card;
}

function renderGitFileGroup(title, files, kind) {
  const frag = document.createDocumentFragment();
  const header = element("div", "", "git-group-header");
  header.append(element("h3", `${title} (${files.length})`));
  if (kind === "staged") {
    const btn = element("button", t("全部取消暂存"), "git-link-btn is-muted");
    btn.type = "button";
    btn.disabled = gitState.pending;
    btn.addEventListener("click", () => runGitAction({action: "unstage", paths: []}));
    header.append(btn);
  } else if (kind === "unstaged" || kind === "untracked") {
    const btn = element("button", t("全部暂存"), "git-link-btn");
    btn.type = "button";
    btn.disabled = gitState.pending;
    btn.addEventListener("click", () => runGitAction({action: "stage", paths: files.map(item => item.path)}));
    header.append(btn);
  }
  frag.append(header);

  const list = element("div", "", "git-file-list");
  for (const file of files) {
    const scope = kind === "staged" ? "staged" : kind === "untracked" ? "untracked" : "unstaged";
    const selected = gitState.selectedDiff?.scope === scope && gitState.selectedDiff?.path === file.path;
    const confirming = gitState.confirmDiscard?.path === file.path && gitState.confirmDiscard?.untracked === (kind === "untracked");
    const row = element("div", "", "git-file-row" + (selected ? " is-selected" : ""));
    row.append(element("span", file.status, "git-status-badge " + gitStatusClass(file.status)));
    const display = file.orig_path ? `${file.orig_path} → ${file.path}` : file.path;
    const nameBtn = element("button", display, "git-file-name");
    nameBtn.type = "button";
    nameBtn.title = display;
    nameBtn.addEventListener("click", () => loadGitDiff({scope, path: file.path}));
    row.append(nameBtn);

    const actions = element("div", "", "git-row-actions");
    if (confirming) {
      const yes = element("button", t("确认丢弃"), "git-link-btn is-danger");
      yes.type = "button";
      yes.disabled = gitState.pending;
      yes.addEventListener("click", () => runGitAction({action: "discard", paths: [file.path], untracked: kind === "untracked"}));
      const no = element("button", t("取消"), "git-link-btn is-muted");
      no.type = "button";
      no.disabled = gitState.pending;
      no.addEventListener("click", () => { gitState.confirmDiscard = null; renderGit(); });
      actions.append(yes, no);
    } else if (kind === "staged") {
      const unstage = element("button", "−", "git-icon-btn");
      unstage.type = "button";
      unstage.title = t("取消暂存");
      unstage.setAttribute("aria-label", t("取消暂存"));
      unstage.disabled = gitState.pending;
      unstage.addEventListener("click", () => runGitAction({action: "unstage", paths: [file.path]}));
      actions.append(unstage);
    } else {
      const stage = element("button", "+", "git-icon-btn is-add");
      stage.type = "button";
      stage.title = t("暂存");
      stage.setAttribute("aria-label", t("暂存"));
      stage.disabled = gitState.pending;
      stage.addEventListener("click", () => runGitAction({action: "stage", paths: [file.path]}));
      actions.append(stage);
      if (kind === "unstaged" || kind === "untracked") {
        const discard = element("button", "↩", "git-icon-btn is-danger");
        discard.type = "button";
        discard.title = t("丢弃更改");
        discard.setAttribute("aria-label", t("丢弃更改"));
        discard.disabled = gitState.pending;
        discard.addEventListener("click", () => {
          gitState.confirmDiscard = {path: file.path, untracked: kind === "untracked"};
          renderGit();
        });
        actions.append(discard);
      }
    }
    row.append(actions);
    list.append(row);
  }
  frag.append(list);
  return frag;
}

function renderGit() {
  updateGitTrigger();
  if (!gitState.open) return;
  const st = gitState.status;
  const isRepo = Boolean(st?.is_repo);
  setText($("git-repo-name"), isRepo ? (st.repo_name || "Git") : "Git");

  const branchPill = $("git-branch-pill");
  if (isRepo) {
    setText(branchPill, st.detached ? `HEAD ${st.head_short || ""}`.trim() : (st.branch || "HEAD"));
    branchPill.hidden = false;
  } else {
    branchPill.hidden = true;
  }

  const ab = $("git-ahead-behind");
  if (isRepo && (st.ahead > 0 || st.behind > 0)) {
    const parts = [];
    if (st.ahead > 0) parts.push("↑" + st.ahead);
    if (st.behind > 0) parts.push("↓" + st.behind);
    setText(ab, parts.join(" "));
    ab.hidden = false;
  } else {
    ab.hidden = true;
  }

  $("git-refresh").classList.toggle("is-spinning", gitState.loading || gitState.pending);
  $("git-refresh").disabled = gitState.pending;

  const totalChanges = isRepo
    ? (st.staged?.length || 0) + (st.unstaged?.length || 0) + (st.untracked?.length || 0) + (st.conflicted?.length || 0)
    : 0;
  const branchesCount = isRepo ? (st.branches?.length || 0) : 0;
  setText($("git-tab-changes"), totalChanges > 0 ? `${t("变更")} (${totalChanges})` : t("变更"));
  setText($("git-tab-branches"), branchesCount > 0 ? `${t("分支")} (${branchesCount})` : t("分支"));
  setText($("git-tab-history"), t("历史"));
  for (const tabBtn of $("git-tabs").querySelectorAll(".git-tab")) {
    tabBtn.setAttribute("aria-selected", String(tabBtn.dataset.tab === gitState.tab));
  }

  const sync = $("git-sync");
  const hasRemotes = isRepo && (st.remotes?.length || 0) > 0;
  sync.hidden = !isRepo;
  for (const id of ["git-fetch", "git-pull", "git-push"]) {
    $(id).disabled = gitState.pending || !hasRemotes;
  }

  const errorBanner = $("git-error");
  errorBanner.hidden = !gitState.error;
  if (gitState.error) setText(errorBanner, t(gitState.error));

  const noticeBanner = $("git-notice");
  noticeBanner.hidden = Boolean(gitState.error) || !gitState.notice;
  if (gitState.notice) setText(noticeBanner, t(gitState.notice));

  const body = $("git-body");
  body.replaceChildren();

  if (!gitState.cwd) {
    body.append(element("p", t("请先选择工作目录。"), "git-empty"));
    return;
  }
  if (!st) {
    if (!gitState.error) body.append(element("p", t(gitState.loading ? "正在读取 Git 状态…" : "无法读取 Git 状态"), "git-empty"));
    return;
  }
  if (!st.is_repo) {
    body.append(element("p", t("当前工作目录不是 Git 仓库。"), "git-empty"));
    return;
  }

  if (gitState.tab === "changes") {
    const busy = gitState.pending || gitState.generatingMessage;
    const form = element("form", "", "git-card");
    const textarea = element("textarea", "", "git-commit-input");
    textarea.placeholder = t("输入提交信息…");
    textarea.value = gitState.commitMessage;
    textarea.disabled = busy;
    const syncButtons = () => {
      commitBtn.disabled = busy || (!gitState.amend && !gitState.commitMessage.trim()) || (!st.staged?.length && !gitState.amend);
      aiBtn.disabled = busy || (totalChanges === 0 && !(gitState.amend && st.commits?.length));
    };
    textarea.addEventListener("input", () => {
      gitState.commitMessage = textarea.value;
      syncButtons();
    });
    const bar = element("div", "", "git-commit-bar");
    const amendLabel = element("label", "", "compact-check");
    const amendInput = element("input");
    amendInput.type = "checkbox";
    amendInput.checked = gitState.amend;
    amendInput.disabled = busy || !(st.commits?.length);
    amendInput.addEventListener("change", () => {
      gitState.amend = amendInput.checked;
      syncButtons();
    });
    amendLabel.append(amendInput, element("span", t("修正上次提交")));

    const actions = element("div", "", "git-commit-actions");
    const aiBtn = element("button", "", "git-ai-btn");
    aiBtn.type = "button";
    aiBtn.title = t("使用 AI 生成提交信息");
    aiBtn.setAttribute("aria-label", t("使用 AI 生成提交信息"));
    const aiIcon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    aiIcon.setAttribute("width", "14");
    aiIcon.setAttribute("height", "14");
    aiIcon.setAttribute("viewBox", "0 0 16 16");
    aiIcon.setAttribute("fill", "none");
    aiIcon.setAttribute("stroke", "currentColor");
    aiIcon.setAttribute("stroke-width", "1.45");
    aiIcon.setAttribute("stroke-linecap", "round");
    aiIcon.setAttribute("stroke-linejoin", "round");
    aiIcon.setAttribute("aria-hidden", "true");
    const bolt = document.createElementNS("http://www.w3.org/2000/svg", "path");
    bolt.setAttribute("d", "M9 1.75 3.75 9H8l-1 5.25L12.25 7H8l1-5.25Z");
    aiIcon.append(bolt);
    aiBtn.append(aiIcon, element("span", t(gitState.generatingMessage ? "生成中…" : "AI 生成")));
    aiBtn.addEventListener("click", generateGitCommitMessage);

    const commitBtn = element("button", t("提交"), "primary");
    commitBtn.type = "submit";
    syncButtons();
    actions.append(aiBtn, commitBtn);
    bar.append(amendLabel, actions);
    form.append(textarea, bar);
    if (!st.staged?.length && !gitState.amend && totalChanges > 0) {
      form.append(element("p", t("暂存更改后再提交。"), "session-hint"));
    }
    form.addEventListener("submit", event => {
      event.preventDefault();
      if (commitBtn.disabled) return;
      runGitAction({action: "commit", message: gitState.commitMessage, amend: gitState.amend});
    });
    body.append(form);

    if (totalChanges === 0) {
      body.append(element("p", t("工作区干净，没有未提交更改。"), "git-empty"));
    } else {
      if (st.truncated) body.append(element("p", t("更改文件较多，仅显示部分条目。"), "session-hint"));
      if (st.conflicted?.length) body.append(renderGitFileGroup(t("合并冲突"), st.conflicted, "conflicted"));
      if (st.staged?.length) body.append(renderGitFileGroup(t("已暂存"), st.staged, "staged"));
      if (st.unstaged?.length) body.append(renderGitFileGroup(t("更改"), st.unstaged, "unstaged"));
      if (st.untracked?.length) body.append(renderGitFileGroup(t("未跟踪"), st.untracked, "untracked"));
    }
    if (gitState.selectedDiff && gitState.selectedDiff.scope !== "commit") {
      body.append(renderGitDiffCard());
    }
  } else if (gitState.tab === "branches") {
    const createCard = element("form", "", "git-card");
    createCard.append(element("span", t("新建分支"), "session-hint"));
    const row = element("div", "", "git-branch-form");
    const input = element("input");
    input.placeholder = t("输入新分支名称");
    input.value = gitState.newBranch;
    input.disabled = gitState.pending;
    input.spellcheck = false;
    const createBtn = element("button", t("创建并切换"), "secondary");
    createBtn.type = "submit";
    createBtn.disabled = gitState.pending || !gitState.newBranch.trim();
    input.addEventListener("input", () => {
      gitState.newBranch = input.value;
      createBtn.disabled = gitState.pending || !gitState.newBranch.trim();
    });
    createCard.addEventListener("submit", event => {
      event.preventDefault();
      if (createBtn.disabled) return;
      runGitAction({action: "create_branch", name: gitState.newBranch.trim(), checkout: true});
    });
    row.append(input, createBtn);
    createCard.append(row);
    body.append(createCard);

    if (!st.branches?.length) {
      body.append(element("p", t("暂无分支。"), "git-empty"));
    } else {
      for (const branch of st.branches) {
        const card = element("div", "", "git-item-card" + (branch.current ? " is-current" : ""));
        const top = element("div", "", "git-item-top");
        const nameWrap = element("div", "", "git-item-name");
        nameWrap.append(element("span", branch.name));
        if (branch.commit_short) nameWrap.append(element("span", branch.commit_short, "git-hash"));
        top.append(nameWrap);
        if (branch.current) {
          top.append(element("span", t("当前分支"), "git-branch-pill"));
        } else {
          const sw = element("button", t("切换"), "git-mini-btn");
          sw.type = "button";
          sw.disabled = gitState.pending;
          sw.addEventListener("click", () => runGitAction({action: "checkout", branch: branch.name}));
          top.append(sw);
        }
        card.append(top);
        if (branch.upstream || branch.subject) {
          const meta = element("div", "", "git-item-meta");
          if (branch.upstream) {
            let up = branch.upstream;
            if (branch.ahead > 0) up += ` ↑${branch.ahead}`;
            if (branch.behind > 0) up += ` ↓${branch.behind}`;
            meta.append(element("span", up, "git-hash"));
          }
          if (branch.subject) meta.append(element("span", branch.subject));
          card.append(meta);
        }
        body.append(card);
      }
    }
  } else if (gitState.tab === "history") {
    if (!st.commits?.length) {
      body.append(element("p", t("暂无提交记录。"), "git-empty"));
    } else {
      for (const commit of st.commits) {
        const selected = gitState.selectedDiff?.scope === "commit" && gitState.selectedDiff?.commit === commit.hash;
        const card = element("div", "", "git-item-card" + (selected ? " is-selected" : ""));
        const btn = element("button", "", "git-commit-btn");
        btn.type = "button";
        btn.append(element("span", commit.subject || commit.short_hash, "git-commit-subject"));
        const meta = element("div", "", "git-item-meta");
        meta.append(element("span", commit.short_hash, "git-hash"), element("span", commit.author), element("span", commit.relative_date));
        btn.append(meta);
        btn.addEventListener("click", () => loadGitDiff({scope: "commit", commit: commit.hash}));
        card.append(btn);
        body.append(card);
      }
    }
    if (gitState.selectedDiff?.scope === "commit") {
      body.append(renderGitDiffCard());
    }
  }
}

$("git-toggle").addEventListener("click", () => {
  if (gitState.open) closeGitDrawer();
  else openGitDrawer();
});
$("git-close").addEventListener("click", closeGitDrawer);
$("git-backdrop").addEventListener("click", closeGitDrawer);
$("git-refresh").addEventListener("click", refreshGitStatus);
$("git-fetch").addEventListener("click", () => runGitAction({action: "fetch"}));
$("git-pull").addEventListener("click", () => runGitAction({action: "pull"}));
$("git-push").addEventListener("click", () => runGitAction({action: "push"}));
for (const tabBtn of $("git-tabs").querySelectorAll(".git-tab")) {
  tabBtn.addEventListener("click", () => {
    gitState.tab = tabBtn.dataset.tab;
    renderGit();
  });
}

const helperUI = createConversationHelpers({
  api, engines,
  getConversation: () => view,
  openConversation: session => openSession(session),
  privacyDenied() {
    // A helper history explicitly opened from activity can also exist in the
    // normal history cache or a preview. Do not leave that route as a backdoor.
    forgetHistory(); clearChatImages();
    filePreviewDialog.close(); $("file-preview-content").replaceChildren();
    closeAgentOverview(); agentDialog.close(); agentSelection = null;
    $("agent-detail-messages").replaceChildren(); $("agent-detail-progress").replaceChildren();
    if (helperUI.ownsSession(view.sessionId)) startNew(view.provider);
  },
  changed() { renderSidebar(); renderHeader(); renderQuestion(); helperUI.renderCollaboration(); },
  renderReply: attempt => message("assistant", attempt.output || "", {
    key: "helper-attempt:" + attempt.id, work: attempt.work,
    running: attempt.status === "running", relatedAgents: [],
  }),
});

applyLanguage(defaultLanguage);
initializeLanguage();
syncSettingsLayout();
syncSettingsPage();
initialize();
