const BEST_KEY = "narolink.wave-catch-best";
const CLICK_GAP_MS = 700;
const MAGNET_RADIUS = 104;
const MAX_OFFSET = 6.5;
const ORB_RADIUS = 4.5;
const GLOW_SCALE = 2.1;

const clamp = (value, low, high) => Math.max(low, Math.min(high, value));

function loadBest() {
  try {
    const best = Number(localStorage.getItem(BEST_KEY));
    return Number.isSafeInteger(best) && best > 0 ? best : 0;
  } catch {
    return 0;
  }
}

export function createHomePlayground({chatPage, getHome, nextGreeting, effortWave, reducedMotion, panels, t}) {
  const welcome = chatPage.querySelector("#new-view");
  const logo = welcome.querySelector(".welcome-logo");
  const image = logo.querySelector(".naro-brand");
  const greeting = welcome.querySelector("#welcome-greeting");
  const score = welcome.querySelector("#wave-catch-score");
  const prompt = chatPage.querySelector("#prompt");
  const conversation = chatPage.querySelector("#conversation");
  const composer = chatPage.querySelector(".composer");
  const dialogs = [...document.querySelectorAll("dialog, #conversation-layout")];
  const canvas = document.createElement("canvas");
  canvas.className = "home-playground-canvas";
  canvas.setAttribute("aria-hidden", "true");
  canvas.hidden = true;
  chatPage.prepend(canvas);
  const ctx = canvas.getContext("2d");

  let home = null;
  let frame = 0;
  let frameTime = 0;
  let pointer = null;
  let offsetX = 0, offsetY = 0, velocityX = 0, velocityY = 0;
  let clickedAt = -Infinity;
  let greetingFade;
  let lastPointerClick = -Infinity;
  let clickCount = 0;
  let active = false;
  let combo = 0;
  let best = loadBest();
  let missed = null;
  let spawnIn = 0;
  let spawnPosition = 0.5;
  let drops = [];
  let sparks = [];
  let orbs = [];

  function schedule() {
    if (!frame && !reducedMotion.matches && document.visibilityState !== "hidden") {
      frame = requestAnimationFrame(tick);
    }
  }

  function resetLogo() {
    pointer = null;
    offsetX = offsetY = velocityX = velocityY = 0;
    clickedAt = -Infinity;
    image.style.transform = "";
    greetingFade?.cancel();
  }

  function scatter(x, y, count, life) {
    for (let i = 0; i < count && sparks.length < 96; i++) {
      const angle = (i + 0.5) / count * Math.PI * 2;
      sparks.push({x, y, vx: Math.cos(angle) * 55, vy: -18 - Math.abs(Math.sin(angle)) * 74,
        radius: 1.1 + (i % 3) * 0.5, life: life * (0.78 + (i % 3) * 0.11)});
    }
  }

  function setActive(value) {
    active = value;
    chatPage.toggleAttribute("data-wave-catch", active);
    score.hidden = !active;
  }

  function dismiss() {
    lastPointerClick = -Infinity;
    clickCount = 0;
    if (!active) return;
    setActive(false);
    combo = 0;
    missed = null;
    for (const orb of orbs) scatter(orb.x, orb.y, 6, 0.32);
    for (const drop of drops) scatter(drop.x, drop.y, 2, 0.24);
    orbs = [];
    drops = [];
    schedule();
  }

  function sync() {
    const nextHome = !chatPage.inert && !dialogs.some(dialog => dialog.open) &&
      !panels.some(panel => !panel.hidden) ? getHome() : null;
    if (home !== nextHome) {
      dismiss();
      resetLogo();
      drops = [];
      home = nextHome;
    }
    if (reducedMotion.matches || document.visibilityState === "hidden") {
      dismiss();
      resetLogo();
      drops = [];
      sparks = [];
      canvas.hidden = true;
      if (frame) cancelAnimationFrame(frame);
      frame = frameTime = 0;
    }
  }

  function clickLogo(event) {
    sync();
    if (!home) return;
    nextGreeting();
    if (reducedMotion.matches) return;
    const now = performance.now();
    clickedAt = now;
    greetingFade?.cancel();
    greetingFade = greeting.animate([{opacity: 0.44}, {opacity: 1}], {duration: 170, easing: "ease-out"});
    if (ctx) {
      const rect = logo.getBoundingClientRect();
      const x = rect.left + rect.width / 2 + offsetX;
      const y = rect.top + rect.height / 2 + offsetY;
      if (drops.length >= 24) drops.splice(0, 4);
      for (let i = 0; i < 4; i++) {
        const spread = i - 1.5;
        drops.push({x: x + spread * 3, y: y + 6, vx: spread * 42, vy: -44 - (i % 3) * 18,
          radius: 1.8 + (i % 3) * 0.45, life: 4});
      }
      if (!active && event.detail > 0) {
        clickCount = now <= lastPointerClick + CLICK_GAP_MS ? clickCount + 1 : 1;
        lastPointerClick = now;
        if (clickCount === 5) {
          setActive(true);
          spawnIn = 0.18;
          spawnPosition = 0.5;
          renderScore(now);
        }
      }
    }
    schedule();
  }

  function updateLogo(now, dt) {
    if (!home) return false;
    let targetX = 0, targetY = 0;
    if (pointer && pointer.magnet) {
      const rect = logo.getBoundingClientRect();
      const dx = pointer.x - (rect.left + rect.width / 2);
      const dy = pointer.y - (rect.top + rect.height / 2);
      const distance = Math.hypot(dx, dy);
      const pull = Math.min(0.17 * Math.max(0, 1 - (distance / MAGNET_RADIUS) ** 2), MAX_OFFSET / Math.max(1, distance));
      targetX = dx * pull;
      targetY = dy * pull;
    }
    const step = Math.min(dt, 1 / 30);
    velocityX += ((targetX - offsetX) * 215 - velocityX * 18) * step;
    velocityY += ((targetY - offsetY) * 215 - velocityY * 18) * step;
    offsetX += velocityX * step;
    offsetY += velocityY * step;
    const distance = Math.hypot(offsetX, offsetY);
    if (distance > MAX_OFFSET) {
      offsetX *= MAX_OFFSET / distance;
      offsetY *= MAX_OFFSET / distance;
    }
    const age = Math.max(0, (now - clickedAt) / 1000);
    const moving = age < 0.5 || Math.hypot(velocityX, velocityY) > 0.2 ||
      Math.hypot(targetX - offsetX, targetY - offsetY) > 0.05;
    if (!moving) {
      offsetX = targetX;
      offsetY = targetY;
      velocityX = velocityY = 0;
    }
    const hover = Math.hypot(offsetX, offsetY) * 0.005;
    const squash = age < 0.5 ? -0.13 * Math.exp(-10 * age) * Math.cos(24 * age) : 0;
    image.style.transform = offsetX || offsetY || squash
      ? `translate(${offsetX}px, ${offsetY}px) rotate(${offsetX * 0.42}deg) scale(${1 + hover - 0.75 * squash}, ${1 + hover + squash})`
      : "";
    return moving;
  }

  function renderScore(now) {
    const fading = missed ? 1 - clamp((now - missed.at) / 420, 0, 1) : 0;
    const count = fading ? missed.count : combo;
    let caption = t("连击 {count}", {count});
    if (best > 0) caption += `  ·  ${t("最高 {count}", {count: best})}`;
    if (score.textContent !== caption) score.textContent = caption;
    score.style.opacity = String(fading ? 0.76 * fading : combo ? 0.76 : 0.55);
  }

  function waterSurface(bounds, top, composerTop) {
    const normX = x => clamp((x - bounds.left) / bounds.width, 0, 1);
    const waveX = effortWave.crestX();
    const x = waveX === null ? pointer?.x ?? bounds.left + bounds.width / 2 : bounds.left + waveX * bounds.width;
    const fallbackY = Math.max(top + 8, Math.min(composerTop - 16, bounds.bottom - Math.min(155, (bounds.bottom - top) * 0.26)));
    return {
      x,
      halfWidth: clamp(bounds.width * 0.09, 32, 84),
      yAt: waveX === null
        ? at => fallbackY + 14 * (1 - Math.exp(-(((at - x) / 98) ** 2)))
        : at => effortWave.crestYAt(normX(at)),
      splash(at, strength) {
        if (waveX !== null) effortWave.triggerRipple(normX(at), strength);
      },
    };
  }

  function updatePhysics(now, dt, bounds, top, water) {
    sparks = sparks.filter(spark => {
      spark.vy += 96 * dt;
      spark.x += spark.vx * dt;
      spark.y += spark.vy * dt;
      spark.life -= dt;
      return spark.life > 0;
    });
    drops = drops.filter(drop => {
      drop.vy += 415 * dt;
      drop.x = clamp(drop.x + drop.vx * dt, bounds.left, bounds.right);
      drop.y += drop.vy * dt;
      drop.life -= dt;
      const surface = water.yAt(drop.x);
      if (drop.vy > 0 && drop.y + drop.radius >= surface) {
        water.splash(drop.x, 0.29);
        scatter(drop.x, surface, 3, 0.34);
        return false;
      }
      return drop.life > 0;
    });
    if (!active) return;

    const pace = Math.min(12, combo);
    spawnIn -= dt;
    if (spawnIn <= 0 && orbs.length < 2) {
      const seed = spawnPosition;
      spawnPosition = (seed + 0.618034) % 1;
      orbs.push({x: bounds.left + bounds.width * (0.14 + seed * 0.72), y: top - ORB_RADIUS,
        vx: ((seed * 7) % 1 - 0.5) * 20, vy: 58 + pace * 1.5});
      spawnIn = 3.4 - pace * 0.075;
    }
    orbs = orbs.filter(orb => {
      orb.vy = Math.min(orb.vy + 35 * dt, 144 + pace * 2);
      orb.x = clamp(orb.x + orb.vx * dt, bounds.left, bounds.right);
      orb.y += orb.vy * dt;
      const surface = water.yAt(orb.x);
      if (orb.y + ORB_RADIUS < surface) return true;
      if (Math.abs(orb.x - water.x) <= water.halfWidth + ORB_RADIUS) {
        combo++;
        missed = null;
        if (combo > best) {
          best = combo;
          try { localStorage.setItem(BEST_KEY, String(best)); } catch { /* Keep the in-memory score. */ }
        }
        water.splash(orb.x, 0.67);
        scatter(orb.x, surface, 8, 0.55);
      } else if (combo) {
        missed = {count: combo, at: now};
        combo = 0;
      }
      return false;
    });
    renderScore(now);
  }

  function paintGlow(x, y, radiusX, radiusY, angle, alpha) {
    ctx.save();
    ctx.translate(x, y);
    ctx.rotate(angle);
    ctx.scale(radiusX, radiusY);
    ctx.globalAlpha = alpha;
    ctx.fillRect(-1, -1, 2, 2);
    ctx.restore();
  }

  function paintLight(x, y, radius, alpha) {
    const extent = radius * GLOW_SCALE;
    paintGlow(x, y, extent, extent, 0, alpha);
  }

  function paint(bounds, top, composerTop, water) {
    canvas.hidden = false;
    const dpr = Math.min(devicePixelRatio || 1, 2);
    const width = Math.max(1, Math.round(bounds.width * dpr));
    const height = Math.max(1, Math.round(bounds.height * dpr));
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;
    ctx.setTransform(dpr, 0, 0, dpr, -bounds.left * dpr, -bounds.top * dpr);
    ctx.clearRect(bounds.left, bounds.top, bounds.width, bounds.height);
    ctx.save();
    ctx.beginPath();
    ctx.rect(bounds.left, top, bounds.width, Math.max(0, composerTop - top));
    ctx.clip();
    const color = (chatPage.style.getPropertyValue("--home-playground-effort") || getComputedStyle(chatPage).getPropertyValue("--accent")).trim();
    ctx.strokeStyle = color;
    ctx.lineCap = "round";
    if (active) {
      ctx.lineWidth = 1.6;
      for (let i = 0; i < 12; i++) {
        const x = water.x + water.halfWidth * (i / 6 - 1);
        const next = x + water.halfWidth / 6;
        ctx.globalAlpha = 0.43 * (1 - Math.abs((i + 0.5) / 6 - 1));
        ctx.beginPath();
        ctx.moveTo(x, water.yAt(x));
        ctx.lineTo(next, water.yAt(next));
        ctx.stroke();
      }
    }
    const glow = ctx.createRadialGradient(0, 0, 0, 0, 0, 1);
    glow.addColorStop(0, color);
    // Sample the same cubic falloff as the desktop light texture.
    for (const edge of [0.22, 0.44, 0.66, 0.84]) {
      const opacity = (1 - edge * edge) ** 3;
      glow.addColorStop(edge, `color-mix(in srgb, ${color} ${opacity * 100}%, transparent)`);
    }
    glow.addColorStop(1, "transparent");
    ctx.fillStyle = glow;
    for (const orb of orbs) {
      const driftX = orb.vx * 0.12;
      const driftY = orb.vy * 0.12;
      paintGlow(orb.x - driftX * 0.54, orb.y - driftY * 0.54, ORB_RADIUS * 0.9,
        ORB_RADIUS * 0.7 + Math.hypot(driftX, driftY) / 2, Math.atan2(-orb.vx, orb.vy), 0.24);
      paintLight(orb.x, orb.y, ORB_RADIUS, 0.86);
    }
    for (const drop of drops) paintLight(drop.x, drop.y, drop.radius, 0.77);
    for (const spark of sparks) paintLight(spark.x, spark.y, spark.radius, Math.min(0.72, spark.life * 2.2));
    ctx.restore();
  }

  function tick(now) {
    frame = 0;
    sync();
    if (reducedMotion.matches || document.visibilityState === "hidden") return;
    const dt = frameTime ? clamp((now - frameTime) / 1000, 0, 0.05) : 1 / 60;
    frameTime = now;
    const logoMoving = updateLogo(now, dt);
    if (active || drops.length || sparks.length) {
      const bounds = chatPage.getBoundingClientRect();
      if (bounds.width > 0 && bounds.height > 0) {
        const top = conversation.getBoundingClientRect().top || bounds.top;
        const composerTop = composer.getBoundingClientRect().top || bounds.bottom;
        const water = waterSurface(bounds, top, composerTop);
        updatePhysics(now, dt, bounds, top, water);
        paint(bounds, top, composerTop, water);
      } else {
        sparks = [];
      }
    }
    if (logoMoving || active || drops.length || sparks.length) schedule();
    else {
      canvas.hidden = true;
      frameTime = 0;
    }
  }

  function trackPointer(event) {
    if (!home || reducedMotion.matches) return;
    pointer = {x: event.clientX, y: event.clientY, magnet: event.pointerType !== "touch" && !event.buttons};
    schedule();
  }

  logo.addEventListener("mousedown", event => {
    if (event.button === 0 && document.activeElement === prompt) event.preventDefault();
  });
  logo.addEventListener("click", clickLogo);
  chatPage.addEventListener("pointermove", trackPointer, {passive: true});
  chatPage.addEventListener("pointerdown", trackPointer, {passive: true});
  chatPage.addEventListener("pointerup", trackPointer, {passive: true});
  chatPage.addEventListener("pointerleave", () => { pointer = null; schedule(); }, {passive: true});
  prompt.addEventListener("input", dismiss);
  prompt.addEventListener("compositionstart", dismiss);
  document.addEventListener("keydown", event => { if (event.key === "Escape") dismiss(); }, {capture: true});
  document.addEventListener("click", event => {
    if (!active && clickCount && !logo.contains(event.target)) dismiss();
  }, {capture: true});
  window.addEventListener("blur", dismiss);
  document.addEventListener("visibilitychange", sync);
  reducedMotion.addEventListener("change", sync);
  const observer = new MutationObserver(sync);
  observer.observe(chatPage, {attributes: true, attributeFilter: ["inert"]});
  for (const dialog of dialogs) observer.observe(dialog, {attributes: true, attributeFilter: ["open"]});
  for (const panel of [...panels, conversation, welcome]) observer.observe(panel, {attributes: true, attributeFilter: ["hidden"]});
  return {sync, dismiss};
}
