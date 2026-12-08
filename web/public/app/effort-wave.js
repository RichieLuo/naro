// Composer effort wave: home-page water-wave physics, ripples, light particles,
// and the soft horizontal color flow when the reasoning-effort tier changes.

const EFFORT_PALETTES = [
  ["#0d645d", "#21a78d", "#83e6c3"],
  ["#164b91", "#3484e5", "#91cafa"],
  ["#322173", "#6450d6", "#ab9cf4"],
  ["#4c1687", "#8e2be4", "#c290f9"],
  ["#681580", "#af2deb", "#e0a0fb"],
  ["#863300", "#e87518", "#ffc480"],
  ["#890d3c", "#df3859", "#ff9a9f"],
];

const WAVE_POINTS = 49;
const WAVE_COUPLING = 190;
const WAVE_DAMPING = 3.0;
const WAVE_EDGE_DAMPING = 1.4;
const WAVE_FIXED_STEP = 1 / 120;
const WAVE_ENERGY_FLOOR = 0.0004;
const WAVE_CREST_SCALE = 1.2;
const PALETTE_SWEEP_MS = 550;
const PALETTE_SWEEP_EDGE = 0.14;
const TYPING_ATTACK_MS = 55;
const TYPING_PULSE_MS = 500;
const TYPING_MAX_HEIGHT = 0.032;
const LAUNCH_GATHER_MS = 180;
const LAUNCH_SPREAD_MS = 900;

function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

function expAlpha(dt, tau) {
  return dt > 0 && tau > 0 ? 1 - Math.exp(-dt / tau) : 0;
}

function smoothstep(t) {
  const x = clamp(t, 0, 1);
  return x * x * (3 - 2 * x);
}

function typingHeightAt(pulse, now) {
  const age = now - pulse.start;
  const attack = smoothstep(age / TYPING_ATTACK_MS);
  const release = smoothstep((age - TYPING_ATTACK_MS) / (TYPING_PULSE_MS - TYPING_ATTACK_MS));
  return (pulse.from + (pulse.peak - pulse.from) * attack) * (1 - release);
}

function typingDisplacementAt(pulse, now, x) {
  if (!pulse) return 0;
  const distance = (x - pulse.center) / pulse.radius;
  return typingHeightAt(pulse, now) * Math.max(0, 1 - distance * distance) ** 2;
}

function launchDisplacementAt(pulse, now, x) {
  const height = 0.105;
  const age = now - pulse.start;
  const distance = Math.abs(x - pulse.center);
  if (age < LAUNCH_GATHER_MS) {
    const gather = smoothstep(age / LAUNCH_GATHER_MS);
    const width = 0.18 - 0.08 * gather;
    const typing = typingDisplacementAt(pulse.typing, now, x);
    return typing * (1 - gather) + height * gather * Math.exp(-((distance / width) ** 2));
  }

  const spread = clamp((age - LAUNCH_GATHER_MS) / LAUNCH_SPREAD_MS, 0, 1);
  const front = spread * Math.max(pulse.center, 1 - pulse.center);
  const width = 0.10 + 0.035 * spread;
  return height * (1 - smoothstep(spread)) * Math.exp(-(((distance - front) / width) ** 2));
}

