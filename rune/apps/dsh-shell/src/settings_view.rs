//! Wave 5 / 5.5 设置弹窗（5 节 1:1 复刻 DSH Web：账号与余额、通用设置 13 行扁平列表、模型、内置插件、Agent 预设）、
//! 快捷键速查弹窗（480×600 headless modal）、工作区目录浏览器弹窗（680×500 Miller 视图 + 原生兜底）。

use crate::net::{
    AccountStateDto, Cmd, ConfigurableProvider, CredentialStatus, DirPickerListing,
    DiscoveredModel, SettingsNamespaceView, SettingsSnapshot, derive_key_ref,
    is_valid_credential_ref,
};
use crate::right_sidebar::text_edit_from;
use crate::theme::{
    Dsw, dsw, dsw_kit, mono_style, type_s14, type_s16, type_t11, type_xs13, type_xxs12,
};
use crate::{
    State, detect_system_dark, icons, open_in_browser, push_headless_modal, save_settings,
};
use rune::{
    Color, El, ScrollSpec, TextEdit, col, el, icon, row, spacer, text, text_input,
};
use rune_kit::{Menu, MenuItem, Placement};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct SettingsUiState {
    pub(crate) snapshot: Option<SettingsSnapshot>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) credentials: HashMap<String, CredentialStatus>,
    pub(crate) configurable_providers: Vec<ConfigurableProvider>,
    pub(crate) selected_provider: String,
    pub(crate) editing_provider: Option<String>,
    pub(crate) edit_advanced_open: bool,
    pub(crate) api_key_edit: TextEdit,
    pub(crate) base_url_edit: TextEdit,
    pub(crate) discovered_models: Vec<DiscoveredModel>,
    pub(crate) discovering: bool,
    pub(crate) discover_err: Option<String>,
    pub(crate) custom_provider_open: bool,
    pub(crate) custom_add_tab: String,
    pub(crate) custom_third_party_provider: String,
    pub(crate) custom_id_edit: TextEdit,
    pub(crate) custom_name_edit: TextEdit,
    pub(crate) custom_url_edit: TextEdit,
    pub(crate) custom_api: String,
    pub(crate) custom_key_edit: TextEdit,
    pub(crate) plugins_subtab: String,
    pub(crate) inventory_search_edit: TextEdit,
    pub(crate) inventory_preset_id: String,
    pub(crate) session_plugins_open: bool,
    pub(crate) global_plugins_open: bool,
    pub(crate) expanded_inventory_cards: HashSet<String>,
    pub(crate) perm_danger_confirm: bool,
    pub(crate) preset_expanded: Option<String>,
    pub(crate) preset_guide_open: Option<String>,
    pub(crate) preset_details: HashMap<String, Result<String, String>>,
    pub(crate) preset_loading: HashSet<String>,
    pub(crate) llm_providers: Vec<(String, String)>,
    pub(crate) custom_models: Vec<(TextEdit, TextEdit, TextEdit)>,
    pub(crate) edit_models: Vec<(TextEdit, TextEdit, TextEdit)>,
    pub(crate) edit_models_provider: Option<String>,
    pub(crate) status_notice: Option<String>,
    pub(crate) account_state: Option<AccountStateDto>,
    pub(crate) open_menu: Option<String>,
}

impl SettingsUiState {
    pub(crate) fn new() -> Self {
        Self {
            selected_provider: "deepseek".to_string(),
            custom_add_tab: "third-party".to_string(),
            custom_third_party_provider: "openai".to_string(),
            custom_api: "openai-completions".to_string(),
            plugins_subtab: "inventory".to_string(),
            session_plugins_open: true,
            global_plugins_open: false,
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub(crate) struct ShortcutsUiState {
    pub(crate) open: bool,
    pub(crate) search_edit: TextEdit,
    pub(crate) recording_id: Option<String>,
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
    pub(crate) preview_children: Option<(String, Vec<String>)>,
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
            preview_children: None,
            show_hidden: false,
            editing_path: false,
            path_edit: TextEdit::default(),
            creating_folder: false,
            new_folder_edit: TextEdit::default(),
        }
    }
}

/// 解析内置插件包短名（对应上游 moduleShortName）：剥除 `@scope/` 与 `cordis:` / `cordis-plugin-` / `dsh-(host-|client-)?` 前缀。
pub(crate) fn module_short_name(name: &str) -> String {
    let unscoped = if let Some(rest) = name.strip_prefix('@')
        && let Some((_, tail)) = rest.split_once('/')
    {
        tail
    } else {
        name
    };
    let s = unscoped
        .strip_prefix("cordis:")
        .or_else(|| unscoped.strip_prefix("cordis-plugin-"))
        .unwrap_or(unscoped);
    let s = s
        .strip_prefix("dsh-host-")
        .or_else(|| s.strip_prefix("dsh-client-"))
        .or_else(|| s.strip_prefix("dsh-"))
        .unwrap_or(s);
    if s.is_empty() {
        name.to_string()
    } else {
        s.to_string()
    }
}

fn collect_api_key_envs_in_value(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::Object(map) => {
            if let Some(s) = map.get("apiKeyEnv").and_then(Value::as_str)
                && is_valid_credential_ref(s)
            {
                out.push(s.to_string());
            }
            for child in map.values() {
                collect_api_key_envs_in_value(child, out);
            }
        }
        Value::Array(arr) => {
            for child in arr {
                collect_api_key_envs_in_value(child, out);
            }
        }
        _ => {}
    }
}

pub(crate) fn resolve_provider_cred_ref(
    provider: &str,
    settings_ns: &str,
    settings_path: &[String],
    snap: Option<&SettingsSnapshot>,
) -> String {
    if let Some(snap) = snap
        && let Some(ns) = snap.namespaces.get(settings_ns)
    {
        let mut cur = &ns.value;
        let mut ok = true;
        for seg in settings_path {
            if let Some(next) = cur.get(seg) {
                cur = next;
            } else {
                ok = false;
                break;
            }
        }
        if ok
            && let Some(env_ref) = cur.get("apiKeyEnv").and_then(Value::as_str)
            && is_valid_credential_ref(env_ref)
        {
            return env_ref.to_string();
        }
    }
    derive_key_ref(provider)
}

impl State {
    pub(crate) fn open_settings(&mut self, nav: &str) {
        self.settings_nav = nav.to_string();
        self.settings_open = true;
        self.settings_ui.open_menu = None;
        self.settings_ui.status_notice = None;
        self.settings_ui.perm_danger_confirm = false;
        self.settings_ui.loading = self.settings_ui.snapshot.is_none();
        self.send(Cmd::FetchSettings);
        self.send(Cmd::ListConfigurableProviders);
        self.send(Cmd::FetchLlmProviders);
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
        self.dir_picker.preview_children = None;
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
        let refs = self.collect_valid_cred_refs(&snap);
        self.settings_ui.snapshot = Some(snap);
        self.settings_ui.loading = false;
        self.settings_ui.error = None;
        self.sync_provider_drafts();
        if !refs.is_empty() {
            self.send(Cmd::DescribeCredentials { refs });
        }
    }

    pub(crate) fn apply_mutated_namespace(&mut self, view: SettingsNamespaceView) {
        let ns_name = view.ns.clone();
        if let Some(snap) = &mut self.settings_ui.snapshot {
            snap.namespaces.insert(ns_name, view);
        }
        self.sync_provider_drafts();
    }

    fn collect_valid_cred_refs(&self, snap: &SettingsSnapshot) -> Vec<String> {
        let mut refs = vec!["DEEPSEEK_API_KEY".to_string()];
        for ns in snap.namespaces.values() {
            collect_api_key_envs_in_value(&ns.value, &mut refs);
        }
        for p in &self.settings_ui.configurable_providers {
            refs.push(resolve_provider_cred_ref(
                &p.provider,
                &p.settings_ns,
                &p.settings_path,
                Some(snap),
            ));
        }
        if let Some(cat) = &self.catalog {
            for g in &cat.groups {
                refs.push(derive_key_ref(&g.id));
            }
        }
        refs.retain(|r| is_valid_credential_ref(r));
        refs.sort();
        refs.dedup();
        refs
    }

    pub(crate) fn sync_provider_drafts(&mut self) {
        let sel = self
            .settings_ui
            .editing_provider
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                (!self.settings_ui.selected_provider.is_empty())
                    .then_some(self.settings_ui.selected_provider.as_str())
            })
            .map(str::to_string)
            .or_else(|| {
                self.settings_ui
                    .configurable_providers
                    .first()
                    .map(|p| p.provider.clone())
            })
            .unwrap_or_else(|| "deepseek".to_string());
        self.settings_ui.selected_provider = sel.clone();

        let (base_url, seed_models) = self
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
                let url = cur
                    .get("baseURL")
                    .or_else(|| cur.get("baseUrl"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let models = cur
                    .get("models")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| {
                                let id = m.get("id").and_then(Value::as_str).unwrap_or("").trim();
                                let name = m.get("name").and_then(Value::as_str).unwrap_or("").trim();
                                let cw = m
                                    .get("contextWindow")
                                    .and_then(Value::as_u64)
                                    .map(format_capacity_tokens)
                                    .unwrap_or_default();
                                if id.is_empty() && name.is_empty() && cw.is_empty() {
                                    None
                                } else {
                                    Some((
                                        text_edit_from(id),
                                        text_edit_from(name),
                                        text_edit_from(&cw),
                                    ))
                                }
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                Some((url, models))
            })
            .unwrap_or_default();
        self.settings_ui.base_url_edit = text_edit_from(&base_url);
        self.settings_ui.api_key_edit = TextEdit::default();
        self.settings_ui.edit_models = seed_models;
        self.settings_ui.edit_models_provider = Some(sel);
        self.settings_ui.discovered_models.clear();
        self.settings_ui.discover_err = None;
    }

    pub(crate) fn mutate_host_setting(&mut self, ns: &str, ops: Value) {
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

pub(crate) fn format_capacity_tokens(n: u64) -> String {
    if n >= 1_000_000 && n % 1_000_000 == 0 {
        format!("{}M", n / 1_000_000)
    } else if n >= 1_000 && n % 1_000 == 0 {
        format!("{}K", n / 1_000)
    } else {
        n.to_string()
    }
}

pub(crate) fn parse_capacity_tokens(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if let Some(num) = lower.strip_suffix('m') {
        num.trim().parse::<u64>().ok().filter(|v| *v > 0).and_then(|v| v.checked_mul(1_000_000))
    } else if let Some(num) = lower.strip_suffix('k') {
        num.trim().parse::<u64>().ok().filter(|v| *v > 0).and_then(|v| v.checked_mul(1_000))
    } else {
        lower.parse::<u64>().ok().filter(|v| *v > 0)
    }
}

pub(crate) fn serialize_custom_models(rows: &[(TextEdit, TextEdit, TextEdit)]) -> Vec<Value> {
    let mut out = Vec::new();
    for (id_ed, name_ed, cw_ed) in rows {
        let id = id_ed.text.trim();
        if id.is_empty() {
            continue;
        }
        let mut obj = serde_json::Map::new();
        obj.insert("id".into(), Value::String(id.to_string()));
        let name = name_ed.text.trim();
        if !name.is_empty() {
            obj.insert("name".into(), Value::String(name.to_string()));
        }
        if let Some(cw) = parse_capacity_tokens(&cw_ed.text) {
            obj.insert("contextWindow".into(), json!(cw));
        }
        out.push(Value::Object(obj));
    }
    out
}

fn models_editor_block(
    prefix: &str,
    models: &[(TextEdit, TextEdit, TextEdit)],
    d: Dsw,
    is_edit: bool,
) -> El {
    let mut box_col = col().w_full().gap(6.0);
    box_col = box_col.child(
        row()
            .w_full()
            .center_y()
            .child(text("自定义模型列表").font(type_xxs12(500.0)).color(d.secondary))
            .child(spacer())
            .child(
                chip_btn(format!("{prefix}-add"), "+ 添加模型".into(), false, d).on_press(move |s: &mut State| {
                    let blank = (TextEdit::default(), TextEdit::default(), TextEdit::default());
                    if is_edit {
                        s.settings_ui.edit_models.push(blank);
                    } else {
                        s.settings_ui.custom_models.push(blank);
                    }
                }),
            ),
    );
    if models.is_empty() {
        box_col = box_col.child(
            text("暂未配置自定义模型，可点击「+ 添加模型」新增或使用远端发现。")
                .font(type_t11(400.0))
                .color(d.caption),
        );
        return box_col.into();
    }
    for (idx, (id_ed, name_ed, cw_ed)) in models.iter().enumerate() {
        let cell = |key_s: String, ed: &TextEdit, ph: &'static str, w_grow: f32, fixed_w: Option<f32>, field: u8| {
            let mut wrap = row()
                .h(30.0)
                .px(8.0)
                .radius(10.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.5, d.border_l4);
            wrap = if let Some(fw) = fixed_w { wrap.w(fw) } else { wrap.grow(w_grow).min_w(0.0) };
            wrap.child(
                text_input(ed, type_xxs12(400.0))
                    .key(key_s)
                    .label(ph)
                    .color(d.text)
                    .placeholder(ph, d.caption)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(move |s: &mut State| {
                        let vec = if is_edit {
                            &mut s.settings_ui.edit_models
                        } else {
                            &mut s.settings_ui.custom_models
                        };
                        while vec.len() <= idx {
                            vec.push((TextEdit::default(), TextEdit::default(), TextEdit::default()));
                        }
                        match field {
                            0 => &mut vec[idx].0,
                            1 => &mut vec[idx].1,
                            _ => &mut vec[idx].2,
                        }
                    }),
            )
        };
        box_col = box_col.child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(cell(format!("{prefix}-id-{idx}"), id_ed, "模型 ID", 1.2, None, 0))
                .child(cell(format!("{prefix}-name-{idx}"), name_ed, "显示名（可选）", 1.0, None, 1))
                .child(cell(format!("{prefix}-cw-{idx}"), cw_ed, "上下文 256K", 0.0, Some(92.0), 2))
                .child(
                    row()
                        .key(format!("{prefix}-del-{idx}"))
                        .role("button")
                        .label("删除模型")
                        .focusable(true)
                        .w(26.0)
                        .h(26.0)
                        .radius(8.0)
                        .center()
                        .hover_fill(d.hover_danger)
                        .child(icon(&icons::CLOSE, 11.0).color(d.error))
                        .on_press(move |s: &mut State| {
                            let vec = if is_edit {
                                &mut s.settings_ui.edit_models
                            } else {
                                &mut s.settings_ui.custom_models
                            };
                            if idx < vec.len() {
                                vec.remove(idx);
                            }
                        }),
                ),
        );
    }
    box_col.into()
}

