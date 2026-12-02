use super::*;

pub(super) struct SessionGroup {
    pub(super) key: egui::Id,
    pub(super) project_id: Option<String>,
    pub(super) path: PathBuf,
    pub(super) name: String,
    pub(super) rows: Vec<Session>,
}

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


pub(super) fn paint_line(ui: &Ui, origin: egui::Pos2, text: &str, size: f32, color: Color32, width: f32) {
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

pub(super) fn sidebar_row(
    ui: &mut Ui,
    title: &str,
    detail: &str,
    selected: bool,
    indent: f32,
    running: bool,
    attention: SidebarAttention,
) -> bool {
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
    response
        .on_hover_text(attention.description(language, &format!("{title}\n{detail}")))
        .clicked()
}


impl Desktop {
    pub(super) fn sidebar(&mut self, ctx: &egui::Context, header: &WindowHeader) {
        let palette = Palette::from_context(ctx);
        let language = self.language;
        let min_width = 240.;
        let max_width = (ctx.available_rect().width() - 480.).clamp(min_width, 420.);
        let integrated_brand = header.caption_width() > 0.;
        let margin = Margin {
            top: if integrated_brand { 0 } else { 13 },
            ..Margin::same(13)
        };
        show_side_panel(
            ctx,
            egui::SidePanel::left("sidebar")
                .default_width(258.)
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
                        // Leave the panel's resize handle available at the right edge.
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
                                    .hint_text(language.text("搜索会话或目录"))
                                    .frame(false)
                                    .desired_width(ui.available_width()),
                                false,
                                || false,
                            );
                        });
                    });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    ui.spacing_mut().button_padding.x = 6.;
                    for (provider, label) in [
                        (None, language.text("全部")),
                        (Some(Provider::Codex), "Codex"),
                        (Some(Provider::Claude), "Claude"),
                        (Some(Provider::Antigravity), "Antigravity"),
                    ] {
                        let active = self.filters == provider;
                        if ui
                            .add(
                                Button::new(RichText::new(label).size(11.5).color(if active {
                                    palette.ink
                                } else {
                                    palette.muted
                                }))
                                .min_size(vec2(0., 25.))
                                .small()
                                .selected(active)
                                .frame_when_inactive(active),
                            )
                            .clicked()
                        {
                            self.filters = provider;
                        }
                    }
                });
                self.sidebar_native_search(ui, ctx);
                ui.add_space(9.);
                ui.horizontal(|ui| {
                    ui.add_space(6.);
                    ui.label(
                        RichText::new(language.text("项目"))
                            .size(12.)
                            .color(palette.muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let spinning = !self.inventory_pending.is_empty();
                        if Icon::refresh_button(
                            ui,
                            language.text("刷新历史"),
                            palette.muted,
                            spinning,
                        )
                        .clicked()
                        {
                            self.refresh_inventory(ctx, true);
                            self.collaborations.refresh(ctx);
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
                                self.quota_provider = self.view.provider;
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
                self.session_list(ui, ctx);
            },
        );
    }

    pub(super) fn sidebar_native_search(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let language = self.language;
        let palette = Palette::of(ui);
        if self.search.trim().is_empty()
            || self
                .filters
                .is_some_and(|provider| provider != Provider::Codex)
        {
            if self.native_search.pending || !self.native_search.hits.is_empty() {
                self.native_search.serial += 1;
                self.native_search.pending = false;
                self.native_search.hits.clear();
            }
            return;
        }
        ui.label(
            RichText::new(language.text(if self.remote.is_some() {
                "按标题和路径筛选"
            } else {
                "本地标题与路径筛选"
            }))
            .size(11.)
            .color(palette.muted),
        );
        ui.collapsing(language.text("Codex 原生全文搜索"), |ui| {
            let changed = ui
                .checkbox(
                    &mut self.native_search.archived,
                    language.text("包含已归档会话"),
                )
                .changed();
            if changed || self.native_search.query != self.search {
                self.native_search.serial += 1;
                self.native_search.pending = false;
                self.native_search.hits.clear();
                self.native_search.error = None;
                self.native_search.query = self.search.clone();
            }
            if ui
                .add_enabled(
                    !self.native_search.pending,
                    Button::new(language.text("全文搜索")),
                )
                .clicked()
            {
                self.native_search.serial += 1;
                let serial = self.native_search.serial;
                let query = self.search.clone();
                let archived = self.native_search.archived;
                self.native_search.query = query.clone();
                self.native_search.pending = true;
                self.native_search.error = None;
                self.background(ctx, move |workspace| {
                    Update::NativeSearch(
                        serial,
                        workspace.search(Provider::Codex, &query, archived),
                    )
                });
            }
            if self.native_search.pending {
                ui.label(
                    RichText::new(language.text("正在搜索…"))
                        .small()
                        .color(palette.muted),
                );
            }
            if let Some(error) = &self.native_search.error {
                ui.label(
                    RichText::new(language.text(error))
                        .small()
                        .color(palette.warn),
                );
            }
            let mut open = None;
            egui::ScrollArea::vertical()
                .id_salt("native search hits")
                .max_height(180.)
                .show(ui, |ui| {
                    for (index, hit) in self.native_search.hits.iter().enumerate() {
                        if hit["thread"]["id"].as_str().is_some_and(|id| {
                            self.collaborations.contains_session(Provider::Codex, id)
                        }) {
                            continue;
                        }
                        ui.push_id(index, |ui| {
                            let row = &hit["thread"];
                            let title = row["name"]
                                .as_str()
                                .or(hit["snippet"].as_str())
                                .unwrap_or(language.text("未命名会话"));
                            if ui
                                .add(
                                    Button::new(title)
                                        .wrap()
                                        .min_size(vec2(ui.available_width(), 28.)),
                                )
                                .clicked()
                                && let Some(id) = row["id"].as_str()
                            {
                                open = Some(id.to_owned());
                            }
                            if let Some(snippet) =
                                hit["snippet"].as_str().filter(|snippet| *snippet != title)
                            {
                                ui.add(
                                    Label::new(RichText::new(snippet).small().color(palette.muted))
                                        .truncate(),
                                );
                            }
                        });
                    }
                });
            if let Some(id) = open
                && self.can_navigate_in_workspace()
            {
                let query = self.native_search.query.clone();
                self.park_outgoing();
                self.begin_navigation();
                self.view = View::new(Provider::Codex);
                self.view.id = Some(id);
                self.restore_cached_history();
                self.restore_outgoing(ctx);
                self.action_dialog = None;
                self.note = None;
                self.load_models(ctx, Provider::Codex, false);
                self.restore_permission_mode(ctx);
                self.request_history(ctx, false, Some(query));
            }
        });
    }

    pub(super) fn session_list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        if let Some(warning) = Provider::ALL
            .into_iter()
            .filter(|provider| self.filters.is_none_or(|filter| filter == *provider))
            .find_map(|provider| {
                self.inventories
                    .get(&provider)
                    .and_then(|result| match result {
                        Ok(inventory) => inventory
                            .warning
                            .as_deref()
                            .map(|warning| language.text(warning).to_owned()),
                        Err(error) => {
                            Some(format!("{} · {}", provider.label(), language.text(error)))
                        }
                    })
            })
        {
            ui.add(egui::Label::new(RichText::new(warning).color(palette.muted).size(12.)).wrap());
        }
        let query = self.search.trim().to_lowercase();
        let catalog = self.codex_projects();
        let native: HashMap<_, _> = catalog
            .iter()
            .map(|project| (project.id.as_str(), project))
            .collect();
        let mut sessions: Vec<_> = self
            .inventories
            .values()
            .filter_map(|list| list.as_ref().ok())
            .flat_map(|list| &list.sessions)
            .filter(|row| {
                self.filters.is_none_or(|filter| {
                    row.provider == filter || row.linked_providers.contains(&filter)
                })
            })
            .filter(|row| !self.collaborations.contains_session(row.provider, &row.id))
            .collect();
        sessions.sort_by_key(|row| std::cmp::Reverse(row.updated));
        let mut project_indices = HashMap::new();
        let mut projects = Vec::new();
        let mut project_names = HashMap::new();
        for row in sessions {
            let project = if row.provider == Provider::Codex {
                row.project_id
                    .as_deref()
                    .and_then(|id| native.get(id).copied())
            } else if self.filters.is_none() {
                let mut matches = catalog
                    .iter()
                    .filter(|project| project.roots.contains(&row.cwd));
                matches.next().filter(|_| matches.next().is_none())
            } else {
                None
            };
            if !query.is_empty()
                && !row.title.to_lowercase().contains(&query)
                && !row.cwd.to_string_lossy().to_lowercase().contains(&query)
                && !project.is_some_and(|project| project.name.to_lowercase().contains(&query))
            {
                continue;
            }
            let group_id = match project {
                Some(project) => ui.make_persistent_id(("codex project", &project.id)),
                None => ui.make_persistent_id(("project", &row.cwd)),
            };
            let index = *project_indices.entry(group_id).or_insert_with(|| {
                let path = project
                    .and_then(|project| project.roots.first())
                    .unwrap_or(&row.cwd);
                let name = project.map_or_else(
                    || {
                        path.file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy()
                            .into_owned()
                    },
                    |project| project.name.clone(),
                );
                *project_names.entry(name.clone()).or_insert(0) += 1;
                projects.push(SessionGroup {
                    key: group_id,
                    project_id: project.map(|project| project.id.clone()),
                    path: path.clone(),
                    name,
                    rows: Vec::new(),
                });
                projects.len() - 1
            });
            projects[index].rows.push(row.clone());
        }
        let running = self
            .running
            .iter()
            .filter(|row| self.filters.is_none_or(|filter| filter == row.provider))
            .filter(|row| !self.collaborations.contains_run(row))
            .cloned()
            .collect::<Vec<_>>();
        let extra_attention = self
            .attention
            .iter()
            .filter(|entry| self.filters.is_none_or(|filter| filter == entry.provider))
            .filter(|entry| query.is_empty() || entry.title.to_lowercase().contains(&query))
            .filter(|entry| !running.iter().any(|run| run.id == entry.run_id))
            .filter(|entry| {
                entry.session_id.as_ref().is_none_or(|id| {
                    !self.collaborations.contains_session(entry.provider, id)
                        && !self
                            .inventories
                            .get(&entry.provider)
                            .is_some_and(|inventory| {
                                inventory.as_ref().is_ok_and(|inventory| {
                                    inventory.sessions.iter().any(|row| row.id == *id)
                                })
                            })
                })
            })
            .cloned()
            .collect::<Vec<_>>();
        let loading = self
            .inventory_pending
            .iter()
            .any(|provider| self.filters.is_none_or(|filter| filter == *provider));
        let loading_text = if self.remote.is_some() {
            "正在读取会话…"
        } else {
            "正在读取本机历史…"
        };
        if loading && projects.is_empty() && running.is_empty() && extra_attention.is_empty() {
            centered_loading(ui, loading_text);
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("session rows")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for run in &running {
                    let attention = self.attention.iter().find(|entry| {
                        entry.provider == run.provider
                            && (entry.run_id == run.id
                                || run
                                    .session_id
                                    .as_ref()
                                    .is_some_and(|id| entry.session_id.as_ref() == Some(id)))
                    });
                    if sidebar_row(
                        ui,
                        &run.title,
                        run.active_provider.unwrap_or(run.provider).label(),
                        self.view.run.as_ref() == Some(&run.id),
                        0.,
                        true,
                        SidebarAttention::from(attention),
                    ) {
                        self.open_run(ctx, run.clone());
                    }
                }
                for entry in &extra_attention {
                    let selected = self.active_attention().is_some_and(|active| {
                        active.provider == entry.provider && active.run_id == entry.run_id
                    });
                    if sidebar_row(
                        ui,
                        &entry.title,
                        entry.provider.label(),
                        selected,
                        0.,
                        false,
                        SidebarAttention::from(Some(entry)),
                    ) {
                        self.open_attention(ctx, entry.clone());
                    }
                }
                if projects.is_empty() && running.is_empty() && extra_attention.is_empty() {
                    let text = if loading {
                        language.text(loading_text)
                    } else if !query.is_empty() {
                        language.text("没有匹配的会话")
                    } else {
                        language.text(if self.remote.is_some() {
                            "暂无会话"
                        } else {
                            "暂无本机会话"
                        })
                    };
                    ui.label(RichText::new(text).color(palette.muted).size(13.));
                }
                for (
                    index,
                    SessionGroup {
                        key,
                        project_id,
                        path,
                        name,
                        rows,
                    },
                ) in projects.into_iter().enumerate()
                {
                    let project_name = if project_names[&name] > 1 {
                        if project_id.is_some() {
                            format!("{name} · {}", path.display())
                        } else {
                            path.display().to_string()
                        }
                    } else {
                        name
                    };
                    let active = rows.iter().any(|row| {
                        self.view.provider == row.provider && self.view.id.as_ref() == Some(&row.id)
                    });
                    let mut state =
                        egui::collapsing_header::CollapsingState::load_with_default_open(
                            ctx,
                            key,
                            index == 0 || active,
                        );
                    if !query.is_empty() {
                        state.set_open(true);
                    }
                    let openness = state.openness(ctx);
                    let mut project_attention = SidebarAttention::default();
                    if !state.is_open() {
                        for row in &rows {
                            if let Some(entry) = self.session_attention(row) {
                                project_attention.add(entry);
                            }
                        }
                    }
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
                                        &[("project", &project_name)],
                                    ),
                                );
                                let mut atoms = Atoms::new((
                                    Icon::Right.atom(),
                                    Icon::Folder.atom(),
                                    RichText::new(&project_name).size(13.),
                                    Atom::grow(),
                                ));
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
                                for mark in project_attention.marks() {
                                    if let Some((_, rect)) = header
                                        .custom_rects()
                                        .find(|(id, _)| *id == egui::Id::new(mark))
                                    {
                                        mark.paint(ui.painter(), rect.center(), palette);
                                    }
                                }
                                header.response.widget_info(|| {
                                    WidgetInfo::labeled(
                                        WidgetType::Button,
                                        header.response.enabled(),
                                        project_attention.description(language, &project_name),
                                    )
                                });
                                let header = header.response.on_hover_text(
                                    project_attention
                                        .description(language, &path.display().to_string()),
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
                        if let Some(button) = focused {
                            ui.painter().rect_stroke(
                                button.rect.shrink(2.),
                                6,
                                Stroke::new(1., palette.accent),
                                StrokeKind::Inside,
                            );
                        }
                        if header.clicked() {
                            state.toggle(ui);
                        }
                        if new_session.clicked() {
                            state.set_open(true);
                            self.new_view(ctx, Some(path.clone()), project_id);
                        }
                    });
                    state.show_body_unindented(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        for row in rows {
                            let selected = self.view.provider == row.provider
                                && self.view.id.as_ref() == Some(&row.id);
                            let is_running = running.iter().any(|run| {
                                run.provider == row.provider
                                    && run.session_id.as_ref() == Some(&row.id)
                            });
                            let provider_label = if row.linked_providers.len() > 1 {
                                row.linked_providers
                                    .iter()
                                    .map(|provider| provider.label())
                                    .collect::<Vec<_>>()
                                    .join(" · ")
                            } else {
                                row.active_provider.unwrap_or(row.provider).label().to_owned()
                            };
                            if sidebar_row(
                                ui,
                                &row.title,
                                &provider_label,
                                selected,
                                17.,
                                is_running,
                                SidebarAttention::from(self.session_attention(&row)),
                            ) {
                                self.open(ctx, row);
                            }
                        }
                        ui.add_space(3.);
                    });
                }
            });
    }

    pub(super) fn session_attention(&self, session: &Session) -> Option<&SessionAttention> {
        self.attention.iter().find(|entry| {
            entry.provider == session.provider && entry.session_id.as_ref() == Some(&session.id)
        })
    }

}
