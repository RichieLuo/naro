use super::*;

impl Desktop {
    pub(super) fn paint_quota_dialog(&mut self, ctx: &egui::Context) {
        let palette = Palette::from_context(ctx);
        let modal = show_quota_modal(ctx, |ui| {
            let language = Language::in_ui(ui);
            let provider = self.quota_provider;
            let usage = self.usage_cache.current();
            let (spinning, can_refresh, refresh_label) = if self.showing_account_quota {
                let spinning = usage.quotas.get(&provider).is_some_and(UsageData::spinning);
                let resetting = provider == Provider::Codex && self.codex_quota_reset.pending;
                (spinning, !spinning && !resetting, "刷新额度")
            } else {
                let spinning = usage.tokens.spinning();
                (spinning, !spinning, "刷新用量")
            };
            let mut close = false;
            let mut refresh = false;
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let (icon, _) = ui.allocate_exact_size(vec2(32., 32.), egui::Sense::hover());
                    ui.painter().rect_filled(icon, 9., palette.tint);
                    Icon::Usage.paint(ui.painter(), icon.center(), palette.accent);
                    ui.add_space(3.);
                    ui.label(RichText::new(language.text("用量")).size(20.).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = Icon::Close
                            .button(ui, language.text("关闭"), palette.muted)
                            .clicked();
                        ui.add_enabled_ui(can_refresh, |ui| {
                            refresh = Icon::refresh_button(
                                ui,
                                language.text(refresh_label),
                                palette.muted,
                                spinning && ui.is_visible(),
                            )
                            .clicked();
                        });
                    });
                },
            );
            ui.add_space(6.);
            let mut selected = self.showing_account_quota;
            let tab_changed = usage_section_tabs(ui, &mut selected);
            ui.add_space(10.);
            if self.showing_account_quota {
                if refresh {
                    self.load_quota(ctx, provider, true);
                }
                self.quota_content(ui, ctx);
            } else {
                if refresh {
                    self.load_token_usage(ctx, true);
                }
                self.token_usage_content(ui);
            }
            if tab_changed {
                self.showing_account_quota = selected;
                if selected {
                    self.load_quota(ctx, provider, false);
                } else {
                    self.load_token_usage(ctx, false);
                }
                ctx.request_repaint();
            }
            close
        });
        if modal.inner || modal.should_close() {
            self.quota_dialog = false;
            let reset = &mut self.codex_quota_reset;
            if !reset.pending && reset.error.is_none() {
                reset.request = None;
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn token_usage_content(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let periods = UsagePeriod::ALL.map(|period| (period, language.text(period.label())));
        if let Some(period) = segmented_bar(ui, self.token_period, &periods) {
            self.token_period = period;
        }
        ui.add_space(10.);
        let tokens = &self.usage_cache.current().tokens;
        if let Some(error) = &tokens.error {
            ui.label(RichText::new(language.text(error)).color(palette.warn));
            if tokens.value.is_none() {
                return;
            }
            ui.add_space(6.);
        }
        let Some(window) = tokens.value.as_ref().and_then(|report| {
            report
                .windows
                .iter()
                .find(|window| window.period == self.token_period)
        }) else {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.).color(palette.accent));
                ui.label(RichText::new(language.text("正在读取 Token 用量…")).color(palette.muted));
            });
            return;
        };
        render_usage_updated(ui, tokens.updated);
        render_token_usage_window(ui, window);
        ui.add_space(8.);
        ui.label(
            RichText::new(language.text("统计所连接电脑上的 CLI 历史。输入含缓存读取和写入。"))
                .color(palette.muted)
                .size(11.5),
        );
    }

    pub(super) fn quota_content(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let available = self.available_engines();
        if available.is_empty() {
            ui.add(
                Label::new(
                    RichText::new(language.text("未检测到可用 CLI，请在设置中配置 CLI 路径。"))
                        .color(palette.muted)
                        .size(13.),
                )
                .wrap(),
            );
            return;
        }
        let mut provider = self.quota_provider;
        if !available.contains(&provider) {
            provider = available[0];
            self.quota_provider = provider;
            self.load_quota(ctx, provider, false);
        }
        const QUOTA_BODY_HEIGHT: f32 = 304.;
        let mut next_provider = None;
        let total_width = ui.available_width();
        let rail_width = 136.0_f32.min((total_width * 0.34).max(112.));
        let divider_gap = 14.0_f32;
        let detail_width = (total_width - rail_width - divider_gap).max(180.);
        ui.horizontal_top(|ui| {
            let left = ui
                .allocate_ui_with_layout(
                    vec2(rail_width, QUOTA_BODY_HEIGHT),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_height(QUOTA_BODY_HEIGHT);
                        next_provider = model_picker::provider_rail(
                            ui,
                            ui.id().with("quota-engine-rail"),
                            provider,
                            &available,
                            QUOTA_BODY_HEIGHT,
                        );
                    },
                )
                .response
                .rect;
            ui.add_space(divider_gap);
            let right = ui
                .allocate_ui_with_layout(
                    vec2(detail_width, QUOTA_BODY_HEIGHT),
                    Layout::top_down(Align::Min),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(ui.id().with("quota-detail-scroll"))
                            .max_height(QUOTA_BODY_HEIGHT)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let (reset_credits, can_reset) = render_quota_data(
                                    ui,
                                    self.usage_cache.current().quotas.get(&provider),
                                );
                                if provider == Provider::Codex {
                                    self.quota_reset_controls(ui, ctx, reset_credits, can_reset);
                                }
                            });
                    },
                )
                .response
                .rect;
            let divider_x = left.right() + divider_gap * 0.5;
            let top = left.top().min(right.top());
            let bottom = top + QUOTA_BODY_HEIGHT;
            ui.painter()
                .vline(divider_x, top..=bottom, egui::Stroke::new(1., palette.line));
        });
        if let Some(provider) = next_provider {
            self.quota_provider = provider;
            self.load_quota(ctx, provider, false);
            ctx.request_repaint();
        }
    }

    pub(super) fn quota_reset_controls(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        credits: Option<u64>,
        can_reset: bool,
    ) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let reset = &mut self.codex_quota_reset;
        if credits.is_none() && reset.request.is_none() && reset.message.is_none() {
            return;
        }
        let confirming = reset.request.is_some();
        let mut submit = false;
        surface(palette, palette.paper, Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(count) = credits {
                ui.horizontal(|ui| {
                    ui.label(
                        language.format("可用重置次数 {count}", &[("count", &count.to_string())]),
                    );
                    if !confirming {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    count > 0 && can_reset,
                                    Button::new(language.text("重置额度")),
                                )
                                .clicked()
                            {
                                reset.request = Some(uuid::Uuid::new_v4());
                                reset.message = None;
                                ctx.request_repaint();
                            }
                        });
                    }
                });
            }
            if confirming {
                ui.label(
                    RichText::new(
                        language.text("使用 1 次重置机会，立即重置符合条件的 Codex 额度。"),
                    )
                    .color(palette.muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if reset.pending {
                        language.text("正在重置…")
                    } else if reset.error.is_some() {
                        language.text("重试重置")
                    } else {
                        language.text("确认重置")
                    };
                    submit = ui
                        .add_enabled(
                            !reset.pending && (can_reset || reset.error.is_some()),
                            Button::new(label),
                        )
                        .clicked();
                    if !reset.pending
                        && reset.error.is_none()
                        && ui.button(language.text("取消")).clicked()
                    {
                        reset.request = None;
                        ctx.request_repaint();
                    }
                });
            }
            if let Some(error) = &reset.error {
                ui.label(RichText::new(language.text(error)).color(palette.warn));
            }
            if let Some(message) = reset.message {
                ui.label(RichText::new(language.text(message)).color(palette.muted));
            }
        });
        if submit {
            self.submit_quota_reset(ctx);
        }
    }

}

