use super::model_picker::{EFFORT_PALETTES, effort_palette_index, effort_track};
use super::*;
use crate::engine::ReasoningChoice;

#[test]
fn reference_surfaces_keep_click_targets_separate() {
    use crate::service::references::{ONLY_REFERENCE_PROMPT, ReferenceCandidate};
    let ctx = egui::Context::default();
    setup(&ctx);
    let reference = ConversationReference::local(
        "source".into(),
        "Review the previous implementation and final rollout details".repeat(4),
    );
    let candidate = ReferenceCandidate {
        reference: reference.clone(),
        project: "Referenced project".into(),
        project_id: "referenced".into(),
        provider: Provider::Codex,
        linked_providers: Vec::new(),
    };
    let mut targets = [Rect::NOTHING; 4];
    let mut draw = |events, targets: &mut [Rect; 4]| {
        let mut clicked = [false; 4];
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320., 430.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let row = reference_picker_row(ui, &candidate);
                    let chip = draft_reference_chip(ui, &reference);
                    let active = ui
                        .push_id("active", |ui| reference_message_card(ui, &reference, true))
                        .inner;
                    let unavailable = ui
                        .push_id("unavailable", |ui| {
                            reference_message_card(ui, &reference, false)
                        })
                        .inner;
                    for (index, target) in [row, chip, active, unavailable].into_iter().enumerate()
                    {
                        targets[index] = target.rect;
                        clicked[index] = target.clicked();
                        assert!(target.rect.right() <= ui.max_rect().right() + 1.);
                    }
                });
            },
        );
        clicked
    };
    draw(vec![], &mut targets);
    draw(vec![], &mut targets);
    let click = |position| {
        let mut events = vec![egui::Event::PointerMoved(position)];
        events.extend([true, false].map(|pressed| egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }));
        events
    };
    let project_line = targets[0].left_top() + vec2(90., 34.);
    assert!(draw(click(project_line), &mut targets)[0]);
    let chip_title = targets[1].center() - vec2(80., 0.);
    assert!(!draw(click(chip_title), &mut targets)[1]);
    assert!(draw(click(targets[1].center()), &mut targets)[1]);
    assert!(draw(click(targets[2].center()), &mut targets)[2]);
    assert!(!draw(click(targets[3].center()), &mut targets)[3]);
    assert_eq!(
        reference_message_text(ONLY_REFERENCE_PROMPT, std::slice::from_ref(&reference)),
        ""
    );
    assert_eq!(
        reference_message_text("Continue this work", &[reference]),
        "Continue this work"
    );
    assert_eq!(
        reference_message_text(ONLY_REFERENCE_PROMPT, &[]),
        ONLY_REFERENCE_PROMPT
    );
}

#[test]
fn reference_picker_focuses_search_and_fits_a_narrow_panel() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut picker = ReferencePicker::new(uuid::Uuid::new_v4());
    picker.result = Some(Ok(Vec::new()));
    let mut draw = |events| {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300., 350.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.allocate_ui_with_layout(
                        vec2(230., 0.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(230.);
                            reference_picker_contents(ui, &mut picker, None, None, &[]);
                            assert!(ui.min_rect().width() <= 231., "{}", ui.min_rect().width());
                        },
                    );
                });
            },
        );
    };
    draw(vec![]);
    draw(vec![egui::Event::Text("project".into())]);
    assert_eq!(picker.query, "project");
}

#[test]
fn reference_picker_places_the_current_project_first_and_keeps_project_identity() {
    use crate::service::references::ReferenceCandidate;
    let candidate = |id: &str, project_id: &str, project: &str, title: &str| ReferenceCandidate {
        reference: ConversationReference::local(id.into(), title.into()),
        project_id: project_id.into(),
        project: project.into(),
        provider: Provider::Codex,
        linked_providers: Vec::new(),
    };
    let items = [
        candidate("other", "foreign", "Shared title", "Newest elsewhere"),
        candidate("recent", "here", "Shared title", "Draft notes"),
        candidate("open", "here", "Shared title", "Open conversation"),
        candidate("old", "here", "Shared title", "Older draft"),
        candidate("selected", "here", "Shared title", "Already selected"),
        candidate("third", "third", "Independent", "Independent work"),
    ];
    let selected = [items[4].reference.clone()];
    let groups = reference_project_groups(
        &items,
        Some("open"),
        Some(("here", "Shared title")),
        &selected,
        "shared title",
    );
    assert_eq!(groups.len(), 2);
    assert!(groups[0].current);
    assert_eq!(
        groups[0]
            .sessions
            .iter()
            .map(|item| item.reference.id.as_str())
            .collect::<Vec<_>>(),
        ["recent", "old"]
    );
    assert!(!groups[1].current);
    assert_eq!(groups[1].sessions[0].reference.id, "other");
    let groups = reference_project_groups(
        &items,
        Some("open"),
        Some(("here", "Shared title")),
        &selected,
        "independent",
    );
    assert_eq!(groups.len(), 1);
    assert!(!groups[0].current);
    assert_eq!(groups[0].name, "Independent");
}

#[test]
fn reference_picker_keeps_room_for_results_with_few_matches() {
    use crate::service::references::ReferenceCandidate;
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut picker = ReferencePicker::new(uuid::Uuid::new_v4());
    picker.result = Some(Ok(vec![ReferenceCandidate {
        reference: ConversationReference::local("source".into(), "Result from this project".into()),
        project_id: "here".into(),
        project: "Workspace".into(),
        provider: Provider::Codex,
        linked_providers: Vec::new(),
    }]));
    for expected_size in [vec2(760., 460.), vec2(400., 330.)] {
        let mut rect = Rect::NOTHING;
        for _ in 0..3 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, expected_size)),
                    ..Default::default()
                },
                |ctx| {
                    rect = show_reference_picker(
                        ctx,
                        &mut picker,
                        None,
                        Some(("here", "Workspace")),
                        &[],
                    )
                    .response
                    .rect;
                },
            );
        }
        assert!(rect.width() > expected_size.x - 55., "{rect:?}");
        assert!(rect.height() > expected_size.y * 0.81, "{rect:?}");
        assert!(
            rect.height() < expected_size.y && rect.width() < expected_size.x,
            "{rect:?}"
        );
    }
}

#[test]
fn reference_picker_toggles_project_rows_and_keeps_browse_state_during_search() {
    use crate::service::references::ReferenceCandidate;
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut picker = ReferencePicker::new(uuid::Uuid::new_v4());
    picker.result = Some(Ok([
        ("here", "Current workspace", "Result here"),
        ("other", "Other workspace", "Result elsewhere"),
    ]
    .into_iter()
    .map(|(id, project, title)| ReferenceCandidate {
        reference: ConversationReference::local(format!("{id}-conversation"), title.into()),
        project_id: id.into(),
        project: project.into(),
        provider: Provider::Codex,
        linked_providers: Vec::new(),
    })
    .collect()));
    let draw = |picker: &mut ReferencePicker, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(760., 460.))),
                events,
                ..Default::default()
            },
            |ctx| {
                show_reference_picker(ctx, picker, None, Some(("here", "Current workspace")), &[]);
            },
        )
        .shapes
        .into_iter()
        .filter_map(|clipped| {
            if let egui::Shape::Text(text) = clipped.shape {
                Some((text.galley.text().to_owned(), text.pos))
            } else {
                None
            }
        })
        .collect::<HashMap<_, _>>()
    };
    let click = |position| {
        let mut events = vec![egui::Event::PointerMoved(position)];
        events.extend([true, false].map(|pressed| egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }));
        events
    };
    draw(&mut picker, vec![]);
    let initial = draw(&mut picker, vec![]);
    assert!(initial.contains_key("Result here"));
    assert!(!initial.contains_key("Result elsewhere"));
    draw(
        &mut picker,
        click(initial["Current workspace"] + vec2(3., 7.)),
    );
    let collapsed = draw(&mut picker, vec![]);
    assert!(!collapsed.contains_key("Result here"));
    draw(
        &mut picker,
        click(collapsed["Other workspace"] + vec2(3., 7.)),
    );
    assert!(draw(&mut picker, vec![]).contains_key("Result elsewhere"));

    picker.query = "Result".into();
    let searching = draw(&mut picker, vec![]);
    assert!(searching.contains_key("Result here"));
    assert!(searching.contains_key("Result elsewhere"));
    picker.query.clear();
    let restored = draw(&mut picker, vec![]);
    assert!(!restored.contains_key("Result here"));
    assert!(restored.contains_key("Result elsewhere"));
}

#[cfg(test)]
#[test]
fn settings_layout_is_compact_and_aligned() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut page = SettingsPage::default();
    page.cli_paths
        .insert(Provider::Codex, "/Users/richie/.local/bin/codex".into());
    page.cli_paths
        .insert(Provider::Claude, "/Users/richie/.local/bin/claude".into());
    page.cli_paths.insert(
        Provider::Antigravity,
        "/Users/richie/.local/bin/agy".into(),
    );
    page.cli_paths
        .insert(Provider::Grok, "/Users/richie/.local/bin/grok".into());
    page.cli_paths
        .insert(Provider::DeepSeek, "/Users/richie/.local/bin/dsh".into());
    page.cli_paths
        .insert(Provider::Muse, "/Users/richie/.local/bin/muse".into());
    page.proxy_address = "http://127.0.0.1:7897/".into();

    let mut cli_section_rect = Rect::NOTHING;
    let mut proxy_section_rect = Rect::NOTHING;
    let mut total_height = 0.;
    let mut toggle_value = false;
    let mut toggle_rect = Rect::NOTHING;

    let run = |ctx: &egui::Context,
               input: egui::RawInput,
               page: &mut SettingsPage,
               toggle_value: &mut bool,
               cli_section_rect: &mut Rect,
               proxy_section_rect: &mut Rect,
               total_height: &mut f32,
               toggle_rect: &mut Rect| {
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.allocate_ui_with_layout(vec2(640., 0.), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(640.);
                    ui.spacing_mut().item_spacing = vec2(8., 0.);
                    let start_y = ui.cursor().top();
                    let cli = ui.scope(|ui| {
                        settings_section(
                            ui,
                            "CLI 路径",
                            Some("打开设置时自动补全空白路径；多个结果只选第一个，可手动修改。"),
                            |ui| {
                                cli_path_settings(ui, page, Language::Chinese);
                            },
                        );
                    });
                    *cli_section_rect = cli.response.rect;
                    ui.add_space(16.);
                    let proxy = ui.scope(|ui| {
                        settings_section(
                            ui,
                            "CLI 网络代理",
                            Some("用于本机 AI CLI。留空时沿用启动环境。"),
                            |ui| {
                                proxy_settings(ui, page, Language::Chinese);
                            },
                        );
                    });
                    *proxy_section_rect = proxy.response.rect;
                    *total_height = proxy.response.rect.bottom() - start_y;
                    ui.add_space(16.);
                    settings_section(ui, "远程权限", None, |ui| {
                        settings_row(
                            ui,
                            "允许远程访问文件",
                            Some("允许其他设备浏览目录、搜索和预览这台电脑上的文件。"),
                            |ui| {
                                *toggle_rect =
                                    settings_toggle(ui, toggle_value, "允许远程访问文件").rect;
                            },
                        );
                    });
                });
            });
        })
    };

    let screen = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200., 800.)));
    let output = run(
        &ctx,
        egui::RawInput {
            screen_rect: screen,
            ..Default::default()
        },
        &mut page,
        &mut toggle_value,
        &mut cli_section_rect,
        &mut proxy_section_rect,
        &mut total_height,
        &mut toggle_rect,
    );

    let text_x = |needle: &str| {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == needle => Some(text.pos.x),
                _ => None,
            })
            .unwrap_or_else(|| panic!("expected rendered text {needle:?}"))
    };
    let codex_x = text_x("/Users/richie/.local/bin/codex");
    let claude_x = text_x("/Users/richie/.local/bin/claude");
    let agy_x = text_x("/Users/richie/.local/bin/agy");
    let grok_x = text_x("/Users/richie/.local/bin/grok");
    let deepseek_x = text_x("/Users/richie/.local/bin/dsh");
    let muse_x = text_x("/Users/richie/.local/bin/muse");
    let proxy_x = text_x("http://127.0.0.1:7897/");
    assert!(
        (codex_x - claude_x).abs() <= 1.
            && (codex_x - agy_x).abs() <= 1.
            && (codex_x - grok_x).abs() <= 1.
            && (codex_x - deepseek_x).abs() <= 1.
            && (codex_x - muse_x).abs() <= 1.
            && (codex_x - proxy_x).abs() <= 1.,
        "CLI and proxy input fields should align vertically: codex={codex_x:.1} claude={claude_x:.1} agy={agy_x:.1} grok={grok_x:.1} deepseek={deepseek_x:.1} muse={muse_x:.1} proxy={proxy_x:.1}"
    );

    // Compact vertical footprint for CLI paths + proxy sections combined.
    assert!(
        total_height < 520.,
        "CLI + proxy settings should stay compact, got {total_height:.1}px"
    );
    assert!(
        (cli_section_rect.width() - proxy_section_rect.width()).abs() < 1.,
        "sections should share identical width: cli={} proxy={}",
        cli_section_rect.width(),
        proxy_section_rect.width()
    );
    assert!(
        (cli_section_rect.left() - proxy_section_rect.left()).abs() < 1.,
        "sections should share identical left edge"
    );

    // Clicking the pill toggle flips its boolean state.
    let click_pos = toggle_rect.center();
    run(
        &ctx,
        egui::RawInput {
            screen_rect: screen,
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        &mut page,
        &mut toggle_value,
        &mut cli_section_rect,
        &mut proxy_section_rect,
        &mut total_height,
        &mut toggle_rect,
    );
    assert!(toggle_value, "settings_toggle should flip to true on click");
}

#[cfg(test)]
#[test]
fn settings_rows_keep_labels_horizontal_and_controls_right_aligned() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut language = Language::Chinese;
    let mut appearance = Appearance::System;
    let mut card_rect = Rect::NOTHING;
    let mut lang_row_rect = Rect::NOTHING;
    let mut appearance_row_rect = Rect::NOTHING;
    let mut segmented_rect = Rect::NOTHING;

    let screen = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200., 800.)));
    let run = |ctx: &egui::Context,
               input: egui::RawInput,
               language: &mut Language,
               appearance: &mut Appearance,
               card_rect: &mut Rect,
               lang_row_rect: &mut Rect,
               appearance_row_rect: &mut Rect,
               segmented_rect: &mut Rect| {
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.allocate_ui_with_layout(vec2(660., 0.), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(660.);
                    ui.spacing_mut().item_spacing = vec2(8., 0.);
                    let card = ui.scope(|ui| {
                        settings_card(ui, |ui| {
                            let lang_row = ui.scope(|ui| {
                                settings_row(ui, "界面语言", None, |ui| {
                                    egui::ComboBox::from_id_salt("test-lang")
                                        .width(164.)
                                        .selected_text(language.name())
                                        .show_ui(ui, |ui| {
                                            for choice in Language::ALL {
                                                ui.selectable_value(
                                                    language,
                                                    choice,
                                                    choice.name(),
                                                );
                                            }
                                        });
                                });
                            });
                            *lang_row_rect = lang_row.response.rect;
                            settings_divider(ui);
                            let app_row = ui.scope(|ui| {
                                settings_row(
                                    ui,
                                    "外观",
                                    Some("跟随当前设备的系统外观，切换后立即生效。"),
                                    |ui| {
                                        let options = Appearance::ALL
                                            .map(|choice| (choice, choice.label()));
                                        let seg = ui.scope(|ui| {
                                            settings_segmented(
                                                ui,
                                                "test-appearance",
                                                appearance,
                                                &options,
                                            );
                                        });
                                        *segmented_rect = seg.response.rect;
                                    },
                                );
                            });
                            *appearance_row_rect = app_row.response.rect;
                        });
                    });
                    *card_rect = card.response.rect;
                });
            });
        })
    };

    run(
        &ctx,
        egui::RawInput {
            screen_rect: screen,
            ..Default::default()
        },
        &mut language,
        &mut appearance,
        &mut card_rect,
        &mut lang_row_rect,
        &mut appearance_row_rect,
        &mut segmented_rect,
    );

    assert!(
        lang_row_rect.height() < 64.,
        "single-line settings row should not collapse vertically, got {:.1}px",
        lang_row_rect.height()
    );
    assert!(
        appearance_row_rect.height() < 90.,
        "described settings row should stay compact horizontally, got {:.1}px",
        appearance_row_rect.height()
    );
    assert!(
        segmented_rect.left() > card_rect.center().x,
        "segmented control should align to the right side of the card: seg={:?} card={:?}",
        segmented_rect,
        card_rect
    );
    assert!(
        (card_rect.right() - segmented_rect.right()) < 24.,
        "segmented control should sit near the right padding edge: seg={:?} card={:?}",
        segmented_rect,
        card_rect
    );

    // Clicking the rightmost segment selects Dark appearance.
    let dark_pos = egui::pos2(segmented_rect.right() - 20., segmented_rect.center().y);
    run(
        &ctx,
        egui::RawInput {
            screen_rect: screen,
            events: vec![
                egui::Event::PointerMoved(dark_pos),
                egui::Event::PointerButton {
                    pos: dark_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: dark_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        &mut language,
        &mut appearance,
        &mut card_rect,
        &mut lang_row_rect,
        &mut appearance_row_rect,
        &mut segmented_rect,
    );
    assert_eq!(
        appearance,
        Appearance::Dark,
        "clicking the right segment should select Dark appearance"
    );
}

#[cfg(test)]
#[test]
fn settings_panel_centers_content_with_wider_sidebar() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1440., 900.));
    let mut sidebar_rect = Rect::NOTHING;
    let mut panel_rect = Rect::NOTHING;
    let mut card_rect = Rect::NOTHING;

    for _ in 0..2 {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let palette = Palette::from_context(ctx);
                egui::SidePanel::left("settings-tabs")
                    .exact_width(settings_sidebar_width(ctx))
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(
                        egui::Frame::new()
                            .fill(palette.sidebar)
                            .inner_margin(Margin::symmetric(12, 14)),
                    )
                    .show(ctx, |ui| {
                        sidebar_rect = ui.max_rect().expand2(vec2(12., 14.));
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(palette.canvas))
                    .show(ctx, |ui| {
                        panel_rect = ui.max_rect();
                        egui::ScrollArea::vertical()
                            .id_salt(("settings page", SettingsTab::General))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Frame::new()
                                    .inner_margin(Margin::symmetric(36, 26))
                                    .show(ui, |ui| {
                                        centered(ui, COLUMN, |ui| {
                                            ui.spacing_mut().item_spacing = vec2(8., 0.);
                                            settings_page_header(ui, "通用");
                                            card_rect = ui
                                                .scope(|ui| {
                                                    settings_card(ui, |ui| {
                                                        settings_row(ui, "界面语言", None, |ui| {
                                                            ui.label("简体中文");
                                                        });
                                                    });
                                                })
                                                .response
                                                .rect;
                                        });
                                    });
                            });
                    });
            },
        );
    }

    assert!(
        (sidebar_rect.width() - SIDEBAR_DEFAULT_WIDTH).abs() <= 1.,
        "settings sidebar should match SIDEBAR_DEFAULT_WIDTH ({SIDEBAR_DEFAULT_WIDTH}px), got {:.1}px",
        sidebar_rect.width()
    );
    assert!(
        (card_rect.width() - COLUMN).abs() <= 1.,
        "settings card should match COLUMN ({COLUMN}px) on wide screens, got {:.1}px",
        card_rect.width()
    );
    assert!(
        (card_rect.center().x - panel_rect.center().x).abs() <= 1.,
        "settings card should be horizontally centered in the right panel: card={:?} panel={:?}",
        card_rect,
        panel_rect
    );

    // When the session sidebar has been resized, settings sidebar follows its width.
    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            egui::SidePanel::left("sidebar")
                .exact_width(312.)
                .show(ctx, |_| {});
        },
    );
    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            assert!(
                (settings_sidebar_width(ctx) - 312.).abs() <= 1.,
                "settings sidebar should follow resized session sidebar width, got {:.1}px",
                settings_sidebar_width(ctx)
            );
        },
    );
}

