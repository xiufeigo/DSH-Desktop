//! Wave 5 设置弹窗（5 节 + 通用 12 行 + 宿主 Schema/Secrets/Providers 实时读写）、
//! 快捷键速查弹窗、工作区目录浏览器弹窗（directoryPicker/list|createDirectory + 原生兜底）。
//! 对标 dsh-client-ui-settings* / dsh-client-ui-shortcuts / dsh-client-ui-directory-picker-browse。

use crate::net::{
    AccountStateDto, Cmd, ConfigurableProvider, CredentialStatus, DirPickerListing,
    DiscoveredModel, SettingsNamespaceView, SettingsSnapshot,
};
use crate::right_sidebar::text_edit_from;
use crate::theme::{
    Dsw, dsw, dsw_kit, mono_style, type_s14, type_s16, type_t11, type_xs13, type_xxs12,
};
use crate::{State, detect_system_dark, icons, open_in_browser, save_settings};
use rune::{Color, El, ScrollSpec, TextEdit, col, el, icon, row, spacer, text, text_input};
use rune_kit::Dialog;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct SettingsUiState {
    pub(crate) snapshot: Option<SettingsSnapshot>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) credentials: HashMap<String, CredentialStatus>,
    pub(crate) configurable_providers: Vec<ConfigurableProvider>,
    pub(crate) selected_provider: String,
    pub(crate) api_key_edit: TextEdit,
    pub(crate) base_url_edit: TextEdit,
    pub(crate) discovered_models: Vec<DiscoveredModel>,
    pub(crate) discovering: bool,
    pub(crate) discover_err: Option<String>,
    pub(crate) custom_provider_open: bool,
    pub(crate) custom_id_edit: TextEdit,
    pub(crate) custom_name_edit: TextEdit,
    pub(crate) custom_url_edit: TextEdit,
    pub(crate) custom_api: String,
    pub(crate) custom_key_edit: TextEdit,
    pub(crate) plugins_subtab: String,
    pub(crate) inventory_search_edit: TextEdit,
    pub(crate) inventory_preset_id: String,
    pub(crate) shell_timeout_edit: TextEdit,
    pub(crate) shell_max_out_edit: TextEdit,
    pub(crate) loop_parallel_edit: TextEdit,
    pub(crate) subagent_depth_edit: TextEdit,
    pub(crate) subagent_active_edit: TextEdit,
    pub(crate) subagent_model_sel: bool,
    pub(crate) web_url_edit: TextEdit,
    pub(crate) web_key_edit: TextEdit,
    pub(crate) web_max_uses_edit: TextEdit,
    pub(crate) sign_out_confirm: bool,
    pub(crate) perm_danger_confirm: bool,
    pub(crate) preset_expanded: Option<String>,
    pub(crate) status_notice: Option<String>,
    pub(crate) account_state: Option<AccountStateDto>,
}