pub(crate) fn resolve_dark_mode(theme_mode: &str, sys_dark: bool) -> bool {
    match theme_mode {
        "dark" => true,
        "light" => false,
        _ => sys_dark,
    }
}

pub(crate) fn chip_btn(key_s: String, label: String, primary: bool, d: Dsw) -> El {
    row()
        .key(key_s)
        .role("button")
        .label(label.clone())
        .focusable(true)
        .h(28.0)
        .px(10.0)
        .gap(5.0)
        .radius(8.0)
        .center()
        .fill(if primary { d.brand_primary } else { Color::TRANSPARENT })
        .border(0.5, if primary { d.brand_primary } else { d.border_l3 })
        .hover_fill(if primary { d.brand_primary_hover } else { d.hover })
        .child(
            text(label)
                .font(type_xxs12(if primary { 500.0 } else { 400.0 }))
                .color(if primary { d.inverted_fg } else { d.text }),
        )
}

pub(crate) fn btn_md(key_s: String, label: &str, primary: bool, d: Dsw) -> El {
    row()
        .key(key_s)
        .role("button")
        .label(label.to_string())
        .focusable(true)
        .h(36.0)
        .px(14.0)
        .gap(6.0)
        .radius(12.0)
        .center()
        .fill(if primary { d.brand_primary } else { Color::TRANSPARENT })
        .border(0.5, if primary { d.brand_primary } else { d.border_l3 })
        .hover_fill(if primary { d.brand_primary_hover } else { d.hover })
        .child(
            text(label.to_string())
                .font(type_s14(if primary { 500.0 } else { 400.0 }))
                .color(if primary { d.inverted_fg } else { d.text }),
        )
}

pub(crate) fn toggle_switch(key_s: &str, aria: &str, on: bool, d: Dsw) -> El {
    let knob = el().w(16.0).h(16.0).radius(8.0).fill(Color::WHITE);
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
        .fill(if on { d.brand_primary } else { d.border_l3 });
    if on {
        track = track.child(spacer()).child(knob);
    } else {
        track = track.child(knob).child(spacer());
    }
    track
}

pub(crate) fn flat_divider_row(title: &str, desc: Option<&str>, control: El, has_divider: bool, d: Dsw) -> El {
    let mut text_col = col()
        .grow(1.0)
        .min_w(0.0)
        .pr(36.0)
        .gap(4.0)
        .child(text(title.to_string()).font(type_s14(400.0)).color(d.text).wrap());
    if let Some(ds) = desc
        && !ds.is_empty()
    {
        text_col = text_col.child(
            text(ds.to_string())
                .font(type_xxs12(400.0))
                .color(d.tertiary)
                .wrap(),
        );
    }
    let r = row()
        .w_full()
        .py(16.0)
        .gap(12.0)
        .center_y()
        .child(text_col)
        .child(control);
    if has_divider {
        r.border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2)
    } else {
        r
    }
    .into()
}

fn selector_pill_menu<F>(
    menu_id: &'static str,
    label: &str,
    current_label: String,
    options: Vec<(String, String)>,
    current_val: String,
    is_open: bool,
    on_pick: F,
    d: Dsw,
    kit: &rune_kit::Kit,
    popups: &mut Vec<El>,
) -> El
where
    F: Fn(&mut State, String) + Clone + 'static,
{
    let id_toggle = menu_id.to_string();
    let id_close = menu_id.to_string();
    let trigger = row()
        .key(format!("{menu_id}-vis"))
        .h(36.0)
        .px(14.0)
        .gap(12.0)
        .radius(12.0)
        .center_y()
        .fill(d.module_platform)
        .hover_fill(d.hover)
        .child(text(current_label).font(type_s14(400.0)).color(d.text))
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(d.tertiary));

    let mut menu = Menu::new(menu_id)
        .label(label.to_string())
        .trigger(trigger)
        .open(is_open)
        .placement(Placement::BottomEnd)
        .min_width(168.0);
    for (val, opt_label) in options {
        let pick_fn = on_pick.clone();
        let v_c = val.clone();
        let on = val == current_val;
        menu = menu.item(
            MenuItem::new(opt_label)
                .key(format!("{menu_id}-opt-{val}"))
                .checked(on)
                .on_select(move |s: &mut State| {
                    s.settings_ui.open_menu = None;
                    pick_fn(s, v_c.clone());
                }),
        );
    }
    menu.on_close(move |s: &mut State| {
        if s.settings_ui.open_menu.as_deref() == Some(id_close.as_str()) {
            s.settings_ui.open_menu = None;
        }
    })
    .build(kit, popups)
    .role("button")
    .label(label.to_string())
    .focusable(true)
    .focus_ring_radius(12.0)
    .on_press(move |s: &mut State| {
        let next = s.settings_ui.open_menu.as_deref() != Some(id_toggle.as_str());
        s.settings_ui.open_menu = next.then(|| id_toggle.clone());
    })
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
        "standard" => "适合日常对话与软件开发任务的默认完整工具集",
        "ptc" => "适合数据统计与多步分析（按需脚本调度工具链）",
        "minimal" => "仅保留核心读写与搜索，轻量且快速聚焦",
        "cordis" => "可用于创建与调试 DeepSeek Harness 插件及预设",
        _ => "",
    };
    (zh_title.to_string(), zh_desc.to_string())
}

// ── 1. 账号与余额 (dsh-client-ui-settings-account) ──

fn render_account_section(s: &State, d: Dsw) -> El {
    let mut c = col().w_full().py(8.0).gap(16.0);
    let st_opt = s.settings_ui.account_state.as_ref();
    let signed_in = !s.account_name.is_empty()
        || !s.account_contact.is_empty()
        || st_opt.is_some_and(|st| st.status == "credential-stored");

    let usage_url = st_opt
        .map(|x| x.usage_url.clone())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "https://platform.deepseek.com/usage".to_string());
    let top_up_url = st_opt
        .map(|x| x.top_up_url.clone())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "https://platform.deepseek.com/top_up".to_string());
    let bonus = st_opt.map(|x| x.bonus_balance.clone()).unwrap_or_default();

    if signed_in {
        let initial = s
            .account_name
            .chars()
            .next()
            .or_else(|| s.account_contact.chars().next())
            .unwrap_or('D')
            .to_string();
        let name_str = if s.account_name.is_empty() {
            "已登录 DeepSeek".to_string()
        } else {
            s.account_name.clone()
        };
        let status_str = if s.account_contact.is_empty() {
            "账号已连接".to_string()
        } else {
            s.account_contact.clone()
        };
        let bal_available = !s.account_balance.is_empty();

        c = c.child(
            row()
                .w_full()
                .min_h(68.0)
                .px(16.0)
                .py(12.0)
                .gap(10.0)
                .radius(20.0)
                .center_y()
                .fill(d.layer_2)
                .border(0.5, d.border_l4)
                .child(
                    row()
                        .w(32.0)
                        .h(32.0)
                        .radius(16.0)
                        .center()
                        .fill(d.module_platform)
                        .border(0.5, d.border_l2)
                        .child(text(initial).font(type_xs13(500.0)).color(d.secondary)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(name_str).font(type_s14(500.0)).color(d.text))
                        .child(text(status_str).font(type_xxs12(400.0)).color(d.tertiary).truncate()),
                )
                .child(
                    row()
                        .key("acc-more-info")
                        .role("button")
                        .label("更多账号信息")
                        .focusable(true)
                        .px(8.0)
                        .h(28.0)
                        .gap(4.0)
                        .radius(8.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(text("更多账号信息").font(type_xs13(400.0)).color(d.secondary))
                        .child(icon(&icons::RIGHT_UP, 12.0).color(d.secondary))
                        .on_press(|_s: &mut State| open_in_browser("https://platform.deepseek.com")),
                ),
        );

        let mut bal_card = col()
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(4.0)
            .radius(20.0)
            .fill(d.layer_2)
            .border(0.5, d.border_l4)
            .child(
                row()
                    .w_full()
                    .min_h(40.0)
                    .py(6.0)
                    .center_y()
                    .border_sides(
                        [0.0, 0.0, 0.5, 0.0],
                        d.border_l2,
                    )
                    .child(text("充值余额").font(type_xs13(400.0)).color(d.secondary))
                    .child(spacer())
                    .child(if bal_available {
                        text(format!("¥{}", s.account_balance))
                            .font(rune::tok::TextStyle {
                                size: 18.0,
                                weight: 500.0,
                                line_height: 28.0,
                                ..rune::tok::type_::BODY
                            })
                            .color(d.text)
                            .into()
                    } else {
                        row()
                            .role("button")
                            .label("前往开放平台查看")
                            .focusable(true)
                            .px(4.0)
                            .hover_fill(d.hover)
                            .child(text("前往开放平台查看").font(type_xs13(400.0)).color(d.blue))
                            .on_press(move |_s: &mut State| {
                                open_in_browser("https://platform.deepseek.com/usage");
                            })
                            .into()
                    }),
            );

        if !bonus.is_empty() {
            bal_card = bal_card.child(
                row()
                    .w_full()
                    .min_h(40.0)
                    .py(6.0)
                    .center_y()
                    .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2)
                    .child(text("赠金余额").font(type_xs13(400.0)).color(d.secondary))
                    .child(spacer())
                    .child(
                        text(format!("¥{bonus}"))
                            .font(rune::tok::TextStyle {
                                size: 18.0,
                                weight: 500.0,
                                line_height: 28.0,
                                ..rune::tok::type_::BODY
                            })
                            .color(d.text),
                    ),
            );
        }

        bal_card = bal_card.child(
            row()
                .w_full()
                .min_h(40.0)
                .pt(8.0)
                .pb(4.0)
                .gap(10.0)
                .center_y()
                .child(text("更多").font(type_xs13(400.0)).color(d.tertiary))
                .child(spacer())
                .child(
                    btn_md("acc-usage".into(), "查询用量", false, d)
                        .on_press(move |_s: &mut State| open_in_browser(&usage_url)),
                )
                .child(
                    btn_md("acc-topup".into(), "充值", true, d)
                        .on_press(move |_s: &mut State| open_in_browser(&top_up_url)),
                ),
        );

        c = c.child(bal_card);
    } else if let Some(st) = st_opt
        && let Some(phase) = &st.attempt_phase
        && matches!(
            phase.as_str(),
            "initializing" | "waiting-browser" | "exchanging" | "committing"
        )
    {
        let auth_url = st.authorize_url.clone().unwrap_or_default();
        let att_id = st.attempt_id.clone().unwrap_or_default();
        c = c.child(
            col()
                .w_full()
                .px(16.0)
                .py(28.0)
                .gap(14.0)
                .center()
                .radius(20.0)
                .fill(d.layer_2)
                .border(0.5, d.border_l4)
                .child(text("请在浏览器中完成 DeepSeek 账号登录…").font(type_s14(500.0)).color(d.text))
                .child(
                    row()
                        .gap(10.0)
                        .center_y()
                        .child(
                            btn_md("acc-open-browser".into(), "打开浏览器", true, d).on_press(
                                move |_s: &mut State| {
                                    if !auth_url.is_empty() {
                                        open_in_browser(&auth_url);
                                    }
                                },
                            ),
                        )
                        .child(
                            btn_md("acc-cancel-signin".into(), "取消", false, d).on_press(
                                move |s: &mut State| {
                                    if !att_id.is_empty() {
                                        s.send(Cmd::AccountCancelSignIn { attempt_id: att_id.clone() });
                                    }
                                },
                            ),
                        ),
                ),
        );
    } else {
        c = c.child(
            col()
                .w_full()
                .py(72.0)
                .gap(20.0)
                .center()
                .child(
                    col()
                        .gap(6.0)
                        .center()
                        .child(text("当前未登录 DeepSeek Harness 账号").font(type_s14(400.0)).color(d.text))
                        .child(
                            text("登录 DeepSeek Harness 账号获取专属 API Key")
                                .font(type_xxs12(400.0))
                                .color(d.tertiary),
                        ),
                )
                .child(
                    btn_md("acc-start-signin".into(), "登录", true, d).on_press(|s: &mut State| {
                        let origin = s
                            .right_dock
                            .host_origin
                            .clone()
                            .unwrap_or_else(|| "http://127.0.0.1".to_string());
                        s.send(Cmd::AccountStartSignIn { callback_origin: origin });
                    }),
                ),
        );
    }

    c.into()
}

// ── 2. 通用设置 (dsh-client-ui-settings-general 1:1 扁平分割线列表) ──

