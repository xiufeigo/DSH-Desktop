//! Wave 5 / 5.5 设置弹窗（5 节 1:1 复刻 DSH Web：账号与余额、通用设置 13 行扁平列表、模型、内置插件、Agent 预设）、
//! 快捷键速查弹窗（480×600 headless modal）、工作区目录浏览器弹窗（680×500 Miller 视图 + 原生兜底）。

use crate::net::{
    AccountStateDto, AgentPresetInfo, Cmd, ConfigurableProvider, CredentialStatus, DirPickerEntry,
    DirPickerListing, DiscoveredModel, MeterQuotaDto, SettingsNamespaceView, SettingsSnapshot,
    derive_key_ref, is_valid_credential_ref,
};
use crate::right_sidebar::text_edit_from;
use crate::theme::{
    Dsw, dsw, dsw_kit, mono_style, type_s14, type_s16, type_t11, type_xs13, type_xxs12,
};
use crate::{
    State, detect_system_dark, icons, open_in_browser, push_headless_modal, push_headless_modal_pad,
    save_settings,
};
use rune::{
    Color, Cursor, Drag, El, Key, KeyEvent, Phase, ScrollSpec, TextEdit, Tx, col, el, icon, row,
    spacer, text, text_input,
};
use rune_kit::{Checkbox, Menu, MenuItem, Placement, Popover, Switch};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(crate) const RETRYABLE_CODE_OPTIONS: &[(&str, &str, &str)] = &[
    ("EMPTY_RESPONSE", "空响应", "Empty response"),
    ("RATE_LIMIT", "请求限流", "Rate limited"),
    ("SERVER", "服务器错误", "Server error"),
    ("TIMEOUT", "超时", "Timeout"),
    ("TRANSPORT", "网络错误", "Network error"),
    ("STREAM_CLOSED", "流提前结束", "Stream closed early"),
    ("MALFORMED_RESPONSE", "响应格式错误", "Malformed response"),
    ("QUOTA", "配额已用尽", "Quota exceeded"),
];

pub(crate) const REASONING_LEVEL_OPTIONS: &[&str] = &[
    "off", "minimal", "low", "medium", "high", "xhigh",
];

#[derive(Clone)]
pub(crate) struct CustomModelDraft {
    pub(crate) id: TextEdit,
    pub(crate) name: TextEdit,
    pub(crate) context_window: TextEdit,
    pub(crate) max_tokens: TextEdit,
    pub(crate) reasoning_enabled: bool,
    pub(crate) reasoning_entries: Vec<(String, TextEdit)>,
    pub(crate) supports_text: bool,
    pub(crate) supports_image: bool,
    pub(crate) extra: serde_json::Map<String, Value>,
    pub(crate) input_key: String,
    pub(crate) expanded: bool,
}

impl Default for CustomModelDraft {
    fn default() -> Self {
        Self {
            id: TextEdit::default(),
            name: TextEdit::default(),
            context_window: TextEdit::default(),
            max_tokens: TextEdit::default(),
            reasoning_enabled: false,
            reasoning_entries: Vec::new(),
            supports_text: true,
            supports_image: false,
            extra: serde_json::Map::new(),
            input_key: "input".to_string(),
            expanded: false,
        }
    }
}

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
    pub(crate) edit_display_name: TextEdit,
    pub(crate) edit_api: String,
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
    pub(crate) inventory_search_edit: TextEdit,
    pub(crate) inventory_preset_id: String,
    pub(crate) session_plugins_open: bool,
    pub(crate) global_plugins_open: bool,
    pub(crate) expanded_inventory_cards: HashSet<String>,
    pub(crate) plugin_sub_tab: String,
    pub(crate) meter_providers: Option<Value>,
    pub(crate) meter_balances: Vec<(String, MeterQuotaDto)>,
    pub(crate) meter_op_msg: Option<(bool, String)>,
    pub(crate) meter_cookie_edits: HashMap<String, TextEdit>,
    pub(crate) meter_manual_open: HashSet<String>,
    pub(crate) meter_login_phases: HashMap<String, (String, String)>,
    pub(crate) meter_gw_sel: HashMap<String, String>,
    pub(crate) remote_config: Option<Value>,
    pub(crate) remote_status: Option<Value>,
    pub(crate) remote_op_msg: Option<(bool, String)>,
    pub(crate) remote_busy: bool,
    pub(crate) remote_auto_start: bool,
    pub(crate) remote_frp_enabled: bool,
    pub(crate) remote_addr_edit: TextEdit,
    pub(crate) remote_port_edit: TextEdit,
    pub(crate) remote_name_edit: TextEdit,
    pub(crate) remote_mode: String,
    pub(crate) remote_entry_enabled: bool,
    pub(crate) remote_entry_port_edit: TextEdit,
    pub(crate) remote_auth_token_edit: TextEdit,
    pub(crate) remote_visitor_key_edit: TextEdit,
    pub(crate) remote_ca_edit: TextEdit,
    pub(crate) remote_sni_edit: TextEdit,
    pub(crate) remote_form_loaded: bool,
    pub(crate) perm_danger_confirm: bool,
    pub(crate) preset_expanded: Option<String>,
    pub(crate) preset_guide_open: Option<String>,
    pub(crate) preset_details: HashMap<String, Result<String, String>>,
    pub(crate) preset_loading: HashSet<String>,
    pub(crate) llm_providers: Vec<(String, String)>,
    pub(crate) custom_models: Vec<CustomModelDraft>,
    pub(crate) edit_models: Vec<CustomModelDraft>,
    pub(crate) edit_models_provider: Option<String>,
    pub(crate) edit_models_dirty: bool,
    pub(crate) edit_base_url_orig: String,
    pub(crate) edit_display_name_orig: String,
    pub(crate) edit_api_orig: String,
    pub(crate) edit_cred_env_orig: Option<String>,
    pub(crate) synced_provider_id: String,
    pub(crate) delete_provider_confirm: Option<(String, String)>,
    pub(crate) api_key_revealed: bool,
    pub(crate) api_key_clear_pending: bool,
    pub(crate) api_key_help_open: bool,
    pub(crate) retry_open: bool,
    pub(crate) edit_retry_mode: String,
    pub(crate) edit_retry_max_retries: TextEdit,
    pub(crate) edit_retry_initial_ms: TextEdit,
    pub(crate) edit_retry_max_ms: TextEdit,
    pub(crate) edit_retry_jitter: TextEdit,
    pub(crate) edit_retry_codes: Option<Vec<String>>,
    pub(crate) edit_retry_code_input: TextEdit,
    pub(crate) retry_backoff_open: bool,
    pub(crate) edit_retry_dirty: bool,
    pub(crate) edit_models_overridden: bool,
    pub(crate) model_drag_from: Option<(bool, usize)>,
    pub(crate) model_drag_hover: Option<(bool, usize)>,
    pub(crate) discover_is_custom_new: bool,
    pub(crate) discover_keep_one_err: bool,
    pub(crate) discover_picker_open: bool,
    pub(crate) discover_picker_search: TextEdit,
    pub(crate) discover_picker_selected: HashSet<String>,
    pub(crate) more_fonts_open: bool,
    pub(crate) text_font_edit: TextEdit,
    pub(crate) code_font_edit: TextEdit,
    pub(crate) terminal_font_edit: TextEdit,
    pub(crate) fonts_loaded: bool,
    pub(crate) preset_guide_dialog: bool,
    pub(crate) preset_guide_tab: usize,
    pub(crate) preset_yaml_dialog: Option<String>,
    pub(crate) status_notice: Option<String>,
    pub(crate) account_state: Option<AccountStateDto>,
    pub(crate) open_menu: Option<String>,
    /// 手机上先看分节列表。桌面忽略这个字段，目录和内容仍然并排。
    pub(crate) phone_list: bool,
}

impl SettingsUiState {
    pub(crate) fn new() -> Self {
        Self {
            selected_provider: "deepseek".to_string(),
            custom_add_tab: "third-party".to_string(),
            custom_third_party_provider: "openai".to_string(),
            custom_api: "openai-completions".to_string(),
            session_plugins_open: true,
            global_plugins_open: false,
            plugin_sub_tab: "inventory".to_string(),
            remote_auto_start: true,
            remote_mode: "xtcp".to_string(),
            ..Default::default()
        }
    }

    pub(crate) fn populate_remote_from_json(&mut self, payload: &Value) {
        if self.remote_form_loaded {
            return;
        }
        let cfg = payload.get("config").unwrap_or(payload);
        self.remote_auto_start = cfg.get("autoStart").and_then(Value::as_bool).unwrap_or(true);
        let frp = cfg.get("frp").unwrap_or(&Value::Null);
        self.remote_frp_enabled = frp.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        self.remote_addr_edit = text_edit_from(frp.get("serverAddr").and_then(Value::as_str).unwrap_or(""));
        let sp = frp.get("serverPort").and_then(Value::as_u64).map(|n| n.to_string()).unwrap_or_default();
        self.remote_port_edit = text_edit_from(&sp);
        self.remote_name_edit = text_edit_from(frp.get("name").and_then(Value::as_str).unwrap_or("dsh-remote"));
        self.remote_mode = frp.get("mode").and_then(Value::as_str).unwrap_or("xtcp").to_string();
        self.remote_entry_enabled = frp.get("entryEnabled").and_then(Value::as_bool).unwrap_or(false);
        let rp = frp.get("remotePort").and_then(Value::as_u64).map(|n| n.to_string()).unwrap_or_default();
        self.remote_entry_port_edit = text_edit_from(&rp);
        let secrets = payload.get("secrets").unwrap_or(&Value::Null);
        self.remote_auth_token_edit = text_edit_from(secrets.get("authToken").and_then(Value::as_str).unwrap_or(""));
        self.remote_visitor_key_edit = text_edit_from(secrets.get("visitorKey").and_then(Value::as_str).unwrap_or(""));
        self.remote_ca_edit = text_edit_from(frp.get("tlsTrustedCaFile").and_then(Value::as_str).unwrap_or(""));
        self.remote_sni_edit = text_edit_from(frp.get("tlsServerName").and_then(Value::as_str).unwrap_or(""));
        self.remote_form_loaded = true;
    }
}

#[derive(Default)]
pub(crate) struct ShortcutsUiState {
    pub(crate) open: bool,
    pub(crate) search_edit: TextEdit,
    pub(crate) recording_id: Option<String>,
    pub(crate) conflict_msg: Option<String>,
    pub(crate) confirm_reset_all: bool,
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
    pub(crate) preview_children: Option<(String, Vec<DirPickerEntry>)>,
    pub(crate) preview_loading: bool,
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
            preview_loading: false,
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

/// 弹出系统文件夹对话框。取消什么都不做。对话框打不开时才打开自绘浏览器。
pub(crate) fn launch_native_folder_pick(s: &mut State, tx: &mut Tx, target: DirPickerTarget) {
    let seed = if target == DirPickerTarget::SetNewSessionCwd {
        s.new_session_cwd.text.trim().to_string()
    } else {
        s.current_cwd()
    };
    let directory = (!seed.is_empty() && std::path::Path::new(&seed).is_dir())
        .then(|| std::path::PathBuf::from(seed));
    let options = rune::FileDialogOptions {
        title: if crate::i18n::is_en(&s.locale) {
            "Choose workspace directory"
        } else {
            "选择工作区目录"
        }
        .into(),
        directory,
        ..Default::default()
    };
    s.folder_pick_inflight = true;
    tx.open_folder(options, move |s: &mut State, res, _| {
        s.folder_pick_inflight = false;
        match res {
            Ok(Some(path)) => adopt_picked_workspace(s, target, path.display().to_string()),
            Ok(None) => {}
            Err(err) if err.0.contains("already open") => {}
            Err(_) => s.open_browse_dir_picker(target),
        }
    });
}

pub(crate) fn adopt_picked_workspace(s: &mut State, target: DirPickerTarget, path: String) {
    if target == DirPickerTarget::SetNewSessionCwd {
        s.new_session_cwd = text_edit_from(&path);
    }
    s.dir_picker.open = false;
    s.send(Cmd::CreateWorkspace { path });
}

impl State {
    pub(crate) fn open_settings(&mut self, nav: &str) {
        self.dismiss_phone_drawer();
        self.settings_ui.phone_list = false;
        self.settings_nav = nav.to_string();
        self.settings_open = true;
        self.settings_ui.open_menu = None;
        self.settings_ui.status_notice = None;
        self.settings_ui.perm_danger_confirm = false;
        self.settings_ui.remote_form_loaded = false;
        self.settings_ui.meter_op_msg = None;
        self.settings_ui.remote_op_msg = None;
        self.settings_ui.loading = self.settings_ui.snapshot.is_none();
        self.send(Cmd::FetchSettings);
        self.send(Cmd::ListConfigurableProviders);
        self.send(Cmd::FetchLlmProviders);
        self.send(Cmd::FetchAccountState);
        self.send(Cmd::FetchPluginsAll);
        self.send(Cmd::FetchPluginTabsData);
    }

    /// 加号、选择工作区、快捷键都先走系统文件夹对话框。自绘浏览器只在系统对话框打不开时出现。
    pub(crate) fn open_dir_picker(&mut self, target: DirPickerTarget) {
        self.dir_picker.open = false;
        if self.folder_pick_inflight {
            return;
        }
        self.pending_folder_pick = Some(target);
    }

    pub(crate) fn open_browse_dir_picker(&mut self, target: DirPickerTarget) {
        self.pending_folder_pick = None;
        self.dir_picker.open = true;
        self.dir_picker.target = target;
        self.dir_picker.loading = true;
        self.dir_picker.error = None;
        self.dir_picker.editing_path = false;
        self.dir_picker.creating_folder = false;
        self.dir_picker.preview_children = None;
        self.dir_picker.preview_loading = false;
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
        self.apply_theme_mode_local(mode);
        self.mutate_host_setting(
            "ui-theme",
            json!([{"op": "set", "path": ["preference"], "value": mode}]),
        );
    }

    pub(crate) fn apply_theme_mode_local(&mut self, mode: &str) {
        self.theme_mode = mode.to_string();
        self.dark = match mode {
            "dark" => true,
            "light" => false,
            _ => detect_system_dark(),
        };
        save_settings(self);
    }

    fn sync_general_from_snapshot(&mut self, snap: &SettingsSnapshot) {
        if let Some(perm) = snap.namespaces.get("permission")
            && let Some(p) = perm.value.get("defaultPreset").and_then(Value::as_str)
            && !p.is_empty()
        {
            self.default_permission = p.to_string();
        }
        if let Some(ui_ns) = snap.namespaces.get("ui-settings")
            && let Some(en) = ui_ns
                .user
                .as_ref()
                .or(Some(&ui_ns.value))
                .and_then(|u| u.get("enabled"))
                .and_then(Value::as_bool)
        {
            self.developer_tools = en;
        }
        if let Some(loc_ns) = snap.namespaces.get("locale")
            && let Some(pref) = loc_ns.value.get("preference").and_then(Value::as_str)
        {
            let norm = if pref.starts_with("en") { "en" } else { "zh" };
            if self.locale != norm {
                self.locale = norm.to_string();
                self.send(Cmd::SetLocale(self.locale.clone()));
            }
        }
        if let Some(theme_ns) = snap.namespaces.get("ui-theme") {
            if let Some(pref) = theme_ns.value.get("preference").and_then(Value::as_str)
                && matches!(pref, "light" | "dark" | "system")
            {
                self.apply_theme_mode_local(pref);
            }
            if let Some(fs) = theme_ns.value.get("fontSize").and_then(Value::as_f64) {
                self.font_size = (fs as f32).clamp(10.0, 22.0);
            }
            if let Some(cfs) = theme_ns.value.get("codeFontSize").and_then(Value::as_f64) {
                self.code_font_size = (cfs as f32).clamp(10.0, 22.0);
            }
            if let Some(tfs) = theme_ns.value.get("terminalFontSize").and_then(Value::as_f64) {
                self.terminal_font_size = (tfs as f32).clamp(10.0, 22.0);
            }
            if let Some(tff) = theme_ns.value.get("textFontFamily").and_then(Value::as_str) {
                self.text_font_family = tff.trim().to_string();
            }
            if let Some(cff) = theme_ns.value.get("codeFontFamily").and_then(Value::as_str) {
                self.code_font_family = cff.trim().to_string();
            }
            if let Some(tmff) = theme_ns.value.get("terminalFontFamily").and_then(Value::as_str) {
                self.terminal_font_family = tmff.trim().to_string();
            }
        }
        if let Some(chat_ns) = snap.namespaces.get("ui-chat") {
            if let Some(tv) = chat_ns.value.get("transcriptView").and_then(Value::as_str) {
                let mapped = match tv {
                    "compact" | "standard" | "detailed" | "verbose" => tv,
                    "normal" | "expanded" => "detailed",
                    _ => "",
                };
                if !mapped.is_empty() {
                    self.transcript_view = mapped.to_string();
                }
            }
            if let Some(ct) = chat_ns.value.get("collapseTiming").and_then(Value::as_str)
                && matches!(ct, "completion" | "next-input")
            {
                self.collapse_timing = ct.to_string();
            }
            if let Some(fr) = chat_ns.value.get("foldedReplies").and_then(Value::as_str)
                && matches!(fr, "all" | "final")
            {
                self.folded_replies = fr.to_string();
            }
            if let Some(pu) = chat_ns.value.get("performanceUsage").and_then(Value::as_str)
                && matches!(pu, "compact" | "detailed")
            {
                self.performance_usage = pu.to_string();
            }
            if let Some(lo) = chat_ns.value.get("linkOpening").and_then(Value::as_str) {
                let mapped = match lo {
                    "sidebar" => "sidebar",
                    "new-tab" | "browser" => "browser",
                    _ => "",
                };
                if !mapped.is_empty() {
                    self.link_opening = mapped.to_string();
                }
            }
        }
        if let Some(conv_ns) = snap.namespaces.get("ui-conversation")
            && let Some(be) = conv_ns.value.get("busyEnter").and_then(Value::as_str)
            && matches!(be, "queue" | "steer")
        {
            self.busy_enter_mode = be.to_string();
        }
        save_settings(self);
    }

    pub(crate) fn apply_settings_snapshot(&mut self, snap: SettingsSnapshot) {
        self.sync_general_from_snapshot(&snap);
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
        let updated_snap = if let Some(snap) = &mut self.settings_ui.snapshot {
            snap.namespaces.insert(ns_name, view);
            Some(snap.clone())
        } else {
            None
        };
        if let Some(snap) = updated_snap {
            self.sync_general_from_snapshot(&snap);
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
        let same_provider = self.settings_ui.synced_provider_id == sel;
        let has_dirty_edits = self.settings_ui.base_url_edit.text != self.settings_ui.edit_base_url_orig
            || self.settings_ui.edit_display_name.text != self.settings_ui.edit_display_name_orig
            || self.settings_ui.edit_api != self.settings_ui.edit_api_orig
            || !self.settings_ui.api_key_edit.text.is_empty()
            || self.settings_ui.edit_models_dirty
            || self.settings_ui.edit_retry_dirty;
        if same_provider && has_dirty_edits {
            return;
        }

        let (base_url, disp_name, api_proto, cred_env_orig, seed_models, models_overridden, retry_mode, retry_max, retry_init, retry_cap, retry_jitter, retry_codes) = self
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
                let dname = cur
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or(&p.display_name)
                    .to_string();
                let api_p = cur
                    .get("api")
                    .and_then(Value::as_str)
                    .unwrap_or("openai-completions")
                    .to_string();
                let cred_env = cur
                    .get("apiKeyEnv")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let overridden = ns
                    .user
                    .as_ref()
                    .and_then(|u| {
                        let mut c = u;
                        for seg in &p.settings_path {
                            c = c.get(seg)?;
                        }
                        c.get("models")
                    })
                    .is_some();
                let models = drafts_from_provider_value(cur);
                let rp = cur.get("retryPolicy").and_then(Value::as_object);
                let r_mode = rp
                    .and_then(|o| o.get("mode"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let r_max = rp
                    .and_then(|o| o.get("maxRetries"))
                    .and_then(Value::as_u64)
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                let r_codes = rp.and_then(|o| o.get("retryableCodes")).and_then(|v| {
                    v.as_array().map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect::<Vec<_>>()
                    })
                });
                let bo = rp.and_then(|o| o.get("backoff")).and_then(Value::as_object);
                let r_init = bo
                    .and_then(|o| o.get("initialDelayMs"))
                    .and_then(Value::as_u64)
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                let r_cap = bo
                    .and_then(|o| o.get("maxDelayMs"))
                    .and_then(Value::as_u64)
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                let r_jitter = bo
                    .and_then(|o| o.get("jitterRatio"))
                    .and_then(|v| v.as_f64().map(|f| f.to_string()))
                    .unwrap_or_default();
                Some((url, dname, api_p, cred_env, models, overridden, r_mode, r_max, r_init, r_cap, r_jitter, r_codes))
            })
            .unwrap_or_else(|| {
                (
                    String::new(),
                    sel.clone(),
                    "openai-completions".to_string(),
                    None,
                    Vec::new(),
                    false,
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    None,
                )
            });
        self.settings_ui.edit_base_url_orig = base_url.clone();
        self.settings_ui.edit_display_name_orig = disp_name.clone();
        self.settings_ui.edit_api_orig = api_proto.clone();
        self.settings_ui.edit_cred_env_orig = cred_env_orig;
        self.settings_ui.base_url_edit = text_edit_from(&base_url);
        self.settings_ui.edit_display_name = text_edit_from(&disp_name);
        self.settings_ui.edit_api = api_proto;
        self.settings_ui.api_key_edit = TextEdit::default();
        self.settings_ui.api_key_revealed = false;
        self.settings_ui.api_key_clear_pending = false;
        self.settings_ui.api_key_help_open = false;
        self.settings_ui.retry_open = false;
        self.settings_ui.edit_retry_mode = retry_mode;
        self.settings_ui.edit_retry_max_retries = text_edit_from(&retry_max);
        self.settings_ui.edit_retry_initial_ms = text_edit_from(&retry_init);
        self.settings_ui.edit_retry_max_ms = text_edit_from(&retry_cap);
        self.settings_ui.edit_retry_jitter = text_edit_from(&retry_jitter);
        self.settings_ui.retry_backoff_open =
            !retry_init.is_empty() || !retry_cap.is_empty() || !retry_jitter.is_empty();
        self.settings_ui.edit_retry_codes = retry_codes;
        self.settings_ui.edit_retry_code_input = TextEdit::default();
        self.settings_ui.edit_retry_dirty = false;
        self.settings_ui.edit_models = seed_models;
        self.settings_ui.edit_models_overridden = models_overridden;
        self.settings_ui.synced_provider_id = sel.clone();
        self.settings_ui.edit_models_provider = Some(sel);
        self.settings_ui.edit_models_dirty = false;
        self.settings_ui.model_drag_from = None;
        self.settings_ui.model_drag_hover = None;
        self.settings_ui.discover_picker_open = false;
        self.settings_ui.discover_keep_one_err = false;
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

pub(crate) fn drafts_from_provider_value(cur: &Value) -> Vec<CustomModelDraft> {
    cur.get("models")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let obj = m.as_object()?;
                    let id = obj.get("id").and_then(Value::as_str).unwrap_or("").trim();
                    let name = obj.get("name").and_then(Value::as_str).unwrap_or("").trim();
                    let cw_num = obj.get("contextWindow").and_then(|v| {
                        v.as_u64()
                            .or_else(|| v.as_f64().filter(|f| *f > 0.0).map(|f| f.round() as u64))
                    });
                    let cw = cw_num.map(format_capacity_tokens).unwrap_or_default();
                    let mt_num = obj.get("maxTokens").and_then(|v| {
                        v.as_u64()
                            .or_else(|| v.as_f64().filter(|f| *f > 0.0).map(|f| f.round() as u64))
                    });
                    let mt = mt_num.map(format_capacity_tokens).unwrap_or_default();
                    let input_key = if obj.contains_key("inputModalities") {
                        "inputModalities".to_string()
                    } else {
                        "input".to_string()
                    };
                    let input_arr = obj.get(&input_key).and_then(Value::as_array);
                    let supports_text = input_arr
                        .map(|a| a.iter().any(|x| x.as_str() == Some("text")))
                        .unwrap_or(true);
                    let img = input_arr
                        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("image")));
                    let (reasoning_enabled, reasoning_entries) = match obj.get("reasoningEfforts") {
                        Some(Value::Object(map)) => {
                            let entries = map
                                .iter()
                                .map(|(k, v)| {
                                    let val_s = match v {
                                        Value::String(s) => s.as_str(),
                                        _ => "",
                                    };
                                    (k.clone(), text_edit_from(val_s))
                                })
                                .collect();
                            (true, entries)
                        }
                        Some(Value::Null) => (true, Vec::new()),
                        Some(Value::Array(arr)) => {
                            let entries: Vec<(String, TextEdit)> = arr
                                .iter()
                                .filter_map(Value::as_str)
                                .map(|s| {
                                    let val_s = if s == "off" { "" } else { s };
                                    (s.to_string(), text_edit_from(val_s))
                                })
                                .collect();
                            (!entries.is_empty(), entries)
                        }
                        _ => (false, Vec::new()),
                    };
                    let mut extra = serde_json::Map::new();
                    for (k, v) in obj {
                        if !matches!(
                            k.as_str(),
                            "id" | "name" | "contextWindow" | "maxTokens" | "input" | "inputModalities" | "reasoningEfforts"
                        ) {
                            extra.insert(k.clone(), v.clone());
                        }
                    }
                    if id.is_empty() && name.is_empty() && cw.is_empty() {
                        None
                    } else {
                        Some(CustomModelDraft {
                            id: text_edit_from(id),
                            name: text_edit_from(name),
                            context_window: text_edit_from(&cw),
                            max_tokens: text_edit_from(&mt),
                            reasoning_enabled,
                            reasoning_entries,
                            supports_text,
                            supports_image: img,
                            extra,
                            input_key,
                            expanded: false,
                        })
                    }
                })
                .collect()
        })
        .unwrap_or_default()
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
        let v = num.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)?;
        let scaled = (v * 1_000_000.0).round();
        (scaled >= 1.0 && scaled <= (u64::MAX as f64)).then_some(scaled as u64)
    } else if let Some(num) = lower.strip_suffix('k') {
        let v = num.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)?;
        let scaled = (v * 1_000.0).round();
        (scaled >= 1.0 && scaled <= (u64::MAX as f64)).then_some(scaled as u64)
    } else {
        lower.parse::<u64>().ok().filter(|v| *v > 0)
    }
}

pub(crate) fn serialize_custom_models(rows: &[CustomModelDraft]) -> Vec<Value> {
    let mut out = Vec::new();
    for m in rows {
        let id = m.id.text.trim();
        if id.is_empty() {
            continue;
        }
        let mut obj = m.extra.clone();
        obj.insert("id".into(), Value::String(id.to_string()));
        let name = m.name.text.trim();
        if !name.is_empty() {
            obj.insert("name".into(), Value::String(name.to_string()));
        } else {
            obj.remove("name");
        }
        if let Some(cw) = parse_capacity_tokens(&m.context_window.text) {
            obj.insert("contextWindow".into(), json!(cw));
        } else {
            obj.remove("contextWindow");
        }
        if let Some(mt) = parse_capacity_tokens(&m.max_tokens.text) {
            obj.insert("maxTokens".into(), json!(mt));
        } else {
            obj.remove("maxTokens");
        }
        let input_key = if m.input_key.is_empty() { "input" } else { m.input_key.as_str() };
        let mut inputs = Vec::new();
        if m.supports_text {
            inputs.push(json!("text"));
        }
        if m.supports_image {
            inputs.push(json!("image"));
        }
        obj.insert(input_key.to_string(), Value::Array(inputs));
        if !m.supports_image {
            obj.remove("imagePixelBudget");
            obj.remove("imageMaxBytes");
        }
        if m.reasoning_enabled {
            let mut reff_map = serde_json::Map::new();
            for (lvl, val_ed) in &m.reasoning_entries {
                let raw = val_ed.text.trim();
                let v = if lvl == "off" {
                    if raw.is_empty() {
                        Value::Null
                    } else {
                        Value::String(raw.to_string())
                    }
                } else {
                    let s = if raw.is_empty() { lvl.as_str() } else { raw };
                    Value::String(s.to_string())
                };
                reff_map.insert(lvl.clone(), v);
            }
            obj.insert("reasoningEfforts".into(), Value::Object(reff_map));
        } else {
            obj.remove("reasoningEfforts");
        }
        out.push(Value::Object(obj));
    }
    out
}

pub(crate) fn validate_model_rows(
    rows: &[CustomModelDraft],
    is_gemini: bool,
    locale: &str,
) -> Option<String> {
    let en = crate::i18n::is_en(locale);
    let mut seen_ids = HashSet::new();
    for m in rows {
        let id = m.id.text.trim();
        if id.is_empty() {
            return Some(
                if en {
                    "Model ID is required."
                } else {
                    "模型 ID 不能为空。"
                }
                .to_string(),
            );
        }
        if !seen_ids.insert(id.to_string()) {
            return Some(
                if en {
                    "Model ID must be unique."
                } else {
                    "模型 ID 不能重复。"
                }
                .to_string(),
            );
        }
        let cw_s = m.context_window.text.trim();
        if !cw_s.is_empty() && parse_capacity_tokens(cw_s).is_none() {
            return Some(
                if en {
                    "Context window must be a positive count, like 131072, 256K, or 1M."
                } else {
                    "上下文窗口必须是正数，例如 131072、256K 或 1M。"
                }
                .to_string(),
            );
        }
        let mt_s = m.max_tokens.text.trim();
        if !mt_s.is_empty() && parse_capacity_tokens(mt_s).is_none() {
            return Some(
                if en {
                    "Max output tokens must be a positive count, like 8192, 64K, or 1M."
                } else {
                    "最大输出 token 数必须是正数，例如 8192、64K 或 1M。"
                }
                .to_string(),
            );
        }
        if m.reasoning_enabled {
            if is_gemini
                && m.reasoning_entries.iter().any(|(lvl, val)| {
                    let t = val.text.trim();
                    !matches!(lvl.as_str(), "minimal" | "low" | "medium" | "high")
                        || (!t.is_empty() && t != lvl.as_str())
                })
            {
                return Some(
                    if en {
                        "This API protocol accepts only the minimal, low, medium, and high levels, each with its level name as the API value. Change or remove the other levels."
                    } else {
                        "此 API 协议仅接受 minimal、low、medium 和 high 档位，且每个档位的 API 参数值须与档位名称相同。请修改或删除其他档位。"
                    }
                    .to_string(),
                );
            }
            if !m.reasoning_entries.iter().any(|(lvl, _)| lvl != "off") {
                return Some(
                    if en {
                        "Add at least one level besides Off, or turn reasoning levels off."
                    } else {
                        "至少添加一个 Off 以外的档位；不需要思考请关闭推理等级。"
                    }
                    .to_string(),
                );
            }
        }
    }
    None
}

