use super::model_picker::EFFORT_PALETTES;
use super::*;
use egui::{
    Pos2, Vec2,
    epaint::{Mesh, RectShape, Tessellator},
    pos2,
};

const CLICK_GAP: f64 = 0.7;
const MAGNET_RADIUS: f32 = 104.;
const MAX_OFFSET: f32 = 6.5;
const ORB_RADIUS: f32 = 4.5;
const GLOW_SCALE: f32 = 2.1;
const GLOW_UV: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));

struct Mote {
    position: Pos2,
    velocity: Vec2,
    radius: f32,
    life: f32,
}

struct Orb {
    position: Pos2,
    velocity: Vec2,
}

pub(super) struct Water<'a> {
    bounds: Rect,
    crest_x: f32,
    fallback_y: f32,
    wave: Option<&'a mut EffortWaveState>,
}

impl<'a> Water<'a> {
    pub(super) fn new(
        bounds: Rect,
        composer_top: f32,
        pointer: Option<Pos2>,
        wave: Option<&'a mut EffortWaveState>,
    ) -> Self {
        let crest_x = wave.as_ref().map_or_else(
            || pointer.map_or(bounds.center().x, |pos| pos.x),
            |wave| bounds.left() + bounds.width() * wave.crest_x(),
        );
        Self {
            bounds,
            crest_x,
            fallback_y: (bounds.bottom() - (bounds.height() * 0.26).min(155.))
                .min(composer_top - 16.)
                .max(bounds.top() + 8.),
            wave,
        }
    }

    fn norm_x(&self, x: f32) -> f32 {
        ((x - self.bounds.left()) / self.bounds.width()).clamp(0., 1.)
    }

    fn half_width(&self) -> f32 {
        (self.bounds.width() * 0.09).clamp(32., 84.)
    }

    fn y_at(&self, x: f32) -> f32 {
        self.wave.as_ref().map_or_else(
            || self.fallback_y + 14. * (1. - (-((x - self.crest_x) / 98.).powi(2)).exp()),
            |wave| wave.crest_y_at(self.norm_x(x), self.bounds),
        )
    }

    fn splash(&mut self, x: f32, strength: f32) {
        let norm_x = self.norm_x(x);
        if let Some(wave) = &mut self.wave {
            wave.trigger_ripple(norm_x, strength);
        }
    }
}

#[derive(Default)]
pub(crate) struct HomePlayground {
    home_epoch: Option<u64>,
    logo_rect: Option<Rect>,
    animate: bool,
    logo_offset: Vec2,
    logo_velocity: Vec2,
    logo_frame: Option<f64>,
    logo_click: Option<f64>,
    click_count: u8,
    last_pointer_click: Option<f64>,
    active: bool,
    combo: u32,
    best: u32,
    missed_combo: Option<(u32, f64)>,
    spawn_in: f32,
    spawn_position: f32,
    physics_frame: Option<f64>,
    drops: Vec<Mote>,
    sparks: Vec<Mote>,
    orbs: Vec<Orb>,
    light_texture: Option<egui::TextureHandle>,
}

impl HomePlayground {
    pub(in crate::desktop) fn new(best: u32) -> Self {
        Self {
            best,
            ..Self::default()
        }
    }

    pub(in crate::desktop) fn best(&self) -> u32 {
        self.best
    }

    pub(super) fn set_home(&mut self, epoch: Option<u64>) {
        if self.home_epoch != epoch {
            self.dismiss();
            self.drops.clear();
            self.logo_rect = None;
            self.reset_logo();
            self.home_epoch = epoch;
        }
    }

    pub(super) fn set_motion(&mut self, animate: bool) {
        if self.animate != animate {
            self.animate = animate;
            if !animate {
                self.dismiss();
                self.reset_logo();
                self.drops.clear();
                self.sparks.clear();
            }
        }
    }

    fn reset_logo(&mut self) {
        self.logo_offset = Vec2::ZERO;
        self.logo_velocity = Vec2::ZERO;
        self.logo_frame = None;
        self.logo_click = None;
    }