fn render_general_section(
    s: &State,
    d: Dsw,
    kit: &rune_kit::Kit,
    popups: &mut Vec<El>,
) -> El {
    let mut c = col().w_full();
    let om = s.settings_ui.open_menu.as_deref();

    // 1. 权限 (order -20)
    let show_perm = s
        .settings_ui
        .snapshot
        .as_ref()
        .map(|snap| snap.namespaces.contains_key("permission"))
        .unwrap_or(true);
    if show_perm {
        let perm_label = match s.default_permission.as_str() {
            "read-only" => "仅可查看",
            "danger-full-access" => "完全权限",
            _ => "工作区内修改",
        };
        let perm_ctrl = selector_pill_menu(
            "set-perm-menu",
            "默认权限模式",
            perm_label.to_string(),
            vec![
                ("read-only".into(), "仅可查看".into()),
                ("workspace-write".into(), "工作区内修改".into()),
                ("danger-full-access".into(), "完全权限".into()),
            ],
            s.default_permission.clone(),
            om == Some("set-perm-menu"),
            |s, val| {
                if val == "danger-full-access" {
                    s.perm_risk_ack = false;
                    s.settings_ui.perm_danger_confirm = true;
                } else {
                    s.default_permission = val.clone();
                    save_settings(s);
                    s.mutate_host_setting(
                        "permission",
                        json!([{"op": "set", "path": ["defaultPreset"], "value": val}]),
                    );
                }
            },
            d,
            kit,
            popups,
        );
        c = c.child(flat_divider_row(
            "权限",
            Some("选择新会话的默认权限模式"),
            perm_ctrl,
            true,
            d,
        ));
    }

    // 2. 语言 (order 0)
    let lang_label = if s.locale == "en" { "English" } else { "简体中文" };
    let lang_ctrl = selector_pill_menu(
        "set-lang-menu",
        "界面语言",
        lang_label.to_string(),
        vec![("zh".into(), "简体中文".into()), ("en".into(), "English".into())],
        s.locale.clone(),
        om == Some("set-lang-menu"),
        |s, val| {
            s.locale = val.clone();
            if val == "en" {
                s.settings_ui.status_notice = Some("当前原生界面以中文为主；已保存语言偏好".to_string());
            } else {
                s.settings_ui.status_notice = None;
            }
            save_settings(s);
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row("语言", None, lang_ctrl, true, d));

    // 3. 外观 (order 10 — 官方 3 个竖排方块 ThemeCube)
    let mut cubes = row().w_full().gap(8.0);
    for (mode, lbl, ic) in [
        ("light", "浅色", &icons::LIGHT),
        ("dark", "深色", &icons::DARK),
        ("system", "跟随系统", &icons::FOLLOW_SYSTEM),
    ] {
        let on = s.theme_mode == mode;
        let mode_s = mode.to_string();
        cubes = cubes.child(
            col()
                .key(format!("set-theme-{mode}"))
                .role("button")
                .label(lbl.to_string())
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .py(20.0)
                .px(16.0)
                .gap(6.0)
                .radius(20.0)
                .center()
                .fill(if on { d.module_platform } else { Color::TRANSPARENT })
                .border(if on { 1.0 } else { 0.5 }, if on { d.selected_border } else { d.border_l4 })
                .hover_fill(d.module_platform)
                .child(icon(ic, 20.0).color(d.text))
                .child(text(lbl).font(type_s14(400.0)).color(d.text))
                .on_press(move |s: &mut State| s.apply_theme_mode(&mode_s)),
        );
    }
    c = c.child(
        col()
            .w_full()
            .py(16.0)
            .gap(12.0)
            .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2)
            .child(text("外观").font(type_s14(400.0)).color(d.text))
            .child(cubes),
    );

    // 4. 字号大小 (order 11, 10..=22 px)
    let fs_ctrl = row()
        .gap(8.0)
        .center_y()
        .child(
            row()
                .h(36.0)
                .px(6.0)
                .gap(4.0)
                .radius(12.0)
                .center_y()
                .fill(d.module_platform)
                .child(
                    row()
                        .key("set-font-dec")
                        .role("button")
                        .label("减小字号")
                        .focusable(s.font_size > 10.0)
                        .w(24.0)
                        .h(24.0)
                        .radius(6.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(text("−").font(type_s14(500.0)).color(if s.font_size > 10.0 { d.text } else { d.caption }))
                        .on_press(|s: &mut State| {
                            s.font_size = (s.font_size - 1.0).clamp(10.0, 22.0);
                            save_settings(s);
                        }),
                )
                .child(
                    text(format!("{}", s.font_size.round() as u32))
                        .font(type_s14(500.0))
                        .color(d.text)
                        .px(6.0),
                )
                .child(
                    row()
                        .key("set-font-inc")
                        .role("button")
                        .label("增大字号")
                        .focusable(s.font_size < 22.0)
                        .w(24.0)
                        .h(24.0)
                        .radius(6.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(text("+").font(type_s14(500.0)).color(if s.font_size < 22.0 { d.text } else { d.caption }))
                        .on_press(|s: &mut State| {
                            s.font_size = (s.font_size + 1.0).clamp(10.0, 22.0);
                            save_settings(s);
                        }),
                ),
        )
        .child(text("px").font(type_s14(400.0)).color(d.secondary));
    c = c.child(flat_divider_row(
        "字号大小",
        Some("仅影响会话内容的字号"),
        fs_ctrl.into(),
        true,
        d,
    ));

    // 5. 工作步骤展示 (order 12)
    let tv_label = match s.transcript_view.as_str() {
        "compact" => "简洁",
        "detailed" => "详细",
        "verbose" => "完全展开",
        _ => "标准",
    };
    let tv_ctrl = selector_pill_menu(
        "set-transcript-menu",
        "工作步骤展示",
        tv_label.to_string(),
        vec![
            ("compact".into(), "简洁".into()),
            ("standard".into(), "标准".into()),
            ("detailed".into(), "详细".into()),
            ("verbose".into(), "完全展开".into()),
        ],
        s.transcript_view.clone(),
        om == Some("set-transcript-menu"),
        |s, val| {
            s.transcript_view = val;
            save_settings(s);
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        "工作步骤展示",
        Some("选择希望看到多少工具调用细节"),
        tv_ctrl,
        true,
        d,
    ));

    // 6. 显示代码工作视图 (order 15)
    c = c.child(flat_divider_row(
        "显示代码工作视图",
        Some("开启后，显示轨迹、本轮代码差异，可选择完整的 Agent 预设切换"),
        toggle_switch("set-devtools-toggle", "显示代码工作视图", s.developer_tools, d).on_press(
            |s: &mut State| {
                let next = !s.developer_tools;
                s.developer_tools = next;
                save_settings(s);
                s.mutate_host_setting(
                    "ui-settings",
                    json!([{"op": "set", "path": ["enabled"], "value": next}]),
                );
            },
        ),
        true,
        d,
    ));

    // 7. 快捷键 (order 16)
    let sc_btn = row()
        .key("set-open-shortcuts")
        .role("button")
        .label("编辑快捷键")
        .focusable(true)
        .h(36.0)
        .min_w(90.0)
        .px(14.0)
        .radius(12.0)
        .center()
        .fill(d.module_platform)
        .hover_fill(d.hover)
        .child(text("编辑快捷键").font(type_s14(400.0)).color(d.text))
        .on_press(|s: &mut State| {
            s.settings_ui.open_menu = None;
            s.shortcuts_ui.open = true;
            s.shortcuts_ui.search_edit = TextEdit::default();
        });
    c = c.child(flat_divider_row(
        "快捷键",
        Some("查看和编辑当前可用的快捷键和输入操作"),
        sc_btn.into(),
        true,
        d,
    ));

    // 8. 网页链接默认打开方式 (order 17)
    let link_label = if s.link_opening == "sidebar" { "应用内侧边栏" } else { "默认浏览器" };
    let link_ctrl = selector_pill_menu(
        "set-link-menu",
        "网页链接默认打开方式",
        link_label.to_string(),
        vec![("sidebar".into(), "应用内侧边栏".into()), ("browser".into(), "默认浏览器".into())],
        s.link_opening.clone(),
        om == Some("set-link-menu"),
        |s, val| {
            s.link_opening = val;
            save_settings(s);
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        "网页链接默认打开方式",
        Some("对话中网页链接的打开位置"),
        link_ctrl,
        true,
        d,
    ));

    // 9. 繁忙时的发送行为 (order 20)
    let enter_label = if s.busy_enter_mode == "steer" { "插话发送" } else { "排队发送" };
    let enter_ctrl = selector_pill_menu(
        "set-enter-menu",
        "繁忙时的发送行为",
        enter_label.to_string(),
        vec![("queue".into(), "排队发送".into()), ("steer".into(), "插话发送".into())],
        s.busy_enter_mode.clone(),
        om == Some("set-enter-menu"),
        |s, val| {
            s.busy_enter_mode = val;
            save_settings(s);
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        "繁忙时的发送行为",
        Some("智能体运行时 Enter 键和发送按钮的行为；Cmd/Ctrl+Enter 使用另一行为"),
        enter_ctrl,
        true,
        d,
    ));

    // 10. 性能与用量 (order 30)
    let perf_label = if s.performance_usage == "compact" { "简洁" } else { "详细" };
    let perf_ctrl = selector_pill_menu(
        "set-perf-menu",
        "性能与用量",
        perf_label.to_string(),
        vec![("compact".into(), "简洁".into()), ("detailed".into(), "详细".into())],
        s.performance_usage.clone(),
        om == Some("set-perf-menu"),
        |s, val| {
            s.performance_usage = val;
            save_settings(s);
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        "性能与用量",
        Some("选择性能与用量信息展示的详细程度"),
        perf_ctrl,
        true,
        d,
    ));

    // 11. Session Log 上传 (order 90)
    let session_log_on = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get("session-log-deepseek"))
        .and_then(|ns| ns.value.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if s.settings_ui
        .snapshot
        .as_ref()
        .is_some_and(|sn| sn.namespaces.contains_key("session-log-deepseek"))
        || s.settings_ui.snapshot.is_none()
    {
        c = c.child(flat_divider_row(
            "在使用官方模型 API 时上传 Session Log",
            Some("帮助改进 DeepSeek 模型与产品"),
            toggle_switch("set-session-log", "上传 Session Log", session_log_on, d).on_press(
                move |s: &mut State| {
                    s.mutate_host_setting(
                        "session-log-deepseek",
                        json!([{"op": "set", "path": ["enabled"], "value": !session_log_on}]),
                    );
                },
            ),
            true,
            d,
        ));
    }

    // 12. React 兼容层（普通设置项——非固定底栏）
    let can_open = s.compat_enabled && s.web_url.is_some();
    let compat_hint = if s.compat_enabled {
        "按需在系统浏览器打开官方 Web GUI 渲染 React 插件（未启动时零内存占用）"
    } else {
        "已关闭——按需在浏览器打开官方 Web GUI 渲染 React 插件（关闭时相关插件可能报错）"
    };
    let compat_ctrl = row()
        .gap(10.0)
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
            chip_btn("compat-open".into(), "在浏览器中打开".into(), false, d).on_press(
                move |s: &mut State| {
                    if can_open
                        && let Some(url) = s.web_url.clone()
                    {
                        s.compat_opened_once = true;
                        open_in_browser(&url);
                    } else if !s.compat_enabled {
                        s.settings_ui.status_notice = Some("请先启用 React 兼容层".to_string());
                    }
                },
            ),
        );
    c = c.child(flat_divider_row(
        "React 兼容层（Web GUI 表面）",
        Some(compat_hint),
        compat_ctrl.into(),
        true,
        d,
    ));

    // 12.5 重启后端服务
    c = c.child(flat_divider_row(
        "重启后端服务",
        Some("重新启动后台 Node Host 进程，保留现有会话与设置。"),
        btn_md("gen-restart-host".into(), "重启服务", false, d)
            .on_press(|s: &mut State| {
                s.send(Cmd::RestartHost);
                s.toast_msg = Some(("正在重启后端服务…".into(), s.last_clock + 3.0));
            })
            .into(),
        true,
        d,
    ));

    // 13. 当前版本 (order 100 — 无底边分割线)
    c = c.child(
        row().w_full().py(16.0).child(
            text(format!("当前版本：{}（Rune 原生）", env!("CARGO_PKG_VERSION")))
                .font(type_s14(400.0))
                .color(d.text),
        ),
    );

    c.into()
}

// ── 3. 模型与提供商 (dsh-client-ui-settings-models) ──

fn render_models_section(
    s: &State,
    d: Dsw,
    kit: &rune_kit::Kit,
    popups: &mut Vec<El>,
) -> El {
    let mut c = col().w_full().max_w(720.0).gap(12.0);
    c = c.child(text("模型").font(type_s16(500.0)).color(d.text));
    c = c.child(
        text("填入各提供商的 API 密钥即可使用其模型。")
            .font(type_s14(400.0))
            .color(d.tertiary)
            .wrap(),
    );
    if !s.settings_ui.llm_providers.is_empty() {
        let names: Vec<&str> = s
            .settings_ui
            .llm_providers
            .iter()
            .map(|(id, name)| if name.is_empty() { id.as_str() } else { name.as_str() })
            .take(8)
            .collect();
        let suffix = if s.settings_ui.llm_providers.len() > 8 {
            format!(" 等共 {} 个", s.settings_ui.llm_providers.len())
        } else {
            format!("（共 {} 个）", s.settings_ui.llm_providers.len())
        };
        c = c.child(
            text(format!("已发现 LLM 提供商：{}{}", names.join("、"), suffix))
                .font(type_t11(400.0))
                .color(d.caption)
                .wrap(),
        );
    }

    let prov_list: Vec<(String, String, String, Vec<String>, bool, Option<String>)> =
        if !s.settings_ui.configurable_providers.is_empty() {
            s.settings_ui
                .configurable_providers
                .iter()
                .map(|p| {
                    let is_custom = p.settings_ns == "llm-pi-ai" || !p.declared;
                    (
                        p.provider.clone(),
                        p.display_name.clone(),
                        p.settings_ns.clone(),
                        p.settings_path.clone(),
                        is_custom,
                        p.error.clone(),
                    )
                })
                .collect()
        } else if let Some(cat) = &s.catalog {
            cat.groups
                .iter()
                .map(|g| {
                    (
                        g.id.clone(),
                        if g.name.is_empty() { g.id.clone() } else { g.name.clone() },
                        format!("llm-{}", g.id),
                        Vec::new(),
                        false,
                        None,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };

    let snap_ref = s.settings_ui.snapshot.as_ref();
    let mut rows_col = col().w_full().gap(8.0).pt(6.0);

    for (pid, ptitle, pns, ppath, is_custom, perr) in prov_list {
        let cred_key = resolve_provider_cred_ref(&pid, &pns, &ppath, snap_ref);
        let cred_stat = s.settings_ui.credentials.get(&cred_key);
        let configured = cred_stat.is_some_and(|st| st.configured);
        let readonly_env = cred_stat.is_some_and(|st| st.configured && !st.writable);
        let is_editing = s.settings_ui.editing_provider.as_deref() == Some(pid.as_str());

        let mut card = col()
            .key(format!("mdl-card-{pid}"))
            .w_full()
            .px(14.0)
            .py(12.0)
            .gap(12.0)
            .radius(20.0)
            .fill(d.layer_2)
            .border(0.5, d.border_l4);

        let pid_toggle = pid.clone();
        let pid_del = pid.clone();
        let pns_del = pns.clone();
        let mut head = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(text(ptitle.clone()).font(type_s14(500.0)).color(d.text));
        if is_custom {
            head = head.child(
                row()
                    .px(6.0)
                    .py(1.0)
                    .radius(4.0)
                    .border(0.5, d.border_l3)
                    .child(text("自定义").font(type_t11(400.0)).color(d.tertiary)),
            );
        }
        head = head.child(
            el().w(8.0)
                .h(8.0)
                .radius(4.0)
                .fill(if configured { d.success } else { d.error }),
        );
        if let Some(err) = perr {
            head = head.child(text(err).font(type_t11(400.0)).color(d.error).truncate());
        }
        head = head.child(spacer()).child(
            chip_btn(
                format!("mdl-edit-{pid}"),
                if is_editing { "收起" } else { "编辑" }.into(),
                false,
                d,
            )
            .on_press(move |s: &mut State| {
                if s.settings_ui.editing_provider.as_deref() == Some(pid_toggle.as_str()) {
                    s.settings_ui.editing_provider = None;
                } else {
                    s.settings_ui.editing_provider = Some(pid_toggle.clone());
                    s.settings_ui.selected_provider = pid_toggle.clone();
                    s.settings_ui.edit_advanced_open = false;
                    s.sync_provider_drafts();
                }
            }),
        );
        if is_custom {
            head = head.child(
                row()
                    .key(format!("mdl-del-{pid}"))
                    .role("button")
                    .label(format!("删除 {ptitle}"))
                    .focusable(true)
                    .h(28.0)
                    .px(10.0)
                    .radius(8.0)
                    .center()
                    .border(0.5, d.border_l3)
                    .hover_fill(d.hover_danger)
                    .child(text("删除").font(type_xxs12(400.0)).color(d.error))
                    .on_press(move |s: &mut State| {
                        s.mutate_host_setting(
                            &pns_del,
                            json!([{"op": "unset", "path": ["providers", pid_del.clone()]}]),
                        );
                        if s.settings_ui.editing_provider.as_deref() == Some(pid_del.as_str()) {
                            s.settings_ui.editing_provider = None;
                        }
                        s.send(Cmd::ListConfigurableProviders);
                    }),
            );
        }
        card = card.child(head);

        if is_editing {
            let key_placeholder = if readonly_env {
                "由启动环境提供（只读）"
            } else if configured {
                "已配置——输入新值可替换"
            } else {
                "输入 API 密钥"
            };
            let cred_save = cred_key.clone();
            let cred_unset = cred_key.clone();
            let pns_save = pns.clone();
            let ppath_save = ppath.clone();
            let pns_disc = pns.clone();
            let pid_disc = pid.clone();

            let mut ed = col()
                .w_full()
                .px(16.0)
                .py(14.0)
                .gap(12.0)
                .radius(16.0)
                .fill(d.module_platform)
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(text(ptitle).font(type_s14(500.0)).color(d.text))
                        .child(text(format!("· {pid} ({cred_key})")).font(type_xxs12(400.0)).color(d.tertiary)),
                )
                .child(
                    col()
                        .w_full()
                        .gap(6.0)
                        .child(text("API 密钥").font(type_xxs12(500.0)).color(d.secondary))
                        .child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    row()
                                        .grow(1.0)
                                        .h(34.0)
                                        .px(10.0)
                                        .radius(12.0)
                                        .center_y()
                                        .fill(d.layer_1)
                                        .border(0.5, d.border_l4)
                                        .child(
                                            text_input(&s.settings_ui.api_key_edit, type_xs13(400.0))
                                                .key("mdl-apikey-input")
                                                .label("API 密钥")
                                                .color(d.text)
                                                .placeholder(key_placeholder, d.caption)
                                                .grow(1.0)
                                                .min_w(0.0)
                                                .on_edit(|s: &mut State| &mut s.settings_ui.api_key_edit),
                                        ),
                                )
                                .child(
                                    chip_btn("mdl-apikey-clear".into(), "清除".into(), false, d)
                                        .on_press(move |s: &mut State| {
                                            s.send(Cmd::UnsetCredential { cred_ref: cred_unset.clone() });
                                        }),
                                ),
                        ),
                )
                .child(
                    row()
                        .key("mdl-adv-toggle")
                        .role("button")
                        .label("自定义设置")
                        .focusable(true)
                        .w_full()
                        .pt(8.0)
                        .gap(6.0)
                        .center_y()
                        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
                        .child(
                            icon(
                                if s.settings_ui.edit_advanced_open {
                                    &icons::CHEVRON_DOWN
                                } else {
                                    &icons::CHEVRON_RIGHT
                                },
                                12.0,
                            )
                            .color(d.secondary),
                        )
                        .child(text("自定义设置").font(type_xxs12(500.0)).color(d.secondary))
                        .on_press(|s: &mut State| {
                            s.settings_ui.edit_advanced_open = !s.settings_ui.edit_advanced_open;
                        }),
                );

            if s.settings_ui.edit_advanced_open {
                ed = ed.child(
                    col()
                        .w_full()
                        .gap(8.0)
                        .child(text("API 地址").font(type_xxs12(500.0)).color(d.secondary))
                        .child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    row()
                                        .grow(1.0)
                                        .h(34.0)
                                        .px(10.0)
                                        .radius(12.0)
                                        .center_y()
                                        .fill(d.layer_1)
                                        .border(0.5, d.border_l4)
                                        .child(
                                            text_input(&s.settings_ui.base_url_edit, type_xs13(400.0))
                                                .key("mdl-baseurl-input")
                                                .label("API 地址")
                                                .color(d.text)
                                                .placeholder("提供商默认", d.caption)
                                                .grow(1.0)
                                                .min_w(0.0)
                                                .on_edit(|s: &mut State| &mut s.settings_ui.base_url_edit),
                                        ),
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
                                            settings_ns: pns_disc.clone(),
                                            provider: Some(pid_disc.clone()),
                                            base_url: if url.is_empty() { None } else { Some(url) },
                                            api: None,
                                            api_key: if key.is_empty() { None } else { Some(key) },
                                        });
                                    }),
                                ),
                        ),
                );
                if let Some(err) = &s.settings_ui.discover_err {
                    ed = ed.child(text(err.clone()).font(type_t11(400.0)).color(d.error).wrap());
                }
                if !s.settings_ui.discovered_models.is_empty() {
                    let mut disc_box = col().w_full().gap(4.0);
                    disc_box = disc_box.child(
                        text(format!("远端发现 {} 个模型：", s.settings_ui.discovered_models.len()))
                            .font(type_t11(500.0))
                            .color(d.blue),
                    );
                    for dm in &s.settings_ui.discovered_models {
                        let mut specs = Vec::new();
                        if let Some(cw) = dm.context_window {
                            specs.push(format!("{}K", cw / 1000));
                        }
                        if !dm.input_modalities.is_empty() {
                            specs.push(dm.input_modalities.join("+"));
                        }
                        disc_box = disc_box.child(
                            row()
                                .w_full()
                                .px(10.0)
                                .py(6.0)
                                .gap(8.0)
                                .radius(10.0)
                                .fill(d.layer_1)
                                .child(
                                    text(dm.name.clone().unwrap_or_else(|| dm.id.clone()))
                                        .font(type_xxs12(500.0))
                                        .color(d.text),
                                )
                                .child(
                                    text(dm.id.clone())
                                        .font(type_t11(400.0))
                                        .color(d.tertiary)
                                        .truncate()
                                        .grow(1.0)
                                        .min_w(0.0),
                                )
                                .child(text(specs.join(" · ")).font(type_t11(400.0)).color(d.secondary)),
                        );
                    }
                    ed = ed.child(disc_box);
                }
                ed = ed.child(models_editor_block("mdl-edit-m", &s.settings_ui.edit_models, d, true));
            }

            ed = ed.child(
                row()
                    .w_full()
                    .pt(4.0)
                    .gap(8.0)
                    .child(spacer())
                    .child(
                        btn_md("mdl-edit-cancel".into(), "取消", false, d)
                            .on_press(|s: &mut State| s.settings_ui.editing_provider = None),
                    )
                    .child(
                        btn_md("mdl-edit-save".into(), "保存", true, d).on_press(
                            move |s: &mut State| {
                                let k = s.settings_ui.api_key_edit.text.trim().to_string();
                                if !k.is_empty() {
                                    s.send(Cmd::SetCredential { cred_ref: cred_save.clone(), value: k });
                                    s.settings_ui.api_key_edit = TextEdit::default();
                                }
                                if !ppath_save.is_empty() || !pns_save.is_empty() {
                                    let mut full_path = ppath_save.clone();
                                    full_path.push("baseURL".to_string());
                                    let url = s.settings_ui.base_url_edit.text.trim().to_string();
                                    let mut ops = vec![if url.is_empty() {
                                        json!({"op": "unset", "path": full_path})
                                    } else {
                                        json!({"op": "set", "path": full_path, "value": url})
                                    }];
                                    let had_models = s
                                        .settings_ui
                                        .snapshot
                                        .as_ref()
                                        .and_then(|sn| sn.namespaces.get(&pns_save))
                                        .and_then(|n| {
                                            let mut cur = &n.value;
                                            for seg in &ppath_save {
                                                cur = cur.get(seg)?;
                                            }
                                            cur.get("models").and_then(Value::as_array)
                                        })
                                        .is_some_and(|a| !a.is_empty());
                                    if !s.settings_ui.edit_models.is_empty() || had_models {
                                        let mut m_path = ppath_save.clone();
                                        m_path.push("models".to_string());
                                        ops.push(json!({
                                            "op": "set",
                                            "path": m_path,
                                            "value": serialize_custom_models(&s.settings_ui.edit_models)
                                        }));
                                    }
                                    s.mutate_host_setting(&pns_save, Value::Array(ops));
                                }
                            },
                        ),
                    ),
            );
            card = card.child(ed);
        }

        rows_col = rows_col.child(card);
    }

    c = c.child(rows_col);

    // 底部虚线添加提供商按钮 / 展开卡片
    if !s.settings_ui.custom_provider_open {
        c = c.child(
            row()
                .key("models-custom-toggle")
                .role("button")
                .label("添加模型提供商")
                .focusable(true)
                .w_full()
                .h(44.0)
                .radius(16.0)
                .center()
                .border(1.0, d.border_l3)
                .hover_fill(d.hover)
                .child(text("+ 添加模型提供商").font(type_s14(400.0)).color(d.secondary))
                .on_press(|s: &mut State| s.settings_ui.custom_provider_open = true),
        );
    } else {
        let mut add_card = col()
            .w_full()
            .px(16.0)
            .py(14.0)
            .gap(12.0)
            .radius(16.0)
            .fill(d.module_platform);

        let is_third = s.settings_ui.custom_add_tab != "custom";
        let seg = row()
            .w_full()
            .px(4.0)
            .py(4.0)
            .gap(2.0)
            .radius(12.0)
            .fill(d.hover)
            .child(
                row()
                    .key("mdl-add-tab-3p")
                    .role("button")
                    .label("第三方模型提供商")
                    .focusable(true)
                    .grow(1.0)
                    .h(28.0)
                    .radius(8.0)
                    .center()
                    .fill(if is_third { d.layer_1 } else { Color::TRANSPARENT })
                    .child(text("第三方模型提供商").font(type_xs13(500.0)).color(d.text))
                    .on_press(|s: &mut State| s.settings_ui.custom_add_tab = "third-party".to_string()),
            )
            .child(
                row()
                    .key("mdl-add-tab-custom")
                    .role("button")
                    .label("自定义模型 API")
                    .focusable(true)
                    .grow(1.0)
                    .h(28.0)
                    .radius(8.0)
                    .center()
                    .fill(if !is_third { d.layer_1 } else { Color::TRANSPARENT })
                    .child(text("自定义模型 API").font(type_xs13(500.0)).color(d.text))
                    .on_press(|s: &mut State| s.settings_ui.custom_add_tab = "custom".to_string()),
            );
        add_card = add_card.child(seg);

        if is_third {
            let third_parties = vec![
                ("openai".to_string(), "OpenAI".to_string()),
                ("anthropic".to_string(), "Anthropic".to_string()),
                ("google".to_string(), "Google Gemini".to_string()),
                ("stepfun".to_string(), "StepFun".to_string()),
                ("minimax-cn".to_string(), "MiniMax CN".to_string()),
                ("kimi-coding".to_string(), "Kimi Coding".to_string()),
            ];
            let cur_tp_lbl = third_parties
                .iter()
                .find(|(id, _)| id == &s.settings_ui.custom_third_party_provider)
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| s.settings_ui.custom_third_party_provider.clone());
            let tp_sel = selector_pill_menu(
                "mdl-add-tp-menu",
                "选择第三方提供商",
                cur_tp_lbl,
                third_parties,
                s.settings_ui.custom_third_party_provider.clone(),
                s.settings_ui.open_menu.as_deref() == Some("mdl-add-tp-menu"),
                |s, val| s.settings_ui.custom_third_party_provider = val,
                d,
                kit,
                popups,
            );
            add_card = add_card
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(text("提供商").font(type_xs13(500.0)).color(d.secondary))
                        .child(spacer())
                        .child(tp_sel),
                )
                .child(
                    row()
                        .w_full()
                        .h(34.0)
                        .px(10.0)
                        .radius(12.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.5, d.border_l4)
                        .child(
                            text_input(&s.settings_ui.custom_key_edit, type_xs13(400.0))
                                .key("mdl-3p-key")
                                .label("API 密钥")
                                .color(d.text)
                                .placeholder("输入 API 密钥", d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.settings_ui.custom_key_edit),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(spacer())
                        .child(
                            btn_md("mdl-add-cancel".into(), "取消", false, d)
                                .on_press(|s: &mut State| s.settings_ui.custom_provider_open = false),
                        )
                        .child(
                            btn_md("mdl-3p-save".into(), "保存密钥", true, d).on_press(
                                |s: &mut State| {
                                    let pid = s.settings_ui.custom_third_party_provider.clone();
                                    let key = s.settings_ui.custom_key_edit.text.trim().to_string();
                                    if key.is_empty() {
                                        s.settings_ui.status_notice = Some("请输入 API 密钥".to_string());
                                        return;
                                    }
                                    let cred_ref = resolve_provider_cred_ref(
                                        &pid,
                                        &format!("llm-{pid}"),
                                        &[],
                                        s.settings_ui.snapshot.as_ref(),
                                    );
                                    s.send(Cmd::SetCredential { cred_ref, value: key });
                                    s.settings_ui.custom_key_edit = TextEdit::default();
                                    s.settings_ui.custom_provider_open = false;
                                },
                            ),
                        ),
                );
        } else {
            let api_label = match s.settings_ui.custom_api.as_str() {
                "anthropic-messages" => "Anthropic Messages",
                "openai-responses" => "OpenAI Responses",
                _ => "OpenAI Chat Completions",
            };
            let api_menu = selector_pill_menu(
                "mdl-custom-api-menu",
                "API 协议",
                api_label.to_string(),
                vec![
                    ("openai-completions".into(), "OpenAI Chat Completions".into()),
                    ("openai-responses".into(), "OpenAI Responses".into()),
                    ("anthropic-messages".into(), "Anthropic Messages".into()),
                ],
                s.settings_ui.custom_api.clone(),
                s.settings_ui.open_menu.as_deref() == Some("mdl-custom-api-menu"),
                |s, val| s.settings_ui.custom_api = val,
                d,
                kit,
                popups,
            );
            add_card = add_card
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            row()
                                .grow(1.0)
                                .h(34.0)
                                .px(10.0)
                                .radius(12.0)
                                .center_y()
                                .fill(d.layer_1)
                                .border(0.5, d.border_l4)
                                .child(
                                    text_input(&s.settings_ui.custom_id_edit, type_xs13(400.0))
                                        .key("mdl-custom-id")
                                        .label("Provider ID")
                                        .color(d.text)
                                        .placeholder("Provider ID（如 my-proxy）", d.caption)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .on_edit(|s: &mut State| &mut s.settings_ui.custom_id_edit),
                                ),
                        )
                        .child(
                            row()
                                .grow(1.0)
                                .h(34.0)
                                .px(10.0)
                                .radius(12.0)
                                .center_y()
                                .fill(d.layer_1)
                                .border(0.5, d.border_l4)
                                .child(
                                    text_input(&s.settings_ui.custom_name_edit, type_xs13(400.0))
                                        .key("mdl-custom-name")
                                        .label("显示名称")
                                        .color(d.text)
                                        .placeholder("显示名称", d.caption)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .on_edit(|s: &mut State| &mut s.settings_ui.custom_name_edit),
                                ),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .h(34.0)
                        .px(10.0)
                        .radius(12.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.5, d.border_l4)
                        .child(
                            text_input(&s.settings_ui.custom_url_edit, type_xs13(400.0))
                                .key("mdl-custom-url")
                                .label("API 地址")
                                .color(d.text)
                                .placeholder("https://api.example.com/v1", d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.settings_ui.custom_url_edit),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(api_menu)
                        .child(
                            row()
                                .grow(1.0)
                                .h(34.0)
                                .px(10.0)
                                .radius(12.0)
                                .center_y()
                                .fill(d.layer_1)
                                .border(0.5, d.border_l4)
                                .child(
                                    text_input(&s.settings_ui.custom_key_edit, type_xs13(400.0))
                                        .key("mdl-custom-key")
                                        .label("API Key（可选）")
                                        .color(d.text)
                                        .placeholder("API Key（可选）", d.caption)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .on_edit(|s: &mut State| &mut s.settings_ui.custom_key_edit),
                                ),
                        ),
                )
                .child(models_editor_block("mdl-custom-m", &s.settings_ui.custom_models, d, false))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(spacer())
                        .child(
                            btn_md("mdl-custom-cancel".into(), "取消", false, d)
                                .on_press(|s: &mut State| s.settings_ui.custom_provider_open = false),
                        )
                        .child(
                            btn_md("mdl-custom-save".into(), "创建提供商", true, d).on_press(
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
                                    let env_ref = derive_key_ref(&pid);
                                    let models = serialize_custom_models(&s.settings_ui.custom_models);
                                    s.mutate_host_setting(
                                        "llm-pi-ai",
                                        json!([{
                                            "op": "set",
                                            "path": ["providers", pid.clone()],
                                            "value": {
                                                "displayName": disp,
                                                "baseUrl": url,
                                                "api": api,
                                                "apiKeyEnv": env_ref,
                                                "models": models
                                            }
                                        }]),
                                    );
                                    let key = s.settings_ui.custom_key_edit.text.trim().to_string();
                                    if !key.is_empty() {
                                        s.send(Cmd::SetCredential {
                                            cred_ref: env_ref,
                                            value: key,
                                        });
                                    }
                                    s.settings_ui.custom_models.clear();
                                    s.settings_ui.custom_provider_open = false;
                                    s.settings_ui.editing_provider = Some(pid.clone());
                                    s.settings_ui.selected_provider = pid;
                                    s.send(Cmd::ListConfigurableProviders);
                                },
                            ),
                        ),
                );
        }
        c = c.child(add_card);
    }

    c.into()
}

