use super::{Palette, effort_wave::motion_allowed};
use eframe::egui::{self, Color32, Pos2, Rect, Ui, WidgetInfo, WidgetType, pos2, vec2};
use image::GenericImageView;
use std::{sync::OnceLock, time::Duration};

const CYCLE_SECONDS: f64 = 3.4;
const MARK_WIDTH: u32 = 304;
const MARK_HEIGHT: u32 = 268;
const MARK_ASPECT: f32 = MARK_HEIGHT as f32 / MARK_WIDTH as f32;
const FIELD_WIDTH: usize = 76;
const FIELD_HEIGHT: usize = 67;
const HALF_STROKE_PX: f32 = 22.8;
const HALO_PAD: usize = 16;
const HALO_WIDTH: usize = FIELD_WIDTH + HALO_PAD * 2;
const HALO_HEIGHT: usize = FIELD_HEIGHT + HALO_PAD * 2;
const WAVE_BINS: usize = 128;
const RING_TEX_SIZE: usize = 128;
const RING_RIDGE_NORM: f32 = 0.84;
const GLOW_TEX_SIZE: usize = 64;

// Centerline of stroke 0 (bottom-left outer end -> top-left arch -> inner diagonal tip)
// in cropped 304x268 logo coordinates. Stroke 1 is the exact 180-degree rotation.
const CENTERLINE: [(f32, f32); 25] = [
    (31., 215.),
    (31., 200.),
    (31., 186.),
    (31., 171.),
    (31., 156.),
    (31., 141.),
    (31., 127.),
    (31., 112.),
    (31., 97.),
    (32., 83.),
    (34., 68.),
    (41., 55.),
    (51., 44.),
    (63., 36.),
    (77., 32.),
    (91., 31.),
    (106., 35.),
    (119., 42.),
    (130., 52.),
    (140., 62.),
    (150., 72.),
    (161., 83.),
    (171., 93.),
    (182., 104.),
    (192., 114.),
];

struct StrokePoly {
    pts: [(f32, f32); 25],
    u: [f32; 25],
}

struct ActivePixel {
    index: usize,
    stroke: u8,
    u: f32,
    radial: f32,
    alpha: u8,
}

struct HaloSample {
    stroke: u8,
    u: f32,
    nx: f32,
    ny: f32,
}

struct MarkField {
    active: Vec<ActivePixel>,
    halo_samples: Vec<HaloSample>,
    ambient_halo_alpha: Vec<u8>,
}

#[derive(Clone, Copy)]
struct RippleRing {
    radius: f32,
    alpha: f32,
    thickness: f32,
}

struct WavePacket {
    center: f32,
    width: f32,
    dir: f32,
    amp: f32,
}

struct MotionState {
    packets: [Option<WavePacket>; 3],
    collision_glow: f32,
    rings: [Option<RippleRing>; 2],
}

#[derive(Clone, Copy)]
struct WavePalette {
    rim_base: [f32; 3],
    rim_deep: [f32; 3],
    rim_bright: [f32; 3],
    core_base: [f32; 3],
    core_deep: [f32; 3],
    core_crest: [f32; 3],
    halo: Color32,
    ring_outer: Color32,
    ring_inner: Color32,
    base_halo_alpha: f32,
    crest_halo_alpha: f32,
    ring_boost: f32,
}

struct StaticTextures {
    ambient_halo: egui::TextureHandle,
    soft_glow: egui::TextureHandle,
    ring_band: egui::TextureHandle,
    ring_ridge: egui::TextureHandle,
}

#[derive(Clone)]
struct AnimatedMarkCache {
    texture: egui::TextureHandle,
    last_key: Option<(bool, u16)>,
}

pub(super) fn show(ui: &mut Ui, size: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    response.widget_info(|| WidgetInfo::new(WidgetType::ProgressIndicator));
    paint_at(ui, rect);
}

pub(super) fn paint_at(ui: &Ui, rect: Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let phase = motion_allowed(ui.ctx()).then(|| {
        ui.ctx().request_repaint_after(Duration::from_millis(33));
        ui.input(|input| (input.time.rem_euclid(CYCLE_SECONDS) / CYCLE_SECONDS) as f32)
    });
    paint_mark(ui, rect, phase);
}