    pub(super) fn logo_contains(&self, pos: Pos2) -> bool {
        self.logo_rect.is_some_and(|rect| rect.contains(pos))
    }

    pub(super) fn begin_welcome(&mut self) {
        self.logo_rect = None;
    }

    pub(super) fn observe_input(&mut self, ctx: &egui::Context) {
        let (dismiss, click) = ctx.input(|input| {
            (
                input.key_pressed(egui::Key::Escape) || !input.focused,
                input
                    .pointer
                    .interact_pos()
                    .filter(|_| input.pointer.primary_clicked()),
            )
        });
        if dismiss {
            self.dismiss();
        } else if !self.active && click.is_some_and(|pos| !self.logo_contains(pos)) {
            self.last_pointer_click = None;
            self.click_count = 0;
        }
    }

    pub(super) fn observe_edit(&mut self, changed: bool, composing: bool) {
        if changed || composing {
            self.dismiss();
        }
    }

    pub(super) fn dismiss(&mut self) {
        self.last_pointer_click = None;
        self.click_count = 0;
        if !std::mem::take(&mut self.active) {
            return;
        }
        self.combo = 0;
        self.missed_combo = None;
        if self.animate {
            for orb in self.orbs.drain(..) {
                scatter(&mut self.sparks, orb.position, 6, 0.32);
            }
            for drop in self.drops.drain(..) {
                scatter(&mut self.sparks, drop.position, 2, 0.24);
            }
        } else {
            self.orbs.clear();
        }
    }

    pub(super) fn click(
        &mut self,
        view: &mut View,
        next: &mut usize,
        time: f64,
        origin: Pos2,
        pointer_click: bool,
    ) {
        if self.home_epoch.is_none() {
            return;
        }
        view.advance_welcome_greeting(next);
        if !self.animate {
            return;
        }
        self.logo_click = Some(time);
        if self.drops.len() >= 24 {
            self.drops.drain(..4);
        }
        for (index, dx) in [-1.5, -0.5, 0.5, 1.5].into_iter().enumerate() {
            self.drops.push(Mote {
                position: origin + vec2(dx * 3., 6.),
                velocity: vec2(dx * 42., -44. - (index % 3) as f32 * 18.),
                radius: 1.8 + (index % 3) as f32 * 0.45,
                life: 4.,
            });
        }
        if pointer_click && !self.active {
            let previous = self.last_pointer_click.replace(time);
            self.click_count = if previous.is_some_and(|last| time <= last + CLICK_GAP) {
                self.click_count + 1
            } else {
                1
            };
            if self.click_count == 5 {
                self.active = true;
                self.spawn_in = 0.18;
                self.spawn_position = 0.5;
            }
        }
    }

    fn logo_transform(
        &mut self,
        time: f64,
        center: Pos2,
        pointer: Option<Pos2>,
    ) -> (Vec2, Vec2, bool) {
        if !self.animate || self.home_epoch.is_none() {
            return (Vec2::ZERO, Vec2::splat(1.), false);
        }
        let dt = self
            .logo_frame
            .replace(time)
            .map_or(1. / 60., |last| (time - last).clamp(0., 1. / 30.) as f32);
        let target = pointer.map_or(Vec2::ZERO, |pos| {
            let delta = pos - center;
            let pull = 0.17 * (1. - delta.length_sq() / MAGNET_RADIUS.powi(2)).max(0.);
            let distance = (delta.length() * pull).min(MAX_OFFSET);
            delta.normalized() * distance
        });
        self.logo_velocity += ((target - self.logo_offset) * 215. - self.logo_velocity * 18.) * dt;
        self.logo_offset += self.logo_velocity * dt;
        if self.logo_offset.length_sq() > MAX_OFFSET.powi(2) {
            self.logo_offset = self.logo_offset.normalized() * MAX_OFFSET;
        }
        let age = self.logo_click.map_or(1., |click| (time - click) as f32);
        let squash = if age < 0.5 {
            -0.13 * (-10. * age).exp() * (24. * age).cos()
        } else {
            0.
        };
        if age < 0.5
            || self.logo_velocity.length_sq() > 0.04
            || (target - self.logo_offset).length_sq() > 0.0025
        {
            return (self.logo_offset, self.logo_scale(squash), true);
        }
        self.logo_offset = target;
        self.logo_velocity = Vec2::ZERO;
        (target, self.logo_scale(0.), false)
    }

