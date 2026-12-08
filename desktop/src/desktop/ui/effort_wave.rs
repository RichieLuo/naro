use super::model_picker::{EFFORT_PALETTES, effort_palette_index};
use super::*;

pub(super) const EFFORT_WAVE_COLUMNS: usize = 48;
const EFFORT_WAVE_ROWS: usize = 20;
const WAVE_POINTS: usize = EFFORT_WAVE_COLUMNS + 1;

// 1D spring-damper water wave tuning. The mirror neighbours at both ends turn a
// disturbance into a soft reflecting wave, while global + edge damping makes the
// reflection decay instead of ringing forever.
const WAVE_COUPLING: f32 = 190.0;
const WAVE_DAMPING: f32 = 3.0;
const WAVE_EDGE_DAMPING: f32 = 1.4;
const WAVE_FIXED_STEP: f32 = 1.0 / 120.0;
const WAVE_ENERGY_FLOOR: f32 = 0.0004;
const WAVE_CREST_SCALE: f32 = 0.9;
const PALETTE_SWEEP_SECS: f32 = 0.55;
const PALETTE_SWEEP_EDGE: f32 = 0.14;
// Input pulses have their own envelopes so repeated keys cannot build up water energy.
const TYPING_ATTACK_SECS: f64 = 0.055;
const TYPING_PULSE_SECS: f64 = 0.50;
const TYPING_MAX_HEIGHT: f32 = 0.032;
const LAUNCH_GATHER_SECS: f64 = 0.18;
const LAUNCH_SPREAD_SECS: f64 = 0.90;

fn exp_alpha(dt: f32, tau: f32) -> f32 {
    if dt <= 0. || tau <= 0. {
        return 0.;
    }
    1. - (-dt / tau).exp()
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

#[cfg(target_os = "windows")]
fn system_reduces_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };

    let mut enabled: windows_sys::core::BOOL = 1;
    // SPI_GETCLIENTAREAANIMATION writes a BOOL to the supplied pointer.
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            std::ptr::from_mut(&mut enabled).cast(),
            0,
        )
    };
    result != 0 && enabled == 0
}

#[cfg(target_os = "macos")]
fn system_reduces_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn system_reduces_motion() -> bool {
    false
}

pub(super) fn motion_allowed(ctx: &egui::Context) -> bool {
    ctx.style().animation_time > 0. && !system_reduces_motion()
}

#[derive(Debug, Clone, Copy)]
struct PromptSpan {
    center: f32,
    radius: f32,
}

#[derive(Debug, Clone, Copy)]
struct TypingPulse {
    span: PromptSpan,
    start: f64,
    from: f32,
    peak: f32,
}

impl TypingPulse {
    fn height_at(&self, time: f64) -> f32 {
        let age = time - self.start;
        let attack = smoothstep((age / TYPING_ATTACK_SECS) as f32);
        let release = smoothstep(
            ((age - TYPING_ATTACK_SECS) / (TYPING_PULSE_SECS - TYPING_ATTACK_SECS)) as f32,
        );
        (self.from + (self.peak - self.from) * attack) * (1. - release)
    }

    fn displacement_at(&self, time: f64, x: f32) -> f32 {
        let distance = (x - self.span.center) / self.span.radius;
        self.height_at(time) * (1. - distance * distance).max(0.).powi(2)
    }
}

#[derive(Debug, Clone, Copy)]
struct LaunchPulse {
    center: f32,
    start: f64,
    typing: Option<TypingPulse>,
}

impl LaunchPulse {
    fn displacement_at(&self, time: f64, x: f32) -> f32 {
        const HEIGHT: f32 = 0.105;
        let age = time - self.start;
        let distance = (x - self.center).abs();
        if age < LAUNCH_GATHER_SECS {
            let gather = smoothstep((age / LAUNCH_GATHER_SECS) as f32);
            let width = 0.18 - 0.08 * gather;
            let typing = self
                .typing
                .map_or(0., |pulse| pulse.displacement_at(time, x));
            return typing * (1. - gather) + HEIGHT * gather * (-(distance / width).powi(2)).exp();
        }

        let spread = (((age - LAUNCH_GATHER_SECS) / LAUNCH_SPREAD_SECS) as f32).clamp(0., 1.);
        let front = spread * self.center.max(1. - self.center);
        let width = 0.10 + 0.035 * spread;
        HEIGHT * (1. - smoothstep(spread)) * (-((distance - front) / width).powi(2)).exp()
    }
}

