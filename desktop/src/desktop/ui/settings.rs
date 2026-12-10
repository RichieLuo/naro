use super::model_picker::{ModelPicker, ModelPickerChange, ModelPickerMode, ModelPickerResponse};
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(in crate::desktop) enum SettingsTab {
    #[default]
    General,
    Session,
    Notifications,
    Privacy,
    Cli,
    Updates,
}

impl SettingsTab {
    const ALL: [Self; 6] = [
        Self::General,
        Self::Session,
        Self::Notifications,
        Self::Privacy,
        Self::Cli,
        Self::Updates,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::General => "通用",
            Self::Session => "会话",
            Self::Notifications => "通知",
            Self::Privacy => "登录与隐私",
            Self::Cli => "CLI",
            Self::Updates => "软件更新",
        }
    }

    pub(super) fn subtitle(self) -> &'static str {
        match self {
            Self::General => "管理界面语言与外观主题。",
            Self::Session => "配置默认引擎、模型、发送行为与任务路由。",
            Self::Notifications => "管理权限审批、提问提醒与应用内气泡通知。",
            Self::Privacy => "管理云端账号、数据说明与远程访问权限。",
            Self::Cli => "配置本机 CLI 路径、网络代理与历史会话导入。",
            Self::Updates => "查看当前版本并检查或安装 Naro 更新。",
        }
    }

    pub(super) fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Sliders,
            Self::Session => Icon::Chat,
            Self::Notifications => Icon::Bell,
            Self::Privacy => Icon::ShieldCheck,
            Self::Cli => Icon::Terminal,
            Self::Updates => Icon::Refresh,
        }
    }
}

pub(super) struct SettingsSearchEntry {
    pub(super) tab: SettingsTab,
    pub(super) title: &'static str,
    pub(super) description: &'static str,
    pub(super) keywords: &'static str,
}

const SETTINGS_SEARCH_ENTRIES: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        tab: SettingsTab::General,
        title: "界面语言",
        description: "切换 Naro 桌面端显示语言。",
        keywords: "language locale english chinese japanese i18n",
    },
    SettingsSearchEntry {
        tab: SettingsTab::General,
        title: "外观",
        description: "跟随当前设备的系统外观，切换后立即生效。",
        keywords: "appearance theme dark light system color",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Session,
        title: "默认引擎",
        description: "配置新建会话时默认使用的 AI 引擎。",
        keywords: "engine provider codex claude antigravity grok deepseek muse",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Session,
        title: "默认模型",
        description: "按引擎配置新建会话的默认模型与思考强度。",
        keywords: "model reasoning effort default session",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Session,
        title: "思考强度显示",
        description: "切换思考强度的颜色或文字显示方式。",
        keywords: "thinking effort display color text",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Session,
        title: "回复期间的发送方式",
        description: "加入队列会在当前回复结束后发送。引导会话会把消息送入正在回复的当前轮。",
        keywords: "queue steer send mode message composer",
    },
    // 路由组设置入口暂时屏蔽
    /*
    SettingsSearchEntry {
        tab: SettingsTab::Session,
        title: "任务模型路由组",
        description: "可配置多个不同路由组，全局启用或按会话单独指定。规则修改从下一轮生效。",
        keywords: "routing group classifier rule intent json split",
    },
    */
    SettingsSearchEntry {
        tab: SettingsTab::Notifications,
        title: "启用通知",
        description: "焦点不在触发的会话内时提醒：在 Naro 内显示右上角气泡，切出应用后发送系统通知。",
        keywords: "notification toast alert system",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Notifications,
        title: "需要权限审批时通知",
        description: "会话请求执行命令、修改文件等权限审批时弹出提醒。",
        keywords: "approval permission notify",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Notifications,
        title: "需要回答问题时通知",
        description: "会话提出问题并等待你回答时弹出提醒。",
        keywords: "question prompt notify",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Notifications,
        title: "测试通知",
        description: "分别测试右上角应用内气泡与系统通知气泡。",
        keywords: "test notification preview",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Privacy,
        title: "登录与云端数据",
        description: "查看当前登录方式、数据与隐私说明，或退出登录与删除账号。",
        keywords: "account login cloud privacy logout delete relay",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Privacy,
        title: "允许远程访问文件",
        description: "允许其他设备浏览目录、搜索和预览这台电脑上的文件。",
        keywords: "remote file access permission browse",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Privacy,
        title: "允许远程访问 Git",
        description: "允许其他设备查看 Git 状态和差异，并执行 Git 操作。",
        keywords: "remote git access diff permission",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Cli,
        title: "CLI 路径",
        description: "打开设置时自动补全空白路径；多个结果只选第一个，可手动修改。",
        keywords: "cli path executable binary codex claude antigravity",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Cli,
        title: "CLI 网络代理",
        description: "用于本机 AI CLI。留空时沿用启动环境。",
        keywords: "proxy http https socks network",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Cli,
        title: "从本机 CLI 导入会话",
        description: "按需扫描 Codex、Claude Code 或 Antigravity 的本机历史并单向导入到 Naro，不会修改原生 CLI 数据。",
        keywords: "import session history cli migrate",
    },
    SettingsSearchEntry {
        tab: SettingsTab::Updates,
        title: "软件更新",
        description: "查看当前版本并检查或安装 Naro 更新。",
        keywords: "update version upgrade release restart",
    },
];

pub(super) fn settings_search_matches(
    query: &str,
    language: Language,
    allow_cli_import: bool,
) -> Vec<&'static SettingsSearchEntry> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|part| part.to_lowercase())
        .filter(|part| !part.is_empty())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    SETTINGS_SEARCH_ENTRIES
        .iter()
        .filter(|entry| allow_cli_import || entry.title != "从本机 CLI 导入会话")
        .filter(|entry| {
            let haystack = format!(
                "{} {} {} {} {} {} {}",
                entry.title,
                language.text(entry.title),
                entry.description,
                language.text(entry.description),
                entry.tab.label(),
                language.text(entry.tab.label()),
                entry.keywords,
            )
            .to_lowercase();
            tokens.iter().all(|token| haystack.contains(token))
        })
        .collect()
}

pub(super) fn settings_modal_layout(screen: Rect) -> (f32, f32, f32) {
    let margin_x = if screen.width() < 560. { 24. } else { 48. };
    let margin_y = if screen.height() < 520. { 32. } else { 56. };
    let max_width = (screen.width() - margin_x).max(320.);
    let max_height = (screen.height() - margin_y).max(320.);
    let width = (screen.width() * 0.72).clamp(680., 940.).min(max_width);
    let height = (screen.height() * 0.80).clamp(480., 700.).min(max_height);
    let nav_width = if width < 640. { 164. } else { 204. };
    (width, height, nav_width)
}

pub(super) fn settings_sidebar_width(ctx: &egui::Context) -> f32 {
    let max_width = sidebar_max_width(ctx);
    egui::containers::panel::PanelState::load(ctx, egui::Id::new("sidebar"))
        .map(|state| state.rect.width())
        .unwrap_or(SIDEBAR_DEFAULT_WIDTH)
        .clamp(SIDEBAR_MIN_WIDTH, max_width)
}