#[cfg(test)]
#[test]
fn settings_modal_layout_scales_and_keeps_backdrop_margins() {
    let wide = Rect::from_min_size(egui::Pos2::ZERO, vec2(1440., 900.));
    let (w, h, nav) = settings_modal_layout(wide);
    assert!((w - 940.).abs() <= 1., "wide modal width got {w}");
    assert!((h - 700.).abs() <= 1., "wide modal height got {h}");
    assert!((nav - 204.).abs() <= 1., "wide nav width got {nav}");
    assert!(w < wide.width() - 40. && h < wide.height() - 40.);

    let medium = Rect::from_min_size(egui::Pos2::ZERO, vec2(1024., 700.));
    let (mw, mh, mnav) = settings_modal_layout(medium);
    assert!(mw >= 680. && mw <= 940., "medium modal width got {mw}");
    assert!(mh >= 480. && mh <= 700., "medium modal height got {mh}");
    assert!((mnav - 204.).abs() <= 1., "medium nav width got {mnav}");

    let compact = Rect::from_min_size(egui::Pos2::ZERO, vec2(520., 460.));
    let (cw, ch, cnav) = settings_modal_layout(compact);
    assert!(cw <= compact.width() - 24. + 0.5, "compact width {cw}");
    assert!(ch <= compact.height() - 32. + 0.5, "compact height {ch}");
    assert!((cnav - 164.).abs() <= 1., "compact nav width got {cnav}");
}

#[cfg(test)]
#[test]
fn settings_search_matches_multilingual_queries_and_respects_remote_import_visibility() {
    let proxy_hits = settings_search_matches("proxy", Language::English, true);
    assert!(
        proxy_hits
            .iter()
            .any(|entry| entry.tab == SettingsTab::Cli && entry.title == "CLI 网络代理"),
        "English keyword 'proxy' should match CLI proxy setting"
    );

    let session_hits = settings_search_matches("思考强度", Language::Chinese, true);
    assert!(
        session_hits
            .iter()
            .any(|entry| entry.tab == SettingsTab::Session && entry.title == "思考强度显示"),
        "Chinese query '思考强度' should match the corresponding session setting"
    );
    assert!(settings_search_matches("路由", Language::Chinese, true).is_empty());

    let import_local = settings_search_matches("导入", Language::Chinese, true);
    assert!(
        import_local
            .iter()
            .any(|entry| entry.title == "从本机 CLI 导入会话")
    );
    let import_remote = settings_search_matches("导入", Language::Chinese, false);
    assert!(
        !import_remote
            .iter()
            .any(|entry| entry.title == "从本机 CLI 导入会话"),
        "remote sessions should hide local CLI import search hit"
    );

    assert!(settings_search_matches("   ", Language::Chinese, true).is_empty());
}

#[cfg(test)]
#[test]
fn settings_modal_renders_compact_search_nav_and_cards_without_vertical_stretching() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1440., 900.));
    let (modal_width, modal_height, nav_width) = settings_modal_layout(screen);
    let content_width = modal_width - nav_width;
    let mut query = String::new();
    let mut appearance = Appearance::System;

    let mut search_rect = Rect::NOTHING;
    let mut tab_rects = Vec::new();
    let mut footer_rect = Rect::NOTHING;
    let mut header_rect = Rect::NOTHING;
    let mut card_rect = Rect::NOTHING;

    for _ in 0..2 {
        tab_rects.clear();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let palette = Palette::from_context(ctx);
                egui::Modal::new(egui::Id::new("settings modal layout test"))
                    .frame(popup(palette, Margin::ZERO).corner_radius(16))
                    .backdrop_color(palette.backdrop)
                    .show(ctx, |ui| {
                        ui.allocate_ui_with_layout(
                            vec2(modal_width, modal_height),
                            Layout::left_to_right(Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing = vec2(0., 0.);
                                ui.allocate_ui_with_layout(
                                    vec2(nav_width, modal_height),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        egui::Frame::new()
                                            .fill(palette.sidebar)
                                            .inner_margin(Margin {
                                                left: 12,
                                                right: 12,
                                                top: 14,
                                                bottom: 12,
                                            })
                                            .show(ui, |ui| {
                                                let inner_w = nav_width - 24.;
                                                let inner_h = modal_height - 26.;
                                                ui.set_min_size(vec2(inner_w, inner_h));
                                                ui.set_max_size(vec2(inner_w, inner_h));
                                                ui.spacing_mut().item_spacing = vec2(6., 3.);
                                                search_rect = settings_search_box(
                                                    ui,
                                                    &mut query,
                                                    Language::Chinese,
                                                    palette,
                                                )
                                                .rect;
                                                ui.add_space(10.);
                                                ui.label("设置");
                                                for label in ["通用", "会话", "通知", "登录与隐私", "CLI", "软件更新"] {
                                                    let btn = ui.add(
                                                        Button::new(label)
                                                            .min_size(vec2(inner_w, 32.)),
                                                    );
                                                    tab_rects.push(btn.rect);
                                                }
                                                ui.with_layout(
                                                    Layout::bottom_up(Align::Min),
                                                    |ui| {
                                                        footer_rect = ui.label("Naro v0.0.2").rect;
                                                    },
                                                );
                                            });
                                    },
                                );
                                ui.allocate_ui_with_layout(
                                    vec2(content_width, modal_height),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        egui::Frame::new().fill(palette.paper).show(ui, |ui| {
                                            ui.set_min_size(vec2(content_width, modal_height));
                                            ui.set_max_size(vec2(content_width, modal_height));
                                            ui.spacing_mut().item_spacing = vec2(0., 0.);
                                            header_rect = egui::Frame::new()
                                                .inner_margin(Margin {
                                                    left: 28,
                                                    right: 18,
                                                    top: 18,
                                                    bottom: 12,
                                                })
                                                .show(ui, |ui| {
                                                    let header_w = content_width - 46.;
                                                    ui.allocate_ui_with_layout(
                                                        vec2(header_w, 0.),
                                                        Layout::right_to_left(Align::Min),
                                                        |ui| {
                                                            ui.set_width(header_w);
                                                            let _ = Icon::Close.button(
                                                                ui,
                                                                "关闭",
                                                                palette.muted,
                                                            );
                                                            let title_w =
                                                                ui.available_width().max(1.);
                                                            ui.allocate_ui_with_layout(
                                                                vec2(title_w, 0.),
                                                                Layout::top_down(Align::Min),
                                                                |ui| {
                                                                    ui.label("通用");
                                                                    ui.label("管理界面语言与外观主题。");
                                                                },
                                                            );
                                                        },
                                                    );
                                                })
                                                .response
                                                .rect;
                                            let scroll_h = ui.available_height().max(1.);
                                            egui::ScrollArea::vertical()
                                                .max_height(scroll_h)
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    egui::Frame::new()
                                                        .inner_margin(Margin {
                                                            left: 28,
                                                            right: 28,
                                                            top: 4,
                                                            bottom: 24,
                                                        })
                                                        .show(ui, |ui| {
                                                            let inner_w =
                                                                ui.available_width().max(1.);
                                                            ui.allocate_ui_with_layout(
                                                                vec2(inner_w, 0.),
                                                                Layout::top_down(Align::Min),
                                                                |ui| {
                                                                    ui.set_width(inner_w);
                                                                    card_rect = ui
                                                                        .scope(|ui| {
                                                                            settings_card(ui, |ui| {
                                                                                settings_row(
                                                                                    ui,
                                                                                    "界面语言",
                                                                                    None,
                                                                                    |ui| {
                                                                                        ui.label("简体中文");
                                                                                    },
                                                                                );
                                                                                settings_divider(ui);
                                                                                settings_row(
                                                                                    ui,
                                                                                    "外观",
                                                                                    Some("跟随当前设备的系统外观，切换后立即生效。"),
                                                                                    |ui| {
                                                                                        let options = Appearance::ALL.map(|c| (c, c.label()));
                                                                                        settings_segmented(ui, "appearance-test", &mut appearance, &options);
                                                                                    },
                                                                                );
                                                                            });
                                                                        })
                                                                        .response
                                                                        .rect;
                                                                },
                                                            );
                                                        });
                                                });
                                        });
                                    },
                                );
                            },
                        );
                    });
            },
        );
    }

    assert!(
        (24.0..=40.0).contains(&search_rect.height()),
        "settings search box must remain single-line, got rect={search_rect:?}"
    );
    assert_eq!(tab_rects.len(), 6);
    assert!(
        tab_rects[0].top() > search_rect.bottom(),
        "first tab must sit below search box: search={search_rect:?} tab0={:?}",
        tab_rects[0]
    );
    for pair in tab_rects.windows(2) {
        assert!(
            pair[1].top() >= pair[0].bottom(),
            "tabs must not overlap: prev={:?} next={:?}",
            pair[0],
            pair[1]
        );
    }
    assert!(
        footer_rect.top() > tab_rects.last().unwrap().bottom() + 40.,
        "footer must sit cleanly below tabs: last_tab={:?} footer={footer_rect:?}",
        tab_rects.last().unwrap()
    );
    assert!(
        header_rect.height() <= 96.,
        "settings modal header should stay compact, got {header_rect:?}"
    );
    assert!(
        card_rect.height() <= 180.,
        "General settings card must stay compact without vertical stretching, got {card_rect:?}"
    );
    assert!(
        (card_rect.top() - header_rect.bottom()).abs() <= 16.,
        "card should sit right below header: header={header_rect:?} card={card_rect:?}"
    );
}

#[cfg(test)]
#[test]
fn loading_spinners_are_centered_in_their_panel_bodies() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut sidebar_center = egui::Pos2::ZERO;
    let mut conversation_center = egui::Pos2::ZERO;
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(760., 540.))),
            time: Some(1.5),
            ..Default::default()
        },
        |ctx| {
            egui::SidePanel::left("sidebar")
                .exact_width(258.)
                .show(ctx, |ui| {
                    ui.add_space(168.);
                    egui::TopBottomPanel::bottom("sidebar footer")
                        .exact_height(40.)
                        .show_inside(ui, |_| {});
                    sidebar_center = ui.available_rect_before_wrap().center();
                    centered_loading(ui, "正在读取会话…");
                });
            egui::TopBottomPanel::top("conversation header")
                .exact_height(48.)
                .show(ctx, |_| {});
            egui::TopBottomPanel::bottom("composer")
                .exact_height(112.)
                .show(ctx, |_| {});
            egui::CentralPanel::default().show(ctx, |ui| {
                conversation_center = ui.available_rect_before_wrap().center();
                centered_loading(ui, "正在读取原会话…");
            });
        },
    );
    let spinners: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Path(path) if path.stroke.width == 3. => Some(path),
            _ => None,
        })
        .collect();
    assert_eq!(spinners.len(), 2);
    for (spinner, center) in spinners
        .into_iter()
        .zip([sidebar_center, conversation_center])
    {
        assert!(spinner.points.len() >= 8);
        assert!(
            spinner
                .points
                .iter()
                .all(|point| (point.distance(center) - 8.).abs() < 0.1),
            "spinner arc should be centered at {center:?}"
        );
    }
}


#[cfg(test)]
mod native_restoration_tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_caption_buttons_share_the_header_and_handle_clicks() {
        let ctx = egui::Context::default();
        let header = WindowHeader {
            title_bar: Some(Rc::new(windows::TitleBar::new(ctx.clone()))),
        };
        let width = 760.;
        let frame = |maximized, events| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 548.))),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .maximized = Some(maximized);
            ctx.run(input, |ctx| {
                window_header(
                    ctx,
                    "caption button test",
                    20,
                    &header,
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        assert_eq!(
                            ui.max_rect().right(),
                            width - windows::CAPTION_BUTTONS_WIDTH - 14.
                        );
                        let action = ui.button("Device connection");
                        assert!(ui.max_rect().contains_rect(action.rect));
                    },
                );
            })
        };
        for (from_right, maximized, command) in [
            (115., false, egui::ViewportCommand::Minimized(true)),
            (69., false, egui::ViewportCommand::Maximized(true)),
            (69., true, egui::ViewportCommand::Maximized(false)),
            (23., false, egui::ViewportCommand::Close),
        ] {
            frame(maximized, Vec::new());
            let pos = egui::pos2(width - from_right, TITLE_BAR_HEIGHT / 2.);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            events.extend([true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }));
            let output = frame(maximized, events);
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&command)
            );
        }
    }

    #[test]
    fn compact_more_button_and_action_rows_fit_all_languages() {
        for language in Language::ALL {
            for theme in [egui::ThemePreference::Light, egui::ThemePreference::Dark] {
                let ctx = egui::Context::default();
                setup(&ctx);
                ctx.set_theme(theme);
                language.apply(&ctx);
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(760., 548.))),
                        ..Default::default()
                    },
                    |ctx| {
                        window_header(
                            ctx,
                            "compact native header test",
                            20,
                            &WindowHeader::default(),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                let button = Icon::More.button(
                                    ui,
                                    language.text("会话操作"),
                                    Palette::of(ui).muted,
                                );
                                assert!(button.rect.width() <= 38.);
                                assert!(button.rect.height() < TITLE_BAR_HEIGHT);
                                assert!(ui.max_rect().contains_rect(button.rect));
                            },
                        );
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.allocate_ui_with_layout(
                                vec2(204., 0.),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(204.);
                                    for label in [
                                        "上下文用量",
                                        "重命名",
                                        "创建分支",
                                        "目标",
                                        "文件回退",
                                        "扩展状态",
                                    ] {
                                        let start = ui.cursor().min;
                                        action_menu_row(ui, label);
                                        assert!(
                                            ui.min_rect().width() <= 205.,
                                            "{}: {label}",
                                            language.code()
                                        );
                                        assert!(ui.cursor().min.y >= start.y + 30.);
                                    }
                                },
                            );
                        });
                    },
                );
            }
        }
    }

    #[test]
    fn startup_and_readable_status_surfaces_fit_narrow_modal_columns() {
        for language in Language::ALL {
            let ctx = egui::Context::default();
            setup(&ctx);
            language.apply(&ctx);
            for provider in Provider::ALL {
                let mut draft = StartupDraft::default();
                let _ = ctx.run(egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(760., 548.))),
                    ..Default::default()
                }, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.allocate_ui_with_layout(vec2(300., 0.), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(300.);
                            startup_settings(ui, &mut draft, provider, Some(Path::new("/tmp")));
                            render_context_details(ui, None);
                            render_rewind_preview(ui, &serde_json::json!({"filesChanged":["/workspace/src/main.rs"],"insertions":2,"deletions":1}));
                            assert!(ui.min_rect().width() <= 301., "{} {}: {:?}", language.code(), provider.label(), ui.min_rect());
                        });
                    });
                });
            }
        }
    }

    #[test]
    fn context_details_distinguish_unknown_from_zero() {
        let ctx = egui::Context::default();
        setup(&ctx);
        Language::English.apply(&ctx);
        let report = engine::work::ContextUsage::new(Some(0), None);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_context_details(ui, Some(&report));
            });
        });
        let labels = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        });
        assert!(labels.clone().any(|label| label == "Used · 0"));
        assert!(
            labels
                .clone()
                .any(|label| label == "Limit · Not reported by engine")
        );
    }
}

#[cfg(test)]
mod effort_tests {
    use super::*;