pub(super) fn show_quota_modal(
    ctx: &egui::Context,
    mut contents: impl FnMut(&mut Ui) -> bool,
) -> egui::ModalResponse<bool> {
    let palette = Palette::from_context(ctx);
    let id = egui::Id::new("quota dialog");
    let screen = ctx.content_rect();
    let available = screen.shrink(16.).size().max(vec2(1., 1.));
    let frame = popup(palette, Margin::same(18)).corner_radius(18);
    let width = available.x.clamp(360., 640.);
    let layout = Rect::from_min_size(egui::Pos2::ZERO, vec2(width, f32::INFINITY));
    let mut draw = |ui: &mut Ui| {
        frame
            .show(ui, |ui| {
                ui.set_width(width - frame.total_margin().sum().x);
                contents(ui)
            })
            .inner
    };

    let mut measurement = Ui::new(
        ctx.clone(),
        id.with("measurement"),
        egui::UiBuilder::new().max_rect(layout).invisible(),
    );
    draw(&mut measurement);
    let size = measurement.min_size();
    // Fit the measured content while keeping the backdrop and its hit area at full size.
    let scale = (available / size).min_elem().min(1.);
    let bounds = Rect::from_center_size(screen.center(), size * scale);
    let transform = egui::emath::TSTransform::new(bounds.min.to_vec2(), scale);

    egui::Modal::new(id)
        .area(
            egui::Modal::default_area(id)
                .fixed_pos(bounds.min)
                .default_size(bounds.size())
                .constrain(false)
                .fade_in(false),
        )
        .frame(egui::Frame::NONE)
        .backdrop_color(palette.backdrop)
        .show(ctx, |ui| {
            ui.set_min_size(bounds.size());
            let layer = egui::LayerId::new(ui.layer_id().order, id.with("contents"));
            ctx.set_sublayer(ui.layer_id(), layer);
            ctx.set_transform_layer(layer, transform);
            let mut content = ui.new_child(
                egui::UiBuilder::new()
                    .layer_id(layer)
                    .max_rect(layout)
                    .sense(egui::Sense::click_and_drag()),
            );
            content.set_clip_rect(transform.inverse() * screen);
            draw(&mut content)
        })
}