impl Desktop {
    pub(super) fn settings(&mut self, ctx: &egui::Context) {
        if self.settings_page.is_none() {
            return;
        }
        let palette = Palette::from_context(ctx);
        let language = self.language;
        let appearance = self.appearance;
        let scope = self.model_catalog_scope();
        let available_engines = self.available_engines();
        let model_key = self.new_session_model_key().to_owned();
        let original_engine = self
            .new_session_defaults
            .get(&model_key)
            .and_then(|defaults| defaults.engine);
        let mut default_engine = original_engine;
        let picker_provider = self
            .settings_page
            .as_ref()
            .and_then(|page| page.default_model_provider)
            .or(default_engine)
            .filter(|provider| available_engines.contains(provider))
            .or_else(|| available_engines.first().copied())
            .unwrap_or(self.view.target_provider);
        let has_update = self.updates.has_update();
        let acct = self.gateway.remote_account();
        let allow_cli_import = self.remote.is_none();
        let has_child_modal = self.privacy_dialog
            || self.cli_import.is_some()
            || self
                .settings_page
                .as_ref()
                .is_some_and(|page| page.routing_import.is_some());

        let mut close_clicked = false;
        let mut model_picker = None;
        let mut save = false;
        let mut save_paths = false;
        let mut routing_save_global: Option<Option<String>> = None;
        let mut routing_upsert_group: Option<crate::routing::RoutingGroup> = None;
        let mut routing_delete_group: Option<String> = None;
        let mut export_routing_group = None;
        let mut save_current_routing_group = false;
        let mut refresh_routing_models = false;
        let mut restart = false;
        let mut refresh_account = false;
        let mut open_privacy = false;
        let mut open_cli_import = false;
        let mut do_logout = false;
        let mut do_delete_account = false;

        let (modal_width, modal_height, nav_width) = settings_modal_layout(ctx.content_rect());
        let content_width = (modal_width - nav_width).max(1.);
        let modal_radius: u8 = 16;

        let modal = egui::Modal::new(egui::Id::new("settings modal"))
            .frame(popup(palette, Margin::ZERO).corner_radius(modal_radius))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                let Some(page) = &mut self.settings_page else {
                    return;
                };
                let defaults = self.new_session_defaults.get(&model_key);
                let shell = ui.allocate_ui_with_layout(
                    vec2(modal_width, modal_height),
                    Layout::left_to_right(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing = vec2(0., 0.);

                        // Left navigation rail (Antigravity-style settings sidebar).
                        let nav_response = ui.allocate_ui_with_layout(
                            vec2(nav_width, modal_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                egui::Frame::new()
                                    .fill(palette.sidebar)
                                    .corner_radius(egui::CornerRadius {
                                        nw: modal_radius,
                                        sw: modal_radius,
                                        ne: 0,
                                        se: 0,
                                    })
                                    .inner_margin(Margin {
                                        left: 12,
                                        right: 12,
                                        top: 14,
                                        bottom: 12,
                                    })
                                    .show(ui, |ui| {
                                        let inner_width = (nav_width - 24.).max(1.);
                                        let inner_height = (modal_height - 26.).max(1.);
                                        ui.set_min_size(vec2(inner_width, inner_height));
                                        ui.set_max_size(vec2(inner_width, inner_height));
                                        ui.spacing_mut().item_spacing = vec2(6., 3.);

                                        // Search settings input.
                                        settings_search_box(
                                            ui,
                                            &mut page.search_query,
                                            language,
                                            palette,
                                        );
                                        ui.add_space(10.);

                                        egui::Frame::new()
                                            .inner_margin(Margin::symmetric(8, 2))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(language.text("设置"))
                                                        .size(11.5)
                                                        .color(palette.muted),
                                                );
                                            });
                                        ui.add_space(2.);

                                        let searching = !page.search_query.trim().is_empty();
                                        for choice in SettingsTab::ALL {
                                            let selected = !searching && page.tab == choice;
                                            let icon = choice.icon();
                                            let label = RichText::new(language.text(choice.label()))
                                                .size(13.)
                                                .color(if selected {
                                                    palette.accent
                                                } else {
                                                    palette.ink
                                                });
                                            let label = if selected { label.strong() } else { label };
                                            let button = ui
                                                .scope(|ui| {
                                                    if selected {
                                                        let inactive =
                                                            &mut ui.visuals_mut().widgets.inactive;
                                                        inactive.weak_bg_fill = palette.tint;
                                                        inactive.bg_fill = palette.tint;
                                                        inactive.bg_stroke =
                                                            Stroke::new(1., palette.tint_line);
                                                    }
                                                    Button::new((
                                                        icon.atom(),
                                                        label,
                                                        egui::Atom::grow(),
                                                    ))
                                                    .corner_radius(8)
                                                    .min_size(vec2(inner_width, 32.))
                                                    .selected(selected)
                                                    .frame_when_inactive(selected)
                                                    .atom_ui(ui)
                                                })
                                                .inner;
                                            let icon_color = if selected {
                                                palette.accent
                                            } else if button.response.hovered() {
                                                palette.ink
                                            } else {
                                                palette.muted
                                            };
                                            icon.paint_in(ui, &button, icon_color);
                                            if choice == SettingsTab::Updates && has_update {
                                                ui.painter().circle_filled(
                                                    button.response.rect.right_center()
                                                        - vec2(12., 0.),
                                                    3.,
                                                    palette.accent,
                                                );
                                            }
                                            if button.response.clicked() {
                                                page.tab = choice;
                                                page.search_query.clear();
                                            }
                                        }

                                        // Bottom-aligned version & account footer.
                                        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                                            ui.spacing_mut().item_spacing = vec2(6., 4.);
                                            egui::Frame::new()
                                                .inner_margin(Margin::symmetric(8, 2))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "Naro v{}",
                                                            crate::update::CURRENT_VERSION
                                                        ))
                                                        .size(11.5)
                                                        .color(palette.muted),
                                                    );
                                                });
                                            if let Some(acct) = &acct {
                                                let provider_name =
                                                    super::account::provider_display_name(
                                                        &acct.provider,
                                                    );
                                                let footer_btn = ui.add(
                                                    Button::new((
                                                        egui::Atom::custom(
                                                            egui::Id::new("settings-acct-dot"),
                                                            vec2(10., 10.),
                                                        ),
                                                        RichText::new(provider_name)
                                                            .size(12.)
                                                            .color(palette.ink),
                                                        egui::Atom::grow(),
                                                    ))
                                                    .corner_radius(8)
                                                    .min_size(vec2(inner_width, 30.))
                                                    .frame_when_inactive(false),
                                                );
                                                let dot_center = egui::pos2(
                                                    footer_btn.rect.left() + 14.,
                                                    footer_btn.rect.center().y,
                                                );
                                                ui.painter().circle_filled(
                                                    dot_center,
                                                    3.5,
                                                    palette.online,
                                                );
                                                if footer_btn.clicked() {
                                                    page.tab = SettingsTab::Privacy;
                                                    page.search_query.clear();
                                                }
                                                let (sep_rect, _) = ui.allocate_exact_size(
                                                    vec2(inner_width, 1.),
                                                    egui::Sense::hover(),
                                                );
                                                ui.painter().hline(
                                                    sep_rect.x_range(),
                                                    sep_rect.center().y,
                                                    Stroke::new(1., palette.line),
                                                );
                                            }
                                        });
                                    });
                            },
                        );

                        // Right content pane.
                        let content_bg = palette.paper;
                        ui.allocate_ui_with_layout(
                            vec2(content_width, modal_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                egui::Frame::new()
                                    .fill(content_bg)
                                    .corner_radius(egui::CornerRadius {
                                        nw: 0,
                                        sw: 0,
                                        ne: modal_radius,
                                        se: modal_radius,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_min_size(vec2(content_width, modal_height));
                                        ui.set_max_size(vec2(content_width, modal_height));
                                        ui.spacing_mut().item_spacing = vec2(0., 0.);

                                        let query = page.search_query.trim().to_owned();
                                        let matches = if query.is_empty() {
                                            Vec::new()
                                        } else {
                                            settings_search_matches(
                                                &query,
                                                language,
                                                allow_cli_import,
                                            )
                                        };

                                        // Fixed modal content header with title, subtitle, and close button.
                                        egui::Frame::new()
                                            .inner_margin(Margin {
                                                left: 28,
                                                right: 18,
                                                top: 18,
                                                bottom: 12,
                                            })
                                            .show(ui, |ui| {
                                                let header_w = (content_width - 46.).max(1.);
                                                ui.allocate_ui_with_layout(
                                                    vec2(header_w, 0.),
                                                    Layout::right_to_left(Align::Min),
                                                    |ui| {
                                                        ui.set_width(header_w);
                                                        if Icon::Close
                                                            .button(
                                                                ui,
                                                                language.text("关闭"),
                                                                palette.muted,
                                                            )
                                                            .clicked()
                                                        {
                                                            close_clicked = true;
                                                        }
                                                        let title_width =
                                                            ui.available_width().max(1.);
                                                        ui.allocate_ui_with_layout(
                                                            vec2(title_width, 0.),
                                                            Layout::top_down(Align::Min),
                                                            |ui| {
                                                                ui.set_width(title_width);
                                                                ui.spacing_mut().item_spacing =
                                                                    vec2(0., 4.);
                                                                let title = if query.is_empty() {
                                                                    language.text(page.tab.label())
                                                                } else {
                                                                    language.text("搜索设置")
                                                                };
                                                                ui.label(
                                                                    RichText::new(title)
                                                                        .size(19.)
                                                                        .strong()
                                                                        .color(palette.ink),
                                                                );
                                                                let subtitle = if query.is_empty() {
                                                                    language
                                                                        .text(page.tab.subtitle())
                                                                        .to_owned()
                                                                } else {
                                                                    language.format(
                                                                        "找到 {count} 项相关设置",
                                                                        &[(
                                                                            "count",
                                                                            &matches
                                                                                .len()
                                                                                .to_string(),
                                                                        )],
                                                                    )
                                                                };
                                                                ui.add(
                                                                    Label::new(
                                                                        RichText::new(subtitle)
                                                                            .size(12.5)
                                                                            .color(palette.muted),
                                                                    )
                                                                    .wrap(),
                                                                );
                                                            },
                                                        );
                                                    },
                                                );
                                            });

                                        // Scrollable content body constrained to remaining modal height.
                                        let scroll_height = ui.available_height().max(1.);
                                        egui::ScrollArea::vertical()
                                            .scroll_source(SCROLL_SOURCE)
                                            .id_salt((
                                                "settings page",
                                                page.tab,
                                                !query.is_empty(),
                                            ))
                                            .max_height(scroll_height)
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
                                                                ui.spacing_mut().item_spacing =
                                                                    vec2(8., 0.);
                                                                if !query.is_empty() {
                                                                    if let Some(target_tab) =
                                                                        render_settings_search_results(
                                                                            ui, &matches, language,
                                                                            palette,
                                                                        )
                                                                    {
                                                                        page.tab = target_tab;
                                                                        page.search_query.clear();
                                                                    }
                                                                    return;
                                                                }
                                                                match page.tab {
                                            SettingsTab::General => {
                                                settings_card(ui, |ui| {
                                                    settings_row(
                                                        ui,
                                                        language.text("界面语言"),
                                                        None,
                                                        |ui| {
                                                            egui::ComboBox::from_id_salt(
                                                                "interface language",
                                                            )
                                                            .width(164.)
                                                            .selected_text(self.language.name())
                                                            .show_ui(ui, |ui| {
                                                                for choice in Language::ALL {
                                                                    ui.selectable_value(
                                                                        &mut self.language,
                                                                        choice,
                                                                        choice.name(),
                                                                    );
                                                                }
                                                            });
                                                        },
                                                    );
                                                    settings_divider(ui);
                                                    settings_row(
                                                        ui,
                                                        language.text("外观"),
                                                        Some(language.text(
                                                            "跟随当前设备的系统外观，切换后立即生效。",
                                                        )),
                                                        |ui| {
                                                            let options = Appearance::ALL.map(
                                                                |choice| {
                                                                    (
                                                                        choice,
                                                                        language
                                                                            .text(choice.label()),
                                                                    )
                                                                },
                                                            );
                                                            settings_segmented(
                                                                ui,
                                                                "appearance",
                                                                &mut self.appearance,
                                                                &options,
                                                            );
                                                        },
                                                    );
                                                });
                                            }
                                            SettingsTab::Session => {
                                                settings_card(ui, |ui| {
                                                    settings_row(ui, language.text("默认引擎"), None, |ui| {
                                                        let selected_text = match default_engine {
                                                            None => language.text("自动选择").to_owned(),
                                                            Some(provider) if available_engines.contains(&provider) => {
                                                                provider.label().to_owned()
                                                            }
                                                            Some(provider) => {
                                                                format!("{} ({})", provider.label(), language.text("不可用"))
                                                            }
                                                        };
                                                        provider_combo(
                                                            ui,
                                                            default_engine,
                                                            egui::ComboBox::from_id_salt("default-session-engine")
                                                                .selected_text(selected_text),
                                                            |ui| {
                                                                ui.selectable_value(&mut default_engine, None, language.text("自动选择"));
                                                                for &provider in &available_engines {
                                                                    let option = Button::selectable(
                                                                        default_engine == Some(provider),
                                                                        (provider_logo(ui, provider), provider.label()),
                                                                    );
                                                                    if ui.add(option).clicked() {
                                                                        default_engine = Some(provider);
                                                                    }
                                                                }
                                                            },
                                                        );
                                                    });
                                                    settings_divider(ui);
                                                    model_picker = Some(default_model_setting(
                                                        ui,
                                                        picker_provider,
                                                        &available_engines,
                                                        &self.models,
                                                        self.model_catalogs.entry(&scope, picker_provider),
                                                        defaults.and_then(|defaults| defaults.models.get(&picker_provider)),
                                                    ));
                                                    settings_divider(ui);
                                                    settings_row(
                                                        ui,
                                                        language.text("思考强度显示"),
                                                        None,
                                                        |ui| {
                                                            settings_segmented(
                                                                ui,
                                                                "effort-display",
                                                                &mut self.show_effort_text,
                                                                &[
                                                                    (false, language.text("颜色")),
                                                                    (true, language.text("文字")),
                                                                ],
                                                            );
                                                        },
                                                    );
                                                    settings_divider(ui);
                                                    settings_row(
                                                        ui,
                                                        language.text("回复期间的发送方式"),
                                                        Some(language.text(
                                                            "加入队列会在当前回复结束后发送。引导会话会把消息送入正在回复的当前轮。",
                                                        )),
                                                        |ui| {
                                                            let options = [
                                                                (
                                                                    SendMode::Queue,
                                                                    language.text(
                                                                        SendMode::Queue.label(),
                                                                    ),
                                                                ),
                                                                (
                                                                    SendMode::Steer,
                                                                    language.text(
                                                                        SendMode::Steer.label(),
                                                                    ),
                                                                ),
                                                            ];
                                                            settings_segmented(
                                                                ui,
                                                                "send-mode",
                                                                &mut self.send_mode,
                                                                &options,
                                                            );
                                                        },
                                                    );
                                                });
                                                // 路由组设置区暂时屏蔽
                                                /*
                                                ui.add_space(16.);
                                                let all_models = aggregated_models(&self.models);
                                                if page.routing_config.groups.is_empty() {
                                                    let group = crate::routing::RoutingGroup::default();
                                                    page.routing_selected_group_id = Some(group.id.clone());
                                                    page.routing_timeout_text = group.classifier.timeout_ms.to_string();
                                                    page.routing_config.groups.push(group);
                                                }
                                                let selected_group_idx = page
                                                    .routing_selected_group_id
                                                    .as_deref()
                                                    .and_then(|id| {
                                                        page.routing_config
                                                            .groups
                                                            .iter()
                                                            .position(|g| g.id == id)
                                                    })
                                                    .unwrap_or(0);
                                                if page.routing_selected_group_id.as_deref()
                                                    != Some(page.routing_config.groups[selected_group_idx].id.as_str())
                                                {
                                                    let g = &page.routing_config.groups[selected_group_idx];
                                                    page.routing_selected_group_id = Some(g.id.clone());
                                                    page.routing_timeout_text = g.classifier.timeout_ms.to_string();
                                                    page.routing_editing_custom_rule = None;
                                                }
                                                settings_section(
                                                    ui,
                                                    language.text("任务模型路由组"),
                                                    Some(language.text(
                                                        "可配置多个不同路由组，全局启用或按会话单独指定。规则修改从下一轮生效。",
                                                    )),
                                                    |ui| {
                                                        settings_row(
                                                            ui,
                                                            language.text("全局启用路由组"),
                                                            Some(language.text(
                                                                "所有选择「跟随全局」的会话将默认使用此路由组，切换后立即生效。",
                                                            )),
                                                            |ui| {
                                                                let active_label = page
                                                                    .routing_config
                                                                    .active_group()
                                                                    .map(|g| g.name.clone())
                                                                    .unwrap_or_else(|| language.text("关闭（不全局启用）").to_owned());
                                                                egui::ComboBox::from_id_salt("routing-global-group")
                                                                    .width(240.)
                                                                    .selected_text(active_label)
                                                                    .show_ui(ui, |ui| {
                                                                        if ui
                                                                            .selectable_label(
                                                                                page.routing_config.active_group_id.is_none(),
                                                                                language.text("关闭（不全局启用）"),
                                                                            )
                                                                            .clicked()
                                                                            && page.routing_config.active_group_id.is_some()
                                                                        {
                                                                            page.routing_config.active_group_id = None;
                                                                            routing_save_global = Some(None);
                                                                        }
                                                                        let group_choices: Vec<(String, String)> = page
                                                                            .routing_config
                                                                            .groups
                                                                            .iter()
                                                                            .map(|g| (g.id.clone(), g.name.clone()))
                                                                            .collect();
                                                                        for (gid, gname) in group_choices {
                                                                            let is_active = page.routing_config.active_group_id.as_deref() == Some(gid.as_str());
                                                                            if ui.selectable_label(is_active, &gname).clicked() && !is_active {
                                                                                page.routing_config.active_group_id = Some(gid.clone());
                                                                                routing_save_global = Some(Some(gid));
                                                                            }
                                                                        }
                                                                    });
                                                            },
                                                        );
                                                        settings_divider(ui);
                                                        egui::Frame::new()
                                                            .inner_margin(Margin::symmetric(0, 12))
                                                            .show(ui, |ui| {
                                                                ui.set_width(ui.available_width());
                                                                let mut switch_to_group: Option<String> = None;
                                                                let mut create_group = false;
                                                                let mut duplicate_group = false;
                                                                let mut delete_current_group = false;
                                                                ui.scope(|ui| {
                                                                    ui.spacing_mut().item_spacing = vec2(8., 8.);
                                                                    ui.horizontal_wrapped(|ui| {
                                                                        let active_global = page.routing_config.active_group_id.clone();
                                                                        for (idx, group) in page.routing_config.groups.iter().enumerate() {
                                                                            let is_selected = idx == selected_group_idx;
                                                                            let is_global = active_global.as_deref() == Some(group.id.as_str());
                                                                            let text = if is_global {
                                                                                format!("★ {}", group.name)
                                                                            } else {
                                                                                group.name.clone()
                                                                            };
                                                                            if routing_group_tab(ui, &text, is_selected).clicked() && !is_selected {
                                                                                switch_to_group = Some(group.id.clone());
                                                                            }
                                                                        }
                                                                    });
                                                                });
                                                                ui.add_space(10.);
                                                                ui.scope(|ui| {
                                                                    ui.spacing_mut().item_spacing = vec2(8., 8.);
                                                                    ui.horizontal_wrapped(|ui| {
                                                                        if settings_tint_button(ui, language.text("+ 新建路由组")).clicked() {
                                                                            create_group = true;
                                                                        }
                                                                        if ui
                                                                            .add_enabled_ui(!page.routing_saving, |ui| {
                                                                                settings_secondary_button(ui, language.text("导入 JSON"))
                                                                            })
                                                                            .inner
                                                                            .clicked()
                                                                        {
                                                                            page.routing_import = Some(Default::default());
                                                                            page.routing_feedback = None;
                                                                        }
                                                                        if settings_secondary_button(ui, language.text("导出 JSON")).clicked() {
                                                                            let mut group = page.routing_config.groups[selected_group_idx].clone();
                                                                            export_routing_group = Some(match page.routing_timeout_text.trim().parse::<u64>() {
                                                                                Ok(timeout) => {
                                                                                    group.classifier.timeout_ms = timeout;
                                                                                    group.export_json()
                                                                                }
                                                                                Err(_) => Err("分类超时请输入有效的毫秒整数。".into()),
                                                                            });
                                                                        }
                                                                        if settings_secondary_button(ui, language.text("复制当前组")).clicked() {
                                                                            duplicate_group = true;
                                                                        }
                                                                        if page.routing_config.groups.len() > 1
                                                                            && settings_danger_button(ui, language.text("删除当前组")).clicked()
                                                                        {
                                                                            delete_current_group = true;
                                                                        }
                                                                    });
                                                                });
                                                                if switch_to_group.is_some() || create_group || duplicate_group {
                                                                    if let Ok(ms) = page.routing_timeout_text.trim().parse::<u64>() {
                                                                        page.routing_config.groups[selected_group_idx].classifier.timeout_ms = ms;
                                                                    }
                                                                }
                                                                if let Some(target_id) = switch_to_group {
                                                                    if let Some(g) = page.routing_config.group(&target_id) {
                                                                        page.routing_timeout_text = g.classifier.timeout_ms.to_string();
                                                                    }
                                                                    page.routing_selected_group_id = Some(target_id);
                                                                    page.routing_editing_custom_rule = None;
                                                                    page.routing_group_error = None;
                                                                } else if create_group {
                                                                    let num = page.routing_config.groups.len() + 1;
                                                                    let new_group = crate::routing::RoutingGroup {
                                                                        id: format!("group-{}", uuid::Uuid::new_v4().simple()),
                                                                        name: format!("路由组 {num}"),
                                                                        split_tasks: false,
                                                                        classifier: crate::routing::ClassifierConfig::default(),
                                                                        rules: Vec::new(),
                                                                    };
                                                                    page.routing_selected_group_id = Some(new_group.id.clone());
                                                                    page.routing_timeout_text = new_group.classifier.timeout_ms.to_string();
                                                                    page.routing_config.groups.push(new_group.clone());
                                                                    page.routing_editing_custom_rule = None;
                                                                    routing_upsert_group = Some(new_group);
                                                                } else if duplicate_group {
                                                                    let mut cloned = page.routing_config.groups[selected_group_idx].clone();
                                                                    cloned.id = format!("group-{}", uuid::Uuid::new_v4().simple());
                                                                    cloned.name = format!("{} 副本", cloned.name);
                                                                    for rule in &mut cloned.rules {
                                                                        rule.id = format!("rule-{}", uuid::Uuid::new_v4().simple());
                                                                    }
                                                                    page.routing_selected_group_id = Some(cloned.id.clone());
                                                                    page.routing_timeout_text = cloned.classifier.timeout_ms.to_string();
                                                                    page.routing_config.groups.push(cloned.clone());
                                                                    page.routing_editing_custom_rule = None;
                                                                    routing_upsert_group = Some(cloned);
                                                                } else if delete_current_group && page.routing_config.groups.len() > 1 {
                                                                    let removed = page.routing_config.groups.remove(selected_group_idx);
                                                                    if page.routing_config.active_group_id.as_deref() == Some(removed.id.as_str()) {
                                                                        page.routing_config.active_group_id = None;
                                                                    }
                                                                    let next_idx = selected_group_idx.min(page.routing_config.groups.len() - 1);
                                                                    let next_group = &page.routing_config.groups[next_idx];
                                                                    page.routing_selected_group_id = Some(next_group.id.clone());
                                                                    page.routing_timeout_text = next_group.classifier.timeout_ms.to_string();
                                                                    page.routing_editing_custom_rule = None;
                                                                    routing_delete_group = Some(removed.id);
                                                                }
                                                                if let Some(feedback) = page.routing_feedback {
                                                                    ui.add_space(4.);
                                                                    ui.label(language.text(feedback));
                                                                }
                                                                if let Some(error) = &page.routing_global_error {
                                                                    ui.add_space(4.);
                                                                    ui.label(
                                                                        RichText::new(error)
                                                                            .size(12.)
                                                                            .color(palette.warn),
                                                                    );
                                                                }
                                                            });
                                                    },
                                                );
                                                ui.add_space(14.);
                                                let current_idx = page
                                                    .routing_selected_group_id
                                                    .as_deref()
                                                    .and_then(|id| {
                                                        page.routing_config
                                                            .groups
                                                            .iter()
                                                            .position(|g| g.id == id)
                                                    })
                                                    .unwrap_or(0);
                                                let editing_title = format!(
                                                    "{} · {}",
                                                    language.text("路由组配置"),
                                                    page.routing_config.groups[current_idx].name
                                                );
                                                settings_section(
                                                    ui,
                                                    &editing_title,
                                                    None,
                                                    |ui| {
                                                        settings_row(
                                                            ui,
                                                            language.text("路由组名称"),
                                                            Some(language.text("用于在全局与会话面板里区分不同路由策略。")),
                                                            |ui| {
                                                                let resp = ui.add(
                                                                    TextEdit::singleline(&mut page.routing_config.groups[current_idx].name)
                                                                        .desired_width(240.),
                                                                );
                                                                if resp.lost_focus()
                                                                    || (resp.changed() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                                                {
                                                                    save_current_routing_group = true;
                                                                }
                                                            },
                                                        );
                                                        settings_divider(ui);
                                                        settings_row(
                                                            ui,
                                                            language.text("意图判断模型"),
                                                            Some(language.text(
                                                                "独立于会话引擎，可与执行模型来自不同引擎。",
                                                            )),
                                                            |ui| {
                                                                let group = &mut page.routing_config.groups[current_idx];
                                                                let current_label = format_target_label(
                                                                    group.classifier.provider,
                                                                    group.classifier.model.as_deref(),
                                                                    &all_models,
                                                                    language.text("未配置（回退默认）"),
                                                                );
                                                                egui::ComboBox::from_id_salt(("routing-classifier-model", &group.id))
                                                                    .width(240.)
                                                                    .selected_text(current_label)
                                                                    .show_ui(ui, |ui| {
                                                                        if ui
                                                                            .selectable_label(
                                                                                group.classifier.provider.is_none(),
                                                                                language.text("未配置（回退默认）"),
                                                                            )
                                                                            .clicked()
                                                                            && group.classifier.provider.is_some()
                                                                        {
                                                                            group.classifier.provider = None;
                                                                            group.classifier.model = None;
                                                                            save_current_routing_group = true;
                                                                        }
                                                                        for item in all_models.iter().filter(|item| item.provider.supports_classification()) {
                                                                            let selected = group.classifier.provider == Some(item.provider)
                                                                                && group.classifier.model.as_deref() == Some(item.id.as_str());
                                                                            if ui.selectable_label(selected, &item.display).clicked() && !selected {
                                                                                group.classifier.provider = Some(item.provider);
                                                                                group.classifier.model = Some(item.id.clone());
                                                                                save_current_routing_group = true;
                                                                            }
                                                                        }
                                                                    });
                                                            },
                                                        );
                                                        settings_divider(ui);
                                                        settings_row(
                                                            ui,
                                                            language.text("分类超时（毫秒）"),
                                                            Some(language.text("超时后自动回退到会话默认引擎和模型。")),
                                                            |ui| {
                                                                let resp = ui.add(
                                                                    TextEdit::singleline(&mut page.routing_timeout_text)
                                                                        .desired_width(110.),
                                                                );
                                                                if resp.lost_focus()
                                                                    || (resp.changed() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                                                {
                                                                    save_current_routing_group = true;
                                                                }
                                                            },
                                                        );
                                                        settings_divider(ui);
                                                        settings_row(
                                                            ui,
                                                            language.text("拆分多任务消息"),
                                                            Some(language.text("可并行的子任务同时执行，需要前置结果的任务会等待。")),
                                                            |ui| {
                                                                let group = &mut page.routing_config.groups[current_idx];
                                                                if ui.checkbox(&mut group.split_tasks, "").changed() {
                                                                    save_current_routing_group = true;
                                                                }
                                                            },
                                                        );
                                                        settings_divider(ui);
                                                        egui::Frame::new()
                                                            .inner_margin(Margin::symmetric(0, 10))
                                                            .show(ui, |ui| {
                                                                ui.set_width(ui.available_width());
                                                                let group_id_salt = page.routing_config.groups[current_idx].id.clone();
                                                                ui.horizontal(|ui| {
                                                                    ui.label(
                                                                        RichText::new(language.text("路由规则（任务或意图 → 模型）"))
                                                                            .size(13.)
                                                                            .strong()
                                                                            .color(palette.ink),
                                                                    );
                                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                                        if ui.button(language.text("+ 添加规则")).clicked() {
                                                                            let existing_rules = &page.routing_config.groups[current_idx].rules;
                                                                            let default_preset = page
                                                                                .routing_presets
                                                                                .iter()
                                                                                .find(|preset| {
                                                                                    !existing_rules.iter().any(|r| r.preset_id.as_deref() == Some(preset.id.as_str()))
                                                                                })
                                                                                .or_else(|| page.routing_presets.get(1))
                                                                                .or_else(|| page.routing_presets.first())
                                                                                .cloned();
                                                                            let (provider, model) = all_models
                                                                                .first()
                                                                                .map(|m| (m.provider, m.id.clone()))
                                                                                .unwrap_or((Provider::Codex, String::new()));
                                                                            let has_model = !model.is_empty();
                                                                            let rule = if let Some(preset) = default_preset {
                                                                                crate::routing::RoutingRule {
                                                                                    id: format!("rule-{}", uuid::Uuid::new_v4().simple()),
                                                                                    kind: preset.kind,
                                                                                    event: preset.event,
                                                                                    preset_id: Some(preset.id),
                                                                                    label: preset.label,
                                                                                    description: preset.description,
                                                                                    provider,
                                                                                    model,
                                                                                    enabled: true,
                                                                                }
                                                                            } else {
                                                                                crate::routing::RoutingRule {
                                                                                    id: format!("rule-{}", uuid::Uuid::new_v4().simple()),
                                                                                    kind: crate::routing::RoutingRuleKind::Intent,
                                                                                    event: None,
                                                                                    preset_id: None,
                                                                                    label: "简单任务".into(),
                                                                                    description: String::new(),
                                                                                    provider,
                                                                                    model,
                                                                                    enabled: true,
                                                                                }
                                                                            };
                                                                            page.routing_config.groups[current_idx].rules.push(rule);
                                                                            if has_model {
                                                                                save_current_routing_group = true;
                                                                            }
                                                                        }
                                                                        if ui.button(language.text("刷新可用模型")).clicked() {
                                                                            refresh_routing_models = true;
                                                                        }
                                                                    });
                                                                });
                                                                ui.add_space(8.);
                                                                if page.routing_config.groups[current_idx].rules.is_empty() {
                                                                    ui.label(
                                                                        RichText::new(language.text("当前路由组尚未添加规则。"))
                                                                            .size(12.)
                                                                            .color(palette.muted),
                                                                    );
                                                                }
                                                                let mut delete_index = None;
                                                                let mut new_custom_intent: Option<crate::routing::CustomIntent> = None;
                                                                let presets_snapshot = page.routing_presets.clone();
                                                                let custom_snapshot = page.routing_config.custom_intents.clone();
                                                                for (index, rule) in page.routing_config.groups[current_idx].rules.iter_mut().enumerate() {
                                                                    ui.push_id(("routing-rule", &group_id_salt, index), |ui| {
                                                                        ui.horizontal(|ui| {
                                                                            if ui.checkbox(&mut rule.enabled, "").changed() {
                                                                                save_current_routing_group = true;
                                                                            }
                                                                            egui::ComboBox::from_id_salt(("intent", &group_id_salt, index))
                                                                                .width(175.)
                                                                                .selected_text(rule.label.as_str())
                                                                                .show_ui(ui, |ui| {
                                                                                    for preset in &presets_snapshot {
                                                                                        let active = rule.preset_id.as_deref() == Some(preset.id.as_str());
                                                                                        if ui.selectable_label(active, language.text(&preset.label)).clicked() && !active {
                                                                                            rule.preset_id = Some(preset.id.clone());
                                                                                            rule.kind = preset.kind;
                                                                                            rule.event = preset.event;
                                                                                            rule.label = preset.label.clone();
                                                                                            rule.description = preset.description.clone();
                                                                                            save_current_routing_group = true;
                                                                                        }
                                                                                    }
                                                                                    for custom in &custom_snapshot {
                                                                                        let active = rule.preset_id.as_deref() == Some(custom.id.as_str());
                                                                                        if ui.selectable_label(active, &custom.label).clicked() && !active {
                                                                                            rule.preset_id = Some(custom.id.clone());
                                                                                            rule.kind = crate::routing::RoutingRuleKind::Intent;
                                                                                            rule.event = None;
                                                                                            rule.label = custom.label.clone();
                                                                                            rule.description = if custom.description.is_empty() {
                                                                                                custom.label.clone()
                                                                                            } else {
                                                                                                custom.description.clone()
                                                                                            };
                                                                                            save_current_routing_group = true;
                                                                                        }
                                                                                    }
                                                                                    if ui.selectable_label(false, language.text("+ 自定义意图…")).clicked() {
                                                                                        page.routing_editing_custom_rule = Some(index);
                                                                                        page.routing_custom_label.clear();
                                                                                        page.routing_custom_desc.clear();
                                                                                    }
                                                                                });
                                                                            ui.label(RichText::new("→").color(palette.muted));
                                                                            let target_label = format_target_label(
                                                                                Some(rule.provider),
                                                                                (!rule.model.is_empty()).then_some(rule.model.as_str()),
                                                                                &all_models,
                                                                                language.text("选择模型"),
                                                                            );
                                                                            egui::ComboBox::from_id_salt(("model", &group_id_salt, index))
                                                                                .width(225.)
                                                                                .selected_text(target_label)
                                                                                .show_ui(ui, |ui| {
                                                                                    for item in &all_models {
                                                                                        let active = rule.provider == item.provider && rule.model == item.id;
                                                                                        if ui.selectable_label(active, &item.display).clicked() && !active {
                                                                                            rule.provider = item.provider;
                                                                                            rule.model = item.id.clone();
                                                                                            save_current_routing_group = true;
                                                                                        }
                                                                                    }
                                                                                });
                                                                            if ui.button("×").on_hover_text(language.text("删除规则")).clicked() {
                                                                                delete_index = Some(index);
                                                                            }
                                                                        });
                                                                        if page.routing_editing_custom_rule == Some(index) {
                                                                            ui.add_space(4.);
                                                                            ui.horizontal(|ui| {
                                                                                ui.add(
                                                                                    TextEdit::singleline(&mut page.routing_custom_label)
                                                                                        .hint_text(input::hint_text(language.text("自定义意图名称")))
                                                                                        .desired_width(160.),
                                                                                );
                                                                                ui.add(
                                                                                    TextEdit::singleline(&mut page.routing_custom_desc)
                                                                                        .hint_text(input::hint_text(language.text("可选：补充判断条件")))
                                                                                        .desired_width(190.),
                                                                                );
                                                                                if ui.button(language.text("保存意图")).clicked() {
                                                                                    let label = page.routing_custom_label.trim().to_owned();
                                                                                    let desc = page.routing_custom_desc.trim().to_owned();
                                                                                    if !label.is_empty() {
                                                                                        let id = format!("custom-{}", uuid::Uuid::new_v4().simple());
                                                                                        new_custom_intent = Some(crate::routing::CustomIntent {
                                                                                            id: id.clone(),
                                                                                            label: label.clone(),
                                                                                            description: desc.clone(),
                                                                                        });
                                                                                        rule.preset_id = Some(id);
                                                                                        rule.kind = crate::routing::RoutingRuleKind::Intent;
                                                                                        rule.event = None;
                                                                                        rule.label = label.clone();
                                                                                        rule.description = if desc.is_empty() { label } else { desc };
                                                                                        page.routing_editing_custom_rule = None;
                                                                                        save_current_routing_group = true;
                                                                                    }
                                                                                }
                                                                                if ui.button(language.text("取消")).clicked() {
                                                                                    page.routing_editing_custom_rule = None;
                                                                                }
                                                                            });
                                                                        }
                                                                        ui.add_space(6.);
                                                                    });
                                                                }
                                                                if let Some(intent) = new_custom_intent {
                                                                    page.routing_config.custom_intents.push(intent);
                                                                }
                                                                if let Some(index) = delete_index {
                                                                    page.routing_config.groups[current_idx].rules.remove(index);
                                                                    if page.routing_editing_custom_rule == Some(index) {
                                                                        page.routing_editing_custom_rule = None;
                                                                    }
                                                                    save_current_routing_group = true;
                                                                }
                                                                if let Some(error) = &page.routing_group_error {
                                                                    ui.add_space(4.);
                                                                    ui.label(
                                                                        RichText::new(error)
                                                                            .size(12.)
                                                                            .color(palette.warn),
                                                                    );
                                                                }
                                                            });
                                                    },
                                                );
                                                */
                                            }
                                            SettingsTab::Notifications => {
                                                let previous = self.notification_settings;
                                                settings_card(ui, |ui| {
                                                    let master_label = language.text("启用通知");
                                                    settings_row(
                                                        ui,
                                                        master_label,
                                                        Some(language.text(
                                                            "焦点不在触发的会话内时提醒：在 Naro 内显示右上角气泡，切出应用后发送系统通知。",
                                                        )),
                                                        |ui| {
                                                            settings_toggle(
                                                                ui,
                                                                &mut self.notification_settings.enabled,
                                                                master_label,
                                                            );
                                                        },
                                                    );
                                                    settings_divider(ui);
                                                    ui.add_enabled_ui(
                                                        self.notification_settings.enabled,
                                                        |ui| {
                                                            let approval_label =
                                                                language.text("需要权限审批时通知");
                                                            settings_row(
                                                                ui,
                                                                approval_label,
                                                                Some(language.text(
                                                                    "会话请求执行命令、修改文件等权限审批时弹出提醒。",
                                                                )),
                                                                |ui| {
                                                                    settings_toggle(
                                                                        ui,
                                                                        &mut self.notification_settings.approval,
                                                                        approval_label,
                                                                    );
                                                                },
                                                            );
                                                            settings_divider(ui);
                                                            let question_label =
                                                                language.text("需要回答问题时通知");
                                                            settings_row(
                                                                ui,
                                                                question_label,
                                                                Some(language.text(
                                                                    "会话提出问题并等待你回答时弹出提醒。",
                                                                )),
                                                                |ui| {
                                                                    settings_toggle(
                                                                        ui,
                                                                        &mut self.notification_settings.question,
                                                                        question_label,
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    );
                                                    settings_divider(ui);
                                                    settings_row(
                                                        ui,
                                                        language.text("测试通知"),
                                                        Some(language.text(
                                                            "分别测试右上角应用内气泡与系统通知气泡。",
                                                        )),
                                                        |ui| {
                                                            ui.spacing_mut().item_spacing.x = 8.;
                                                            if settings_secondary_button(
                                                                ui,
                                                                language.text("系统通知"),
                                                            )
                                                            .clicked()
                                                            {
                                                                self.notifications
                                                                    .send_test_system(language);
                                                            }
                                                            if settings_secondary_button(
                                                                ui,
                                                                language.text("应用内通知"),
                                                            )
                                                            .clicked()
                                                            {
                                                                self.notifications
                                                                    .send_test_in_app(language);
                                                            }
                                                        },
                                                    );
                                                });
                                                if self.notification_settings != previous {
                                                    self.notification_settings_dirty = true;
                                                }
                                            }
                                            SettingsTab::Privacy => {
                                                settings_section(
                                                    ui,
                                                    language.text("登录与云端数据"),
                                                    None,
                                                    |ui| {
                                                        if let Some(acct) = &acct {
                                                            egui::Frame::new()
                                                                .inner_margin(Margin::symmetric(0, 12))
                                                                .show(ui, |ui| {
                                                                    ui.set_width(ui.available_width());
                                                                    ui.spacing_mut().item_spacing =
                                                                        vec2(8., 6.);
                                                                    ui.with_layout(
                                                                        Layout::right_to_left(
                                                                            Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            if let Some(info) =
                                                                                &self.account_info
                                                                            {
                                                                                egui::Frame::new()
                                                                                    .fill(palette.soft)
                                                                                    .corner_radius(10)
                                                                                    .inner_margin(
                                                                                        Margin::symmetric(
                                                                                            8, 2,
                                                                                        ),
                                                                                    )
                                                                                    .show(ui, |ui| {
                                                                                        ui.label(
                                                                                            RichText::new(
                                                                                                language.format(
                                                                                                    "名下电脑（{count} 台）",
                                                                                                    &[(
                                                                                                        "count",
                                                                                                        &info
                                                                                                            .devices
                                                                                                            .len()
                                                                                                            .to_string(),
                                                                                                    )],
                                                                                                ),
                                                                                            )
                                                                                            .size(11.5)
                                                                                            .color(
                                                                                                palette.muted,
                                                                                            ),
                                                                                        );
                                                                                    });
                                                                            }
                                                                            let left_width = ui
                                                                                .available_width()
                                                                                .max(1.);
                                                                            ui.allocate_ui_with_layout(
                                                                                vec2(left_width, 22.),
                                                                                Layout::left_to_right(
                                                                                    Align::Center,
                                                                                ),
                                                                                |ui| {
                                                                                    let (dot_rect, _) = ui
                                                                                        .allocate_exact_size(
                                                                                            vec2(8., 8.),
                                                                                            egui::Sense::hover(),
                                                                                        );
                                                                                    ui.painter()
                                                                                        .circle_filled(
                                                                                            dot_rect
                                                                                                .center(),
                                                                                            3.5,
                                                                                            palette
                                                                                                .online,
                                                                                        );
                                                                                    ui.label(
                                                                                        RichText::new(
                                                                                            language.format(
                                                                                                "当前登录方式：{provider}",
                                                                                                &[(
                                                                                                    "provider",
                                                                                                    super::account::provider_display_name(
                                                                                                        &acct.provider,
                                                                                                    ),
                                                                                                )],
                                                                                            ),
                                                                                        )
                                                                                        .size(13.5)
                                                                                        .strong()
                                                                                        .color(palette.ink),
                                                                                    );
                                                                                },
                                                                            );
                                                                        },
                                                                    );
                                                                    ui.label(
                                                                        RichText::new(
                                                                            language.format(
                                                                                "当前中继：{url}",
                                                                                &[(
                                                                                    "url",
                                                                                    &acct.relay_url,
                                                                                )],
                                                                            ),
                                                                        )
                                                                        .color(palette.muted)
                                                                        .size(12.),
                                                                    );
                                                                    ui.add_space(4.);
                                                                    ui.horizontal_wrapped(|ui| {
                                                                        ui.spacing_mut()
                                                                            .item_spacing =
                                                                            vec2(8., 6.);
                                                                        if ui
                                                                            .add(
                                                                                Button::new(
                                                                                    language.text(
                                                                                        "刷新账号信息",
                                                                                    ),
                                                                                )
                                                                                .corner_radius(7)
                                                                                .min_size(vec2(
                                                                                    0., 28.,
                                                                                )),
                                                                            )
                                                                            .clicked()
                                                                        {
                                                                            refresh_account = true;
                                                                        }
                                                                        if ui
                                                                            .add(
                                                                                Button::new(
                                                                                    language.text(
                                                                                        "数据与隐私",
                                                                                    ),
                                                                                )
                                                                                .corner_radius(7)
                                                                                .min_size(vec2(
                                                                                    0., 28.,
                                                                                )),
                                                                            )
                                                                            .clicked()
                                                                        {
                                                                            open_privacy = true;
                                                                        }
                                                                        if ui
                                                                            .add(
                                                                                Button::new(
                                                                                    language.text(
                                                                                        "退出登录",
                                                                                    ),
                                                                                )
                                                                                .corner_radius(7)
                                                                                .min_size(vec2(
                                                                                    0., 28.,
                                                                                )),
                                                                            )
                                                                            .clicked()
                                                                        {
                                                                            do_logout = true;
                                                                        }
                                                                    });
                                                                    ui.add_space(2.);
                                                                    ui.add(
                                                                        Label::new(
                                                                            RichText::new(language.text(
                                                                                "退出登录仅断开云端账号会话，不影响本机工作台；如需撤销某台已授权手机或电脑，请前往「设备连接 → 已授权设备」。",
                                                                            ))
                                                                            .color(palette.muted)
                                                                            .size(12.),
                                                                        )
                                                                        .wrap(),
                                                                    );
                                                                });
                                                            settings_divider(ui);
                                                            egui::Frame::new()
                                                                .inner_margin(Margin::symmetric(0, 12))
                                                                .show(ui, |ui| {
                                                                    ui.set_width(ui.available_width());
                                                                    ui.spacing_mut().item_spacing =
                                                                        vec2(8., 6.);
                                                                    if !self.delete_account_confirm {
                                                                        if settings_danger_button(
                                                                            ui,
                                                                            language.text(
                                                                                "删除 Naro 账号及云端数据",
                                                                            ),
                                                                        )
                                                                        .clicked()
                                                                        {
                                                                            self.delete_account_confirm =
                                                                                true;
                                                                            self.delete_account_error =
                                                                                None;
                                                                        }
                                                                    } else {
                                                                        ui.label(
                                                                            RichText::new(
                                                                                language.text(
                                                                                    "确认删除 Naro 账号及云端数据？",
                                                                                ),
                                                                            )
                                                                            .size(13.5)
                                                                            .strong()
                                                                            .color(palette.danger),
                                                                        );
                                                                        ui.add(
                                                                            Label::new(
                                                                                RichText::new(
                                                                                    language.text(
                                                                                        "将立即删除云端内部用户 ID、第三方登录关联、名下电脑绑定与活跃会话，并立即切断所有远程接入。反代访问日志与备份将按对应中继部署的保留规则自然清除。本机项目文件与 CLI 历史不会被删除。",
                                                                                    ),
                                                                                )
                                                                                .size(12.)
                                                                                .color(palette.muted),
                                                                            )
                                                                            .wrap(),
                                                                        );
                                                                        ui.add_space(4.);
                                                                        ui.horizontal(|ui| {
                                                                            if ui
                                                                                .add_enabled_ui(
                                                                                    !self.delete_account_pending,
                                                                                    |ui| {
                                                                                        settings_danger_button(
                                                                                            ui,
                                                                                            language.text(
                                                                                                "确认永久删除",
                                                                                            ),
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .inner
                                                                                .clicked()
                                                                            {
                                                                                do_delete_account =
                                                                                    true;
                                                                            }
                                                                            if ui
                                                                                .add_enabled(
                                                                                    !self.delete_account_pending,
                                                                                    Button::new(
                                                                                        language
                                                                                            .text("取消"),
                                                                                    )
                                                                                    .corner_radius(7)
                                                                                    .min_size(vec2(
                                                                                        0., 28.,
                                                                                    )),
                                                                                )
                                                                                .clicked()
                                                                            {
                                                                                self.delete_account_confirm =
                                                                                    false;
                                                                                self.delete_account_error =
                                                                                    None;
                                                                            }
                                                                        });
                                                                    }
                                                                    if let Some(err) =
                                                                        &self.delete_account_error
                                                                    {
                                                                        ui.label(
                                                                            RichText::new(
                                                                                language.text(err),
                                                                            )
                                                                            .size(12.)
                                                                            .color(palette.danger),
                                                                        );
                                                                    }
                                                                });
                                                        } else {
                                                            egui::Frame::new()
                                                                .inner_margin(Margin::symmetric(0, 12))
                                                                .show(ui, |ui| {
                                                                    ui.set_width(ui.available_width());
                                                                    ui.spacing_mut().item_spacing =
                                                                        vec2(16., 4.);
                                                                    ui.with_layout(
                                                                        Layout::right_to_left(
                                                                            Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            if ui
                                                                                .add(
                                                                                    Button::new(
                                                                                        language.text(
                                                                                            "数据与隐私",
                                                                                        ),
                                                                                    )
                                                                                    .corner_radius(7)
                                                                                    .min_size(vec2(
                                                                                        0., 28.,
                                                                                    )),
                                                                                )
                                                                                .clicked()
                                                                            {
                                                                                open_privacy = true;
                                                                            }
                                                                            let left_width = ui
                                                                                .available_width()
                                                                                .max(1.);
                                                                            ui.allocate_ui_with_layout(
                                                                                vec2(left_width, 0.),
                                                                                Layout::top_down(
                                                                                    Align::Min,
                                                                                ),
                                                                                |ui| {
                                                                                    ui.set_width(
                                                                                        left_width,
                                                                                    );
                                                                                    ui.add(
                                                                                        Label::new(
                                                                                            RichText::new(
                                                                                                language.text(
                                                                                                    "当前未登录云端账号。本机工作台可完全离线使用，无需登录。",
                                                                                                ),
                                                                                            )
                                                                                            .size(12.5)
                                                                                            .color(
                                                                                                palette.muted,
                                                                                            ),
                                                                                        )
                                                                                        .wrap(),
                                                                                    );
                                                                                },
                                                                            );
                                                                        },
                                                                    );
                                                                });
                                                        }
                                                    },
                                                );
                                                ui.add_space(20.);
                                                settings_section(
                                                    ui,
                                                    language.text("远程权限"),
                                                    None,
                                                    |ui| {
                                                        remote_access_setting(
                                                            ui,
                                                            language,
                                                            "允许远程访问文件",
                                                            "允许其他设备浏览目录、搜索和预览这台电脑上的文件。",
                                                            &mut page.remote_file_access,
                                                            &mut page.remote_file_access_error,
                                                            crate::settings::save_remote_file_access,
                                                        );
                                                        settings_divider(ui);
                                                        remote_access_setting(
                                                            ui,
                                                            language,
                                                            "允许远程访问 Git",
                                                            "允许其他设备查看 Git 状态和差异，并执行 Git 操作。",
                                                            &mut page.remote_git_access,
                                                            &mut page.remote_git_access_error,
                                                            crate::settings::save_remote_git_access,
                                                        );
                                                    },
                                                );
                                            }
                                            SettingsTab::Cli => {
                                                settings_section(
                                                    ui,
                                                    language.text("CLI 路径"),
                                                    Some(language.text(
                                                        "打开设置时自动补全空白路径；多个结果只选第一个，可手动修改。",
                                                    )),
                                                    |ui| {
                                                        save_paths =
                                                            cli_path_settings(ui, page, language);
                                                    },
                                                );
                                                ui.add_space(20.);
                                                settings_section(
                                                    ui,
                                                    language.text("CLI 网络代理"),
                                                    Some(language.text(
                                                        "用于本机 AI CLI。留空时沿用启动环境。",
                                                    )),
                                                    |ui| {
                                                        save = proxy_settings(ui, page, language);
                                                    },
                                                );
                                                if self.remote.is_none() {
                                                    ui.add_space(20.);
                                                    settings_section(
                                                        ui,
                                                        language.text("会话导入"),
                                                        None,
                                                        |ui| {
                                                            settings_row(
                                                                ui,
                                                                language.text("从本机 CLI 导入会话"),
                                                                Some(language.text(
                                                                    "按需扫描 Codex、Claude Code 或 Antigravity 的本机历史并单向导入到 Naro，不会修改原生 CLI 数据。",
                                                                )),
                                                                |ui| {
                                                                    if settings_primary_button(
                                                                        ui,
                                                                        language.text("导入会话…"),
                                                                    )
                                                                    .clicked()
                                                                    {
                                                                        open_cli_import = true;
                                                                    }
                                                                },
                                                            );
                                                        },
                                                    );
                                                }
                                            }
                                            SettingsTab::Updates => {
                                                settings_card(ui, |ui| {
                                                    restart = self.updates.show(ui, language);
                                                });
                                            }
                                        }
                                                            },
                                                        );
                                                    });
                                            });
                                    });
                            },
                        );

                        // Vertical divider between left rail and content pane.
                        let divider_x = nav_response.response.rect.right() - 0.5;
                        ui.painter().vline(
                            divider_x,
                            nav_response.response.rect.y_range(),
                            Stroke::new(1., palette.line),
                        );
                    },
                );

                // Crisp outer border over both panes.
                ui.painter().rect_stroke(
                    shell.response.rect,
                    modal_radius,
                    Stroke::new(1., palette.line),
                    StrokeKind::Inside,
                );
            });

        let close_settings = close_clicked || (!has_child_modal && modal.should_close());

        if default_engine != original_engine {
            self.new_session_defaults.entry(model_key.clone()).or_default().engine = default_engine;
        }
        if let Some(picker) = model_picker {
            if picker.refresh
                || (available_engines.contains(&picker_provider)
                    && self
                        .model_catalogs
                        .entry(&scope, picker_provider)
                        .is_none_or(|entry| !entry.validation_started))
            {
                self.load_models(ctx, picker_provider, picker.refresh);
            }
            match picker.change {
                Some(ModelPickerChange::Provider(provider)) => {
                    if let Some(page) = &mut self.settings_page {
                        page.default_model_provider = Some(provider);
                    }
                    self.load_models(ctx, provider, false);
                }
                Some(ModelPickerChange::Model { id, retained_effort }) => {
                    let models = &mut self.new_session_defaults.entry(model_key).or_default().models;
                    if let Some(model) = id {
                        models.insert(picker_provider, ModelSelection {
                            model: Some(model),
                            reasoning_effort: retained_effort,
                            fast_mode: None,
                        });
                    } else {
                        models.remove(&picker_provider);
                    }
                }
                Some(ModelPickerChange::Effort { model, effort }) => {
                    self.new_session_defaults.entry(model_key).or_default().models.insert(
                        picker_provider,
                        ModelSelection { model: Some(model), reasoning_effort: effort, fast_mode: None },
                    );
                }
                _ => {}
            }
        }
        let mut import_routing_group = false;
        if let Some(page) = &mut self.settings_page {
            if let Some(result) = export_routing_group {
                match result {
                    Ok(json) => {
                        ctx.copy_text(json);
                        page.routing_feedback = Some("已将路由组 JSON 复制到剪贴板。");
                        page.routing_global_error = None;
                    }
                    Err(error) => {
                        page.routing_feedback = None;
                        page.routing_global_error = Some(error);
                    }
                }
            }
            if let Some(dialog) = &mut page.routing_import {
                let (submit, close) = routing_import_dialog(ctx, dialog, page.routing_saving);
                import_routing_group = submit;
                if close {
                    page.routing_import = None;
                }
            }
        }
        if self.language != language {
            ctx.request_repaint();
        }
        if self.appearance != appearance {
            self.appearance.apply(ctx);
        }
        if close_settings {
            self.settings_page = None;
            ctx.request_repaint();
        } else if restart {
            self.restart_for_update(ctx);
        } else if import_routing_group {
            self.import_routing_group(ctx);
        } else if let Some(active_id) = routing_save_global {
            self.save_routing_global(ctx, active_id);
        } else if let Some(group) = routing_upsert_group {
            self.upsert_routing_group(ctx, group);
        } else if let Some(group_id) = routing_delete_group {
            self.delete_routing_group(ctx, group_id);
        } else if save_current_routing_group {
            self.save_current_routing_group(ctx);
        } else if save_paths {
            self.save_cli_path_settings(ctx);
        } else if save {
            self.save_proxy_settings(ctx);
        }
        if refresh_routing_models {
            for provider in Provider::ALL {
                self.load_models(ctx, provider, true);
            }
        }
        if refresh_account {
            self.refresh_account_info(ctx);
        }
        if open_privacy {
            self.open_privacy_dialog(ctx);
        }
        if open_cli_import {
            self.open_cli_import(ctx);
        }
        if do_logout {
            self.logout_cloud_account(ctx);
        }
        if do_delete_account {
            self.delete_cloud_account(ctx);
        }
    }

}

