//! Wave 5 全页视图：插件管理（dsh-client-ui-plugin-manager）与自动化任务（dsh-client-ui-schedule）。

use crate::net::{
    BundleInfoDto, Cmd, PluginEntryDto, PluginInventorySnapshotDto, PluginRegistriesDto,
    ScheduleEntryDto, ScheduleHistoryPageDto, resolve_localized_text,
};
use crate::right_sidebar::text_edit_from;
use crate::theme::{
    Dsw, dsw, dsw_kit, mono_style, type_s14, type_s16, type_s20, type_t11, type_xs13, type_xxs12,
};
use crate::{State, icons};
use rune::{Color, El, ScrollSpec, TextEdit, col, el, icon, row, spacer, text, text_input};
use rune_kit::Dialog;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(crate) struct PluginsUiState {
    pub(crate) bundles: Option<Vec<BundleInfoDto>>,
    pub(crate) plugins: Vec<PluginEntryDto>,
    pub(crate) inventory: Option<PluginInventorySnapshotDto>,
    pub(crate) registries: Option<PluginRegistriesDto>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) selected_bundle: Option<String>,
    pub(crate) component_filter_edit: TextEdit,
    pub(crate) uninstall_confirm: Option<String>,
    pub(crate) install_open: bool,
    pub(crate) install_guide_open: bool,
    pub(crate) install_spec_edit: TextEdit,
    pub(crate) install_registry_mode: String,
    pub(crate) install_custom_reg_edit: TextEdit,
    pub(crate) inspecting: bool,
    pub(crate) inspect_result: Option<Result<Value, String>>,
    pub(crate) installing: bool,
    pub(crate) install_req_id: String,
    pub(crate) install_result: Option<Result<Value, String>>,
    pub(crate) notice: Option<Result<String, String>>,
}

impl Default for PluginsUiState {
    fn default() -> Self {
        Self {
            bundles: None,
            plugins: Vec::new(),
            inventory: None,
            registries: None,
            loading: false,
            error: None,
            selected_bundle: None,
            component_filter_edit: TextEdit::default(),
            uninstall_confirm: None,
            install_open: false,
            install_guide_open: false,
            install_spec_edit: TextEdit::default(),
            install_registry_mode: "default".to_string(),
            install_custom_reg_edit: TextEdit::default(),
            inspecting: false,
            inspect_result: None,
            installing: false,
            install_req_id: String::new(),
            install_result: None,
            notice: None,
        }
    }
}

pub(crate) struct ScheduleUiState {
    pub(crate) items: Option<Vec<ScheduleEntryDto>>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) search_edit: TextEdit,
    pub(crate) status_filter: String,
    pub(crate) selected_id: Option<String>,
    pub(crate) detail_tab: String,
    pub(crate) editing: bool,
    pub(crate) edit_title: TextEdit,
    pub(crate) edit_prompt: TextEdit,
    pub(crate) edit_kind: String,
    pub(crate) edit_arg_edit: TextEdit,
    pub(crate) edit_tz_edit: TextEdit,
    pub(crate) delete_confirm_id: Option<String>,
    pub(crate) history: HashMap<String, ScheduleHistoryPageDto>,
    pub(crate) history_loading: bool,
    pub(crate) history_error: Option<String>,
    pub(crate) expanded_delivery_ids: HashSet<String>,
    pub(crate) notice: Option<Result<String, String>>,
}

impl Default for ScheduleUiState {
    fn default() -> Self {
        Self {
            items: None,
            loading: false,
            error: None,
            search_edit: TextEdit::default(),
            status_filter: "all".to_string(),
            selected_id: None,
            detail_tab: "rule".to_string(),
            editing: false,
            edit_title: TextEdit::default(),
            edit_prompt: TextEdit::default(),
            edit_kind: "every".to_string(),
            edit_arg_edit: TextEdit::default(),
            edit_tz_edit: text_edit_from("Asia/Shanghai"),
            delete_confirm_id: None,
            history: HashMap::new(),
            history_loading: false,
            history_error: None,
            expanded_delivery_ids: HashSet::new(),
            notice: None,
        }
    }
}

impl State {
    pub(crate) fn open_plugins_page(&mut self) {
        self.view_plugins = true;
        self.view_schedules = false;
        self.plugins_ui.notice = None;
        self.plugins_ui.loading = self.plugins_ui.bundles.is_none();
        self.send(Cmd::FetchPluginsAll);
    }

    pub(crate) fn open_schedules_page(&mut self) {
        self.view_schedules = true;
        self.view_plugins = false;
        self.schedule_ui.notice = None;
        self.schedule_ui.loading = self.schedule_ui.items.is_none();
        self.send(Cmd::FetchSchedules);
    }

