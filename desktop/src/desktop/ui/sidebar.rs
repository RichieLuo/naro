use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct SidebarAttention {
    pub(super) reply: bool,
    pub(super) error: bool,
    pub(super) approval: bool,
}

impl SidebarAttention {
    pub(super) fn add(&mut self, entry: &SessionAttention) {
        self.reply |= entry.unread_reply.is_some();
        self.error |= entry.unread_error.is_some();
        self.approval |= entry.pending_approval.is_some();
    }

    pub(super) fn marks(self) -> impl Iterator<Item = SidebarMark> {
        [
            (self.reply, SidebarMark::Reply),
            (self.error, SidebarMark::Error),
            (self.approval, SidebarMark::Approval),
        ]
        .into_iter()
        .filter_map(|(show, mark)| show.then_some(mark))
    }

    pub(super) fn description(self, language: Language, label: &str) -> String {
        let mut text = label.to_owned();
        for mark in self.marks() {
            text.push('\n');
            text.push_str(language.text(mark.label()));
        }
        text
    }
}

impl From<Option<&SessionAttention>> for SidebarAttention {
    fn from(entry: Option<&SessionAttention>) -> Self {
        let mut attention = Self::default();
        if let Some(entry) = entry {
            attention.add(entry);
        }
        attention
    }
}

#[derive(Clone, Copy, Hash)]
pub(super) enum SidebarMark {
    Reply,
    Error,
    Approval,
}

impl SidebarMark {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Reply => "未读回复",
            Self::Error => "会话出错",
            Self::Approval => "权限待确认",
        }
    }

    pub(super) fn paint(self, painter: &egui::Painter, at: egui::Pos2, palette: Palette) {
        match self {
            Self::Reply => {
                painter.circle_filled(at, 3.5, palette.accent);
            }
            Self::Error => {
                let stroke = Stroke::new(1.4, palette.danger);
                painter.circle_stroke(at, 5.5, stroke);
                painter.line_segment([at - vec2(0., 2.5), at + vec2(0., 0.2)], stroke);
                painter.circle_filled(at + vec2(0., 2.5), 0.8, palette.danger);
            }
            Self::Approval => Icon::Lock.paint(painter, at, palette.approval),
        }
    }
}

pub(super) fn paint_line(
    ui: &Ui,
    origin: egui::Pos2,
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
) {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect(),
        FontId::proportional(size),
        color,
    );
    job.wrap.max_width = width;
    job.wrap.max_rows = 1;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    ui.painter().galley(origin, galley, color);
}

pub(super) fn sidebar_row_response(
    ui: &mut Ui,
    title: &str,
    detail: &str,
    selected: bool,
    indent: f32,
    running: bool,
    attention: SidebarAttention,
) -> egui::Response {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.), egui::Sense::hover());
    let rect = Rect::from_min_max(outer.min + vec2(indent, 0.), outer.max);
    let response = ui.interact(rect, ui.next_auto_id(), egui::Sense::click());
    ui.skip_ahead_auto_ids(1);
    response.widget_info(|| {
        let label = if running {
            language.format("{title}，正在运行", &[("title", title)])
        } else {
            title.to_owned()
        };
        WidgetInfo::labeled(
            WidgetType::Button,
            response.enabled(),
            attention.description(language, &label),
        )
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let row_id = response.id;
        let selected_t = ui
            .ctx()
            .animate_bool_with_time(row_id.with("selected"), selected, 0.14);
        let hover_t = ui.ctx().animate_bool_with_time(
            row_id.with("hover"),
            response.hovered() || response.has_focus(),
            0.12,
        );
        let bg_alpha = selected_t.max(hover_t);
        if bg_alpha > 0.005 {
            let fill = lerp_color(palette.soft, palette.tint, selected_t).gamma_multiply(bg_alpha);
            painter.rect_filled(rect, 7, fill);
        }
        if selected_t > 0.01 {
            let bar_height = 32. * ease_out_cubic(selected_t);
            let bar_top = rect.center().y - bar_height * 0.5;
            painter.rect_filled(
                Rect::from_min_size(egui::pos2(rect.left() + 2., bar_top), vec2(2., bar_height)),
                1,
                palette.accent.gamma_multiply(selected_t),
            );
        }
        let title = if title.trim().is_empty() {
            language.text("未命名会话")
        } else {
            title
        };
        let x = rect.left() + 9.;
        let mut right = rect.right() - 9.;
        for mark in attention.marks() {
            mark.paint(painter, egui::pos2(right - 8., rect.center().y), palette);
            right -= 18.;
        }
        if running {
            let spinner =
                Rect::from_center_size(egui::pos2(right - 9., rect.center().y), vec2(18., 18.));
            egui::Spinner::new()
                .color(palette.accent)
                .paint_at(ui, spinner);
            right = spinner.left() - 7.;
        }
        let w = (right - x).max(1.);
        paint_line(
            ui,
            egui::pos2(x, rect.top() + 6.),
            title,
            13.,
            palette.ink,
            w,
        );
        paint_line(
            ui,
            egui::pos2(x, rect.top() + 28.),
            detail,
            11.,
            palette.muted,
            w,
        );
    }
    response.on_hover_text(attention.description(language, &format!("{title}\n{detail}")))
}