pub(super) fn settings_search_box(
    ui: &mut Ui,
    query: &mut String,
    language: Language,
    palette: Palette,
) -> egui::Response {
    let id = ui.make_persistent_id("settings search input");
    let focused = ui.ctx().memory(|memory| memory.has_focus(id));
    if focused
        && !query.is_empty()
        && ui
            .ctx()
            .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        query.clear();
    }
    let fill = if ui.visuals().dark_mode {
        palette.soft
    } else {
        Color32::from_rgb(233, 238, 246)
    };
    let stroke = if focused {
        Stroke::new(1.2, palette.accent)
    } else {
        Stroke::new(1., palette.line)
    };
    let width = ui.available_width().max(1.);
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(9)
        .inner_margin(Margin::symmetric(9, 4))
        .show(ui, |ui| {
            let inner_width = (width - 18.).max(1.);
            ui.allocate_ui_with_layout(
                vec2(inner_width, 22.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    let (icon_rect, _) =
                        ui.allocate_exact_size(vec2(14., 14.), egui::Sense::hover());
                    Icon::Search.paint(ui.painter(), icon_rect.center(), palette.muted);
                    let has_text = !query.is_empty();
                    let clear_space = if has_text { 20. } else { 0. };
                    let edit_width = (ui.available_width() - clear_space).max(1.);
                    input::text_edit(
                        ui,
                        TextEdit::singleline(query)
                            .id(id)
                            .font(FontId::proportional(12.5))
                            .desired_width(edit_width)
                            .frame(false)
                            .hint_text(input::hint_text(language.text("搜索设置"))),
                        false,
                    );
                    if has_text {
                        let clear = ui
                            .add(
                                Button::new(RichText::new("×").size(13.).color(palette.muted))
                                    .frame_when_inactive(false)
                                    .min_size(vec2(16., 16.)),
                            )
                            .on_hover_text(language.text("清空搜索"));
                        if clear.clicked() {
                            query.clear();
                        }
                    }
                },
            );
        })
        .response
}

