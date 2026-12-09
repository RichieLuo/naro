use super::*;

pub(in crate::desktop) struct PairingQr {
    pub(super) link: String,
    pub(super) texture: Option<egui::TextureHandle>,
}


#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(in crate::desktop) enum DeviceTab {
    #[default]
    Connect,
    PairThisComputer,
}

impl DeviceTab {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Connect => "连接电脑",
            Self::PairThisComputer => "让其他设备连本机",
        }
    }
}

pub(super) struct DeviceChoice<'a> {
    pub(super) name: &'a str,
    pub(super) address: String,
    pub(super) online: Option<bool>,
    pub(super) owned: bool,
}

impl PairingQr {
    pub(super) fn new(ctx: &egui::Context, link: String) -> Self {
        let texture = qrcode::QrCode::new(&link).ok().map(|code| {
            const QUIET_ZONE: usize = 4;
            let width = code.width();
            let size = width + 2 * QUIET_ZONE;
            let mut image = egui::ColorImage::filled([size, size], Color32::WHITE);
            for (index, color) in code.into_colors().into_iter().enumerate() {
                if color == qrcode::Color::Dark {
                    let x = index % width + QUIET_ZONE;
                    let y = index / width + QUIET_ZONE;
                    image[(x, y)] = Color32::BLACK;
                }
            }
            ctx.load_texture("device pairing QR", image, egui::TextureOptions::NEAREST)
        });
        Self { link, texture }
    }

    pub(super) fn paint(texture: &egui::TextureHandle, ui: &mut Ui) {
        let palette = Palette::of(ui);
        // Align the image to whole physical pixels so each module has crisp, even edges.
        let pixels_per_point = ui.pixels_per_point();
        let modules = texture.size()[0] as f32;
        let module_pixels = (QR_TARGET_SIZE * pixels_per_point / modules)
            .round()
            .max(1.);
        let side = modules * module_pixels / pixels_per_point;
        let size = vec2(side, side);
        let (tile, _) = ui.allocate_exact_size(size + vec2(8., 8.), egui::Sense::hover());
        ui.painter().rect(
            tile,
            8.,
            Color32::WHITE,
            Stroke::new(1., palette.tint_line),
            StrokeKind::Inside,
        );
        let origin = tile.center() - size / 2.;
        let origin = (origin * pixels_per_point).round() / pixels_per_point;
        ui.painter().image(
            texture.id(),
            Rect::from_min_size(origin, size),
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            Color32::WHITE,
        );
    }
}

pub(super) fn pairing_link(address: &str, code: &str) -> String {
    format!("{}/#pair={code}", address.trim_end_matches('/'))
}


pub(in crate::desktop) struct QuestionForm {
    pub(in crate::desktop) id: String,
    pub(super) open: bool,
    pub(super) drafts: Vec<QuestionDraft>,
    pub(in crate::desktop) error: Option<String>,
}

#[derive(Clone, Default)]
pub(super) struct QuestionDraft {
    pub(super) selected: BTreeSet<usize>,
    pub(super) use_custom: bool,
    pub(super) custom: String,
}

impl QuestionDraft {
    pub(super) fn show(&mut self, ui: &mut Ui, question: &Question) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        if !question.header.is_empty() && question.header != question.text {
            ui.label(
                RichText::new(&question.header)
                    .color(palette.muted)
                    .size(12.),
            );
        }
        ui.label(RichText::new(&question.text).strong());
        for (index, option) in question.options.iter().enumerate() {
            let mut selected = self.selected.contains(&index);
            if question.multiple {
                if ui.checkbox(&mut selected, &option.label).changed() {
                    if selected {
                        self.selected.insert(index);
                    } else {
                        self.selected.remove(&index);
                    }
                }
            } else if ui.radio(selected, &option.label).clicked() {
                self.selected.clear();
                self.selected.insert(index);
                self.use_custom = false;
            }
            if !option.description.is_empty() {
                ui.label(
                    RichText::new(&option.description)
                        .color(palette.muted)
                        .size(12.5),
                );
            }
        }
        if question.allow_custom && !question.options.is_empty() {
            if question.multiple {
                ui.checkbox(&mut self.use_custom, language.text("自定义答案"));
            } else if ui
                .radio(self.use_custom, language.text("自定义答案"))
                .clicked()
            {
                self.use_custom = true;
                self.selected.clear();
            }
        }
        if self.use_custom {
            input::text_edit(
                ui,
                TextEdit::singleline(&mut self.custom)
                    .desired_width(f32::INFINITY)
                    .hint_text(input::hint_text(language.text("输入答案"))),
                question.secret,
            );
        }
    }

    pub(super) fn answers(&self, question: &Question) -> Vec<String> {
        let mut answers: Vec<_> = self
            .selected
            .iter()
            .filter_map(|&index| {
                question
                    .options
                    .get(index)
                    .map(|option| option.label.clone())
            })
            .collect();
        if self.use_custom {
            let value = self.custom.trim();
            if !answers.iter().any(|answer| answer == value) {
                answers.push(value.to_owned());
            }
        }
        answers
    }
}