fn build_stroke_poly(rotate_180: bool) -> StrokePoly {
    let mut pts = [(0., 0.); 25];
    let mut cum = [0.; 25];
    let mut total = 0.;
    for (i, &(x, y)) in CENTERLINE.iter().enumerate() {
        pts[i] = if rotate_180 {
            (MARK_WIDTH as f32 - x, MARK_HEIGHT as f32 - y)
        } else {
            (x, y)
        };
        if i > 0 {
            let dx = pts[i].0 - pts[i - 1].0;
            let dy = pts[i].1 - pts[i - 1].1;
            total += dx.hypot(dy);
            cum[i] = total;
        }
    }
    let mut u = [0.; 25];
    for i in 0..25 {
        u[i] = cum[i] / total;
    }
    StrokePoly { pts, u }
}

fn strokes() -> &'static [StrokePoly; 2] {
    static STROKES: OnceLock<[StrokePoly; 2]> = OnceLock::new();
    STROKES.get_or_init(|| [build_stroke_poly(false), build_stroke_poly(true)])
}

fn sample_stroke_point(stroke_idx: usize, u: f32) -> Pos2 {
    let poly = &strokes()[stroke_idx];
    let clamped = u.clamp(0., 1.);
    let mut hi = 1;
    while hi < poly.u.len() - 1 && poly.u[hi] < clamped {
        hi += 1;
    }
    let lo = hi - 1;
    let span = (poly.u[hi] - poly.u[lo]).max(f32::EPSILON);
    let f = (clamped - poly.u[lo]) / span;
    let (x0, y0) = poly.pts[lo];
    let (x1, y1) = poly.pts[hi];
    pos2(
        (x0 + f * (x1 - x0)) / MARK_WIDTH as f32,
        (y0 + f * (y1 - y0)) / MARK_HEIGHT as f32,
    )
}

fn closest_on_stroke(poly: &StrokePoly, px: f32, py: f32) -> (f32, f32) {
    let mut best_dist_sq = f32::INFINITY;
    let mut best_u = 0.;
    for i in 0..poly.pts.len() - 1 {
        let (x0, y0) = poly.pts[i];
        let (x1, y1) = poly.pts[i + 1];
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = dx * dx + dy * dy;
        let t = if len_sq > 0. {
            (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0., 1.)
        } else {
            0.
        };
        let cx = x0 + t * dx;
        let cy = y0 + t * dy;
        let d_sq = (px - cx).powi(2) + (py - cy).powi(2);
        if d_sq < best_dist_sq {
            best_dist_sq = d_sq;
            best_u = poly.u[i] + t * (poly.u[i + 1] - poly.u[i]);
        }
    }
    (best_dist_sq.sqrt(), best_u)
}

fn gaussian_blur_alpha(src: &[f32], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    let radius = (sigma * 3.).ceil() as isize;
    let mut kernel = Vec::with_capacity((radius * 2 + 1) as usize);
    let mut sum = 0.;
    for k in -radius..=radius {
        let w = (-(k * k) as f32 / (2. * sigma * sigma)).exp();
        kernel.push(w);
        sum += w;
    }
    for w in &mut kernel {
        *w /= sum;
    }

    let mut horiz = vec![0.0_f32; width * height];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let mut acc = 0.;
            for (ki, &w) in kernel.iter().enumerate() {
                let sx = (x as isize + ki as isize - radius).clamp(0, width as isize - 1) as usize;
                acc += src[row + sx] * w;
            }
            horiz[row + x] = acc;
        }
    }

    let mut out = vec![0.0_f32; width * height];
    for y in 0..height {
        for x in 0..width {
            let mut acc = 0.;
            for (ki, &w) in kernel.iter().enumerate() {
                let sy = (y as isize + ki as isize - radius).clamp(0, height as isize - 1) as usize;
                acc += horiz[sy * width + x] * w;
            }
            out[y * width + x] = acc;
        }
    }
    out
}