fn render_settings_search_results(
    ui: &mut Ui,
    matches: &[&SettingsSearchEntry],
    language: Language,
    palette: Palette,
) -> Option<SettingsTab> {
    if matches.is_empty() {
        settings_card(ui, |ui| {
            egui::Frame::new()
                .inner_margin(Margin::symmetric(0, 20))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(language.text("未找到匹配的设置项。"))
                            .size(13.)
                            .color(palette.muted),
                    );
                });
        });
        return None;
    }
    let mut selected = None;
    settings_card(ui, |ui| {
        for (index, entry) in matches.iter().enumerate() {
            if index > 0 {
                settings_divider(ui);
            }
            let width = ui.available_width().max(1.);
            let row = egui::Frame::new()
                .inner_margin(Margin::symmetric(0, 11))
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::Frame::new()
                            .fill(palette.soft)
                            .corner_radius(7)
                            .inner_margin(Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(language.text(entry.tab.label()))
                                        .size(11.5)
                                        .color(palette.muted),
                                );
                            });
                        let left_w = ui.available_width().max(1.);
                        ui.allocate_ui_with_layout(
                            vec2(left_w, 0.),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(left_w);
                                ui.spacing_mut().item_spacing = vec2(0., 3.);
                                ui.add(
                                    Label::new(
                                        RichText::new(language.text(entry.title))
                                            .size(13.5)
                                            .strong()
                                            .color(palette.ink),
                                    )
                                    .wrap(),
                                );
                                ui.add(
                                    Label::new(
                                        RichText::new(language.text(entry.description))
                                            .size(12.)
                                            .color(palette.muted),
                                    )
                                    .wrap(),
                                );
                            },
                        );
                    });
                });
            let click = ui
                .interact(
                    row.response.rect,
                    ui.id().with(("settings-search-hit", index, entry.title)),
                    egui::Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if click.hovered() {
                ui.painter().rect_filled(
                    row.response.rect.expand2(vec2(8., 0.)),
                    8.,
                    palette.accent.gamma_multiply(0.06),
                );
            }
            if click.clicked() {
                selected = Some(entry.tab);
            }
        }
    });
    selected
}

