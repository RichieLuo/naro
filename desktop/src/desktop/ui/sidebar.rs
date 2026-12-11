use super::*;

const PROJECT_HEADER_HEIGHT: f32 = 30.;

struct StickyProjectHeader {
    slot: Rect,
    viewport_top: f32,
}

impl StickyProjectHeader {
    fn reserve(ui: &mut Ui, viewport_top: f32) -> Self {
        let (_, slot) = ui.allocate_space(vec2(ui.available_width(), PROJECT_HEADER_HEIGHT));
        Self { slot, viewport_top }
    }

    fn clip_body(&self, ui: &mut Ui) {
        if self.slot.top() < self.viewport_top {
            let mut clip = ui.clip_rect();
            clip.min.y = clip.min.y.max(self.viewport_top + self.slot.height());
            ui.set_clip_rect(clip);
        }
    }

    fn show(self, ui: &mut Ui, key: egui::Id, add_header: impl FnOnce(&mut Ui)) {
        let top = self
            .viewport_top
            .min(ui.next_widget_position().y - self.slot.height())
            .max(self.slot.top());
        let rect = self.slot.translate(vec2(0., top - self.slot.top()));
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(key).max_rect(rect));
        add_header(&mut child);
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct SidebarAttention {
    pub(super) reply: bool,
    pub(super) error: bool,
    pub(super) approval: bool,
    pub(super) team_attention: bool,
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
            (self.team_attention, SidebarMark::Attention),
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
    Attention,
}

impl SidebarMark {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Reply => "未读回复",
            Self::Error => "会话出错",
            Self::Approval => "权限待确认",
            Self::Attention => "团队需关注",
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
            Self::Attention => {
                let stroke = Stroke::new(1.4, palette.warn);
                painter.circle_stroke(at, 5.5, stroke);
                painter.circle_filled(at, 1.3, palette.warn);
            }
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
) -> Rect {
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
    let bounds = galley.mesh_bounds.translate(origin.to_vec2());
    ui.painter().galley(origin, galley, color);
    bounds
}

pub(super) enum SidebarDetail<'a> {
    Providers(&'a [Provider]),
    Text(&'a str),
}

pub(super) fn sidebar_row_response(
    ui: &mut Ui,
    title: &str,
    detail: SidebarDetail<'_>,
    selected: bool,
    indent: f32,
    pinned: bool,
    running: bool,
    attention: SidebarAttention,
) -> egui::Response {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let mut unique_providers = Vec::new();
    let text_detail = match detail {
        SidebarDetail::Providers(providers) => {
            for provider in providers {
                if !unique_providers.contains(provider) {
                    unique_providers.push(*provider);
                }
            }
            None
        }
        SidebarDetail::Text(text) => Some(text),
    };
    let detail = text_detail.map(str::to_owned).unwrap_or_else(|| {
        unique_providers.iter().map(|provider| provider.label()).collect::<Vec<_>>().join(" · ")
    });
    let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.), egui::Sense::hover());
    let rect = Rect::from_min_max(outer.min + vec2(indent, 0.), outer.max);
    let response = ui.interact(rect, ui.next_auto_id(), egui::Sense::click());
    ui.skip_ahead_auto_ids(1);
    response.widget_info(|| {
        let mut label = if running {
            language.format("{title}，正在运行", &[("title", title)])
        } else {
            title.to_owned()
        };
        label.push('\n');
        label.push_str(&detail);
        if pinned {
            label.push('\n');
            label.push_str(language.text("已置顶"));
        }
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
            let slot =
                Rect::from_center_size(egui::pos2(right - 9., rect.center().y), vec2(18., 18.));
            run_indicator::paint_at(ui, slot.shrink(1.));
            right = slot.left() - 7.;
        }
        let title_x = x + if pinned { 19. } else { 0. };
        let title_bounds = paint_line(
            ui,
            egui::pos2(title_x, rect.top() + 6.),
            title,
            13.,
            palette.ink,
            (right - title_x).max(1.),
        );
        if pinned {
            Icon::Pin.paint(
                painter,
                egui::pos2(x + 7., title_bounds.center().y),
                palette.muted,
            );
        }
        if let Some(text) = text_detail {
            paint_line(ui, egui::pos2(x, rect.top() + 28.), text, 11., palette.muted, (right - x).max(1.));
        }
        for (index, provider) in unique_providers.iter().enumerate() {
            let logo_rect = Rect::from_min_size(
                egui::pos2(x + index as f32 * 20., rect.top() + 29.),
                vec2(14., 14.),
            );
            paint_provider_logo(ui, *provider, logo_rect);
        }
    }
    response.on_hover_text(attention.description(language, &format!("{title}\n{detail}")))
}

pub(super) const SIDEBAR_DEFAULT_WIDTH: f32 = 258.;
pub(super) const SIDEBAR_MIN_WIDTH: f32 = 240.;

pub(super) fn sidebar_max_width(ctx: &egui::Context) -> f32 {
    (ctx.available_rect().width() - 480.).clamp(SIDEBAR_MIN_WIDTH, 420.)
}

pub(super) fn sidebar_project_atoms(title: &str, pinned: bool) -> Atoms<'_> {
    let mut atoms = Atoms::new(Icon::Right.atom());
    if pinned {
        atoms.push_right(Icon::Pin.atom());
    }
    atoms.push_right(Icon::Folder.atom());
    atoms.push_right(RichText::new(title).size(13.));
    atoms.push_right(Atom::grow());
    atoms
}