pub(super) const SIDEBAR_DEFAULT_WIDTH: f32 = 258.;
pub(super) const SIDEBAR_MIN_WIDTH: f32 = 240.;

pub(super) fn sidebar_max_width(ctx: &egui::Context) -> f32 {
    (ctx.available_rect().width() - 480.).clamp(SIDEBAR_MIN_WIDTH, 420.)
}

fn sidebar_pin_heading(
    ui: &mut Ui,
    index: usize,
    pinned_count: usize,
    headings: [&str; 2],
    indent: f32,
) {
    let heading = match index {
        _ if pinned_count == 0 => return,
        0 => headings[0],
        index if index == pinned_count => {
            ui.add_space(6.);
            headings[1]
        }
        _ => return,
    };
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.label(
            RichText::new(language.text(heading))
                .size(11.5)
                .color(palette.muted),
        );
    });
}

impl Desktop {
    pub(super) fn sidebar(&mut self, ctx: &egui::Context, header: &WindowHeader) {
        let palette = Palette::from_context(ctx);
        let language = self.language;
        let min_width = SIDEBAR_MIN_WIDTH;
        let max_width = sidebar_max_width(ctx);
        let integrated_brand = header.caption_width() > 0.;
        let margin = Margin {
            top: if integrated_brand { 0 } else { 13 },
            ..Margin::same(13)
        };
        show_side_panel(
            ctx,
            egui::SidePanel::left("sidebar")
                .default_width(SIDEBAR_DEFAULT_WIDTH)
                .width_range(min_width..=max_width)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(palette.sidebar)
                        .inner_margin(margin),
                ),
            |ui| {
                #[cfg(target_os = "macos")]
                {
                    let top = ui.max_rect().top() - 13.;
                    window_drag_area(
                        ui,
                        Rect::from_min_max(
                            egui::pos2(f32::from(WINDOW_BUTTONS_INSET), top),
                            egui::pos2(ui.max_rect().right(), top + TITLE_BAR_HEIGHT),
                        ),
                    );
                    ui.add_space(TITLE_BAR_HEIGHT);
                }
                let brand = |ui: &mut Ui, icon_size: f32, text_size: f32| {
                    ui.add(
                        egui::Image::new((self.brand.id(), egui::Vec2::splat(icon_size)))
                            .corner_radius(9),
                    );
                    ui.label(RichText::new("Naro").size(text_size));
                };
                if integrated_brand {
                    let bounds = ui
                        .available_rect_before_wrap()
                        .with_max_y(ui.cursor().top() + TITLE_BAR_HEIGHT);
                    #[cfg(target_os = "windows")]
                    if let Some(title_bar) = &self.windows_title_bar {
                        let drag = bounds
                            .with_min_x(bounds.left() - 13.)
                            .with_max_x(bounds.right() + 9.);
                        title_bar.sidebar_drag.set(drag * ctx.pixels_per_point());
                    }
                    ui.allocate_ui_with_layout(
                        bounds.size(),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_height(TITLE_BAR_HEIGHT);
                            brand(ui, 30., 18.);
                        },
                    );
                } else {
                    ui.horizontal(|ui| brand(ui, 34., 21.));
                }
                ui.add_space(12.);
                let width = ui.available_width();
                if solid(ui, palette.accent_soft, palette.tint, |ui| {
                    let button = Button::new((
                        Icon::Plus.atom(),
                        RichText::new(language.text("新建会话"))
                            .size(14.)
                            .color(palette.ink),
                        Atom::grow(),
                    ))
                    .min_size(vec2(width, 36.))
                    .atom_ui(ui);
                    Icon::Plus.paint_in(ui, &button, palette.ink);
                    button.response
                })
                .clicked()
                {
                    self.new_view(ctx, None, None);
                }

                ui.add_space(8.);
                let search_id = egui::Id::new("sidebar search");
                let search_focused = ui.memory(|mem| mem.has_focus(search_id));
                let search_focus_t =
                    ctx.animate_bool_with_time(search_id.with("focus"), search_focused, 0.14);
                egui::Frame::new()
                    .fill(palette.paper)
                    .stroke(Stroke::new(
                        1.,
                        lerp_color(palette.line, palette.accent, search_focus_t),
                    ))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(9, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(16., 16.), egui::Sense::hover());
                            Icon::Search.paint(ui.painter(), rect.center(), palette.muted);
                            input::text_edit_with_menu(
                                ui,
                                search_id,
                                TextEdit::singleline(&mut self.search)
                                    .font(FontId::proportional(12.5))
                                    .hint_text(language.text("搜索会话或项目"))
                                    .frame(false)
                                    .desired_width(ui.available_width()),
                                false,
                                || false,
                            );
                        });
                    });
                self.sidebar_fulltext_search(ui, ctx);
                ui.add_space(9.);
                ui.horizontal(|ui| {
                    ui.add_space(6.);
                    ui.label(
                        RichText::new(language.text("项目"))
                            .size(12.)
                            .color(palette.muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Icon::refresh_button(
                            ui,
                            language.text("刷新列表"),
                            palette.muted,
                            self.workspace_loading,
                        )
                        .clicked()
                        {
                            self.refresh_inventory(ctx, true);
                        }
                        if self.remote.is_none()
                            && Icon::Plus
                                .button(ui, language.text("添加项目"), palette.muted)
                                .clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title(language.text("选择项目目录"))
                                .pick_folder()
                        {
                            self.add_project(ctx, path);
                        }
                    });
                });
                egui::TopBottomPanel::bottom("sidebar footer")
                    .show_separator_line(false)
                    .frame(
                        egui::Frame::new()
                            .fill(palette.sidebar)
                            .outer_margin(Margin {
                                top: 4,
                                ..Margin::ZERO
                            })
                            .inner_margin(Margin {
                                top: 8,
                                ..Margin::ZERO
                            }),
                    )
                    .show_inside(ui, |ui| {
                        let rect = ui.max_rect();
                        ui.painter().hline(
                            rect.left()..=rect.right(),
                            rect.top() - 8. + 0.5,
                            Stroke::new(1., palette.line),
                        );
                        let gap = 6.;
                        let button_width = ((ui.available_width() - gap) * 0.5).max(0.);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            let usage = Button::new((
                                Icon::Usage.atom(),
                                RichText::new(language.text("用量"))
                                    .size(12.5)
                                    .color(palette.ink),
                            ))
                            .min_size(vec2(button_width, 32.))
                            .frame_when_inactive(false)
                            .atom_ui(ui);
                            Icon::Usage.paint_in(
                                ui,
                                &usage,
                                if usage.response.hovered() {
                                    palette.accent
                                } else {
                                    palette.muted
                                },
                            );
                            if usage.response.clicked() {
                                self.quota_dialog = true;
                                self.showing_account_quota = false;
                                self.quota_provider = self.view.target_provider;
                                self.load_token_usage(ctx, false);
                                ctx.memory_mut(|memory| memory.stop_text_input());
                            }
                            let settings = Button::new((
                                Icon::Sliders.atom(),
                                RichText::new(language.text("设置"))
                                    .size(12.5)
                                    .color(palette.ink),
                            ))
                            .min_size(vec2(button_width, 32.))
                            .frame_when_inactive(false)
                            .atom_ui(ui);
                            Icon::Sliders.paint_in(
                                ui,
                                &settings,
                                if settings.response.hovered() {
                                    palette.accent
                                } else {
                                    palette.muted
                                },
                            );
                            if self.updates.has_update() {
                                let rect = settings.response.rect;
                                ui.painter().circle_filled(
                                    rect.right_center() - vec2(6., 0.),
                                    2.5,
                                    palette.accent,
                                );
                                settings
                                    .response
                                    .clone()
                                    .on_hover_text(language.text("有可用更新"));
                            }
                            if settings.response.clicked() {
                                self.open_settings();
                            }
                        });
                    });
                ui.add_space(3.);
                self.session_rows(ui, ctx);
            },
        );
    }

    pub(super) fn sidebar_fulltext_search(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let palette = Palette::of(ui);
        let language = self.language;
        let query = self.search.trim().to_owned();
        if query.is_empty() {
            if self.conversation_search.pending || !self.conversation_search.hits.is_empty() {
                self.conversation_search.serial += 1;
                self.conversation_search.pending = false;
                self.conversation_search.hits.clear();
                self.conversation_search.error = None;
                self.conversation_search.query.clear();
            }
            return;
        }
        ui.add_space(4.);
        let mut run_search = false;
        ui.horizontal(|ui| {
            let changed = ui
                .checkbox(
                    &mut self.conversation_search.archived,
                    RichText::new(language.text("含已归档"))
                        .small()
                        .color(palette.muted),
                )
                .changed();
            if changed || self.conversation_search.query != query {
                run_search = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !self.conversation_search.pending,
                        Button::new(RichText::new(language.text("全文搜索")).small()),
                    )
                    .clicked()
                {
                    run_search = true;
                }
            });
        });
        if run_search {
            self.conversation_search.serial += 1;
            let serial = self.conversation_search.serial;
            let archived = self.conversation_search.archived;
            self.conversation_search.query = query.clone();
            self.conversation_search.pending = true;
            self.conversation_search.error = None;
            self.background(ctx, move |workspace| {
                Update::SearchResults(serial, workspace.search_conversations(&query, archived))
            });
        }
        if self.conversation_search.pending {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.).color(palette.accent));
                ui.label(
                    RichText::new(language.text("正在搜索对话内容…"))
                        .small()
                        .color(palette.muted),
                );
            });
        }
        if let Some(error) = &self.conversation_search.error {
            ui.label(RichText::new(error).small().color(palette.danger));
        }
        if !self.conversation_search.hits.is_empty() {
            let mut open_hit: Option<NaroConversation> = None;
            egui::ScrollArea::vertical()
                .id_salt("fulltext search hits")
                .max_height(210.)
                .show(ui, |ui| {
                    for hit in &self.conversation_search.hits {
                        let detail = format!(
                            "{} · {}",
                            hit.project_name,
                            engine::short(&hit.snippet, 64)
                        );
                        let resp = sidebar_row_response(
                            ui,
                            &hit.conversation.title,
                            &detail,
                            self.view.id.as_deref() == Some(hit.conversation.id.as_str()),
                            0.,
                            false,
                            SidebarAttention::default(),
                        );
                        if resp.clicked() {
                            open_hit = Some(hit.conversation.clone());
                        }
                    }
                });
            if let Some(conv) = open_hit {
                let query = self.conversation_search.query.clone();
                self.open(ctx, conv);
                self.request_history(ctx, true, Some(query));
                self.action_dialog = None;
            }
            ui.separator();
        }
    }

    pub(super) fn session_rows(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let palette = Palette::of(ui);
        let language = self.language;
        let query = self.search.trim().to_lowercase();
        let running = self.running.clone();

        if let Some(error) = &self.workspace_error {
            ui.label(RichText::new(error).small().color(palette.danger));
        }

        // Map conversations by project_id, filtered by sidebar query.
        let mut convs_by_project: HashMap<String, Vec<NaroConversation>> = HashMap::new();
        for conv in &self.conversations {
            let project_name = self
                .project_by_id(&conv.project_id)
                .map(|p| p.name.as_str())
                .unwrap_or_default();
            let matches_query = query.is_empty()
                || conv.title.to_lowercase().contains(&query)
                || project_name.to_lowercase().contains(&query)
                || conv
                    .cwd
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
                || conv
                    .preview
                    .as_deref()
                    .is_some_and(|p| p.to_lowercase().contains(&query));
            if matches_query {
                convs_by_project
                    .entry(conv.project_id.clone())
                    .or_default()
                    .push(conv.clone());
            }
        }

        let visible_projects: Vec<NaroProject> = self
            .projects
            .iter()
            .filter(|project| {
                query.is_empty()
                    || project.name.to_lowercase().contains(&query)
                    || project
                        .root_path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&query)
                    || convs_by_project.contains_key(&project.id)
            })
            .cloned()
            .collect();

        let listed_conv_ids: HashSet<String> = self
            .conversations
            .iter()
            .map(|conv| conv.id.clone())
            .collect();

        let standalone_running: Vec<&RunSummary> = running
            .iter()
            .filter(|run| !listed_conv_ids.contains(&run.conversation_id))
            .collect();

        let extra_attention: Vec<SessionAttention> = self
            .attention
            .iter()
            .filter(|entry| {
                !listed_conv_ids.contains(&entry.conversation_id)
                    && !standalone_running
                        .iter()
                        .any(|run| run.conversation_id == entry.conversation_id)
            })
            .cloned()
            .collect();

        let loading_text = if self.remote.is_some() {
            "正在连接电脑上的项目与会话…"
        } else {
            "正在读取项目与会话…"
        };
        if self.workspace_loading
            && visible_projects.is_empty()
            && standalone_running.is_empty()
            && extra_attention.is_empty()
        {
            centered_loading(ui, loading_text);
            return;
        }

        let mut name_counts: HashMap<String, usize> = HashMap::new();
        for project in &visible_projects {
            *name_counts.entry(project.name.clone()).or_default() += 1;
        }

        let mut open_conv: Option<NaroConversation> = None;
        let mut new_in_project: Option<(PathBuf, String)> = None;
        let mut conv_patch: Option<(String, ConversationPatch)> = None;
        let mut project_patch: Option<(String, ProjectPatch)> = None;
        let mut open_dialog: Option<ActionBody> = None;

        egui::ScrollArea::vertical()
            .id_salt("session rows")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !standalone_running.is_empty() {
                    ui.label(
                        RichText::new(language.text("运行中"))
                            .size(11.5)
                            .color(palette.muted),
                    );
                    for &run in &standalone_running {
                        let attention = self
                            .attention
                            .iter()
                            .find(|entry| entry.conversation_id == run.conversation_id);
                        let resp = sidebar_row_response(
                            ui,
                            &run.title,
                            run.provider.label(),
                            self.view.run.as_deref() == Some(run.id.as_str()),
                            0.,
                            true,
                            SidebarAttention::from(attention),
                        );
                        if resp.clicked() {
                            self.open_run(ctx, run.clone());
                        }
                    }
                    ui.add_space(4.);
                }
                if !extra_attention.is_empty() {
                    ui.label(
                        RichText::new(language.text("待查看"))
                            .size(11.5)
                            .color(palette.muted),
                    );
                    for entry in &extra_attention {
                        let selected = self
                            .active_attention()
                            .is_some_and(|active| active.conversation_id == entry.conversation_id);
                        let resp = sidebar_row_response(
                            ui,
                            &entry.title,
                            entry.provider.label(),
                            selected,
                            0.,
                            false,
                            SidebarAttention::from(Some(entry)),
                        );
                        if resp.clicked() {
                            self.open_attention(ctx, entry.clone());
                        }
                    }
                    ui.add_space(4.);
                }
                if visible_projects.is_empty()
                    && standalone_running.is_empty()
                    && extra_attention.is_empty()
                {
                    let text = if !query.is_empty() {
                        language.text("没有匹配的项目或会话")
                    } else if self.remote.is_some() {
                        language.text("暂无项目或会话")
                    } else {
                        language.text("暂无项目，点击上方 + 添加项目，或从本机 CLI 导入会话")
                    };
                    ui.add_space(8.);
                    ui.label(RichText::new(text).color(palette.muted).size(12.5));
                }

                let (pinned_projects, other_projects): (Vec<_>, Vec<_>) =
                    visible_projects.into_iter().partition(|project| project.pinned);
                let pinned_count = pinned_projects.len();
                for (index, project) in pinned_projects.into_iter().chain(other_projects).enumerate()
                {
                    sidebar_pin_heading(ui, index, pinned_count, ["已置顶项目", "其他项目"], 6.);
                    let rows = convs_by_project.remove(&project.id).unwrap_or_default();
                    let key = egui::Id::new(("naro project", &project.id));
                    let project_label = if name_counts.get(&project.name).copied().unwrap_or(0) > 1
                    {
                        format!("{} · {}", project.name, project.root_path.display())
                    } else {
                        project.name.clone()
                    };
                    let active = rows
                        .iter()
                        .any(|row| self.view.id.as_deref() == Some(row.id.as_str()))
                        || self.view.project_id.as_deref() == Some(project.id.as_str());
                    let mut state =
                        egui::collapsing_header::CollapsingState::load_with_default_open(
                            ctx,
                            key,
                            index == 0 || active || project.pinned,
                        );
                    if !query.is_empty() {
                        state.set_open(true);
                    }
                    let openness = state.openness(ctx);
                    let project_running = !state.is_open()
                        && rows.iter().any(|row| {
                            running.iter().any(|run| run.conversation_id == row.id)
                        });
                    let mut project_attention = SidebarAttention::default();
                    if !state.is_open() {
                        for row in &rows {
                            if let Some(entry) = self.conversation_attention(&row.id) {
                                project_attention.add(entry);
                            }
                        }
                    }
                    let row_count = rows.len();
                    ui.push_id(key, |ui| {
                        let background = ui.painter().add(egui::Shape::Noop);
                        let row = ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 30.),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 2.;
                                ui.spacing_mut().button_padding.x = 5.;
                                let widgets = &mut ui.visuals_mut().widgets;
                                for visuals in [&mut widgets.hovered, &mut widgets.active] {
                                    visuals.weak_bg_fill = Color32::TRANSPARENT;
                                    visuals.bg_stroke = Stroke::NONE;
                                }
                                let new_session = Icon::Plus.button_layout(
                                    ui,
                                    &language.format(
                                        "在 {project} 新建会话",
                                        &[("project", &project_label)],
                                    ),
                                );
                                let mut atoms = Atoms::new((
                                    Icon::Right.atom(),
                                    Icon::Folder.atom(),
                                    RichText::new(&project_label).size(13.),
                                    Atom::grow(),
                                ));
                                let running_id = egui::Id::new("project task spinner");
                                if project_running {
                                    atoms.push_right(Atom::custom(running_id, vec2(16., 16.)));
                                }
                                for mark in project_attention.marks() {
                                    atoms.push_right(Atom::custom(
                                        egui::Id::new(mark),
                                        vec2(16., 16.),
                                    ));
                                }
                                let header = Button::new(atoms)
                                    .min_size(vec2(ui.available_width(), 30.))
                                    .truncate()
                                    .frame_when_inactive(false)
                                    .atom_ui(ui);
                                Icon::paint_chevron_in(ui, &header, openness, palette.muted);
                                Icon::Folder.paint_in(ui, &header, palette.muted);
                                if project_running
                                    && let Some((_, rect)) =
                                        header.custom_rects().find(|(id, _)| *id == running_id)
                                {
                                    egui::Spinner::new().color(palette.accent).paint_at(ui, rect);
                                }
                                for mark in project_attention.marks() {
                                    if let Some((_, rect)) = header
                                        .custom_rects()
                                        .find(|(id, _)| *id == egui::Id::new(mark))
                                    {
                                        mark.paint(ui.painter(), rect.center(), palette);
                                    }
                                }
                                let header = header.response.on_hover_text(
                                    project_attention.description(
                                        language,
                                        &project.root_path.display().to_string(),
                                    ),
                                );
                                (header, new_session)
                            },
                        );
                        let (header, new_session) = row.inner;
                        let row_hovered = ui.rect_contains_pointer(row.response.rect);
                        if row_hovered || new_session.response.has_focus() {
                            Icon::Plus.paint_in(ui, &new_session, palette.muted);
                        }
                        let new_session = new_session.response;
                        let focused = [&header, &new_session]
                            .into_iter()
                            .find(|button| button.has_focus());
                        let highlighted = row_hovered || focused.is_some();
                        let pressed = highlighted
                            && (header.is_pointer_button_down_on()
                                || new_session.is_pointer_button_down_on());
                        let hover_t =
                            ctx.animate_bool_with_time(key.with("hover"), highlighted, 0.12);
                        let press_t = ctx.animate_bool_with_time(key.with("press"), pressed, 0.08);
                        if hover_t > 0.005 {
                            let fill = lerp_color(palette.soft, palette.tint, press_t)
                                .gamma_multiply(hover_t);
                            let border = lerp_color(palette.line, palette.tint_line, press_t)
                                .gamma_multiply(hover_t);
                            ui.painter().set(
                                background,
                                egui::epaint::RectShape::new(
                                    row.response.rect,
                                    8,
                                    fill,
                                    Stroke::new(1., border),
                                    StrokeKind::Inside,
                                ),
                            );
                        }
                        if header.clicked() {
                            state.toggle(ui);
                        }
                        header.context_menu(|ui| {
                            context_menu_layout(ui);
                            if ui.button(language.text("新建会话")).clicked() {
                                new_in_project =
                                    Some((project.root_path.clone(), project.id.clone()));
                                ui.close();
                            }
                            if ui.button(language.text("重命名项目")).clicked() {
                                open_dialog = Some(ActionBody::RenameProject {
                                    project_id: project.id.clone(),
                                    name: project.name.clone(),
                                });
                                ui.close();
                            }
                            let pin_label = if project.pinned {
                                "取消置顶"
                            } else {
                                "置顶项目"
                            };
                            if ui.button(language.text(pin_label)).clicked() {
                                project_patch = Some((
                                    project.id.clone(),
                                    ProjectPatch {
                                        pinned: Some(!project.pinned),
                                        ..Default::default()
                                    },
                                ));
                                ui.close();
                            }
                            ui.separator();
                            if ui
                                .button(
                                    RichText::new(language.text("移除项目"))
                                        .color(palette.danger),
                                )
                                .clicked()
                            {
                                open_dialog = Some(ActionBody::DeleteProject {
                                    project_id: project.id.clone(),
                                    name: project.name.clone(),
                                    conversation_count: row_count,
                                });
                                ui.close();
                            }
                        });
                        if new_session.clicked() {
                            state.set_open(true);
                            new_in_project =
                                Some((project.root_path.clone(), project.id.clone()));
                        }
                    });
                    state.show_body_unindented(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        if rows.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(24.);
                                ui.label(
                                    RichText::new(language.text("暂无会话"))
                                        .small()
                                        .color(palette.muted),
                                );
                            });
                        }
                        let (pinned_rows, other_rows): (Vec<_>, Vec<_>) =
                            rows.into_iter().partition(|row| row.pinned);
                        let pinned_count = pinned_rows.len();
                        for (index, row) in pinned_rows.into_iter().chain(other_rows).enumerate() {
                            sidebar_pin_heading(
                                ui,
                                index,
                                pinned_count,
                                ["已置顶会话", "其他会话"],
                                26.,
                            );
                            let selected = self.view.id.as_deref() == Some(row.id.as_str());
                            let is_running = running
                                .iter()
                                .any(|run| run.conversation_id == row.id);
                            let provider_label = if row.linked_providers.len() > 1 {
                                row.linked_providers
                                    .iter()
                                    .map(|provider| provider.label())
                                    .collect::<Vec<_>>()
                                    .join(" · ")
                            } else {
                                row.last_provider.label().to_owned()
                            };
                            let resp = ui
                                .push_id(&row.id, |ui| {
                                    sidebar_row_response(
                                        ui,
                                        &row.title,
                                        &provider_label,
                                        selected,
                                        17.,
                                        is_running,
                                        SidebarAttention::from(self.conversation_attention(&row.id)),
                                    )
                                })
                                .inner;
                            if resp.clicked() {
                                open_conv = Some(row.clone());
                            }
                            resp.context_menu(|ui| {
                                context_menu_layout(ui);
                                if ui.button(language.text("重命名")).clicked() {
                                    open_dialog = Some(ActionBody::RenameConversation {
                                        conversation_id: row.id.clone(),
                                        name: row.title.clone(),
                                    });
                                    ui.close();
                                }
                                let pin_label = if row.pinned { "取消置顶" } else { "置顶会话" };
                                if ui.button(language.text(pin_label)).clicked() {
                                    conv_patch = Some((
                                        row.id.clone(),
                                        ConversationPatch {
                                            pinned: Some(!row.pinned),
                                            ..Default::default()
                                        },
                                    ));
                                    ui.close();
                                }
                                let arch_label = if row.archived {
                                    "恢复归档"
                                } else {
                                    "归档"
                                };
                                if ui.button(language.text(arch_label)).clicked() {
                                    conv_patch = Some((
                                        row.id.clone(),
                                        ConversationPatch {
                                            archived: Some(!row.archived),
                                            ..Default::default()
                                        },
                                    ));
                                    ui.close();
                                }
                                ui.separator();
                                if ui
                                    .button(
                                        RichText::new(language.text("删除会话"))
                                            .color(palette.danger),
                                    )
                                    .clicked()
                                {
                                    open_dialog = Some(ActionBody::DeleteConversation {
                                        conversation_id: row.id.clone(),
                                        title: row.title.clone(),
                                    });
                                    ui.close();
                                }
                            });
                        }
                        ui.add_space(3.);
                    });
                }
            });

        if let Some(conv) = open_conv {
            self.open(ctx, conv);
        }
        if let Some((path, project_id)) = new_in_project {
            self.new_view(ctx, Some(path), Some(project_id));
        }
        if let Some((id, patch)) = conv_patch {
            self.submit_conversation_patch(ctx, id, patch);
        }
        if let Some((id, patch)) = project_patch {
            self.submit_project_patch(ctx, id, patch);
        }
        if let Some(body) = open_dialog {
            self.open_action(body);
        }
    }

    pub(super) fn conversation_attention(&self, conversation_id: &str) -> Option<&SessionAttention> {
        self.attention
            .iter()
            .find(|entry| entry.conversation_id == conversation_id)
    }
}