pub(super) fn usage_section_tabs(ui: &mut Ui, showing_account_quota: &mut bool) -> bool {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let mut changed = false;
    let width = ui.available_width();
    let tab_height = 32.;
    let full_left = ui.cursor().left();
    let baseline_y = ui.cursor().top() + tab_height - 0.5;
    ui.painter().line_segment(
        [
            egui::pos2(full_left, baseline_y),
            egui::pos2(full_left + width, baseline_y),
        ],
        Stroke::new(1., palette.line),
    );
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 20.;
        for (account, label) in [(true, "账号额度"), (false, "Token 用量")] {
            let selected = *showing_account_quota == account;
            let text = language.text(label);
            let font = FontId::proportional(14.);
            let galley = ui.fonts_mut(|fonts| {
                fonts.layout_no_wrap(text.to_owned(), font.clone(), palette.ink)
            });
            let size = vec2(galley.size().x + 4., tab_height);
            let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
            response.widget_info(|| {
                WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, text)
            });
            let color = if selected || response.hovered() {
                palette.ink
            } else {
                palette.muted
            };
            let galley = ui.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font, color));
            let text_pos = egui::pos2(
                rect.center().x - galley.size().x / 2.,
                rect.top() + (rect.height() - galley.size().y - 4.) / 2.,
            );
            ui.painter().galley(text_pos, galley, color);
            if selected {
                let bar = Rect::from_min_max(
                    egui::pos2(rect.left(), rect.bottom() - 2.5),
                    egui::pos2(rect.right(), rect.bottom()),
                );
                ui.painter().rect_filled(bar, 1.25, palette.accent);
            }
            if response.clicked() && !selected {
                *showing_account_quota = account;
                changed = true;
            }
        }
    });
    changed
}

pub(super) fn segmented_bar<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: T,
    items: &[(T, &str)],
) -> Option<T> {
    segmented_bar_with_logos(ui, current, items, |_| None)
}

