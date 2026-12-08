// Subtle stardust fidget micro-interaction for AI thinking/waiting phases.

const STARDUST_COUNT = 15;
const FADE_OUT_SECS = 0.6;
const FADE_IN_TAU = 0.34;
const POINTER_RADIUS = 115;
const TRAIL_MAX_POINTS = 5;

const EFFORT_PALETTES = [
  ["#0d645d", "#21a78d", "#83e6c3"],
  ["#164b91", "#3484e5", "#91cafa"],
  ["#322173", "#6450d6", "#ab9cf4"],
  ["#4c1687", "#8e2be4", "#c290f9"],
  ["#681580", "#af2deb", "#e0a0fb"],
  ["#863300", "#e87518", "#ffc480"],
  ["#890d3c", "#df3859", "#ff9a9f"],
];

function expAlpha(dt, tau) {
  return dt > 0 && tau > 0 ? 1 - Math.exp(-dt / tau) : 0;
}

function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

function parseHex(hex) {
  const clean = String(hex || "").trim().replace(/^#/, "");
  if (clean.length === 3) {
    return [
      parseInt(clean[0] + clean[0], 16),
      parseInt(clean[1] + clean[1], 16),
      parseInt(clean[2] + clean[2], 16),
    ];
  }
  if (clean.length === 6) {
    return [
      parseInt(clean.slice(0, 2), 16),
      parseInt(clean.slice(2, 4), 16),
      parseInt(clean.slice(4, 6), 16),
    ];
  }
  return null;
}

function parseRgb(cssColor) {
  const hex = parseHex(cssColor);
  if (hex && hex.every(Number.isFinite)) return hex;
  const match = String(cssColor || "").match(/rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)/i);
  if (match) {
    return [Number(match[1]), Number(match[2]), Number(match[3])];
  }
  return null;
}

function lerpRgb(a, b, t) {
  return [
    Math.round(a[0] + (b[0] - a[0]) * t),
    Math.round(a[1] + (b[1] - a[1]) * t),
    Math.round(a[2] + (b[2] - a[2]) * t),
  ];
}

function rgbaStr(rgb, alpha) {
  const a = clamp(alpha, 0, 1);
  return `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, ${a.toFixed(4)})`;
}

function fract(value) {
  return value - Math.floor(value);
}

function createParticles() {
  const particles = [];
  for (let i = 0; i < STARDUST_COUNT; i++) {
    const frac = fract(i * 0.61803398875 + 0.17);
    const spread = (i + 0.5) / STARDUST_COUNT;
    const centered = 0.5 + (spread - 0.5) * 0.88;
    const homeNx = clamp(centered + (frac - 0.5) * 0.08, 0.06, 0.94);
    const homeNy = 0.2 + fract(i * 0.38196601125 + 0.29) * 0.68;

    particles.push({
      homeNx,
      homeNy,
      ox: 0,
      oy: 0,
      vx: 0,
      vy: 0,
      radius: 1.35 + ((i * 7) % 5) * 0.25,
      phase: i * 1.43 + frac * Math.PI * 2 * 0.35,
      freqX: 0.32 + ((i * 3) % 5) * 0.055,
      freqY: 0.26 + ((i * 5) % 4) * 0.06,
      driftAmpX: 7 + (i % 4) * 2.2,
      driftAmpY: 3.2 + (i % 3) * 1.5,
      twinkleSpeed: 0.7 + ((i * 11) % 6) * 0.16,
      colorMix: ((i * 3) % 7) / 6,
      alphaScale: 0.62 + ((i * 5) % 4) * 0.12,
      swirlSign: i % 2 === 0 ? 1 : -1,
      trail: [],
    });
  }
  return particles;
}