/// A single light particle that hops off a crest when a ripple is triggered and
/// then drifts back down and fades out. Kept deliberately small and restrained.
#[derive(Debug, Clone)]
struct WaveParticle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    size: f32,
}

#[derive(Clone, Copy)]
struct CrestSample {
    crest: f32,
    primary: f32,
    proximity: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct EffortWaveState {
    last_time: Option<f64>,
    follow_weight: f32,
    smooth_x: f32,
    smooth_y: f32,
    target_x: f32,
    target_y: f32,
    was_home: bool,
    releasing_from_home: bool,
    last_pointer_x: Option<f32>,
    last_composer_rect: Option<Rect>,
    bounds: Option<Rect>,
    prompt_span: Option<PromptSpan>,
    navigation_epoch: u64,
    typing_pulse: Option<TypingPulse>,
    launch_pulse: Option<LaunchPulse>,

    heights: [f32; WAVE_POINTS],
    velocities: [f32; WAVE_POINTS],
    wave_energy: f32,
    particles: Vec<WaveParticle>,

    palette_initialized: bool,
    palette_index: usize,
    from_palette_index: usize,
    palette_transition_start: f64,
    palette_transition_duration: f32,
    surge: f32,
}

impl Default for EffortWaveState {
    fn default() -> Self {
        Self {
            last_time: None,
            follow_weight: 0.,
            smooth_x: 0.5,
            smooth_y: 0.5,
            target_x: 0.5,
            target_y: 0.5,
            was_home: false,
            releasing_from_home: false,
            last_pointer_x: None,
            last_composer_rect: None,
            bounds: None,
            prompt_span: None,
            navigation_epoch: 0,
            typing_pulse: None,
            launch_pulse: None,
            heights: [0.0; WAVE_POINTS],
            velocities: [0.0; WAVE_POINTS],
            wave_energy: 0.,
            particles: Vec::new(),
            palette_initialized: false,
            palette_index: 0,
            from_palette_index: 0,
            palette_transition_start: 0.0,
            palette_transition_duration: 0.0,
            surge: 0.,
        }
    }
}

impl EffortWaveState {
    pub(super) fn set_composer_rect(&mut self, rect: Rect) {
        self.last_composer_rect = Some(rect);
    }

    pub(super) fn set_prompt_rect(&mut self, rect: Rect) {
        self.prompt_span = self.bounds.and_then(|bounds| {
            let prompt = bounds.intersect(rect);
            (prompt.width() > 0.).then(|| PromptSpan {
                center: (prompt.center().x - bounds.left()) / bounds.width(),
                radius: prompt.width() / (2. * bounds.width()),
            })
        });
    }

    pub(super) fn reset(&mut self, time: f64, is_home: bool) {
        self.last_time = Some(time);
        self.follow_weight = 0.;
        self.was_home = is_home;
        self.releasing_from_home = false;
        self.last_pointer_x = None;
        self.bounds = None;
        self.prompt_span = None;
        self.typing_pulse = None;
        self.launch_pulse = None;
        self.heights = [0.0; WAVE_POINTS];
        self.velocities = [0.0; WAVE_POINTS];
        self.wave_energy = 0.;
        self.particles.clear();
        self.surge = 0.;
        self.palette_initialized = false;
        self.from_palette_index = self.palette_index;
        self.palette_transition_duration = 0.0;
    }

