use super::*;

fn frame(ctx: &egui::Context, events: Vec<egui::Event>, mut build: impl FnMut(&mut Ui)) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0., 0.), vec2(744., 480.))),
        events,
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| build(ui));
    })
}

fn click_at(
    ctx: &egui::Context,
    pos: egui::Pos2,
    mut build: impl FnMut(&mut Ui),
) {
    let _ = frame(
        ctx,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        |ui| build(ui),
    );
    let _ = frame(
        ctx,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        |ui| build(ui),
    );
}

#[test]
fn active_strip_renders_cleanly_and_handles_manage_and_close_clicks() {
    let ctx = egui::Context::default();
    let profiles = vec![
        helpers::Profile::new_for("claude"),
        helpers::Profile::new_for("codex"),
    ];
    let mut bar_rect = None;
    let _ = frame(&ctx, vec![], |ui| {
        let top = ui.cursor().min;
        let width = ui.available_width();
        let res = smart_teams_active_strip(ui, &profiles, false);
        assert!(!res.configure_clicked);
        assert!(!res.toggle_clicked);
        bar_rect = Some(Rect::from_min_size(top, vec2(width, 30.)));
    });
    let rect = bar_rect.unwrap();

    // Click left side -> opens configuration
    let left_pos = egui::pos2(rect.left() + 60., rect.center().y);
    let mut configured = false;
    click_at(&ctx, left_pos, |ui| {
        let res = smart_teams_active_strip(ui, &profiles, false);
        configured |= res.configure_clicked;
    });
    assert!(configured);

    // Click right close × -> disables team
    let close_pos = egui::pos2(rect.right() - 15., rect.center().y);
    let mut closed = false;
    click_at(&ctx, close_pos, |ui| {
        let res = smart_teams_active_strip(ui, &profiles, false);
        closed |= res.toggle_clicked;
    });
    assert!(closed);
}