fn routing_import_dialog(
    ctx: &egui::Context,
    state: &mut RoutingImportDialog,
    saving: bool,
) -> (bool, bool) {
    let palette = Palette::from_context(ctx);
    let mut submit = false;
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::new("routing group import"))
        .frame(popup(palette, Margin::same(18)).corner_radius(18))
        .backdrop_color(palette.backdrop)
        .show(ctx, |ui| {
            let language = Language::in_ui(ui);
            ui.set_width((ctx.content_rect().width() - 64.).clamp(260., 600.));
            ui.heading(language.text("导入路由组 JSON"));
            ui.label(language.text(
                "粘贴 Naro 路由组 JSON，或选择 JSON 文件。导入不会覆盖或自动启用路由组。",
            ));
            if ui.add_enabled(!state.pending, Button::new(language.text("选择 JSON 文件"))).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
            {
                match read_routing_json(&path) {
                    Ok(json) => {
                        state.json = json;
                        state.error = None;
                    }
                    Err(error) => state.error = Some(error.into()),
                }
            }
            if egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() * 0.42).max(64.))
                .show(ui, |ui| {
                    ui.add_enabled(
                        !state.pending,
                        TextEdit::multiline(&mut state.json)
                            .font(egui::TextStyle::Monospace)
                            .hint_text(input::hint_text(language.text("路由组 JSON")))
                            .desired_width(f32::INFINITY)
                            .desired_rows(9),
                    )
                }).inner.changed()
            {
                state.error = None;
            }
            if let Some(error) = &state.error {
                ui.label(RichText::new(language.text(error)).color(palette.warn));
            }
            ui.horizontal(|ui| {
                close = ui.add_enabled(!state.pending, Button::new(language.text("取消"))).clicked();
                let label = if state.pending { "正在导入…" } else { "导入" };
                submit = ui.add_enabled(
                    !saving && !state.pending && !state.json.trim().is_empty(),
                    Button::new(language.text(label)),
                ).clicked();
            });
        });
    (submit, close || (!state.pending && modal.should_close()))
}