export function isThinkingWaiting(view, { isNewView, chatPage } = {}) {
  if (!view || (typeof isNewView === "function" && isNewView(view)) || view.stopping) {
    return false;
  }
  if (view.activePane === "routing" && !view.routingSide) {
    return false;
  }
  const chatGroup = chatPage?.querySelector("#chat-group");
  if (chatGroup?.hidden) {
    return false;
  }
  if (!view.busy && !view.run && !view.sending) {
    return false;
  }
  const snap = view.snapshot;
  if (!snap) {
    return true;
  }
  if (view.run && snap.id && snap.id !== view.run) {
    return true;
  }
  if (snap.status !== "running") {
    return false;
  }

  const sent = (snap.follow_ups || []).filter(entry => entry.delivery === "sent");
  const lastPromptId = sent.at(-1)?.id ?? null;
  let activeReply = null;
  if (Array.isArray(snap.replies) && snap.replies.length) {
    activeReply = snap.replies.find(reply => reply.after === lastPromptId) ?? snap.replies.at(-1);
  } else if (sent.length) {
    const last = sent.at(-1);
    activeReply = {text: last.output || "", work: last.work};
  } else {
    activeReply = {
      text: [snap.output, snap.draft].filter(Boolean).join("\n\n"),
      work: snap.work,
    };
  }

  const hasBodyText = Boolean((activeReply?.text || "").trim());
  const steps = activeReply?.work?.steps || [];
  const hasRunningStep = steps.some(
    step =>
      step.status === "running" &&
      (step.kind === "thinking" ||
        step.kind === "reasoning" ||
        step.kind === "tool" ||
        step.kind === "command")
  );
  return !hasBodyText || hasRunningStep;
}