    #[test]
    fn effort_endpoints_fill_the_entire_rail_and_keep_thumb_inside() {
        for count in [1, 2, 3, 4, 5] {
            for width in [240., 285., 340.] {
                for index in [0, count - 1] {
                    let ctx = egui::Context::default();
                    setup(&ctx);
                    let choices: Vec<ReasoningChoice> = (0..count)
                        .map(|index| ReasoningChoice {
                            id: format!("effort-{index}"),
                            label: format!("Level {index}"),
                        })
                        .collect();
                    let output = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                vec2(400., 240.),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                ui.set_width(width);
                                effort_track(ui, &choices, Some(&choices[index]));
                            });
                        },
                    );
                    let track = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(rect) if (rect.rect.height() - 22.).abs() < 0.01 => {
                                Some(rect.rect)
                            }
                            _ => None,
                        })
                        .expect("rail should be painted");
                    let thumb = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Circle(circle)
                                if circle.radius == 13. && circle.fill == Palette::LIGHT.paper =>
                            {
                                Some(circle)
                            }
                            _ => None,
                        })
                        .expect("white thumb should be painted");
                    assert!(thumb.center.x - thumb.radius >= track.left() - 2.01);
                    assert!(thumb.center.x + thumb.radius <= track.right() + 2.01);
                    let gradient = output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::Mesh(mesh) if mesh.vertices.len() > 100 => Some(mesh),
                        _ => None,
                    });
                    if index == count - 1 {
                        let mesh = gradient.expect("maximum effort should fill the rail");
                        let left = mesh
                            .vertices
                            .iter()
                            .map(|vertex| vertex.pos.x)
                            .fold(f32::INFINITY, f32::min);
                        let right = mesh
                            .vertices
                            .iter()
                            .map(|vertex| vertex.pos.x)
                            .fold(f32::NEG_INFINITY, f32::max);
                        assert!((left - track.left()).abs() < 0.01);
                        assert!(
                            (right - track.right()).abs() < 0.01,
                            "maximum effort must reach the right edge"
                        );
                    } else {
                        assert!(gradient.is_none(), "minimum effort must start at zero");
                    }
                }
            }
        }
    }

    #[test]
    fn effort_slider_paints_distinct_upper_tier_gradients() {
        for (id, expected_color) in [
            ("xhigh", Color32::from_rgb(76, 22, 135)),
            ("max", Color32::from_rgb(104, 21, 128)),
            ("ultra", Color32::from_rgb(134, 51, 0)),
            ("ultracode", Color32::from_rgb(137, 13, 60)),
        ] {
            let ctx = egui::Context::default();
            setup(&ctx);
            let choices = [id.into()];
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    effort_track(ui, &choices, choices.first());
                });
            });
            let first_color = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.vertices.len() > 100 => {
                    Some(mesh.vertices[0].color)
                }
                _ => None,
            });
            assert_eq!(first_color, Some(expected_color), "{id}");
        }
        assert_eq!(effort_palette_index("custom", 0, 3), 0);
        assert_eq!(effort_palette_index("custom", 1, 3), 3);
        assert_eq!(effort_palette_index("custom", 2, 3), 6);
    }

    #[test]
    fn effort_particles_keep_their_spacing_and_move_faster_in_a_longer_fill() {
        let choices = ["low", "medium", "high", "xhigh", "max", "ultra"].map(ReasoningChoice::from);
        let sample = |index: usize| {
            let ctx = egui::Context::default();
            setup(&ctx);
            [0., 0.05].map(|time| {
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(360., 400.))),
                        time: Some(time),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.set_width(300.);
                            effort_track(ui, &choices, Some(&choices[index]));
                        });
                    },
                );
                output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Circle(circle)
                            if circle.radius <= 1.4 && circle.fill.a() > 100 =>
                        {
                            Some(circle.center.x)
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
        };
        assert!(sample(0)[0].is_empty());
        let [short, short_after] = sample(1);
        let [full, full_after] = sample(5);
        assert!((3..=5).contains(&short.len()), "short fill: {short:?}");
        assert!(full.len() >= short.len() * 4, "full fill: {full:?}");
        for frame in [&short, &full] {
            for pair in frame.windows(2) {
                assert!((pair[1] - pair[0] - 14.).abs() < 0.1);
            }
        }
        let short_travel = short[0] - short_after[0];
        let full_travel = full[0] - full_after[0];
        assert!(short_travel > 0. && full_travel > short_travel);
    }

    #[test]
    fn effort_meter_animates_and_reply_text_stays_around_work() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let choices: Vec<ReasoningChoice> = ["low", "medium", "high", "max"]
            .into_iter()
            .map(Into::into)
            .collect();
        let render = |time| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(360., 400.))),
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.set_width(285.);
                        effort_track(ui, &choices, Some(&choices[2]));
                    });
                },
            )
        };
        let first = render(0.);
        let second = render(0.4);
        let particles = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Circle(circle) = &shape.shape {
                        (circle.radius <= 3.).then_some(circle.center)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        assert!(!particles(&first).is_empty());
        assert_ne!(
            particles(&first),
            particles(&second),
            "white particles should move with time"
        );
        assert!(
            first.shapes.iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.vertices.len() > 100)
            ),
            "capsule should have a gradient fill"
        );
        assert!(first.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Circle(circle) if circle.radius == 13. && circle.fill == Palette::LIGHT.paper)), "slider should have a round white thumb");
        assert_eq!(
            effort_palette_index("high", 2, 4),
            effort_palette_index("high", 2, 5)
        );
        assert_ne!(
            effort_palette_index("high", 2, 5),
            effort_palette_index("max", 4, 5)
        );
        let mut work = Work::default();
        work.record(Step {
            id: "tool".into(),
            kind: StepKind::Tool,
            status: StepStatus::Complete,
            after: None,
            text_offset: Some(6),
            text: "Read".into(),
            exit_code: None,
            operation: None,
        });
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut files = files::FileViewer::default();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(360., 400.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_reply(
                        ui,
                        &mut cache,
                        &mut files,
                        "BeforeAfter",
                        &work,
                        ReplyFileLinks::Local(Path::new("/tmp")),
                        None,
                    );
                });
            },
        );
        let top = |value: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape {
                        (text.galley.text() == value).then_some(text.pos.y)
                    } else {
                        None
                    }
                })
                .expect(value)
        };
        assert!(top("Before") < top("工作过程"));
        assert!(top("工作过程") < top("After"));
    }
}

#[cfg(test)]
mod composer_tests {
    use super::*;

    #[test]
    fn draft_reserves_two_rows_then_grows_and_shrinks_with_text() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let measure = |text: &str| {
            let mut draft = text.to_owned();
            let mut height = 0.;
            for _ in 0..2 {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(780., 620.))),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::TopBottomPanel::bottom("composer test").show(ctx, |ui| {
                            centered(ui, 240., |ui| {
                                height = ui
                                    .scope(|ui| {
                                        composer_input(
                                            ui,
                                            egui::Id::new("test draft"),
                                            120.,
                                            false,
                                            |ui| {
                                                ui.add(
                                                    TextEdit::multiline(&mut draft)
                                                        .desired_rows(COMPOSER_MIN_EDITOR_ROWS)
                                                        .desired_width(f32::INFINITY),
                                                );
                                            },
                                        );
                                    })
                                    .response
                                    .rect
                                    .height();
                            });
                        });
                    },
                );
            }
            height
        };
        let empty = measure("");
        assert_eq!(measure("one"), empty);
        // The laid-out text can round to a slightly different height than the reserved rows.
        assert!((measure("one\ntwo") - empty).abs() < 1.);
        assert!(measure("one\ntwo\nthree") > empty + 10.);
        assert!(measure(&"a soft-wrapped line ".repeat(5)) > empty + 10.);
        assert_eq!(measure(&"long draft\n".repeat(60)), 120.);
        assert_eq!(measure(""), empty);
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn device_dialog_keeps_invite_actions_visible_and_clickable() {
        const INVITE: &str = "https://naro.example.com/devices/12345678/#invite=v2.example";
        for language in Language::ALL {
            for size in [vec2(760., 548.), vec2(1920., 997.)] {
                let screen = Rect::from_min_size(egui::Pos2::ZERO, size);
                let ctx = egui::Context::default();
                setup(&ctx);
                language.apply(&ctx);
                let qr = PairingQr::new(&ctx, INVITE.into());
                let invite = RefCell::new(String::new());
                let submitted = Cell::new(false);
                let waiting = Cell::new(false);
                let directory_loaded = Cell::new(false);
                let tab = Cell::new(DeviceTab::default());
                let bounds = Cell::new(Rect::NOTHING);
                let render = |events| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            let mut selected = tab.get();
                            let modal = show_device_modal(
                                ctx,
                                &mut selected,
                                1.,
                                |ui, tab| match tab {
                                    DeviceTab::Connect if waiting.get() => {
                                        if pairing_wait_card(ui, "123456") {
                                            waiting.set(false);
                                        }
                                    }
                                    DeviceTab::Connect => {
                                        if directory_loaded.get() {
                                            // Simulate the device directory growing above the form.
                                            ui.add_space(100.);
                                        }
                                        submitted.set(
                                            invite_connection_form(
                                                ui,
                                                &mut invite.borrow_mut(),
                                                true,
                                            )
                                            .0,
                                        );
                                    }
                                    DeviceTab::PairThisComputer => {
                                        invite_card(ui, qr.texture.as_ref(), INVITE);
                                    }
                                },
                                |ui| {
                                    ui.horizontal(|ui| {
                                        device_status(ui, true, "本机在线", "本机未上线");
                                        let _ = ui.link(language.text("打开本机网页"));
                                    });
                                },
                            );
                            tab.set(selected);
                            bounds.set(modal.response.rect);
                        },
                    )
                };
                let settled = || {
                    for _ in 0..5 {
                        render(vec![]);
                    }
                    let output = render(vec![]);
                    assert!(
                        screen.shrink(12.).contains_rect(bounds.get())
                            && bounds.get().height() < 500.,
                        "{} {} modal {:?} in {screen:?}",
                        language.code(),
                        tab.get().label(),
                        bounds.get(),
                    );
                    output
                };
                let text_rect = |output: &egui::FullOutput, label| {
                    output
                        .shapes
                        .iter()
                        .find_map(|clipped| match &clipped.shape {
                            egui::Shape::Text(text)
                                if text.galley.text() == language.text(label) =>
                            {
                                let rect = text.visual_bounding_rect();
                                clipped
                                    .clip_rect
                                    .expand(1.)
                                    .contains_rect(rect)
                                    .then_some(rect)
                            }
                            _ => None,
                        })
                };
                let visible_text = |output: &egui::FullOutput, label| {
                    text_rect(output, label)
                        .unwrap_or_else(|| panic!("Hidden device dialog label: {label}"))
                };
                let click = |target: Rect| {
                    let event = |pressed| egui::Event::PointerButton {
                        pos: target.center(),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    render(vec![
                        egui::Event::PointerMoved(target.center()),
                        event(true),
                        event(false),
                    ])
                };

                visible_text(&settled(), "申请配对连接");
                directory_loaded.set(true);
                let outgoing = settled();
                let field = visible_text(&outgoing, "邀请链接");
                let submit = visible_text(&outgoing, "申请配对连接");
                assert!(field.bottom() < submit.top());
                assert!(text_rect(&outgoing, "打开本机网页").is_none());
                click(submit);
                assert!(!submitted.get());
                *invite.borrow_mut() = INVITE.into();
                render(vec![]);
                click(submit);
                assert!(submitted.get());

                waiting.set(true);
                let pending = settled();
                visible_text(&pending, "等待目标电脑确认…");
                visible_text(&pending, "123456");
                assert!(text_rect(&pending, "申请配对连接").is_none());
                click(visible_text(&pending, "取消"));
                assert!(!waiting.get());

                click(visible_text(
                    &settled(),
                    DeviceTab::PairThisComputer.label(),
                ));
                assert!(tab.get() == DeviceTab::PairThisComputer);
                let incoming = settled();
                assert!(text_rect(&incoming, "邀请链接").is_none());
                assert!(text_rect(&incoming, INVITE).is_none());
                visible_text(&incoming, "本机在线");
                let qr_id = qr.texture.as_ref().unwrap().id();
                assert!(incoming.shapes.iter().any(|clipped| {
                    let egui::Shape::Mesh(mesh) = &clipped.shape else {
                        return false;
                    };
                    let bounds = clipped.shape.visual_bounding_rect();
                    mesh.texture_id == qr_id
                        && bounds.width() >= 176.
                        && clipped.clip_rect.expand(1.).contains_rect(bounds)
                }));
                let copy = visible_text(&incoming, "复制完整邀请");
                assert!(copy.bottom() < visible_text(&incoming, "打开本机网页").top());
                let output = click(copy);
                assert!(output.platform_output.commands.iter().any(
                    |command| matches!(command, egui::OutputCommand::CopyText(text) if text == INVITE)
                ));
                visible_text(&settled(), "已复制");
                click(visible_text(&incoming, DeviceTab::Connect.label()));
                assert!(tab.get() == DeviceTab::Connect);
                visible_text(&settled(), "申请配对连接");
            }
        }
    }
}