    pub(crate) fn begin_edit_schedule(&mut self, item: &ScheduleEntryDto) {
        self.schedule_ui.editing = true;
        self.schedule_ui.edit_title = text_edit_from(&item.title);
        self.schedule_ui.edit_prompt = text_edit_from(&item.prompt);
        let k = match item.kind.as_str() {
            "every" | "daily" | "weekly" | "cron" | "at" => item.kind.as_str(),
            _ => "every",
        };
        self.schedule_ui.edit_kind = k.to_string();
        let arg = match k {
            "every" => item.every_seconds.map(|s| s.to_string()).unwrap_or_else(|| "1800".to_string()),
            "daily" => {
                if item.time.is_empty() { "09:00".to_string() } else { item.time.clone() }
            }
            "weekly" => {
                let ds = item
                    .weekdays
                    .iter()
                    .map(|d| d.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{}|{}", if ds.is_empty() { "1,3,5".to_string() } else { ds }, if item.time.is_empty() { "09:00".to_string() } else { item.time.clone() })
            }
            "cron" => item.expression.clone(),
            "at" => item.scheduled_at.clone(),
            _ => String::new(),
        };
        self.schedule_ui.edit_arg_edit = text_edit_from(&arg);
        self.schedule_ui.edit_tz_edit = text_edit_from(if item.time_zone.is_empty() {
            "Asia/Shanghai"
        } else {
            &item.time_zone
        });
    }
}

fn pill_button(key_s: String, label: &str, primary: bool, d: Dsw) -> El {
    row()
        .key(key_s)
        .role("button")
        .label(label.to_string())
        .focusable(true)
        .h(28.0)
        .px(10.0)
        .gap(5.0)
        .radius(7.0)
        .center_y()
        .fill(if primary { d.blue } else { d.layer_1 })
        .border(0.8, if primary { d.blue } else { d.border_l2 })
        .hover_fill(if primary { d.blue } else { d.hover })
        .child(
            text(label.to_string())
                .font(type_xxs12(if primary { 500.0 } else { 400.0 }))
                .color(if primary { d.inverted_fg } else { d.text }),
        )
}

fn active_registry_override(p: &PluginsUiState) -> Option<String> {
    match p.install_registry_mode.as_str() {
        "official" => Some("https://registry.npmjs.org/".to_string()),
        "npmmirror" => Some("https://registry.npmmirror.com/".to_string()),
        "custom" => {
            let s = p.install_custom_reg_edit.text.trim().to_string();
            if s.is_empty() { None } else { Some(s) }
        }
        _ => None,
    }
}

fn render_bundle_card(b: &BundleInfoDto, d: Dsw) -> El {
    let bname_open = b.name.clone();
    let bname_toggle = b.name.clone();
    let en = b.enabled;
    let editable = b.read_only_reason.is_none();
    let ver = b.version.as_deref().map(|v| format!("v{v}")).unwrap_or_default();

    let mut card = col()
        .key(format!("plug-bundle-{}", b.name))
        .w_full()
        .px(12.0).py(12.0)
        .gap(6.0)
        .radius(10.0)
        .fill(d.layer_1)
        .border(0.8, d.border_l2);

    let mut top = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(icon(&icons::PACKAGE, 14.0).color(if en { d.blue } else { d.tertiary }))
        .child(text(b.title.clone()).font(type_s14(600.0)).color(d.text));
    if !ver.is_empty() {
        top = top.child(
            row()
                .h(18.0)
                .px(6.0)
                .radius(9.0)
                .center()
                .fill(d.module_platform)
                .child(text(ver).font(type_t11(400.0)).color(d.secondary)),
        );
    }
    if b.optional {
        top = top.child(
            row()
                .h(18.0)
                .px(6.0)
                .radius(9.0)
                .center()
                .fill(d.blue_bg)
                .child(text("实验性").font(type_t11(500.0)).color(d.blue)),
        );
    }
    if b.error_code.is_some() || b.meta_error.is_some() {
        top = top.child(
            row()
                .h(18.0)
                .px(6.0)
                .radius(9.0)
                .center()
                .fill(d.error_bg)
                .child(text("异常").font(type_t11(500.0)).color(d.error)),
        );
    }
    top = top.child(spacer());

    if !b.rows.is_empty() {
        top = top.child(
            text(format!("{} 个组件", b.rows.len()))
                .font(type_t11(400.0))
                .color(d.tertiary),
        );
    }

    top = top.child(
        row()
            .key(format!("plug-open-{}", b.name))
            .role("button")
            .label(format!("查看 {}", b.title))
            .focusable(true)
            .h(24.0)
            .px(8.0)
            .radius(6.0)
            .center()
            .border(0.8, d.border_l2)
            .hover_fill(d.hover)
            .child(text("查看").font(type_t11(400.0)).color(d.text))
            .on_press(move |s: &mut State| s.plugins_ui.selected_bundle = Some(bname_open.clone())),
    );

    if editable {
        top = top.child(
            row()
                .key(format!("plug-toggle-{}", b.name))
                .role("button")
                .label(if en { format!("停用 {}", b.title) } else { format!("启用 {}", b.title) })
                .focusable(true)
                .h(24.0)
                .px(10.0)
                .radius(6.0)
                .center()
                .fill(if en { d.success_bg } else { d.module_platform })
                .hover_fill(if en { d.success_bg } else { d.hover })
                .child(
                    text(if en { "已启用" } else { "已停用" })
                        .font(type_t11(600.0))
                        .color(if en { d.success } else { d.secondary }),
                )
                .on_press(move |s: &mut State| {
                    s.send(Cmd::SetBundleEnabled {
                        name: bname_toggle.clone(),
                        enabled: !en,
                    });
                }),
        );
    }

    card = card.child(top);
    if !b.description.is_empty() {
        card = card.child(text(b.description.clone()).font(type_xxs12(400.0)).color(d.secondary).wrap());
    }
    if !b.overrides.is_empty() {
        card = card.child(
            text(format!("{} 已保存，但被更高优先级的配置覆盖，当前未生效", b.title))
                .font(type_t11(400.0))
                .color(d.warn_label)
                .wrap(),
        );
    }
    if let Some(diag) = b.error_diagnostic.as_ref().or(b.meta_error.as_ref()) {
        card = card.child(text(diag.clone()).font(type_t11(400.0)).color(d.error).wrap());
    }
    card.into()
}

fn render_bundle_detail(s: &State, b: &BundleInfoDto, d: Dsw) -> El {
    let mut c = col().w_full().gap(10.0);
    let bname = b.name.clone();
    let bname_toggle = b.name.clone();
    let bname_rm_req = b.name.clone();
    let bname_rm_confirm = b.name.clone();
    let en = b.enabled;

    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                row()
                    .key("plug-back-list")
                    .role("button")
                    .label("返回插件列表")
                    .focusable(true)
                    .h(26.0)
                    .px(8.0)
                    .gap(4.0)
                    .radius(6.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.8, d.border_l2)
                    .hover_fill(d.hover)
                    .child(icon(&icons::ARROW_LEFT, 12.0).color(d.secondary))
                    .child(text("插件列表").font(type_t11(500.0)).color(d.text))
                    .on_press(|s: &mut State| {
                        s.plugins_ui.selected_bundle = None;
                        s.plugins_ui.uninstall_confirm = None;
                    }),
            )
            .child(text("/").font(type_t11(400.0)).color(d.caption))
            .child(text(b.title.clone()).font(type_s16(600.0)).color(d.text))
            .child(spacer())
            .child(
                pill_button("plug-detail-cfg".into(), "内置插件配置", false, d).on_press(|s: &mut State| {
                    s.open_settings("内置插件");
                    s.settings_ui.plugins_subtab = "config".to_string();
                }),
            ),
    );

    if !b.description.is_empty() {
        c = c.child(text(b.description.clone()).font(type_xs13(400.0)).color(d.secondary).wrap());
    }

    let mut actions = row().w_full().gap(8.0).center_y();
    actions = actions.child(
        text(format!("包名：{}", b.name))
            .font(mono_style(11.5, 15.0))
            .color(d.tertiary),
    );
    actions = actions.child(spacer());
    if b.read_only_reason.is_none() {
        actions = actions.child(
            pill_button("plug-detail-toggle".into(), if en { "停用包" } else { "启用包" }, !en, d)
                .on_press(move |s: &mut State| {
                    s.send(Cmd::SetBundleEnabled {
                        name: bname_toggle.clone(),
                        enabled: !en,
                    });
                }),
        );
    }
    if b.removable {
        actions = actions.child(
            row()
                .key("plug-detail-remove")
                .role("button")
                .label(format!("卸载 {}", b.title))
                .focusable(true)
                .h(28.0)
                .px(10.0)
                .gap(5.0)
                .radius(7.0)
                .center_y()
                .border(0.8, d.border_l2)
                .hover_fill(d.hover_danger)
                .child(icon(&icons::TRASH, 12.0).color(d.error))
                .child(text("卸载").font(type_t11(500.0)).color(d.error))
                .on_press(move |s: &mut State| {
                    s.plugins_ui.uninstall_confirm = Some(bname_rm_req.clone());
                }),
        );
    }
    c = c.child(actions);

    if s.plugins_ui.uninstall_confirm.as_deref() == Some(bname.as_str()) {
        c = c.child(
            row()
                .w_full()
                .px(10.0).py(10.0)
                .gap(8.0)
                .radius(8.0)
                .center_y()
                .fill(d.warn_bg)
                .border(0.8, d.warn.alpha(0.45))
                .child(text(format!("确定要卸载「{}」？", b.title)).font(type_xs13(500.0)).color(d.text))
                .child(spacer())
                .child(
                    pill_button("plug-rm-cancel".into(), "取消", false, d)
                        .on_press(|s: &mut State| s.plugins_ui.uninstall_confirm = None),
                )
                .child(
                    row()
                        .key("plug-rm-confirm")
                        .role("button")
                        .label("确认卸载")
                        .focusable(true)
                        .h(28.0)
                        .px(10.0)
                        .radius(7.0)
                        .center()
                        .fill(d.error)
                        .child(text("确认卸载").font(type_t11(500.0)).color(Color::WHITE))
                        .on_press(move |s: &mut State| {
                            s.plugins_ui.uninstall_confirm = None;
                            s.send(Cmd::RemovePluginBundle { name: bname_rm_confirm.clone() });
                        }),
                ),
        );
    }

    // Component filter
    let q = s.plugins_ui.component_filter_edit.text.trim().to_lowercase();
    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                text(format!("包含的组件（共 {} 个）", b.rows.len()))
                    .font(type_xs13(600.0))
                    .color(d.text),
            )
            .child(spacer())
            .child(
                row()
                    .w(220.0)
                    .h(26.0)
                    .px(8.0)
                    .gap(6.0)
                    .radius(6.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.8, d.border_l2)
                    .child(icon(&icons::SEARCH, 12.0).color(d.tertiary))
                    .child(
                        text_input(&s.plugins_ui.component_filter_edit, type_t11(400.0))
                            .key("plug-comp-filter")
                            .color(d.text)
                            .placeholder("筛选组件", d.caption)
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.plugins_ui.component_filter_edit),
                    ),
            ),
    );

    if b.rows.is_empty() {
        c = c.child(text("这个插件包不包含任何组件。").font(type_xxs12(400.0)).color(d.tertiary));
    } else {
        let mut matched_count = 0usize;
        for r in &b.rows {
            let hay = format!("{} {} {}", r.title, r.module_name, r.description).to_lowercase();
            if !q.is_empty() && !hay.contains(&q) {
                continue;
            }
            matched_count += 1;
            let live_entry = r
                .entry_id
                .as_ref()
                .and_then(|eid| s.plugins_ui.plugins.iter().find(|p| &p.entry_id == eid));
            let phase = live_entry.and_then(|e| e.fiber_phase.as_deref());
            let phase_txt = match phase {
                Some("active") => "运行中",
                Some("loading") => "加载中",
                Some("pending") => "等待依赖",
                Some("failed") => "异常",
                Some("unloading") => "卸载中",
                _ => "未运行",
            };
            let title = if r.title.is_empty() { r.module_name.clone() } else { r.title.clone() };
            let mut row_el = row()
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(8.0)
                .radius(8.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.8, d.border_l1)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(title.clone()).font(type_xxs12(500.0)).color(d.text))
                        .child(text(r.module_name.clone()).font(mono_style(10.5, 13.0)).color(d.tertiary).truncate()),
                )
                .child(
                    text(phase_txt)
                        .font(type_t11(500.0))
                        .color(if phase == Some("active") { d.success } else { d.secondary }),
                );
            if let Some(le) = live_entry
                && le.read_only_reason.is_none()
                && let Some(eid) = r.entry_id.clone()
            {
                let cur_on = le.enabled;
                row_el = row_el.child(
                    row()
                        .key(format!("plug-comp-tog-{}", r.row_id))
                        .role("button")
                        .label(format!("启用组件 {title}"))
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(5.0)
                        .center()
                        .fill(if cur_on { d.blue_bg } else { d.module_platform })
                        .child(
                            text(if cur_on { "已开启" } else { "已关闭" })
                                .font(type_t11(500.0))
                                .color(if cur_on { d.blue } else { d.secondary }),
                        )
                        .on_press(move |s: &mut State| {
                            s.send(Cmd::SetPluginEnabled {
                                id: eid.clone(),
                                enabled: !cur_on,
                            });
                        }),
                );
            }
            c = c.child(row_el);
        }
        if matched_count == 0 {
            c = c.child(text("没有匹配的组件。").font(type_xxs12(400.0)).color(d.tertiary));
        }
    }
    c.into()
}