    fn measure_energy(&self) -> f32 {
        let mut energy = 0.0f32;
        for index in 0..WAVE_POINTS {
            energy += self.velocities[index] * self.velocities[index];
        }
        for index in 0..EFFORT_WAVE_COLUMNS {
            let diff = self.heights[index + 1] - self.heights[index];
            energy += WAVE_COUPLING * diff * diff;
        }
        energy / WAVE_POINTS as f32
    }

    /// Excite the water grid with a vertical velocity kick around a horizontal
    /// position. Used for gentle pointer-velocity disturbances.
    fn excite(&mut self, norm_x: f32, impulse: f32, radius: f32) {
        let center = norm_x.clamp(0., 1.) * EFFORT_WAVE_COLUMNS as f32;
        let radius_points = (radius * EFFORT_WAVE_COLUMNS as f32).max(1.);
        for index in 0..WAVE_POINTS {
            let d = (index as f32 - center) / radius_points;
            let falloff = (-(d * d)).exp();
            self.velocities[index] += impulse * falloff;
        }
        self.wave_energy = self.measure_energy();
    }

    fn advance_wave(&mut self, dt: f32) {
        let mut accel = [0.0f32; WAVE_POINTS];
        for index in 0..WAVE_POINTS {
            // Reflecting (mirror) boundaries: a crest bounces back as a crest.
            let left = if index == 0 {
                self.heights[1]
            } else {
                self.heights[index - 1]
            };
            let right = if index + 1 == WAVE_POINTS {
                self.heights[WAVE_POINTS - 2]
            } else {
                self.heights[index + 1]
            };
            accel[index] = WAVE_COUPLING * (left + right - 2.0 * self.heights[index]);
        }
        let damping = (-WAVE_DAMPING * dt).exp();
        let edge_damping = (-WAVE_EDGE_DAMPING * dt).exp();
        for index in 0..WAVE_POINTS {
            self.velocities[index] = (self.velocities[index] + accel[index] * dt) * damping;
            self.heights[index] = (self.heights[index] + self.velocities[index] * dt) * damping;
            if index == 0 || index + 1 == WAVE_POINTS {
                self.velocities[index] *= edge_damping;
                self.heights[index] *= edge_damping;
            }
        }
        self.wave_energy = self.measure_energy();
    }

    fn advance_particles(&mut self, dt: f32) {
        const GRAVITY: f32 = 0.30;
        const LIFETIME: f32 = 1.05;
        for particle in &mut self.particles {
            particle.y += particle.vy * dt;
            particle.vy -= GRAVITY * dt;
            particle.x += particle.vx * dt;
            if particle.y < 0. {
                particle.y = 0.;
                particle.vy = -particle.vy * 0.22;
                particle.vx *= 0.9;
            }
            particle.life -= dt / LIFETIME;
        }
        self.particles.retain(|particle| particle.life > 0.);
    }

    fn integrate_physics(&mut self, dt: f32) {
        let mut remaining = dt;
        while remaining > 0. {
            let sub = remaining.min(WAVE_FIXED_STEP);
            self.advance_wave(sub);
            remaining -= sub;
        }
        self.advance_particles(dt);
    }

    fn spawn_particles(&mut self, norm_x: f32, strength: f32) {
        let count = (2 + (strength * 8.0) as usize).min(4);
        for k in 0..count {
            let spread = k as f32 - (count as f32 - 1.) / 2.;
            let x = (norm_x + spread * 0.03).clamp(0., 1.);
            self.particles.push(WaveParticle {
                x,
                y: 0.,
                vx: spread.signum() * 0.015,
                vy: 0.06 + (k % 3) as f32 * 0.012,
                life: 1.,
                size: 1. + (k % 2) as f32 * 0.5,
            });
        }
    }