    fn logo_scale(&self, squash: f32) -> Vec2 {
        let hover = self.logo_offset.length() * 0.005;
        vec2(1. + hover - 0.75 * squash, 1. + hover + squash)
    }

    pub(super) fn score(&self, time: f64) -> Option<(u32, f32)> {
        if !self.active {
            return None;
        }
        if let Some((count, missed_at)) = self.missed_combo {
            let fade = 1. - ((time - missed_at) / 0.42).clamp(0., 1.) as f32;
            if fade > 0. {
                return Some((count, 0.76 * fade));
            }
        }
        Some((self.combo, if self.combo == 0 { 0.55 } else { 0.76 }))
    }

    pub(super) fn show_greeting(
        &self,
        ui: &mut Ui,
        time: f64,
        greeting: &str,
        project_name: Option<&str>,
    ) {
        let language = Language::in_ui(ui);
        let palette = Palette::of(ui);
        let progress = self
            .logo_click
            .map_or(1., |click| ((time - click) / 0.17).clamp(0., 1.) as f32);
        let alpha = 1. - 0.56 * (1. - progress).powi(2);
        let greeting = ui.add_visible(
            !self.active,
            Label::new(
                RichText::new(language.text(greeting))
                    .size(28.)
                    .strong()
                    .color(palette.ink.gamma_multiply(alpha)),
            )
            .halign(Align::Center)
            .wrap(),
        );
        if let Some(name) = project_name {
            ui.add_visible(
                !self.active,
                Label::new(RichText::new(name).size(14.).color(palette.muted))
                    .halign(Align::Center)
                    .truncate(),
            );
        }
        if let Some((combo, opacity)) = self.score(time) {
            let mut caption = language.format("连击 {count}", &[("count", &combo.to_string())]);
            if self.best > 0 {
                caption.push_str("  ·  ");
                caption.push_str(
                    &language.format("最高 {count}", &[("count", &self.best.to_string())]),
                );
            }
            ui.painter().text(
                greeting.rect.center_top() + vec2(0., 3.),
                egui::Align2::CENTER_TOP,
                caption,
                FontId::proportional(11.5),
                palette.muted.gamma_multiply(opacity),
            );
        }
    }

    pub(super) fn has_effects(&self) -> bool {
        self.active || !self.drops.is_empty() || !self.sparks.is_empty()
    }

    pub(super) fn advance(&mut self, time: f64, water: &mut Water<'_>) {
        if !self.has_effects() {
            self.physics_frame = None;
            return;
        }
        let dt = self
            .physics_frame
            .replace(time)
            .map_or(0., |last| (time - last).clamp(0., 0.05) as f32);
        self.sparks.retain_mut(|spark| {
            spark.velocity.y += 96. * dt;
            spark.position += spark.velocity * dt;
            spark.life -= dt;
            spark.life > 0.
        });
        self.drops.retain_mut(|drop| {
            drop.velocity.y += 415. * dt;
            drop.position += drop.velocity * dt;
            drop.position.x = drop
                .position
                .x
                .clamp(water.bounds.left(), water.bounds.right());
            drop.life -= dt;
            let surface = water.y_at(drop.position.x);
            if drop.velocity.y > 0. && drop.position.y + drop.radius >= surface {
                water.splash(drop.position.x, 0.29);
                scatter(&mut self.sparks, pos2(drop.position.x, surface), 3, 0.34);
                return false;
            }
            drop.life > 0.
        });

        if !self.active {
            return;
        }
        let pace = self.combo.min(12) as f32;
        self.spawn_in -= dt;
        if self.spawn_in <= 0. && self.orbs.len() < 2 {
            let seed = self.spawn_position;
            self.spawn_position = (seed + 0.618_034).fract();
            self.orbs.push(Orb {
                position: pos2(
                    water.bounds.left() + water.bounds.width() * (0.14 + seed * 0.72),
                    water.bounds.top() - ORB_RADIUS,
                ),
                velocity: vec2(((seed * 7.).fract() - 0.5) * 20., 58. + pace * 1.5),
            });
            self.spawn_in = 3.4 - pace * 0.075;
        }
        self.orbs.retain_mut(|orb| {
            orb.velocity.y = (orb.velocity.y + 35. * dt).min(144. + pace * 2.);
            orb.position += orb.velocity * dt;
            orb.position.x = orb
                .position
                .x
                .clamp(water.bounds.left(), water.bounds.right());
            let x = orb.position.x;
            let surface = water.y_at(x);
            if orb.position.y + ORB_RADIUS < surface {
                return true;
            }
            if (x - water.crest_x).abs() <= water.half_width() + ORB_RADIUS {
                self.combo = self.combo.saturating_add(1);
                self.best = self.best.max(self.combo);
                self.missed_combo = None;
                water.splash(x, 0.67);
                scatter(&mut self.sparks, pos2(x, surface), 8, 0.55);
            } else if self.combo != 0 {
                self.missed_combo = Some((std::mem::take(&mut self.combo), time));
            }
            false
        });
    }