fn mark_field() -> &'static MarkField {
    static FIELD: OnceLock<MarkField> = OnceLock::new();
    FIELD.get_or_init(|| {
        let icon = image::load_from_memory(include_bytes!("../../../assets/narolink-macos.png"))
            .expect("bundled Naro logo");
        let mark = icon.view(104, 122, MARK_WIDTH, MARK_HEIGHT);
        let peach = Color32::from_rgb(255, 156, 105);
        let charcoal = Color32::from_rgb(48, 41, 37);

        // Extract full-resolution alpha coverage from the bundled logo.
        let mut full_alpha = vec![0.0_f32; (MARK_WIDTH * MARK_HEIGHT) as usize];
        for (x, y, pixel) in mark.pixels() {
            let neutral_coverage = f32::from(255 - pixel[0]) / f32::from(255 - charcoal.r());
            let peach_coverage = (f32::from(pixel[0].saturating_sub(pixel[2]))
                - neutral_coverage * f32::from(charcoal.r() - charcoal.b()))
                / f32::from(peach.r() - peach.b());
            let coverage = neutral_coverage.max(peach_coverage).clamp(0., 1.);
            full_alpha[(y * MARK_WIDTH + x) as usize] = coverage;
        }

        // Box-downsample 4x4 into FIELD_WIDTH x FIELD_HEIGHT and precompute stroke coordinates.
        let scale_x = MARK_WIDTH as usize / FIELD_WIDTH;
        let scale_y = MARK_HEIGHT as usize / FIELD_HEIGHT;
        let sample_count = (scale_x * scale_y) as f32;
        let [stroke0, stroke1] = strokes();

        let mut field_alpha = vec![0.0_f32; FIELD_WIDTH * FIELD_HEIGHT];
        let mut active = Vec::with_capacity(2048);

        for y in 0..FIELD_HEIGHT {
            for x in 0..FIELD_WIDTH {
                let mut sum = 0.;
                for sy in 0..scale_y {
                    let fy = y * scale_y + sy;
                    for sx in 0..scale_x {
                        let fx = x * scale_x + sx;
                        sum += full_alpha[fy * MARK_WIDTH as usize + fx];
                    }
                }
                let a = (sum / sample_count).clamp(0., 1.);
                let index = y * FIELD_WIDTH + x;
                field_alpha[index] = a;
                let alpha_u8 = (a * 255.).round() as u8;
                if alpha_u8 < 3 {
                    continue;
                }
                let full_x = (x as f32 + 0.5) * (MARK_WIDTH as f32 / FIELD_WIDTH as f32);
                let full_y = (y as f32 + 0.5) * (MARK_HEIGHT as f32 / FIELD_HEIGHT as f32);
                let (d0, u0) = closest_on_stroke(stroke0, full_x, full_y);
                let (d1, u1) = closest_on_stroke(stroke1, full_x, full_y);
                let (stroke, dist, u) = if d1 < d0 { (1, d1, u1) } else { (0, d0, u0) };
                active.push(ActivePixel {
                    index,
                    stroke,
                    u,
                    radial: (dist / HALF_STROKE_PX).clamp(0., 1.),
                    alpha: alpha_u8,
                });
            }
        }

        // Precompute padded multi-layer ambient halo mask (wide bloom + tight rim glow).
        let mut padded = vec![0.0_f32; HALO_WIDTH * HALO_HEIGHT];
        for y in 0..FIELD_HEIGHT {
            for x in 0..FIELD_WIDTH {
                padded[(y + HALO_PAD) * HALO_WIDTH + (x + HALO_PAD)] =
                    field_alpha[y * FIELD_WIDTH + x];
            }
        }
        let wide = gaussian_blur_alpha(&padded, HALO_WIDTH, HALO_HEIGHT, 6.2);
        let tight = gaussian_blur_alpha(&padded, HALO_WIDTH, HALO_HEIGHT, 2.3);
        let ambient_halo_alpha = wide
            .iter()
            .zip(tight.iter())
            .map(|(&w, &t)| ((w + t * 0.7).clamp(0., 1.) * 255.).round() as u8)
            .collect();

        let mut halo_samples = Vec::with_capacity(36);
        for stroke in 0..2 {
            for i in 0..18 {
                let u = i as f32 / 17.;
                let p = sample_stroke_point(stroke, u);
                halo_samples.push(HaloSample {
                    stroke: stroke as u8,
                    u,
                    nx: p.x,
                    ny: p.y,
                });
            }
        }

        MarkField {
            active,
            halo_samples,
            ambient_halo_alpha,
        }
    })
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn ease_in_out_sine(t: f32) -> f32 {
    0.5 - 0.5 * (std::f32::consts::PI * t.clamp(0., 1.)).cos()
}