    pub(super) fn step(
        &mut self,
        time: f64,
        animate: bool,
        is_home: bool,
        pointer: Option<egui::Pos2>,
        bounds: Rect,
    ) -> bool {
        if !animate || !bounds.is_positive() {
            self.reset(time, is_home);
            return false;
        }
        self.bounds = Some(bounds);
        if !is_home
            || self
                .typing_pulse
                .is_some_and(|pulse| time - pulse.start >= TYPING_PULSE_SECS)
        {
            self.typing_pulse = None;
        }
        if self
            .launch_pulse
            .is_some_and(|pulse| time - pulse.start >= LAUNCH_GATHER_SECS + LAUNCH_SPREAD_SECS)
        {
            self.launch_pulse = None;
        }
        let dt = self
            .last_time
            .replace(time)
            .map_or(0., |previous| (time - previous).clamp(0., 0.1) as f32);

        let pointer_in_bounds = pointer
            .filter(|pos| bounds.contains(*pos))
            .map(|pos| {
                (
                    ((pos.x - bounds.left()) / bounds.width()).clamp(0., 1.),
                    ((pos.y - bounds.top()) / bounds.height()).clamp(0., 1.),
                )
            });

        let target_weight;
        if is_home {
            self.was_home = true;
            self.releasing_from_home = false;
            if let Some((nx, ny)) = pointer_in_bounds {
                target_weight = 1.;
                if self.follow_weight < 0.02 {
                    self.smooth_x = nx;
                    self.smooth_y = ny;
                }
                self.target_x = nx;
                self.target_y = ny;
                let pos_alpha_x = exp_alpha(dt, 0.11);
                let pos_alpha_y = exp_alpha(dt, 0.14);
                self.smooth_x += (self.target_x - self.smooth_x) * pos_alpha_x;
                self.smooth_y += (self.target_y - self.smooth_y) * pos_alpha_y;
                let weight_alpha = exp_alpha(dt, 0.24);
                self.follow_weight += (1. - self.follow_weight) * weight_alpha;
                if self.follow_weight > 0.998 {
                    self.follow_weight = 1.;
                }
            } else {
                target_weight = 0.;
                let pos_alpha = exp_alpha(dt, 0.18);
                self.smooth_x += (self.target_x - self.smooth_x) * pos_alpha;
                self.smooth_y += (self.target_y - self.smooth_y) * pos_alpha;
                let weight_alpha = exp_alpha(dt, 0.45);
                self.follow_weight *= 1. - weight_alpha;
                if self.follow_weight < 0.002 {
                    self.follow_weight = 0.;
                }
            }
        } else {
            if self.was_home && self.follow_weight > 0.002 {
                self.releasing_from_home = true;
            }
            self.was_home = false;
            target_weight = 0.;
            if self.follow_weight > 0. {
                if self.releasing_from_home
                    && let Some((nx, ny)) = pointer_in_bounds
                {
                    let grip = self.follow_weight * self.follow_weight;
                    let drift_x = exp_alpha(dt, 0.16) * grip * 0.45;
                    let drift_y = exp_alpha(dt, 0.20) * grip * 0.45;
                    self.smooth_x += (nx - self.smooth_x) * drift_x;
                    self.smooth_y += (ny - self.smooth_y) * drift_y;
                }
                let release_tau = if self.releasing_from_home { 0.80 } else { 0.45 };
                let weight_alpha = exp_alpha(dt, release_tau);
                self.follow_weight *= 1. - weight_alpha;
                if self.follow_weight < 0.002 {
                    self.follow_weight = 0.;
                    self.releasing_from_home = false;
                }
            } else {
                self.releasing_from_home = false;
            }
        }

        // A fast horizontal swipe on the home page leaves a gentle, delayed wake.
        if is_home {
            if let Some((nx, _)) = pointer_in_bounds {
                let velocity = self
                    .last_pointer_x
                    .map_or(0., |previous| (nx - previous) / dt.max(1e-4));
                self.last_pointer_x = Some(nx);
                let speed = velocity.abs();
                if speed > 0.5 {
                    let impulse = (velocity.clamp(-5., 5.) * 0.05).clamp(-0.10, 0.10);
                    self.excite(nx, impulse, 0.10);
                }
            } else {
                self.last_pointer_x = None;
            }
        } else {
            self.last_pointer_x = None;
        }

        self.integrate_physics(dt);
        let surge_tau = 0.28;
        self.surge *= 1. - exp_alpha(dt, surge_tau);
        if self.surge < 0.0005 {
            self.surge = 0.;
        }

        if !self.palette_transitioning(time) && self.palette_transition_duration > 0. {
            self.from_palette_index = self.palette_index;
            self.palette_transition_duration = 0.0;
        }

        let weight_settling = (self.follow_weight - target_weight).abs() > 0.002;
        let pos_settling = is_home
            && self.follow_weight > 0.002
            && ((self.smooth_x - self.target_x).abs() > 0.0015
                || (self.smooth_y - self.target_y).abs() > 0.0015);
        let physics_settling = self.wave_energy > WAVE_ENERGY_FLOOR
            || !self.particles.is_empty()
            || self.surge > 0.0005
            || self.typing_pulse.is_some()
            || self.launch_pulse.is_some()
            || self.palette_transitioning(time);
        weight_settling || pos_settling || physics_settling
    }