pub(crate) fn validate_retry_policy(su: &SettingsUiState, locale: &str) -> Option<String> {
    let en = crate::i18n::is_en(locale);
    let mode = su.edit_retry_mode.trim();
    if mode.is_empty() {
        return None;
    }
    let mr = su.edit_retry_max_retries.text.trim();
    if !mr.is_empty() {
        let Ok(v) = mr.parse::<u64>() else {
            return Some(if en { "Max retries must be a positive integer." } else { "最大重试次数必须为正整数。" }.into());
        };
        if v == 0 {
            return Some(if en { "Max retries must be greater than 0." } else { "最大重试次数必须大于 0。" }.into());
        }
    }
    let init_s = su.edit_retry_initial_ms.text.trim();
    let init_v = if init_s.is_empty() {
        None
    } else {
        match init_s.parse::<u64>() {
            Ok(v) if v > 0 => Some(v),
            _ => return Some(if en { "Initial delay (ms) must be greater than 0." } else { "初始延迟 (ms) 必须大于 0。" }.into()),
        }
    };
    let max_s = su.edit_retry_max_ms.text.trim();
    let max_v = if max_s.is_empty() {
        None
    } else {
        match max_s.parse::<u64>() {
            Ok(v) if v > 0 => Some(v),
            _ => return Some(if en { "Max delay (ms) must be greater than 0." } else { "最大延迟 (ms) 必须大于 0。" }.into()),
        }
    };
    if let (Some(i), Some(m)) = (init_v, max_v)
        && i > m
    {
        return Some(if en { "Initial delay cannot exceed max delay." } else { "初始延迟不能大于最大延迟。" }.into());
    }
    let jit_s = su.edit_retry_jitter.text.trim();
    if !jit_s.is_empty() {
        match jit_s.parse::<f64>() {
            Ok(v) if v.is_finite() && (0.0..=1.0).contains(&v) => {}
            _ => return Some(if en { "Jitter ratio must be between 0 and 1." } else { "抖动比例必须在 0 到 1 之间。" }.into()),
        }
    }
    None
}

struct ModelsEditorCtx<'a> {
    prefix: &'a str,
    models: &'a [CustomModelDraft],
    locale: &'a str,
    is_edit: bool,
    is_custom: bool,
    is_gemini: bool,
    overridden: bool,
    has_default_url: bool,
    discovering: bool,
    discover_err: Option<&'a str>,
    provider_ns: &'a str,
    provider_id: &'a str,
    api_protocol: &'a str,
    drag_from: Option<(bool, usize)>,
    drag_hover: Option<(bool, usize)>,
    open_menu: Option<&'a str>,
    validation_err: Option<&'a str>,
}

fn reorder_model_row(s: &mut State, is_edit: bool, from: usize, to: usize) {
    let vec = if is_edit {
        s.settings_ui.edit_models_dirty = true;
        s.settings_ui.edit_models_overridden = true;
        &mut s.settings_ui.edit_models
    } else {
        &mut s.settings_ui.custom_models
    };
    if from < vec.len() && to < vec.len() && from != to {
        let item = vec.remove(from);
        vec.insert(to, item);
    }
}

