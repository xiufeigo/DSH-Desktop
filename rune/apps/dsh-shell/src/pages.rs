//! 全页视图：插件管理（@deepseek-ai/dsh-client-ui-plugin-manager 1:1）与
//! 自动化任务（@deepseek-ai/dsh-client-ui-schedule 1:1）。

use crate::net::{
    BundleInfoDto, Cmd, PluginEntryDto, PluginInventorySnapshotDto, PluginRegistriesDto,
    ScheduleEntryDto, ScheduleHistoryPageDto, is_valid_credential_ref, resolve_localized_text,
};
use crate::right_sidebar::text_edit_from;
use crate::settings_view::{btn_md, chip_btn, flat_divider_row, toggle_switch};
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
    pub(crate) selected_official: Option<String>,
    pub(crate) official_f1_edit: TextEdit,
    pub(crate) official_f2_edit: TextEdit,
    pub(crate) official_secret_edit: TextEdit,
    pub(crate) subagent_model_sel_enabled: bool,
    pub(crate) subagent_allowed_models: Vec<(String, String)>,
    pub(crate) info_open: bool,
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
            selected_official: None,
            official_f1_edit: TextEdit::default(),
            official_f2_edit: TextEdit::default(),
            official_secret_edit: TextEdit::default(),
            subagent_model_sel_enabled: false,
            subagent_allowed_models: Vec::new(),
            info_open: false,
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
        self.plugins_ui.selected_official = None;
        self.plugins_ui.selected_bundle = None;
        self.plugins_ui.loading = self.plugins_ui.bundles.is_none();
        self.send(Cmd::FetchPluginsAll);
        if self.settings_ui.snapshot.is_none() {
            self.send(Cmd::FetchSettings);
        }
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
            "every" => item
                .every_seconds
                .map(|s| s.to_string())
                .unwrap_or_else(|| "1800".to_string()),
            "daily" => {
                if item.time.is_empty() {
                    "09:00".to_string()
                } else {
                    item.time.clone()
                }
            }
            "weekly" => {
                let ds = item
                    .weekdays
                    .iter()
                    .map(|d| d.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "{}|{}",
                    if ds.is_empty() {
                        "1,3,5".to_string()
                    } else {
                        ds
                    },
                    if item.time.is_empty() {
                        "09:00".to_string()
                    } else {
                        item.time.clone()
                    }
                )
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

// ═════════════════════════════════════════════════════════════════════════════
// 插件管理页面（@deepseek-ai/dsh-client-ui-plugin-manager 1:1）
// ═════════════════════════════════════════════════════════════════════════════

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

fn resolve_shell_ns(s: &State) -> &'static str {
    if let Some(snap) = &s.settings_ui.snapshot {
        if snap.namespaces.contains_key("bash-sandbox") {
            return "bash-sandbox";
        }
        if snap.namespaces.contains_key("pwsh-sandbox") {
            return "pwsh-sandbox";
        }
    }
    #[cfg(windows)]
    {
        "pwsh-sandbox"
    }
    #[cfg(not(windows))]
    {
        "bash-sandbox"
    }
}

fn val_as_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn web_search_api_key_ref(s: &State) -> String {
    s.settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get("web-search-deepseek"))
        .and_then(|ns| ns.value.get("apiKeyEnv"))
        .and_then(Value::as_str)
        .filter(|r| is_valid_credential_ref(r))
        .unwrap_or("DEEPSEEK_API_KEY")
        .to_string()
}

fn open_official_plugin(s: &mut State, id: &str) {
    s.plugins_ui.selected_official = Some(id.to_string());
    s.plugins_ui.selected_bundle = None;
    s.plugins_ui.notice = None;
    s.plugins_ui.official_secret_edit = TextEdit::default();

    let snap = s.settings_ui.snapshot.as_ref();
    let shell_ns = resolve_shell_ns(s);
    match id {
        "shell" => {
            let v = snap.and_then(|sn| sn.namespaces.get(shell_ns)).map(|n| &n.value);
            s.plugins_ui.official_f1_edit =
                text_edit_from(&val_as_string(v.and_then(|o| o.get("timeoutMs"))));
            s.plugins_ui.official_f2_edit =
                text_edit_from(&val_as_string(v.and_then(|o| o.get("maxOutputBytes"))));
        }
        "agent-loop" => {
            let v = snap
                .and_then(|sn| sn.namespaces.get("agent-loop"))
                .map(|n| &n.value);
            s.plugins_ui.official_f1_edit =
                text_edit_from(&val_as_string(v.and_then(|o| o.get("maxParallelToolCalls"))));
            s.plugins_ui.official_f2_edit = TextEdit::default();
        }
        "subagent" => {
            let v = snap
                .and_then(|sn| sn.namespaces.get("subagent"))
                .map(|n| &n.value);
            s.plugins_ui.official_f1_edit =
                text_edit_from(&val_as_string(v.and_then(|o| o.get("maxDepth"))));
            s.plugins_ui.official_f2_edit =
                text_edit_from(&val_as_string(v.and_then(|o| o.get("maxActiveSubagents"))));
            let ms_v = snap
                .and_then(|sn| {
                    sn.namespaces
                        .get("subagent-model-selection-settings")
                        .or_else(|| sn.namespaces.get("subagent-model-selection"))
                })
                .map(|n| &n.value);
            s.plugins_ui.subagent_model_sel_enabled = ms_v
                .and_then(|o| o.get("enabled").and_then(Value::as_bool))
                .unwrap_or(false);
            s.plugins_ui.subagent_allowed_models = ms_v
                .and_then(|o| o.get("allowedModels").and_then(Value::as_array))
                .map(|arr| {
                    arr.iter()
                        .filter_map(|it| {
                            let prov = it.get("provider").and_then(Value::as_str)?;
                            let mdl = it.get("model").and_then(Value::as_str)?;
                            Some((prov.to_string(), mdl.to_string()))
                        })
                        .collect()
                })
                .unwrap_or_default();
        }
        "web-search" => {
            let v = snap
                .and_then(|sn| sn.namespaces.get("web-search-deepseek"))
                .map(|n| &n.value);
            s.plugins_ui.official_f1_edit =
                text_edit_from(&val_as_string(v.and_then(|o| o.get("baseURL"))));
            s.plugins_ui.official_f2_edit =
                text_edit_from(&val_as_string(v.and_then(|o| o.get("maxUses"))));
            let cred_ref = web_search_api_key_ref(s);
            if is_valid_credential_ref(&cred_ref) {
                s.send(Cmd::DescribeCredentials {
                    refs: vec![cred_ref],
                });
            }
        }
        _ => {}
    }
}

fn form_input_box(
    key_s: &str,
    aria: &str,
    edit: &TextEdit,
    placeholder: &str,
    d: Dsw,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
) -> El {
    row()
        .w(240.0)
        .h(34.0)
        .px(10.0)
        .radius(10.0)
        .center_y()
        .fill(d.layer_1)
        .border(0.5, d.border_l3)
        .child(
            text_input(edit, type_xs13(400.0))
                .key(key_s.to_string())
                .label(aria.to_string())
                .color(d.text)
                .placeholder(placeholder, d.caption)
                .grow(1.0)
                .min_w(0.0)
                .on_edit(on_edit),
        )
        .into()
}