    fn crest_sample(&self, time: f64, x: f32) -> CrestSample {
        let component = |cycles_across: f64, period: f64, offset: f64| {
            (std::f64::consts::TAU * (cycles_across * x as f64 + (time / period).fract()) + offset)
                .sin() as f32
        };
        let s1 = component(1.09, -61., 0.48);
        let s2 = component(2.06, 47., 1.9);
        let s3 = component(3.27, -67., -0.92);
        let ambient = 0.64 + 0.16 * s1 + 0.112 * s2 + 0.055 * s3;
        let weight = self.follow_weight;
        let proximity = 0.72 + 0.28 * self.smooth_y;
        let mut primary = 0.;
        let crest = if weight <= 0. {
            ambient
        } else {
            let dx = x - self.smooth_x;
            primary = (-(dx / 0.21).powi(2)).exp();
            let breathe = 0.03 * s1;
            let left_shoulder = (-((dx + 0.18) / 0.19).powi(2)).exp();
            let right_shoulder = (-((dx - 0.18) / 0.19).powi(2)).exp();
            let gentle_ambient = 0.045 * s1 + 0.032 * s2 + 0.018 * s3;
            let interactive = (0.30
                + 0.58 * proximity * primary
                + (0.11 + breathe) * left_shoulder
                + (0.11 - breathe) * right_shoulder
                + gentle_ambient)
                .clamp(0.18, 0.96);
            (ambient + (interactive - ambient) * weight).clamp(0.18, 0.97)
        };
        CrestSample {
            crest,
            primary,
            proximity,
        }
    }

    fn interpolate_height(&self, x: f32) -> f32 {
        let fx = (x.clamp(0., 1.) * EFFORT_WAVE_COLUMNS as f32).clamp(0., EFFORT_WAVE_COLUMNS as f32);
        let left = fx.floor() as usize;
        let right = (left + 1).min(EFFORT_WAVE_COLUMNS);
        let t = fx - left as f32;
        self.heights[left] * (1. - t) + self.heights[right] * t
    }

    fn crest_height_at(&self, time: f64, norm_x: f32) -> f32 {
        let norm_x = norm_x.clamp(0., 1.);
        let sample = self.crest_sample(time, norm_x);
        (sample.crest
            + self.interpolate_height(norm_x) * WAVE_CREST_SCALE
            + self.surge * 0.5
            + self.prompt_displacement_at(time, norm_x))
            .clamp(0.02, 0.97)
    }

    fn prompt_displacement_at(&self, time: f64, x: f32) -> f32 {
        if let Some(pulse) = self.launch_pulse {
            pulse.displacement_at(time, x)
        } else {
            self.typing_pulse
                .map_or(0., |pulse| pulse.displacement_at(time, x))
        }
    }

    fn wave_height(&self, bounds: Rect) -> f32 {
        ((bounds.height() * 0.36).clamp(180., 294.) * self.height_scale()).min(bounds.height())
    }