#[cfg(test)]
mod quota_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn timestamps_follow_the_system_timezone() {
        const PROBE: &str = "NARO_TEST_LOCAL_TIME";
        if let Ok(expected) = std::env::var(PROBE) {
            let date = std::env::var("NARO_TEST_TIMESTAMP")
                .unwrap()
                .parse::<chrono::DateTime<chrono::Utc>>()
                .unwrap();
            assert_eq!(format_unix_time(date.timestamp().try_into().unwrap()), expected);

            let ctx = egui::Context::default();
            setup(&ctx);
            Language::Chinese.apply(&ctx);
            let mut data = UsageData::default();
            data.finish(Ok(Quota::default()));
            data.updated = Some(date.timestamp());
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_quota_data(ui, Some(&data));
                });
            });
            let label = format!("最近更新 {expected}");
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)
            }));
            return;
        }

        // Run each zone in a fresh process: changing TZ in a parallel test
        // would affect other threads and chrono caches the local timezone.
        for (zone, timestamp, expected) in [
            ("Asia/Hong_Kong", "2026-12-02T17:30:00Z", "2026-12-03 01:30"),
            (
                "America/Los_Angeles",
                "2026-12-02T01:30:00Z",
                "2026-12-01 17:30",
            ),
            ("America/New_York", "2026-03-08T06:59:00Z", "2026-03-08 01:59"),
            ("America/New_York", "2026-03-08T07:00:00Z", "2026-03-08 03:00"),
            ("America/New_York", "2026-11-01T05:59:00Z", "2026-11-01 01:59"),
            ("America/New_York", "2026-11-01T06:00:00Z", "2026-11-01 01:00"),
            ("UTC", "2026-12-02T17:30:00Z", "2026-12-02 17:30"),
        ] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "desktop::ui::tests::quota_tests::timestamps_follow_the_system_timezone",
                    "--nocapture",
                ])
                .env("TZ", zone)
                .env(PROBE, expected)
                .env("NARO_TEST_TIMESTAMP", timestamp)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{zone}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[test]
    fn cached_quota_keeps_the_dialog_at_the_same_height_during_refresh() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(760., 548.));
        let quota = Quota {
            limits: vec![engine::QuotaLimit {
                name: "Account quota fixture".into(),
                windows: vec![engine::QuotaWindow {
                    label: "7 天".into(),
                    remaining_percent: Some(63),
                    remaining_amount: None,
                    resets_at: None,
                }],
            }],
            ..Default::default()
        };
        let mut data = UsageData::default();
        let render = |data: &UsageData<Quota>| {
            let mut bounds = Rect::NOTHING;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    bounds = show_quota_modal(ctx, |ui| {
                        render_quota_data(ui, Some(data));
                        false
                    })
                    .response
                    .rect;
                },
            );
            let quota_visible = output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Account quota fixture")
            });
            (bounds, quota_visible)
        };
        assert!(data.start(false).is_some());
        render(&data);
        assert!(!render(&data).1);
        data.finish(Ok(quota));
        render(&data);
        let (loaded, quota_visible) = render(&data);
        assert!(quota_visible);
        assert!(data.start(true).is_some());
        assert_eq!(render(&data), (loaded, true));
    }

    #[test]
    fn quota_windows_align_status_to_the_right_edge() {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 160.));
        for language in Language::ALL {
            for (width, label) in [(294., "Long model limit · 7 天"), (572., "7 天")] {
                for resets_at in [None, Some((4 * 24 + 18) * 3600)] {
                    let ctx = egui::Context::default();
                    setup(&ctx);
                    language.apply(&ctx);
                    let window = engine::QuotaWindow {
                        label: label.to_owned(),
                        remaining_percent: Some(63),
                        remaining_amount: None,
                        resets_at,
                    };
                    let mut left = 0.;
                    let output = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                ui.allocate_ui_with_layout(
                                    vec2(width, 0.),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        left = ui.max_rect().left();
                                        render_quota_window(ui, &window, 0);
                                    },
                                );
                            });
                        },
                    );
                    let bounds = |label: &str| {
                        output
                            .shapes
                            .iter()
                            .find_map(|shape| match &shape.shape {
                                egui::Shape::Text(text) if text.galley.text() == label => {
                                    Some(text.visual_bounding_rect())
                                }
                                _ => None,
                            })
                            .unwrap_or_else(|| panic!("Missing quota label: {label}"))
                    };
                    let period = bounds(&language.quota_window(label));
                    let amount = bounds(&language.format("剩余 {amount}", &[("amount", "63%")]));
                    let mut right = amount.right();
                    if resets_at.is_some() {
                        let reset = bounds(&language.format(
                            "{days} 天 {hours} 小时后重置",
                            &[("days", "4"), ("hours", "18")],
                        ));
                        assert!(amount.right() < reset.left());
                        assert!((amount.center().y - reset.center().y).abs() < 4.);
                        right = reset.right();
                    }
                    assert!((period.left() - left).abs() < 3.);
                    assert!(period.right() < amount.left());
                    assert!(
                        (right - left - width).abs() < 3.,
                        "status ends at {right}, expected {}",
                        left + width
                    );
                }
            }
        }
    }

    #[test]
    fn quota_modal_fits_long_lists_and_keeps_controls_clickable() {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(760., 548.));
        let quota = Quota {
            limits: (0..4)
                .map(|group| engine::QuotaLimit {
                    name: format!("Limit group {group}"),
                    windows: (0..5)
                        .map(|row| engine::QuotaWindow {
                            label: format!("Model {group}-{row} · 7 天"),
                            remaining_percent: Some(40),
                            remaining_amount: None,
                            resets_at: Some(i64::from(i32::MAX)),
                        })
                        .collect(),
                })
                .collect(),
            ..Default::default()
        };
        for language in Language::ALL {
            let ctx = egui::Context::default();
            setup(&ctx);
            language.apply(&ctx);
            let clicked = std::cell::Cell::new(false);
            let closed = std::cell::Cell::new(false);
            let render = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        let modal = show_quota_modal(ctx, |ui| {
                            render_quota(ui, &quota);
                            let button = ui.button(language.text("确认重置"));
                            if ui.is_visible() {
                                let transform =
                                    ctx.layer_transform_to_global(ui.layer_id()).unwrap();
                                assert!(transform.scaling < 1.);
                                assert!(
                                    screen.shrink(15.).contains_rect(transform * ui.min_rect())
                                );
                            }
                            button.clicked()
                        });
                        clicked.set(modal.inner);
                        closed.set(modal.should_close());
                    },
                )
            };
            render(vec![]);
            let output = render(vec![]);
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => {
                        Some((text.galley.text(), text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect();
            for group in &quota.limits {
                for row in &group.windows {
                    let label = language.quota_window(&row.label);
                    assert!(
                        labels
                            .iter()
                            .any(|(text, rect)| *text == label && screen.contains_rect(*rect)),
                        "Missing or clipped quota label: {label}"
                    );
                }
            }
            let click = |position| {
                let button = |pressed| egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                vec![
                    egui::Event::PointerMoved(position),
                    button(true),
                    button(false),
                ]
            };
            let button_label = language.text("确认重置");
            let button_rect = labels
                .iter()
                .find(|(text, _)| *text == button_label)
                .unwrap()
                .1;
            render(click(button_rect.center()));
            assert!(clicked.get());
            assert!(!closed.get());
            render(click(egui::pos2(4., 4.)));
            assert!(closed.get());
        }
    }

    #[test]
    fn token_usage_modal_hierarchy_renders_and_switches_controls() {
        assert_eq!(format_share(0, 100), None);
        assert_eq!(format_share(10, 0), None);
        assert_eq!(format_share(1, 10_000), Some("<0.1%".into()));
        assert_eq!(format_share(50, 100), Some("50%".into()));
        assert_eq!(format_share(224_880_000, 398_040_000), Some("56.5%".into()));

        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(760., 700.));
        let window = engine::usage::UsageWindow {
            period: UsagePeriod::Day,
            total: Some(TokenCounts {
                input_tokens: 396_470_000,
                output_tokens: 1_570_000,
                cache_read_tokens: 388_600_000,
                cache_write_tokens: 0,
            }),
            providers: vec![
                engine::usage::ProviderUsage {
                    provider: Provider::Codex,
                    counts: Some(TokenCounts {
                        input_tokens: 223_840_000,
                        output_tokens: 1_040_000,
                        cache_read_tokens: 218_970_000,
                        cache_write_tokens: 0,
                    }),
                    partial: false,
                },
                engine::usage::ProviderUsage {
                    provider: Provider::Claude,
                    counts: Some(TokenCounts {
                        input_tokens: 167_310_000,
                        output_tokens: 440_034,
                        cache_read_tokens: 164_810_000,
                        cache_write_tokens: 0,
                    }),
                    partial: false,
                },
                engine::usage::ProviderUsage {
                    provider: Provider::Antigravity,
                    counts: Some(TokenCounts {
                        input_tokens: 5_320_000,
                        output_tokens: 92_125,
                        cache_read_tokens: 4_820_000,
                        cache_write_tokens: 0,
                    }),
                    partial: true,
                },
            ],
        };
        let empty_window = engine::usage::UsageWindow {
            period: UsagePeriod::Week,
            total: None,
            providers: window.providers.clone().into_iter().map(|mut provider| {
                provider.counts = None;
                provider
            }).collect(),
        };

        for language in Language::ALL {
            let ctx = egui::Context::default();
            setup(&ctx);
            language.apply(&ctx);
            let showing_account = std::cell::Cell::new(false);
            let period = std::cell::Cell::new(UsagePeriod::Day);
            let render = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        show_quota_modal(ctx, |ui| {
                            let mut account = showing_account.get();
                            usage_section_tabs(ui, &mut account);
                            showing_account.set(account);
                            ui.add_space(10.);
                            let periods =
                                UsagePeriod::ALL.map(|item| (item, language.text(item.label())));
                            if let Some(next) = segmented_bar(ui, period.get(), &periods) {
                                period.set(next);
                            }
                            ui.add_space(10.);
                            let selected = if period.get() == empty_window.period {
                                &empty_window
                            } else {
                                &window
                            };
                            render_token_usage_window(ui, selected);
                            false
                        });
                    },
                )
            };
            render(vec![]);
            let output = render(vec![]);
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => {
                        Some((text.galley.text().to_owned(), text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect();
            for expected in [
                language.text("Token 用量"),
                language.text("账号额度"),
                language.text("总消耗"),
                language.text("各引擎明细"),
                "Codex",
                "Claude Code",
                "Antigravity",
                "56.5%",
                "42.1%",
                "1.4%",
            ] {
                assert!(
                    labels
                        .iter()
                        .any(|(text, rect)| text == expected && screen.contains_rect(*rect)),
                    "Missing or clipped usage label: {expected}"
                );
            }
            let click = |position| {
                let button = |pressed| egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                vec![
                    egui::Event::PointerMoved(position),
                    button(true),
                    button(false),
                ]
            };
            let week_label = language.text(UsagePeriod::Week.label());
            let week_rect = labels
                .iter()
                .find(|(text, _)| text == week_label)
                .unwrap()
                .1;
            render(click(week_rect.center()));
            assert_eq!(period.get(), UsagePeriod::Week);
            let empty_output = render(vec![]);
            assert!(empty_output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Text(text) if text.galley.text() == "0 Tokens"
            )));

            let account_label = language.text("账号额度");
            let account_rect = labels
                .iter()
                .find(|(text, _)| text == account_label)
                .unwrap()
                .1;
            let tokens_rect = labels
                .iter()
                .find(|(text, _)| text == language.text("Token 用量"))
                .unwrap()
                .1;
            assert!(account_rect.right() < tokens_rect.left());
            render(click(account_rect.center()));
            assert!(showing_account.get());
            render(click(tokens_rect.center()));
            assert!(!showing_account.get());
        }
    }
}

#[cfg(test)]
mod approval_tests {
    use super::*;

    #[test]
    fn confirmation_card_renders_and_submits_provider_options_and_binary_decisions() {
        let ctx = egui::Context::default();
        setup(&ctx);
        Language::English.apply(&ctx);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(270., 280.));
        let command_text = "git status --short";
        let details = serde_json::to_string_pretty(&serde_json::json!({
            "name": "run_command",
            "kind": "execute",
            "rawInput": {"CommandLine": command_text, "BypassSandbox": true, "toolSummary": "Inspect Git status"},
        })).unwrap();
        let mut approval = Approval {
            id: "request-1".into(),
            title: "Run shell command".into(),
            details: details.clone(),
            options: [
                ("a", "Let this command run once", "allow_once"),
                ("b", "Remember this command", "allow_always"),
                ("c", "Reject this command", "reject_once"),
                ("d", "Always reject this command", "reject_always"),
            ]
            .map(|(id, label, kind)| engine::ApprovalOption {
                id: id.into(),
                label: label.into(),
                kind: kind.into(),
            })
            .into(),
        };
        let render = |approval: &Approval, events| {
            let mut command = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        command = render_approval(ui, approval, false);
                    });
                    show_approval_details(ctx, Some(approval), None);
                },
            );
            let labels: BTreeMap<_, _> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => {
                        Some((text.galley.text().to_owned(), text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect();
            (command, labels)
        };
        let click = |position| {
            let button = |pressed| egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![
                egui::Event::PointerMoved(position),
                button(true),
                button(false),
            ]
        };

        let (decision, labels) = render(&approval, vec![]);
        assert!(decision.is_none());
        assert!(labels.contains_key("Run command"));
        assert!(labels.contains_key(command_text));
        assert!(!labels.contains_key(&details));
        assert!(!labels.contains_key("Your answer is needed"));
        for option in &approval.options {
            assert!(screen.contains_rect(labels[&option.label]));
        }
        assert!(
            labels[&approval.options[0].label].top() < labels[&approval.options[3].label].top()
        );
        let (decision, _) = render(&approval, click(labels[command_text].center()));
        assert!(decision.is_none());
        let (decision, expanded) = render(&approval, vec![]);
        assert!(decision.is_none());
        assert!(expanded.contains_key("Approval details"));
        assert!(expanded.contains_key(&details));
        render(
            &approval,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let (_, labels) = render(&approval, vec![]);
        assert!(!labels.contains_key(&details));
        let (decision, _) = render(
            &approval,
            click(labels[&approval.options[1].label].center()),
        );
        assert!(
            matches!(decision, Some(RunCommand::ApproveOption { approval_id, option_id })
            if approval_id == "request-1" && option_id == "b")
        );

        approval.id = "request-2".into();
        approval.options.clear();
        let (decision, labels) = render(&approval, vec![]);
        assert!(decision.is_none());
        assert!(labels.contains_key("Allow once"));
        let (decision, _) = render(&approval, click(labels["Deny"].center()));
        assert!(
            matches!(decision, Some(RunCommand::Approve { approval_id, allow: false })
            if approval_id == "request-2")
        );
    }
}

#[cfg(test)]
mod sidebar_tests {
    use super::*;

    #[test]
    fn project_pin_precedes_folder_and_aligns_with_title_without_extra_headings() {
        for scale in [1., 1.25, 1.5, 2.] {
            for title in ["项目置顶", "Pinned project", "プロジェクト", "gyp"] {
                for pinned in [false, true] {
                    let ctx = egui::Context::default();
                    setup(&ctx);
                    let mut input = egui::RawInput::default();
                    input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap()
                        .native_pixels_per_point = Some(scale);
                    let mut pin_rect = None;
                    let output = ctx.run(input, |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let header = Button::new(super::super::sidebar::sidebar_project_atoms(title, pinned))
                                .min_size(vec2(240., 30.)).truncate().atom_ui(ui);
                            pin_rect = header.rect(egui::Id::new(Icon::Pin));
                            if let Some(pin) = pin_rect {
                                let chevron = header.rect(egui::Id::new(Icon::Right)).unwrap();
                                let folder = header.rect(egui::Id::new(Icon::Folder)).unwrap();
                                assert!(chevron.right() <= pin.left());
                                assert!(pin.right() <= folder.left(), "project pin must precede the folder");
                            }
                            super::super::sidebar::paint_project_pin(ui, &header, title);
                        });
                    });
                    assert_eq!(pin_rect.is_some(), pinned);
                    let texts = output.shapes.iter().filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) => Some(text),
                        _ => None,
                    }).collect::<Vec<_>>();
                    assert_eq!(texts.len(), 1, "pinning must not add a heading");
                    assert_eq!(texts[0].galley.text(), title);
                    let title_bounds = texts[0].visual_bounding_rect();
                    if pinned {
                        let pin_bounds = output.shapes.iter().filter_map(|shape| match &shape.shape {
                            egui::Shape::Path(path) if path.closed && path.points.len() == 6 =>
                                Some(path.visual_bounding_rect()),
                            egui::Shape::LineSegment { stroke, .. }
                                if stroke.color == Palette::from_context(&ctx).muted =>
                                Some(shape.shape.visual_bounding_rect()),
                            _ => None,
                        }).fold(Rect::NOTHING, |bounds, shape| bounds.union(shape));
                        assert!(pin_bounds.is_finite());
                        assert!(pin_bounds.right() < title_bounds.left());
                        assert!((pin_bounds.center().y - title_bounds.center().y).abs() <= 0.5,
                            "project pin alignment: title={title:?}, scale={scale}, pin={pin_bounds:?}, text={title_bounds:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn sidebar_pin_aligns_with_visible_title_across_fonts_and_scales() {
        for scale in [1., 1.25, 1.5, 2.] {
            for title in ["推送到远端", "Pinned session", "セッションをピン留め", "gyp", ""] {
                let ctx = egui::Context::default();
                setup(&ctx);
                let mut input = egui::RawInput::default();
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap()
                    .native_pixels_per_point = Some(scale);
                let output = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        sidebar_row_response(
                            ui, title, SidebarDetail::Text(""), false, 17., true, false,
                            SidebarAttention::default(),
                        );
                    });
                });
                let title_bounds = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.visual_bounding_rect()),
                    _ => None,
                }).expect("title should be painted, including the untitled fallback");
                let pin_bounds = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Path(path) if path.closed && path.points.len() == 6 =>
                        Some(path.visual_bounding_rect()),
                    egui::Shape::LineSegment { stroke, .. }
                        if stroke.color == Palette::from_context(&ctx).muted =>
                        Some(shape.shape.visual_bounding_rect()),
                    _ => None,
                }).fold(Rect::NOTHING, |bounds, shape| bounds.union(shape));
                assert!(pin_bounds.is_finite());
                assert!(pin_bounds.right() < title_bounds.left());
                assert!(
                    (pin_bounds.center().y - title_bounds.center().y).abs() <= 0.5,
                    "pin must align with visible glyphs: title={title:?}, scale={scale}, pin={pin_bounds:?}, text={title_bounds:?}"
                );
            }
        }
    }

    #[test]
    fn sidebar_rows_keep_logos_separated_and_inside_padding() {
        let title = "App内打开文件并支持MD渲染与源码切换";
        let providers = &[Provider::Codex, Provider::Claude, Provider::Antigravity, Provider::Claude];
        let unmarked = SidebarAttention::default();
        let marked = SidebarAttention {
            reply: true,
            error: true,
            approval: true,
            team_attention: false,
        };
        for (scale, theme) in [
            (1., egui::ThemePreference::Light),
            (2., egui::ThemePreference::Light),
            (1., egui::ThemePreference::Dark),
            (2., egui::ThemePreference::Dark),
        ] {
            for (indent, pinned, running, attention) in [
                (0., false, true, unmarked),
                (17., false, true, unmarked),
                (17., false, false, unmarked),
                (17., false, true, marked),
                (17., false, false, marked),
                (0., true, false, unmarked),
                (17., true, false, unmarked),
                (17., true, true, unmarked),
                (17., true, true, marked),
                (17., true, false, marked),
            ] {
                let ctx = egui::Context::default();
                setup(&ctx);
                ctx.set_theme(theme);
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(240., 120.))),
                    time: Some(0.5),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let mut row = Rect::NOTHING;
                let output = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        row = ui
                            .scope(|ui| {
                                sidebar_row_response(ui, title, SidebarDetail::Providers(providers), true, indent, pinned, running, attention);
                            })
                            .response
                            .rect;
                    });
                });
                let text_shape = |value: &str| {
                    output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == value => Some(text),
                            _ => None,
                        })
                        .expect("sidebar text should be painted")
                };
                let title_shape = text_shape(title);
                let provider_ids = providers.map(|provider| provider_logo_texture(&ctx, provider).id());
                let (logos, indicator_layers): (Vec<_>, Vec<_>) = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Mesh(mesh) => Some(mesh),
                        _ => None,
                    })
                    .partition(|mesh| provider_ids.contains(&mesh.texture_id));
                assert_eq!(logos.len(), 3, "linked provider logos must be deduplicated");
                let texture_manager = ctx.tex_manager();
                let textures = texture_manager.read();
                let reply_marks: Vec<_> = indicator_layers
                    .iter()
                    .filter(|mesh| textures.meta(mesh.texture_id).unwrap().name == "Naro reply mark")
                    .collect();
                assert_eq!(reply_marks.len(), usize::from(running));
                assert_eq!(indicator_layers.is_empty(), !running);
                for mark in &reply_marks {
                    let delta = output.textures_delta.set.iter()
                        .find_map(|(id, delta)| (*id == mark.texture_id).then_some(delta))
                        .expect("Naro mark should be uploaded");
                    let egui::ImageData::Color(image) = &delta.image;
                    assert_eq!(image.pixels[0], Color32::TRANSPARENT);
                    assert!(image.pixels.iter().any(|pixel| pixel.a() == 255));
                    assert!(mark.vertices.iter().all(|vertex| vertex.color == Color32::WHITE));
                }
                for logo in &logos {
                    let delta = output.textures_delta.set.iter()
                        .find_map(|(id, delta)| (*id == logo.texture_id).then_some(delta))
                        .expect("provider texture should be uploaded");
                    assert_eq!(delta.options.minification, egui::TextureFilter::Linear);
                    assert_eq!(delta.options.mipmap_mode, Some(egui::TextureFilter::Linear),
                        "small brand marks need prefiltered mipmaps, not aliased bilinear downscaling");
                }
                assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if Provider::ALL.iter().any(|provider| text.galley.text() == provider.label())
                )), "provider names should not be painted as text");
                let title_bounds = title_shape.visual_bounding_rect();
                let detail_bounds = logos.iter().fold(Rect::NOTHING, |bounds, logo| bounds.union(logo.calc_bounds()));
                for (index, logo) in logos.iter().enumerate() {
                    assert_eq!(logo.calc_bounds().size(), vec2(14., 14.));
                    assert_eq!(logo.calc_bounds().left(), row.left() + indent + 9. + index as f32 * 20.);
                    let tint = if index == 0 { Palette::from_context(&ctx).ink } else { Color32::WHITE };
                    assert!(logo.vertices.iter().all(|vertex| vertex.color == tint));
                }
                assert_eq!(row.height(), 50.);
                assert_eq!(title_shape.galley.rows.len(), 1);
                assert!(
                    title_shape.galley.elided,
                    "long titles should truncate: scale={scale}, indent={indent}, row={row:?}, title={title_bounds:?}"
                );
                assert!(title_bounds.top() >= row.top() + 5.);
                assert!(detail_bounds.top() - title_bounds.bottom() >= 4.);
                assert!(detail_bounds.bottom() <= row.bottom() - 5.);
                let left = row.left() + indent + 9.;
                let right = row.right()
                    - 9.
                    - if running { 25. } else { 0. }
                    - 18. * attention.marks().count() as f32;
                for bounds in [title_bounds, detail_bounds] {
                    // Glyph bearings can extend slightly past their layout box.
                    assert!(bounds.left() >= left - 1.);
                    assert!(bounds.right() <= right + 1.);
                }
                assert!(title_bounds.left() >= left + if pinned { 18. } else { -1. });
                let pin = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Path(path)
                        if path.closed && path.points.len() == 6
                            && path.stroke.color
                                == egui::epaint::ColorMode::Solid(Palette::from_context(&ctx).muted) =>
                    {
                        assert_eq!(path.fill, Color32::TRANSPARENT, "the pin is an outline");
                        Some(path.visual_bounding_rect())
                    }
                    _ => None,
                });
                assert_eq!(pin.is_some(), pinned);
                if let Some(mut pin) = pin {
                    for shape in &output.shapes {
                        if let egui::Shape::LineSegment { points, stroke } = &shape.shape
                            && stroke.color == Palette::from_context(&ctx).muted
                            && points.iter().all(|point| (point.x - pin.center().x).abs() < 0.01)
                        {
                            pin = pin.union(shape.shape.visual_bounding_rect());
                        }
                    }
                    assert!(row.contains_rect(pin));
                    assert!(pin.right() < title_bounds.left());
                    assert!(pin.bottom() < detail_bounds.top());
                    assert!(
                        (pin.center().y - title_bounds.center().y).abs() <= 0.5,
                        "pin must align with visible title glyphs: scale={scale}, pin={pin:?}, title={title_bounds:?}"
                    );
                }
                for layer in indicator_layers {
                    let bounds = layer.calc_bounds();
                    assert!(row.contains_rect(bounds));
                    assert!(bounds.left() > title_bounds.right().max(detail_bounds.right()));
                }
                let palette = Palette::from_context(&ctx);
                let markers = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Circle(circle)
                            if circle.radius == 3.5 && circle.fill == palette.accent =>
                        {
                            Some(circle.visual_bounding_rect())
                        }
                        egui::Shape::Circle(circle)
                            if circle.radius == 5.5 && circle.stroke.color == palette.danger =>
                        {
                            Some(circle.visual_bounding_rect())
                        }
                        egui::Shape::Rect(rect) if rect.stroke.color == palette.approval => {
                            Some(rect.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(markers.len(), attention.marks().count());
                for marker in markers {
                    assert!(row.contains_rect(marker));
                    assert!(marker.left() > title_bounds.right().max(detail_bounds.right()));
                }
            }
        }
    }
}


