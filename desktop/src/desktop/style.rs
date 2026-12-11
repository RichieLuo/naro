use eframe::egui::{
    self, Atom, Button, Color32, FontFamily, FontId, Id, Margin, Painter, Pos2, Rect, RichText,
    Stroke, StrokeKind, TextStyle, Ui, WidgetInfo, WidgetType, vec2,
};

pub(super) const SCROLL_SOURCE: egui::scroll_area::ScrollSource = egui::scroll_area::ScrollSource {
    scroll_bar: true,
    drag: false,
    mouse_wheel: true,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub(super) const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub(super) fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.code() == code)
    }

    pub(super) fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Light => "浅色",
            Self::Dark => "深色",
        }
    }

    pub(super) fn apply(self, ctx: &egui::Context) {
        let (preference, window) = match self {
            Self::System => (
                egui::ThemePreference::System,
                egui::SystemTheme::SystemDefault,
            ),
            Self::Light => (egui::ThemePreference::Light, egui::SystemTheme::Light),
            Self::Dark => (egui::ThemePreference::Dark, egui::SystemTheme::Dark),
        };
        ctx.set_theme(preference);
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(window));
        ctx.request_repaint();
    }
}

/// Semantic colors shared by every desktop surface, including custom-painted widgets.
#[derive(Clone, Copy, Debug)]
pub(super) struct Palette {
    pub canvas: Color32,
    pub conversation: Color32,
    pub sidebar: Color32,
    pub paper: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub soft: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub tint: Color32,
    pub tint_line: Color32,
    pub accent_soft: Color32,
    pub danger: Color32,
    pub danger_surface: Color32,
    pub danger_hover: Color32,
    pub approval: Color32,
    pub warn: Color32,
    pub notice: Color32,
    pub added: Color32,
    pub online: Color32,
    pub online_bg: Color32,
    pub composer_text: Color32,
    pub composer_border: Color32,
    pub placeholder: Color32,
    pub selection: Color32,
    pub send_disabled: Color32,
    pub send_disabled_text: Color32,
    pub send_hover: Color32,
    pub backdrop: Color32,
    pub shadow: Color32,
}

impl Palette {
    pub(super) const LIGHT: Self = Self {
        canvas: Color32::from_rgb(245, 248, 252),
        conversation: Color32::WHITE,
        sidebar: Color32::from_rgb(243, 246, 251),
        paper: Color32::WHITE,
        ink: Color32::from_rgb(17, 22, 29),
        muted: Color32::from_rgb(74, 85, 101),
        line: Color32::from_rgb(220, 229, 240),
        soft: Color32::from_rgb(238, 243, 249),
        accent: Color32::from_rgb(53, 112, 181),
        accent_hover: Color32::from_rgb(41, 94, 160),
        on_accent: Color32::WHITE,
        tint: Color32::from_rgb(230, 240, 251),
        tint_line: Color32::from_rgb(189, 214, 240),
        accent_soft: Color32::from_rgb(216, 232, 250),
        danger: Color32::from_rgb(186, 62, 76),
        danger_surface: Color32::from_rgb(251, 239, 241),
        danger_hover: Color32::from_rgb(245, 223, 227),
        approval: Color32::from_rgb(153, 94, 20),
        warn: Color32::from_rgb(54, 94, 138),
        notice: Color32::from_rgb(242, 247, 253),
        added: Color32::from_rgb(50, 143, 108),
        online: Color32::from_rgb(58, 143, 122),
        online_bg: Color32::from_rgb(235, 247, 244),
        composer_text: Color32::from_gray(32),
        composer_border: Color32::from_gray(225),
        placeholder: Color32::from_gray(108),
        selection: Color32::from_gray(223),
        send_disabled: Color32::from_gray(241),
        send_disabled_text: Color32::from_gray(112),
        send_hover: Color32::from_gray(58),
        backdrop: Color32::from_rgba_premultiplied(18, 26, 37, 48),
        shadow: Color32::from_rgba_premultiplied(6, 10, 17, 16),
    };

    pub(super) const DARK: Self = Self {
        canvas: Color32::BLACK,
        conversation: Color32::BLACK,
        sidebar: Color32::from_gray(16),
        paper: Color32::from_gray(21),
        ink: Color32::from_gray(237),
        muted: Color32::from_gray(175),
        line: Color32::from_gray(55),
        soft: Color32::from_gray(34),
        accent: Color32::from_rgb(130, 183, 245),
        accent_hover: Color32::from_rgb(163, 203, 250),
        on_accent: Color32::from_gray(17),
        tint: Color32::from_gray(44),
        tint_line: Color32::from_gray(82),
        accent_soft: Color32::from_gray(37),
        danger: Color32::from_rgb(255, 148, 161),
        danger_surface: Color32::from_rgb(59, 36, 45),
        danger_hover: Color32::from_rgb(76, 43, 53),
        approval: Color32::from_rgb(245, 185, 94),
        warn: Color32::from_rgb(164, 201, 240),
        notice: Color32::from_gray(25),
        added: Color32::from_rgb(122, 215, 172),
        online: Color32::from_rgb(123, 216, 189),
        online_bg: Color32::from_rgb(28, 52, 50),
        composer_text: Color32::from_gray(237),
        composer_border: Color32::from_gray(55),
        placeholder: Color32::from_gray(139),
        selection: Color32::from_gray(65),
        send_disabled: Color32::from_gray(34),
        send_disabled_text: Color32::from_gray(175),
        send_hover: Color32::from_gray(214),
        backdrop: Color32::from_black_alpha(140),
        shadow: Color32::from_black_alpha(80),
    };