impl SettingsUiState {
    pub(crate) fn new() -> Self {
        Self {
            selected_provider: "deepseek".to_string(),
            custom_api: "openai-completions".to_string(),
            plugins_subtab: "all".to_string(),
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub(crate) struct ShortcutsUiState {
    pub(crate) open: bool,
    pub(crate) search_edit: TextEdit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirPickerTarget {
    AddWorkspace,
    SetNewSessionCwd,
}

pub(crate) struct DirPickerUiState {
    pub(crate) open: bool,
    pub(crate) target: DirPickerTarget,
    pub(crate) listing: Option<DirPickerListing>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) selected_path: String,
    pub(crate) show_hidden: bool,
    pub(crate) editing_path: bool,
    pub(crate) path_edit: TextEdit,
    pub(crate) creating_folder: bool,
    pub(crate) new_folder_edit: TextEdit,
}

impl Default for DirPickerUiState {
    fn default() -> Self {
        Self {
            open: false,
            target: DirPickerTarget::AddWorkspace,
            listing: None,
            loading: false,
            error: None,
            selected_path: String::new(),
            show_hidden: false,
            editing_path: false,
            path_edit: TextEdit::default(),
            creating_folder: false,
            new_folder_edit: TextEdit::default(),
        }
    }
}

impl State {
    pub(crate) fn open_settings(&mut self, nav: &str) {
        self.settings_nav = nav.to_string();
        self.settings_open = true;
        self.settings_ui.status_notice = None;
        self.settings_ui.sign_out_confirm = false;
        self.settings_ui.perm_danger_confirm = false;
        self.settings_ui.loading = self.settings_ui.snapshot.is_none();
        self.send(Cmd::FetchSettings);
        self.send(Cmd::ListConfigurableProviders);
        self.send(Cmd::FetchAccountState);
        self.send(Cmd::FetchPluginsAll);
    }

    pub(crate) fn open_dir_picker(&mut self, target: DirPickerTarget) {
        self.dir_picker.open = true;
        self.dir_picker.target = target;
        self.dir_picker.loading = true;
        self.dir_picker.error = None;
        self.dir_picker.editing_path = false;
        self.dir_picker.creating_folder = false;
        self.dir_picker.new_folder_edit = TextEdit::default();
        let seed = if target == DirPickerTarget::SetNewSessionCwd {
            self.new_session_cwd.text.trim().to_string()
        } else {
            self.current_cwd()
        };
        let init_path = if !seed.is_empty() && std::path::Path::new(&seed).is_dir() {
            Some(seed)
        } else {
            None
        };
        self.send(Cmd::DirPickerList { path: init_path });
    }

    pub(crate) fn apply_theme_mode(&mut self, mode: &str) {
        self.theme_mode = mode.to_string();
        self.dark = match mode {
            "dark" => true,
            "light" => false,
            _ => detect_system_dark(),
        };
        save_settings(self);
    }

    pub(crate) fn apply_settings_snapshot(&mut self, snap: SettingsSnapshot) {
        if let Some(perm) = snap.namespaces.get("permission")
            && let Some(p) = perm.value.get("defaultPreset").and_then(Value::as_str)
            && !p.is_empty()
        {
            self.default_permission = p.to_string();
        }
        if let Some(ui_ns) = snap.namespaces.get("ui-settings")
            && let Some(u) = &ui_ns.user
            && let Some(en) = u.get("enabled").and_then(Value::as_bool)
        {
            self.developer_tools = en;
        }
        self.sync_form_drafts_from(&snap);
        let mut refs = vec!["web-search-deepseek".to_string()];
        for p in &self.settings_ui.configurable_providers {
            refs.push(format!("llm/{}", p.provider));
        }
        for ns in snap.namespaces.values() {
            for (path, _) in &ns.secrets {
                if let Some(k) = path.last()
                    && (k.contains("Key") || k.contains("key") || k.contains("Secret"))
                {
                    refs.push(format!("{}:{}", ns.ns, path.join(".")));
                }
            }
        }
        refs.sort();
        refs.dedup();
        self.settings_ui.snapshot = Some(snap);
        self.settings_ui.loading = false;
        self.settings_ui.error = None;
        self.sync_provider_drafts();
        self.send(Cmd::DescribeCredentials { refs });
    }

    pub(crate) fn apply_mutated_namespace(&mut self, view: SettingsNamespaceView) {
        let ns_name = view.ns.clone();
        if let Some(snap) = &mut self.settings_ui.snapshot {
            snap.namespaces.insert(ns_name, view);
        }
        if let Some(snap) = self.settings_ui.snapshot.clone() {
            self.sync_form_drafts_from(&snap);
            self.sync_provider_drafts();
        }
    }

    fn sync_form_drafts_from(&mut self, snap: &SettingsSnapshot) {
        let num_str = |ns: &str, keys: &[&str]| -> String {
            snap.namespaces
                .get(ns)
                .and_then(|v| {
                    keys.iter()
                        .find_map(|k| v.value.get(*k))
                        .and_then(|n| n.as_u64().map(|u| u.to_string()).or_else(|| n.as_str().map(str::to_string)))
                })
                .unwrap_or_default()
        };
        let timeout = num_str("bash-sandbox", &["timeoutMs"]);
        let timeout = if timeout.is_empty() { num_str("pwsh-sandbox", &["timeoutMs"]) } else { timeout };
        self.settings_ui.shell_timeout_edit = text_edit_from(&timeout);

        let max_out = num_str("bash-sandbox", &["maxOutputBytes"]);
        let max_out = if max_out.is_empty() { num_str("pwsh-sandbox", &["maxOutputBytes"]) } else { max_out };
        self.settings_ui.shell_max_out_edit = text_edit_from(&max_out);

        let max_par = num_str("agent-loop", &["maxParallelToolCalls", "maxParallel"]);
        self.settings_ui.loop_parallel_edit = text_edit_from(&max_par);

        let depth = num_str("subagent", &["maxDepth"]);
        self.settings_ui.subagent_depth_edit = text_edit_from(&depth);
        let active = num_str("subagent", &["maxActiveSubagents"]);
        self.settings_ui.subagent_active_edit = text_edit_from(&active);

        if let Some(sel) = snap.namespaces.get("subagent-model-selection-settings") {
            self.settings_ui.subagent_model_sel = sel.value.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        }

        if let Some(ws) = snap.namespaces.get("web-search-deepseek") {
            let url = ws.value.get("baseUrl").or_else(|| ws.value.get("endpoint")).and_then(Value::as_str).unwrap_or("");
            self.settings_ui.web_url_edit = text_edit_from(url);
            let mu = num_str("web-search-deepseek", &["maxUses"]);
            self.settings_ui.web_max_uses_edit = text_edit_from(&mu);
        }
    }

    pub(crate) fn sync_provider_drafts(&mut self) {
        let sel = if !self.settings_ui.selected_provider.is_empty() {
            self.settings_ui.selected_provider.clone()
        } else if let Some(first) = self.settings_ui.configurable_providers.first() {
            first.provider.clone()
        } else if let Some(cat) = &self.catalog
            && let Some(g) = cat.groups.first()
        {
            g.id.clone()
        } else {
            "deepseek".to_string()
        };
        self.settings_ui.selected_provider = sel.clone();

        let base_url = self
            .settings_ui
            .configurable_providers
            .iter()
            .find(|p| p.provider == sel)
            .and_then(|p| {
                let snap = self.settings_ui.snapshot.as_ref()?;
                let ns = snap.namespaces.get(&p.settings_ns)?;
                let mut cur = &ns.value;
                for seg in &p.settings_path {
                    cur = cur.get(seg)?;
                }
                cur.get("baseURL")
                    .or_else(|| cur.get("baseUrl"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        self.settings_ui.base_url_edit = text_edit_from(&base_url);
        self.settings_ui.api_key_edit = TextEdit::default();
        self.settings_ui.discovered_models.clear();
        self.settings_ui.discover_err = None;
    }

    fn mutate_host_setting(&mut self, ns: &str, ops: Value) {
        let rev = self
            .settings_ui
            .snapshot
            .as_ref()
            .and_then(|s| s.namespaces.get(ns))
            .map(|n| n.revision);
        self.send(Cmd::MutateSettings {
            ns: ns.to_string(),
            ops,
            expected_revision: rev,
        });
    }
}

pub(crate) fn resolve_dark_mode(theme_mode: &str, sys_dark: bool) -> bool {
    match theme_mode {
        "dark" => true,
        "light" => false,
        _ => sys_dark,
    }
}

fn chip_btn(
    key_s: String,
    label: String,
    active: bool,
    d: Dsw,
) -> El {
    row()
        .key(key_s)
        .role("button")
        .label(label.clone())
        .focusable(true)
        .h(26.0)
        .px(10.0)
        .gap(5.0)
        .radius(7.0)
        .center_y()
        .fill(if active { d.blue } else { d.layer_1 })
        .border(0.8, if active { d.blue } else { d.border_l2 })
        .hover_fill(if active { d.blue } else { d.hover })
        .child(
            text(label)
                .font(type_t11(if active { 600.0 } else { 400.0 }))
                .color(if active { d.inverted_fg } else { d.text }),
        )
}

fn toggle_switch(key_s: &str, aria: &str, on: bool, d: Dsw) -> El {
    let knob = el()
        .w(16.0)
        .h(16.0)
        .radius(8.0)
        .fill(Color::WHITE);
    let mut track = row()
        .key(key_s.to_string())
        .role("switch")
        .label(aria.to_string())
        .focusable(true)
        .w(36.0)
        .h(20.0)
        .px(2.0)
        .radius(10.0)
        .center_y()
        .fill(if on { d.blue } else { d.dimmed });
    if on {
        track = track.child(spacer()).child(knob);
    } else {
        track = track.child(knob).child(spacer());
    }
    track
}

fn setting_row(
    title: &str,
    desc: &str,
    ic: &'static rune::Icon,
    control: El,
    d: Dsw,
) -> El {
    let mut left = row().gap(8.0).grow(1.0).min_w(0.0).center_y().child(
        row()
            .w(28.0)
            .h(28.0)
            .radius(7.0)
            .center()
            .fill(d.module_platform)
            .child(icon(ic, 14.0).color(d.secondary)),
    );
    let mut text_col = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(title.to_string())
            .font(type_xs13(500.0))
            .color(d.text)
            .wrap(),
    );
    if !desc.is_empty() {
        text_col = text_col.child(
            text(desc.to_string())
                .font(type_t11(400.0))
                .color(d.tertiary)
                .wrap(),
        );
    }
    left = left.child(text_col);
    row()
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(12.0)
        .radius(10.0)
        .center_y()
        .fill(d.layer_1)
        .border(0.8, d.border_l1)
        .child(left)
        .child(control)
        .into()
}

fn preset_display(id: &str, name: &str) -> (String, String) {
    let zh_title = match id {
        "standard" => "标准模式",
        "ptc" => "PTC 模式",
        "minimal" => "极简模式",
        "cordis" => "创造模式",
        _ => {
            if !name.is_empty() {
                name
            } else {
                id
            }
        }
    };
    let zh_desc = match id {
        "standard" => "处理代码、文件和资料，适合大多数任务。Agent 会按需使用检索、编辑和终端等工具。",
        "ptc" => "包含标准模式的所有能力，更适合批量调用工具，并对结果进行筛选、整理、去重、统计或汇总的任务。",
        "minimal" => "Agent 仅使用终端工具完成任务，适合测试和对比其基础表现。",
        "cordis" => "用对话定制 DSH：让 Agent 编写插件，添加新功能或界面；也能组合工具和提示词，创建自己的模式。",
        _ => "",
    };
    (zh_title.to_string(), zh_desc.to_string())
}

fn render_account_section(s: &State, d: Dsw) -> El {
    let mut c = col().w_full().gap(12.0);
    c = c.child(text("账号与余额").font(type_s16(600.0)).color(d.text));

    let signed_in = !s.account_name.is_empty()
        || !s.account_contact.is_empty()
        || s.settings_ui
            .account_state
            .as_ref()
            .is_some_and(|st| st.status == "credential-stored");

    let st_opt = s.settings_ui.account_state.as_ref();
    let usage_url = st_opt.map(|x| x.usage_url.clone()).filter(|u| !u.is_empty()).unwrap_or_else(|| "https://platform.deepseek.com/usage".to_string());
    let top_up_url = st_opt.map(|x| x.top_up_url.clone()).filter(|u| !u.is_empty()).unwrap_or_else(|| "https://platform.deepseek.com/top_up".to_string());
    let bonus = st_opt.map(|x| x.bonus_balance.clone()).unwrap_or_default();

    if signed_in {
        let initial = s.account_name.chars().next().or_else(|| s.account_contact.chars().next()).unwrap_or('D').to_string();
        let name_str = if s.account_name.is_empty() { "已登录 DeepSeek 账号".to_string() } else { s.account_name.clone() };
        let bal_str = if s.account_balance.is_empty() { "前往开放平台查看".to_string() } else { format!("¥{}", s.account_balance) };
        let bonus_str = if bonus.is_empty() { "—".to_string() } else { format!("¥{bonus}") };

        c = c.child(
            col()
                .w_full()
                .px(14.0).py(14.0)
                .gap(12.0)
                .radius(12.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .child(
                    row()
                        .w_full()
                        .gap(12.0)
                        .center_y()
                        .child(
                            row()
                                .w(40.0)
                                .h(40.0)
                                .radius(20.0)
                                .center()
                                .fill(d.blue)
                                .child(text(initial).font(type_s16(600.0)).color(d.inverted_fg)),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(text(name_str).font(type_s14(600.0)).color(d.text))
                                .child(text(s.account_contact.clone()).font(type_xxs12(400.0)).color(d.secondary)),
                        )
                        .child(
                            row()
                                .h(24.0)
                                .px(8.0)
                                .radius(12.0)
                                .center()
                                .fill(d.success_bg)
                                .child(text("已登录 DeepSeek").font(type_t11(500.0)).color(d.success)),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(10.0)
                        .child(
                            col()
                                .grow(1.0)
                                .px(10.0).py(10.0)
                                .gap(4.0)
                                .radius(8.0)
                                .fill(d.module_platform)
                                .child(text("充值余额").font(type_t11(400.0)).color(d.tertiary))
                                .child(text(bal_str).font(type_s16(600.0)).color(d.text)),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .px(10.0).py(10.0)
                                .gap(4.0)
                                .radius(8.0)
                                .fill(d.module_platform)
                                .child(text("赠金余额").font(type_t11(400.0)).color(d.tertiary))
                                .child(text(bonus_str).font(type_s16(600.0)).color(d.text)),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .flex_wrap()
                        .child(
                            chip_btn("acc-usage-link".into(), "查询用量".into(), false, d)
                                .on_press(move |_s: &mut State| open_in_browser(&usage_url)),
                        )
                        .child(
                            chip_btn("acc-topup-link".into(), "充值".into(), true, d)
                                .on_press(move |_s: &mut State| open_in_browser(&top_up_url)),
                        )
                        .child(spacer())
                        .child(
                            row()
                                .key("acc-signout-btn")
                                .role("button")
                                .label("退出登录")
                                .focusable(true)
                                .h(28.0)
                                .px(10.0)
                                .gap(5.0)
                                .radius(7.0)
                                .center_y()
                                .border(0.8, d.border_l2)
                                .hover_fill(d.hover_danger)
                                .child(icon(&icons::POWER, 12.0).color(d.error))
                                .child(text("退出登录").font(type_t11(500.0)).color(d.error))
                                .on_press(|s: &mut State| s.settings_ui.sign_out_confirm = true),
                        ),
                ),
        );

        if s.settings_ui.sign_out_confirm {
            c = c.child(
                col()
                    .w_full()
                    .px(12.0).py(12.0)
                    .gap(8.0)
                    .radius(10.0)
                    .fill(d.warn_bg)
                    .border(0.8, d.warn.alpha(0.4))
                    .child(text("退出登录？").font(type_xs13(600.0)).color(d.text))
                    .child(
                        text("退出登录不会丢失任何数据；如果有进程正在使用此账号，退出登录将会打断执行。")
                            .font(type_t11(400.0))
                            .color(d.secondary)
                            .wrap(),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .child(spacer())
                            .child(
                                chip_btn("acc-signout-cancel".into(), "取消".into(), false, d)
                                    .on_press(|s: &mut State| s.settings_ui.sign_out_confirm = false),
                            )
                            .child(
                                row()
                                    .key("acc-signout-confirm")
                                    .role("button")
                                    .label("确认退出")
                                    .focusable(true)
                                    .h(26.0)
                                    .px(10.0)
                                    .radius(7.0)
                                    .center()
                                    .fill(d.error)
                                    .child(text("确认退出").font(type_t11(500.0)).color(Color::WHITE))
                                    .on_press(|s: &mut State| {
                                        s.settings_ui.sign_out_confirm = false;
                                        s.send(Cmd::AccountSignOut);
                                    }),
                            ),
                    ),
            );
        }
    } else {
        let mut login_card = col()
            .w_full()
            .px(16.0).py(16.0)
            .gap(10.0)
            .radius(12.0)
            .fill(d.layer_1)
            .border(0.8, d.border_l2)
            .child(text("当前未登录 DeepSeek Harness 账号").font(type_s14(600.0)).color(d.text))
            .child(
                text("登录 DeepSeek 账号，或前往「模型」页添加 API Key，即可开始使用。你的项目和文件保存在本地。")
                    .font(type_xxs12(400.0))
                    .color(d.secondary)
                    .wrap(),
            );

        if let Some(st) = st_opt
            && let Some(phase) = &st.attempt_phase
            && matches!(phase.as_str(), "initializing" | "waiting-browser" | "exchanging" | "committing")
        {
            let auth_url = st.authorize_url.clone().unwrap_or_default();
            let att_id = st.attempt_id.clone().unwrap_or_default();
            login_card = login_card.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .center_y()
                    .child(text("请在浏览器中完成登录…").font(type_xxs12(500.0)).color(d.blue))
                    .child(spacer())
                    .child(
                        chip_btn("acc-open-browser".into(), "打开浏览器".into(), true, d).on_press(move |_s: &mut State| {
                            if !auth_url.is_empty() {
                                open_in_browser(&auth_url);
                            }
                        }),
                    )
                    .child(
                        chip_btn("acc-cancel-signin".into(), "取消".into(), false, d).on_press(move |s: &mut State| {
                            if !att_id.is_empty() {
                                s.send(Cmd::AccountCancelSignIn { attempt_id: att_id.clone() });
                            }
                        }),
                    ),
            );
        } else {
            login_card = login_card.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(
                        chip_btn("acc-start-signin".into(), "登录 DeepSeek 账号".into(), true, d).on_press(|s: &mut State| {
                            let origin = s
                                .right_dock
                                .host_origin
                                .clone()
                                .unwrap_or_else(|| "http://127.0.0.1".to_string());
                            s.send(Cmd::AccountStartSignIn { callback_origin: origin });
                        }),
                    )
                    .child(
                        chip_btn("acc-goto-models".into(), "添加 API Key".into(), false, d).on_press(|s: &mut State| {
                            s.settings_nav = "模型".to_string();
                        }),
                    ),
            );
        }
        c = c.child(login_card);
    }
    c.into()
}

fn render_general_section(s: &State, d: Dsw) -> El {
    let mut c = col().w_full().gap(8.0);
    c = c.child(text("通用设置").font(type_s16(600.0)).color(d.text));

    // 1. 权限 (order -20)
    let mut perm_pills = row().gap(4.0).center_y();
    for (val, lbl) in [
        ("read-only", "仅可查看"),
        ("workspace-write", "工作区内修改"),
        ("danger-full-access", "完全权限"),
    ] {
        let on = s.default_permission == val;
        let v_owned = val.to_string();
        perm_pills = perm_pills.child(chip_btn(format!("set-perm-{val}"), lbl.into(), on, d).on_press(
            move |s: &mut State| {
                if v_owned == "danger-full-access" {
                    s.settings_ui.perm_danger_confirm = true;
                } else {
                    s.settings_ui.perm_danger_confirm = false;
                    s.default_permission = v_owned.clone();
                    s.mutate_host_setting(
                        "permission",
                        json!([{"op": "set", "path": ["defaultPreset"], "value": v_owned}]),
                    );
                    save_settings(s);
                }
            },
        ));
    }
    c = c.child(setting_row(
        "权限",
        "选择新会话的默认权限模式",
        &icons::SHIELD,
        perm_pills.into(),
        d,
    ));

    if s.settings_ui.perm_danger_confirm {
        c = c.child(
            col()
                .w_full()
                .px(12.0).py(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(d.warn_bg)
                .border(0.8, d.warn.alpha(0.45))
                .child(text("确认启用完全权限？").font(type_xs13(600.0)).color(d.warn_label))
                .child(
                    text("启用完全权限后，新会话将减少确认步骤，并且可以直接执行敏感操作、文件修改或外部命令。")
                        .font(type_t11(400.0))
                        .color(d.secondary)
                        .wrap(),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(spacer())
                        .child(
                            chip_btn("perm-default-cancel".into(), "取消".into(), false, d)
                                .on_press(|s: &mut State| s.settings_ui.perm_danger_confirm = false),
                        )
                        .child(
                            chip_btn("perm-default-ok".into(), "启用完全权限".into(), true, d).on_press(
                                |s: &mut State| {
                                    s.settings_ui.perm_danger_confirm = false;
                                    s.default_permission = "danger-full-access".to_string();
                                    s.mutate_host_setting(
                                        "permission",
                                        json!([{"op": "set", "path": ["defaultPreset"], "value": "danger-full-access"}]),
                                    );
                                    save_settings(s);
                                },
                            ),
                        ),
                ),
        );
    }

    // 2. 语言 (order 0)
    let lang_ctrl = row()
        .gap(4.0)
        .center_y()
        .child(
            chip_btn("set-lang-zh".into(), "中文".into(), s.locale == "zh", d).on_press(
                |s: &mut State| {
                    s.locale = "zh".to_string();
                    save_settings(s);
                },
            ),
        )
        .child(
            chip_btn("set-lang-en".into(), "English".into(), s.locale == "en", d).on_press(
                |s: &mut State| {
                    s.locale = "en".to_string();
                    s.settings_ui.status_notice = Some("当前原生界面以中文为主；已保存语言偏好".to_string());
                    save_settings(s);
                },
            ),
        );
    c = c.child(setting_row("语言", "界面显示语言", &icons::GLOBE, lang_ctrl.into(), d));

    // 3. 外观 (order 10)
    let mut theme_ctrl = row().gap(4.0).center_y();
    for (val, lbl) in [("light", "浅色"), ("dark", "深色"), ("system", "跟随系统")] {
        let on = s.theme_mode == val;
        let mode_s = val.to_string();
        theme_ctrl = theme_ctrl.child(
            chip_btn(format!("set-theme-{val}"), lbl.into(), on, d)
                .on_press(move |s: &mut State| s.apply_theme_mode(&mode_s)),
        );
    }
    c = c.child(setting_row("外观", "浅色、深色或跟随系统主题", &icons::LIGHT, theme_ctrl.into(), d));

    // 4. 字号大小 (order 11, 10..=22 px)
    let fs_ctrl = row()
        .gap(6.0)
        .center_y()
        .child(
            row()
                .key("set-font-dec")
                .role("button")
                .label("减小字号")
                .focusable(s.font_size > 10.0)
                .w(26.0)
                .h(26.0)
                .radius(6.0)
                .center()
                .fill(d.base)
                .border(0.8, d.border_l2)
                .hover_fill(d.hover)
                .child(text("−").font(type_s14(500.0)).color(if s.font_size > 10.0 { d.text } else { d.caption }))
                .on_press(|s: &mut State| {
                    s.font_size = (s.font_size - 1.0).clamp(10.0, 22.0);
                    save_settings(s);
                }),
        )
        .child(
            text(format!("{} px", s.font_size.round() as u32))
                .font(type_xs13(500.0))
                .color(d.text),
        )
        .child(
            row()
                .key("set-font-inc")
                .role("button")
                .label("增大字号")
                .focusable(s.font_size < 22.0)
                .w(26.0)
                .h(26.0)
                .radius(6.0)
                .center()
                .fill(d.base)
                .border(0.8, d.border_l2)
                .hover_fill(d.hover)
                .child(text("+").font(type_s14(500.0)).color(if s.font_size < 22.0 { d.text } else { d.caption }))
                .on_press(|s: &mut State| {
                    s.font_size = (s.font_size + 1.0).clamp(10.0, 22.0);
                    save_settings(s);
                }),
        );
    c = c.child(setting_row(
        "字号大小",
        "仅影响会话内容的字号（10–22 px）",
        &icons::SLIDERS_TWO,
        fs_ctrl.into(),
        d,
    ));

    // 5. 工作步骤展示 (order 12)
    let mut tr_ctrl = row().gap(4.0).flex_wrap().center_y();
    for (val, lbl) in [
        ("compact", "简洁"),
        ("standard", "标准"),
        ("detailed", "详细"),
        ("verbose", "完全展开"),
    ] {
        let on = s.transcript_view == val;
        let v_s = val.to_string();
        tr_ctrl = tr_ctrl.child(
            chip_btn(format!("set-transcript-{val}"), lbl.into(), on, d).on_press(
                move |s: &mut State| {
                    s.transcript_view = v_s.clone();
                    save_settings(s);
                },
            ),
        );
    }
    c = c.child(setting_row(
        "工作步骤展示",
        "选择希望看到多少工具调用细节",
        &icons::CHECKLIST,
        tr_ctrl.into(),
        d,
    ));

    // 6. 显示代码工作视图 (order 15)
    c = c.child(setting_row(
        "显示代码工作视图",
        "开启后，显示轨迹、本轮代码差异，可选择完整的 Agent 预设切换",
        &icons::INSPECT,
        toggle_switch("set-dev-tools", "显示代码工作视图", s.developer_tools, d)
            .on_press(|s: &mut State| {
                s.developer_tools = !s.developer_tools;
                let en = s.developer_tools;
                s.mutate_host_setting(
                    "ui-settings",
                    json!([{"op": "set", "path": ["enabled"], "value": en}]),
                );
                save_settings(s);
            })
            .into(),
        d,
    ));

    // 7. 快捷键 (order 16)
    c = c.child(setting_row(
        "快捷键",
        "查看和搜索当前可用的快捷键与输入操作",
        &icons::KEYBOARD,
        chip_btn("set-open-shortcuts".into(), "编辑快捷键".into(), false, d)
            .on_press(|s: &mut State| {
                s.shortcuts_ui.open = true;
            })
            .into(),
        d,
    ));

    // 8. 网页链接默认打开方式 (order 17)
    let link_ctrl = row()
        .gap(4.0)
        .center_y()
        .child(
            chip_btn("set-link-sidebar".into(), "应用内侧边栏".into(), s.link_opening == "sidebar", d)
                .on_press(|s: &mut State| {
                    s.link_opening = "sidebar".to_string();
                    save_settings(s);
                }),
        )
        .child(
            chip_btn("set-link-browser".into(), "默认浏览器".into(), s.link_opening != "sidebar", d)
                .on_press(|s: &mut State| {
                    s.link_opening = "browser".to_string();
                    save_settings(s);
                }),
        );
    c = c.child(setting_row(
        "网页链接默认打开方式",
        "对话中网页链接的打开位置",
        &icons::LINK,
        link_ctrl.into(),
        d,
    ));

    // 9. 繁忙时的发送行为 (order 20)
    let enter_ctrl = row()
        .gap(4.0)
        .center_y()
        .child(
            chip_btn("set-enter-queue".into(), "排队发送".into(), s.busy_enter_mode != "steer", d)
                .on_press(|s: &mut State| {
                    s.busy_enter_mode = "queue".to_string();
                    save_settings(s);
                }),
        )
        .child(
            chip_btn("set-enter-steer".into(), "插话发送".into(), s.busy_enter_mode == "steer", d)
                .on_press(|s: &mut State| {
                    s.busy_enter_mode = "steer".to_string();
                    save_settings(s);
                }),
        );
    c = c.child(setting_row(
        "繁忙时的发送行为",
        "智能体运行时 Enter 键和发送按钮的行为；Ctrl+Enter 使用另一行为",
        &icons::SEND,
        enter_ctrl.into(),
        d,
    ));

    // 10. 性能与用量 (order 30)
    let perf_ctrl = row()
        .gap(4.0)
        .center_y()
        .child(
            chip_btn("set-perf-compact".into(), "简洁".into(), s.performance_usage == "compact", d)
                .on_press(|s: &mut State| {
                    s.performance_usage = "compact".to_string();
                    save_settings(s);
                }),
        )
        .child(
            chip_btn("set-perf-detailed".into(), "详细".into(), s.performance_usage != "compact", d)
                .on_press(|s: &mut State| {
                    s.performance_usage = "detailed".to_string();
                    save_settings(s);
                }),
        );
    c = c.child(setting_row(
        "性能与用量",
        "选择底部统计栏性能与用量信息展示的详细程度",
        &icons::GAUGE,
        perf_ctrl.into(),
        d,
    ));

    // 11. Session Log 上传 (order 90)
    let session_log_on = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get("session-log-deepseek"))
        .and_then(|v| v.value.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    c = c.child(setting_row(
        "在使用官方模型 API 时上传 Session Log",
        "帮助改进 DeepSeek 模型与产品",
        &icons::DATABASE,
        toggle_switch("set-session-log", "上传 Session Log", session_log_on, d)
            .on_press(move |s: &mut State| {
                s.mutate_host_setting(
                    "session-log-deepseek",
                    json!([{"op": "set", "path": ["enabled"], "value": !session_log_on}]),
                );
            })
            .into(),
        d,
    ));

    // 12. 当前版本 + 打开配置文件 (order 100) + React 兼容层
    let has_doc = s.settings_ui.snapshot.as_ref().is_some_and(|sn| sn.has_document);
    let ver_ctrl = row()
        .gap(6.0)
        .center_y()
        .child(
            text(format!("{} · Rune", env!("CARGO_PKG_VERSION")))
                .font(type_t11(500.0))
                .color(d.secondary),
        )
        .child(
            chip_btn("set-open-doc".into(), "打开配置文件".into(), false, d)
                .on_press(move |s: &mut State| {
                    if has_doc || s.settings_ui.snapshot.is_none() {
                        s.send(Cmd::OpenSettingsDocument);
                    } else {
                        s.settings_ui.status_notice = Some("当前未挂载本地配置文件".to_string());
                    }
                }),
        );
    c = c.child(setting_row("当前版本", "DeepSeek Harness 原生客户端", &icons::INFO, ver_ctrl.into(), d));

    c.into()
}

fn render_models_section(s: &State, d: Dsw) -> El {
    let mut c = col().w_full().gap(10.0);
    c = c.child(
        row()
            .w_full()
            .center_y()
            .child(text("模型与提供商").font(type_s16(600.0)).color(d.text))
            .child(spacer())
            .child(
                chip_btn(
                    "models-custom-toggle".into(),
                    if s.settings_ui.custom_provider_open { "收起自定义" } else { "+ 自定义提供商" }.into(),
                    s.settings_ui.custom_provider_open,
                    d,
                )
                .on_press(|s: &mut State| {
                    s.settings_ui.custom_provider_open = !s.settings_ui.custom_provider_open;
                }),
            ),
    );

    if s.settings_ui.custom_provider_open {
        let mut api_row = row().gap(4.0).flex_wrap();
        for (aid, albl) in [
            ("openai-completions", "OpenAI Chat"),
            ("openai-responses", "OpenAI Responses"),
            ("anthropic-messages", "Anthropic"),
        ] {
            let on = s.settings_ui.custom_api == aid;
            let a_s = aid.to_string();
            api_row = api_row.child(chip_btn(format!("custom-api-{aid}"), albl.into(), on, d).on_press(
                move |s: &mut State| s.settings_ui.custom_api = a_s.clone(),
            ));
        }
        c = c.child(
            col()
                .w_full()
                .px(12.0).py(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .child(text("添加自定义模型提供商").font(type_xs13(600.0)).color(d.text))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            row()
                                .grow(1.0)
                                .h(28.0)
                                .px(8.0)
                                .radius(6.0)
                                .center_y()
                                .fill(d.base)
                                .border(0.8, d.border_l2)
                                .child(
                                    text_input(&s.settings_ui.custom_id_edit, type_xxs12(400.0))
                                        .key("custom-prov-id")
                                        .color(d.text)
                                        .placeholder("Provider ID（小写字母/数字/-）", d.caption)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .on_edit(|s: &mut State| &mut s.settings_ui.custom_id_edit),
                                ),
                        )
                        .child(
                            row()
                                .grow(1.0)
                                .h(28.0)
                                .px(8.0)
                                .radius(6.0)
                                .center_y()
                                .fill(d.base)
                                .border(0.8, d.border_l2)
                                .child(
                                    text_input(&s.settings_ui.custom_name_edit, type_xxs12(400.0))
                                        .key("custom-prov-name")
                                        .color(d.text)
                                        .placeholder("显示名称（可选）", d.caption)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .on_edit(|s: &mut State| &mut s.settings_ui.custom_name_edit),
                                ),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .h(28.0)
                        .px(8.0)
                        .radius(6.0)
                        .center_y()
                        .fill(d.base)
                        .border(0.8, d.border_l2)
                        .child(
                            text_input(&s.settings_ui.custom_url_edit, type_xxs12(400.0))
                                .key("custom-prov-url")
                                .color(d.text)
                                .placeholder("API 地址（https://gateway.example/v1）", d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.settings_ui.custom_url_edit),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .h(28.0)
                        .px(8.0)
                        .radius(6.0)
                        .center_y()
                        .fill(d.base)
                        .border(0.8, d.border_l2)
                        .child(
                            text_input(&s.settings_ui.custom_key_edit, type_xxs12(400.0))
                                .key("custom-prov-key")
                                .color(d.text)
                                .placeholder("API Key（留空表示使用其他鉴权）", d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.settings_ui.custom_key_edit),
                        ),
                )
                .child(api_row)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(spacer())
                        .child(
                            chip_btn("custom-prov-save".into(), "创建提供商".into(), true, d).on_press(
                                |s: &mut State| {
                                    let pid = s.settings_ui.custom_id_edit.text.trim().to_string();
                                    let url = s.settings_ui.custom_url_edit.text.trim().to_string();
                                    if pid.is_empty() || url.is_empty() {
                                        s.settings_ui.status_notice = Some("请填写 Provider ID 和 API 地址".to_string());
                                        return;
                                    }
                                    let disp = if s.settings_ui.custom_name_edit.text.trim().is_empty() {
                                        pid.clone()
                                    } else {
                                        s.settings_ui.custom_name_edit.text.trim().to_string()
                                    };
                                    let api = s.settings_ui.custom_api.clone();
                                    s.mutate_host_setting(
                                        "llm-custom",
                                        json!([{
                                            "op": "set",
                                            "path": ["providers", pid.clone()],
                                            "value": {"displayName": disp, "baseURL": url, "api": api}
                                        }]),
                                    );
                                    let key = s.settings_ui.custom_key_edit.text.trim().to_string();
                                    if !key.is_empty() {
                                        s.send(Cmd::SetCredential {
                                            cred_ref: format!("llm/{pid}"),
                                            value: key,
                                        });
                                    }
                                    s.settings_ui.custom_provider_open = false;
                                    s.settings_ui.selected_provider = pid;
                                    s.send(Cmd::ListConfigurableProviders);
                                },
                            ),
                        ),
                ),
        );
    }

    // Provider selector pills
    let mut prov_list: Vec<(String, String, String, Vec<String>, Option<String>)> = s
        .settings_ui
        .configurable_providers
        .iter()
        .map(|p| (p.provider.clone(), p.display_name.clone(), p.settings_ns.clone(), p.settings_path.clone(), p.error.clone()))
        .collect();
    if prov_list.is_empty()
        && let Some(cat) = &s.catalog
    {
        for g in &cat.groups {
            prov_list.push((g.id.clone(), g.name.clone(), format!("llm-{}", g.id), Vec::new(), None));
        }
    }

    let mut pills = row().w_full().gap(6.0).flex_wrap();
    for (pid, ptitle, _, _, err) in &prov_list {
        let on = s.settings_ui.selected_provider == *pid;
        let label = if err.is_some() { format!("{ptitle} ⚠") } else { ptitle.clone() };
        let pid_c = pid.clone();
        pills = pills.child(chip_btn(format!("mdl-prov-{pid}"), label, on, d).on_press(move |s: &mut State| {
            s.settings_ui.selected_provider = pid_c.clone();
            s.sync_provider_drafts();
        }));
    }
    c = c.child(pills);

    // Selected provider configuration card
    let sel = s.settings_ui.selected_provider.clone();
    let sel_meta = prov_list.into_iter().find(|(id, ..)| *id == sel);
    let (sel_ns, sel_path) = sel_meta
        .as_ref()
        .map(|(_, _, ns, path, _)| (ns.clone(), path.clone()))
        .unwrap_or_else(|| (format!("llm-{sel}"), Vec::new()));
    let cred_key = format!("llm/{sel}");
    let cred_stat = s.settings_ui.credentials.get(&cred_key);
    let key_configured = cred_stat.is_some_and(|st| st.configured);
    let default_badge = s.catalog.as_ref().and_then(|c| c.default_spec.clone()).unwrap_or_else(|| "—".to_string());

    let mut card = col()
        .w_full()
        .px(12.0).py(12.0)
        .gap(10.0)
        .radius(10.0)
        .fill(d.layer_1)
        .border(0.8, d.border_l2)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text(format!("提供商：{sel}")).font(type_s14(600.0)).color(d.text))
                .child(
                    row()
                        .h(20.0)
                        .px(7.0)
                        .radius(10.0)
                        .center()
                        .fill(if key_configured { d.success_bg } else { d.module_platform })
                        .child(
                            text(if key_configured { "API Key 已配置" } else { "未配置 API Key" })
                                .font(type_t11(500.0))
                                .color(if key_configured { d.success } else { d.secondary }),
                        ),
                )
                .child(spacer())
                .child(text(format!("全局默认：{default_badge}")).font(type_t11(400.0)).color(d.tertiary)),
        );

    let ns_url = sel_ns.clone();
    let path_url = sel_path.clone();
    let ns_disc = sel_ns.clone();
    let sel_disc = sel.clone();
    let cred_save = cred_key.clone();
    let cred_unset = cred_key.clone();

    card = card
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::KEY, 13.0).color(d.secondary))
                .child(
                    row()
                        .grow(1.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(6.0)
                        .center_y()
                        .fill(d.base)
                        .border(0.8, d.border_l2)
                        .child(
                            text_input(&s.settings_ui.api_key_edit, type_xxs12(400.0))
                                .key("mdl-apikey-input")
                                .color(d.text)
                                .placeholder(if key_configured { "输入新 API Key 覆盖" } else { "输入 API Key" }, d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.settings_ui.api_key_edit),
                        ),
                )
                .child(
                    chip_btn("mdl-apikey-save".into(), "保存密钥".into(), true, d).on_press(move |s: &mut State| {
                        let k = s.settings_ui.api_key_edit.text.trim().to_string();
                        if !k.is_empty() {
                            s.send(Cmd::SetCredential { cred_ref: cred_save.clone(), value: k });
                            s.settings_ui.api_key_edit = TextEdit::default();
                        }
                    }),
                )
                .child(
                    chip_btn("mdl-apikey-clear".into(), "清除".into(), false, d).on_press(move |s: &mut State| {
                        s.send(Cmd::UnsetCredential { cred_ref: cred_unset.clone() });
                    }),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::LINK, 13.0).color(d.secondary))
                .child(
                    row()
                        .grow(1.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(6.0)
                        .center_y()
                        .fill(d.base)
                        .border(0.8, d.border_l2)
                        .child(
                            text_input(&s.settings_ui.base_url_edit, type_xxs12(400.0))
                                .key("mdl-baseurl-input")
                                .color(d.text)
                                .placeholder("API 地址（留空使用提供商默认）", d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.settings_ui.base_url_edit),
                        ),
                )
                .child(
                    chip_btn("mdl-baseurl-save".into(), "保存地址".into(), false, d).on_press(move |s: &mut State| {
                        let mut full_path = path_url.clone();
                        full_path.push("baseURL".to_string());
                        let url = s.settings_ui.base_url_edit.text.trim().to_string();
                        let ops = if url.is_empty() {
                            json!([{"op": "unset", "path": full_path}])
                        } else {
                            json!([{"op": "set", "path": full_path, "value": url}])
                        };
                        s.mutate_host_setting(&ns_url, ops);
                    }),
                )
                .child(
                    chip_btn(
                        "mdl-discover-btn".into(),
                        if s.settings_ui.discovering { "获取中…" } else { "获取可用模型" }.into(),
                        false,
                        d,
                    )
                    .on_press(move |s: &mut State| {
                        s.settings_ui.discovering = true;
                        s.settings_ui.discover_err = None;
                        let url = s.settings_ui.base_url_edit.text.trim().to_string();
                        let key = s.settings_ui.api_key_edit.text.trim().to_string();
                        s.send(Cmd::DiscoverModels {
                            settings_ns: ns_disc.clone(),
                            provider: Some(sel_disc.clone()),
                            base_url: if url.is_empty() { None } else { Some(url) },
                            api: None,
                            api_key: if key.is_empty() { None } else { Some(key) },
                        });
                    }),
                ),
        );

    if let Some(err) = &s.settings_ui.discover_err {
        card = card.child(text(err.clone()).font(type_t11(400.0)).color(d.error).wrap());
    }
    if !s.settings_ui.discovered_models.is_empty() {
        let mut disc_box = col().w_full().gap(4.0).pt(4.0);
        disc_box = disc_box.child(
            text(format!("远端发现 {} 个模型：", s.settings_ui.discovered_models.len()))
                .font(type_t11(500.0))
                .color(d.blue),
        );
        for dm in &s.settings_ui.discovered_models {
            let mut specs = Vec::new();
            if let Some(cw) = dm.context_window {
                specs.push(format!("{}K ctx", cw / 1000));
            }
            if !dm.input_modalities.is_empty() {
                specs.push(dm.input_modalities.join("+"));
            }
            disc_box = disc_box.child(
                row()
                    .w_full()
                    .px(8.0)
                    .py(5.0)
                    .gap(8.0)
                    .radius(6.0)
                    .fill(d.module_platform)
                    .child(text(dm.name.clone().unwrap_or_else(|| dm.id.clone())).font(type_xxs12(500.0)).color(d.text))
                    .child(text(dm.id.clone()).font(type_t11(400.0)).color(d.tertiary).truncate().grow(1.0).min_w(0.0))
                    .child(text(specs.join(" · ")).font(type_t11(400.0)).color(d.secondary)),
            );
        }
        card = card.child(disc_box);
    }

    // Current model catalog models under this provider
    if let Some(cat) = &s.catalog
        && let Some(g) = cat.groups.iter().find(|g| g.id == sel)
    {
        let mut ml = col().w_full().gap(4.0).pt(4.0);
        ml = ml.child(
            text(format!("目录内模型（{}）", g.models.len()))
                .font(type_t11(500.0))
                .color(d.tertiary),
        );
        for m in &g.models {
            let eff_cnt = m.efforts.len();
            ml = ml.child(
                row()
                    .w_full()
                    .h(28.0)
                    .px(8.0)
                    .gap(8.0)
                    .radius(6.0)
                    .center_y()
                    .fill(d.base)
                    .child(
                        text(if m.name.is_empty() { m.id.clone() } else { m.name.clone() })
                            .font(type_xxs12(500.0))
                            .color(d.text),
                    )
                    .child(text(m.id.clone()).font(mono_style(11.0, 14.0)).color(d.tertiary))
                    .child(spacer())
                    .child(
                        text(if eff_cnt > 0 { format!("{eff_cnt} 档推理") } else { String::new() })
                            .font(type_t11(400.0))
                            .color(d.secondary),
                    ),
            );
        }
        card = card.child(ml);
    }
    c = c.child(card);
    c.into()
}

fn phase_zh(phase: Option<&str>) -> (&'static str, bool) {
    match phase {
        Some("active") => ("运行中", true),
        Some("loading") => ("加载中", false),
        Some("pending") => ("等待依赖", false),
        Some("failed") => ("启动失败", false),
        Some("unloading") => ("卸载中", false),
        _ => ("未运行", false),
    }
}

fn render_plugins_settings_section(s: &State, d: Dsw) -> El {
    let mut c = col().w_full().gap(10.0);
    let sub = if s.settings_ui.plugins_subtab.is_empty() {
        "all"
    } else {
        s.settings_ui.plugins_subtab.as_str()
    };
    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(text("内置插件").font(type_s16(600.0)).color(d.text))
            .child(spacer())
            .child(
                chip_btn("plugset-tab-all".into(), "全部插件".into(), sub == "all", d)
                    .on_press(|s: &mut State| s.settings_ui.plugins_subtab = "all".to_string()),
            )
            .child(
                chip_btn("plugset-tab-cfg".into(), "高级插件配置".into(), sub == "config", d)
                    .on_press(|s: &mut State| s.settings_ui.plugins_subtab = "config".to_string()),
            ),
    );

    if sub == "config" {
        let num_val = |txt: &str| -> Value {
            txt.trim().parse::<u64>().map(Value::from).unwrap_or(Value::Null)
        };
        // 1. 终端限制
        c = c.child(
            col()
                .w_full()
                .px(12.0).py(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .child(text("终端沙箱（Shell）").font(type_xs13(600.0)).color(d.text))
                .child(text("限制单条命令最长执行时间与单流输出上限。").font(type_t11(400.0)).color(d.tertiary))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text("命令超时 (ms)").font(type_t11(500.0)).color(d.secondary).w(110.0))
                        .child(
                            row().grow(1.0).h(26.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                                text_input(&s.settings_ui.shell_timeout_edit, type_xxs12(400.0))
                                    .key("cfg-shell-timeout")
                                    .color(d.text)
                                    .placeholder("默认 120000", d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(|s: &mut State| &mut s.settings_ui.shell_timeout_edit),
                            ),
                        )
                        .child(text("输出上限 (bytes)").font(type_t11(500.0)).color(d.secondary).w(110.0))
                        .child(
                            row().grow(1.0).h(26.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                                text_input(&s.settings_ui.shell_max_out_edit, type_xxs12(400.0))
                                    .key("cfg-shell-maxout")
                                    .color(d.text)
                                    .placeholder("默认字节上限", d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(|s: &mut State| &mut s.settings_ui.shell_max_out_edit),
                            ),
                        )
                        .child(
                            chip_btn("cfg-shell-save".into(), "保存".into(), true, d).on_press(move |s: &mut State| {
                                let t_v = num_val(&s.settings_ui.shell_timeout_edit.text);
                                let o_v = num_val(&s.settings_ui.shell_max_out_edit.text);
                                let mut ops = Vec::new();
                                if t_v.is_null() {
                                    ops.push(json!({"op": "unset", "path": ["timeoutMs"]}));
                                } else {
                                    ops.push(json!({"op": "set", "path": ["timeoutMs"], "value": t_v}));
                                }
                                if o_v.is_null() {
                                    ops.push(json!({"op": "unset", "path": ["maxOutputBytes"]}));
                                } else {
                                    ops.push(json!({"op": "set", "path": ["maxOutputBytes"], "value": o_v}));
                                }
                                s.mutate_host_setting("pwsh-sandbox", Value::Array(ops));
                            }),
                        ),
                ),
        );

        // 2. Agent 循环
        c = c.child(
            col()
                .w_full()
                .px(12.0).py(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .child(text("Agent 循环").font(type_xs13(600.0)).color(d.text))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text("并行工具调用数").font(type_t11(500.0)).color(d.secondary).w(110.0))
                        .child(
                            row().grow(1.0).h(26.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                                text_input(&s.settings_ui.loop_parallel_edit, type_xxs12(400.0))
                                    .key("cfg-loop-par")
                                    .color(d.text)
                                    .placeholder("同一步内最多并行数（留空默认）", d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(|s: &mut State| &mut s.settings_ui.loop_parallel_edit),
                            ),
                        )
                        .child(
                            chip_btn("cfg-loop-save".into(), "保存".into(), true, d).on_press(move |s: &mut State| {
                                let v = num_val(&s.settings_ui.loop_parallel_edit.text);
                                let ops = if v.is_null() {
                                    json!([{"op": "unset", "path": ["maxParallelToolCalls"]}])
                                } else {
                                    json!([{"op": "set", "path": ["maxParallelToolCalls"], "value": v}])
                                };
                                s.mutate_host_setting("agent-loop", ops);
                            }),
                        ),
                ),
        );

        // 3. 子智能体限额
        c = c.child(
            col()
                .w_full()
                .px(12.0).py(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .child(text("子智能体（Subagent）").font(type_xs13(600.0)).color(d.text))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text("最大深度").font(type_t11(500.0)).color(d.secondary))
                        .child(
                            row().w(80.0).h(26.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                                text_input(&s.settings_ui.subagent_depth_edit, type_xxs12(400.0))
                                    .key("cfg-sub-depth")
                                    .color(d.text)
                                    .placeholder("1", d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(|s: &mut State| &mut s.settings_ui.subagent_depth_edit),
                            ),
                        )
                        .child(text("并行上限").font(type_t11(500.0)).color(d.secondary))
                        .child(
                            row().w(80.0).h(26.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                                text_input(&s.settings_ui.subagent_active_edit, type_xxs12(400.0))
                                    .key("cfg-sub-active")
                                    .color(d.text)
                                    .placeholder("8", d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(|s: &mut State| &mut s.settings_ui.subagent_active_edit),
                            ),
                        )
                        .child(spacer())
                        .child(
                            chip_btn("cfg-sub-save".into(), "保存".into(), true, d).on_press(move |s: &mut State| {
                                let dv = num_val(&s.settings_ui.subagent_depth_edit.text);
                                let av = num_val(&s.settings_ui.subagent_active_edit.text);
                                let mut ops = Vec::new();
                                if dv.is_null() {
                                    ops.push(json!({"op": "unset", "path": ["maxDepth"]}));
                                } else {
                                    ops.push(json!({"op": "set", "path": ["maxDepth"], "value": dv}));
                                }
                                if av.is_null() {
                                    ops.push(json!({"op": "unset", "path": ["maxActiveSubagents"]}));
                                } else {
                                    ops.push(json!({"op": "set", "path": ["maxActiveSubagents"], "value": av}));
                                }
                                s.mutate_host_setting("subagent", Value::Array(ops));
                            }),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text("允许 Agent 为子智能体选择模型").font(type_xxs12(400.0)).color(d.secondary))
                        .child(spacer())
                        .child(
                            toggle_switch("cfg-sub-modsel", "允许子智能体选模型", s.settings_ui.subagent_model_sel, d)
                                .on_press(|s: &mut State| {
                                    s.settings_ui.subagent_model_sel = !s.settings_ui.subagent_model_sel;
                                    let on = s.settings_ui.subagent_model_sel;
                                    s.mutate_host_setting(
                                        "subagent-model-selection-settings",
                                        json!([{"op": "set", "path": ["enabled"], "value": on}]),
                                    );
                                }),
                        ),
                ),
        );

        // 4. 联网搜索
        let ws_key_set = s.settings_ui.credentials.get("web-search-deepseek").is_some_and(|x| x.configured);
        c = c.child(
            col()
                .w_full()
                .px(12.0).py(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(text("联网搜索（Web Search）").font(type_xs13(600.0)).color(d.text))
                        .child(spacer())
                        .child(
                            text(if ws_key_set { "搜索密钥已配置" } else { "默认无需单独密钥" })
                                .font(type_t11(400.0))
                                .color(if ws_key_set { d.success } else { d.tertiary }),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            row().grow(1.0).h(26.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                                text_input(&s.settings_ui.web_url_edit, type_xxs12(400.0))
                                    .key("cfg-web-url")
                                    .color(d.text)
                                    .placeholder("接口地址（留空使用提供方默认）", d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(|s: &mut State| &mut s.settings_ui.web_url_edit),
                            ),
                        )
                        .child(
                            row().w(90.0).h(26.0).px(8.0).radius(6.0).center_y().fill(d.base).border(0.8, d.border_l2).child(
                                text_input(&s.settings_ui.web_max_uses_edit, type_xxs12(400.0))
                                    .key("cfg-web-max")
                                    .color(d.text)
                                    .placeholder("最多搜索次", d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(|s: &mut State| &mut s.settings_ui.web_max_uses_edit),
                            ),
                        )
                        .child(
                            chip_btn("cfg-web-save".into(), "保存".into(), true, d).on_press(move |s: &mut State| {
                                let url = s.settings_ui.web_url_edit.text.trim().to_string();
                                let mu = num_val(&s.settings_ui.web_max_uses_edit.text);
                                let mut ops = Vec::new();
                                if url.is_empty() {
                                    ops.push(json!({"op": "unset", "path": ["baseUrl"]}));
                                } else {
                                    ops.push(json!({"op": "set", "path": ["baseUrl"], "value": url}));
                                }
                                if !mu.is_null() {
                                    ops.push(json!({"op": "set", "path": ["maxUses"], "value": mu}));
                                }
                                s.mutate_host_setting("web-search-deepseek", Value::Array(ops));
                                let key = s.settings_ui.web_key_edit.text.trim().to_string();
                                if !key.is_empty() {
                                    s.send(Cmd::SetCredential { cred_ref: "web-search-deepseek".into(), value: key });
                                    s.settings_ui.web_key_edit = TextEdit::default();
                                }
                            }),
                        ),
                ),
        );
        return c.into();
    }

    // "全部插件" (pluginInventory/list)
    let q = s.settings_ui.inventory_search_edit.text.trim().to_lowercase();
    c = c.child(
        row()
            .w_full()
            .h(30.0)
            .px(10.0)
            .gap(8.0)
            .radius(8.0)
            .center_y()
            .fill(d.layer_1)
            .border(0.8, d.border_l2)
            .child(icon(&icons::SEARCH, 13.0).color(d.tertiary))
            .child(
                text_input(&s.settings_ui.inventory_search_edit, type_xxs12(400.0))
                    .key("plug-inv-search")
                    .color(d.text)
                    .placeholder("搜索内置插件", d.caption)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut State| &mut s.settings_ui.inventory_search_edit),
            ),
    );

    if let Some(inv) = &s.plugins_ui.inventory {
        if !inv.agent_presets.is_empty() {
            let cur_pid = if s.settings_ui.inventory_preset_id.is_empty() {
                inv.agent_presets.first().map(|p| p.id.clone()).unwrap_or_default()
            } else {
                s.settings_ui.inventory_preset_id.clone()
            };
            let mut prows = row().w_full().gap(6.0).flex_wrap().center_y();
            prows = prows.child(text("会话插件预设：").font(type_t11(500.0)).color(d.secondary));
            for p in &inv.agent_presets {
                let on = p.id == cur_pid;
                let lbl = if p.is_default { format!("{}（默认）", p.name) } else { p.name.clone() };
                let pid = p.id.clone();
                prows = prows.child(chip_btn(format!("inv-preset-{pid}"), lbl, on, d).on_press(
                    move |s: &mut State| s.settings_ui.inventory_preset_id = pid.clone(),
                ));
            }
            c = c.child(prows);

            if let Some(preset) = inv.agent_presets.iter().find(|p| p.id == cur_pid) {
                for r in &preset.rows {
                    let hay = format!("{} {} {}", r.title, r.module_name, r.description).to_lowercase();
                    if !q.is_empty() && !hay.contains(&q) {
                        continue;
                    }
                    let (p_txt, active) = phase_zh(r.fiber_phase.as_deref());
                    let title = if r.title.is_empty() { r.module_name.clone() } else { r.title.clone() };
                    c = c.child(
                        row()
                            .w_full()
                            .px(10.0)
                            .py(7.0)
                            .gap(8.0)
                            .radius(8.0)
                            .center_y()
                            .fill(d.layer_1)
                            .border(0.8, d.border_l1)
                            .child(el().w(6.0).h(6.0).radius(3.0).fill(if active { d.success } else { d.idle }))
                            .child(
                                col()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .gap(2.0)
                                    .child(text(title).font(type_xxs12(500.0)).color(d.text))
                                    .child(text(r.module_name.clone()).font(mono_style(10.5, 13.0)).color(d.tertiary).truncate()),
                            )
                            .child(text(p_txt).font(type_t11(500.0)).color(if active { d.success } else { d.secondary })),
                    );
                }
            }
        }

        let matched_global: Vec<_> = inv
            .entries
            .iter()
            .filter(|e| {
                q.is_empty()
                    || e.title.to_lowercase().contains(&q)
                    || e.module_name.to_lowercase().contains(&q)
                    || e.description.to_lowercase().contains(&q)
            })
            .collect();
        c = c.child(
            text(format!("全局插件（{}）", matched_global.len()))
                .font(type_xs13(600.0))
                .color(d.text)
                .pt(4.0),
        );
        for e in matched_global.into_iter().take(60) {
            let (p_txt, active) = phase_zh(e.fiber_phase.as_deref());
            let title = if e.title.is_empty() { e.module_name.clone() } else { e.title.clone() };
            c = c.child(
                row()
                    .w_full()
                    .px(10.0)
                    .py(7.0)
                    .gap(8.0)
                    .radius(8.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.8, d.border_l1)
                    .child(el().w(6.0).h(6.0).radius(3.0).fill(if active { d.success } else { d.idle }))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(title).font(type_xxs12(500.0)).color(d.text))
                            .child(text(e.module_name.clone()).font(mono_style(10.5, 13.0)).color(d.tertiary).truncate()),
                    )
                    .child(
                        text(if e.enabled { p_txt } else { "已停用" })
                            .font(type_t11(500.0))
                            .color(if !e.enabled { d.caption } else if active { d.success } else { d.secondary }),
                    ),
            );
        }
    } else {
        c = c.child(text("正在加载内置插件目录…").font(type_xxs12(400.0)).color(d.tertiary));
    }
    c.into()
}

fn render_agent_presets_section(s: &State, d: Dsw) -> El {
    let mut c = col().w_full().gap(10.0);
    c = c.child(text("Agent 预设").font(type_s16(600.0)).color(d.text));
    c = c.child(
        text("选择 Agent 的工具和工作方式。日常任务用「标准模式」，扩展 DSH 的能力用「创造模式」。")
            .font(type_xxs12(400.0))
            .color(d.secondary)
            .wrap(),
    );

    if s.agent_presets.is_empty() {
        c = c.child(text("正在加载 Agent 预设…").font(type_xxs12(400.0)).color(d.tertiary));
    } else {
        let host_def = s
            .settings_ui
            .snapshot
            .as_ref()
            .and_then(|sn| sn.namespaces.get("agent-preset-registry"))
            .and_then(|v| v.value.get("selectedDefault"))
            .and_then(Value::as_str)
            .map(str::to_string);

        for (id, raw_name, raw_desc, is_default) in &s.agent_presets {
            let (zh_name, zh_desc) = preset_display(id, raw_name);
            let desc = if !zh_desc.is_empty() { zh_desc } else { raw_desc.clone() };
            let effective_def = host_def.as_deref().map(|h| h == id).unwrap_or(*is_default);
            let expanded = s.settings_ui.preset_expanded.as_deref() == Some(id.as_str());
            let id_def = id.clone();
            let id_exp = id.clone();
            let mut card = col()
                .w_full()
                .px(12.0).py(12.0)
                .gap(6.0)
                .radius(10.0)
                .fill(d.layer_1)
                .border(0.8, if effective_def { d.blue } else { d.border_l2 })
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&icons::AGENT_PRESET, 14.0).color(if effective_def { d.blue } else { d.secondary }))
                        .child(text(zh_name).font(type_s14(600.0)).color(d.text))
                        .child(
                            text(id.clone())
                                .font(mono_style(11.0, 14.0))
                                .color(d.tertiary),
                        )
                        .child(spacer())
                        .child(if effective_def {
                            row()
                                .h(22.0)
                                .px(8.0)
                                .radius(11.0)
                                .center()
                                .fill(d.blue_bg)
                                .child(text("新任务默认").font(type_t11(500.0)).color(d.blue))
                                .into()
                        } else {
                            chip_btn(format!("preset-def-{id}"), "设为新任务默认".into(), false, d)
                                .on_press(move |s: &mut State| {
                                    let rev = s
                                        .settings_ui
                                        .snapshot
                                        .as_ref()
                                        .and_then(|sn| sn.namespaces.get("agent-preset-registry"))
                                        .map(|n| n.revision);
                                    s.send(Cmd::UpdateSettings {
                                        ns: "agent-preset-registry".to_string(),
                                        patch: json!({"selectedDefault": id_def}),
                                        expected_revision: rev,
                                    });
                                })
                                .into()
                        })
                        .child(
                            chip_btn(
                                format!("preset-view-{id}"),
                                if expanded { "收起配置" } else { "查看配置" }.into(),
                                expanded,
                                d,
                            )
                            .on_press(move |s: &mut State| {
                                s.settings_ui.preset_expanded = if s.settings_ui.preset_expanded.as_deref() == Some(id_exp.as_str()) {
                                    None
                                } else {
                                    Some(id_exp.clone())
                                };
                            }),
                        ),
                );
            if !desc.is_empty() {
                card = card.child(text(desc).font(type_xxs12(400.0)).color(d.secondary).wrap());
            }
            if expanded {
                let raw = if raw_desc.is_empty() { "暂无更多配置描述。".to_string() } else { raw_desc.clone() };
                card = card.child(
                    col()
                        .w_full()
                        .px(8.0).py(8.0)
                        .radius(6.0)
                        .fill(d.module_platform)
                        .child(text(raw).font(mono_style(11.5, 16.0)).color(d.secondary).wrap().selectable(true)),
                );
            }
            c = c.child(card);
        }
    }

    c = c.child(
        row()
            .w_full()
            .pt(4.0)
            .child(
                chip_btn("preset-creator-draft".into(), "让 Agent 帮我创建预设模式".into(), false, d)
                    .on_press(|s: &mut State| {
                        s.settings_open = false;
                        s.input = text_edit_from("请帮我创建一个新的自定义 Agent 预设模式：");
                    }),
            ),
    );
    c.into()
}

fn render_compat_footer(s: &State, d: Dsw) -> El {
    let can_open = s.compat_enabled && s.web_url.is_some();
    let hint = if s.compat_enabled {
        "按需在系统浏览器打开官方 Web GUI 渲染 React 插件（未启动时零内存占用）"
    } else {
        "已关闭——按需在浏览器打开官方 Web GUI 渲染 React 插件（关闭时相关插件可能报错）"
    };
    let compat_ctrl = row()
        .gap(8.0)
        .center_y()
        .child(
            toggle_switch("compat-toggle", "切换 React 兼容层", s.compat_enabled, d).on_press(
                |s: &mut State| {
                    s.compat_enabled = !s.compat_enabled;
                    save_settings(s);
                },
            ),
        )
        .child(
            chip_btn("compat-open".into(), "在浏览器中打开".into(), can_open, d).on_press(
                |s: &mut State| {
                    if s.compat_enabled
                        && let Some(url) = s.web_url.clone()
                    {
                        s.compat_opened_once = true;
                        open_in_browser(&url);
                    }
                },
            ),
        );
    row()
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.8, 0.0, 0.0, 0.0], d.border_l1)
        .child(
            row()
                .w(28.0)
                .h(28.0)
                .radius(7.0)
                .center()
                .fill(d.module_platform)
                .child(icon(&icons::PLUGIN_PINWHEEL, 14.0).color(d.secondary)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text("React 兼容层（Web GUI 表面）").font(type_xs13(500.0)).color(d.text))
                .child(text(hint).font(type_t11(400.0)).color(d.tertiary).wrap()),
        )
        .child(compat_ctrl)
        .into()
}