pub(super) fn paint_project_pin(ui: &Ui, header: &egui::AtomLayoutResponse, title: &str) {
    if let Some(rect) = header.rect(egui::Id::new(Icon::Pin)) {
        let palette = Palette::of(ui);
        let galley = egui::WidgetText::from(RichText::new(title).size(13.)).into_galley(
            ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::FontSelection::Default,
        );
        // Atom layout centers line boxes; use the visible glyph center, as session pins do.
        let y = rect.center().y + galley.mesh_bounds.center().y - galley.rect.center().y;
        Icon::Pin.paint(ui.painter(), egui::pos2(rect.center().x, y), palette.muted);
    }
}

enum DeviceSwitch {
    Local,
    Remote(String),
}

fn device_switch_tabs(
    ui: &mut Ui,
    devices: &[DeviceChoice<'_>],
    current: Option<&str>,
    can_switch: bool,
) -> Option<DeviceSwitch> {
    if devices.is_empty() {
        return None;
    }
    ui.add_space(5.);
    let active_id = ui.make_persistent_id("active device tab");
    let previous = ui.data(|data| data.get_temp::<Option<String>>(active_id));
    let scroll_to_active = previous.as_ref().is_none_or(|previous| previous.as_deref() != current);
    if scroll_to_active {
        ui.data_mut(|data| data.insert_temp(active_id, current.map(str::to_owned)));
    }
    let mut next = None;
    egui::ScrollArea::horizontal()
        .scroll_source(SCROLL_SOURCE)
        .id_salt("sidebar device tabs")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.;
                let local = (None, Language::in_ui(ui).text("本机"), Some(true));
                let remotes = devices
                    .iter()
                    .map(|device| (Some(device.address.as_str()), device.name, device.online));
                for (address, name, online) in std::iter::once(local).chain(remotes) {
                    let selected = address == current;
                    let response = ui
                        .push_id(address, |ui| {
                            ui.add_enabled_ui(can_switch || selected, |ui| {
                                device_switch_tab(ui, name, address, online, selected)
                            })
                            .inner
                        })
                        .inner;
                    if selected && scroll_to_active {
                        response.scroll_to_me(None);
                    } else if !selected && response.clicked() {
                        next = Some(match address {
                            Some(address) => DeviceSwitch::Remote(address.to_owned()),
                            None => DeviceSwitch::Local,
                        });
                    }
                }
            });
        });
    next
}

fn device_switch_tab(
    ui: &mut Ui,
    name: &str,
    address: Option<&str>,
    online: Option<bool>,
    selected: bool,
) -> egui::Response {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let name = name.trim();
    let name = if name.is_empty() {
        address.unwrap_or_default()
    } else {
        name
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        FontId::proportional(12.5),
        if selected { palette.ink } else { palette.muted },
    );
    job.wrap.max_width = 99.;
    job.wrap.max_rows = 1;
    let title = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let text_inset = if online.is_some() { 17. } else { 8. };
    let (rect, response) = ui.allocate_exact_size(
        vec2(text_inset + title.size().x + 8., 30.),
        egui::Sense::click(),
    );
    let status = online.map(|online| language.text(if online { "在线" } else { "离线" }));
    let label = status.map_or_else(|| name.to_owned(), |status| format!("{name} · {status}"));
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, response.enabled(), selected, &label)
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if selected {
            palette.tint
        } else if response.hovered() || response.has_focus() {
            palette.accent_soft
        } else {
            palette.soft
        };
        painter.rect_filled(rect, 15., fill);
        if let Some(online) = online {
            painter.circle_filled(
                egui::pos2(rect.left() + 8., rect.center().y),
                3.,
                if online { palette.online } else { palette.muted },
            );
        }
        let origin = egui::pos2(rect.left() + text_inset, rect.center().y - title.size().y / 2.);
        painter.galley(origin, title, palette.ink);
    }
    if response.enabled() {
        let tooltip = address.map_or_else(|| label.clone(), |address| format!("{label}\n{address}"));
        response.on_hover_text(tooltip)
    } else {
        response.on_disabled_hover_text(language.text("有操作正在进行，请等待完成后切换设备。"))
    }
}

fn pending_sidebar_runs<'a>(
    projects: &[NaroProject],
    listed_conv_ids: &HashSet<&str>,
    running: &'a [RunSummary],
    query: &str,
) -> HashMap<&'a str, Vec<&'a RunSummary>> {
    let mut pending_by_project: HashMap<&str, Vec<&RunSummary>> = HashMap::new();
    let mut seen = HashSet::new();
    for run in running {
        let id = run.conversation_id.as_str();
        if listed_conv_ids.contains(id)
            || !seen.insert((id, if id.is_empty() { run.id.as_str() } else { "" }))
        {
            continue;
        }
        let project = projects.iter().find(|project| project.id == run.project_id);
        if query.is_empty()
            || run.title.to_lowercase().contains(&query)
            || project.is_some_and(|project| {
                project.name.to_lowercase().contains(&query)
                    || project
                        .root_path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&query)
            })
        {
            pending_by_project
                .entry(project.map_or("", |_| run.project_id.as_str()))
                .or_default()
                .push(run);
        }
    }
    pending_by_project
}

