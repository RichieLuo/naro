import {createConversationHelpers, isTeamWake, parseMasterInstruction, parseTeamWake} from "/smart-teams.js";
import {createHistoryStore} from "/app/history-store.js";
import {createRemotePicker} from "/app/remote-picker.js";
import {createMarkdownPreview} from "/app/markdown-preview.js";
import {createAgentsModule} from "/app/agents.js";
import {createGitModule} from "/app/git.js";
import {createModelsModule} from "/app/models.js";
import {createRoutingModule} from "/app/routing.js";
import {createSessionSurfaces} from "/app/session-surfaces.js";
import {createUsageModule} from "/app/usage.js";
import {createCryptoHelpers} from "/app/crypto.js";
import {createScanner} from "/app/scanner.js";
import {createThinkingFidget} from "/app/thinking-fidget.js";
import {createEffortWave} from "/app/effort-wave.js";
import {createHomePlayground} from "/app/home-playground.js";
import {createRunIndicatorController, createRunIndicatorElement} from "/app/run-indicator.js";

const engines = {
  codex: {label: "Codex", short: "Codex", steering: true},
  claude: {label: "Claude Code", short: "Claude", steering: true},
  antigravity: {label: "Antigravity", short: "Antigravity", steering: true},
  grok: {label: "Grok Build", short: "Grok", steering: false},
  deepseek: {label: "DeepSeek Harness", short: "DeepSeek", steering: false, classification: false},
  muse: {label: "Muse Code", short: "Muse", steering: true, classification: false},
};
const providers = Object.keys(engines);
let availableEngines = null;
function getAvailableProviders() {
  return Array.isArray(availableEngines)
    ? availableEngines.filter(id => providers.includes(id))
    : providers;
}
const $ = id => document.getElementById(id);
const devicePath = /^\/devices\/[\da-f]{32}\/$/;
const deviceScope = devicePath.test(location.pathname) ? location.pathname : "/";
const devicePrefix = deviceScope.slice(0, -1);
const devicesKey = "narolink.devices";
const convIdOf = item => item?.conversation_id || item?.session_id || null;
const bySession = (session, view) => Boolean(session?.id && session.id === view.sessionId);
const isNewView = view => !view.localSession && !view.sessionId && !view.run && !view.snapshot && !view.attentionRun;
const welcomeGreetings = [
  "想让什么跑起来？", "来，把点子做成第一版。", "卡住了？一起看看。",
  "给我一句话，我们开工。", "有个大胆的想法？说来听听。",
  "这次想从哪儿落笔？", "最棘手的是哪一块？", "遇到报错了？从第一行看起。",
  "哪段代码值得再读一遍？", "换个写法试试？", "有张草图？一起做成原型。",
  "哪一步慢了？一起找原因。", "哪件重复的事可以自动做？", "先试个最小的办法。",
  "把需求摊开，我们理一理。", "要不要先写个测试？", "从你最想改的那处开始。",
  "想给项目添点什么？", "有个猜想？来验证一下。", "把没做完的接着做吧。",
];
const welcomeGreetingKey = "narolink.next-welcome-greeting";
function nextWelcomeGreeting() {
  const stored = Number(localStorage.getItem(welcomeGreetingKey));
  const index = Number.isInteger(stored) && stored >= 0 && stored < welcomeGreetings.length ? stored : 0;
  localStorage.setItem(welcomeGreetingKey, String((index + 1) % welcomeGreetings.length));
  return welcomeGreetings[index];
}
const emptyView = provider => ({
  provider, targetProvider: provider, targetProviderSelected: false, needsModelReselect: null,
  previewModelChange: false, routingMode: "inherit", routingGroupId: null,
  openPanes: ["chat", "routing"], activePane: "chat", routingSide: null, chatTabScroll: null, routingTabScroll: 0,
  sessionId: null, data: null, messages: [], warning: "", run: null, busy: false, snapshot: null, lastFinished: null, files: [], references: [],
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
let switchingDevice = false;
let deviceSwitchVersion = 0;
let provider = "codex";
let view = emptyView(provider);
let histories = new Map();
const projectsOpen = new Map();
const recoveredWithdrawals = new Map();
const outgoingMessages = new Map();
const localConversations = new Map();
const parkedComposerDrafts = new Map();
const missingReferences = new Set();
const maxConversationReferences = 5;
const imageUploadLimit = 1_000_000;
const maxImageSourceBytes = 32 * 1024 * 1024;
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
const defaultSessionModelKey = "narolink.default-session-model:" + deviceScope;
const sessionEffortKey = (provider, sessionId, engine, model) =>
  "narolink.session-effort" + devicePrefix + ":" + JSON.stringify([provider, sessionId, engine, model]);
const sessionSpeedKey = (provider, sessionId, engine) =>
  "narolink.session-speed" + devicePrefix + ":" + JSON.stringify([provider, sessionId, engine]);
const modelCatalogKey = id => "narolink.model-catalog:v1:" + deviceScope + ":" + id;
const effortDisplayKey = "narolink.effort-display";
let effortDisplay = localStorage.getItem(effortDisplayKey) === "text" ? "text" : "color";
const sendModeKey = "narolink.send-mode";
let sendMode = localStorage.getItem(sendModeKey) === "steer" ? "steer" : "queue";
const languageKey = "narolink.language";
const languageTrigger = $("interface-language");
const defaultLanguage = "zh-CN";
const translationIndex = new Map([["en", 0], ["ja", 1]]);
let language = defaultLanguage;
let timeZone = Intl.DateTimeFormat().resolvedOptions().timeZone;
let translations = {};
const staticText = [...document.querySelectorAll("[data-i18n]")].map(node => [node, node.textContent]);
const staticAttributes = [...document.querySelectorAll("[data-i18n-attrs]")].flatMap(node =>
  node.dataset.i18nAttrs.split(" ").map(name => [node, name, node.getAttribute(name)]));
const notices = new Map();
const narrowLayout = matchMedia("(max-width: 740px)");
const settingsLayout = matchMedia("(max-width: 740px), (pointer: coarse) and (max-height: 600px)");
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
const composerSettings = [
  [$("models"), $("model-panel")], [$("permissions"), $("permission-panel")],
  [$("compose-tools"), $("compose-tools-panel")],
];
const directoryDialog = $("draft-directory");
const referenceDialog = $("conversation-reference-picker");
let referencePicker = null;
const picker = $("destination-picker");
const questionDialog = $("question-dialog");
const deviceDialog = $("device-dialog");
const scanDialog = $("scan-dialog");
const scanVideo = $("scan-video");
const scanStatus = $("scan-status");
const privacyDialog = $("privacy-dialog");
const agentDialog = $("agent-detail");
const clientIdsKey = "narolink.client-ids.v2";
const pendingInviteKey = "narolink.pending-invite:" + deviceScope;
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
  $("remote-invite-controls").hidden = !showRemotePair;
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
  const rows = deviceRows(devices, new Map(Array.from(sharedDevices(), ([path, device]) => [path, device.name])));
  if (!rows.size) {
    list.replaceChildren();
    if (empty) empty.hidden = false;
    return;
  }
  if (empty) empty.hidden = true;
  list.replaceChildren(...groupDeviceRows(rows, (targetScope, dev) => {
    const btn = element("button", displayDeviceName(dev.name, targetScope), "saved-device");
    btn.type = "button";
    btn.disabled = dev.online === false;
    if (dev.online !== null) btn.append(element("small", t(dev.online ? "在线" : "离线")));
    btn.addEventListener("click", async () => {
      if (targetScope === deviceScope) {
        if (await tryRenewAuthorizedClient()) return;
        if (dev.owned) await startRemoteInvitePairing({scope: deviceScope, invite_id: "", invite_secret: ""});
      } else {
        location.assign(dev.owned ? `${targetScope}#connect` : targetScope);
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
  $("remote-invite-controls").hidden = !remoteRelayMode || !cloudAccount;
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
  const userId = cloudAccount?.user_id;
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
    if (cloudAccount?.user_id !== userId) return false;
    setText($("pair-verify-code"), req.verification_code);
    $("pair-verify-card").hidden = false;
    if ($("account-devices-wrap")) $("account-devices-wrap").hidden = true;
    $("remote-invite-controls").hidden = true;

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
        if (session.cancelled || cloudAccount?.user_id !== userId) return;
        if (res.status === "pending") {
          session.timer = setTimeout(poll, 1200);
          return;
        }
        cancelRemotePairing();
        if (res.owned !== false && res.client_id) rememberClientId(deviceScope, res.client_id);
        if (!paired) forgetHistory();
        forgetModelCatalogs();
        setPaired(true, res.name, res.owned !== false, res.client_id);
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

async function tryRenewAuthorizedClient(scope = deviceScope) {
  const shared = sharedDevices().get(scope);
  const clientId = shared?.clientId || savedClientIds().get(scope);
  if (!clientId || !devicePath.test(scope)) return false;
  const deviceId = scope.slice(9, -1);
  const current = scope === deviceScope;
  const options = {scope, quiet: !current};
  const encoder = new TextEncoder();
  try {
    const ch = await api("/auth/renew/challenge", {client_id: clientId}, options);
    const sig = await signWebMessage(encoder.encode(`naro-renew-v2\0${deviceId}\0${clientId}\0${ch.challenge_nonce}`));
    const res = await api("/auth/renew", {
      client_id: clientId,
      challenge_id: ch.challenge_id,
      signature: sig,
    }, options);
    if (res.paired) {
      if (current) setPaired(true, res.name, res.owned ?? !shared, clientId);
      return true;
    }
  } catch (problem) {
    if (current && ["device_revoked", "pairing_required", "invalid_signature"].includes(problem.code)) {
      if (shared) rememberDevice(null);
      else rememberClientId(deviceScope, null);
      if (problem.code === "device_revoked") notice(pairNotice, problem.message);
    }
  }
  return false;
}

const settingsDialog = $("settings-dialog");
const settingsPage = $("settings-page");
const settingsContent = $("settings-content");
const settingsScroll = $("settings-scroll");
let dismissDropdown = null;
let chatScroll = null;
let deviceName = savedDevices().get(deviceScope) || "";
let questionForm = null;
let promptComposing = false;
const conversation = $("conversation");
const conversationPanes = $("conversation-panes");
const conversationDivider = $("conversation-divider");
const conversationTabs = $("conversation-tabs");
const chatTab = $("chat-tab");
const routingView = $("routing-view");
const conversationLayoutMenu = $("conversation-layout");
const paneTabs = {
  chat: {tab: chatTab, item: $("chat-tab-item"), bar: $("chat-group-tabs"), close: $("chat-tab-close"), group: $("chat-group")},
  routing: {tab: $("routing-tab"), item: $("routing-tab-item"), bar: $("conversation-routing-tabs"), close: $("routing-tab-close"), group: $("routing-group")},
};
const oppositeConversationSide = {left: "right", right: "left", top: "bottom", bottom: "top"};
const splitShareKeys = {horizontal: "narolink.conversation-split", vertical: "narolink.conversation-split-vertical"};
const splitShares = Object.fromEntries(Object.entries(splitShareKeys).map(([axis, key]) =>
  [axis, Number(localStorage.getItem(key)) || .5]));
let lastConversationLayout = null;
let draggedPane = null;
const attentionList = $("attention-list");
const runIndicators = createRunIndicatorController({
  reducedMotion,
  getTargets() {
    if (!chatPageVisible() || document.hidden) return [];
    const targets = [];
    if (!narrowLayout.matches || $("rail").classList.contains("open")) {
      targets.push(...$("rail").querySelectorAll(
        ".project-heading[aria-expanded=false] .running-spinner > .run-indicator-canvas, " +
        ".project-sessions:not([hidden]) .running-spinner > .run-indicator-canvas"));
    }
    const live = $("live");
    if (live && !live.hidden) {
      targets.push(...live.querySelectorAll(".activity-indicator:not([hidden]) > .run-indicator-canvas"));
    }
    return targets;
  },
});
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
  for (const [node, source] of staticText) setText(node, t(source));
  for (const [node, name, source] of staticAttributes) node.setAttribute(name, t(source));
  renderLanguageChoice(language);
  renderSendModeChoice(sendMode);
  renderEffortDisplayChoice(effortDisplay);
  renderAppearanceChoice(window.naroAppearance.preference);
  renderDefaultModelSettings();
  renderAccountSettings();
  for (const [node, source] of notices) setText(node, t(source));
  renderPairInstructions();
  usageUI.onLanguageChanged(language, timeZone);
  if (paired) {
    setConnection(!$("network-status").classList.contains("offline"));
    for (const field of questionForm?.fields ?? []) field.translate();
    paint();
    if (typeof renderGit === "function") renderGit();
  }
}

function syncLocalTimeZone() {
  const current = Intl.DateTimeFormat().resolvedOptions().timeZone;
  if (current === timeZone) return;
  timeZone = current;
  usageUI.onTimeZoneChanged(language, timeZone);
  if (paired) renderSidebar();
}

function renderPairInstructions() {
  let source;
  if (remoteRelayMode && !cloudAccount) {
    source = "登录 Naro 后，可以连接名下电脑或使用邀请链接添加其他电脑。";
  } else if (remoteRelayMode) {
    source = "从列表选择电脑，或用邀请链接添加其他电脑。首次配对需在目标电脑确认。";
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

function chatIsAtBottom() {
  return conversation.scrollHeight - conversation.clientHeight - conversation.scrollTop < 16;
}

function scrollToLatest() {
  if (view.teamTaskLocator && chatHistoryVisible()) {
    const {id, title} = view.teamTaskLocator;
    const cards = [...conversation.querySelectorAll("#messages [data-task-title], #live [data-task-title]")];
    const rows = [...conversation.querySelectorAll("#messages .message.user, #live .message.user")];
    const find = marker => marker && rows.find(row => row.querySelector(".message-text")?.textContent.includes(marker));
    const match = (id && cards.find(card => card.dataset.taskId === id)) || find(id && "(`" + id + "`)") ||
      (title && cards.find(card => (!id || !card.dataset.taskId) && card.dataset.taskTitle === title)) || find(id) || find(title);
    if (match) {
      view.teamTaskLocator = null;
      view.followLatest = false;
      conversation.querySelector(".team-task-highlight")?.classList.remove("team-task-highlight");
      match.scrollIntoView({block: "center"});
      match.classList.add("team-task-highlight");
      setTimeout(() => match.classList.remove("team-task-highlight"), 2400);
    }
    return;
  }
  if ((isNewView(view) && $("live").hidden) || !view.followLatest || !chatHistoryVisible()) return;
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

function sharedDevicesKey() {
  return cloudAccount?.user_id ? `narolink.shared-devices:${cloudAccount.user_id}` : null;
}

function sharedDevices() {
  const key = sharedDevicesKey();
  if (!key) return new Map();
  try {
    return new Map(Object.entries(JSON.parse(localStorage.getItem(key) || "{}"))
      .filter(([path, device]) => devicePath.test(path) && typeof device?.name === "string"));
  } catch {
    return new Map();
  }
}

function savedOwnedDevices() {
  try {
    return new Map(Object.entries(JSON.parse(localStorage.getItem(devicesKey) || "{}"))
      .filter(([path, name]) => (path === "/" || devicePath.test(path)) && typeof name === "string"));
  } catch {
    return new Map();
  }
}

function savedDevices() {
  const owned = savedOwnedDevices();
  if (cloudAccount?.user_id) {
    const accountPaths = new Set((cloudAccount.devices || []).map(dev => `/devices/${dev.id}/`));
    for (const path of owned.keys()) {
      if (path !== "/" && !accountPaths.has(path)) owned.delete(path);
    }
  }
  for (const [path, device] of sharedDevices()) owned.set(path, device.name);
  return owned;
}

function rememberDevice(name, owned = true, clientId) {
  const devices = savedOwnedDevices();
  if (name === null || !owned) devices.delete(deviceScope);
  else devices.set(deviceScope, name);
  localStorage.setItem(devicesKey, JSON.stringify(Object.fromEntries(devices)));

  const key = sharedDevicesKey();
  if (key && devicePrefix) {
    const shared = sharedDevices();
    if (name === null || owned) shared.delete(deviceScope);
    else {
      shared.set(deviceScope, {name, clientId: clientId ?? shared.get(deviceScope)?.clientId});
      cloudAccount.devices = (cloudAccount.devices || []).filter(device => `/devices/${device.id}/` !== deviceScope);
    }
    if (shared.size) localStorage.setItem(key, JSON.stringify(Object.fromEntries(shared)));
    else localStorage.removeItem(key);
  }
}

function deviceRows(accountDevices, saved = new Map()) {
  const rows = new Map();
  for (const dev of accountDevices) {
    const path = `/devices/${dev.id}/`;
    if (devicePath.test(path) && !rows.has(path)) {
      rows.set(path, {name: dev.name || saved.get(path) || defaultDeviceName(path), online: dev.online, owned: true});
    }
  }
  const shared = sharedDevices();
  for (const [path, name] of saved) {
    const owned = !shared.has(path);
    if (!rows.has(path)) rows.set(path, {name: name || defaultDeviceName(path), online: owned ? false : null, owned});
  }
  return rows;
}

function groupDeviceRows(rows, render) {
  if (!remoteRelayMode) return Array.from(rows, ([path, device]) => render(path, device));
  return [true, false].flatMap(owned => {
    const group = Array.from(rows).filter(([, device]) => device.owned === owned);
    if (!group.length) return [];
    return [element("h3", t(owned ? "我的电脑" : "其他电脑"), "device-group-title"),
      ...group.map(([path, device]) => render(path, device))];
  });
}

function renderDeviceTabs() {
  if (!narrowLayout.matches || !paired) return;
  const saved = savedDevices();
  const rows = deviceRows(cloudAccount?.devices || [], saved);
  const tabs = Array.from(rows, ([path, device]) => {
    const current = path === deviceScope;
    const online = current ? !$("network-status").classList.contains("offline") : device.online;
    const name = displayDeviceName(device.name, path);
    return [path, [name, current, online, saved.has(path)], () => {
      const tab = button("", "device-tab" + (online ? " online" : ""), () => {
        if (!current) void switchDevice(path, saved.has(path) ? "" : "#connect");
      });
      tab.append(element("span", name));
      tab.dataset.device = path;
      tab.title = name + " · " + t(online ? "在线" : "离线");
      tab.setAttribute("aria-label", tab.title);
      tab.setAttribute("aria-pressed", String(current));
      tab.disabled = !current && !online && !saved.has(path);
      return tab;
    }];
  });
  renderList($("device-tab-list"), tabs);
}

const deviceTabKey = "narolink.device-tab";
const deviceArrivalKey = "narolink.device-arrival";
const referenceArrivalKey = "narolink.reference-arrival";

function navigateDevice(url) {
  if (paired && narrowLayout.matches && url.origin === location.origin && url.pathname !== deviceScope) {
    if (deviceDialog.open) deviceDialog.close();
    void switchDevice(url.pathname, url.hash);
  } else {
    location.assign(url.href);
  }
}

async function switchDevice(path, hash, referenceId = null) {
  if (switchingDevice || path === deviceScope) return;
  switchingDevice = true;
  const version = deviceSwitchVersion;
  try {
    // Finish pending uploads / POSTs on this host before the browser leaves its document.
    while (view.withdrawing || [...outgoingMessages.values()].some(entry => entry.requestPending)) {
      await new Promise(resolve => setTimeout(resolve, 60));
      if (version !== deviceSwitchVersion || !paired) return;
    }
    let tab = sessionStorage.getItem(deviceTabKey);
    if (!tab) {
      tab = crypto.randomUUID();
      sessionStorage.setItem(deviceTabKey, tab);
    }
    const session = view.sessionId ? {id: view.sessionId, provider: view.provider, title: view.data?.title || view.title,
      cwd: view.data?.cwd || view.cwd, project_id: view.data?.project_id} : null;
    const run = view.run ? {id: view.run, conversation_id: view.sessionId, provider: view.provider,
      title: view.title || session?.title, active_provider: view.runProvider, model: view.runModel} : null;
    const storeFiles = files => Promise.all(files.map(async ({file, normalized}) => ({
      name: file.name, type: file.type, modified: file.lastModified, normalized, bytes: await file.arrayBuffer(),
    })));
    const storeDraft = async draft => ({...draft, files: await storeFiles(draft.files)});
    const state = {session, run, provider: view.provider, target: activeTargetProvider(view),
      cwd: view.cwd, location: view.location, prompt: $("prompt").value, withdrawn: view.editingWithdrawn,
      references: view.references,
      turnSettings: view.turnSettings, collaborationMode: view.collaborationMode,
      targetProviderSelected: Boolean(view.targetProviderSelected), attentionRun: view.attentionRun, title: view.title};
    if (isNewView(view) || !view.sessionId && !view.run && view.localSession) {
      const {model, effort, fast, fastModel, needsModelReselect, initialDefaultModel} = view;
      state.modelSelection = {model, effort, fast, fastModel, needsModelReselect, initialDefaultModel};
      state.greeting = view.greeting;
    }
    state.files = await storeFiles(view.files);
    state.otherDrafts = await Promise.all(view.otherDrafts.map(storeDraft));
    state.outgoing = await Promise.all(outgoingFor(view).filter(entry => entry.label).map(async ({draftId, ...entry}) => ({
      ...entry, draft: await storeDraft(entry.draft),
    })));
    await deviceViewRecord(tab, cloudAccount?.user_id || "", state);
    if (version !== deviceSwitchVersion || !paired) return;
    sessionStorage.setItem(deviceArrivalKey, path);
    if (referenceId) sessionStorage.setItem(referenceArrivalKey, JSON.stringify({path, id: referenceId}));
    else sessionStorage.removeItem(referenceArrivalKey);
    location.assign(path + hash);
  } catch {
    notice($("inventory-notice"), "暂时无法保存当前会话，请重试。");
  } finally {
    switchingDevice = false;
  }
}

async function restoreDeviceView() {
  const fromHistory = performance.getEntriesByType("navigation")[0]?.type === "back_forward";
  if (sessionStorage.getItem(deviceArrivalKey) !== deviceScope && !fromHistory) return;
  sessionStorage.removeItem(deviceArrivalKey);
  const referenceArrival = JSON.parse(sessionStorage.getItem(referenceArrivalKey) || "null");
  sessionStorage.removeItem(referenceArrivalKey);
  const initial = view;
  const tab = sessionStorage.getItem(deviceTabKey);
  const state = tab && await deviceViewRecord(tab, cloudAccount?.user_id || "").catch(() => null);
  if (view !== initial || !paired) return;
  if (state && providers.includes(state.provider)) {
    if (state.session) void openSession(state.session, state.run);
    else if (state.run) openRunning(state.run);
    else if (state.attentionRun) openAttention({provider: state.provider, run_id: state.attentionRun, title: state.title});
    else startNew(state.provider, state.cwd, state.location?.startsWith("project:") ? state.location.slice(8) : null, state);
    if (!teamEngineLocked(view) && providers.includes(state.target) && (state.targetProviderSelected || activeTargetProvider(view) !== state.target)) {
      selectTargetProvider(state.target);
      view.targetProviderSelected = state.targetProviderSelected ?? true;
    }
    view.collaborationMode = state.collaborationMode ?? null;
    if (state.turnSettings) view.turnSettings = state.turnSettings;
    if (isNewView(view) && state.location) view.location = state.location;
    $("prompt").value = state.prompt || "";
    const restoreFiles = files => files.map(saved => {
      const file = new File([saved.bytes], saved.name, {type: saved.type, lastModified: saved.modified});
      return {file, preview: URL.createObjectURL(file), normalized: saved.normalized};
    });
    for (const entry of state.outgoing || []) {
      entry.draftId = view.draftId;
      entry.draft.files = restoreFiles(entry.draft.files);
      outgoingMessages.set(entry.id, entry);
      rememberLocalConversation(view, entry, state.cwd, state.location?.startsWith("project:") ? state.location.slice(8) : null);
    }
    view.files = restoreFiles(state.files || []);
    view.references = state.references || [];
    view.otherDrafts = (state.otherDrafts || []).map(draft => ({...draft, files: restoreFiles(draft.files)}));
    view.editingWithdrawn = Boolean(state.withdrawn);
    if (view.localSession) {
      renderHeader();
      renderSidebar();
    }
    renderDraftFiles();
    renderRun();
    renderControls();
    if (isNewView(view)) renderDestinations();
  }
  if (referenceArrival?.path === deviceScope) {
    const source = view;
    try {
      const result = await referenceApi(deviceScope, "/conversation-references/" + encodeURIComponent(referenceArrival.id));
      if (view === source && paired) await openSession(normalizeConversation(result), null, true);
    } catch (problem) {
      if (view === source) notice(composerNotice, problem.message);
    }
  } else if (!fromHistory) {
    drawer(true);
  }
}

function showDevices() {
  const render = () => {
    const saved = savedDevices();
    const rows = deviceRows(cloudAccount?.devices || [], saved);
    const devices = groupDeviceRows(rows, (path, dev) => {
      const current = paired && path === deviceScope;
      const online = current ? !$("network-status").classList.contains("offline") : dev.online;
      const row = element(saved.has(path) || online ? "a" : "button", displayDeviceName(dev.name, path), "saved-device");
      if (row.tagName === "A") row.href = saved.has(path) ? path : `${path}#connect`;
      else { row.type = "button"; row.disabled = true; }
      if (paired && narrowLayout.matches && row.tagName === "A") row.onclick = event => {
        event.preventDefault();
        deviceDialog.close();
        if (!current) void switchDevice(path, saved.has(path) ? "" : "#connect");
      };
      if (current) row.setAttribute("aria-current", "page");
      if (online !== null) row.append(element("small", t(online ? "在线" : "离线")));
      return row;
    });
    $("saved-devices").replaceChildren(...devices);
    $("saved-devices").hidden = devices.length === 0;
  };
  render();
  $("disconnect").hidden = !paired;
  notice($("device-notice"), "");
  deviceDialog.showModal();
  if (remoteRelayMode) {
    const previous = cloudAccount;
    void loadCloudAccount().then(account => {
      if (deviceDialog.open && account !== previous) render();
    });
  }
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


function scopedAsset(path) {
  return path?.startsWith("/api/") ? devicePrefix + path : path;
}

const OFFLINE_NOTICES = new Set([
  "电脑未连接。请打开 Naro。",
  "无法连接电脑。请确认 Naro 和远程网络仍在运行。",
  "电脑连接已断开，请确认状态后再重试",
]);
const RELAY_BUSY_NOTICES = new Set([
  "该电脑请求较多，请稍后重试",
  "电脑请求较多，请稍后重试",
]);
const REMOTE_FILE_ACCESS_NOTICE = "远程文件访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问文件」。";
const REMOTE_GIT_ACCESS_NOTICE = "远程 Git 访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问 Git」。";
const REMOTE_ACCESS_NOTICES = new Map([
  ["remote_file_access_disabled", REMOTE_FILE_ACCESS_NOTICE],
  ["remote_git_access_disabled", REMOTE_GIT_ACCESS_NOTICE],
]);

async function api(path, body, {quiet = false, binary = false, method = undefined, scope = deviceScope, keepalive = false, signal} = {}) {
  const retryDelays = path === "/access" || path === "/logout" ? [] : [700, 1200];
  let attempt = 0;
  const httpMethod = method || (body === undefined ? "GET" : "POST");
  while (true) {
    if (signal?.aborted) throw new DOMException("Aborted", "AbortError");
    let response;
    try {
      const init = {method: httpMethod, cache: "no-store", keepalive, signal};
      if (body !== undefined) {
        init.headers = {"Content-Type": "application/json"};
        init.body = JSON.stringify(body);
      }
      response = await fetch(scope.slice(0, -1) + "/api" + path, init);
    } catch (problem) {
      if (signal?.aborted) throw problem;
      if (httpMethod === "GET" && attempt === 0) {
        attempt += 1;
        await new Promise((resolve) => setTimeout(resolve, 300));
        continue;
      }
      if (!quiet) setConnection(false);
      throw new Error("无法连接电脑。请确认 Naro 和远程网络仍在运行。");
    }
    const json = response.status === 204 || (binary && response.ok) ? null : await response.json().catch(() => ({}));
    const busyRead = httpMethod === "GET" &&
      (json?.code === "relay_busy" || RELAY_BUSY_NOTICES.has(json?.error));
    if (response.status === 503 && (json?.online === false || busyRead) && attempt < retryDelays.length) {
      const delay = retryDelays[attempt];
      attempt += 1;
      await new Promise((resolve) => setTimeout(resolve, delay));
      continue;
    }
    if (!quiet) setConnection(json?.online !== false);
    if (!response.ok) {
      if (scope === deviceScope && response.status === 401 && !path.startsWith("/pair") && !path.startsWith("/auth/")) {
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
  const changed = label.classList.contains("offline") === online;
  label.classList.toggle("offline", !online);
  if (changed) renderDeviceTabs();
  if (online && OFFLINE_NOTICES.has(notices.get(composerNotice))) {
    notice(composerNotice, "");
  }
}

function syncHomeVisibility() {
  $("gate").hidden = paired || !settingsPage.hidden;
  $("workspace").hidden = !paired || !settingsPage.hidden;
}

function setPaired(value, name, owned = true, clientId) {
  paired = value;
  syncHomeVisibility();
  if (value) {
    restoreModelCatalogs();
    void openHistoryDatabase();
    deviceName = name || savedDevices().get(deviceScope) || deviceName || defaultDeviceName(deviceScope);
    rememberDevice(deviceName, owned, clientId);
    setConnection(!$("network-status").classList.contains("offline"));
    notice(pairNotice, "");
    $("pair-code").value = "";
    startNew(provider);
    void restoreDeviceView();
    // Compare once per provider on startup, then reuse throughout this page's lifetime.
    for (const id of providers) if (id !== provider) void loadModels(id);
    void routingUI.loadRoutingSettings();
    usageUI.onPairedChanged(true);
    helperUI.setPaired(true);
    refreshHistories(false);
    syncRunning();
  } else {
    ++deviceSwitchVersion;
    void forgetDeviceViews(sessionStorage.getItem(deviceTabKey)).catch(() => {});
    sessionStorage.removeItem(deviceArrivalKey);
    sessionStorage.removeItem(deviceTabKey);
    helperUI.setPaired(false);
    forgetHistory();
    clearChatImages();
    releaseThumbnails($("workspace"));
    resetRemoteFileAccess();
    stopWatchingRun();
    drawer(false);
    closeDraftDirectory();
    if (settingsDialog.open) settingsDialog.close();
    if (filePreviewDialog.open) filePreviewDialog.close();
    closeAgentOverview();
    if (agentDialog.open) agentDialog.close();
    if (referenceDialog.open) referenceDialog.close();
    usageUI.onPairedChanged(false);
    chatScroll = null;
    $("quota-details").replaceChildren();
    ++inventoryEpoch;
    historyLoading = false;
    pendingPins.clear();
    workspaceData = emptyWorkspaceData;
    sidebarArchived = false;
    $("show-projects").setAttribute("aria-pressed", "true");
    $("show-archive").setAttribute("aria-pressed", "false");
    $("refresh").disabled = false;
    $("refresh").classList.remove("is-spinning");
    for (const target of new Set([view, ...localConversations.values()])) clearFiles(target);
    localConversations.clear();
    for (const parked of parkedComposerDrafts.values()) clearFiles(parked);
    parkedComposerDrafts.clear();
    missingReferences.clear();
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
  renderDefaultModelSettings();
}

function chatPageVisible() {
  return paired && quotaPage.hidden && settingsPage.hidden;
}

function chatHistoryVisible() {
  return chatPageVisible() && !conversation.hidden && !$("chat-group").hasAttribute("data-team-org");
}

function saveChatPage() {
  homePlayground.dismiss();
  if (chatHistoryVisible()) chatScroll = {view, top: conversation.scrollTop};
  if (questionDialog.open) {
    questionDialog.close();
    if (questionForm) questionForm.deferred = true;
  }
}

function restoreChatPage() {
  if (!chatPageVisible()) return;
  if (view.followLatest) scrollToLatest();
  else if (chatHistoryVisible() && view === chatScroll?.view) conversation.scrollTop = chatScroll.top;
  chatScroll = null;
  if (questionForm?.deferred) {
    questionForm.deferred = false;
    openQuestion();
  }
  scheduleAttentionRead();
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

function sessionProviders(session) {
  return [...new Set(session.linked_providers?.length > 1
    ? session.linked_providers : [session.active_provider || session.provider])];
}

function providerMarks(providers) {
  const marks = element("span", "", "session-providers");
  for (const provider of providers) marks.append(providerLogo(provider) ?? element("span", provider));
  return marks;
}

function providerLogo(provider) {
  if (!Object.hasOwn(engines, provider)) return null;
  const mark = element("img", "", "provider-logo");
  mark.title = engines[provider].label;
  mark.dataset.provider = provider;
  mark.src = "/providers/" + (provider === "codex" ? "openai" : provider) + ".png";
  mark.alt = "";
  mark.width = mark.height = 14;
  mark.setAttribute("aria-hidden", "true");
  return mark;
}

function setProviderLogo(node, provider) {
  const mark = node.querySelector(":scope > .provider-logo");
  if (mark?.dataset.provider === provider) return;
  const next = providerLogo(provider);
  if (mark) mark.remove();
  if (next) node.prepend(next);
}

function sidebarPin(className) {
  const pin = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  pin.classList.add(className);
  pin.setAttribute("viewBox", "0 0 24 24");
  pin.setAttribute("aria-hidden", "true");
  pin.setAttribute("focusable", "false");
  const shape = document.createElementNS("http://www.w3.org/2000/svg", "path");
  shape.setAttribute("d", "M8 3H16V10L20 14H4L8 10Z M12 14V21");
  shape.setAttribute("fill", "none");
  shape.setAttribute("stroke", "currentColor");
  shape.setAttribute("stroke-width", "1.9");
  shape.setAttribute("stroke-linejoin", "round");
  shape.setAttribute("stroke-linecap", "round");
  pin.append(shape);
  return pin;
}

function runningSpinner() {
  return createRunIndicatorElement("running-spinner");
}

const attentionKey = (_provider, sessionId, runId) => sessionId ? `conv:${sessionId}` : `run:${runId}`;
function attentionFor(provider, sessionId, runId) {
  const item = attention.get(attentionKey(provider, sessionId, runId));
  if (item && item.provider !== provider && isMemberAttention(item)) return null;
  return item;
}
const isMemberAttention = item => helperUI.ownsSession(convIdOf(item), item.provider, item.run_id);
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

function teamBadge(name) {
  const badge = element("span", name, "team-sidebar-badge");
  badge.title = name;
  return badge;
}

function teamAttentionDot() {
  const dot = element("span", "", "team-attention-dot");
  dot.title = t("待处理");
  dot.setAttribute("aria-hidden", "true");
  return dot;
}

function updateSessionRowStatus(row, title, subtitle, status, isRunning, isSending = false, team = null) {
  const kinds = attentionMarksFor(status);
  const labels = kinds.map(kind => t(attentionLabels[kind]));
  if (row.querySelector(".session-pin")) labels.unshift(t("已置顶"));
  if (isRunning) labels.push(t("正在运行"));
  if (isSending) labels.push(t("发送中"));
  if (team?.attention) labels.push(t("待处理"));
  const meta = row.querySelector(".session-meta");
  meta.firstElementChild.replaceWith(attentionMarks(kinds));
  meta.hidden = !kinds.length && !isRunning && !isSending && !team?.attention;
  row.setAttribute("aria-label", [title, subtitle, team?.name, ...labels].filter(Boolean).join(" · "));
}

function scheduleAttentionRead() {
  if (!paired || !attention.size || attentionFrame !== null) return;
  attentionFrame = requestAnimationFrame(() => {
    attentionFrame = null;
    void readVisibleAttention();
  });
}

async function loadAttentionReply(target, token) {
  if (target.loadingAttentionReply || target.historyOpening || target.run === token) return;
  // The expired live response stays visible until its own saved turn arrives.
  if (target.sessionId && [target.snapshot, ...target.earlierRuns].some(
    snapshot => snapshot?.id === token && snapshot.status === "unavailable")) return;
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

function conversationAttention(target) {
  const runId = target.run || target.lastFinished || target.attentionRun;
  return attentionFor(target.provider, target.sessionId, runId);
}

function readOpenedAttention(target, history) {
  if (document.hidden || !chatHistoryVisible()) return;
  const item = conversationAttention(target);
  if (!item) return;
  const {unread_reply: reply, unread_error: failure} = item;
  if (failure) {
    target.attentionError = failure;
    renderRun();
  }
  if (reply) void Promise.resolve(history).then(() => {
    if (view === target) void loadAttentionReply(target, reply);
  });
  queueAttentionRead(item, reply, failure?.run_id);
}

function readVisibleAttention() {
  if (!chatHistoryVisible() || document.hidden || sidebarOpen() ||
      document.querySelector("dialog[open]")) return;
  const target = view;
  const item = conversationAttention(target);
  if (!item) return;
  const {unread_reply: reply, unread_error: failure} = item;
  if (failure && target.attentionError?.run_id !== failure.run_id) {
    target.attentionError = failure;
    renderRun();
  }
  const shown = target.followLatest && reply && target.readableReply === reply;
  if (target.followLatest && reply && !shown) void loadAttentionReply(target, reply);
  queueAttentionRead(item, shown ? reply : null, failure?.run_id);
}

function clearReadMarkers(item, read) {
  if (read.unread_reply && item.unread_reply === read.unread_reply) delete item.unread_reply;
  if (read.unread_error && item.unread_error?.run_id === read.unread_error) delete item.unread_error;
}

function queueAttentionRead(item, reply, failure) {
  if (!reply && !failure) return;
  const convId = convIdOf(item);
  const key = attentionKey(item.provider, convId, item.run_id);
  const path = convId ? `/conversations/${encodeURIComponent(convId)}/attention`
    : `/runs/${encodeURIComponent(item.run_id)}/attention`;
  const read = {unread_reply: reply || undefined, unread_error: failure || undefined};
  const request = {key, path, read, sending: false};
  attentionReads.add(request);
  updateReadAttention(key, current => clearReadMarkers(current, read));
  void sendAttentionRead(request, attentionReads);
}

async function sendAttentionRead(request, requests) {
  if (request.sending) return;
  request.sending = true;
  try {
    await api(request.path, request.read, {quiet: true, keepalive: true});
    requests.delete(request);
    if (requests === attentionReads) ++attentionVersion;
  } catch {} finally {
    request.sending = false;
  }
}

function updateReadAttention(key, mutate) {
  // A GET that started before a successful acknowledgement may carry the old marker.
  ++attentionVersion;
  if (!attention.has(key)) return;
  const item = {...attention.get(key)};
  mutate(item);
  if (attentionMarksFor(item).length || item.pending_question) attention.set(key, item);
  else attention.delete(key);
  renderSidebar();
}

function syncRunningSpinners() {
  runIndicators.sync();
}

function sidebarOpen() {
  return $("rail").classList.contains("open");
}

function setRailSearch(active) {
  $("rail").classList.toggle("searching", active);
  $("open-session-search").setAttribute("aria-expanded", String(active));
  if (active) $("session-search").focus();
  else {
    $("session-search").value = "";
    renderSidebar();
  }
}

function drawer(open) {
  const rail = $("rail");
  if (open && !sidebarOpen() && remoteRelayMode && paired) void loadCloudAccount().then(renderDeviceTabs);
  if (!open && rail.classList.contains("searching")) setRailSearch(false);
  const restoreFocus = !open && narrowLayout.matches && rail.contains(document.activeElement);
  open = open && narrowLayout.matches;
  rail.classList.toggle("open", open);
  rail.inert = narrowLayout.matches && !open;
  $("chat-page").inert = open;
  $("open-drawer").setAttribute("aria-expanded", String(open));
  syncRunningSpinners();
  thinkingFidget.sync();
  if (open) {
    $("close-drawer").focus({preventScroll: true});
    const strip = $("device-tab-list");
    const selected = strip.querySelector('[aria-pressed="true"]');
    if (selected) {
      const edges = selected.getBoundingClientRect();
      const viewport = strip.getBoundingClientRect();
      strip.scrollLeft += Math.max(0, edges.right - viewport.right) + Math.min(0, edges.left - viewport.left);
    }
  } else {
    if (restoreFocus) $("open-drawer").focus({preventScroll: true});
    scheduleAttentionRead();
  }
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
  const workspace = $("workspace");
  const rail = $("rail");
  const canSwipe = () => narrowLayout.matches && chatPageVisible() &&
    !document.querySelector("dialog[open]") && (window.visualViewport?.scale ?? 1) < 1.05 &&
    window.getSelection()?.isCollapsed !== false;
  let start = null;

  function reset() {
    start = null;
    workspace.classList.remove("is-paging");
    workspace.style.removeProperty("--page-offset");
  }

  workspace.addEventListener("touchstart", event => {
    reset();
    if (event.touches.length !== 1 || !canSwipe()) return;
    const open = sidebarOpen();
    const target = event.target;
    if (open ? !rail.contains(target) : !conversation.contains(target) && !routingView.contains(target)) return;
    if (target.closest("input, textarea, select, label, [contenteditable], pre, table") ||
        (!open && target.closest("button, a, summary"))) return;
    const {identifier, clientX, clientY} = event.touches[0];
    start = {identifier, x: clientX, y: clientY, open, dragging: false};
  }, {passive: true});
  workspace.addEventListener("touchmove", event => {
    if (!start) return;
    const touch = event.touches[0];
    if (event.touches.length !== 1 || touch.identifier !== start.identifier ||
        sidebarOpen() !== start.open || !canSwipe()) return reset();
    const dx = touch.clientX - start.x;
    const dy = Math.abs(touch.clientY - start.y);
    const distance = start.open ? -dx : dx;
    const isHorizontal = distance >= 1.5 * dy;
    if (!start.open && dy >= 12 && !isHorizontal) return reset();
    if (!start.dragging) {
      if (distance <= -12 || (dy >= 12 && dy >= distance)) return reset();
      if (distance < (start.open ? 10 : 16) || !isHorizontal) return;
      start.dragging = true;
    }
    if (event.cancelable) event.preventDefault();
    const width = workspace.clientWidth;
    const offset = Math.min(width, Math.max(0, (start.open ? width : 0) + dx));
    workspace.style.setProperty("--page-offset", offset + "px");
    workspace.classList.add("is-paging");
  }, {passive: false});
  workspace.addEventListener("touchend", event => {
    if (!start) return;
    const origin = start;
    reset();
    if (event.touches.length || sidebarOpen() !== origin.open || !canSwipe()) return;
    const {identifier, clientX, clientY} = event.changedTouches[0];
    const distance = (clientX - origin.x) * (origin.open ? -1 : 1);
    const isHorizontal = distance >= 1.5 * Math.abs(clientY - origin.y);
    if (identifier === origin.identifier && distance >= 64 &&
        (isHorizontal || (origin.open && origin.dragging))) drawer(!origin.open);
  }, {passive: true});
  workspace.addEventListener("touchcancel", reset, {passive: true});
  narrowLayout.addEventListener("change", reset);
}

function renderFilters() {
  if (narrowLayout.matches) { renderDeviceTabs(); return; }
  $("filters").hidden = true;
}

function selectTargetProvider(next) {
  if (teamEngineLocked(view)) return;
  view.targetProviderSelected = true;
  const current = activeTargetProvider(view);
  if (current === next) return;
  view.targetProvider = next;
  view.previewModelChange = true;
  if (isNewView(view) && !view.busy) {
    provider = next;
    view.provider = next;
  }
  if (next !== "codex") view.collaborationMode = null;
  restoreModelPreference(view, true, isNewView(view) ? readNewSessionDefaults().configs[next] : null);
  restoreSessionSpeed(view);
  restorePermissionMode(view);
  renderHeader();
  if (isNewView(view)) renderDestinations();
  renderControls();
  loadModels(next);
}

const emptyWorkspaceData = {projects: [], conversations: [], error: "", projectsLoaded: false, archiveLoaded: false};
let workspaceData = emptyWorkspaceData;
let sidebarArchived = false;

function workspaceListLoaded() {
  return sidebarArchived ? workspaceData.archiveLoaded : workspaceData.projectsLoaded;
}

const pendingPins = new Map();

function sidebarPinned(kind, record) {
  return pendingPins.get(`${kind}/${record?.id}`)?.pinned ?? Boolean(record?.pinned);
}

function isConversationPinned(id) {
  const record = workspaceData.conversations.find(conv => conv.id === id)
    ?? (view.sessionId === id ? view.data : null);
  return sidebarPinned("conversations", record ?? {id});
}

function setSidebarPin(kind, id, pinned) {
  const key = `${kind}/${id}`;
  const pending = pendingPins.get(key);
  if (pending) {
    pending.pinned = pinned;
    renderSidebar();
    return;
  }
  const change = {pinned};
  pendingPins.set(key, change);
  renderSidebar();
  void saveSidebarPin(kind, id, key, change);
}

async function saveSidebarPin(kind, id, key, change) {
  while (pendingPins.get(key) === change) {
    const pinned = change.pinned;
    let failed = false;
    try {
      const saved = await api(`/${kind}/${encodeURIComponent(id)}`, {pinned}, {method: "PATCH", quiet: true, keepalive: true});
      if (pendingPins.get(key) !== change) return;
      if (saved?.id !== id || typeof saved.pinned !== "boolean") throw new Error();
      workspaceData = {...workspaceData, [kind]: workspaceData[kind].map(row => row.id === id ? {...row, pinned: saved.pinned} : row)};
      if (kind === "conversations" && view.sessionId === id && view.data) view.data.pinned = saved.pinned;
    } catch {
      if (pendingPins.get(key) !== change) return;
      failed = true;
    }
    if (pinned !== change.pinned) continue;
    pendingPins.delete(key);
    if (failed) feedback("置顶操作失败");
    void refreshHistories();
  }
}

function normalizeConversation(conv) {
  if (!conv) return conv;
  const prov = conv.last_provider || conv.provider || "codex";
  const routingMode = conv.routing_mode || (conv.routing_enabled ? "group" : "inherit");
  const routingGroupId = conv.routing_group_id ?? null;
  return {
    ...conv,
    provider: prov,
    active_provider: prov,
    model: conv.last_model ?? conv.model ?? null,
    routing_enabled: routingMode === "group",
    routing_mode: routingMode,
    routing_group_id: routingGroupId,
    default_provider: conv.default_provider || prov,
    default_model: conv.default_model ?? conv.last_model ?? conv.model ?? null,
    updated: conv.updated_at ?? conv.updated ?? 0,
  };
}

function normalizeProject(project) {
  if (!project) return project;
  return {
    ...project,
    roots: project.roots || (project.root_path ? [project.root_path] : []),
    pinned: sidebarPinned("projects", project),
  };
}

function sessionListing(archived = false) {
  const rows = workspaceData.conversations.filter(conv => Boolean(conv.archived) === archived && !helperUI.ownsSession(conv.id, conv.last_provider || conv.provider, conv.run_id))
    .map(conv => ({...normalizeConversation(conv), pinned: sidebarPinned("conversations", conv)}))
    .sort((a, b) => b.updated - a.updated);
  return {owners: new Map(), rows};
}

function listedSessions() {
  return sessionListing().rows;
}

function folderName(path) {
  return path?.split(/[\\/]/).filter(Boolean).at(-1) || "";
}

function nativeProjects(includeArchived = false) {
  return workspaceData.projects.filter(project => includeArchived || !project.archived).map(normalizeProject)
    .sort((a, b) => (b.updated_at ?? 0) - (a.updated_at ?? 0)
      || (a.name || "").localeCompare(b.name || "", undefined, {sensitivity: "base"}));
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

function openDraftDirectory() {
  if (!isNewView(view) || directoryDialog.open) return;
  closeComposerSettings();
  renderDestinations();
  directoryDialog.showModal();
}

function closeDraftDirectory() {
  closePicker();
  if (directoryDialog.open) directoryDialog.close();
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
  const projects = nativeProjects().filter(project => project.roots.length);
  const roots = new Set(projects.flatMap(project => project.roots));
  if (view.location.startsWith("project:") && !historyLoading &&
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
  $("session-list").setAttribute("aria-label", t(sidebarArchived ? "已归档" : "本机历史"));
  const {rows: sessions} = sessionListing(sidebarArchived);
  renderNativeSearch();
  const mobile = narrowLayout.matches;
  const query = $("session-search").value.trim().toLowerCase();
  const sessionKey = session => attentionKey(session.provider, session.id, session.pendingRun?.id);
  const runningBySession = new Map();
  for (const task of running) {
    if (helperUI.ownsSession(convIdOf(task), task.provider, task.id)) continue;
    const key = attentionKey(task.provider, convIdOf(task), task.id);
    runningBySession.set(key, task);
  }
  const listedIds = new Set(workspaceData.conversations.map(session => session.id));
  if (!sidebarArchived) {
    for (const target of localConversations.values()) {
      if (!target.workspaceConfirmed && !listedIds.has(target.sessionId) && !helperUI.ownsSession(target.sessionId, target.provider, target.run)) {
        sessions.unshift({...target.localSession, id: target.sessionId, localTarget: target,
          pinned: target.sessionId ? isConversationPinned(target.sessionId) : false});
      }
    }
  }
  const inventoryKeys = new Set(sessions.filter(session => session.id || session.pendingRun).map(sessionKey));
  const sidebarAttention = new Map([...attention].filter(([, item]) => !isMemberAttention(item)));
  const summarizeTeam = session => helperUI.teamInfo(session.provider, session.id,
    runningBySession.get(sessionKey(session))?.id || session.pendingRun?.id);
  const otherAttention = sidebarArchived ? [] : [...sidebarAttention].filter(([key, item]) =>
    !listedIds.has(convIdOf(item)) && !inventoryKeys.has(key) && !runningBySession.has(key) &&
    (!query || item.title.toLowerCase().includes(query)));
  const catalog = nativeProjects(sidebarArchived);
  const native = new Map(catalog.map(project => [project.id, project]));
  const errors = workspaceData.error ? [t(workspaceData.error)] : [];
  const projects = new Map();
  if (!sidebarArchived) {
    for (const project of catalog) {
      projects.set("project:" + project.id, {project, path: project.roots[0] || "", rows: []});
    }
    for (const [key, task] of runningBySession) {
      if (!inventoryKeys.has(key) && !listedIds.has(convIdOf(task))) {
        const id = convIdOf(task);
        sessions.push(normalizeConversation({id, provider: task.provider, pinned: id ? isConversationPinned(id) : false,
          title: task.title, project_id: task.project_id, cwd: task.cwd || "", pendingRun: task}));
      }
    }
  }
  for (const session of sessions) {
    const project = native.get(session.project_id);
    if (query && ![session.title, session.cwd, project?.name, summarizeTeam(session)?.name, engines[session.provider]?.label,
      ...(session.linked_providers || []).map(id => engines[id]?.label)]
      .some(text => text?.toLowerCase().includes(query))) continue;
    const path = project?.roots[0] || session.cwd || "";
    const key = project ? "project:" + project.id : "folder:" + path;
    if (!projects.has(key)) projects.set(key, {project, path, rows: []});
    projects.get(key).rows.push(session);
  }
  if (query) {
    for (const [key, group] of [...projects]) {
      if (!group.rows.length && !group.project?.name?.toLowerCase().includes(query) && !group.path.toLowerCase().includes(query)) {
        projects.delete(key);
      }
    }
  }
  const empty = !projects.size && !otherAttention.length;
  const loadingInitialList = historyLoading && !workspaceListLoaded();
  $("inventory-loading").hidden = !loadingInitialList || !empty || errors.length > 0;
  notice($("inventory-notice"), errors[0] || (empty && !loadingInitialList &&
    (query ? "没有匹配的项目或会话" : sidebarArchived ? "暂无归档会话" : "暂无本机项目或会话")));
  const names = new Map();
  for (const {project, path} of projects.values()) {
    const name = project?.name || folderName(path);
    if (!names.has(name)) names.set(name, new Map());
    const paths = names.get(name);
    paths.set(path, (paths.get(path) || 0) + 1);
  }
  const projectEntries = [...projects];
  const pinnedProjects = projectEntries.filter(([, group]) => group.project?.pinned);
  const otherProjects = projectEntries.filter(([, group]) => !group.project?.pinned);
  const groups = [...pinnedProjects, ...otherProjects].map(([key, {project, path, rows}], index) => {
    const expansionKey = sidebarArchived ? "archive:" + key : key;
    const name = project?.name || folderName(path);
    const paths = names.get(name);
    const kind = paths.get(path) > 1 ? t(project ? (mobile ? "项目" : "Codex 项目") : "目录会话") : "";
    const description = [kind, path].filter(Boolean).join(" · ");
    const current = session => session.localTarget === view ||
      (session.id ? bySession(session, view) : Boolean(session.pendingRun && session.pendingRun.id === view.run));
    const active = rows.some(current);
    const expanded = projectsOpen.get(expansionKey) ?? (index === 0 || project?.pinned || active || Boolean(query));
    const statuses = [...new Set(rows.flatMap(session => attentionMarksFor(sidebarAttention.get(sessionKey(session)))))];
    const teamSummaries = rows.map(summarizeTeam).filter(Boolean);
    const teamNames = expanded ? [] : [...new Set(teamSummaries.map(team => team.name))];
    const teamAttention = !expanded && teamSummaries.some(team => team.attention);
    const hasRunning = !expanded && (rows.some(session => session.localTarget?.sending || runningBySession.has(sessionKey(session)))
      || teamSummaries.some(team => team.running));
    const group = element("section", "", "project");
    const list = element("div", "", "project-sessions");
    list.id = "project-sessions-" + index;
    list.hidden = !expanded;
    const projectTitle = name || path || t("会话");
    const header = button("", "project-heading", () => {
      projectsOpen.set(expansionKey, list.hidden);
      renderSidebar();
      $(list.id)?.previousElementSibling?.querySelector(".project-heading")?.focus({preventScroll: true});
    });
    header.title = path;
    header.setAttribute("aria-expanded", String(expanded));
    header.setAttribute("aria-controls", list.id);
    if (project?.pinned || (!expanded && (statuses.length || hasRunning || teamNames.length))) {
      const labels = expanded ? [] : statuses.map(kind => t(attentionLabels[kind]));
      if (project?.pinned) labels.unshift(t("已置顶"));
      if (hasRunning) labels.push(t("正在运行"));
      if (teamAttention) labels.push(t("待处理"));
      header.setAttribute("aria-label", [projectTitle, rows.length, ...teamNames, ...labels].join(" · "));
    }
    const title = element("span", "", "project-title");
    const projectName = element("strong");
    projectName.append(element("span", projectTitle, "project-name"));
    title.append(projectName);
    if (name && (paths.size > 1 || kind)) {
      title.append(element("small", description, "project-path"));
    }
    const projectMeta = element("span", "", "project-meta");
    for (const teamName of teamNames) projectMeta.append(teamBadge(teamName));
    if (teamAttention) projectMeta.append(teamAttentionDot());
    if (statuses.length) projectMeta.append(attentionMarks(statuses));
    if (hasRunning) projectMeta.append(runningSpinner());
    projectMeta.append(element("span", String(rows.length), "project-count"));
    header.append(element("span", "", "chevron"));
    if (project?.pinned) header.append(sidebarPin("project-pin"));
    header.append(element("span", "", "folder-mark"), title, projectMeta);
    const pinnedRows = rows.filter(session => session.pinned);
    const otherRows = rows.filter(session => !session.pinned);
    list.append(...[...pinnedRows, ...otherRows].map(session => {
      const task = runningBySession.get(sessionKey(session));
      const team = summarizeTeam(session);
      const isRunning = Boolean(task || team?.running);
      const sending = Boolean(session.localTarget?.sending && !isRunning);
      const row = button("", isRunning || sending ? "session running" : "session", () => {
        projectsOpen.set(expansionKey, true);
        if (session.localTarget) openLocalConversation(session.localTarget, task);
        else if (session.pendingRun) openRunning(session.pendingRun);
        else openSession(session, task);
      });
      row.setAttribute("aria-current", String(current(session)));
      row.title = session.title + "\n" + session.cwd;
      const copy = element("span", "", "session-copy");
      const date = session.updated
        ? new Date(session.updated * 1000).toLocaleDateString(language, {timeZone, month: "short", day: "numeric"}) : "";
      const providerIDs = sessionProviders(session);
      const engineLabel = providerIDs.map(id => engines[id]?.label || id).join(" · ");
      const subtitle = [engineLabel, date].filter(Boolean).join(" · ");
      const sessionTitle = element("strong");
      if (session.pinned) sessionTitle.append(sidebarPin("session-pin"));
      sessionTitle.append(element("span", session.title, "session-title"));
      copy.append(sessionTitle);
      const details = element("small", "", "session-subtitle");
      details.append(providerMarks(providerIDs));
      if (date) details.append(element("span", date, "session-date"));
      copy.append(details);
      const meta = element("span", "", "session-meta");
      meta.append(attentionMarks([]));
      if (team) details.append(teamBadge(team.name));
      if (team?.attention) meta.append(teamAttentionDot());
      if (isRunning || sending) meta.append(runningSpinner());
      row.append(copy, meta);
      const status = sidebarAttention.get(sessionKey(session));
      updateSessionRowStatus(row, session.title, subtitle, status, isRunning, sending, team);
      return row;
    }));
    const heading = element("div", "", "project-bar");
    heading.append(header);
    if (path && !sidebarArchived) {
      const newChat = button("", "project-new", () => {
        projectsOpen.set(key, true);
        startNew(activeTargetProvider(view), project?.roots[0] || path, project?.id);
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
    if (project?.id && !sidebarArchived) {
      const actions = element("details", "", "project-actions");
      actions.setAttribute("name", "sidebar-project-actions");
      const trigger = element("summary", "", "project-new");
      trigger.setAttribute("aria-label", t("项目操作"));
      const marks = element("span", "⋯", "more-mark");
      marks.setAttribute("aria-hidden", "true");
      trigger.append(marks);
      const pin = button(t(project.pinned ? "取消置顶" : "置顶项目"), "project-pin-action", () => {
        actions.open = false;
        setSidebarPin("projects", project.id, !sidebarPinned("projects", project));
      });
      actions.append(trigger, pin);
      heading.append(actions);
    }
    group.append(heading, list);
    return group;
  });
  $("session-list").replaceChildren(...groups);
  const attentionRows = otherAttention.map(([key, item]) => {
    const itemConv = convIdOf(item);
    const current = itemConv ? itemConv === view.sessionId : item.run_id === view.attentionRun;
    return [key, [item, current, mobile], () => {
      const row = button("", "session", () => openAttention(item));
      const copy = element("span", "", "session-copy");
      const engine = engines[item.provider]?.label || item.provider;
      copy.append(element("strong", item.title));
      const details = element("small", "", "session-subtitle");
      details.append(providerMarks([item.provider]));
      copy.append(details);
      const meta = element("span", "", "session-meta");
      meta.append(attentionMarks([]));
      row.append(copy, meta);
      row.setAttribute("aria-current", String(current));
      const team = helperUI.teamInfo(item.provider, itemConv, item.run_id);
      if (team) details.append(teamBadge(team.name));
      if (team?.attention) meta.append(teamAttentionDot());
      if (team?.running) meta.append(runningSpinner());
      updateSessionRowStatus(row, item.title, engine, item, Boolean(team?.running), false, team);
      return row;
    }];
  });
  renderList(attentionList, attentionRows);
  syncRunningSpinners();
  if (!view.sessionId && !view.run) {
    renderDestinations();
    renderHeader();
    renderControls();
  }
}

function preserveArchivedRows(rows, cached) {
  const returnedIds = new Set(rows.map(row => row.id));
  return rows.concat(cached.filter(row => row.archived && !returnedIds.has(row.id)));
}

async function refreshHistories(manual = false) {
  if (!paired) return;
  const epoch = ++inventoryEpoch;
  const includeArchived = sidebarArchived;
  historyLoading = true;
  if (workspaceData.error) workspaceData = {...workspaceData, error: ""};
  $("refresh").disabled = true;
  $("refresh").classList.toggle("is-spinning", manual && workspaceListLoaded());
  renderSidebar();
  let updated = false;
  try {
    const data = await api(includeArchived ? "/workspace?archived=true" : "/workspace");
    if (epoch === inventoryEpoch) {
      const projects = data.projects || [];
      const conversations = data.conversations || [];
      if (Array.isArray(data.available_engines)) {
        availableEngines = data.available_engines.filter(id => providers.includes(id));
        if (availableEngines.length && isNewView(view) && !view.targetProviderSelected && !availableEngines.includes(view.targetProvider)) {
          view.targetProvider = availableEngines[0];
          view.provider = availableEngines[0];
        }
      }
      workspaceData = {
        projects: includeArchived ? projects : preserveArchivedRows(projects, workspaceData.projects),
        conversations: includeArchived ? conversations : preserveArchivedRows(conversations, workspaceData.conversations),
        error: "",
        projectsLoaded: true,
        archiveLoaded: includeArchived || workspaceData.archiveLoaded,
      };
      updated = true;
      releaseConfirmedLocalConversations();
      if (view.sessionId && !view.busy) {
        const conv = conversations.find(item => item.id === view.sessionId);
        if (conv && (conv.title !== view.data?.title || Boolean(conv.archived) !== Boolean(view.data?.archived))) {
          view.data = normalizeConversation(conv);
          renderHeader();
        }
      }
    }
  } catch (problem) {
    if (epoch === inventoryEpoch) {
      if (problem.status === 403) workspaceData = emptyWorkspaceData;
      if (manual || !workspaceListLoaded()) {
        workspaceData = {...workspaceData, error: problem.message};
      }
    }
  }
  if (epoch === inventoryEpoch) {
    historyLoading = false;
    $("refresh").disabled = false;
    $("refresh").classList.remove("is-spinning");
    renderSidebar();
    if (updated) {
      renderModels();
      renderDefaultModelSettings();
      usageUI.onAvailableEnginesChanged();
    }
    if (updated && !$("search-results").hidden) void searchNativeMessages();
  }
}

function applySessionChange(target, updated) {
  const id = target.sessionId;
  const conversations = workspaceData.conversations.filter(conv => conv.id !== id);
  if (updated) conversations.push(updated);
  workspaceData = {...workspaceData, conversations};
  if (!updated || updated.archived) {
    ++attentionVersion;
    attention.delete(attentionKey(target.provider, id));
  }
  if (!updated) {
    forgetHistory(target);
    markMissingReference(id);
    const parked = parkedComposerDrafts.get(id);
    if (parked) clearFiles(parked);
    parkedComposerDrafts.delete(id);
    for (const [key, local] of localConversations) {
      if (local.sessionId === id) {
        clearFiles(local);
        localConversations.delete(key);
      }
    }
  }
}

function startNew(engine, path = null, projectId = null, restored = null) {
  closeComposerSettings();
  leaveConversation();
  const defaults = restored ? null : readNewSessionDefaults();
  provider = defaults?.engine ?? engine;
  const configured = defaults?.configs[provider];
  view = emptyView(provider);
  if (welcomeGreetings.includes(restored?.greeting)) view.greeting = restored.greeting;
  if (restored?.modelSelection) Object.assign(view, restored.modelSelection);
  else restoreModelPreference(view, Boolean(configured), configured);
  restorePermissionMode(view);
  view.cwd = path ?? (localStorage.getItem(folderKey) || "");
  const lastProject = path === null ? localStorage.getItem(projectKey) : null;
  if (projectId || lastProject) view.location = "project:" + (projectId || lastProject);
  $("directory").value = "";
  $("prompt").value = "";
  notice(composerNotice, "");
  drawer(false);
  paint();
  conversation.scrollTop = 0;
  loadModels(provider);
}

function startNewFromCurrent() {
  const current = view.data || view.localSession;
  if (current) startNew(view.provider, current.cwd, current.project_id);
  else startNew(view.provider);
}

function rememberLocalConversation(target, entry, directory, projectId) {
  if (target.sessionId || target.run || target.localSession) return;
  const owners = nativeProjects().filter(project => project.roots.includes(directory));
  const project = projectId || (owners.length === 1 ? owners[0].id : null);
  target.localSession = {
    title: [...(entry.prompt || entry.draft.files[0]?.file.name || entry.draft.references?.[0]?.title || "")].slice(0, 120).join(""),
    provider: entry.targetProvider, cwd: directory, project_id: project,
    updated: Math.floor(Date.now() / 1000), editor: "",
  };
  localConversations.set(target.draftId, target);
}

function releaseConfirmedLocalConversations(leaving = null) {
  if (!localConversations.size) return;
  const confirmed = new Set(workspaceData.conversations.map(session => session.id));
  for (const [id, target] of localConversations) {
    if (confirmed.has(target.sessionId)) target.workspaceConfirmed = true;
    if ((target !== view || target === leaving) && !target.sending && !target.withdrawing &&
        !target.localSession.editor && !target.files.length && !target.references.length && !target.otherDrafts.length &&
        target.workspaceConfirmed) {
      localConversations.delete(id);
    }
  }
}

function leaveConversation(preserveDraft = false) {
  closeDraftDirectory();
  if (referenceDialog.open) referenceDialog.close();
  if (!helperUI.ownsSession(view.sessionId, view.provider, view.run)) rememberVisibleRun(view);
  stopWatchingRun();
  if (localConversations.has(view.draftId)) {
    view.localSession.editor = $("prompt").value;
    releaseConfirmedLocalConversations(view);
  } else if (view.sessionId && !missingReferences.has(view.sessionId) &&
    (preserveDraft || view.references.length || view.otherDrafts.some(draft => draft.references?.length))) {
    const text = $("prompt").value;
    if (text.trim() || view.files.length || view.references.length || view.otherDrafts.length) {
      parkedComposerDrafts.set(view.sessionId, {
        text, files: view.files, references: view.references, otherDrafts: view.otherDrafts,
        withdrawn: view.editingWithdrawn,
      });
    }
  } else {
    clearFiles(view);
  }
}

function openLocalConversation(target, task = null, session = null, preserveDraft = false) {
  closeComposerSettings();
  if (view !== target) {
    leaveConversation(preserveDraft);
    view = target;
    provider = target.provider;
    $("prompt").value = target.localSession.editor;
  }
  if (session) target.data = session;
  if (task && target.run !== task.id) followActiveRun(target, task);
  if (finishedRuns.has(target.run)) {
    target.run = null;
    target.busy = false;
  }
  notice(composerNotice, "");
  drawer(false);
  const history = target.sessionId ? openSessionHistory(target) : null;
  paint();
  readOpenedAttention(target, history);
  if (target.run) watchRun(target);
  return history;
}

async function openSession(session, task = null, preserveDraft = false) {
  const local = [...localConversations.values()].find(target => target.sessionId === session.id);
  if (local) return openLocalConversation(local, task, session, preserveDraft);
  closeComposerSettings();
  leaveConversation(preserveDraft);
  provider = session.provider;
  if (finishedRuns.has(task?.id)) task = null;
  const routingMode = session.routing_mode || (session.routing_enabled ? "group" : "inherit");
  const routingGroupId = session.routing_group_id ?? null;
  const initialTarget = task?.routing?.default_provider || task?.active_provider || task?.provider || session.default_provider || provider;
  view = {...emptyView(provider), targetProvider: initialTarget, routingMode, routingGroupId, sessionId: session.id, data: session, historyOpening: true,
    run: task?.id || null, runModel: task?.model ?? null, runProvider: task?.active_provider ?? null, busy: Boolean(task)};
  const target = view;
  restoreRecentHistory(target);
  restoreSessionSpeed(target);
  restorePermissionMode(target);
  const parked = parkedComposerDrafts.get(session.id);
  if (parked) {
    parkedComposerDrafts.delete(session.id);
    target.files = parked.files;
    target.references = parked.references;
    target.otherDrafts = parked.otherDrafts;
    target.editingWithdrawn = parked.withdrawn;
  }
  $("prompt").value = parked?.text || "";
  notice(composerNotice, "");
  drawer(false);
  const history = openSessionHistory(target);
  paint();
  readOpenedAttention(target, history);
  loadModels(initialTarget);
  if (target.run) watchRun(target);
  await history;
  return target;
}

function openAttention(item) {
  const convId = convIdOf(item);
  if (convId) {
    const existing = listedSessions().find(s => s.id === convId);
    return openSession(existing || normalizeConversation({last_provider: item.provider, id: convId, title: item.title, cwd: ""}));
  }
  closeComposerSettings();
  leaveConversation();
  provider = item.provider;
  view = {...emptyView(provider), attentionRun: item.run_id, title: item.title};
  $("prompt").value = "";
  notice(composerNotice, "");
  drawer(false);
  paint();
  readOpenedAttention(view);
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
  target.historyRevision = target.historyModel = target.historyEffort = null;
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
    const result = await api("/conversations/" + encodeURIComponent(target.sessionId) + query);
    if (view !== target || epoch !== target.historyEpoch) return;
    const session = normalizeConversation(result.conversation);
    const previousEngine = activeTargetProvider(target);
    const previousPermission = permissionTarget(target).conversation_id;
    changed = session.model !== target.data?.model || session.title !== target.data?.title;
    target.provider = session.provider;
    provider = session.provider;
    target.data = session;
    target.routingMode = session.routing_mode || (session.routing_enabled ? "group" : "inherit");
    target.routingGroupId = session.routing_group_id ?? null;
    if (target.historyOpening && !target.targetProviderSelected && !teamEngineLocked(target)) {
      target.targetProvider = result.active?.routing?.default_provider || result.active?.provider || session.default_provider;
    }
    if (previousEngine !== activeTargetProvider(target)) {
      if (!target.targetProviderSelected) restoreSessionSpeed(target);
      loadModels(activeTargetProvider(target));
    }
    if (previousEngine !== activeTargetProvider(target) || previousPermission !== permissionTarget(target).conversation_id) {
      restorePermissionMode(target);
    }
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
      const recorded = snapshot => snapshot.status === "unavailable"
        ? hasRecoveredReply(snapshot, messages)
        : appearsInHistory(snapshot, messages.slice(target.messages.length));
      if (warning === "Claude Code 的原始会话文件已经移动或清理") {
        invalidateHistory(target);
        target.warning = warning;
      } else if (available && (!afterRun || recorded(afterRun))) {
        target.earlierRuns = target.earlierRuns.filter(snapshot => !recorded(snapshot));
        restoreHistory(target, history);
        if (target.attentionReply?.snapshot && appearsInHistory(target.attentionReply.snapshot, messages)) {
          target.attentionReply = null;
        }
        if (afterRun) {
          if (afterRun.status === "unavailable") target.readableReply = afterRun.id;
          target.finishedTurnElapsed = afterRun.turn_elapsed_ms;
          target.snapshot = null;
          target.runModel = null;
        }
        if (messages.length || revision || target.historyAgents?.length) {
          if (!helperUI.ownsSession(target.sessionId, target.provider, target.run)) {
            saveHistory(target, {...history, agents: target.historyAgents ?? undefined});
          }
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

function matchesRunPrompt(entry, prompt) {
  if (entry.role !== "user") return false;
  const text = entry.text.trim();
  return text === prompt.prompt || (prompt.images?.length && text.replace(/(?:\n?\[图片\])+$/, "").trim() === prompt.prompt);
}

function lastSavedRunReply(snapshot, messages) {
  const prompt = snapshot.follow_ups?.filter(entry => entry.delivery === "sent").at(-1) || snapshot;
  const start = messages.findLastIndex(entry => matchesRunPrompt(entry, prompt));
  if (start < 0) return null;
  let reply = null;
  for (let i = start + 1; i < messages.length && messages[i].role !== "user"; i++) {
    const entry = messages[i];
    if (entry.role === "assistant" && entry.text.trim()) {
      reply = {turn: entry.turn_id ?? i, text: entry.text};
    }
  }
  return reply;
}

function hasRecoveredReply(snapshot, messages) {
  // Final output may replace the entire streamed response. Compare with the
  // saved turn at expiration so an older, identically prompted turn cannot acknowledge this one.
  const reply = lastSavedRunReply(snapshot, messages);
  const previous = snapshot.previousSavedReply;
  return reply && (reply.turn !== previous?.turn || reply.text !== previous?.text);
}

function appearsInHistory(snapshot, messages) {
  const followUps = snapshot.follow_ups || [];
  if (followUps.some(entry => entry.delivery !== "sent")) return false;
  const prompts = [snapshot, ...followUps];
  let next = 0;
  for (const entry of messages) {
    const prompt = prompts[next];
    if (prompt && matchesRunPrompt(entry, prompt)) next++;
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
  const cid = convIdOf(task);
  const start = outgoingMessages.get(task.client_message_id);
  const local = start && localConversations.get(start.draftId);
  if (local) {
    followSubmittedRun(start, task);
    openLocalConversation(local, task);
    return;
  }
  const known = cid && listedSessions().find(session => session.id === cid);
  if (known) {
    openSession(known, task);
    return;
  }
  closeComposerSettings();
  leaveConversation();
  const initialTarget = task.routing?.default_provider || task.provider;
  view = {...emptyView(task.provider), targetProvider: initialTarget, sessionId: cid, run: task.id, runModel: task.model ?? null,
    runProvider: task.provider ?? null, historyOpening: Boolean(cid), busy: true, title: task.title};
  const target = view;
  restoreRecentHistory(target);
  if (!target.sessionId) {
    const starting = outgoingFor(target).find(entry => !entry.followUp && entry.targetProvider === initialTarget);
    if (!target.effort && starting?.options.reasoning_effort && starting.options.model) {
      target.model = starting.options.model;
      target.effort = starting.options.reasoning_effort;
    }
    if (!target.fastModel && typeof starting?.options.fast_mode === "boolean") {
      target.fast = starting.options.fast_mode;
      target.fastModel = starting.options.model;
    }
  }
  restoreSessionSpeed(target);
  restorePermissionMode(target);
  drawer(false);
  const history = target.sessionId ? openSessionHistory(target) : null;
  paint();
  readOpenedAttention(target, history);
  loadModels(initialTarget);
  watchRun(target);
}

const effortWave = createEffortWave({
  chatPage: $("chat-page"),
  getView: () => view,
  isNewView,
  reducedMotion,
});

const homePlayground = createHomePlayground({
  chatPage: $("chat-page"),
  getHome: () => chatHistoryVisible() && isNewView(view) && !view.sending ? view : null,
  nextGreeting() {
    view.greeting = nextWelcomeGreeting();
    setText($("welcome-greeting"), t(view.greeting));
  },
  effortWave,
  reducedMotion,
  panels: [...composerSettings.map(([, panel]) => panel), $("agent-popover")],
  t,
});

const thinkingFidget = createThinkingFidget({
  chatPage: $("chat-page"),
  getView: () => view,
  isNewView,
  reducedMotion,
});

// Session controls deliberately separate actions from per-draft configuration.
function renderHeader() {
  const isNew = isNewView(view);
  if (getSessionSurface() && getSessionSurface().target !== view) closeSessionSurfaces(false, true);
  if (getSessionSurface()?.pending) $("session-more").disabled = true;
  else $("session-more").disabled = false;
  $("session-more").hidden = !view.sessionId;
  const title = view.run ? view.title : view.data?.title || view.title || view.localSession?.title;
  setText($("chat-title"), isNew ? "Naro" : title || view.data?.title || t("未命名会话"));
  const projectId = view.data?.project_id || (view.location.startsWith("project:") ? view.location.slice(8) : null);
  const path = view.data?.cwd || view.cwd;
  const catalog = nativeProjects();
  const project = projectId ? catalog.find(project => project.id === projectId) :
    view.provider === "codex" ? projectsByRoot(catalog).get(path) : null;
  const projectName = project?.name || folderName(path);
  setText($("chat-path"), projectName);
  $("chat-path").hidden = !projectName;
  const engine = engines[activeTargetProvider(view)] ? activeTargetProvider(view) : view.provider;
  const activeProvider = $("active-provider");
  if (activeProvider.dataset.provider !== engine) {
    setText(activeProvider, engines[engine].label);
    setProviderLogo(activeProvider, engine);
    activeProvider.dataset.provider = engine;
  }
  $("chat-details").hidden = isNew;
  $("new-view").hidden = !isNew;
  if (isNew && paired) {
    view.greeting ??= nextWelcomeGreeting();
    setText($("welcome-greeting"), t(view.greeting));
  } else if (!isNew) closeDraftDirectory();
  effortWave.sync();
  homePlayground.sync();
  thinkingFidget.sync();
  if (typeof syncGitCwd === "function") syncGitCwd();
}

function wakeMembers() {
  const snapshot = helperUI.currentTeam()?.snapshot;
  return new Map((snapshot?.dispatches || []).filter(dispatch => !dispatch.cleared && dispatch.member_name)
    .map(dispatch => [dispatch.id, dispatch.member_name]));
}

function teamWakeCard(text, key, previous) {
  const {reports, unlocked} = parseTeamWake(text, wakeMembers());
  const card = disclosure("team-wake-card", key, "", previous?.open ?? false);
  const summary = card.firstElementChild;
  function heading(report, className) {
    const line = element("span", "", className);
    const status = element("span", t(report.stateLabel), "team-status");
    status.dataset.status = report.status;
    line.append(status, element("span", [report.member, report.title].filter(Boolean).join(" · ")));
    if (report.files.length) line.append(element("small", t("已更改 {count} 个文件", {count: report.files.length})));
    return line;
  }
  const title = element("span", "", "team-wake-title");
  title.append(element("strong", t("成员汇报 → Master")), element("small", t("{count} 条汇报", {count: reports.length})));
  summary.append(title);
  if (reports.length) summary.append(heading(reports[0], "team-wake-preview"));
  if (unlocked.length) summary.append(element("span", t("已解锁：{tasks}", {tasks: unlocked.join(" · ")}), "team-wake-unlocked"));
  const details = element("div", "", "team-wake-details");
  for (const report of reports) {
    const item = element("section", "", "team-wake-item");
    item.append(heading(report, "team-wake-heading"));
    if (report.body) item.append(element("div", report.body, "team-wake-body"));
    if (report.branch) item.append(element("small", t("Worktree 分支：{branch}", {branch: report.branch})));
    if (report.files.length) {
      const files = element("ul", "", "team-wake-files");
      for (const path of report.files) {
        const file = element("li");
        file.append(element("code", path));
        files.append(file);
      }
      item.append(files);
    }
    details.append(item);
  }
  card.append(details);
  return card;
}

function masterInstructionCard({label, title, taskId, body, rework}, key, previous) {
  const card = disclosure("team-instruction-card", key, "", previous?.open ?? false);
  if (rework) card.classList.add("team-instruction-rework");
  if (title !== undefined) card.dataset.taskTitle = title;
  if (taskId) card.dataset.taskId = taskId;
  const heading = element("span", "", "team-instruction-heading");
  heading.append(element("strong", t(label)), element("small", t("Master → 成员")));
  card.firstElementChild.append(heading);
  if (title) card.firstElementChild.append(element("span", title, "team-instruction-title"));
  if (body) card.append(element("div", body, "team-instruction-body"));
  return card;
}

function message(role, text, {rendered, work, key, running = false, attachments, local_files: localFiles, conversation_references: references, delivery,
  includeNotes = true, relatedAgents, streamingText = false} = {},
  row = element("article", "", "message " + role)) {
  if (isTeamWake(role, text)) {
    const wake = row.classList.contains("team-wake") ? row : element("article", "", "message team-wake");
    renderList(wake, [["report", [text, [...wakeMembers()]], previous => teamWakeCard(text, key || "wake", previous)]]);
    return wake;
  }
  const instruction = parseMasterInstruction(role, text);
  if (instruction) {
    const system = row.classList.contains("team-instruction") ? row : element("article", "", "message team-instruction");
    renderList(system, [["instruction", instruction, previous => masterInstructionCard(instruction, key || "instruction", previous)]]);
    return system;
  }
  if (row.matches(".team-wake, .team-instruction")) row = element("article", "", "message " + role);
  const parts = [];
  if (role !== "assistant") {
    const display = text.trimEnd();
    const sending = delivery?.label === "发送中";
    const bubbleDelivery = sending ? null : delivery;
    if (attachments?.length) parts.push(["images", attachments, () => sentImages(attachments)]);
    if (localFiles?.length) parts.push(["files", localFiles, () => sentFiles(localFiles)]);
    if (references?.length) parts.push(["references", [references, language], () => sentReferences(references)]);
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
    const references = (rendered?.references || []).filter(reference => {
      if (reference.offset < start || reference.offset >= end || typeof reference.source !== "string") return false;
      const stop = reference.offset + [...reference.source].length;
      return stop <= end && characters.slice(reference.offset, stop).join("") === reference.source;
    });
    parts.push(["body:" + start, [content, html, references], () => renderedMarkup(content, html, references)]);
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

function isEditWorkStep(step) {
  return step.kind === "tool" && Boolean(step.text?.startsWith("已编辑"));
}

function visibleWorkStep(step) {
  if (step.kind === "note") return false;
  if (thinkingWorkStep(step)) return Boolean(step.text?.trim());
  return Boolean(step.text) || step.status === "running";
}

function workBottomDistance(list) {
  return list.scrollHeight - list.clientHeight - list.scrollTop;
}

function workSteps(steps, html, key, running, previous) {
  const current = steps.findLast(step => step.status === "running");
  const onlyCommands = steps.every(step => step.kind === "command");
  const edited = steps.some(isEditWorkStep);
  const hasCommand = steps.some(step => step.kind === "command");
  const runningLabels = {command: "正在运行命令", tool: "正在使用工具", reasoning: "正在思考", thinking: "正在思考"};
  const label = runningLabels[current?.kind] || (edited && hasCommand ? "编辑了文件运行了命令" : edited && steps.every(s => s.kind === "tool") ? "编辑了文件" : onlyCommands ? "运行了命令" : steps.every(thinkingWorkStep) ? "思考" : "工作过程");
  const panel = previous || disclosure("turn-work", key + ":work", "", false);
  const summary = panel.firstElementChild;
  const list = previous ? panel.querySelector(".turn-steps") : element("ol", "", "turn-steps");
  const followThinking = Boolean(current && thinkingWorkStep(current));
  const height = list.scrollHeight;
  const distance = workBottomDistance(list);
  const jump = previous ? panel.querySelector(".work-scroll-to-bottom") : button("", "work-scroll-to-bottom", () => {
    list.scrollTop = list.scrollHeight;
  });
  const updateJump = () => {
    jump.hidden = panel.dataset.followThinking !== "true" || !panel.open || workBottomDistance(list) <= 1;
  };
  if (!previous) {
    const body = element("div", "", "work-steps-body");
    body.append(list, jump);
    panel.append(body);
    summary.append(element("span", "", "work-label"), element("span", "", "work-count"));
    summary.addEventListener("click", () => {
      if (narrowLayout.matches && !panel.open) view.followLatest = false;
    });
    list.addEventListener("scroll", updateJump);
    panel.addEventListener("toggle", () => {
      if (panel.open && panel.dataset.followThinking === "true") list.scrollTop = list.scrollHeight;
      updateJump();
    });
  }
  setText(summary.querySelector(".work-label"), t(label));
  panel.dataset.state = current ? "running" : "idle";
  panel.dataset.followThinking = String(followThinking);
  jump.title = t("回到底部");
  jump.setAttribute("aria-label", jump.title);
  const count = summary.querySelector(".work-count");
  count.hidden = steps.length < 2;
  setText(count, count.hidden ? "" : t("{count} 项", {count: steps.length}));
  renderList(list, steps.map((step, index) => [step.id, [step, html[index]], previous => {
    const item = previous || element("li", "", "work-step");
    item.dataset.kind = step.kind;
    item.dataset.status = step.status || "";
    const parts = [];
    if (step.text) {
      if (thinkingWorkStep(step)) {
        const body = renderedMarkup(step.text, html[index]);
        body.classList.add("step-text");
        parts.push(body);
      } else {
        const line = step.text.split("\n").find(l => l.trim())?.trim() || "";
        const row = button("", "step-row", () => {
          item.dataset.open = item.dataset.open === "true" ? "false" : "true";
          row.setAttribute("aria-expanded", item.dataset.open);
        });
        row.setAttribute("aria-expanded", item.dataset.open === "true" ? "true" : "false");
        row.append(element("span", "", isEditWorkStep(step) ? "step-icon edit" : "step-icon"), element("code", line, "step-line"), element("span", "", "step-chevron"));
        const detail = element("div", "", "step-detail");
        const status = workStatuses[step.status];
        detail.append(
          element("div", isEditWorkStep(step) ? t("文件") : "Shell", "step-detail-title"),
          element("pre", isEditWorkStep(step) ? step.text : "$ " + step.text, "step-detail-text"),
          element("div", status ? t(status) + (step.exit_code ? " · " + step.exit_code : "") : "", "step-detail-status " + (step.status || "")),
        );
        parts.push(row, detail);
      }
    }
    item.replaceChildren(...parts);
    return item;
  }]));
  const follow = followThinking ? distance <= 1 : running && !narrowLayout.matches && distance < 16;
  if (panel.open && follow) {
    if (list.isConnected) {
      if (list.scrollHeight !== height) list.scrollTop = list.scrollHeight;
    } else requestAnimationFrame(() => {
      if (list.isConnected && panel.open) list.scrollTop = list.scrollHeight;
    });
  }
  updateJump();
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

function concreteModel(value) {
  const model = typeof value === "string" ? value.trim() : "";
  return model && model.toLowerCase() !== "default" ? model : null;
}

function modelChangeLabel(previous, next) {
  if (!previous) return "";
  if (!previous.model || !next.model || previous.model === next.model) return "";
  const name = ({provider, model}) =>
    models.get(provider)?.models.find(option => option.id === model)?.label?.trim() || model;
  return t("模型已从 {from} 切换为 {to}", {from: name(previous), to: name(next)});
}

function recordModelChange(timeline, rows, key, provider, model, routing) {
  const next = routing?.enabled
    ? {provider: routing.default_provider, model: concreteModel(routing.default_model)}
    : {provider, model: concreteModel(model)};
  const label = modelChangeLabel(timeline.last, next);
  if (next.model || timeline.last?.provider !== next.provider) timeline.last = next;
  if (label) rows.push(modelChangeRow(key, label));
}

function modelChangeRow(key, label) {
  return [key + ":model-change", label, () => {
    const row = element("div", "", "model-change");
    row.append(element("span", label));
    return row;
  }];
}

function routingMetaRow(key, routing) {
  const badge = routingUI?.formatRoutingBadge(routing);
  if (!badge) return null;
  return [key + ":routing", badge, () => {
    const row = element("div", "", "routing-meta" + (badge.isFallback ? " is-fallback" : ""));
    const label = element("span", badge.text, "routing-meta-label");
    label.dataset.providerMark = badge.provider;
    if (badge.title) label.title = badge.title;
    row.append(label);
    return row;
  }];
}

function renderMessages() {
  const area = $("messages");
  const opening = view.historyOpening && !view.historyLoaded && !view.snapshot;
  $("history-loading").hidden = !opening || Boolean(view.historyRestore);
  const preview = !opening && !view.messages.length && !view.busy && !view.snapshot ? view.data?.preview : "";
  notice($("history-notice"), view.warning || (preview && "原会话预览") || "");
  const session = `${view.provider}:${view.sessionId}`;
  const names = JSON.stringify([...wakeMembers()]);
  if (view.renderedHistory === view.messages && view.renderedHistoryAgents === view.historyAgents &&
    view.renderedHistorySession === session &&
    view.renderedPreview === preview && view.renderedLanguage === language && view.renderedWakeNames === names) return;
  view.renderedHistory = view.messages;
  view.renderedHistoryAgents = view.historyAgents;
  view.renderedPreview = preview;
  view.renderedLanguage = language;
  view.renderedHistorySession = session;
  view.renderedWakeNames = names;
  const catalog = agentCatalog([]);
  const timeline = {last: null};
  const rows = [];
  for (const [index, entry] of view.messages.entries()) {
    const key = `${session}:${entry.role}:${index}`;
    if (entry.role !== "assistant" || view.messages[index - 1]?.role !== "user") {
      const next = view.messages[index + 1];
      const reply = entry.role === "user" && next?.role === "assistant" ? next : null;
      const routing = reply?.routing || entry.routing;
      recordModelChange(timeline, rows, key, reply?.provider || entry.provider || view.provider,
        concreteModel(reply?.model) ?? entry.model, routing);
      const routingRow = routingMetaRow(key, routing);
      if (routingRow) rows.push(routingRow);
    }
    const relatedAgents = agentsIn([entry], catalog);
    rows.push([key, [entry, relatedAgents, isTeamWake(entry.role, entry.text) ? names : null], row => message(entry.role, entry.text,
      {...entry, key, relatedAgents}, row)]);
  }
  view.historyTailModel = timeline.last;
  if (preview) rows.push([session + ":preview", preview, () => message("user", preview)]);
  renderList(area, rows);
}

function renderRun() {
  renderRoutingView();
  thinkingFidget.sync();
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
  const key = snap ? JSON.stringify([snap.id, convIdOf(snap), snap.prompt, snap.output, snap.activity, snap.status, timing, snap.approval?.id, snap.error,
    snap.active_permission_mode?.id, snap.initial_provider, snap.initial_model, snap.initial_routing, snap.active_provider, snap.model, snap.reported_model,
    sent.map(entry => [entry.id, entry.prompt, entry.output, entry.provider, entry.model, entry.routing]), snap.replies, view.replyReveal?.end]) : "";
  const referencedAgents = snap?.replies ? agentsIn(snap.replies, catalog) : [];
  const preview = view.previewModelChange ? {provider: activeTargetProvider(view), model: concreteModel(selectedModel(view))} : null;
  const deliveryKey = JSON.stringify([language, key, earlier.map(run => run.id), starting, recovered?.token, failure,
    finishedElapsed, referencedAgents, undelivered, view.historyTailModel, preview, [...wakeMembers()],
    outgoing.map(entry => [entry.id, entry.label, entry.error])]);
  if (deliveryKey === liveKey) return;
  liveKey = deliveryKey;
  const area = $("live");
  const timeline = {last: view.historyTailModel};
  const rows = [];
  for (const run of earlier) {
    rows.push(...liveReplyRows(run, (run.follow_ups || []).filter(entry => entry.delivery === "sent"), [],
      agentCatalog(run.replies || []), timeline));
  }
  if (recovered?.snapshot) {
    const reply = recovered.snapshot;
    rows.push(...liveReplyRows(reply, (reply.follow_ups || []).filter(entry => entry.delivery === "sent"), [],
      agentCatalog(reply.replies || []), timeline));
  } else if (recovered) {
    rows.push(["completed:" + recovered.token, recovered.token,
      () => element("div", t("回复已完成，原会话未保存"), "notice")]);
  }
  if (snap) rows.push(...liveReplyRows(snap, sent, outgoing, catalog, timeline));
  if (Number.isFinite(finishedElapsed)) rows.push(runActivityRow("finished:activity", "", finishedElapsed, false));
  for (const entry of undelivered) {
    if (outgoing.some(local => local.runId === snap.id && local.serverId === entry.id)) continue;
    const delivery = {label: entry.delivery === "pending" ? "正在引导" : entry.mode === "steer" ? "发送未确认" : "发送失败", error: entry.error};
    rows.push([runPromptKey(snap.id, entry), [entry, delivery], row => runPrompt(snap.id, entry, row, delivery)]);
  }
  for (const entry of outgoing) {
    if (snap?.id === entry.runId && !entry.followUp) continue;
    const options = outgoingPrompt(entry);
    if (entry.label === "发送中") {
      const label = modelChangeLabel(timeline.last, {provider: entry.targetProvider, model: concreteModel(entry.options.model)});
      if (label) rows.push(modelChangeRow("outgoing:" + entry.id, label));
    }
    rows.push(["outgoing:" + entry.id, [entry.prompt, options], row => message("user", entry.prompt, options, row)]);
  }
  if (starting) rows.push(runActivityRow(view.run + ":activity", "正在回复", null, true));
  if (failure && (snap?.id !== failure.run_id || !convIdOf(snap) || !snap.error)) {
    rows.push(["failure:" + failure.run_id, failure, () => element("div", t(failure.message), "notice attention-error")]);
  }
  const previewLabel = preview && modelChangeLabel(timeline.last, preview);
  if (previewLabel) rows.push(modelChangeRow("selection", previewLabel));
  area.hidden = rows.length === 0;
  renderList(area, rows);
  syncRunningSpinners();
  refreshRunClock();
  scrollToLatest();
}

function runActivityRow(key, activity, elapsed, running) {
  const timing = Number.isFinite(elapsed) ? (running ? 0 : elapsed) : null;
  return [key, [activity, timing, running], row => {
    const status = row ?? element("div", "", "activity");
    if (!row) {
      const indicator = createRunIndicatorElement("activity-indicator");
      const body = element("div", "", "activity-body");
      const label = element("span", "", "activity-label");
      label.setAttribute("role", "status");
      body.append(label, element("span", "", "activity-elapsed"));
      status.append(indicator, body);
    }
    const [indicator, body] = status.children;
    const [label, timer] = body.children;
    indicator.hidden = !running;
    const translated = t(activity).replace(/\s+/g, " ").trim();
    label.hidden = !translated;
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

function liveReplyRows(snap, sent, outgoing, catalog, timeline) {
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
    const reply = byPrompt.get(id);
    if (id || snap.status !== "failed" || reply || snap.output || snap.draft || sent.length) {
      const engine = id ? entry.provider : snap.initial_provider || (!sent.length ? snap.active_provider : null);
      const initialModel = snap.initial_model ?? (!sent.length ? snap.reported_model ?? snap.model : null);
      const routing = reply?.routing || (id ? entry.routing : snap.initial_routing);
      recordModelChange(timeline, rows, key, reply?.provider || engine || snap.provider || view.provider,
        concreteModel(reply?.model) ?? (id ? entry.model : initialModel), routing);
      const routingRow = routingMetaRow(key, routing);
      if (routingRow) rows.push(routingRow);
    }
    const local = !id && failedStart ? outgoingPrompt(failedStart) : null;
    const names = isTeamWake("user", entry.prompt) ? [...wakeMembers()] : null;
    rows.push([runPromptKey(snap.id, entry), [entry.prompt, entry.images, entry.image_start, entry.local_files, entry.conversation_references, local, names], row =>
      local ? message("user", failedStart.prompt, local, row) : runPrompt(snap.id, entry, row)]);
    for (const step of notes.get(id) || []) {
      rows.push([`${key}:note:${step.id}`, step.text, () => markup(step.text)]);
    }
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
  if (snap.error && !(snap.status === "failed" && !convIdOf(snap))) {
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
    const entryCanSteer = canSteer && entryEngine === activeEngine && !entry.conversation_references?.length;
    return [key, [entry, running, entryCanSteer, view.sending, view.withdrawing], () => {
      const row = element("li", "", "queue-row");
      const content = element("div", "", "queue-content");
      const preview = element("div", entry.prompt.trim().replace(/\s+/g, " "), "queue-preview");
      preview.title = entry.prompt;
      const statusText = [engines[entryEngine]?.label, entry.model, t("队列中")].filter(Boolean).join(" · ");
      const status = element("div", statusText, "queue-status");
      setProviderLogo(status, entryEngine);
      content.append(preview, status);
      const attachments = runAttachments(snap.id, entry);
      if (attachments?.length) content.append(sentImages(attachments));
      if (entry.conversation_references?.length) content.append(sentReferences(entry.conversation_references));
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
      prompt: result.prompt, files, references: result.conversation_references || [], withdrawn: true,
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

function sentReferences(references) {
  const list = element("div", "", "sent-files sent-references");
  for (const reference of references) {
    const link = button("", "sent-file conversation-reference-link", () => openReferencedConversation(reference, link));
    link.dataset.referenceId = reference.id;
    link.disabled = missingReferences.has(reference.id);
    link.title = link.disabled ? t("引用的会话已删除或不可用。") : [reference.title, reference.device_name].filter(Boolean).join(" · ");
    link.setAttribute("aria-label", t("打开引用的会话 {name}", {name: reference.title}));
    const label = element("span", "", "reference-result-label");
    label.append(element("strong", reference.title || t("未命名会话")),
      element("small", link.disabled ? t("引用的会话已删除或不可用。") : reference.device_name || t("引用会话")));
    link.append(label, element("span", "↗", "reference-arrow"));
    link.lastElementChild.setAttribute("aria-hidden", "true");
    list.append(link);
  }
  return list;
}

function markMissingReference(id) {
  missingReferences.add(id);
  for (const link of document.querySelectorAll(".conversation-reference-link")) {
    if (link.dataset.referenceId === id) {
      link.disabled = true;
      link.title = t("引用的会话已删除或不可用。");
      setText(link.querySelector("small"), link.title);
    }
  }
}

async function referenceApi(scope, path, body) {
  const options = {scope, quiet: scope !== deviceScope};
  try {
    return await api(path, body, options);
  } catch (problem) {
    if (scope !== deviceScope && problem.status === 401 && await tryRenewAuthorizedClient(scope)) {
      return api(path, body, options);
    }
    throw problem;
  }
}

async function openReferencedConversation(reference, link) {
  const source = view;
  const scope = reference.device_id && reference.conversation_id ? `/devices/${reference.device_id}/` : deviceScope;
  const id = reference.conversation_id || reference.id;
  link.disabled = true;
  try {
    if (scope !== deviceScope && (!devicePrefix || !devicePath.test(scope))) throw new Error(t("请先连接来源设备。"));
    const result = await referenceApi(scope, "/conversation-references/" + encodeURIComponent(id));
    if (view !== source || !paired) return;
    const target = normalizeConversation(result);
    if (target.id !== id) throw new Error(t("引用的会话已删除或不可用。"));
    if (scope !== deviceScope) {
      await switchDevice(scope, "", id);
    } else if (target.id !== source.sessionId) {
      await openSession(target, running.find(run => convIdOf(run) === target.id), true);
    }
  } catch (problem) {
    if (problem.status === 404 || problem.status === 410) markMissingReference(reference.id);
    if (view === source) notice(composerNotice,
      missingReferences.has(reference.id) ? "引用的会话已删除或不可用。" : problem.message);
  } finally {
    link.disabled = missingReferences.has(reference.id);
  }
}

function renderReferencePicker() {
  const state = referencePicker;
  if (!state?.items || state.linking) return;
  const {target, scope} = state;
  const current = scope === deviceScope;
  const sourceId = current ? null : scope.slice(9, -1);
  const project = current ? target.data?.project_id || target.location?.match(/^project:(.+)$/)?.[1] : null;
  const query = $("conversation-reference-search").value.trim().toLowerCase();
  const candidates = state.items.filter(item => (!current || item.id !== target.sessionId) &&
    !target.references.some(reference => current ? reference.id === item.id :
      reference.device_id === sourceId && reference.conversation_id === item.id) &&
    [item.title, item.project].some(text => text?.toLowerCase().includes(query)));
  notice($("conversation-reference-status"), state.error || (candidates.length ? "" :
    query ? "没有匹配的会话" : "没有可引用的会话"));
  const groups = new Map();
  for (const item of candidates) {
    const key = item.project_id || item.project;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(item);
  }
  const ordered = [...groups].sort(([a], [b]) => Number(b === project) - Number(a === project));
  const expansion = query ? state.searchExpansion : state.expansion;
  $("conversation-reference-results").replaceChildren(...ordered.map(([key, items]) => {
    const group = element("li");
    const details = element("details", "", "reference-project");
    details.open = expansion.get(key) ?? (Boolean(query) || key === project || key === ordered[0][0]);
    const heading = element("summary");
    heading.append(element("span", items[0].project), element("small", String(items.length)));
    heading.addEventListener("click", () => expansion.set(key, !details.open));
    const rows = element("ul");
    for (const item of items) {
      const row = element("li");
      const pick = button("", "reference-picker-row", () => pickReference(state, item));
      const label = element("span", item.title || t("未命名会话"), "reference-result-label");
      setProviderLogo(pick, item.provider);
      pick.append(label);
      row.append(pick);
      rows.append(row);
    }
    details.append(heading, rows);
    group.append(details);
    return group;
  }));
}

async function pickReference(state, item) {
  const {target, scope} = state;
  if (view !== target || state.linking || target.references.length >= maxConversationReferences) return;
  let reference = {id: item.id, title: item.title};
  if (scope !== deviceScope) {
    state.linking = true;
    state.error = null;
    notice($("conversation-reference-status"), "正在添加会话引用…");
    $("conversation-reference-results").replaceChildren();
    renderReferenceDevices(state);
    try {
      const destination = await referenceApi(deviceScope, "/conversation-references/context");
      const {grant} = await referenceApi(scope, "/conversation-references/" + encodeURIComponent(item.id) + "/grant", {
        destination_device_id: destination.device_id,
      });
      reference = await referenceApi(deviceScope, "/conversation-references/link", {device_id: scope.slice(9, -1), grant});
    } catch (problem) {
      state.error = problem.status === 404 ? "来源电脑版本暂不支持跨设备引用，或会话已删除。" : problem.message;
      return;
    } finally {
      state.linking = false;
      if (referencePicker === state && referenceDialog.open) {
        renderReferenceDevices(state);
        renderReferencePicker();
      }
    }
  }
  if (referencePicker !== state || !referenceDialog.open || view !== target) return;
  target.references.push(reference);
  referenceDialog.close();
  renderDraftFiles();
  renderControls();
  $("prompt").focus({preventScroll: true});
}

function renderReferenceDevices(state) {
  const tabs = $("conversation-reference-devices");
  tabs.hidden = state.devices.size < 2;
  tabs.replaceChildren(...Array.from(state.devices, ([scope, name]) => {
    const tab = button(displayDeviceName(name, scope), "reference-device", () => {
      if (state.scope !== scope) void loadReferenceCandidates(state, scope);
    });
    tab.setAttribute("aria-pressed", String(state.scope === scope));
    tab.disabled = state.linking;
    return tab;
  }));
}

async function loadReferenceCandidates(state, scope) {
  const request = Symbol();
  Object.assign(state, {request, scope, items: null, error: null, expansion: new Map(), searchExpansion: new Map()});
  renderReferenceDevices(state);
  $("conversation-reference-results").replaceChildren();
  notice($("conversation-reference-status"), "正在加载会话…");
  try {
    const items = await referenceApi(scope, "/conversation-references");
    if (referencePicker !== state || state.request !== request || !referenceDialog.open || view !== state.target) return;
    state.items = Array.isArray(items?.items) ? items.items : [];
    renderReferencePicker();
  } catch (problem) {
    if (referencePicker === state && state.request === request && referenceDialog.open) {
      notice($("conversation-reference-status"), problem.status === 404 ? "电脑端版本暂不支持引用会话。" : problem.message);
    }
  }
}

function openReferencePicker() {
  closeComposerSettings(true);
  const devices = new Map([[deviceScope, deviceName]]);
  if (devicePrefix) {
    for (const [scope, name] of savedDevices()) {
      if (devicePath.test(scope) && !devices.has(scope)) devices.set(scope, name);
    }
  }
  const state = {target: view, devices};
  referencePicker = state;
  $("conversation-reference-search").value = "";
  referenceDialog.showModal();
  void loadReferenceCandidates(state, deviceScope);
}

function runAttachments(id, entry) {
  const path = "/api/runs/" + encodeURIComponent(id) + "/images/";
  return entry.images?.map((name, index) => ({name, url: path + ((entry.image_start || 0) + index)}));
}

function runPromptKey(id, entry) {
  return entry.client_message_id ? "outgoing:" + entry.client_message_id : `${id}:${entry.id}:prompt`;
}

function runPrompt(id, entry, row, delivery) {
  if (!delivery && entry.id === id && !convIdOf(entry) && entry.status === "failed") {
    delivery = {label: "发送失败", error: entry.error};
  }
  return message("user", entry.prompt, {key: runPromptKey(id, entry), attachments: runAttachments(id, entry), local_files: entry.local_files,
    conversation_references: entry.conversation_references, delivery}, row);
}

function outgoingFor(target) {
  return [...outgoingMessages.values()].filter(entry => entry.draftId === target.draftId ||
    (entry.sessionId && entry.sessionId === target.sessionId) || (entry.runId && entry.runId === target.run));
}

function forgetOutgoing(entry, release = true) {
  if (!outgoingMessages.delete(entry.id)) return;
  if (release) releaseFiles(entry.draft.files);
}

function outgoingPrompt(entry) {
  const actionable = entry.label && entry.label !== "发送中";
  return {
    attachments: entry.draft.files.map(({file, preview}) => ({name: file.name, url: preview})),
    conversation_references: entry.draft.references,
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
  const routingActive = !teamEngineLocked(target) && (routingUI?.resolveSessionRouting(target.routingMode, target.routingGroupId)?.active ?? false);
  const mode = activeRun && !routingActive && targetProvider === activeRunProvider && engines[targetProvider]?.steering &&
    !entry.draft.withdrawn && !entry.draft.references?.length
    ? sendMode : "queue";
  const catalog = models.get(targetProvider);
  const options = {...(entry.options || {})};
  if (targetProvider !== "codex") options.collaboration_mode = null;
  const directory = (target.data?.cwd || target.cwd).trim();
  const projectId = !target.sessionId && target.location.startsWith("project:")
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
  if (target.localSession) renderSidebar();
  renderRun();
  renderControls();
  notice(composerNotice, "");
  let requested = false;
  try {
    if (options.permission_mode === undefined) {
      const defaultPermission = targetProvider === "codex" ? catalog?.default_permission_mode : null;
      options.permission_mode = selectedPermission(target, catalog) ?? defaultPermission ?? null;
    }
    const images = await uploadImages(entry.draft.files);
    if (!paired || !outgoingMessages.has(entry.id)) return;
    if (entry.teamRevoked) throw new Error(t("智能团队访问已关闭。"));
    requested = true;
    const run = activeRun
      ? await api("/runs/" + activeRun + "/messages", {
        mode, provider: targetProvider, prompt: entry.prompt, images,
        conversation_reference_ids: entry.draft.references?.map(reference => reference.id),
        client_message_id: entry.id, options: mode === "queue" ? options : undefined,
        ...turnRoutingPayload(target),
      })
      : await api("/runs", {
        provider: targetProvider,
        conversation_id: entry.sessionId || undefined,
        client_message_id: entry.id,
        ...turnRoutingPayload(target),
        ...options,
        cwd: directory, project_id: projectId, prompt: entry.prompt, images,
        conversation_reference_ids: entry.draft.references?.map(reference => reference.id),
        ...(entry.turnConfiguration || {}),
        ...teamTurnPayload(entry),
      });
    entry.accepted = true;
    if (activeRun) view.checkedDeliveries?.delete(activeRun);
    if (activeRun && view.snapshot?.id === activeRun) reconcileOutgoing(view, view.snapshot);
    if (!activeRun && !run?.id) throw new Error();
    if (!activeRun && paired && outgoingMessages.has(entry.id)) {
      showSubmittedRun(entry, run, options.model);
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
    releaseConfirmedLocalConversations();
    if (target.localSession) renderSidebar();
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
  const prompt = entry.prompt || (names.length ? "请查看所附图片。" : "已引用其他会话。");
  const matching = entries.filter(record => !record.client_message_id && !claimed.has(record.id) &&
    !entry.previousIds.has(record.id) && record.mode === entry.mode && record.prompt === prompt &&
    JSON.stringify(record.images || []) === JSON.stringify(names) &&
    JSON.stringify((record.conversation_references || []).map(reference => reference.id)) ===
    JSON.stringify((entry.draft.references || []).map(reference => reference.id)));
  return matching.length === 1 ? matching[0] : null;
}

function reconcileOutgoing(target, snap) {
  const local = outgoingFor(target);
  const entries = snap.follow_ups || [];
  const snapConvId = convIdOf(snap);
  const claimed = new Set(local.filter(entry => entry.runId === snap.id && entry.serverId).map(entry => entry.serverId));
  for (const entry of local) {
    if (!entry.followUp) {
      if (snap.client_message_id !== entry.id && entry.runId !== snap.id) continue;
      entry.runId = snap.id;
      attachSubmittedSession(entry, snapConvId);
      if (snapConvId || snap.status === "complete") forgetOutgoing(entry);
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
    entry.sessionId ||= snapConvId;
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
  if (editor.value.trim() || view.files.length || view.references.length) {
    const model = selectedModel(view);
    view.otherDrafts.push({
      prompt: editor.value, files: view.files, references: view.references, withdrawn: view.editingWithdrawn,
      provider: activeTargetProvider(view),
      options: {model, reasoning_effort: selectedEffort(view, model), fast_mode: selectedFast(view, model), collaboration_mode: null},
      turnSettings: new Map([...view.turnSettings || []].map(([key, value]) => [key, {...value}])),
    });
  }
  editor.value = draft.prompt;
  view.files = draft.files;
  view.references = draft.references || [];
  view.editingWithdrawn = draft.withdrawn;
  view.turnSettings = draft.turnSettings || new Map();
  if (draft.provider && engines[draft.provider] && (!teamEngineLocked(view) || draft.provider === activeTargetProvider(view))) {
    const previousEngine = activeTargetProvider(view);
    view.targetProvider = draft.provider;
    view.targetProviderSelected = true;
    if (isNewView(view) && !view.busy) {
      provider = draft.provider;
      view.provider = draft.provider;
    }
    if (previousEngine !== draft.provider) restorePermissionMode(view);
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
  target.references = [];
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
    if (file.size > maxImageSourceBytes) {
      notice(composerNotice, "图片超过大小限制");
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
  const references = view.sending ? [] : view.references;
  area.hidden = !files.length && !references.length;
  const rows = files.map(entry => [entry.preview, null, () => {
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
  }]);
  for (const reference of references) {
    rows.push(["reference:" + reference.id, language, () => {
      const node = element("div", "", "draft-file draft-reference");
      node.title = [reference.title, reference.device_name].filter(Boolean).join(" · ");
      const remove = button("×", "icon", () => {
        if (view.sending) return;
        view.references = view.references.filter(item => item.id !== reference.id);
        renderDraftFiles();
        renderControls();
      });
      remove.setAttribute("aria-label", t("移除 {name}", {name: reference.title}));
      node.append(element("span", reference.title), remove);
      return node;
    }]);
  }
  renderList(area, rows);
}

async function compressImage(file) {
  if (file.size < imageUploadLimit) return file;
  const bitmap = await createImageBitmap(file);
  try {
    const canvas = document.createElement("canvas");
    const context = canvas.getContext("2d", {willReadFrequently: true});
    const sourceEdge = Math.max(bitmap.width, bitmap.height);
    let edge = Math.min(2304, sourceEdge);
    let transparent;
    while (true) {
      canvas.width = Math.max(1, Math.floor(bitmap.width * edge / sourceEdge));
      canvas.height = Math.max(1, Math.floor(bitmap.height * edge / sourceEdge));
      context.imageSmoothingQuality = "high";
      context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      if (transparent === undefined) {
        const pixels = context.getImageData(0, 0, canvas.width, canvas.height).data;
        transparent = false;
        for (let offset = 3; offset < pixels.length; offset += 4) {
          if (pixels[offset] === 255) continue;
          transparent = true;
          break;
        }
      }
      const type = transparent ? "image/png" : "image/jpeg";
      for (const quality of transparent ? [undefined] : [0.87, 0.76, 0.65]) {
        const packed = await new Promise(resolve => canvas.toBlob(resolve, type, quality));
        if (packed?.size > 0 && packed.size < imageUploadLimit) return packed;
      }
      if (edge <= 1) break;
      edge = Math.max(1, Math.floor(edge * 3 / 4));
    }
  } finally {
    bitmap.close();
  }
  throw new Error("图片无法压缩到 1 MB 以下。");
}

async function uploadImages(entries) {
  const images = [];
  for (const entry of entries) images.push(await upload(entry));
  return images;
}

async function upload(entry) {
  const file = entry.file;
  const packed = await compressImage(file).catch(() => { throw new Error("图片无法压缩到 1 MB 以下。"); });
  const extension = packed !== file ? (packed.type === "image/jpeg" ? "jpg" : "png") : entry.normalized ? "png" : null;
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.addEventListener("load", () => {
      const data = String(reader.result).split(",")[1];
      resolve(extension ? {name: `image.${extension}`, display_name: file.name, data} : {name: file.name, data});
    }, {once: true});
    reader.addEventListener("error", () => reject(new Error(t("无法读取图片 {name}", {name: file.name}))), {once: true});
    reader.readAsDataURL(packed);
  });
}
function renderControls() {
  const lockedProvider = lockedTeamProvider(view);
  if (lockedProvider && view.targetProvider !== lockedProvider) {
    view.targetProvider = lockedProvider;
    view.targetProviderSelected = true;
    view.model = view.effort = view.fast = view.fastModel = null;
    restoreSessionSpeed(view);
    restorePermissionMode(view);
    loadModels(lockedProvider);
    renderHeader();
  }
  helperUI.renderCollaboration();
  renderQuestion();
  renderPendingQueue();
  const sending = view.sending || outgoingFor(view).some(entry => entry.requestPending);
  const isNew = isNewView(view);
  const hasProject = view.sessionId || view.localSession?.cwd || hasDraftDirectory();
  const active = view.busy && Boolean(view.run);
  const draft = $("prompt").value;
  const hasDraft = Boolean(draft.trim() || view.files.length || view.references.length);
  const canSend = hasDraft && (active || hasProject || isNew) && !view.permissionLoad && !view.permissionSaving && !sessionPending.has(sessionKey(view));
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
  const imagesDisabled = view.sending || view.files.length >= 4;
  $("draft-add-images").disabled = imagesDisabled;
  $("open-draft-directory").hidden = !isNew;
  $("draft-add-reference").disabled = sending || view.references.length >= maxConversationReferences;
  $("project-select").disabled = view.busy;
  $("project-root").disabled = view.busy;
  $("directory").disabled = view.busy;
  renderModels();
  thinkingFidget.sync();
}

function hasDraftDirectory() {
  return Boolean($("project-select").value && view.cwd.trim());
}

function paint() {
  restoreWithdrawals();
  renderFilters();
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
  homePlayground.dismiss();
  const startingFromHome = isNewView(target);
  if (startingFromHome && !hasDraftDirectory()) {
    openDraftDirectory();
    return;
  }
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
  target.targetProviderSelected = true;
  const editor = $("prompt");
  const prompt = editor.value.trim();
  const activeRun = target.run;
  const activeRunProvider = activeRunProviderOf(target);
  const routingActive = !teamEngineLocked(target) && (routingUI?.resolveSessionRouting(target.routingMode, target.routingGroupId)?.active ?? false);
  const mode = activeRun && !routingActive && targetProvider === activeRunProvider && engines[targetProvider].steering &&
    !target.editingWithdrawn && !target.references.length
    ? sendMode : "queue";
  const catalog = models.get(targetProvider);
  const defaultPermission = targetProvider === "codex" ? catalog?.default_permission_mode : null;
  const model = selectedModel(target, catalog);
  const options = {
    model, reasoning_effort: selectedEffort(target, model, catalog), fast_mode: selectedFast(target, model, catalog),
    collaboration_mode: null,
  };
  const directory = (target.data?.cwd || target.cwd).trim();
  const projectId = !target.sessionId && target.location.startsWith("project:")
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
    teamId: activeRun ? null : helperUI.currentTeam(target)?.teamId,
    followUp: Boolean(activeRun), mode, prompt, label: "发送中", error: null, requestPending: true,
    historyLength: target.historyLoaded ? target.messages.length : null,
    previousIds: new Set(target.snapshot?.follow_ups?.map(message => message.id)),
    draft: {
      prompt: editor.value, files: target.files, references: target.references, withdrawn: target.editingWithdrawn,
      provider: targetProvider, options: {...options},
      turnSettings: new Map([...target.turnSettings].map(([key, value]) => [key, {...value}])),
    },
  };
  outgoingMessages.set(entry.id, entry);
  target.previewModelChange = false;
  target.sending = true;
  if (!activeRun) {
    ++target.runEpoch;
    target.busy = true;
    if (startingFromHome) effortWave.triggerLaunchPulse(editor);
    rememberLocalConversation(target, entry, directory, projectId);
  }
  editor.value = "";
  target.files = [];
  target.references = [];
  target.editingWithdrawn = false;
  target.followLatest = true;
  renderHeader();
  if (target.localSession) renderSidebar();
  renderRun();
  renderDraftFiles();
  renderControls();
  notice(composerNotice, "");
  let requested = false;
  try {
    if (target.permissionMode === undefined) await restorePermissionMode(target, true);
    options.permission_mode = selectedPermission(target, catalog) ?? defaultPermission ?? null;
    const images = await uploadImages(entry.draft.files);
    if (!paired || !outgoingMessages.has(entry.id)) return;
    if (entry.teamRevoked) throw new Error(t("智能团队访问已关闭。"));
    requested = true;
    const run = activeRun
      ? await api("/runs/" + activeRun + "/messages", {
        mode, provider: targetProvider, prompt, images,
        conversation_reference_ids: entry.draft.references.map(reference => reference.id),
        client_message_id: entry.id, options: mode === "queue" ? options : undefined,
        ...turnRoutingPayload(target),
      })
      : await api("/runs", {
        provider: targetProvider,
        conversation_id: entry.sessionId || undefined,
        client_message_id: entry.id,
        ...turnRoutingPayload(target),
        ...options,
        cwd: directory, project_id: projectId, prompt, images,
        conversation_reference_ids: entry.draft.references.map(reference => reference.id),
        ...turnConfiguration,
        ...teamTurnPayload(entry),
      });
    entry.accepted = true;
    if (activeRun) view.checkedDeliveries?.delete(activeRun);
    if (activeRun && view.snapshot?.id === activeRun) reconcileOutgoing(view, view.snapshot);
    if (!activeRun && !run?.id) throw new Error();
    if (!activeRun && !entry.sessionId) {
      localStorage.setItem(folderKey, directory);
      if (run.project_id || projectId) localStorage.setItem(projectKey, run.project_id || projectId);
      else localStorage.removeItem(projectKey);
    }
    if (!activeRun && paired && outgoingMessages.has(entry.id)) {
      showSubmittedRun(entry, run, options.model);
    }
    if (view === target && !editor.value.trim() && !target.files.length && !target.references.length && target.otherDrafts.length) {
      showDraft(target.otherDrafts.shift());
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
    releaseConfirmedLocalConversations();
    if (target.localSession) renderSidebar();
    if (view === target || outgoingFor(view).includes(entry)) {
      restoreWithdrawals();
      renderDraftFiles();
      renderRun();
      renderControls();
    }
  }
}

function teamTurnPayload(entry) {
  if (!entry.teamId) return {};
  return {
    orchestration: {enabled: true, team_id: entry.teamId},
    team_id: entry.teamId,
    ...(!entry.sessionId ? {routing_enabled: false, routing_mode: "off", routing_group_id: null} : {}),
  };
}

function showSubmittedRun(entry, run, model) {
  if (!finishedRuns.has(run.id) && !running.some(task => task.id === run.id)) running.push(run);
  followSubmittedRun(entry, run, model);
  const id = convIdOf(run);
  if (id && !workspaceData.conversations.some(session => session.id === id)) {
    void refreshHistories();
  } else {
    renderSidebar();
  }
}

function attachSubmittedSession(entry, id) {
  if (entry.sessionId || !id) return;
  bindInitialSessionSettings(entry, id);
  if (entry.teamId) helperUI.bindStarted(entry.targetProvider, id, entry.teamId);
  entry.sessionId = id;
}

function followSubmittedRun(entry, run, fallbackModel = null) {
  entry.runId = run.id;
  const cid = convIdOf(run);
  attachSubmittedSession(entry, cid);
  const local = localConversations.get(entry.draftId);
  const target = local || (outgoingFor(view).includes(entry) ? view : null);
  if (!target || hasDifferentStartup(target, run)) return;
  if (cid && !target.sessionId) {
    target.sessionId = cid;
    if (local) {
      target.localSession.project_id = run.project_id || target.localSession.project_id;
      target.data ||= normalizeConversation({...target.localSession, id: cid, title: run.title || target.localSession.title});
    }
  }
  if (!target.run) {
    followActiveRun(target, run, fallbackModel);
    if (!target.run && finishedRuns.has(run.id)) target.busy = false;
  }
  if (view !== target) return;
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

function recoverMissingRun(target, id) {
  if (view !== target || target.run !== id) return;
  stopWatchingRun();
  rememberFinishedRun(id);
  ++target.runEpoch;
  for (const entry of outgoingFor(target)) {
    if (entry.runId === id && !entry.label && !entry.settled) entry.label = "发送未确认";
  }
  target.lastFinished = id;
  target.run = target.runModel = target.runProvider = target.turnClockStartedAt = null;
  target.busy = target.stopping = false;
  if (target.snapshot?.id === id) {
    target.snapshot = {...target.snapshot, status: "unavailable", question: null, approval: null,
      previousSavedReply: lastSavedRunReply(target.snapshot, target.messages)};
  } else {
    target.snapshot = null;
  }
  running = running.filter(run => run.id !== id);
  renderSidebar();
  renderHistory();
  if (target.sessionId) void openHistory(target, true);
}

function watchRun(target) {
  const runId = target.run;
  if (!paired || view !== target || !runId || (runWatcher?.target === target && runWatcher.runId === runId)) return;
  stopWatchingRun();
  const path = "/runs/" + encodeURIComponent(runId);
  let timer, primeTimer, source, redraw, retryStreamAt;
  let received = false;
  let failures = 0;
  let checkingCompletion = false;
  const watcher = {target, runId, checkCompletion, close() {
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

  async function checkCompletion(finished) {
    if (checkingCompletion || !current()) return;
    checkingCompletion = true;
    if (!target.sessionId && convIdOf(finished)) target.sessionId = convIdOf(finished);
    try {
      const snap = await api(path, undefined, {quiet: true});
      // A delayed running snapshot could rewind the live event stream.
      if (current() && snap?.status !== "running") receiveSnapshot(snap, false);
    } catch (problem) {
      if (current() && problem.status === 404) recoverMissingRun(target, runId);
    } finally {
      checkingCompletion = false;
    }
  }

  async function pollSnapshot() {
    if (!current()) return;
    try {
      const snap = await api(path);
      if (current()) receiveSnapshot(snap, true);
    } catch (problem) {
      if (current() && problem.status === 404) recoverMissingRun(target, runId);
      else if (current()) notice(composerNotice, problem.message);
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
  if (target.snapshot && target.snapshot.id !== snap.id) retainEarlierRun(target, target.snapshot);
  target.snapshot = snap;
  target.contextOverride = null;
  target.title = snap.title;
  target.runModel = snap.model ?? target.runModel;
  target.runProvider = snap.provider ?? target.runProvider;
  const snapCid = convIdOf(snap);
  const acquiredSession = !target.sessionId && snapCid;
  if (acquiredSession) {
    target.sessionId = snapCid;
    saveSessionEffort(target);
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
  const runningAtRequest = new Set(running.map(run => run.id));
  try {
    const activity = await api("/activity");
    if (!paired || requests !== attentionReads) return;
    updateRemoteFileAccess(activity.remote_file_access);
    // Preserve the order of existing rows so their spinners stay attached.
    const order = new Map(running.map(({id}, index) => [id, index]));
    const activeIds = new Set(activity.running.map(run => run.id));
    for (const task of activity.finished) if (!activeIds.has(task.id)) rememberFinishedRun(task.id);
    const submittedDuringRequest = running.filter(run => !runningAtRequest.has(run.id) && !activeIds.has(run.id));
    const list = [...activity.running, ...submittedDuringRequest].filter(run => !finishedRuns.has(run.id))
      .sort((a, b) => (order.get(a.id) ?? order.size) - (order.get(b.id) ?? order.size));
    let changed = JSON.stringify(list) !== JSON.stringify(running);
    running = list;
    if (attentionAtRequest === attentionVersion) {
      const next = new Map((activity.attention ?? []).map(item => [attentionKey(item.provider, convIdOf(item), item.run_id), item]));
      for (const request of requests) {
        const item = next.get(request.key);
        if (!item) continue;
        clearReadMarkers(item, request.read);
        if (!attentionMarksFor(item).length && !item.pending_question) next.delete(request.key);
      }
      changed ||= next.size !== attention.size || [...next].some(([key, item]) => JSON.stringify(item) !== JSON.stringify(attention.get(key)));
      attention = next;
    }
    for (const request of requests) void sendAttentionRead(request, requests);
    const latest = activity.finished[0]?.id;
    for (const task of list) {
      const entry = outgoingMessages.get(task.client_message_id) || outgoingFor(view).find(entry => !entry.followUp && entry.runId === task.id);
      if (entry && !entry.followUp) followSubmittedRun(entry, task);
    }
    const sameSession = run => {
      const cid = convIdOf(run);
      return Boolean(cid && cid === view.sessionId);
    };
    if (view === observed && view.runEpoch === runEpoch && view.run && !activeIds.has(view.run)) {
      void runWatcher?.checkCompletion(activity.finished.find(run => run.id === view.run));
    }
    const finished = activity.finished.find(sameSession);
    if (view === observed && view.runEpoch === runEpoch && view.sessionId && !view.run) {
      const task = list.find(sameSession);
      if (task && !hasDifferentStartup(view, task) && followActiveRun(view, task)) renderHistory();
    }
    for (const task of activity.finished) {
      const start = outgoingMessages.get(task.client_message_id);
      if (start && !start.followUp) {
        followSubmittedRun(start, task);
      }
      const submissions = outgoingFor(view).filter(entry => entry.runId === task.id && !entry.settled &&
        (!entry.followUp || entry.accepted || entry.serverId || entry.requestPending || entry.label === "发送未确认"));
      if (submissions.length) void recoverFinishedDelivery(view, task, submissions, !view.sessionId || task.id === finished?.id);
    }
    if (changed || activity.finished.some(task => outgoingMessages.has(task.client_message_id))) renderSidebar();
    const titleRevision = activity.title_revision ?? 0;
    const hasNewConversation = list.some(task => {
      const id = convIdOf(task);
      return id && !order.has(task.id) && !workspaceData.conversations.some(session => session.id === id);
    });
    if (hasNewConversation || (!historyLoading && ((latest && lastCompleted !== latest) || lastTitleRevision !== titleRevision))) {
      lastCompleted = latest;
      lastTitleRevision = titleRevision;
      refreshHistories(false);
    }
    if (!view.run && !view.busy && view.sessionId && !view.deliveryRecovery) {
      if (finished && view.lastFinished !== finished.id && view === observed && view.runEpoch === runEpoch) {
        view.lastFinished = finished.id;
        openHistory(view,true);
      } else if (document.visibilityState === "visible" && (view.snapshot?.status === "unavailable" ||
        view.historyRevision && (view.provider === "codex" || view.snapshot || view.earlierRuns.length))) {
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
    const fields = {approval_id: snap.approval.id, ...decision};
    const member = helperUI.currentMember(view, snap.id);
    if (member) await helperUI.memberAction(member, "approve", fields);
    else await api("/runs/" + snap.id + "/approval", fields);
    updateReadAttention(attentionKey(snap.provider, convIdOf(snap), snap.id), current => {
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
    const fields = {question_id: form.id, answers};
    const member = helperUI.currentMember(view, form.run);
    if (member) await helperUI.memberAction(member, "answer_question", fields);
    else await api("/runs/" + form.run + "/answer", fields);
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
function bindDropdown(trigger, choose, viewport = () => settingsPage.hidden ? settingsDialog : settingsScroll) {
  const list = trigger.nextElementSibling;
  const caption = trigger.querySelector(":scope > span[id]");
  let options = [...list.children];
  function decorateOption(option) {
    const logo = providerLogo(option.dataset.provider);
    if (!logo) return;
    const content = element("span", option.textContent, "provider-caption");
    content.prepend(logo);
    option.replaceChildren(content);
  }
  options.forEach(decorateOption);
  let selectedIndex = -1;
  let activeIndex = 0;
  let dialog;

  function highlight(index) {
    options[activeIndex]?.classList.remove("is-active");
    activeIndex = index;
    const option = options[index];
    option.classList.add("is-active");
    trigger.setAttribute("aria-activedescendant", option.id);
    const top = option.offsetTop;
    const bottom = top + option.offsetHeight;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (bottom > list.scrollTop + list.clientHeight) list.scrollTop = bottom - list.clientHeight;
  }

  function position() {
    list.classList.remove("is-up");
    list.style.maxHeight = "";
    const visibleRect = viewport().getBoundingClientRect();
    const triggerRect = trigger.getBoundingClientRect();
    const spaceBelow = visibleRect.bottom - triggerRect.bottom;
    const spaceAbove = triggerRect.top - visibleRect.top;
    const opensUp = spaceBelow < list.offsetHeight + 12 && spaceAbove > spaceBelow;
    list.classList.toggle("is-up", opensUp);
    const available = (opensUp ? spaceAbove : spaceBelow) - 12;
    if (list.offsetHeight > available) list.style.maxHeight = Math.max(0, available) + "px";
  }

  function open() {
    if (!options.length) return;
    dismissDropdown?.();
    dismissDropdown = close;
    trigger.focus({preventScroll: true});
    list.hidden = false;
    position();
    trigger.setAttribute("aria-expanded", "true");
    highlight(Math.max(0, selectedIndex));
    document.addEventListener("pointerdown", dismissOutside);
    window.addEventListener("resize", close);
    dialog = viewport().closest("dialog");
    dialog?.addEventListener("cancel", dismissDialogMenu);
    dialog?.addEventListener("close", close);
  }

  function close() {
    if (list.hidden) return;
    dismissDropdown = null;
    list.hidden = true;
    list.classList.remove("is-up");
    trigger.setAttribute("aria-expanded", "false");
    trigger.removeAttribute("aria-activedescendant");
    options[activeIndex]?.classList.remove("is-active");
    document.removeEventListener("pointerdown", dismissOutside);
    window.removeEventListener("resize", close);
    dialog?.removeEventListener("cancel", dismissDialogMenu);
    dialog?.removeEventListener("close", close);
    dialog = null;
  }

  function dismissDialogMenu(event) {
    event.preventDefault();
    close();
    trigger.focus({preventScroll: true});
  }

  function dismissOutside(event) {
    if (!trigger.parentElement.contains(event.target) && ![...(trigger.labels ?? [])].some(label => label.contains(event.target))) close();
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
    } else if (!list.hidden && event.key === "Escape") {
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
  function render(value, {disabled = trigger.disabled, choices, placeholder = "", fallbackProvider = null} = {}) {
    if (disabled) close();
    if (choices && (choices.length !== options.length || choices.some(([id, label, provider], index) =>
      options[index].dataset.value !== id || options[index].textContent !== label || (options[index].dataset.provider || "") !== (provider || "")))) {
      close();
      options = choices.map(([id, label, provider], index) => {
        const option = element("div", label, "picker-option");
        option.id = `${trigger.id}-${index}`;
        option.dataset.value = id;
        if (provider) option.dataset.provider = provider;
        option.setAttribute("role", "option");
        decorateOption(option);
        return option;
      });
      list.replaceChildren(...options);
      activeIndex = 0;
    }
    trigger.disabled = disabled;
    selectedIndex = options.findIndex(option => option.dataset.value === value);
    const selected = options[selectedIndex];
    for (const option of options) option.setAttribute("aria-selected", String(option === selected));
    setText(caption, selected?.textContent ?? placeholder);
    setProviderLogo(trigger, selected?.dataset.provider ?? fallbackProvider);
    trigger.toggleAttribute("data-placeholder", !selected);
    if (selected?.lang) caption.lang = selected.lang;
    else caption.removeAttribute("lang");
  }
  return {render, close};
}

function createDropdown(id, choose, viewport) {
  const node = element("div", "", "settings-dropdown");
  const trigger = button("", "picker-trigger");
  trigger.id = id;
  trigger.setAttribute("role", "combobox");
  trigger.setAttribute("aria-expanded", "false");
  trigger.setAttribute("aria-controls", id + "-options");
  const caption = element("span");
  caption.id = id + "-value";
  const chevron = element("span", "", "chevron");
  chevron.setAttribute("aria-hidden", "true");
  trigger.append(caption, chevron);
  const list = element("div", "", "settings-options");
  list.id = id + "-options";
  list.hidden = true;
  list.setAttribute("role", "listbox");
  node.append(trigger, list);
  return {node, trigger, list, ...bindDropdown(trigger, choose, viewport)};
}

const {render: renderLanguageChoice} = bindDropdown(languageTrigger, value => {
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
const {render: renderSendModeChoice} = bindDropdown($("send-mode"), value => {
  sendMode = value;
  renderSendModeChoice(sendMode);
  localStorage.setItem(sendModeKey, sendMode);
});
const {render: renderEffortDisplayChoice} = bindDropdown($("effort-display"), value => {
  effortDisplay = value;
  localStorage.setItem(effortDisplayKey, value);
  renderEffortDisplayChoice(value);
  renderModels();
  effortWave.sync();
});
const {render: renderAppearanceChoice} = bindDropdown($("appearance"), value => {
  window.naroAppearance.set(value);
});
window.addEventListener("naro-appearance-change", () => {
  renderAppearanceChoice(window.naroAppearance.preference);
});
function resetSettings() {
  renderDefaultModelSettings();
  renderAccountSettings();
  $("settings-link-accounts").open = false;
  $("settings-delete-confirm").hidden = true;
  notice($("account-settings-notice"), "");
}

function syncSettingsPage() {
  const open = location.hash === "#settings";
  if (open === !settingsPage.hidden) return;
  dismissDropdown?.();
  closeDefaultModelSettings();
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
      const entry = narrowLayout.matches && !sidebarOpen() ? "open-drawer" : "open-settings";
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
$("settings-dialog").addEventListener("close", () => {
  if (settingsPage.hidden) closeDefaultModelSettings();
});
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
    cancelRemotePairing();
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
    const sharedKey = sharedDevicesKey();
    if (sharedKey) localStorage.removeItem(sharedKey);
    cloudAccount = null;
    cancelRemotePairing();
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
$("add-device").addEventListener("click", showDevices);
$("switch-device").addEventListener("click", showDevices);
$("device-close").addEventListener("click", () => deviceDialog.close());
$("device-form").addEventListener("submit", event => {
  event.preventDefault();
  const url = connectionAddress($("device-address").value);
  if (url && (!url.hash || parseV2Invite(url.href))) {
    navigateDevice(url);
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
$("draft-add-images").addEventListener("click", () => {
  closeComposerSettings(true);
  $("image-files").click();
});
$("draft-add-reference").addEventListener("click", openReferencePicker);
$("conversation-reference-close").addEventListener("click", () => referenceDialog.close());
$("conversation-reference-search").addEventListener("input", () => {
  referencePicker?.searchExpansion.clear();
  renderReferencePicker();
});
$("open-draft-directory").addEventListener("click", openDraftDirectory);
$("draft-directory-close").addEventListener("click", closeDraftDirectory);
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
let draftBeforeComposition = null;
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
promptEditor.addEventListener("input", event => {
  const type = event.inputType || "";
  if (!promptComposing && !event.isComposing && !type.includes("Composition") &&
      promptEditor.value !== $("compose-editor").dataset.text) {
    if (type.startsWith("insert")) effortWave.triggerTypingPulse(promptEditor);
    else if (type.startsWith("delete")) effortWave.triggerTypingPulse(promptEditor, -0.35);
  }
  renderControls();
});
promptEditor.addEventListener("compositionstart", () => {
  promptComposing = true;
  draftBeforeComposition = promptEditor.value;
});
promptEditor.addEventListener("compositionend", event => {
  promptComposing = false;
  // Some browsers report the final input while the composition is still active.
  if (draftBeforeComposition !== null && event.data && promptEditor.value !== draftBeforeComposition) {
    effortWave.triggerTypingPulse(promptEditor);
  }
  draftBeforeComposition = null;
});
promptEditor.addEventListener("blur", () => {
  promptComposing = false;
  draftBeforeComposition = null;
});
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
    if (trigger.id === "models") {
      void routingUI.loadRoutingSettings();
      loadModels(activeTargetProvider(view));
    } else if (trigger.id === "permissions") renderModels();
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
  view.targetProviderSelected = true;
  view.model = selectedModel(view);
  view.fast = toggle.getAttribute("aria-pressed") !== "true";
  view.fastModel = view.model;
  view.needsModelReselect = null;
  saveSessionSpeed(view);
  rememberModelPreference({preserveEffort: true});
  renderModels();
});
$("refresh-models").addEventListener("click", () => loadModels(activeTargetProvider(view), true));
$("session-search").addEventListener("input", renderSidebar);
$("open-session-search").addEventListener("click", () => setRailSearch(true));
$("cancel-session-search").addEventListener("click", () => {
  setRailSearch(false);
  $("open-session-search").focus();
});
$("new-chat").addEventListener("click", startNewFromCurrent);
$("quick-new").addEventListener("click", startNewFromCurrent);
$("refresh").addEventListener("click", () => refreshHistories(true));
for (const id of ["show-projects", "show-archive"]) {
  $(id).addEventListener("click", () => {
    const archived = id === "show-archive";
    if (sidebarArchived === archived) return;
    sidebarArchived = archived;
    $("show-projects").setAttribute("aria-pressed", String(!archived));
    $("show-archive").setAttribute("aria-pressed", String(archived));
    $("rail").querySelector(".rail-list").scrollTop = 0;
    void refreshHistories();
  });
}
enableConversationSwipe();
$("open-drawer").addEventListener("click", () => drawer(true));
$("close-drawer").addEventListener("click", () => drawer(false));
document.addEventListener("keydown", event => {
  if (event.key !== "Escape" || event.defaultPrevented || agentDialog.open || deviceDialog.open || scanDialog.open || settingsDialog.open || !chatPageVisible()) return;
  if (closeAgentOverview(true)) {
    event.preventDefault();
  } else if (typeof gitState !== "undefined" && gitState.open) {
    closeGitDrawer();
    $("git-toggle").focus();
    event.preventDefault();
  } else if (closeComposerSettings(true)) {
    event.preventDefault();
  } else if (sidebarOpen()) {
    drawer(false);
    $("open-drawer").focus();
  }
});
$("disconnect").addEventListener("click", async () => {
  try { await api("/logout", {}); }
  catch (problem) { notice($("device-notice"), problem.message); return; }
  rememberDevice(null);
  rememberClientId(deviceScope, null);
  usageUI.rememberQuotaReset(null);
  deviceName = "";
  deviceDialog.close();
  setPaired(false);
});
window.addEventListener("storage", event => {
  if (!paired || (event.key !== devicesKey && event.key !== sharedDevicesKey())) return;
  if (!savedDevices().has(deviceScope)) setPaired(false);
  else renderDeviceTabs();
});
async function stop() {
  const target = view;
  if (!target.run || target.stopping) return;
  const runId = target.run;
  target.stopping = true;
  renderControls();
  try {
    await api("/runs/" + runId + "/stop", {});
  } catch (problem) {
    if (view !== target || target.run !== runId) return;
    if (problem.status === 404) return recoverMissingRun(target, runId);
    target.stopping = false;
    notice(composerNotice, problem.message);
    renderControls();
  }
}
setInterval(syncRunning, 2000);
conversation.addEventListener("scroll", () => {
  if (isNewView(view) || !chatHistoryVisible()) return;
  view.followLatest = chatIsAtBottom();
  if (view.followLatest) scheduleAttentionRead();
}, {passive: true});
if ("ResizeObserver" in window) {
  const followResize = new ResizeObserver(scrollToLatest);
  followResize.observe(conversation);
  followResize.observe(conversation.firstElementChild);
}
document.addEventListener("visibilitychange", () => {
  syncRunningSpinners();
  effortWave.sync();
  thinkingFidget.sync();
  refreshRunClock();
  if (document.visibilityState === "visible") {
    syncLocalTimeZone();
    loadModels(activeTargetProvider(view));
    syncRunning();
    scheduleAttentionRead();
  } else if (scanDialog.open) closeScanner();
});
window.addEventListener("focus", () => {
  syncLocalTimeZone();
  scheduleAttentionRead();
});
window.addEventListener("pageshow", syncLocalTimeZone);
reducedMotion.addEventListener("change", () => {
  syncRunningSpinners();
  effortWave.sync();
  thinkingFidget.sync();
});
window.addEventListener("online", () => {
  loadModels(activeTargetProvider(view));
  syncRunning();
});
narrowLayout.addEventListener("change", () => {
  if (narrowLayout.matches) filter = "all";
  drawer(false);
  if (paired) { renderFilters(); renderSidebar(); }
});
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
  try {
    const saved = sessionStorage.getItem(pendingInviteKey);
    if (saved) return {type: "invite", value: parseV2Invite(saved)};
  } catch {}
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
    if (resp.status === 401) return null;
    if (resp.ok) return await resp.json();
  } catch {}
  return undefined;
}

async function loadCloudAccount() {
  const previous = cloudAccount;
  const account = await fetchCloudAccount();
  // A failed request leaves the last directory usable. A 401 clears the session.
  if (account === undefined || cloudAccount !== previous) return cloudAccount;
  cloudAccount = account;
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
          // Keep the fragment on the client during OAuth.
          try { sessionStorage.setItem(pendingInviteKey, token.value.url.href); } catch {}
        }
        return;
      }
      try { sessionStorage.removeItem(pendingInviteKey); } catch {}
      if (token?.type === "invite" && token.value) {
        await startRemoteInvitePairing(token.value);
        return;
      }
      if (access.paired) {
        setConnection(access.online !== false);
        setPaired(true, access.name, access.owned !== false);
        return;
      }
      if (access.reauth_required) {
        notice(pairNotice, "旧版配对凭证已失效，请在目标电脑点击「添加设备」重新确认配对。");
      }
      if (devicePrefix && access.online !== false && await tryRenewAuthorizedClient()) {
        return;
      }
      if (accessResp.status === 404) {
        if (!notices.has(pairNotice)) notice(pairNotice, access.error || "找不到这台电脑，请从设备列表中选择。");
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
      if (access.paired === false) {
        forgetModelCatalogs();
        if (access.online !== false) {
          forgetHistory();
          usageUI.onPairedChanged(false);
        }
      }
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
if (window.IntersectionObserver && window.ResizeObserver) {
  import("/vendor/liquid-glass.js").then(({mountGlass}) => mountGlass()).catch(() => {});
}

function conversationSideFits(side) {
  return side === "left" || side === "right"
    ? conversationPanes.clientWidth >= 460
    : conversationPanes.clientHeight >= 240;
}

function renderRoutingView() {
  const target = view;
  const available = routingUI.hasRoutingMonitor(target);
  if (!available) {
    if (!target.openPanes.includes("chat")) target.openPanes = ["chat", "routing"];
    target.activePane = "chat";
    target.routingSide = null;
  }
  const open = available ? target.openPanes : ["chat"];
  const side = target.routingSide;
  const split = open.length === 2 && side && conversationSideFits(side);
  const horizontal = split && (side === "left" || side === "right");
  const hideChat = !split && target.activePane !== "chat";
  const showRouting = Boolean(split || target.activePane === "routing");
  conversationTabs.hidden = Boolean(split);

  if (hideChat && !conversation.hidden) {
    target.chatTabScroll = conversation.scrollTop;
    target.followLatest &&= chatIsAtBottom();
  }
  if (!showRouting && !routingView.hidden && lastConversationLayout === target.draftId) {
    target.routingTabScroll = routingView.scrollTop;
  }
  lastConversationLayout = target.draftId;

  if (available) {
    conversationTabs.setAttribute("role", "tablist");
    chatTab.setAttribute("role", "tab");
    chatTab.setAttribute("aria-controls", "conversation");
    chatTab.setAttribute("aria-labelledby", "chat-title");
    conversation.setAttribute("role", "tabpanel");
    conversation.setAttribute("aria-labelledby", "chat-tab");
  } else {
    conversationTabs.removeAttribute("role");
    for (const attr of ["role", "tabindex", "aria-controls", "aria-labelledby", "aria-selected"]) {
      chatTab.removeAttribute(attr);
    }
    conversation.removeAttribute("role");
    conversation.removeAttribute("aria-labelledby");
  }
  for (const [index, pane] of [...open, ...Object.keys(paneTabs).filter(pane => !open.includes(pane))].entries()) {
    const {tab, item, bar, close} = paneTabs[pane];
    const parent = split ? bar : conversationTabs;
    const position = split ? 0 : index;
    if (parent.children[position] !== item) {
      parent.insertBefore(item, parent.children[position] || null);
    }
    item.hidden = !open.includes(pane);
    close.hidden = !available || open.length < 2;
    bar.hidden = !split;
    tab.draggable = available && open.length > 1;
    if (available) {
      const selected = Boolean(split || target.activePane === pane);
      tab.setAttribute("aria-selected", String(selected));
      tab.tabIndex = selected ? 0 : -1;
    }
  }
  const actions = Object.keys(paneTabs).filter(pane => !open.includes(pane));
  if (open.length === 2) {
    actions.push("close", ...Object.keys(oppositeConversationSide).filter(conversationSideFits));
  }
  if (side) actions.push("merge");
  for (const action of conversationLayoutMenu.querySelectorAll("[data-tab-action]")) {
    action.hidden = !actions.includes(action.dataset.tabAction);
  }
  conversationLayoutMenu.hidden = !available || !actions.length;

  if (split) conversationPanes.dataset.split = horizontal ? "horizontal" : "vertical";
  else delete conversationPanes.dataset.split;
  conversationPanes.toggleAttribute("data-routing-first", !!split && (side === "left" || side === "top"));
  conversationDivider.hidden = !split;
  if (split) {
    conversationDivider.setAttribute("aria-orientation", horizontal ? "vertical" : "horizontal");
    updateConversationSplit(conversationDrag?.share ?? splitShares[horizontal ? "horizontal" : "vertical"]);
  }
  const enteringRouting = showRouting && routingView.hidden;
  paneTabs.routing.group.hidden = !showRouting;
  routingView.hidden = !showRouting;
  if (enteringRouting) routingView.scrollTop = target.routingTabScroll;
  if (conversation.hidden !== hideChat) {
    paneTabs.chat.group.hidden = hideChat;
    conversation.hidden = hideChat;
    if (!hideChat) {
      if (target.followLatest) scrollToLatest();
      else if (target.chatTabScroll !== null) conversation.scrollTop = target.chatTabScroll;
      target.chatTabScroll = null;
      scheduleAttentionRead();
    }
  }
  if (!showRouting) return;
  const defProvider = target.data?.default_provider || activeTargetProvider(target);
  const defCatalog = models.get(defProvider);
  const defModel = target.model || target.data?.default_model || selectedModel(target, defCatalog) || null;
  const pendingOut = outgoingFor(target).at(-1);
  routingUI.renderRoutingMonitor($("routing-monitor"), {
    view: target,
    defaultProvider: defProvider,
    defaultModel: defModel,
    pendingPrompt: pendingOut?.prompt || "",
    onConfigure(groupId) {
      routingUI.openRoutingDialog(groupId);
    },
  });
}

function focusConversationTab(pane) {
  view.activePane = pane;
  renderRoutingView();
  thinkingFidget.sync();
  paneTabs[pane].tab.focus({preventScroll: true});
}

function closeConversationTab(pane) {
  if (view.openPanes.length < 2) return;
  view.openPanes = view.openPanes.filter(open => open !== pane);
  view.routingSide = null;
  focusConversationTab(view.openPanes[0]);
}

function dockConversationTab(pane, side) {
  if (!conversationSideFits(side) || view.openPanes.length < 2) return;
  view.routingSide = pane === "routing" ? side : oppositeConversationSide[side];
  focusConversationTab(pane);
}

function mergeConversationTabs(source, target) {
  if (view.routingSide) view.openPanes = [target, source];
  else view.openPanes.reverse();
  view.routingSide = null;
  focusConversationTab(source);
}

function clearConversationTabDrop() {
  delete conversationPanes.dataset.drop;
  for (const {item} of Object.values(paneTabs)) delete item.dataset.dropTarget;
}

function conversationDropAt(event) {
  const bounds = conversationPanes.getBoundingClientRect();
  const distances = [
    ["left", event.clientX - bounds.left, bounds.width],
    ["right", bounds.right - event.clientX, bounds.width],
    ["top", event.clientY - bounds.top, bounds.height],
    ["bottom", bounds.bottom - event.clientY, bounds.height],
  ];
  if (distances.some(([, distance]) => distance < 0)) return null;
  const edge = distances.filter(([side, distance, length]) =>
    conversationSideFits(side) && distance < Math.min(82, length * .22))
    .sort((a, b) => a[1] - b[1])[0];
  if (edge) return edge[0];
  const other = draggedPane.pane === "chat" ? "routing" : "chat";
  return conversationPanes.dataset.split && paneTabs[other].group.contains(event.target) ? "merge" : null;
}

for (const [pane, {item, tab, close, group}] of Object.entries(paneTabs)) {
  tab.addEventListener("click", () => {
    if (chatTab.getAttribute("role") === "tab" && view.activePane !== pane) focusConversationTab(pane);
  });
  group.addEventListener("pointerdown", () => {
    if (conversationPanes.dataset.split) view.activePane = pane;
  });
  close.addEventListener("click", () => closeConversationTab(pane));
  tab.addEventListener("dragstart", event => {
    if (!tab.draggable) return;
    draggedPane = {pane, view};
    event.dataTransfer.setData("application/x-naro-conversation-tab", pane);
    event.dataTransfer.effectAllowed = "move";
  });
  tab.addEventListener("dragend", () => {
    draggedPane = null;
    clearConversationTabDrop();
  });
  item.addEventListener("dragover", event => {
    if (draggedPane?.view !== view || draggedPane.pane === pane) return;
    event.preventDefault();
    event.stopPropagation();
    event.dataTransfer.dropEffect = "move";
    clearConversationTabDrop();
    item.dataset.dropTarget = "";
  });
  item.addEventListener("drop", event => {
    if (draggedPane?.view !== view || draggedPane.pane === pane) return;
    event.preventDefault();
    event.stopPropagation();
    const source = draggedPane.pane;
    draggedPane = null;
    clearConversationTabDrop();
    mergeConversationTabs(source, pane);
  });
  tab.addEventListener("keydown", event => {
    if (chatTab.getAttribute("role") !== "tab") return;
    const visible = conversationPanes.dataset.split ? [pane] : view.openPanes;
    let index = visible.indexOf(pane);
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      const step = event.key === "ArrowRight" ? 1 : -1;
      index = (index + step + visible.length) % visible.length;
    } else if (event.key === "Home" || event.key === "End") {
      index = event.key === "Home" ? 0 : visible.length - 1;
    } else if (pane !== "chat" || !["Enter", " "].includes(event.key)) return;
    event.preventDefault();
    focusConversationTab(visible[index]);
  });
}

conversationPanes.addEventListener("dragover", event => {
  if (draggedPane?.view !== view) return;
  const destination = conversationDropAt(event);
  clearConversationTabDrop();
  if (!destination) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = "move";
  conversationPanes.dataset.drop = destination;
});
conversationPanes.addEventListener("dragleave", event => {
  if (!conversationPanes.contains(event.relatedTarget)) clearConversationTabDrop();
});
conversationPanes.addEventListener("drop", event => {
  if (draggedPane?.view !== view) return;
  const destination = conversationDropAt(event);
  clearConversationTabDrop();
  if (!destination) return;
  event.preventDefault();
  const source = draggedPane.pane;
  draggedPane = null;
  if (destination === "merge") {
    mergeConversationTabs(source, source === "chat" ? "routing" : "chat");
  } else {
    dockConversationTab(source, destination);
  }
});

conversationLayoutMenu.addEventListener("click", event => {
  const action = event.target.closest("[data-tab-action]")?.dataset.tabAction;
  if (!action) return;
  conversationLayoutMenu.open = false;
  if (action === "merge") {
    view.routingSide = null;
    focusConversationTab(view.activePane);
  } else if (action === "close") {
    closeConversationTab(view.activePane);
  } else if (paneTabs[action]) {
    if (!view.openPanes.includes(action)) view.openPanes.push(action);
    focusConversationTab(action);
  } else {
    dockConversationTab(view.activePane, action);
  }
});
document.addEventListener("pointerdown", event => {
  if (!conversationLayoutMenu.contains(event.target)) conversationLayoutMenu.open = false;
});
conversationLayoutMenu.addEventListener("keydown", event => {
  if (event.key !== "Escape" || !conversationLayoutMenu.open) return;
  event.stopPropagation();
  conversationLayoutMenu.open = false;
  conversationLayoutMenu.querySelector("summary").focus();
});

function conversationSplitExtent(horizontal) {
  return horizontal ? conversationPanes.clientWidth - conversationDivider.offsetWidth
    : conversationPanes.clientHeight - conversationDivider.offsetHeight;
}

function updateConversationSplit(share, remember = false) {
  const axis = conversationPanes.dataset.split;
  if (!axis) return;
  const extent = conversationSplitExtent(axis === "horizontal");
  const min = Math.min(.45, (axis === "horizontal" ? 220 : 110) / extent);
  const visibleShare = Math.max(min, Math.min(1 - min, share));
  conversationPanes.style.setProperty("--first-share", visibleShare + "fr");
  conversationPanes.style.setProperty("--second-share", (1 - visibleShare) + "fr");
  conversationDivider.setAttribute("aria-valuemin", String(Math.round(min * 100)));
  conversationDivider.setAttribute("aria-valuemax", String(Math.round((1 - min) * 100)));
  conversationDivider.setAttribute("aria-valuenow", String(Math.round(visibleShare * 100)));
  if (remember) {
    splitShares[axis] = visibleShare;
    localStorage.setItem(splitShareKeys[axis], String(visibleShare));
  }
}

let conversationDrag = null;
function startConversationResize(event) {
  if (event.button !== 0 || conversationDrag) return;
  const horizontal = conversationPanes.dataset.split === "horizontal";
  const divider = conversationDivider.getBoundingClientRect();
  const bounds = conversationPanes.getBoundingClientRect();
  conversationDrag = {
    id: event.pointerId, horizontal,
    start: horizontal ? event.clientX : event.clientY,
    size: horizontal ? divider.left - bounds.left : divider.top - bounds.top,
    share: splitShares[horizontal ? "horizontal" : "vertical"],
  };
  if (event.pointerId !== undefined) conversationDivider.setPointerCapture(event.pointerId);
  conversationDivider.dataset.dragging = "";
  event.preventDefault();
}
conversationDivider.addEventListener("pointerdown", startConversationResize);
// WebKit can dispatch only a mouse down immediately after an HTML tab drag.
conversationDivider.addEventListener("mousedown", startConversationResize);

function shareAtPointer({horizontal, start, size}, event) {
  const coordinate = horizontal ? event.clientX : event.clientY;
  return (size + coordinate - start) / conversationSplitExtent(horizontal);
}

function moveConversationResize(event) {
  if (!conversationDrag || conversationDrag.id !== event.pointerId) return;
  conversationDrag.share = shareAtPointer(conversationDrag, event);
  updateConversationSplit(conversationDrag.share);
}
document.addEventListener("pointermove", moveConversationResize);
document.addEventListener("mousemove", moveConversationResize);

function finishConversationResize(event) {
  if (!conversationDrag || conversationDrag.id !== event.pointerId) return;
  const drag = conversationDrag;
  conversationDrag = null;
  delete conversationDivider.dataset.dragging;
  if (!conversationDivider.hidden) {
    const ended = event.type === "pointerup" || event.type === "mouseup";
    updateConversationSplit(ended ? shareAtPointer(drag, event) : drag.share, true);
  }
}
document.addEventListener("pointerup", finishConversationResize);
document.addEventListener("mouseup", finishConversationResize);
document.addEventListener("pointercancel", finishConversationResize);
conversationDivider.addEventListener("lostpointercapture", finishConversationResize);
conversationDivider.addEventListener("keydown", event => {
  const horizontal = conversationPanes.dataset.split === "horizontal";
  const steps = horizontal ? {ArrowLeft: -20, ArrowRight: 20} : {ArrowUp: -20, ArrowDown: 20};
  const step = event.key === "Home" ? -Infinity : event.key === "End" ? Infinity : steps[event.key];
  if (step === undefined) return;
  const divider = conversationDivider.getBoundingClientRect();
  const bounds = conversationPanes.getBoundingClientRect();
  const size = horizontal ? divider.left - bounds.left : divider.top - bounds.top;
  updateConversationSplit((size + step) / conversationSplitExtent(horizontal), true);
  event.preventDefault();
});
if ("ResizeObserver" in window) {
  new ResizeObserver(() => {
    if (chatPageVisible()) renderRoutingView();
  }).observe(conversationPanes);
}

function setSessionRouting(mode, groupId) {
  const target = view;
  if (teamEngineLocked(target)) return;
  const nextMode = mode === "off" || mode === "group" ? mode : "inherit";
  const nextGroupId = nextMode === "group" ? (groupId || null) : null;
  target.routingMode = nextMode;
  target.routingGroupId = nextGroupId;
  if (target.data) {
    target.data.routing_mode = nextMode;
    target.data.routing_group_id = nextGroupId;
    target.data.routing_enabled = nextMode === "group";
  }
  renderModels();
  renderRoutingView();
  if (target.sessionId && paired) {
    api("/conversations/" + encodeURIComponent(target.sessionId), {
      routing_mode: nextMode,
      routing_group_id: nextGroupId,
    }, {method: "PATCH", quiet: true})
      .then(updated => {
        if (updated && target.data) {
          Object.assign(target.data, normalizeConversation(updated));
        }
      })
      .catch(problem => {
        if (view === target) notice(composerNotice, problem.message);
      });
  }
}

const {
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
} = createModelsModule({
  $,
  activeRunProviderOf,
  activeTargetProvider,
  api,
  bindDropdown,
  button,
  composerNotice,
  composerSettings,
  createDropdown,
  showEffortText: () => effortDisplay === "text",
  element,
  engines,
  isNewView,
  modelCatalogKey,
  modelPreferenceKey,
  defaultSessionModelKey,
  notice,
  providers,
  getAvailableProviders,
  setProviderLogo,
  onCatalogChanged() {
    view.renderedHistory = null;
    liveKey = "";
    routingUI?.onCatalogChanged();
    renderMessages();
    renderRun();
  },
  onOpenRouting(groupId) {
    routingUI?.openRoutingDialog(groupId);
  },
  onChangeRouting: setSessionRouting,
  teamEngineLocked,
  getRoutingConfig: () => routingUI?.getConfig(),
  resolveSessionRouting: (mode, gid) => routingUI?.resolveSessionRouting(mode, gid),
  renderControls,
  renderRun,
  selectTargetProvider,
  sessionSpeedKey,
  sessionEffortKey,
  setText,
  t,
  getView: () => view,
  getPaired: () => paired,
  getLanguage: () => language,
});

const routingUI = createRoutingModule({
  $,
  api,
  button,
  createDropdown,
  element,
  engines,
  loadModels,
  models,
  notice,
  providers,
  setText,
  t,
  getPaired: () => paired,
  onConfigChanged() {
    renderModels();
    renderRoutingView();
  },
});
routingUI.bindEvents();
// 路由组设置入口暂时屏蔽
// $("settings-routing")?.addEventListener("click", () => {
//   settingsDialog?.close();
//   routingUI.openRoutingDialog();
// });

const usageUI = createUsageModule({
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
  getUsageIdentity: () => ({
    account: cloudAccount?.user_id ?? null,
    pairing: devicePrefix ? savedClientIds().get(deviceScope) ?? null : null,
  }),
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
  getPaired: () => paired,
  getProvider: () => provider,
  getView: () => view,
});
const {quotaPage, syncQuotaPage} = usageUI;

const {
  recentHistory,
  historyMemoryEntryBytes,
  openHistoryDatabase,
  withHistoryStore,
  historyKey,
  recentHistoryKey,
  updateRecentHistory,
  rememberRecentHistory,
  rememberVisibleRun,
  restoreHistory,
  saveHistory,
  touchHistoryEntry,
  readHistory,
  restoreRecentHistory,
  forgetHistory,
  deviceViewRecord,
  forgetDeviceViews,
} = createHistoryStore({
  deviceScope,
  activeTargetProvider,
  finishedRuns,
  retainEarlierRun,
});

const {
  parsePathList,
  formatByteCount,
  knownRecentFolders,
  relativeDisplayPath,
  openRemotePathPicker,
} = createRemotePicker({
  api,
  button,
  element,
  folderName,
  listedSessions,
  nativeProjects,
  sessionInput: (...args) => sessionInput(...args),
  t,
  REMOTE_FILE_ACCESS_NOTICE,
});

const {
  filePreviewDialog,
  appendInline,
  markup,
  renderedMarkup,
  localFilePreviewPath,
  chatImagePath,
  isWorkspaceImage,
  cachedChatImage,
  removeChatImage,
  clearChatImages,
  requestChatImage,
  updateRemoteFileAccess,
  resetRemoteFileAccess,
  configurePreviewLink,
  loadFilePreview,
  showFilePreview,
  addCodeCopyButtons,
  previewImages,
  stopObservingThumbnail,
  releaseThumbnails,
  loadImageThumbnail,
} = createMarkdownPreview({
  $,
  api,
  conversation,
  copyTextButton,
  element,
  notice,
  openInNewTab,
  renderList,
  scopedAsset,
  setText,
  t,
  REMOTE_FILE_ACCESS_NOTICE,
  onRemoteFileAccessChanged: allowed => helperUI.privacyChanged(allowed),
});

const {
  agentActivity,
  agentActivities,
  agentCatalog,
  agentsIn,
  closeAgentOverview,
  renderAgentOverview,
  clearAgentSelection,
} = createAgentsModule({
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
  getView: () => view,
  getDeviceName: () => deviceName,
});

const {
  gitState,
  closeGitDrawer,
  openGitDrawer,
  renderGit,
  syncGitCwd,
} = createGitModule({
  $,
  REMOTE_FILE_ACCESS_NOTICE,
  REMOTE_GIT_ACCESS_NOTICE,
  api,
  element,
  fileDiff,
  selectedModel,
  setText,
  t,
  getView: () => view,
  getLanguage: () => language,
});


const {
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
} = createSessionSurfaces({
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
  getBoundSessionOwners: () => sessionListing().owners,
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
  toggleConversationPin: id => setSidebarPin("conversations", id, !isConversationPinned(id)),
  relativeDisplayPath,
  renderControls,
  renderDraftFiles,
  renderHeader,
  setText,
  startNew,
  t,
  getView: () => view,
  getFilter: () => filter,
  getHistories: () => histories,
  getLanguage: () => language,
  getShowingArchive: () => sidebarArchived,
  ownsHelperSession: (id, provider, runId) => helperUI.ownsSession(id, provider, runId),
  canTakeover: target => helperUI.canTakeover(target),
  openTakeover: target => helperUI.openTakeover(target),
});


const {
  isLoopbackOrigin,
  savedClientIds,
  rememberClientId,
  toBase64Url,
  getOrCreateWebKeypair,
  signWebMessage,
  concatBytes,
  parseV2Invite,
  browserClientName,
} = createCryptoHelpers({
  clientIdsKey,
  devicePrefix,
  deviceScope,
  connectionAddress,
});

const {
  stopScanner,
  closeScanner,
  startScanner,
} = createScanner({
  scanDialog,
  scanVideo,
  scanStatus,
  deviceDialog,
  notice,
  connectionAddress,
  parseV2Invite,
  startRemoteInvitePairing,
  navigateDevice,
  getPaired: () => paired,
});

for (const entry of [$("gate-scan-remote"), $("gate-scan"), $("device-scan")]) entry.addEventListener("click", startScanner);
$("scan-close").addEventListener("click", closeScanner);
scanDialog.addEventListener("cancel", event => {
  event.preventDefault();
  closeScanner();
});
scanDialog.addEventListener("close", () => { if (!scanDialog.open) stopScanner(); });
window.addEventListener("pagehide", closeScanner);

function lockedTeamProvider(target) {
  const team = helperUI.currentTeam(target);
  if (team) return team.provider;
  return helperUI.ownsSession(target.sessionId, target.provider, target.run) ? target.provider : null;
}

function teamEngineLocked(target) {
  return Boolean(lockedTeamProvider(target));
}

function turnRoutingPayload(target) {
  return teamEngineLocked(target)
    ? {routing_mode: "off", routing_group_id: null, routing_enabled: false}
    : {routing_mode: target.routingMode || "inherit", routing_group_id: target.routingGroupId || null};
}

function selectDraftTeam(team) {
  if (!isNewView(view) || view.sending) return;
  if (team) {
    const master = team.members.find(member => member.is_manager);
    if (!engines[master?.provider]) return;
    view.soloTeamOptions ??= Object.fromEntries([
      "provider", "targetProvider", "targetProviderSelected", "model", "effort", "fast", "fastModel",
      "initialDefaultModel", "needsModelReselect", "routingMode", "routingGroupId",
    ].map(key => [key, view[key]]));
    view.selectedTeamId = team.id;
    view.provider = view.targetProvider = master.provider;
    view.targetProviderSelected = true;
    view.model = master.model || null;
    view.effort = master.reasoning_effort || null;
    view.fast = master.fast_mode ?? null;
    view.fastModel = view.fast === null ? null : view.model;
    view.initialDefaultModel = view.needsModelReselect = null;
    view.permissionLoad = null;
    view.permissionMode = master.permission_mode || null;
    view.routingMode = "off";
    view.routingGroupId = null;
  } else if (view.soloTeamOptions) {
    Object.assign(view, view.soloTeamOptions);
    view.selectedTeamId = view.soloTeamOptions = null;
    restorePermissionMode(view);
  }
  closeComposerSettings();
  renderHeader();
  renderControls();
  loadModels(activeTargetProvider(view));
}

const helperUI = createConversationHelpers({
  api,
  getConversation: () => view,
  openConversation: ({task, runId, ...session}) => {
    const active = running.find(run => run.id === runId) || (runId && !finishedRuns.has(runId)
      ? {id: runId, provider: session.provider, model: session.model} : null);
    const opening = openSession(normalizeConversation(session), active);
    const target = view;
    if (task) {
      target.teamTaskLocator = task;
      scrollToLatest();
      void opening.then(() => {
        if (view !== target || target.teamTaskLocator !== task || target.busy) return;
        target.teamTaskLocator = null;
        notice(composerNotice, "会话中未找到此任务轮次。");
      });
    }
  },
  isNew: isNewView,
  selectTeam: selectDraftTeam,
  logo: providerLogo,
  t,
  feedback,
  accessLost: (memberKeys = new Set()) => {
    for (const key of memberKeys) {
      const separator = key.indexOf(":");
      const sessionId = key.slice(separator + 1);
      forgetHistory({sessionId, provider: key.slice(0, separator)});
      parkedComposerDrafts.delete(sessionId);
    }
    if (helperUI.ownsSession(view.sessionId, view.provider, view.run) && memberKeys.size) {
      clearFiles(view);
      view.references = [];
      view.otherDrafts = [];
      $("prompt").value = "";
      startNew(view.provider);
      notice(composerNotice, "智能团队访问已关闭。");
    }
    for (const target of localConversations.values()) {
      if (target !== view) target.selectedTeamId = target.soloTeamOptions = null;
    }
    for (const entry of outgoingMessages.values()) {
      if (!entry.teamId) continue;
      entry.teamId = null;
      entry.teamRevoked = true;
    }
  },
  changed: () => {
    const member = helperUI.currentMember(view)?.dispatch;
    if (member?.worker_run_id && !view.run && !view.sending && !finishedRuns.has(member.worker_run_id)
      && ["starting", "running", "waiting_approval", "waiting_answer", "waiting_user"].includes(member.status)) {
      followActiveRun(view, {id: member.worker_run_id, active_provider: member.provider, model: member.model,
        title: member.member_name || member.title});
    }
    if (view.selectedTeamId && !helperUI.currentTeam(view)) {
      if (isNewView(view)) selectDraftTeam(null);
      else view.selectedTeamId = view.soloTeamOptions = null;
    }
    renderSidebar();
    renderMessages();
    renderRun();
    renderControls();
  },
});

applyLanguage(defaultLanguage);
initializeLanguage();
syncSettingsLayout();
syncSettingsPage();
initialize();