// ── 4. 内置插件 (dsh-client-ui-settings-plugin-inventory 1:1) ──

struct InventoryCardModel {
    key_id: String,
    title: String,
    desc: String,
    module_name: String,
    entry_id: String,
    status_pill: Option<(String, Color, Color)>,
    source_desc: String,
    config_state: String,
    run_state: String,
}

fn render_inventory_grid(
    cards: &[InventoryCardModel],
    expanded_set: &HashSet<String>,
    d: Dsw,
) -> El {
    let mut grid = col().w_full().gap(10.0);
    for pair in cards.chunks(2) {
        let mut r = row().w_full().gap(10.0);
        for item in pair {
            let expanded = expanded_set.contains(&item.key_id);
            let k_click = item.key_id.clone();
            let mut card = col()
                .key(format!("inv-card-{}", item.key_id))
                .grow(1.0)
                .min_w(0.0)
                .radius(20.0)
                .clip_rounded(20.0)
                .fill(d.layer_2)
                .border(0.5, d.border_l4);

            let mut head_left = col().grow(1.0).min_w(0.0).gap(3.0);
            let mut title_row = row().w_full().gap(6.0).center_y();
            title_row = title_row.child(
                text(item.title.clone())
                    .font(type_s14(500.0))
                    .color(d.text)
                    .truncate(),
            );
            let stripped_eid = item.entry_id.strip_prefix("include:").unwrap_or(&item.entry_id);
            if !item.entry_id.is_empty() && stripped_eid != item.title {
                title_row = title_row.child(
                    row()
                        .px(6.0)
                        .py(1.0)
                        .radius(4.0)
                        .fill(d.module_platform)
                        .child(
                            text(item.entry_id.clone())
                                .font(mono_style(11.0, 14.0))
                                .color(d.tertiary)
                                .truncate(),
                        ),
                );
            }
            head_left = head_left.child(title_row);
            if !item.desc.is_empty() && item.desc != item.title {
                head_left = head_left.child(
                    text(item.desc.clone())
                        .font(type_xxs12(400.0))
                        .color(d.tertiary)
                        .wrap(),
                );
            }

            let mut head_btn = row()
                .role("button")
                .label(item.title.clone())
                .focusable(true)
                .w_full()
                .min_h(52.0)
                .px(14.0)
                .py(12.0)
                .gap(8.0)
                .center_y()
                .hover_fill(d.hover)
                .child(head_left);
            if let Some((pill_lbl, pill_bg, pill_fg)) = &item.status_pill {
                head_btn = head_btn.child(
                    row()
                        .px(8.0)
                        .py(2.0)
                        .radius(10.0)
                        .fill(*pill_bg)
                        .child(text(pill_lbl.clone()).font(type_t11(500.0)).color(*pill_fg)),
                );
            }
            head_btn = head_btn
                .child(
                    icon(
                        if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT },
                        12.0,
                    )
                    .color(d.tertiary),
                )
                .on_press(move |s: &mut State| {
                    if !s.settings_ui.expanded_inventory_cards.remove(&k_click) {
                        s.settings_ui.expanded_inventory_cards.insert(k_click.clone());
                    }
                });
            card = card.child(head_btn);

            if expanded {
                let mut details = col()
                    .w_full()
                    .px(14.0)
                    .py(10.0)
                    .gap(6.0)
                    .fill(d.module_platform)
                    .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2);
                for (k, v) in [
                    ("完整名称", item.module_name.as_str()),
                    ("来自", item.source_desc.as_str()),
                    ("配置状态", item.config_state.as_str()),
                    ("运行状态", item.run_state.as_str()),
                ] {
                    if !v.is_empty() {
                        details = details.child(
                            row()
                                .w_full()
                                .gap(10.0)
                                .child(text(k).font(type_t11(400.0)).color(d.tertiary).w(64.0))
                                .child(text(v).font(type_xxs12(400.0)).color(d.secondary).grow(1.0).min_w(0.0).wrap()),
                        );
                    }
                }
                card = card.child(details);
            }

            r = r.child(card);
        }
        if pair.len() == 1 {
            r = r.child(el().grow(1.0).min_w(0.0));
        }
        grid = grid.child(r);
    }
    grid.into()
}