// Asymmetric optical water-wave packet: smooth bright crest + shallow trailing trough + capillary wake.
fn water_wave_packet(s_pos: f32, center: f32, width: f32, dir: f32) -> f32 {
    let s = ((s_pos - center) / width) * dir;
    if !(-4.2..=3.2).contains(&s) {
        return 0.;
    }
    if s >= 0. {
        (-(s * s) / 1.3).exp()
    } else {
        (-(s * s) / 3.8).exp() * (s * 2.15).cos()
    }
}

fn evaluate_single_echo(phase: Option<f32>) -> MotionState {
    let Some(phase) = phase else {
        return MotionState {
            packets: [None, None, None],
            collision_glow: 0.,
            rings: [None, None],
        };
    };

    let mut packets = [None, None, None];
    // 1) Forward primary wave: s in 0 -> 2 over phase 0.00 -> 0.48
    if phase <= 0.54 {
        let t = (phase / 0.48).clamp(0., 1.);
        let center = lerp(-0.14, 2.12, ease_in_out_sine(t));
        let env = smoothstep(0.0, 0.06, phase) * (1. - smoothstep(0.45, 0.53, phase));
        packets[0] = Some(WavePacket {
            center,
            width: 0.24,
            dir: 1.,
            amp: 1.05 * env,
        });
    }
    // 2) Reflected return wave: s in 2 -> 0 over phase 0.46 -> 0.90
    if (0.44..=0.96).contains(&phase) {
        let t = ((phase - 0.46) / 0.44).clamp(0., 1.);
        let center = lerp(2.10, -0.14, ease_in_out_sine(t));
        let env = smoothstep(0.44, 0.51, phase) * (1. - smoothstep(0.84, 0.95, phase));
        packets[1] = Some(WavePacket {
            center,
            width: 0.28,
            dir: -1.,
            amp: 0.74 * env,
        });
    }
    // 3) Soft trailing echo on return
    if (0.55..=0.99).contains(&phase) {
        let t = ((phase - 0.56) / 0.40).clamp(0., 1.);
        let center = lerp(2.05, -0.10, ease_in_out_sine(t));
        let env = smoothstep(0.55, 0.62, phase) * (1. - smoothstep(0.88, 0.98, phase));
        packets[2] = Some(WavePacket {
            center,
            width: 0.30,
            dir: -1.,
            amp: 0.34 * env,
        });
    }

    let c1 = (phase - 0.24) / 0.06;
    let c2 = (phase - 0.68) / 0.075;
    let collision_glow =
        (0.62 * (-0.5 * c1 * c1).exp() + 0.36 * (-0.5 * c2 * c2).exp()).clamp(0., 1.);

    let ring_specs = [
        (0.22_f32, 0.44_f32, 0.72_f32, 0.94_f32, 0.85_f32),
        (0.66_f32, 0.34_f32, 0.42_f32, 0.76_f32, 0.68_f32),
    ];
    let mut rings = [None, None];
    for (idx, &(start, dur, strength, max_r, thickness)) in ring_specs.iter().enumerate() {
        let k = (phase - start) / dur;
        if k > 0. && k < 1. {
            let expand = 1. - (1. - k).powi(2);
            let alpha = strength * smoothstep(0., 0.12, k) * (1. - k).powf(1.5);
            rings[idx] = Some(RippleRing {
                radius: lerp(0.10, max_r, expand),
                alpha,
                thickness,
            });
        }
    }

    MotionState {
        packets,
        collision_glow,
        rings,
    }
}

impl MotionState {
    fn wave_at(&self, stroke: u8, u: f32) -> f32 {
        let s = if stroke == 0 { u } else { 2. - u };
        let mut sum = 0.;
        for pkt in self.packets.iter().flatten() {
            sum += pkt.amp * water_wave_packet(s, pkt.center, pkt.width, pkt.dir);
        }
        sum
    }
}

