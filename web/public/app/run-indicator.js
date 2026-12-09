// Naro single-echo water-wave run indicator (matches desktop/src/desktop/ui/run_indicator.rs).
// Fixed undeformed Naro mark geometry with internal optical wave shading,
// ambient + traveling crest glow, center resonance, and concentric ripple rings.

const CYCLE_SECONDS = 3.4;
const MARK_WIDTH = 304;
const MARK_HEIGHT = 268;
const MARK_ASPECT = MARK_HEIGHT / MARK_WIDTH;
const FIELD_WIDTH = 76;
const FIELD_HEIGHT = 67;
const HALF_STROKE_PX = 22.8;
const HALO_PAD = 16;
const HALO_WIDTH = FIELD_WIDTH + HALO_PAD * 2;
const HALO_HEIGHT = FIELD_HEIGHT + HALO_PAD * 2;
const WAVE_BINS = 128;
const RING_TEX_SIZE = 128;
const RING_RIDGE_NORM = 0.84;
const GLOW_TEX_SIZE = 64;
const OVERFLOW_SCALE = 1.85;
const COMPOSITE_SIZE = 128;
const FRAME_INTERVAL_MS = 33;

// Crop box on /icons/512.png corresponding to desktop's (104, 122, 304, 268) on narolink-macos.png.
const ICON_CROP_X = 75;
const ICON_CROP_Y = 96;
const ICON_CROP_W = 362;
const ICON_CROP_H = 320;

const CENTERLINE = [
  [31, 215], [31, 200], [31, 186], [31, 171], [31, 156],
  [31, 141], [31, 127], [31, 112], [31, 97], [32, 83],
  [34, 68], [41, 55], [51, 44], [63, 36], [77, 32],
  [91, 31], [106, 35], [119, 42], [130, 52], [140, 62],
  [150, 72], [161, 83], [171, 93], [182, 104], [192, 114],
];

function clamp(v, lo, hi) {
  return Math.min(hi, Math.max(lo, v));
}

function lerp(a, b, t) {
  return a + (b - a) * t;
}

function smoothstep(e0, e1, x) {
  const t = clamp((x - e0) / (e1 - e0), 0, 1);
  return t * t * (3 - 2 * t);
}

function easeInOutSine(t) {
  return 0.5 - 0.5 * Math.cos(Math.PI * clamp(t, 0, 1));
}

function buildStrokePoly(rotate180) {
  const pts = [];
  const cum = [0];
  let total = 0;
  for (let i = 0; i < CENTERLINE.length; i++) {
    const [cx, cy] = CENTERLINE[i];
    const x = rotate180 ? MARK_WIDTH - cx : cx;
    const y = rotate180 ? MARK_HEIGHT - cy : cy;
    pts.push([x, y]);
    if (i > 0) {
      total += Math.hypot(x - pts[i - 1][0], y - pts[i - 1][1]);
      cum.push(total);
    }
  }
  const u = cum.map(v => v / total);
  return {pts, u};
}

const STROKES = [buildStrokePoly(false), buildStrokePoly(true)];

function sampleStrokePoint(strokeIdx, u) {
  const poly = STROKES[strokeIdx];
  const clamped = clamp(u, 0, 1);
  let hi = 1;
  while (hi < poly.u.length - 1 && poly.u[hi] < clamped) hi++;
  const lo = hi - 1;
  const span = Math.max(poly.u[hi] - poly.u[lo], 1e-6);
  const f = (clamped - poly.u[lo]) / span;
  const [x0, y0] = poly.pts[lo];
  const [x1, y1] = poly.pts[hi];
  return [
    (x0 + f * (x1 - x0)) / MARK_WIDTH,
    (y0 + f * (y1 - y0)) / MARK_HEIGHT,
  ];
}

function closestOnStroke(poly, px, py) {
  let bestDistSq = Infinity;
  let bestU = 0;
  for (let i = 0; i < poly.pts.length - 1; i++) {
    const [x0, y0] = poly.pts[i];
    const [x1, y1] = poly.pts[i + 1];
    const dx = x1 - x0;
    const dy = y1 - y0;
    const lenSq = dx * dx + dy * dy;
    const t = lenSq > 0 ? clamp(((px - x0) * dx + (py - y0) * dy) / lenSq, 0, 1) : 0;
    const cx = x0 + t * dx;
    const cy = y0 + t * dy;
    const dSq = (px - cx) * (px - cx) + (py - cy) * (py - cy);
    if (dSq < bestDistSq) {
      bestDistSq = dSq;
      bestU = poly.u[i] + t * (poly.u[i + 1] - poly.u[i]);
    }
  }
  return [Math.sqrt(bestDistSq), bestU];
}