impl Desktop {
    pub(super) fn remote_device_choices(&self) -> Vec<DeviceChoice<'_>> {
        let Some(account) = self.gateway.remote_account() else {
            return Vec::new();
        };
        let Ok(relay_url) = crate::web::normalize_relay_url(&account.relay_url) else {
            return Vec::new();
        };
        let current = self.remote.as_ref().map(RemoteClient::address);
        let mut seen_ids = HashSet::new();
        let mut seen_addresses = HashSet::new();
        let mut choices = Vec::new();
        for device in self
            .account_info
            .iter()
            .filter(|info| info.user_id == account.user_id)
            .flat_map(|info| &info.devices)
        {
            if device.id == account.device_id
                || !seen_ids.insert(device.id.as_str())
                || device.device_url == account.device_url
            {
                continue;
            }
            let Ok(address) = crate::web::device_url(&device.device_url) else {
                continue;
            };
            if address.origin().ascii_serialization() != relay_url {
                continue;
            }
            let address = address.to_string();
            if seen_addresses.insert(address.clone()) {
                let online = if current == Some(address.as_str()) {
                    self.remote_error.is_none()
                } else {
                    device.online
                };
                choices.push(DeviceChoice {
                    name: &device.name,
                    address,
                    online: Some(online),
                    owned: true,
                });
            }
        }
        if let Some(device) = &self.remote
            && seen_addresses.insert(device.address().to_owned())
        {
            choices.push(DeviceChoice {
                name: device.name(),
                address: device.address().to_owned(),
                online: Some(self.remote_error.is_none()),
                owned: device.owned(),
            });
        }
        for (address, (remote, _)) in &self.inactive_devices {
            if seen_addresses.insert(address.clone()) {
                choices.push(DeviceChoice {
                    name: remote.name(),
                    address: address.clone(),
                    online: None,
                    owned: remote.owned(),
                });
            }
        }
        for (address, device) in &self.shared_computers {
            if seen_addresses.insert(address.clone()) {
                choices.push(DeviceChoice {
                    name: &device.name,
                    address: address.clone(),
                    online: None,
                    owned: false,
                });
            }
        }
        choices.sort_by(|a, b| a.name.cmp(b.name).then_with(|| a.address.cmp(&b.address)));
        choices
    }

    pub(super) fn questions(&mut self, ctx: &egui::Context) {
        let palette = Palette::from_context(ctx);
        let language = self.language;
        let Some(snapshot) = self.view.snapshot.as_ref().filter(|_| !self.view.stopping) else {
            self.view.question_form = None;
            return;
        };
        let Some(request) = &snapshot.question else {
            self.view.question_form = None;
            return;
        };
        if self
            .view
            .question_form
            .as_ref()
            .is_none_or(|form| form.id != request.id)
        {
            self.view.question_form = Some(QuestionForm {
                id: request.id.clone(),
                open: true,
                drafts: request
                    .questions
                    .iter()
                    .map(|question| QuestionDraft {
                        use_custom: question.options.is_empty(),
                        ..Default::default()
                    })
                    .collect(),
                error: None,
            });
        }
        let form = self.view.question_form.as_mut().unwrap();
        if !form.open {
            return;
        }
        let modal_id = egui::Id::new(("questions", &request.id));
        let open_t = ctx.animate_bool_with_time(modal_id.with("backdrop"), true, 0.18);
        let modal = egui::Modal::new(modal_id)
            .frame(popup(palette, Margin::same(20)))
            .backdrop_color(palette.backdrop.gamma_multiply(open_t))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 64.).clamp(190., 500.));
                ui.label(
                    RichText::new(language.text("需要你回答"))
                        .size(20.)
                        .strong(),
                );
                ui.add_space(6.);
                egui::ScrollArea::vertical()
                    .scroll_source(SCROLL_SOURCE)
                    .auto_shrink([false, true])
                    .max_height((ctx.content_rect().height() * 0.60).max(80.))
                    .show(ui, |ui| {
                        for (index, (question, draft)) in
                            request.questions.iter().zip(&mut form.drafts).enumerate()
                        {
                            if index > 0 {
                                ui.add_space(7.);
                                ui.separator();
                            }
                            ui.push_id(index, |ui| draft.show(ui, question));
                        }
                    });
                if let Some(error) = &form.error {
                    ui.label(RichText::new(language.text(error)).color(palette.warn));
                }
                ui.add_space(8.);
                let answers: QuestionAnswers = request
                    .questions
                    .iter()
                    .zip(&form.drafts)
                    .map(|(question, draft)| (question.id.clone(), draft.answers(question)))
                    .collect();
                let ready = request
                    .questions
                    .iter()
                    .all(|question| question.accepts(&answers[&question.id]));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let fill = if ready { palette.accent } else { palette.soft };
                    let text = if ready {
                        palette.on_accent
                    } else {
                        palette.muted
                    };
                    let submit = ui
                        .add_enabled(
                            ready && !self.run_command_pending,
                            Button::new(RichText::new(language.text("提交答案")).color(text))
                                .fill(fill)
                                .min_size(vec2(90., 32.)),
                        )
                        .clicked();
                    let later = ui.button(language.text("稍后回答")).clicked();
                    (submit.then_some(answers), later)
                })
                .inner
            });
        if let (Some(answers), _) = modal.inner {
            self.run_command(
                ctx,
                snapshot.run.id.clone(),
                RunCommand::Answer {
                    question_id: request.id.clone(),
                    answers,
                },
            );
        } else if modal.inner.1 || (!modal.backdrop_response.clicked() && modal.should_close()) {
            form.open = false;
        }
    }


    pub(super) fn devices(&mut self, ctx: &egui::Context) {
        let language = self.language;
        let backdrop_id = egui::Id::new("device connection backdrop");
        if !self.pair_dialog {
            ctx.animate_bool_with_time(backdrop_id, false, 0.01);
            return;
        }
        let open_t = ctx.animate_bool_with_time(backdrop_id, true, 0.18);
        let remote = self.gateway.remote().status();
        let pairing = self.gateway.pairing_window_status();
        if let Some(link) = pairing.invite_link.as_deref() {
            if self.pairing_qr.as_ref().is_none_or(|qr| qr.link != link) {
                self.pairing_qr = Some(PairingQr::new(ctx, link.to_owned()));
            }
        } else {
            self.pairing_qr = None;
        }
        let local_code = self.gateway.pairing_code();
        let local_link = pairing_link(self.gateway.local_url(), &local_code);
        let mut tab = self.device_tab;
        let modal = show_device_modal(
            ctx,
            &mut tab,
            open_t,
            |ui, tab| match tab {
                DeviceTab::Connect => self.connect_to_device(ui),
                DeviceTab::PairThisComputer => self.pair_this_computer(ui, &remote, &pairing),
            },
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    device_status(ui, remote.connected, "本机在线", "本机未上线")
                        .on_hover_text(language.text(&remote.detail));
                    ui.add_space(8.);
                    if ui.link(language.text("打开本机网页")).clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(local_link));
                    }
                    if let Some(url) = &remote.url
                        && ui.link(language.text("打开中继网页")).clicked()
                    {
                        ctx.open_url(egui::OpenUrl::new_tab(url.clone()));
                    }
                });
            },
        );
        self.device_tab = tab;
        if modal.inner || modal.should_close() {
            self.gateway.cancel_pairing_window();
            self.pair_dialog = false;
            self.pairing_qr = None;
        }
    }

    pub(super) fn pair_this_computer(
        &mut self,
        ui: &mut Ui,
        remote: &crate::web::RemoteConfig,
        pairing: &crate::web::PairingWindowStatus,
    ) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);

        if let Some(notice) = &remote.migration_notice {
            surface(palette, palette.canvas, Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    Label::new(
                        RichText::new(language.text(notice))
                            .color(palette.warn)
                            .size(13.),
                    )
                    .wrap(),
                );
            });
            ui.add_space(8.);
        }

        let Some(acct) = self.gateway.remote_account() else {
            self.render_login_gate(ui, "连接前请登录 Naro");
            return;
        };

        surface(palette, palette.canvas, Margin::same(16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(language.text("邀请设备连接"))
                    .size(17.)
                    .strong(),
            );
            ui.add_space(5.);
            if pairing.active {
                ui.horizontal_wrapped(|ui| {
                    let seconds = pairing.remaining_secs.to_string();
                    ui.label(
                        RichText::new(language.format("邀请剩余 {secs} 秒", &[("secs", &seconds)]))
                            .size(13.)
                            .color(palette.muted),
                    );
                    if ui.button(language.text("取消邀请")).clicked() {
                        self.gateway.cancel_pairing_window();
                    }
                });
                ui.add_space(6.);
                if let Some(link) = &pairing.invite_link {
                    invite_card(
                        ui,
                        self.pairing_qr.as_ref().and_then(|qr| qr.texture.as_ref()),
                        link,
                    );
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.add(
                            Label::new(
                                RichText::new(language.text("正在等待中继上线以生成完整邀请链接…"))
                                    .size(13.)
                                    .color(palette.muted),
                            )
                            .wrap(),
                        );
                    });
                }
                ui.add_space(6.);
                ui.add(
                    Label::new(
                        RichText::new(language.text("请保持此窗口打开，直到允许连接。"))
                            .size(13.)
                            .color(palette.muted),
                    )
                    .wrap(),
                );
            } else {
                ui.add(
                    Label::new(
                        RichText::new(
                            language
                                .text("生成一次性邀请。对方发出连接请求后，在这台电脑核对并允许。"),
                        )
                        .size(13.)
                        .color(palette.muted),
                    )
                    .wrap(),
                );
                ui.add_space(7.);
                if action_dialog_primary(ui, language.text("添加设备"), true) {
                    self.relay_note = self.gateway.open_pairing_window().err();
                }
            }
            if let Some(note) = &self.relay_note {
                ui.add_space(4.);
                ui.add(
                    Label::new(
                        RichText::new(language.text(note))
                            .size(13.)
                            .color(palette.muted),
                    )
                    .wrap(),
                );
            }
        });

        ui.add_space(10.);

        let clients: Vec<_> = self
            .gateway
            .authorized_clients()
            .into_iter()
            .filter(|c| c.status == "active")
            .collect();
        let active_count = clients.len();
        surface(palette, palette.canvas, Margin::same(16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(language.format(
                        "已授权设备（{count}）",
                        &[("count", &active_count.to_string())],
                    ))
                    .size(16.)
                    .strong(),
                );
                if active_count > 0 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(language.text("全部撤销")).color(palette.warn),
                                )
                                .frame_when_inactive(false),
                            )
                            .clicked()
                        {
                            match self.gateway.revoke_all_clients() {
                                Ok(report) => {
                                    self.revocation_report = Some(report);
                                    self.revocation_error = None;
                                }
                                Err(err) => self.revocation_error = Some(err),
                            }
                        }
                    });
                }
            });
            if clients.is_empty() {
                ui.add(
                    Label::new(
                        RichText::new(language.text("暂无已授权的远程客户端。"))
                            .size(13.)
                            .color(palette.muted),
                    )
                    .wrap(),
                );
            } else {
                ui.add_space(10.);
                let mut revoke_client_id = None;
                device_icon_grid(ui, &clients, 140., |ui, client, tile_width| {
                    ui.allocate_ui(vec2(tile_width, 110.), |ui| {
                        let (rect, card_resp) =
                            ui.allocate_exact_size(vec2(tile_width, 110.), egui::Sense::hover());
                        ui.painter().rect(
                            rect,
                            12.,
                            palette.paper,
                            Stroke::new(1., palette.line),
                            StrokeKind::Inside,
                        );

                        let revoke_rect = Rect::from_min_size(
                            egui::pos2(rect.right() - 28., rect.top() + 6.),
                            vec2(22., 22.),
                        );
                        let revoke_resp = ui
                            .interact(
                                revoke_rect,
                                ui.id().with(("revoke_client", &client.client_id)),
                                egui::Sense::click(),
                            )
                            .on_hover_text(language.text("撤销"))
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if revoke_resp.hovered() {
                            ui.painter()
                                .rect_filled(revoke_rect, 6., palette.danger_surface);
                        }
                        Icon::Close.paint_scaled(
                            ui.painter(),
                            revoke_rect.center(),
                            0.72,
                            if revoke_resp.hovered() {
                                palette.danger
                            } else {
                                palette.muted
                            },
                        );
                        if revoke_resp.clicked() {
                            revoke_client_id = Some(client.client_id.clone());
                        }

                        let badge = Rect::from_center_size(
                            egui::pos2(rect.center().x, rect.top() + 34.),
                            vec2(38., 38.),
                        );
                        ui.painter().rect_filled(badge, 10., palette.tint);
                        Icon::device_type(&client.client_type).paint_scaled(
                            ui.painter(),
                            badge.center(),
                            1.25,
                            palette.accent,
                        );

                        let text_rect = Rect::from_min_max(
                            egui::pos2(rect.left() + 10., badge.bottom() + 9.),
                            egui::pos2(rect.right() - 10., rect.bottom() - 10.),
                        );
                        ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
                            ui.vertical_centered(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.;
                                ui.add(
                                    Label::new(RichText::new(&client.name).strong().size(13.))
                                        .truncate(),
                                );
                                ui.add(
                                    Label::new(
                                        RichText::new(&client.client_type)
                                            .size(11.5)
                                            .color(palette.muted),
                                    )
                                    .truncate(),
                                );
                            });
                        });

                        if !revoke_resp.hovered() {
                            card_resp.on_hover_text(format!(
                                "{} · {}\n{} {}\n{} {}",
                                client.name,
                                client.client_type,
                                language.text("授权时间"),
                                format_unix_time(client.authorized_at),
                                language.text("最近使用"),
                                format_unix_time(client.last_used_at),
                            ));
                        }
                    });
                });
                if let Some(client_id) = revoke_client_id {
                    match self.gateway.revoke_client(&client_id) {
                        Ok(report) => {
                            self.revocation_report = Some(report);
                            self.revocation_error = None;
                        }
                        Err(err) => self.revocation_error = Some(err),
                    }
                }
            }
            if let Some(report) = &self.revocation_report {
                ui.add_space(6.);
                let stopped = report
                    .stopped_runs
                    .iter()
                    .filter(|r| r.stop_requested)
                    .count();
                let already = report
                    .stopped_runs
                    .iter()
                    .filter(|r| r.already_finished)
                    .count();
                let summary = format!(
                    "已撤销 {} 台设备：断开 {} 条实时连接，取消 {} 条排队消息与 {} 条待审批动作，向 {} 个运行中任务发送停止请求（{} 个已结束）。已写入本地的文件或已完成的 Git 操作不会回滚。",
                    report.revoked_clients,
                    report.closed_streams,
                    report.cancelled_queued,
                    report.cancelled_approvals,
                    stopped,
                    already,
                );
                ui.add(Label::new(RichText::new(summary).size(12.).color(palette.muted)).wrap());
            }
            if let Some(err) = &self.revocation_error {
                ui.add(Label::new(RichText::new(language.text(err)).color(palette.warn)).wrap());
            }
        });

        ui.add_space(8.);

        egui::CollapsingHeader::new(language.text("中继与账号"))
            .id_salt("relay server")
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{}: {} ({})",
                        language.text("已登录"),
                        super::account::provider_display_name(&acct.provider),
                        acct.relay_url
                    ))
                    .size(12.5)
                    .color(palette.muted),
                );
                ui.add(
                    Label::new(
                        RichText::new(language.text(
                            "任务内容、附件与文件预览通过此中继转发，中继服务器可读取转发内容。",
                        ))
                        .size(12.)
                        .color(palette.muted),
                    )
                    .wrap(),
                );
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    if ui.button(language.text("数据与隐私")).clicked() {
                        self.open_privacy_dialog(ui.ctx());
                    }
                    if ui.button(language.text("退出登录")).clicked() {
                        self.logout_cloud_account(ui.ctx());
                    }
                });
            });
    }

    pub(super) fn render_login_gate(&mut self, ui: &mut Ui, heading: &str) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        surface(palette, palette.canvas, Margin::same(16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(language.text(heading)).size(18.).strong());
            ui.add_space(4.);

            let normalized = crate::web::normalize_relay_url(&self.relay_url);
            if let Ok(target_url) = &normalized {
                let needs_ack = self.relay_acknowledged_url.as_ref() != Some(target_url);
                self.ensure_providers_loaded(ui.ctx(), target_url);
                if needs_ack {
                    surface(palette, palette.paper, Margin::same(12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            Label::new(
                                RichText::new(language.format(
                                    "将连接中继：{url}。任务内容、附件和文件预览会经过这台服务器转发，当前中继可以读取转发内容。官方服务和自托管实例分别遵循各自的日志与保留规则。",
                                    &[("url", target_url)],
                                ))
                                .size(12.5)
                                .color(palette.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(7.);
                        if action_dialog_primary(ui, language.text("我已知晓并继续使用此中继"), true) {
                            self.relay_acknowledged_url = Some(target_url.clone());
                        }
                    });
                } else if self.login_pending.is_some() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label(language.text("正在等待浏览器完成登录…"));
                        if ui.button(language.text("取消")).clicked() {
                            self.login_pending = None;
                            self.relay_note = None;
                        }
                    });
                } else if self.providers_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(language.text("正在加载支持的登录方式…"));
                    });
                } else if let Some(err) = &self.providers_error {
                    ui.add(Label::new(RichText::new(language.text(err)).color(palette.danger)).wrap());
                    if ui.button(language.text("重试")).clicked() {
                        self.providers_relay_url = None;
                        self.providers_error = None;
                    }
                } else if let Some(configured) = &self.configured_providers {
                    let mut supported = [
                        ("google", "使用 Google 继续"),
                        ("github", "使用 GitHub 继续"),
                        ("apple", "使用 Apple 继续"),
                        ("x", "使用 X 继续"),
                    ]
                    .into_iter()
                    .filter(|(id, _)| configured.iter().any(|value| value == id))
                    .peekable();
                    if supported.peek().is_none() {
                        ui.label(language.text("当前中继服务器未配置任何登录方式。"));
                    } else {
                        ui.label(RichText::new(language.text("选择登录方式，在浏览器完成授权。"))
                            .size(13.).color(palette.muted));
                        ui.add_space(3.);
                        let mut selected = None;
                        for (provider, label) in supported {
                            if ui
                                .add(Button::new(RichText::new(language.text(label)).strong())
                                    .min_size(vec2(ui.available_width(), 38.))
                                    .corner_radius(9))
                                .clicked()
                            {
                                selected = Some(provider);
                            }
                        }
                        if let Some(provider) = selected {
                            self.start_relay_login(ui.ctx(), provider);
                        }
                    }
                }
            }
            if let Some(note) = &self.relay_note {
                ui.add_space(4.);
                ui.add(Label::new(RichText::new(language.text(note)).color(palette.warn)).wrap());
            }

            ui.add_space(8.);
            ui.separator();
            ui.add_space(4.);
            egui::CollapsingHeader::new(language.text("中继服务器"))
                .id_salt("device login relay server")
                .default_open(normalized.is_err())
                .show(ui, |ui| {
                    ui.add_enabled_ui(self.login_pending.is_none(), |ui| {
                        action_dialog_field(
                            ui,
                            language.text("中继服务器地址"),
                            TextEdit::singleline(&mut self.relay_url)
                                .hint_text(input::hint_text(account::DEFAULT_RELAY_URL)),
                        );
                        if let Err(error) = normalized {
                            ui.label(RichText::new(language.text(&error)).color(palette.danger));
                        }
                        if ui.button(language.text("使用默认中继")).clicked() {
                            self.relay_url = account::DEFAULT_RELAY_URL.to_owned();
                        }
                    });
                });
            if ui.link(language.text("数据与隐私")).clicked() {
                self.open_privacy_dialog(ui.ctx());
            }
        });
    }

    pub(super) fn connect_to_device(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui);
        let language = self.language;
        let can_switch = self.can_switch_workspace();

        if let Some(pairing) = &self.pending_remote_pairing {
            if pairing_wait_card(ui, &pairing.verification_code) {
                self.pending_remote_pairing = None;
            }
            return;
        }

        if self.target_device_pending {
            surface(palette, palette.canvas, Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(language.text("正在连接…")).size(15.).strong());
                });
            });
            return;
        }

        if let Some(error) = &self.target_device_error {
            surface(palette, palette.danger_surface, Margin::symmetric(14, 10))
                .stroke(Stroke::NONE)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        Label::new(RichText::new(language.text(error)).color(palette.danger))
                            .wrap(),
                    );
                });
            ui.add_space(8.);
        }
        if let Some(device) = &self.remote {
            let mut return_to_local = false;
            surface(palette, palette.canvas, Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                device_status(ui, self.remote_error.is_none(), "已连接", "离线");
                ui.add_space(4.);
                ui.add(Label::new(RichText::new(device.name()).size(20.).strong()).wrap());
                ui.add(
                    Label::new(RichText::new(device.address()).size(12.).color(palette.muted))
                        .wrap(),
                );
                ui.add_space(8.);
                return_to_local = action_dialog_primary(ui, language.text("返回本机"), can_switch);
                if !can_switch {
                    ui.label(
                        RichText::new(language.text("有操作正在进行，请等待完成后切换设备。"))
                            .size(12.5)
                            .color(palette.muted),
                    );
                }
            });
            if return_to_local {
                self.return_to_local(ui.ctx());
                return;
            }
            ui.add_space(8.);
        }
        if self.gateway.remote_account().is_none() {
            self.render_login_gate(ui, "连接前请登录 Naro");
            return;
        }
        if !can_switch {
            ui.label(
                RichText::new(language.text("有操作正在进行，请等待完成后切换设备。"))
                    .size(12.5)
                    .color(palette.muted),
            );
            ui.add_space(4.);
        }

        if self.account_info.is_none() && self.account_error.is_none() {
            self.refresh_account_info(ui.ctx());
        }
        let mut refresh = false;
        let mut clicked_device_url = None;
        let devices = self.remote_device_choices();
        surface(palette, palette.canvas, Margin::same(16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(language.text("设备列表")).size(16.).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    refresh = ui
                        .add_enabled(self.account_loading.is_none(), Button::new(language.text("刷新")))
                        .clicked();
                });
            });

            if let Some(error) = &self.account_error {
                ui.add(
                    Label::new(RichText::new(language.text(error)).color(palette.danger)).wrap(),
                );
            }
            for (owned, title) in [(true, "我的电脑"), (false, "其他电脑")] {
                let group: Vec<_> = devices
                    .iter()
                    .filter(|device| device.owned == owned)
                    .collect();
                if !owned && group.is_empty() {
                    continue;
                }
                ui.add_space(8.);
                ui.label(
                    RichText::new(language.text(title))
                        .size(13.)
                        .color(palette.muted),
                );
                if group.is_empty() {
                    if self.account_loading.is_some() && self.account_info.is_none() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(language.text("正在加载电脑…"));
                        });
                    } else if self.account_info.is_some() && self.account_error.is_none() {
                        ui.label(
                            language
                                .text("在另一台电脑打开 Naro，登录同一账号后，它就会出现在这里。"),
                        );
                    }
                } else {
                    ui.add_space(8.);
                    device_icon_grid(ui, &group, 140., |ui, device, tile_width| {
                        ui.allocate_ui(vec2(tile_width, 112.), |ui| {
                            let is_current = self
                                .remote
                                .as_ref()
                                .is_some_and(|current| current.address() == device.address);
                            let online = device.online.unwrap_or(true);
                            let enabled = can_switch && online && !is_current;
                            let sense = if enabled {
                                egui::Sense::click()
                            } else {
                                egui::Sense::hover()
                            };
                            let (rect, mut resp) =
                                ui.allocate_exact_size(vec2(tile_width, 112.), sense);
                            let fill = if is_current {
                                palette.tint
                            } else if enabled && resp.hovered() {
                                palette.soft
                            } else {
                                palette.paper
                            };
                            let stroke = if is_current || (enabled && resp.hovered()) {
                                Stroke::new(1., palette.tint_line)
                            } else {
                                Stroke::new(1., palette.line)
                            };
                            ui.painter()
                                .rect(rect, 12., fill, stroke, StrokeKind::Inside);

                            let badge = Rect::from_center_size(
                                egui::pos2(rect.center().x, rect.top() + 34.),
                                vec2(38., 38.),
                            );
                            let badge_fill = if is_current {
                                palette.paper
                            } else {
                                palette.tint
                            };
                            ui.painter().rect_filled(badge, 10., badge_fill);
                            Icon::Desktop.paint_scaled(
                                ui.painter(),
                                badge.center(),
                                1.25,
                                if online {
                                    palette.accent
                                } else {
                                    palette.muted
                                },
                            );
                            if let Some(is_online) = device.online {
                                let dot_center = egui::pos2(badge.right() - 1., badge.top() + 1.);
                                ui.painter().circle_filled(dot_center, 4.5, fill);
                                ui.painter().circle_filled(
                                    dot_center,
                                    3.,
                                    if is_online {
                                        palette.online
                                    } else {
                                        palette.muted
                                    },
                                );
                            }

                            let text_rect = Rect::from_min_max(
                                egui::pos2(rect.left() + 10., badge.bottom() + 9.),
                                egui::pos2(rect.right() - 10., rect.bottom() - 10.),
                            );
                            ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
                                ui.vertical_centered(|ui| {
                                    ui.spacing_mut().item_spacing.y = 3.;
                                    let name_color = if online {
                                        palette.ink
                                    } else {
                                        palette.muted
                                    };
                                    ui.add(
                                        Label::new(
                                            RichText::new(device.name)
                                                .strong()
                                                .size(13.)
                                                .color(name_color),
                                        )
                                        .truncate(),
                                    );
                                    let (status_text, status_color) = if is_current {
                                        (language.text("已连接"), palette.accent)
                                    } else if !online {
                                        (language.text("离线"), palette.muted)
                                    } else if can_switch {
                                        (language.text("连接"), palette.accent)
                                    } else {
                                        (language.text("连接"), palette.muted)
                                    };
                                    ui.add(
                                        Label::new(
                                            RichText::new(status_text)
                                                .size(11.5)
                                                .color(status_color),
                                        )
                                        .truncate(),
                                    );
                                });
                            });

                            if enabled {
                                resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                clicked_device_url = Some(device.address.clone());
                            }
                            resp.on_hover_text(&device.address);
                        });
                    });
                }
            }
        });
        if refresh {
            self.refresh_account_info(ui.ctx());
        }
        if let Some(url) = clicked_device_url {
            self.connect_known_device(ui.ctx(), url);
            return;
        }
        ui.add_space(8.);
        let (submit, changed) = invite_connection_form(ui, &mut self.target_device_url, can_switch);
        if changed {
            self.target_device_error = None;
        }
        if submit {
            self.connect_device_by_invite(ui.ctx());
        }
    }

    pub(super) fn pending_pairing_modal(&mut self, ctx: &egui::Context) {
        if self.gateway.remote().status().connected {
            ctx.request_repaint_after(Duration::from_millis(600));
        }
        let Some(pending) = self.gateway.pairing_window_status().pending else {
            return;
        };
        let palette = Palette::from_context(ctx);
        let language = self.language;
        egui::Modal::new(egui::Id::new("naro pending pairing modal"))
            .frame(popup(palette, Margin::same(22)).corner_radius(18))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 64.).clamp(1., 420.));
                ui.add(
                    Label::new(
                        RichText::new(language.text("新设备请求连接这台电脑"))
                            .size(18.)
                            .strong(),
                    )
                    .wrap(),
                );
                let client = format!("{} · {}", pending.client_name, pending.client_type);
                ui.add(Label::new(RichText::new(&client).size(14.)).truncate())
                    .on_hover_text(client);
                ui.add_space(10.);
                surface(palette, palette.tint, Margin::same(12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(language.text("两端核对码"))
                            .size(13.)
                            .color(palette.muted),
                    );
                    ui.label(
                        RichText::new(&pending.verification_code)
                            .monospace()
                            .size(26.)
                            .strong()
                            .color(palette.accent),
                    );
                });
                ui.add_space(7.);
                ui.add(
                    Label::new(
                        RichText::new(language.text(
                            "允许后，该设备可以远程查看会话并发起任务。请确认核对码与对方设备一致。",
                        ))
                        .size(13.)
                        .color(palette.muted),
                    )
                    .wrap(),
                );
                if let Some(note) = &self.relay_note {
                    ui.add(
                        Label::new(RichText::new(language.text(note)).size(13.).color(palette.warn))
                            .wrap(),
                    );
                }
                ui.add_space(12.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_dialog_primary(ui, language.text("允许"), true) {
                        let notice =
                            match self.gateway.approve_pending_pairing(&pending.request_id) {
                                Ok(client) => {
                                    language.format("已授权 {name}", &[("name", &client.name)])
                                }
                                Err(err) => err,
                            };
                        self.relay_note = Some(notice);
                    }
                    if ui
                        .add(Button::new(language.text("拒绝")).min_size(vec2(80., 36.)))
                        .clicked()
                    {
                        let notice =
                            match self.gateway.deny_pending_pairing(&pending.request_id) {
                                Ok(()) => language.text("已拒绝该设备的配对请求。").to_owned(),
                                Err(err) => err,
                            };
                        self.relay_note = Some(notice);
                    }
                });
            });
    }

    pub(super) fn privacy_modal(&mut self, ctx: &egui::Context) {
        if !self.privacy_dialog {
            return;
        }
        let palette = Palette::from_context(ctx);
        let language = self.language;
        let modal = egui::Modal::new(egui::Id::new("naro privacy modal"))
            .frame(popup(palette, Margin::same(20)).corner_radius(18))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 64.).clamp(300., 520.));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(language.text("数据与隐私")).size(19.).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        Icon::Close
                            .button(ui, language.text("关闭"), palette.muted)
                            .clicked()
                    })
                    .inner
                })
                .inner
                .then_some(true)
                .unwrap_or_else(|| {
                    ui.add_space(8.);
                    ui.add(
                        Label::new(
                            RichText::new(language.text(
                                "Naro 会保存你的登录方式和平台提供的用户标识，用于识别你。连接电脑后，还会保存这台电脑与你的关联。",
                            ))
                            .strong(),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.);
                    let relay_url = self
                        .privacy_info
                        .as_ref()
                        .map(|p| p.relay_url.as_str())
                        .unwrap_or(self.relay_url.as_str());
                    ui.label(
                        RichText::new(language.format("中继服务器：{url}", &[("url", relay_url)]))
                            .size(12.5)
                            .color(palette.muted),
                    );
                    ui.add_space(6.);
                    ui.add(
                        Label::new(
                            RichText::new(language.text(
                                "• 云端保存：内部用户 ID、第三方登录方式与稳定用户标识（默认不保存邮箱、姓名或头像）、名下电脑归属与可撤销接入凭证哈希、活跃登录会话哈希。",
                            ))
                            .size(12.5),
                        )
                        .wrap(),
                    );
                    ui.add(
                        Label::new(
                            RichText::new(language.text(
                                "• 会话内容转发：任务提示词、回复、附件与文件预览通过 WSS 内存转发，不写入中继存储，但中继服务器在转发过程中可读取明文流量。",
                            ))
                            .size(12.5),
                        )
                        .wrap(),
                    );
                    let log_text = self
                        .privacy_info
                        .as_ref()
                        .map(|p| p.proxy_logs.as_str())
                        .unwrap_or(
                            "• 代理访问日志：官方与自托管反向代理按各自配置保留标准访问日志；应用与代理不记录密码、令牌、Cookie、授权码、邀请秘密、任务正文或附件内容。",
                        );
                    ui.add(Label::new(RichText::new(log_text).size(12.5)).wrap());
                    ui.add(
                        Label::new(
                            RichText::new(language.text(
                                "• 账号删除：在「设置 → 登录与隐私」可随时删除 Naro 账号及云端数据并切断远程连接；本机项目文件与 CLI 历史不受影响。",
                            ))
                            .size(12.5),
                        )
                        .wrap(),
                    );
                    ui.add_space(10.);
                    ui.button(language.text("知道了")).clicked()
                })
            });
        if modal.inner || modal.should_close() {
            self.privacy_dialog = false;
        }
    }
}