fn render_official_detail(s: &State, id: &str, d: Dsw) -> El {
    let mut c = col().w_full().gap(16.0);

    // 面包屑返回
    c = c.child(
        row()
            .w_full()
            .child(
                row()
                    .key("plug-back-list")
                    .role("button")
                    .label("返回插件列表")
                    .focusable(true)
                    .h(30.0)
                    .px(10.0)
                    .gap(5.0)
                    .radius(8.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(icon(&icons::ARROW_LEFT, 13.0).color(d.secondary))
                    .child(text("插件列表").font(type_xs13(500.0)).color(d.secondary))
                    .on_press(|s: &mut State| {
                        s.plugins_ui.selected_official = None;
                        s.plugins_ui.notice = None;
                    }),
            ),
    );

    let shell_ns = resolve_shell_ns(s);
    let (icon_ref, title, desc, ns_for_rev): (&'static rune::Icon, &str, &str, &str) = match id {
        "shell" => (
            &icons::SLIDERS_TWO,
            "终端",
            "控制命令超时和最大输出字节上限。",
            shell_ns,
        ),
        "agent-loop" => (
            &icons::PLUGIN_PINWHEEL,
            "Agent 循环",
            "控制 Agent 派发工具调用的方式。",
            "agent-loop",
        ),
        "subagent" => (
            &icons::AGENT_PRESET,
            "子智能体",
            "设置子智能体的递归层级、数量上限与模型。",
            "subagent",
        ),
        _ => (
            &icons::GLOBE,
            "网页搜索",
            "设置 DeepSeek 的搜索提供方。",
            "web-search-deepseek",
        ),
    };

    c = c.child(
        row()
            .w_full()
            .gap(14.0)
            .center_y()
            .child(
                row()
                    .w(48.0)
                    .h(48.0)
                    .radius(14.0)
                    .center()
                    .fill(d.module_platform)
                    .child(icon(icon_ref, 22.0).color(d.text)),
            )
            .child(
                col()
                    .gap(3.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(title).font(type_s20(600.0)).color(d.text))
                    .child(text(desc).font(type_xs13(400.0)).color(d.secondary).wrap()),
            ),
    );

    let writable = s
        .settings_ui
        .snapshot
        .as_ref()
        .map(|sn| sn.writable)
        .unwrap_or(true);
    let rev = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get(ns_for_rev))
        .map(|n| n.revision);

    let mut fields = col().w_full().pt(4.0);
    match id {
        "shell" => {
            fields = fields
                .child(flat_divider_row(
                    "命令超时（毫秒）",
                    Some("单条命令允许运行多久，超时即终止。留空使用默认值。"),
                    form_input_box(
                        "plug-off-f1",
                        "命令超时（毫秒）",
                        &s.plugins_ui.official_f1_edit,
                        "默认",
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f1_edit,
                    ),
                    true,
                    d,
                ))
                .child(flat_divider_row(
                    "最大输出字节数",
                    Some("单条命令捕获输出的最大字节数。留空使用默认值。"),
                    form_input_box(
                        "plug-off-f2",
                        "最大输出字节数",
                        &s.plugins_ui.official_f2_edit,
                        "默认",
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f2_edit,
                    ),
                    false,
                    d,
                ));
        }
        "agent-loop" => {
            fields = fields.child(flat_divider_row(
                "并行工具调用数",
                Some("同一步内最多同时运行多少个可并行的调用。留空使用默认值。"),
                form_input_box(
                    "plug-off-f1",
                    "并行工具调用数",
                    &s.plugins_ui.official_f1_edit,
                    "默认",
                    d,
                    |s: &mut State| &mut s.plugins_ui.official_f1_edit,
                ),
                false,
                d,
            ));
        }
        "subagent" => {
            let mut sub_model_sw = toggle_switch(
                "plug-off-sub-model-toggle",
                "允许 Agent 为子智能体选择模型",
                s.plugins_ui.subagent_model_sel_enabled,
                d,
            );
            if writable {
                sub_model_sw = sub_model_sw.on_press(|s: &mut State| {
                    s.plugins_ui.subagent_model_sel_enabled =
                        !s.plugins_ui.subagent_model_sel_enabled;
                });
            }
            let mut sub_model_box = col()
                .w_full()
                .pt(14.0)
                .gap(10.0)
                .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
                .child(
                    text("模型选择")
                        .font(type_s14(500.0))
                        .color(d.text),
                )
                .child(flat_divider_row(
                    "允许 Agent 为子智能体选择模型",
                    Some("开启后，Agent 可以从下方授权模型中，为每个子智能体选择提供方、模型和推理强度。仅影响新会话。"),
                    sub_model_sw,
                    false,
                    d,
                ));

            if s.plugins_ui.subagent_model_sel_enabled {
                let mut groups_col = col().w_full().gap(8.0);
                let mut seen_saved: HashSet<(String, String)> = HashSet::new();
                if let Some(cat) = &s.catalog {
                    for grp in &cat.groups {
                        let g_name = if grp.name.is_empty() {
                            grp.id.clone()
                        } else {
                            grp.name.clone()
                        };
                        let mut g_card = col()
                            .w_full()
                            .px(12.0)
                            .py(10.0)
                            .gap(6.0)
                            .radius(12.0)
                            .fill(d.layer_2)
                            .border(0.5, d.border_l4)
                            .child(text(g_name).font(type_xxs12(600.0)).color(d.secondary));
                        for mdl in &grp.models {
                            let prov_id = grp.id.clone();
                            let mdl_id = mdl.id.clone();
                            seen_saved.insert((prov_id.clone(), mdl_id.clone()));
                            let checked = s
                                .plugins_ui
                                .subagent_allowed_models
                                .iter()
                                .any(|(p, m)| p == &prov_id && m == &mdl_id);
                            let label = if mdl.name.is_empty() {
                                mdl.id.clone()
                            } else {
                                mdl.name.clone()
                            };
                            let pv = prov_id.clone();
                            let mv = mdl_id.clone();
                            g_card = g_card.child(
                                row()
                                    .key(format!("sub-mdl-{prov_id}-{mdl_id}"))
                                    .role("button")
                                    .label(format!("{prov_id}/{mdl_id}"))
                                    .focusable(true)
                                    .w_full()
                                    .h(28.0)
                                    .px(6.0)
                                    .gap(8.0)
                                    .radius(6.0)
                                    .center_y()
                                    .hover_fill(d.hover)
                                    .child(
                                        row()
                                            .w(16.0)
                                            .h(16.0)
                                            .radius(4.0)
                                            .center()
                                            .fill(if checked { d.brand_primary } else { Color::TRANSPARENT })
                                            .border(0.8, if checked { d.brand_primary } else { d.border_l3 })
                                            .child(if checked {
                                                icon(&icons::CHECK, 11.0).color(d.inverted_fg).into()
                                            } else {
                                                el().w(0.0).h(0.0).into()
                                            }),
                                    )
                                    .child(text(label).font(type_xs13(400.0)).color(d.text))
                                    .child(text(mdl.id.clone()).font(type_t11(400.0)).color(d.tertiary).truncate())
                                    .on_press(move |s: &mut State| {
                                        if let Some(pos) = s
                                            .plugins_ui
                                            .subagent_allowed_models
                                            .iter()
                                            .position(|(p, m)| p == &pv && m == &mv)
                                        {
                                            s.plugins_ui.subagent_allowed_models.remove(pos);
                                        } else {
                                            s.plugins_ui
                                                .subagent_allowed_models
                                                .push((pv.clone(), mv.clone()));
                                        }
                                    }),
                            );
                        }
                        groups_col = groups_col.child(g_card);
                    }
                }
                let missing: Vec<(String, String)> = s
                    .plugins_ui
                    .subagent_allowed_models
                    .iter()
                    .filter(|pair| !seen_saved.contains(*pair))
                    .cloned()
                    .collect();
                if !missing.is_empty() {
                    let mut m_card = col()
                        .w_full()
                        .px(12.0)
                        .py(10.0)
                        .gap(6.0)
                        .radius(12.0)
                        .fill(d.layer_2)
                        .border(0.5, d.border_l4)
                        .child(text("已保存但当前不可用").font(type_xxs12(600.0)).color(d.warn_label));
                    for (prov_id, mdl_id) in missing {
                        let pv = prov_id.clone();
                        let mv = mdl_id.clone();
                        m_card = m_card.child(
                            row()
                                .key(format!("sub-mdl-missing-{prov_id}-{mdl_id}"))
                                .role("button")
                                .label(format!("移除 {prov_id}/{mdl_id}"))
                                .focusable(true)
                                .w_full()
                                .h(28.0)
                                .px(6.0)
                                .gap(8.0)
                                .radius(6.0)
                                .center_y()
                                .hover_fill(d.hover)
                                .child(icon(&icons::CLOSE, 11.0).color(d.error))
                                .child(text(format!("{prov_id} / {mdl_id}")).font(type_xxs12(400.0)).color(d.secondary))
                                .on_press(move |s: &mut State| {
                                    s.plugins_ui
                                        .subagent_allowed_models
                                        .retain(|(p, m)| !(p == &pv && m == &mv));
                                }),
                        );
                    }
                    groups_col = groups_col.child(m_card);
                }
                sub_model_box = sub_model_box.child(groups_col);
            } else {
                sub_model_box = sub_model_box.child(
                    text("关闭后，子智能体使用配置的默认模型或继承父 Agent 的模型；已选模型会保留。")
                        .font(type_xxs12(400.0))
                        .color(d.tertiary)
                        .wrap(),
                );
            }

            fields = fields
                .child(flat_divider_row(
                    "最大递归深度",
                    Some("限制 Agent 创建子智能体的递归层级（0 = 禁用，1 = 仅主 Agent）。"),
                    form_input_box(
                        "plug-off-f1",
                        "最大递归深度",
                        &s.plugins_ui.official_f1_edit,
                        "默认",
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f1_edit,
                    ),
                    true,
                    d,
                ))
                .child(flat_divider_row(
                    "子智能体并行数量上限",
                    Some("同一主 Agent 下同时存活的子智能体总数上限（不小于 1）。"),
                    form_input_box(
                        "plug-off-f2",
                        "子智能体并行数量上限",
                        &s.plugins_ui.official_f2_edit,
                        "默认",
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f2_edit,
                    ),
                    false,
                    d,
                ))
                .child(sub_model_box);
        }
        _ => {
            let cred_ref = web_search_api_key_ref(s);
            let cred_stat = s.settings_ui.credentials.get(&cred_ref);
            let configured = cred_stat.is_some_and(|c| c.configured);
            let cred_hint = if configured {
                "已配置密钥。不写入设置文件，留空表示保持当前密钥。"
            } else {
                "未配置密钥；仅使用 DeepSeek 账号模型的对话可以通过默认接口地址搜索。"
            };
            let cred_unset = cred_ref.clone();
            let mut key_ctrl = row().gap(8.0).center_y().child(form_input_box(
                "plug-off-secret",
                "网页搜索 API Key",
                &s.plugins_ui.official_secret_edit,
                if configured { "••••••••（留空保持）" } else { "输入 API Key" },
                d,
                |s: &mut State| &mut s.plugins_ui.official_secret_edit,
            ));
            if configured {
                key_ctrl = key_ctrl.child(
                    chip_btn("plug-off-unset-key".into(), "移除密钥".into(), false, d).on_press(
                        move |s: &mut State| {
                            if is_valid_credential_ref(&cred_unset) {
                                s.send(Cmd::UnsetCredential {
                                    cred_ref: cred_unset.clone(),
                                });
                            }
                        },
                    ),
                );
            }
            fields = fields
                .child(flat_divider_row(
                    "API Key",
                    Some(cred_hint),
                    key_ctrl.into(),
                    true,
                    d,
                ))
                .child(flat_divider_row(
                    "接口地址",
                    Some("留空则使用提供方默认地址。"),
                    form_input_box(
                        "plug-off-f1",
                        "接口地址",
                        &s.plugins_ui.official_f1_edit,
                        "默认接口地址",
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f1_edit,
                    ),
                    true,
                    d,
                ))
                .child(flat_divider_row(
                    "单次请求最多搜索次数",
                    Some("一次请求在必须作答前最多可以搜索多少次。留空使用默认值。"),
                    form_input_box(
                        "plug-off-f2",
                        "单次请求最多搜索次数",
                        &s.plugins_ui.official_f2_edit,
                        "默认",
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f2_edit,
                    ),
                    false,
                    d,
                ));
        }
    }
    c = c.child(fields);

    if !writable {
        c = c.child(
            text("本部署的设置为只读。")
                .font(type_xxs12(400.0))
                .color(d.warn_label),
        );
    }

    let id_save = id.to_string();
    let ns_save = ns_for_rev.to_string();
    c = c.child(
        row()
            .w_full()
            .pt(4.0)
            .gap(10.0)
            .center_y()
            .child(spacer())
            .child(
                btn_md("plug-off-reset".into(), "清空并恢复默认", false, d).on_press(
                    |s: &mut State| {
                        s.plugins_ui.official_f1_edit = TextEdit::default();
                        s.plugins_ui.official_f2_edit = TextEdit::default();
                        s.plugins_ui.official_secret_edit = TextEdit::default();
                    },
                ),
            )
            .child(btn_md("plug-off-save".into(), "保存", true, d).on_press(
                move |s: &mut State| {
                    let f1 = s.plugins_ui.official_f1_edit.text.trim().to_string();
                    let f2 = s.plugins_ui.official_f2_edit.text.trim().to_string();
                    let secret = s.plugins_ui.official_secret_edit.text.trim().to_string();
                    let mut map = serde_json::Map::new();
                    match id_save.as_str() {
                        "shell" => {
                            if f1.is_empty() {
                                map.insert("timeoutMs".into(), Value::Null);
                            } else if let Ok(n) = f1.parse::<u64>() {
                                map.insert("timeoutMs".into(), json!(n));
                            } else {
                                s.plugins_ui.notice = Some(Err("命令超时请填正整数。".into()));
                                return;
                            }
                            if f2.is_empty() {
                                map.insert("maxOutputBytes".into(), Value::Null);
                            } else if let Ok(n) = f2.parse::<u64>() {
                                map.insert("maxOutputBytes".into(), json!(n));
                            } else {
                                s.plugins_ui.notice = Some(Err("最大输出字节数请填正整数。".into()));
                                return;
                            }
                        }
                        "agent-loop" => {
                            if f1.is_empty() {
                                map.insert("maxParallelToolCalls".into(), Value::Null);
                            } else if let Ok(n) = f1.parse::<u64>()
                                && n >= 1
                            {
                                map.insert("maxParallelToolCalls".into(), json!(n));
                            } else {
                                s.plugins_ui.notice =
                                    Some(Err("并行工具调用数请填不小于 1 的整数。".into()));
                                return;
                            }
                        }
                        "subagent" => {
                            if f1.is_empty() {
                                map.insert("maxDepth".into(), Value::Null);
                            } else if let Ok(n) = f1.parse::<u64>() {
                                map.insert("maxDepth".into(), json!(n));
                            } else {
                                s.plugins_ui.notice =
                                    Some(Err("请输入不小于 0 的整数。".into()));
                                return;
                            }
                            if f2.is_empty() {
                                map.insert("maxActiveSubagents".into(), Value::Null);
                            } else if let Ok(n) = f2.parse::<u64>()
                                && n >= 1
                            {
                                map.insert("maxActiveSubagents".into(), json!(n));
                            } else {
                                s.plugins_ui.notice =
                                    Some(Err("请输入不小于 1 的整数。".into()));
                                return;
                            }
                            if s.plugins_ui.subagent_model_sel_enabled
                                && s.plugins_ui.subagent_allowed_models.is_empty()
                            {
                                s.plugins_ui.notice =
                                    Some(Err("保存前请至少选择一个模型。".into()));
                                return;
                            }
                            let ms_ns = s
                                .settings_ui
                                .snapshot
                                .as_ref()
                                .and_then(|sn| {
                                    if sn.namespaces.contains_key("subagent-model-selection-settings") {
                                        Some(("subagent-model-selection-settings", sn.namespaces.get("subagent-model-selection-settings")?.revision))
                                    } else if sn.namespaces.contains_key("subagent-model-selection") {
                                        Some(("subagent-model-selection", sn.namespaces.get("subagent-model-selection")?.revision))
                                    } else {
                                        None
                                    }
                                });
                            if let Some((ms_ns_name, ms_rev)) = ms_ns {
                                let allowed: Vec<Value> = s
                                    .plugins_ui
                                    .subagent_allowed_models
                                    .iter()
                                    .map(|(p, m)| json!({"provider": p, "model": m}))
                                    .collect();
                                s.send(Cmd::MutateSettings {
                                    ns: ms_ns_name.to_string(),
                                    ops: json!([
                                        {"op": "set", "path": ["enabled"], "value": s.plugins_ui.subagent_model_sel_enabled},
                                        {"op": "set", "path": ["allowedModels"], "value": allowed},
                                    ]),
                                    expected_revision: Some(ms_rev),
                                });
                            }
                        }
                        _ => {
                            if f1.is_empty() {
                                map.insert("baseURL".into(), Value::Null);
                            } else {
                                map.insert("baseURL".into(), json!(f1));
                            }
                            if f2.is_empty() {
                                map.insert("maxUses".into(), Value::Null);
                            } else if let Ok(n) = f2.parse::<u64>()
                                && n >= 1
                            {
                                map.insert("maxUses".into(), json!(n));
                            } else {
                                s.plugins_ui.notice = Some(Err("搜索次数上限请填正整数。".into()));
                                return;
                            }
                            if !secret.is_empty() {
                                let cred_ref = web_search_api_key_ref(s);
                                if is_valid_credential_ref(&cred_ref) {
                                    s.send(Cmd::SetCredential {
                                        cred_ref,
                                        value: secret,
                                    });
                                    s.plugins_ui.official_secret_edit = TextEdit::default();
                                }
                            }
                        }
                    }
                    s.plugins_ui.notice = Some(Ok("已提交配置保存请求。".into()));
                    s.send(Cmd::UpdateSettings {
                        ns: ns_save.clone(),
                        patch: Value::Object(map),
                        expected_revision: rev,
                    });
                },
            )),
    );

    c.into()
}