function gaussianBlurAlpha(src, width, height, sigma) {
  const radius = Math.ceil(sigma * 3);
  const kernel = new Float32Array(radius * 2 + 1);
  let sum = 0;
  for (let k = -radius; k <= radius; k++) {
    const w = Math.exp(-(k * k) / (2 * sigma * sigma));
    kernel[k + radius] = w;
    sum += w;
  }
  for (let i = 0; i < kernel.length; i++) kernel[i] /= sum;

  const horiz = new Float32Array(width * height);
  for (let y = 0; y < height; y++) {
    const row = y * width;
    for (let x = 0; x < width; x++) {
      let acc = 0;
      for (let ki = 0; ki < kernel.length; ki++) {
        const sx = clamp(x + ki - radius, 0, width - 1);
        acc += src[row + sx] * kernel[ki];
      }
      horiz[row + x] = acc;
    }
  }

  const out = new Float32Array(width * height);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      let acc = 0;
      for (let ki = 0; ki < kernel.length; ki++) {
        const sy = clamp(y + ki - radius, 0, height - 1);
        acc += horiz[sy * width + x] * kernel[ki];
      }
      out[y * width + x] = acc;
    }
  }
  return out;
}

function waterWavePacket(sPos, center, width, dir) {
  const s = ((sPos - center) / width) * dir;
  if (s < -4.2 || s > 3.2) return 0;
  if (s >= 0) return Math.exp(-(s * s) / 1.3);
  return Math.exp(-(s * s) / 3.8) * Math.cos(s * 2.15);
}

export function evaluateSingleEcho(phase) {
  if (phase == null) {
    return {packets: [], collisionGlow: 0, rings: []};
  }
  const packets = [];
  if (phase <= 0.54) {
    const t = clamp(phase / 0.48, 0, 1);
    const center = lerp(-0.14, 2.12, easeInOutSine(t));
    const env = smoothstep(0.0, 0.06, phase) * (1 - smoothstep(0.45, 0.53, phase));
    packets.push({center, width: 0.24, dir: 1, amp: 1.05 * env});
  }
  if (phase >= 0.44 && phase <= 0.96) {
    const t = clamp((phase - 0.46) / 0.44, 0, 1);
    const center = lerp(2.10, -0.14, easeInOutSine(t));
    const env = smoothstep(0.44, 0.51, phase) * (1 - smoothstep(0.84, 0.95, phase));
    packets.push({center, width: 0.28, dir: -1, amp: 0.74 * env});
  }
  if (phase >= 0.55 && phase <= 0.99) {
    const t = clamp((phase - 0.56) / 0.40, 0, 1);
    const center = lerp(2.05, -0.10, easeInOutSine(t));
    const env = smoothstep(0.55, 0.62, phase) * (1 - smoothstep(0.88, 0.98, phase));
    packets.push({center, width: 0.30, dir: -1, amp: 0.34 * env});
  }

  const c1 = (phase - 0.24) / 0.06;
  const c2 = (phase - 0.68) / 0.075;
  const collisionGlow = clamp(
    0.62 * Math.exp(-0.5 * c1 * c1) + 0.36 * Math.exp(-0.5 * c2 * c2),
    0,
    1,
  );

  const ringSpecs = [
    [0.22, 0.44, 0.72, 0.94, 0.85],
    [0.66, 0.34, 0.42, 0.76, 0.68],
  ];
  const rings = [];
  for (const [start, dur, strength, maxR, thickness] of ringSpecs) {
    const k = (phase - start) / dur;
    if (k > 0 && k < 1) {
      const expand = 1 - (1 - k) * (1 - k);
      const alpha = strength * smoothstep(0, 0.12, k) * Math.pow(1 - k, 1.5);
      rings.push({radius: lerp(0.10, maxR, expand), alpha, thickness});
    }
  }
  return {packets, collisionGlow, rings};
}