pub(super) fn device_icon_grid<T>(
    ui: &mut Ui,
    items: &[T],
    min_tile_width: f32,
    mut draw_tile: impl FnMut(&mut Ui, &T, f32),
) {
    let gap = 12.;
    let avail = ui.available_width().max(min_tile_width);
    let cols = ((avail + gap) / (min_tile_width + gap))
        .floor()
        .max(2.) as usize;
    let tile_width = ((avail - gap * (cols - 1) as f32) / cols as f32).max(100.);
    for (row_idx, row) in items.chunks(cols).enumerate() {
        if row_idx > 0 {
            ui.add_space(gap);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            for (col_idx, item) in row.iter().enumerate() {
                if col_idx > 0 {
                    ui.add_space(gap);
                }
                draw_tile(ui, item, tile_width);
            }
        });
    }
}

pub(super) fn invite_card(ui: &mut Ui, qr: Option<&egui::TextureHandle>, link: &str) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    surface(palette, palette.tint, Margin::same(12))
        .stroke(Stroke::new(1., palette.tint_line))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let show_copy = |ui: &mut Ui| {
                let heading = if qr.is_some() {
                    "扫码或复制完整邀请"
                } else {
                    "邀请链接"
                };
                ui.add(
                    Label::new(RichText::new(language.text(heading)).size(15.).strong()).wrap(),
                );
                ui.add(
                    Label::new(
                        RichText::new(language.text(
                            "对方登录自己的 Naro 账号，扫码或粘贴邀请链接。请在本机核对验证码并点击「允许」。",
                        ))
                        .size(13.)
                        .color(palette.muted),
                    )
                    .wrap(),
                );
                ui.add_space(6.);
                let copy_id = ui.make_persistent_id(("device invite copied", link));
                let now = ui.input(|input| input.time);
                let show_copied = ui
                    .data(|data| data.get_temp::<f64>(copy_id))
                    .is_some_and(|until| now < until);
                let label = if show_copied { "已复制" } else { "复制完整邀请" };
                if action_dialog_primary(ui, language.text(label), true) {
                    ui.ctx().copy_text(link.to_owned());
                    ui.data_mut(|data| data.insert_temp(copy_id, now + 1.5));
                    ui.ctx().request_repaint();
                }
                if show_copied {
                    ui.ctx()
                        .request_repaint_after(Duration::from_millis(1500));
                }
            };
            match qr {
                Some(texture) if ui.available_width() >= 442. => {
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), QR_TARGET_SIZE + 8.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            PairingQr::paint(texture, ui);
                            ui.add_space(8.);
                            ui.vertical(show_copy);
                        },
                    );
                }
                Some(texture) => {
                    PairingQr::paint(texture, ui);
                    ui.add_space(6.);
                    show_copy(ui);
                }
                None => show_copy(ui),
            }
        });
}