fn read_routing_json(path: &std::path::Path) -> Result<String, &'static str> {
    use std::io::Read;
    let max = crate::routing::MAX_GROUP_IMPORT_BYTES;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take((max + 1) as u64).read_to_end(&mut bytes))
        .map_err(|_| "无法读取路由组 JSON 文件。")?;
    if bytes.len() > max {
        return Err("路由组 JSON 不能超过 256 KiB。");
    }
    String::from_utf8(bytes).map_err(|_| "无法读取路由组 JSON 文件。")
}

pub(super) const SETTINGS_FIELD_LABEL_WIDTH: f32 = 104.;

struct AggregatedModelItem {
    provider: Provider,
    id: String,
    display: String,
}

fn aggregated_models(catalogs: &HashMap<Provider, ModelCatalog>) -> Vec<AggregatedModelItem> {
    let mut items = Vec::new();
    for provider in Provider::ALL {
        let Some(catalog) = catalogs.get(&provider) else {
            continue;
        };
        for model in &catalog.models {
            if model.id.trim().is_empty() || model.id.eq_ignore_ascii_case("default") {
                continue;
            }
            let name = if model.label.trim().is_empty() {
                model.id.as_str()
            } else {
                model.label.as_str()
            };
            items.push(AggregatedModelItem {
                provider,
                id: model.id.clone(),
                display: format!("{} · {name}", provider.label()),
            });
        }
    }
    items
}