#[cfg(test)]
#[test]
fn sending_label_sits_left_of_copy_outside_the_prompt_bubble() {
    let ctx = egui::Context::default();
    Language::English.apply(&ctx);
    let render = |prompt, sending: bool| {
        ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_prompt_with_delivery(ui, prompt, sending.then_some(PromptDelivery::Sending));
            });
        })
    };
    let bubble = |output: &egui::FullOutput| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == Palette::from_context(&ctx).soft => {
                Some(rect.rect)
            }
            _ => None,
        })
    };
    let sending = |output: &egui::FullOutput| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Sending" => {
                Some(text.visual_bounding_rect())
            }
            _ => None,
        })
    };
    let pending = render("x", true);
    let frame = bubble(&pending).unwrap();
    let label = sending(&pending).unwrap();
    let copy_icon = pending
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Path(path) => Some(path.visual_bounding_rect()),
            _ => None,
        })
        .unwrap();
    assert!(label.top() >= frame.bottom());
    assert!(label.right() < copy_icon.left());
    assert!(label.y_range().contains(copy_icon.center().y));
    let delivered = render("x", false);
    assert_eq!(bubble(&delivered), Some(frame));
    assert!(sending(&delivered).is_none());

    let attachment_only = render("", true);
    assert!(sending(&attachment_only).is_some());
    assert!(bubble(&attachment_only).is_none());
}

#[cfg(test)]
#[test]
fn outgoing_status_is_drawn_with_the_message_even_without_prompt_text() {
    let ctx = egui::Context::default();
    let output = ctx.run(egui::RawInput::default(), |ctx| {
        Language::English.apply(ctx);
        egui::CentralPanel::default().show(ctx, |ui| {
            render_prompt_with_delivery(ui, "Pending prompt", Some(PromptDelivery::Sending));
            render_prompt_with_delivery(
                ui,
                "",
                Some(PromptDelivery::Notice {
                    label: "发送失败",
                    detail: Some("Run stopped"),
                    failed: true,
                    editable: true,
                    retryable: true,
                }),
            );
        });
    });
    let labels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect();
    assert!(labels.contains(&"Pending prompt"));
    assert!(labels.contains(&"Sending"));
    assert!(labels.contains(&"Failed to send · Run stopped"));
    assert!(labels.contains(&"Edit message"));
}


#[cfg(test)]
#[test]
fn message_copy_icon_resets_while_the_pointer_stays_on_it() {
    let ctx = egui::Context::default();
    let render = |time, events| {
        ctx.run(
            egui::RawInput {
                time: Some(time),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| copy_message(ui, "message"));
            },
        )
    };
    let icon_points = |frame: &egui::FullOutput| {
        frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Path(path) => Some(path.points.clone()),
                _ => None,
            })
            .expect("painted message action icon")
    };
    let copy = icon_points(&render(0.0, Vec::new()));
    let position = egui::Rect::from_points(&copy).center();
    let button = |pressed| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let clicked = render(
        1.0,
        vec![
            egui::Event::PointerMoved(position),
            button(true),
            button(false),
        ],
    );
    assert!(clicked.platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text) if text == "message")
    }));
    let check = icon_points(&render(1.05, Vec::new()));
    assert_ne!(check, copy);
    assert_eq!(icon_points(&render(3.99, Vec::new())), check);
    assert_eq!(icon_points(&render(4.0, Vec::new())), copy);
}


#[cfg(test)]
#[test]
fn opening_chat_follows_latest_with_a_saved_scroll_position() {
    let render = |ctx: &egui::Context, view: &mut View, height, events| {
        let mut scroll = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 360.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let reset = std::mem::take(&mut view.reset_chat_scroll);
                    scroll = Some(show_chat_scroll(ui, 1, reset, true, |ui| {
                        ui.add_space(height);
                    }));
                });
            },
        );
        scroll.unwrap()
    };
    let scroll_up = |pos| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., 6.),
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    let assert_at_bottom = |chat: &egui::scroll_area::ScrollAreaOutput<()>| {
        assert!(chat.content_size.y - chat.inner_rect.height() - chat.state.offset.y < 0.5);
    };

    let ctx = egui::Context::default();
    let mut view = View::new(Provider::Codex);
    let original = render(&ctx, &mut view, 640., vec![]);
    let saved = render(
        &ctx,
        &mut view,
        640.,
        scroll_up(original.inner_rect.center()),
    );
    assert!(saved.state.offset.y < original.state.offset.y);

    let restarted = egui::Context::default();
    saved.state.store(&restarted, saved.id);
    let mut view = View::new(Provider::Codex);
    let cached = render(&restarted, &mut view, 640., vec![]);
    assert_at_bottom(&cached);
    let loaded = render(&restarted, &mut view, 960., vec![]);
    assert_at_bottom(&loaded);

    let reading = render(
        &restarted,
        &mut view,
        960.,
        scroll_up(loaded.inner_rect.center()),
    );
    assert!(reading.state.offset.y < loaded.state.offset.y);
    let updated = render(&restarted, &mut view, 1120., vec![]);
    assert_eq!(updated.state.offset.y, reading.state.offset.y);

    view.conversation_tabs.close(ConversationTab::Chat);
    view.reopen_conversation_tab(ConversationTab::Chat);
    let reopened = render(&restarted, &mut view, 1120., vec![]);
    assert_at_bottom(&reopened);
}


#[test]
fn chat_scroll_to_bottom_button_resumes_following_new_messages() {
    let ctx = egui::Context::default();
    let render = |height, events| {
        let mut frame = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 360.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let chat = show_chat_scroll(ui, 1, false, true, |ui| {
                        ui.add_space(height);
                    });
                    let button = ctx
                        .read_response(chat.id.with("scroll to bottom"))
                        .map(|response| response.rect);
                    frame = Some((chat, button));
                });
            },
        );
        frame.unwrap()
    };
    let assert_at_bottom = |chat: &egui::scroll_area::ScrollAreaOutput<()>| {
        assert!((chat.content_size.y - chat.inner_rect.height() - chat.state.offset.y).abs() < 0.5);
    };

    assert!(render(80., vec![]).1.is_none());
    let (latest, button) = render(640., vec![]);
    assert_at_bottom(&latest);
    assert!(button.is_none());

    let (reading, button) = render(
        640.,
        vec![
            egui::Event::PointerMoved(latest.inner_rect.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., 6.),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(reading.state.offset.y < latest.state.offset.y);
    let rect = button.expect("button while reading history");
    assert!(reading.inner_rect.contains_rect(rect));
    let pos = rect.center();
    let pointer_button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    render(
        720.,
        vec![
            egui::Event::PointerMoved(pos),
            pointer_button(true),
            pointer_button(false),
        ],
    );
    assert_at_bottom(&render(720., vec![]).0);
    let (updated, button) = render(880., vec![]);
    assert_at_bottom(&updated);
    assert!(button.is_none());
}

#[test]
fn chat_markdown_headings_are_compact_without_resizing_other_text() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut cache = egui_commonmark::CommonMarkCache::default();
    let mut files = files::FileViewer::default();
    let mut document_cache = egui_commonmark::CommonMarkCache::default();
    let work = Work::default();
    let cwd = Path::new("/tmp");
    let heading = "审查 Python 函数 def get_limit(value): return value or 100。约定 None 使用默认值，0 表示禁用。指出哪种输入会得到错误结果。";
    let reply = format!(
        "# 一级标题\n\n## 二级标题\n\n### {heading}\n\n回复正文\n\n```python\nreturn 100\n```"
    );
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 720.))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                centered(ui, COLUMN, |ui| {
                    render_prompt(ui, "用户正文");
                    render_reply(
                        ui,
                        &mut cache,
                        &mut files,
                        &reply,
                        &work,
                        ReplyFileLinks::Local(cwd),
                        None,
                    );
                    markdown::render(ui, &mut document_cache, "# 文件预览标题", cwd);
                    ui.heading("普通界面标题");
                });
            });
        },
    );
    let font_size = |prefix: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with(prefix) => {
                    Some(text.galley.job.sections[0].format.font_id.size)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text starting with {prefix:?}"))
    };
    let body = font_size("回复正文");
    let h3 = font_size("审查 Python");
    let h2 = font_size("二级标题");
    let h1 = font_size("一级标题");
    assert!(h3 > body && h3 <= body * 1.14, "h3={h3}, body={body}");
    assert!(h1 > h2 && h2 > h3, "h1={h1}, h2={h2}, h3={h3}");
    assert_eq!(body, 15.);
    assert_eq!(font_size("用户正文"), body);
    assert_eq!(font_size("return 100"), 13.);
    assert_eq!(font_size("文件预览标题"), 22.);
    assert_eq!(font_size("普通界面标题"), 22.);
}

fn chat_markdown_layout(text: &str, width: f32) -> egui::FullOutput {
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut cache = egui_commonmark::CommonMarkCache::default();
    let mut files = files::FileViewer::default();
    ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 720.))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                centered(ui, width, |ui| {
                    render_document(
                        ui,
                        &mut cache,
                        &mut files,
                        text,
                        ReplyFileLinks::Local(Path::new(".")),
                    );
                });
            });
        },
    )
}

fn chat_markdown_text<'a>(
    output: &'a egui::FullOutput,
    prefix: &str,
) -> &'a egui::epaint::TextShape {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text().starts_with(prefix) => Some(text),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing text starting with {prefix:?}"))
}

fn chat_glyph_ink_center_y(text: &egui::epaint::TextShape, ch: char) -> f32 {
    text.galley
        .rows
        .iter()
        .find_map(|row| {
            let glyph = row.glyphs.iter().find(|glyph| glyph.chr == ch)?;
            Some(
                text.pos.y
                    + row.pos.y
                    + glyph.pos.y
                    + glyph.uv_rect.offset.y
                    + glyph.uv_rect.size.y / 2.,
            )
        })
        .unwrap_or_else(|| panic!("missing glyph {ch:?} in {:?}", text.galley.text()))
}

#[test]
fn chat_markdown_list_links_align_with_their_description() {
    let document = "- [记录位置](src/main.rs)：记录订单号。\n- [`记录方式`](https://example.com)：记录快递产品。";
    for width in [320., 720.] {
        let output = chat_markdown_layout(document, width);
        for (link, description) in [("记录位置", "：记录订单号"), ("记录方式", "：记录快递产品")]
        {
            let link_y = chat_glyph_ink_center_y(chat_markdown_text(&output, link), '记');
            let text_y = chat_glyph_ink_center_y(chat_markdown_text(&output, description), '记');
            assert!(
                (link_y - text_y).abs() <= 2.,
                "{link}: {link_y} vs {text_y} at width {width}"
            );
        }
    }
}

#[test]
fn chat_markdown_wrapped_inline_code_stays_aligned_with_following_text() {
    let message = "已改在本地并验证了相关改动，流程侧把`QuotationUserName` 显式传给流程。";
    let measure = |width| {
        let output = chat_markdown_layout(message, width);
        let code = chat_markdown_text(&output, "QuotationUserName");
        let text = chat_markdown_text(&output, " 显式传给流程");
        (
            code.visual_bounding_rect().left(),
            chat_glyph_ink_center_y(code, 'Q') - chat_glyph_ink_center_y(text, '显'),
        )
    };
    let (wide_x, wide_offset) = measure(720.);
    let (narrow_x, narrow_offset) = measure(320.);
    let start_x = |width: f32| (960. - width) / 2.;
    assert!(
        wide_x > start_x(720.) + 200. && (narrow_x - start_x(320.)).abs() <= 2.,
        "inline code should move to the start of the next row at the narrow width: {wide_x}, {narrow_x}"
    );
    assert!(
        (wide_offset - narrow_offset).abs() <= 1.5 && narrow_offset.abs() <= 2.,
        "inline code and prose drift apart: wide {wide_offset}, wrapped {narrow_offset}"
    );
}

#[test]
fn chat_markdown_long_replies_have_room_between_wrapped_rows_and_list_items() {
    let paragraph = "这是一段需要在较窄的会话窗口中连续自动换行的说明。".repeat(5);
    let reply = format!(
        "{paragraph}\n\n- 列表第一项\n- 列表第二项\n\n```text\n代码第一行\n代码第二行\n```"
    );
    let output = chat_markdown_layout(&reply, 360.);
    let prose = chat_markdown_text(&output, &paragraph);
    assert!(prose.galley.rows.len() >= 3);
    for rows in prose.galley.rows.windows(2) {
        let natural_height = rows[0].glyphs[0].font_height;
        assert!(rows[1].pos.y - rows[0].pos.y >= natural_height + 3.);
    }
    let first = chat_markdown_text(&output, "列表第一项");
    let second = chat_markdown_text(&output, "列表第二项");
    assert!(second.pos.y - (first.pos.y + first.galley.size().y) >= 3.);

    let code = chat_markdown_text(&output, "代码第一行");
    assert_eq!(code.galley.rows[1].pos.y - code.galley.rows[0].pos.y, 20.);
}

#[cfg(test)]
#[test]
fn chat_markdown_wraps_table_notes_and_renders_file_citations() {
    let note = "财务核对了原始发货数量和售后退款明细，确认这笔订单仍需调整。不含税金额与导出报表一致。".repeat(2);
    let reply = format!(
        "| 发货单 | 11 月含税确认收入 | 财务对账金额 | 核对结论 |\n\
         | --- | ---: | ---: | --- |\n\
         | `Q26092380068-1A` | 459.19 | 459.19 | `K26010001` {note} |\n\
         | `Q26092380069-1A` | 28.00 | 28.00 | 已核对。 |\n\n\
         :codex-file-citation{{path=\"H:/Download/11 月对账.csv\" artifact_kind=\"workbook\" purpose=\"source\"}}\n\
         :codex-file-citation{{path=\"H:/Download/原始订单.csv\" artifact_kind=\"workbook\" purpose=\"source\"}}\n\n\
         退款见 :codex-file-citation{{path=\"H:/Download/售后退款.csv\" artifact_kind=\"workbook\" purpose=\"source\"}}。"
    );
    let width = 740.;
    let output = chat_markdown_layout(&reply, width);
    let cell = chat_markdown_text(&output, &format!(" {note}"));
    assert!(cell.galley.rows.len() > 1);
    assert!(cell.visual_bounding_rect().right() <= (960. + width) / 2.);
    let next_row = chat_markdown_text(&output, "Q26092380069-1A");
    assert!(next_row.visual_bounding_rect().top() > cell.visual_bounding_rect().bottom());
    for file in ["11 月对账.csv", "原始订单.csv", "售后退款.csv"] {
        chat_markdown_text(&output, file);
    }
    assert!(!output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains("artifact_kind="))
    }));
}