struct LocalSidebarRow {
    id: uuid::Uuid,
    title: String,
    provider: Provider,
    sending: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticky_project_header_pins_then_yields_to_the_next_project() {
        let ctx = egui::Context::default();
        let draw = |offset, events| {
            let mut headers = [Rect::NOTHING; 2];
            let mut row_clip_top = f32::NAN;
            let mut header_clicked = false;
            let mut row_clicked = false;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300., 240.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let viewport_top = ui.available_rect_before_wrap().top();
                        egui::ScrollArea::vertical()
                            .vertical_scroll_offset(offset)
                            .show(ui, |ui| {
                                for (index, title) in
                                    ["First project", "Second project"].into_iter().enumerate()
                                {
                                    let heading = StickyProjectHeader::reserve(ui, viewport_top);
                                    ui.scope(|ui| {
                                        heading.clip_body(ui);
                                        if index == 0 {
                                            row_clip_top = ui.clip_rect().top();
                                        }
                                        for row in 0..8 {
                                            row_clicked |= ui
                                                .add_sized(
                                                    vec2(ui.available_width(), 44.),
                                                    Button::new(format!("Chat {row}")),
                                                )
                                                .clicked();
                                        }
                                    });
                                    heading.show(ui, egui::Id::new(title), |ui| {
                                        let response = ui.add_sized(
                                            vec2(ui.available_width(), PROJECT_HEADER_HEIGHT),
                                            Button::new(title),
                                        );
                                        headers[index] = response.rect;
                                        header_clicked |= response.clicked();
                                    });
                                }
                            });
                    });
                },
            );
            (headers, row_clip_top, header_clicked, row_clicked)
        };

        let (initial, _, _, _) = draw(0., vec![]);
        let top = initial[0].top();
        let next_offset = initial[1].top() - top;
        let scrolled = 120.;
        let (pinned, clip_top, _, _) = draw(scrolled, vec![]);
        assert_eq!(pinned[0].top(), top);
        assert_eq!(clip_top, pinned[0].bottom());
        assert_eq!(pinned[1].top(), initial[1].top() - scrolled);

        let pos = pinned[0].center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (_, _, header_clicked, row_clicked) = draw(
            scrolled,
            vec![egui::Event::PointerMoved(pos), button(true), button(false)],
        );
        assert!(header_clicked);
        assert!(!row_clicked);

        let (handoff, _, _, _) = draw(next_offset - 12., vec![]);
        assert!(handoff[0].top() < top);
        assert_eq!(handoff[0].bottom(), handoff[1].top());
        let (next, _, _, _) = draw(next_offset + 50., vec![]);
        assert!(next[0].bottom() < top);
        assert_eq!(next[1].top(), top);

        assert_eq!(draw(scrolled, vec![]).0[0].top(), top);
    }

    #[test]
    fn sidebar_device_tabs_hide_for_one_device_and_switch_when_clicked() {
        let ctx = egui::Context::default();
        setup(&ctx);
        Language::English.apply(&ctx);
        let devices = [DeviceChoice {
            name: "Office Mac",
            address: "https://office.example".into(),
            online: Some(true),
            owned: true,
        }];
        let mut next = None;
        let mut draw = |devices: &[DeviceChoice<'_>], current, can_switch, events| {
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(240., 300.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        next = device_switch_tabs(ui, devices, current, can_switch);
                        ui.label("Sessions");
                    });
                },
            );
            (output, next.take())
        };
        let tab_rect = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    let rect = text.galley.rect.translate(text.pos.to_vec2());
                    clipped.clip_rect.expand(1.).contains_rect(rect).then_some(rect)
                }
                _ => None,
            })
        };
        assert!(tab_rect(&draw(&[], None, true, vec![]).0, "This computer").is_none());

        let (output, _) = draw(&devices, None, true, vec![]);
        let remote = tab_rect(&output, "Office Mac").unwrap();
        let local = tab_rect(&output, "This computer").unwrap();
        assert!((local.center().y - remote.center().y).abs() < 1.);
        assert!(remote.bottom() < tab_rect(&output, "Sessions").unwrap().top());
        let click = |pos| {
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![egui::Event::PointerMoved(pos), event(true), event(false)]
        };
        let (_, next) = draw(&devices, None, true, click(remote.center()));
        assert!(matches!(next, Some(DeviceSwitch::Remote(address)) if address == devices[0].address));

        let current = Some(devices[0].address.as_str());
        draw(&devices, current, false, vec![]);
        assert!(draw(&devices, current, false, click(local.center())).1.is_none());
        draw(&devices, current, true, vec![]);
        assert!(matches!(
            draw(&devices, current, true, click(local.center())).1,
            Some(DeviceSwitch::Local)
        ));
    }

    #[test]
    fn sidebar_groups_pending_runs_without_duplicating_saved_conversations() {
        let projects = [NaroProject {
            id: "repo".into(),
            name: "Release".into(),
            root_path: "/work/release".into(),
            managed_workspace: false,
            extra_roots: Vec::new(),
            pinned: false,
            archived: false,
            created_at: 0,
            updated_at: 0,
        }];
        let run = |id: &str, conversation_id: &str, project_id: &str, title: &str| RunSummary {
            id: id.into(),
            client_message_id: None,
            conversation_id: conversation_id.into(),
            project_id: project_id.into(),
            title: title.into(),
            provider: Provider::Codex,
            model: None,
            routing: None,
        };
        let running = [
            run("saved-run", "saved-chat", "repo", "V1"),
            run("new-run", "new-chat", "repo", "V2"),
            run("duplicate", "new-chat", "repo", "V2"),
            run("detached-run", "", "", "Unattached"),
        ];
        let listed = HashSet::from(["saved-chat"]);
        let all = pending_sidebar_runs(&projects, &listed, &running, "");
        assert_eq!(all["repo"].len(), 1);
        assert_eq!(all["repo"][0].id, "new-run");
        assert_eq!(all[""][0].id, "detached-run");

        let matching = pending_sidebar_runs(&projects, &listed, &running, "release");
        assert_eq!(matching.len(), 1);
        assert_eq!(matching["repo"][0].id, "new-run");
        assert!(pending_sidebar_runs(&projects, &listed, &running, "unmatched").is_empty());
        let listed = HashSet::from(["saved-chat", "new-chat"]);
        assert!(!pending_sidebar_runs(&projects, &listed, &running, "").contains_key("repo"));
    }
}