fn segmented_bar_with_logos<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: T,
    items: &[(T, &str)],
    provider: impl Fn(T) -> Option<Provider>,
) -> Option<T> {
    let palette = Palette::of(ui);
    let mut selected_next = None;
    egui::Frame::new()
        .fill(palette.soft)
        .corner_radius(10)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                for &(value, label) in items {
                    let active = current == value;
                    let font = FontId::proportional(12.5);
                    let color = if active { palette.ink } else { palette.muted };
                    let galley = ui.fonts_mut(|fonts| {
                        fonts.layout_no_wrap(label.to_owned(), font.clone(), color)
                    });
                    let logo = provider(value);
                    let logo_width = if logo.is_some() { 20. } else { 0. };
                    let size = vec2((galley.size().x + logo_width + 22.).max(76.), 26.);
                    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                    response.widget_info(|| {
                        WidgetInfo::selected(WidgetType::SelectableLabel, true, active, label)
                    });
                    let painter = ui.painter();
                    if active {
                        painter.rect(
                            rect,
                            7.,
                            palette.paper,
                            Stroke::new(1., palette.line),
                            StrokeKind::Inside,
                        );
                    } else if response.hovered() {
                        painter.rect_filled(rect, 7., palette.paper.gamma_multiply(0.55));
                    }
                    let text_color = if active || response.hovered() {
                        palette.ink
                    } else {
                        palette.muted
                    };
                    let galley = ui.fonts_mut(|fonts| {
                        fonts.layout_no_wrap(label.to_owned(), font, text_color)
                    });
                    let pos = rect.center() - galley.size() / 2. + vec2(logo_width / 2., 0.);
                    if let Some(logo) = logo {
                        paint_provider_logo(ui, logo, Rect::from_min_size(
                            egui::pos2(pos.x - logo_width, rect.center().y - 7.),
                            vec2(14., 14.),
                        ));
                    }
                    painter.galley(pos, galley, text_color);
                    if response.clicked() && !active {
                        selected_next = Some(value);
                    }
                }
            });
        });
    selected_next
}

pub(super) fn provider_accent(ui: &Ui, palette: Palette, provider: Provider) -> Color32 {
    match provider {
        Provider::Codex => palette.accent,
        Provider::Claude => {
            if ui.visuals().dark_mode {
                Color32::from_rgb(228, 155, 114)
            } else {
                Color32::from_rgb(199, 111, 69)
            }
        }
        Provider::Antigravity => palette.online,
        Provider::Grok => Color32::from_rgb(137, 114, 190),
        Provider::DeepSeek => Color32::from_rgb(77, 107, 254),
        Provider::Muse => Color32::from_rgb(0, 130, 251),
    }
}

pub(super) fn format_share(part: u64, total: u64) -> Option<String> {
    if total == 0 || part == 0 {
        return None;
    }
    let tenths = ((u128::from(part) * 1000) + u128::from(total) / 2) / u128::from(total);
    if tenths == 0 {
        Some("<0.1%".into())
    } else if tenths % 10 == 0 {
        Some(format!("{}%", tenths / 10))
    } else {
        Some(format!("{}.{}%", tenths / 10, tenths % 10))
    }
}

fn render_usage_updated(ui: &mut Ui, updated: Option<i64>) {
    if let Some(date) = updated.and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0)) {
        let time = format_local_time(date);
        let text = Language::in_ui(ui).format("最近更新 {time}", &[("time", &time)]);
        ui.label(RichText::new(text).size(11.5).color(Palette::of(ui).muted));
    }
}

pub(super) fn render_quota_data(ui: &mut Ui, entry: Option<&UsageData<Quota>>) -> (Option<u64>, bool) {
    let Some(entry) = entry else {
        return (None, false);
    };
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    if let Some(quota) = &entry.value {
        render_usage_updated(ui, entry.updated);
        render_quota(ui, quota);
    } else if entry.pending() {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(14.).color(palette.accent));
            ui.label(RichText::new(language.text("正在读取额度…")).color(palette.muted));
        });
    }
    if let Some(error) = &entry.error {
        ui.label(RichText::new(language.text(error)).color(palette.warn));
    }
    let credits = entry.value.as_ref().and_then(|quota| quota.reset_credits);
    (credits, !entry.pending() && entry.error.is_none())
}