pub(crate) fn settings_dialog(s: &State, layers: &mut Vec<El>) {
    let kit = dsw_kit(s.dark);
    if !s.settings_open {
        Dialog::new("settings-dialog", "设置").open(false).build(&kit, layers);
        return;
    }
    let d = dsw(s.dark);

    let nav_items: [(&str, &str, &'static rune::Icon); 5] = [
        ("account", "账号与余额", &icons::USER),
        ("general", "通用设置", &icons::SETTINGS_REGULAR),
        ("models", "模型", &icons::SPARKLE),
        ("plugins", "内置插件", &icons::PLUGIN_PINWHEEL),
        ("presets", "Agent 预设", &icons::AGENT_PRESET),
    ];

    let mut nav_col = col().w(168.0).h_full().gap(3.0).py(4.0);
    for (id, lbl, ic) in nav_items {
        let on = s.settings_nav == lbl;
        let lbl_owned = lbl.to_string();
        nav_col = nav_col.child(
            row()
                .key(format!("snav-{id}"))
                .role("button")
                .label(lbl)
                .focusable(true)
                .w_full()
                .h(34.0)
                .px(10.0)
                .gap(8.0)
                .radius(8.0)
                .center_y()
                .fill(if on { d.hover } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .child(icon(ic, 14.0).color(if on { d.blue } else { d.secondary }))
                .child(
                    text(lbl)
                        .font(type_xs13(if on { 600.0 } else { 400.0 }))
                        .color(if on { d.text } else { d.secondary }),
                )
                .on_press(move |s: &mut State| {
                    s.settings_nav = lbl_owned.clone();
                    s.settings_ui.status_notice = None;
                }),
        );
    }

    let mut content_inner = col().w_full().gap(10.0).px(14.0).py(6.0);
    if let Some(msg) = &s.settings_ui.status_notice {
        content_inner = content_inner.child(
            row()
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(6.0)
                .radius(8.0)
                .center_y()
                .fill(d.blue_bg)
                .child(icon(&icons::INFO, 13.0).color(d.blue))
                .child(text(msg.clone()).font(type_t11(500.0)).color(d.text).grow(1.0).wrap())
                .child(
                    row()
                        .key("settings-notice-close")
                        .role("button")
                        .label("关闭提示")
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 10.0).color(d.secondary))
                        .on_press(|s: &mut State| s.settings_ui.status_notice = None),
                ),
        );
    }

    let section_el: El = match s.settings_nav.as_str() {
        "账号与余额" => render_account_section(s, d),
        "模型" => render_models_section(s, d),
        "内置插件" => render_plugins_settings_section(s, d),
        "Agent 预设" => render_agent_presets_section(s, d),
        _ => render_general_section(s, d),
    };
    content_inner = content_inner.child(section_el);

    let mut right_pane = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(content_inner),
        );
    if s.settings_nav == "通用设置" {
        right_pane = right_pane.child(render_compat_footer(s, d));
    }

    let shell = row()
        .w_full()
        .h(520.0)
        .pb(12.0)
        .gap(12.0)
        .child(nav_col)
        .child(el().w(1.0).h_full().fill(d.border_l2))
        .child(right_pane);

    Dialog::new("settings-dialog", "设置")
        .open(true)
        .fit()
        .width(840.0)
        .close_label("关闭设置")
        .on_close(|s: &mut State| s.settings_open = false)
        .child(shell)
        .build(&kit, layers);
}