fn format_target_label(
    provider: Option<Provider>,
    model: Option<&str>,
    items: &[AggregatedModelItem],
    empty: &str,
) -> String {
    let (Some(provider), Some(model)) = (provider, model.filter(|m| !m.trim().is_empty())) else {
        return empty.to_owned();
    };
    if let Some(found) = items
        .iter()
        .find(|item| item.provider == provider && item.id == model)
    {
        return found.display.clone();
    }
    format!("{} · {model} (当前不可用)", provider.label())
}

#[cfg(test)]
pub(super) fn settings_page_header(ui: &mut Ui, title: &str) {
    let palette = Palette::of(ui);
    ui.label(RichText::new(title).size(20.).strong().color(palette.ink));
    ui.add_space(16.);
}

fn default_model_setting(
    ui: &mut Ui,
    provider: Provider,
    available_providers: &[Provider],
    catalogs: &HashMap<Provider, ModelCatalog>,
    entry: Option<&CachedModelCatalog>,
    saved: Option<&ModelSelection>,
) -> ModelPickerResponse {
    let picker = ModelPicker {
        provider,
        available_providers,
        catalog: catalogs.get(&provider),
        catalog_entry: entry,
        model: saved.and_then(|saved| saved.model.as_deref()),
        reasoning_effort: saved.and_then(|saved| saved.reasoning_effort.as_deref()),
        fast_mode: None,
        needs_reselect: None,
        mode: ModelPickerMode::DefaultSession,
    };
    egui::Frame::new()
        .inner_margin(Margin::symmetric(0, 12))
        .show(ui, |ui| picker.show(ui))
        .inner
}

pub(super) fn settings_card(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let palette = Palette::of(ui);
    surface(palette, palette.paper, Margin::symmetric(16, 2))
        .corner_radius(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8., 0.);
            content(ui);
        });
}

pub(super) fn settings_section(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    content: impl FnOnce(&mut Ui),
) {
    let palette = Palette::of(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        ui.label(RichText::new(title).size(13.).strong().color(palette.ink));
        if let Some(subtitle) = subtitle {
            ui.add_space(2.);
            ui.add(Label::new(RichText::new(subtitle).size(12.).color(palette.muted)).wrap());
        }
        ui.add_space(7.);
        settings_card(ui, content);
    });
}

pub(in crate::desktop) fn settings_divider(ui: &mut Ui) {
    let palette = Palette::of(ui);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.), egui::Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1., palette.line));
}

pub(in crate::desktop) fn settings_row<R>(
    ui: &mut Ui,
    label: &str,
    description: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let palette = Palette::of(ui);
    egui::Frame::new()
        .inner_margin(Margin::symmetric(0, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Size the row to its controls, even inside a tall scroll area.
            ui.set_max_height(0.);
            ui.spacing_mut().item_spacing = vec2(16., 4.);
            let align = if description.is_some() {
                Align::Min
            } else {
                Align::Center
            };
            ui.with_layout(Layout::right_to_left(align), |ui| {
                let result = control(ui);
                let left_width = ui.available_width().max(1.);
                if let Some(description) = description {
                    ui.allocate_ui_with_layout(
                        vec2(left_width, 0.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(left_width);
                            ui.spacing_mut().item_spacing = vec2(6., 3.);
                            ui.add(
                                Label::new(RichText::new(label).size(13.5).color(palette.ink))
                                    .wrap(),
                            );
                            ui.add(
                                Label::new(
                                    RichText::new(description).size(12.).color(palette.muted),
                                )
                                .wrap(),
                            );
                        },
                    );
                } else {
                    ui.allocate_ui_with_layout(
                        vec2(left_width, 28.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(left_width);
                            ui.add(
                                Label::new(RichText::new(label).size(13.5).color(palette.ink))
                                    .wrap(),
                            );
                        },
                    );
                }
                result
            })
            .inner
        })
        .inner
}

pub(super) fn settings_segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let palette = Palette::of(ui);
    let font = FontId::proportional(12.5);
    let pad_x = 12.;
    let track_pad = 3.;
    let seg_gap = 2.;
    let height = 30.;
    let seg_height = height - track_pad * 2.;

    let widths: Vec<f32> = options
        .iter()
        .map(|(_, label)| {
            let galley =
                ui.painter()
                    .layout_no_wrap((*label).to_owned(), font.clone(), palette.ink);
            (galley.size().x + pad_x * 2.).max(54.)
        })
        .collect();
    let total_width = widths.iter().sum::<f32>()
        + seg_gap * (options.len().saturating_sub(1) as f32)
        + track_pad * 2.;

    let (track_rect, _) = ui.allocate_exact_size(vec2(total_width, height), egui::Sense::hover());
    if ui.is_rect_visible(track_rect) {
        ui.painter().rect(
            track_rect,
            8.,
            palette.soft,
            Stroke::new(1., palette.line),
            StrokeKind::Inside,
        );
    }

    let base_id = ui.make_persistent_id(id_salt);
    let mut changed = false;
    let mut x = track_rect.left() + track_pad;
    let top = track_rect.top() + track_pad;

    for (index, ((choice, label), width)) in options.iter().zip(widths.iter()).enumerate() {
        let seg_rect = Rect::from_min_size(egui::pos2(x, top), vec2(*width, seg_height));
        let seg_id = base_id.with(index);
        let response = ui.interact(seg_rect, seg_id, egui::Sense::click());
        let selected = *value == *choice;
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), selected, *label)
        });
        if response.clicked() && !selected {
            *value = *choice;
            changed = true;
        }
        if ui.is_rect_visible(seg_rect) {
            if selected {
                let (fill, stroke) = if ui.visuals().dark_mode {
                    (palette.tint, Stroke::new(1., palette.tint_line))
                } else {
                    (palette.paper, Stroke::new(1., palette.line))
                };
                ui.painter()
                    .rect(seg_rect, 6., fill, stroke, StrokeKind::Inside);
            } else if response.hovered() {
                let hover_fill = if ui.visuals().dark_mode {
                    Color32::from_gray(42)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 140)
                };
                ui.painter().rect_filled(seg_rect, 6., hover_fill);
            }
            let text_color = if selected {
                if ui.visuals().dark_mode {
                    palette.ink
                } else {
                    palette.accent
                }
            } else if response.hovered() {
                palette.ink
            } else {
                palette.muted
            };
            ui.painter().text(
                seg_rect.center(),
                egui::Align2::CENTER_CENTER,
                *label,
                font.clone(),
                text_color,
            );
        }
        x += *width + seg_gap;
    }
    changed
}