fn wave_palette(ui: &Ui) -> WavePalette {
    let dark = ui.visuals().dark_mode;
    let accent = Palette::of(ui).accent;
    if dark {
        WavePalette {
            rim_base: [106., 164., 236.],
            rim_deep: [68., 122., 202.],
            rim_bright: [182., 222., 255.],
            core_base: [148., 198., 250.],
            core_deep: [92., 146., 218.],
            core_crest: [255., 255., 255.],
            halo: Color32::from_rgb(118, 182, 252),
            ring_outer: accent,
            ring_inner: Color32::from_rgb(242, 250, 255),
            base_halo_alpha: 0.34,
            crest_halo_alpha: 0.62,
            ring_boost: 0.92,
        }
    } else {
        WavePalette {
            rim_base: [68., 128., 198.],
            rim_deep: [46., 100., 170.],
            rim_bright: [132., 194., 252.],
            core_base: [122., 174., 230.],
            core_deep: [72., 128., 196.],
            core_crest: [255., 255., 255.],
            halo: accent,
            ring_outer: Color32::from_rgb(58, 126, 204),
            ring_inner: Color32::from_rgb(225, 242, 255),
            base_halo_alpha: 0.30,
            crest_halo_alpha: 0.56,
            ring_boost: 0.82,
        }
    }
}

fn build_soft_glow_image() -> egui::ColorImage {
    let mut pixels = vec![Color32::TRANSPARENT; GLOW_TEX_SIZE * GLOW_TEX_SIZE];
    let half = GLOW_TEX_SIZE as f32 / 2.;
    for y in 0..GLOW_TEX_SIZE {
        let dy = (y as f32 + 0.5 - half) / half;
        for x in 0..GLOW_TEX_SIZE {
            let dx = (x as f32 + 0.5 - half) / half;
            let r = dx.hypot(dy);
            if r >= 1. {
                continue;
            }
            let edge_fade = 1. - smoothstep(0.65, 1.0, r);
            let a = (-(r * r) * 3.6).exp() * edge_fade;
            pixels[y * GLOW_TEX_SIZE + x] = Color32::WHITE.gamma_multiply(a.clamp(0., 1.));
        }
    }
    egui::ColorImage::new([GLOW_TEX_SIZE, GLOW_TEX_SIZE], pixels)
}

fn build_ring_images() -> (egui::ColorImage, egui::ColorImage) {
    let mut outer_pixels = vec![Color32::TRANSPARENT; RING_TEX_SIZE * RING_TEX_SIZE];
    let mut inner_pixels = vec![Color32::TRANSPARENT; RING_TEX_SIZE * RING_TEX_SIZE];
    let half = RING_TEX_SIZE as f32 / 2.;
    let band = 1. - RING_RIDGE_NORM;

    for y in 0..RING_TEX_SIZE {
        let dy = (y as f32 + 0.5 - half) / half;
        for x in 0..RING_TEX_SIZE {
            let dx = (x as f32 + 0.5 - half) / half;
            let r = dx.hypot(dy);
            let t = ((r - (RING_RIDGE_NORM - band)) / (2. * band)).clamp(0., 1.);
            if t <= 0. || t >= 1. {
                continue;
            }
            // Match the smooth radial-gradient water-ripple annulus from the verified preview.
            let outer_a = if t < 0.28 {
                lerp(0., 0.20, t / 0.28)
            } else if t < 0.46 {
                lerp(0.20, 0.78, (t - 0.28) / 0.18)
            } else if t < 0.72 {
                lerp(0.78, 0.24, (t - 0.46) / 0.26)
            } else {
                lerp(0.24, 0., (t - 0.72) / 0.28)
            };
            let inner_d = (t - 0.54) / 0.11;
            let inner_a = 0.68 * (-0.5 * inner_d * inner_d).exp();

            let idx = y * RING_TEX_SIZE + x;
            outer_pixels[idx] = Color32::WHITE.gamma_multiply(outer_a.clamp(0., 1.));
            inner_pixels[idx] = Color32::WHITE.gamma_multiply(inner_a.clamp(0., 1.));
        }
    }
    (
        egui::ColorImage::new([RING_TEX_SIZE, RING_TEX_SIZE], outer_pixels),
        egui::ColorImage::new([RING_TEX_SIZE, RING_TEX_SIZE], inner_pixels),
    )
}