#[cfg(test)]
#[test]
fn wide_markdown_table_does_not_expand_chat_or_prevent_scrolling() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut cache = egui_commonmark::CommonMarkCache::default();
    let mut files = files::FileViewer::default();
    let paragraph = "这段聊天正文包含一行连续的中文内容，用来检查窗口内的自动换行。".repeat(4);
    let cell = "The first cell is visible before scrolling";
    let reply = format!(
        "| Details |{}\n{}|\n| {cell} |{}\n\n{paragraph}",
        " Reference |".repeat(12),
        "| --- ".repeat(13),
        " shipment ID |".repeat(12),
    );
    let work = Work::default();
    let cwd = Path::new("/tmp");
    let mut render = |events| {
        let mut scroll = None;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 360.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    scroll = Some(
                        egui::ScrollArea::vertical()
                            .scroll_source(SCROLL_SOURCE)
                            .stick_to_bottom(true)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                centered(ui, COLUMN, |ui| {
                                    ui.add_space(400.);
                                    for (index, text) in
                                        [&reply, &paragraph].into_iter().enumerate()
                                    {
                                        ui.push_id(("message", index), |ui| {
                                            render_reply(
                                                ui,
                                                &mut cache,
                                                &mut files,
                                                text,
                                                &work,
                                                ReplyFileLinks::Local(cwd),
                                                None,
                                            );
                                        });
                                    }
                                });
                            }),
                    );
                });
            },
        );
        (output, scroll.unwrap())
    };
    render(Vec::new());
    let (output, bottom) = render(Vec::new());
    assert!(bottom.state.offset.y > 0.);
    assert!(
        bottom.content_size.x <= bottom.inner_rect.width(),
        "chat exceeds the viewport: {:?}",
        bottom.content_size,
    );
    let mut paragraphs = 0;
    for clipped in &output.shapes {
        if let egui::Shape::Text(text) = &clipped.shape
            && text.galley.text() == paragraph
        {
            assert!(text.galley.rows.len() > 1);
            assert!(text.galley.size().x <= COLUMN + 1.);
            paragraphs += 1;
        }
    }
    assert_eq!(paragraphs, 2);

    let drag_start = egui::pos2(bottom.inner_rect.left() + 12., bottom.inner_rect.center().y);
    let drag_end = drag_start + vec2(0., 80.);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    render(vec![
        egui::Event::PointerMoved(drag_start),
        button(drag_start, true),
    ]);
    let (_, dragged) = render(vec![egui::Event::PointerMoved(drag_end)]);
    assert_eq!(dragged.state.offset, bottom.state.offset);
    render(vec![button(drag_end, false)]);

    let table_cell = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .find_map(|clipped| {
                if let egui::Shape::Text(text) = &clipped.shape
                    && text.galley.text() == cell.trim_end()
                {
                    Some((text.pos, clipped.clip_rect))
                } else {
                    None
                }
            })
            .expect("the long table cell should be rendered")
    };
    let (table_origin, table_clip) = table_cell(&output);
    let pointer = table_origin + vec2(15., 8.);
    assert!(table_clip.contains(pointer));
    assert!(table_clip.width() <= COLUMN + 2. * ctx.style().visuals.clip_rect_margin + 1.);
    let (_, scrolled) = render(vec![
        egui::Event::PointerMoved(pointer),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(-100., 0.),
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    assert_eq!(scrolled.state.offset.y, bottom.state.offset.y);
    let (output, _) = render(Vec::new());
    assert!(table_cell(&output).0.x < table_origin.x);

    let (_, scrolled) = render(vec![
        egui::Event::PointerMoved(pointer),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., 100.),
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    assert!(scrolled.state.offset.y < bottom.state.offset.y);
}

#[cfg(test)]
#[test]
fn expanded_work_panel_renders_thinking_markdown() {
    let ctx = egui::Context::default();
    setup(&ctx);
    ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
    let mut cache = egui_commonmark::CommonMarkCache::default();
    let mut files = files::FileViewer::default();
    let steps = [Step::thinking(
        "thought".into(),
        StepStatus::Complete,
        "**Checking files**",
    )];
    let output = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            render_work_steps(
                ui,
                &mut cache,
                &mut files,
                &steps,
                ReplyFileLinks::Local(Path::new("/tmp")),
            );
        });
    });
    let labels = output.shapes.iter().filter_map(|shape| {
        if let egui::Shape::Text(text) = &shape.shape {
            Some(text.galley.text())
        } else {
            None
        }
    });
    assert!(labels.clone().any(|text| text == "思考"));
    assert!(labels.clone().any(|text| text == "Checking files"));
    assert!(!labels.clone().any(|text| text.contains("**")));
}

#[test]
fn work_panel_preserves_manual_expansion_as_steps_grow_past_96() {
    let ctx = egui::Context::default();
    setup(&ctx);
    ctx.style_mut(|style| style.animation_time = 0.);
    let mut cache = egui_commonmark::CommonMarkCache::default();
    let mut files = files::FileViewer::default();
    let mut render = |work: &Work, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 460.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_reply(
                        ui,
                        &mut cache,
                        &mut files,
                        "",
                        work,
                        ReplyFileLinks::Local(Path::new("/tmp")),
                        None,
                    );
                });
            },
        )
    };
    let visible_text = |frame: &egui::FullOutput, label: &str| {
        frame.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                let center = text.visual_bounding_rect().center();
                clipped.clip_rect.contains(center).then_some(center)
            }
            _ => None,
        })
    };
    let click = |pos| {
        let mut events = vec![egui::Event::PointerMoved(pos)];
        events.extend([true, false].map(|pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }));
        events
    };
    let record = |work: &mut Work, index| {
        let text = format!("Command {index}");
        let mut step = Step::thinking(text.clone(), StepStatus::Running, &text);
        step.kind = StepKind::Command;
        step.text_offset = Some(0);
        work.record(step);
    };

    let mut work = Work::default();
    for index in 0..96 {
        record(&mut work, index);
    }
    let collapsed = render(&work, vec![]);
    assert!(visible_text(&collapsed, "Command 0").is_none());
    let header = visible_text(&collapsed, "正在运行命令").unwrap();
    render(&work, click(header));
    assert!(visible_text(&render(&work, vec![]), "Command 0").is_some());

    record(&mut work, 96);
    let still_open = render(&work, vec![]);
    assert!(visible_text(&still_open, "97 项").is_some());
    assert!(visible_text(&still_open, "Command 0").is_some());

    render(&work, click(header));
    record(&mut work, 97);
    let still_closed = render(&work, vec![]);
    assert!(visible_text(&still_closed, "98 项").is_some());
    assert!(visible_text(&still_closed, "Command 0").is_none());
}

#[test]
fn running_thinking_scrolls_to_latest_and_respects_reading_position() {
    let ctx = egui::Context::default();
    setup(&ctx);
    ctx.style_mut(|style| style.animation_time = 0.);
    let mut cache = egui_commonmark::CommonMarkCache::default();
    let mut files = files::FileViewer::default();
    let mut render = |text: &str, status, events| {
        let steps = [Step::thinking("thought".into(), status, text)];
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 460.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_work_steps(
                        ui,
                        &mut cache,
                        &mut files,
                        &steps,
                        ReplyFileLinks::Local(Path::new("/tmp")),
                    );
                });
            },
        )
    };
    let visible_text = |frame: &egui::FullOutput, label: &str| {
        frame.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text().trim_end() == label => {
                let center = text.visual_bounding_rect().center();
                clipped.clip_rect.contains(center).then_some(center)
            }
            _ => None,
        })
    };
    let jump = |frame: &egui::FullOutput| {
        frame.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Circle(circle) if circle.radius == 14. => Some(circle.center),
            _ => None,
        })
    };
    let click = |pos| {
        let mut events = vec![egui::Event::PointerMoved(pos)];
        events.extend([true, false].map(|pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }));
        events
    };
    let scroll_up = |pos| {
        let mut events = vec![egui::Event::PointerMoved(pos)];
        events.extend((0..25).map(|_| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., 6.),
            modifiers: egui::Modifiers::NONE,
        }));
        events
    };
    let running = StepStatus::Running;
    let text = "Earlier thought\n\n".repeat(22) + "Initial tail";
    let closed = render(&text, running, vec![]);
    let header = visible_text(&closed, "正在思考").unwrap();
    assert!(visible_text(&closed, "Initial tail").is_none());
    render(&text, running, click(header));
    let opened = render(&text, running, vec![]);
    assert!(visible_text(&opened, "Initial tail").is_some());
    assert!(jump(&opened).is_none());

    let text = text + "\n\n" + &"More thought\n\n".repeat(12) + "Streamed tail";
    render(&text, running, vec![]);
    let followed = render(&text, running, vec![]);
    let tail = visible_text(&followed, "Streamed tail").unwrap();
    assert!(jump(&followed).is_none());

    render(&text, running, scroll_up(tail));
    let text = text + "\n\n" + &"More details\n\n".repeat(12) + "New tail";
    let reading = render(&text, running, vec![]);
    assert!(visible_text(&reading, "New tail").is_none());
    render(&text, running, click(jump(&reading).unwrap()));
    let caught_up = render(&text, running, vec![]);
    assert!(visible_text(&caught_up, "New tail").is_some());
    assert!(jump(&caught_up).is_none());

    let text = text + "\n\n" + &"Finishing thought\n\n".repeat(12) + "Latest tail";
    render(&text, running, vec![]);
    let followed = render(&text, running, vec![]);
    let tail = visible_text(&followed, "Latest tail").unwrap();
    render(&text, running, scroll_up(tail));
    render(&text, running, click(header));
    assert!(jump(&render(&text, running, vec![])).is_none());
    render(&text, running, click(header));
    let reopened = render(&text, running, vec![]);
    let tail = visible_text(&reopened, "Latest tail").unwrap();
    assert!(jump(&reopened).is_none());
    render(&text, StepStatus::Complete, scroll_up(tail));
    let completed = render(&text, StepStatus::Complete, vec![]);
    assert!(visible_text(&completed, "Latest tail").is_none());
    assert!(jump(&completed).is_none());
}

#[test]
fn model_combobox_selects_in_inline_and_popup_panels() {
    use super::model_picker::{ModelPicker, ModelPickerChange, ModelPickerMode};

    let catalog = ModelCatalog {
        models: [("one", "Model One"), ("two", "Model Two")]
            .map(|(id, label)| crate::engine::Model {
                id: id.into(),
                label: label.into(),
                reasoning_efforts: vec![ReasoningChoice::from("high")],
                default_reasoning_effort: Some("high".into()),
                fast_mode: false,
                default_fast_mode: None,
            })
            .to_vec(),
        ..Default::default()
    };
    let text_positions = |frame: &egui::FullOutput, label: &str| {
        frame
            .shapes
            .iter()
            .filter_map(|clipped| {
                let egui::Shape::Text(text) = &clipped.shape else {
                    return None;
                };
                let bounds = text.visual_bounding_rect();
                (text.galley.text() == label && clipped.clip_rect.contains_rect(bounds))
                    .then_some(bounds.center())
            })
            .collect::<Vec<_>>()
    };
    let text_position = |frame: &egui::FullOutput, label: &str| {
        text_positions(frame, label).first().copied()
    };
    let click_at = |pos| {
        let mut events = vec![egui::Event::PointerMoved(pos)];
        events.extend([true, false].map(|pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }));
        events
    };
    let click_label = |frame: &egui::FullOutput, label: &str| {
        click_at(text_position(frame, label).unwrap_or_else(|| panic!("Missing label: {label}")))
    };

    for (mode, automatic, offset) in [
        (ModelPickerMode::DefaultSession, Some("自动选择"), 50.),
        (
            ModelPickerMode::Conversation {
                show_effort_text: true,
            },
            None,
            490.,
        ),
        (ModelPickerMode::ScheduledTask, Some("默认模型"), 390.),
    ] {
        let inline = matches!(mode, ModelPickerMode::DefaultSession);
        let size = if inline {
            vec2(392., 548.)
        } else {
            vec2(800., 600.)
        };
        let scroll_offset = std::cell::Cell::new(0.);
        let inline_height = std::cell::Cell::new(0.);
        let ctx = egui::Context::default();
        setup(&ctx);
        let logo_ids = Provider::ALL.map(|provider| provider_logo_texture(&ctx, provider).id());
        let logo_indices = |frame: &egui::FullOutput| {
            let mut counts = [0; Provider::ALL.len()];
            for clipped in ctx.tessellate(frame.shapes.clone(), frame.pixels_per_point) {
                if let egui::epaint::Primitive::Mesh(mesh) = clipped.primitive
                    && let Some(index) = logo_ids.iter().position(|id| *id == mesh.texture_id)
                {
                    counts[index] += mesh.indices.len();
                }
            }
            counts
        };
        let mut selected = "one".to_owned();
        let mut provider = Provider::Codex;
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let mut show_picker = |ui: &mut Ui| {
                            ui.add_space(offset);
                            let result = ModelPicker {
                                provider,
                                available_providers: &Provider::ALL,
                                catalog: Some(&catalog),
                                catalog_entry: None,
                                model: (provider == Provider::Codex).then_some(selected.as_str()),
                                reasoning_effort: Some("high"),
                                fast_mode: None,
                                needs_reselect: None,
                                mode,
                            }
                            .show(ui);
                            match result.change {
                                Some(ModelPickerChange::Model {
                                    id,
                                    retained_effort,
                                }) => {
                                    selected = id.expect("Expected an explicit model");
                                    assert_eq!(retained_effort.as_deref(), Some("high"));
                                }
                                Some(ModelPickerChange::Provider(next)) => provider = next,
                                _ => {}
                            }
                        };
                        if inline {
                            egui::ScrollArea::vertical()
                                .vertical_scroll_offset(scroll_offset.get())
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let panel = ui.scope(|ui| {
                                        ui.set_max_height(120.);
                                        show_picker(ui);
                                    });
                                    inline_height.set(panel.response.rect.height());
                                    ui.add_space(540.);
                                });
                        } else {
                            show_picker(ui);
                        }
                    });
                },
            )
        };

        let frame = draw(vec![]);
        let frame = if inline {
            assert!(text_position(&frame, "引擎默认配置").is_some());
            assert!(text_position(&frame, "Codex · Model One · high").is_none());
            for provider in Provider::ALL {
                assert!(
                    text_position(&frame, provider.label()).is_some(),
                    "{} should be visible in the inline panel",
                    provider.label(),
                );
            }
            frame
        } else {
            assert_eq!(logo_indices(&frame), [0; Provider::ALL.len()]);
            let _ = draw(click_label(&frame, "Model One · high"));
            draw(vec![])
        };
        let engine_logo_indices = logo_indices(&frame);
        assert!(engine_logo_indices.iter().all(|count| *count > 0));
        // In floating panels the trigger also shows the selected model without effort.
        let model_position = *text_positions(&frame, "Model One")
            .last()
            .expect("model dropdown");
        let _ = draw(click_at(model_position));
        let frame = draw(vec![]);
        assert_eq!(logo_indices(&frame), engine_logo_indices);
        assert!(text_positions(&frame, "Model One").contains(&model_position));
        assert_eq!(
            text_position(&frame, "自动选择").is_some(),
            automatic == Some("自动选择")
        );
        assert_eq!(
            text_position(&frame, "默认模型").is_some(),
            automatic == Some("默认模型")
        );
        assert!(
            text_position(&frame, "Model Two").is_some(),
            "dropdown clipped at offset {offset}"
        );
        let _ = draw(click_label(&frame, "Model Two"));
        let frame = draw(vec![]);
        assert!(text_position(&frame, "Model Two").is_some());
        assert!(text_position(&frame, "Model One").is_none());
        if inline {
            let height_with_effort = inline_height.get();
            let _ = draw(click_label(&frame, Provider::Grok.label()));
            let frame = draw(vec![]);
            assert!(text_position(&frame, "引擎默认配置").is_some());
            assert!(text_position(&frame, "自动选择").is_some());
            assert!((inline_height.get() - height_with_effort).abs() <= 1.);
            let _ = draw(click_label(&frame, Provider::Codex.label()));
            let frame = draw(vec![]);
            assert!(text_position(&frame, "Model Two").is_some());

            let _ = draw(click_label(&frame, "Model Two"));
            let frame = draw(vec![]);
            assert!(text_position(&frame, "Model One").is_some());
            scroll_offset.set(400.);
            let frame = draw(vec![]);
            assert!(text_position(&frame, "Model One").is_none());
            scroll_offset.set(0.);
            let frame = draw(vec![]);
            assert!(text_position(&frame, "Model Two").is_some());
            assert!(text_position(&frame, "Model One").is_none());
        } else {
            let _ = draw(click_label(&frame, "Model Two"));
            let frame = draw(vec![]);
            assert!(text_position(&frame, "Model Two").is_none());
            assert!(text_position(&frame, "Model Two · high").is_some());
            assert_eq!(logo_indices(&frame), [0; Provider::ALL.len()]);
        }
    }
}

#[test]
fn routing_dropdown_lists_all_saved_groups() {
    use crate::routing::{RoutingConfig, RoutingGroup, SessionRoutingMode};

    let ctx = egui::Context::default();
    setup(&ctx);
    let names = ["GPT省Token路由", "Claude 开发路由", "GPT 开发路由"];
    let config = RoutingConfig {
        groups: names
            .iter()
            .enumerate()
            .map(|(index, name)| RoutingGroup {
                id: format!("group-{}", index + 1),
                name: (*name).into(),
                ..RoutingGroup::default()
            })
            .collect(),
        ..RoutingConfig::default()
    };
    let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800., 600.)));
    let mut open = true;
    let mut chosen = None;
    let mut draw = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect,
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.add_space(500.);
                    ui.allocate_ui(vec2(300., 32.), |ui| {
                        let id = ui.make_persistent_id("test-routing-dropdown");
                        chosen = routing_group_dropdown(
                            ui,
                            id,
                            &mut open,
                            &config,
                            SessionRoutingMode::Inherit,
                            None,
                        );
                    });
                });
            },
        )
    };
    let _ = draw(vec![]);
    let frame = draw(vec![]);
    let text_rect = |label: &str| {
        frame.shapes.iter().find_map(|clipped| {
            let egui::Shape::Text(text) = &clipped.shape else {
                return None;
            };
            let rect = text.visual_bounding_rect();
            (text.galley.text() == label && clipped.clip_rect.contains_rect(rect)).then_some(rect)
        })
    };
    let group_rects = names.map(|name| {
        let label = format!("{name}（0 条规则）");
        text_rect(&label).unwrap_or_else(|| panic!("missing routing option: {label}"))
    });
    assert!(group_rects[2].bottom() < 500., "the menu should open above the trigger");
    let pos = group_rects[2].center();
    let mut events = vec![egui::Event::PointerMoved(pos)];
    events.extend([true, false].map(|pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }));
    let _ = draw(events);
    assert_eq!(
        chosen,
        Some((SessionRoutingMode::Group, Some("group-3".into())))
    );
    assert!(!open);
}