function waveAt(state, stroke, u) {
  const s = stroke === 0 ? u : 2 - u;
  let sum = 0;
  for (let i = 0; i < state.packets.length; i++) {
    const pkt = state.packets[i];
    sum += pkt.amp * waterWavePacket(s, pkt.center, pkt.width, pkt.dir);
  }
  return sum;
}

function wavePalette(dark) {
  if (dark) {
    return {
      rimBase: [106, 164, 236],
      rimDeep: [68, 122, 202],
      rimBright: [182, 222, 255],
      coreBase: [148, 198, 250],
      coreDeep: [92, 146, 218],
      coreCrest: [255, 255, 255],
      halo: [118, 182, 252],
      ringOuter: [130, 183, 245],
      ringInner: [242, 250, 255],
      baseHaloAlpha: 0.34,
      crestHaloAlpha: 0.62,
      ringBoost: 0.92,
    };
  }
  return {
    rimBase: [68, 128, 198],
    rimDeep: [46, 100, 170],
    rimBright: [132, 194, 252],
    coreBase: [122, 174, 230],
    coreDeep: [72, 128, 196],
    coreCrest: [255, 255, 255],
    halo: [37, 99, 184],
    ringOuter: [58, 126, 204],
    ringInner: [225, 242, 255],
    baseHaloAlpha: 0.30,
    crestHaloAlpha: 0.56,
    ringBoost: 0.82,
  };
}

function makeCanvas(w, h) {
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  return canvas;
}

function buildTintedAlphaCanvas(width, height, alphaData, rgb) {
  const canvas = makeCanvas(width, height);
  const ctx = canvas.getContext("2d");
  const img = ctx.createImageData(width, height);
  const data = img.data;
  const [r, g, b] = rgb;
  for (let i = 0; i < alphaData.length; i++) {
    const a = alphaData[i];
    if (a === 0) continue;
    const o = i * 4;
    data[o] = r;
    data[o + 1] = g;
    data[o + 2] = b;
    data[o + 3] = a;
  }
  ctx.putImageData(img, 0, 0);
  return canvas;
}

function buildSoftGlowAlpha() {
  const out = new Uint8Array(GLOW_TEX_SIZE * GLOW_TEX_SIZE);
  const half = GLOW_TEX_SIZE / 2;
  for (let y = 0; y < GLOW_TEX_SIZE; y++) {
    const dy = (y + 0.5 - half) / half;
    for (let x = 0; x < GLOW_TEX_SIZE; x++) {
      const dx = (x + 0.5 - half) / half;
      const r = Math.hypot(dx, dy);
      if (r >= 1) continue;
      const edgeFade = 1 - smoothstep(0.65, 1.0, r);
      const a = Math.exp(-(r * r) * 3.6) * edgeFade;
      out[y * GLOW_TEX_SIZE + x] = Math.round(clamp(a, 0, 1) * 255);
    }
  }
  return out;
}

function buildRingAlphas() {
  const outer = new Uint8Array(RING_TEX_SIZE * RING_TEX_SIZE);
  const inner = new Uint8Array(RING_TEX_SIZE * RING_TEX_SIZE);
  const half = RING_TEX_SIZE / 2;
  const band = 1 - RING_RIDGE_NORM;
  for (let y = 0; y < RING_TEX_SIZE; y++) {
    const dy = (y + 0.5 - half) / half;
    for (let x = 0; x < RING_TEX_SIZE; x++) {
      const dx = (x + 0.5 - half) / half;
      const r = Math.hypot(dx, dy);
      const t = clamp((r - (RING_RIDGE_NORM - band)) / (2 * band), 0, 1);
      if (t <= 0 || t >= 1) continue;
      let outerA;
      if (t < 0.28) outerA = lerp(0, 0.20, t / 0.28);
      else if (t < 0.46) outerA = lerp(0.20, 0.78, (t - 0.28) / 0.18);
      else if (t < 0.72) outerA = lerp(0.78, 0.24, (t - 0.46) / 0.26);
      else outerA = lerp(0.24, 0, (t - 0.72) / 0.28);
      const innerD = (t - 0.54) / 0.11;
      const innerA = 0.68 * Math.exp(-0.5 * innerD * innerD);
      const idx = y * RING_TEX_SIZE + x;
      outer[idx] = Math.round(clamp(outerA, 0, 1) * 255);
      inner[idx] = Math.round(clamp(innerA, 0, 1) * 255);
    }
  }
  return {outer, inner};
}