impl Desktop {
    fn sidebar_device_tabs(&mut self, ui: &mut Ui) {
        let devices = self.remote_device_choices();
        if devices.is_empty() {
            return;
        }
        let current = self.remote.as_ref().map(RemoteClient::address);
        let next = device_switch_tabs(ui, &devices, current, self.can_switch_workspace());
        match next {
            Some(DeviceSwitch::Local) => self.return_to_local(ui.ctx()),
            Some(DeviceSwitch::Remote(address)) => self.connect_known_device(ui.ctx(), address),
            None => {}
        }
        let palette = Palette::of(ui);
        let language = self.language;
        if self.target_device_pending {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(13.));
                ui.label(RichText::new(language.text("正在连接…")).size(12.).color(palette.muted));
            });
        } else if let Some(error) = &self.target_device_error {
            ui.add(
                Label::new(RichText::new(language.text(error)).size(12.).color(palette.danger))
                    .wrap(),
            );
        }
        ui.add_space(3.);
    }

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
                        egui::Image::new((self.brand.texture_id(ui), egui::Vec2::splat(icon_size)))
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

                ui.add_space(4.);
                let team_count = self.collaborations.teams.len();
                let teams_btn = Button::new((
                    Icon::Team.atom(),
                    RichText::new(language.text("智能团队"))
                        .size(13.)
                        .color(palette.ink),
                    Atom::grow(),
                ))
                .corner_radius(8)
                .min_size(vec2(width, 32.))
                .frame_when_inactive(false)
                .atom_ui(ui);
                Icon::Team.paint_in(
                    ui,
                    &teams_btn,
                    if teams_btn.response.hovered() {
                        palette.accent
                    } else {
                        palette.muted
                    },
                );
                if team_count > 0 {
                    let badge_text = team_count.to_string();
                    let galley = ui.painter().layout_no_wrap(
                        badge_text,
                        FontId::proportional(11.),
                        palette.accent,
                    );
                    let badge_w = (galley.size().x + 12.).max(20.);
                    let badge_rect = Rect::from_center_size(
                        egui::pos2(
                            teams_btn.response.rect.right() - badge_w / 2. - 8.,
                            teams_btn.response.rect.center().y,
                        ),
                        vec2(badge_w, 18.),
                    );
                    ui.painter()
                        .rect_filled(badge_rect, 9., palette.tint);
                    ui.painter().galley(
                        badge_rect.center() - galley.size() / 2.,
                        galley,
                        palette.accent,
                    );
                }
                if teams_btn.response.clicked() {
                    self.teams_page.open = true;
                    self.settings_page = None;
                    self.scheduled_tasks.open = false;
                    ctx.memory_mut(|memory| memory.stop_text_input());
                }

                let enabled_schedules = self.enabled_scheduled_task_count();
                let sched_btn = Button::new((
                    Icon::Clock.atom(),
                    RichText::new(language.text("定时任务"))
                        .size(13.)
                        .color(palette.ink),
                    Atom::grow(),
                ))
                .corner_radius(8)
                .min_size(vec2(width, 32.))
                .frame_when_inactive(false)
                .atom_ui(ui);
                Icon::Clock.paint_in(
                    ui,
                    &sched_btn,
                    if sched_btn.response.hovered() {
                        palette.accent
                    } else {
                        palette.muted
                    },
                );
                if enabled_schedules > 0 {
                    let badge_text = enabled_schedules.to_string();
                    let galley = ui.painter().layout_no_wrap(
                        badge_text,
                        FontId::proportional(11.),
                        palette.accent,
                    );
                    let badge_w = (galley.size().x + 12.).max(20.);
                    let badge_rect = Rect::from_center_size(
                        egui::pos2(
                            sched_btn.response.rect.right() - badge_w / 2. - 8.,
                            sched_btn.response.rect.center().y,
                        ),
                        vec2(badge_w, 18.),
                    );
                    ui.painter()
                        .rect_filled(badge_rect, 9., palette.tint);
                    ui.painter().galley(
                        badge_rect.center() - galley.size() / 2.,
                        galley,
                        palette.accent,
                    );
                }
                if sched_btn.response.clicked() {
                    self.scheduled_tasks.open = true;
                    self.settings_page = None;
                    self.teams_page.open = false;
                    ctx.memory_mut(|memory| memory.stop_text_input());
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
                                    .hint_text(input::hint_text(language.text("搜索会话或项目")))
                                    .frame(false)
                                    .desired_width(ui.available_width()),
                                false,
                                || false,
                            );
                        });
                    });
                self.sidebar_device_tabs(ui);
                ui.add_space(9.);
                ui.horizontal(|ui| {
                    for (archived, label) in [(false, "项目"), (true, "已归档")] {
                        if ui
                            .selectable_label(self.sidebar_archived == archived, language.text(label))
                            .clicked()
                            && self.sidebar_archived != archived
                        {
                            self.sidebar_archived = archived;
                            self.conversation_search.serial += 1;
                            self.conversation_search.query.clear();
                            self.conversation_search.hits.clear();
                            self.conversation_search.pending = false;
                            self.conversation_search.error = None;
                            self.refresh_inventory(ctx, true);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Icon::refresh_button(
                            ui,
                            language.text("刷新列表"),
                            palette.muted,
                            self.workspace_loading
                                && self.workspace_manual_refresh
                                && self.workspace_list_loaded(),
                        )
                        .clicked()
                        {
                            self.refresh_inventory(ctx, true);
                            self.workspace_manual_refresh = true;
                        }
                        if !self.sidebar_archived
                            && self.remote.is_none()
                            && Icon::Plus
                                .button(ui, language.text("添加项目"), palette.muted)
                                .clicked()
                        {
                            self.open_action(ActionBody::CreateProject(ProjectDraft::default()));
                        }
                    });
                });
                self.sidebar_fulltext_search(ui, ctx);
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
                                self.showing_account_quota = true;
                                self.quota_provider = self.view.target_provider;
                                if self.available_engines().contains(&self.quota_provider) {
                                    self.load_quota(ctx, self.quota_provider, false);
                                }
                                ctx.memory_mut(|memory| memory.stop_text_input());
                            }
                            let settings = Button::new((
                                Icon::Gear.atom(),
                                RichText::new(language.text("设置"))
                                    .size(12.5)
                                    .color(palette.ink),
                            ))
                            .min_size(vec2(button_width, 32.))
                            .frame_when_inactive(false)
                            .atom_ui(ui);
                            Icon::Gear.paint_in(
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
                                ctx.memory_mut(|memory| memory.stop_text_input());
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
            let changed = !self.sidebar_archived
                && ui.checkbox(
                    &mut self.conversation_search.archived,
                    RichText::new(language.text("含已归档"))
                        .small()
                        .color(palette.muted),
                ).changed();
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
            let scope = if self.sidebar_archived {
                ConversationSearchScope::Archived
            } else if self.conversation_search.archived {
                ConversationSearchScope::All
            } else {
                ConversationSearchScope::Active
            };
            self.conversation_search.query = query.clone();
            self.conversation_search.pending = true;
            self.conversation_search.error = None;
            self.background(ctx, move |workspace| {
                Update::SearchResults(serial, workspace.search_conversations(&query, scope))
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
                .scroll_source(SCROLL_SOURCE)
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
                            SidebarDetail::Text(&detail),
                            self.view.id.as_deref() == Some(hit.conversation.id.as_str()),
                            0.,
                            self.sidebar_pinned(SidebarPin::Conversation, &hit.conversation.id, hit.conversation.pinned),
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
        let archived = self.sidebar_archived;
        let query = self.search.trim().to_lowercase();
        // Worker sub-runs dispatched out of a team run never get their own sidebar
        // rows: they collapse into the single team main session.
        let running: Vec<RunSummary> = self
            .running
            .iter()
            .filter(|run| !self.collaborations.contains_run(run))
            .cloned()
            .collect();
        let running_ids: HashSet<_> = running
            .iter()
            .map(|run| run.conversation_id.as_str())
            .filter(|id| !id.is_empty())
            .collect();

        if let Some(error) = &self.workspace_error {
            ui.label(RichText::new(error).small().color(palette.danger));
        }

        // Map conversations by project_id, filtered by sidebar query.
        let mut convs_by_project: HashMap<String, Vec<NaroConversation>> = HashMap::new();
        for conv in self
            .conversations
            .iter()
            .filter(|conv| conv.archived == archived)
            .filter(|conv| !self.collaborations.is_worker_conversation(&conv.id))
        {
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
                let mut row = conv.clone();
                row.pinned = self.sidebar_pinned(SidebarPin::Conversation, &row.id, row.pinned);
                convs_by_project.entry(row.project_id.clone()).or_default().push(row);
            }
        }

        let mut listed_conv_ids: HashSet<_> = self
            .conversations
            .iter()
            .map(|conv| conv.id.as_str())
            .collect();
        let scope = self.model_catalog_scope();
        let local_views = std::iter::once((&self.folder, &self.view)).chain(
            self.local_conversations
                .values()
                .filter(|local| local.scope == scope)
                .map(|local| (&local.folder, &local.view)),
        );
        let mut local_by_project: HashMap<String, Vec<LocalSidebarRow>> = HashMap::new();
        for (folder, view) in local_views.filter(|_| !archived) {
            let Some(id) = view.local_id else {
                continue;
            };
            if view.session.is_some() {
                continue;
            }
            if let Some(saved) = view.id.as_deref()
                && !listed_conv_ids.insert(saved)
            {
                continue;
            }
            let project = view
                .project_id
                .as_deref()
                .and_then(|id| self.project_by_id(id))
                .or_else(|| self.projects.iter().find(|project| project.root_path == *folder));
            let title = view.title.clone().unwrap_or_default();
            if query.is_empty()
                || title.to_lowercase().contains(&query)
                || folder.to_string_lossy().to_lowercase().contains(&query)
                || project.is_some_and(|project| project.name.to_lowercase().contains(&query))
            {
                local_by_project
                    .entry(project.map_or_else(String::new, |project| project.id.clone()))
                    .or_default()
                    .push(LocalSidebarRow {
                        id,
                        title,
                        provider: view.target_provider,
                        sending: view.busy(),
                    });
            }
        }
        let mut pending_by_project = if archived {
            HashMap::new()
        } else {
            pending_sidebar_runs(&self.projects, &listed_conv_ids, &running, &query)
        };
        let show_ungrouped = pending_by_project.contains_key("") || local_by_project.contains_key("");
        let mut visible_projects: Vec<NaroProject> = self
            .projects
            .iter()
            .filter(|project| {
                if archived {
                    return convs_by_project.contains_key(&project.id);
                }
                if project.archived {
                    return false;
                }
                query.is_empty()
                    || project.name.to_lowercase().contains(&query)
                    || project
                        .root_path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&query)
                    || convs_by_project.contains_key(&project.id)
                    || pending_by_project.contains_key(project.id.as_str())
                    || local_by_project.contains_key(&project.id)
            })
            .cloned()
            .map(|mut project| {
                project.pinned = self.sidebar_pinned(SidebarPin::Project, &project.id, project.pinned);
                project
            })
            .collect();
        visible_projects.sort_by(|a, b| {
            b.updated_at.cmp(&a.updated_at)
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });

        let extra_attention: Vec<SessionAttention> = self
            .attention
            .iter()
            .filter(|entry| {
                !archived
                    && !listed_conv_ids.contains(entry.conversation_id.as_str())
                    && !running_ids.contains(entry.conversation_id.as_str())
                    && !running.iter().any(|run| run.id == entry.run_id)
                    && !self.collaborations.is_worker_conversation(&entry.conversation_id)
                    && !self.collaborations.is_worker_run(&entry.run_id)
            })
            .cloned()
            .collect();

        let loading_text = if self.remote.is_some() {
            "正在连接电脑上的项目与会话…"
        } else {
            "正在读取项目与会话…"
        };
        if self.workspace_loading
            && !self.workspace_list_loaded()
            && visible_projects.is_empty()
            && !show_ungrouped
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
        let mut open_local = None;
        let mut open_run: Option<RunSummary> = None;
        let mut new_in_project: Option<(PathBuf, String)> = None;
        let mut conv_patch: Option<(String, ConversationPatch)> = None;
        let mut pin_change = None;
        let mut open_dialog: Option<ActionBody> = None;
        let mut takeover_conv: Option<(String, Option<String>)> = None;

        let viewport_top = ui.available_rect_before_wrap().top();
        egui::ScrollArea::vertical()
            .scroll_source(SCROLL_SOURCE)
            .id_salt(("session rows", archived))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut clip = ui.clip_rect();
                clip.min.y = clip.min.y.max(viewport_top);
                ui.set_clip_rect(clip);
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
                            SidebarDetail::Providers(&[entry.provider]),
                            selected,
                            0.,
                            false,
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
                    && !show_ungrouped
                    && extra_attention.is_empty()
                    && self.workspace_error.is_none()
                {
                    let text = if archived && query.is_empty() {
                        language.text("暂无归档会话")
                    } else if !query.is_empty() {
                        language.text("没有匹配的项目或会话")
                    } else if self.remote.is_some() {
                        language.text("暂无项目或会话")
                    } else {
                        language.text("暂无项目，点击上方 + 添加项目，或从本机 CLI 导入会话")
                    };
                    ui.add_space(8.);
                    ui.label(RichText::new(text).color(palette.muted).size(12.5));
                }

                let (pinned_projects, other_projects): (Vec<_>, Vec<_>) = visible_projects
                    .into_iter()
                    .partition(|project| project.pinned);
                for (index, project) in pinned_projects
                    .into_iter()
                    .chain(other_projects)
                    .map(Some)
                    .chain(show_ungrouped.then_some(None))
                    .enumerate()
                {
                    let pinned = project.as_ref().is_some_and(|project| project.pinned);
                    let project_id = project.as_ref().map_or("", |project| project.id.as_str());
                    let mut rows = convs_by_project.remove(project_id).unwrap_or_default();
                    rows.sort_by_key(|row| std::cmp::Reverse(row.updated_at));
                    let pending = pending_by_project.remove(project_id).unwrap_or_default();
                    let mut local = local_by_project.remove(project_id).unwrap_or_default();
                    local.sort_by(|a, b| (&a.title, a.id).cmp(&(&b.title, b.id)));
                    let key = if archived {
                        egui::Id::new(("naro archived project", project_id))
                    } else {
                        egui::Id::new(("naro project", project_id))
                    };
                    let project_label = project.as_ref().map_or_else(
                        || language.text("会话").to_owned(),
                        |project| {
                            if name_counts.get(&project.name).copied().unwrap_or(0) > 1 {
                                format!("{} · {}", project.name, project.root_path.display())
                            } else {
                                project.name.clone()
                            }
                        },
                    );
                    let active = rows
                        .iter()
                        .any(|row| self.view.id.as_deref() == Some(row.id.as_str()))
                        || pending.iter().any(|run| {
                            self.view.matches_run(run)
                                || self.view.run.as_deref() == Some(run.id.as_str())
                        })
                        || local.iter().any(|row| self.view.local_id == Some(row.id))
                        || self.view.project_id.as_deref() == Some(project_id);
                    let mut state =
                        egui::collapsing_header::CollapsingState::load_with_default_open(
                            ctx,
                            key,
                            index == 0
                                || active
                                || project.as_ref().is_some_and(|project| project.pinned),
                        );
                    if !query.is_empty() {
                        state.set_open(true);
                    }
                    let openness = state.openness(ctx);
                    let project_running = !state.is_open()
                        && (!pending.is_empty()
                            || local.iter().any(|row| row.sending)
                            || rows.iter().any(|row| running_ids.contains(row.id.as_str())));
                    let run_attention = |run: &RunSummary| {
                        self.attention.iter().find(|entry| {
                            entry.run_id == run.id
                                || (!run.conversation_id.is_empty()
                                    && entry.conversation_id == run.conversation_id)
                        })
                    };
                    let mut project_attention = SidebarAttention::default();
                    if !state.is_open() {
                        for row in &rows {
                            if let Some(entry) = self.conversation_attention(&row.id) {
                                project_attention.add(entry);
                            }
                        }
                        for entry in pending.iter().filter_map(|run| run_attention(run)) {
                            project_attention.add(entry);
                        }
                    }
                    let row_count = rows.len();
                    let heading = StickyProjectHeader::reserve(ui, viewport_top);
                    state.show_body_unindented(ui, |ui| {
                        heading.clip_body(ui);
                        ui.spacing_mut().item_spacing.y = 4.;
                        if rows.is_empty() && pending.is_empty() && local.is_empty() {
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
                        for row in pinned_rows.into_iter().chain(other_rows) {
                            let selected = self.view.id.as_deref() == Some(row.id.as_str());
                            let team_summary = self.collaborations.team_run_summary(row.last_provider, &row.id);
                            let is_running = running_ids.contains(row.id.as_str())
                                || team_summary.as_ref().is_some_and(|s| s.any_live);
                            let mut attention =
                                SidebarAttention::from(self.conversation_attention(&row.id));
                            if team_summary.as_ref().is_some_and(|s| s.needs_attention) {
                                attention.team_attention = true;
                            }
                            let providers = if row.linked_providers.len() > 1 {
                                row.linked_providers.clone()
                            } else {
                                vec![row.last_provider]
                            };
                            let resp = ui
                                .push_id(&row.id, |ui| {
                                    sidebar_row_response(
                                        ui,
                                        &row.title,
                                        SidebarDetail::Providers(&providers),
                                        selected,
                                        17.,
                                        row.pinned,
                                        is_running,
                                        attention,
                                    )
                                })
                                .inner;
                            if resp.clicked() {
                                open_conv = Some(row.clone());
                            }
                            resp.context_menu(|ui| {
                                context_menu_layout(ui);
                                let ready = !is_running
                                    && !self.action_pending
                                    && !(selected && self.view.busy());
                                if self.remote.is_some() {
                                    let can_takeover = ready
                                        && self.can_switch_workspace()
                                        && !self.reference_takeover_pending;
                                    if ui
                                        .add_enabled(
                                            can_takeover,
                                            Button::new(language.text("接管到本机")),
                                        )
                                        .clicked()
                                    {
                                        let project_name = self
                                            .project_by_id(&row.project_id)
                                            .map(|project| project.name.clone());
                                        takeover_conv = Some((row.id.clone(), project_name));
                                        ui.close();
                                    }
                                    ui.separator();
                                }
                                if ui
                                    .add_enabled(ready, Button::new(language.text("重命名")))
                                    .clicked()
                                {
                                    open_dialog = Some(ActionBody::RenameConversation {
                                        conversation_id: row.id.clone(),
                                        name: row.title.clone(),
                                    });
                                    ui.close();
                                }
                                let pin_label = if row.pinned {
                                    "取消置顶"
                                } else {
                                    "置顶会话"
                                };
                                if ui.button(language.text(pin_label)).clicked() {
                                    pin_change = Some((SidebarPin::Conversation, row.id.clone(), !row.pinned));
                                    ui.close();
                                }
                                let arch_label = if row.archived {
                                    "恢复归档"
                                } else {
                                    "归档"
                                };
                                if ui
                                    .add_enabled(ready, Button::new(language.text(arch_label)))
                                    .clicked()
                                {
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
                                    .add_enabled(
                                        ready,
                                        Button::new(
                                            RichText::new(language.text("删除会话"))
                                                .color(palette.danger),
                                        ),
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
                        for row in local {
                            let response = ui
                                .push_id(row.id, |ui| {
                                    sidebar_row_response(
                                        ui,
                                        &row.title,
                                        SidebarDetail::Providers(&[row.provider]),
                                        self.view.local_id == Some(row.id),
                                        17.,
                                        false,
                                        row.sending,
                                        SidebarAttention::default(),
                                    )
                                })
                                .inner;
                            if response.clicked() {
                                open_local = Some(row.id);
                            }
                        }
                        for run in pending {
                            let selected = self.view.matches_run(run)
                                || self.view.run.as_deref() == Some(run.id.as_str());
                            let row_id = if run.conversation_id.is_empty() {
                                &run.id
                            } else {
                                &run.conversation_id
                            };
                            let response = ui
                                .push_id(row_id, |ui| {
                                    sidebar_row_response(
                                        ui,
                                        &run.title,
                                        SidebarDetail::Providers(&[run.provider]),
                                        selected,
                                        17.,
                                        false,
                                        true,
                                        SidebarAttention::from(run_attention(run)),
                                    )
                                })
                                .inner;
                            if response.clicked() {
                                open_run = Some(run.clone());
                            }
                        }
                        ui.add_space(3.);
                    });
                    heading.show(ui, key, |ui| {
                        let background = ui.painter().add(egui::Shape::Noop);
                        let row = ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), PROJECT_HEADER_HEIGHT),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 2.;
                                ui.spacing_mut().button_padding.x = 5.;
                                let widgets = &mut ui.visuals_mut().widgets;
                                for visuals in [&mut widgets.hovered, &mut widgets.active] {
                                    visuals.weak_bg_fill = Color32::TRANSPARENT;
                                    visuals.bg_stroke = Stroke::NONE;
                                }
                                let new_session = project.as_ref().filter(|_| !archived).map(|_| {
                                    Icon::Plus.button_layout(
                                        ui,
                                        &language.format(
                                            "在 {project} 新建会话",
                                            &[("project", &project_label)],
                                        ),
                                    )
                                });
                                let mut atoms = sidebar_project_atoms(&project_label, pinned);
                                let running_id = egui::Id::new("project run indicator");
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
                                    .min_size(vec2(ui.available_width(), PROJECT_HEADER_HEIGHT))
                                    .truncate()
                                    .frame_when_inactive(false)
                                    .atom_ui(ui);
                                Icon::paint_chevron_in(ui, &header, openness, palette.muted);
                                Icon::Folder.paint_in(ui, &header, palette.muted);
                                paint_project_pin(ui, &header, &project_label);
                                if project_running
                                    && let Some((_, rect)) =
                                        header.custom_rects().find(|(id, _)| *id == running_id)
                                {
                                    run_indicator::paint_at(ui, rect);
                                }
                                for mark in project_attention.marks() {
                                    if let Some((_, rect)) = header
                                        .custom_rects()
                                        .find(|(id, _)| *id == egui::Id::new(mark))
                                    {
                                        mark.paint(ui.painter(), rect.center(), palette);
                                    }
                                }
                                let header = header.response;
                                let mut tooltip = project.as_ref().map_or_else(
                                    || project_label.clone(),
                                    |project| {
                                        if project.managed_workspace {
                                            project_label.clone()
                                        } else {
                                            project.root_path.display().to_string()
                                        }
                                    },
                                );
                                if pinned || project_running {
                                    let mut accessible_label = if project_running {
                                        language.format("{title}，正在运行", &[("title", &project_label)])
                                    } else {
                                        project_label.clone()
                                    };
                                    if pinned {
                                        accessible_label.push('\n');
                                        accessible_label.push_str(language.text("已置顶"));
                                        tooltip.push('\n');
                                        tooltip.push_str(language.text("已置顶"));
                                    }
                                    header.widget_info(|| {
                                        WidgetInfo::labeled(
                                            WidgetType::Button,
                                            header.enabled(),
                                            project_attention
                                                .description(language, &accessible_label),
                                        )
                                    });
                                    if project_running {
                                        tooltip.push('\n');
                                        tooltip.push_str(language.text("正在运行"));
                                    }
                                }
                                let header = header.on_hover_text(
                                    project_attention.description(language, &tooltip),
                                );
                                (header, new_session)
                            },
                        );
                        let (header, new_session) = row.inner;
                        let row_hovered = ui.rect_contains_pointer(row.response.rect);
                        if let Some(button) = &new_session
                            && (row_hovered || button.response.has_focus())
                        {
                            Icon::Plus.paint_in(ui, button, palette.muted);
                        }
                        let new_session = new_session.map(|button| button.response);
                        let highlighted = row_hovered
                            || header.has_focus()
                            || new_session
                                .as_ref()
                                .is_some_and(|button| button.has_focus());
                        let pressed = highlighted
                            && (header.is_pointer_button_down_on()
                                || new_session
                                    .as_ref()
                                    .is_some_and(|button| button.is_pointer_button_down_on()));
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
                            state.store(ctx);
                        }
                        if let Some(project) = &project && !archived {
                            header.context_menu(|ui| {
                                context_menu_layout(ui);
                                if ui.button(language.text("新建会话")).clicked() {
                                    new_in_project =
                                        Some((project.root_path.clone(), project.id.clone()));
                                    ui.close();
                                }
                                if ui.button(language.text("编辑项目")).clicked() {
                                    open_dialog = Some(ActionBody::EditProject {
                                        project_id: project.id.clone(),
                                        draft: ProjectDraft {
                                            name: project.name.clone(),
                                            roots: (!project.managed_workspace)
                                                .then(|| project.root_path.clone())
                                                .into_iter()
                                                .chain(project.extra_roots.iter().cloned())
                                                .collect(),
                                            ..Default::default()
                                        },
                                        conversation_count: row_count,
                                    });
                                    ui.close();
                                }
                                let pin_label = if project.pinned {
                                    "取消置顶"
                                } else {
                                    "置顶项目"
                                };
                                if ui.button(language.text(pin_label)).clicked() {
                                    pin_change = Some((SidebarPin::Project, project.id.clone(), !project.pinned));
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
                            if new_session.is_some_and(|button| button.clicked()) {
                                state.set_open(true);
                                state.store(ctx);
                                new_in_project =
                                    Some((project.root_path.clone(), project.id.clone()));
                            }
                        }
                    });
                }
            });

        if let Some(conv) = open_conv {
            self.open(ctx, conv);
        }
        if let Some(id) = open_local {
            self.open_local_conversation(ctx, id);
        }
        if let Some(run) = open_run {
            self.open_run(ctx, run);
        }
        if let Some((path, project_id)) = new_in_project {
            self.new_view(ctx, Some(path), Some(project_id));
        }
        if let Some((id, patch)) = conv_patch {
            self.submit_conversation_patch(ctx, id, patch);
        }
        if let Some((kind, id, pinned)) = pin_change {
            self.set_sidebar_pin(ctx, kind, id, pinned);
        }
        if let Some(body) = open_dialog {
            self.open_action(body);
        }
        if let Some((conversation_id, project_name)) = takeover_conv {
            self.takeover_remote_conversation(ctx, conversation_id, project_name);
        }
    }

    pub(super) fn conversation_attention(&self, conversation_id: &str) -> Option<&SessionAttention> {
        self.attention
            .iter()
            .find(|entry| entry.conversation_id == conversation_id)
    }
}