pub(crate) fn plugins_page(s: &State, _layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let mut body = col().w_full().px(22.0).py(16.0).gap(12.0);

    body = body.child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(icon(&icons::PLUGIN_PINWHEEL, 18.0).color(d.blue))
            .child(
                col()
                    .gap(2.0)
                    .child(text("插件").font(type_s20(600.0)).color(d.text))
                    .child(text("安装、启用和配置插件；内置列表见「设置 → 内置插件」").font(type_t11(400.0)).color(d.tertiary)),
            )
            .child(spacer())
            .child(
                pill_button("plugins-refresh".into(), "刷新", false, d)
                    .on_press(|s: &mut State| {
                        s.plugins_ui.loading = true;
                        s.send(Cmd::FetchPluginsAll);
                    }),
            )
            .child(
                pill_button("plugins-add-btn".into(), "添加插件", true, d)
                    .on_press(|s: &mut State| {
                        s.plugins_ui.install_open = true;
                        s.plugins_ui.inspect_result = None;
                        s.plugins_ui.install_result = None;
                    }),
            )
            .child(
                pill_button("plugins-open-settings".into(), "设置", false, d)
                    .on_press(|s: &mut State| s.open_settings("内置插件")),
            )
            .child(
                pill_button("plugins-close".into(), "← 返回", false, d)
                    .on_press(|s: &mut State| s.view_plugins = false),
            ),
    );

    if let Some(res) = &s.plugins_ui.notice {
        let (ok, msg) = match res {
            Ok(m) => (true, m.clone()),
            Err(e) => (false, e.clone()),
        };
        body = body.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(8.0)
                .radius(8.0)
                .center_y()
                .fill(if ok { d.success_bg } else { d.error_bg })
                .child(text(msg).font(type_xxs12(500.0)).color(if ok { d.success } else { d.error }).grow(1.0).wrap())
                .child(
                    row()
                        .key("plug-notice-close")
                        .role("button")
                        .label("关闭提示")
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .center()
                        .child(icon(&icons::CLOSE, 10.0).color(d.secondary))
                        .on_press(|s: &mut State| s.plugins_ui.notice = None),
                ),
        );
    }

    if s.plugins_ui.loading && s.plugins_ui.bundles.is_none() {
        body = body.child(
            row().w_full().py(48.0).center().child(text("正在读取插件…").font(type_s14(400.0)).color(d.tertiary)),
        );
    } else if let Some(err) = &s.plugins_ui.error {
        body = body.child(
            col()
                .w_full()
                .px(16.0).py(16.0)
                .gap(8.0)
                .radius(10.0)
                .fill(d.error_bg)
                .child(text("可能由于网络或profile限制，无法读取全部插件").font(type_s14(500.0)).color(d.error))
                .child(text(err.clone()).font(type_t11(400.0)).color(d.secondary).wrap()),
        );
    } else if let Some(bundles) = &s.plugins_ui.bundles {
        if let Some(sel_name) = &s.plugins_ui.selected_bundle
            && let Some(b) = bundles.iter().find(|x| &x.name == sel_name)
        {
            body = body.child(render_bundle_detail(s, b, d));
        } else if bundles.is_empty() {
            body = body.child(
                col()
                    .w_full()
                    .py(40.0)
                    .center()
                    .gap(8.0)
                    .child(text("还没有安装任何插件。").font(type_s14(500.0)).color(d.text))
                    .child(text("点击右上角「添加插件」，通过 npm 包名、GitHub 地址或本地目录安装。").font(type_xxs12(400.0)).color(d.secondary)),
            );
        } else {
            let installed: Vec<_> = bundles.iter().filter(|b| b.installed && b.removable).collect();
            let official: Vec<_> = bundles.iter().filter(|b| !b.installed || !b.removable).collect();

            if !installed.is_empty() {
                body = body.child(text("已安装").font(type_xs13(600.0)).color(d.secondary));
                for b in installed {
                    body = body.child(render_bundle_card(b, d));
                }
            }
            if !official.is_empty() {
                body = body.child(text("官方").font(type_xs13(600.0)).color(d.secondary).pt(4.0));
                for b in official {
                    body = body.child(render_bundle_card(b, d));
                }
            }
        }
    }

    // Compatible web runtime card footer
    body = body.child(
        row()
            .w_full()
            .px(12.0).py(12.0)
            .gap(10.0)
            .radius(10.0)
            .center_y()
            .fill(d.module_platform)
            .child(icon(&icons::GLOBE, 14.0).color(d.secondary))
            .child(
                text(if s.compat_enabled {
                    "React 插件宿主兼容层已启用：含复杂 Web 界面的插件可按需在浏览器打开。"
                } else {
                    "React 插件兼容层已关闭：纯原生界面运行。"
                })
                .font(type_t11(400.0))
                .color(d.secondary)
                .grow(1.0)
                .wrap(),
            ),
    );

    col()
        .key("plugins-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(d.base)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(body)
        .into()
}