fn render_installed_bundle_row(b: &BundleInfoDto, d: Dsw) -> El {
    let bname_open = b.name.clone();
    let bname_toggle = b.name.clone();
    let en = b.enabled;
    let editable = b.read_only_reason.is_none();
    let ver = b
        .version
        .as_deref()
        .map(|v| format!("v{v}"))
        .unwrap_or_default();

    let mut title_line = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(b.title.clone()).font(type_s14(500.0)).color(d.text));
    if !ver.is_empty() {
        title_line = title_line.child(
            row()
                .h(18.0)
                .px(6.0)
                .radius(6.0)
                .center()
                .fill(d.module_platform)
                .child(text(ver).font(type_t11(400.0)).color(d.tertiary)),
        );
    }
    if b.optional {
        title_line = title_line.child(
            row()
                .h(18.0)
                .px(6.0)
                .radius(6.0)
                .center()
                .fill(d.blue_bg)
                .child(text("实验性").font(type_t11(500.0)).color(d.blue)),
        );
    }
    if b.error_code.is_some() || b.meta_error.is_some() {
        title_line = title_line.child(
            row()
                .h(18.0)
                .px(6.0)
                .radius(6.0)
                .center()
                .fill(d.error_bg)
                .child(text("异常").font(type_t11(500.0)).color(d.error)),
        );
    }

    let mut sub_col = col().gap(3.0).grow(1.0).min_w(0.0).child(title_line);
    if !b.description.is_empty() {
        sub_col = sub_col.child(
            text(b.description.clone())
                .font(type_xxs12(400.0))
                .color(d.secondary)
                .truncate(),
        );
    }
    if !b.overrides.is_empty() {
        sub_col = sub_col.child(
            text("已被更高优先级的配置覆盖")
                .font(type_t11(400.0))
                .color(d.warn_label),
        );
    }
    if let Some(diag) = b.error_diagnostic.as_ref().or(b.meta_error.as_ref()) {
        sub_col = sub_col.child(
            text(diag.clone())
                .font(type_t11(400.0))
                .color(d.error)
                .truncate(),
        );
    }

    let main_hit = row()
        .key(format!("plug-open-{}", b.name))
        .role("button")
        .label(format!("查看 {}", b.title))
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .gap(14.0)
        .center_y()
        .child(
            row()
                .w(48.0)
                .h(48.0)
                .radius(14.0)
                .center()
                .fill(d.module_platform)
                .child(icon(&icons::PACKAGE, 20.0).color(if en { d.text } else { d.tertiary })),
        )
        .child(sub_col)
        .on_press(move |s: &mut State| {
            s.plugins_ui.selected_bundle = Some(bname_open.clone());
            s.plugins_ui.selected_official = None;
        });

    let mut outer = row()
        .key(format!("plug-bundle-{}", b.name))
        .w_full()
        .px(12.0)
        .py(12.0)
        .gap(12.0)
        .radius(20.0)
        .center_y()
        .hover_fill(d.hover)
        .child(main_hit);

    if editable {
        outer = outer.child(
            toggle_switch(
                &format!("plug-toggle-{}", b.name),
                &format!("切换插件 {}", b.title),
                en,
                d,
            )
            .on_press(move |s: &mut State| {
                s.send(Cmd::SetBundleEnabled {
                    name: bname_toggle.clone(),
                    enabled: !en,
                });
            }),
        );
    }
    outer.into()
}