    pub(super) fn sample_columns(
        &self,
        time: f64,
    ) -> (
        [f32; EFFORT_WAVE_COLUMNS + 1],
        [f32; EFFORT_WAVE_COLUMNS + 1],
    ) {
        let mut crests = [0.0f32; EFFORT_WAVE_COLUMNS + 1];
        let mut opacity_scales = [1.0f32; EFFORT_WAVE_COLUMNS + 1];
        let weight = self.follow_weight;
        let surge = self.surge * 0.5;
        for column in 0..=EFFORT_WAVE_COLUMNS {
            let x = column as f32 / EFFORT_WAVE_COLUMNS as f32;
            let sample = self.crest_sample(time, x);
            crests[column] = (sample.crest + self.heights[column] * WAVE_CREST_SCALE + surge
                + self.prompt_displacement_at(time, x))
                .clamp(0.02, 0.97);
            if weight > 0. {
                opacity_scales[column] =
                    1. + weight * (0.16 * sample.primary * sample.proximity - 0.10 * (1. - sample.primary));
            }
        }
        (crests, opacity_scales)
    }

    pub(super) fn height_scale(&self) -> f32 {
        1. + 0.10 * self.follow_weight * (0.4 + 0.6 * self.smooth_y)
    }

    /// Kick a water ripple at a horizontal position so it spreads both ways.
    pub fn trigger_ripple(&mut self, norm_x: f32, strength: f32) {
        let strength = strength.clamp(0., 1.);
        let center = norm_x.clamp(0., 1.) * EFFORT_WAVE_COLUMNS as f32;
        for index in 0..WAVE_POINTS {
            let d = (index as f32 - center) / 2.0;
            let falloff = (-(d * d)).exp();
            self.heights[index] += strength * 0.16 * falloff;
        }
        self.spawn_particles(norm_x, strength);
        self.wave_energy = self.measure_energy();
    }

    pub(in crate::desktop) fn trigger_launch_pulse(&mut self, view: &View, time: f64) -> bool {
        let Some(span) = self.prompt_span.filter(|_| view.is_new()) else {
            return false;
        };
        self.launch_pulse = Some(LaunchPulse {
            center: span.center,
            start: time,
            typing: self.typing_pulse.take(),
        });
        true
    }

    pub(super) fn trigger_typing_pulse(&mut self, view: &View, time: f64, intensity: f32) -> bool {
        let Some(span) = self.prompt_span.filter(|_| view.is_new()) else {
            return false;
        };
        let from = self.typing_pulse.map_or(0., |pulse| pulse.height_at(time));
        self.typing_pulse = Some(TypingPulse {
            span,
            start: time,
            from,
            peak: (from + 0.015 * intensity.clamp(-1., 1.)).clamp(-0.009, TYPING_MAX_HEIGHT),
        });
        true
    }

    /// Screen-space Y of the current crest at a horizontal position, for
    /// particle splash-downs and mini-game collisions.
    pub fn crest_y_at(&self, norm_x: f32, bounds: Rect) -> f32 {
        let time = self.last_time.unwrap_or(0.0);
        let crest = self.crest_height_at(time, norm_x);
        bounds.bottom() - crest * self.wave_height(bounds)
    }

    pub(super) fn crest_x(&self) -> f32 {
        self.smooth_x
    }

    pub(super) fn set_palette(&mut self, time: f64, index: usize) {
        let index = index.min(EFFORT_PALETTES.len() - 1);
        if !self.palette_initialized {
            self.snap_palette(index);
            return;
        }
        if index == self.palette_index {
            return;
        }
        let rising = index > self.palette_index;
        self.from_palette_index = self.palette_index;
        self.palette_index = index;
        self.palette_transition_start = time;
        self.palette_transition_duration = PALETTE_SWEEP_SECS;
        self.surge = self.surge.max(if rising { 0.045 } else { 0.016 });
    }

    pub(super) fn snap_palette(&mut self, index: usize) {
        self.palette_initialized = true;
        self.palette_index = index.min(EFFORT_PALETTES.len() - 1);
        self.from_palette_index = self.palette_index;
        self.palette_transition_start = 0.0;
        self.palette_transition_duration = 0.0;
        self.surge = 0.0;
    }