pub(crate) fn install_plugin_dialog(s: &State, layers: &mut Vec<El>) {
    let kit = dsw_kit(s.dark);
    if !s.plugins_ui.install_open {
        Dialog::new("install-plugin-dialog", "添加插件").open(false).build(&kit, layers);
        return;
    }
    let d = dsw(s.dark);
    let p = &s.plugins_ui;

    let mut body = col().w_full().gap(10.0);
    body = body.child(
        text("输入插件的 npm 包名、GitHub 仓库地址或本地目录路径。")
            .font(type_xxs12(400.0))
            .color(d.secondary)
            .wrap(),
    );

    body = body.child(
        row()
            .w_full()
            .h(32.0)
            .px(10.0)
            .gap(8.0)
            .radius(8.0)
            .center_y()
            .fill(d.layer_1)
            .border(0.8, d.border_l2)
            .child(
                text_input(&p.install_spec_edit, type_xs13(400.0))
                    .key("install-spec-input")
                    .color(d.text)
                    .placeholder("例如 dsh-plugin-whale-pet", d.caption)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut State| &mut s.plugins_ui.install_spec_edit),
            ),
    );

    // Registry selector
    let mut reg_row = row().w_full().gap(6.0).flex_wrap().center_y();
    reg_row = reg_row.child(text("安装源：").font(type_t11(500.0)).color(d.secondary));
    for (mode, lbl) in [
        ("default", "默认安装源"),
        ("official", "npm 官方源"),
        ("npmmirror", "中国大陆镜像源"),
        ("custom", "自定义地址"),
    ] {
        let on = p.install_registry_mode == mode;
        let m_s = mode.to_string();
        reg_row = reg_row.child(
            pill_button(format!("reg-mode-{mode}"), lbl, on, d)
                .on_press(move |s: &mut State| s.plugins_ui.install_registry_mode = m_s.clone()),
        );
    }
    body = body.child(reg_row);

    if p.install_registry_mode == "custom" {
        body = body.child(
            row()
                .w_full()
                .h(28.0)
                .px(8.0)
                .radius(6.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .child(
                    text_input(&p.install_custom_reg_edit, type_xxs12(400.0))
                        .key("install-custom-reg-input")
                        .color(d.text)
                        .placeholder("https://npm.example.com/", d.caption)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(|s: &mut State| &mut s.plugins_ui.install_custom_reg_edit),
                ),
        );
    }

    // Install guide toggle
    body = body.child(
        row()
            .w_full()
            .child(
                pill_button(
                    "install-guide-tog".into(),
                    if p.install_guide_open { "收起安装引导" } else { "插件安装引导与示例" },
                    false,
                    d,
                )
                .on_press(|s: &mut State| s.plugins_ui.install_guide_open = !s.plugins_ui.install_guide_open),
            ),
    );
    if p.install_guide_open {
        body = body.child(
            col()
                .w_full()
                .px(10.0).py(10.0)
                .gap(6.0)
                .radius(8.0)
                .fill(d.module_platform)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text("示例：dsh-plugin-whale-pet").font(mono_style(11.5, 15.0)).color(d.text))
                        .child(spacer())
                        .child(
                            pill_button("install-fill-ex".into(), "填入示例", false, d)
                                .on_press(|s: &mut State| {
                                    s.plugins_ui.install_spec_edit = text_edit_from("dsh-plugin-whale-pet");
                                }),
                        ),
                )
                .child(
                    text("安全提示：请确认插件来源可信。插件在本机以你的权限运行，来源不明的插件可能损坏 DeepSeek Harness。")
                        .font(type_t11(400.0))
                        .color(d.warn_label)
                        .wrap(),
                ),
        );
    }

    if let Some(res) = &p.inspect_result {
        match res {
            Ok(v) => {
                let st = v.get("status").and_then(Value::as_str).unwrap_or("");
                let msg = if st == "accepted" {
                    let name = v.get("name").and_then(Value::as_str).unwrap_or("插件包");
                    let ver = v.get("version").and_then(Value::as_str).unwrap_or("");
                    let desc = v.get("description").and_then(Value::as_str).unwrap_or("");
                    format!("检查通过：{name} {ver} {desc}")
                } else {
                    let reason = v.get("reason").and_then(Value::as_str).unwrap_or("未通过检查");
                    format!("检查被拒：{reason}")
                };
                body = body.child(
                    text(msg)
                        .font(type_xxs12(400.0))
                        .color(if st == "accepted" { d.success } else { d.error })
                        .wrap(),
                );
            }
            Err(e) => {
                body = body.child(text(e.clone()).font(type_xxs12(400.0)).color(d.error).wrap());
            }
        }
    }

    if let Some(res) = &p.install_result {
        match res {
            Ok(v) => {
                let pending_builds: Vec<String> = v
                    .get("pendingBuilds")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                    .unwrap_or_default();
                if !pending_builds.is_empty() {
                    let pb = pending_builds.clone();
                    body = body.child(
                        col()
                            .w_full()
                            .px(10.0).py(10.0)
                            .gap(6.0)
                            .radius(8.0)
                            .fill(d.warn_bg)
                            .child(
                                text(format!("以下依赖请求执行构建脚本：{}", pending_builds.join(", ")))
                                    .font(type_t11(500.0))
                                    .color(d.warn_label)
                                    .wrap(),
                            )
                            .child(
                                pill_button("install-approve-builds".into(), "允许构建并重试安装", true, d).on_press(
                                    move |s: &mut State| {
                                        let spec = s.plugins_ui.install_spec_edit.text.trim().to_string();
                                        let reg = active_registry_override(&s.plugins_ui);
                                        let req_id = uuid::Uuid::new_v4().to_string();
                                        s.plugins_ui.installing = true;
                                        s.plugins_ui.install_req_id = req_id.clone();
                                        s.send(Cmd::InstallPluginBundle {
                                            spec,
                                            registry: reg,
                                            request_id: req_id,
                                            approved_builds: Some(pb.clone()),
                                        });
                                    },
                                ),
                            ),
                    );
                } else {
                    let msg = resolve_localized_text(v.get("error").and_then(|e| e.get("diagnostic")))
                        .trim()
                        .to_string();
                    let status = v.get("application").and_then(Value::as_str).unwrap_or("applied");
                    let show = if !msg.is_empty() { msg } else { format!("安装结果：{status}") };
                    body = body.child(text(show).font(type_xxs12(400.0)).color(if status == "failed" { d.error } else { d.success }).wrap());
                }
            }
            Err(e) => {
                body = body.child(text(e.clone()).font(type_xxs12(400.0)).color(d.error).wrap());
            }
        }
    }

    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .pt(4.0)
            .child(spacer())
            .child(
                pill_button("install-inspect-btn".into(), if p.inspecting { "检查中…" } else { "检查" }, false, d)
                    .on_press(|s: &mut State| {
                        let spec = s.plugins_ui.install_spec_edit.text.trim().to_string();
                        if !spec.is_empty() {
                            s.plugins_ui.inspecting = true;
                            let reg = active_registry_override(&s.plugins_ui);
                            s.send(Cmd::InspectPluginSpec { spec, registry: reg });
                        }
                    }),
            )
            .child(if p.installing {
                pill_button("install-cancel-btn".into(), "取消安装", false, d).on_press(|s: &mut State| {
                    let req = s.plugins_ui.install_req_id.clone();
                    if !req.is_empty() {
                        s.send(Cmd::CancelPluginInstall { request_id: req });
                    }
                })
            } else {
                pill_button("install-run-btn".into(), "安装", true, d).on_press(|s: &mut State| {
                    let spec = s.plugins_ui.install_spec_edit.text.trim().to_string();
                    if !spec.is_empty() {
                        let reg = active_registry_override(&s.plugins_ui);
                        let req_id = uuid::Uuid::new_v4().to_string();
                        s.plugins_ui.installing = true;
                        s.plugins_ui.install_req_id = req_id.clone();
                        s.send(Cmd::InstallPluginBundle {
                            spec,
                            registry: reg,
                            request_id: req_id,
                            approved_builds: None,
                        });
                    }
                })
            }),
    );

    Dialog::new("install-plugin-dialog", "添加插件")
        .open(true)
        .fit()
        .width(520.0)
        .close_label("关闭添加插件")
        .on_close(|s: &mut State| s.plugins_ui.install_open = false)
        .child(body)
        .build(&kit, layers);
}