#[test]
fn effort_wave_follows_pointer_on_home_and_stays_ambient_in_conversation() {
    let bounds = Rect::from_min_size(egui::pos2(240., 44.), vec2(1000., 700.));
    let mut home = EffortWaveState::default();
    let mut time = 10.0;
    let pointer_right = egui::pos2(bounds.left() + 820., bounds.top() + 560.);

    // Hover on the home page for ~1.2s so follow weight and pointer tracking engage.
    for _ in 0..75 {
        home.step(time, true, true, Some(pointer_right), bounds);
        time += 0.016;
    }
    assert!(home.follow_weight() > 0.95);
    assert!((home.smooth_x() - 0.82).abs() < 0.02);

    let (crests, opacity_scales) = home.sample_columns(time);
    let peak_col = crests
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(col, _)| col)
        .unwrap();
    let peak_x = peak_col as f32 / EFFORT_WAVE_COLUMNS as f32;
    assert!(
        (peak_x - 0.82).abs() < 0.08,
        "expected peak near cursor x=0.82, got {peak_x}"
    );
    assert!(crests.iter().all(|&c| c > 0. && c < 1.));
    assert!(opacity_scales[peak_col] > 1.0);

    // Move pointer to the left side on the home page and verify the peak glides left.
    let pointer_left = egui::pos2(bounds.left() + 180., bounds.top() + 520.);
    for _ in 0..50 {
        home.step(time, true, true, Some(pointer_left), bounds);
        time += 0.016;
    }
    let (crests_left, _) = home.sample_columns(time);
    let peak_left = crests_left
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(col, _)| col as f32 / EFFORT_WAVE_COLUMNS as f32)
        .unwrap();
    assert!(
        (peak_left - 0.18).abs() < 0.08,
        "expected peak near cursor x=0.18, got {peak_left}"
    );

    // In an existing conversation, pointer movement has zero effect and stays identical to ambient.
    let mut chat = EffortWaveState::default();
    let mut chat_time = 10.0;
    for _ in 0..50 {
        assert!(!chat.step(chat_time, true, false, Some(pointer_right), bounds));
        chat_time += 0.016;
    }
    assert_eq!(chat.follow_weight(), 0.);
    assert_eq!(chat.height_scale(), 1.);
    let ambient = EffortWaveState::default();
    assert_eq!(chat.sample_columns(chat_time), ambient.sample_columns(chat_time));
}

#[test]
fn effort_wave_slowly_releases_when_starting_conversation() {
    let bounds = Rect::from_min_size(egui::pos2(240., 44.), vec2(1000., 700.));
    let mut wave = EffortWaveState::default();
    let mut time = 5.0;
    let start_pos = egui::pos2(bounds.left() + 250., bounds.top() + 500.);

    for _ in 0..80 {
        wave.step(time, true, true, Some(start_pos), bounds);
        time += 0.016;
    }
    let before_start = wave.follow_weight();
    assert!(before_start > 0.97);

    // Transition from home to active conversation while moving the pointer far away.
    let moved_pos = egui::pos2(bounds.left() + 850., bounds.top() + 300.);
    let settling = wave.step(time, true, false, Some(moved_pos), bounds);
    assert!(settling);
    let after_one_frame = wave.follow_weight();
    assert!(
        after_one_frame > 0.90,
        "release should be gradual, not an abrupt snap: {after_one_frame}"
    );

    // After ~0.6s the wave is still gracefully releasing (well between 0.25 and 0.75).
    for _ in 0..38 {
        time += 0.016;
        wave.step(time, true, false, Some(moved_pos), bounds);
    }
    let mid_release = wave.follow_weight();
    assert!(
        (0.25..0.75).contains(&mid_release),
        "expected gradual mid-release weight, got {mid_release}"
    );

    // After ~5s total, it settles cleanly back to 0 (identical to ambient).
    for _ in 0..300 {
        time += 0.016;
        wave.step(time, true, false, Some(moved_pos), bounds);
    }
    assert_eq!(wave.follow_weight(), 0.);
    let ambient = EffortWaveState::default();
    assert_eq!(wave.sample_columns(time), ambient.sample_columns(time));
}

#[test]
fn effort_wave_respects_reduced_motion() {
    let bounds = Rect::from_min_size(egui::pos2(0., 0.), vec2(800., 600.));
    let mut wave = EffortWaveState::default();
    let pointer = egui::pos2(600., 500.);
    assert!(!wave.step(1.0, false, true, Some(pointer), bounds));
    assert!(!wave.step(1.5, false, true, Some(pointer), bounds));
    assert_eq!(wave.follow_weight(), 0.);
}

#[test]
fn effort_wave_reduced_motion_disables_physics_ripples_and_color_flow() {
    let bounds = Rect::from_min_size(egui::pos2(0., 0.), vec2(800., 600.));
    let mut wave = EffortWaveState::default();
    wave.trigger_ripple(0.5, 1.0);
    wave.set_palette(0.0, 4);
    let pointer = egui::pos2(600., 500.);
    assert!(!wave.step(1.0, false, true, Some(pointer), bounds));
    assert_eq!(wave.wave_energy(), 0.);
    assert_eq!(wave.surge(), 0.);
    assert_eq!(wave.palette_index(), 4);
    assert!(!wave.palette_transitioning(1.0));
    let (crests, _) = wave.sample_columns(0.0);
    assert!(crests.iter().all(|&c| c > 0. && c < 1.));
}

#[test]
fn effort_wave_typing_is_bounded_under_the_prompt_and_fades_in_half_a_second() {
    let bounds = Rect::from_min_size(egui::pos2(100., 40.), vec2(1000., 700.));
    let prompt = Rect::from_min_size(egui::pos2(225., 600.), vec2(500., 60.));
    let pointer = Some(egui::pos2(800., 510.));
    let view = View::new(Provider::Codex);
    let mut wave = EffortWaveState::default();
    wave.step(0.0, true, view.is_new(), pointer, bounds);
    wave.set_prompt_rect(prompt);
    let mut resting = wave.clone();
    let center = EFFORT_WAVE_COLUMNS * 3 / 8;
    let mut peak = 0.;
    let mut time = 0.;

    for _ in 0..120 {
        assert!(wave.trigger_typing_pulse(&view, time, 1.0));
        let frame = time + 0.0625;
        assert!(wave.step(frame, true, view.is_new(), pointer, bounds));
        resting.step(frame, true, view.is_new(), pointer, bounds);
        let crests = wave.sample_columns(frame).0;
        let ambient = resting.sample_columns(frame).0;
        peak = crests[center] - ambient[center];
        assert!((0.0..=0.0321).contains(&peak), "typing crest rose by {peak}");
        assert_eq!(crests[0], ambient[0]);
        assert_eq!(crests[EFFORT_WAVE_COLUMNS], ambient[EFFORT_WAVE_COLUMNS]);
        time = frame;
    }
    assert!(peak > 0.030);

    let fading = time + 0.25;
    let fading_height =
        wave.sample_columns(fading).0[center] - resting.sample_columns(fading).0[center];
    assert!(fading_height > 0. && fading_height < peak);
    let settled = time + 0.50;
    assert!(!wave.step(settled, true, view.is_new(), pointer, bounds));
    resting.step(settled, true, view.is_new(), pointer, bounds);
    assert_eq!(
        wave.sample_columns(settled),
        resting.sample_columns(settled)
    );
    assert_eq!(wave.follow_weight(), 1.);

    assert!(wave.trigger_typing_pulse(&view, settled, -0.35));
    let deletion = settled + 0.055;
    let dip = wave.sample_columns(deletion).0[center] - resting.sample_columns(deletion).0[center];
    assert!(
        (-0.009..-0.003).contains(&dip),
        "deletion should cause a small dip, got {dip}"
    );
}

#[test]
fn effort_wave_composer_pulses_require_home_and_motion() {
    let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(1000., 700.));
    let prompt = Rect::from_min_size(egui::pos2(200., 580.), vec2(600., 80.));
    let mut wave = EffortWaveState::default();
    let mut view = View::new(Provider::Codex);
    view.id = Some("existing conversation".into());
    wave.step(1.0, true, view.is_new(), None, bounds);
    wave.set_prompt_rect(prompt);
    assert!(!wave.trigger_typing_pulse(&view, 1.0, 1.0));
    assert!(!wave.trigger_launch_pulse(&view, 1.0));
    let ambient = EffortWaveState::default();
    assert_eq!(wave.sample_columns(1.18), ambient.sample_columns(1.18));

    let view = View::new(Provider::Codex);
    wave.step(2.0, false, view.is_new(), None, bounds);
    wave.set_prompt_rect(prompt);
    assert!(!wave.trigger_typing_pulse(&view, 2.0, 1.0));
    assert!(!wave.trigger_launch_pulse(&view, 2.0));
    assert_eq!(wave.sample_columns(2.18), ambient.sample_columns(2.18));

    wave.step(3.0, true, view.is_new(), None, bounds);
    wave.set_prompt_rect(prompt);
    assert!(wave.trigger_typing_pulse(&view, 3.0, 1.0));
    assert!(wave.trigger_launch_pulse(&view, 3.05));
    assert!(!wave.step(3.1, false, false, None, bounds));
    assert_eq!(wave.sample_columns(3.18), ambient.sample_columns(3.18));
}

#[test]
fn effort_wave_first_submission_gathers_and_spreads_during_follow_release() {
    let bounds = Rect::from_min_size(egui::pos2(100., 40.), vec2(1000., 700.));
    let prompt = Rect::from_min_size(egui::pos2(225., 600.), vec2(500., 60.));
    let pointer = Some(egui::pos2(800., 510.));
    let mut view = View::new(Provider::Codex);
    let mut wave = EffortWaveState::default();
    for frame in 0..80 {
        wave.step(frame as f64 * 0.016, true, view.is_new(), pointer, bounds);
    }
    wave.set_prompt_rect(prompt);
    let mut releasing = wave.clone();
    let start = 1.28;
    assert!(wave.trigger_launch_pulse(&view, start));
    view.local_id = Some(uuid::Uuid::new_v4());
    assert!(!wave.trigger_launch_pulse(&view, start + 0.01));

    let center = EFFORT_WAVE_COLUMNS * 3 / 8;
    let wings = [center - 9, center + 9];
    let difference = |wave: &EffortWaveState, releasing: &EffortWaveState, time, column: usize| {
        wave.sample_columns(time).0[column] - releasing.sample_columns(time).0[column]
    };
    for (age, minimum, maximum) in [(0.0, 0., 0.001), (0.09, 0.04, 0.06), (0.18, 0.10, 0.11)] {
        let time = start + age;
        assert!(wave.step(time, true, view.is_new(), pointer, bounds));
        releasing.step(time, true, view.is_new(), pointer, bounds);
        let lift = difference(&wave, &releasing, time, center);
        assert!(
            (minimum..=maximum).contains(&lift),
            "launch lift at {age}s was {lift}"
        );
    }
    let spread = start + 0.45;
    wave.step(spread, true, view.is_new(), pointer, bounds);
    releasing.step(spread, true, view.is_new(), pointer, bounds);
    assert!(difference(&wave, &releasing, spread, center) < 0.01);
    for column in wings {
        assert!(difference(&wave, &releasing, spread, column) > 0.06);
    }
    assert!((0.0..1.0).contains(&wave.follow_weight()));
    assert_eq!(wave.follow_weight(), releasing.follow_weight());

    let end = start + 1.09;
    wave.step(end, true, view.is_new(), pointer, bounds);
    releasing.step(end, true, view.is_new(), pointer, bounds);
    assert_eq!(wave.sample_columns(end), releasing.sample_columns(end));
}

#[test]
fn effort_wave_typing_uses_committed_edits() {
    use egui::{Event, ImeEvent, Key, Modifiers};

    let key = |key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(
        typing_pulse_intensity(&[Event::Text("a".into())], false),
        Some(1.)
    );
    assert_eq!(
        typing_pulse_intensity(&[key(Key::Backspace)], false),
        Some(-0.35)
    );
    assert_eq!(typing_pulse_intensity(&[key(Key::ArrowLeft)], false), None);
    assert_eq!(typing_pulse_intensity(&[], false), None);
    assert_eq!(typing_pulse_intensity(&[key(Key::Backspace)], true), None);
    for text in ["nihao", ""] {
        assert_eq!(
            typing_pulse_intensity(&[Event::Ime(ImeEvent::Preedit(text.into()))], false),
            None
        );
    }
    assert_eq!(
        typing_pulse_intensity(&[Event::Ime(ImeEvent::Commit("你好".into()))], true),
        Some(1.)
    );
}

#[test]
fn effort_wave_ripple_spreads_outward_and_decays() {
    let bounds = Rect::from_min_size(egui::pos2(0., 0.), vec2(1000., 700.));
    let mut wave = EffortWaveState::default();
    wave.trigger_ripple(0.5, 1.0);
    let energy0 = wave.wave_energy();
    assert!(energy0 > 0., "a ripple should inject water energy");
    let center = EFFORT_WAVE_COLUMNS / 2;
    assert!(wave.heights()[center] > 0.05, "the crest should start raised at the center");
    assert!(
        wave.heights()[center - 4].abs() < 0.02 && wave.heights()[center + 4].abs() < 0.02,
        "the ripple should start localized"
    );

    let mut time = 0.0;
    for _ in 0..20 {
        wave.step(time, true, true, None, bounds);
        time += 0.016;
    }
    assert!(wave.wave_energy() < energy0, "damping should reduce the ripple energy");
    assert!(
        wave.heights()[center - 3].abs() > 0.005 || wave.heights()[center + 3].abs() > 0.005,
        "the ripple should propagate to neighbouring columns"
    );
}

#[test]
fn effort_wave_ripple_reaches_and_reflects_at_edges() {
    let bounds = Rect::from_min_size(egui::pos2(0., 0.), vec2(1000., 700.));
    let mut wave = EffortWaveState::default();
    wave.trigger_ripple(0.15, 1.0);
    assert!(wave.heights()[0].abs() < 0.002, "the left edge should start calm");

    let mut time = 0.0;
    let mut edge_excited = false;
    for _ in 0..45 {
        wave.step(time, true, true, None, bounds);
        time += 0.016;
        if wave.heights()[0].abs() > 0.002 {
            edge_excited = true;
        }
    }
    assert!(edge_excited, "the ripple should reach the left edge");
    assert!(wave.wave_energy() > 0., "energy should persist through the reflection");
}

#[test]
fn effort_wave_energy_decays_to_rest() {
    let bounds = Rect::from_min_size(egui::pos2(0., 0.), vec2(1000., 700.));
    let mut wave = EffortWaveState::default();
    wave.trigger_ripple(0.5, 1.0);
    let mut time = 0.0;
    for _ in 0..600 {
        wave.step(time, true, true, None, bounds);
        time += 0.016;
    }
    assert!(wave.wave_energy() < 0.0004, "the water should settle back to rest");
    assert!(
        !wave.step(time, true, true, None, bounds),
        "a settled wave should stop requesting fast repaints"
    );
}

#[test]
fn effort_wave_palette_sweeps_softly_and_surges_on_raise() {
    let mut wave = EffortWaveState::default();
    wave.set_palette(0.0, 0);
    assert_eq!(wave.column_color(0.0, 0.0), EFFORT_PALETTES[0][1]);

    let start = 1.0;
    wave.set_palette(start, 4);
    assert!(wave.palette_transitioning(start));
    assert!(wave.surge() > 0., "raising effort should add a surge pulse");

    let mid = start + 0.25;
    assert!(wave.palette_transitioning(mid));
    assert_eq!(wave.column_color(mid, 0.02), EFFORT_PALETTES[4][1]);
    assert_eq!(wave.column_color(mid, 0.98), EFFORT_PALETTES[0][1]);

    let end = start + 0.6;
    assert!(!wave.palette_transitioning(end));
    assert_eq!(wave.column_color(end, 0.5), EFFORT_PALETTES[4][1]);

    // Lowering effort is gentler than raising it.
    let mut up = EffortWaveState::default();
    up.snap_palette(0);
    up.set_palette(0.0, 4);
    let mut down = EffortWaveState::default();
    down.snap_palette(4);
    down.set_palette(0.0, 0);
    assert!(down.surge() < up.surge(), "lowering should pulse more gently than raising");

    // First palette sync on startup should snap silently without a false transition or surge.
    let mut initial = EffortWaveState::default();
    initial.set_palette(2.0, 3);
    assert!(!initial.palette_transitioning(2.0));
    assert_eq!(initial.surge(), 0.);
    assert_eq!(initial.column_color(2.0, 0.5), EFFORT_PALETTES[3][1]);

    // Near the end of the sweep, the rightmost edge should blend smoothly instead of snapping.
    let mut edge = EffortWaveState::default();
    edge.snap_palette(0);
    edge.set_palette(10.0, 4);
    assert_ne!(
        edge.column_color(10.52, 1.0),
        EFFORT_PALETTES[0][1],
        "rightmost column should already be blending near the end of the sweep"
    );
}