fn render_plugins_settings_section(
    s: &State,
    d: Dsw,
    kit: &rune_kit::Kit,
    popups: &mut Vec<El>,
) -> El {
    let mut c = col().w_full().max_w(760.0).gap(12.0);
    c = c.child(text("内置插件").font(type_s16(600.0)).color(d.text));
    c = c.child(
        text("查看内置部署的插件列表")
            .font(type_xs13(400.0))
            .color(d.tertiary),
    );

    // Search input
    let q_raw = s.settings_ui.inventory_search_edit.text.trim().to_string();
    let q = q_raw.to_lowercase();
    c = c.child(
        row()
            .w_full()
            .h(36.0)
            .px(12.0)
            .gap(8.0)
            .radius(12.0)
            .center_y()
            .fill(d.layer_1)
            .border(0.5, d.border_l4)
            .child(icon(&icons::SEARCH, 14.0).color(d.tertiary))
            .child(
                text_input(&s.settings_ui.inventory_search_edit, type_xs13(400.0))
                    .key("inv-search-input")
                    .label("搜索插件")
                    .color(d.text)
                    .placeholder("搜索插件", d.caption)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut State| &mut s.settings_ui.inventory_search_edit),
            )
            .child(if !q_raw.is_empty() {
                row()
                    .key("inv-search-clear")
                    .role("button")
                    .label("清除插件搜索")
                    .focusable(true)
                    .w(20.0)
                    .h(20.0)
                    .radius(10.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::CLOSE, 10.0).color(d.secondary))
                    .on_press(|s: &mut State| s.settings_ui.inventory_search_edit = TextEdit::default())
                    .into()
            } else {
                el().w(0.0).h(0.0).into()
            }),
    );

    let Some(inv) = &s.plugins_ui.inventory else {
        c = c.child(text("正在加载内置插件清单…").font(type_xs13(400.0)).color(d.tertiary).py(12.0));
        return c.into();
    };

    // Group 1: 会话插件 (Agent preset scoped)
    let mut session_cards = Vec::new();
    let mut preset_switcher: El = el().into();
    if !inv.agent_presets.is_empty() {
        let sel_pid = if !s.settings_ui.inventory_preset_id.is_empty()
            && inv.agent_presets.iter().any(|p| p.id == s.settings_ui.inventory_preset_id)
        {
            s.settings_ui.inventory_preset_id.clone()
        } else {
            inv.agent_presets
                .iter()
                .find(|p| p.is_default)
                .unwrap_or(&inv.agent_presets[0])
                .id
                .clone()
        };
        let preset_opts: Vec<(String, String)> = inv
            .agent_presets
            .iter()
            .map(|p| {
                let (zh, _) = preset_display(&p.id, &p.name);
                let lbl = if p.is_default { format!("{zh}（默认）") } else { zh };
                (p.id.clone(), lbl)
            })
            .collect();
        let cur_preset_lbl = preset_opts
            .iter()
            .find(|(id, _)| id == &sel_pid)
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| sel_pid.clone());
        preset_switcher = selector_pill_menu(
            "inv-preset-menu",
            "选择会话预设",
            cur_preset_lbl,
            preset_opts,
            sel_pid.clone(),
            s.settings_ui.open_menu.as_deref() == Some("inv-preset-menu"),
            |s, val| s.settings_ui.inventory_preset_id = val,
            d,
            kit,
            popups,
        );

        if let Some(active_p) = inv.agent_presets.iter().find(|p| p.id == sel_pid) {
            let (zh_p, _) = preset_display(&active_p.id, &active_p.name);
            for (idx, r) in active_p.rows.iter().enumerate() {
                let raw_title = r.title.trim();
                let title = if !raw_title.is_empty() && raw_title != r.module_name {
                    raw_title.to_string()
                } else {
                    module_short_name(&r.module_name)
                };
                if !q.is_empty()
                    && !title.to_lowercase().contains(&q)
                    && !r.module_name.to_lowercase().contains(&q)
                    && !r.description.to_lowercase().contains(&q)
                {
                    continue;
                }
                let status_pill = if r.error.is_some() {
                    Some(("启动失败".into(), d.error_bg, d.error))
                } else if r.enabled == "false" {
                    Some(("已停用".into(), d.module_platform, d.secondary))
                } else if r.condition.is_some() {
                    Some(("条件启用".into(), d.warn_bg, d.warn_label))
                } else {
                    None
                };
                session_cards.push(InventoryCardModel {
                    key_id: format!("sp-{idx}-{}", r.module_name),
                    title,
                    desc: r.description.clone(),
                    module_name: r.module_name.clone(),
                    entry_id: r.entry_id.clone().unwrap_or_default(),
                    status_pill,
                    source_desc: zh_p.clone(),
                    config_state: if r.enabled == "false" { "已停用".into() } else { "已启用".into() },
                    run_state: r.fiber_phase.clone().unwrap_or_else(|| "运行中".into()),
                });
            }
        }
    }

    let sess_count = session_cards.len();
    let sess_open = s.settings_ui.session_plugins_open || !q.is_empty();
    let mut sess_block = col()
        .w_full()
        .pt(14.0)
        .gap(10.0)
        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2);
    let sess_hdr = row()
        .w_full()
        .min_h(36.0)
        .center_y()
        .child(
            row()
                .key("inv-group-session")
                .role("button")
                .label("展开或收起会话插件")
                .focusable(true)
                .gap(8.0)
                .center_y()
                .hover_fill(d.hover)
                .radius(8.0)
                .px(4.0)
                .py(4.0)
                .child(
                    icon(
                        if sess_open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT },
                        12.0,
                    )
                    .color(d.secondary),
                )
                .child(text("会话插件").font(type_s14(500.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.settings_ui.session_plugins_open = !s.settings_ui.session_plugins_open;
                }),
        )
        .child(spacer())
        .child(preset_switcher);
    sess_block = sess_block.child(sess_hdr).child(
        text(format!("由 Agent 预设按会话组成 · {sess_count} 个"))
            .font(type_xxs12(400.0))
            .color(d.tertiary)
            .pl(20.0),
    );
    if sess_open && sess_count > 0 {
        sess_block = sess_block.child(render_inventory_grid(
            &session_cards,
            &s.settings_ui.expanded_inventory_cards,
            d,
        ));
    }
    c = c.child(sess_block);

    // Group 2: 全局插件 (Collapsed by default, auto-expands during search)
    let mut global_cards = Vec::new();
    let mut fail_count = 0usize;
    for (idx, p) in inv.entries.iter().enumerate() {
        let raw_title = p.title.trim();
        let title = if !raw_title.is_empty() && raw_title != p.module_name {
            raw_title.to_string()
        } else {
            module_short_name(&p.module_name)
        };
        if !q.is_empty()
            && !title.to_lowercase().contains(&q)
            && !p.module_name.to_lowercase().contains(&q)
            && !p.entry_id.to_lowercase().contains(&q)
            && !p.description.to_lowercase().contains(&q)
        {
            continue;
        }
        if p.error.is_some() {
            fail_count += 1;
        }
        let status_pill = if p.error.is_some() {
            Some(("启动失败".into(), d.error_bg, d.error))
        } else if !p.enabled {
            Some(("已停用".into(), d.module_platform, d.secondary))
        } else {
            None
        };
        global_cards.push(InventoryCardModel {
            key_id: format!("gl-{idx}-{}", p.entry_id),
            title,
            desc: p.description.clone(),
            module_name: p.module_name.clone(),
            entry_id: p.entry_id.clone(),
            status_pill,
            source_desc: "全局清单".into(),
            config_state: if p.enabled { "已启用".into() } else { "已停用".into() },
            run_state: if let Some(err) = &p.error {
                err.clone()
            } else if p.fiber_phase.is_some() {
                "运行中".into()
            } else if p.enabled {
                "未运行".into()
            } else {
                "已停用".into()
            },
        });
    }

    let global_open = s.settings_ui.global_plugins_open || !q.is_empty();
    let mut global_block = col()
        .w_full()
        .pt(14.0)
        .gap(10.0)
        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2);
    global_block = global_block
        .child(
            row()
                .key("inv-group-global")
                .role("button")
                .label("展开或收起全局插件")
                .focusable(true)
                .gap(8.0)
                .center_y()
                .hover_fill(d.hover)
                .radius(8.0)
                .px(4.0)
                .py(4.0)
                .child(
                    icon(
                        if global_open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT },
                        12.0,
                    )
                    .color(d.secondary),
                )
                .child(text("全局插件").font(type_s14(500.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.settings_ui.global_plugins_open = !s.settings_ui.global_plugins_open;
                }),
        )
        .child(
            text(if fail_count > 0 {
                format!("系统与所有会话共用 · {} 个 · {} 个失败", global_cards.len(), fail_count)
            } else {
                format!("系统与所有会话共用 · {} 个", global_cards.len())
            })
            .font(type_xxs12(400.0))
            .color(if fail_count > 0 { d.error } else { d.tertiary })
            .pl(20.0),
        );
    if global_open && !global_cards.is_empty() {
        global_block = global_block.child(render_inventory_grid(
            &global_cards,
            &s.settings_ui.expanded_inventory_cards,
            d,
        ));
    }
    c = c.child(global_block);

    c.into()
}