function hexToRgb(hex) {
  const clean = String(hex || "").trim().replace(/^#/, "");
  if (clean.length !== 6) return null;
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

function lerpRgb(a, b, t) {
  return [
    Math.round(a[0] + (b[0] - a[0]) * t),
    Math.round(a[1] + (b[1] - a[1]) * t),
    Math.round(a[2] + (b[2] - a[2]) * t),
  ];
}

function rgbCss(rgb) {
  return `rgb(${rgb[0]}, ${rgb[1]}, ${rgb[2]})`;
}

export function createEffortWave({chatPage, getView, isNewView, reducedMotion}) {
  const wave = chatPage?.querySelector(".composer-effort-wave");
  if (!chatPage || !wave) {
    return {
      sync() {},
      reset() {},
      triggerRipple() {},
      triggerLaunchPulse() {},
      triggerTypingPulse() {},
      crestX() {
        return null;
      },
      crestYAt() {
        return 0;
      },
    };
  }

  const canvas = document.createElement("canvas");
  canvas.className = "composer-effort-physics";
  canvas.setAttribute("aria-hidden", "true");
  wave.append(canvas);
  const ctx = canvas.getContext("2d");

  const state = {
    raf: 0,
    lastTime: 0,
    followWeight: 0,
    smoothX: 0.5,
    smoothY: 0.5,
    targetX: 0.5,
    targetY: 0.5,
    pointerInside: false,
    wasHome: false,
    releasingFromHome: false,
    lastRawX: null,
    heights: new Float64Array(WAVE_POINTS),
    velocities: new Float64Array(WAVE_POINTS),
    energy: 0,
    particles: [],
    paletteIndex: -1,
    fromIndex: -1,
    transitionStart: -1,
    transitionDuration: 0,
    surge: 0,
    typingPulse: null,
    launchPulse: null,
  };

  function canAnimate() {
    return Boolean(
      wave &&
      chatPage.classList.contains("has-effort-wave") &&
      !reducedMotion?.matches &&
      document.visibilityState !== "hidden" &&
      !chatPage.inert
    );
  }

  function measureEnergy() {
    let energy = 0;
    for (let i = 0; i < WAVE_POINTS; i++) {
      energy += state.velocities[i] * state.velocities[i];
    }
    for (let i = 0; i < WAVE_POINTS - 1; i++) {
      const diff = state.heights[i + 1] - state.heights[i];
      energy += WAVE_COUPLING * diff * diff;
    }
    return energy / WAVE_POINTS;
  }

  function excite(normX, impulse, radius) {
    const center = clamp(normX, 0, 1) * (WAVE_POINTS - 1);
    const radiusPoints = Math.max(1, radius * (WAVE_POINTS - 1));
    for (let i = 0; i < WAVE_POINTS; i++) {
      const d = (i - center) / radiusPoints;
      state.velocities[i] += impulse * Math.exp(-(d * d));
    }
    state.energy = measureEnergy();
  }

  function advanceWave(dt) {
    const accel = new Float64Array(WAVE_POINTS);
    for (let i = 0; i < WAVE_POINTS; i++) {
      const left = i === 0 ? state.heights[1] : state.heights[i - 1];
      const right = i === WAVE_POINTS - 1 ? state.heights[WAVE_POINTS - 2] : state.heights[i + 1];
      accel[i] = WAVE_COUPLING * (left + right - 2 * state.heights[i]);
    }
    const damping = Math.exp(-WAVE_DAMPING * dt);
    const edgeDamping = Math.exp(-WAVE_EDGE_DAMPING * dt);
    for (let i = 0; i < WAVE_POINTS; i++) {
      state.velocities[i] = (state.velocities[i] + accel[i] * dt) * damping;
      state.heights[i] = (state.heights[i] + state.velocities[i] * dt) * damping;
      if (i === 0 || i === WAVE_POINTS - 1) {
        state.velocities[i] *= edgeDamping;
        state.heights[i] *= edgeDamping;
      }
    }
    state.energy = measureEnergy();
  }

  function advanceParticles(dt) {
    const GRAVITY = 0.3;
    const LIFETIME = 1.05;
    for (const particle of state.particles) {
      particle.y += particle.vy * dt;
      particle.vy -= GRAVITY * dt;
      particle.x += particle.vx * dt;
      if (particle.y < 0) {
        particle.y = 0;
        particle.vy = -particle.vy * 0.22;
        particle.vx *= 0.9;
      }
      particle.life -= dt / LIFETIME;
    }
    state.particles = state.particles.filter(particle => particle.life > 0);
  }

  function integratePhysics(dt) {
    let remaining = dt;
    while (remaining > 0) {
      const sub = Math.min(remaining, WAVE_FIXED_STEP);
      advanceWave(sub);
      remaining -= sub;
    }
    advanceParticles(dt);
  }

  function spawnParticles(normX, strength) {
    const count = Math.min(4, 2 + Math.floor(strength * 8));
    for (let k = 0; k < count; k++) {
      const spread = k - (count - 1) / 2;
      state.particles.push({
        x: clamp(normX + spread * 0.03, 0, 1),
        y: 0,
        vx: Math.sign(spread) * 0.015,
        vy: 0.06 + (k % 3) * 0.012,
        life: 1,
        size: 1 + (k % 2) * 0.5,
      });
    }
  }

  function applyFollow() {
    wave.style.setProperty("--effort-follow-x", (state.smoothX * 100).toFixed(3) + "%");
    wave.style.setProperty("--effort-follow-y", state.smoothY.toFixed(4));
    wave.style.setProperty("--effort-follow-weight", state.followWeight.toFixed(4));
  }

  function resolvePaletteIndex() {
    const hex = (chatPage.style.getPropertyValue("--composer-effort") || "").trim().toLowerCase();
    return EFFORT_PALETTES.findIndex(palette => palette[1].toLowerCase() === hex);
  }

  function detectPaletteChange() {
    const index = resolvePaletteIndex();
    if (index < 0) {
      if (state.paletteIndex >= 0) {
        state.paletteIndex = -1;
        state.fromIndex = -1;
        state.transitionStart = -1;
        state.transitionDuration = 0;
        state.surge = 0;
      }
      return;
    }
    if (index === state.paletteIndex) return;
    const previous = state.paletteIndex;
    state.fromIndex = previous < 0 ? index : previous;
    state.paletteIndex = index;
    if (previous < 0) {
      state.transitionStart = -1;
      state.transitionDuration = 0;
      state.surge = 0;
      return;
    }
    state.transitionStart = performance.now();
    state.transitionDuration = PALETTE_SWEEP_MS;
    const rising = index > previous;
    state.surge = Math.max(state.surge, rising ? 0.045 : 0.016);
    schedule();
  }

  function paletteIndexSafe(index) {
    return EFFORT_PALETTES[clamp(index < 0 ? 0 : index, 0, EFFORT_PALETTES.length - 1)];
  }

  function columnColor(timeMs, x) {
    if (state.transitionDuration <= 0) return paletteIndexSafe(state.paletteIndex)[1];
    const t = clamp((timeMs - state.transitionStart) / state.transitionDuration, 0, 1);
    const front = smoothstep(t) * (1 + PALETTE_SWEEP_EDGE);
    const local = clamp((front - x) / PALETTE_SWEEP_EDGE, 0, 1);
    const from = hexToRgb(paletteIndexSafe(state.fromIndex)[1]);
    const to = hexToRgb(paletteIndexSafe(state.paletteIndex)[1]);
    if (!from || !to) return paletteIndexSafe(state.paletteIndex)[1];
    return rgbCss(lerpRgb(from, to, smoothstep(local)));
  }

  function promptDisplacementAt(now, x) {
    return state.launchPulse
      ? launchDisplacementAt(state.launchPulse, now, x)
      : typingDisplacementAt(state.typingPulse, now, x);
  }

  function crestFraction(normX, displacement, promptDisplacement) {
    const distance = (normX - state.smoothX) / 0.21;
    const proximity = 0.76 + 0.24 * state.smoothY;
    const follow = state.followWeight * (0.44 * proximity * Math.exp(-(distance * distance)) - 0.15);
    return clamp(0.5 + follow + state.surge * 0.4 + displacement * WAVE_CREST_SCALE + promptDisplacement, 0.04, 0.96);
  }

  function crestFractionAt(normX, now) {
    normX = clamp(normX, 0, 1);
    const x = normX * (WAVE_POINTS - 1);
    const left = Math.floor(x);
    const right = Math.min(left + 1, WAVE_POINTS - 1);
    const t = x - left;
    const displacement = state.heights[left] * (1 - t) + state.heights[right] * t;
    return crestFraction(normX, displacement, promptDisplacementAt(now, normX));
  }

  function peakDisplacement() {
    let peak = 0;
    for (let i = 0; i < WAVE_POINTS; i++) {
      peak = Math.max(peak, Math.abs(state.heights[i]));
    }
    return peak;
  }

  function crestYAt(normX) {
    const rect = wave.getBoundingClientRect();
    if (rect.height <= 0) return rect.bottom;
    return rect.bottom - crestFractionAt(normX, state.lastTime || performance.now()) * rect.height;
  }

  function crestX() {
    return canAnimate() ? state.smoothX : null;
  }

  function clearCanvas() {
    if (!ctx) return;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, canvas.width, canvas.height);
  }

  function draw(now) {
    if (!ctx) return;
    const rect = wave.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const width = rect.width;
    const height = rect.height;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const backingW = Math.max(1, Math.round(width * dpr));
    const backingH = Math.max(1, Math.round(height * dpr));
    if (canvas.width !== backingW || canvas.height !== backingH) {
      canvas.width = backingW;
      canvas.height = backingH;
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);

    const transitioning = state.transitionDuration > 0 && now - state.transitionStart < state.transitionDuration;
    const ripplePeak = peakDisplacement();
    const drawWave = transitioning || ripplePeak > 0.008 || state.surge > 0.0005;
    const drawPulse = Boolean(state.typingPulse || state.launchPulse);
    if (!drawWave && !drawPulse && state.particles.length === 0) return;

    if (drawWave || drawPulse) {
      const dark = document.documentElement.dataset.theme === "dark";
      const opacity = dark ? 0.34 : 0.26;
      const color = hexToRgb(paletteIndexSafe(state.paletteIndex)[1]) || [0, 0, 0];
      const pulseGradient = drawPulse ? ctx.createLinearGradient(0, 0, width, 0) : null;

      ctx.save();
      ctx.beginPath();
      ctx.moveTo(0, height);
      for (let i = 0; i < WAVE_POINTS; i++) {
        const x = i / (WAVE_POINTS - 1);
        const pulse = promptDisplacementAt(now, x);
        ctx.lineTo(x * width, height - crestFraction(x, state.heights[i], pulse) * height);
        if (pulseGradient) {
          const strength = clamp(Math.abs(pulse) * 8, 0, 1);
          pulseGradient.addColorStop(x, `rgba(${color.join(",")}, ${strength})`);
        }
      }
      ctx.lineTo(width, height);
      ctx.closePath();

      if (transitioning) {
        const front = smoothstep(clamp((now - state.transitionStart) / state.transitionDuration, 0, 1)) *
          (1 + PALETTE_SWEEP_EDGE);
        const gradient = ctx.createLinearGradient(0, 0, width, 0);
        const newColor = rgbCss(color);
        const oldColor = rgbCss(hexToRgb(paletteIndexSafe(state.fromIndex)[1]) || [0, 0, 0]);
        gradient.addColorStop(0, newColor);
        gradient.addColorStop(clamp(front - PALETTE_SWEEP_EDGE, 0, 1), newColor);
        gradient.addColorStop(clamp(front, 0, 1), oldColor);
        gradient.addColorStop(1, oldColor);
        ctx.fillStyle = gradient;
        ctx.globalAlpha = opacity;
        ctx.fill();
      } else if (drawWave) {
        ctx.fillStyle = rgbCss(color);
        ctx.globalAlpha = opacity * clamp(ripplePeak * 6, 0, 1);
        ctx.fill();
      }
      if (pulseGradient) {
        ctx.fillStyle = pulseGradient;
        ctx.globalAlpha = opacity;
        ctx.fill();
      }

      // Soften the top silhouette vertically so the physics layer blends into the aurora wave.
      ctx.globalCompositeOperation = "destination-in";
      ctx.globalAlpha = 1;
      const mask = ctx.createLinearGradient(0, 0, 0, height);
      mask.addColorStop(0, "rgba(0, 0, 0, 0)");
      mask.addColorStop(0.35, "rgba(0, 0, 0, 0.45)");
      mask.addColorStop(1, "rgba(0, 0, 0, 1)");
      ctx.fillStyle = mask;
      ctx.fillRect(0, 0, width, height);
      ctx.restore();
    }

    for (const particle of state.particles) {
      const particleAlpha = clamp(particle.life, 0, 1) * 0.55;
      if (particleAlpha <= 0.01) continue;
      const px = clamp(particle.x, 0, 1) * width;
      const py = height - crestFractionAt(particle.x, now) * height - particle.y * height;
      ctx.fillStyle = columnColor(now, clamp(particle.x, 0, 1));
      ctx.globalAlpha = particleAlpha;
      ctx.beginPath();
      ctx.arc(px, py, particle.size * 1.6, 0, Math.PI * 2);
      ctx.fill();
      ctx.globalAlpha = 1;
    }
  }

  function updateFollow(dt) {
    const isHome = isNewView(getView());
    let targetWeight = 0;
    if (isHome) {
      state.wasHome = true;
      state.releasingFromHome = false;
      if (state.pointerInside) {
        targetWeight = 1;
        if (state.followWeight < 0.02) {
          state.smoothX = state.targetX;
          state.smoothY = state.targetY;
        }
        state.smoothX += (state.targetX - state.smoothX) * expAlpha(dt, 0.11);
        state.smoothY += (state.targetY - state.smoothY) * expAlpha(dt, 0.14);
        state.followWeight += (1 - state.followWeight) * expAlpha(dt, 0.24);
        if (state.followWeight > 0.998) state.followWeight = 1;
      } else {
        state.smoothX += (state.targetX - state.smoothX) * expAlpha(dt, 0.18);
        state.smoothY += (state.targetY - state.smoothY) * expAlpha(dt, 0.18);
        state.followWeight *= 1 - expAlpha(dt, 0.45);
        if (state.followWeight < 0.002) state.followWeight = 0;
      }
    } else {
      if (state.wasHome && state.followWeight > 0.002) state.releasingFromHome = true;
      state.wasHome = false;
      if (state.followWeight > 0) {
        if (state.releasingFromHome && state.pointerInside) {
          const grip = state.followWeight * state.followWeight;
          state.smoothX += (state.targetX - state.smoothX) * expAlpha(dt, 0.16) * grip * 0.45;
          state.smoothY += (state.targetY - state.smoothY) * expAlpha(dt, 0.20) * grip * 0.45;
        }
        const releaseTau = state.releasingFromHome ? 0.8 : 0.45;
        state.followWeight *= 1 - expAlpha(dt, releaseTau);
        if (state.followWeight < 0.002) {
          state.followWeight = 0;
          state.releasingFromHome = false;
        }
      } else {
        state.releasingFromHome = false;
      }
    }
    return targetWeight;
  }

  function updateSwipe(dt) {
    if (!isNewView(getView())) {
      state.lastRawX = null;
      return;
    }
    if (state.pointerInside && dt > 1e-4) {
      const velocity = state.lastRawX == null ? 0 : (state.targetX - state.lastRawX) / dt;
      state.lastRawX = state.targetX;
      const speed = Math.abs(velocity);
      if (speed > 0.5) {
        const impulse = clamp(clamp(velocity, -5, 5) * 0.05, -0.10, 0.10);
        excite(state.targetX, impulse, 0.10);
      }
    } else if (!state.pointerInside) {
      state.lastRawX = null;
    }
  }

  function schedule() {
    if (!state.raf && canAnimate()) {
      state.raf = requestAnimationFrame(tick);
    }
  }

  function tick(now) {
    state.raf = 0;
    if (!canAnimate()) {
      reset();
      return;
    }
    const dt = state.lastTime ? clamp((now - state.lastTime) / 1000, 0, 0.1) : 0;
    state.lastTime = now;

    const view = getView();
    const typing = state.typingPulse;
    if (typing && (typing.view !== view || !isNewView(view) || now - typing.start >= TYPING_PULSE_MS)) {
      state.typingPulse = null;
    }
    const launch = state.launchPulse;
    if (launch && (launch.view !== view || now - launch.start >= LAUNCH_GATHER_MS + LAUNCH_SPREAD_MS)) {
      state.launchPulse = null;
    }
    const targetWeight = updateFollow(dt);
    updateSwipe(dt);
    integratePhysics(dt);
    state.surge *= 1 - expAlpha(dt, 0.28);
    if (state.surge < 0.0005) state.surge = 0;
    applyFollow();
    draw(now);

    const transitioning = state.transitionDuration > 0 && now - state.transitionStart < state.transitionDuration;
    if (!transitioning && state.transitionDuration > 0) {
      state.fromIndex = state.paletteIndex;
      state.transitionDuration = 0;
    }
    const weightSettling = Math.abs(state.followWeight - targetWeight) > 0.002;
    const posSettling = isNewView(getView()) && state.followWeight > 0.002 &&
      (Math.abs(state.smoothX - state.targetX) > 0.0015 || Math.abs(state.smoothY - state.targetY) > 0.0015);
    const physicsSettling = state.energy > WAVE_ENERGY_FLOOR || state.particles.length > 0 ||
      state.surge > 0.0005 || transitioning || state.typingPulse || state.launchPulse;
    if (weightSettling || posSettling || physicsSettling) {
      schedule();
    } else {
      state.lastTime = 0;
    }
  }

  function sync() {
    if (!canAnimate()) {
      reset();
      return;
    }
    detectPaletteChange();
    const isHome = isNewView(getView());
    if (!isHome && state.wasHome && state.followWeight > 0.002) state.releasingFromHome = true;
    state.wasHome = isHome;
    if ((isHome && state.pointerInside) || state.followWeight > 0 || state.energy > WAVE_ENERGY_FLOOR ||
        state.particles.length > 0 || state.transitionDuration > 0 || state.typingPulse || state.launchPulse) {
      schedule();
    }
  }

  function reset() {
    if (state.raf) {
      cancelAnimationFrame(state.raf);
      state.raf = 0;
    }
    state.lastTime = 0;
    state.followWeight = 0;
    state.releasingFromHome = false;
    state.wasHome = isNewView(getView());
    state.lastRawX = null;
    state.heights.fill(0);
    state.velocities.fill(0);
    state.energy = 0;
    state.particles.length = 0;
    state.typingPulse = null;
    state.launchPulse = null;
    state.surge = 0;
    state.fromIndex = state.paletteIndex;
    state.transitionStart = -1;
    state.transitionDuration = 0;
    applyFollow();
    clearCanvas();
  }

  function triggerRipple(normX, strength = 1) {
    if (!canAnimate()) return;
    const s = clamp(strength, 0, 1);
    const center = clamp(normX, 0, 1) * (WAVE_POINTS - 1);
    for (let i = 0; i < WAVE_POINTS; i++) {
      const d = (i - center) / 2;
      state.heights[i] += s * 0.16 * Math.exp(-(d * d));
    }
    spawnParticles(normX, s);
    state.energy = measureEnergy();
    schedule();
  }

  function promptSpan(editor) {
    const bounds = wave.getBoundingClientRect();
    if (bounds.width <= 0) return null;
    const rect = editor.getBoundingClientRect();
    const left = clamp((rect.left - bounds.left) / bounds.width, 0, 1);
    const right = clamp((rect.right - bounds.left) / bounds.width, 0, 1);
    return right > left ? {center: (left + right) / 2, radius: (right - left) / 2} : null;
  }

  function triggerLaunchPulse(editor) {
    const view = getView();
    if (!canAnimate() || !isNewView(view)) return;
    const span = promptSpan(editor);
    if (!span) return;
    const typing = state.typingPulse?.view === view ? state.typingPulse : null;
    state.launchPulse = {view, center: span.center, start: performance.now(), typing};
    state.typingPulse = null;
    schedule();
  }

  function triggerTypingPulse(editor, intensity = 1) {
    const view = getView();
    if (!canAnimate() || !isNewView(view)) return;
    const span = promptSpan(editor);
    if (!span) return;
    const start = performance.now();
    const previous = state.typingPulse;
    const from = previous?.view === view ? typingHeightAt(previous, start) : 0;
    const peak = clamp(from + 0.015 * clamp(intensity, -1, 1), -0.009, TYPING_MAX_HEIGHT);
    state.typingPulse = {view, ...span, start, from, peak};
    schedule();
  }

  function isBlankChatTarget(target) {
    if (!(target instanceof Element)) return false;
    if (!chatPage.contains(target)) return false;
    return !target.closest(
      "a, button, input, textarea, select, summary, label, [role='button'], [role='tab'], .composer-wrap, .topbar, dialog, .agent-popover, .model-panel"
    );
  }

  function onPointerMove(event) {
    if (event.pointerType === "touch" && !chatPage.hasAttribute("data-wave-catch")) return;
    const rect = chatPage.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    state.targetX = clamp((event.clientX - rect.left) / rect.width, 0, 1);
    state.targetY = clamp((event.clientY - rect.top) / rect.height, 0, 1);
    state.pointerInside = true;
    if (canAnimate() && (isNewView(getView()) || state.followWeight > 0)) schedule();
  }

  function onPointerLeave() {
    state.pointerInside = false;
    state.lastRawX = null;
    if (state.followWeight > 0) schedule();
  }

  function onPointerDown(event) {
    if (event.pointerType === "touch") {
      onPointerMove(event);
      return;
    }
    if (event.button !== 0) return;
    if (!canAnimate() || !isNewView(getView())) return;
    if (!isBlankChatTarget(event.target)) return;
    const rect = chatPage.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const normX = clamp((event.clientX - rect.left) / rect.width, 0, 1);
    triggerRipple(normX, 0.6);
  }

  if (typeof MutationObserver !== "undefined") {
    const observer = new MutationObserver(detectPaletteChange);
    observer.observe(chatPage, {attributes: true, attributeFilter: ["style"]});
  }

  chatPage.addEventListener("pointermove", onPointerMove, {passive: true});
  chatPage.addEventListener("pointerleave", onPointerLeave, {passive: true});
  chatPage.addEventListener("pointerdown", onPointerDown, {passive: true});

  return {
    sync,
    reset,
    triggerRipple,
    triggerLaunchPulse,
    triggerTypingPulse,
    crestX,
    crestYAt,
  };
}