// ═════════════════════════════════════════════════════════════════════════════
// 自动化任务页面（Schedule Page）
// ═════════════════════════════════════════════════════════════════════════════

fn fmt_interval_zh(secs: u64) -> String {
    if secs >= 3600 && secs % 3600 == 0 {
        format!("{} 小时", secs / 3600)
    } else if secs >= 60 {
        format!("{} 分钟", secs / 60)
    } else {
        format!("{secs} 秒")
    }
}

fn weekday_zh(day: u8) -> &'static str {
    match day % 7 {
        0 => "日",
        1 => "一",
        2 => "二",
        3 => "三",
        4 => "四",
        5 => "五",
        _ => "六",
    }
}

pub(crate) fn format_schedule_frequency(s: &ScheduleEntryDto) -> String {
    match s.kind.as_str() {
        "after" => match s.after_seconds {
            Some(sec) => format!("仅一次（创建后 {}）", fmt_interval_zh(sec)),
            None => "仅一次".to_string(),
        },
        "at" => "仅一次".to_string(),
        "every" => format!("每 {}", fmt_interval_zh(s.every_seconds.unwrap_or(60))),
        "daily" => format!("每天 {}", s.time),
        "weekly" => {
            let days = s
                .weekdays
                .iter()
                .map(|w| format!("周{}", weekday_zh(*w)))
                .collect::<Vec<_>>()
                .join("、");
            format!("每周 {days} {}", s.time)
        }
        "cron" => format!("Cron {}", s.expression),
        other => other.to_string(),
    }
}

pub(crate) fn filter_schedule_items<'a>(
    items: &'a [ScheduleEntryDto],
    status_filter: &str,
    query: &str,
) -> Vec<&'a ScheduleEntryDto> {
    let q = query.trim().to_lowercase();
    items
        .iter()
        .filter(|it| match status_filter {
            "active" => it.status == "active",
            "inactive" => it.status != "active",
            _ => true,
        })
        .filter(|it| {
            q.is_empty()
                || it.title.to_lowercase().contains(&q)
                || it.prompt.to_lowercase().contains(&q)
        })
        .collect()
}