function buildMarkFieldFromAlpha(fieldAlpha) {
  const [stroke0, stroke1] = STROKES;
  const active = [];
  for (let y = 0; y < FIELD_HEIGHT; y++) {
    for (let x = 0; x < FIELD_WIDTH; x++) {
      const index = y * FIELD_WIDTH + x;
      const a = clamp(fieldAlpha[index], 0, 1);
      const alpha = Math.round(a * 255);
      if (alpha < 3) continue;
      const fullX = (x + 0.5) * (MARK_WIDTH / FIELD_WIDTH);
      const fullY = (y + 0.5) * (MARK_HEIGHT / FIELD_HEIGHT);
      const [d0, u0] = closestOnStroke(stroke0, fullX, fullY);
      const [d1, u1] = closestOnStroke(stroke1, fullX, fullY);
      const use1 = d1 < d0;
      active.push({
        index,
        stroke: use1 ? 1 : 0,
        u: use1 ? u1 : u0,
        radial: clamp((use1 ? d1 : d0) / HALF_STROKE_PX, 0, 1),
        alpha,
      });
    }
  }

  const padded = new Float32Array(HALO_WIDTH * HALO_HEIGHT);
  for (let y = 0; y < FIELD_HEIGHT; y++) {
    for (let x = 0; x < FIELD_WIDTH; x++) {
      padded[(y + HALO_PAD) * HALO_WIDTH + (x + HALO_PAD)] = fieldAlpha[y * FIELD_WIDTH + x];
    }
  }
  const wide = gaussianBlurAlpha(padded, HALO_WIDTH, HALO_HEIGHT, 6.2);
  const tight = gaussianBlurAlpha(padded, HALO_WIDTH, HALO_HEIGHT, 2.3);
  const ambientHaloAlpha = new Uint8Array(HALO_WIDTH * HALO_HEIGHT);
  for (let i = 0; i < ambientHaloAlpha.length; i++) {
    ambientHaloAlpha[i] = Math.round(clamp(wide[i] + tight[i] * 0.7, 0, 1) * 255);
  }

  const haloSamples = [];
  for (let stroke = 0; stroke < 2; stroke++) {
    for (let i = 0; i < 18; i++) {
      const u = i / 17;
      const [nx, ny] = sampleStrokePoint(stroke, u);
      haloSamples.push({stroke, u, nx, ny});
    }
  }
  return {active, haloSamples, ambientHaloAlpha};
}

// Synchronous geometric fallback used before /icons/512.png finishes decoding.
function buildFallbackMarkField() {
  const [stroke0, stroke1] = STROKES;
  const fieldAlpha = new Float32Array(FIELD_WIDTH * FIELD_HEIGHT);
  for (let y = 0; y < FIELD_HEIGHT; y++) {
    for (let x = 0; x < FIELD_WIDTH; x++) {
      const fullX = (x + 0.5) * (MARK_WIDTH / FIELD_WIDTH);
      const fullY = (y + 0.5) * (MARK_HEIGHT / FIELD_HEIGHT);
      const [d0] = closestOnStroke(stroke0, fullX, fullY);
      const [d1] = closestOnStroke(stroke1, fullX, fullY);
      const d = Math.min(d0, d1);
      fieldAlpha[y * FIELD_WIDTH + x] = 1 - smoothstep(HALF_STROKE_PX - 2.4, HALF_STROKE_PX + 1.2, d);
    }
  }
  return buildMarkFieldFromAlpha(fieldAlpha);
}