pub(super) fn render_quota(ui: &mut Ui, quota: &Quota) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    if quota.limits.is_empty() {
        ui.label(RichText::new(language.text("暂未返回用量窗口。")).color(palette.muted));
    }
    let now = crate::engine::unix_time(std::time::SystemTime::now());
    for (group_index, limit) in quota.limits.iter().enumerate() {
        if group_index > 0 {
            ui.add_space(4.);
        }
        surface(palette, palette.paper, Margin::symmetric(16, 12))
            .corner_radius(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.;
                ui.label(
                    RichText::new(language.text(&limit.name))
                        .size(13.)
                        .color(palette.muted)
                        .strong(),
                );
                for (row_index, window) in limit.windows.iter().enumerate() {
                    ui.push_id((group_index, row_index), |ui| {
                        render_quota_window(ui, window, now)
                    });
                }
            });
    }
    let balance = if quota.unlimited_credits {
        Some(language.text("不限"))
    } else {
        quota.credit_balance.as_deref()
    };
    if let Some(balance) = balance {
        ui.add_space(4.);
        surface(palette, palette.canvas, Margin::symmetric(16, 10))
            .corner_radius(12)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(language.format("积分余额 {balance}", &[("balance", balance)]))
                        .size(13.)
                        .color(palette.muted),
                );
            });
    }
}

pub(super) fn render_token_usage_window(ui: &mut Ui, window: &engine::usage::UsageWindow) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let total = window.total.unwrap_or_default();
    let grand_total = total.total();

    // Tier 1: Hero summary card
    egui::Frame::new()
        .fill(palette.notice)
        .stroke(Stroke::new(1., palette.tint_line))
        .corner_radius(14)
        .inner_margin(Margin::symmetric(16, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(language.text("总消耗"))
                    .size(12.5)
                    .color(palette.muted)
                    .strong(),
            );
            let hover = format!("{} Tokens", group_tokens(grand_total));
            let mut job = egui::text::LayoutJob::default();
            job.append(
                &format_token_count(grand_total),
                0.,
                egui::TextFormat {
                    font_id: FontId::proportional(28.),
                    color: palette.ink,
                    ..Default::default()
                },
            );
            job.append(
                " Tokens",
                4.,
                egui::TextFormat {
                    font_id: FontId::proportional(13.),
                    color: palette.muted,
                    valign: Align::BOTTOM,
                    ..Default::default()
                },
            );
            ui.label(job).on_hover_text(&hover);
            if grand_total > 0 {
                ui.add_space(4.);
                render_stacked_share_bar(ui, &window.providers, grand_total);
            }
            ui.add_space(8.);
            let (divider, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 1.), egui::Sense::hover());
            ui.painter().rect_filled(divider, 0., palette.tint_line);
            ui.add_space(8.);
            render_token_metric_columns(ui, total, true);
        });

    ui.add_space(12.);
    ui.label(
        RichText::new(language.text("各引擎明细"))
            .size(12.)
            .color(palette.muted)
            .strong(),
    );
    ui.add_space(4.);

    // Tier 2: Unified provider breakdown card
    surface(palette, palette.paper, Margin::symmetric(16, 4))
        .corner_radius(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (index, provider) in window.providers.iter().enumerate() {
                if index > 0 {
                    let (divider, _) = ui
                        .allocate_exact_size(vec2(ui.available_width(), 1.), egui::Sense::hover());
                    ui.painter().rect_filled(divider, 0., palette.line);
                }
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(0, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        render_provider_usage_row(ui, provider, grand_total);
                    });
            }
        });
}

