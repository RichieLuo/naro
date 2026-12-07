// Injected only after pairing, into the isolated world of the top document.
(() => {
  const url = location.href;
  const entry = navigation.currentEntry?.key;
  const binding = crypto.randomUUID();
  let live = true;
  let allowedIds;
  let prepared;
  let observer;
  const invalidate = () => {
    prepared = undefined;
    observer?.disconnect();
  };
  addEventListener(
    "pagehide",
    () => {
      live = false;
      invalidate();
    },
    { once: true },
  );
  navigation.addEventListener(
    "currententrychange",
    () => {
      live = false;
      invalidate();
    },
    { once: true },
  );

  const identifier = /^[A-Za-z][A-Za-z0-9_-]{0,63}$/;
  function fail(code = "target_unavailable") {
    throw new Error(code);
  }
  function visible(el) {
    if (
      !el.isConnected ||
      el.closest(
        '[inert],[hidden],[aria-hidden="true"],[aria-disabled="true"]',
      ) ||
      el.matches(":disabled") ||
      el.isContentEditable ||
      !el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })
    )
      return false;
    const rect = el.getBoundingClientRect();
    if (!rect.width || !rect.height) return false;
    const x = rect.left + rect.width / 2,
      y = rect.top + rect.height / 2;
    const top = document.elementFromPoint(x, y);
    return top === el || (top && el.contains(top));
  }
  function kind(el) {
    if (
      el.namespaceURI !== "http://www.w3.org/1999/xhtml" ||
      el.shadowRoot ||
      (["P", "SPAN"].includes(el.tagName) &&
        chrome.dom.openOrClosedShadowRoot(el)) ||
      el.closest("[contenteditable]")
    )
      return;
    if (
      el instanceof HTMLInputElement &&
      ["text", "number"].includes(el.type) &&
      el.autocomplete === "off" &&
      !el.readOnly
    )
      return "field";
    if (el instanceof HTMLButtonElement) return "button";
    if (el instanceof HTMLFormElement) return "form";
    if (
      ["P", "SPAN", "OUTPUT", "LABEL"].includes(el.tagName) &&
      !el.childElementCount
    )
      return "text";
  }
  function describe(el, selector) {
    const type = kind(el);
    if (!type || !visible(el)) fail();
    const row = { selector, type };
    // Only explicitly published leaf text. Never inspect field values, accessibility
    // descriptions, URL parameters, form data or arbitrary descendants.
    if (
      ["text", "button"].includes(type) &&
      !el.childElementCount &&
      (el.hasAttribute("data-naro-public") || allowedIds.has(el.id))
    ) {
      row.text = el.innerText.trim().slice(0, 120);
    }
    return row;
  }
  function find(selector) {
    if (typeof selector !== "string" || !identifier.test(selector)) fail();
    const marked = '[data-naro-test="' + selector + '"]';
    const matches = document.querySelectorAll(
      allowedIds.has(selector) ? marked + ",#" + selector : marked,
    );
    if (matches.length > 1) fail("ambiguous");
    return matches[0];
  }
  function dispatch(command) {
    const { key, op, selector, step, id, until } = command;
    if (
      key !== binding ||
      !live ||
      window !== top ||
      location.href !== url ||
      navigation.currentEntry?.key !== entry ||
      document.visibilityState !== "visible" ||
      Date.now() >= until
    )
      fail();
    if (op === "configure" && !allowedIds && step === "setup") {
      if (
        !Array.isArray(command.value) ||
        command.value.length > 32 ||
        !command.value.every((id) => identifier.test(id))
      )
        fail();
      allowedIds = new Set(command.value);
      return { configured: true };
    }
    if (!allowedIds) fail();
    if (op === "probe") return { live: true };
    if (op === "summary") {
      const rows = [];
      const nodes = document.querySelectorAll(
        ["[data-naro-test]", ...Array.from(allowedIds, (id) => "#" + id)].join(
          ",",
        ),
      );
      if (nodes.length > 128) fail();
      for (const el of nodes) {
        const selector = allowedIds.has(el.id)
          ? el.id
          : el.getAttribute("data-naro-test");
        if (!identifier.test(selector) || !kind(el) || !visible(el)) continue;
        if (find(selector) !== el) fail();
        rows.push(describe(el, selector));
        if (rows.length === 32) break;
      }
      return { elements: rows };
    }
    const el = find(selector);
    if (op === "wait" && (!el || !visible(el))) return { ready: false };
    if (!el) fail();
    const row = describe(el, selector);
    if (op === "read") return row;
    if (op === "wait") return { ready: true };
    if (
      !(
        (op === "click" && row.type === "button") ||
        (op === "fill" && row.type === "field")
      )
    )
      fail();
    if (op === "click" && el.form && el.type === "submit") {
      const dest = el.hasAttribute("formaction")
        ? el.formAction
        : el.form.action;
      if (new URL(dest, url).origin !== location.origin) fail();
    }
    if (step === "prepare") {
      invalidate();
      prepared = { id, el, op };
      observer = new MutationObserver(invalidate);
      observer.observe(document.documentElement, {
        subtree: true,
        childList: true,
        attributes: true,
        characterData: true,
      });
      setTimeout(() => {
        if (prepared?.id === id) invalidate();
      }, 40000);
      return row;
    }
    const ok =
      step === "execute" &&
      prepared?.id === id &&
      prepared.el === el &&
      prepared.op === op &&
      !observer.takeRecords().length;
    invalidate();
    if (!ok) fail("changed");
    if (op === "click") {
      el.click();
    } else {
      if (typeof command.value !== "string" || command.value.length > 256)
        fail();
      if (el.type === "number" && command.value !== "") {
        const probe = document.createElement("input");
        probe.type = "number";
        probe.value = command.value;
        if (!probe.value) fail();
      }
      el.value = command.value;
      el.dispatchEvent(new Event("input", { bubbles: true }));
      if (find(selector) !== el || kind(el) !== "field" || !visible(el))
        fail("changed");
      el.dispatchEvent(new Event("change", { bubbles: true }));
    }
    return { performed: true };
  }
  globalThis.naroTestDom = (command) => {
    try {
      return dispatch(command);
    } catch (e) {
      return {
        error: ["ambiguous", "changed", "target_unavailable"].includes(
          e.message,
        )
          ? e.message
          : "unknown",
      };
    }
  };
  return { key: binding, url };
})();