    pub(super) fn palette_transitioning(&self, time: f64) -> bool {
        self.palette_transition_duration > 0.
            && (time - self.palette_transition_start) < self.palette_transition_duration as f64
    }

    fn palette_front(&self, time: f64) -> f32 {
        if self.palette_transition_duration <= 0. {
            return 1.0 + PALETTE_SWEEP_EDGE;
        }
        let t = (((time - self.palette_transition_start) as f32) / self.palette_transition_duration)
            .clamp(0., 1.);
        (t * t * (3. - 2. * t)) * (1.0 + PALETTE_SWEEP_EDGE)
    }

    pub(super) fn column_color(&self, time: f64, x: f32) -> Color32 {
        let from = EFFORT_PALETTES[self.from_palette_index.min(EFFORT_PALETTES.len() - 1)][1];
        let to = EFFORT_PALETTES[self.palette_index.min(EFFORT_PALETTES.len() - 1)][1];
        let front = self.palette_front(time);
        if front >= 1.0 + PALETTE_SWEEP_EDGE {
            return to;
        }
        if front <= 0.0 {
            return from;
        }
        let local = ((front - x) / PALETTE_SWEEP_EDGE).clamp(0., 1.);
        let blend = local * local * (3. - 2. * local);
        lerp_color(from, to, blend)
    }

    fn paint_particles(&self, mesh: &mut egui::epaint::Mesh, bounds: Rect, time: f64) {
        if self.particles.is_empty() {
            return;
        }
        let height = self.wave_height(bounds);
        for particle in &self.particles {
            let alpha = particle.life.clamp(0., 1.) * 0.55;
            if alpha <= 0.01 {
                continue;
            }
            let crest_y = self.crest_y_at(particle.x, bounds);
            let cx = bounds.left() + particle.x.clamp(0., 1.) * bounds.width();
            let cy = crest_y - particle.y * height;
            let radius = particle.size * 1.6;
            let color = self.column_color(time, particle.x).gamma_multiply(alpha);
            let base = mesh.vertices.len() as u32;
            for pos in [
                egui::pos2(cx, cy - radius),
                egui::pos2(cx + radius, cy),
                egui::pos2(cx, cy + radius),
                egui::pos2(cx - radius, cy),
            ] {
                mesh.colored_vertex(pos, color);
            }
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
    }

    #[cfg(test)]
    pub(super) fn follow_weight(&self) -> f32 {
        self.follow_weight
    }

    #[cfg(test)]
    pub(super) fn smooth_x(&self) -> f32 {
        self.smooth_x
    }

    #[cfg(test)]
    pub(super) fn wave_energy(&self) -> f32 {
        self.wave_energy
    }

    #[cfg(test)]
    pub(super) fn surge(&self) -> f32 {
        self.surge
    }

    #[cfg(test)]
    pub(super) fn palette_index(&self) -> usize {
        self.palette_index
    }

    #[cfg(test)]
    pub(super) fn heights(&self) -> &[f32] {
        &self.heights
    }
}

impl Desktop {
    pub(super) fn selected_effort_palette(&self) -> Option<usize> {
        let catalog = self.models.get(&self.view.target_provider)?;
        let model_id = self.view.selected_model(Some(catalog))?;
        let model = catalog.models.iter().find(|model| model.id == model_id)?;
        let effort = model.reasoning_choice(self.selected_reasoning_effort(Some(catalog)))?;
        let efforts = &model.reasoning_efforts;
        let index = efforts.iter().position(|choice| choice.id == effort.id)?;
        Some(effort_palette_index(&effort.id, index, efforts.len()))
    }