pub(super) fn format_unix_time(ts: u64) -> String {
    i64::try_from(ts)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(format_local_time)
        .unwrap_or_else(|| "—".to_owned())
}

pub(super) fn show_device_modal(
    ctx: &egui::Context,
    tab: &mut DeviceTab,
    opacity: f32,
    body: impl FnOnce(&mut Ui, DeviceTab),
    footer: impl FnOnce(&mut Ui),
) -> egui::ModalResponse<bool> {
    let palette = Palette::from_context(ctx);
    let screen = ctx.content_rect();
    egui::Modal::new(egui::Id::new("device connection"))
        .frame(popup(palette, Margin::same(22)).corner_radius(18))
        .backdrop_color(palette.backdrop.gamma_multiply(opacity))
        .show(ctx, |ui| {
            let language = Language::in_ui(ui);
            ui.set_width((screen.width() - 76.).clamp(1., 544.));
            // Give the scroll area room to grow as the device list or invite loads.
            ui.set_max_height((screen.height() - 76.).max(1.));
            let close = ui
                .horizontal(|ui| {
                    let (icon, _) = ui.allocate_exact_size(vec2(34., 34.), egui::Sense::hover());
                    ui.painter().rect_filled(icon, 9., palette.tint);
                    Icon::Devices.paint(ui.painter(), icon.center(), palette.accent);
                    ui.add_space(4.);
                    ui.label(RichText::new(language.text("设备连接")).size(21.).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        Icon::Close
                            .button(ui, language.text("关闭"), palette.muted)
                            .clicked()
                    })
                    .inner
                })
                .inner;
            ui.add_space(12.);
            let tabs = [DeviceTab::Connect, DeviceTab::PairThisComputer]
                .map(|choice| (choice, language.text(choice.label())));
            if let Some(next) = segmented_bar(ui, *tab, &tabs) {
                *tab = next;
            }
            ui.add_space(12.);
            egui::ScrollArea::vertical()
                .scroll_source(SCROLL_SOURCE)
                .id_salt(*tab)
                .auto_shrink([false, true])
                .max_height((screen.height() - 226.).max(1.))
                .show(ui, |ui| body(ui, *tab));
            if *tab == DeviceTab::PairThisComputer {
                ui.add_space(6.);
                ui.separator();
                ui.add_space(4.);
                footer(ui);
            }
            close
        })
}