fn render_bundle_detail(s: &State, b: &BundleInfoDto, d: Dsw) -> El {
    let mut c = col().w_full().gap(14.0);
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
                    .h(30.0)
                    .px(10.0)
                    .gap(5.0)
                    .radius(8.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(icon(&icons::ARROW_LEFT, 13.0).color(d.secondary))
                    .child(text("插件列表").font(type_xs13(500.0)).color(d.secondary))
                    .on_press(|s: &mut State| {
                        s.plugins_ui.selected_bundle = None;
                        s.plugins_ui.uninstall_confirm = None;
                    }),
            )
            .child(spacer())
            .child(
                chip_btn("plug-detail-cfg".into(), "内置插件配置".into(), false, d).on_press(
                    |s: &mut State| {
                        s.open_settings("内置插件");
                        s.settings_ui.plugins_subtab = "config".to_string();
                    },
                ),
            ),
    );

    c = c.child(
        row()
            .w_full()
            .gap(14.0)
            .center_y()
            .child(
                row()
                    .w(48.0)
                    .h(48.0)
                    .radius(14.0)
                    .center()
                    .fill(d.module_platform)
                    .child(icon(&icons::PACKAGE, 22.0).color(if en { d.text } else { d.tertiary })),
            )
            .child(
                col()
                    .gap(3.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(b.title.clone()).font(type_s20(600.0)).color(d.text))
                    .child(
                        text(format!(
                            "{}{}",
                            b.name,
                            b.version
                                .as_deref()
                                .map(|v| format!(" · v{v}"))
                                .unwrap_or_default()
                        ))
                        .font(mono_style(11.5, 15.0))
                        .color(d.tertiary),
                    ),
            )
            .child(if b.read_only_reason.is_none() {
                toggle_switch("plug-detail-toggle", "启用或停用插件包", en, d).on_press(
                    move |s: &mut State| {
                        s.send(Cmd::SetBundleEnabled {
                            name: bname_toggle.clone(),
                            enabled: !en,
                        });
                    },
                )
            } else {
                el().into()
            }),
    );

    if !b.description.is_empty() {
        c = c.child(
            text(b.description.clone())
                .font(type_xs13(400.0))
                .color(d.secondary)
                .wrap(),
        );
    }

    if b.removable {
        c = c.child(
            row().w_full().child(spacer()).child(
                row()
                    .key("plug-detail-remove")
                    .role("button")
                    .label(format!("卸载 {}", b.title))
                    .focusable(true)
                    .h(30.0)
                    .px(12.0)
                    .gap(5.0)
                    .radius(10.0)
                    .center_y()
                    .border(0.5, d.border_l3)
                    .hover_fill(d.hover_danger)
                    .child(icon(&icons::TRASH, 12.0).color(d.error))
                    .child(text("卸载").font(type_xxs12(500.0)).color(d.error))
                    .on_press(move |s: &mut State| {
                        s.plugins_ui.uninstall_confirm = Some(bname_rm_req.clone());
                    }),
            ),
        );
    }

    if s.plugins_ui.uninstall_confirm.as_deref() == Some(bname.as_str()) {
        c = c.child(
            row()
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(8.0)
                .radius(12.0)
                .center_y()
                .fill(d.warn_bg)
                .border(0.5, d.warn.alpha(0.45))
                .child(text(format!("确定要卸载「{}」？", b.title)).font(type_xs13(500.0)).color(d.text))
                .child(spacer())
                .child(
                    chip_btn("plug-rm-cancel".into(), "取消".into(), false, d)
                        .on_press(|s: &mut State| s.plugins_ui.uninstall_confirm = None),
                )
                .child(
                    row()
                        .key("plug-rm-confirm")
                        .role("button")
                        .label("确认卸载")
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .radius(8.0)
                        .center()
                        .fill(d.error)
                        .child(text("确认卸载").font(type_xxs12(500.0)).color(Color::WHITE))
                        .on_press(move |s: &mut State| {
                            s.plugins_ui.uninstall_confirm = None;
                            s.send(Cmd::RemovePluginBundle {
                                name: bname_rm_confirm.clone(),
                            });
                        }),
                ),
        );
    }

    let q = s.plugins_ui.component_filter_edit.text.trim().to_lowercase();
    c = c.child(
        row()
            .w_full()
            .pt(4.0)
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
                    .h(30.0)
                    .px(10.0)
                    .gap(6.0)
                    .radius(8.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.5, d.border_l2)
                    .child(icon(&icons::SEARCH, 12.5).color(d.tertiary))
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
        c = c.child(
            text("这个插件包不包含任何组件。")
                .font(type_xxs12(400.0))
                .color(d.tertiary),
        );
    } else {
        let mut matched_count = 0usize;
        let total = b.rows.len();
        for (ri, r) in b.rows.iter().enumerate() {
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
            let title = if r.title.is_empty() {
                r.module_name.clone()
            } else {
                r.title.clone()
            };
            let err_msg = r.error.clone();
            let mut row_el = row()
                .w_full()
                .py(12.0)
                .gap(10.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(title.clone()).font(type_s14(500.0)).color(d.text))
                        .child(
                            text(r.module_name.clone())
                                .font(mono_style(11.0, 14.0))
                                .color(d.tertiary)
                                .truncate(),
                        )
                        .child(if let Some(err) = err_msg {
                            text(err).font(type_t11(400.0)).color(d.error).wrap()
                        } else {
                            el().into()
                        }),
                )
                .child(
                    text(phase_txt)
                        .font(type_t11(500.0))
                        .color(if phase == Some("active") {
                            d.success
                        } else {
                            d.secondary
                        }),
                );
            if ri + 1 < total {
                row_el = row_el.border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2);
            }
            if let Some(le) = live_entry
                && le.read_only_reason.is_none()
                && let Some(eid) = r.entry_id.clone()
            {
                let cur_on = le.enabled;
                row_el = row_el.child(
                    toggle_switch(
                        &format!("plug-comp-tog-{}", r.row_id),
                        &format!("启用组件 {title}"),
                        cur_on,
                        d,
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
            c = c.child(
                text("没有匹配的组件。")
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            );
        }
    }

    c.into()
}

