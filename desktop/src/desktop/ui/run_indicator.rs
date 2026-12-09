use super::{Palette, effort_wave::motion_allowed, lerp_color};
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Ui, WidgetInfo, WidgetType, pos2, vec2};
use image::GenericImageView;
use std::time::Duration;

const CYCLE_SECONDS: f64 = 2.8;
const MARK_WIDTH: u32 = 304;
const MARK_HEIGHT: u32 = 268;
const MARK_ASPECT: f32 = MARK_HEIGHT as f32 / MARK_WIDTH as f32;
const EDGE_SWEEP: f32 = 0.88;

// Equal-distance samples of the first stroke's perimeter, in pixels of the cropped logo.
// The second stroke is the same outline rotated 180 degrees about the center of the mark.
const STROKE_EDGE: [(u16, u16); 32] = [
    (165, 120),
    (146, 101),
    (127, 81),
    (108, 62),
    (83, 54),
    (61, 67),
    (54, 93),
    (54, 120),
    (54, 147),
    (54, 174),
    (54, 201),
    (52, 227),
    (29, 239),
    (9, 223),
    (9, 196),
    (9, 169),
    (9, 142),
    (9, 115),
    (9, 88),
    (13, 61),
    (25, 38),
    (44, 20),
    (69, 11),
    (96, 9),
    (121, 17),
    (142, 32),
    (162, 51),
    (181, 70),
    (200, 89),
    (217, 110),
    (210, 134),
    (185, 138),
];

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

fn naro_mark_texture(ui: &Ui) -> egui::TextureId {
    let cache = egui::Id::new("naro reply mark");
    if let Some(texture) = ui.data(|data| data.get_temp::<egui::TextureHandle>(cache)) {
        return texture.id();
    }

    let icon = image::load_from_memory(include_bytes!("../../../assets/narolink-macos.png"))
        .expect("bundled Naro logo");
    let mark = icon.view(104, 122, MARK_WIDTH, MARK_HEIGHT);
    let peach = Color32::from_rgb(255, 156, 105);
    let charcoal = Color32::from_rgb(48, 41, 37);
    let pixels = mark
        .pixels()
        .map(|(_, _, pixel)| {
            // Recover each stroke's coverage from its color blended over the icon's white tile.
            let neutral_coverage = f32::from(255 - pixel[0]) / f32::from(255 - charcoal.r());
            let peach_coverage = (f32::from(pixel[0].saturating_sub(pixel[2]))
                - neutral_coverage * f32::from(charcoal.r() - charcoal.b()))
                / f32::from(peach.r() - peach.b());
            let coverage = neutral_coverage.max(peach_coverage).clamp(0., 1.);
            Color32::WHITE.gamma_multiply(coverage)
        })
        .collect();
    let texture = ui.ctx().load_texture(
        "Naro reply mark",
        egui::ColorImage::new([MARK_WIDTH as usize, MARK_HEIGHT as usize], pixels),
        egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
    );
    let id = texture.id();
    ui.data_mut(|data| data.insert_temp(cache, texture));
    id
}

fn paint_mark(ui: &Ui, rect: Rect, phase: Option<f32>) {
    let size = rect.size().min_elem();
    let mark = Rect::from_center_size(rect.center(), vec2(1., MARK_ASPECT) * (size * 0.74));
    let texture = naro_mark_texture(ui);
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
    let accent = Palette::of(ui).accent;
    let mark_opacity = if phase.is_some() { 0.68 } else { 0.9 };
    let painter = ui.painter();
    painter.image(texture, mark, uv, accent.gamma_multiply(mark_opacity));

    if let Some((position, opacity)) = phase.and_then(edge_highlight) {
        let center = mark.lerp_inside(position.to_vec2());
        painter.circle_filled(center, size * 0.145, accent.gamma_multiply(0.28 * opacity));
        painter.circle(
            center,
            size * 0.09,
            lerp_color(accent, Color32::WHITE, 0.82).gamma_multiply(opacity),
            Stroke::new(size * 0.045, accent.gamma_multiply(opacity)),
        );
    }
}

fn edge_highlight(phase: f32) -> Option<(Pos2, f32)> {
    if phase >= EDGE_SWEEP {
        return None;
    }
    let sweep = phase / EDGE_SWEEP * 2.;
    let progress = sweep.fract();
    let along_edge = progress * STROKE_EDGE.len() as f32;
    let index = along_edge as usize;
    let point = |(x, y)| {
        pos2(
            f32::from(x) / MARK_WIDTH as f32,
            f32::from(y) / MARK_HEIGHT as f32,
        )
    };
    let start = point(STROKE_EDGE[index]);
    let end = point(STROKE_EDGE[(index + 1) % STROKE_EDGE.len()]);
    let mut position = start.lerp(end, along_edge.fract());
    if sweep >= 1. {
        position = pos2(1. - position.x, 1. - position.y);
    }
    let opacity = (progress.min(1. - progress) / 0.1).min(1.);
    Some((position, opacity))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_follows_both_edges_of_the_bundled_logo() {
        let ctx = egui::Context::default();
        let mut mark = egui::TextureId::default();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| mark = naro_mark_texture(ui));
        });
        let (_, delta) = output
            .textures_delta
            .set
            .iter()
            .find(|(id, _)| *id == mark)
            .unwrap();
        let egui::ImageData::Color(image) = &delta.image;
        let [width, height] = image.size;
        for step in 0..128 {
            let phase = EDGE_SWEEP * step as f32 / 128.;
            let (position, _) = edge_highlight(phase).unwrap();
            let x = (position.x * width as f32) as usize;
            let y = (position.y * height as f32) as usize;
            let mut nearby = (y.saturating_sub(5)..=(y + 5).min(height - 1)).flat_map(|row| {
                let left = row * width + x.saturating_sub(5);
                let right = row * width + (x + 5).min(width - 1);
                &image.pixels[left..=right]
            });
            assert!(nearby.clone().any(|pixel| pixel.a() >= 128));
            assert!(nearby.any(|pixel| pixel.a() < 128));
        }
        assert_eq!(edge_highlight(EDGE_SWEEP * 0.5).unwrap().1, 0.);
        assert!(edge_highlight(EDGE_SWEEP).is_none());
    }

    #[test]
    fn distinct_light_dot_moves_while_the_logo_stays_in_place() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(24., 24.), vec2(16., 16.));
        let draw = |phase| {
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| paint_mark(ui, rect, phase));
            });
            let mark = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) => Some(mesh.calc_bounds()),
                _ => None,
            });
            let dot = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) if circle.stroke.width > 0. => Some(circle.center),
                _ => None,
            });
            (mark.unwrap(), dot)
        };
        let (first_mark, first_dot) = draw(Some(0.18));
        let (next_mark, next_dot) = draw(Some(0.54));
        assert_eq!(first_mark, next_mark);
        assert!(first_dot.unwrap().distance(next_dot.unwrap()) > 2.);
        assert_eq!(draw(None), (first_mark, None));
    }
}