pub(in crate::desktop) fn settings_primary_button(ui: &mut Ui, label: &str) -> egui::Response {
    let palette = Palette::of(ui);
    solid(ui, palette.accent, palette.accent_hover, |ui| {
        ui.add(
            Button::new(
                RichText::new(label)
                    .size(12.5)
                    .color(palette.on_accent)
                    .strong(),
            )
            .corner_radius(7)
            .min_size(vec2(64., 28.)),
        )
    })
}

pub(super) fn settings_danger_button(ui: &mut Ui, label: &str) -> egui::Response {
    let palette = Palette::of(ui);
    solid(ui, palette.danger_surface, palette.danger_hover, |ui| {
        ui.add(
            Button::new(RichText::new(label).size(12.5).color(palette.danger))
                .corner_radius(7)
                .min_size(vec2(0., 28.)),
        )
    })
}

pub(super) fn settings_secondary_button(ui: &mut Ui, label: &str) -> egui::Response {
    let palette = Palette::of(ui);
    ui.add(
        Button::new(RichText::new(label).size(12.5).color(palette.ink))
            .corner_radius(7)
            .min_size(vec2(0., 28.)),
    )
}

fn settings_tint_button(ui: &mut Ui, label: &str) -> egui::Response {
    let palette = Palette::of(ui);
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for (widget, fill, border) in [
            (&mut widgets.inactive, palette.tint, palette.tint_line),
            (&mut widgets.hovered, palette.accent_soft, palette.tint_line),
            (&mut widgets.active, palette.accent_soft, palette.accent),
        ] {
            widget.weak_bg_fill = fill;
            widget.bg_fill = fill;
            widget.bg_stroke = Stroke::new(1., border);
        }
        ui.add(
            Button::new(
                RichText::new(label)
                    .size(12.5)
                    .strong()
                    .color(palette.accent),
            )
            .corner_radius(7)
            .min_size(vec2(0., 28.)),
        )
    })
    .inner
}

fn routing_group_tab(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let palette = Palette::of(ui);
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(12., 5.);
        if selected {
            solid(ui, palette.accent, palette.accent_hover, |ui| {
                ui.add(
                    Button::new(
                        RichText::new(label)
                            .size(12.5)
                            .strong()
                            .color(palette.on_accent),
                    )
                    .corner_radius(14)
                    .min_size(vec2(0., 28.)),
                )
            })
        } else {
            let widgets = &mut ui.visuals_mut().widgets;
            for (widget, fill, border) in [
                (&mut widgets.inactive, palette.soft, palette.line),
                (&mut widgets.hovered, palette.tint, palette.tint_line),
                (&mut widgets.active, palette.accent_soft, palette.tint_line),
            ] {
                widget.weak_bg_fill = fill;
                widget.bg_fill = fill;
                widget.bg_stroke = Stroke::new(1., border);
            }
            ui.add(
                Button::new(RichText::new(label).size(12.5).color(palette.ink))
                    .corner_radius(14)
                    .min_size(vec2(0., 28.)),
            )
        }
    })
    .inner
}

pub(super) fn settings_toggle(ui: &mut Ui, on: &mut bool, label: &str) -> egui::Response {
    let palette = Palette::of(ui);
    let desired_size = vec2(38., 22.);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, label));
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let radius = 0.5 * rect.height();
        let off_fill = if ui.visuals().dark_mode {
            Color32::from_gray(64)
        } else {
            Color32::from_rgb(203, 213, 225)
        };
        let fill = lerp_color(off_fill, palette.accent, how_on);
        let stroke = if response.hovered() || response.has_focus() {
            Stroke::new(1., palette.accent)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, radius, fill, stroke, StrokeKind::Outside);
        let knob_radius = radius - 2.5;
        let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        ui.painter()
            .circle_filled(egui::pos2(knob_x, rect.center().y), knob_radius, Color32::WHITE);
    }
    response
}

pub(super) fn settings_input(ui: &mut Ui, id: egui::Id, text: &mut String, hint: &str) -> egui::Response {
    let palette = Palette::of(ui);
    let focused = ui.ctx().memory(|memory| memory.has_focus(id));
    let stroke = if focused {
        Stroke::new(1.2, palette.accent)
    } else {
        Stroke::new(1., palette.line)
    };
    let width = ui.available_width().max(1.);
    egui::Frame::new()
        .fill(palette.canvas)
        .stroke(stroke)
        .corner_radius(7)
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.set_width((width - 20.).max(1.));
            ui.set_min_height(20.);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                input::text_edit(
                    ui,
                    TextEdit::singleline(text)
                        .id(id)
                        .font(FontId::proportional(13.))
                        .desired_width(f32::INFINITY)
                        .frame(false)
                        .hint_text(input::hint_text(hint)),
                    false,
                )
            })
            .inner
        })
        .inner
}

pub(super) fn remote_access_setting(
    ui: &mut Ui,
    language: Language,
    label: &str,
    description: &str,
    enabled: &mut bool,
    error: &mut Option<String>,
    save: fn(bool) -> Result<(), String>,
) {
    let palette = Palette::of(ui);
    let mut choice = *enabled;
    let label_text = language.text(label);
    let changed = settings_row(ui, label_text, Some(language.text(description)), |ui| {
        settings_toggle(ui, &mut choice, label_text).changed()
    });
    if changed {
        let result = save(choice);
        if result.is_ok() {
            *enabled = choice;
        }
        *error = result.err();
    }
    if let Some(error) = error {
        egui::Frame::new()
            .inner_margin(Margin {
                bottom: 8,
                ..Margin::ZERO
            })
            .show(ui, |ui| {
                ui.label(
                    RichText::new(language.text(error))
                        .size(12.)
                        .color(palette.danger),
                );
            });
    }
}

pub(super) fn cli_path_settings(ui: &mut Ui, page: &mut SettingsPage, language: Language) -> bool {
    let palette = Palette::of(ui);
    for (index, provider) in Provider::ALL.into_iter().enumerate() {
        if index > 0 {
            settings_divider(ui);
        }
        ui.push_id(provider, |ui| {
            let path = page.cli_paths.entry(provider).or_default();
            egui::Frame::new()
                .inner_margin(Margin::symmetric(0, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = vec2(8., 0.);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.allocate_ui_with_layout(
                            vec2(SETTINGS_FIELD_LABEL_WIDTH, 28.),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_size(vec2(SETTINGS_FIELD_LABEL_WIDTH, 28.));
                                let label = if provider == Provider::DeepSeek {
                                    "DeepSeek"
                                } else {
                                    provider.label()
                                };
                                ui.add(AtomLayout::new((
                                    provider_logo(ui, provider),
                                    RichText::new(label).size(13.5).color(palette.ink),
                                )))
                                .on_hover_text(provider.label());
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let browse = ui.add(
                                Button::new(language.text("选择文件…"))
                                    .corner_radius(7)
                                    .min_size(vec2(0., 28.)),
                            );
                            let input_id = ui.make_persistent_id(("cli path", provider));
                            let input =
                                settings_input(ui, input_id, path, language.text("自动查找"));
                            if input.changed() {
                                page.cli_path_result = None;
                            }
                            if browse.clicked()
                                && let Some(file) = rfd::FileDialog::new()
                                    .set_title(language.text("选择 CLI 可执行文件"))
                                    .pick_file()
                            {
                                if let Some(file) = file.to_str() {
                                    *path = file.to_owned();
                                    page.cli_path_result = None;
                                } else {
                                    page.cli_path_result = Some(Err(crate::settings::CliPathError {
                                        provider: Some(provider),
                                        message: "无法读取此文件名，请选择其他 CLI 文件。".into(),
                                    }));
                                }
                            }
                        });
                    });
                });
        });
    }
    settings_divider(ui);
    egui::Frame::new()
        .inner_margin(Margin::symmetric(0, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(10., 0.);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let save = settings_primary_button(ui, language.text("保存 CLI 路径")).clicked();
                let left_width = ui.available_width().max(1.);
                ui.allocate_ui_with_layout(
                    vec2(left_width, 28.),
                    Layout::left_to_right(Align::Center),
                    |ui| match &page.cli_path_result {
                        Some(Ok(())) => {
                            ui.add(
                                Label::new(
                                    RichText::new(language.text("已保存 CLI 路径。"))
                                        .size(12.)
                                        .color(palette.accent),
                                )
                                .wrap(),
                            );
                        }
                        Some(Err(error)) => {
                            let message = language.text(&error.message);
                            let text = if let Some(provider) = error.provider {
                                format!("{} · {message}", provider.label())
                            } else {
                                message.to_owned()
                            };
                            ui.add(
                                Label::new(RichText::new(text).size(12.).color(palette.danger))
                                    .wrap(),
                            );
                        }
                        None => {}
                    },
                );
                save
            })
            .inner
        })
        .inner
}

pub(super) fn proxy_settings(ui: &mut Ui, page: &mut SettingsPage, language: Language) -> bool {
    let palette = Palette::of(ui);
    let (input, clicked) = egui::Frame::new()
        .inner_margin(Margin::symmetric(0, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8., 0.);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.allocate_ui_with_layout(
                    vec2(SETTINGS_FIELD_LABEL_WIDTH, 28.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_size(vec2(SETTINGS_FIELD_LABEL_WIDTH, 28.));
                        ui.label(
                            RichText::new(language.text("代理地址"))
                                .size(13.5)
                                .color(palette.ink),
                        );
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clicked = settings_primary_button(ui, language.text("保存")).clicked();
                    let input_id = ui.make_persistent_id("cli proxy address");
                    let input = settings_input(
                        ui,
                        input_id,
                        &mut page.proxy_address,
                        "http://proxy.example.com:8080",
                    );
                    (input, clicked)
                })
                .inner
            })
            .inner
        })
        .inner;
    if input.changed() {
        page.proxy_result = None;
    }
    let save =
        clicked || (input.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
    if let Some(result) = &page.proxy_result {
        egui::Frame::new()
            .inner_margin(Margin {
                left: SETTINGS_FIELD_LABEL_WIDTH as i8 + 8,
                bottom: 8,
                ..Margin::ZERO
            })
            .show(ui, |ui| match result {
                Ok(()) => {
                    ui.add(
                        Label::new(
                            RichText::new(language.text("已保存，新的 CLI 连接将使用此设置。"))
                                .size(12.)
                                .color(palette.accent),
                        )
                        .wrap(),
                    );
                }
                Err(error) => {
                    ui.add(
                        Label::new(
                            RichText::new(language.text(error))
                                .size(12.)
                                .color(palette.danger),
                        )
                        .wrap(),
                    );
                }
            });
    }
    save
}