    fn paint(&mut self, painter: &egui::Painter, water: &Water<'_>, color: Color32) {
        if self.active {
            for index in 0..12 {
                let x = |step| water.crest_x + water.half_width() * (step as f32 / 6. - 1.);
                let (a, b) = (x(index), x(index + 1));
                let strength = 1. - ((index as f32 + 0.5) / 6. - 1.).abs();
                painter.line_segment(
                    [pos2(a, water.y_at(a)), pos2(b, water.y_at(b))],
                    Stroke::new(1.6, color.gamma_multiply(0.43 * strength)),
                );
            }
        }
        let texture = self
            .light_texture
            .get_or_insert_with(|| make_light_texture(painter.ctx()))
            .id();
        for orb in &self.orbs {
            let drift = orb.velocity * 0.12;
            let center = orb.position - drift * 0.54;
            let size = vec2(ORB_RADIUS * 1.8, ORB_RADIUS * 1.4 + drift.length());
            let mut trail = Mesh::with_texture(texture);
            trail.add_rect_with_uv(
                Rect::from_center_size(center, size),
                GLOW_UV,
                color.gamma_multiply(0.24),
            );
            let angle = (-orb.velocity.x).atan2(orb.velocity.y);
            trail.rotate(egui::emath::Rot2::from_angle(angle), center);
            painter.add(egui::Shape::mesh(trail));
            paint_light(
                painter,
                texture,
                orb.position,
                ORB_RADIUS,
                color.gamma_multiply(0.86),
            );
        }
        for drop in &self.drops {
            paint_light(
                painter,
                texture,
                drop.position,
                drop.radius,
                color.gamma_multiply(0.77),
            );
        }
        for spark in &self.sparks {
            paint_light(
                painter,
                texture,
                spark.position,
                spark.radius,
                color.gamma_multiply((spark.life * 2.2).min(0.72)),
            );
        }
    }
}

fn scatter(sparks: &mut Vec<Mote>, origin: Pos2, count: usize, life: f32) {
    for index in 0..count.min(96_usize.saturating_sub(sparks.len())) {
        let angle = (index as f32 + 0.5) / count as f32 * std::f32::consts::TAU;
        sparks.push(Mote {
            position: origin,
            velocity: vec2(angle.cos() * 55., -18. - angle.sin().abs() * 74.),
            radius: 1.1 + (index % 3) as f32 * 0.5,
            life: life * (0.78 + (index % 3) as f32 * 0.11),
        });
    }
}

fn make_light_texture(ctx: &egui::Context) -> egui::TextureHandle {
    const SIDE: usize = 64;
    let pixels = (0..SIDE * SIDE)
        .map(|index| {
            let normalized = |pixel: usize| (pixel as f32 + 0.5) * 2. / SIDE as f32 - 1.;
            let x = normalized(index % SIDE);
            let y = normalized(index / SIDE);
            let opacity = (1. - x * x - y * y).max(0.).powi(3);
            Color32::from_white_alpha((opacity * 255.).round() as u8)
        })
        .collect();
    ctx.load_texture(
        "home playground soft light",
        egui::ColorImage::new([SIDE, SIDE], pixels),
        egui::TextureOptions::LINEAR,
    )
}

