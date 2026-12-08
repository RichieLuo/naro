use super::DEFAULT_WINDOW_SIZE;
use eframe::{Storage, egui};
use serde::{Deserialize, Serialize};

const WINDOW_KEY: &str = "window";

// Match eframe's saved window settings so it still restores and clamps the
// window to the available monitors at startup.
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct WindowState {
    inner_position_pixels: Option<egui::Pos2>,
    outer_position_pixels: Option<egui::Pos2>,
    fullscreen: bool,
    maximized: bool,
    inner_size_points: Option<egui::Vec2>,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            inner_position_pixels: None,
            outer_position_pixels: None,
            fullscreen: false,
            maximized: false,
            inner_size_points: Some(DEFAULT_WINDOW_SIZE.into()),
        }
    }
}

fn usable_size(size: egui::Vec2) -> bool {
    // A minimized window can report the size of its legacy Windows caption.
    size.is_finite() && size.x >= 320. && size.y >= 240.
}

pub(super) fn repair_startup_bounds(mut viewport: egui::ViewportBuilder) -> egui::ViewportBuilder {
    if viewport.inner_size.is_some_and(|size| !usable_size(size)) {
        viewport.position = None;
        viewport = viewport
            .with_inner_size(DEFAULT_WINDOW_SIZE)
            .with_maximized(false)
            .with_fullscreen(false);
    }
    viewport
}

impl WindowState {
    pub(super) fn restore(storage: Option<&dyn Storage>) -> Self {
        storage
            .and_then(|storage| eframe::get_value::<Self>(storage, WINDOW_KEY))
            .filter(|state| state.inner_size_points.is_some_and(usable_size))
            .unwrap_or_default()
    }

    pub(super) fn observe(&mut self, viewport: &egui::ViewportInfo, zoom_factor: f32) {
        if viewport.minimized == Some(true) {
            return;
        }
        self.fullscreen = viewport.fullscreen.unwrap_or(self.fullscreen);
        self.maximized = viewport.maximized.unwrap_or(self.maximized);
        if self.fullscreen || self.maximized {
            return;
        }
        if let Some(inner_rect) = viewport.inner_rect
            && usable_size(inner_rect.size())
        {
            let pixels_per_point = zoom_factor * viewport.native_pixels_per_point.unwrap_or(1.);
            self.inner_size_points = Some(inner_rect.size());
            self.inner_position_pixels = Some(inner_rect.min * pixels_per_point);
            self.outer_position_pixels =
                viewport.outer_rect.map(|rect| rect.min * pixels_per_point);
        }
    }

    pub(super) fn save(&mut self, storage: &mut dyn Storage) {
        // eframe takes a fresh snapshot before App::save. Keep the last usable
        // bounds when the current snapshot is maximized, fullscreen, or minimized.
        if let Some(current) = eframe::get_value::<Self>(storage, WINDOW_KEY)
            && current.inner_size_points.is_some_and(usable_size)
        {
            self.fullscreen = current.fullscreen;
            self.maximized = current.maximized;
            if !current.fullscreen && !current.maximized {
                *self = current;
            }
        }
        eframe::set_value(storage, WINDOW_KEY, self);
    }
}