function buildMarkFieldFromImage(img) {
  const src = makeCanvas(MARK_WIDTH, MARK_HEIGHT);
  const ctx = src.getContext("2d", {willReadFrequently: true});
  ctx.drawImage(img, ICON_CROP_X, ICON_CROP_Y, ICON_CROP_W, ICON_CROP_H, 0, 0, MARK_WIDTH, MARK_HEIGHT);
  const pixels = ctx.getImageData(0, 0, MARK_WIDTH, MARK_HEIGHT).data;

  const fullAlpha = new Float32Array(MARK_WIDTH * MARK_HEIGHT);
  for (let i = 0; i < fullAlpha.length; i++) {
    const r = pixels[i * 4];
    const b = pixels[i * 4 + 2];
    const neutral = (255 - r) / (255 - 48);
    const peach = (Math.max(0, r - b) - neutral * (48 - 37)) / (255 - 105);
    fullAlpha[i] = clamp(Math.max(neutral, peach), 0, 1);
  }

  const scaleX = MARK_WIDTH / FIELD_WIDTH;
  const scaleY = MARK_HEIGHT / FIELD_HEIGHT;
  const sampleCount = scaleX * scaleY;
  const fieldAlpha = new Float32Array(FIELD_WIDTH * FIELD_HEIGHT);
  for (let y = 0; y < FIELD_HEIGHT; y++) {
    for (let x = 0; x < FIELD_WIDTH; x++) {
      let sum = 0;
      for (let sy = 0; sy < scaleY; sy++) {
        const fy = y * scaleY + sy;
        for (let sx = 0; sx < scaleX; sx++) {
          sum += fullAlpha[fy * MARK_WIDTH + (x * scaleX + sx)];
        }
      }
      fieldAlpha[y * FIELD_WIDTH + x] = clamp(sum / sampleCount, 0, 1);
    }
  }
  return buildMarkFieldFromAlpha(fieldAlpha);
}

export function createRunIndicatorElement(className = "running-spinner") {
  const host = document.createElement("span");
  host.className = className;
  host.setAttribute("aria-hidden", "true");
  const canvas = document.createElement("canvas");
  canvas.className = "run-indicator-canvas";
  canvas.width = COMPOSITE_SIZE;
  canvas.height = COMPOSITE_SIZE;
  host.append(canvas);
  return host;
}

