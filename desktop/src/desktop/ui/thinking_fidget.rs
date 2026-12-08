use super::model_picker::{EFFORT_PALETTES, effort_palette_index};
use super::*;
use crate::desktop::view_state::ConversationTab;
use std::collections::VecDeque;

pub(super) const STARDUST_COUNT: usize = 15;
pub(super) const STARDUST_FADE_OUT_SECS: f32 = 0.6;
const STARDUST_FADE_IN_TAU: f32 = 0.34;
const POINTER_RADIUS: f32 = 115.;
const TRAIL_MAX_POINTS: usize = 5;

#[derive(Debug, Clone, Copy)]
pub(super) struct FidgetPalette {
    pub(super) core: Color32,
    pub(super) mid: Color32,
    pub(super) halo: Color32,
}

impl FidgetPalette {
    pub(super) fn from_effort_stops(stops: [Color32; 3], dark: bool) -> Self {
        if dark {
            Self {
                core: stops[2],
                mid: stops[1],
                halo: stops[1],
            }
        } else {
            Self {
                core: lerp_color(stops[0], stops[1], 0.45),
                mid: stops[1],
                halo: lerp_color(stops[1], stops[2], 0.35),
            }
        }
    }

    pub(super) fn from_accent(accent: Color32, dark: bool) -> Self {
        if dark {
            Self {
                core: lerp_color(accent, Color32::WHITE, 0.32),
                mid: accent,
                halo: accent,
            }
        } else {
            Self {
                core: accent,
                mid: accent,
                halo: accent,
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct StardustParticle {
    home_nx: f32,
    home_ny: f32,
    offset: egui::Vec2,
    vel: egui::Vec2,
    radius: f32,
    phase: f32,
    freq_x: f32,
    freq_y: f32,
    drift_amp: egui::Vec2,
    twinkle_speed: f32,
    color_mix: f32,
    alpha_scale: f32,
    swirl_sign: f32,
    trail: VecDeque<egui::Vec2>,
}

impl StardustParticle {
    fn seeded(index: usize) -> Self {
        let count = STARDUST_COUNT as f32;
        let frac = ((index as f32 * 0.618_033_988_75) + 0.17).fract();
        let spread = (index as f32 + 0.5) / count;
        // Stratified across the glow band with gentle central bias.
        let centered = 0.5 + (spread - 0.5) * 0.88;
        let home_nx = (centered + (frac - 0.5) * 0.08).clamp(0.06, 0.94);
        let row_frac = ((index as f32 * 0.381_966_011_25) + 0.29).fract();
        let home_ny = 0.20 + row_frac * 0.68;

        let radius = 1.35 + ((index * 7) % 5) as f32 * 0.25;
        let phase = index as f32 * 1.43 + frac * std::f32::consts::TAU * 0.35;
        let freq_x = 0.32 + ((index * 3) % 5) as f32 * 0.055;
        let freq_y = 0.26 + ((index * 5) % 4) as f32 * 0.06;
        let drift_amp = vec2(7.0 + (index % 4) as f32 * 2.2, 3.2 + (index % 3) as f32 * 1.5);
        let twinkle_speed = 0.7 + ((index * 11) % 6) as f32 * 0.16;
        let color_mix = ((index * 3) % 7) as f32 / 6.0;
        let alpha_scale = 0.62 + ((index * 5) % 4) as f32 * 0.12;
        let swirl_sign = if index % 2 == 0 { 1.0 } else { -1.0 };

        Self {
            home_nx,
            home_ny,
            offset: egui::Vec2::ZERO,
            vel: egui::Vec2::ZERO,
            radius,
            phase,
            freq_x,
            freq_y,
            drift_amp,
            twinkle_speed,
            color_mix,
            alpha_scale,
            swirl_sign,
            trail: VecDeque::with_capacity(TRAIL_MAX_POINTS),
        }
    }

    fn anchor(&self, band: Rect) -> egui::Pos2 {
        egui::pos2(
            band.left() + self.home_nx * band.width(),
            band.top() + self.home_ny * band.height(),
        )
    }

    fn reset_motion(&mut self) {
        self.offset = egui::Vec2::ZERO;
        self.vel = egui::Vec2::ZERO;
        self.trail.clear();
    }

    #[cfg(test)]
    pub(super) fn offset(&self) -> egui::Vec2 {
        self.offset
    }

    #[cfg(test)]
    pub(super) fn velocity(&self) -> egui::Vec2 {
        self.vel
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ThinkingFidgetState {
    particles: Vec<StardustParticle>,
    visibility: f32,
    last_time: Option<f64>,
    last_pointer: Option<egui::Pos2>,
    pointer_vel: egui::Vec2,
    gather_pulse: f32,
    gather_point: Option<egui::Pos2>,
    was_gathering: bool,
}

impl Default for ThinkingFidgetState {
    fn default() -> Self {
        Self {
            particles: (0..STARDUST_COUNT).map(StardustParticle::seeded).collect(),
            visibility: 0.,
            last_time: None,
            last_pointer: None,
            pointer_vel: egui::Vec2::ZERO,
            gather_pulse: 0.,
            gather_point: None,
            was_gathering: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FidgetPointerInput {
    pub(super) pos: Option<egui::Pos2>,
    pub(super) secondary_down: bool,
    pub(super) blank_primary_clicked: bool,
}

fn exp_alpha(dt: f32, tau: f32) -> f32 {
    if dt <= 0. || tau <= 0. {
        return 0.;
    }
    1. - (-dt / tau).exp()
}

fn clamp_vec_len(v: egui::Vec2, max_len: f32) -> egui::Vec2 {
    let len_sq = v.length_sq();
    if len_sq > max_len * max_len {
        v * (max_len / len_sq.sqrt())
    } else {
        v
    }
}

pub(super) fn is_thinking_waiting(view: &View, has_routing_tab: bool) -> bool {
    if view.is_new() || view.stopping {
        return false;
    }
    let (active_tab, routing_side) = view.conversation_tabs.visible_panes(has_routing_tab);
    if routing_side.is_none() && active_tab != ConversationTab::Chat {
        return false;
    }
    if !view.busy() {
        return false;
    }
    let Some(snapshot) = &view.snapshot else {
        return true;
    };
    if let Some(run_id) = &view.run
        && &snapshot.run.id != run_id
    {
        return true;
    }
    if snapshot.status != Status::Running {
        return false;
    }
    let replies = snapshot.replies();
    let Some(current) = replies.last() else {
        return true;
    };
    let has_body_text = !current.text.trim().is_empty();
    let has_running_step = current.work.steps.iter().any(|step| {
        step.status == StepStatus::Running
            && matches!(
                step.kind,
                StepKind::Thinking | StepKind::Reasoning | StepKind::Tool | StepKind::Command
            )
    });
    !has_body_text || has_running_step
}

pub(super) fn stardust_band_rect(chat_rect: Rect, composer_top: f32) -> Option<Rect> {
    let top_limit = chat_rect.top() + 6.;
    let bottom = (composer_top - 4.).min(chat_rect.bottom() - 4.);
    let avail_h = bottom - top_limit;
    if chat_rect.width() < 48. || avail_h < 24. {
        return None;
    }
    let band_height = (avail_h * 0.28).clamp(84., 148.).min(avail_h);
    let band_top = (bottom - band_height).max(top_limit);
    let inset_x = (chat_rect.width() * 0.03).clamp(8., 20.);
    let left = chat_rect.left() + inset_x;
    let right = chat_rect.right() - inset_x;
    if right <= left + 16. || bottom <= band_top + 16. {
        return None;
    }
    Some(Rect::from_min_max(
        egui::pos2(left, band_top),
        egui::pos2(right, bottom),
    ))
}

impl ThinkingFidgetState {
    pub(super) fn reset(&mut self) {
        self.visibility = 0.;
        self.last_time = None;
        self.last_pointer = None;
        self.pointer_vel = egui::Vec2::ZERO;
        self.gather_pulse = 0.;
        self.gather_point = None;
        self.was_gathering = false;
        for particle in &mut self.particles {
            particle.reset_motion();
        }
    }

    pub(super) fn step(
        &mut self,
        time: f64,
        animate: bool,
        active: bool,
        band: Rect,
        chat_rect: Rect,
        pointer: FidgetPointerInput,
    ) -> bool {
        if !animate || !band.is_positive() {
            self.reset();
            return false;
        }
        if !active && self.visibility <= 0. {
            self.last_time = None;
            self.last_pointer = None;
            self.pointer_vel = egui::Vec2::ZERO;
            self.gather_pulse = 0.;
            self.gather_point = None;
            self.was_gathering = false;
            return false;
        }

        let was_hidden = self.visibility <= 0.;
        let dt = self
            .last_time
            .replace(time)
            .map_or(0., |previous| (time - previous).clamp(0., 0.08) as f32);

        if active {
            if was_hidden {
                for particle in &mut self.particles {
                    particle.reset_motion();
                    // Softly rise from slightly lower in the glow band on initial emergence.
                    particle.offset = vec2(0., 8.);
                }
            }
            if dt > 0. {
                self.visibility =
                    (self.visibility + (1. - self.visibility) * exp_alpha(dt, STARDUST_FADE_IN_TAU))
                        .min(1.);
                if self.visibility > 0.998 {
                    self.visibility = 1.;
                }
            } else if self.visibility == 0. {
                self.visibility = 0.02;
            }
        } else {
            self.gather_pulse = 0.;
            self.was_gathering = false;
            if dt > 0. {
                self.visibility = (self.visibility - dt / STARDUST_FADE_OUT_SECS).max(0.);
            }
            if self.visibility <= 0. {
                self.reset();
                return false;
            }
        }

        // Update pointer velocity cleanly when pointer moves inside chat area.
        let active_pointer = pointer.pos.filter(|pos| chat_rect.contains(*pos));
        if let Some(pos) = active_pointer {
            if let Some(prev) = self.last_pointer
                && dt > 1e-4
            {
                let raw_vel = clamp_vec_len((pos - prev) / dt, 900.);
                let smooth = exp_alpha(dt, 0.045);
                self.pointer_vel += (raw_vel - self.pointer_vel) * smooth;
            } else {
                self.pointer_vel = egui::Vec2::ZERO;
            }
            self.last_pointer = Some(pos);
        } else {
            self.last_pointer = None;
            self.pointer_vel *= 1. - exp_alpha(dt, 0.08);
        }

        // Handle right-hold or blank-tap gather & scatter.
        if active && pointer.blank_primary_clicked {
            if let Some(pos) = active_pointer {
                self.gather_pulse = 0.42;
                self.gather_point = Some(band.clamp(pos));
            }
        }
        if self.gather_pulse > 0. {
            self.gather_pulse = (self.gather_pulse - dt).max(0.);
        }
        let gathering_hold = active && pointer.secondary_down && active_pointer.is_some();
        let gathering = gathering_hold || (active && self.gather_pulse > 0.);
        let gather_center = if gathering_hold {
            active_pointer
                .map(|pos| band.clamp(pos))
                .unwrap_or_else(|| band.center())
        } else {
            self.gather_point.unwrap_or_else(|| band.center())
        };
        let just_released = self.was_gathering && !gathering;
        self.was_gathering = gathering;

        let ptr_speed = self.pointer_vel.length();
        let damping = (-3.2 * dt).exp();
        let influence_band = band.expand(44.);
        let hover_pointer = if active {
            active_pointer.filter(|pos| influence_band.contains(*pos))
        } else {
            None
        };

        for particle in &mut self.particles {
            let anchor = particle.anchor(band);
            let ambient = vec2(
                (time as f32 * particle.freq_x + particle.phase).sin() * particle.drift_amp.x,
                (time as f32 * particle.freq_y + particle.phase * 1.31).cos() * particle.drift_amp.y,
            );
            let mut rest_offset = ambient;
            if !active {
                // Softly settle downward as visibility fades out.
                rest_offset.y += (1. - self.visibility) * 18.;
            }

            if dt > 0. {
                let world_pos = anchor + particle.offset;

                if let Some(ptr) = hover_pointer {
                    let delta = world_pos - ptr;
                    let dist = delta.length();
                    if dist < POINTER_RADIUS {
                        let falloff = (1. - dist / POINTER_RADIUS).powi(2);
                        let radial = if dist > 1e-3 {
                            delta / dist
                        } else {
                            vec2(particle.phase.cos(), particle.phase.sin())
                        };
                        let tangent = vec2(-radial.y, radial.x) * particle.swirl_sign;
                        // Gentle repulsion + subtle tangential swirl + cursor wake arc.
                        particle.vel += radial * (falloff * 145. * dt);
                        particle.vel += tangent * (falloff * (52. + 0.11 * ptr_speed) * dt);
                        particle.vel += self.pointer_vel * (falloff * 0.36 * dt);
                    }
                }

                if gathering {
                    let to_center = gather_center - world_pos;
                    let dist = to_center.length();
                    if dist > 1e-3 {
                        let dir = to_center / dist;
                        let tangent = vec2(-dir.y, dir.x) * particle.swirl_sign;
                        let pull = (dist * 4.8).min(240.);
                        particle.vel += dir * (pull * dt) + tangent * (28. * dt);
                    }
                } else if just_released {
                    let away = world_pos - gather_center;
                    let dist = away.length();
                    let dir = if dist > 1e-3 {
                        away / dist
                    } else {
                        vec2(particle.phase.cos(), particle.phase.sin())
                    };
                    particle.vel += dir * 64.;
                }

                // Soft spring return toward ambient anchor + exponential damping.
                let spring_k = if active { 4.2 } else { 3.0 };
                particle.vel += (rest_offset - particle.offset) * (spring_k * dt);
                particle.vel *= damping;
                particle.vel = clamp_vec_len(particle.vel, 360.);
                particle.offset += particle.vel * dt;

                // Keep particles softly contained near the glow band.
                let max_dx = band.width() * 0.45;
                let max_dy = band.height() * 0.75;
                particle.offset.x = particle.offset.x.clamp(-max_dx, max_dx);
                particle.offset.y = particle.offset.y.clamp(-max_dy, max_dy);

                if particle.vel.length_sq() > 144. || !particle.trail.is_empty() {
                    particle.trail.push_back(particle.offset);
                    while particle.trail.len() > TRAIL_MAX_POINTS {
                        particle.trail.pop_front();
                    }
                }
            }
        }

        true
    }

    pub(super) fn paint(
        &self,
        painter: &egui::Painter,
        band: Rect,
        time: f64,
        dark: bool,
        fidget_palette: FidgetPalette,
    ) {
        if self.visibility <= 0. || !band.is_positive() {
            return;
        }
        let ease = self.visibility * self.visibility * (3. - 2. * self.visibility);
        let master_alpha = if dark { 0.44 * ease } else { 0.34 * ease };

        for particle in &self.particles {
            let anchor = particle.anchor(band);
            let pos = anchor + particle.offset;
            if !band.expand(24.).contains(pos) {
                continue;
            }
            let twinkle = 0.76
                + 0.24 * (time as f32 * (0.85 + particle.twinkle_speed) + particle.phase).sin();
            let alpha = particle.alpha_scale * twinkle * master_alpha;

            let base_color = lerp_color(fidget_palette.mid, fidget_palette.core, particle.color_mix);
            let halo_color = fidget_palette.halo;

            if particle.trail.len() >= 2 && particle.vel.length_sq() > 100. {
                let count = particle.trail.len();
                for idx in 1..count {
                    let prev = anchor + particle.trail[idx - 1];
                    let curr = anchor + particle.trail[idx];
                    let progress = idx as f32 / count as f32;
                    let stroke_alpha = alpha * 0.22 * progress;
                    painter.line_segment(
                        [prev, curr],
                        Stroke::new(
                            (particle.radius * 0.85).max(0.9),
                            base_color.gamma_multiply(stroke_alpha),
                        ),
                    );
                }
            }

            painter.circle_filled(
                pos,
                particle.radius * 3.4,
                halo_color.gamma_multiply(alpha * 0.14),
            );
            painter.circle_filled(
                pos,
                particle.radius * 1.85,
                base_color.gamma_multiply(alpha * 0.34),
            );
            painter.circle_filled(
                pos,
                particle.radius,
                fidget_palette.core.gamma_multiply(alpha * 0.88),
            );
        }
    }

    #[cfg(test)]
    pub(super) fn visibility(&self) -> f32 {
        self.visibility
    }

    #[cfg(test)]
    pub(super) fn particles(&self) -> &[StardustParticle] {
        &self.particles
    }
}

impl Desktop {
    fn thinking_fidget_palette(&self, ctx: &egui::Context, dark: bool) -> FidgetPalette {
        if !self.show_effort_text
            && let Some(catalog) = self.models.get(&self.view.target_provider)
            && let Some(model_id) = self.view.selected_model(Some(catalog))
            && let Some(model) = catalog.models.iter().find(|model| model.id == model_id)
            && let Some(effort) =
                model.reasoning_choice(self.selected_reasoning_effort(Some(catalog)))
            && let Some(index) = model
                .reasoning_efforts
                .iter()
                .position(|choice| choice.id == effort.id)
        {
            let stops = EFFORT_PALETTES[effort_palette_index(
                &effort.id,
                index,
                model.reasoning_efforts.len(),
            )];
            return FidgetPalette::from_effort_stops(stops, dark);
        }
        let palette = Palette::from_context(ctx);
        FidgetPalette::from_accent(palette.accent, dark)
    }

    fn thinking_fidget_chat_rect(
        &mut self,
        chat_bounds: Rect,
        composer_rect: Rect,
        has_routing_tab: bool,
    ) -> Option<Rect> {
        let (_, routing_side) = self.view.conversation_tabs.visible_panes(has_routing_tab);
        let mut rect = chat_bounds;
        rect.max.y = rect.max.y.min(composer_rect.top());
        if let Some(side) = routing_side {
            use crate::desktop::view_state::ConversationSide;
            let ratio = (*self.view.conversation_tabs.split_ratio(side))
                .unwrap_or(0.5)
                .clamp(0.2, 0.8);
            match side {
                ConversationSide::Left => {
                    rect.min.x += rect.width() * ratio;
                }
                ConversationSide::Right => {
                    rect.max.x -= rect.width() * (1. - ratio);
                }
                ConversationSide::Top => {
                    rect.min.y += rect.height() * ratio;
                }
                ConversationSide::Bottom => {
                    rect.max.y -= rect.height() * (1. - ratio);
                }
            }
        }
        rect.is_positive().then_some(rect)
    }

    pub(super) fn paint_thinking_fidget(
        &mut self,
        ctx: &egui::Context,
        chat_bounds: Rect,
        composer_rect: Rect,
        has_routing_tab: bool,
    ) {
        let animate = super::effort_wave::motion_allowed(ctx);
        if !animate {
            self.thinking_fidget.reset();
            return;
        }
        let Some(chat_rect) =
            self.thinking_fidget_chat_rect(chat_bounds, composer_rect, has_routing_tab)
        else {
            self.thinking_fidget.reset();
            return;
        };
        let Some(band) = stardust_band_rect(chat_rect, composer_rect.top()) else {
            self.thinking_fidget.reset();
            return;
        };

        let active = is_thinking_waiting(&self.view, has_routing_tab);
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

        let using_pointer = ctx.is_using_pointer();
        let (time, focused, pointer) = ctx.input(|input| {
            let pos = input
                .pointer
                .hover_pos()
                .or_else(|| input.pointer.interact_pos());
            let secondary_down =
                !pointer_blocked && input.pointer.button_down(egui::PointerButton::Secondary);
            let blank_primary_clicked = !pointer_blocked
                && input.pointer.primary_clicked()
                && !using_pointer
                && pos.is_some_and(|p| {
                    input
                        .pointer
                        .press_origin()
                        .is_none_or(|origin| (p - origin).length() < 6.)
                });
            (
                input.time,
                input.focused,
                FidgetPointerInput {
                    pos: if pointer_blocked { None } else { pos },
                    secondary_down,
                    blank_primary_clicked,
                },
            )
        });

        let running = self
            .thinking_fidget
            .step(time, animate, active, band, chat_rect, pointer);
        if !running {
            return;
        }

        let dark = ctx.style().visuals.dark_mode;
        let fidget_palette = self.thinking_fidget_palette(ctx, dark);
        let layer = egui::LayerId::new(egui::Order::Background, egui::Id::new("thinking_fidget"));
        let painter = ctx.layer_painter(layer).with_clip_rect(chat_rect);
        self.thinking_fidget
            .paint(&painter, band, time, dark, fidget_palette);

        if focused {
            let interval = if !active || pointer.pos.is_some() {
                16
            } else {
                24
            };
            ctx.request_repaint_after(Duration::from_millis(interval));
        }
    }
}