    pub(super) fn of(ui: &Ui) -> Self {
        Self::for_theme(if ui.visuals().dark_mode {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        })
    }

    pub(super) fn from_context(ctx: &egui::Context) -> Self {
        Self::for_theme(ctx.theme())
    }

    fn for_theme(theme: egui::Theme) -> Self {
        match theme {
            egui::Theme::Light => Self::LIGHT,
            egui::Theme::Dark => Self::DARK,
        }
    }
}

pub(super) fn setup(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::System);
    ctx.options_mut(|options| options.fallback_theme = egui::Theme::Light);
    let mut fonts = egui::FontDefinitions::default();
    let cjk = "noto-cjk".to_owned();
    fonts.font_data.insert(
        cjk.clone(),
        egui::FontData::from_static(include_bytes!("../../assets/NotoSansCJKsc-Regular.otf"))
            .into(),
    );
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        family.insert(0, cjk.clone());
    }
    if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
        // The emoji font also defines fullwidth ！ and ？. Resolve them as CJK text.
        let emoji = family
            .iter()
            .position(|name| matches!(name.as_str(), "NotoEmoji-Regular" | "emoji-icon-font"))
            .unwrap_or(family.len());
        family.insert(emoji, cjk);
    }
    ctx.set_fonts(fonts);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let palette = Palette::for_theme(theme);
        let mut visuals = match theme {
            egui::Theme::Light => egui::Visuals::light(),
            egui::Theme::Dark => egui::Visuals::dark(),
        };
        visuals.text_alpha_from_coverage = egui::epaint::AlphaFromCoverage::Gamma(0.78);
        visuals.override_text_color = Some(palette.ink);
        visuals.weak_text_color = Some(palette.placeholder);
        visuals.panel_fill = palette.canvas;
        visuals.window_fill = palette.paper;
        visuals.window_stroke = Stroke::new(1., palette.line);
        visuals.extreme_bg_color = palette.soft;
        visuals.faint_bg_color = palette.soft;
        visuals.code_bg_color = palette.soft;
        visuals.hyperlink_color = palette.accent;
        visuals.selection.bg_fill = palette.tint;
        visuals.selection.stroke = Stroke::new(1., palette.accent);
        visuals.text_cursor.stroke.color = palette.accent;
        visuals.window_shadow.color = palette.shadow;
        visuals.popup_shadow.color = palette.shadow;
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke.color = palette.ink;
        widgets.noninteractive.bg_stroke.color = palette.line;
        for (widget, fill, border) in [
            (&mut widgets.inactive, palette.paper, palette.line),
            (&mut widgets.hovered, palette.soft, palette.line),
            (&mut widgets.active, palette.tint, palette.tint_line),
            (&mut widgets.open, palette.soft, palette.line),
        ] {
            widget.weak_bg_fill = fill;
            widget.bg_fill = fill;
            widget.bg_stroke = Stroke::new(1., border);
            widget.fg_stroke.color = palette.ink;
            widget.corner_radius = 8.into();
            widget.expansion = 0.;
        }
        ctx.set_visuals_of(theme, visuals);
    }
    ctx.all_styles_mut(|style| {
        style.animation_time = 0.14;
        style.spacing.item_spacing = vec2(8., 7.);
        style.spacing.button_padding = vec2(10., 4.);
        style.spacing.interact_size.y = 28.;
        style.spacing.scroll.active_handle_opacity = 0.20;
        style.spacing.scroll.interact_handle_opacity = 0.35;
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(15.));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(13.));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(22.));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(13.));
    });
}

pub(super) fn context_menu_layout(ui: &mut Ui) {
    ui.set_width(156.);
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
}

/// Theme the resize edge without changing the widgets inside the panel.
pub(super) fn show_side_panel<R>(
    ctx: &egui::Context,
    panel: egui::SidePanel,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let palette = Palette::from_context(ctx);
    let style = ctx.style();
    // egui paints the resize edge using the parent UI's widget foreground strokes.
    ctx.style_mut(|style| {
        let widgets = &mut style.visuals.widgets;
        widgets.hovered.fg_stroke.color = palette.line;
        widgets.active.fg_stroke.color = palette.tint_line;
    });
    panel.show(ctx, |ui| {
        ctx.set_style(style.clone());
        ui.set_style(style);
        add_contents(ui)
    })
}

pub(super) fn lerp_color(from: Color32, to: Color32, t: f32) -> Color32 {
    let t = t.clamp(0., 1.);
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
        mix(from.a(), to.a()),
    )
}

pub(super) fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1. - t.clamp(0., 1.);
    1. - inv * inv * inv
}