pub(super) fn render_stacked_share_bar(
    ui: &mut Ui,
    providers: &[engine::usage::ProviderUsage],
    grand_total: u64,
) {
    let palette = Palette::of(ui);
    let segments: Vec<_> = providers
        .iter()
        .filter_map(|item| {
            let count = item.counts?.total();
            (count > 0).then_some((item.provider, count))
        })
        .collect();
    if segments.is_empty() || grand_total == 0 {
        return;
    }
    let width = ui.available_width();
    let height = 6.;
    let (track, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    ui.painter().rect_filled(track, height / 2., palette.soft);
    let gap = 2.;
    let total_gap = gap * (segments.len().saturating_sub(1) as f32);
    let usable = (width - total_gap).max(1.);
    let min_seg = 4.;
    let raw: Vec<f32> = segments
        .iter()
        .map(|(_, count)| (usable * (*count as f32 / grand_total as f32)).max(min_seg))
        .collect();
    let raw_sum: f32 = raw.iter().sum();
    let scale = if raw_sum > usable {
        usable / raw_sum
    } else {
        1.
    };
    let mut x = track.left();
    for (index, ((provider, count), seg_width)) in segments.iter().zip(raw).enumerate() {
        let w = (seg_width * scale).max(2.);
        let right = if index + 1 == segments.len() {
            track.right()
        } else {
            (x + w).min(track.right())
        };
        let seg_rect = Rect::from_min_max(
            egui::pos2(x, track.top()),
            egui::pos2(right, track.bottom()),
        );
        let color = provider_accent(ui, palette, *provider);
        ui.painter().rect_filled(seg_rect, height / 2., color);
        let share = format_share(*count, grand_total).unwrap_or_default();
        ui.interact(
            seg_rect,
            ui.id().with(("share_seg", index)),
            egui::Sense::hover(),
        )
        .on_hover_text(format!(
            "{} · {} Tokens ({share})",
            provider.label(),
            group_tokens(*count)
        ));
        x = right + gap;
    }
}

pub(super) fn render_token_metric_columns(ui: &mut Ui, counts: TokenCounts, hero: bool) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let fields = [
        ("输入 Token", counts.input_tokens),
        ("输出 Token", counts.output_tokens),
        ("缓存读取", counts.cache_read_tokens),
        ("缓存写入", counts.cache_write_tokens),
    ];
    let label_size = if hero { 11. } else { 10.5 };
    let value_size = if hero { 14. } else { 12.5 };
    ui.columns(fields.len(), |columns| {
        for (column, (label, value)) in columns.iter_mut().zip(fields) {
            column.spacing_mut().item_spacing.y = 1.5;
            column.label(
                RichText::new(language.text(label))
                    .size(label_size)
                    .color(palette.muted),
            );
            let value_color = if value == 0 {
                palette.muted
            } else {
                palette.ink
            };
            let mut text = RichText::new(format_token_count(value))
                .size(value_size)
                .color(value_color);
            if hero && value > 0 {
                text = text.strong();
            }
            column
                .label(text)
                .on_hover_text(format!("{} Tokens", group_tokens(value)));
        }
    });
}