fn models_editor_block(
    ctx: ModelsEditorCtx<'_>,
    d: Dsw,
    kit: &rune_kit::Kit,
    popups: &mut Vec<El>,
) -> El {
    let prefix = ctx.prefix;
    let models = ctx.models;
    let is_edit = ctx.is_edit;
    let is_custom = ctx.is_custom;
    let is_gemini = ctx.is_gemini;
    let en = crate::i18n::is_en(ctx.locale);
    let mut box_col = col().w_full().gap(8.0);

    // .modelListHead: left title + override status, right Restore defaults & Fetch available models
    let mut head_left = col()
        .gap(2.0)
        .child(
            text(if en { "Models" } else { "模型目录" })
                .font(type_xxs12(500.0))
                .color(d.secondary),
        );
    if is_edit && !is_custom {
        let is_over = ctx.overridden || !models.is_empty();
        head_left = head_left.child(
            text(if is_over {
                if en { "Customized model catalog" } else { "已自定义模型目录" }
            } else if en {
                "Using the adapter defaults"
            } else {
                "正在使用适配器默认模型"
            })
            .font(type_t11(400.0))
            .color(if is_over { d.blue } else { d.tertiary }),
        );
    }
    let mut head_right = row().gap(6.0).center_y();
    if is_edit && !is_custom && (ctx.overridden || !models.is_empty()) {
        head_right = head_right.child(
            chip_btn(
                format!("{prefix}-restore"),
                if en { "Restore defaults" } else { "恢复默认模型" }.into(),
                false,
                d,
            )
            .on_press(|s: &mut State| {
                s.settings_ui.edit_models.clear();
                s.settings_ui.edit_models_overridden = false;
                s.settings_ui.edit_models_dirty = true;
                s.settings_ui.discovered_models.clear();
                s.settings_ui.discover_err = None;
                s.settings_ui.discover_picker_open = false;
            }),
        );
    }
    {
        let pns_disc = ctx.provider_ns.to_string();
        let pid_disc = ctx.provider_id.to_string();
        let api_disc = ctx.api_protocol.to_string();
        let has_def = ctx.has_default_url;
        head_right = head_right.child(
            chip_btn(
                format!("{prefix}-discover"),
                if ctx.discovering {
                    if en { "Asking the provider…" } else { "正在询问提供商…" }
                } else if en {
                    "Fetch available models"
                } else {
                    "获取可用模型"
                }
                .into(),
                false,
                d,
            )
            .on_press(move |s: &mut State| {
                if s.settings_ui.discovering {
                    return;
                }
                let en = crate::i18n::is_en(&s.locale);
                let (url, key, pid_opt, api_opt) = if is_edit {
                    let u = s.settings_ui.base_url_edit.text.trim().to_string();
                    if u.is_empty() && !has_def {
                        s.settings_ui.discover_err = Some(
                            if en {
                                "Enter the base URL first, then fetch."
                            } else {
                                "请先填写 API 地址，再获取。"
                            }
                            .to_string(),
                        );
                        return;
                    }
                    let k = s.settings_ui.api_key_edit.text.trim().to_string();
                    (
                        (!u.is_empty()).then_some(u),
                        (!k.is_empty()).then_some(k),
                        Some(pid_disc.clone()),
                        is_custom.then(|| api_disc.clone()),
                    )
                } else {
                    let u = s.settings_ui.custom_url_edit.text.trim().to_string();
                    if u.is_empty() {
                        s.settings_ui.discover_err = Some(
                            if en {
                                "Enter the base URL first, then fetch."
                            } else {
                                "请先填写 API 地址，再获取。"
                            }
                            .to_string(),
                        );
                        return;
                    }
                    let k = s.settings_ui.custom_key_edit.text.trim().to_string();
                    (
                        Some(u),
                        (!k.is_empty()).then_some(k),
                        None,
                        Some(s.settings_ui.custom_api.clone()),
                    )
                };
                s.settings_ui.discovering = true;
                s.settings_ui.discover_err = None;
                s.settings_ui.discover_is_custom_new = !is_edit;
                s.send(Cmd::DiscoverModels {
                    settings_ns: pns_disc.clone(),
                    provider: pid_opt,
                    base_url: url,
                    api: api_opt,
                    api_key: key,
                });
            }),
        );
    }
    box_col = box_col.child(
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(head_left)
            .child(spacer())
            .child(head_right),
    );
    if let Some(err) = ctx.discover_err {
        box_col = box_col.child(
            text(err.to_string())
                .font(type_t11(400.0))
                .color(d.error)
                .wrap(),
        );
    }

    if models.is_empty() {
        let empty_msg = if !is_custom && is_edit && !ctx.overridden {
            if en {
                "Using the adapter defaults. Click \"+ Add model\" or \"Fetch available models\" to customize."
            } else {
                "正在使用适配器默认模型，可点击「+ 添加模型」或「获取可用模型」来自定义。"
            }
        } else if en {
            "No models will be shown in the selector. Unlisted IDs can still be sent directly."
        } else {
            "模型选择器中将不显示任何模型；目录外 ID 仍可直接发送。"
        };
        box_col = box_col.child(
            row()
                .w_full()
                .px(12.0)
                .py(12.0)
                .radius(12.0)
                .fill(d.layer_1.alpha(0.35))
                .border(0.5, d.border_l3)
                .child(
                    text(empty_msg)
                        .font(type_t11(400.0))
                        .color(d.caption)
                        .wrap(),
                ),
        );
    }

    let total_rows = models.len();
    for (idx, mdl) in models.iter().enumerate() {
        let cell = |key_s: String, ed: &TextEdit, ph: String, w_grow: f32, field: u8| {
            row()
                .h(32.0)
                .px(10.0)
                .radius(12.0)
                .clip_rounded(12.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.5, d.border_l4)
                .grow(w_grow)
                .min_w(0.0)
                .child(
                    text_input(ed, type_s14(400.0))
                        .key(key_s)
                        .label(ph.clone())
                        .single_line()
                        .color(d.text)
                        .placeholder(ph, d.caption)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(move |s: &mut State| {
                            let vec = if is_edit {
                                s.settings_ui.edit_models_dirty = true;
                                s.settings_ui.edit_models_overridden = true;
                                &mut s.settings_ui.edit_models
                            } else {
                                &mut s.settings_ui.custom_models
                            };
                            while vec.len() <= idx {
                                vec.push(CustomModelDraft::default());
                            }
                            match field {
                                0 => &mut vec[idx].id,
                                1 => &mut vec[idx].name,
                                2 => &mut vec[idx].context_window,
                                _ => &mut vec[idx].max_tokens,
                            }
                        }),
                )
        };
        let exp_on = mdl.expanded;
        let is_drag_src = ctx.drag_from == Some((is_edit, idx));
        let is_drag_tgt = ctx.drag_hover == Some((is_edit, idx)) && ctx.drag_from != Some((is_edit, idx));

        let drag_grip = row()
            .key(format!("{prefix}-drag-{idx}"))
            .role("button")
            .label(if en {
                "Reorder model. Drag to reorder, or use the up and down arrow keys."
            } else {
                "调整模型顺序。拖动排序，或使用上下方向键调整顺序。"
            })
            .focusable(total_rows > 1)
            .w(24.0)
            .h(32.0)
            .radius(6.0)
            .center()
            .cursor(if is_drag_src { Cursor::Grabbing } else { Cursor::Grab })
            .hover_fill(if total_rows > 1 { d.hover } else { Color::TRANSPARENT })
            .child(
                icon(&icons::DRAG_HANDLE, 13.0).color(if total_rows > 1 { d.tertiary } else { d.dimmed }),
            )
            .on_drag(move |s: &mut State, dr: &mut Drag, _tx: &mut Tx| {
                if total_rows <= 1 {
                    return;
                }
                match dr.phase {
                    Phase::Down => {
                        s.settings_ui.model_drag_from = Some((is_edit, idx));
                        s.settings_ui.model_drag_hover = Some((is_edit, idx));
                    }
                    Phase::Move => {
                        let step = (dr.dy / 44.0).round() as isize;
                        let target = (idx as isize + step).clamp(0, (total_rows - 1) as isize) as usize;
                        s.settings_ui.model_drag_hover = Some((is_edit, target));
                    }
                    Phase::Up => {
                        let from = s.settings_ui.model_drag_from;
                        let hover = s.settings_ui.model_drag_hover;
                        s.settings_ui.model_drag_from = None;
                        s.settings_ui.model_drag_hover = None;
                        if !dr.cancelled()
                            && let (Some((fe, fi)), Some((he, hi))) = (from, hover)
                            && fe == is_edit
                            && he == is_edit
                            && fi != hi
                        {
                            reorder_model_row(s, is_edit, fi, hi);
                        }
                    }
                }
            })
            .on_key(move |s: &mut State, ev: &KeyEvent, _tx: &mut Tx| match ev.key {
                Key::Up if idx > 0 => {
                    reorder_model_row(s, is_edit, idx, idx - 1);
                    true
                }
                Key::Down if idx + 1 < total_rows => {
                    reorder_model_row(s, is_edit, idx, idx + 1);
                    true
                }
                _ => false,
            });

        let mut card_row = col()
            .w_full()
            .gap(8.0)
            .px(10.0)
            .py(8.0)
            .radius(12.0)
            .fill(if is_drag_src { d.layer_1 } else { d.layer_1.alpha(0.45) })
            .border(
                if is_drag_tgt { 1.5 } else { 0.5 },
                if is_drag_tgt { d.blue } else { d.border_l3 },
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(drag_grip)
                    .child(cell(
                        format!("{prefix}-id-{idx}"),
                        &mdl.id,
                        if en { "Model ID" } else { "模型 ID" }.into(),
                        1.15,
                        0,
                    ))
                    .child(cell(
                        format!("{prefix}-name-{idx}"),
                        &mdl.name,
                        if en { "Uses the model ID when empty" } else { "留空时使用模型 ID" }.into(),
                        1.0,
                        1,
                    ))
                    .child(
                        row()
                            .key(format!("{prefix}-exp-{idx}"))
                            .role("button")
                            .label(if en { "Model options" } else { "模型选项" })
                            .focusable(true)
                            .w(28.0)
                            .h(28.0)
                            .radius(8.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(
                                icon(
                                    if exp_on { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT },
                                    12.0,
                                )
                                .color(d.tertiary),
                            )
                            .on_press(move |s: &mut State| {
                                let vec = if is_edit {
                                    &mut s.settings_ui.edit_models
                                } else {
                                    &mut s.settings_ui.custom_models
                                };
                                if let Some(m) = vec.get_mut(idx) {
                                    m.expanded = !m.expanded;
                                }
                            }),
                    )
                    .child(
                        row()
                            .key(format!("{prefix}-del-{idx}"))
                            .role("button")
                            .label(if en { "Delete model" } else { "删除模型" })
                            .focusable(true)
                            .w(28.0)
                            .h(28.0)
                            .radius(8.0)
                            .center()
                            .hover_fill(d.hover_danger)
                            .child(icon(&icons::TRASH, 13.0).color(d.tertiary))
                            .on_press(move |s: &mut State| {
                                let vec = if is_edit {
                                    s.settings_ui.edit_models_dirty = true;
                                    s.settings_ui.edit_models_overridden = true;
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

        if exp_on {
            let txt_cb = Checkbox::new(mdl.supports_text)
                .label(if en { "Text" } else { "文本" })
                .on_toggle(move |s: &mut State| {
                    let vec = if is_edit {
                        s.settings_ui.edit_models_dirty = true;
                        s.settings_ui.edit_models_overridden = true;
                        &mut s.settings_ui.edit_models
                    } else {
                        &mut s.settings_ui.custom_models
                    };
                    if let Some(m) = vec.get_mut(idx) {
                        m.supports_text = !m.supports_text;
                    }
                })
                .build(kit)
                .key(format!("{prefix}-txt-{idx}"));
            let img_cb = Checkbox::new(mdl.supports_image)
                .label(if en { "Image" } else { "图片" })
                .on_toggle(move |s: &mut State| {
                    let vec = if is_edit {
                        s.settings_ui.edit_models_dirty = true;
                        s.settings_ui.edit_models_overridden = true;
                        &mut s.settings_ui.edit_models
                    } else {
                        &mut s.settings_ui.custom_models
                    };
                    if let Some(m) = vec.get_mut(idx) {
                        m.supports_image = !m.supports_image;
                    }
                })
                .build(kit)
                .key(format!("{prefix}-img-{idx}"));

            let allowed_levels: Vec<&'static str> = if is_gemini {
                vec!["minimal", "low", "medium", "high"]
            } else {
                REASONING_LEVEL_OPTIONS.to_vec()
            };
            let used_levels: Vec<String> = mdl
                .reasoning_entries
                .iter()
                .map(|(l, _)| l.clone())
                .collect();

            let mut reasoning_box = col()
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(
                            text(if en { "Reasoning levels" } else { "推理等级" })
                                .font(type_t11(400.0))
                                .color(d.tertiary),
                        )
                        .child(spacer())
                        .child(
                            Switch::new(mdl.reasoning_enabled)
                                .web()
                                .label(if en { "Reasoning levels" } else { "推理等级" })
                                .hide_label()
                                .on_toggle(move |s: &mut State| {
                                    let vec = if is_edit {
                                        s.settings_ui.edit_models_dirty = true;
                                        s.settings_ui.edit_models_overridden = true;
                                        &mut s.settings_ui.edit_models
                                    } else {
                                        &mut s.settings_ui.custom_models
                                    };
                                    if let Some(m) = vec.get_mut(idx) {
                                        m.reasoning_enabled = !m.reasoning_enabled;
                                        if m.reasoning_enabled && m.reasoning_entries.is_empty() {
                                            let init: &[&str] = if is_gemini {
                                                &["low", "medium", "high"]
                                            } else {
                                                &["off", "low", "medium", "high"]
                                            };
                                            m.reasoning_entries = init
                                                .iter()
                                                .map(|&l| {
                                                    let v = if l == "off" { "" } else { l };
                                                    (l.to_string(), text_edit_from(v))
                                                })
                                                .collect();
                                        }
                                    }
                                })
                                .build(kit)
                                .key(format!("{prefix}-rsn-sw-{idx}")),
                        ),
                );

            if mdl.reasoning_enabled {
                reasoning_box = reasoning_box.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            row()
                                .w(136.0)
                                .child(
                                    text(if en { "Level" } else { "档位" })
                                        .font(type_t11(400.0))
                                        .color(d.caption),
                                ),
                        )
                        .child(
                            row()
                                .grow(1.0)
                                .child(
                                    text(if en { "API value" } else { "API 参数值" })
                                        .font(type_t11(400.0))
                                        .color(d.caption),
                                ),
                        )
                        .child(row().w(28.0)),
                );
                for (r_idx, (lvl, val_ed)) in mdl.reasoning_entries.iter().enumerate() {
                    let menu_id = format!("{prefix}-rsn-lvl-{idx}-{r_idx}");
                    let mut opts: Vec<(String, String)> = Vec::new();
                    if !allowed_levels.contains(&lvl.as_str()) {
                        opts.push((lvl.clone(), lvl.clone()));
                    }
                    for &cand in &allowed_levels {
                        if cand == lvl.as_str() || !used_levels.iter().any(|u| u == cand) {
                            opts.push((cand.to_string(), cand.to_string()));
                        }
                    }
                    let lvl_pick = compact_select_menu(
                        &menu_id,
                        if en { "Level" } else { "档位" },
                        lvl.clone(),
                        opts,
                        lvl.clone(),
                        ctx.open_menu == Some(menu_id.as_str()),
                        move |s, next_lvl| {
                            let vec = if is_edit {
                                s.settings_ui.edit_models_dirty = true;
                                s.settings_ui.edit_models_overridden = true;
                                &mut s.settings_ui.edit_models
                            } else {
                                &mut s.settings_ui.custom_models
                            };
                            if let Some(m) = vec.get_mut(idx)
                                && let Some((cur_lvl, cur_ed)) = m.reasoning_entries.get_mut(r_idx)
                            {
                                let prev = cur_lvl.clone();
                                let cur_t = cur_ed.text.trim().to_string();
                                *cur_lvl = next_lvl.clone();
                                if next_lvl == "off" {
                                    *cur_ed = TextEdit::default();
                                } else if is_gemini || cur_t.is_empty() || cur_t == prev || prev == "off" {
                                    *cur_ed = text_edit_from(&next_lvl);
                                }
                            }
                        },
                        d,
                        kit,
                        popups,
                    );
                    let ph = if lvl == "off" {
                        if en { "Turns reasoning off" } else { "关闭思考" }.to_string()
                    } else {
                        lvl.clone()
                    };
                    let val_input = row()
                        .grow(1.0)
                        .min_w(0.0)
                        .h(32.0)
                        .px(10.0)
                        .radius(12.0)
                        .clip_rounded(12.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.5, d.border_l4)
                        .child(
                            text_input(val_ed, type_xxs12(400.0))
                                .key(format!("{prefix}-rsn-val-{idx}-{r_idx}"))
                                .label(if en { "API value" } else { "API 参数值" })
                                .single_line()
                                .color(d.text)
                                .placeholder(ph, d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(move |s: &mut State| {
                                    let vec = if is_edit {
                                        s.settings_ui.edit_models_dirty = true;
                                        s.settings_ui.edit_models_overridden = true;
                                        &mut s.settings_ui.edit_models
                                    } else {
                                        &mut s.settings_ui.custom_models
                                    };
                                    while vec.len() <= idx {
                                        vec.push(CustomModelDraft::default());
                                    }
                                    while vec[idx].reasoning_entries.len() <= r_idx {
                                        vec[idx]
                                            .reasoning_entries
                                            .push(("low".into(), TextEdit::default()));
                                    }
                                    &mut vec[idx].reasoning_entries[r_idx].1
                                }),
                        );
                    let rm_btn = row()
                        .key(format!("{prefix}-rsn-del-{idx}-{r_idx}"))
                        .role("button")
                        .label(if en { "Delete level" } else { "删除档位" })
                        .focusable(true)
                        .w(28.0)
                        .h(28.0)
                        .radius(8.0)
                        .center()
                        .hover_fill(d.hover_danger)
                        .child(icon(&icons::TRASH, 12.0).color(d.tertiary))
                        .on_press(move |s: &mut State| {
                            let vec = if is_edit {
                                s.settings_ui.edit_models_dirty = true;
                                s.settings_ui.edit_models_overridden = true;
                                &mut s.settings_ui.edit_models
                            } else {
                                &mut s.settings_ui.custom_models
                            };
                            if let Some(m) = vec.get_mut(idx)
                                && r_idx < m.reasoning_entries.len()
                            {
                                m.reasoning_entries.remove(r_idx);
                            }
                        });
                    reasoning_box = reasoning_box.child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(row().w(136.0).child(lvl_pick))
                            .child(val_input)
                            .child(rm_btn),
                    );
                }

                let next_unused = allowed_levels
                    .iter()
                    .copied()
                    .find(|cand| !used_levels.iter().any(|u| u == cand));
                if let Some(cand) = next_unused {
                    let cand_s = cand.to_string();
                    reasoning_box = reasoning_box.child(
                        row().w_full().child(
                            chip_btn(
                                format!("{prefix}-rsn-add-{idx}"),
                                if en { "+ Add level" } else { "+ 添加档位" }.into(),
                                false,
                                d,
                            )
                            .on_press(move |s: &mut State| {
                                let vec = if is_edit {
                                    s.settings_ui.edit_models_dirty = true;
                                    s.settings_ui.edit_models_overridden = true;
                                    &mut s.settings_ui.edit_models
                                } else {
                                    &mut s.settings_ui.custom_models
                                };
                                if let Some(m) = vec.get_mut(idx)
                                    && !m.reasoning_entries.iter().any(|(l, _)| l == &cand_s)
                                {
                                    let v = if cand_s == "off" { "" } else { cand_s.as_str() };
                                    m.reasoning_entries
                                        .push((cand_s.clone(), text_edit_from(v)));
                                }
                            }),
                        ),
                    );
                }
            }

            let mut row2 = col()
                .w_full()
                .gap(10.0)
                .pt(8.0)
                .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(4.0)
                                .child(
                                    text(if en { "Context window" } else { "上下文窗口" })
                                        .font(type_t11(400.0))
                                        .color(d.tertiary),
                                )
                                .child(cell(
                                    format!("{prefix}-cw-{idx}"),
                                    &mdl.context_window,
                                    if en {
                                        "Uses the provider default"
                                    } else {
                                        "使用提供商默认值"
                                    }
                                    .into(),
                                    1.0,
                                    2,
                                )),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(4.0)
                                .child(
                                    text(if en { "Max output tokens" } else { "最大输出 token 数" })
                                        .font(type_t11(400.0))
                                        .color(d.tertiary),
                                )
                                .child(cell(
                                    format!("{prefix}-mt-{idx}"),
                                    &mdl.max_tokens,
                                    if en {
                                        "Uses the provider default"
                                    } else {
                                        "使用提供商默认值"
                                    }
                                    .into(),
                                    1.0,
                                    3,
                                )),
                        ),
                )
                .child(
                    col()
                        .w_full()
                        .gap(4.0)
                        .child(
                            text(if en { "Input types" } else { "输入类型" })
                                .font(type_t11(400.0))
                                .color(d.tertiary),
                        )
                        .child(row().gap(14.0).center_y().child(txt_cb).child(img_cb)),
                )
                .child(reasoning_box);

            if !mdl.extra.is_empty() {
                row2 = row2.child(
                    text(if en {
                        "Extra compat/cost metadata preserved"
                    } else {
                        "已保留兼容/费率等扩展字段"
                    })
                    .font(type_t11(400.0))
                    .color(d.caption),
                );
            }
            card_row = card_row.child(row2);
        }
        box_col = box_col.child(card_row);
    }

    box_col = box_col.child(
        row().w_full().pt(2.0).child(
            chip_btn(
                format!("{prefix}-add"),
                if en { "+ Add model" } else { "+ 添加模型" }.into(),
                false,
                d,
            )
            .on_press(move |s: &mut State| {
                let blank = CustomModelDraft::default();
                if is_edit {
                    s.settings_ui.edit_models.push(blank);
                    s.settings_ui.edit_models_overridden = true;
                    s.settings_ui.edit_models_dirty = true;
                } else {
                    s.settings_ui.custom_models.push(blank);
                }
            }),
        ),
    );
    if let Some(err) = ctx.validation_err {
        box_col = box_col.child(
            text(err.to_string())
                .font(type_t11(400.0))
                .color(d.error)
                .wrap(),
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
    let knob = el()
        .w(16.0)
        .h(16.0)
        .radius(8.0)
        .fill(if on { d.inverted_fg } else { d.switch_thumb_off });
    let mut track = row()
        .key(key_s.to_string())
        .role("switch")
        .checked(on)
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
        .min_w(96.0)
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

fn select_pill_menu_sized<F>(
    menu_id: &str,
    label: &str,
    current_label: String,
    options: Vec<(String, String)>,
    current_val: String,
    is_open: bool,
    on_pick: F,
    height: f32,
    radius: f32,
    min_width: f32,
    font: rune::TextStyle,
    full_width: bool,
    d: Dsw,
    kit: &rune_kit::Kit,
    popups: &mut Vec<El>,
) -> El
where
    F: Fn(&mut State, String) + Clone + 'static,
{
    let id_toggle = menu_id.to_string();
    let id_close = menu_id.to_string();
    let lbl_el = {
        let t = text(current_label).font(font).color(d.text).truncate();
        if full_width { t.grow(1.0).min_w(0.0) } else { t }
    };
    let mut trigger = row()
        .key(format!("{menu_id}-vis"))
        .h(height)
        .px(12.0)
        .gap(8.0)
        .radius(radius)
        .center_y()
        .fill(d.module_platform)
        .hover_fill(d.hover)
        .child(lbl_el)
        .child(icon(&icons::CHEVRON_DOWN, 11.0).color(d.tertiary));
    if full_width {
        trigger = trigger.w_full();
    }

    let mut menu = Menu::new(menu_id.to_string())
        .label(label.to_string())
        .trigger(trigger)
        .open(is_open)
        .placement(Placement::BottomEnd)
        .min_width(min_width);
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
    let built = menu
        .on_close(move |s: &mut State| {
            if s.settings_ui.open_menu.as_deref() == Some(id_close.as_str()) {
                s.settings_ui.open_menu = None;
            }
        })
        .build(kit, popups)
        .role("button")
        .label(label.to_string())
        .focusable(true)
        .focus_ring_radius(radius)
        .on_press(move |s: &mut State| {
            let next = s.settings_ui.open_menu.as_deref() != Some(id_toggle.as_str());
            s.settings_ui.open_menu = next.then(|| id_toggle.clone());
        });
    if full_width {
        built.w_full().into()
    } else {
        built.into()
    }
}

fn selector_pill_menu<F>(
    menu_id: &str,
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
    select_pill_menu_sized(
        menu_id,
        label,
        current_label,
        options,
        current_val,
        is_open,
        on_pick,
        36.0,
        12.0,
        168.0,
        type_s14(400.0),
        false,
        d,
        kit,
        popups,
    )
}

fn compact_select_menu<F>(
    menu_id: &str,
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
    select_pill_menu_sized(
        menu_id,
        label,
        current_label,
        options,
        current_val,
        is_open,
        on_pick,
        32.0,
        10.0,
        120.0,
        type_xxs12(400.0),
        true,
        d,
        kit,
        popups,
    )
}

fn preset_display_in(id: &str, name: &str, locale: &str) -> (String, String) {
    let en = crate::i18n::is_en(locale);
    let title = match id {
        "standard" => if en { "Standard" } else { "标准模式" },
        "ptc" => if en { "PTC" } else { "PTC 模式" },
        "minimal" => if en { "Minimal" } else { "极简模式" },
        "cordis" => if en { "Creator" } else { "创造模式" },
        _ => {
            if !name.is_empty() {
                name
            } else {
                id
            }
        }
    };
    let desc = match id {
        "standard" => if en {
            "Default full toolset for daily chat and software engineering"
        } else {
            "适合日常对话与软件开发任务的默认完整工具集"
        },
        "ptc" => if en {
            "Programmatic tool calling for data analytics and multi-step workflows"
        } else {
            "适合数据统计与多步分析（按需脚本调度工具链）"
        },
        "minimal" => if en {
            "Core read/write and search tools only — lightweight and focused"
        } else {
            "仅保留核心读写与搜索，轻量且快速聚焦"
        },
        "cordis" => if en {
            "Build and debug DeepSeek Harness plugins and presets"
        } else {
            "可用于创建与调试 DeepSeek Harness 插件及预设"
        },
        _ => "",
    };
    (title.to_string(), desc.to_string())
}

// ── 1. 账号与余额 (dsh-client-ui-settings-account) ──

fn render_account_section(s: &State, d: Dsw) -> El {
    let en = crate::i18n::is_en(&s.locale);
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
            if en { "Signed in to DeepSeek" } else { "已登录 DeepSeek" }.to_string()
        } else {
            s.account_name.clone()
        };
        let status_str = if s.account_contact.is_empty() {
            if en { "Account connected" } else { "账号已连接" }.to_string()
        } else {
            s.account_contact.clone()
        };
        let more_info_lbl = crate::i18n::tr(&s.locale, "更多账号信息", "Account details");

        let platform_url = if usage_url.is_empty() {
            "https://platform.deepseek.com".to_string()
        } else if let Some(rest) = usage_url.strip_prefix("https://") {
            let host = rest.split('/').next().unwrap_or("platform.deepseek.com");
            format!("https://{host}")
        } else if let Some(rest) = usage_url.strip_prefix("http://") {
            let host = rest.split('/').next().unwrap_or("platform.deepseek.com");
            format!("http://{host}")
        } else {
            usage_url.clone()
        };
        let usage_fallback = if usage_url.is_empty() {
            "https://platform.deepseek.com/usage".to_string()
        } else {
            usage_url.clone()
        };

        let avatar_badge: El = if let Some(img) = s
            .account_avatar_img
            .as_ref()
            .filter(|i| i.is_ready() && i.size().is_some())
        {
            el().w(32.0)
                .h(32.0)
                .radius(16.0)
                .clip_rounded(16.0)
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill)
                .into()
        } else {
            let fallback: El = if initial.is_empty() || initial == "?" {
                icon(&icons::USER, 16.0).color(d.secondary).into()
            } else {
                text(initial).font(type_xs13(500.0)).color(d.secondary).into()
            };
            row()
                .w(32.0)
                .h(32.0)
                .radius(16.0)
                .center()
                .fill(d.skeleton)
                .child(fallback)
                .into()
        };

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
                .child(avatar_badge)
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
                        .label(more_info_lbl)
                        .focusable(true)
                        .px(8.0)
                        .h(28.0)
                        .gap(4.0)
                        .radius(8.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(text(more_info_lbl).font(type_xs13(400.0)).color(d.secondary))
                        .child(icon(&icons::RIGHT_UP, 12.0).color(d.secondary))
                        .on_press(move |_s: &mut State| open_in_browser(&platform_url)),
                ),
        );

        let wallets: Vec<crate::net::AccountWalletDto> = st_opt
            .map(|x| x.wallets.clone())
            .unwrap_or_default();
        let bonus_wallets: Vec<crate::net::AccountWalletDto> = st_opt
            .map(|x| {
                x.bonus_wallets
                    .iter()
                    .filter(|w| w.balance.trim().parse::<f64>().unwrap_or(0.0) > 0.0)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let bal_available = !wallets.is_empty() || !s.account_balance.is_empty();
        let currency_sym = |c: &str| if c.eq_ignore_ascii_case("USD") { "$" } else { "¥" };

        let mut bal_card = col()
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(4.0)
            .radius(20.0)
            .fill(d.layer_2)
            .border(0.5, d.border_l4);

        if !wallets.is_empty() {
            let show_cur = wallets.len() > 1;
            for w in &wallets {
                let lbl = if show_cur {
                    if en {
                        format!("Top-up balance ({})", w.currency)
                    } else {
                        format!("充值余额 ({})", w.currency)
                    }
                } else if en {
                    "Top-up balance".to_string()
                } else {
                    "充值余额".to_string()
                };
                bal_card = bal_card.child(
                    row()
                        .w_full()
                        .min_h(40.0)
                        .py(6.0)
                        .center_y()
                        .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2)
                        .child(text(lbl).font(type_xs13(400.0)).color(d.secondary))
                        .child(spacer())
                        .child(
                            text(format!("{}{}", currency_sym(&w.currency), w.balance))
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
        } else {
            let platform_lbl = crate::i18n::tr(&s.locale, "前往开放平台查看", "View on Platform");
            bal_card = bal_card.child(
                row()
                    .w_full()
                    .min_h(40.0)
                    .py(6.0)
                    .center_y()
                    .border_sides(
                        [0.0, 0.0, 0.5, 0.0],
                        d.border_l2,
                    )
                    .child(
                        text(if en { "Top-up balance" } else { "充值余额" })
                            .font(type_xs13(400.0))
                            .color(d.secondary),
                    )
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
                            .label(platform_lbl)
                            .focusable(true)
                            .px(4.0)
                            .hover_fill(d.hover)
                            .child(text(platform_lbl).font(type_xs13(400.0)).color(d.blue))
                            .on_press(move |_s: &mut State| {
                                open_in_browser(&usage_fallback);
                            })
                            .into()
                    }),
            );
        }

        if !bonus_wallets.is_empty() {
            let show_cur = bonus_wallets.len() > 1;
            for w in &bonus_wallets {
                let lbl = if show_cur {
                    if en {
                        format!("Granted balance ({})", w.currency)
                    } else {
                        format!("赠金余额 ({})", w.currency)
                    }
                } else if en {
                    "Granted balance".to_string()
                } else {
                    "赠金余额".to_string()
                };
                bal_card = bal_card.child(
                    row()
                        .w_full()
                        .min_h(40.0)
                        .py(6.0)
                        .center_y()
                        .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2)
                        .child(text(lbl).font(type_xs13(400.0)).color(d.secondary))
                        .child(spacer())
                        .child(
                            text(format!("{}{}", currency_sym(&w.currency), w.balance))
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
        } else if !bonus.is_empty() {
            bal_card = bal_card.child(
                row()
                    .w_full()
                    .min_h(40.0)
                    .py(6.0)
                    .center_y()
                    .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2)
                    .child(
                        text(if en { "Granted balance" } else { "赠金余额" })
                            .font(type_xs13(400.0))
                            .color(d.secondary),
                    )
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
                .child(text(if en { "More" } else { "更多" }).font(type_xs13(400.0)).color(d.tertiary))
                .child(spacer())
                .child(
                    btn_md("acc-usage".into(), if en { "Usage" } else { "查询用量" }, false, d)
                        .on_press(move |_s: &mut State| open_in_browser(&usage_url)),
                )
                .child(
                    btn_md("acc-topup".into(), if en { "Top up" } else { "充值" }, true, d)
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
                .child(
                    text(if en {
                        "Complete DeepSeek sign-in in your browser…"
                    } else {
                        "请在浏览器中完成 DeepSeek 账号登录…"
                    })
                    .font(type_s14(500.0))
                    .color(d.text),
                )
                .child(
                    row()
                        .gap(10.0)
                        .center_y()
                        .child(
                            btn_md("acc-open-browser".into(), if en { "Open browser" } else { "打开浏览器" }, true, d).on_press(
                                move |_s: &mut State| {
                                    if !auth_url.is_empty() {
                                        open_in_browser(&auth_url);
                                    }
                                },
                            ),
                        )
                        .child(
                            btn_md("acc-cancel-signin".into(), if en { "Cancel" } else { "取消" }, false, d).on_press(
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
                        .child(
                            text(if en {
                                "Not signed in to DeepSeek Harness"
                            } else {
                                "当前未登录 DeepSeek Harness 账号"
                            })
                            .font(type_s14(400.0))
                            .color(d.text),
                        )
                        .child(
                            text(if en {
                                "Sign in to DeepSeek Harness to get your API key"
                            } else {
                                "登录 DeepSeek Harness 账号获取专属 API Key"
                            })
                            .font(type_xxs12(400.0))
                            .color(d.tertiary),
                        ),
                )
                .child(
                    btn_md("acc-start-signin".into(), if en { "Sign in" } else { "登录" }, true, d).on_press(|s: &mut State| {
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
    let en = crate::i18n::is_en(&s.locale);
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
            "read-only" => if en { "Read-only" } else { "仅可查看" },
            "danger-full-access" => if en { "Full access" } else { "完全权限" },
            _ => if en { "Workspace write" } else { "工作区内修改" },
        };
        let perm_ctrl = selector_pill_menu(
            "set-perm-menu",
            if en { "Default permissions" } else { "默认权限模式" },
            perm_label.to_string(),
            vec![
                ("read-only".into(), if en { "Read-only" } else { "仅可查看" }.into()),
                ("workspace-write".into(), if en { "Workspace write" } else { "工作区内修改" }.into()),
                ("danger-full-access".into(), if en { "Full access" } else { "完全权限" }.into()),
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
            if en { "Permissions" } else { "权限" },
            Some(if en {
                "Choose the default permission mode for new chats"
            } else {
                "选择新会话的默认权限模式"
            }),
            perm_ctrl,
            true,
            d,
        ));
    }

    // 2. 语言 (order 0)
    let lang_label = if en { "English" } else { "简体中文" };
    let lang_ctrl = selector_pill_menu(
        "set-lang-menu",
        if en { "Interface language" } else { "界面语言" },
        lang_label.to_string(),
        vec![("zh".into(), "简体中文".into()), ("en".into(), "English".into())],
        s.locale.clone(),
        om == Some("set-lang-menu"),
        |s, val| {
            s.locale = val.clone();
            s.settings_ui.status_notice = None;
            save_settings(s);
            s.send(Cmd::SetLocale(val.clone()));
            s.mutate_host_setting(
                "locale",
                json!([{"op": "set", "path": ["preference"], "value": val}]),
            );
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        if en { "Language" } else { "语言" },
        None,
        lang_ctrl,
        true,
        d,
    ));

    // 3. 外观 (order 10 — 官方 3 个竖排方块 ThemeCube)
    let mut cubes = row().w_full().gap(8.0);
    for (mode, lbl, ic) in [
        ("light", if en { "Light" } else { "浅色" }, &icons::LIGHT),
        ("dark", if en { "Dark" } else { "深色" }, &icons::DARK),
        ("system", if en { "System" } else { "跟随系统" }, &icons::FOLLOW_SYSTEM),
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
            .child(text(if en { "Appearance" } else { "外观" }).font(type_s14(400.0)).color(d.text))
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
                        .label(if en { "Decrease font size" } else { "减小字号" })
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
                            s.mutate_host_setting(
                                "ui-theme",
                                json!([{"op": "set", "path": ["fontSize"], "value": s.font_size.round() as u32}]),
                            );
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
                        .label(if en { "Increase font size" } else { "增大字号" })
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
                            s.mutate_host_setting(
                                "ui-theme",
                                json!([{"op": "set", "path": ["fontSize"], "value": s.font_size.round() as u32}]),
                            );
                        }),
                ),
        )
        .child(text("px").font(type_s14(400.0)).color(d.secondary));
    c = c.child(flat_divider_row(
        if en { "Font size" } else { "字号大小" },
        Some(if en {
            "Affects chat message font size only"
        } else {
            "仅影响会话内容的字号"
        }),
        fs_ctrl.into(),
        true,
        d,
    ));

    // 4.5 更多字体设置（展开 5 项字体/字号偏好：正文/代码/终端字体 + 代码/终端字号）
    let theme_val = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get("ui-theme"))
        .map(|n| &n.value);
    let code_fs = theme_val
        .and_then(|v| v.get("codeFontSize"))
        .and_then(Value::as_u64)
        .unwrap_or(s.code_font_size.round() as u64) as i64;
    let term_fs = theme_val
        .and_then(|v| v.get("terminalFontSize"))
        .and_then(Value::as_u64)
        .unwrap_or(s.terminal_font_size.round() as u64) as i64;
    let cur_text_ff = theme_val
        .and_then(|v| v.get("textFontFamily"))
        .and_then(Value::as_str)
        .unwrap_or(&s.text_font_family)
        .to_string();
    let cur_code_ff = theme_val
        .and_then(|v| v.get("codeFontFamily"))
        .and_then(Value::as_str)
        .unwrap_or(&s.code_font_family)
        .to_string();
    let cur_term_ff = theme_val
        .and_then(|v| v.get("terminalFontFamily"))
        .and_then(Value::as_str)
        .unwrap_or(&s.terminal_font_family)
        .to_string();
    let more_fonts_lbl = crate::i18n::tr(&s.locale, "更多字体设置", "More font settings");
    let mut fonts_box = col().w_full().border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2);
    fonts_box = fonts_box.child(
        row()
            .key("set-more-fonts-toggle")
            .role("button")
            .label(more_fonts_lbl)
            .focusable(true)
            .w_full()
            .h(44.0)
            .gap(6.0)
            .center_y()
            .hover_fill(d.hover)
            .child(
                icon(
                    if s.settings_ui.more_fonts_open {
                        &icons::CHEVRON_DOWN
                    } else {
                        &icons::CHEVRON_RIGHT
                    },
                    12.0,
                )
                .color(d.secondary),
            )
            .child(text(more_fonts_lbl).font(type_s14(400.0)).color(d.text))
            .on_press(move |s: &mut State| {
                let opening = !s.settings_ui.more_fonts_open;
                s.settings_ui.more_fonts_open = opening;
                if opening && !s.settings_ui.fonts_loaded {
                    s.settings_ui.text_font_edit = text_edit_from(&cur_text_ff);
                    s.settings_ui.code_font_edit = text_edit_from(&cur_code_ff);
                    s.settings_ui.terminal_font_edit = text_edit_from(&cur_term_ff);
                    s.settings_ui.fonts_loaded = true;
                }
            }),
    );
    if s.settings_ui.more_fonts_open {
        let mut sub_fonts = col().w_full().pl(16.0).pb(12.0).gap(10.0);
        let mk_size_row = |key_prefix: &str, lbl: &str, cur_px: i64, host_field: &'static str| -> El {
            let dec_next = (cur_px - 1).clamp(10, 22);
            let inc_next = (cur_px + 1).clamp(10, 22);
            row()
                .w_full()
                .center_y()
                .child(text(lbl.to_string()).font(type_xs13(400.0)).color(d.secondary))
                .child(spacer())
                .child(
                    row()
                        .h(32.0)
                        .px(6.0)
                        .gap(4.0)
                        .radius(10.0)
                        .center_y()
                        .fill(d.module_platform)
                        .child(
                            row()
                                .key(format!("{key_prefix}-dec"))
                                .role("button")
                                .label(if en { "Decrease" } else { "减小" })
                                .focusable(cur_px > 10)
                                .w(22.0)
                                .h(22.0)
                                .radius(6.0)
                                .center()
                                .hover_fill(d.hover)
                                .child(text("−").font(type_xs13(500.0)).color(if cur_px > 10 { d.text } else { d.caption }))
                                .on_press(move |s: &mut State| {
                                    if host_field == "codeFontSize" {
                                        s.code_font_size = dec_next as f32;
                                    } else {
                                        s.terminal_font_size = dec_next as f32;
                                    }
                                    save_settings(s);
                                    s.mutate_host_setting(
                                        "ui-theme",
                                        json!([{"op": "set", "path": [host_field], "value": dec_next}]),
                                    );
                                }),
                        )
                        .child(text(format!("{cur_px}px")).font(type_xs13(500.0)).color(d.text).px(4.0))
                        .child(
                            row()
                                .key(format!("{key_prefix}-inc"))
                                .role("button")
                                .label(if en { "Increase" } else { "增大" })
                                .focusable(cur_px < 22)
                                .w(22.0)
                                .h(22.0)
                                .radius(6.0)
                                .center()
                                .hover_fill(d.hover)
                                .child(text("+").font(type_xs13(500.0)).color(if cur_px < 22 { d.text } else { d.caption }))
                                .on_press(move |s: &mut State| {
                                    if host_field == "codeFontSize" {
                                        s.code_font_size = inc_next as f32;
                                    } else {
                                        s.terminal_font_size = inc_next as f32;
                                    }
                                    save_settings(s);
                                    s.mutate_host_setting(
                                        "ui-theme",
                                        json!([{"op": "set", "path": [host_field], "value": inc_next}]),
                                    );
                                }),
                        ),
                )
                .into()
        };
        sub_fonts = sub_fonts
            .child(mk_size_row("set-code-fs", crate::i18n::tr(&s.locale, "代码字号", "Code font size"), code_fs, "codeFontSize"))
            .child(mk_size_row("set-term-fs", crate::i18n::tr(&s.locale, "终端字号", "Terminal font size"), term_fs, "terminalFontSize"));

        for (fkey, flbl, ed, host_field) in [
            ("text", crate::i18n::tr(&s.locale, "界面与正文字体", "Interface & text font"), &s.settings_ui.text_font_edit, "textFontFamily"),
            ("code", crate::i18n::tr(&s.locale, "代码字体", "Code font"), &s.settings_ui.code_font_edit, "codeFontFamily"),
            ("term", crate::i18n::tr(&s.locale, "终端字体", "Terminal font"), &s.settings_ui.terminal_font_edit, "terminalFontFamily"),
        ] {
            let ph = crate::i18n::tr(&s.locale, "留空使用默认字体栈", "Leave blank for default stack");
            sub_fonts = sub_fonts.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(text(flbl.to_string()).font(type_xs13(400.0)).color(d.secondary).w(128.0))
                    .child(
                        row()
                            .grow(1.0)
                            .h(30.0)
                            .px(10.0)
                            .radius(10.0)
                            .clip_rounded(10.0)
                            .center_y()
                            .fill(d.layer_1)
                            .border(0.5, d.border_l4)
                            .child(
                                text_input(ed, type_xxs12(400.0))
                                    .key(format!("set-ff-{fkey}"))
                                    .label(flbl.to_string())
                                    .single_line()
                                    .color(d.text)
                                    .placeholder(ph, d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .on_edit(move |s: &mut State| match fkey {
                                        "text" => &mut s.settings_ui.text_font_edit,
                                        "code" => &mut s.settings_ui.code_font_edit,
                                        _ => &mut s.settings_ui.terminal_font_edit,
                                    }),
                            ),
                    )
                    .child(
                        chip_btn(
                            format!("set-ff-apply-{fkey}"),
                            crate::i18n::tr(&s.locale, "应用", "Apply").into(),
                            false,
                            d,
                        )
                        .on_press(move |s: &mut State| {
                            let val = match fkey {
                                "text" => {
                                    let v = s.settings_ui.text_font_edit.text.trim().to_string();
                                    s.text_font_family = v.clone();
                                    v
                                }
                                "code" => {
                                    let v = s.settings_ui.code_font_edit.text.trim().to_string();
                                    s.code_font_family = v.clone();
                                    v
                                }
                                _ => {
                                    let v = s.settings_ui.terminal_font_edit.text.trim().to_string();
                                    s.terminal_font_family = v.clone();
                                    v
                                }
                            };
                            save_settings(s);
                            s.mutate_host_setting(
                                "ui-theme",
                                json!([{"op": "set", "path": [host_field], "value": val}]),
                            );
                        }),
                    ),
            );
        }
        fonts_box = fonts_box.child(sub_fonts);
    }
    c = c.child(fonts_box);

    // 5. 工作步骤展示 (order 12)
    let tv_label = match s.transcript_view.as_str() {
        "compact" => if en { "Compact" } else { "简洁" },
        "detailed" => if en { "Detailed" } else { "详细" },
        "verbose" => if en { "Verbose" } else { "完全展开" },
        _ => if en { "Standard" } else { "标准" },
    };
    let steps_lbl = crate::i18n::tr(&s.locale, "工作步骤展示", "Transcript detail");
    let tv_ctrl = selector_pill_menu(
        "set-transcript-menu",
        steps_lbl,
        tv_label.to_string(),
        vec![
            ("compact".into(), if en { "Compact" } else { "简洁" }.into()),
            ("standard".into(), if en { "Standard" } else { "标准" }.into()),
            ("detailed".into(), if en { "Detailed" } else { "详细" }.into()),
            ("verbose".into(), if en { "Verbose" } else { "完全展开" }.into()),
        ],
        s.transcript_view.clone(),
        om == Some("set-transcript-menu"),
        |s, val| {
            s.transcript_view = val.clone();
            save_settings(s);
            s.mutate_host_setting(
                "ui-chat",
                json!([{"op": "set", "path": ["transcriptView"], "value": val}]),
            );
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        steps_lbl,
        Some(if en {
            "Choose how much tool call detail to display"
        } else {
            "选择希望看到多少工具调用细节"
        }),
        tv_ctrl,
        true,
        d,
    ));

    // 5.2 工作步骤收起时机 & 收起后显示的回复
    let chat_ns_val = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get("ui-chat"))
        .map(|n| &n.value);
    let collapse_timing = chat_ns_val
        .and_then(|v| v.get("collapseTiming"))
        .and_then(Value::as_str)
        .unwrap_or(&s.collapse_timing)
        .to_string();
    let collapse_lbl = crate::i18n::tr(&s.locale, "工作步骤收起时机", "When to collapse work steps");
    let collapse_disp = if collapse_timing == "next-input" {
        if en { "On next message" } else { "下次有新消息时" }
    } else if en {
        "After completion"
    } else {
        "回答结束后"
    };
    let collapse_ctrl = selector_pill_menu(
        "set-collapse-menu",
        collapse_lbl,
        collapse_disp.to_string(),
        vec![
            ("completion".into(), if en { "After completion" } else { "回答结束后" }.into()),
            ("next-input".into(), if en { "On next message" } else { "下次有新消息时" }.into()),
        ],
        collapse_timing,
        om == Some("set-collapse-menu"),
        |s, val| {
            s.collapse_timing = val.clone();
            save_settings(s);
            s.mutate_host_setting(
                "ui-chat",
                json!([{"op": "set", "path": ["collapseTiming"], "value": val}]),
            );
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        collapse_lbl,
        Some(if en {
            "Choose when to automatically collapse work steps"
        } else {
            "选择何时自动收起工作步骤"
        }),
        collapse_ctrl,
        true,
        d,
    ));

    let folded_replies = chat_ns_val
        .and_then(|v| v.get("foldedReplies"))
        .and_then(Value::as_str)
        .unwrap_or(&s.folded_replies)
        .to_string();
    let folded_lbl = crate::i18n::tr(&s.locale, "收起后显示的回复", "Replies kept after collapsing");
    let folded_disp = if folded_replies == "final" {
        if en { "Final answer only" } else { "仅最终回答" }
    } else if en {
        "All replies"
    } else {
        "全部回复"
    };
    let folded_ctrl = selector_pill_menu(
        "set-folded-menu",
        folded_lbl,
        folded_disp.to_string(),
        vec![
            ("all".into(), if en { "All replies" } else { "全部回复" }.into()),
            ("final".into(), if en { "Final answer only" } else { "仅最终回答" }.into()),
        ],
        folded_replies,
        om == Some("set-folded-menu"),
        |s, val| {
            s.folded_replies = val.clone();
            save_settings(s);
            s.mutate_host_setting(
                "ui-chat",
                json!([{"op": "set", "path": ["foldedReplies"], "value": val}]),
            );
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        folded_lbl,
        Some(if en {
            "Which assistant messages remain visible when steps collapse"
        } else {
            "工作步骤收起后，保留哪些助手回复"
        }),
        folded_ctrl,
        true,
        d,
    ));

    // 6. 显示代码工作视图 (order 15)
    let devtools_lbl = crate::i18n::tr(&s.locale, "显示代码工作视图", "Developer code view");
    c = c.child(flat_divider_row(
        devtools_lbl,
        Some(if en {
            "Show trajectory, turn code diffs, and full Agent preset switcher"
        } else {
            "开启后，显示轨迹、本轮代码差异，可选择完整的 Agent 预设切换"
        }),
        toggle_switch("set-devtools-toggle", devtools_lbl, s.developer_tools, d).on_press(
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
    let edit_sc_lbl = crate::i18n::tr(&s.locale, "编辑快捷键", "Edit shortcuts");
    let sc_btn = row()
        .key("set-open-shortcuts")
        .role("button")
        .label(edit_sc_lbl)
        .focusable(true)
        .h(36.0)
        .min_w(90.0)
        .px(14.0)
        .radius(12.0)
        .center()
        .fill(d.module_platform)
        .hover_fill(d.hover)
        .child(text(edit_sc_lbl).font(type_s14(400.0)).color(d.text))
        .on_press(|s: &mut State| {
            s.settings_ui.open_menu = None;
            s.shortcuts_ui.open = true;
            s.shortcuts_ui.recording_id = None;
            s.shortcuts_ui.conflict_msg = None;
            s.shortcuts_ui.confirm_reset_all = false;
            s.shortcuts_ui.search_edit = TextEdit::default();
        });
    c = c.child(flat_divider_row(
        if en { "Keyboard shortcuts" } else { "快捷键" },
        Some(if en {
            "View and edit available keyboard shortcuts and input actions"
        } else {
            "查看和编辑当前可用的快捷键和输入操作"
        }),
        sc_btn.into(),
        true,
        d,
    ));

    // 8. 网页链接默认打开方式 (order 17)
    let link_label = if s.link_opening == "sidebar" {
        if en { "In-app sidebar" } else { "应用内侧边栏" }
    } else if en {
        "Default browser"
    } else {
        "默认浏览器"
    };
    let link_lbl = crate::i18n::tr(&s.locale, "网页链接默认打开方式", "Default link target");
    let link_ctrl = selector_pill_menu(
        "set-link-menu",
        link_lbl,
        link_label.to_string(),
        vec![
            ("sidebar".into(), if en { "In-app sidebar" } else { "应用内侧边栏" }.into()),
            ("browser".into(), if en { "Default browser" } else { "默认浏览器" }.into()),
        ],
        s.link_opening.clone(),
        om == Some("set-link-menu"),
        |s, val| {
            s.link_opening = val.clone();
            save_settings(s);
            let wire_val = if val == "sidebar" { "sidebar" } else { "new-tab" };
            s.mutate_host_setting(
                "ui-chat",
                json!([{"op": "set", "path": ["linkOpening"], "value": wire_val}]),
            );
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        link_lbl,
        Some(if en {
            "Where web links clicked in conversation open"
        } else {
            "对话中网页链接的打开位置"
        }),
        link_ctrl,
        true,
        d,
    ));

    // 9. 繁忙时的发送行为 (order 20)
    let enter_label = if s.busy_enter_mode == "steer" {
        if en { "Steer" } else { "插话发送" }
    } else if en {
        "Queue"
    } else {
        "排队发送"
    };
    let busy_lbl = crate::i18n::tr(&s.locale, "繁忙时的发送行为", "Send behavior while busy");
    let enter_ctrl = selector_pill_menu(
        "set-enter-menu",
        busy_lbl,
        enter_label.to_string(),
        vec![
            ("queue".into(), if en { "Queue" } else { "排队发送" }.into()),
            ("steer".into(), if en { "Steer" } else { "插话发送" }.into()),
        ],
        s.busy_enter_mode.clone(),
        om == Some("set-enter-menu"),
        |s, val| {
            s.busy_enter_mode = val.clone();
            save_settings(s);
            s.mutate_host_setting(
                "ui-conversation",
                json!([{"op": "set", "path": ["busyEnter"], "value": val}]),
            );
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        busy_lbl,
        Some(if en {
            "Enter / Send action while the agent runs; Cmd/Ctrl+Enter uses the opposite action"
        } else {
            "智能体运行时 Enter 键和发送按钮的行为；Cmd/Ctrl+Enter 使用另一行为"
        }),
        enter_ctrl,
        true,
        d,
    ));

    // 10. 性能与用量 (order 30)
    let perf_label = if s.performance_usage == "compact" {
        if en { "Compact" } else { "简洁" }
    } else if en {
        "Detailed"
    } else {
        "详细"
    };
    let perf_lbl = crate::i18n::tr(&s.locale, "性能与用量", "Performance & usage");
    let perf_ctrl = selector_pill_menu(
        "set-perf-menu",
        perf_lbl,
        perf_label.to_string(),
        vec![
            ("compact".into(), if en { "Compact" } else { "简洁" }.into()),
            ("detailed".into(), if en { "Detailed" } else { "详细" }.into()),
        ],
        s.performance_usage.clone(),
        om == Some("set-perf-menu"),
        |s, val| {
            s.performance_usage = val.clone();
            save_settings(s);
            s.mutate_host_setting(
                "ui-chat",
                json!([{"op": "set", "path": ["performanceUsage"], "value": val}]),
            );
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        perf_lbl,
        Some(if en {
            "Choose how detailed performance and token usage metrics appear"
        } else {
            "选择性能与用量信息展示的详细程度"
        }),
        perf_ctrl,
        true,
        d,
    ));

    // 11. Session Log 上传 (order 90, 默认开启)
    let session_log_on = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get("session-log-deepseek"))
        .and_then(|ns| ns.value.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if s.settings_ui
        .snapshot
        .as_ref()
        .is_some_and(|sn| sn.namespaces.contains_key("session-log-deepseek"))
        || s.settings_ui.snapshot.is_none()
    {
        c = c.child(flat_divider_row(
            if en {
                "Upload Session Log when using official model API"
            } else {
                "在使用官方模型 API 时上传 Session Log"
            },
            Some(if en {
                "Help improve DeepSeek models and products"
            } else {
                "帮助改进 DeepSeek 模型与产品"
            }),
            toggle_switch(
                "set-session-log",
                if en { "Upload Session Log" } else { "上传 Session Log" },
                session_log_on,
                d,
            )
            .on_press(move |s: &mut State| {
                s.mutate_host_setting(
                    "session-log-deepseek",
                    json!([{"op": "set", "path": ["enabled"], "value": !session_log_on}]),
                );
            }),
            true,
            d,
        ));
    }

    // 12. React 兼容层（普通设置项——非固定底栏）
    let can_open = s.compat_enabled && s.web_url.is_some();
    let compat_hint = if s.compat_enabled {
        if en {
            "Open official Web GUI on demand in your system browser to render React plugins (zero memory until opened)"
        } else {
            "按需在系统浏览器打开官方 Web GUI 渲染 React 插件（未启动时零内存占用）"
        }
    } else if en {
        "Disabled — open official Web GUI on demand in browser to render React plugins (some plugins may error when off)"
    } else {
        "已关闭——按需在浏览器打开官方 Web GUI 渲染 React 插件（关闭时相关插件可能报错）"
    };
    let compat_ctrl = row()
        .gap(10.0)
        .center_y()
        .child(
            toggle_switch(
                "compat-toggle",
                if en {
                    "Toggle React compatibility layer"
                } else {
                    "切换 React 兼容层"
                },
                s.compat_enabled,
                d,
            )
            .on_press(|s: &mut State| {
                s.compat_enabled = !s.compat_enabled;
                save_settings(s);
            }),
        )
        .child(
            chip_btn(
                "compat-open".into(),
                if en { "Open in browser" } else { "在浏览器中打开" }.into(),
                false,
                d,
            )
            .on_press(move |s: &mut State| {
                if can_open
                    && let Some(url) = s.web_url.clone()
                {
                    s.compat_opened_once = true;
                    open_in_browser(&url);
                } else if !s.compat_enabled {
                    s.settings_ui.status_notice = Some(
                        crate::i18n::tr(
                            &s.locale,
                            "请先启用 React 兼容层",
                            "Enable the React compatibility layer first",
                        )
                        .to_string(),
                    );
                }
            }),
        );
    c = c.child(flat_divider_row(
        if en {
            "React compatibility layer (Web GUI surface)"
        } else {
            "React 兼容层（Web GUI 表面）"
        },
        Some(compat_hint),
        compat_ctrl.into(),
        true,
        d,
    ));

    // 12.5 重启后端服务
    c = c.child(flat_divider_row(
        if en { "Restart host service" } else { "重启后端服务" },
        Some(if en {
            "Restart the background Node host process while preserving chats and settings."
        } else {
            "重新启动后台 Node Host 进程，保留现有会话与设置。"
        }),
        btn_md("gen-restart-host".into(), if en { "Restart" } else { "重启服务" }, false, d)
            .on_press(|s: &mut State| {
                s.send(Cmd::RestartHost);
                let msg = crate::i18n::tr(&s.locale, "正在重启后端服务…", "Restarting host service…");
                s.toast_msg = Some((msg.into(), s.last_clock + 3.0));
            })
            .into(),
        true,
        d,
    ));

    // 12.8 更新渠道
    let update_channel = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get("auto-update"))
        .and_then(|ns| ns.value.get("channel"))
        .and_then(Value::as_str)
        .unwrap_or("stable")
        .to_string();
    let upd_lbl = crate::i18n::tr(&s.locale, "更新渠道", "Update channel");
    let upd_disp = if update_channel == "beta" {
        if en { "Preview (Beta)" } else { "预览版 (Beta)" }
    } else if en {
        "Stable"
    } else {
        "稳定版"
    };
    let upd_ctrl = selector_pill_menu(
        "set-upd-channel-menu",
        upd_lbl,
        upd_disp.to_string(),
        vec![
            ("stable".into(), if en { "Stable" } else { "稳定版" }.into()),
            ("beta".into(), if en { "Preview (Beta)" } else { "预览版 (Beta)" }.into()),
        ],
        update_channel,
        om == Some("set-upd-channel-menu"),
        |s, val| {
            s.mutate_host_setting(
                "auto-update",
                json!([{"op": "set", "path": ["channel"], "value": val}]),
            );
        },
        d,
        kit,
        popups,
    );
    c = c.child(flat_divider_row(
        upd_lbl,
        Some(if en {
            "Choose which release channel to receive desktop updates from"
        } else {
            "选择接收桌面端更新的版本渠道"
        }),
        upd_ctrl,
        true,
        d,
    ));

    // 13. 当前版本 (order 100 — 无底边分割线)
    c = c.child(
        row().w_full().py(16.0).child(
            text(if en {
                format!("Version: {} (Rune native)", env!("CARGO_PKG_VERSION"))
            } else {
                format!("当前版本：{}（Rune 原生）", env!("CARGO_PKG_VERSION"))
            })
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
    let en = crate::i18n::is_en(&s.locale);
    let mut c = col().w_full().max_w(720.0).gap(12.0);
    c = c.child(text(if en { "Models" } else { "模型" }).font(type_s16(500.0)).color(d.text));
    c = c.child(
        text(if en {
            "Enter an API key for each provider to use its models."
        } else {
            "填入各提供商的 API 密钥即可使用其模型。"
        })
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
            if en {
                format!(" and {} total", s.settings_ui.llm_providers.len())
            } else {
                format!(" 等共 {} 个", s.settings_ui.llm_providers.len())
            }
        } else if en {
            format!(" ({} total)", s.settings_ui.llm_providers.len())
        } else {
            format!("（共 {} 个）", s.settings_ui.llm_providers.len())
        };
        let sep = if en { ", " } else { "、" };
        let prefix = if en { "Discovered LLM providers: " } else { "已发现 LLM 提供商：" };
        c = c.child(
            text(format!("{prefix}{}{}", names.join(sep), suffix))
                .font(type_t11(400.0))
                .color(d.caption)
                .wrap(),
        );
    }

    let snap_ref = s.settings_ui.snapshot.as_ref();
    let is_provider_configured = |pid: &str, pns: &str, ppath: &[String], is_custom: bool| -> bool {
        if is_custom
            || s.settings_ui.editing_provider.as_deref() == Some(pid)
            || (!pns.is_empty() && pns != "llm-pi-ai")
        {
            return true;
        }
        let cred_k = resolve_provider_cred_ref(pid, pns, ppath, snap_ref);
        if s.settings_ui.credentials.get(&cred_k).is_some_and(|st| st.configured) {
            return true;
        }
        if let Some(sn) = snap_ref
            && let Some(ns) = sn.namespaces.get(pns)
            && let Some(mut cur) = ns.user.as_ref()
        {
            let mut ok = true;
            for seg in ppath {
                if let Some(next) = cur.get(seg) {
                    cur = next;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok && !cur.is_null() {
                return true;
            }
        }
        false
    };

    let mut all_provs: Vec<(String, String, String, Vec<String>, bool, Option<String>, Option<String>)> =
        if !s.settings_ui.configurable_providers.is_empty() {
            s.settings_ui
                .configurable_providers
                .iter()
                .map(|p| {
                    let is_custom = p.declared;
                    (
                        p.provider.clone(),
                        p.display_name.clone(),
                        p.settings_ns.clone(),
                        p.settings_path.clone(),
                        is_custom,
                        p.error.clone(),
                        p.default_base_url.clone(),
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
                        None,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };

    let configured_provs: Vec<_> = all_provs
        .iter()
        .filter(|(pid, _, pns, ppath, is_custom, _, _)| {
            is_provider_configured(pid, pns, ppath, *is_custom)
        })
        .cloned()
        .collect();
    let prov_list = if !configured_provs.is_empty() {
        configured_provs
    } else {
        std::mem::take(&mut all_provs)
    };
    let mut rows_col = col().w_full().gap(8.0).pt(6.0);

    for (pid, ptitle, pns, ppath, is_custom, perr, default_base_url) in prov_list {
        let cred_key = resolve_provider_cred_ref(&pid, &pns, &ppath, snap_ref);
        let cred_stat = s.settings_ui.credentials.get(&cred_key);
        let configured = cred_stat.is_some_and(|st| st.configured);
        let readonly_env = cred_stat.is_some_and(|st| st.configured && !st.writable);
        let is_account_prov = pid == "deepseek-account";
        let acct_connected = !s.account_name.is_empty()
            || !s.account_contact.is_empty()
            || s.settings_ui
                .account_state
                .as_ref()
                .is_some_and(|st| st.status == "credential-stored");
        let is_editing = !is_account_prov && s.settings_ui.editing_provider.as_deref() == Some(pid.as_str());
        let has_path_in = |root_opt: Option<&Value>| -> bool {
            let Some(mut cur) = root_opt else {
                return false;
            };
            for seg in &ppath {
                let Some(next) = cur.get(seg) else {
                    return false;
                };
                cur = next;
            }
            !cur.is_null()
        };
        let has_user_entry = snap_ref
            .and_then(|sn| sn.namespaces.get(&pns))
            .is_some_and(|n| has_path_in(n.user.as_ref()));
        let has_base_entry = snap_ref
            .and_then(|sn| sn.namespaces.get(&pns))
            .is_some_and(|n| has_path_in(n.base.as_ref()));
        let removable = (!ppath.is_empty() && has_user_entry && !has_base_entry)
            || (snap_ref.is_none() && is_custom);
        let dot_ok = if is_account_prov { acct_connected } else { configured };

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
                    .child(text(if en { "Custom" } else { "自定义" }).font(type_t11(400.0)).color(d.tertiary)),
            );
        }
        head = head.child(
            el().w(8.0)
                .h(8.0)
                .radius(4.0)
                .fill(if dot_ok { d.success } else { d.error }),
        );
        if is_account_prov {
            head = head.child(spacer()).child(
                text(if acct_connected {
                    if en { "Signed in" } else { "已登录账号" }
                } else if en {
                    "Signed out"
                } else {
                    "未登录"
                })
                .font(type_xxs12(400.0))
                .color(if acct_connected { d.success } else { d.tertiary }),
            );
        } else {
            head = head.child(spacer()).child(
                chip_btn(
                    format!("mdl-edit-{pid}"),
                    if is_editing {
                        if en { "Collapse" } else { "收起" }
                    } else if en {
                        "Edit"
                    } else {
                        "编辑"
                    }
                    .into(),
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
        }
        if removable {
            head = head.child(
                row()
                    .key(format!("mdl-del-{pid}"))
                    .role("button")
                    .label(if en { format!("Delete {ptitle}") } else { format!("删除 {ptitle}") })
                    .focusable(true)
                    .h(28.0)
                    .px(10.0)
                    .radius(8.0)
                    .center()
                    .border(0.5, d.border_l3)
                    .hover_fill(d.hover_danger)
                    .child(text(if en { "Delete" } else { "删除" }).font(type_xxs12(400.0)).color(d.error))
                    .on_press(move |s: &mut State| {
                        s.settings_ui.delete_provider_confirm =
                            Some((pid_del.clone(), pns_del.clone()));
                    }),
            );
        }
        card = card.child(head);
        if let Some(err) = perr {
            card = card.child(text(err).font(type_t11(400.0)).color(d.error).wrap());
        }
        if s.settings_ui
            .delete_provider_confirm
            .as_ref()
            .is_some_and(|(id, _)| id == &pid)
        {
            let pid_yes = pid.clone();
            let pns_yes = pns.clone();
            let cred_del = cred_key.clone();
            let del_unset_ok = !readonly_env && is_valid_credential_ref(&cred_del);
            card = card.child(
                row()
                    .key(format!("mdl-del-confirm-{pid}"))
                    .w_full()
                    .px(12.0)
                    .py(8.0)
                    .gap(8.0)
                    .radius(12.0)
                    .center_y()
                    .fill(d.error_bg)
                    .border(0.5, d.error.alpha(0.4))
                    .child(icon(&icons::WARNING_TRIANGLE, 13.0).color(d.error))
                    .child(
                        text(if en {
                            format!("Delete custom provider \"{ptitle}\"?")
                        } else {
                            format!("确认删除自定义提供商“{ptitle}”？")
                        })
                        .font(type_xxs12(500.0))
                        .color(d.error)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                    )
                    .child(
                        btn_md(format!("mdl-del-no-{pid}"), if en { "Cancel" } else { "取消" }, false, d)
                            .on_press(|s: &mut State| s.settings_ui.delete_provider_confirm = None),
                    )
                    .child(
                        row()
                            .key(format!("mdl-del-yes-{pid}"))
                            .role("button")
                            .label(if en {
                                format!("Confirm delete {ptitle}")
                            } else {
                                format!("确认删除 {ptitle}")
                            })
                            .focusable(true)
                            .h(30.0)
                            .px(12.0)
                            .radius(10.0)
                            .center()
                            .fill(d.error)
                            .child(
                                text(if en { "Confirm delete" } else { "确认删除" })
                                    .font(type_xxs12(500.0))
                                    .color(Color::WHITE),
                            )
                            .on_press(move |s: &mut State| {
                                s.settings_ui.delete_provider_confirm = None;
                                s.mutate_host_setting(
                                    &pns_yes,
                                    json!([{"op": "unset", "path": ["providers", pid_yes.clone()]}]),
                                );
                                if del_unset_ok {
                                    s.send(Cmd::UnsetCredential { cred_ref: cred_del.clone() });
                                }
                                if s.settings_ui.editing_provider.as_deref() == Some(pid_yes.as_str()) {
                                    s.settings_ui.editing_provider = None;
                                }
                                s.send(Cmd::ListConfigurableProviders);
                            }),
                    ),
            );
        }

        if is_editing {
            let key_placeholder = if readonly_env {
                if en { "Provided by host environment (read-only)" } else { "由启动环境提供（只读）" }
            } else if configured {
                if en { "Configured — enter a new key to replace" } else { "已配置——输入新值可替换" }
            } else if en {
                "Enter API key"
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
                );
            if readonly_env {
                ed = ed.child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(6.0)
                        .gap(6.0)
                        .radius(8.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.5, d.border_l2)
                        .child(icon(&icons::SHIELD, 12.0).color(d.secondary))
                        .child(
                            text(if en {
                                "Managed by environment variables or external config (read-only)."
                            } else {
                                "密钥由环境变量或外部配置管理，处于只读锁定状态"
                            })
                            .font(type_t11(400.0))
                            .color(d.secondary)
                            .wrap(),
                        ),
                );
            }
            let api_key_lbl = crate::i18n::tr(&s.locale, "API 密钥", "API key");
            let adv_lbl = crate::i18n::tr(&s.locale, "自定义设置", "Custom settings");
            let help_pop = Popover::new("mdl-apikey-help-pop")
                .label(if en { "API key help" } else { "API 密钥说明" })
                .trigger(
                    row()
                        .key("mdl-apikey-help-vis")
                        .w(20.0)
                        .h(20.0)
                        .radius(10.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(text("?").font(type_t11(600.0)).color(d.tertiary)),
                )
                .open(s.settings_ui.api_key_help_open)
                .placement(Placement::TopStart)
                .gutter(6.0)
                .padding(8.0)
                .child(
                    col()
                        .w(240.0)
                        .gap(4.0)
                        .child(
                            text(if en {
                                format!("Stored under credential reference {cred_key}. Leave blank when editing other fields to keep the saved key.")
                            } else {
                                format!("密钥存储在凭据 {cred_key} 中。仅修改地址或模型列表时留空即可保留已保存的密钥。")
                            })
                            .font(type_t11(400.0))
                            .color(d.secondary)
                            .wrap(),
                        ),
                )
                .on_close(|s: &mut State| s.settings_ui.api_key_help_open = false)
                .build(kit, popups)
                .role("button")
                .label(if en { "API key help" } else { "API 密钥说明" })
                .focusable(true)
                .on_press(|s: &mut State| {
                    s.settings_ui.api_key_help_open = !s.settings_ui.api_key_help_open;
                });

            let mut key_col = col()
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .gap(4.0)
                        .center_y()
                        .child(text(api_key_lbl).font(type_xxs12(500.0)).color(d.secondary))
                        .child(help_pop),
                );
            if s.settings_ui.api_key_clear_pending {
                key_col = key_col.child(
                    text(if en {
                        "Saved key will be cleared on Save."
                    } else {
                        "将在点击“保存”后清除已保存密钥。"
                    })
                    .font(type_t11(400.0))
                    .color(d.warn_label),
                );
            } else if configured {
                key_col = key_col.child(
                    text(if en {
                        "Using saved API key."
                    } else {
                        "使用已保存的 API key。"
                    })
                    .font(type_t11(400.0))
                    .color(d.success),
                );
            }
            let _ = cred_unset;
            key_col = key_col.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        row()
                            .grow(1.0)
                            .h(34.0)
                            .px(10.0)
                            .gap(6.0)
                            .radius(12.0)
                            .clip_rounded(12.0)
                            .center_y()
                            .fill(d.layer_1)
                            .border(0.5, d.border_l4)
                            .child(
                                text_input(&s.settings_ui.api_key_edit, type_xs13(400.0))
                                    .key("mdl-apikey-input")
                                    .label(api_key_lbl)
                                    .single_line()
                                    .color(if readonly_env { d.caption } else { d.text })
                                    .placeholder(key_placeholder, d.caption)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .secure()
                                    .revealed(s.settings_ui.api_key_revealed)
                                    .on_edit(|s: &mut State| {
                                        s.settings_ui.api_key_clear_pending = false;
                                        &mut s.settings_ui.api_key_edit
                                    }),
                            )
                            .child(
                                row()
                                    .key("mdl-apikey-eye")
                                    .role("button")
                                    .label(if en { "Toggle reveal key" } else { "显示或隐藏密钥" })
                                    .focusable(true)
                                    .w(22.0)
                                    .h(22.0)
                                    .radius(6.0)
                                    .center()
                                    .hover_fill(d.hover)
                                    .child(icon(&icons::EYE, 13.0).color(if s.settings_ui.api_key_revealed { d.blue } else { d.tertiary }))
                                    .on_press(|s: &mut State| {
                                        s.settings_ui.api_key_revealed = !s.settings_ui.api_key_revealed;
                                    }),
                            ),
                    )
                    .child(
                        chip_btn(
                            "mdl-apikey-clear".into(),
                            if en { "Clear" } else { "清除" }.into(),
                            false,
                            d,
                        )
                        .focusable(!readonly_env)
                        .on_press(move |s: &mut State| {
                            if !readonly_env {
                                s.settings_ui.api_key_edit = TextEdit::default();
                                s.settings_ui.api_key_clear_pending = true;
                            }
                        }),
                    ),
            );
            ed = ed
                .child(key_col)
                .child(
                    row()
                        .key("mdl-adv-toggle")
                        .role("button")
                        .label(adv_lbl)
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
                        .child(text(adv_lbl).font(type_xxs12(500.0)).color(d.secondary))
                        .on_press(|s: &mut State| {
                            s.settings_ui.edit_advanced_open = !s.settings_ui.edit_advanced_open;
                        }),
                );

            if s.settings_ui.edit_advanced_open {
                let api_url_lbl = crate::i18n::tr(&s.locale, "API 地址", "API base URL");
                if is_custom {
                    let edit_api_label = match s.settings_ui.edit_api.as_str() {
                        "anthropic-messages" => "Anthropic Messages",
                        "openai-responses" => "OpenAI Responses",
                        "google-generative-ai" => "Gemini API",
                        _ => "OpenAI Chat Completions",
                    };
                    let edit_api_menu = selector_pill_menu(
                        "mdl-edit-api-menu",
                        if en { "API protocol" } else { "API 协议" },
                        edit_api_label.to_string(),
                        vec![
                            ("openai-completions".into(), "OpenAI Chat Completions".into()),
                            ("openai-responses".into(), "OpenAI Responses".into()),
                            ("anthropic-messages".into(), "Anthropic Messages".into()),
                            ("google-generative-ai".into(), "Gemini API".into()),
                        ],
                        s.settings_ui.edit_api.clone(),
                        s.settings_ui.open_menu.as_deref() == Some("mdl-edit-api-menu"),
                        |s, val| s.settings_ui.edit_api = val,
                        d,
                        kit,
                        popups,
                    );
                    ed = ed.child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(
                                row()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .h(34.0)
                                    .px(10.0)
                                    .radius(12.0)
                                    .clip_rounded(12.0)
                                    .center_y()
                                    .fill(d.layer_1)
                                    .border(0.5, d.border_l4)
                                    .child(
                                        text_input(&s.settings_ui.edit_display_name, type_xs13(400.0))
                                            .key("mdl-edit-disp-name")
                                            .label(if en { "Display name" } else { "显示名称" })
                                            .single_line()
                                            .color(d.text)
                                            .placeholder(if en { "Display name" } else { "显示名称" }, d.caption)
                                            .grow(1.0)
                                            .min_w(0.0)
                                            .on_edit(|s: &mut State| &mut s.settings_ui.edit_display_name),
                                    ),
                            )
                            .child(edit_api_menu),
                    );
                }
                let url_ph = default_base_url
                    .as_deref()
                    .filter(|u| !u.is_empty())
                    .unwrap_or_else(|| if en { "Provider default" } else { "提供商默认" });
                ed = ed.child(
                    col()
                        .w_full()
                        .gap(6.0)
                        .child(text(api_url_lbl).font(type_xxs12(500.0)).color(d.secondary))
                        .child(
                            row()
                                .w_full()
                                .h(34.0)
                                .px(10.0)
                                .radius(12.0)
                                .clip_rounded(12.0)
                                .center_y()
                                .fill(d.layer_1)
                                .border(0.5, d.border_l4)
                                .child(
                                    text_input(&s.settings_ui.base_url_edit, type_xs13(400.0))
                                        .key("mdl-baseurl-input")
                                        .label(api_url_lbl)
                                        .single_line()
                                        .color(d.text)
                                        .placeholder(url_ph, d.caption)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .on_edit(|s: &mut State| &mut s.settings_ui.base_url_edit),
                                ),
                        ),
                );

                // 重试策略（retryPolicy：紧跟在 API 地址下方，含 8 个错误码复选框 + 可折叠退避 + 抖动比例）
                let retry_lbl = crate::i18n::tr(&s.locale, "重试策略", "Retry policy");
                let mut retry_sec = col()
                    .w_full()
                    .pt(6.0)
                    .gap(8.0)
                    .child(
                        row()
                            .key("mdl-retry-toggle")
                            .role("button")
                            .label(retry_lbl)
                            .focusable(true)
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .child(
                                icon(
                                    if s.settings_ui.retry_open {
                                        &icons::CHEVRON_DOWN
                                    } else {
                                        &icons::CHEVRON_RIGHT
                                    },
                                    11.0,
                                )
                                .color(d.secondary),
                            )
                            .child(text(retry_lbl).font(type_xxs12(500.0)).color(d.secondary))
                            .on_press(|s: &mut State| s.settings_ui.retry_open = !s.settings_ui.retry_open),
                    );
                if s.settings_ui.retry_open {
                    let r_mode_disp = match s.settings_ui.edit_retry_mode.as_str() {
                        "normal" => if en { "Transient errors" } else { "常规临时错误" },
                        "always" => if en { "All errors" } else { "所有错误" },
                        _ => if en { "Default" } else { "默认" },
                    };
                    let r_mode_ctrl = selector_pill_menu(
                        "mdl-retry-mode-menu",
                        if en { "Retry policy" } else { "重试策略" },
                        r_mode_disp.to_string(),
                        vec![
                            ("".into(), if en { "Default" } else { "默认" }.into()),
                            ("normal".into(), if en { "Transient errors" } else { "常规临时错误" }.into()),
                            ("always".into(), if en { "All errors" } else { "所有错误" }.into()),
                        ],
                        s.settings_ui.edit_retry_mode.clone(),
                        s.settings_ui.open_menu.as_deref() == Some("mdl-retry-mode-menu"),
                        |s, val| {
                            s.settings_ui.edit_retry_mode = val;
                            s.settings_ui.edit_retry_dirty = true;
                        },
                        d,
                        kit,
                        popups,
                    );
                    retry_sec = retry_sec.child(
                        row()
                            .w_full()
                            .center_y()
                            .child(text(if en { "Mode" } else { "重试模式" }).font(type_t11(400.0)).color(d.secondary))
                            .child(spacer())
                            .child(r_mode_ctrl),
                    );
                    if s.settings_ui.edit_retry_mode == "always" {
                        retry_sec = retry_sec.child(
                            text(if en {
                                "Failed requests retry until they succeed or the turn is stopped."
                            } else {
                                "失败的请求会持续重试，直到成功或当前轮次被停止。"
                            })
                            .font(type_t11(400.0))
                            .color(d.tertiary)
                            .wrap(),
                        );
                    }
                    retry_sec = retry_sec.child(
                        col()
                            .w_full()
                            .gap(4.0)
                            .child(text(if en { "Max retries" } else { "最大重试次数" }).font(type_t11(400.0)).color(d.tertiary))
                            .child(
                                row()
                                    .w_full()
                                    .h(32.0)
                                    .px(10.0)
                                    .radius(12.0)
                                    .clip_rounded(12.0)
                                    .center_y()
                                    .fill(d.layer_1)
                                    .border(0.5, d.border_l4)
                                    .child(
                                        text_input(&s.settings_ui.edit_retry_max_retries, type_xxs12(400.0))
                                            .key("mdl-retry-max")
                                            .label(if en { "Max retries" } else { "最大重试次数" })
                                            .single_line()
                                            .color(d.text)
                                            .placeholder("5", d.caption)
                                            .grow(1.0)
                                            .min_w(0.0)
                                            .on_edit(|s: &mut State| {
                                                s.settings_ui.edit_retry_dirty = true;
                                                &mut s.settings_ui.edit_retry_max_retries
                                            }),
                                    ),
                            ),
                    );

                    // 错误码 (8-checkbox grid + custom codes)
                    let active_codes = s.settings_ui.edit_retry_codes.as_ref();
                    let mut codes_grid = col().w_full().gap(6.0).child(
                        text(if en { "Error codes" } else { "错误码" })
                            .font(type_t11(400.0))
                            .color(d.tertiary),
                    );
                    for pair in RETRYABLE_CODE_OPTIONS.chunks(2) {
                        let mut grid_row = row().w_full().gap(10.0).center_y();
                        for &(code_id, zh_lbl, en_lbl) in pair {
                            let is_checked = active_codes
                                .map(|list| list.iter().any(|c| c == code_id))
                                .unwrap_or(false);
                            let code_owned = code_id.to_string();
                            let cb = Checkbox::new(is_checked)
                                .label(if en { en_lbl } else { zh_lbl })
                                .on_toggle(move |s: &mut State| {
                                    s.settings_ui.edit_retry_dirty = true;
                                    let list = s.settings_ui.edit_retry_codes.get_or_insert_with(Vec::new);
                                    if let Some(pos) = list.iter().position(|c| c == &code_owned) {
                                        list.remove(pos);
                                    } else {
                                        list.push(code_owned.clone());
                                    }
                                })
                                .build(kit)
                                .key(format!("mdl-retry-code-{code_id}"));
                            grid_row = grid_row.child(row().grow(1.0).min_w(0.0).child(cb));
                        }
                        if pair.len() == 1 {
                            grid_row = grid_row.child(row().grow(1.0));
                        }
                        codes_grid = codes_grid.child(grid_row);
                    }
                    // Extra / custom codes beyond the 8 standard options
                    let custom_codes: Vec<String> = active_codes
                        .map(|list| {
                            list.iter()
                                .filter(|c| !RETRYABLE_CODE_OPTIONS.iter().any(|(k, _, _)| k == &c.as_str()))
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    if !custom_codes.is_empty() {
                        let mut chips_row = row().w_full().gap(6.0).wrap();
                        for cc in custom_codes {
                            let cc_rm = cc.clone();
                            chips_row = chips_row.child(
                                row()
                                    .key(format!("mdl-retry-cc-{cc}"))
                                    .role("button")
                                    .label(cc.clone())
                                    .focusable(true)
                                    .h(24.0)
                                    .px(8.0)
                                    .gap(4.0)
                                    .radius(8.0)
                                    .center_y()
                                    .fill(d.layer_1)
                                    .border(0.5, d.border_l3)
                                    .hover_fill(d.hover)
                                    .child(text(cc).font(type_t11(400.0)).color(d.text))
                                    .child(icon(&icons::CLOSE, 9.0).color(d.tertiary))
                                    .on_press(move |s: &mut State| {
                                        s.settings_ui.edit_retry_dirty = true;
                                        if let Some(list) = s.settings_ui.edit_retry_codes.as_mut() {
                                            list.retain(|x| x != &cc_rm);
                                        }
                                    }),
                            );
                        }
                        codes_grid = codes_grid.child(chips_row);
                    }
                    codes_grid = codes_grid.child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .child(
                                row()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .h(30.0)
                                    .px(10.0)
                                    .radius(10.0)
                                    .clip_rounded(10.0)
                                    .center_y()
                                    .fill(d.layer_1)
                                    .border(0.5, d.border_l4)
                                    .child(
                                        text_input(&s.settings_ui.edit_retry_code_input, type_xxs12(400.0))
                                            .key("mdl-retry-code-custom-in")
                                            .label(if en { "Custom error code" } else { "自定义错误码" })
                                            .single_line()
                                            .color(d.text)
                                            .placeholder(if en { "Custom error code" } else { "自定义错误码" }, d.caption)
                                            .grow(1.0)
                                            .min_w(0.0)
                                            .on_edit(|s: &mut State| &mut s.settings_ui.edit_retry_code_input),
                                    ),
                            )
                            .child(
                                chip_btn(
                                    "mdl-retry-code-add".into(),
                                    if en { "Add" } else { "添加" }.into(),
                                    false,
                                    d,
                                )
                                .on_press(|s: &mut State| {
                                    let code = s.settings_ui.edit_retry_code_input.text.trim().to_string();
                                    if code.is_empty() {
                                        return;
                                    }
                                    s.settings_ui.edit_retry_dirty = true;
                                    let list = s.settings_ui.edit_retry_codes.get_or_insert_with(Vec::new);
                                    if !list.iter().any(|c| c == &code) {
                                        list.push(code);
                                    }
                                    s.settings_ui.edit_retry_code_input = TextEdit::default();
                                }),
                            ),
                    );
                    retry_sec = retry_sec.child(codes_grid);

                    // 可折叠退避设置 (initialDelayMs, maxDelayMs, jitterRatio)
                    let backoff_lbl = if en { "Backoff" } else { "退避" };
                    let mut backoff_col = col().w_full().gap(6.0).child(
                        row()
                            .key("mdl-retry-backoff-toggle")
                            .role("button")
                            .label(backoff_lbl)
                            .focusable(true)
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .child(
                                icon(
                                    if s.settings_ui.retry_backoff_open {
                                        &icons::CHEVRON_DOWN
                                    } else {
                                        &icons::CHEVRON_RIGHT
                                    },
                                    10.0,
                                )
                                .color(d.tertiary),
                            )
                            .child(text(backoff_lbl).font(type_t11(500.0)).color(d.secondary))
                            .on_press(|s: &mut State| {
                                s.settings_ui.retry_backoff_open = !s.settings_ui.retry_backoff_open;
                            }),
                    );
                    if s.settings_ui.retry_backoff_open {
                        backoff_col = backoff_col.child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    col()
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .gap(3.0)
                                        .child(text(if en { "Initial delay (ms)" } else { "初始延迟 (ms)" }).font(type_t11(400.0)).color(d.tertiary))
                                        .child(
                                            row()
                                                .w_full()
                                                .h(30.0)
                                                .px(8.0)
                                                .radius(10.0)
                                                .clip_rounded(10.0)
                                                .center_y()
                                                .fill(d.layer_1)
                                                .border(0.5, d.border_l4)
                                                .child(
                                                    text_input(&s.settings_ui.edit_retry_initial_ms, type_xxs12(400.0))
                                                        .key("mdl-retry-init")
                                                        .label(if en { "Initial delay (ms)" } else { "初始延迟 (ms)" })
                                                        .single_line()
                                                        .color(d.text)
                                                        .placeholder("1000", d.caption)
                                                        .grow(1.0)
                                                        .min_w(0.0)
                                                        .on_edit(|s: &mut State| {
                                                            s.settings_ui.edit_retry_dirty = true;
                                                            &mut s.settings_ui.edit_retry_initial_ms
                                                        }),
                                                ),
                                        ),
                                )
                                .child(
                                    col()
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .gap(3.0)
                                        .child(text(if en { "Max delay (ms)" } else { "最大延迟 (ms)" }).font(type_t11(400.0)).color(d.tertiary))
                                        .child(
                                            row()
                                                .w_full()
                                                .h(30.0)
                                                .px(8.0)
                                                .radius(10.0)
                                                .clip_rounded(10.0)
                                                .center_y()
                                                .fill(d.layer_1)
                                                .border(0.5, d.border_l4)
                                                .child(
                                                    text_input(&s.settings_ui.edit_retry_max_ms, type_xxs12(400.0))
                                                        .key("mdl-retry-cap")
                                                        .label(if en { "Max delay (ms)" } else { "最大延迟 (ms)" })
                                                        .single_line()
                                                        .color(d.text)
                                                        .placeholder("30000", d.caption)
                                                        .grow(1.0)
                                                        .min_w(0.0)
                                                        .on_edit(|s: &mut State| {
                                                            s.settings_ui.edit_retry_dirty = true;
                                                            &mut s.settings_ui.edit_retry_max_ms
                                                        }),
                                                ),
                                        ),
                                )
                                .child(
                                    col()
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .gap(3.0)
                                        .child(text(if en { "Jitter ratio" } else { "抖动比例" }).font(type_t11(400.0)).color(d.tertiary))
                                        .child(
                                            row()
                                                .w_full()
                                                .h(30.0)
                                                .px(8.0)
                                                .radius(10.0)
                                                .clip_rounded(10.0)
                                                .center_y()
                                                .fill(d.layer_1)
                                                .border(0.5, d.border_l4)
                                                .child(
                                                    text_input(&s.settings_ui.edit_retry_jitter, type_xxs12(400.0))
                                                        .key("mdl-retry-jitter")
                                                        .label(if en { "Jitter ratio" } else { "抖动比例" })
                                                        .single_line()
                                                        .color(d.text)
                                                        .placeholder("0.2", d.caption)
                                                        .grow(1.0)
                                                        .min_w(0.0)
                                                        .on_edit(|s: &mut State| {
                                                            s.settings_ui.edit_retry_dirty = true;
                                                            &mut s.settings_ui.edit_retry_jitter
                                                        }),
                                                ),
                                        ),
                                ),
                        );
                    }
                    retry_sec = retry_sec.child(backoff_col);
                    if let Some(r_err) = validate_retry_policy(&s.settings_ui, &s.locale) {
                        retry_sec = retry_sec.child(
                            text(r_err).font(type_t11(400.0)).color(d.error).wrap(),
                        );
                    }
                }
                ed = ed.child(retry_sec);

                // 0.5px divider above 模型目录
                let is_gemini = (is_custom && s.settings_ui.edit_api == "google-generative-ai")
                    || pid == "google"
                    || pid.starts_with("google-")
                    || pid == "gemini";
                let has_default_url = default_base_url.as_deref().is_some_and(|u| !u.is_empty());
                let models_val_err = validate_model_rows(&s.settings_ui.edit_models, is_gemini, &s.locale);
                ed = ed.child(
                    col()
                        .w_full()
                        .pt(8.0)
                        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
                        .child(models_editor_block(
                            ModelsEditorCtx {
                                prefix: "mdl-edit-m",
                                models: &s.settings_ui.edit_models,
                                locale: &s.locale,
                                is_edit: true,
                                is_custom,
                                is_gemini,
                                overridden: s.settings_ui.edit_models_overridden,
                                has_default_url,
                                discovering: s.settings_ui.discovering,
                                discover_err: s.settings_ui.discover_err.as_deref(),
                                provider_ns: &pns_disc,
                                provider_id: &pid_disc,
                                api_protocol: &s.settings_ui.edit_api,
                                drag_from: s.settings_ui.model_drag_from,
                                drag_hover: s.settings_ui.model_drag_hover,
                                open_menu: s.settings_ui.open_menu.as_deref(),
                                validation_err: models_val_err.as_deref(),
                            },
                            d,
                            kit,
                            popups,
                        )),
                );
            }

            let pid_save = pid.clone();
            let cred_unset_save = cred_key.clone();
            let is_gemini_save = (is_custom && s.settings_ui.edit_api == "google-generative-ai")
                || pid == "google"
                || pid.starts_with("google-")
                || pid == "gemini";
            ed = ed.child(
                row()
                    .w_full()
                    .pt(4.0)
                    .gap(8.0)
                    .child(spacer())
                    .child(
                        btn_md("mdl-edit-cancel".into(), if en { "Cancel" } else { "取消" }, false, d)
                            .on_press(|s: &mut State| {
                                s.settings_ui.api_key_clear_pending = false;
                                s.settings_ui.editing_provider = None;
                            }),
                    )
                    .child(
                        btn_md("mdl-edit-save".into(), if en { "Save" } else { "保存" }, true, d).on_press(
                            move |s: &mut State| {
                                if let Some(err) = validate_retry_policy(&s.settings_ui, &s.locale) {
                                    s.settings_ui.status_notice = Some(err);
                                    return;
                                }
                                if let Some(err) = validate_model_rows(&s.settings_ui.edit_models, is_gemini_save, &s.locale) {
                                    s.settings_ui.status_notice = Some(err);
                                    return;
                                }
                                let k = s.settings_ui.api_key_edit.text.trim().to_string();
                                let wrote_key = !k.is_empty();
                                if wrote_key {
                                    s.send(Cmd::SetCredential { cred_ref: cred_save.clone(), value: k });
                                    s.settings_ui.api_key_edit = TextEdit::default();
                                    s.settings_ui.api_key_clear_pending = false;
                                } else if s.settings_ui.api_key_clear_pending {
                                    s.settings_ui.api_key_clear_pending = false;
                                    s.send(Cmd::UnsetCredential { cred_ref: cred_unset_save.clone() });
                                }
                                if !ppath_save.is_empty() || !pns_save.is_empty() {
                                    let mut ops = Vec::new();
                                    let url = s.settings_ui.base_url_edit.text.trim().to_string();
                                    if url != s.settings_ui.edit_base_url_orig {
                                        let mut full_path = ppath_save.clone();
                                        full_path.push("baseURL".to_string());
                                        if url.is_empty() {
                                            ops.push(json!({"op": "unset", "path": full_path}));
                                        } else {
                                            ops.push(json!({"op": "set", "path": full_path, "value": url}));
                                        }
                                        s.settings_ui.edit_base_url_orig = url;
                                    }
                                    if is_custom {
                                        let disp = s.settings_ui.edit_display_name.text.trim().to_string();
                                        if disp != s.settings_ui.edit_display_name_orig {
                                            let mut dn_path = ppath_save.clone();
                                            dn_path.push("displayName".to_string());
                                            if disp.is_empty() {
                                                ops.push(json!({"op": "unset", "path": dn_path}));
                                            } else {
                                                ops.push(json!({"op": "set", "path": dn_path, "value": disp}));
                                            }
                                            s.settings_ui.edit_display_name_orig = disp;
                                        }
                                        if s.settings_ui.edit_api != s.settings_ui.edit_api_orig {
                                            let mut api_path = ppath_save.clone();
                                            api_path.push("api".to_string());
                                            ops.push(json!({"op": "set", "path": api_path, "value": s.settings_ui.edit_api.clone()}));
                                            s.settings_ui.edit_api_orig = s.settings_ui.edit_api.clone();
                                        }
                                    }
                                    if wrote_key
                                        && s.settings_ui.edit_cred_env_orig.is_none()
                                        && pid_save != "deepseek-account"
                                        && !ppath_save.is_empty()
                                    {
                                        let mut env_path = ppath_save.clone();
                                        env_path.push("apiKeyEnv".to_string());
                                        ops.push(json!({"op": "set", "path": env_path, "value": cred_save}));
                                        s.settings_ui.edit_cred_env_orig = Some(cred_save.clone());
                                    }
                                    if s.settings_ui.edit_models_dirty {
                                        let mut m_path = ppath_save.clone();
                                        m_path.push("models".to_string());
                                        if !s.settings_ui.edit_models_overridden && s.settings_ui.edit_models.is_empty() {
                                            ops.push(json!({"op": "unset", "path": m_path}));
                                        } else {
                                            ops.push(json!({
                                                "op": "set",
                                                "path": m_path,
                                                "value": serialize_custom_models(&s.settings_ui.edit_models)
                                            }));
                                        }
                                        s.settings_ui.edit_models_dirty = false;
                                    }
                                    if s.settings_ui.edit_retry_dirty {
                                        let mut rp_path = ppath_save.clone();
                                        rp_path.push("retryPolicy".to_string());
                                        let mode = s.settings_ui.edit_retry_mode.trim();
                                        if mode.is_empty() {
                                            ops.push(json!({"op": "unset", "path": rp_path}));
                                        } else {
                                            let mut rp_obj = serde_json::Map::new();
                                            rp_obj.insert("mode".into(), Value::String(mode.to_string()));
                                            if let Ok(mr) = s.settings_ui.edit_retry_max_retries.text.trim().parse::<u64>() {
                                                rp_obj.insert("maxRetries".into(), json!(mr));
                                            }
                                            if let Some(codes) = &s.settings_ui.edit_retry_codes {
                                                let arr: Vec<Value> = codes
                                                    .iter()
                                                    .map(|c| c.trim())
                                                    .filter(|c| !c.is_empty())
                                                    .map(|c| Value::String(c.to_string()))
                                                    .collect();
                                                rp_obj.insert("retryableCodes".into(), Value::Array(arr));
                                            }
                                            let mut bo = serde_json::Map::new();
                                            if let Ok(iv) = s.settings_ui.edit_retry_initial_ms.text.trim().parse::<u64>() {
                                                bo.insert("initialDelayMs".into(), json!(iv));
                                            }
                                            if let Ok(mv) = s.settings_ui.edit_retry_max_ms.text.trim().parse::<u64>() {
                                                bo.insert("maxDelayMs".into(), json!(mv));
                                            }
                                            if let Ok(jv) = s.settings_ui.edit_retry_jitter.text.trim().parse::<f64>()
                                                && jv.is_finite()
                                            {
                                                bo.insert("jitterRatio".into(), json!(jv));
                                            }
                                            if !bo.is_empty() {
                                                rp_obj.insert("backoff".into(), Value::Object(bo));
                                            }
                                            ops.push(json!({"op": "set", "path": rp_path, "value": Value::Object(rp_obj)}));
                                        }
                                        s.settings_ui.edit_retry_dirty = false;
                                    }
                                    if !ops.is_empty() {
                                        s.settings_ui.synced_provider_id.clear();
                                        s.mutate_host_setting(&pns_save, Value::Array(ops));
                                    }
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
                .label(if en { "Add model provider" } else { "添加模型提供商" })
                .focusable(true)
                .w_full()
                .h(44.0)
                .radius(16.0)
                .center()
                .border(1.0, d.border_l3)
                .hover_fill(d.hover)
                .child(
                    text(if en { "+ Add model provider" } else { "+ 添加模型提供商" })
                        .font(type_s14(400.0))
                        .color(d.secondary),
                )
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
        let tp_tab_lbl = crate::i18n::tr(&s.locale, "第三方模型提供商", "Third-party provider");
        let cust_tab_lbl = crate::i18n::tr(&s.locale, "自定义模型 API", "Custom model API");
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
                    .label(tp_tab_lbl)
                    .focusable(true)
                    .grow(1.0)
                    .h(28.0)
                    .radius(8.0)
                    .center()
                    .fill(if is_third { d.layer_1 } else { Color::TRANSPARENT })
                    .child(text(tp_tab_lbl).font(type_xs13(500.0)).color(d.text))
                    .on_press(|s: &mut State| s.settings_ui.custom_add_tab = "third-party".to_string()),
            )
            .child(
                row()
                    .key("mdl-add-tab-custom")
                    .role("button")
                    .label(cust_tab_lbl)
                    .focusable(true)
                    .grow(1.0)
                    .h(28.0)
                    .radius(8.0)
                    .center()
                    .fill(if !is_third { d.layer_1 } else { Color::TRANSPARENT })
                    .child(text(cust_tab_lbl).font(type_xs13(500.0)).color(d.text))
                    .on_press(|s: &mut State| s.settings_ui.custom_add_tab = "custom".to_string()),
            );
        add_card = add_card.child(seg);

        if is_third {
            let mut third_parties: Vec<(String, String)> = s
                .settings_ui
                .configurable_providers
                .iter()
                .filter(|p| {
                    !p.declared
                        && p.settings_ns == "llm-pi-ai"
                        && !is_provider_configured(&p.provider, &p.settings_ns, &p.settings_path, false)
                })
                .map(|p| (p.provider.clone(), p.display_name.clone()))
                .collect();
            if third_parties.is_empty() && s.settings_ui.configurable_providers.is_empty() {
                third_parties = vec![
                    ("openai".to_string(), "OpenAI".to_string()),
                    ("anthropic".to_string(), "Anthropic".to_string()),
                    ("google".to_string(), "Google Gemini".to_string()),
                    ("stepfun".to_string(), "StepFun".to_string()),
                    ("minimax-cn".to_string(), "MiniMax CN".to_string()),
                    ("kimi-coding".to_string(), "Kimi Coding".to_string()),
                ];
            }
            let selected_tp = if third_parties
                .iter()
                .any(|(id, _)| id == &s.settings_ui.custom_third_party_provider)
            {
                s.settings_ui.custom_third_party_provider.clone()
            } else {
                third_parties
                    .first()
                    .map(|(id, _)| id.clone())
                    .unwrap_or_else(|| s.settings_ui.custom_third_party_provider.clone())
            };
            let cur_tp_lbl = third_parties
                .iter()
                .find(|(id, _)| id == &selected_tp)
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| {
                    if third_parties.is_empty() {
                        if en { "All providers configured" } else { "所有提供商已配置" }.to_string()
                    } else {
                        selected_tp.clone()
                    }
                });
            let tp_sel = selector_pill_menu(
                "mdl-add-tp-menu",
                if en { "Select 3rd-party provider" } else { "选择第三方提供商" },
                cur_tp_lbl,
                third_parties,
                selected_tp.clone(),
                s.settings_ui.open_menu.as_deref() == Some("mdl-add-tp-menu"),
                |s, val| s.settings_ui.custom_third_party_provider = val,
                d,
                kit,
                popups,
            );
            let tp_key_lbl = crate::i18n::tr(&s.locale, "API 密钥", "API key");
            let selected_tp_save = selected_tp.clone();
            add_card = add_card
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(text(if en { "Provider" } else { "提供商" }).font(type_xs13(500.0)).color(d.secondary))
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
                                .label(tp_key_lbl)
                                .single_line()
                                .color(d.text)
                                .placeholder(
                                    if en { "Enter API key" } else { "输入 API 密钥" },
                                    d.caption,
                                )
                                .grow(1.0)
                                .min_w(0.0)
                                .secure()
                                .on_edit(|s: &mut State| &mut s.settings_ui.custom_key_edit),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(spacer())
                        .child(
                            btn_md("mdl-add-cancel".into(), if en { "Cancel" } else { "取消" }, false, d)
                                .on_press(|s: &mut State| s.settings_ui.custom_provider_open = false),
                        )
                        .child(
                            btn_md("mdl-3p-save".into(), if en { "Save key" } else { "保存密钥" }, true, d).on_press(
                                move |s: &mut State| {
                                    let pid = selected_tp_save.clone();
                                    let key = s.settings_ui.custom_key_edit.text.trim().to_string();
                                    if pid.is_empty() || key.is_empty() {
                                        s.settings_ui.status_notice = Some(
                                            crate::i18n::tr(&s.locale, "请输入 API 密钥", "Enter an API key")
                                                .to_string(),
                                        );
                                        return;
                                    }
                                    let (pns, ppath) = s
                                        .settings_ui
                                        .configurable_providers
                                        .iter()
                                        .find(|p| p.provider == pid)
                                        .map(|p| (p.settings_ns.clone(), p.settings_path.clone()))
                                        .unwrap_or_else(|| ("llm-pi-ai".to_string(), vec!["providers".into(), pid.clone()]));
                                    let cred_ref = resolve_provider_cred_ref(
                                        &pid,
                                        &pns,
                                        &ppath,
                                        s.settings_ui.snapshot.as_ref(),
                                    );
                                    s.send(Cmd::SetCredential {
                                        cred_ref: cred_ref.clone(),
                                        value: key,
                                    });
                                    if pns == "llm-pi-ai" {
                                        s.mutate_host_setting(
                                            "llm-pi-ai",
                                            json!([{
                                                "op": "set",
                                                "path": ["providers", pid.clone()],
                                                "value": {"apiKeyEnv": cred_ref}
                                            }]),
                                        );
                                        s.send(Cmd::ListConfigurableProviders);
                                    }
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
                "google-generative-ai" => "Gemini API",
                _ => "OpenAI Chat Completions",
            };
            let api_menu = selector_pill_menu(
                "mdl-custom-api-menu",
                if en { "API protocol" } else { "API 协议" },
                api_label.to_string(),
                vec![
                    ("openai-completions".into(), "OpenAI Chat Completions".into()),
                    ("openai-responses".into(), "OpenAI Responses".into()),
                    ("anthropic-messages".into(), "Anthropic Messages".into()),
                    ("google-generative-ai".into(), "Gemini API".into()),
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
                                        .single_line()
                                        .color(d.text)
                                        .placeholder(
                                            crate::i18n::tr(&s.locale, "Provider ID（如 my-proxy）", "Provider ID (e.g. my-proxy)"),
                                            d.caption,
                                        )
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
                                        .label(crate::i18n::tr(&s.locale, "显示名称", "Display name"))
                                        .single_line()
                                        .color(d.text)
                                        .placeholder(crate::i18n::tr(&s.locale, "显示名称", "Display name"), d.caption)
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
                                .label(crate::i18n::tr(&s.locale, "API 地址", "API base URL"))
                                .single_line()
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
                                        .label(crate::i18n::tr(&s.locale, "API Key（可选）", "API Key (optional)"))
                                        .single_line()
                                        .color(d.text)
                                        .placeholder(crate::i18n::tr(&s.locale, "API Key（可选）", "API Key (optional)"), d.caption)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .secure()
                                        .on_edit(|s: &mut State| &mut s.settings_ui.custom_key_edit),
                                ),
                        ),
                )
                .child({
                    let custom_is_gemini = s.settings_ui.custom_api == "google-generative-ai";
                    let custom_val_err = validate_model_rows(
                        &s.settings_ui.custom_models,
                        custom_is_gemini,
                        &s.locale,
                    );
                    models_editor_block(
                        ModelsEditorCtx {
                            prefix: "mdl-custom-m",
                            models: &s.settings_ui.custom_models,
                            locale: &s.locale,
                            is_edit: false,
                            is_custom: true,
                            is_gemini: custom_is_gemini,
                            overridden: true,
                            has_default_url: false,
                            discovering: s.settings_ui.discovering,
                            discover_err: if s.settings_ui.discover_is_custom_new {
                                s.settings_ui.discover_err.as_deref()
                            } else {
                                None
                            },
                            provider_ns: "llm-pi-ai",
                            provider_id: "",
                            api_protocol: &s.settings_ui.custom_api,
                            drag_from: s.settings_ui.model_drag_from,
                            drag_hover: s.settings_ui.model_drag_hover,
                            open_menu: s.settings_ui.open_menu.as_deref(),
                            validation_err: custom_val_err.as_deref(),
                        },
                        d,
                        kit,
                        popups,
                    )
                })
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(spacer())
                        .child(
                            btn_md(
                                "mdl-custom-cancel".into(),
                                crate::i18n::tr(&s.locale, "取消", "Cancel"),
                                false,
                                d,
                            )
                            .on_press(|s: &mut State| s.settings_ui.custom_provider_open = false),
                        )
                        .child(
                            btn_md(
                                "mdl-custom-save".into(),
                                crate::i18n::tr(&s.locale, "创建提供商", "Create provider"),
                                true,
                                d,
                            )
                            .on_press(|s: &mut State| {
                                let pid = s.settings_ui.custom_id_edit.text.trim().to_string();
                                let url = s.settings_ui.custom_url_edit.text.trim().to_string();
                                let mut prev_hyphen = false;
                                let id_ok = pid
                                    .as_bytes()
                                    .first()
                                    .is_some_and(|b| b.is_ascii_lowercase())
                                    && !pid.ends_with('-')
                                    && pid.bytes().all(|b| {
                                        if b == b'-' {
                                            if prev_hyphen {
                                                return false;
                                            }
                                            prev_hyphen = true;
                                            true
                                        } else {
                                            prev_hyphen = false;
                                            b.is_ascii_lowercase() || b.is_ascii_digit()
                                        }
                                    });
                                if !id_ok {
                                    s.settings_ui.status_notice = Some(
                                        crate::i18n::tr(
                                            &s.locale,
                                            "Provider ID 须以小写字母开头，仅含小写字母、数字和单个连字符（-）",
                                            "Provider ID must start with a lowercase letter and contain only [a-z0-9] separated by single hyphens",
                                        )
                                        .to_string(),
                                    );
                                    return;
                                }
                                if s.settings_ui
                                    .configurable_providers
                                    .iter()
                                    .any(|p| p.provider == pid)
                                {
                                    s.settings_ui.status_notice = Some(
                                        crate::i18n::tr(
                                            &s.locale,
                                            "Provider ID 已存在，请更换名称或直接编辑现有提供商",
                                            "Provider ID already exists; choose a different ID or edit the existing entry",
                                        )
                                        .to_string(),
                                    );
                                    return;
                                }
                                if !url.starts_with("http://") && !url.starts_with("https://") {
                                    s.settings_ui.status_notice = Some(
                                        crate::i18n::tr(
                                            &s.locale,
                                            "请填写以 http:// 或 https:// 开头的完整 API 地址",
                                            "API base URL must start with http:// or https://",
                                        )
                                        .to_string(),
                                    );
                                    return;
                                }
                                if let Some(err) = validate_model_rows(
                                    &s.settings_ui.custom_models,
                                    s.settings_ui.custom_api == "google-generative-ai",
                                    &s.locale,
                                ) {
                                    s.settings_ui.status_notice = Some(err);
                                    return;
                                }
                                let models = serialize_custom_models(&s.settings_ui.custom_models);
                                if models.is_empty() {
                                    s.settings_ui.status_notice = Some(
                                        crate::i18n::tr(
                                            &s.locale,
                                            "请至少添加一个模型 ID",
                                            "Add at least one model ID before creating the provider",
                                        )
                                        .to_string(),
                                    );
                                    return;
                                }
                                let disp = if s.settings_ui.custom_name_edit.text.trim().is_empty() {
                                    pid.clone()
                                } else {
                                    s.settings_ui.custom_name_edit.text.trim().to_string()
                                };
                                let api = s.settings_ui.custom_api.clone();
                                let key = s.settings_ui.custom_key_edit.text.trim().to_string();
                                let mut prov_obj = serde_json::Map::new();
                                prov_obj.insert("displayName".into(), Value::String(disp));
                                prov_obj.insert("baseURL".into(), Value::String(url));
                                prov_obj.insert("api".into(), Value::String(api));
                                prov_obj.insert("models".into(), Value::Array(models));
                                if !key.is_empty() {
                                    let env_ref = derive_key_ref(&pid);
                                    prov_obj.insert("apiKeyEnv".into(), Value::String(env_ref.clone()));
                                    s.send(Cmd::SetCredential {
                                        cred_ref: env_ref,
                                        value: key,
                                    });
                                }
                                s.mutate_host_setting(
                                    "llm-pi-ai",
                                    json!([{
                                        "op": "set",
                                        "path": ["providers", pid.clone()],
                                        "value": Value::Object(prov_obj)
                                    }]),
                                );
                                s.settings_ui.custom_models.clear();
                                s.settings_ui.custom_provider_open = false;
                                s.settings_ui.editing_provider = Some(pid.clone());
                                s.settings_ui.selected_provider = pid;
                                s.send(Cmd::ListConfigurableProviders);
                            }),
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
    jump_presets: bool,
}

fn render_inventory_grid(
    cards: &[InventoryCardModel],
    expanded_set: &HashSet<String>,
    locale: &str,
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
                    (crate::i18n::tr(locale, "完整名称", "Module name"), item.module_name.as_str()),
                    (crate::i18n::tr(locale, "来自", "Source"), item.source_desc.as_str()),
                    (crate::i18n::tr(locale, "配置状态", "Config"), item.config_state.as_str()),
                    (crate::i18n::tr(locale, "运行状态", "Runtime"), item.run_state.as_str()),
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
                if item.jump_presets {
                    let jump_lbl = crate::i18n::tr(locale, "前往 Agent 预设查看", "View in Agent presets");
                    details = details.child(
                        row().w_full().pt(2.0).child(
                            chip_btn(
                                format!("inv-jump-preset-{}", item.key_id),
                                jump_lbl.into(),
                                false,
                                d,
                            )
                            .on_press(|s: &mut State| {
                                s.settings_nav = "Agent 预设".to_string();
                            }),
                        ),
                    );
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
    let en = crate::i18n::is_en(&s.locale);
    let mut c = col().w_full().max_w(760.0).gap(12.0);
    c = c.child(
        text(if en { "Built-in plugins" } else { "内置插件" })
            .font(type_s16(600.0))
            .color(d.text),
    );
    c = c.child(
        text(if en {
            "View the list of built-in deployed plugins"
        } else {
            "查看内置部署的插件列表"
        })
        .font(type_xs13(400.0))
        .color(d.tertiary),
    );

    let has_meter = s.settings_ui.meter_providers.is_some()
        || !s.settings_ui.meter_balances.is_empty()
        || s.plugins_ui
            .bundles
            .as_ref()
            .is_some_and(|bs| bs.iter().any(|b| b.installed && b.name == "dsh-meter"));
    let has_remote = s.settings_ui.remote_config.is_some()
        || s.settings_ui.remote_status.is_some()
        || s.plugins_ui
            .bundles
            .as_ref()
            .is_some_and(|bs| bs.iter().any(|b| b.installed && b.name.contains("dsh-remote")));

    let mut sub_tab = s.settings_ui.plugin_sub_tab.as_str();
    if (sub_tab == "meter" && !has_meter) || (sub_tab == "remote" && !has_remote) {
        sub_tab = "inventory";
    }

    if has_meter || has_remote {
        let mut tabs: Vec<(&str, String)> = vec![(
            "inventory",
            if en { "Plugin list" } else { "插件列表" }.to_string(),
        )];
        if has_meter {
            tabs.push((
                "meter",
                if en { "Quota badge" } else { "额度徽章" }.to_string(),
            ));
        }
        if has_remote {
            tabs.push(("remote", "DSH Remote".to_string()));
        }
        let mut bar = row()
            .w_full()
            .role("tablist")
            .gap(20.0)
            .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l2);
        for (id, lbl) in tabs {
            let active = sub_tab == id;
            let id_owned = id.to_string();
            bar = bar.child(
                row()
                    .key(format!("plug-tab-{id}"))
                    .role("tab")
                    .label(lbl.clone())
                    .focusable(true)
                    .pb(8.0)
                    .center_y()
                    .border_sides(
                        [0.0, 0.0, if active { 2.0 } else { 0.0 }, 0.0],
                        if active { d.text } else { Color::TRANSPARENT },
                    )
                    .child(
                        text(lbl)
                            .font(type_s14(if active { 500.0 } else { 400.0 }))
                            .color(if active { d.text } else { d.tertiary }),
                    )
                    .on_press(move |s: &mut State| {
                        s.settings_ui.plugin_sub_tab = id_owned.clone();
                        s.settings_ui.open_menu = None;
                        if id_owned == "remote" {
                            s.settings_ui.remote_form_loaded = false;
                        }
                        if id_owned == "meter" || id_owned == "remote" {
                            s.send(Cmd::FetchPluginTabsData);
                        }
                    }),
            );
        }
        c = c.child(bar);
    }

    if sub_tab == "meter" {
        return c.child(render_meter_settings_tab(s, d, kit, popups, en)).into();
    }
    if sub_tab == "remote" {
        return c.child(render_remote_settings_tab(s, d, kit, popups, en)).into();
    }

    // Search input
    let q_raw = s.settings_ui.inventory_search_edit.text.trim().to_string();
    let q = q_raw.to_lowercase();
    let search_ph = crate::i18n::tr(&s.locale, "搜索插件", "Search plugins");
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
                    .label(search_ph)
                    .single_line()
                    .color(d.text)
                    .placeholder(search_ph, d.caption)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut State| &mut s.settings_ui.inventory_search_edit),
            )
            .child(if !q_raw.is_empty() {
                row()
                    .key("inv-search-clear")
                    .role("button")
                    .label(if en { "Clear plugin search" } else { "清除插件搜索" })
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
        c = c.child(
            text(if en {
                "Loading built-in plugins…"
            } else {
                "正在加载内置插件清单…"
            })
            .font(type_xs13(400.0))
            .color(d.tertiary)
            .py(12.0),
        );
        return c.into();
    };

    let plugin_phase_lbl = |ph: Option<&str>| -> Option<&'static str> {
        match ph {
            Some("active") => Some(if en { "Running" } else { "运行中" }),
            Some("loading") => Some(if en { "Loading" } else { "加载中" }),
            Some("pending") => Some(if en { "Pending" } else { "等待依赖" }),
            Some("failed") => Some(if en { "Failed" } else { "启动失败" }),
            Some("unloading") => Some(if en { "Unloading" } else { "卸载中" }),
            _ => None,
        }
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
                let (p_title, _) = preset_display_in(&p.id, &p.name, &s.locale);
                let lbl = if p.is_default {
                    if en {
                        format!("{p_title} (default)")
                    } else {
                        format!("{p_title}（默认）")
                    }
                } else {
                    p_title
                };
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
            if en { "Select session preset" } else { "选择会话预设" },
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
            let (p_title, _) = preset_display_in(&active_p.id, &active_p.name, &s.locale);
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
                let is_failed = r.error.is_some() || r.fiber_phase.as_deref() == Some("failed");
                let status_pill = if is_failed {
                    Some((if en { "Failed" } else { "启动失败" }.into(), d.error_bg, d.error))
                } else if r.enabled == "false" {
                    Some((if en { "Disabled" } else { "已停用" }.into(), d.module_platform, d.secondary))
                } else if r.condition.is_some() {
                    Some((if en { "Conditional" } else { "条件启用" }.into(), d.warn_bg, d.warn_label))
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
                    source_desc: p_title.clone(),
                    config_state: if r.enabled == "false" {
                        if en { "Disabled" } else { "已停用" }.into()
                    } else {
                        if en { "Enabled" } else { "已启用" }.into()
                    },
                    run_state: r
                        .error
                        .clone()
                        .or_else(|| plugin_phase_lbl(r.fiber_phase.as_deref()).map(str::to_string))
                        .unwrap_or_else(|| if en { "Running" } else { "运行中" }.into()),
                    jump_presets: false,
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
                .label(if en { "Toggle session plugins" } else { "展开或收起会话插件" })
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
                .child(
                    text(if en { "Session plugins" } else { "会话插件" })
                        .font(type_s14(500.0))
                        .color(d.text),
                )
                .on_press(|s: &mut State| {
                    s.settings_ui.session_plugins_open = !s.settings_ui.session_plugins_open;
                }),
        )
        .child(spacer())
        .child(preset_switcher);
    sess_block = sess_block.child(sess_hdr).child(
        text(if en {
            "Scoped per chat by Agent preset"
        } else {
            "由 Agent 预设按会话组成"
        })
        .font(type_xxs12(400.0))
        .color(d.tertiary)
        .pl(20.0),
    );
    if !q.is_empty() {
        let cur_sel = if !s.settings_ui.inventory_preset_id.is_empty() {
            s.settings_ui.inventory_preset_id.clone()
        } else {
            inv.agent_presets
                .iter()
                .find(|p| p.is_default)
                .map(|p| p.id.clone())
                .unwrap_or_default()
        };
        let mut cross_hits: Vec<(String, String, usize)> = Vec::new();
        for p in &inv.agent_presets {
            if p.id == cur_sel {
                continue;
            }
            let cnt = p
                .rows
                .iter()
                .filter(|r| {
                    let t = if !r.title.trim().is_empty() {
                        r.title.as_str()
                    } else {
                        r.module_name.as_str()
                    };
                    t.to_lowercase().contains(&q)
                        || r.module_name.to_lowercase().contains(&q)
                        || r.description.to_lowercase().contains(&q)
                })
                .count();
            if cnt > 0 {
                let (pt, _) = preset_display_in(&p.id, &p.name, &s.locale);
                cross_hits.push((p.id.clone(), pt, cnt));
            }
        }
        if !cross_hits.is_empty() {
            let mut jump_row = row().w_full().pl(20.0).gap(6.0).flex_wrap().center_y().child(
                text(if en { "Matches in other presets:" } else { "其他预设命中：" })
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            );
            for (pid, pt, cnt) in cross_hits {
                let pid_o = pid.clone();
                jump_row = jump_row.child(
                    chip_btn(
                        format!("inv-jump-{pid}"),
                        format!("{pt} ({cnt})"),
                        false,
                        d,
                    )
                    .on_press(move |s: &mut State| {
                        s.settings_ui.inventory_preset_id = pid_o.clone();
                    }),
                );
            }
            sess_block = sess_block.child(jump_row);
        }
    }
    if sess_open && sess_count > 0 {
        sess_block = sess_block.child(render_inventory_grid(
            &session_cards,
            &s.settings_ui.expanded_inventory_cards,
            &s.locale,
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
        let is_failed = p.error.is_some() || p.fiber_phase.as_deref() == Some("failed");
        if is_failed {
            fail_count += 1;
        }
        let preset_uses_entry = inv.agent_presets.iter().any(|ap| {
            ap.rows.iter().any(|r| {
                r.enabled != "false"
                    && (r.entry_id.as_deref() == Some(p.entry_id.as_str())
                        || r.module_name == p.module_name)
            })
        });
        let status_pill = if is_failed {
            Some((if en { "Failed" } else { "启动失败" }.into(), d.error_bg, d.error))
        } else if !p.enabled && preset_uses_entry {
            Some((if en { "Enabled by preset" } else { "由预设启用" }.into(), d.blue_bg, d.blue))
        } else if !p.enabled {
            Some((if en { "Disabled" } else { "已停用" }.into(), d.module_platform, d.secondary))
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
            source_desc: if en { "Global inventory" } else { "全局清单" }.into(),
            config_state: if p.enabled {
                if en { "Enabled" } else { "已启用" }.into()
            } else if preset_uses_entry {
                if en { "Enabled by preset" } else { "由预设启用" }.into()
            } else {
                if en { "Disabled" } else { "已停用" }.into()
            },
            run_state: if let Some(err) = &p.error {
                err.clone()
            } else if let Some(ph) = plugin_phase_lbl(p.fiber_phase.as_deref()) {
                ph.into()
            } else if p.enabled {
                if en { "Idle" } else { "未运行" }.into()
            } else {
                if en { "Disabled" } else { "已停用" }.into()
            },
            jump_presets: !p.enabled && preset_uses_entry,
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
                .label(if en { "Toggle global plugins" } else { "展开或收起全局插件" })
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
                .child(
                    text(if en { "Global plugins" } else { "全局插件" })
                        .font(type_s14(500.0))
                        .color(d.text),
                )
                .on_press(|s: &mut State| {
                    s.settings_ui.global_plugins_open = !s.settings_ui.global_plugins_open;
                }),
        )
        .child(
            text(if fail_count > 0 {
                if en {
                    format!("Shared across system & all chats · {} failed", fail_count)
                } else {
                    format!("系统与所有会话共用 · {} 个失败", fail_count)
                }
            } else if en {
                "Shared across system & all chats".to_string()
            } else {
                "系统与所有会话共用".to_string()
            })
            .font(type_xxs12(400.0))
            .color(if fail_count > 0 { d.error } else { d.tertiary })
            .pl(20.0),
        );
    if global_open && !global_cards.is_empty() {
        global_block = global_block.child(render_inventory_grid(
            &global_cards,
            &s.settings_ui.expanded_inventory_cards,
            &s.locale,
            d,
        ));
    }
    c = c.child(global_block);

    c.into()
}

fn format_meter_balance_summary(dto: &MeterQuotaDto, en: bool) -> String {
    if dto.status == "ok" {
        let mut parts: Vec<String> = Vec::new();
        for w in &dto.windows {
            if let Some(pct) = w.percent {
                let rem = (100.0 - pct).clamp(0.0, 100.0).round() as i64;
                parts.push(format!("{} {rem}%", w.key));
            } else if let Some(txt) = &w.text
                && !txt.is_empty()
            {
                parts.push(txt.clone());
            }
        }
        if parts.is_empty() {
            if en { "Connected".to_string() } else { "已连接".to_string() }
        } else {
            parts.join(" · ")
        }
    } else if dto.status == "no-credential" {
        dto.message.clone().unwrap_or_else(|| {
            if en { "Not bound".to_string() } else { "未绑定".to_string() }
        })
    } else {
        dto.message.clone().unwrap_or_else(|| {
            if en { "Query failed".to_string() } else { "查询失败".to_string() }
        })
    }
}

fn meter_login_phase_text(phase: &str, msg: &str, en: bool) -> String {
    match phase {
        "starting" => if en { "Starting browser…".into() } else { "正在打开浏览器…".into() },
        "checking" => if en { "Checking saved sign-in…".into() } else { "正在检查已保存的登录状态…".into() },
        "waiting" => if en { "Waiting for sign-in in browser…".into() } else { "请在打开的浏览器中完成登录…".into() },
        "verifying" => if en { "Verifying console sign-in…".into() } else { "正在验证控制台登录状态…".into() },
        "bound" => if en { "Bound".into() } else { "绑定成功".into() },
        "timeout" => if en { "Timed out — try again".into() } else { "登录超时，请重试".into() },
        "error" => {
            if msg.is_empty() {
                if en { "Automatic binding failed".into() } else { "自动绑定失败".into() }
            } else {
                msg.to_string()
            }
        }
        "cancelled" => if en { "Cancelled".into() } else { "已取消".into() },
        _ => msg.to_string(),
    }
}

fn render_meter_settings_tab(
    s: &State,
    d: Dsw,
    kit: &rune_kit::Kit,
    popups: &mut Vec<El>,
    en: bool,
) -> El {
    let mut root = col().w_full().pt(4.0).gap(16.0);

    if let Some((ok, msg)) = &s.settings_ui.meter_op_msg {
        root = root.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .radius(10.0)
                .fill(if *ok { d.layer_2 } else { d.error_bg })
                .border(0.5, if *ok { d.border_l3 } else { d.error })
                .child(
                    text(msg.clone())
                        .font(type_xxs12(400.0))
                        .color(if *ok { d.text } else { d.error })
                        .wrap(),
                ),
        );
    }

    let providers_arr = s
        .settings_ui
        .meter_providers
        .as_ref()
        .and_then(|v| v.get("providers"))
        .and_then(Value::as_array);

    // 1. Console plans (StepFun / MiMo)
    let all_plans = [
        (
            "stepfun",
            if en { "StepFun console" } else { "阶跃星辰控制台 (StepFun)" },
            "https://platform.stepfun.com/interface-key",
            "session=...",
        ),
        (
            "mimo",
            if en { "Xiaomi MiMo console" } else { "小米 MiMo 控制台" },
            "https://platform.xiaomimimo.com",
            "serviceToken=...",
        ),
    ];
    let served_plans: Vec<_> = if let Some(list) = providers_arr {
        all_plans
            .iter()
            .filter(|(fam, _, _, _)| {
                list.iter()
                    .any(|p| p.get("family").and_then(Value::as_str) == Some(*fam))
            })
            .copied()
            .collect()
    } else {
        all_plans.to_vec()
    };

    if !served_plans.is_empty() {
        root = root.child(
            text(if en {
                "Console plans (one-click browser bind)"
            } else {
                "控制台套餐（浏览器登录自动绑定）"
            })
            .font(type_s14(500.0))
            .color(d.text),
        );
        for (fam, title, login_url, ph) in served_plans {
            let fam_s = fam.to_string();
            let balance_opt = s
                .settings_ui
                .meter_balances
                .iter()
                .find(|(k, _)| k == fam)
                .map(|(_, b)| b);
            let prov_has_cred = providers_arr
                .and_then(|l| {
                    l.iter()
                        .find(|p| p.get("family").and_then(Value::as_str) == Some(fam))
                })
                .and_then(|p| p.get("hasCredential").and_then(Value::as_bool));
            let status_txt = if let Some(b) = balance_opt {
                format_meter_balance_summary(b, en)
            } else if prov_has_cred == Some(true) {
                if en { "Connected".to_string() } else { "已绑定".to_string() }
            } else {
                if en { "Not bound".to_string() } else { "未绑定".to_string() }
            };
            let phase_info = s.settings_ui.meter_login_phases.get(fam);
            let login_active = phase_info.is_some_and(|(ph_s, _)| {
                matches!(ph_s.as_str(), "starting" | "checking" | "waiting" | "verifying")
            });
            let manual_open = s.settings_ui.meter_manual_open.contains(fam);
            let cookie_fb = TextEdit::default();
            let cookie_ed = s
                .settings_ui
                .meter_cookie_edits
                .get(fam)
                .unwrap_or(&cookie_fb);

            let mut card = col()
                .key(format!("meter-console-{fam}"))
                .w_full()
                .px(14.0)
                .py(14.0)
                .gap(10.0)
                .radius(14.0)
                .fill(d.layer_2)
                .border(0.5, d.border_l3)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(text(title).font(type_s14(500.0)).color(d.text))
                        .child(spacer())
                        .child(
                            text(status_txt)
                                .font(type_xxs12(400.0))
                                .color(if balance_opt.is_some_and(|b| b.status == "ok") || prov_has_cred == Some(true) {
                                    d.success
                                } else {
                                    d.tertiary
                                }),
                        ),
                );

            if let Some((ph_s, ph_msg)) = phase_info
                && !ph_s.is_empty()
                && ph_s != "idle"
            {
                let txt = meter_login_phase_text(ph_s, ph_msg, en);
                card = card.child(
                    text(txt)
                        .font(type_xxs12(400.0))
                        .color(if ph_s == "bound" {
                            d.success
                        } else if ph_s == "error" || ph_s == "timeout" {
                            d.error
                        } else {
                            d.secondary
                        })
                        .wrap(),
                );
            }

            let fam_start = fam_s.clone();
            let fam_cancel = fam_s.clone();
            let fam_edge = fam_s.clone();
            let fam_man = fam_s.clone();
            let mut btns = row().w_full().gap(8.0).flex_wrap().center_y();
            if login_active {
                btns = btns.child(
                    chip_btn(
                        format!("meter-cancel-{fam}"),
                        if en { "Cancel login" } else { "取消绑定" }.into(),
                        false,
                        d,
                    )
                    .on_press(move |s: &mut State| {
                        s.send(Cmd::MeterCancelLogin {
                            family: fam_cancel.clone(),
                        });
                    }),
                );
            } else {
                btns = btns.child(
                    chip_btn(
                        format!("meter-auto-{fam}"),
                        if en {
                            "Open browser & bind"
                        } else {
                            "打开浏览器并自动绑定"
                        }
                        .into(),
                        true,
                        d,
                    )
                    .on_press(move |s: &mut State| {
                        s.send(Cmd::MeterStartLogin {
                            family: fam_start.clone(),
                        });
                    }),
                );
            }
            btns = btns
                .child(
                    chip_btn(
                        format!("meter-edge-{fam}"),
                        if en { "Sync from Edge" } else { "从 Edge 同步" }.into(),
                        false,
                        d,
                    )
                    .on_press(move |s: &mut State| {
                        s.send(Cmd::MeterSyncEdge {
                            family: fam_edge.clone(),
                        });
                    }),
                )
                .child(
                    chip_btn(
                        format!("meter-man-tog-{fam}"),
                        if manual_open {
                            if en { "Hide manual cookie" } else { "收起手动粘贴" }
                        } else if en {
                            "Paste cookie manually"
                        } else {
                            "手动粘贴 Cookie"
                        }
                        .into(),
                        false,
                        d,
                    )
                    .on_press(move |s: &mut State| {
                        if s.settings_ui.meter_manual_open.contains(&fam_man) {
                            s.settings_ui.meter_manual_open.remove(&fam_man);
                        } else {
                            s.settings_ui.meter_manual_open.insert(fam_man.clone());
                        }
                    }),
                );
            card = card.child(btns);

            if manual_open {
                let fam_ed = fam_s.clone();
                let fam_save = fam_s.clone();
                let url_o = login_url.to_string();
                card = card.child(
                    col()
                        .w_full()
                        .pt(8.0)
                        .gap(8.0)
                        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
                        .child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    row()
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .h(34.0)
                                        .px(10.0)
                                        .radius(10.0)
                                        .center_y()
                                        .fill(d.layer_1)
                                        .border(0.5, d.border_l4)
                                        .child(
                                            text_input(cookie_ed, type_xxs12(400.0))
                                                .key(format!("meter-cookie-{fam}"))
                                                .label(format!("{title} Cookie"))
                                                .single_line()
                                                .color(d.text)
                                                .placeholder(ph, d.caption)
                                                .grow(1.0)
                                                .min_w(0.0)
                                                .on_edit(move |s: &mut State| {
                                                    s.settings_ui
                                                        .meter_cookie_edits
                                                        .entry(fam_ed.clone())
                                                        .or_default()
                                                }),
                                        ),
                                )
                                .child(
                                    chip_btn(
                                        format!("meter-save-{fam}"),
                                        if en { "Save" } else { "保存" }.into(),
                                        true,
                                        d,
                                    )
                                    .on_press(move |s: &mut State| {
                                        let cookie = s
                                            .settings_ui
                                            .meter_cookie_edits
                                            .get(&fam_save)
                                            .map(|e| e.text.trim().to_string())
                                            .unwrap_or_default();
                                        if !cookie.is_empty() {
                                            s.send(Cmd::MeterSaveSetup {
                                                family: fam_save.clone(),
                                                cookie,
                                            });
                                        }
                                    }),
                                )
                                .child(
                                    chip_btn(
                                        format!("meter-open-url-{fam}"),
                                        if en { "Open console" } else { "打开控制台" }.into(),
                                        false,
                                        d,
                                    )
                                    .on_press(move |_: &mut State| {
                                        open_in_browser(&url_o);
                                    }),
                                ),
                        ),
                );
            }
            root = root.child(card);
        }
    }

    // 2. Self-hosted gateways (Sub2API / New API)
    let empty_vec: Vec<Value> = Vec::new();
    let p_slice: &[Value] = providers_arr.map(Vec::as_slice).unwrap_or(&empty_vec);
    root = root.child(
        row()
            .w_full()
            .pt(6.0)
            .center_y()
            .child(
                text(if en {
                    "Self-hosted gateways & aggregators"
                } else {
                    "自建网关与聚合站"
                })
                .font(type_s14(500.0))
                .color(d.text),
            )
            .child(spacer())
            .child(
                chip_btn(
                    "meter-gw-rescan".into(),
                    if en { "Rescan" } else { "重新扫描" }.into(),
                    false,
                    d,
                )
                .on_press(|s: &mut State| {
                    s.send(Cmd::MeterGatewayAction {
                        payload: json!({"action": "reset-suppressed"}),
                    });
                }),
            ),
    );
    for (fam, title, desc) in [
        (
            "sub2api",
            "Sub2API",
            if en {
                "Quota lookup for Sub2API gateway providers"
            } else {
                "支持 Sub2API 聚合网关站点配额查询"
            },
        ),
        (
            "new-api",
            "New API",
            if en {
                "Quota lookup for New API / One API gateway providers"
            } else {
                "支持 New API / One API 聚合站配额查询"
            },
        ),
    ] {
        let matched: Vec<&Value> = p_slice
            .iter()
            .filter(|p| p.get("family").and_then(Value::as_str) == Some(fam))
            .collect();
        let candidates: Vec<(String, String)> = p_slice
            .iter()
            .filter(|p| {
                p.get("family").and_then(Value::as_str) != Some(fam)
                    && !p.get("builtin").and_then(Value::as_bool).unwrap_or(false)
            })
            .filter_map(|p| {
                let id = p.get("id").and_then(Value::as_str)?;
                let url = p.get("baseURL").and_then(Value::as_str).unwrap_or("");
                let lbl = if url.is_empty() {
                    id.to_string()
                } else {
                    format!("{id} ({url})")
                };
                Some((id.to_string(), lbl))
            })
            .collect();
        let mut gw_card = col()
            .key(format!("meter-gw-{fam}"))
            .w_full()
            .px(14.0)
            .py(14.0)
            .gap(8.0)
            .radius(14.0)
            .fill(d.layer_2)
            .border(0.5, d.border_l3)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(text(title).font(type_s14(500.0)).color(d.text))
                    .child(spacer())
                    .child(
                        text(format!("{}", matched.len()))
                            .font(type_xxs12(400.0))
                            .color(d.tertiary),
                    ),
            )
            .child(text(desc).font(type_xxs12(400.0)).color(d.tertiary).wrap());

        if matched.is_empty() {
            gw_card = gw_card.child(
                text(if en {
                    "No providers bound yet"
                } else {
                    "尚未绑定提供商"
                })
                .font(type_xxs12(400.0))
                .color(d.caption),
            );
        } else {
            for item in matched {
                let pid = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                let burl = item.get("baseURL").and_then(Value::as_str).unwrap_or("");
                let source = item.get("source").and_then(Value::as_str).unwrap_or("").to_string();
                let pid_rm = pid.clone();
                gw_card = gw_card.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(if burl.is_empty() {
                                pid.clone()
                            } else {
                                format!("{pid} · {burl}")
                            })
                            .font(type_xxs12(400.0))
                            .color(d.text)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                        )
                        .child(
                            chip_btn(
                                format!("meter-gw-rm-{fam}-{pid}"),
                                if en { "Remove" } else { "解绑" }.into(),
                                false,
                                d,
                            )
                            .on_press(move |s: &mut State| {
                                let fam_v = if source == "manual" {
                                    Value::Null
                                } else {
                                    json!("none")
                                };
                                s.send(Cmd::MeterGatewayAction {
                                    payload: json!({
                                        "provider": pid_rm.clone(),
                                        "family": fam_v,
                                    }),
                                });
                            }),
                        ),
                );
            }
        }

        if !candidates.is_empty() {
            let sel = s
                .settings_ui
                .meter_gw_sel
                .get(fam)
                .filter(|id| candidates.iter().any(|(cid, _)| cid == *id))
                .cloned()
                .unwrap_or_else(|| candidates[0].0.clone());
            let sel_lbl = candidates
                .iter()
                .find(|(cid, _)| cid == &sel)
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| sel.clone());
            let fam_pick = fam.to_string();
            let fam_add = fam.to_string();
            let sel_add = sel.clone();
            let menu_id = format!("meter-gw-sel-{fam}");
            gw_card = gw_card.child(
                row()
                    .w_full()
                    .pt(4.0)
                    .gap(8.0)
                    .center_y()
                    .child(selector_pill_menu(
                        &menu_id,
                        title,
                        sel_lbl,
                        candidates,
                        sel,
                        s.settings_ui.open_menu.as_deref() == Some(menu_id.as_str()),
                        move |s, picked| {
                            s.settings_ui.meter_gw_sel.insert(fam_pick.clone(), picked);
                        },
                        d,
                        kit,
                        popups,
                    ))
                    .child(
                        chip_btn(
                            format!("meter-gw-add-{fam}"),
                            if en { "Add" } else { "添加" }.into(),
                            false,
                            d,
                        )
                        .on_press(move |s: &mut State| {
                            s.send(Cmd::MeterGatewayAction {
                                payload: json!({
                                    "provider": sel_add.clone(),
                                    "family": fam_add.clone(),
                                }),
                            });
                        }),
                    ),
            );
        }
        root = root.child(gw_card);
    }

    // 3. Official DeepSeek balances
    root = root.child(
        row()
            .w_full()
            .pt(6.0)
            .center_y()
            .child(
                text(if en {
                    "Official DeepSeek balances"
                } else {
                    "DeepSeek 官方余额"
                })
                .font(type_s14(500.0))
                .color(d.text),
            )
            .child(spacer())
            .child(
                chip_btn(
                    "meter-bal-refresh".into(),
                    if en { "Refresh" } else { "刷新" }.into(),
                    false,
                    d,
                )
                .on_press(|s: &mut State| {
                    s.send(Cmd::FetchPluginTabsData);
                }),
            ),
    );
    for (fam, title) in [
        (
            "deepseek-account",
            if en { "DeepSeek account" } else { "DeepSeek 账号" },
        ),
        (
            "deepseek-official",
            if en { "DeepSeek official API" } else { "DeepSeek 官方" },
        ),
    ] {
        let dto = s
            .settings_ui
            .meter_balances
            .iter()
            .find(|(k, _)| k == fam)
            .map(|(_, b)| b);
        let sum = dto
            .map(|b| format_meter_balance_summary(b, en))
            .unwrap_or_else(|| {
                if en { "Loading…".to_string() } else { "加载中…".to_string() }
            });
        let is_ok = dto.is_some_and(|b| b.status == "ok");
        root = root.child(
            row()
                .key(format!("meter-bal-{fam}"))
                .w_full()
                .px(12.0)
                .py(12.0)
                .radius(12.0)
                .fill(d.layer_2)
                .border(0.5, d.border_l3)
                .center_y()
                .child(text(title).font(type_s14(500.0)).color(d.text))
                .child(spacer())
                .child(
                    text(sum)
                        .font(type_xxs12(400.0))
                        .color(if is_ok { d.success } else { d.tertiary }),
                ),
        );
    }

    root.into()
}

fn remote_text_field<F>(
    key_id: &str,
    label: &str,
    ph: &str,
    hint: Option<&str>,
    ed: &TextEdit,
    on_edit: F,
    d: Dsw,
) -> El
where
    F: Fn(&mut State) -> &mut TextEdit + 'static,
{
    let mut box_col = col()
        .w_full()
        .gap(6.0)
        .child(text(label.to_string()).font(type_xxs12(500.0)).color(d.text))
        .child(
            row()
                .w_full()
                .h(36.0)
                .px(12.0)
                .radius(10.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.5, d.border_l4)
                .child(
                    text_input(ed, type_xs13(400.0))
                        .key(key_id.to_string())
                        .label(label.to_string())
                        .single_line()
                        .color(d.text)
                        .placeholder(ph, d.caption)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(on_edit),
                ),
        );
    if let Some(h) = hint
        && !h.is_empty()
    {
        box_col = box_col.child(text(h.to_string()).font(type_t11(400.0)).color(d.tertiary).wrap());
    }
    box_col.into()
}

fn render_remote_settings_tab(
    s: &State,
    d: Dsw,
    kit: &rune_kit::Kit,
    popups: &mut Vec<El>,
    en: bool,
) -> El {
    let mut root = col().w_full().pt(4.0).gap(12.0);
    let st = s.settings_ui.remote_status.as_ref();
    let gw_running = st
        .and_then(|v| v.get("gatewayRunning"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let dev_cnt = st
        .and_then(|v| v.get("deviceCount"))
        .and_then(Value::as_u64)
        .map(|n| n.to_string())
        .unwrap_or_else(|| "?".to_string());
    let last_err = st
        .and_then(|v| v.get("gatewayLastError"))
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty());

    root = root.child(
        row()
            .w_full()
            .px(14.0)
            .py(14.0)
            .radius(14.0)
            .fill(d.layer_2)
            .border(0.5, d.border_l3)
            .gap(12.0)
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(text("DSH Remote").font(type_s14(600.0)).color(d.text))
                    .child(
                        text(if en {
                            "Remote mobile access to local DSH over xtcp + stcp tunnel or public entry port."
                        } else {
                            "手机远程访问本机 DSH：支持 xtcp + stcp 访客通道，并可启用公网端口。"
                        })
                        .font(type_xxs12(400.0))
                        .color(d.tertiary)
                        .wrap(),
                    ),
            )
            .child(
                row()
                    .px(10.0)
                    .py(5.0)
                    .radius(999.0)
                    .fill(d.module_platform)
                    .gap(6.0)
                    .center_y()
                    .child(el().w(7.0).h(7.0).radius(4.0).fill(if gw_running {
                        d.success
                    } else {
                        d.tertiary
                    }))
                    .child(
                        text(if gw_running {
                            if en {
                                format!("Running · {dev_cnt} devices")
                            } else {
                                format!("运行中 · {dev_cnt} 台设备")
                            }
                        } else if en {
                            "Stopped".to_string()
                        } else {
                            "网关未运行".to_string()
                        })
                        .font(type_xxs12(400.0))
                        .color(d.text),
                    ),
            ),
    );

    if let Some(err) = last_err {
        root = root.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .radius(10.0)
                .fill(d.error_bg)
                .child(
                    text(if en {
                        format!("Last gateway start failed: {err}")
                    } else {
                        format!("上次启动网关失败：{err}")
                    })
                    .font(type_xxs12(400.0))
                    .color(d.error)
                    .wrap(),
                ),
        );
    }

    if let Some((ok, msg)) = &s.settings_ui.remote_op_msg {
        root = root.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .radius(10.0)
                .fill(if *ok { d.layer_2 } else { d.error_bg })
                .border(0.5, if *ok { d.border_l3 } else { d.error })
                .child(
                    text(msg.clone())
                        .font(type_xxs12(400.0))
                        .color(if *ok { d.text } else { d.error })
                        .wrap(),
                ),
        );
    }

    root = root.child(flat_divider_row(
        if en {
            "Auto-start gateway on DSH launch"
        } else {
            "DSH 启动时自动拉起网关"
        },
        None,
        toggle_switch(
            "remote-auto-start",
            if en {
                "Auto-start gateway on DSH launch"
            } else {
                "DSH 启动时自动拉起网关"
            },
            s.settings_ui.remote_auto_start,
            d,
        )
        .on_press(|s: &mut State| {
            s.settings_ui.remote_auto_start = !s.settings_ui.remote_auto_start;
        }),
        true,
        d,
    ));

    root = root.child(flat_divider_row(
        if en { "Enable frp tunnel" } else { "启用 frp 隧道" },
        Some(if en {
            "Requires frps on VPS; connects with visitor key."
        } else {
            "需要 VPS 上已部署 frps；手机凭访客密钥连入，无需扫码"
        }),
        toggle_switch(
            "remote-frp-enabled",
            if en { "Enable frp tunnel" } else { "启用 frp 隧道" },
            s.settings_ui.remote_frp_enabled,
            d,
        )
        .on_press(|s: &mut State| {
            s.settings_ui.remote_frp_enabled = !s.settings_ui.remote_frp_enabled;
        }),
        s.settings_ui.remote_frp_enabled,
        d,
    ));

    if s.settings_ui.remote_frp_enabled {
        let mode_opts = vec![
            (
                "xtcp".to_string(),
                if en {
                    "P2P first, relay fallback".to_string()
                } else {
                    "打洞优先，失败中转".to_string()
                },
            ),
            (
                "stcp".to_string(),
                if en {
                    "Visitor relay".to_string()
                } else {
                    "访客中转".to_string()
                },
            ),
            (
                "entry".to_string(),
                if en {
                    "Public entry only".to_string()
                } else {
                    "仅公网入口".to_string()
                },
            ),
        ];
        let mode_lbl = mode_opts
            .iter()
            .find(|(id, _)| id == &s.settings_ui.remote_mode)
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| s.settings_ui.remote_mode.clone());
        let expects_entry =
            s.settings_ui.remote_mode == "entry" || s.settings_ui.remote_entry_enabled;

        let mut fields = col()
            .w_full()
            .px(14.0)
            .py(14.0)
            .gap(12.0)
            .radius(14.0)
            .fill(d.layer_2)
            .border(0.5, d.border_l3)
            .child(remote_text_field(
                "remote-addr-inp",
                if en { "VPS address" } else { "VPS 地址" },
                if en { "e.g. 1.2.3.4" } else { "例如 1.2.3.4" },
                None,
                &s.settings_ui.remote_addr_edit,
                |s| &mut s.settings_ui.remote_addr_edit,
                d,
            ))
            .child(remote_text_field(
                "remote-port-inp",
                if en { "Control port" } else { "控制端口" },
                "7000",
                Some(if en {
                    "Must match bindPort in frps.toml."
                } else {
                    "必须与 VPS frps.toml 的 bindPort 一致"
                }),
                &s.settings_ui.remote_port_edit,
                |s| &mut s.settings_ui.remote_port_edit,
                d,
            ))
            .child(remote_text_field(
                "remote-name-inp",
                if en { "Tunnel name" } else { "隧道名" },
                "dsh-remote",
                None,
                &s.settings_ui.remote_name_edit,
                |s| &mut s.settings_ui.remote_name_edit,
                d,
            ))
            .child(flat_divider_row(
                if en { "Tunnel mode" } else { "隧道模式" },
                None,
                selector_pill_menu(
                    "remote-mode-menu",
                    if en { "Tunnel mode" } else { "隧道模式" },
                    mode_lbl,
                    mode_opts,
                    s.settings_ui.remote_mode.clone(),
                    s.settings_ui.open_menu.as_deref() == Some("remote-mode-menu"),
                    |s, picked| s.settings_ui.remote_mode = picked,
                    d,
                    kit,
                    popups,
                ),
                s.settings_ui.remote_mode != "entry",
                d,
            ));

        if s.settings_ui.remote_mode != "entry" {
            fields = fields.child(flat_divider_row(
                if en {
                    "Also enable public port mapping"
                } else {
                    "同时启用公网端口映射"
                },
                None,
                toggle_switch(
                    "remote-entry-tog",
                    if en {
                        "Also enable public port mapping"
                    } else {
                        "同时启用公网端口映射"
                    },
                    s.settings_ui.remote_entry_enabled,
                    d,
                )
                .on_press(|s: &mut State| {
                    s.settings_ui.remote_entry_enabled = !s.settings_ui.remote_entry_enabled;
                }),
                false,
                d,
            ));
        }
        if expects_entry {
            fields = fields.child(remote_text_field(
                "remote-entry-port-inp",
                if en { "Public entry port" } else { "公网入口端口" },
                "8443",
                None,
                &s.settings_ui.remote_entry_port_edit,
                |s| &mut s.settings_ui.remote_entry_port_edit,
                d,
            ));
        }
        fields = fields
            .child(remote_text_field(
                "remote-auth-inp",
                if en { "Auth token" } else { "登录密钥" },
                "auth.token",
                None,
                &s.settings_ui.remote_auth_token_edit,
                |s| &mut s.settings_ui.remote_auth_token_edit,
                d,
            ))
            .child(remote_text_field(
                "remote-visitor-inp",
                if en { "Visitor key" } else { "访客密钥" },
                if en {
                    "At least 8 visible ASCII chars"
                } else {
                    "至少 8 位可见 ASCII"
                },
                None,
                &s.settings_ui.remote_visitor_key_edit,
                |s| &mut s.settings_ui.remote_visitor_key_edit,
                d,
            ))
            .child(remote_text_field(
                "remote-ca-inp",
                if en { "frps CA file (optional)" } else { "frps CA 文件（可选）" },
                "",
                None,
                &s.settings_ui.remote_ca_edit,
                |s| &mut s.settings_ui.remote_ca_edit,
                d,
            ))
            .child(remote_text_field(
                "remote-sni-inp",
                if en {
                    "frps certificate name (optional)"
                } else {
                    "frps 证书名称（可选）"
                },
                "",
                None,
                &s.settings_ui.remote_sni_edit,
                |s| &mut s.settings_ui.remote_sni_edit,
                d,
            ));

        if let Some(tunnel) = st.and_then(|v| v.get("tunnel")).filter(|v| !v.is_null()) {
            let s_addr = tunnel.get("serverAddr").and_then(Value::as_str).unwrap_or("");
            let s_port = tunnel.get("serverPort").and_then(Value::as_u64).unwrap_or(0);
            let mut summary = format!("{s_addr}:{s_port}");
            if let Some(proxies) = tunnel.get("proxies").and_then(Value::as_array) {
                for p in proxies {
                    let pn = p.get("name").and_then(Value::as_str).unwrap_or("");
                    let pt = p.get("type").and_then(Value::as_str).unwrap_or("");
                    if let Some(rp) = p.get("remotePort").and_then(Value::as_u64) {
                        summary.push_str(&format!("\n{pn} · {pt} · 公网端口 {rp}"));
                    } else {
                        summary.push_str(&format!("\n{pn} · {pt}"));
                    }
                }
            }
            fields = fields.child(
                col()
                    .w_full()
                    .px(10.0)
                    .py(10.0)
                    .radius(10.0)
                    .fill(d.layer_1)
                    .gap(4.0)
                    .child(
                        text(if en {
                            "Generated tunnel config"
                        } else {
                            "网关生成的隧道配置"
                        })
                        .font(type_xxs12(500.0))
                        .color(d.text),
                    )
                    .child(
                        text(summary)
                            .font(mono_style(11.5, 16.0))
                            .color(d.secondary)
                            .wrap()
                            .selectable(true),
                    ),
            );
        }
        root = root.child(fields);
    }

    let listen_host = s
        .settings_ui
        .remote_config
        .as_ref()
        .and_then(|v| v.get("config"))
        .and_then(|c| c.get("listenHost"))
        .and_then(Value::as_str)
        .unwrap_or("127.0.0.1")
        .to_string();
    let listen_port = s
        .settings_ui
        .remote_config
        .as_ref()
        .and_then(|v| v.get("config"))
        .and_then(|c| c.get("listenPort"))
        .and_then(Value::as_u64)
        .unwrap_or(18443);

    root = root.child(
        row()
            .w_full()
            .pt(4.0)
            .gap(8.0)
            .center_y()
            .child(
                chip_btn(
                    "remote-save-btn".into(),
                    if s.settings_ui.remote_busy {
                        if en { "Saving…".into() } else { "保存中…".into() }
                    } else if en {
                        "Save & restart gateway".into()
                    } else {
                        "保存并重启网关".into()
                    },
                    true,
                    d,
                )
                .on_press(move |s: &mut State| {
                    if s.settings_ui.remote_busy {
                        return;
                    }
                    let frp_on = s.settings_ui.remote_frp_enabled;
                    let addr = s.settings_ui.remote_addr_edit.text.trim().to_string();
                    let token = s.settings_ui.remote_auth_token_edit.text.trim().to_string();
                    let visitor = s.settings_ui.remote_visitor_key_edit.text.trim().to_string();
                    if frp_on && (addr.is_empty() || token.is_empty() || visitor.is_empty()) {
                        s.settings_ui.remote_op_msg = Some((
                            false,
                            if en {
                                "Please enter VPS address, auth token, and visitor key.".into()
                            } else {
                                "请填写 VPS 地址、登录密钥和访客密钥".into()
                            },
                        ));
                        return;
                    }
                    if frp_on && (visitor.len() < 8 || !visitor.bytes().all(|b| (0x21..=0x7E).contains(&b))) {
                        s.settings_ui.remote_op_msg = Some((
                            false,
                            if en {
                                "Visitor key must be 8+ visible ASCII chars.".into()
                            } else {
                                "访客密钥至少 8 位，且只能使用可见 ASCII 字符".into()
                            },
                        ));
                        return;
                    }
                    let sp: u64 = s.settings_ui.remote_port_edit.text.trim().parse().unwrap_or(7000);
                    let rp: u64 = s.settings_ui.remote_entry_port_edit.text.trim().parse().unwrap_or(8443);
                    let name = {
                        let t = s.settings_ui.remote_name_edit.text.trim();
                        if t.is_empty() { "dsh-remote".to_string() } else { t.to_string() }
                    };
                    let mut payload = json!({
                        "autoStart": s.settings_ui.remote_auto_start,
                        "autoFixUpstreamPort": true,
                        "listenHost": listen_host,
                        "listenPort": listen_port,
                        "frp": {
                            "enabled": frp_on,
                            "serverAddr": addr,
                            "serverPort": sp,
                            "mode": s.settings_ui.remote_mode,
                            "entryEnabled": s.settings_ui.remote_entry_enabled,
                            "remotePort": rp,
                            "name": name,
                            "tlsTrustedCaFile": s.settings_ui.remote_ca_edit.text.trim(),
                            "tlsServerName": s.settings_ui.remote_sni_edit.text.trim(),
                        }
                    });
                    if frp_on
                        && let Some(obj) = payload.as_object_mut()
                    {
                        obj.insert("authToken".to_string(), json!(token));
                        obj.insert("visitorKey".to_string(), json!(visitor));
                    }
                    s.settings_ui.remote_busy = true;
                    s.settings_ui.remote_op_msg = None;
                    s.send(Cmd::RemoteSaveConfig { payload });
                }),
            )
            .child(
                chip_btn(
                    "remote-restart-btn".into(),
                    if en { "Restart gateway" } else { "重启网关" }.into(),
                    false,
                    d,
                )
                .on_press(|s: &mut State| {
                    if !s.settings_ui.remote_busy {
                        s.settings_ui.remote_busy = true;
                        s.settings_ui.remote_op_msg = None;
                        s.send(Cmd::RemoteRestart);
                    }
                }),
            ),
    );

    root.into()
}

// ── 5. Agent 预设 (dsh-client-ui-agent-preset) ──

fn render_preset_cards_grid(
    items: &[AgentPresetInfo],
    builtin: bool,
    selected_default: Option<&str>,
    s: &State,
    d: Dsw,
) -> El {
    let en = crate::i18n::is_en(&s.locale);
    let mut grid = col().w_full().gap(12.0);
    for pair in items.chunks(2) {
        let mut r = row().w_full().gap(12.0);
        for p in pair {
            let id = &p.id;
            let name = &p.name;
            let raw_desc = &p.description;
            let is_def = p.is_default;
            let is_broken = p.broken.is_some();
            let (title, loc_desc) = preset_display_in(id, name, &s.locale);
            let desc = if !loc_desc.is_empty() { loc_desc } else { raw_desc.clone() };
            let effective_def = !is_broken && selected_default.map(|x| x == id.as_str()).unwrap_or(is_def);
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
                    if is_broken {
                        d.error.alpha(0.45)
                    } else if effective_def {
                        d.selected_border
                    } else {
                        d.border_l4
                    },
                );

            let mut badge_row = row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(text(title.clone()).font(type_s14(600.0)).color(d.text));
            if is_broken {
                badge_row = badge_row.child(
                    row()
                        .px(8.0)
                        .py(2.0)
                        .radius(10.0)
                        .fill(d.error_bg)
                        .child(text(if en { "Broken" } else { "异常" }).font(type_t11(500.0)).color(d.error)),
                );
            } else if effective_def {
                badge_row = badge_row.child(
                    row()
                        .px(8.0)
                        .py(2.0)
                        .radius(10.0)
                        .fill(d.brand_primary)
                        .child(
                            text(if en { "Default for new tasks" } else { "新任务默认" })
                                .font(type_t11(500.0))
                                .color(d.inverted_fg),
                        ),
                );
            } else {
                badge_row = badge_row.child(
                    row()
                        .px(8.0)
                        .py(2.0)
                        .radius(10.0)
                        .border(0.5, d.border_l4)
                        .child(
                            text(if builtin {
                                if en { "Built-in" } else { "内置" }
                            } else if en {
                                "Custom"
                            } else {
                                "自定义"
                            })
                            .font(type_t11(500.0))
                            .color(d.tertiary),
                        ),
                );
            }
            badge_row = badge_row
                .child(spacer())
                .child(text(id.clone()).font(mono_style(11.0, 14.0)).color(d.tertiary));

            let mut top_main = col()
                .role("button")
                .label(if en { format!("Set default: {title}") } else { format!("设为默认：{title}") })
                .focusable(!is_broken)
                .w_full()
                .px(16.0)
                .pt(14.0)
                .pb(12.0)
                .gap(10.0)
                .child(badge_row)
                .child(
                    text(if desc.is_empty() {
                        crate::i18n::tr(&s.locale, "标准工具配置与运行规则", "Standard tool configuration and rules")
                            .to_string()
                    } else {
                        desc
                    })
                    .font(type_xs13(400.0))
                    .color(d.secondary)
                    .wrap(),
                );
            if let Some(err_msg) = &p.broken {
                top_main = top_main.child(
                    text(err_msg.clone())
                        .font(type_t11(400.0))
                        .color(d.error)
                        .wrap(),
                );
            }
            if !is_broken {
                top_main = top_main.hover_fill(d.hover).on_press(move |s: &mut State| {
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
            }

            let guide_lbl = crate::i18n::tr(&s.locale, "模式说明", "Guide");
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
                            .label(guide_lbl)
                            .focusable(true)
                            .h(28.0)
                            .px(8.0)
                            .radius(8.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(text(guide_lbl).font(type_xxs12(400.0)).color(d.tertiary))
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
                            .label(if en { "View config" } else { "查看配置" })
                            .focusable(true)
                            .w(28.0)
                            .h(28.0)
                            .radius(8.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(icon(&icons::EYE, 14.0).color(d.tertiary))
                            .on_press(move |s: &mut State| {
                                s.settings_ui.preset_yaml_dialog = Some(id_exp.clone());
                                if !s.settings_ui.preset_details.contains_key(&id_exp)
                                    && !s.settings_ui.preset_loading.contains(&id_exp)
                                {
                                    s.settings_ui.preset_loading.insert(id_exp.clone());
                                    s.send(Cmd::ReadAgentPreset {
                                        preset_id: id_exp.clone(),
                                    });
                                }
                            }),
                    ),
            );

            if expanded {
                let raw = if s.settings_ui.preset_loading.contains(id) {
                    crate::i18n::tr(&s.locale, "加载配置中…", "Loading config…").to_string()
                } else {
                    match s.settings_ui.preset_details.get(id) {
                        Some(Ok(content)) if !content.trim().is_empty() => content.clone(),
                        Some(Err(err)) => {
                            let prefix = if en {
                                format!("Failed to load preset config: {err}")
                            } else {
                                format!("读取预设配置失败：{err}")
                            };
                            if raw_desc.is_empty() {
                                prefix
                            } else {
                                format!("{prefix}\n\n{raw_desc}")
                            }
                        }
                        _ if !raw_desc.is_empty() => raw_desc.clone(),
                        _ => crate::i18n::tr(&s.locale, "暂无详细配置数据。", "No detailed config available.")
                            .to_string(),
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
                    "standard" => crate::i18n::tr(
                        &s.locale,
                        "内置标准模式，提供文件读写、终端命令与网页检索工具。",
                        "Built-in standard mode with file I/O, terminal, and web search tools.",
                    ),
                    "ptc" => crate::i18n::tr(
                        &s.locale,
                        "Programmatic Tool Calling，适合在隔离代码中批量组合调用工具。",
                        "Programmatic Tool Calling for composing batch tool calls in isolated code.",
                    ),
                    "minimal" => crate::i18n::tr(
                        &s.locale,
                        "精简上下文占用，适合纯代码问答与快速文件查看。",
                        "Minimal context footprint for quick Q&A and file inspection.",
                    ),
                    "cordis" => crate::i18n::tr(
                        &s.locale,
                        "创造模式，启用插件脚手架、预设创建与扩展开发工具。",
                        "Creator mode with plugin scaffolding, preset builder, and extension tools.",
                    ),
                    _ => crate::i18n::tr(
                        &s.locale,
                        "自定义模式配置，可在创建新会话时切换选用。",
                        "Custom preset configuration selectable when starting a new chat.",
                    ),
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
    let en = crate::i18n::is_en(&s.locale);
    let mut c = col().w_full().max_w(720.0).gap(12.0);
    c = c.child(
        row()
            .w_full()
            .center_y()
            .child(
                text(if en { "Agent presets" } else { "Agent 预设" })
                    .font(type_s16(600.0))
                    .color(d.text),
            )
            .child(spacer())
            .child(
                chip_btn(
                    "preset-how-to-use".into(),
                    if en { "How to use" } else { "怎么使用" }.into(),
                    false,
                    d,
                )
                .on_press(|s: &mut State| {
                    s.settings_ui.preset_guide_dialog = true;
                }),
            ),
    );
    c = c.child(
        text(if en {
            "Choose the Agent's tools and workflow. Use Standard mode for daily tasks, or Creator mode to extend DSH."
        } else {
            "选择 Agent 的工具和工作方式。日常任务用「标准模式」，扩展 DSH 的能力用「创造模式」。"
        })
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
        if matches!(item.id.as_str(), "standard" | "ptc" | "minimal" | "cordis") {
            if s.developer_tools || matches!(item.id.as_str(), "standard" | "cordis") {
                builtin_list.push(item.clone());
            }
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
                .child(
                    text(if en { "Built-in" } else { "内置" })
                        .font(type_xxs12(600.0))
                        .color(d.tertiary),
                )
                .child(render_preset_cards_grid(&builtin_list, true, selected_default, s, d)),
        );
    }

    let mut custom_sec = col()
        .w_full()
        .pt(10.0)
        .gap(10.0)
        .child(
            text(if en { "Custom" } else { "自定义" })
                .font(type_xxs12(600.0))
                .color(d.tertiary),
        );
    if !custom_list.is_empty() {
        custom_sec = custom_sec.child(render_preset_cards_grid(&custom_list, false, selected_default, s, d));
    }
    custom_sec = custom_sec.child(
        row()
            .key("preset-creator-draft")
            .role("button")
            .label(if en { "Ask Agent to create preset" } else { "让 Agent 帮我创建预设模式" })
            .focusable(true)
            .w_full()
            .h(44.0)
            .radius(16.0)
            .center()
            .border(1.0, d.border_l3)
            .hover_fill(d.hover)
            .child(
                text(if en {
                    "+ Ask Agent to create preset"
                } else {
                    "+ 让 Agent 帮我创建预设模式"
                })
                .font(type_s14(400.0))
                .color(d.secondary),
            )
            .on_press_tx(|s: &mut State, tx| {
                s.settings_open = false;
                let has_cordis = s.agent_presets.iter().any(|p| p.id == "cordis" && p.broken.is_none());
                if has_cordis {
                    s.staged_agent_preset = Some("cordis".to_string());
                }
                let cwd = s.current_cwd();
                let on_blank = s
                    .selected
                    .as_ref()
                    .is_some_and(|sid| s.sessions.iter().any(|x| &x.id == sid && x.blank));
                if s.selected.is_some() && !on_blank {
                    s.create_or_reuse_blank_session(cwd);
                } else if let Some(sid) = s.selected.clone()
                    && has_cordis
                {
                    s.send(Cmd::SelectAgentPreset {
                        session_id: sid,
                        preset: "cordis".to_string(),
                    });
                }
                let prompt = crate::i18n::tr(
                    &s.locale,
                    "请帮我创建一个新的自定义 Agent 预设模式：",
                    "Please help me create a new custom Agent preset: ",
                );
                s.input = text_edit_from(prompt);
                tx.focus("composer", false);
            }),
    );
    c = c.child(custom_sec);

    c.into()
}

// ── 设置主弹窗 (dsh-client-ui-settings-general SettingsPanel 1:1) ──

fn phone_settings_bar(title: &str, back: bool, d: Dsw) -> El {
    let mut bar = row().w_full().h(52.0).px(8.0).gap(4.0).center_y();
    if back {
        bar = bar.child(
            row()
                .key("settings-back")
                .role("button")
                .label("返回设置分节")
                .focusable(true)
                .w(36.0)
                .h(36.0)
                .radius(8.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CHEVRON_LEFT, 16.0).color(d.text))
                .on_press(|s: &mut State| {
                    s.settings_ui.phone_list = true;
                    s.settings_ui.open_menu = None;
                }),
        );
    } else {
        bar = bar.child(el().w(8.0));
    }
    bar.child(
        text(title.to_string())
            .font(type_s16(500.0))
            .color(d.text)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    )
    .child(
        row()
            .key("settings-close")
            .role("button")
            .label("关闭设置")
            .focusable(true)
            .w(36.0)
            .h(36.0)
            .radius(8.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CLOSE, 16.0).color(d.text))
            .on_press(|s: &mut State| {
                s.settings_ui.open_menu = None;
                s.settings_ui.phone_list = false;
                s.settings_open = false;
            }),
    )
}

/// 手机上的设置页贴着系统安全区。桌面弹窗四边留 24。
pub(crate) fn settings_page_pad(phone: bool, safe: [f32; 4]) -> [f32; 4] {
    if phone { [safe[0], safe[1], safe[2], safe[3]] } else { [24.0; 4] }
}

/// 这个按钮让跑 Node 的那台电脑打开 settings.json。手机上看不到那个编辑器。
pub(crate) fn show_settings_document_button(remote: bool, has_document: bool, loaded: bool) -> bool {
    !remote && (has_document || !loaded)
}

fn change_host_row(en: bool, d: Dsw) -> El {
    let label = if en { "Switch host" } else { "更换主机" };
    row()
        .key("settings-change-host")
        .role("button")
        .label(label)
        .focusable(true)
        .w_full()
        .h(48.0)
        .px(16.0)
        .center_y()
        .hover_fill(d.hover)
        .child(text(label).font(type_s14(500.0)).color(d.text))
        .on_press(|s: &mut State| {
            s.settings_ui.open_menu = None;
            s.settings_ui.phone_list = false;
            s.settings_open = false;
            s.sessions.clear();
            s.selected = None;
            s.session = crate::net::Session::Idle;
        })
}

/// 手机不把目录和内容并排。目录是一页，点进去才是这一节的内容。
pub(crate) fn settings_chrome(phone: bool, list: bool) -> &'static str {
    if !phone {
        "columns"
    } else if list {
        "section-list"
    } else {
        "section"
    }
}

pub(crate) fn settings_dialog(s: &State, layers: &mut Vec<El>, safe: [f32; 4]) {
    if !s.settings_open {
        return;
    }
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let phone = s.uses_phone_drawers();
    let mut modal_popups = Vec::new();

    let mut nav_items: Vec<(&str, &str, &str, &'static rune::Icon)> = Vec::new();
    nav_items.push((
        "account",
        "账号与余额",
        if en { "Account & balance" } else { "账号与余额" },
        &icons::USER,
    ));
    nav_items.extend([
        ("general", "通用设置", if en { "General" } else { "通用设置" }, &icons::SETTINGS_REGULAR),
        ("models", "模型", if en { "Models" } else { "模型" }, &icons::DATABASE),
        ("plugins", "内置插件", if en { "Built-in plugins" } else { "内置插件" }, &icons::SLIDERS_TWO),
        ("presets", "Agent 预设", if en { "Agent presets" } else { "Agent 预设" }, &icons::AGENT_PRESET),
    ]);

    let mut nav_list = col().w_full().gap(4.0);
    for (id, nav_key, disp_lbl, ic) in nav_items {
        let on = s.settings_nav == nav_key;
        let key_owned = nav_key.to_string();
        let item = row()
            .key(format!("snav-{id}"))
            .role("button")
            .label(disp_lbl)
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
            .child(text(disp_lbl).font(type_s14(400.0)).color(d.text).truncate())
            .on_press(move |s: &mut State| {
                s.settings_nav = key_owned.clone();
                s.settings_ui.phone_list = false;
                s.settings_ui.status_notice = None;
                s.settings_ui.open_menu = None;
                if key_owned == "内置插件" && !s.settings_ui.remote_form_loaded {
                    s.send(Cmd::FetchPluginTabsData);
                }
            });
        nav_list = nav_list.child(item);
    }

    let has_doc = s.settings_ui.snapshot.as_ref().is_some_and(|sn| sn.has_document);
    let show_doc = show_settings_document_button(
        cfg!(target_os = "android"),
        has_doc,
        s.settings_ui.snapshot.is_some(),
    );
    let mut right_header = row()
        .w_full()
        .h(54.0)
        .pt(20.0)
        .pr(14.0)
        .pb(8.0)
        .pl(10.0)
        .gap(8.0)
        .center_y()
        .fill(d.layer_2)
        .child(spacer());
    if show_doc {
        right_header = right_header.child(
            chip_btn(
                "set-open-doc".into(),
                if en { "Open config file" } else { "打开配置文件" }.into(),
                false,
                d,
            )
            .on_press(|s: &mut State| s.send(Cmd::OpenSettingsDocument)),
        );
    }
    right_header = right_header.child(
        row()
            .key("settings-close")
            .role("button")
            .label(if en { "Close settings" } else { "关闭设置" })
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

    let mut options_inner = col().w_full().px(if phone { 16.0 } else { 24.0 }).pb(24.0).gap(10.0);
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
                        .label(if en { "Dismiss notice" } else { "关闭提示" })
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

    let section_el: El = if phone && s.settings_ui.phone_list {
        el()
    } else {
        match s.settings_nav.as_str() {
        "账号与余额" => render_account_section(s, d),
        "模型" => render_models_section(s, d, &kit, &mut modal_popups),
        "内置插件" => render_plugins_settings_section(s, d, &kit, &mut modal_popups),
        "Agent 预设" => render_agent_presets_section(s, d),
        _ => render_general_section(s, d, &kit, &mut modal_popups),
        }
    };
    options_inner = options_inner.child(
        col()
            .key(format!("settings-sec-{}", s.settings_nav))
            .w_full()
            .child(section_el),
    );

    let pad = settings_page_pad(phone, safe);
    let modal_h = if phone {
        (s.window_height - pad[0] - pad[2]).max(360.0)
    } else if s.window_height > 0.0 {
        (s.window_height - 48.0).clamp(520.0, 800.0)
    } else {
        640.0
    };
    let top_sub_open = s.settings_ui.discover_picker_open
        || s.settings_ui.preset_guide_dialog
        || s.settings_ui.preset_yaml_dialog.is_some()
        || s.settings_ui.perm_danger_confirm
        || s.shortcuts_ui.open
        || s.settings_ui.custom_provider_open
        || s.dir_picker.open;
    let chrome = settings_chrome(phone, s.settings_ui.phone_list);
    let shell = if chrome == "columns" {
        let left_nav = col()
            .w(188.0)
            .h_full()
            .min_h(0.0)
            .pt(22.0)
            .px(12.0)
            .pb(16.0)
            .gap(18.0)
            .child(
                text(if en { "Settings" } else { "设置" })
                    .font(type_s16(500.0))
                    .color(d.text)
                    .px(12.0),
            )
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(nav_list),
            );
        let right_col = col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .clip_rounded(0.0)
            .child(right_header)
            .child(
                col()
                    .key("settings-scroll")
                    .label(if en { "Settings content" } else { "设置内容" })
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .clip_rounded(0.0)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(options_inner),
            );
        row().w_full().h(modal_h).min_h(0.0).child(left_nav).child(right_col)
    } else if chrome == "section-list" {
        let _desktop_body = options_inner;
        let mut page = col()
            .w_full()
            .h(modal_h)
            .min_h(0.0)
            .child(phone_settings_bar(if en { "Settings" } else { "设置" }, false, d))
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .px(8.0)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(nav_list),
            );
        if cfg!(target_os = "android") {
            page = page.child(change_host_row(en, d));
        }
        page
    } else {
        let _section_nav = nav_list;
        let mut page = col()
            .w_full()
            .h(modal_h)
            .min_h(0.0)
            .child(phone_settings_bar(&s.settings_nav, true, d));
        if show_doc {
            page = page.child(
                row()
                    .w_full()
                    .px(16.0)
                    .pb(8.0)
                    .child(
                        chip_btn(
                            "set-open-doc".into(),
                            if en { "Open config file" } else { "打开配置文件" }.into(),
                            false,
                            d,
                        )
                        .on_press(|s: &mut State| s.send(Cmd::OpenSettingsDocument)),
                    ),
            );
        }
        page = page.child(
            col()
                .key("settings-scroll")
                .label(if en { "Settings content" } else { "设置内容" })
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(options_inner),
        );
        if cfg!(target_os = "android") {
            page = page.child(change_host_row(en, d));
        }
        page
    };
    push_headless_modal_pad(
        "settings",
        if en { "Settings" } else { "设置" },
        if phone { s.window_width.max(320.0) } else { 800.0 },
        if phone { 0.0 } else { 28.0 },
        s.settings_ui.open_menu.is_none() && !top_sub_open,
        shell.into(),
        |s: &mut State| {
            s.settings_ui.open_menu = None;
            s.settings_open = false;
        },
        s.dark,
        pad,
        layers,
    );
    layers.extend(modal_popups);

    if s.settings_ui.discover_picker_open {
        let q = s.settings_ui.discover_picker_search.text.trim().to_lowercase();
        let filtered_ids: Vec<String> = s
            .settings_ui
            .discovered_models
            .iter()
            .filter(|dm| {
                let dm_name = dm.name.as_deref().unwrap_or(&dm.id);
                q.is_empty()
                    || dm.id.to_lowercase().contains(&q)
                    || dm_name.to_lowercase().contains(&q)
            })
            .map(|dm| dm.id.clone())
            .collect();
        let all_selected = !filtered_ids.is_empty()
            && filtered_ids
                .iter()
                .all(|id| s.settings_ui.discover_picker_selected.contains(id));
        let mut picker_list = col().w_full().gap(4.0);
        let mut match_count = 0usize;
        for dm in &s.settings_ui.discovered_models {
            let dm_id = dm.id.clone();
            let dm_name = dm.name.clone().unwrap_or_else(|| dm.id.clone());
            if !q.is_empty()
                && !dm_id.to_lowercase().contains(&q)
                && !dm_name.to_lowercase().contains(&q)
            {
                continue;
            }
            match_count += 1;
            let checked = s.settings_ui.discover_picker_selected.contains(&dm_id);
            let dm_id_t = dm_id.clone();
            let mut specs = Vec::new();
            if let Some(cw) = dm.context_window {
                specs.push(format_capacity_tokens(cw));
            }
            if !dm.input_modalities.is_empty() {
                specs.push(dm.input_modalities.join("+"));
            }
            picker_list = picker_list.child(
                row()
                    .key(format!("disc-pick-{dm_id}"))
                    .role("checkbox")
                    .label(dm_name.clone())
                    .checked(checked)
                    .focusable(true)
                    .w_full()
                    .px(10.0)
                    .py(7.0)
                    .gap(8.0)
                    .radius(10.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(Checkbox::new(checked).build(&kit).inert())
                    .child(text(dm_id).font(type_t11(400.0)).color(d.tertiary).truncate().grow(1.0).min_w(0.0))
                    .child(text(specs.join(" · ")).font(type_t11(400.0)).color(d.caption))
                    .on_press(move |s: &mut State| {
                        s.settings_ui.discover_keep_one_err = false;
                        if !s.settings_ui.discover_picker_selected.remove(&dm_id_t) {
                            s.settings_ui.discover_picker_selected.insert(dm_id_t.clone());
                        }
                    }),
            );
        }
        if match_count == 0 {
            picker_list = picker_list.child(
                text(if en { "No matching models." } else { "没有匹配的模型。" })
                    .font(type_xxs12(400.0))
                    .color(d.caption)
                    .px(10.0)
                    .py(12.0),
            );
        }
        let mut body = col()
            .w_full()
            .h(480.0)
            .min_h(0.0)
            .px(20.0)
            .py(18.0)
            .gap(10.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(if en { "Choose models" } else { "选择模型" })
                                    .font(type_s16(600.0))
                                    .color(d.text),
                            )
                            .child(
                                text(if en {
                                    "These are the models this provider has available. Checked models make up the list."
                                } else {
                                    "以下是模型提供商的可用模型，勾选的模型即为模型列表。"
                                })
                                .font(type_t11(400.0))
                                .color(d.secondary)
                                .wrap(),
                            ),
                    )
                    .child(
                        chip_btn(
                            "disc-pick-all".into(),
                            if all_selected {
                                if en { "Deselect all" } else { "取消全选" }
                            } else if en {
                                "Select all"
                            } else {
                                "全选"
                            }
                            .into(),
                            false,
                            d,
                        )
                        .on_press(move |s: &mut State| {
                            s.settings_ui.discover_keep_one_err = false;
                            if all_selected {
                                for id in &filtered_ids {
                                    s.settings_ui.discover_picker_selected.remove(id);
                                }
                            } else {
                                for id in &filtered_ids {
                                    s.settings_ui.discover_picker_selected.insert(id.clone());
                                }
                            }
                        }),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .h(34.0)
                    .px(10.0)
                    .gap(6.0)
                    .radius(10.0)
                    .clip_rounded(10.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.5, d.border_l4)
                    .child(icon(&icons::SEARCH, 13.0).color(d.tertiary))
                    .child(
                        text_input(&s.settings_ui.discover_picker_search, type_xs13(400.0))
                            .key("disc-pick-search")
                            .label(if en { "Search models" } else { "搜索模型" })
                            .single_line()
                            .color(d.text)
                            .placeholder(if en { "Search models" } else { "搜索模型" }, d.caption)
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.settings_ui.discover_picker_search),
                    ),
            )
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(picker_list),
            );
        if s.settings_ui.discover_keep_one_err {
            body = body.child(
                text(if en {
                    "Keep at least one model checked."
                } else {
                    "请至少保留一个勾选的模型。"
                })
                .font(type_t11(400.0))
                .color(d.error),
            );
        }
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .child(spacer())
                .child(
                    btn_md("disc-pick-cancel".into(), if en { "Cancel" } else { "取消" }, false, d)
                        .on_press(|s: &mut State| {
                            s.settings_ui.discover_keep_one_err = false;
                            s.settings_ui.discover_picker_open = false;
                        }),
                )
                .child(
                    btn_md(
                        "disc-pick-import".into(),
                        if en { "Update list" } else { "更新列表" },
                        true,
                        d,
                    )
                    .on_press(|s: &mut State| {
                        let picked = s.settings_ui.discover_picker_selected.clone();
                        let is_custom_new = s.settings_ui.discover_is_custom_new;
                        let target_non_empty = if is_custom_new {
                            !s.settings_ui.custom_models.is_empty()
                        } else {
                            !s.settings_ui.edit_models.is_empty()
                        };
                        if picked.is_empty() && (is_custom_new || target_non_empty) {
                            s.settings_ui.discover_keep_one_err = true;
                            return;
                        }
                        s.settings_ui.discover_keep_one_err = false;
                        let discovered_ids: HashSet<String> = s
                            .settings_ui
                            .discovered_models
                            .iter()
                            .map(|dm| dm.id.clone())
                            .collect();
                        let target = if is_custom_new {
                            &mut s.settings_ui.custom_models
                        } else {
                            s.settings_ui.edit_models_overridden = true;
                            s.settings_ui.edit_models_dirty = true;
                            &mut s.settings_ui.edit_models
                        };
                        target.retain(|m| {
                            let id = m.id.text.trim();
                            !discovered_ids.contains(id) || picked.contains(id)
                        });
                        let mut seen: HashSet<String> =
                            target.iter().map(|m| m.id.text.trim().to_string()).collect();
                        for dm in &s.settings_ui.discovered_models {
                            if picked.contains(&dm.id) && seen.insert(dm.id.clone()) {
                                let name = dm.name.clone().unwrap_or_else(|| dm.id.clone());
                                let cw = dm.context_window.map(format_capacity_tokens).unwrap_or_default();
                                let mt = dm.max_tokens.map(format_capacity_tokens).unwrap_or_default();
                                let img = dm.input_modalities.iter().any(|x| x == "image");
                                target.push(CustomModelDraft {
                                    id: text_edit_from(&dm.id),
                                    name: text_edit_from(&name),
                                    context_window: text_edit_from(&cw),
                                    max_tokens: text_edit_from(&mt),
                                    supports_text: true,
                                    supports_image: img,
                                    expanded: false,
                                    ..Default::default()
                                });
                            }
                        }
                        s.settings_ui.discover_picker_open = false;
                    }),
                ),
        );
        push_headless_modal(
            "discover-models-picker",
            if en { "Choose models" } else { "选择模型" },
            560.0,
            20.0,
            true,
            body.into(),
            |s: &mut State| {
                s.settings_ui.discover_keep_one_err = false;
                s.settings_ui.discover_picker_open = false;
            },
            s.dark,
            layers,
        );
    }

    if s.settings_ui.preset_guide_dialog {
        let t_idx = s.settings_ui.preset_guide_tab;
        let guide_txt = if t_idx == 1 {
            crate::i18n::tr(
                &s.locale,
                "自定义预设存放于用户配置目录下的 presets/*.yaml：\n- id: 唯一标识符\n- name / description: 展示名称与说明\n- tools: 启用或禁用的工具白名单\n- systemPrompt: 追加或覆盖的系统指令\n可点击下方「+ 让 Agent 帮我创建预设模式」直接生成。",
                "Custom presets live in presets/*.yaml:\n- id: unique identifier\n- name / description: display label and summary\n- tools: allowed/excluded tool names\n- systemPrompt: instructions appended or overridden\nUse \"+ Ask Agent to create preset\" below to generate one.",
            )
        } else {
            crate::i18n::tr(
                &s.locale,
                "Agent 预设决定了新会话的默认工具集与工作模式：\n- 标准模式：适合日常开发、文件编辑、终端与网页检索\n- PTC 模式：适合编程式批量组合调用工具\n- 极简模式：最小上下文占用，快速问答与代码阅读\n- 创造模式：启用插件扩展与自定义能力开发\n\n点击任意预设卡片即可设为新会话默认值。",
                "Agent presets control default tools and workflows for new chats:\n- Standard: everyday coding, file edits, terminal, web\n- PTC: programmatic batch tool composition\n- Minimal: small context footprint for fast Q&A\n- Creator: plugin scaffolding & self-extension\n\nClick any preset card to set it as the default.",
            )
        };
        let body = col()
            .w_full()
            .px(20.0)
            .py(18.0)
            .gap(12.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(text(if en { "How Agent presets work" } else { "Agent 预设使用说明" }).font(type_s16(600.0)).color(d.text))
                    .child(spacer())
                    .child(
                        btn_md("preset-guide-close".into(), if en { "Close" } else { "关闭" }, false, d)
                            .on_press(|s: &mut State| s.settings_ui.preset_guide_dialog = false),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .child(chip_btn("preset-guide-t0".into(), if en { "Usage" } else { "使用方式" }.into(), t_idx == 0, d).on_press(|s: &mut State| s.settings_ui.preset_guide_tab = 0))
                    .child(chip_btn("preset-guide-t1".into(), if en { "YAML spec" } else { "YAML 格式说明" }.into(), t_idx == 1, d).on_press(|s: &mut State| s.settings_ui.preset_guide_tab = 1)),
            )
            .child(text(guide_txt).font(type_xs13(400.0)).color(d.secondary).wrap());
        push_headless_modal(
            "preset-guide-modal",
            if en { "Preset guide" } else { "预设指南" },
            520.0,
            20.0,
            true,
            body.into(),
            |s: &mut State| s.settings_ui.preset_guide_dialog = false,
            s.dark,
            layers,
        );
    }

    if let Some(pid) = &s.settings_ui.preset_yaml_dialog {
        let raw = if s.settings_ui.preset_loading.contains(pid) {
            crate::i18n::tr(&s.locale, "加载配置中…", "Loading config…").to_string()
        } else {
            match s.settings_ui.preset_details.get(pid) {
                Some(Ok(content)) if !content.trim().is_empty() => content.clone(),
                Some(Err(err)) => format!("读取预设失败：{err}"),
                _ => crate::i18n::tr(&s.locale, "暂无 YAML 配置内容。", "No YAML config available.").to_string(),
            }
        };
        let copy_raw = raw.clone();
        let pid_title = pid.clone();
        let body = col()
            .w_full()
            .h(460.0)
            .min_h(0.0)
            .px(20.0)
            .py(18.0)
            .gap(10.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(text(format!("{pid_title}.yaml")).font(type_s16(600.0)).color(d.text))
                    .child(spacer())
                    .child(
                        chip_btn("preset-yaml-copy".into(), if en { "Copy YAML" } else { "复制 YAML" }.into(), false, d)
                            .on_press_tx(move |s: &mut State, tx| {
                                tx.copy(copy_raw.clone());
                                crate::show_toast(s, crate::i18n::tr(&s.locale, "已复制预设配置", "Copied preset YAML"));
                            }),
                    )
                    .child(
                        btn_md("preset-yaml-close".into(), if en { "Close" } else { "关闭" }, false, d)
                            .on_press(|s: &mut State| s.settings_ui.preset_yaml_dialog = None),
                    ),
            )
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .px(12.0)
                    .py(12.0)
                    .radius(12.0)
                    .fill(d.code_bg)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(text(raw).font(mono_style(12.0, 17.0)).color(d.secondary).wrap().selectable(true)),
            );
        push_headless_modal(
            "preset-yaml-modal",
            &format!("{pid}.yaml"),
            620.0,
            20.0,
            true,
            body.into(),
            |s: &mut State| s.settings_ui.preset_yaml_dialog = None,
            s.dark,
            layers,
        );
    }
}

// ── 快捷键弹窗 (dsh-client-ui-shortcuts 480×600 headless modal) ──

pub(crate) fn shortcuts_dialog(s: &State, layers: &mut Vec<El>) {
    if !s.shortcuts_ui.open {
        return;
    }
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let q = s.shortcuts_ui.search_edit.text.trim().to_lowercase();
    let modified_count = s.custom_shortcuts.len();

    let groups: [(&str, &[(Option<&str>, &str, &[&str])]); 4] = [
        (
            "",
            &[
                (Some("new_session"), if en { "New chat" } else { "新建会话" }, &["Ctrl", "N"]),
                (Some("focus_search"), if en { "Search chats" } else { "搜索会话" }, &["Ctrl", "K"]),
                (Some("find_in_chat"), if en { "Find in chat" } else { "会话内搜索" }, &["Ctrl", "F"]),
                (Some("rename_session"), if en { "Rename current chat" } else { "重命名当前会话" }, &["Ctrl", "Alt", "G"]),
                (Some("fork_session"), if en { "Branch current chat" } else { "分叉当前会话" }, &["Ctrl", "Alt", "F"]),
                (Some("archive_session"), if en { "Archive current chat" } else { "归档当前会话" }, &["Ctrl", "Shift", "A"]),
                (Some("toggle_sidebar"), if en { "Toggle left sidebar" } else { "切换左侧栏" }, &["Ctrl", "B"]),
                (Some("toggle_right_sidebar"), if en { "Toggle right sidebar" } else { "切换右侧栏" }, &["Ctrl", "Alt", "B"]),
                (Some("focus_guide"), if en { "Open Start panel" } else { "打开开始面板" }, &["Ctrl", "Shift", "G"]),
                (Some("open_explorer"), if en { "Open in file manager" } else { "在资源管理器打开" }, &["Ctrl", "Alt", "O"]),
                (Some("add_workspace"), if en { "Add workspace" } else { "添加工作区" }, &["Ctrl", "O"]),
                (Some("open_workspace_files"), if en { "Open workspace files" } else { "打开工作区文件" }, &["Ctrl", "P"]),
                (Some("new_terminal"), if en { "New terminal tab" } else { "新建终端标签" }, &["Ctrl", "`"]),
                (Some("new_browser"), if en { "New browser tab" } else { "新建浏览器标签" }, &["Ctrl", "T"]),
                (Some("split_right_pane"), if en { "Split right sidebar" } else { "分栏预览右侧栏" }, &["Ctrl", "\\"]),
                (Some("toggle_right_fullscreen"), if en { "Toggle right sidebar fullscreen" } else { "右侧栏全屏切换" }, &["Ctrl", "Alt", "Enter"]),
                (Some("close_right_tab"), if en { "Close right sidebar tab" } else { "关闭右侧栏标签" }, &["Ctrl", "W"]),
                (Some("refresh_right_tab"), if en { "Refresh right sidebar tab" } else { "刷新右侧栏标签" }, &["Ctrl", "R"]),
                (Some("toggle_settings"), if en { "Open settings" } else { "打开设置" }, &["Ctrl", ","]),
                (Some("open_shortcuts"), if en { "Open keyboard shortcuts" } else { "打开快捷键" }, &["Ctrl", "/"]),
            ],
        ),
        (
            if en { "Message input" } else { "消息输入" },
            &[
                (None, if en { "Send message" } else { "发送消息" }, &["Enter"]),
                (None, if en { "New line" } else { "换行" }, &["Shift", "Enter"]),
                (None, if en { "Alternate busy send mode" } else { "繁忙时另一发送模式" }, &["Ctrl", "Enter"]),
                (None, if en { "Stop generating (double-press)" } else { "停止当前生成（连按）" }, &["Esc", "Esc"]),
                (None, if en { "Recall input history" } else { "召回历史输入" }, &["↑", "↓"]),
            ],
        ),
        (
            if en { "Menus & popovers" } else { "菜单与弹层" },
            &[
                (None, if en { "Open commands / skills menu" } else { "触发命令 / 技能菜单" }, &["/"]),
                (None, if en { "Reference file / chat" } else { "触发文件 / 会话引用" }, &["@"]),
                (None, if en { "Navigate menu items" } else { "菜单项导航" }, &["↑", "↓"]),
                (None, if en { "Confirm completion" } else { "确认补全" }, &["Enter"]),
                (None, if en { "Close menu / dialog" } else { "关闭菜单 / 弹窗" }, &["Esc"]),
            ],
        ),
        (
            if en { "Approval bar" } else { "审批区域" },
            &[
                (None, if en { "Approve tool execution (when focused)" } else { "批准本次工具执行（审批区聚焦时）" }, &["Enter"]),
                (None, if en { "Deny current request (when focused)" } else { "拒绝当前请求（审批区聚焦时）" }, &["Esc"]),
            ],
        ),
    ];

    let mut header = row()
        .w_full()
        .pt(22.0)
        .pl(24.0)
        .pr(14.0)
        .gap(8.0)
        .center_y()
        .child(text(if en { "Keyboard shortcuts" } else { "快捷键" }).font(type_s16(500.0)).color(d.text));
    if modified_count > 0 {
        header = header.child(
            row()
                .h(20.0)
                .px(8.0)
                .radius(10.0)
                .center()
                .fill(d.blue_bg)
                .child(
                    text(if en {
                        format!("{modified_count} modified")
                    } else {
                        format!("{modified_count} 项已修改")
                    })
                    .font(type_t11(500.0))
                    .color(d.blue),
                ),
        );
    }
    header = header.child(spacer()).child(
        row()
            .key("shortcuts-close")
            .role("button")
            .label(if en { "Close shortcuts" } else { "关闭快捷键" })
            .focusable(true)
            .w(28.0)
            .h(28.0)
            .radius(14.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CLOSE, 14.0).color(d.text))
            .on_press(|s: &mut State| {
                s.shortcuts_ui.recording_id = None;
                s.shortcuts_ui.conflict_msg = None;
                s.shortcuts_ui.confirm_reset_all = false;
                s.shortcuts_ui.open = false;
            }),
    );

    let search_ph = if en { "Search shortcuts" } else { "搜索快捷键" };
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
                        .label(search_ph)
                        .single_line()
                        .color(d.text)
                        .placeholder(search_ph, d.caption)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(|s: &mut State| &mut s.shortcuts_ui.search_edit)
                        .on_input_change(|s: &mut State, _tx| {
                            s.shortcuts_ui.confirm_reset_all = false;
                        }),
                )
                .child(if !q.is_empty() {
                    row()
                        .key("shortcuts-search-clear")
                        .role("button")
                        .label(if en { "Clear search" } else { "清除搜索" })
                        .focusable(true)
                        .w(18.0)
                        .h(18.0)
                        .radius(9.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 10.0).color(d.secondary))
                        .on_press(|s: &mut State| {
                            s.shortcuts_ui.search_edit = TextEdit::default();
                            s.shortcuts_ui.confirm_reset_all = false;
                        })
                        .into()
                } else {
                    el().w(0.0).h(0.0).into()
                }),
        );

    let mut list = col().w_full().px(16.0).pb(16.0).gap(4.0);
    let mut total_hits = 0usize;
    let unbound_kw = if en { "unbound" } else { "未绑定" };
    for (g_title, entries) in groups {
        let mut matched: Vec<(Option<&str>, &str, Vec<String>, bool, bool)> = Vec::new();
        for (act_id, lbl, def_keys) in entries {
            let custom_val = act_id.and_then(|id| s.custom_shortcuts.get(id)).map(String::as_str);
            let is_modified = custom_val.is_some();
            let is_unbound = custom_val.is_some_and(|v| v.eq_ignore_ascii_case("NONE") || v.trim().is_empty());
            let keys: Vec<String> = match custom_val {
                Some(_) if is_unbound => Vec::new(),
                Some(v) => v.split('+').map(|p| p.trim().to_string()).collect(),
                None => def_keys.iter().map(|k| (*k).to_string()).collect(),
            };
            let key_hit = keys.iter().any(|k| k.to_lowercase().contains(&q))
                || (is_unbound && unbound_kw.contains(&q));
            if q.is_empty() || lbl.to_lowercase().contains(&q) || key_hit {
                matched.push((*act_id, *lbl, keys, is_modified, is_unbound));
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
        let en = crate::i18n::is_en(&s.locale);
        for (act_id, lbl, keys, is_modified, is_unbound) in matched {
            let is_rec = act_id.is_some_and(|id| s.shortcuts_ui.recording_id.as_deref() == Some(id));
            let caps: El = if is_rec {
                row()
                    .h(26.0)
                    .px(10.0)
                    .radius(10.0)
                    .center()
                    .fill(d.blue.alpha(0.16))
                    .border(0.8, d.blue)
                    .child(text(if en { "Press shortcut (Esc cancel, Backspace clear)" } else { "按下快捷键（Esc 取消，Backspace 清除）" }).font(type_xxs12(500.0)).color(d.blue))
                    .into()
            } else if is_unbound {
                row()
                    .h(26.0)
                    .px(10.0)
                    .radius(10.0)
                    .center()
                    .fill(d.module_platform)
                    .child(text(if en { "Unbound" } else { "未绑定" }).font(type_xxs12(400.0)).color(d.caption))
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
                let id_rec = id.to_string();
                let mut ctrls = row().gap(4.0).center_y();
                if is_modified {
                    let id_rst = id.to_string();
                    ctrls = ctrls.child(
                        row()
                            .key(format!("shortcut-reset-{id}"))
                            .role("button")
                            .label(if en { format!("Reset default: {lbl}") } else { format!("恢复默认：{lbl}") })
                            .focusable(true)
                            .w(22.0)
                            .h(22.0)
                            .radius(6.0)
                            .center()
                            .hover_fill(d.hover)
                            .help(if en { "Reset default" } else { "恢复默认" })
                            .child(icon(&icons::REFRESH, 11.0).color(d.tertiary))
                            .on_press(move |s: &mut State| {
                                s.custom_shortcuts.remove(&id_rst);
                                s.shortcuts_ui.conflict_msg = None;
                                if s.shortcuts_ui.recording_id.as_deref() == Some(id_rst.as_str()) {
                                    s.shortcuts_ui.recording_id = None;
                                }
                                crate::save_settings(s);
                            }),
                    );
                }
                if !is_unbound {
                    let id_rem = id.to_string();
                    ctrls = ctrls.child(
                        row()
                            .key(format!("shortcut-remove-{id}"))
                            .role("button")
                            .label(if en { format!("Unbind shortcut: {lbl}") } else { format!("移除快捷键：{lbl}") })
                            .focusable(true)
                            .w(22.0)
                            .h(22.0)
                            .radius(6.0)
                            .center()
                            .hover_fill(d.hover)
                            .help(if en { "Unbind" } else { "移除绑定" })
                            .child(icon(&icons::CLOSE, 10.0).color(d.tertiary))
                            .on_press(move |s: &mut State| {
                                s.custom_shortcuts.insert(id_rem.clone(), "NONE".to_string());
                                s.shortcuts_ui.conflict_msg = None;
                                if s.shortcuts_ui.recording_id.as_deref() == Some(id_rem.as_str()) {
                                    s.shortcuts_ui.recording_id = None;
                                }
                                crate::save_settings(s);
                            }),
                    );
                }
                ctrls = ctrls.child(
                    row()
                        .key(format!("shortcut-rec-{id}"))
                        .role("button")
                        .label(if en { format!("Customize shortcut: {lbl}") } else { format!("自定义快捷键：{lbl}") })
                        .focusable(true)
                        .radius(10.0)
                        .hover_fill(d.hover)
                        .child(caps)
                        .on_press(move |s: &mut State| {
                            s.shortcuts_ui.conflict_msg = None;
                            s.shortcuts_ui.confirm_reset_all = false;
                            s.shortcuts_ui.recording_id =
                                if s.shortcuts_ui.recording_id.as_deref() == Some(id_rec.as_str()) {
                                    None
                                } else {
                                    Some(id_rec.clone())
                                };
                        }),
                );
                ctrls.into()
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
    let en = crate::i18n::is_en(&s.locale);
    if total_hits == 0 {
        list = list.child(
            col()
                .w_full()
                .py(48.0)
                .center()
                .child(text(if en { "No matching shortcuts" } else { "没有匹配的快捷键" }).font(type_xs13(400.0)).color(d.tertiary)),
        );
    }

    let footer = if modified_count > 0 && s.shortcuts_ui.confirm_reset_all {
        row()
            .w_full()
            .min_h(52.0)
            .px(24.0)
            .gap(8.0)
            .center_y()
            .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
            .child(
                text(if en { "Reset all shortcuts?" } else { "确认恢复全部默认？" })
                    .font(type_xxs12(500.0))
                    .color(d.text),
            )
            .child(spacer())
            .child(
                row()
                    .key("shortcuts-reset-cancel")
                    .role("button")
                    .label(if en { "Cancel" } else { "取消" })
                    .focusable(true)
                    .h(28.0)
                    .px(10.0)
                    .radius(8.0)
                    .center()
                    .border(0.5, d.border_l3)
                    .hover_fill(d.hover)
                    .child(text(if en { "Cancel" } else { "取消" }).font(type_xxs12(400.0)).color(d.text))
                    .on_press(|s: &mut State| s.shortcuts_ui.confirm_reset_all = false),
            )
            .child(
                row()
                    .key("shortcuts-reset-confirm")
                    .role("button")
                    .label(if en { "Confirm" } else { "确认" })
                    .focusable(true)
                    .h(28.0)
                    .px(12.0)
                    .radius(8.0)
                    .center()
                    .fill(d.brand_primary)
                    .hover_fill(d.brand_primary_hover)
                    .child(text(if en { "Confirm" } else { "确认" }).font(type_xxs12(500.0)).color(d.inverted_fg))
                    .on_press(|s: &mut State| {
                        s.custom_shortcuts.clear();
                        s.shortcuts_ui.recording_id = None;
                        s.shortcuts_ui.conflict_msg = None;
                        s.shortcuts_ui.confirm_reset_all = false;
                        crate::save_settings(s);
                        let msg = crate::i18n::tr(&s.locale, "已恢复全部默认快捷键", "All shortcuts reset to defaults");
                        crate::show_toast(s, msg);
                    }),
            )
    } else {
        let reset_all_lbl = if en { "Reset all defaults" } else { "恢复全部默认" };
        let mut reset_btn = row()
            .key("shortcuts-reset-hint")
            .role("button")
            .label(reset_all_lbl)
            .focusable(modified_count > 0)
            .h(28.0)
            .px(8.0)
            .gap(6.0)
            .radius(8.0)
            .center_y()
            .child(icon(&icons::REFRESH, 12.0).color(if modified_count > 0 { d.secondary } else { d.dimmed }))
            .child(text(reset_all_lbl).font(type_xxs12(400.0)).color(if modified_count > 0 { d.secondary } else { d.dimmed }));
        if modified_count > 0 {
            reset_btn = reset_btn.hover_fill(d.hover).on_press(|s: &mut State| {
                s.shortcuts_ui.confirm_reset_all = true;
            });
        }
        row()
            .w_full()
            .min_h(52.0)
            .px(24.0)
            .center_y()
            .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l2)
            .child(reset_btn)
            .child(spacer())
            .child(
                text(if en { "Click a shortcut badge to record custom binding" } else { "点击键位可录制自定义快捷键" })
                    .font(type_xxs12(400.0))
                    .color(d.caption),
            )
    };

    let mut body = col()
        .w_full()
        .h(600.0)
        .min_h(0.0)
        .child(header)
        .child(search_bar);
    if let Some(msg) = &s.shortcuts_ui.conflict_msg {
        body = body.child(
            row()
                .w_full()
                .px(20.0)
                .pb(8.0)
                .child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(6.0)
                        .gap(6.0)
                        .radius(8.0)
                        .center_y()
                        .fill(d.error_bg)
                        .child(icon(&icons::WARNING_TRIANGLE, 12.0).color(d.error))
                        .child(text(msg.clone()).font(type_xxs12(400.0)).color(d.error).wrap().grow(1.0).min_w(0.0)),
                ),
        );
    }
    let body = body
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
        if en { "Keyboard shortcuts" } else { "快捷键" },
        480.0,
        24.0,
        true,
        body.into(),
        |s: &mut State| {
            s.shortcuts_ui.recording_id = None;
            s.shortcuts_ui.conflict_msg = None;
            s.shortcuts_ui.confirm_reset_all = false;
            s.shortcuts_ui.open = false;
        },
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
    let en = crate::i18n::is_en(&s.locale);

    let mut header = col()
        .w_full()
        .pt(18.0)
        .px(24.0)
        .pb(10.0)
        .gap(8.0)
        .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l3)
        .child(
            text(if en { "Choose workspace directory" } else { "选择工作区目录" })
                .font(type_s16(500.0))
                .color(d.text),
        );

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
                        .label(if en { "Directory path" } else { "输入目录路径" })
                        .single_line()
                        .color(d.text)
                        .placeholder(
                            if en { "Enter path and press Enter…" } else { "输入路径并回车前往…" },
                            d.caption,
                        )
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(|s: &mut State| &mut s.dir_picker.path_edit)
                        .on_input_key(|s: &mut State, ev: &rune::KeyEvent, _tx| {
                            if matches!(ev.key, rune::Key::Escape) {
                                s.dir_picker.editing_path = false;
                                return true;
                            }
                            false
                        })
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
                    chip_btn("dp-path-go".into(), if en { "Go" } else { "前往" }.into(), true, d).on_press(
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
            let norm_p = |s: &str| {
                s.trim_end_matches(['/', '\\'])
                    .replace('\\', "/")
                    .to_ascii_lowercase()
            };
            let home_norm = norm_p(&listing.home);
            let path_norm = norm_p(&listing.path);
            let under_home = !home_norm.is_empty()
                && (path_norm == home_norm
                    || path_norm
                        .strip_prefix(&home_norm)
                        .is_some_and(|rest| rest.starts_with('/')));
            let home_lbl = if en { "Home" } else { "主目录" };
            crumb_bar = crumb_bar.child(
                row()
                    .key("dp-home-btn")
                    .role("button")
                    .label(home_lbl)
                    .focusable(true)
                    .px(6.0)
                    .h(22.0)
                    .radius(6.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(text(home_lbl).font(type_xs13(500.0)).color(d.tertiary))
                    .on_press(move |s: &mut State| {
                        s.dir_picker.loading = true;
                        s.dir_picker.preview_children = None;
                        s.dir_picker.preview_loading = false;
                        s.send(Cmd::DirPickerList {
                            path: if home_p.is_empty() { None } else { Some(home_p.clone()) },
                        });
                    }),
            );
            for (ci, c) in listing.crumbs.iter().enumerate() {
                if c.hidden && !dp.show_hidden {
                    continue;
                }
                if under_home {
                    let cn = norm_p(&c.path);
                    if cn == home_norm
                        || home_norm
                            .strip_prefix(&cn)
                            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                    {
                        continue;
                    }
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
                                s.dir_picker.preview_loading = false;
                                s.send(Cmd::DirPickerList { path: Some(p_go.clone()) });
                            }),
                    );
            }
        }
        crumb_bar = crumb_bar.child(spacer()).child(
            row()
                .key("dp-edit-path")
                .role("button")
                .label(if en { "Edit path" } else { "编辑路径" })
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
        let parent_mkdir = if !dp.selected_path.is_empty() {
            dp.selected_path.clone()
        } else {
            dp.listing.as_ref().map(|l| l.path.clone()).unwrap_or_default()
        };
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
                                .label(if en { "New folder name" } else { "新文件夹名称" })
                                .single_line()
                                .color(d.text)
                                .placeholder(if en { "New folder name" } else { "新文件夹名称" }, d.caption)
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
                    chip_btn("dp-mkdir-confirm".into(), if en { "Create" } else { "创建" }.into(), true, d).on_press(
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
                .child(
                    text(crate::i18n::tr(&s.locale, "正在读取目录…", "Loading folder…"))
                        .font(type_xs13(400.0))
                        .color(d.tertiary),
                ),
        );
    } else if let Some(listing) = &dp.listing {
        let en = crate::i18n::is_en(&s.locale);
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
                            s.dir_picker.preview_loading = false;
                            s.send(Cmd::DirPickerList { path: Some(p_sel.clone()) });
                        } else {
                            s.dir_picker.selected_path = p_sel.clone();
                            s.dir_picker.preview_children = None;
                            s.dir_picker.preview_loading = true;
                            s.send(Cmd::DirPickerPreview { path: p_sel.clone() });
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
                    .child(
                        text(if en { "No subfolders in this directory" } else { "此目录没有子文件夹" })
                            .font(type_xs13(400.0))
                            .color(d.tertiary),
                    ),
            );
        }
        if listing.truncated {
            left_list = left_list.child(
                text(if en { "Too many entries; showing partial results" } else { "目录条目过多，仅显示部分结果" })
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
        if dp.preview_loading {
            right_list = right_list.child(
                col()
                    .w_full()
                    .py(36.0)
                    .center()
                    .child(
                        text(if en { "Loading preview…" } else { "正在加载子目录预览…" })
                            .font(type_t11(400.0))
                            .color(d.tertiary),
                    ),
            );
        } else if let Some((parent_p, child_entries)) = &dp.preview_children
            && parent_p == &dp.selected_path
        {
            let visible: Vec<&DirPickerEntry> = child_entries
                .iter()
                .filter(|e| dp.show_hidden || !e.hidden)
                .collect();
            if visible.is_empty() {
                right_list = right_list.child(
                    col()
                        .w_full()
                        .py(36.0)
                        .center()
                        .child(
                            text(if en { "No subfolders in this directory" } else { "此目录没有子文件夹" })
                                .font(type_xs13(400.0))
                                .color(d.tertiary),
                        ),
                );
            } else {
                for (ci, entry) in visible.into_iter().enumerate() {
                    let next_p = entry.path.clone();
                    right_list = right_list.child(
                        row()
                            .key(format!("dp-col2-row-{ci}"))
                            .role("button")
                            .label(entry.name.clone())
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
                                text(entry.name.clone())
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
                                s.dir_picker.preview_loading = false;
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
                    .child(
                        text(if en {
                            "Select a folder on the left to preview, click again to enter"
                        } else {
                            "选择左侧文件夹可预览子目录，再次点击进入"
                        })
                            .font(type_t11(400.0))
                            .color(d.tertiary),
                    ),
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

    let en = crate::i18n::is_en(&s.locale);
    let footer = row()
        .w_full()
        .px(24.0)
        .py(16.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l3)
        .child(
            btn_md(
                "dp-new-folder".into(),
                if en { "+ New folder" } else { "+ 新建文件夹" },
                false,
                d,
            )
            .on_press(|s: &mut State| {
                s.dir_picker.creating_folder = !s.dir_picker.creating_folder;
                let def_name = if crate::i18n::is_en(&s.locale) {
                    "Untitled folder"
                } else {
                    "未命名文件夹"
                };
                s.dir_picker.new_folder_edit = text_edit_from(def_name);
            }),
        )
        .child(
            row()
                .key("dp-toggle-hidden")
                .role("button")
                .label(if en { "Show hidden files" } else { "显示隐藏文件" })
                .focusable(true)
                .h(36.0)
                .px(10.0)
                .gap(5.0)
                .radius(10.0)
                .center_y()
                .fill(if dp.show_hidden { d.hover } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .child(icon(&icons::EYE, 14.0).color(if dp.show_hidden { d.blue } else { d.secondary }))
                .child(
                    text(if en { "Show hidden files" } else { "显示隐藏文件" })
                        .font(type_xs13(400.0))
                        .color(d.secondary),
                )
                .on_press(|s: &mut State| s.dir_picker.show_hidden = !s.dir_picker.show_hidden),
        )
        .child(
            row()
                .key("dp-native-fallback")
                .role("button")
                .label(if en { "System dialog" } else { "系统弹窗" })
                .focusable(true)
                .h(36.0)
                .px(10.0)
                .radius(10.0)
                .center_y()
                .hover_fill(d.hover)
                .child(
                    text(if en { "System dialog" } else { "系统弹窗" })
                        .font(type_xs13(400.0))
                        .color(d.tertiary),
                )
                .on_press_tx(move |s: &mut State, tx| {
                    let options = rune::FileDialogOptions {
                        title: if crate::i18n::is_en(&s.locale) {
                            "Choose workspace directory"
                        } else {
                            "选择工作区目录"
                        }
                        .into(),
                        ..Default::default()
                    };
                    tx.open_folder(options, move |s: &mut State, res, _| {
                        if let Ok(Some(path)) = res {
                            adopt_picked_workspace(s, target, path.display().to_string());
                        }
                    });
                }),
        )
        .child(spacer())
        .child(
            btn_md("dp-cancel".into(), if en { "Cancel" } else { "取消" }, false, d)
                .on_press(|s: &mut State| s.dir_picker.open = false),
        )
        .child(
            btn_md("dp-confirm-open".into(), if en { "Open" } else { "打开" }, true, d).on_press(
                move |s: &mut State| {
                    if cur_open.is_empty() {
                        return;
                    }
                    adopt_picked_workspace(s, target, cur_open.clone());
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
        if en { "Choose workspace directory" } else { "选择工作区目录" },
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

    #[test]
    fn serialize_custom_models_preserves_limits_and_modalities() {
        let rows = vec![
            CustomModelDraft {
                id: text_edit_from("gpt-4o"),
                name: text_edit_from("GPT 4o"),
                context_window: text_edit_from("128K"),
                max_tokens: text_edit_from("16K"),
                supports_image: true,
                ..Default::default()
            },
            CustomModelDraft {
                id: text_edit_from("text-only"),
                name: TextEdit::default(),
                context_window: TextEdit::default(),
                max_tokens: TextEdit::default(),
                supports_image: false,
                ..Default::default()
            },
        ];
        let val = serialize_custom_models(&rows);
        assert_eq!(val.len(), 2);
        assert_eq!(val[0]["id"], "gpt-4o");
        assert_eq!(val[0]["contextWindow"], 128_000);
        assert_eq!(val[0]["maxTokens"], 16_000);
        assert_eq!(val[0]["input"], json!(["text", "image"]));
        assert_eq!(val[1]["input"], json!(["text"]));
    }

    #[test]
    fn parse_capacity_tokens_supports_decimals_and_suffixes() {
        assert_eq!(parse_capacity_tokens("1.5M"), Some(1_500_000));
        assert_eq!(parse_capacity_tokens("128.5K"), Some(128_500));
        assert_eq!(parse_capacity_tokens("256k"), Some(256_000));
        assert_eq!(parse_capacity_tokens("131072"), Some(131_072));
        assert_eq!(parse_capacity_tokens("0"), None);
        assert_eq!(parse_capacity_tokens(""), None);
    }

    #[test]
    fn custom_model_draft_preserves_extra_compat_and_input_modalities() {
        let provider = json!({
            "models": [{
                "id": "k3.1-pro",
                "name": "Kimi K3.1 Pro",
                "contextWindow": 262144,
                "maxTokens": 32768,
                "inputModalities": ["text", "image"],
                "compat": {"supportsDeveloperRole": false},
                "reasoningEfforts": ["low", "high"],
                "cost": {"input": 1.2, "output": 4.8}
            }]
        });
        let drafts = drafts_from_provider_value(&provider);
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].input_key, "inputModalities");
        assert!(drafts[0].supports_text);
        assert!(drafts[0].supports_image);
        assert!(drafts[0].reasoning_enabled);

        let serialized = serialize_custom_models(&drafts);
        assert_eq!(serialized.len(), 1);
        assert_eq!(serialized[0]["id"], "k3.1-pro");
        assert_eq!(serialized[0]["compat"], json!({"supportsDeveloperRole": false}));
        assert_eq!(
            serialized[0]["reasoningEfforts"],
            json!({"low": "low", "high": "high"})
        );
        assert_eq!(serialized[0]["cost"], json!({"input": 1.2, "output": 4.8}));
        assert_eq!(serialized[0]["inputModalities"], json!(["text", "image"]));
        assert!(serialized[0].get("input").is_none());
    }

    #[test]
    fn reasoning_efforts_object_round_trip_and_image_stripping() {
        let provider = json!({
            "models": [{
                "id": "deepseek-reasoner",
                "input": ["text", "image"],
                "imagePixelBudget": 1048576,
                "imageMaxBytes": 4194304,
                "reasoningEfforts": {
                    "off": null,
                    "low": "minimal_effort",
                    "high": "high"
                }
            }]
        });
        let mut drafts = drafts_from_provider_value(&provider);
        assert_eq!(drafts.len(), 1);
        assert!(drafts[0].reasoning_enabled);
        assert_eq!(drafts[0].reasoning_entries.len(), 3);

        // Unchecking image strips DeepSeek image budget keys and removes "image" modality.
        drafts[0].supports_image = false;
        let out = serialize_custom_models(&drafts);
        assert_eq!(out[0]["input"], json!(["text"]));
        assert!(out[0].get("imagePixelBudget").is_none());
        assert!(out[0].get("imageMaxBytes").is_none());
        assert_eq!(
            out[0]["reasoningEfforts"],
            json!({"off": null, "low": "minimal_effort", "high": "high"})
        );

        // Turning reasoning off removes reasoningEfforts.
        drafts[0].reasoning_enabled = false;
        let out2 = serialize_custom_models(&drafts);
        assert!(out2[0].get("reasoningEfforts").is_none());
    }

    #[test]
    fn model_and_retry_validation_enforces_constraints() {
        let m_ok = CustomModelDraft {
            id: text_edit_from("m1"),
            reasoning_enabled: true,
            reasoning_entries: vec![("off".into(), TextEdit::default()), ("low".into(), text_edit_from("low"))],
            ..Default::default()
        };
        assert!(validate_model_rows(std::slice::from_ref(&m_ok), false, "zh").is_none());
        // Gemini rejects "off" and custom wire values.
        assert!(validate_model_rows(std::slice::from_ref(&m_ok), true, "zh").is_some());

        // Reasoning enabled with only "off" is rejected.
        let m_only_off = CustomModelDraft {
            id: text_edit_from("m2"),
            reasoning_enabled: true,
            reasoning_entries: vec![("off".into(), TextEdit::default())],
            ..Default::default()
        };
        assert!(validate_model_rows(&[m_only_off], false, "zh").is_some());

        // Duplicate model ID is rejected.
        assert!(validate_model_rows(&[m_ok.clone(), m_ok], false, "zh").is_some());

        let mut su = SettingsUiState::new();
        su.edit_retry_mode = "normal".into();
        su.edit_retry_initial_ms = text_edit_from("5000");
        su.edit_retry_max_ms = text_edit_from("1000");
        assert!(validate_retry_policy(&su, "zh").is_some());

        su.edit_retry_max_ms = text_edit_from("10000");
        su.edit_retry_jitter = text_edit_from("1.5");
        assert!(validate_retry_policy(&su, "zh").is_some());

        su.edit_retry_jitter = text_edit_from("0.2");
        assert!(validate_retry_policy(&su, "zh").is_none());
    }
}