// ── 5. Agent 预设 (dsh-client-ui-agent-preset) ──

fn render_preset_cards_grid(
    items: &[(String, String, String, bool)],
    builtin: bool,
    selected_default: Option<&str>,
    s: &State,
    d: Dsw,
) -> El {
    let mut grid = col().w_full().gap(12.0);
    for pair in items.chunks(2) {
        let mut r = row().w_full().gap(12.0);
        for (id, name, raw_desc, is_def) in pair {
            let (title, zh_desc) = preset_display(id, name);
            let desc = if !zh_desc.is_empty() { zh_desc } else { raw_desc.clone() };
            let effective_def = selected_default.map(|x| x == id.as_str()).unwrap_or(*is_def);
            let expanded = s.settings_ui.preset_expanded.as_deref() == Some(id.as_str());
            let id_def = id.clone();
            let id_exp = id.clone();
            let id_guide = id.clone();

            let mut card = col()
                .key(format!("preset-card-{id}"))
                .grow(1.0)
                .min_w(0.0)
                .radius(20.0)
                .clip_rounded(20.0)
                .fill(if effective_def { d.module_platform } else { d.layer_2 })
                .border(
                    if effective_def { 1.0 } else { 0.5 },
                    if effective_def { d.selected_border } else { d.border_l4 },
                );

            let top_main = col()
                .role("button")
                .label(format!("设为默认：{title}"))
                .focusable(true)
                .w_full()
                .px(16.0)
                .pt(14.0)
                .pb(12.0)
                .gap(10.0)
                .hover_fill(d.hover)
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(text(title.clone()).font(type_s14(600.0)).color(d.text))
                        .child(if effective_def {
                            row()
                                .px(8.0)
                                .py(2.0)
                                .radius(10.0)
                                .fill(d.brand_primary)
                                .child(text("新任务默认").font(type_t11(500.0)).color(d.inverted_fg))
                        } else {
                            row()
                                .px(8.0)
                                .py(2.0)
                                .radius(10.0)
                                .border(0.5, d.border_l4)
                                .child(
                                    text(if builtin { "内置" } else { "自定义" })
                                        .font(type_t11(500.0))
                                        .color(d.tertiary),
                                )
                        })
                        .child(spacer())
                        .child(text(id.clone()).font(mono_style(11.0, 14.0)).color(d.tertiary)),
                )
                .child(
                    text(if desc.is_empty() { "标准工具配置与运行规则".to_string() } else { desc })
                        .font(type_xs13(400.0))
                        .color(d.secondary)
                        .wrap(),
                )
                .on_press(move |s: &mut State| {
                    let rev = s
                        .settings_ui
                        .snapshot
                        .as_ref()
                        .and_then(|sn| sn.namespaces.get("agent-preset-registry"))
                        .map(|n| n.revision);
                    s.send(Cmd::UpdateSettings {
                        ns: "agent-preset-registry".to_string(),
                        patch: json!({"selectedDefault": id_def.clone()}),
                        expected_revision: rev,
                    });
                });

            card = card.child(top_main).child(
                row()
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .gap(4.0)
                    .center_y()
                    .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
                    .child(
                        row()
                            .key(format!("preset-guide-{id}"))
                            .role("button")
                            .label("模式说明")
                            .focusable(true)
                            .h(28.0)
                            .px(8.0)
                            .radius(8.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(text("模式说明").font(type_xxs12(400.0)).color(d.tertiary))
                            .on_press(move |s: &mut State| {
                                s.settings_ui.preset_guide_open = if s.settings_ui.preset_guide_open.as_deref() == Some(id_guide.as_str()) {
                                    None
                                } else {
                                    Some(id_guide.clone())
                                };
                            }),
                    )
                    .child(spacer())
                    .child(
                        row()
                            .key(format!("preset-view-{id}"))
                            .role("button")
                            .label("查看配置")
                            .focusable(true)
                            .w(28.0)
                            .h(28.0)
                            .radius(8.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(icon(&icons::EYE, 14.0).color(d.tertiary))
                            .on_press(move |s: &mut State| {
                                if s.settings_ui.preset_expanded.as_deref() == Some(id_exp.as_str()) {
                                    s.settings_ui.preset_expanded = None;
                                } else {
                                    s.settings_ui.preset_expanded = Some(id_exp.clone());
                                    if !s.settings_ui.preset_details.contains_key(&id_exp)
                                        && !s.settings_ui.preset_loading.contains(&id_exp)
                                    {
                                        s.settings_ui.preset_loading.insert(id_exp.clone());
                                        s.send(Cmd::ReadAgentPreset {
                                            preset_id: id_exp.clone(),
                                        });
                                    }
                                }
                            }),
                    ),
            );

            if expanded {
                let raw = if s.settings_ui.preset_loading.contains(id) {
                    "加载配置中…".to_string()
                } else {
                    match s.settings_ui.preset_details.get(id) {
                        Some(Ok(content)) if !content.trim().is_empty() => content.clone(),
                        Some(Err(err)) => {
                            if raw_desc.is_empty() {
                                format!("读取预设配置失败：{err}")
                            } else {
                                format!("读取预设配置失败：{err}\n\n{raw_desc}")
                            }
                        }
                        _ if !raw_desc.is_empty() => raw_desc.clone(),
                        _ => "暂无详细配置数据。".to_string(),
                    }
                };
                card = card.child(
                    col()
                        .w_full()
                        .px(12.0)
                        .py(10.0)
                        .fill(d.module_platform)
                        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
                        .child(text(raw).font(mono_style(11.5, 16.0)).color(d.secondary).wrap().selectable(true)),
                );
            } else if s.settings_ui.preset_guide_open.as_deref() == Some(id.as_str()) {
                let guide = match id.as_str() {
                    "standard" => "内置标准模式，提供文件读写、终端命令与网页检索工具。",
                    "ptc" => "Programmatic Tool Calling，适合在隔离代码中批量组合调用工具。",
                    "minimal" => "精简上下文占用，适合纯代码问答与快速文件查看。",
                    "cordis" => "创造模式，启用插件脚手架、预设创建与扩展开发工具。",
                    _ => "自定义模式配置，可在创建新会话时切换选用。",
                };
                card = card.child(
                    col()
                        .w_full()
                        .px(14.0)
                        .py(10.0)
                        .fill(d.module_platform)
                        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
                        .child(text(guide).font(type_xxs12(400.0)).color(d.secondary).wrap()),
                );
            }

            r = r.child(card);
        }
        if pair.len() == 1 {
            r = r.child(el().grow(1.0).min_w(0.0));
        }
        grid = grid.child(r);
    }
    grid.into()
}

fn render_agent_presets_section(s: &State, d: Dsw) -> El {
    let mut c = col().w_full().max_w(720.0).gap(12.0);
    c = c.child(text("Agent 预设").font(type_s16(600.0)).color(d.text));
    c = c.child(
        text("选择 Agent 的工具和工作方式。日常任务用「标准模式」，扩展 DSH 的能力用「创造模式」。")
            .font(type_xs13(400.0))
            .color(d.tertiary)
            .wrap(),
    );

    let selected_default = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get("agent-preset-registry"))
        .and_then(|ns| ns.value.get("selectedDefault"))
        .and_then(Value::as_str);

    let mut builtin_list = Vec::new();
    let mut custom_list = Vec::new();
    for item in &s.agent_presets {
        if matches!(item.0.as_str(), "standard" | "ptc" | "minimal" | "cordis") {
            builtin_list.push(item.clone());
        } else {
            custom_list.push(item.clone());
        }
    }

    if !builtin_list.is_empty() {
        c = c.child(
            col()
                .w_full()
                .pt(8.0)
                .gap(10.0)
                .child(text("内置").font(type_xxs12(600.0)).color(d.tertiary))
                .child(render_preset_cards_grid(&builtin_list, true, selected_default, s, d)),
        );
    }

    let mut custom_sec = col()
        .w_full()
        .pt(10.0)
        .gap(10.0)
        .child(text("自定义").font(type_xxs12(600.0)).color(d.tertiary));
    if !custom_list.is_empty() {
        custom_sec = custom_sec.child(render_preset_cards_grid(&custom_list, false, selected_default, s, d));
    }
    custom_sec = custom_sec.child(
        row()
            .key("preset-creator-draft")
            .role("button")
            .label("让 Agent 帮我创建预设模式")
            .focusable(true)
            .w_full()
            .h(44.0)
            .radius(16.0)
            .center()
            .border(1.0, d.border_l3)
            .hover_fill(d.hover)
            .child(text("+ 让 Agent 帮我创建预设模式").font(type_s14(400.0)).color(d.secondary))
            .on_press(|s: &mut State| {
                s.settings_open = false;
                s.input = text_edit_from("请帮我创建一个新的自定义 Agent 预设模式：");
            }),
    );
    c = c.child(custom_sec);

    c.into()
}

