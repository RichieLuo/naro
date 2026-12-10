import {createRoutingMonitor} from "/app/routing-monitor.js";

const $ = id => document.getElementById(id);
// The capability never goes in a URL path, referrer, cookie or local storage.
const token = new URLSearchParams(location.hash.slice(1)).get("t");
const endpoint = new URL("/api/share/events", location.origin);
const labels = {
  status: {idle:"尚未开始", running:"执行中", complete:"已完成", stopped:"已停止", failed:"失败"},
  step: {pending:"待执行", running:"执行中", complete:"已完成", failed:"失败", interrupted:"已停止", blocked:"前置任务未完成"},
  operation: {starting:"正在启动", thinking:"正在思考", reading_files:"正在读取文件", editing_files:"正在编辑文件", searching:"正在搜索", running_tests:"正在运行测试", running_command:"正在运行命令", using_tool:"正在使用工具", replying:"正在回复", waiting_for_approval:"等待所有者审批", waiting_for_answer:"等待所有者回复", stopping:"正在停止"},
};

function element(tag, text = "", className = "") {
  const result = document.createElement(tag);
  result.textContent = text;
  if (className) result.className = className;
  return result;
}

const monitor = createRoutingMonitor({element, readOnly:true,
  engines:{codex:{label:"Codex"}, claude:{label:"Claude"}, antigravity:{label:"Antigravity"}, grok:{label:"Grok Build"}, deepseek:{label:"DeepSeek Harness"}, muse:{label:"Muse Code"}},
  modelDisplay:(_provider, model) => model || "默认模型",
  t:(text, values = {}) => text.replace(/\{(\w+)\}/g, (_key, name) => values[name] ?? ""),
});

let messageRows = [];
function renderMessages(turns, showRouting) {
  const rows = turns.flatMap(turn => {
    const badge = showRouting && turn.routing ? monitor.formatRoutingBadge({...turn.routing, enabled:true}) : null;
    return [badge && {role:"routing", badge}, turn.user?.trimEnd() && {role:"user", text:turn.user.trimEnd()},
      (turn.assistant_html || turn.assistant?.trim()) && {role:"assistant", text:turn.assistant || "", html:turn.assistant_html}].filter(Boolean);
  });
  const area = $("messages");
  for (const [index, row] of rows.entries()) {
    const signature = JSON.stringify(row);
    if (messageRows[index] === signature) continue;
    messageRows[index] = signature;
    let rendered;
    if (row.role === "routing") {
      rendered = element("div", "", "routing-meta" + (row.badge.isFallback ? " is-fallback" : ""));
      const label = element("span", row.badge.text, "routing-meta-label");
      label.dataset.providerMark = row.badge.provider;
      if (row.badge.title) label.title = row.badge.title;
      rendered.append(label);
    } else {
      rendered = element("article", "", `message ${row.role}`);
      rendered.setAttribute("aria-label", row.role === "user" ? "分享者" : "智能体");
      const body = element("div", row.text, "message-text");
      if (row.role === "user") {
        const bubble = element("div", "", "message-bubble");
        bubble.append(body);
        rendered.append(bubble);
      } else {
        if (typeof row.html === "string") {
          // The server's view-only Markdown renderer emits no controls or resource URLs.
          body.classList.add("rendered-message");
          body.innerHTML = row.html;
        }
        rendered.append(body);
      }
    }
    if (area.children[index]) area.children[index].replaceWith(rendered);
    else area.append(rendered);
  }
  while (area.children.length > rows.length) area.lastElementChild.remove();
  messageRows.length = rows.length;
}