fn static_textures(
    ui: &Ui,
) -> (
    egui::TextureId,
    egui::TextureId,
    egui::TextureId,
    egui::TextureId,
) {
    let cache_id = egui::Id::new("naro run indicator static textures");
    if let Some(ids) = ui.data(|data| {
        data.get_temp::<std::sync::Arc<StaticTextures>>(cache_id)
            .map(|t| {
                (
                    t.ambient_halo.id(),
                    t.soft_glow.id(),
                    t.ring_band.id(),
                    t.ring_ridge.id(),
                )
            })
    }) {
        return ids;
    }

    let field = mark_field();
    let halo_pixels = field
        .ambient_halo_alpha
        .iter()
        .map(|&a| Color32::WHITE.gamma_multiply(f32::from(a) / 255.))
        .collect();
    let opts = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    let ambient_halo = ui.ctx().load_texture(
        "Naro reply halo",
        egui::ColorImage::new([HALO_WIDTH, HALO_HEIGHT], halo_pixels),
        opts,
    );
    let soft_glow = ui
        .ctx()
        .load_texture("Naro reply glow", build_soft_glow_image(), opts);
    let (ring_band_img, ring_ridge_img) = build_ring_images();
    let ring_band = ui
        .ctx()
        .load_texture("Naro ripple band", ring_band_img, opts);
    let ring_ridge = ui
        .ctx()
        .load_texture("Naro ripple ridge", ring_ridge_img, opts);

    let ids = (
        ambient_halo.id(),
        soft_glow.id(),
        ring_band.id(),
        ring_ridge.id(),
    );
    ui.data_mut(|data| {
        data.insert_temp(
            cache_id,
            std::sync::Arc::new(StaticTextures {
                ambient_halo,
                soft_glow,
                ring_band,
                ring_ridge,
            }),
        );
    });
    ids
}

fn shade_mark_image(state: &MotionState, pal: &WavePalette) -> egui::ColorImage {
    let field = mark_field();
    let mut wave0 = [0.0_f32; WAVE_BINS + 1];
    let mut wave1 = [0.0_f32; WAVE_BINS + 1];
    for i in 0..=WAVE_BINS {
        let u = i as f32 / WAVE_BINS as f32;
        wave0[i] = state.wave_at(0, u);
        wave1[i] = state.wave_at(1, u);
    }

    let mut pixels = vec![Color32::TRANSPARENT; FIELD_WIDTH * FIELD_HEIGHT];
    for p in &field.active {
        let u_bin = p.u * WAVE_BINS as f32;
        let bi = (u_bin as usize).min(WAVE_BINS);
        let bf = u_bin - bi as f32;
        let tbl = if p.stroke == 0 { &wave0 } else { &wave1 };
        let next = tbl[(bi + 1).min(WAVE_BINS)];
        let w = tbl[bi] + (next - tbl[bi]) * bf;

        let rad = p.radial;
        let soft_core = (1. - rad).powf(0.85);
        let crest = w.clamp(0., 1.3);
        let trough = (-w).clamp(0., 0.55) / 0.55;

        let (rr, rg, rb) = if w >= 0. {
            let t = (crest * 0.92).clamp(0., 1.);
            (
                lerp(pal.rim_base[0], pal.rim_bright[0], t),
                lerp(pal.rim_base[1], pal.rim_bright[1], t),
                lerp(pal.rim_base[2], pal.rim_bright[2], t),
            )
        } else {
            let t = trough * 0.80;
            (
                lerp(pal.rim_base[0], pal.rim_deep[0], t),
                lerp(pal.rim_base[1], pal.rim_deep[1], t),
                lerp(pal.rim_base[2], pal.rim_deep[2], t),
            )
        };

        let (cr, cg, cb) = if w >= 0. {
            let t = crest.powf(0.72).clamp(0., 1.);
            (
                lerp(pal.core_base[0], pal.core_crest[0], t),
                lerp(pal.core_base[1], pal.core_crest[1], t),
                lerp(pal.core_base[2], pal.core_crest[2], t),
            )
        } else {
            let t = trough * 0.88;
            (
                lerp(pal.core_base[0], pal.core_deep[0], t),
                lerp(pal.core_base[1], pal.core_deep[1], t),
                lerp(pal.core_base[2], pal.core_deep[2], t),
            )
        };

        let mix_core = (0.32 + soft_core * (0.48 + 0.42 * crest - 0.16 * trough)).clamp(0., 1.);
        let mut fr = lerp(rr, cr, mix_core);
        let mut fg = lerp(rg, cg, mix_core);
        let mut fb = lerp(rb, cb, mix_core);

        if crest > 0.18 {
            let glow_lift =
                (0.35 + 0.65 * (1. - rad).powf(1.6)) * smoothstep(0.18, 1.0, crest) * 0.72;
            fr = lerp(fr, 255., glow_lift);
            fg = lerp(fg, 255., glow_lift);
            fb = lerp(fb, 255., glow_lift);
        }

        let r = fr.clamp(0., 255.).round() as u8;
        let g = fg.clamp(0., 255.).round() as u8;
        let b = fb.clamp(0., 255.).round() as u8;
        pixels[p.index] = Color32::from_rgba_unmultiplied(r, g, b, p.alpha);
    }

    egui::ColorImage::new([FIELD_WIDTH, FIELD_HEIGHT], pixels)
}