pub(crate) fn schedule_page(s: &State, _layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let mut root = col().key("schedules-page").w_full().grow(1.0).min_h(0.0).fill(d.base);

    // Top bar
    root = root.child(
        row()
            .w_full()
            .px(22.0)
            .py(14.0)
            .gap(10.0)
            .center_y()
            .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
            .child(icon(&icons::CLOCK, 18.0).color(d.blue))
            .child(text("自动化任务").font(type_s20(600.0)).color(d.text))
            .child(spacer())
            .child(
                pill_button("sch-refresh-btn".into(), "刷新", false, d)
                    .on_press(|s: &mut State| {
                        s.schedule_ui.loading = true;
                        s.send(Cmd::FetchSchedules);
                    }),
            )
            .child(
                pill_button("sch-new-btn".into(), "新建自动化任务", true, d)
                    .on_press(|s: &mut State| {
                        s.view_schedules = false;
                        s.input = text_edit_from("请帮我创建一个定时自动化任务：");
                    }),
            )
            .child(
                pill_button("sch-close-btn".into(), "← 返回", false, d)
                    .on_press(|s: &mut State| s.view_schedules = false),
            ),
    );

    // Search + status filter strip
    let mut filter_bar = row()
        .w_full()
        .px(22.0)
        .py(10.0)
        .gap(8.0)
        .flex_wrap()
        .center_y()
        .child(
            row()
                .w(260.0)
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .radius(7.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .child(icon(&icons::SEARCH, 12.5).color(d.tertiary))
                .child(
                    text_input(&s.schedule_ui.search_edit, type_xxs12(400.0))
                        .key("sch-search-input")
                        .color(d.text)
                        .placeholder("搜索自动化任务", d.caption)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(|s: &mut State| &mut s.schedule_ui.search_edit),
                ),
        );
    for (st_id, st_lbl) in [("all", "全部"), ("active", "已开启"), ("inactive", "已结束")] {
        let on = s.schedule_ui.status_filter == st_id;
        let st_owned = st_id.to_string();
        filter_bar = filter_bar.child(
            pill_button(format!("sch-filter-{st_id}"), st_lbl, on, d)
                .on_press(move |s: &mut State| s.schedule_ui.status_filter = st_owned.clone()),
        );
    }
    root = root.child(filter_bar);

    if let Some(res) = &s.schedule_ui.notice {
        let (ok, msg) = match res {
            Ok(m) => (true, m.clone()),
            Err(e) => (false, e.clone()),
        };
        root = root.child(
            row()
                .w_full()
                .mx(22.0)
                .px(12.0)
                .py(7.0)
                .radius(8.0)
                .fill(if ok { d.success_bg } else { d.error_bg })
                .child(text(msg).font(type_xxs12(500.0)).color(if ok { d.success } else { d.error }).grow(1.0).wrap()),
        );
    }

    if s.schedule_ui.loading && s.schedule_ui.items.is_none() {
        return root
            .child(col().w_full().grow(1.0).center().child(text("正在加载任务…").font(type_s14(400.0)).color(d.tertiary)))
            .into();
    }
    if let Some(err) = &s.schedule_ui.error {
        return root
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .gap(8.0)
                    .child(text("无法加载任务").font(type_s14(500.0)).color(d.error))
                    .child(text(err.clone()).font(type_t11(400.0)).color(d.secondary)),
            )
            .into();
    }

    let Some(items) = &s.schedule_ui.items else {
        return root.into();
    };
    let filtered = filter_schedule_items(items, &s.schedule_ui.status_filter, &s.schedule_ui.search_edit.text);
    if filtered.is_empty() {
        let empty_msg = if items.is_empty() {
            "还没有自动化任务，在会话中创建的任务会显示在这里"
        } else if s.schedule_ui.status_filter == "inactive" {
            "没有已结束的自动化任务"
        } else {
            "没有匹配的自动化任务"
        };
        return root
            .child(col().w_full().grow(1.0).center().child(text(empty_msg).font(type_s14(400.0)).color(d.tertiary)))
            .into();
    }

    // Master list + Detail pane
    let selected_id = s
        .schedule_ui
        .selected_id
        .as_deref()
        .filter(|sid| filtered.iter().any(|x| x.id == *sid))
        .unwrap_or_else(|| filtered[0].id.as_str());

    let mut list_col = col().w_full().gap(6.0);
    for it in &filtered {
        let on = it.id == selected_id;
        let is_active = it.status == "active";
        let id_sel = it.id.clone();
        let sess_sel = it.session_id.clone();
        list_col = list_col.child(
            col()
                .key(format!("sch-card-{}", it.id))
                .role("button")
                .label(it.title.clone())
                .focusable(true)
                .w_full()
                .px(10.0).py(10.0)
                .gap(5.0)
                .radius(10.0)
                .fill(if on { d.blue_bg } else { d.layer_1 })
                .border(0.8, if on { d.blue } else { d.border_l2 })
                .hover_fill(if on { d.blue_bg } else { d.hover })
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(text(it.title.clone()).font(type_xs13(600.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
                        .child(
                            row()
                                .h(18.0)
                                .px(6.0)
                                .radius(9.0)
                                .center()
                                .fill(if is_active { d.success_bg } else { d.module_platform })
                                .child(
                                    text(if is_active { "已开启" } else { "已结束" })
                                        .font(type_t11(500.0))
                                        .color(if is_active { d.success } else { d.secondary }),
                                ),
                        ),
                )
                .child(
                    text(format!("{} · 下次：{}", format_schedule_frequency(it), it.scheduled_at))
                        .font(type_t11(400.0))
                        .color(d.secondary)
                        .truncate(),
                )
                .child(
                    text(it.prompt.clone())
                        .font(type_t11(400.0))
                        .color(d.tertiary)
                        .truncate(),
                )
                .on_press(move |s: &mut State| {
                    s.schedule_ui.selected_id = Some(id_sel.clone());
                    s.schedule_ui.editing = false;
                    s.schedule_ui.delete_confirm_id = None;
                    if s.schedule_ui.detail_tab == "history" && !s.schedule_ui.history.contains_key(&id_sel) {
                        s.schedule_ui.history_loading = true;
                        s.send(Cmd::FetchScheduleHistory {
                            session_id: sess_sel.clone(),
                            id: id_sel.clone(),
                            limit: 20,
                            before: None,
                            append: false,
                        });
                    }
                }),
        );
    }

    let item = filtered.iter().copied().find(|x| x.id == selected_id).unwrap();
    let detail_pane = render_schedule_detail(s, item, d);

    root.child(
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(22.0)
            .pb(16.0)
            .gap(14.0)
            .child(
                col()
                    .w(320.0)
                    .h_full()
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(list_col),
            )
            .child(el().w(1.0).h_full().fill(d.border_l1))
            .child(detail_pane),
    )
    .into()
}

fn render_schedule_detail(s: &State, item: &ScheduleEntryDto, d: Dsw) -> El {
    let tab = s.schedule_ui.detail_tab.as_str();
    let id_hist = item.id.clone();
    let sess_hist = item.session_id.clone();
    let is_active = item.status == "active";

    let mut pane = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .gap(10.0);

    // Header + tabs
    pane = pane.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(text(item.title.clone()).font(type_s16(600.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
            .child(
                pill_button("sch-tab-rule".into(), "规则", tab != "history", d)
                    .on_press(|s: &mut State| s.schedule_ui.detail_tab = "rule".to_string()),
            )
            .child(
                pill_button("sch-tab-hist".into(), "任务运行记录", tab == "history", d)
                    .on_press(move |s: &mut State| {
                        s.schedule_ui.detail_tab = "history".to_string();
                        if !s.schedule_ui.history.contains_key(&id_hist) {
                            s.schedule_ui.history_loading = true;
                            s.send(Cmd::FetchScheduleHistory {
                                session_id: sess_hist.clone(),
                                id: id_hist.clone(),
                                limit: 20,
                                before: None,
                                append: false,
                            });
                        }
                    }),
            ),
    );

    if tab == "history" {
        return pane.child(render_schedule_history_tab(s, item, d)).into();
    }

    // Rule tab
    let mut rule_col = col().w_full().gap(10.0);

    if s.schedule_ui.editing {
        let mut kinds = row().w_full().gap(4.0).flex_wrap();
        for (k, kl) in [("every", "每隔"), ("daily", "每天"), ("weekly", "每周"), ("cron", "Cron"), ("at", "单次")] {
            let on = s.schedule_ui.edit_kind == k;
            let k_s = k.to_string();
            kinds = kinds.child(
                pill_button(format!("sch-ed-kind-{k}"), kl, on, d)
                    .on_press(move |s: &mut State| s.schedule_ui.edit_kind = k_s.clone()),
            );
        }
        let expected_raw = item.raw_record.clone();
        let ed_id = item.id.clone();
        let ed_sess = item.session_id.clone();

        rule_col = rule_col.child(
            col()
                .w_full()
                .px(12.0).py(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(d.layer_1)
                .border(0.8, d.blue)
                .child(text("编辑自动化任务").font(type_xs13(600.0)).color(d.text))
                .child(
                    row().w_full().h(28.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                        text_input(&s.schedule_ui.edit_title, type_xxs12(400.0))
                            .key("sch-edit-title")
                            .color(d.text)
                            .placeholder("自动化任务名称", d.caption)
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.schedule_ui.edit_title),
                    ),
                )
                .child(
                    row().w_full().h(28.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                        text_input(&s.schedule_ui.edit_prompt, type_xxs12(400.0))
                            .key("sch-edit-prompt")
                            .color(d.text)
                            .placeholder("自动化任务内容", d.caption)
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.schedule_ui.edit_prompt),
                    ),
                )
                .child(kinds)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            row().grow(1.0).h(28.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                                text_input(&s.schedule_ui.edit_arg_edit, type_xxs12(400.0))
                                    .key("sch-edit-arg")
                                    .color(d.text)
                                    .placeholder("时间参数（秒数 / HH:MM / weekdays|HH:MM / cron）", d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(|s: &mut State| &mut s.schedule_ui.edit_arg_edit),
                            ),
                        )
                        .child(
                            row().w(140.0).h(28.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                                text_input(&s.schedule_ui.edit_tz_edit, type_xxs12(400.0))
                                    .key("sch-edit-tz")
                                    .color(d.text)
                                    .placeholder("时区", d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(|s: &mut State| &mut s.schedule_ui.edit_tz_edit),
                            ),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(spacer())
                        .child(
                            pill_button("sch-ed-cancel".into(), "取消", false, d)
                                .on_press(|s: &mut State| s.schedule_ui.editing = false),
                        )
                        .child(
                            pill_button("sch-ed-save".into(), "保存", true, d).on_press(move |s: &mut State| {
                                let t = s.schedule_ui.edit_title.text.trim().to_string();
                                let p = s.schedule_ui.edit_prompt.text.trim().to_string();
                                let arg = s.schedule_ui.edit_arg_edit.text.trim().to_string();
                                let tz = s.schedule_ui.edit_tz_edit.text.trim().to_string();
                                let tz = if tz.is_empty() { "Asia/Shanghai".to_string() } else { tz };
                                let change = match s.schedule_ui.edit_kind.as_str() {
                                    "every" => arg.parse::<u64>().ok().map(|sec| json!({"kind": "every", "every_seconds": sec.max(60)})),
                                    "daily" => Some(json!({"kind": "daily", "daily": {"time": arg, "time_zone": tz}})),
                                    "weekly" => {
                                        let (ds, tm) = arg.split_once('|').unwrap_or(("1,3,5", "09:00"));
                                        let wds: Vec<u8> = ds.split(',').filter_map(|x| x.trim().parse::<u8>().ok()).collect();
                                        Some(json!({"kind": "weekly", "weekly": {"time": tm.trim(), "time_zone": tz, "weekdays": wds}}))
                                    }
                                    "cron" => Some(json!({"kind": "cron", "cron": {"expression": arg, "time_zone": tz}})),
                                    "at" => Some(json!({"kind": "at", "at": arg})),
                                    _ => None,
                                };
                                s.schedule_ui.editing = false;
                                s.send(Cmd::UpdateSchedule {
                                    session_id: ed_sess.clone(),
                                    id: ed_id.clone(),
                                    expected: expected_raw.clone(),
                                    title: if t.is_empty() { None } else { Some(t) },
                                    prompt: if p.is_empty() { None } else { Some(p) },
                                    change,
                                });
                            }),
                        ),
                ),
        );
    }

    // Read-only rule fields grid
    let kv = |k: &str, v: String| {
        row()
            .w_full()
            .py(6.0)
            .gap(12.0)
            .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l1)
            .child(text(k.to_string()).font(type_t11(500.0)).color(d.tertiary).w(120.0))
            .child(text(v).font(type_xxs12(400.0)).color(d.text).grow(1.0).min_w(0.0).wrap().selectable(true))
    };

    rule_col = rule_col.child(
        col()
            .w_full()
            .px(12.0).py(12.0)
            .gap(4.0)
            .radius(10.0)
            .fill(d.layer_1)
            .border(0.8, d.border_l2)
            .child(kv("状态", if is_active { "已开启".into() } else { "已结束".into() }))
            .child(kv("提醒频率", format_schedule_frequency(item)))
            .child(kv("下次计划时间", item.scheduled_at.clone()))
            .child(kv("时区", if item.time_zone.is_empty() { "默认".into() } else { item.time_zone.clone() }))
            .child(kv("任务 ID", item.id.clone()))
            .child(kv("自动化任务内容", item.prompt.clone())),
    );

    // Actions row: Jump to session, Edit, Delete
    let jump_sid = item.session_id.clone();
    let item_for_edit = item.clone();
    let del_id = item.id.clone();
    let del_id2 = item.id.clone();
    let del_sess = item.session_id.clone();

    let mut act = row().w_full().gap(8.0).flex_wrap().center_y();
    if !jump_sid.is_empty() {
        act = act.child(
            pill_button("sch-jump-session".into(), "打开原会话", false, d).on_press(move |s: &mut State| {
                s.view_schedules = false;
                s.select_session(jump_sid.clone());
            }),
        );
    }
    act = act.child(spacer());
    if is_active {
        act = act.child(
            pill_button("sch-edit-btn".into(), "编辑规则", false, d)
                .on_press(move |s: &mut State| s.begin_edit_schedule(&item_for_edit)),
        );
    }
    act = act.child(
        row()
            .key("sch-del-btn")
            .role("button")
            .label("删除自动化任务")
            .focusable(true)
            .h(28.0)
            .px(10.0)
            .gap(5.0)
            .radius(7.0)
            .center_y()
            .border(0.8, d.border_l2)
            .hover_fill(d.hover_danger)
            .child(icon(&icons::TRASH, 12.0).color(d.error))
            .child(text("删除").font(type_xxs12(500.0)).color(d.error))
            .on_press(move |s: &mut State| s.schedule_ui.delete_confirm_id = Some(del_id.clone())),
    );
    rule_col = rule_col.child(act);

    if s.schedule_ui.delete_confirm_id.as_deref() == Some(item.id.as_str()) {
        rule_col = rule_col.child(
            row()
                .w_full()
                .px(10.0).py(10.0)
                .gap(8.0)
                .radius(8.0)
                .center_y()
                .fill(d.warn_bg)
                .border(0.8, d.warn.alpha(0.45))
                .child(text("确定删除该自动化任务？关联会话消息保留，定时规则将被移除。").font(type_t11(500.0)).color(d.text).grow(1.0).wrap())
                .child(
                    pill_button("sch-del-cancel".into(), "取消", false, d)
                        .on_press(|s: &mut State| s.schedule_ui.delete_confirm_id = None),
                )
                .child(
                    row()
                        .key("sch-del-confirm")
                        .role("button")
                        .label("确认删除")
                        .focusable(true)
                        .h(28.0)
                        .px(10.0)
                        .radius(7.0)
                        .center()
                        .fill(d.error)
                        .child(text("确认删除").font(type_t11(500.0)).color(Color::WHITE))
                        .on_press(move |s: &mut State| {
                            s.schedule_ui.delete_confirm_id = None;
                            s.send(Cmd::DeleteSchedule {
                                session_id: del_sess.clone(),
                                id: del_id2.clone(),
                            });
                        }),
                ),
        );
    }

    pane.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(rule_col),
    )
    .into()
}

fn render_schedule_history_tab(s: &State, item: &ScheduleEntryDto, d: Dsw) -> El {
    let mut c = col().w_full().grow(1.0).min_h(0.0).gap(8.0);
    let id_ref = item.id.clone();
    let sess_ref = item.session_id.clone();

    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(text("已保存的任务运行记录").font(type_xs13(600.0)).color(d.secondary))
            .child(spacer())
            .child(
                pill_button("sch-hist-refresh".into(), "刷新记录", false, d).on_press(move |s: &mut State| {
                    s.schedule_ui.history_loading = true;
                    s.send(Cmd::FetchScheduleHistory {
                        session_id: sess_ref.clone(),
                        id: id_ref.clone(),
                        limit: 20,
                        before: None,
                        append: false,
                    });
                }),
            ),
    );

    if s.schedule_ui.history_loading && !s.schedule_ui.history.contains_key(&item.id) {
        return c.child(text("正在加载任务运行记录…").font(type_xxs12(400.0)).color(d.tertiary)).into();
    }
    if let Some(err) = &s.schedule_ui.history_error {
        return c.child(text(format!("无法加载任务运行记录：{err}")).font(type_xxs12(400.0)).color(d.error)).into();
    }
    let Some(page) = s.schedule_ui.history.get(&item.id) else {
        return c.child(text("暂无任务运行记录").font(type_xxs12(400.0)).color(d.tertiary)).into();
    };

    let mut list = col().w_full().gap(6.0);
    if page.retention_days > 0 || page.retention_records > 0 {
        list = list.child(
            text(format!(
                "保留规则：每个任务最多保留近 {} 天内的 {} 条运行记录。",
                page.retention_days, page.retention_records
            ))
            .font(type_t11(400.0))
            .color(d.tertiary),
        );
    }
    if page.earlier_pruned || page.earlier_unavailable {
        list = list.child(
            text("更早的运行记录已清理").font(type_t11(400.0)).color(d.caption),
        );
    }
    if page.records.is_empty() {
        list = list.child(text("暂无任务运行记录").font(type_xxs12(400.0)).color(d.tertiary).py(16.0));
    }
    for rec in &page.records {
        let exp = s.schedule_ui.expanded_delivery_ids.contains(&rec.message_id);
        let mid = rec.message_id.clone();
        let mut r_card = col()
            .w_full()
            .px(10.0).py(10.0)
            .gap(4.0)
            .radius(8.0)
            .fill(d.layer_1)
            .border(0.8, d.border_l1)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(icon(&icons::HISTORY, 12.5).color(d.blue))
                    .child(text(format!("交付于 {}", rec.delivered_at)).font(type_xxs12(500.0)).color(d.text))
                    .child(text(format!("计划：{}", rec.scheduled_at)).font(type_t11(400.0)).color(d.tertiary))
                    .child(spacer())
                    .child(
                        row()
                            .key(format!("sch-deliv-exp-{}", rec.message_id))
                            .role("button")
                            .label(if exp { "收起" } else { "展开" })
                            .focusable(true)
                            .h(22.0)
                            .px(7.0)
                            .radius(5.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(text(if exp { "收起" } else { "展开" }).font(type_t11(400.0)).color(d.blue))
                            .on_press(move |s: &mut State| {
                                if !s.schedule_ui.expanded_delivery_ids.remove(&mid) {
                                    s.schedule_ui.expanded_delivery_ids.insert(mid.clone());
                                }
                            }),
                    ),
            );
        if exp
            && let Some(pr) = &rec.prompt
        {
            r_card = r_card.child(
                text(pr.clone())
                    .font(type_t11(400.0))
                    .color(d.secondary)
                    .wrap()
                    .selectable(true),
            );
        }
        list = list.child(r_card);
    }

    if let Some(before) = &page.next_before {
        let b_owned = before.clone();
        let id_more = item.id.clone();
        let sess_more = item.session_id.clone();
        list = list.child(
            row().w_full().pt(4.0).child(
                pill_button("sch-hist-more".into(), "加载更多", false, d).on_press(move |s: &mut State| {
                    s.schedule_ui.history_loading = true;
                    s.send(Cmd::FetchScheduleHistory {
                        session_id: sess_more.clone(),
                        id: id_more.clone(),
                        limit: 20,
                        before: Some(b_owned.clone()),
                        append: true,
                    });
                }),
            ),
        );
    }

    c.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(list),
    )
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_sched(kind: &str, status: &str, title: &str) -> ScheduleEntryDto {
        ScheduleEntryDto {
            id: format!("id-{title}"),
            session_id: "sess-1".into(),
            kind: kind.into(),
            title: title.into(),
            prompt: "运行巡检".into(),
            scheduled_at: "2026-12-02T09:00:00+08:00".into(),
            status: status.into(),
            after_seconds: Some(300),
            every_seconds: Some(3600),
            time: "09:30".into(),
            time_zone: "Asia/Shanghai".into(),
            weekdays: vec![1, 5],
            expression: "0 9 * * 1-5".into(),
            last_delivery: None,
            raw_record: Value::Null,
        }
    }

    #[test]
    fn format_schedule_frequency_matches_official_zh() {
        assert_eq!(format_schedule_frequency(&dummy_sched("every", "active", "a")), "每 1 小时");
        assert_eq!(format_schedule_frequency(&dummy_sched("daily", "active", "b")), "每天 09:30");
        assert_eq!(format_schedule_frequency(&dummy_sched("weekly", "active", "c")), "每周 周一、周五 09:30");
        assert_eq!(format_schedule_frequency(&dummy_sched("cron", "active", "d")), "Cron 0 9 * * 1-5");
        assert_eq!(format_schedule_frequency(&dummy_sched("at", "inactive", "e")), "仅一次");
    }

    #[test]
    fn filter_schedule_items_by_status_and_query() {
        let items = vec![
            dummy_sched("daily", "active", "每日早报"),
            dummy_sched("every", "inactive", "历史轮询"),
        ];
        assert_eq!(filter_schedule_items(&items, "all", "").len(), 2);
        assert_eq!(filter_schedule_items(&items, "active", "").len(), 1);
        assert_eq!(filter_schedule_items(&items, "inactive", "").len(), 1);
        assert_eq!(filter_schedule_items(&items, "all", "早报").len(), 1);
    }
}