pub(crate) fn shortcuts_dialog(s: &State, layers: &mut Vec<El>) {
    let kit = dsw_kit(s.dark);
    if !s.shortcuts_ui.open {
        Dialog::new("shortcuts-dialog", "快捷键").open(false).build(&kit, layers);
        return;
    }
    let d = dsw(s.dark);
    let q = s.shortcuts_ui.search_edit.text.trim().to_lowercase();

    let groups: [(&str, &[(&str, &[&str])]); 4] = [
        (
            "应用操作",
            &[
                ("新建会话", &["Ctrl", "N"]),
                ("搜索会话", &["Ctrl", "K"]),
                ("切换左侧栏", &["Ctrl", "B"]),
                ("切换右侧栏", &["Ctrl", "Shift", "B"]),
                ("在资源管理器打开", &["Ctrl", "Alt", "O"]),
                ("添加工作区", &["Ctrl", "O"]),
                ("打开工作区文件", &["Ctrl", "P"]),
                ("新建终端标签", &["Ctrl", "`"]),
                ("新建浏览器标签", &["Ctrl", "T"]),
                ("分栏预览右侧栏", &["Ctrl", "\\"]),
                ("右侧栏全屏", &["Ctrl", "Alt", "Enter"]),
                ("刷新右侧标签页", &["Ctrl", "R"]),
                ("关闭右侧标签页", &["Ctrl", "W"]),
                ("打开设置", &["Ctrl", ","]),
                ("快捷键速查", &["Ctrl", "/"]),
            ],
        ),
        (
            "消息输入",
            &[
                ("发送消息", &["Enter"]),
                ("换行", &["Shift", "Enter"]),
                ("使用互补的 Queue / Steer 方式", &["Ctrl", "Enter"]),
                ("打开命令菜单", &["/"]),
                ("打开引用菜单", &["@"]),
                ("调出上一条输入历史", &["↑"]),
            ],
        ),
        (
            "菜单与弹层",
            &[
                ("移动菜单选择", &["↑", "↓"]),
                ("选择菜单项", &["Enter"]),
                ("关闭菜单或弹窗", &["Esc"]),
            ],
        ),
        (
            "审批区域",
            &[
                ("切换审批选项", &["Tab"]),
                ("确认审批", &["Enter"]),
            ],
        ),
    ];

    let mut body = col().w_full().gap(12.0).h(440.0).pb(12.0);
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
            .child(icon(&icons::SEARCH, 13.0).color(d.tertiary))
            .child(
                text_input(&s.shortcuts_ui.search_edit, type_xs13(400.0))
                    .key("shortcuts-search-input")
                    .label("搜索快捷键")
                    .color(d.text)
                    .placeholder("搜索快捷键", d.caption)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut State| &mut s.shortcuts_ui.search_edit),
            )
            .child(if !q.is_empty() {
                row()
                    .key("shortcuts-clear-search")
                    .role("button")
                    .label("清空搜索")
                    .focusable(true)
                    .w(20.0)
                    .h(20.0)
                    .radius(4.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::CLOSE, 10.0).color(d.secondary))
                    .on_press(|s: &mut State| s.shortcuts_ui.search_edit = TextEdit::default())
                    .into()
            } else {
                el().w(0.0).h(0.0).into()
            }),
    );

    let mut list = col().w_full().gap(12.0);
    let mut total_hits = 0usize;
    for (g_title, entries) in groups {
        let matched: Vec<(&str, &[&str])> = entries
            .iter()
            .copied()
            .filter(|(lbl, keys)| {
                q.is_empty()
                    || lbl.to_lowercase().contains(&q)
                    || keys.iter().any(|k| k.to_lowercase().contains(&q))
            })
            .collect();
        if matched.is_empty() {
            continue;
        }
        total_hits += matched.len();
        let mut sec = col().w_full().gap(4.0);
        sec = sec.child(text(g_title).font(type_t11(600.0)).color(d.tertiary).px(2.0));
        for (lbl, keys) in matched {
            let mut caps = row().gap(4.0).center_y();
            for k in keys {
                caps = caps.child(
                    row()
                        .h(22.0)
                        .px(7.0)
                        .radius(5.0)
                        .center()
                        .fill(d.module_platform)
                        .border(0.8, d.border_l2)
                        .child(text((*k).to_string()).font(mono_style(11.0, 14.0)).color(d.text)),
                );
            }
            sec = sec.child(
                row()
                    .w_full()
                    .px(10.0)
                    .py(7.0)
                    .radius(8.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.8, d.border_l1)
                    .child(text(lbl).font(type_xs13(400.0)).color(d.text))
                    .child(spacer())
                    .child(caps),
            );
        }
        list = list.child(sec);
    }
    if total_hits == 0 {
        list = list.child(
            col()
                .w_full()
                .py(40.0)
                .center()
                .child(text("没有匹配的快捷键").font(type_xs13(400.0)).color(d.tertiary)),
        );
    }

    body = body.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(list),
    );

    Dialog::new("shortcuts-dialog", "快捷键")
        .open(true)
        .fit()
        .width(560.0)
        .close_label("关闭快捷键")
        .on_close(|s: &mut State| s.shortcuts_ui.open = false)
        .child(body)
        .build(&kit, layers);
}