    pub(super) fn composer_effort_wave(
        &mut self,
        ctx: &egui::Context,
        bounds: Rect,
        palette_index: Option<usize>,
        animate: bool,
    ) -> Option<egui::Shape> {
        let (time, focused, pointer, clicked) = ctx.input(|input| {
            (
                input.time,
                input.focused,
                input
                    .pointer
                    .hover_pos()
                    .or_else(|| input.pointer.interact_pos()),
                input.pointer.primary_clicked(),
            )
        });
        let is_home = self.view.is_new();
        if self.effort_wave.navigation_epoch != self.epoch {
            self.effort_wave.navigation_epoch = self.epoch;
            self.effort_wave.typing_pulse = None;
            self.effort_wave.launch_pulse = None;
        }
        if self.show_effort_text || !bounds.is_positive() {
            self.effort_wave.reset(time, is_home);
            return None;
        }
        let Some(palette_index) = palette_index else {
            self.effort_wave.reset(time, is_home);
            return None;
        };

        if animate {
            self.effort_wave.set_palette(time, palette_index);
        } else {
            self.effort_wave.snap_palette(palette_index);
        }
        let pointer_blocked = self.action_dialog.is_some()
            || self.reference_picker.is_some()
            || self.view.agent_inspection.is_some()
            || self.view.helper_authorization.settings_open
            || self.view.helper_authorization.diff_modal.is_some()
            || self.pair_dialog
            || self.quota_dialog
            || self.thumbnails.is_preview_open()
            || self
                .view
                .question_form
                .as_ref()
                .is_some_and(|form| form.open);
        let popup_open = egui::Popup::is_any_open(ctx);
        if animate
            && is_home
            && !pointer_blocked
            && !popup_open
            && clicked
            && let Some(pos) = pointer
            && bounds.contains(pos)
            && !self.home_playground.logo_contains(pos)
            && !self
                .effort_wave
                .last_composer_rect
                .is_some_and(|rect| rect.contains(pos))
        {
            let norm_x = ((pos.x - bounds.left()) / bounds.width()).clamp(0., 1.);
            self.effort_wave.trigger_ripple(norm_x, 0.6);
        }
        let settling = self.effort_wave.step(
            time,
            animate,
            is_home,
            if pointer_blocked { None } else { pointer },
            bounds,
        );
        if animate && focused {
            let interval = if settling { 16 } else { 33 };
            ctx.request_repaint_after(std::time::Duration::from_millis(interval));
        }
        let time = if animate { time } else { 0. };
        let dark = ctx.style().visuals.dark_mode;
        let (wash_opacity, wave_opacity) = if dark { (0.12, 0.38) } else { (0.085, 0.31) };
        let height = self.effort_wave.wave_height(bounds);
        let mut mesh = egui::epaint::Mesh::default();
        let columns = EFFORT_WAVE_COLUMNS as u32;
        let rows = EFFORT_WAVE_ROWS as u32;
        let (crest_heights, opacity_scales) = self.effort_wave.sample_columns(time);
        for row in 0..=rows {
            let depth = 1. - row as f32 / rows as f32;
            let wash = (1. - depth / 0.46).max(0.) * wash_opacity;
            for (column, (crest_height, opacity_scale)) in crest_heights
                .iter()
                .zip(opacity_scales.iter())
                .enumerate()
            {
                let column = column as u32;
                let x = column as f32 / columns as f32;
                let fill = (1. - depth / crest_height).max(0.);
                let alpha = wash + wave_opacity * opacity_scale * fill * fill * (3. - 2. * fill);
                let position = egui::pos2(
                    bounds.left() + x * bounds.width(),
                    bounds.bottom() - depth * height,
                );
                let color = self.effort_wave.column_color(time, x);
                mesh.colored_vertex(position, color.gamma_multiply(alpha));
                if column < columns && row < rows {
                    let top_left = row * (columns + 1) + column;
                    let bottom_left = top_left + columns + 1;
                    mesh.add_triangle(top_left, top_left + 1, bottom_left);
                    mesh.add_triangle(top_left + 1, bottom_left + 1, bottom_left);
                }
            }
        }
        self.effort_wave.paint_particles(&mut mesh, bounds, time);
        Some(egui::Shape::mesh(mesh))
    }
}