pub(super) fn render_provider_usage_row(
    ui: &mut Ui,
    provider: &engine::usage::ProviderUsage,
    grand_total: u64,
) {
    let palette = Palette::of(ui);
    let accent = provider_accent(ui, palette, provider.provider);
    let counts = provider.counts.unwrap_or_default();
    let count = counts.total();
    let share = format_share(count, grand_total);

    egui::Sides::new().height(22.).shrink_left().show(
        ui,
        |ui| {
            ui.spacing_mut().item_spacing.x = 7.;
            let (dot, _) = ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
            let dot_color = if count > 0 { accent } else { palette.line };
            ui.painter().circle_filled(dot.center(), 4., dot_color);
            ui.add(AtomLayout::new((
                provider_logo(ui, provider.provider),
                RichText::new(provider.provider.label()).size(13.5).strong(),
            )));
        },
        |ui| {
            let hover = format!("{} Tokens", group_tokens(count));
            ui.spacing_mut().item_spacing.x = 5.;
            ui.label(RichText::new("Tokens").size(11.5).color(palette.muted))
                .on_hover_text(&hover);
            let value_color = if count == 0 {
                palette.muted
            } else {
                palette.ink
            };
            ui.label(
                RichText::new(format_token_count(count))
                    .size(14.)
                    .color(value_color)
                    .strong(),
            )
            .on_hover_text(&hover);
            if let Some(share) = share {
                ui.add_space(2.);
                let galley = ui.fonts_mut(|fonts| {
                    fonts.layout_no_wrap(share, FontId::proportional(11.), palette.muted)
                });
                let (chip, _) =
                    ui.allocate_exact_size(galley.size() + vec2(10., 4.), egui::Sense::hover());
                ui.painter()
                    .rect_filled(chip, chip.height() / 2., palette.soft);
                ui.painter()
                    .galley(chip.center() - galley.size() / 2., galley, palette.muted);
            }
        },
    );

    if grand_total > 0 {
        ui.add_space(3.);
        let width = ui.available_width();
        let height = 3.;
        let (track, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
        ui.painter().rect_filled(track, height / 2., palette.soft);
        if count > 0 {
            let fill_w = (width * (count as f32 / grand_total as f32)).clamp(3., width);
            let fill = Rect::from_min_size(track.min, vec2(fill_w, height));
            ui.painter().rect_filled(fill, height / 2., accent);
        }
    }
    ui.add_space(5.);
    render_token_metric_columns(ui, counts, false);
}

pub(super) fn format_token_count(count: u64) -> String {
    if count < 1_000_000 {
        return group_tokens(count);
    }
    let (step, unit) = if count >= 999_995_000 {
        (10_000_000, "B")
    } else {
        (10_000, "M")
    };
    let hundredths = count / step + u64::from(count % step >= step / 2);
    let whole = group_tokens(hundredths / 100);
    match hundredths % 100 {
        0 => format!("{whole}{unit}"),
        fraction => format!(
            "{whole}.{}{unit}",
            format!("{fraction:02}").trim_end_matches('0')
        ),
    }
}

pub(super) fn group_tokens(count: u64) -> String {
    let digits = count.to_string();
    let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.bytes().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            formatted.push(',');
        }
        formatted.push(char::from(digit));
    }
    formatted
}

pub(super) fn render_quota_window(ui: &mut Ui, window: &engine::QuotaWindow, now: i64) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let amount = window
        .remaining_percent
        .map(|percent| format!("{percent}%"))
        .or_else(|| window.remaining_amount.map(|amount| format!("{amount:.2}")));
    let reset = window
        .resets_at
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0));
    egui::Sides::new()
        .height(ui.text_style_height(&TextStyle::Body))
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.add(Label::new(language.quota_window(&window.label)).wrap());
            },
            |ui| {
                if let Some(reset) = reset {
                    let minutes =
                        (reset.timestamp().saturating_sub(now).max(0) as u64).div_ceil(60);
                    let text = match minutes {
                        0 => language.text("已到重置时间").to_owned(),
                        1..60 => language
                            .format("{minutes} 分钟后重置", &[("minutes", &minutes.to_string())]),
                        60..1440 => language.format(
                            "{hours} 小时 {minutes} 分钟后重置",
                            &[
                                ("hours", &(minutes / 60).to_string()),
                                ("minutes", &(minutes % 60).to_string()),
                            ],
                        ),
                        _ => language.format(
                            "{days} 天 {hours} 小时后重置",
                            &[
                                ("days", &(minutes / 1440).to_string()),
                                ("hours", &(minutes / 60 % 24).to_string()),
                            ],
                        ),
                    };
                    ui.label(RichText::new(text).color(palette.muted).size(12.))
                        .on_hover_text(format_local_time(reset));
                    if ui.is_visible() {
                        ui.ctx().request_repaint_after(Duration::from_secs(60));
                    }
                }
                if let Some(amount) = &amount {
                    let remaining = language.format("剩余 {amount}", &[("amount", amount)]);
                    ui.label(RichText::new(remaining).color(palette.accent).strong());
                }
            },
        );
    if let Some(percent) = window.remaining_percent {
        let target = f32::from(percent) / 100.;
        let progress = if ui.is_visible() {
            ui.ctx()
                .animate_value_with_time(ui.id().with("quota_bar"), target, 0.32)
        } else {
            target
        };
        ui.add(
            egui::ProgressBar::new(progress)
                .desired_height(4.)
                .fill(palette.accent),
        );
    }
}

