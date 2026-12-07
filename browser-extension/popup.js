const byId = (id) => document.getElementById(id);
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const tab = await chrome.tabs.get(
  Number(new URL(location.href).searchParams.get("tab")),
);
let target;
try {
  const url = new URL(tab.url);
  if (
    url.protocol === "https:" ||
    (url.protocol === "http:" &&
      ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname))
  )
    target = url;
} catch {}
byId("site").textContent = target
  ? "待授权站点 " + target.origin
  : "此页面无法授权";
let session;
let decide;
function stop(message) {
  session = undefined;
  decide?.(false);
  byId("connect").hidden = false;
  byId("revoke").hidden = byId("decision").hidden = true;
  byId("value").value = "";
  byId("status").textContent = message;
}
async function exchange(s, action, args = {}) {
  const response = await fetch(s.endpoint, {
    method: "POST",
    credentials: "omit",
    redirect: "error",
    cache: "no-store",
    referrerPolicy: "no-referrer",
    headers: {
      Authorization: "Bearer " + s.secret,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({ action, ...args }),
    signal: AbortSignal.timeout(1800),
  });
  if (!response.ok) throw Error("Disconnected");
  return response.json();
}
function revoke() {
  const s = session;
  stop("连接已关闭，请重新配对");
  if (s) void exchange(s, "revoke").catch(() => {});
}
byId("manage").onclick = () => {
  const port = byId("port");
  if (!port.reportValidity()) return;
  void chrome.windows.create({
    url: "http://127.0.0.1:" + Number(port.value) + "/api/local/browser",
  });
};
byId("revoke").onclick = revoke;
chrome.tabs.onActivated.addListener((info) => {
  if (info.windowId === tab.windowId && info.tabId !== tab.id) revoke();
});
chrome.tabs.onUpdated.addListener((id, change) => {
  if (id === tab.id && (change.status === "loading" || change.url)) revoke();
});
window.addEventListener("pagehide", revoke);
async function active(s) {
  const t = await chrome.tabs.get(tab.id);
  if (
    session !== s ||
    !t.active ||
    t.url !== target.href ||
    t.status !== "complete"
  )
    throw Error();
}
async function dom(s, job, step, until, value) {
  await active(s);
  const [r] = await chrome.scripting.executeScript({
    target: { tabId: tab.id, documentIds: [s.documentId] },
    world: "ISOLATED",
    func: (command) => globalThis.naroTestDom(command),
    args: [
      {
        key: s.key,
        id: job.id,
        op: job.op,
        selector: job.selector,
        step,
        until,
        value: value ?? null,
      },
    ],
  });
  if (!r?.result || r.documentId !== s.documentId || r.frameId !== 0)
    throw Error();
  if (r.result.error) throw Error(r.result.error);
  return r.result;
}
function approval(s, job, row) {
  const fill = job.op === "fill";
  byId("question").textContent = [
    target.origin,
    fill ? "填写" : "点击（可能提交订单）",
    row.selector,
    row.text,
  ]
    .filter(Boolean)
    .join(" · ");
  byId("field").hidden = !fill;
  byId("value").value = fill ? (s.fixtures.get(job.selector) ?? "") : "";
  byId("decision").hidden = false;
  return new Promise((resolve) => {
    decide = resolve;
  });
}
for (const id of ["approve", "deny"])
  byId(id).onclick = (e) => {
    if (e.isTrusted) decide?.(id === "approve");
  };
async function handle(s, job) {
  let result;
  try {
    let value;
    if (["click", "fill"].includes(job.op)) {
      const row = await dom(s, job, "prepare", Date.now() + 1500);
      if (!(await approval(s, job, row))) throw Error("denied");
      value = byId("value").value;
    }
    decide = undefined;
    byId("decision").hidden = true;
    byId("value").value = "";
    await active(s);
    // Grant is consumed server-side before dispatch and is never retried.
    const until = Date.now() + 1500;
    await exchange(s, "claim", { id: job.id });
    result = await dom(s, job, "execute", until, value);
    if (job.op === "wait") {
      const deadline = Date.now() + 10000;
      while (!result.ready && Date.now() < deadline) {
        await sleep(200);
        result = await dom(s, job, "execute", deadline);
      }
      if (!result.ready) result = { error: "timeout" };
    }
  } catch (e) {
    result = {
      error: ["target_unavailable", "ambiguous", "changed", "denied"].includes(
        e.message,
      )
        ? e.message
        : "unknown",
    };
  } finally {
    decide = undefined;
    byId("decision").hidden = true;
    byId("value").value = "";
  }
  if (session === s) await exchange(s, "finish", { id: job.id, result });
}
async function poll(s) {
  let busy = false;
  while (session === s) {
    await dom(
      s,
      { id: "heartbeat", op: "probe", selector: null },
      "check",
      Date.now() + 1500,
    );
    const job = await exchange(s, "poll");
    if (job) {
      if (
        busy ||
        Object.keys(job).sort().join(",") !== "id,op,selector" ||
        !/^[0-9a-f-]{36}$/.test(job.id) ||
        !["summary", "read", "click", "fill", "wait"].includes(job.op) ||
        !(job.op === "summary"
          ? job.selector === null
          : typeof job.selector === "string" &&
            /^[A-Za-z][A-Za-z0-9_-]{0,63}$/.test(job.selector))
      )
        throw Error();
      busy = true;
      void handle(s, job)
        .catch(() => {
          if (session === s) revoke();
        })
        .finally(() => {
          busy = false;
        });
    }
    await sleep(350);
  }
}
byId("connect").onsubmit = async (e) => {
  e.preventDefault();
  if (!target || session) return;
  const s = {
    secret: byId("ticket").value.trim(),
    endpoint:
      "http://127.0.0.1:" +
      Number(byId("port").value) +
      "/api/local/browser-extension",
  };
  const ids = byId("ids").value.trim().split(/\s+/).filter(Boolean);
  if (
    ids.length > 32 ||
    ids.some((id) => !/^[A-Za-z][A-Za-z0-9_-]{0,63}$/.test(id))
  ) {
    byId("status").textContent =
      "最多 32 个 ID，每个以字母开头，仅可含字母、数字、下划线和连字符";
    return;
  }
  s.fixtures = new Map();
  for (const line of byId("fixtures").value.split(/\r?\n/).filter(Boolean)) {
    const match = /^([A-Za-z][A-Za-z0-9_-]{0,63})=(.{0,256})$/u.exec(line);
    if (!match || s.fixtures.has(match[1])) {
      byId("status").textContent =
        "每行请使用唯一的选择器=测试值，值最多 256 个字符";
      return;
    }
    s.fixtures.set(match[1], match[2]);
  }
  byId("fixtures").value = "";
  session = s;
  byId("ticket").value = "";
  byId("connect").hidden = true;
  try {
    await active(s);
    const pair = await exchange(s, "pair", { site: target.origin });
    s.secret = pair.secret;
    await active(s);
    const [doc] = await chrome.scripting.executeScript({
      target: { tabId: tab.id, frameIds: [0] },
      world: "ISOLATED",
      func: () => location.href,
    });
    if (doc.result !== target.href || !doc.documentId || session !== s)
      throw Error();
    const [r] = await chrome.scripting.executeScript({
      target: { tabId: tab.id, documentIds: [doc.documentId] },
      world: "ISOLATED",
      files: ["dom.js"],
    });
    if (!r.documentId || r.result?.url !== target.href || !r.result?.key)
      throw Error();
    s.documentId = r.documentId;
    s.key = r.result.key;
    await dom(
      s,
      { id: "setup", op: "configure", selector: null },
      "setup",
      Date.now() + 1500,
      ids,
    );
    byId("status").textContent = "已连接 · 关闭此面板即断开";
    byId("site").textContent = "允许站点 " + target.origin;
    byId("revoke").hidden = false;
    await poll(s);
  } catch {
    if (session === s) {
      revoke();
      byId("status").textContent = "配对失败、页面变化或连接已中断";
    }
  }
};