pub(crate) fn dir_picker_dialog(s: &State, layers: &mut Vec<El>) {
    let kit = dsw_kit(s.dark);
    if !s.dir_picker.open {
        Dialog::new("dir-picker-dialog", "选择工作区目录").open(false).build(&kit, layers);
        return;
    }
    let d = dsw(s.dark);
    let dp = &s.dir_picker;
    let cur_path = if !dp.selected_path.is_empty() {
        dp.selected_path.clone()
    } else if let Some(l) = &dp.listing {
        l.path.clone()
    } else {
        String::new()
    };

    let mut body = col().w_full().gap(10.0).h(440.0);

    // Top toolbar: Home, breadcrumbs / path editor, hidden toggle, new folder, native dialog
    let mut top_bar = row().w_full().gap(6.0).flex_wrap().center_y();
    let home_path = dp.listing.as_ref().map(|l| l.home.clone()).unwrap_or_default();
    top_bar = top_bar
        .child(
            row()
                .key("dp-home-btn")
                .role("button")
                .label("主目录")
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .hover_fill(d.hover)
                .child(icon(&icons::HOME_DIR, 12.5).color(d.secondary))
                .child(text("主目录").font(type_t11(500.0)).color(d.text))
                .on_press(move |s: &mut State| {
                    s.dir_picker.loading = true;
                    let target = if home_path.is_empty() { None } else { Some(home_path.clone()) };
                    s.send(Cmd::DirPickerList { path: target });
                }),
        )
        .child(
            chip_btn("dp-edit-path".into(), "编辑路径".into(), dp.editing_path, d).on_press(
                move |s: &mut State| {
                    s.dir_picker.editing_path = !s.dir_picker.editing_path;
                    if s.dir_picker.editing_path {
                        let p = s.dir_picker.listing.as_ref().map(|l| l.path.as_str()).unwrap_or("");
                        s.dir_picker.path_edit = text_edit_from(p);
                    }
                },
            ),
        )
        .child(
            row()
                .key("dp-hidden-btn")
                .role("button")
                .label("显示隐藏文件")
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .fill(if dp.show_hidden { d.blue } else { d.layer_1 })
                .border(0.8, if dp.show_hidden { d.blue } else { d.border_l2 })
                .child(icon(&icons::EYE, 12.0).color(if dp.show_hidden { d.inverted_fg } else { d.secondary }))
                .child(
                    text("显示隐藏文件")
                        .font(type_t11(500.0))
                        .color(if dp.show_hidden { d.inverted_fg } else { d.text }),
                )
                .on_press(|s: &mut State| s.dir_picker.show_hidden = !s.dir_picker.show_hidden),
        )
        .child(
            row()
                .key("dp-mkdir-btn")
                .role("button")
                .label("新建文件夹")
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .hover_fill(d.hover)
                .child(icon(&icons::PROJECT_ADD, 12.0).color(d.secondary))
                .child(text("新建文件夹").font(type_t11(500.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.dir_picker.creating_folder = !s.dir_picker.creating_folder;
                    s.dir_picker.new_folder_edit = text_edit_from("未命名文件夹");
                }),
        );
    body = body.child(top_bar);

    if dp.editing_path {
        body = body.child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    row()
                        .grow(1.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(6.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.8, d.blue)
                        .child(
                            text_input(&dp.path_edit, mono_style(12.0, 16.0))
                                .key("dp-path-input")
                                .color(d.text)
                                .placeholder("输入绝对目录路径并回车", d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.dir_picker.path_edit)
                                .on_submit(|s: &mut State, _tx| {
                                    let p = s.dir_picker.path_edit.text.trim().to_string();
                                    if !p.is_empty() {
                                        s.dir_picker.loading = true;
                                        s.dir_picker.editing_path = false;
                                        s.send(Cmd::DirPickerList { path: Some(p) });
                                    }
                                }),
                        ),
                )
                .child(
                    chip_btn("dp-path-go".into(), "前往".into(), true, d).on_press(|s: &mut State| {
                        let p = s.dir_picker.path_edit.text.trim().to_string();
                        if !p.is_empty() {
                            s.dir_picker.loading = true;
                            s.dir_picker.editing_path = false;
                            s.send(Cmd::DirPickerList { path: Some(p) });
                        }
                    }),
                ),
        );
    } else if let Some(l) = &dp.listing {
        let mut crumbs_row = row().w_full().gap(2.0).center_y().scroll_x();
        for (idx, cr) in l.crumbs.iter().enumerate() {
            if idx > 0 {
                crumbs_row = crumbs_row.child(icon(&icons::CHEVRON_RIGHT, 11.0).color(d.caption));
            }
            let p_go = cr.path.clone();
            crumbs_row = crumbs_row.child(
                row()
                    .key(format!("dp-crumb-{idx}"))
                    .role("button")
                    .label(cr.name.clone())
                    .focusable(true)
                    .h(24.0)
                    .px(6.0)
                    .radius(5.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(text(cr.name.clone()).font(type_xxs12(500.0)).color(d.text))
                    .on_press(move |s: &mut State| {
                        s.dir_picker.loading = true;
                        s.send(Cmd::DirPickerList { path: Some(p_go.clone()) });
                    }),
            );
        }
        body = body.child(
            row()
                .w_full()
                .h(28.0)
                .px(8.0)
                .radius(6.0)
                .center_y()
                .fill(d.module_platform)
                .child(crumbs_row),
        );
    }

    if dp.creating_folder {
        let parent_for_mkdir = dp.listing.as_ref().map(|l| l.path.clone()).unwrap_or_else(|| cur_path.clone());
        let parent_mkdir_sub = parent_for_mkdir.clone();
        body = body.child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    row()
                        .grow(1.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(6.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.8, d.border_l2)
                        .child(
                            text_input(&dp.new_folder_edit, type_xxs12(400.0))
                                .key("dp-mkdir-input")
                                .color(d.text)
                                .placeholder("文件夹名称", d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.dir_picker.new_folder_edit)
                                .on_submit(move |s: &mut State, _tx| {
                                    let n = s.dir_picker.new_folder_edit.text.trim().to_string();
                                    if !n.is_empty() && !parent_mkdir_sub.is_empty() {
                                        s.send(Cmd::DirPickerCreate { path: parent_mkdir_sub.clone(), name: n });
                                    }
                                }),
                        ),
                )
                .child(
                    chip_btn("dp-mkdir-confirm".into(), "创建".into(), true, d).on_press(
                        move |s: &mut State| {
                            let n = s.dir_picker.new_folder_edit.text.trim().to_string();
                            if !n.is_empty() && !parent_for_mkdir.is_empty() {
                                s.send(Cmd::DirPickerCreate { path: parent_for_mkdir.clone(), name: n });
                            }
                        },
                    ),
                ),
        );
    }

    if let Some(err) = &dp.error {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(6.0)
                .fill(d.error_bg)
                .child(text(err.clone()).font(type_t11(400.0)).color(d.error).wrap()),
        );
    }

    // Folder list area
    let mut entries_col = col().w_full().gap(2.0).py(4.0);
    if dp.loading && dp.listing.is_none() {
        entries_col = entries_col.child(
            row().w_full().py(40.0).center().child(text("加载中…").font(type_xs13(400.0)).color(d.tertiary)),
        );
    } else if let Some(l) = &dp.listing {
        let visible: Vec<_> = l.entries.iter().filter(|e| dp.show_hidden || !e.hidden).collect();
        if l.truncated {
            entries_col = entries_col.child(
                text("文件夹过多，仅显示开头部分。").font(type_t11(400.0)).color(d.warn_label).px(8.0).py(4.0),
            );
        }
        if visible.is_empty() {
            entries_col = entries_col.child(
                row().w_full().py(32.0).center().child(text("当前目录下没有子文件夹").font(type_xxs12(400.0)).color(d.tertiary)),
            );
        }
        for (i, e) in visible.into_iter().enumerate() {
            let p_enter = e.path.clone();
            let p_sel = e.path.clone();
            let on = dp.selected_path == e.path;
            entries_col = entries_col.child(
                row()
                    .key(format!("dp-entry-{i}"))
                    .role("button")
                    .label(e.name.clone())
                    .focusable(true)
                    .w_full()
                    .h(30.0)
                    .px(10.0)
                    .gap(8.0)
                    .radius(6.0)
                    .center_y()
                    .fill(if on { d.blue_bg } else { Color::TRANSPARENT })
                    .hover_fill(if on { d.blue_bg } else { d.hover })
                    .child(icon(&icons::FOLDER, 14.0).color(if on { d.blue } else { d.secondary }))
                    .child(text(e.name.clone()).font(type_xs13(if on { 600.0 } else { 400.0 })).color(d.text).grow(1.0).min_w(0.0).truncate())
                    .on_press(move |s: &mut State| {
                        s.dir_picker.selected_path = p_sel.clone();
                        s.dir_picker.loading = true;
                        s.send(Cmd::DirPickerList { path: Some(p_enter.clone()) });
                    }),
            );
        }
    }

    body = body.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .radius(8.0)
            .fill(d.layer_1)
            .border(0.8, d.border_l2)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(entries_col),
    );

    // Bottom actions: OS native dialog fallback + Cancel + Open
    let target_open = dp.target;
    let cur_open = cur_path.clone();
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                row()
                    .key("dp-native-fallback")
                    .role("button")
                    .label("系统文件夹弹窗")
                    .focusable(true)
                    .h(30.0)
                    .px(10.0)
                    .gap(5.0)
                    .radius(8.0)
                    .center_y()
                    .border(0.8, d.border_l2)
                    .hover_fill(d.hover)
                    .child(icon(&icons::FOLDER_OPEN, 13.0).color(d.secondary))
                    .child(text("系统弹窗").font(type_xxs12(400.0)).color(d.secondary))
                    .on_press_tx(move |_s: &mut State, tx| {
                        let opts = rune::FileDialogOptions { title: "选择工作区目录".into(), ..Default::default() };
                        tx.open_folder(opts, move |s: &mut State, res, _| {
                            if let Ok(Some(path)) = res {
                                let p = path.display().to_string();
                                s.dir_picker.open = false;
                                if target_open == DirPickerTarget::SetNewSessionCwd {
                                    s.new_session_cwd = text_edit_from(&p);
                                }
                                s.send(Cmd::CreateWorkspace { path: p });
                            }
                        });
                    }),
            )
            .child(spacer())
            .child(
                chip_btn("dp-cancel".into(), "取消".into(), false, d)
                    .on_press(|s: &mut State| s.dir_picker.open = false),
            )
            .child(
                row()
                    .key("dp-confirm-open")
                    .role("button")
                    .label("打开")
                    .focusable(!cur_open.is_empty())
                    .h(28.0)
                    .px(14.0)
                    .radius(7.0)
                    .center()
                    .fill(if cur_open.is_empty() { d.dimmed } else { d.blue })
                    .child(text("打开").font(type_xs13(500.0)).color(d.inverted_fg))
                    .on_press(move |s: &mut State| {
                        if cur_open.is_empty() {
                            return;
                        }
                        s.dir_picker.open = false;
                        if target_open == DirPickerTarget::SetNewSessionCwd {
                            s.new_session_cwd = text_edit_from(&cur_open);
                        }
                        s.send(Cmd::CreateWorkspace { path: cur_open.clone() });
                    }),
            ),
    );

    Dialog::new("dir-picker-dialog", "选择工作区目录")
        .open(true)
        .fit()
        .width(640.0)
        .close_label("关闭目录选择器")
        .on_close(|s: &mut State| s.dir_picker.open = false)
        .child(body)
        .build(&kit, layers);
}