pub(super) fn device_status(
    ui: &mut Ui,
    online: bool,
    online_label: &str,
    offline_label: &str,
) -> egui::Response {
    let palette = Palette::of(ui);
    let (label, fill, dot) = if online {
        (online_label, palette.online_bg, palette.online)
    } else {
        (offline_label, palette.soft, palette.muted)
    };
    let ink = if online { palette.ink } else { palette.muted };
    let label = Language::in_ui(ui).text(label);
    let galley = ui
        .fonts_mut(|fonts| fonts.layout_no_wrap(label.to_owned(), FontId::proportional(12.), ink));
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + vec2(29., 6.), egui::Sense::hover());
    ui.painter().rect_filled(rect, rect.height() / 2., fill);
    ui.painter()
        .circle_filled(egui::pos2(rect.left() + 10., rect.center().y), 3., dot);
    ui.painter().galley(rect.min + vec2(19., 3.), galley, ink);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, label));
    response
}

pub(super) fn invite_connection_form(ui: &mut Ui, invite: &mut String, enabled: bool) -> (bool, bool) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    surface(palette, palette.paper, Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(language.text("用邀请链接连接")).size(16.).strong());
            ui.add(
                Label::new(
                    RichText::new(language.text(
                        "在目标电脑打开「设备连接 → 让其他设备连本机」，点击「添加设备」并复制邀请链接。",
                    ))
                    .size(13.)
                    .color(palette.muted),
                )
                .wrap(),
            );
            ui.add_space(8.);
            let input = action_dialog_field(
                ui,
                language.text("邀请链接"),
                TextEdit::singleline(invite)
                    .hint_text(input::hint_text(language.text("粘贴目标电脑的邀请链接"))),
            );
            ui.add_space(6.);
            let can_submit = enabled && !invite.trim().is_empty();
            let clicked = ui
                .horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        action_dialog_primary(ui, language.text("申请配对连接"), can_submit)
                    })
                    .inner
                })
                .inner;
            let enter = input.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            (can_submit && (clicked || enter), input.changed())
        })
        .inner
}

pub(super) fn pairing_wait_card(ui: &mut Ui, code: &str) -> bool {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    surface(palette, palette.tint, Margin::same(16))
        .stroke(Stroke::new(1., palette.tint_line))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(language.text("等待目标电脑确认…"))
                        .size(16.)
                        .strong(),
                );
            });
            ui.add_space(6.);
            ui.label(
                RichText::new(language.text("核对码"))
                    .size(12.)
                    .color(palette.muted),
            );
            ui.label(
                RichText::new(code)
                    .monospace()
                    .size(27.)
                    .strong()
                    .color(palette.accent),
            );
            ui.add(
                Label::new(
                    RichText::new(language.text("请在目标电脑核对上方验证码并点击「允许」。"))
                        .size(13.)
                        .color(palette.muted),
                )
                .wrap(),
            );
            ui.add_space(6.);
            ui.button(language.text("取消")).clicked()
        })
        .inner
}