pub(super) fn solid(
    ui: &mut Ui,
    fill: Color32,
    hover: Color32,
    draw: impl FnOnce(&mut Ui) -> egui::Response,
) -> egui::Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for (widget, color) in [
            (&mut widgets.inactive, fill),
            (&mut widgets.hovered, hover),
            (&mut widgets.active, hover),
        ] {
            widget.weak_bg_fill = color;
            widget.bg_fill = color;
            widget.bg_stroke = Stroke::NONE;
        }
        draw(ui)
    })
    .inner
}

pub(super) fn surface(palette: Palette, fill: Color32, padding: Margin) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .inner_margin(padding)
        .stroke(Stroke::new(1., palette.line))
        .corner_radius(12)
}

pub(super) fn popup(palette: Palette, padding: Margin) -> egui::Frame {
    surface(palette, palette.paper, padding).shadow(egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: palette.shadow,
    })
}

pub(super) fn copy_feedback_active(ui: &Ui, id: Id) -> bool {
    let Some(until) = ui.data(|data| data.get_temp::<f64>(id)) else {
        return false;
    };
    let remaining = until - ui.input(|input| input.time);
    if remaining > 0.0 {
        // An earlier repaint can consume a scheduled wake-up, so renew it while visible.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(remaining));
        true
    } else {
        ui.data_mut(|data| data.remove::<f64>(id));
        false
    }
}

pub(super) fn copy_with_feedback(ui: &Ui, id: Id, text: &str) {
    let until = ui.input(|input| input.time) + 3.0;
    ui.ctx().copy_text(text.to_owned());
    ui.data_mut(|data| data.insert_temp(id, until));
    ui.ctx().request_repaint();
}

#[derive(Clone, Copy, Hash)]
pub(super) enum Icon {
    Plus,
    More,
    Search,
    Pin,
    Folder,
    Devices,
    Agent,
    AgentSmall,
    Usage,
    Gear,
    Refresh,
    Image,
    Send,
    Stop,
    Copy,
    Close,
    Left,
    Right,
    Up,
    Down,
    Chat,
    Check,
    Routing,
    Lightning,
    LightningFilled,
    Lock,
    Unlock,
    ShieldCheck,
    Sliders,
    Pencil,
    Document,
    Code,
    Terminal,
    Blocked,
    Eye,
    GitBranch,
    Clock,
    Play,
    Bell,
    Desktop,
    Phone,
    Globe,
    Team,
}

impl Icon {
    pub(super) fn device_type(client_type: &str) -> Self {
        match client_type {
            "desktop" => Self::Desktop,
            "ios" | "android" => Self::Phone,
            "web" => Self::Globe,
            _ => Self::Devices,
        }
    }

    pub(super) fn permission(mode: &str) -> Self {
        match mode {
            "request-approval" | "manual" | "default" | "workspace-write" => Self::Lock,
            "full-access" | "bypassPermissions" | "turbo" | "danger-full-access" => Self::Unlock,
            "approve-for-me" | "auto" => Self::ShieldCheck,
            "acceptEdits" | "accept-edits" => Self::Pencil,
            "plan" => Self::Document,
            "read-only" => Self::Eye,
            "dontAsk" => Self::Blocked,
            _ => Self::Sliders,
        }
    }