fn paint_light(
    painter: &egui::Painter,
    texture: egui::TextureId,
    position: Pos2,
    radius: f32,
    tint: Color32,
) {
    let extent = Vec2::splat(radius * GLOW_SCALE * 2.);
    painter.image(
        texture,
        Rect::from_center_size(position, extent),
        GLOW_UV,
        tint,
    );
}

fn paint_logo(ui: &Ui, texture: egui::TextureId, rect: Rect, tilt: f32) {
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
    let shape = RectShape::filled(rect, 14., Color32::WHITE).with_texture(texture, uv);
    if tilt.abs() < 0.001 {
        ui.painter().add(shape);
        return;
    }
    // Rotate the tessellated image to preserve its feathered, rounded corners.
    let options = ui.ctx().tessellation_options(|options| *options);
    let mut mesh = Mesh::with_texture(texture);
    Tessellator::new(ui.ctx().pixels_per_point(), options, [1, 1], Vec::new())
        .tessellate_rect(&shape, &mut mesh);
    mesh.rotate(egui::emath::Rot2::from_angle(tilt), rect.center());
    ui.painter().add(egui::Shape::mesh(mesh));
}

impl Desktop {
    pub(super) fn home_logo(&mut self, ui: &mut Ui, time: f64) {
        let language = Language::in_ui(ui);
        let enabled = self.home_playground.home_epoch.is_some();
        let sense = if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(52.), sense);
        self.home_playground.logo_rect = Some(rect.intersect(ui.clip_rect()));
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, enabled, language.text("换一句问候语"))
        });
        let pointer_click = response.clicked_by(egui::PointerButton::Primary);
        if response.clicked() {
            if pointer_click && let Some(editor) = self.composer_focus {
                ui.memory_mut(|memory| {
                    if memory.had_focus_last_frame(editor) {
                        memory.request_focus(editor);
                    }
                });
            }
            self.home_playground.click(
                &mut self.view,
                &mut self.next_welcome_greeting,
                time,
                rect.center() + self.home_playground.logo_offset,
                pointer_click,
            );
        }
        let pointer = ui.input(|input| {
            (!input.pointer.any_down())
                .then(|| input.pointer.hover_pos())
                .flatten()
        });
        let (offset, scale, moving) =
            self.home_playground
                .logo_transform(time, rect.center(), pointer);
        let draw_rect = Rect::from_center_size(rect.center() + offset, rect.size() * scale);
        paint_logo(
            ui,
            self.brand.texture_id(ui),
            draw_rect,
            (offset.x * 0.42).to_radians(),
        );
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.expand(3.),
                15.,
                Stroke::new(1., Palette::of(ui).accent),
                StrokeKind::Outside,
            );
        }
        if moving {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
    }

    pub(super) fn paint_home_playground(
        &mut self,
        ctx: &egui::Context,
        bounds: Rect,
        composer_top: f32,
        has_wave: bool,
        effort_palette: Option<usize>,
    ) {
        if self.home_playground.logo_rect.is_none() {
            self.home_playground.dismiss();
        }
        if !bounds.is_positive() {
            return;
        }
        let (time, pointer) = ctx.input(|input| {
            (
                input.time,
                input
                    .pointer
                    .hover_pos()
                    .filter(|pos| bounds.contains(*pos)),
            )
        });
        let mut water = Water::new(
            bounds,
            composer_top,
            pointer,
            has_wave.then_some(&mut self.effort_wave),
        );
        self.home_playground.advance(time, &mut water);
        if !self.home_playground.has_effects() {
            return;
        }
        let color = effort_palette.map_or_else(
            || Palette::from_context(ctx).accent,
            |index| EFFORT_PALETTES[index][1],
        );
        let clip = bounds.with_max_y(composer_top);
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new("home playground"));
        self.home_playground.paint(
            &ctx.layer_painter(layer).with_clip_rect(clip),
            &water,
            color,
        );
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}