#[test]
fn effort_wave_crests_always_stay_below_top() {
    let bounds = Rect::from_min_size(egui::pos2(0., 0.), vec2(1000., 700.));
    let mut wave = EffortWaveState::default();
    let pointer = egui::pos2(820., 560.);
    let mut time = 10.0;
    for _ in 0..80 {
        wave.step(time, true, true, Some(pointer), bounds);
        time += 0.016;
    }
    wave.trigger_ripple(0.8, 1.0);
    wave.set_prompt_rect(Rect::from_min_size(egui::pos2(100., 580.), vec2(400., 80.)));
    assert!(wave.trigger_launch_pulse(&View::new(Provider::Codex), time));
    wave.set_palette(time, 6);
    for _ in 0..120 {
        wave.step(time, true, true, Some(pointer), bounds);
        time += 0.016;
        let (crests, _) = wave.sample_columns(time);
        assert!(
            crests.iter().all(|&c| c > 0. && c < 1.),
            "crest must stay strictly inside (0, 1), got {crests:?}"
        );
    }
}

#[test]
fn effort_wave_crest_y_stays_within_the_wave_bounds() {
    let bounds = Rect::from_min_size(egui::pos2(100., 200.), vec2(900., 600.));
    let mut wave = EffortWaveState::default();
    let mut time = 0.0;
    for _ in 0..10 {
        wave.step(time, true, true, Some(egui::pos2(400., 500.)), bounds);
        time += 0.016;
    }
    for norm_x in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let y = wave.crest_y_at(norm_x, bounds);
        assert!(y < bounds.bottom(), "crest y {y} should sit above the bottom edge");
        assert!(y >= bounds.bottom() - 300., "crest y {y} should stay inside the wave band");
    }
}

#[test]
fn new_session_project_name_appears_centered_below_the_greeting() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let home = HomePlayground::new(0);
    let greeting = "想让什么跑起来？";
    let project = "订单系统";
    let draw = |project_name| {
        ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.vertical_centered(|ui| home.show_greeting(ui, 0., greeting, project_name));
            });
        })
    };
    let text_position = |output: &egui::FullOutput, label| {
        output.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos),
            _ => None,
        })
    };

    let output = draw(Some(project));
    let title = text_position(&output, greeting).unwrap();
    let subtitle = text_position(&output, project).unwrap();
    assert_eq!(subtitle.x, title.x);
    assert!(subtitle.y > title.y);
    assert!(text_position(&draw(None), project).is_none());
}

#[test]
fn home_logo_click_advances_the_existing_greeting_cycle() {
    let mut view = View::new(Provider::Codex);
    let mut next = 0;
    let first = view.welcome_greeting(&mut next);
    let mut home = HomePlayground::new(0);
    home.set_home(Some(1));
    home.set_motion(true);
    let mut greetings = BTreeSet::from([first]);
    for click in 1..20 {
        home.click(
            &mut view,
            &mut next,
            f64::from(click),
            egui::pos2(200., 150.),
            true,
        );
        assert!(greetings.insert(view.welcome_greeting(&mut next)));
    }
    home.click(&mut view, &mut next, 20., egui::pos2(200., 150.), true);
    assert_eq!(view.welcome_greeting(&mut next), first);
    assert_eq!(home.score(20.), None);
}

fn click_home_logo(home: &mut HomePlayground, start: f64, count: u8, gap: f64) {
    let mut view = View::new(Provider::Codex);
    let mut next = 0;
    for index in 0..count {
        home.click(
            &mut view,
            &mut next,
            start + f64::from(index) * gap,
            egui::pos2(200., 150.),
            true,
        );
    }
}

#[test]
fn home_logo_drops_touch_the_wave_before_triggering_ripples() {
    let mut home = HomePlayground::new(0);
    let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(400., 480.));
    let mut wave = EffortWaveState::default();
    home.set_home(Some(1));
    home.set_motion(true);
    click_home_logo(&mut home, 0., 1, 0.);
    let mut hit = false;
    for frame in 0..120 {
        let time = f64::from(frame) / 60.;
        wave.step(time, true, true, None, bounds);
        home.advance(
            time,
            &mut home_playground::Water::new(bounds, 360., None, Some(&mut wave)),
        );
        if time < 0.3 {
            assert_eq!(wave.wave_energy(), 0.);
        }
        hit |= wave.wave_energy() > 0.;
    }
    assert!(hit);
}

#[test]
fn wave_catch_requires_five_quick_clicks_on_one_home_view() {
    let mut home = HomePlayground::new(0);
    home.set_home(Some(1));
    home.set_motion(true);
    click_home_logo(&mut home, 0., 5, 0.71);
    assert_eq!(home.score(3.), None);
    click_home_logo(&mut home, 5., 4, 0.5);
    assert_eq!(home.score(6.5), None);
    home.set_home(Some(2));
    click_home_logo(&mut home, 7., 1, 0.);
    assert_eq!(home.score(7.), None);
    click_home_logo(&mut home, 7.5, 4, 0.5);
    assert_eq!(home.score(9.).map(|(count, _)| count), Some(0));

    let mut home = HomePlayground::new(0);
    home.set_home(Some(1));
    home.set_motion(true);
    click_home_logo(&mut home, 0., 5, 0.7);
    assert_eq!(home.score(2.8).map(|(count, _)| count), Some(0));
}

#[test]
fn wave_catch_scores_at_the_crest_and_a_missed_orb_fades_to_zero() {
    let mut home = HomePlayground::new(0);
    let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(400., 480.));
    let mut wave = EffortWaveState::default();
    home.set_home(Some(1));
    home.set_motion(true);
    click_home_logo(&mut home, 0., 5, 0.4);
    let mut time = 2.;
    for _ in 0..360 {
        let pointer = Some(egui::pos2(200., 360.));
        wave.step(time, true, true, pointer, bounds);
        home.advance(
            time,
            &mut home_playground::Water::new(bounds, 360., pointer, Some(&mut wave)),
        );
        if home.best() == 1 {
            break;
        }
        time += 1. / 60.;
    }
    assert_eq!(home.score(time).map(|(count, _)| count), Some(1));
    assert!(wave.wave_energy() > 0.);
    let mut faded = false;
    for _ in 0..360 {
        time += 1. / 60.;
        let pointer = Some(egui::pos2(12., 360.));
        wave.step(time, true, true, pointer, bounds);
        home.advance(
            time,
            &mut home_playground::Water::new(bounds, 360., pointer, Some(&mut wave)),
        );
        let (count, opacity) = home.score(time).unwrap();
        faded |= count == 1 && opacity < 0.76;
        if count == 0 {
            break;
        }
    }
    assert!(faded);
    assert_eq!(home.score(time).map(|(count, _)| count), Some(0));
    assert_eq!(home.best(), 1);
}

#[test]
fn wave_catch_exits_for_composer_input_navigation_and_escape() {
    let mut home = HomePlayground::new(0);
    home.set_motion(true);
    home.set_home(Some(1));
    click_home_logo(&mut home, 0., 5, 0.4);
    home.observe_edit(false, false);
    assert!(home.score(2.).is_some());
    home.observe_edit(true, false);
    assert_eq!(home.score(2.), None);

    click_home_logo(&mut home, 3., 5, 0.4);
    assert!(home.score(5.).is_some());
    home.set_home(None);
    assert_eq!(home.score(5.), None);

    home.set_home(Some(2));
    click_home_logo(&mut home, 6., 5, 0.4);
    assert!(home.score(8.).is_some());
    let ctx = egui::Context::default();
    let _ = ctx.run(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ctx| {
            home.observe_input(ctx);
            assert!(ctx.input(|input| input.key_pressed(egui::Key::Escape)));
        },
    );
    assert_eq!(home.score(8.), None);
    assert!(home.has_effects(), "leaving a game disperses its particles");
}

#[test]
fn home_playground_reduced_motion_keeps_greeting_clicks_quiet() {
    let mut home = HomePlayground::new(6);
    let mut view = View::new(Provider::Codex);
    let mut next = 0;
    let original = view.welcome_greeting(&mut next);
    home.set_home(Some(1));
    home.set_motion(true);
    click_home_logo(&mut home, 0., 5, 0.4);
    assert!(home.score(2.).is_some());

    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.);
    home.set_motion(effort_wave::motion_allowed(&ctx));
    assert!(!home.has_effects());
    for index in 0..5 {
        home.click(
            &mut view,
            &mut next,
            3. + f64::from(index) * 0.4,
            egui::pos2(200., 150.),
            true,
        );
    }
    assert_ne!(view.welcome_greeting(&mut next), original);
    assert_eq!(next, 6);
    assert_eq!(home.score(5.), None);
    assert!(!home.has_effects());
    assert_eq!(home.best(), 6);
}

#[test]
fn thinking_fidget_activates_only_during_waiting_or_thinking_phase() {
    use super::thinking_fidget::{STARDUST_COUNT, is_thinking_waiting};
    use crate::desktop::view_state::{ConversationTab, View};

    assert!((12..=18).contains(&STARDUST_COUNT));

    // Home page: inactive.
    let home = View::new(Provider::Codex);
    assert!(!is_thinking_waiting(&home, false));

    // Finished static conversation: inactive.
    let mut finished = View::new(Provider::Codex);
    finished.id = Some("conv-1".into());
    assert!(!is_thinking_waiting(&finished, false));

    let make_snapshot = |status: &str, output: &str| -> Snapshot {
        serde_json::from_value(serde_json::json!({
            "id": "run-1",
            "provider": "codex",
            "title": "Test",
            "status": status,
            "prompt": "hello",
            "output": output,
            "images": [],
            "activity": "正在思考",
        }))
        .expect("snapshot json")
    };

    // Static conversation with completed snapshot: inactive.
    finished.snapshot = Some(make_snapshot("complete", "All done."));
    assert!(!is_thinking_waiting(&finished, false));

    // Running task awaiting first snapshot: active.
    let mut running = View::new(Provider::Codex);
    running.id = Some("conv-2".into());
    running.run = Some("run-1".into());
    assert!(is_thinking_waiting(&running, false));

    // Running task in thinking step with empty output: active.
    let mut thinking_snap = make_snapshot("running", "");
    thinking_snap.work.steps.push(Step::thinking(
        "think-1".into(),
        StepStatus::Running,
        "Analyzing requirements...",
    ));
    running.snapshot = Some(thinking_snap);
    assert!(is_thinking_waiting(&running, false));

    // Running task streaming main body text (thinking finished): inactive.
    let mut streaming_snap = make_snapshot("running", "Here is the solution:\n");
    streaming_snap.work.steps.push(Step::thinking(
        "think-1".into(),
        StepStatus::Complete,
        "Done thinking.",
    ));
    running.snapshot = Some(streaming_snap);
    assert!(!is_thinking_waiting(&running, false));

    // Running task waiting on a tool step even after partial text: active.
    let mut tool_snap = make_snapshot("running", "Checking files...");
    tool_snap.work.steps.push(Step {
        id: "tool-1".into(),
        kind: StepKind::Tool,
        status: StepStatus::Running,
        after: None,
        text_offset: Some(17),
        text: "read_file".into(),
        exit_code: None,
        operation: None,
    });
    running.snapshot = Some(tool_snap);
    assert!(is_thinking_waiting(&running, false));

    // Cancelled / stopping run: inactive.
    running.stopping = true;
    assert!(!is_thinking_waiting(&running, false));
    running.stopping = false;

    // Routing-only view (chat pane hidden): inactive.
    running.snapshot = Some(make_snapshot("running", ""));
    running.conversation_tabs.active = ConversationTab::Routing;
    running.conversation_tabs.routing_side = None;
    assert!(!is_thinking_waiting(&running, true));
}

#[test]
fn thinking_fidget_pointer_hover_and_gather_affect_particles() {
    use super::thinking_fidget::{FidgetPointerInput, stardust_band_rect};

    let chat_rect = Rect::from_min_size(egui::pos2(240., 44.), vec2(900., 560.));
    let band = stardust_band_rect(chat_rect, chat_rect.bottom()).expect("valid stardust band");

    let mut ambient = ThinkingFidgetState::default();
    let mut interactive = ThinkingFidgetState::default();
    let mut time = 1.0;

    for _ in 0..45 {
        ambient.step(time, true, true, band, chat_rect, FidgetPointerInput::default());
        interactive.step(
            time,
            true,
            true,
            band,
            chat_rect,
            FidgetPointerInput::default(),
        );
        time += 0.016;
    }
    assert!(interactive.visibility() > 0.7);

    // Sweep pointer across the center of the stardust band.
    for step_idx in 0..18 {
        let px = band.left() + band.width() * (0.30 + step_idx as f32 * 0.025);
        let py = band.center().y;
        let ptr = FidgetPointerInput {
            pos: Some(egui::pos2(px, py)),
            ..Default::default()
        };
        ambient.step(time, true, true, band, chat_rect, FidgetPointerInput::default());
        interactive.step(time, true, true, band, chat_rect, ptr);
        time += 0.016;
    }

    let max_speed = interactive
        .particles()
        .iter()
        .map(|p| p.velocity().length())
        .fold(0.0f32, f32::max);
    let max_delta = interactive
        .particles()
        .iter()
        .zip(ambient.particles().iter())
        .map(|(a, b)| (a.offset() - b.offset()).length())
        .fold(0.0f32, f32::max);
    assert!(
        max_speed > 12.0,
        "expected pointer sweep to impart velocity to nearby stardust, got {max_speed}"
    );
    assert!(
        max_delta > 1.0,
        "expected pointer sweep to displace nearby stardust, got {max_delta}"
    );

    // Blank-area light click triggers brief inward gather toward the tap point.
    let mut gather_state = ThinkingFidgetState::default();
    let mut gtime = 1.0;
    for _ in 0..45 {
        gather_state.step(
            gtime,
            true,
            true,
            band,
            chat_rect,
            FidgetPointerInput::default(),
        );
        gtime += 0.016;
    }
    let avg_dist = |state: &ThinkingFidgetState| -> f32 {
        let count = state.particles().len() as f32;
        state
            .particles()
            .iter()
            .enumerate()
            .map(|(idx, p)| {
                let frac = ((idx as f32 * 0.618_033_988_75) + 0.17).fract();
                let spread = (idx as f32 + 0.5) / count;
                let nx = (0.5 + (spread - 0.5) * 0.88 + (frac - 0.5) * 0.08).clamp(0.06, 0.94);
                let ny = 0.20 + ((idx as f32 * 0.381_966_011_25) + 0.29).fract() * 0.68;
                let anchor = egui::pos2(
                    band.left() + nx * band.width(),
                    band.top() + ny * band.height(),
                );
                (anchor + p.offset() - band.center()).length()
            })
            .sum::<f32>()
            / count
    };
    let before_gather = avg_dist(&gather_state);
    gather_state.step(
        gtime,
        true,
        true,
        band,
        chat_rect,
        FidgetPointerInput {
            pos: Some(band.center()),
            secondary_down: false,
            blank_primary_clicked: true,
        },
    );
    for _ in 0..15 {
        gtime += 0.016;
        gather_state.step(
            gtime,
            true,
            true,
            band,
            chat_rect,
            FidgetPointerInput {
                pos: Some(band.center()),
                ..Default::default()
            },
        );
    }
    let during_gather = avg_dist(&gather_state);
    assert!(
        during_gather < before_gather - 5.0,
        "expected blank click / hold to pull stardust inward: before={before_gather}, during={during_gather}"
    );
}

#[test]
fn thinking_fidget_fades_out_to_zero_and_stops_repaint_after_completion() {
    use super::thinking_fidget::{FidgetPointerInput, stardust_band_rect};

    let chat_rect = Rect::from_min_size(egui::pos2(0., 0.), vec2(800., 600.));
    let band = stardust_band_rect(chat_rect, chat_rect.bottom()).expect("valid stardust band");
    let mut fidget = ThinkingFidgetState::default();
    let mut time = 2.0;

    for _ in 0..60 {
        assert!(fidget.step(
            time,
            true,
            true,
            band,
            chat_rect,
            FidgetPointerInput::default()
        ));
        time += 0.016;
    }
    let peak_visibility = fidget.visibility();
    assert!(peak_visibility > 0.85);

    // End thinking/waiting: fades out over ~0.6s.
    time += 0.016;
    assert!(fidget.step(
        time,
        true,
        false,
        band,
        chat_rect,
        FidgetPointerInput::default()
    ));
    for _ in 0..18 {
        time += 0.016;
        fidget.step(
            time,
            true,
            false,
            band,
            chat_rect,
            FidgetPointerInput::default(),
        );
    }
    let mid_visibility = fidget.visibility();
    assert!(
        (0.1..0.85).contains(&mid_visibility),
        "expected smooth mid-fade visibility, got {mid_visibility}"
    );

    // Finish the remaining fade-out (~0.6s total) -> returns false and stops repainting.
    for _ in 0..30 {
        time += 0.016;
        fidget.step(
            time,
            true,
            false,
            band,
            chat_rect,
            FidgetPointerInput::default(),
        );
    }
    assert_eq!(fidget.visibility(), 0.0);
    assert!(!fidget.step(
        time + 0.016,
        true,
        false,
        band,
        chat_rect,
        FidgetPointerInput::default()
    ));
    assert!(
        fidget
            .particles()
            .iter()
            .all(|p| p.offset() == egui::Vec2::ZERO && p.velocity() == egui::Vec2::ZERO)
    );
}

#[test]
fn thinking_fidget_respects_reduced_motion() {
    use super::thinking_fidget::{FidgetPointerInput, stardust_band_rect};

    let chat_rect = Rect::from_min_size(egui::pos2(0., 0.), vec2(800., 600.));
    let band = stardust_band_rect(chat_rect, chat_rect.bottom()).expect("valid stardust band");
    let mut fidget = ThinkingFidgetState::default();

    assert!(!fidget.step(
        1.0,
        false,
        true,
        band,
        chat_rect,
        FidgetPointerInput {
            pos: Some(band.center()),
            ..Default::default()
        }
    ));
    assert_eq!(fidget.visibility(), 0.0);

    // Also resets immediately if reduced motion is enabled while visible.
    assert!(fidget.step(
        1.5,
        true,
        true,
        band,
        chat_rect,
        FidgetPointerInput::default()
    ));
    assert!(fidget.visibility() > 0.0);
    assert!(!fidget.step(
        1.6,
        false,
        true,
        band,
        chat_rect,
        FidgetPointerInput::default()
    ));
    assert_eq!(fidget.visibility(), 0.0);
}