fn shaded_mark_texture(
    ui: &Ui,
    phase: Option<f32>,
    state: &MotionState,
    pal: &WavePalette,
) -> egui::TextureId {
    let cache_id = egui::Id::new("naro reply wave mark");
    let key = (
        ui.visuals().dark_mode,
        phase.map_or(u16::MAX, |p| (p.clamp(0., 1.) * 1000.).round() as u16),
    );
    let opts = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));

    if let Some(mut cache) = ui.data(|data| data.get_temp::<AnimatedMarkCache>(cache_id)) {
        let id = cache.texture.id();
        if cache.last_key != Some(key) {
            cache.texture.set(shade_mark_image(state, pal), opts);
            cache.last_key = Some(key);
            ui.data_mut(|data| data.insert_temp(cache_id, cache));
        }
        return id;
    }

    let texture = ui
        .ctx()
        .load_texture("Naro reply mark", shade_mark_image(state, pal), opts);
    let id = texture.id();
    ui.data_mut(|data| {
        data.insert_temp(
            cache_id,
            AnimatedMarkCache {
                texture,
                last_key: Some(key),
            },
        );
    });
    id
}

fn paint_mark(ui: &Ui, rect: Rect, phase: Option<f32>) {
    let size = rect.size().min_elem();
    let mark_width = size * 0.78;
    let mark_height = mark_width * MARK_ASPECT;
    let center = rect.center();
    let mark = Rect::from_center_size(center, vec2(mark_width, mark_height));
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));

    let pal = wave_palette(ui);
    let state = evaluate_single_echo(phase);
    let (halo_tex, glow_tex, ring_band_tex, ring_ridge_tex) = static_textures(ui);
    let mark_tex = shaded_mark_texture(ui, phase, &state, &pal);
    let painter = ui.painter();

    // 1) Concentric liquid water-ripple rings expanding smoothly from the center crossing.
    for ring in state.rings.iter().flatten() {
        let alpha = (ring.alpha * pal.ring_boost).clamp(0., 0.92);
        if alpha < 0.01 {
            continue;
        }
        let radius = mark_width * ring.radius * 0.96;
        let half = radius / RING_RIDGE_NORM * (0.94 + 0.08 * ring.thickness);
        let ring_rect = Rect::from_center_size(center, vec2(half * 2., half * 2.));
        painter.image(
            ring_band_tex,
            ring_rect,
            uv,
            pal.ring_outer.gamma_multiply(alpha),
        );
        painter.image(
            ring_ridge_tex,
            ring_rect,
            uv,
            pal.ring_inner.gamma_multiply(alpha * 0.85),
        );
    }

    // 2) Soft ambient glow around the exact undeformed Naro mark.
    let halo_w = mark_width * (HALO_WIDTH as f32 / FIELD_WIDTH as f32);
    let halo_h = mark_height * (HALO_HEIGHT as f32 / FIELD_HEIGHT as f32);
    let halo_rect = Rect::from_center_size(center, vec2(halo_w, halo_h));
    painter.image(
        halo_tex,
        halo_rect,
        uv,
        pal.halo.gamma_multiply(pal.base_halo_alpha),
    );

    // 3) Localized gliding optical bloom following each wave crest along the strokes.
    let field = mark_field();
    for sample in &field.halo_samples {
        let wv = state.wave_at(sample.stroke, sample.u);
        if wv <= 0.14 {
            continue;
        }
        let strength = ((wv - 0.14) / 0.95).clamp(0., 1.);
        let pos = pos2(
            mark.left() + sample.nx * mark_width,
            mark.top() + sample.ny * mark_height,
        );
        let rad = mark_width * (0.17 + 0.10 * strength);
        let glow_rect = Rect::from_center_size(pos, vec2(rad * 2., rad * 2.));
        painter.image(
            glow_tex,
            glow_rect,
            uv,
            pal.halo
                .gamma_multiply(pal.crest_halo_alpha * strength * 0.34),
        );
    }

    // 4) Center crossing luminous resonance glow.
    if state.collision_glow > 0.01 {
        let g = state.collision_glow;
        let outer_rad = mark_width * (0.24 + 0.18 * g);
        painter.image(
            glow_tex,
            Rect::from_center_size(center, vec2(outer_rad * 2., outer_rad * 2.)),
            uv,
            pal.ring_outer.gamma_multiply(0.42 * g),
        );
        let inner_rad = mark_width * (0.13 + 0.09 * g);
        painter.image(
            glow_tex,
            Rect::from_center_size(center, vec2(inner_rad * 2., inner_rad * 2.)),
            uv,
            Color32::WHITE.gamma_multiply(0.68 * g),
        );
    }

    // 5) Crisp, 100% undeformed shaded Naro light bars on top.
    painter.image(mark_tex, mark, uv, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centerline_samples_stay_inside_both_bundled_logo_strokes() {
        let field = mark_field();
        assert!(field.active.iter().any(|p| p.stroke == 0));
        assert!(field.active.iter().any(|p| p.stroke == 1));

        let mut alpha_grid = vec![0u8; FIELD_WIDTH * FIELD_HEIGHT];
        for p in &field.active {
            alpha_grid[p.index] = p.alpha;
        }

        for stroke in 0..2 {
            for step in 0..=24 {
                let pt = sample_stroke_point(stroke, step as f32 / 24.);
                let x = ((pt.x * FIELD_WIDTH as f32).floor() as usize).min(FIELD_WIDTH - 1);
                let y = ((pt.y * FIELD_HEIGHT as f32).floor() as usize).min(FIELD_HEIGHT - 1);
                assert!(
                    alpha_grid[y * FIELD_WIDTH + x] >= 180,
                    "centerline point stroke={stroke} step={step} fell outside opaque logo"
                );
            }
        }
    }

    #[test]
    fn single_echo_wave_sweeps_forward_returns_and_spawns_center_ripples() {
        let quiet = evaluate_single_echo(None);
        assert_eq!(quiet.wave_at(0, 0.5), 0.);
        assert_eq!(quiet.collision_glow, 0.);
        assert!(quiet.rings.iter().all(Option::is_none));

        let forward = evaluate_single_echo(Some(0.14));
        assert!(forward.wave_at(0, 0.35) > forward.wave_at(1, 0.35));

        let crossing = evaluate_single_echo(Some(0.24));
        assert!(crossing.collision_glow > 0.5);
        assert!(crossing.rings[0].is_some());

        let returning = evaluate_single_echo(Some(0.72));
        assert!(returning.rings[1].is_some());
        assert!(returning.wave_at(0, 0.8) > 0.1 || returning.wave_at(1, 0.8) > 0.1);
    }

    #[test]
    fn mark_geometry_stays_fixed_while_wave_shading_animates() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(24., 24.), vec2(16., 16.));
        let draw = |phase| {
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| paint_mark(ui, rect, phase));
            });
            let mark_bounds = output
                .shapes
                .iter()
                .rev()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) => Some(mesh.calc_bounds()),
                    _ => None,
                })
                .unwrap();
            let mesh_count = output
                .shapes
                .iter()
                .filter(|shape| matches!(shape.shape, egui::Shape::Mesh(_)))
                .count();
            (mark_bounds, mesh_count)
        };

        let (still_bounds, still_meshes) = draw(None);
        let (early_bounds, early_meshes) = draw(Some(0.16));
        let (ripple_bounds, ripple_meshes) = draw(Some(0.36));

        assert_eq!(still_bounds, early_bounds);
        assert_eq!(still_bounds, ripple_bounds);
        assert_eq!(still_meshes, 2); // ambient halo + undeformed mark only
        assert!(early_meshes > still_meshes);
        assert!(ripple_meshes > still_meshes);
    }
}