export function createThinkingFidget({
  chatPage,
  getView,
  isNewView,
  reducedMotion,
}) {
  if (!chatPage) {
    return {
      sync() {},
      reset() {},
      destroy() {},
    };
  }

  if (getComputedStyle(chatPage).position === "static") {
    chatPage.style.position = "relative";
  }
  if (getComputedStyle(chatPage).isolation === "auto") {
    chatPage.style.isolation = "isolate";
  }

  const canvas = document.createElement("canvas");
  canvas.className = "thinking-fidget-canvas";
  canvas.setAttribute("aria-hidden", "true");
  canvas.style.position = "absolute";
  canvas.style.inset = "0";
  canvas.style.width = "100%";
  canvas.style.height = "100%";
  canvas.style.pointerEvents = "none";
  canvas.style.zIndex = "-1";

  const waveEl = chatPage.querySelector(".composer-effort-wave");
  const composerWrap = chatPage.querySelector("#composer-wrap");
  if (waveEl?.nextSibling) {
    chatPage.insertBefore(canvas, waveEl.nextSibling);
  } else if (composerWrap) {
    chatPage.insertBefore(canvas, composerWrap);
  } else {
    chatPage.append(canvas);
  }

  const ctx = canvas.getContext("2d");
  const particles = createParticles();

  const state = {
    raf: 0,
    visibility: 0,
    lastTime: 0,
    pointerInside: false,
    pointerX: 0,
    pointerY: 0,
    lastPointerValid: false,
    lastPointerX: 0,
    lastPointerY: 0,
    pointerVx: 0,
    pointerVy: 0,
    rightHold: false,
    gatherPulse: 0,
    gatherX: null,
    gatherY: null,
    wasGathering: false,
    downInfo: null,
    backingW: 0,
    backingH: 0,
  };

  function canAnimate() {
    return Boolean(
      ctx &&
      !reducedMotion?.matches &&
      document.visibilityState !== "hidden" &&
      !chatPage.inert
    );
  }

  function resolvePalette() {
    const dark = document.documentElement.dataset.theme === "dark";
    const effortColor = chatPage.style.getPropertyValue("--composer-effort").trim().toLowerCase();
    const matched = effortColor
      ? EFFORT_PALETTES.find(stops => stops[1].toLowerCase() === effortColor)
      : null;

    if (matched) {
      const darkRgb = parseRgb(matched[0]);
      const midRgb = parseRgb(matched[1]);
      const lightRgb = parseRgb(matched[2]);
      if (darkRgb && midRgb && lightRgb) {
        return dark
          ? {core: lightRgb, mid: midRgb, halo: midRgb, dark}
          : {core: lerpRgb(darkRgb, midRgb, 0.45), mid: midRgb, halo: lerpRgb(midRgb, lightRgb, 0.35), dark};
      }
    }

    const accentStr = getComputedStyle(chatPage).getPropertyValue("--accent").trim();
    const accent = parseRgb(accentStr) || (dark ? [130, 183, 245] : [37, 99, 184]);
    return dark
      ? {core: lerpRgb(accent, [255, 255, 255], 0.32), mid: accent, halo: accent, dark}
      : {core: accent, mid: accent, halo: accent, dark};
  }

  function measureZones() {
    const pageRect = chatPage.getBoundingClientRect();
    if (pageRect.width <= 0 || pageRect.height <= 0) return null;

    const chatGroup = chatPage.querySelector("#chat-group");
    const paneRect = chatGroup && !chatGroup.hidden ? chatGroup.getBoundingClientRect() : pageRect;
    const leftEdge = Math.max(0, paneRect.left - pageRect.left);
    const rightEdge = Math.min(pageRect.width, paneRect.right - pageRect.left);

    const topbar = chatPage.querySelector("#conversation-topbar");
    const composerAnchor = chatPage.querySelector("#composer") || composerWrap;
    const topLimit = Math.max(0, (topbar ? topbar.getBoundingClientRect().bottom : pageRect.top) - pageRect.top) + 6;
    const composerTop = (composerAnchor ? composerAnchor.getBoundingClientRect().top : pageRect.bottom) - pageRect.top;
    const bandBottom = Math.min(pageRect.height - 4, composerTop - 4);
    const availH = bandBottom - topLimit;
    const paneWidth = rightEdge - leftEdge;
    if (paneWidth < 48 || availH < 24) return null;

    const bandHeight = Math.min(availH, clamp(availH * 0.28, 84, 148));
    const bandTop = Math.max(topLimit, bandBottom - bandHeight);
    const insetX = clamp(paneWidth * 0.03, 8, 20);
    const left = leftEdge + insetX;
    const right = rightEdge - insetX;
    if (right <= left + 16 || bandBottom <= bandTop + 16) return null;

    return {
      pageWidth: pageRect.width,
      pageHeight: pageRect.height,
      chat: {left: leftEdge, top: topLimit - 6, right: rightEdge, bottom: bandBottom + 4},
      band: {
        left,
        top: bandTop,
        right,
        bottom: bandBottom,
        width: right - left,
        height: bandBottom - bandTop,
        cx: (left + right) * 0.5,
        cy: (bandTop + bandBottom) * 0.5,
      },
    };
  }

  function ensureCanvasSize(width, height) {
    if (!ctx) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const targetW = Math.max(1, Math.round(width * dpr));
    const targetH = Math.max(1, Math.round(height * dpr));
    if (state.backingW !== targetW || state.backingH !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
      state.backingW = targetW;
      state.backingH = targetH;
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  }

  function clearCanvas() {
    if (!ctx || state.backingW === 0 || state.backingH === 0) return;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, state.backingW, state.backingH);
  }

  function resetParticles() {
    for (const p of particles) {
      p.ox = 0;
      p.oy = 0;
      p.vx = 0;
      p.vy = 0;
      p.trail.length = 0;
    }
  }

  function reset() {
    if (state.raf) {
      cancelAnimationFrame(state.raf);
      state.raf = 0;
    }
    state.visibility = 0;
    state.lastTime = 0;
    state.lastPointerValid = false;
    state.pointerVx = 0;
    state.pointerVy = 0;
    state.rightHold = false;
    state.gatherPulse = 0;
    state.gatherX = null;
    state.gatherY = null;
    state.wasGathering = false;
    resetParticles();
    clearCanvas();
  }

  function schedule() {
    if (!state.raf && canAnimate()) {
      state.raf = requestAnimationFrame(tick);
    }
  }

  function inRect(x, y, rect, pad = 0) {
    return (
      x >= rect.left - pad &&
      x <= rect.right + pad &&
      y >= rect.top - pad &&
      y <= rect.bottom + pad
    );
  }

  function tick(now) {
    state.raf = 0;
    if (!canAnimate()) {
      reset();
      return;
    }

    const active = isThinkingWaiting(getView(), {isNewView, chatPage});
    if (!active && state.visibility <= 0) {
      state.lastTime = 0;
      clearCanvas();
      return;
    }

    const zones = measureZones();
    if (!zones) {
      reset();
      return;
    }

    const wasHidden = state.visibility <= 0;
    const dt = state.lastTime ? clamp((now - state.lastTime) / 1000, 0, 0.08) : 0;
    state.lastTime = now;
    const timeSec = now / 1000;

    if (active) {
      if (wasHidden) {
        resetParticles();
        for (const p of particles) p.oy = 8;
      }
      if (dt > 0) {
        state.visibility = Math.min(1, state.visibility + (1 - state.visibility) * expAlpha(dt, FADE_IN_TAU));
        if (state.visibility > 0.998) state.visibility = 1;
      } else if (state.visibility === 0) {
        state.visibility = 0.02;
      }
    } else {
      state.gatherPulse = 0;
      state.wasGathering = false;
      if (dt > 0) {
        state.visibility = Math.max(0, state.visibility - dt / FADE_OUT_SECS);
      }
      if (state.visibility <= 0) {
        reset();
        return;
      }
    }

    const {band, chat} = zones;
    const pointerInChat = state.pointerInside && inRect(state.pointerX, state.pointerY, chat);
    if (pointerInChat) {
      if (state.lastPointerValid && dt > 1e-4) {
        const rawVx = (state.pointerX - state.lastPointerX) / dt;
        const rawVy = (state.pointerY - state.lastPointerY) / dt;
        const rawLen = Math.hypot(rawVx, rawVy);
        const cap = rawLen > 900 ? 900 / rawLen : 1;
        const smooth = expAlpha(dt, 0.045);
        state.pointerVx += (rawVx * cap - state.pointerVx) * smooth;
        state.pointerVy += (rawVy * cap - state.pointerVy) * smooth;
      } else {
        state.pointerVx = 0;
        state.pointerVy = 0;
      }
      state.lastPointerValid = true;
      state.lastPointerX = state.pointerX;
      state.lastPointerY = state.pointerY;
    } else {
      state.lastPointerValid = false;
      const decay = 1 - expAlpha(dt, 0.08);
      state.pointerVx *= decay;
      state.pointerVy *= decay;
    }

    if (state.gatherPulse > 0) {
      state.gatherPulse = Math.max(0, state.gatherPulse - dt);
    }
    const gatheringHold = active && state.rightHold && pointerInChat;
    const gathering = gatheringHold || (active && state.gatherPulse > 0);
    const gatherX = clamp(
      gatheringHold ? state.pointerX : (state.gatherX ?? band.cx),
      band.left,
      band.right
    );
    const gatherY = clamp(
      gatheringHold ? state.pointerY : (state.gatherY ?? band.cy),
      band.top,
      band.bottom
    );
    const justReleased = state.wasGathering && !gathering;
    state.wasGathering = gathering;

    const ptrSpeed = Math.hypot(state.pointerVx, state.pointerVy);
    const damping = Math.exp(-3.2 * dt);
    const hoverActive = active && pointerInChat && inRect(state.pointerX, state.pointerY, band, 44);

    for (const p of particles) {
      const anchorX = band.left + p.homeNx * band.width;
      const anchorY = band.top + p.homeNy * band.height;
      let restOx = Math.sin(timeSec * p.freqX + p.phase) * p.driftAmpX;
      let restOy = Math.cos(timeSec * p.freqY + p.phase * 1.31) * p.driftAmpY;
      if (!active) {
        restOy += (1 - state.visibility) * 18;
      }

      if (dt > 0) {
        const wx = anchorX + p.ox;
        const wy = anchorY + p.oy;

        if (hoverActive) {
          const dx = wx - state.pointerX;
          const dy = wy - state.pointerY;
          const dist = Math.hypot(dx, dy);
          if (dist < POINTER_RADIUS) {
            const falloff = (1 - dist / POINTER_RADIUS) ** 2;
            const rx = dist > 1e-3 ? dx / dist : Math.cos(p.phase);
            const ry = dist > 1e-3 ? dy / dist : Math.sin(p.phase);
            const tx = -ry * p.swirlSign;
            const ty = rx * p.swirlSign;
            p.vx += rx * (falloff * 145 * dt) + tx * (falloff * (52 + 0.11 * ptrSpeed) * dt) + state.pointerVx * (falloff * 0.36 * dt);
            p.vy += ry * (falloff * 145 * dt) + ty * (falloff * (52 + 0.11 * ptrSpeed) * dt) + state.pointerVy * (falloff * 0.36 * dt);
          }
        }

        if (gathering) {
          const gx = gatherX - wx;
          const gy = gatherY - wy;
          const dist = Math.hypot(gx, gy);
          if (dist > 1e-3) {
            const dirX = gx / dist;
            const dirY = gy / dist;
            const tx = -dirY * p.swirlSign;
            const ty = dirX * p.swirlSign;
            const pull = Math.min(240, dist * 4.8);
            p.vx += dirX * (pull * dt) + tx * (28 * dt);
            p.vy += dirY * (pull * dt) + ty * (28 * dt);
          }
        } else if (justReleased) {
          const ax = wx - gatherX;
          const ay = wy - gatherY;
          const dist = Math.hypot(ax, ay);
          const rx = dist > 1e-3 ? ax / dist : Math.cos(p.phase);
          const ry = dist > 1e-3 ? ay / dist : Math.sin(p.phase);
          p.vx += rx * 64;
          p.vy += ry * 64;
        }

        const springK = active ? 4.2 : 3.0;
        p.vx = (p.vx + (restOx - p.ox) * (springK * dt)) * damping;
        p.vy = (p.vy + (restOy - p.oy) * (springK * dt)) * damping;
        const speed = Math.hypot(p.vx, p.vy);
        if (speed > 360) {
          const scale = 360 / speed;
          p.vx *= scale;
          p.vy *= scale;
        }
        p.ox = clamp(p.ox + p.vx * dt, -band.width * 0.45, band.width * 0.45);
        p.oy = clamp(p.oy + p.vy * dt, -band.height * 0.75, band.height * 0.75);

        if (p.vx * p.vx + p.vy * p.vy > 144 || p.trail.length > 0) {
          p.trail.push([p.ox, p.oy]);
          while (p.trail.length > TRAIL_MAX_POINTS) p.trail.shift();
        }
      }
    }

    ensureCanvasSize(zones.pageWidth, zones.pageHeight);
    ctx.clearRect(0, 0, zones.pageWidth, zones.pageHeight);
    ctx.save();
    ctx.beginPath();
    ctx.rect(chat.left, chat.top, chat.right - chat.left, chat.bottom - chat.top);
    ctx.clip();

    const palette = resolvePalette();
    const ease = state.visibility * state.visibility * (3 - 2 * state.visibility);
    const masterAlpha = (palette.dark ? 0.44 : 0.34) * ease;

    for (const p of particles) {
      const anchorX = band.left + p.homeNx * band.width;
      const anchorY = band.top + p.homeNy * band.height;
      const px = anchorX + p.ox;
      const py = anchorY + p.oy;
      if (!inRect(px, py, band, 24)) continue;

      const twinkle = 0.76 + 0.24 * Math.sin(timeSec * (0.85 + p.twinkleSpeed) + p.phase);
      const alpha = p.alphaScale * twinkle * masterAlpha;
      const baseRgb = lerpRgb(palette.mid, palette.core, p.colorMix);

      if (p.trail.length >= 2 && p.vx * p.vx + p.vy * p.vy > 100) {
        const count = p.trail.length;
        ctx.lineCap = "round";
        ctx.lineWidth = Math.max(0.9, p.radius * 0.85);
        for (let i = 1; i < count; i++) {
          const [ox0, oy0] = p.trail[i - 1];
          const [ox1, oy1] = p.trail[i];
          const strokeAlpha = alpha * 0.22 * (i / count);
          ctx.strokeStyle = rgbaStr(baseRgb, strokeAlpha);
          ctx.beginPath();
          ctx.moveTo(anchorX + ox0, anchorY + oy0);
          ctx.lineTo(anchorX + ox1, anchorY + oy1);
          ctx.stroke();
        }
      }

      ctx.fillStyle = rgbaStr(palette.halo, alpha * 0.14);
      ctx.beginPath();
      ctx.arc(px, py, p.radius * 3.4, 0, Math.PI * 2);
      ctx.fill();

      ctx.fillStyle = rgbaStr(baseRgb, alpha * 0.34);
      ctx.beginPath();
      ctx.arc(px, py, p.radius * 1.85, 0, Math.PI * 2);
      ctx.fill();

      ctx.fillStyle = rgbaStr(palette.core, alpha * 0.88);
      ctx.beginPath();
      ctx.arc(px, py, p.radius, 0, Math.PI * 2);
      ctx.fill();
    }

    ctx.restore();
    schedule();
  }

  function sync() {
    if (!canAnimate()) {
      reset();
      return;
    }
    const active = isThinkingWaiting(getView(), {isNewView, chatPage});
    if (active || state.visibility > 0) {
      schedule();
    } else if (state.raf) {
      cancelAnimationFrame(state.raf);
      state.raf = 0;
    }
  }

  function toPageCoords(clientX, clientY) {
    const rect = chatPage.getBoundingClientRect();
    return {x: clientX - rect.left, y: clientY - rect.top};
  }

  function isBlankChatTarget(target) {
    if (!(target instanceof Element)) return false;
    if (!chatPage.contains(target)) return false;
    return !target.closest(
      "a, button, input, textarea, select, summary, label, [role='button'], [role='tab'], .composer-wrap, .topbar, dialog, .agent-popover, .model-panel"
    );
  }

  const onPointerMove = event => {
    if (event.pointerType === "touch") return;
    const pos = toPageCoords(event.clientX, event.clientY);
    state.pointerX = pos.x;
    state.pointerY = pos.y;
    state.pointerInside = true;
    if ((event.buttons & 2) === 0 && state.rightHold) {
      state.rightHold = false;
    }
    if (canAnimate() && (state.visibility > 0 || isThinkingWaiting(getView(), {isNewView, chatPage}))) {
      schedule();
    }
  };

  const onPointerLeave = () => {
    state.pointerInside = false;
    state.rightHold = false;
  };

  const onPointerDown = event => {
    const pos = toPageCoords(event.clientX, event.clientY);
    state.pointerX = pos.x;
    state.pointerY = pos.y;
    state.pointerInside = true;
    if (event.button === 2) {
      state.rightHold = true;
      state.gatherX = pos.x;
      state.gatherY = pos.y;
      if (canAnimate() && isThinkingWaiting(getView(), {isNewView, chatPage})) {
        schedule();
      }
      return;
    }
    if (event.button === 0) {
      state.downInfo = {
        id: event.pointerId,
        x: event.clientX,
        y: event.clientY,
        time: performance.now(),
        blank: isBlankChatTarget(event.target),
      };
    }
  };

  const onPointerUp = event => {
    if (event.button === 2) {
      state.rightHold = false;
      return;
    }
    const down = state.downInfo;
    state.downInfo = null;
    if (event.button !== 0 || !down || down.id !== event.pointerId || !down.blank) return;
    if (Math.hypot(event.clientX - down.x, event.clientY - down.y) >= 6) return;
    if (performance.now() - down.time >= 350) return;
    if (window.getSelection?.()?.toString()) return;
    if (!canAnimate() || !isThinkingWaiting(getView(), {isNewView, chatPage})) return;

    const pos = toPageCoords(event.clientX, event.clientY);
    state.gatherPulse = 0.42;
    state.gatherX = pos.x;
    state.gatherY = pos.y;
    schedule();
  };

  const onPointerCancel = () => {
    state.rightHold = false;
    state.downInfo = null;
  };

  const onWindowBlur = () => {
    state.rightHold = false;
    state.pointerInside = false;
    state.downInfo = null;
  };

  chatPage.addEventListener("pointermove", onPointerMove, {passive: true});
  chatPage.addEventListener("pointerleave", onPointerLeave, {passive: true});
  chatPage.addEventListener("pointerdown", onPointerDown, {passive: true});
  chatPage.addEventListener("pointerup", onPointerUp, {passive: true});
  chatPage.addEventListener("pointercancel", onPointerCancel, {passive: true});
  window.addEventListener("blur", onWindowBlur);

  function destroy() {
    reset();
    chatPage.removeEventListener("pointermove", onPointerMove);
    chatPage.removeEventListener("pointerleave", onPointerLeave);
    chatPage.removeEventListener("pointerdown", onPointerDown);
    chatPage.removeEventListener("pointerup", onPointerUp);
    chatPage.removeEventListener("pointercancel", onPointerCancel);
    window.removeEventListener("blur", onWindowBlur);
    canvas.remove();
  }

  return {sync, reset, destroy};
}