    pub(super) fn atom(self) -> Atom<'static> {
        let size = if matches!(self, Self::AgentSmall) {
            12.
        } else {
            16.
        };
        Atom::custom(Id::new(self), vec2(size, size))
    }

    pub(super) fn label(self, label: RichText) -> Button<'static> {
        Button::new((self.atom(), label)).truncate()
    }

    pub(super) fn paint_in(self, ui: &Ui, button: &egui::AtomLayoutResponse, color: Color32) {
        if let Some((_, rect)) = button.custom_rects().find(|(id, _)| *id == Id::new(self)) {
            self.paint(ui.painter(), rect.center(), color);
        }
    }

    pub(super) fn button(self, ui: &mut Ui, name: &str, color: Color32) -> egui::Response {
        let button = self.button_layout(ui, name);
        self.paint_in(ui, &button, color);
        button.response
    }

    pub(super) fn button_layout(self, ui: &mut Ui, name: &str) -> egui::AtomLayoutResponse {
        let mut button = Button::new(self.atom())
            .min_size(vec2(30., 29.))
            .frame_when_inactive(false)
            .atom_ui(ui);
        button.response.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, button.response.enabled(), name)
        });
        button.response = button.response.on_hover_text(name);
        button
    }

    pub(super) fn refresh_button(
        ui: &mut Ui,
        name: &str,
        color: Color32,
        spinning: bool,
    ) -> egui::Response {
        let button = Button::new(Self::Refresh.atom())
            .min_size(vec2(30., 29.))
            .frame_when_inactive(false)
            .atom_ui(ui);
        if let Some((_, rect)) = button
            .custom_rects()
            .find(|(id, _)| *id == Id::new(Self::Refresh))
        {
            if spinning {
                let angle = (ui.input(|input| input.time) * std::f64::consts::TAU * 1.15) as f32;
                Self::paint_refresh_rotated(
                    ui.painter(),
                    rect.center(),
                    angle,
                    Palette::of(ui).accent,
                );
                ui.ctx().request_repaint();
            } else {
                Self::Refresh.paint(ui.painter(), rect.center(), color);
            }
        }
        let response = button.response;
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, response.enabled(), name));
        response.on_hover_text(name)
    }

    pub(super) fn paint_chevron_in(
        ui: &Ui,
        button: &egui::AtomLayoutResponse,
        openness: f32,
        color: Color32,
    ) {
        if let Some((_, rect)) = button
            .custom_rects()
            .find(|(id, _)| *id == Id::new(Self::Right))
        {
            Self::paint_chevron(ui.painter(), rect.center(), openness, color);
        }
    }

    pub(super) fn paint_chevron(painter: &Painter, c: Pos2, openness: f32, color: Color32) {
        let angle = openness.clamp(0., 1.) * std::f32::consts::FRAC_PI_2;
        let (sin, cos) = angle.sin_cos();
        let rotate = |(x, y): (f32, f32)| c + vec2(x * cos - y * sin, x * sin + y * cos);
        let stroke = Stroke::new(1.45, color);
        painter.add(egui::Shape::line(
            [(-1.5, -3.5), (2., 0.), (-1.5, 3.5)]
                .into_iter()
                .map(rotate)
                .collect(),
            stroke,
        ));
    }

    fn paint_refresh_rotated(painter: &Painter, c: Pos2, angle: f32, color: Color32) {
        let (sin, cos) = angle.sin_cos();
        let rotate = |(x, y): (f32, f32)| c + vec2(x * cos - y * sin, x * sin + y * cos);
        let stroke = Stroke::new(1.45, color);
        let arc: &[(f32, f32)] = &[
            (-4.8, -1.6),
            (-3.4, -4.),
            (-0.5, -5.1),
            (2.6, -4.4),
            (4.7, -2.),
            (5., 0.8),
            (3.6, 3.4),
            (0.7, 4.7),
            (-2.3, 4.1),
            (-4., 2.7),
        ];
        painter.add(egui::Shape::line(
            arc.iter().copied().map(rotate).collect(),
            stroke,
        ));
        painter.add(egui::Shape::line(
            [(-5.1, -4.6), (-5.1, -1.4), (-1.9, -1.4)]
                .into_iter()
                .map(rotate)
                .collect(),
            stroke,
        ));
    }

    pub(super) fn paint(self, painter: &Painter, c: Pos2, color: Color32) {
        let scale = if matches!(self, Self::AgentSmall) {
            0.8
        } else {
            1.
        };
        self.paint_scaled(painter, c, scale, color);
    }

    pub(super) fn paint_scaled(self, painter: &Painter, c: Pos2, scale: f32, color: Color32) {
        let stroke = Stroke::new(1.45 * scale, color);
        let point = |x, y| c + vec2(x, y) * scale;
        let line = |a: (f32, f32), b: (f32, f32)| {
            painter.line_segment([point(a.0, a.1), point(b.0, b.1)], stroke);
        };
        let path = |points: &[(f32, f32)]| {
            painter.add(egui::Shape::line(
                points.iter().map(|&(x, y)| point(x, y)).collect(),
                stroke,
            ));
        };
        let rect = |x1, y1, x2, y2, radius: f32| {
            painter.rect_stroke(
                Rect::from_min_max(point(x1, y1), point(x2, y2)),
                radius * scale,
                stroke,
                StrokeKind::Middle,
            );
        };
        match self {
            Self::Plus => {
                // Align both strokes to the same pixel grid so each arm is the same length.
                let scale = painter.pixels_per_point();
                let stroke_pixels = (stroke.width * scale).round().max(1.);
                let arm_pixels = (5. * scale).round().max(1.);
                let half_stroke = vec2(stroke_pixels, stroke_pixels) * 0.5;
                let center = ((c.to_vec2() * scale - half_stroke).round() + half_stroke) / scale;
                let width = stroke_pixels / scale;
                let length = (stroke_pixels + 2. * arm_pixels) / scale;
                let mut plus = egui::Mesh::default();
                plus.add_colored_rect(
                    Rect::from_center_size(center.to_pos2(), vec2(length, width)),
                    color,
                );
                plus.add_colored_rect(
                    Rect::from_center_size(center.to_pos2(), vec2(width, length)),
                    color,
                );
                painter.add(plus);
            }
            Self::More => {
                for x in [-4.5, 0., 4.5] {
                    painter.circle_filled(point(x, 0.), 1.1, color);
                }
            }
            Self::Search => {
                painter.circle_stroke(point(-1., -1.), 4.25, stroke);
                line((2.2, 2.2), (5.9, 5.9));
            }
            Self::Pin => {
                let unit = 13. / 24.;
                let pin_point = |x: f32, y: f32| point((x - 12.) * unit, (y - 12.) * unit);
                let stroke = Stroke::new(1.9 * unit, color);
                painter.add(egui::Shape::closed_line(
                    [(8., 3.), (16., 3.), (16., 10.), (20., 14.), (4., 14.), (8., 10.)]
                        .into_iter()
                        .map(|(x, y)| pin_point(x, y))
                        .collect(),
                    stroke,
                ));
                painter.line_segment([pin_point(12., 14.), pin_point(12., 21.)], stroke);
            }
            Self::Folder => path(&[
                (-6., 5.),
                (-6., -4.),
                (-2., -4.),
                (0., -2.),
                (6., -2.),
                (6., 5.),
                (-6., 5.),
            ]),
            Self::Devices => {
                rect(-7., -5., 2., 2., 1.3);
                line((-5., 5.), (0., 5.));
                line((-2.5, 2.), (-2.5, 5.));
                rect(4.2, -1., 8., 6., 1.);
            }
            Self::Desktop => {
                rect(-6.5, -5., 6.5, 2.5, 1.5);
                line((0., 2.5), (0., 5.2));
                line((-3.5, 5.2), (3.5, 5.2));
            }
            Self::Phone => {
                rect(-4., -6.5, 4., 6.5, 1.8);
                line((-1.4, -4.5), (1.4, -4.5));
                line((-1.5, 4.6), (1.5, 4.6));
            }
            Self::Globe => {
                painter.circle_stroke(c, 5.8 * scale, stroke);
                line((-5.6, 0.), (5.6, 0.));
                let arc_stroke = Stroke::new(1.2 * scale, color);
                for sign in [-1.0_f32, 1.0_f32] {
                    let pts: Vec<Pos2> = (-4..=4)
                        .map(|i| {
                            let t = i as f32 / 4.0;
                            let y = t * 5.6;
                            let x = sign * 2.5 * (1.0 - t * t).max(0.0).sqrt();
                            point(x, y)
                        })
                        .collect();
                    painter.add(egui::Shape::line(pts, arc_stroke));
                }
            }
            Self::Agent | Self::AgentSmall => {
                let ring = Stroke::new(1.25 * scale, color);
                for (horizontal, vertical) in [(-6., -4.), (6., -4.), (0., 5.)] {
                    painter.circle_stroke(point(horizontal, vertical), 2. * scale, ring);
                }
                for (horizontal, vertical) in [
                    (-2.1, -4.),
                    (0., -4.),
                    (2.1, -4.),
                    (-4., -0.3),
                    (4., -0.3),
                    (-2.5, 1.4),
                    (2.5, 1.4),
                ] {
                    painter.circle_filled(point(horizontal, vertical), 0.7 * scale, color);
                }
            }
            Self::Usage => {
                line((-4.75, 5.), (-4.75, 0.75));
                line((0., 5.), (0., -4.75));
                line((4.75, 5.), (4.75, -1.75));
            }
            Self::Gear => {
                // Rotate one rounded tooth to match the iOS gearshape silhouette.
                let tooth = [
                    (-1.95, -4.71),
                    (-1.56, -4.97),
                    (-1.35, -5.36),
                    (-1.10, -6.34),
                    (-0.92, -6.65),
                    (-0.57, -6.75),
                    (0.57, -6.75),
                    (0.92, -6.65),
                    (1.10, -6.34),
                    (1.35, -5.36),
                    (1.56, -4.97),
                ];
                let mut outline = Vec::with_capacity(tooth.len() * 8);
                for i in 0..8 {
                    let (sin, cos) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    outline.extend(
                        tooth
                            .iter()
                            .map(|&(x, y)| point(x * cos - y * sin, x * sin + y * cos)),
                    );
                }
                let stroke = Stroke::new(1.1 * scale, color);
                painter.add(egui::Shape::closed_line(outline, stroke));
                painter.circle_stroke(c, 2.1 * scale, stroke);
            }
            Self::Routing => {
                path(&[
                    (5., -4.25),
                    (0., -4.25),
                    (-2.5, -2.25),
                    (-2.5, 2.25),
                    (0., 4.25),
                    (5., 4.25),
                ]);
                line((-5., 0.), (-2.5, 0.));
                for (x, y) in [(-5., 0.), (5., -4.25), (5., 4.25)] {
                    painter.circle_filled(point(x, y), 1.8, color);
                }
            }
            Self::Refresh => {
                path(&[
                    (-4.8, -1.6),
                    (-3.4, -4.),
                    (-0.5, -5.1),
                    (2.6, -4.4),
                    (4.7, -2.),
                    (5., 0.8),
                    (3.6, 3.4),
                    (0.7, 4.7),
                    (-2.3, 4.1),
                    (-4., 2.7),
                ]);
                path(&[(-5.1, -4.6), (-5.1, -1.4), (-1.9, -1.4)]);
            }
            Self::Image => {
                rect(-6., -5., 6., 5., 1.5);
                painter.circle_filled(point(-2.6, -1.7), 1.1, color);
                path(&[(-5.1, 3.7), (-1., 0.8), (1.1, 2.2), (3.4, -0.1), (5.4, 1.9)]);
            }
            Self::Send => {
                path(&[(-4.5, -0.4), (0., -4.8), (4.5, -0.4)]);
                line((0., -4.8), (0., 5.));
            }
            Self::Stop => {
                painter.rect_filled(Rect::from_center_size(c, vec2(8., 8.)), 1.4, color);
            }
            Self::Copy => {
                rect(-2.5, -2.8, 5.8, 5.8, 1.2);
                path(&[(-0.5, -5.5), (-5.1, -5.5), (-5.1, 3.)]);
            }
            Self::Close => {
                line((-4., -4.), (4., 4.));
                line((4., -4.), (-4., 4.));
            }
            Self::Right => path(&[(-1.5, -3.5), (2., 0.), (-1.5, 3.5)]),
            Self::Up => path(&[(-3.5, 1.5), (0., -2.), (3.5, 1.5)]),
            Self::Down => path(&[(-3.5, -1.5), (0., 2.), (3.5, -1.5)]),
            Self::Check => path(&[(-4., 0.), (-1.1, 2.8), (4.7, -3.4)]),
            Self::Lightning | Self::LightningFilled => {
                let points = vec![
                    point(1.5, -6.5),
                    point(-4.1, 1.),
                    point(-0.5, 1.),
                    point(-1.5, 6.5),
                    point(4.6, -1.5),
                    point(1., -1.5),
                ];
                if matches!(self, Self::LightningFilled) {
                    let mut mesh = egui::Mesh::default();
                    for &vertex in &points {
                        mesh.colored_vertex(vertex, color);
                    }
                    mesh.indices.extend([2, 3, 4, 2, 4, 5, 2, 5, 0, 2, 0, 1]);
                    painter.add(mesh);
                }
                painter.add(egui::Shape::closed_line(points, stroke));
            }
            Self::Lock | Self::Unlock => {
                // Mobile lock glyphs use a taller, narrower body than the original desktop path.
                rect(-4.5, -0.8, 4.5, 6.2, 1.4);
                if matches!(self, Self::Lock) {
                    path(&[
                        (-3.1, -3.15),
                        (-2.7, -4.4),
                        (-1.5, -5.35),
                        (0., -5.7),
                        (1.5, -5.35),
                        (2.7, -4.4),
                        (3.1, -3.15),
                        (3.1, -0.5),
                    ]);
                    line((-3.1, -3.15), (-3.1, -0.5));
                } else {
                    // Match mobile's open-lock glyph: keep the shackle anchored inside the body
                    // and move its free end past the right edge.
                    path(&[
                        (1.1, -3.15),
                        (1.5, -4.4),
                        (2.5, -5.35),
                        (4., -5.7),
                        (5.5, -5.35),
                        (6.7, -4.4),
                        (7.1, -3.15),
                    ]);
                    line((1.1, -3.15), (1.1, -0.5));
                }
            }
            Self::ShieldCheck => {
                path(&[
                    (0., -6.2),
                    (5.2, -4.8),
                    (5.2, 0.),
                    (3.4, 4.),
                    (0., 6.2),
                    (-3.4, 4.),
                    (-5.2, 0.),
                    (-5.2, -4.8),
                    (0., -6.2),
                ]);
                path(&[(-2.4, 0.), (-0.5, 1.9), (2.6, -1.5)]);
            }
            Self::Sliders => {
                line((-6., -3.5), (6., -3.5));
                line((-2.5, -5.5), (-2.5, -1.5));
                line((-6., 3.5), (6., 3.5));
                line((2.5, 1.5), (2.5, 5.5));
            }
            Self::Pencil => path(&[
                (-5.5, 5.5),
                (-4.9, 1.9),
                (2.9, -5.9),
                (5.9, -2.9),
                (-1.9, 4.9),
                (-5.5, 5.5),
            ]),
            Self::Document => {
                rect(-4.5, -6., 4.5, 6., 1.4);
                line((-1.7, -2.), (1.7, -2.));
                line((-1.7, 2.), (1.7, 2.));
            }
            Self::Code => {
                path(&[(-4., -3.), (-7., 0.), (-4., 3.)]);
                line((1.4, -4.5), (-1.4, 4.5));
                path(&[(4., -3.), (7., 0.), (4., 3.)]);
            }
            Self::Terminal => {
                rect(-6., -5., 6., 5., 1.5);
                path(&[(-3.7, -1.7), (-1.6, 0.), (-3.7, 1.7)]);
                line((0.1, 1.7), (3.5, 1.7));
            }
            Self::Blocked => {
                painter.circle_stroke(c, 5.4, stroke);
                line((-3.8, 3.8), (3.8, -3.8));
            }
            Self::Eye => {
                let top = (-6..=6).map(|i| {
                    let t = i as f32 / 6.;
                    point(t * 6.4, -3.7 * (1. - t * t))
                });
                let bottom = (-6..=6).rev().map(|i| {
                    let t = i as f32 / 6.;
                    point(t * 6.4, 3.7 * (1. - t * t))
                });
                let outline: Vec<Pos2> = top.chain(bottom).collect();
                painter.add(egui::Shape::closed_line(outline, stroke));
                painter.circle_stroke(c, 1.85 * scale, stroke);
            }
            Self::GitBranch => {
                painter.circle_stroke(point(-3.5, -4.), 1.8, stroke);
                painter.circle_stroke(point(-3.5, 4.), 1.8, stroke);
                painter.circle_stroke(point(3.5, -2.5), 1.8, stroke);
                line((-3.5, -2.2), (-3.5, 2.2));
                path(&[(3.5, -0.7), (3.5, 1.2), (1.8, 2.5), (-1.8, 2.5)]);
            }
            Self::Clock => {
                painter.circle_stroke(c, 5.6, stroke);
                path(&[(0., -3.1), (0., 0.2), (2.4, 1.8)]);
            }
            Self::Play => {
                painter.add(egui::Shape::closed_line(
                    vec![point(-3.2, -4.6), point(4.8, 0.), point(-3.2, 4.6)],
                    stroke,
                ));
            }
            Self::Bell => {
                path(&[
                    (-4.2, 2.2),
                    (-4.2, -1.2),
                    (-3.5, -3.5),
                    (-1.8, -4.8),
                    (0., -5.1),
                    (1.8, -4.8),
                    (3.5, -3.5),
                    (4.2, -1.2),
                    (4.2, 2.2),
                    (5.4, 3.6),
                    (-5.4, 3.6),
                    (-4.2, 2.2),
                ]);
                path(&[(-1.5, 5.2), (0., 5.8), (1.5, 5.2)]);
            }
            Self::Team => {
                let head = Stroke::new(1.3 * scale, color);
                // Three-person team: two heads in back, one leading in front.
                for (x, y, r) in [(-4.4, -3.6, 2.2), (4.4, -3.6, 2.2), (0., -1.6, 2.4)] {
                    painter.circle_stroke(point(x, y), r * scale, head);
                }
                path(&[(-4.4, 1.9), (0., 3.9), (4.4, 1.9)]);
            }
            Self::Left => path(&[(1.8, -3.8), (-2., 0.), (1.8, 3.8)]),
            Self::Chat => {
                path(&[
                    (-5.6, -3.8),
                    (-4.2, -5.2),
                    (4.2, -5.2),
                    (5.6, -3.8),
                    (5.6, 2.2),
                    (4.2, 3.6),
                    (-1.2, 3.6),
                    (-4.4, 6.),
                    (-3.8, 3.6),
                    (-4.2, 3.6),
                    (-5.6, 2.2),
                    (-5.6, -3.8),
                ]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_menu_width_stays_fixed_with_localized_labels() {
        use super::super::Language;

        let ctx = egui::Context::default();
        setup(&ctx);
        for language in Language::ALL {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let frame_width = egui::Frame::popup(ui.style()).total_margin().sum().x;
                    for labels in [
                        &["复制"][..],
                        &["重命名", "置顶会话", "归档", "删除会话"],
                        &["复制旧版本行", "复制新版本行"],
                    ] {
                        let trigger = ui.button(labels[0]);
                        let width = egui::Popup::menu(&trigger)
                            .open(true)
                            .show(|ui| {
                                context_menu_layout(ui);
                                for label in labels {
                                    let _ = ui.button(language.text(label));
                                }
                            })
                            .unwrap()
                            .response
                            .rect
                            .width();
                        assert_eq!(width, 156. + frame_width, "{} {labels:?}", language.code());
                    }
                });
            });
        }
    }

    #[test]
    fn appearance_codes_round_trip_and_default_to_system() {
        assert_eq!(Appearance::default(), Appearance::System);
        for choice in Appearance::ALL {
            assert_eq!(Appearance::from_code(choice.code()), Some(choice));
        }
        assert_eq!(Appearance::from_code("unknown"), None);
    }

    #[test]
    fn system_changes_update_the_theme_while_explicit_choices_stay_fixed() {
        let ctx = egui::Context::default();
        setup(&ctx);
        for (appearance, system, expected) in [
            (Appearance::System, egui::Theme::Light, egui::Theme::Light),
            (Appearance::System, egui::Theme::Dark, egui::Theme::Dark),
            (Appearance::Light, egui::Theme::Dark, egui::Theme::Light),
            (Appearance::Dark, egui::Theme::Light, egui::Theme::Dark),
            (Appearance::System, egui::Theme::Light, egui::Theme::Light),
        ] {
            appearance.apply(&ctx);
            let _ = ctx.run(
                egui::RawInput {
                    system_theme: Some(system),
                    ..Default::default()
                },
                |ctx| {
                    assert_eq!(ctx.theme(), expected);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let palette = Palette::of(ui);
                        assert_eq!(ui.visuals().dark_mode, expected == egui::Theme::Dark);
                        assert_eq!(ui.visuals().text_color(), palette.ink);
                        assert_eq!(ui.visuals().panel_fill, palette.canvas);
                        assert_eq!(ui.visuals().hyperlink_color, palette.accent);
                        assert_eq!(ui.spacing().scroll.active_handle_opacity, 0.20);
                        assert_eq!(ui.spacing().scroll.interact_handle_opacity, 0.35);
                        if expected == egui::Theme::Dark {
                            assert_eq!(ui.visuals().panel_fill, Color32::BLACK);
                            assert_eq!(palette.conversation, Color32::BLACK);
                            for color in [
                                palette.sidebar,
                                palette.paper,
                                palette.soft,
                                palette.tint,
                                palette.notice,
                                palette.composer_border,
                            ] {
                                assert_eq!(color, Color32::from_gray(color.r()));
                            }
                        }
                        assert_eq!(
                            surface(palette, palette.paper, Margin::ZERO).stroke.color,
                            palette.line
                        );
                    });
                },
            );
        }
    }

    #[test]
    fn side_panel_resize_edges_share_theme_colors_without_changing_content() {
        use egui::containers::panel::Side;
        use egui::{Event, Modifiers, PointerButton, Pos2, pos2};

        for theme in [egui::ThemePreference::Light, egui::ThemePreference::Dark] {
            for side in [Side::Left, Side::Right] {
                let ctx = egui::Context::default();
                setup(&ctx);
                ctx.set_theme(theme);
                let palette = Palette::from_context(&ctx);
                let original = ctx.style();
                let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.));
                let id = Id::new("themed side panel");
                let render = |events| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            show_side_panel(
                                ctx,
                                egui::SidePanel::new(side, id)
                                    .default_width(280.)
                                    .width_range(240. ..=400.)
                                    .show_separator_line(false)
                                    .frame(egui::Frame::new().fill(palette.paper)),
                                |ui| {
                                    ui.take_available_width();
                                    assert_eq!(ui.visuals().widgets, original.visuals.widgets);
                                    ui.label("Panel content");
                                },
                            );
                            assert_eq!(ctx.style().visuals.widgets, original.visuals.widgets);
                            egui::CentralPanel::default().show(ctx, |ui| {
                                assert_eq!(ui.visuals().widgets, original.visuals.widgets);
                            });
                        },
                    )
                };
                let edge = || {
                    let rect = egui::containers::panel::PanelState::load(&ctx, id)
                        .unwrap()
                        .rect;
                    match side {
                        Side::Left => rect.right_center(),
                        Side::Right => rect.left_center(),
                    }
                };
                let assert_edge = |output: &egui::FullOutput, expected: Stroke| {
                    let x = edge().x
                        + match side {
                            Side::Left => -0.5 * expected.width,
                            Side::Right => 0.5 * expected.width,
                        };
                    assert!(
                        output.shapes.iter().any(|clipped| {
                            matches!(
                                &clipped.shape,
                                egui::Shape::LineSegment { points, stroke }
                                    if (points[0].x - x).abs() < 0.01
                                        && points[0].y == screen.top()
                                        && points[1].y == screen.bottom()
                                        && *stroke == expected
                            )
                        }),
                        "{theme:?} {side:?}: missing resize edge {expected:?}"
                    );
                };
                render(vec![]);
                let start = edge();
                let hovered = render(vec![Event::PointerMoved(start)]);
                assert_edge(
                    &hovered,
                    Stroke::new(
                        original.visuals.widgets.hovered.fg_stroke.width,
                        palette.line,
                    ),
                );
                render(vec![Event::PointerButton {
                    pos: start,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }]);
                let end = pos2(start.x + 20., start.y);
                let dragged = render(vec![Event::PointerMoved(end)]);
                assert_edge(
                    &dragged,
                    Stroke::new(
                        original.visuals.widgets.active.fg_stroke.width,
                        palette.tint_line,
                    ),
                );
                render(vec![Event::PointerButton {
                    pos: end,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }]);
            }
        }
    }

    #[test]
    fn placeholders_are_readable_but_visually_secondary_in_both_themes() {
        fn luminance(color: Color32) -> f32 {
            let linear = |channel| {
                let value = f32::from(channel) / 255.;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            linear(color.r()) * 0.2126 + linear(color.g()) * 0.7152 + linear(color.b()) * 0.0722
        }
        for palette in [Palette::LIGHT, Palette::DARK] {
            let hint = luminance(palette.placeholder);
            for background in [palette.paper, palette.canvas, palette.soft] {
                let bg = luminance(background);
                let contrast = (hint.max(bg) + 0.05) / (hint.min(bg) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "placeholder contrast {contrast} on {background:?}"
                );
                for foreground in [palette.ink, palette.composer_text] {
                    let entered = luminance(foreground);
                    assert!(
                        (hint - bg).abs() < (entered - bg).abs(),
                        "placeholder must be subtler than entered text"
                    );
                }
            }
        }
    }

    #[test]
    fn all_desktop_hints_use_the_shared_placeholder_style() {
        for (name, source) in [
            ("git", include_str!("git.rs")),
            ("action dialogs", include_str!("ui/action_dialog.rs")),
            ("composer", include_str!("ui/composer.rs")),
            ("conversation", include_str!("ui/conversation.rs")),
            ("devices", include_str!("ui/devices.rs")),
            ("settings", include_str!("ui/settings.rs")),
            ("sidebar", include_str!("ui/sidebar.rs")),
        ] {
            for line in source.lines().filter(|line| line.contains(".hint_text(")) {
                assert!(
                    line.contains(".hint_text(input::hint_text("),
                    "{name} has an unstyled placeholder: {line}"
                );
            }
        }
    }

    #[test]
    fn dark_text_and_actions_have_readable_contrast() {
        fn luminance(color: Color32) -> f32 {
            let linear = |channel| {
                let value = f32::from(channel) / 255.;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            linear(color.r()) * 0.2126 + linear(color.g()) * 0.7152 + linear(color.b()) * 0.0722
        }
        let palette = Palette::DARK;
        for (foreground, background) in [
            (palette.ink, palette.paper),
            (palette.muted, palette.soft),
            (palette.accent, palette.paper),
            (palette.on_accent, palette.accent),
            (palette.danger, palette.danger_surface),
            (palette.added, palette.canvas),
        ] {
            let a = luminance(foreground);
            let b = luminance(background);
            assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5);
        }
    }
}