// ── 设置主弹窗 (dsh-client-ui-settings-general SettingsPanel 1:1) ──

pub(crate) fn settings_dialog(s: &State, layers: &mut Vec<El>) {
    if !s.settings_open {
        return;
    }
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let mut modal_popups = Vec::new();

    let signed_in = !s.account_name.is_empty()
        || !s.account_contact.is_empty()
        || s.settings_ui
            .account_state
            .as_ref()
            .is_some_and(|st| st.status == "credential-stored")
        || s.settings_nav == "账号与余额";

    let mut nav_items: Vec<(&str, &str, &'static rune::Icon)> = Vec::new();
    if signed_in {
        nav_items.push(("account", "账号与余额", &icons::USER));
    }
    nav_items.extend([
        ("general", "通用设置", &icons::SETTINGS_REGULAR),
        ("models", "模型", &icons::SPARKLE),
        ("plugins", "内置插件", &icons::PLUGIN_PINWHEEL),
        ("presets", "Agent 预设", &icons::AGENT_PRESET),
    ]);

    let mut nav_list = col().w_full().gap(4.0);
    for (id, lbl, ic) in nav_items {
        let on = s.settings_nav == lbl;
        let lbl_owned = lbl.to_string();
        nav_list = nav_list.child(
            row()
                .key(format!("snav-{id}"))
                .role("button")
                .label(lbl)
                .focusable(true)
                .w_full()
                .h(40.0)
                .pl(12.0)
                .pr(16.0)
                .gap(8.0)
                .radius(12.0)
                .center_y()
                .fill(if on { d.sidebar_nav_active } else { Color::TRANSPARENT })
                .hover_fill(if on { d.sidebar_nav_active } else { d.sidebar_nav_hover })
                .child(icon(ic, 16.0).color(d.text))
                .child(text(lbl).font(type_s14(400.0)).color(d.text).truncate())
                .on_press(move |s: &mut State| {
                    s.settings_nav = lbl_owned.clone();
                    s.settings_ui.status_notice = None;
                    s.settings_ui.open_menu = None;
                }),
        );
    }

    let left_nav = col()
        .w(188.0)
        .h_full()
        .pt(22.0)
        .px(12.0)
        .pb(16.0)
        .gap(18.0)
        .child(
            text("设置")
                .font(type_s16(500.0))
                .color(d.text)
                .px(12.0),
        )
        .child(nav_list);

    let has_doc = s.settings_ui.snapshot.as_ref().is_some_and(|sn| sn.has_document);
    let mut right_header = row()
        .w_full()
        .h(54.0)
        .pt(20.0)
        .pr(14.0)
        .pb(8.0)
        .pl(10.0)
        .gap(8.0)
        .center_y()
        .child(spacer());
    if has_doc || s.settings_ui.snapshot.is_none() {
        right_header = right_header.child(
            chip_btn("set-open-doc".into(), "打开配置文件".into(), false, d)
                .on_press(|s: &mut State| s.send(Cmd::OpenSettingsDocument)),
        );
    }
    right_header = right_header.child(
        row()
            .key("settings-close")
            .role("button")
            .label("关闭设置")
            .focusable(true)
            .w(28.0)
            .h(28.0)
            .radius(8.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CLOSE, 14.0).color(d.text))
            .on_press(|s: &mut State| {
                s.settings_ui.open_menu = None;
                s.settings_open = false;
            }),
    );

    let mut options_inner = col().w_full().px(24.0).pb(24.0).gap(10.0);
    if let Some(msg) = &s.settings_ui.status_notice {
        options_inner = options_inner.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(8.0)
                .radius(12.0)
                .center_y()
                .fill(d.blue_bg)
                .child(icon(&icons::INFO, 13.0).color(d.blue))
                .child(text(msg.clone()).font(type_xxs12(500.0)).color(d.text).grow(1.0).wrap())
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
        "模型" => render_models_section(s, d, &kit, &mut modal_popups),
        "内置插件" => render_plugins_settings_section(s, d, &kit, &mut modal_popups),
        "Agent 预设" => render_agent_presets_section(s, d),
        _ => render_general_section(s, d, &kit, &mut modal_popups),
    };
    options_inner = options_inner.child(section_el);

    let right_col = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(right_header)
        .child(
            col()
                .key("settings-scroll")
                .label("设置内容")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(options_inner),
        );

    let shell = row().w_full().h(640.0).min_h(0.0).child(left_nav).child(right_col);
    push_headless_modal(
        "settings",
        "设置",
        800.0,
        28.0,
        s.settings_ui.open_menu.is_none(),
        shell.into(),
        |s: &mut State| {
            s.settings_ui.open_menu = None;
            s.settings_open = false;
        },
        s.dark,
        layers,
    );
    layers.extend(modal_popups);
}

// ── 快捷键弹窗 (dsh-client-ui-shortcuts 480×600 headless modal) ──