let firstRender = true;
let lastSteps = "";
let showingRouting = false;
function render(data) {
  const chat = $("conversation");
  const atEnd = firstRender || chat.scrollHeight - chat.scrollTop - chat.clientHeight < 48;
  const title = data.title?.trim() || "Naro";
  $("chat-title").textContent = title;
  document.title = title && title !== "Naro" ? `${title} · Naro` : "Naro · 任务分享";
  $("status").textContent = labels.operation[data.operation] || labels.status[data.status] || "状态未知";
  const steps = JSON.stringify(data.steps);
  if (steps !== lastSteps) {
    lastSteps = steps;
    $("share-plan").hidden = !data.steps.length;
    $("steps").replaceChildren(...data.steps.map((step, index) => element("li", `步骤 ${index + 1} · ${labels.step[step] || "待执行"}`)));
  }
  $("history-limit").hidden = !data.history_truncated;
  renderMessages(data.turns, data.routing_visible);
  const routing = data.routing_visible;
  $("conversation-panes").toggleAttribute("data-shared-routing", routing);
  $("routing-group").hidden = !routing;
  if (routing) {
    const panel = data.routing_panel;
    const reportRows = data.turns.flatMap((turn, index) => turn.routing ? [{
      task:turn.user || "", decision:turn.routing, running:turn.running, failed:turn.failed, turnIndex:index + 1,
    }] : []);
    const latest = reportRows.at(-1)?.decision;
    monitor.render($("routing-monitor"), {sessionId:location.pathname, reportRows,
      resolved:{group:panel?.group || null, mode:panel?.mode || "inherit"},
      defaultProvider:panel?.default_provider || latest?.default_provider || latest?.selected_provider || "codex",
      defaultModel:panel?.default_model || latest?.default_model,
      isClassifying:panel?.classifying, pendingPrompt:data.turns.at(-1)?.user || "",
      hasTools:["reading_files", "editing_files", "searching", "running_tests", "running_command", "using_tool"].includes(data.operation),
    });
  } else if (showingRouting) monitor.clear($("routing-monitor"));
  showingRouting = routing;
  if (atEnd) chat.scrollTop = chat.scrollHeight;
  firstRender = false;
}

function clear(status) {
  firstRender = true;
  lastSteps = "";
  messageRows = [];
  showingRouting = false;
  $("chat-title").textContent = "Naro";
  document.title = "Naro · 任务分享";
  $("status").textContent = status;
  $("share-plan").hidden = $("history-limit").hidden = $("routing-group").hidden = true;
  $("conversation-panes").removeAttribute("data-shared-routing");
  for (const id of ["steps", "messages"]) $(id).replaceChildren();
  monitor.clear($("routing-monitor"));
}

let retryDelay = 2000;
async function connect() {
  const controller = new AbortController();
  let watchdog;
  const resetWatchdog = () => {
    clearTimeout(watchdog);
    watchdog = setTimeout(() => controller.abort(), 40000);
  };
  try {
    resetWatchdog();
    const response = await fetch(endpoint, {cache:"no-store", credentials:"omit", redirect:"error",
      headers:{Accept:"text/event-stream", "X-Naro-Share-Token":token}, signal:controller.signal});
    if (response.status === 404) {
      clear("分享链接无效或已关闭。");
      return;
    }
    if (!response.ok || !response.body || !response.headers.get("content-type")?.startsWith("text/event-stream")) {
      throw new Error("Share unavailable");
    }
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let pending = "";
    let data;
    while (true) {
      const {value, done} = await reader.read();
      if (done) throw new Error("Share disconnected");
      resetWatchdog();
      pending += decoder.decode(value, {stream:true});
      let end;
      while ((end = pending.indexOf("\n\n")) >= 0) {
        const frame = pending.slice(0, end);
        pending = pending.slice(end + 2);
        if (frame.startsWith(":")) continue;
        const split = frame.indexOf("\ndata: ");
        if (split < 0 || !frame.startsWith("event: ")) continue;
        const type = frame.slice(7, split);
        if (type === "revoked") {
          clear("分享链接无效或已关闭。");
          return;
        }
        if (type === "snapshot") {
          data = JSON.parse(frame.slice(split + 7));
        } else if (type === "patch" && data) {
          const {turn_tail: tail, ...fields} = JSON.parse(frame.slice(split + 7));
          data = {...data, ...fields};
          if (tail) data.turns = data.turns.slice(0, tail.from).concat(tail.items);
        } else continue;
        retryDelay = 2000;
        render(data);
      }
      if (pending.length > 8 * 1024 * 1024) throw new Error("Share event too large");
    }
  } catch {
    clear("暂时无法读取分享，正在重连…");
    setTimeout(connect, retryDelay * (1 + Math.random() * .3));
    retryDelay = Math.min(retryDelay * 2, 30000);
  } finally {
    clearTimeout(watchdog);
    controller.abort();
  }
}

if (/^[a-f0-9]{64}$/.test(token || "") && location.pathname === "/share/") {
  void connect();
} else {
  clear("分享链接无效或已关闭。");
}