pub(crate) fn plugins_page(s: &State, _layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let mut canvas = col().w_full().max_w(960.0).gap(20.0);

    let showing_detail = s.plugins_ui.selected_official.is_some()
        || s.plugins_ui
            .selected_bundle
            .as_ref()
            .and_then(|n| {
                s.plugins_ui
                    .bundles
                    .as_ref()
                    .and_then(|bs| bs.iter().find(|b| &b.name == n))
            })
            .is_some();

    if !showing_detail {
        canvas = canvas.child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(text("插件").font(type_s20(600.0)).color(d.text))
                .child(
                    row()
                        .key("plugins-info-btn")
                        .role("button")
                        .label("关于插件")
                        .focusable(true)
                        .w(24.0)
                        .h(24.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::INFO, 14.0).color(d.tertiary))
                        .on_press(|s: &mut State| {
                            s.plugins_ui.info_open = !s.plugins_ui.info_open;
                        }),
                )
                .child(spacer())
                .child(
                    row()
                        .key("plugins-refresh")
                        .role("button")
                        .label("刷新")
                        .focusable(true)
                        .w(32.0)
                        .h(32.0)
                        .radius(10.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::REFRESH, 15.0).color(d.secondary))
                        .on_press(|s: &mut State| {
                            s.plugins_ui.loading = true;
                            s.send(Cmd::FetchPluginsAll);
                            s.send(Cmd::FetchSettings);
                        }),
                )
                .child(btn_md("plugins-add-btn".into(), "+ 添加插件", true, d).on_press(
                    |s: &mut State| {
                        s.plugins_ui.install_open = true;
                        s.plugins_ui.inspect_result = None;
                        s.plugins_ui.install_result = None;
                    },
                ))
                .child(
                    btn_md("plugins-close".into(), "← 返回", false, d)
                        .on_press(|s: &mut State| s.view_plugins = false),
                ),
        );

        if s.plugins_ui.info_open {
            canvas = canvas.child(
                row()
                    .w_full()
                    .px(14.0)
                    .py(10.0)
                    .gap(10.0)
                    .radius(12.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.5, d.border_l2)
                    .child(
                        text("官方插件随宿主环境提供并直接配置运行参数；内置组件启停可在「设置 → 内置插件」中管理。")
                            .font(type_xxs12(400.0))
                            .color(d.secondary)
                            .grow(1.0)
                            .wrap(),
                    )
                    .child(
                        chip_btn("plugins-open-settings".into(), "内置插件设置".into(), false, d)
                            .on_press(|s: &mut State| s.open_settings("内置插件")),
                    ),
            );
        }
    }

    if let Some(res) = &s.plugins_ui.notice {
        let (ok, msg) = match res {
            Ok(m) => (true, m.clone()),
            Err(e) => (false, e.clone()),
        };
        canvas = canvas.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(8.0)
                .radius(10.0)
                .center_y()
                .fill(if ok { d.success_bg } else { d.error_bg })
                .child(
                    text(msg)
                        .font(type_xxs12(500.0))
                        .color(if ok { d.success } else { d.error })
                        .grow(1.0)
                        .wrap(),
                )
                .child(
                    row()
                        .key("plug-notice-close")
                        .role("button")
                        .label("关闭提示")
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 10.0).color(d.secondary))
                        .on_press(|s: &mut State| s.plugins_ui.notice = None),
                ),
        );
    }

    if let Some(off_id) = &s.plugins_ui.selected_official {
        canvas = canvas.child(render_official_detail(s, off_id, d));
    } else if let Some(bundles) = &s.plugins_ui.bundles
        && let Some(sel_name) = &s.plugins_ui.selected_bundle
        && let Some(b) = bundles.iter().find(|x| &x.name == sel_name)
    {
        canvas = canvas.child(render_bundle_detail(s, b, d));
    } else if s.plugins_ui.loading && s.plugins_ui.bundles.is_none() {
        canvas = canvas.child(
            row()
                .w_full()
                .py(48.0)
                .center()
                .child(text("正在读取插件…").font(type_s14(400.0)).color(d.tertiary)),
        );
    } else if let Some(err) = &s.plugins_ui.error {
        canvas = canvas.child(
            col()
                .w_full()
                .px(16.0)
                .py(16.0)
                .gap(8.0)
                .radius(12.0)
                .fill(d.error_bg)
                .child(
                    text("可能由于网络或 profile 限制，无法读取全部插件")
                        .font(type_s14(500.0))
                        .color(d.error),
                )
                .child(text(err.clone()).font(type_t11(400.0)).color(d.secondary).wrap()),
        );
    } else {
        // 组一：官方插件（plugins.item slot 1:1 — 无框扁平悬停行，无右侧开关）
        let shell_ns = resolve_shell_ns(s);
        let snap = s.settings_ui.snapshot.as_ref();
        let any_official_served = snap.is_some_and(|sn| {
            sn.namespaces.contains_key(shell_ns)
                || sn.namespaces.contains_key("agent-loop")
                || sn.namespaces.contains_key("subagent")
                || sn.namespaces.contains_key("web-search-deepseek")
        });

        let official_defs: [(&str, &str, &str, &str, &'static rune::Icon); 4] = [
            (
                "shell",
                "终端",
                "设置命令执行器超时和输出上限",
                shell_ns,
                &icons::SLIDERS_TWO,
            ),
            (
                "agent-loop",
                "Agent 循环",
                "控制 Agent 派发工具调用的方式。",
                "agent-loop",
                &icons::PLUGIN_PINWHEEL,
            ),
            (
                "subagent",
                "子智能体",
                "设置子智能体的递归层级、数量和模型。",
                "subagent",
                &icons::AGENT_PRESET,
            ),
            (
                "web-search",
                "网页搜索",
                "设置 DeepSeek 的搜索提供方。",
                "web-search-deepseek",
                &icons::GLOBE,
            ),
        ];

        let mut official_sec = col()
            .w_full()
            .gap(4.0)
            .child(
                text("官方")
                    .font(type_xxs12(500.0))
                    .color(d.tertiary)
                    .px(12.0)
                    .pb(4.0),
            );
        for (id, lbl, desc, ns_key, ic) in official_defs {
            let show = !any_official_served
                || snap.is_some_and(|sn| sn.namespaces.contains_key(ns_key));
            if !show {
                continue;
            }
            let id_owned = id.to_string();
            official_sec = official_sec.child(
                row()
                    .key(format!("plug-official-{id}"))
                    .role("button")
                    .label(lbl.to_string())
                    .focusable(true)
                    .w_full()
                    .px(12.0)
                    .py(12.0)
                    .gap(14.0)
                    .radius(20.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(
                        row()
                            .w(48.0)
                            .h(48.0)
                            .radius(14.0)
                            .center()
                            .fill(d.module_platform)
                            .child(icon(ic, 20.0).color(d.text)),
                    )
                    .child(
                        col()
                            .gap(3.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .child(text(lbl).font(type_s14(500.0)).color(d.text))
                            .child(text(desc).font(type_xxs12(400.0)).color(d.secondary).truncate()),
                    )
                    .child(icon(&icons::CHEVRON_RIGHT, 14.0).color(d.caption))
                    .on_press(move |s: &mut State| open_official_plugin(s, &id_owned)),
            );
        }
        canvas = canvas.child(official_sec);

        // 组二：已安装插件包
        let installed: Vec<&BundleInfoDto> = s
            .plugins_ui
            .bundles
            .as_ref()
            .map(|bs| bs.iter().filter(|b| b.installed && b.removable).collect())
            .unwrap_or_default();

        let mut installed_sec = col()
            .w_full()
            .gap(4.0)
            .child(
                text("已安装")
                    .font(type_xxs12(500.0))
                    .color(d.tertiary)
                    .px(12.0)
                    .pb(4.0),
            );
        if installed.is_empty() {
            installed_sec = installed_sec.child(
                text("还没有安装任何插件。")
                    .font(type_s14(400.0))
                    .color(d.tertiary)
                    .px(12.0)
                    .py(12.0),
            );
        } else {
            for b in installed {
                installed_sec = installed_sec.child(render_installed_bundle_row(b, d));
            }
        }
        canvas = canvas.child(installed_sec);
    }

    let inner = col()
        .w_full()
        .items_center()
        .px(28.0)
        .py(24.0)
        .child(canvas);

    col()
        .key("plugins-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(d.base)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(inner)
        .into()
}

pub(crate) fn install_plugin_dialog(s: &State, layers: &mut Vec<El>) {
    if !s.plugins_ui.install_open {
        return;
    }
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let p = &s.plugins_ui;

    let mut body = col().w_full().px(20.0).pb(20.0).gap(12.0);
    body = body.child(
        text("输入 npm 包名、npm tarball / tgz、GitHub 地址或本机目录路径")
            .font(type_xxs12(400.0))
            .color(d.secondary),
    );
    body = body.child(
        row()
            .w_full()
            .h(34.0)
            .px(10.0)
            .radius(10.0)
            .center_y()
            .fill(d.layer_1)
            .border(0.5, d.border_l3)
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
            chip_btn(format!("reg-mode-{mode}"), lbl.to_string(), on, d)
                .on_press(move |s: &mut State| s.plugins_ui.install_registry_mode = m_s.clone()),
        );
    }
    body = body.child(reg_row);

    if p.install_registry_mode == "default"
        && let Some(reg) = &p.registries
        && let Some(resolved) = &reg.resolved
    {
        body = body.child(
            text(format!("当前默认源：{resolved}"))
                .font(type_t11(400.0))
                .color(d.tertiary)
                .truncate(),
        );
    }

    if p.install_registry_mode == "custom" {
        body = body.child(
            row()
                .w_full()
                .h(32.0)
                .px(10.0)
                .radius(8.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.5, d.border_l3)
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

    body = body.child(
        row().w_full().child(
            chip_btn(
                "install-guide-tog".into(),
                if p.install_guide_open {
                    "收起安装引导"
                } else {
                    "插件安装引导与示例"
                }
                .to_string(),
                false,
                d,
            )
            .on_press(|s: &mut State| {
                s.plugins_ui.install_guide_open = !s.plugins_ui.install_guide_open
            }),
        ),
    );
    if p.install_guide_open {
        body = body.child(
            col()
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(6.0)
                .radius(10.0)
                .fill(d.module_platform)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text("示例：dsh-plugin-whale-pet")
                                .font(mono_style(11.5, 15.0))
                                .color(d.text),
                        )
                        .child(spacer())
                        .child(
                            chip_btn("install-fill-ex".into(), "填入示例".into(), false, d)
                                .on_press(|s: &mut State| {
                                    s.plugins_ui.install_spec_edit =
                                        text_edit_from("dsh-plugin-whale-pet");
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
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if !pending_builds.is_empty() {
                    let pb = pending_builds.clone();
                    body = body.child(
                        col()
                            .w_full()
                            .px(12.0)
                            .py(10.0)
                            .gap(6.0)
                            .radius(10.0)
                            .fill(d.warn_bg)
                            .child(
                                text(format!(
                                    "以下依赖请求执行构建脚本：{}",
                                    pending_builds.join(", ")
                                ))
                                .font(type_t11(500.0))
                                .color(d.warn_label)
                                .wrap(),
                            )
                            .child(
                                chip_btn(
                                    "install-approve-builds".into(),
                                    "允许构建并重试安装".into(),
                                    true,
                                    d,
                                )
                                .on_press(move |s: &mut State| {
                                    let spec =
                                        s.plugins_ui.install_spec_edit.text.trim().to_string();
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
                                }),
                            ),
                    );
                } else {
                    let msg = resolve_localized_text(v.get("error").and_then(|e| e.get("diagnostic")))
                        .trim()
                        .to_string();
                    let status = v
                        .get("application")
                        .and_then(Value::as_str)
                        .unwrap_or("applied");
                    let show = if !msg.is_empty() {
                        msg
                    } else {
                        format!("安装结果：{status}")
                    };
                    body = body.child(
                        text(show)
                            .font(type_xxs12(400.0))
                            .color(if status == "failed" {
                                d.error
                            } else {
                                d.success
                            })
                            .wrap(),
                    );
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
                btn_md(
                    "install-inspect-btn".into(),
                    if p.inspecting { "检查中…" } else { "检查" },
                    false,
                    d,
                )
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
                btn_md("install-cancel-btn".into(), "取消安装", false, d).on_press(|s: &mut State| {
                    let req = s.plugins_ui.install_req_id.clone();
                    if !req.is_empty() {
                        s.send(Cmd::CancelPluginInstall { request_id: req });
                    }
                })
            } else {
                btn_md("install-run-btn".into(), "安装", true, d).on_press(|s: &mut State| {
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
// 自动化任务页面（@deepseek-ai/dsh-client-ui-schedule 1:1）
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

pub(crate) fn normalize_schedule_time_hms(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.split(':').count() == 2 {
        format!("{trimmed}:00")
    } else {
        trimmed.to_string()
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

    let mut left_pane = col().grow(11.0).min_w(0.0).h_full();
    left_pane = left_pane.child(
        row()
            .w_full()
            .px(20.0)
            .pt(18.0)
            .pb(12.0)
            .gap(8.0)
            .center_y()
            .child(text("自动化任务").font(type_s20(600.0)).color(d.text))
            .child(spacer())
            .child(
                row()
                    .key("sch-refresh-btn")
                    .role("button")
                    .label("刷新")
                    .focusable(true)
                    .w(32.0)
                    .h(32.0)
                    .radius(10.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::REFRESH, 15.0).color(d.secondary))
                    .on_press(|s: &mut State| {
                        s.schedule_ui.loading = true;
                        s.send(Cmd::FetchSchedules);
                    }),
            )
            .child(
                btn_md("sch-new-btn".into(), "+ 新建自动化任务", true, d).on_press(
                    |s: &mut State| {
                        s.view_schedules = false;
                        s.input = text_edit_from("请帮我创建一个定时自动化任务：");
                    },
                ),
            )
            .child(
                btn_md("sch-close-btn".into(), "← 返回", false, d)
                    .on_press(|s: &mut State| s.view_schedules = false),
            ),
    );

    // Segmented filter tabs + 36px search input
    let mut seg = row()
        .px(3.0)
        .py(3.0)
        .gap(2.0)
        .radius(10.0)
        .fill(d.layer_1)
        .border(0.5, d.border_l2);
    for (st_id, st_lbl) in [("all", "全部"), ("active", "已开启"), ("inactive", "已结束")] {
        let on = s.schedule_ui.status_filter == st_id;
        let st_owned = st_id.to_string();
        seg = seg.child(
            row()
                .key(format!("sch-filter-{st_id}"))
                .role("button")
                .label(st_lbl)
                .focusable(true)
                .h(28.0)
                .px(12.0)
                .radius(8.0)
                .center()
                .fill(if on { d.active } else { Color::TRANSPARENT })
                .hover_fill(if on { d.active } else { d.hover })
                .child(
                    text(st_lbl)
                        .font(type_xxs12(if on { 500.0 } else { 400.0 }))
                        .color(if on { d.text } else { d.secondary }),
                )
                .on_press(move |s: &mut State| {
                    s.schedule_ui.status_filter = st_owned.clone();
                }),
        );
    }

    left_pane = left_pane.child(
        row()
            .w_full()
            .px(20.0)
            .pb(12.0)
            .gap(10.0)
            .flex_wrap()
            .center_y()
            .child(seg)
            .child(
                row()
                    .grow(1.0)
                    .min_w(180.0)
                    .h(36.0)
                    .px(10.0)
                    .gap(6.0)
                    .radius(10.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.5, d.border_l2)
                    .child(icon(&icons::SEARCH, 14.0).color(d.tertiary))
                    .child(
                        text_input(&s.schedule_ui.search_edit, type_xs13(400.0))
                            .key("sch-search-input")
                            .color(d.text)
                            .placeholder("搜索自动化任务", d.caption)
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.schedule_ui.search_edit),
                    ),
            ),
    );

    if let Some(res) = &s.schedule_ui.notice {
        let (ok, msg) = match res {
            Ok(m) => (true, m.clone()),
            Err(e) => (false, e.clone()),
        };
        left_pane = left_pane.child(
            row()
                .w_full()
                .px(24.0)
                .pb(8.0)
                .child(
                    row()
                        .w_full()
                        .px(12.0)
                        .py(8.0)
                        .radius(10.0)
                        .fill(if ok { d.success_bg } else { d.error_bg })
                        .child(
                            text(msg)
                                .font(type_xxs12(500.0))
                                .color(if ok { d.success } else { d.error })
                                .grow(1.0)
                                .wrap(),
                        ),
                ),
        );
    }

    if s.schedule_ui.loading && s.schedule_ui.items.is_none() {
        return row()
            .key("schedules-page")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(d.base)
            .child(
                left_pane.child(
                    col()
                        .w_full()
                        .grow(1.0)
                        .center()
                        .child(text("正在加载任务…").font(type_s14(400.0)).color(d.tertiary)),
                ),
            )
            .into();
    }
    if let Some(err) = &s.schedule_ui.error {
        return row()
            .key("schedules-page")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(d.base)
            .child(
                left_pane.child(
                    col()
                        .w_full()
                        .grow(1.0)
                        .center()
                        .gap(8.0)
                        .child(text("无法加载任务").font(type_s14(500.0)).color(d.error))
                        .child(text(err.clone()).font(type_t11(400.0)).color(d.secondary)),
                ),
            )
            .into();
    }

    let Some(items) = &s.schedule_ui.items else {
        return row()
            .key("schedules-page")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(d.base)
            .child(left_pane)
            .into();
    };
    let filtered = filter_schedule_items(
        items,
        &s.schedule_ui.status_filter,
        &s.schedule_ui.search_edit.text,
    );
    if filtered.is_empty() {
        let empty_msg = if items.is_empty() {
            "还没有自动化任务，在会话中创建的任务会显示在这里"
        } else if s.schedule_ui.status_filter == "inactive" {
            "没有已结束的自动化任务"
        } else {
            "没有匹配的自动化任务"
        };
        return row()
            .key("schedules-page")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(d.base)
            .child(
                left_pane.child(
                    col()
                        .w_full()
                        .grow(1.0)
                        .center()
                        .child(text(empty_msg).font(type_s14(400.0)).color(d.tertiary)),
                ),
            )
            .into();
    }

    let selected_id = s
        .schedule_ui
        .selected_id
        .as_deref()
        .filter(|sid| filtered.iter().any(|x| x.id == *sid))
        .unwrap_or_else(|| filtered[0].id.as_str());

    let mut list_col = col().w_full().px(16.0).pb(20.0).gap(4.0);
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
                .px(14.0)
                .py(12.0)
                .gap(5.0)
                .radius(14.0)
                .fill(if on { d.active } else { Color::TRANSPARENT })
                .hover_fill(if on { d.active } else { d.hover })
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(it.title.clone())
                                .font(type_s14(500.0))
                                .color(d.text)
                                .truncate()
                                .grow(1.0)
                                .min_w(0.0),
                        )
                        .child(
                            row()
                                .h(20.0)
                                .px(8.0)
                                .radius(10.0)
                                .center()
                                .fill(if is_active {
                                    d.success_bg
                                } else {
                                    d.module_platform
                                })
                                .child(
                                    text(if is_active { "已开启" } else { "已结束" })
                                        .font(type_t11(500.0))
                                        .color(if is_active { d.success } else { d.secondary }),
                                ),
                        ),
                )
                .child(
                    text(if it.scheduled_at.is_empty() {
                        format_schedule_frequency(it)
                    } else {
                        format!("{} · 下次 {}", format_schedule_frequency(it), it.scheduled_at)
                    })
                    .font(type_xxs12(400.0))
                    .color(d.secondary)
                    .truncate(),
                )
                .child(
                    text(it.prompt.clone())
                        .font(type_xxs12(400.0))
                        .color(d.tertiary)
                        .truncate(),
                )
                .on_press(move |s: &mut State| {
                    s.schedule_ui.selected_id = Some(id_sel.clone());
                    s.schedule_ui.editing = false;
                    s.schedule_ui.delete_confirm_id = None;
                    if s.schedule_ui.detail_tab == "history"
                        && !s.schedule_ui.history.contains_key(&id_sel)
                    {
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

    left_pane = left_pane.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(list_col),
    );

    let item = filtered
        .iter()
        .copied()
        .find(|x| x.id == selected_id)
        .unwrap();
    let detail_pane = render_schedule_detail(s, item, d);

    row()
        .key("schedules-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(d.base)
        .child(left_pane)
        .child(el().w(0.5).h_full().fill(d.border_l2))
        .child(detail_pane)
        .into()
}

fn underline_tab(key_s: &str, label: &str, active: bool, d: Dsw) -> El {
    let mut tab = col()
        .key(key_s.to_string())
        .role("tab")
        .label(label.to_string())
        .focusable(true)
        .h(44.0)
        .px(4.0)
        .center()
        .child(
            text(label.to_string())
                .font(type_xs13(if active { 600.0 } else { 400.0 }))
                .color(if active { d.text } else { d.tertiary }),
        );
    if active {
        tab = tab.border_sides([0.0, 0.0, 2.0, 0.0], d.blue);
    }
    tab.into()
}

fn render_schedule_detail(s: &State, item: &ScheduleEntryDto, d: Dsw) -> El {
    let tab = s.schedule_ui.detail_tab.as_str();
    let id_hist = item.id.clone();
    let sess_hist = item.session_id.clone();
    let is_active = item.status == "active";
    let jump_sid = item.session_id.clone();

    let mut pane = col().grow(9.0).min_w(340.0).max_w(460.0).h_full().fill(d.base);

    // 44px 下划线选项卡顶栏
    let mut header_bar = row()
        .w_full()
        .h(44.0)
        .px(20.0)
        .gap(20.0)
        .center_y()
        .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2)
        .child(
            underline_tab("sch-tab-rule", "规则", tab != "history", d)
                .on_press(|s: &mut State| s.schedule_ui.detail_tab = "rule".to_string()),
        )
        .child(
            underline_tab("sch-tab-hist", "任务运行记录", tab == "history", d).on_press(
                move |s: &mut State| {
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
                },
            ),
        )
        .child(spacer());
    if !jump_sid.is_empty() {
        header_bar = header_bar.child(
            chip_btn("sch-jump-session".into(), "打开原会话".into(), false, d).on_press(
                move |s: &mut State| {
                    s.view_schedules = false;
                    s.select_session(jump_sid.clone());
                },
            ),
        );
    }
    pane = pane.child(header_bar);

    if tab == "history" {
        return pane
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .px(20.0)
                    .py(18.0)
                    .child(render_schedule_history_tab(s, item, d)),
            )
            .into();
    }

    let mut rule_col = col().w_full().px(20.0).py(18.0).gap(14.0);
    rule_col = rule_col.child(
        text(item.title.clone())
            .font(type_s16(600.0))
            .color(d.text)
            .wrap(),
    );

    if s.schedule_ui.editing {
        let mut kinds = row().w_full().gap(6.0).flex_wrap();
        for (k, kl) in [
            ("every", "每隔"),
            ("daily", "每天"),
            ("weekly", "每周"),
            ("cron", "Cron"),
            ("at", "单次"),
        ] {
            let on = s.schedule_ui.edit_kind == k;
            let k_s = k.to_string();
            kinds = kinds.child(
                chip_btn(format!("sch-ed-kind-{k}"), kl.to_string(), on, d)
                    .on_press(move |s: &mut State| s.schedule_ui.edit_kind = k_s.clone()),
            );
        }
        let expected_raw = item.raw_record.clone();
        let ed_id = item.id.clone();
        let ed_sess = item.session_id.clone();

        rule_col = rule_col.child(
            col()
                .w_full()
                .px(16.0)
                .py(16.0)
                .gap(10.0)
                .radius(16.0)
                .fill(d.layer_1)
                .border(0.5, d.blue)
                .child(text("编辑自动化任务").font(type_xs13(600.0)).color(d.text))
                .child(
                    row()
                        .w_full()
                        .h(34.0)
                        .px(10.0)
                        .radius(10.0)
                        .center_y()
                        .fill(d.base)
                        .border(0.5, d.border_l3)
                        .child(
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
                    row()
                        .w_full()
                        .h(34.0)
                        .px(10.0)
                        .radius(10.0)
                        .center_y()
                        .fill(d.base)
                        .border(0.5, d.border_l3)
                        .child(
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
                            row()
                                .grow(1.0)
                                .h(34.0)
                                .px(10.0)
                                .radius(10.0)
                                .center_y()
                                .fill(d.base)
                                .border(0.5, d.border_l3)
                                .child(
                                    text_input(&s.schedule_ui.edit_arg_edit, type_xxs12(400.0))
                                        .key("sch-edit-arg")
                                        .color(d.text)
                                        .placeholder(
                                            "时间参数（秒数 / HH:MM / weekdays|HH:MM / cron）",
                                            d.caption,
                                        )
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .on_edit(|s: &mut State| &mut s.schedule_ui.edit_arg_edit),
                                ),
                        )
                        .child(
                            row()
                                .w(140.0)
                                .h(34.0)
                                .px(10.0)
                                .radius(10.0)
                                .center_y()
                                .fill(d.base)
                                .border(0.5, d.border_l3)
                                .child(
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
                            btn_md("sch-ed-cancel".into(), "取消", false, d)
                                .on_press(|s: &mut State| s.schedule_ui.editing = false),
                        )
                        .child(btn_md("sch-ed-save".into(), "保存", true, d).on_press(
                            move |s: &mut State| {
                                let t = s.schedule_ui.edit_title.text.trim().to_string();
                                let p = s.schedule_ui.edit_prompt.text.trim().to_string();
                                let arg = s.schedule_ui.edit_arg_edit.text.trim().to_string();
                                let tz = s.schedule_ui.edit_tz_edit.text.trim().to_string();
                                let tz = if tz.is_empty() {
                                    "Asia/Shanghai".to_string()
                                } else {
                                    tz
                                };
                                let change = match s.schedule_ui.edit_kind.as_str() {
                                    "every" => arg
                                        .parse::<u64>()
                                        .ok()
                                        .map(|sec| json!({"kind": "every", "every_seconds": sec.max(60)})),
                                    "daily" => Some(json!({
                                        "kind": "daily",
                                        "daily": {"time": normalize_schedule_time_hms(&arg), "time_zone": tz}
                                    })),
                                    "weekly" => {
                                        let (ds, tm) =
                                            arg.split_once('|').unwrap_or(("1,3,5", "09:00"));
                                        let wds: Vec<u8> = ds
                                            .split(',')
                                            .filter_map(|x| x.trim().parse::<u8>().ok())
                                            .collect();
                                        Some(json!({
                                            "kind": "weekly",
                                            "weekly": {
                                                "time": normalize_schedule_time_hms(tm),
                                                "time_zone": tz,
                                                "weekdays": wds
                                            }
                                        }))
                                    }
                                    "cron" => {
                                        Some(json!({"kind": "cron", "cron": {"expression": arg, "time_zone": tz}}))
                                    }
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
                            },
                        )),
                ),
        );
    }

    let kv = |k: &str, v: String, divider: bool| {
        let r = row()
            .w_full()
            .py(10.0)
            .gap(12.0)
            .child(text(k.to_string()).font(type_xxs12(500.0)).color(d.tertiary).w(108.0))
            .child(
                text(v)
                    .font(type_xxs12(400.0))
                    .color(d.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap()
                    .selectable(true),
            );
        if divider {
            r.border_sides([0.0, 0.0, 0.5, 0.0], d.border_l1)
        } else {
            r
        }
    };

    let mut summary_card = col()
        .w_full()
        .px(16.0)
        .py(4.0)
        .radius(16.0)
        .fill(d.layer_1)
        .border(0.5, d.border_l2)
        .child(kv("状态", if is_active { "已开启".into() } else { "已结束".into() }, true))
        .child(kv("提醒频率", format_schedule_frequency(item), true))
        .child(kv(
            "下次计划时间",
            if item.scheduled_at.is_empty() {
                "—".into()
            } else {
                item.scheduled_at.clone()
            },
            true,
        ))
        .child(kv(
            "时区",
            if item.time_zone.is_empty() {
                "默认".into()
            } else {
                item.time_zone.clone()
            },
            true,
        ))
        .child(kv("任务 ID", item.id.clone(), item.last_delivery.is_some()));

    if let Some(last) = &item.last_delivery {
        summary_card = summary_card.child(kv("最近执行", last.delivered_at.clone(), false));
    }
    rule_col = rule_col.child(summary_card);

    rule_col = rule_col.child(
        col()
            .w_full()
            .px(16.0)
            .py(14.0)
            .gap(6.0)
            .radius(16.0)
            .fill(d.layer_1)
            .border(0.5, d.border_l2)
            .child(text("任务指令").font(type_xxs12(500.0)).color(d.tertiary))
            .child(
                text(item.prompt.clone())
                    .font(type_xs13(400.0))
                    .color(d.text)
                    .wrap()
                    .selectable(true),
            ),
    );

    let item_for_edit = item.clone();
    let del_id = item.id.clone();
    let del_id2 = item.id.clone();
    let del_sess = item.session_id.clone();

    let mut act = row().w_full().gap(8.0).flex_wrap().center_y().child(spacer());
    if is_active {
        act = act.child(
            btn_md("sch-edit-btn".into(), "编辑规则", false, d)
                .on_press(move |s: &mut State| s.begin_edit_schedule(&item_for_edit)),
        );
    }
    act = act.child(
        row()
            .key("sch-del-btn")
            .role("button")
            .label("删除自动化任务")
            .focusable(true)
            .h(36.0)
            .px(14.0)
            .gap(6.0)
            .radius(12.0)
            .center_y()
            .border(0.5, d.border_l3)
            .hover_fill(d.hover_danger)
            .child(icon(&icons::TRASH, 13.0).color(d.error))
            .child(text("删除").font(type_s14(400.0)).color(d.error))
            .on_press(move |s: &mut State| {
                s.schedule_ui.delete_confirm_id = Some(del_id.clone());
            }),
    );
    rule_col = rule_col.child(act);

    if s.schedule_ui.delete_confirm_id.as_deref() == Some(item.id.as_str()) {
        rule_col = rule_col.child(
            row()
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(8.0)
                .radius(12.0)
                .center_y()
                .fill(d.warn_bg)
                .border(0.5, d.warn.alpha(0.45))
                .child(
                    text("确定删除该自动化任务？关联会话消息保留，定时规则将被移除。")
                        .font(type_t11(500.0))
                        .color(d.text)
                        .grow(1.0)
                        .wrap(),
                )
                .child(
                    chip_btn("sch-del-cancel".into(), "取消".into(), false, d)
                        .on_press(|s: &mut State| s.schedule_ui.delete_confirm_id = None),
                )
                .child(
                    row()
                        .key("sch-del-confirm")
                        .role("button")
                        .label("确认删除")
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .radius(8.0)
                        .center()
                        .fill(d.error)
                        .child(text("确认删除").font(type_xxs12(500.0)).color(Color::WHITE))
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
    let mut c = col().w_full().grow(1.0).min_h(0.0).gap(10.0);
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
                chip_btn("sch-hist-refresh".into(), "刷新记录".into(), false, d).on_press(
                    move |s: &mut State| {
                        s.schedule_ui.history_loading = true;
                        s.send(Cmd::FetchScheduleHistory {
                            session_id: sess_ref.clone(),
                            id: id_ref.clone(),
                            limit: 20,
                            before: None,
                            append: false,
                        });
                    },
                ),
            ),
    );

    if s.schedule_ui.history_loading && !s.schedule_ui.history.contains_key(&item.id) {
        return c
            .child(
                text("正在加载任务运行记录…")
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            )
            .into();
    }
    if let Some(err) = &s.schedule_ui.history_error {
        return c
            .child(
                text(format!("无法加载任务运行记录：{err}"))
                    .font(type_xxs12(400.0))
                    .color(d.error),
            )
            .into();
    }
    let Some(page) = s.schedule_ui.history.get(&item.id) else {
        return c
            .child(text("暂无任务运行记录").font(type_xxs12(400.0)).color(d.tertiary))
            .into();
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
            text("更早的运行记录已清理")
                .font(type_t11(400.0))
                .color(d.caption),
        );
    }
    if page.records.is_empty() {
        list = list.child(
            text("暂无任务运行记录")
                .font(type_xxs12(400.0))
                .color(d.tertiary)
                .py(16.0),
        );
    }
    for rec in &page.records {
        let exp = s.schedule_ui.expanded_delivery_ids.contains(&rec.message_id);
        let mid = rec.message_id.clone();
        let mut r_card = col()
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(4.0)
            .radius(12.0)
            .fill(d.layer_1)
            .border(0.5, d.border_l2)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(icon(&icons::HISTORY, 12.5).color(d.blue))
                    .child(
                        text(format!("交付于 {}", rec.delivered_at))
                            .font(type_xxs12(500.0))
                            .color(d.text),
                    )
                    .child(
                        text(format!("计划：{}", rec.scheduled_at))
                            .font(type_t11(400.0))
                            .color(d.tertiary),
                    )
                    .child(spacer())
                    .child(
                        row()
                            .key(format!("sch-deliv-exp-{}", rec.message_id))
                            .role("button")
                            .label(if exp { "收起" } else { "展开" })
                            .focusable(true)
                            .h(22.0)
                            .px(7.0)
                            .radius(6.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(
                                text(if exp { "收起" } else { "展开" })
                                    .font(type_t11(400.0))
                                    .color(d.blue),
                            )
                            .on_press(move |s: &mut State| {
                                if !s.schedule_ui.expanded_delivery_ids.remove(&mid) {
                                    s.schedule_ui.expanded_delivery_ids.insert(mid.clone());
                                }
                            }),
                    ),
            );
        if exp && let Some(pr) = &rec.prompt {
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

    if let Some(nb) = &page.next_before {
        let nb_c = nb.clone();
        let id_m = item.id.clone();
        let sess_m = item.session_id.clone();
        list = list.child(
            row().w_full().center().py(6.0).child(
                chip_btn("sch-hist-more".into(), "加载更多".into(), false, d).on_press(
                    move |s: &mut State| {
                        s.schedule_ui.history_loading = true;
                        s.send(Cmd::FetchScheduleHistory {
                            session_id: sess_m.clone(),
                            id: id_m.clone(),
                            limit: 20,
                            before: Some(nb_c.clone()),
                            append: true,
                        });
                    },
                ),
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
        assert_eq!(
            format_schedule_frequency(&dummy_sched("every", "active", "a")),
            "每 1 小时"
        );
        assert_eq!(
            format_schedule_frequency(&dummy_sched("daily", "active", "b")),
            "每天 09:30"
        );
        assert_eq!(
            format_schedule_frequency(&dummy_sched("weekly", "active", "c")),
            "每周 周一、周五 09:30"
        );
        assert_eq!(
            format_schedule_frequency(&dummy_sched("cron", "active", "d")),
            "Cron 0 9 * * 1-5"
        );
        assert_eq!(
            format_schedule_frequency(&dummy_sched("at", "inactive", "e")),
            "仅一次"
        );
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

    #[test]
    fn normalize_schedule_time_appends_seconds() {
        assert_eq!(normalize_schedule_time_hms("09:00"), "09:00:00");
        assert_eq!(normalize_schedule_time_hms(" 09:30 "), "09:30:00");
        assert_eq!(normalize_schedule_time_hms("09:30:15"), "09:30:15");
    }
}