pub(crate) fn shortcuts_dialog(s: &State, layers: &mut Vec<El>) {
    if !s.shortcuts_ui.open {
        return;
    }
    let d = dsw(s.dark);
    let q = s.shortcuts_ui.search_edit.text.trim().to_lowercase();

    let groups: [(&str, &[(Option<&str>, &str, &[&str])]); 4] = [
        (
            "",
            &[
                (Some("new_session"), "新建会话", &["Ctrl", "N"]),
                (Some("focus_search"), "搜索会话", &["Ctrl", "K"]),
                (Some("find_in_chat"), "会话内搜索", &["Ctrl", "F"]),
                (Some("toggle_sidebar"), "切换左侧栏", &["Ctrl", "B"]),
                (Some("toggle_right_sidebar"), "切换右侧栏", &["Ctrl", "Shift", "B"]),
                (Some("focus_guide"), "打开开始面板", &["Ctrl", "Alt", "G"]),
                (Some("open_explorer"), "在资源管理器打开", &["Ctrl", "Alt", "O"]),
                (Some("add_workspace"), "添加工作区", &["Ctrl", "O"]),
                (Some("open_workspace_files"), "打开工作区文件", &["Ctrl", "Alt", "F"]),
                (Some("new_terminal"), "新建终端标签", &["Ctrl", "`"]),
                (Some("new_browser"), "新建浏览器标签", &["Ctrl", "T"]),
                (Some("split_right_pane"), "分栏预览右侧栏", &["Ctrl", "\\"]),
                (Some("toggle_right_fullscreen"), "右侧栏全屏切换", &["Ctrl", "Alt", "Enter"]),
                (Some("close_right_tab"), "关闭右侧栏标签", &["Ctrl", "W"]),
                (Some("refresh_right_tab"), "刷新右侧栏标签", &["Ctrl", "R"]),
                (Some("toggle_settings"), "打开设置", &["Ctrl", ","]),
                (Some("open_shortcuts"), "打开快捷键", &["Ctrl", "/"]),
            ],
        ),
        (
            "消息输入",
            &[
                (None, "发送消息", &["Enter"]),
                (None, "换行", &["Shift", "Enter"]),
                (None, "繁忙时另一发送模式", &["Ctrl", "Enter"]),
                (None, "停止当前生成（连按）", &["Esc", "Esc"]),
                (None, "召回历史输入", &["↑", "↓"]),
            ],
        ),
        (
            "菜单与弹层",
            &[
                (None, "触发命令 / 技能菜单", &["/"]),
                (None, "触发文件 / 会话引用", &["@"]),
                (None, "菜单项导航", &["↑", "↓"]),
                (None, "确认补全", &["Enter"]),
                (None, "关闭菜单 / 弹窗", &["Esc"]),
            ],
        ),
        (
            "审批区域",
            &[
                (None, "批准本次工具执行", &["Enter / Y"]),
                (None, "拒绝当前请求", &["Esc / N"]),
                (None, "切换待处理卡片", &["Tab"]),
            ],
        ),
    ];

    let header = row()
        .w_full()
        .pt(22.0)
        .pl(24.0)
        .pr(14.0)
        .center_y()
        .child(text("快捷键").font(type_s16(500.0)).color(d.text))
        .child(spacer())
        .child(
            row()
                .key("shortcuts-close")
                .role("button")
                .label("关闭快捷键")
                .focusable(true)
                .w(28.0)
                .h(28.0)
                .radius(14.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CLOSE, 14.0).color(d.text))
                .on_press(|s: &mut State| {
                    s.shortcuts_ui.recording_id = None;
                    s.shortcuts_ui.open = false;
                }),
        );

    let search_bar = row()
        .w_full()
        .px(20.0)
        .pt(14.0)
        .pb(10.0)
        .child(
            row()
                .w_full()
                .h(36.0)
                .px(14.0)
                .gap(8.0)
                .radius(12.0)
                .center_y()
                .fill(d.code_bg)
                .border(0.5, d.border_l2)
                .child(icon(&icons::SEARCH, 14.0).color(d.tertiary))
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
                        .key("shortcuts-search-clear")
                        .role("button")
                        .label("清除搜索")
                        .focusable(true)
                        .w(18.0)
                        .h(18.0)
                        .radius(9.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 10.0).color(d.secondary))
                        .on_press(|s: &mut State| s.shortcuts_ui.search_edit = TextEdit::default())
                        .into()
                } else {
                    el().w(0.0).h(0.0).into()
                }),
        );

    let mut list = col().w_full().px(16.0).pb(16.0).gap(4.0);
    let mut total_hits = 0usize;
    for (g_title, entries) in groups {
        let mut matched: Vec<(Option<&str>, &str, Vec<String>)> = Vec::new();
        for (act_id, lbl, def_keys) in entries {
            let keys: Vec<String> = act_id
                .and_then(|id| s.custom_shortcuts.get(id))
                .map(|chord| chord.split('+').map(|p| p.trim().to_string()).collect())
                .unwrap_or_else(|| def_keys.iter().map(|k| (*k).to_string()).collect());
            if q.is_empty()
                || lbl.to_lowercase().contains(&q)
                || keys.iter().any(|k| k.to_lowercase().contains(&q))
            {
                matched.push((*act_id, *lbl, keys));
            }
        }
        if matched.is_empty() {
            continue;
        }
        total_hits += matched.len();
        if !g_title.is_empty() {
            list = list.child(
                text(g_title)
                    .font(type_xxs12(500.0))
                    .color(d.tertiary)
                    .px(8.0)
                    .pt(14.0)
                    .pb(4.0),
            );
        }
        for (act_id, lbl, keys) in matched {
            let is_rec = act_id.is_some_and(|id| s.shortcuts_ui.recording_id.as_deref() == Some(id));
            let caps: El = if is_rec {
                row()
                    .h(26.0)
                    .px(10.0)
                    .radius(10.0)
                    .center()
                    .fill(d.blue.alpha(0.16))
                    .border(0.8, d.blue)
                    .child(text("请按下快捷键…").font(type_xxs12(500.0)).color(d.blue))
                    .into()
            } else {
                let mut r_caps = row().gap(4.0).center_y();
                for k in &keys {
                    r_caps = r_caps.child(
                        row()
                            .h(26.0)
                            .px(10.0)
                            .radius(10.0)
                            .center()
                            .fill(d.module_platform)
                            .child(text(k.clone()).font(mono_style(11.5, 16.0)).color(d.secondary)),
                    );
                }
                r_caps.into()
            };
            let right_el: El = if let Some(id) = act_id {
                let id_owned = id.to_string();
                row()
                    .key(format!("shortcut-rec-{id}"))
                    .role("button")
                    .label(format!("自定义快捷键：{lbl}"))
                    .focusable(true)
                    .radius(10.0)
                    .hover_fill(d.hover)
                    .child(caps)
                    .on_press(move |s: &mut State| {
                        s.shortcuts_ui.recording_id =
                            if s.shortcuts_ui.recording_id.as_deref() == Some(id_owned.as_str()) {
                                None
                            } else {
                                Some(id_owned.clone())
                            };
                    })
                    .into()
            } else {
                caps
            };
            list = list.child(
                row()
                    .w_full()
                    .min_h(42.0)
                    .px(8.0)
                    .py(8.0)
                    .radius(12.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(text(lbl).font(type_xs13(400.0)).color(d.text))
                    .child(spacer())
                    .child(right_el),
            );
        }
    }
    if total_hits == 0 {
        list = list.child(
            col()
                .w_full()
                .py(48.0)
                .center()
                .child(text("没有匹配的快捷键").font(type_xs13(400.0)).color(d.tertiary)),
        );
    }

    let footer = row()
        .w_full()
        .min_h(52.0)
        .px(24.0)
        .center_y()
        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
        .child(
            row()
                .key("shortcuts-reset-hint")
                .role("button")
                .label("恢复全部默认")
                .focusable(true)
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .radius(8.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(&icons::REFRESH, 12.0).color(d.secondary))
                .child(text("恢复全部默认").font(type_xxs12(400.0)).color(d.secondary))
                .on_press(|s: &mut State| {
                    s.custom_shortcuts.clear();
                    s.shortcuts_ui.recording_id = None;
                    crate::save_settings(s);
                    crate::show_toast(s, "已恢复全部默认快捷键");
                }),
        )
        .child(spacer())
        .child(text("点击键位可录制自定义快捷键").font(type_xxs12(400.0)).color(d.caption));

    let body = col()
        .w_full()
        .h(600.0)
        .min_h(0.0)
        .child(header)
        .child(search_bar)
        .child(
            col()
                .key("shortcuts-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(list),
        )
        .child(footer);

    push_headless_modal(
        "shortcuts",
        "快捷键",
        480.0,
        24.0,
        true,
        body.into(),
        |s: &mut State| s.shortcuts_ui.open = false,
        s.dark,
        layers,
    );
}

// ── 工作区目录浏览器 (dsh-client-ui-directory-picker-browse 680×500 headless modal) ──

pub(crate) fn dir_picker_dialog(s: &State, layers: &mut Vec<El>) {
    if !s.dir_picker.open {
        return;
    }
    let d = dsw(s.dark);
    let dp = &s.dir_picker;

    let mut header = col()
        .w_full()
        .pt(18.0)
        .px(24.0)
        .pb(10.0)
        .gap(8.0)
        .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l3)
        .child(text("选择工作区目录").font(type_s16(500.0)).color(d.text));

    if dp.editing_path {
        header = header.child(
            row()
                .w_full()
                .h(30.0)
                .px(8.0)
                .gap(6.0)
                .radius(8.0)
                .center_y()
                .fill(d.layer_1)
                .border(1.0, d.border_l2)
                .child(
                    text_input(&dp.path_edit, type_xs13(500.0))
                        .key("dp-path-input")
                        .label("输入目录路径")
                        .color(d.text)
                        .placeholder("输入路径并回车前往…", d.caption)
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
                )
                .child(
                    chip_btn("dp-path-go".into(), "前往".into(), true, d).on_press(
                        |s: &mut State| {
                            let p = s.dir_picker.path_edit.text.trim().to_string();
                            if !p.is_empty() {
                                s.dir_picker.loading = true;
                                s.dir_picker.editing_path = false;
                                s.send(Cmd::DirPickerList { path: Some(p) });
                            }
                        },
                    ),
                ),
        );
    } else {
        let mut crumb_bar = row()
            .w_full()
            .min_h(26.0)
            .px(6.0)
            .gap(4.0)
            .radius(8.0)
            .flex_wrap()
            .center_y()
            .hover_fill(d.hover);
        if let Some(listing) = &dp.listing {
            let home_p = listing.home.clone();
            crumb_bar = crumb_bar.child(
                row()
                    .key("dp-home-btn")
                    .role("button")
                    .label("主目录")
                    .focusable(true)
                    .px(6.0)
                    .h(22.0)
                    .radius(6.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(text("主目录").font(type_xs13(500.0)).color(d.tertiary))
                    .on_press(move |s: &mut State| {
                        s.dir_picker.loading = true;
                        s.dir_picker.preview_children = None;
                        s.send(Cmd::DirPickerList {
                            path: if home_p.is_empty() { None } else { Some(home_p.clone()) },
                        });
                    }),
            );
            for (ci, c) in listing.crumbs.iter().enumerate() {
                if c.hidden && !dp.show_hidden {
                    continue;
                }
                let p_go = c.path.clone();
                crumb_bar = crumb_bar
                    .child(icon(&icons::CHEVRON_RIGHT, 11.0).color(d.caption))
                    .child(
                        row()
                            .key(format!("dp-crumb-{ci}"))
                            .role("button")
                            .label(c.name.clone())
                            .focusable(true)
                            .px(6.0)
                            .h(22.0)
                            .radius(6.0)
                            .center_y()
                            .hover_fill(d.hover)
                            .child(text(c.name.clone()).font(type_xs13(500.0)).color(d.tertiary))
                            .on_press(move |s: &mut State| {
                                s.dir_picker.loading = true;
                                s.dir_picker.preview_children = None;
                                s.send(Cmd::DirPickerList { path: Some(p_go.clone()) });
                            }),
                    );
            }
        }
        crumb_bar = crumb_bar.child(spacer()).child(
            row()
                .key("dp-edit-path")
                .role("button")
                .label("编辑路径")
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::EDIT, 13.0).color(d.tertiary))
                .on_press(|s: &mut State| {
                    s.dir_picker.editing_path = true;
                    let p = s
                        .dir_picker
                        .listing
                        .as_ref()
                        .map(|l| l.path.as_str())
                        .unwrap_or("");
                    s.dir_picker.path_edit = text_edit_from(p);
                }),
        );
        header = header.child(crumb_bar);
    }

    let mut miller_area = col().w_full().grow(1.0).min_h(0.0).px(20.0).py(12.0).gap(8.0);
    if dp.creating_folder {
        let parent_mkdir = dp.listing.as_ref().map(|l| l.path.clone()).unwrap_or_default();
        let parent_mkdir_sub = parent_mkdir.clone();
        miller_area = miller_area.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    row()
                        .grow(1.0)
                        .h(34.0)
                        .px(10.0)
                        .radius(10.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.5, d.border_l3)
                        .child(
                            text_input(&dp.new_folder_edit, type_xs13(400.0))
                                .key("dp-new-folder-input")
                                .label("新文件夹名称")
                                .color(d.text)
                                .placeholder("新文件夹名称", d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.dir_picker.new_folder_edit)
                                .on_submit(move |s: &mut State, _tx| {
                                    let n = s.dir_picker.new_folder_edit.text.trim().to_string();
                                    if !n.is_empty() && !parent_mkdir_sub.is_empty() {
                                        s.send(Cmd::DirPickerCreate {
                                            path: parent_mkdir_sub.clone(),
                                            name: n,
                                        });
                                    }
                                }),
                        ),
                )
                .child(
                    chip_btn("dp-mkdir-confirm".into(), "创建".into(), true, d).on_press(
                        move |s: &mut State| {
                            let n = s.dir_picker.new_folder_edit.text.trim().to_string();
                            if !n.is_empty() && !parent_mkdir.is_empty() {
                                s.send(Cmd::DirPickerCreate {
                                    path: parent_mkdir.clone(),
                                    name: n,
                                });
                            }
                        },
                    ),
                ),
        );
    }

    if let Some(err) = &dp.error {
        miller_area = miller_area.child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(8.0)
                .fill(d.error_bg)
                .child(text(err.clone()).font(type_t11(400.0)).color(d.error).wrap()),
        );
    }

    if dp.loading && dp.listing.is_none() {
        miller_area = miller_area.child(
            col()
                .w_full()
                .grow(1.0)
                .center()
                .child(text("正在读取目录…").font(type_xs13(400.0)).color(d.tertiary)),
        );
    } else if let Some(listing) = &dp.listing {
        let mut left_list = col().w_full().gap(2.0);
        let mut shown = 0usize;
        for (ei, entry) in listing.entries.iter().enumerate() {
            if entry.hidden && !dp.show_hidden {
                continue;
            }
            shown += 1;
            let p_sel = entry.path.clone();
            let selected = dp.selected_path == entry.path;
            left_list = left_list.child(
                row()
                    .key(format!("dp-row-{ei}"))
                    .role("button")
                    .label(entry.name.clone())
                    .focusable(true)
                    .w_full()
                    .h(30.0)
                    .px(8.0)
                    .gap(6.0)
                    .radius(8.0)
                    .center_y()
                    .fill(if selected { d.active } else { Color::TRANSPARENT })
                    .hover_fill(if selected { d.active } else { d.hover })
                    .child(
                        icon(
                            if selected { &icons::FOLDER_OPEN } else { &icons::FOLDER },
                            15.0,
                        )
                        .color(if selected { d.blue } else { d.secondary }),
                    )
                    .child(
                        text(entry.name.clone())
                            .font(type_xs13(500.0))
                            .color(d.text)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(icon(&icons::CHEVRON_RIGHT, 12.0).color(d.caption))
                    .on_press(move |s: &mut State| {
                        if s.dir_picker.selected_path == p_sel {
                            s.dir_picker.loading = true;
                            s.dir_picker.preview_children = None;
                            s.send(Cmd::DirPickerList { path: Some(p_sel.clone()) });
                        } else {
                            s.dir_picker.selected_path = p_sel.clone();
                            s.dir_picker.preview_children = crate::net::dir_picker_list_local(Some(&p_sel))
                                .ok()
                                .map(|sub| {
                                    let show_h = s.dir_picker.show_hidden;
                                    let names = sub
                                        .entries
                                        .into_iter()
                                        .filter(|e| show_h || !e.hidden)
                                        .map(|e| e.name)
                                        .collect();
                                    (p_sel.clone(), names)
                                });
                        }
                    }),
            );
        }
        if shown == 0 {
            left_list = left_list.child(
                col()
                    .w_full()
                    .py(36.0)
                    .center()
                    .child(text("此目录没有子文件夹").font(type_xs13(400.0)).color(d.tertiary)),
            );
        }
        if listing.truncated {
            left_list = left_list.child(
                text("目录条目过多，仅显示部分结果")
                    .font(type_t11(400.0))
                    .color(d.caption)
                    .px(8.0)
                    .py(6.0),
            );
        }
        let col1 = col()
            .w(280.0)
            .h_full()
            .pr(8.0)
            .border_sides([0.0, 0.5, 0.0, 0.0], d.border_l2)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(left_list);

        let mut right_list = col().w_full().gap(2.0);
        if let Some((parent_p, child_names)) = &dp.preview_children
            && parent_p == &dp.selected_path
        {
            if child_names.is_empty() {
                right_list = right_list.child(
                    col()
                        .w_full()
                        .py(36.0)
                        .center()
                        .child(text("此目录没有子文件夹").font(type_xs13(400.0)).color(d.tertiary)),
                );
            } else {
                for (ci, child_name) in child_names.iter().enumerate() {
                    let next_p = std::path::PathBuf::from(parent_p)
                        .join(child_name)
                        .to_string_lossy()
                        .to_string();
                    right_list = right_list.child(
                        row()
                            .key(format!("dp-col2-row-{ci}"))
                            .role("button")
                            .label(child_name.clone())
                            .focusable(true)
                            .w_full()
                            .h(30.0)
                            .px(8.0)
                            .gap(6.0)
                            .radius(8.0)
                            .center_y()
                            .hover_fill(d.hover)
                            .child(icon(&icons::FOLDER, 15.0).color(d.secondary))
                            .child(
                                text(child_name.clone())
                                    .font(type_xs13(400.0))
                                    .color(d.text)
                                    .truncate()
                                    .grow(1.0)
                                    .min_w(0.0),
                            )
                            .on_press(move |s: &mut State| {
                                s.dir_picker.selected_path = next_p.clone();
                                s.dir_picker.loading = true;
                                s.dir_picker.preview_children = None;
                                s.send(Cmd::DirPickerList { path: Some(next_p.clone()) });
                            }),
                    );
                }
            }
        } else {
            right_list = right_list.child(
                col()
                    .w_full()
                    .py(36.0)
                    .center()
                    .child(text("选择左侧文件夹可预览子目录，再次点击进入").font(type_t11(400.0)).color(d.tertiary)),
            );
        }
        let col2 = col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .scroll(ScrollSpec { stick_bottom: false })
            .child(right_list);

        miller_area = miller_area.child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(8.0)
                .child(col1)
                .child(col2),
        );
    }

    let cur_open = if !dp.selected_path.is_empty() {
        dp.selected_path.clone()
    } else {
        dp.listing.as_ref().map(|l| l.path.clone()).unwrap_or_default()
    };
    let target = dp.target;

    let footer = row()
        .w_full()
        .px(24.0)
        .py(16.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l3)
        .child(
            btn_md("dp-new-folder".into(), "+ 新建文件夹", false, d).on_press(
                |s: &mut State| {
                    s.dir_picker.creating_folder = !s.dir_picker.creating_folder;
                    s.dir_picker.new_folder_edit = text_edit_from("未命名文件夹");
                },
            ),
        )
        .child(
            row()
                .key("dp-toggle-hidden")
                .role("button")
                .label("显示隐藏文件")
                .focusable(true)
                .h(36.0)
                .px(10.0)
                .gap(5.0)
                .radius(10.0)
                .center_y()
                .fill(if dp.show_hidden { d.hover } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .child(icon(&icons::EYE, 14.0).color(if dp.show_hidden { d.blue } else { d.secondary }))
                .child(text("显示隐藏文件").font(type_xs13(400.0)).color(d.secondary))
                .on_press(|s: &mut State| s.dir_picker.show_hidden = !s.dir_picker.show_hidden),
        )
        .child(
            row()
                .key("dp-native-fallback")
                .role("button")
                .label("系统弹窗")
                .focusable(true)
                .h(36.0)
                .px(10.0)
                .radius(10.0)
                .center_y()
                .hover_fill(d.hover)
                .child(text("系统弹窗").font(type_xs13(400.0)).color(d.tertiary))
                .on_press_tx(move |_s: &mut State, tx| {
                    let options = rune::FileDialogOptions {
                        title: "选择工作区目录".into(),
                        ..Default::default()
                    };
                    tx.open_folder(options, move |s: &mut State, res, _| {
                        if let Ok(Some(path)) = res {
                            let p = path.display().to_string();
                            s.dir_picker.open = false;
                            if target == DirPickerTarget::SetNewSessionCwd {
                                s.new_session_cwd = text_edit_from(&p);
                            }
                            s.send(Cmd::CreateWorkspace { path: p });
                        }
                    });
                }),
        )
        .child(spacer())
        .child(
            btn_md("dp-cancel".into(), "取消", false, d)
                .on_press(|s: &mut State| s.dir_picker.open = false),
        )
        .child(
            btn_md("dp-confirm-open".into(), "打开", true, d).on_press(
                move |s: &mut State| {
                    if cur_open.is_empty() {
                        return;
                    }
                    s.dir_picker.open = false;
                    if target == DirPickerTarget::SetNewSessionCwd {
                        s.new_session_cwd = text_edit_from(&cur_open);
                    }
                    s.send(Cmd::CreateWorkspace { path: cur_open.clone() });
                },
            ),
        );

    let body = col()
        .w_full()
        .h(500.0)
        .min_h(0.0)
        .child(header)
        .child(miller_area)
        .child(footer);

    push_headless_modal(
        "dir-picker",
        "选择工作区目录",
        680.0,
        28.0,
        true,
        body.into(),
        |s: &mut State| s.dir_picker.open = false,
        s.dark,
        layers,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_short_name_strips_official_prefixes() {
        assert_eq!(module_short_name("@deepseek-ai/dsh-persona"), "persona");
        assert_eq!(module_short_name("@deepseek-ai/dsh-tool-bash"), "tool-bash");
        assert_eq!(module_short_name("@deepseek-ai/dsh-host-plugin-inventory"), "plugin-inventory");
        assert_eq!(module_short_name("cordis-plugin-demo"), "demo");
    }
}
