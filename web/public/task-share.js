const $ = id => document.getElementById(id);
// The capability never goes in a URL path, referrer, cookie or local storage.
const token = new URLSearchParams(location.hash.slice(1)).get("t");
const endpoint = new URL("../api/share/progress", location.href);
const labels = {
  status: {idle:"尚未开始", running:"执行中", complete:"已完成", stopped:"已停止", failed:"失败"},
  step: {pending:"待执行", running:"执行中", complete:"已完成", failed:"失败", interrupted:"已停止", blocked:"前置任务未完成"},
  operation: {starting:"正在启动", thinking:"正在思考", reading_files:"正在读取文件", editing_files:"正在编辑文件", searching:"正在搜索", running_tests:"正在运行测试", running_command:"正在运行命令", using_tool:"正在使用工具", replying:"正在回复", waiting_for_approval:"等待所有者审批", waiting_for_answer:"等待所有者回复", stopping:"正在停止"},
  outcome: {matched:"匹配路由", direct_event:"按事件路由", no_match:"未匹配路由", classifier_timeout:"分类超时", classifier_error:"分类失败", target_unavailable:"目标不可用", no_candidate_rules:"无候选规则", classifier_not_configured:"未配置分类器", group_not_found:"找不到路由组"},
  provider: {codex:"Codex", claude:"Claude", antigravity:"Antigravity"},
};

function node(tag, text, className) {
  const result = document.createElement(tag);
  result.textContent = text;
  if (className) result.className = className;
  return result;
}

let lastContent = "";
function render(data) {
  $("title").textContent = data.title;
  $("status").textContent = labels.operation[data.operation] || labels.status[data.status] || "状态未知";
  $("steps").hidden = !data.steps.length;
  $("steps").replaceChildren(...data.steps.map((step, index) => node("li", `步骤 ${index + 1} · ${labels.step[step] || "待执行"}`)));
  $("panes").hidden = !(data.content.user || data.content.assistant || data.routing_visible);
  $("panes").classList.toggle("with-routing", data.routing_visible);
  $("routing").hidden = !data.routing_visible;
  const content = JSON.stringify([data.turns, data.history_truncated, data.routing_visible]);
  if (content === lastContent) return;
  lastContent = content;
  $("history-limit").hidden = !data.history_truncated;
  const messages = [], routes = [];
  for (const [index, turn] of data.turns.entries()) {
    for (const [text, label] of [[turn.user, "分享者"], [turn.assistant, "智能体"]]) {
      if (!text) continue;
      const message = node("article", "", "message");
      // Plain text on purpose: no anchors, HTML, remote images or file previews.
      message.append(node("h3", label), node("p", text));
      messages.push(message);
    }
    const route = turn.routing;
    if (!data.routing_visible || !route) continue;
    const item = node("article", "", "route");
    const target = [labels.provider[route.selected_provider], route.selected_model].filter(Boolean).join(" · ");
    item.append(node("h3", `第 ${index + 1} 轮 · ${labels.outcome[route.outcome] || "路由"}`));
    item.append(node("p", [route.group_name, route.rule_label, target].filter(Boolean).join(" · ")));
    if (route.tasks.length) {
      const list = node("ul", "");
      for (const [index, task] of route.tasks.entries()) {
        const prerequisites = task.depends_on?.length ? `依赖 ${task.depends_on.map(n => `#${n}`).join("、")}` : "";
        list.append(node("li", [`#${index + 1} ${task.task}`, labels.provider[task.provider], task.reported_model || task.model,
          labels.step[task.status] || "待执行", prerequisites].filter(Boolean).join(" · ")));
      }
      item.append(list);
    }
    routes.push(item);
  }
  $("messages").replaceChildren(...(messages.length ? messages : [node("p", "暂无可见消息。", "muted")]));
  $("routes").replaceChildren(...(routes.length ? routes : [node("p", "暂无路由记录。", "muted")]));
}

function clear(status) {
  lastContent = "";
  $("title").textContent = "任务进度";
  $("status").textContent = status;
  $("steps").hidden = $("panes").hidden = true;
  for (const id of ["steps", "messages", "routes"]) $(id).replaceChildren();
}

async function refresh() {
  try {
    const response = await fetch(endpoint, {cache:"no-store", credentials:"omit", redirect:"error",
      headers:{"X-Naro-Share-Token":token}, signal:AbortSignal.timeout(10000)});
    if (response.status === 404) {
      clear("分享链接无效、已关闭，或电脑暂时不可用。");
      // A relay restart can also return 404 while its device reconnects.
      setTimeout(refresh, 15000);
      return;
    }
    if (!response.ok) throw new Error("Share unavailable");
    render(await response.json());
    setTimeout(refresh, 4000);
  } catch {
    clear("暂时无法读取分享，正在重试…");
    setTimeout(refresh, 10000);
  }
}

if (/^[a-f0-9]{64}\.[A-Za-z0-9_-]{43}$/.test(token || "") && /^\/devices\/[a-f0-9]{32}\/share\/$/.test(location.pathname)) {
  void refresh();
} else {
  clear("分享链接无效或已关闭。");
}