export function createRunIndicatorController({reducedMotion, getTargets}) {
  let field = null;
  let fieldFromLogo = false;
  let logoRequested = false;
  const glowAlpha = buildSoftGlowAlpha();
  const ringAlphas = buildRingAlphas();
  const themeTexCache = new Map();

  const markCanvas = makeCanvas(FIELD_WIDTH, FIELD_HEIGHT);
  const markCtx = markCanvas.getContext("2d");
  const markImage = markCtx.createImageData(FIELD_WIDTH, FIELD_HEIGHT);
  const wave0 = new Float32Array(WAVE_BINS + 1);
  const wave1 = new Float32Array(WAVE_BINS + 1);

  const compositeCanvas = makeCanvas(COMPOSITE_SIZE, COMPOSITE_SIZE);
  const compositeCtx = compositeCanvas.getContext("2d");

  let frameId = null;
  let lastDrawAt = -Infinity;
  let lastCompositeKey = "";

  function ensureField() {
    if (!field) field = buildFallbackMarkField();
    if (!logoRequested && typeof Image !== "undefined") {
      logoRequested = true;
      const img = new Image();
      img.decoding = "async";
      img.onload = () => {
        try {
          field = buildMarkFieldFromImage(img);
          fieldFromLogo = true;
          themeTexCache.clear();
          lastCompositeKey = "";
          paintNow(performance.now(), true);
        } catch {}
      };
      img.src = "/icons/512.png";
    }
    return field;
  }

  function themeTextures(dark, pal) {
    const key = `${dark ? 1 : 0}:${fieldFromLogo ? 1 : 0}`;
    let cached = themeTexCache.get(key);
    if (cached) return cached;
    const f = ensureField();
    cached = {
      ambientHalo: buildTintedAlphaCanvas(HALO_WIDTH, HALO_HEIGHT, f.ambientHaloAlpha, pal.halo),
      glowHalo: buildTintedAlphaCanvas(GLOW_TEX_SIZE, GLOW_TEX_SIZE, glowAlpha, pal.halo),
      glowRingOuter: buildTintedAlphaCanvas(GLOW_TEX_SIZE, GLOW_TEX_SIZE, glowAlpha, pal.ringOuter),
      glowWhite: buildTintedAlphaCanvas(GLOW_TEX_SIZE, GLOW_TEX_SIZE, glowAlpha, [255, 255, 255]),
      ringBand: buildTintedAlphaCanvas(RING_TEX_SIZE, RING_TEX_SIZE, ringAlphas.outer, pal.ringOuter),
      ringRidge: buildTintedAlphaCanvas(RING_TEX_SIZE, RING_TEX_SIZE, ringAlphas.inner, pal.ringInner),
    };
    themeTexCache.set(key, cached);
    return cached;
  }

  function shadeMark(state, pal) {
    const f = ensureField();
    for (let i = 0; i <= WAVE_BINS; i++) {
      const u = i / WAVE_BINS;
      wave0[i] = waveAt(state, 0, u);
      wave1[i] = waveAt(state, 1, u);
    }
    const data = markImage.data;
    data.fill(0);

    for (let i = 0; i < f.active.length; i++) {
      const p = f.active[i];
      const uBin = p.u * WAVE_BINS;
      const bi = Math.min(WAVE_BINS, uBin | 0);
      const bf = uBin - bi;
      const tbl = p.stroke === 0 ? wave0 : wave1;
      const next = tbl[Math.min(WAVE_BINS, bi + 1)];
      const w = tbl[bi] + (next - tbl[bi]) * bf;

      const rad = p.radial;
      const softCore = Math.pow(1 - rad, 0.85);
      const crest = clamp(w, 0, 1.3);
      const trough = clamp(-w, 0, 0.55) / 0.55;

      let rr, rg, rb;
      if (w >= 0) {
        const t = clamp(crest * 0.92, 0, 1);
        rr = lerp(pal.rimBase[0], pal.rimBright[0], t);
        rg = lerp(pal.rimBase[1], pal.rimBright[1], t);
        rb = lerp(pal.rimBase[2], pal.rimBright[2], t);
      } else {
        const t = trough * 0.80;
        rr = lerp(pal.rimBase[0], pal.rimDeep[0], t);
        rg = lerp(pal.rimBase[1], pal.rimDeep[1], t);
        rb = lerp(pal.rimBase[2], pal.rimDeep[2], t);
      }

      let cr, cg, cb;
      if (w >= 0) {
        const t = clamp(Math.pow(crest, 0.72), 0, 1);
        cr = lerp(pal.coreBase[0], pal.coreCrest[0], t);
        cg = lerp(pal.coreBase[1], pal.coreCrest[1], t);
        cb = lerp(pal.coreBase[2], pal.coreCrest[2], t);
      } else {
        const t = trough * 0.88;
        cr = lerp(pal.coreBase[0], pal.coreDeep[0], t);
        cg = lerp(pal.coreBase[1], pal.coreDeep[1], t);
        cb = lerp(pal.coreBase[2], pal.coreDeep[2], t);
      }

      const mixCore = clamp(0.32 + softCore * (0.48 + 0.42 * crest - 0.16 * trough), 0, 1);
      let fr = lerp(rr, cr, mixCore);
      let fg = lerp(rg, cg, mixCore);
      let fb = lerp(rb, cb, mixCore);

      if (crest > 0.18) {
        const glowLift = (0.35 + 0.65 * Math.pow(1 - rad, 1.6)) * smoothstep(0.18, 1.0, crest) * 0.72;
        fr = lerp(fr, 255, glowLift);
        fg = lerp(fg, 255, glowLift);
        fb = lerp(fb, 255, glowLift);
      }

      const o = p.index * 4;
      data[o] = Math.round(clamp(fr, 0, 255));
      data[o + 1] = Math.round(clamp(fg, 0, 255));
      data[o + 2] = Math.round(clamp(fb, 0, 255));
      data[o + 3] = p.alpha;
    }
    markCtx.putImageData(markImage, 0, 0);
  }

  function renderComposite(phase, dark) {
    const quantized = phase == null ? -1 : Math.round(clamp(phase, 0, 1) * 1000);
    const key = `${dark ? 1 : 0}:${fieldFromLogo ? 1 : 0}:${quantized}`;
    if (key === lastCompositeKey) return;
    lastCompositeKey = key;

    const pal = wavePalette(dark);
    const tex = themeTextures(dark, pal);
    const state = evaluateSingleEcho(phase);
    shadeMark(state, pal);

    const ctx = compositeCtx;
    ctx.clearRect(0, 0, COMPOSITE_SIZE, COMPOSITE_SIZE);

    const baseSize = COMPOSITE_SIZE / OVERFLOW_SCALE;
    const markWidth = baseSize * 0.78;
    const markHeight = markWidth * MARK_ASPECT;
    const center = COMPOSITE_SIZE / 2;
    const markLeft = center - markWidth / 2;
    const markTop = center - markHeight / 2;

    // 1) Concentric liquid water-ripple rings expanding from center crossing.
    for (const ring of state.rings) {
      const alpha = clamp(ring.alpha * pal.ringBoost, 0, 0.92);
      if (alpha < 0.01) continue;
      const radius = markWidth * ring.radius * 0.96;
      const half = (radius / RING_RIDGE_NORM) * (0.94 + 0.08 * ring.thickness);
      ctx.globalAlpha = alpha;
      ctx.drawImage(tex.ringBand, center - half, center - half, half * 2, half * 2);
      ctx.globalAlpha = alpha * 0.85;
      ctx.drawImage(tex.ringRidge, center - half, center - half, half * 2, half * 2);
    }

    // 2) Soft ambient glow around the undeformed Naro mark.
    const haloW = markWidth * (HALO_WIDTH / FIELD_WIDTH);
    const haloH = markHeight * (HALO_HEIGHT / FIELD_HEIGHT);
    ctx.globalAlpha = pal.baseHaloAlpha;
    ctx.drawImage(tex.ambientHalo, center - haloW / 2, center - haloH / 2, haloW, haloH);

    // 3) Localized gliding optical bloom following each wave crest along the strokes.
    const f = ensureField();
    for (let i = 0; i < f.haloSamples.length; i++) {
      const sample = f.haloSamples[i];
      const wv = waveAt(state, sample.stroke, sample.u);
      if (wv <= 0.14) continue;
      const strength = clamp((wv - 0.14) / 0.95, 0, 1);
      const px = markLeft + sample.nx * markWidth;
      const py = markTop + sample.ny * markHeight;
      const rad = markWidth * (0.17 + 0.10 * strength);
      ctx.globalAlpha = pal.crestHaloAlpha * strength * 0.34;
      ctx.drawImage(tex.glowHalo, px - rad, py - rad, rad * 2, rad * 2);
    }

    // 4) Center crossing luminous resonance glow.
    if (state.collisionGlow > 0.01) {
      const g = state.collisionGlow;
      const outerRad = markWidth * (0.24 + 0.18 * g);
      ctx.globalAlpha = 0.42 * g;
      ctx.drawImage(tex.glowRingOuter, center - outerRad, center - outerRad, outerRad * 2, outerRad * 2);
      const innerRad = markWidth * (0.13 + 0.09 * g);
      ctx.globalAlpha = 0.68 * g;
      ctx.drawImage(tex.glowWhite, center - innerRad, center - innerRad, innerRad * 2, innerRad * 2);
    }

    // 5) Crisp, 100% undeformed shaded Naro mark on top.
    ctx.globalAlpha = 1;
    ctx.drawImage(markCanvas, markLeft, markTop, markWidth, markHeight);
  }

  function paintNow(now, force = false) {
    const targets = getTargets();
    if (!targets.length) return false;
    if (!force && now - lastDrawAt < FRAME_INTERVAL_MS) return true;
    lastDrawAt = now;
    const dark = document.documentElement.dataset.theme === "dark";
    const phase = reducedMotion.matches ? null : ((now / 1000) % CYCLE_SECONDS) / CYCLE_SECONDS;
    renderComposite(phase, dark);
    for (const canvas of targets) {
      const ctx = canvas.getContext("2d");
      if (!ctx) continue;
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      ctx.drawImage(compositeCanvas, 0, 0, canvas.width, canvas.height);
    }
    return true;
  }

  function tick(now) {
    frameId = null;
    if (reducedMotion.matches || document.hidden) return;
    if (!paintNow(now)) return;
    frameId = requestAnimationFrame(tick);
  }

  function sync() {
    const targets = getTargets();
    if (!targets.length || document.hidden) {
      if (frameId !== null) {
        cancelAnimationFrame(frameId);
        frameId = null;
      }
      return;
    }
    paintNow(performance.now(), true);
    if (!reducedMotion.matches) {
      if (frameId === null) frameId = requestAnimationFrame(tick);
    } else if (frameId !== null) {
      cancelAnimationFrame(frameId);
      frameId = null;
    }
  }

  if (typeof MutationObserver !== "undefined" && typeof document !== "undefined" && document.documentElement) {
    new MutationObserver(() => {
      if (getTargets().length) paintNow(performance.now(), true);
    }).observe(document.documentElement, {attributes: true, attributeFilter: ["data-theme"]});
  }

  return {sync};
}
