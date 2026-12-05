//! 全页视图：插件管理（@deepseek-ai/dsh-client-ui-plugin-manager 1:1）与
//! 自动化任务（@deepseek-ai/dsh-client-ui-schedule 1:1）。

use crate::net::{
    BundleInfoDto, BundleVersionsDto, Cmd, DesktopProfilePluginDto, MarketIndexSummaryDto,
    MarketSearchResultDto, PluginEntryDto, PluginInventorySnapshotDto, PluginRegistriesDto,
    ScheduleEntryDto, ScheduleHistoryPageDto, is_valid_credential_ref,
};
use crate::right_sidebar::text_edit_from;
use crate::settings_view::{btn_md, chip_btn, flat_divider_row, toggle_switch};
use crate::theme::{
    Dsw, dsw, dsw_kit, mono_style, type_s14, type_s16, type_s20, type_t11, type_xs13, type_xxs12,
};
use crate::{State, icons};
use rune::{Color, El, ScrollSpec, TextEdit, col, el, icon, row, spacer, text, text_input};
use rune_kit::{Dialog, Menu, MenuItem, Placement, Popover};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// 一次插件开关。`InFlight` 期间列表刷新不能改开关。
/// RPC 返回后变成 `Confirming`，只有序号更大的那次列表才能把它清掉。
/// 这样点下去的目标位置会一直保持到 host 应用完，不会被更早发出的列表拨回去。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TogglePending {
    InFlight { desired: bool },
    Confirming { desired: bool, after_seq: u64 },
}

impl TogglePending {
    pub(crate) fn desired(self) -> bool {
        match self {
            Self::InFlight { desired } | Self::Confirming { desired, .. } => desired,
        }
    }
}

pub(crate) fn settle_toggles(pending: &mut HashMap<String, TogglePending>, completed_seq: u64) {
    pending.retain(|_, state| !matches!(state, TogglePending::Confirming { after_seq, .. } if completed_seq > *after_seq));
}

pub(crate) fn mark_toggle_confirming(pending: &mut HashMap<String, TogglePending>, target: &str, fetch_seq: u64) {
    let Some(state) = pending.get_mut(target) else { return };
    let desired = state.desired();
    *state = TogglePending::Confirming { desired, after_seq: fetch_seq };
}

pub(crate) struct PluginsUiState {
    pub(crate) bundles: Option<Vec<BundleInfoDto>>,
    pub(crate) plugins: Vec<PluginEntryDto>,
    pub(crate) inventory: Option<PluginInventorySnapshotDto>,
    pub(crate) registries: Option<PluginRegistriesDto>,
    pub(crate) desktop_extra: Vec<DesktopProfilePluginDto>,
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
    pub(crate) install_registry_override: Option<String>,
    pub(crate) inspecting: bool,
    pub(crate) inspect_result: Option<Result<Value, String>>,
    pub(crate) installing: bool,
    pub(crate) install_req_id: String,
    pub(crate) install_result: Option<Result<Value, String>>,
    pub(crate) active_tab: String,
    pub(crate) notice: Option<Result<String, String>>,
    pub(crate) pending_bundles: HashMap<String, TogglePending>,
    pub(crate) pending_plugins: HashMap<String, TogglePending>,
    /// 已经发出的插件列表请求序号。一次只有一个在飞，完成的就是这个序号。
    pub(crate) plugins_fetch_seq: u64,
    pub(crate) updating_bundles: HashSet<String>,
    pub(crate) plugins_fetching: bool,
    pub(crate) plugins_fetch_queued: bool,
    pub(crate) bundle_details: HashMap<String, Result<Option<String>, String>>,
    pub(crate) bundle_detail_loading: HashSet<String>,
    pub(crate) bundle_versions: HashMap<String, Result<BundleVersionsDto, String>>,
    pub(crate) bundle_version_loading: HashSet<String>,
    pub(crate) add_menu_open: bool,
    pub(crate) detail_more_open: bool,
    /// 实验性插件的「更多」列表。官方这一页替换主列表，标题仍是「实验性插件」。
    pub(crate) more_list: bool,
    pub(crate) market_indexes: Vec<MarketIndexSummaryDto>,
    pub(crate) market_selected_url: Option<String>,
    pub(crate) market_search_edit: TextEdit,
    pub(crate) market_category: Option<String>,
    pub(crate) market_results: Option<Result<MarketSearchResultDto, String>>,
    pub(crate) market_loading: bool,
    pub(crate) market_sources_open: bool,
    pub(crate) market_new_url_edit: TextEdit,
    pub(crate) market_error: Option<String>,
}

impl Default for PluginsUiState {
    fn default() -> Self {
        Self {
            bundles: None,
            plugins: Vec::new(),
            inventory: None,
            registries: None,
            desktop_extra: Vec::new(),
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
            install_registry_override: None,
            inspecting: false,
            inspect_result: None,
            installing: false,
            install_req_id: String::new(),
            install_result: None,
            active_tab: "installed".to_string(),
            notice: None,
            pending_bundles: HashMap::new(),
            pending_plugins: HashMap::new(),
            plugins_fetch_seq: 0,
            updating_bundles: HashSet::new(),
            plugins_fetching: false,
            plugins_fetch_queued: false,
            bundle_details: HashMap::new(),
            bundle_detail_loading: HashSet::new(),
            bundle_versions: HashMap::new(),
            bundle_version_loading: HashSet::new(),
            add_menu_open: false,
            detail_more_open: false,
            more_list: false,
            market_indexes: Vec::new(),
            market_selected_url: None,
            market_search_edit: TextEdit::default(),
            market_category: None,
            market_results: None,
            market_loading: false,
            market_sources_open: false,
            market_new_url_edit: TextEdit::default(),
            market_error: None,
        }
    }
}

impl PluginsUiState {
    pub(crate) fn bundle_desired(&self, name: &str) -> Option<bool> {
        self.pending_bundles.get(name).copied().map(TogglePending::desired)
    }

    pub(crate) fn plugin_desired(&self, id: &str) -> Option<bool> {
        self.pending_plugins.get(id).copied().map(TogglePending::desired)
    }
}

/// 官方插件页不展示这些包。来源 `@deepseek-ai/dsh-official-bundles` 的 `HIDDEN_BUNDLES`。
const HIDDEN_PLUGIN_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-base",
    "@deepseek-ai/dsh-web-app",
    "@deepseek-ai/dsh-headless",
    "@deepseek-ai/dsh-sdk-app",
    "@deepseek-ai/dsh-acp-app",
    "@deepseek-ai/dsh-sdk-minimal",
    "@deepseek-ai/dsh-experimental-terminal-bundle",
    "@deepseek-ai/dsh-experimental-tool-worktree",
];

/// 主列表实验性插件的固定顺序。`MORE` 里的包默认不在主列表，启用后才出现，并且排在最后。
const EXTENSION_PLUGIN_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-experimental-voice-input-bundle",
    "@deepseek-ai/dsh-experimental-plugin-market-bundle",
    "@deepseek-ai/dsh-experimental-auto-review",
];

const MORE_PLUGIN_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-personalized-recommendations",
    "@deepseek-ai/dsh-experimental-inspector-profile",
    "@deepseek-ai/dsh-cua-bundle",
    "@deepseek-ai/dsh-experimental-cot-translation-bundle",
    "@deepseek-ai/dsh-experimental-session-search",
    "@deepseek-ai/dsh-experimental-session-titles-bundle",
    "@deepseek-ai/dsh-experimental-badge-skill-bundle",
    "@deepseek-ai/dsh-experimental-ralph-bundle",
    "@deepseek-ai/dsh-deepseek-chat-import",
    "@deepseek-ai/dsh-subagent-codex",
    "@deepseek-ai/dsh-subagent-claude-code",
];

const EXPERIMENTAL_PLUGIN_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-personalized-recommendations",
    "@deepseek-ai/dsh-cua-bundle",
    "@deepseek-ai/dsh-experimental-voice-input-bundle",
    "@deepseek-ai/dsh-experimental-auto-review",
    "@deepseek-ai/dsh-experimental-inspector-profile",
    "@deepseek-ai/dsh-experimental-forge-bundle",
    "@deepseek-ai/dsh-experimental-tool-worktree",
    "@deepseek-ai/dsh-experimental-cot-translation-bundle",
    "@deepseek-ai/dsh-experimental-session-search",
    "@deepseek-ai/dsh-experimental-session-titles-bundle",
    "@deepseek-ai/dsh-experimental-badge-skill-bundle",
    "@deepseek-ai/dsh-experimental-ralph-bundle",
    "@deepseek-ai/dsh-experimental-plugin-market-bundle",
    "@deepseek-ai/dsh-experimental-liveshare",
    "@deepseek-ai/dsh-deepseek-chat-import",
];

fn plugin_name_in(list: &[&str], name: &str) -> bool {
    list.iter().any(|item| *item == name)
}

fn is_hidden_plugin_bundle(name: &str) -> bool {
    plugin_name_in(HIDDEN_PLUGIN_BUNDLES, name)
}

fn is_official_plugin_bundle(name: &str) -> bool {
    name.starts_with("@deepseek-ai/")
}

fn is_experimental_plugin_bundle(name: &str) -> bool {
    plugin_name_in(EXPERIMENTAL_PLUGIN_BUNDLES, name)
}

/// 实验性列表的排序。扩展包在前，更多列表里的包在后，其余夹在中间。
fn official_plugin_rank(name: &str) -> (u8, usize) {
    if let Some(index) = EXTENSION_PLUGIN_BUNDLES.iter().position(|item| *item == name) {
        return (0, index);
    }
    if let Some(index) = MORE_PLUGIN_BUNDLES.iter().position(|item| *item == name) {
        return (2, index);
    }
    (1, 0)
}

/// 更多列表里的包，只有已经启用（或开关还在飞）时才留在主列表。
fn official_plugin_on_main(bundle: &BundleInfoDto, desired: Option<bool>) -> bool {
    if is_hidden_plugin_bundle(&bundle.name) || !is_official_plugin_bundle(&bundle.name) {
        return false;
    }
    let enabled = desired.unwrap_or(bundle.enabled);
    !plugin_name_in(MORE_PLUGIN_BUNDLES, &bundle.name) || enabled || desired.is_some()
}

pub(crate) fn local_timezone_fallback() -> String {
    if let Ok(tz) = std::env::var("TZ")
        && !tz.trim().is_empty()
    {
        return tz.trim().to_string();
    }
    if let Ok(off) = time::UtcOffset::current_local_offset() {
        let secs = off.whole_seconds();
        return match secs {
            0 => "UTC".to_string(),
            28_800 => "Asia/Shanghai".to_string(),
            32_400 => "Asia/Tokyo".to_string(),
            -18_000 => "America/New_York".to_string(),
            -28_800 => "America/Los_Angeles".to_string(),
            3_600 => "Europe/Berlin".to_string(),
            _ => "Asia/Shanghai".to_string(),
        };
    }
    "Asia/Shanghai".to_string()
}

pub(crate) struct ScheduleUiState {
    pub(crate) items: Option<Vec<ScheduleEntryDto>>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) search_edit: TextEdit,
    pub(crate) status_filter: String,
    pub(crate) selected_id: Option<String>,
    pub(crate) detail_dismissed: bool,
    pub(crate) detail_tab: String,
    pub(crate) editing: bool,
    pub(crate) edit_title: TextEdit,
    pub(crate) edit_prompt: TextEdit,
    pub(crate) edit_kind: String,
    pub(crate) edit_arg_edit: TextEdit,
    pub(crate) edit_weekdays: Vec<u8>,
    pub(crate) edit_tz_edit: TextEdit,
    pub(crate) edit_saving: bool,
    pub(crate) edit_error: Option<String>,
    pub(crate) delete_confirm_id: Option<String>,
    pub(crate) history: HashMap<String, ScheduleHistoryPageDto>,
    pub(crate) history_loading: HashSet<String>,
    pub(crate) history_errors: HashMap<String, String>,
    pub(crate) expanded_delivery_ids: HashSet<String>,
    pub(crate) notice: Option<Result<String, String>>,
    pub(crate) create_menu_open: bool,
    pub(crate) more_menu_open: bool,
    pub(crate) clear_ended_confirm: bool,
}

impl Default for ScheduleUiState {
    fn default() -> Self {
        Self {
            items: None,
            loading: false,
            error: None,
            search_edit: TextEdit::default(),
            status_filter: "active".to_string(),
            selected_id: None,
            detail_dismissed: false,
            detail_tab: "rule".to_string(),
            editing: false,
            edit_title: TextEdit::default(),
            edit_prompt: TextEdit::default(),
            edit_kind: "every".to_string(),
            edit_weekdays: vec![1, 3, 5],
            edit_arg_edit: TextEdit::default(),
            edit_tz_edit: text_edit_from(&local_timezone_fallback()),
            edit_saving: false,
            edit_error: None,
            delete_confirm_id: None,
            history: HashMap::new(),
            history_loading: HashSet::new(),
            history_errors: HashMap::new(),
            expanded_delivery_ids: HashSet::new(),
            notice: None,
            create_menu_open: false,
            more_menu_open: false,
            clear_ended_confirm: false,
        }
    }
}

impl State {
    pub(crate) fn request_plugins_refresh(&mut self) {
        if self.plugins_ui.plugins_fetching {
            self.plugins_ui.plugins_fetch_queued = true;
        } else {
            self.plugins_ui.plugins_fetching = true;
            self.plugins_ui.plugins_fetch_seq = self.plugins_ui.plugins_fetch_seq.wrapping_add(1);
            self.send(Cmd::FetchPluginsAll);
        }
    }

    pub(crate) fn start_plugin_install(&mut self, approved_builds: Option<Vec<String>>) {
        let spec = self.plugins_ui.install_spec_edit.text.trim().to_string();
        if spec.is_empty() {
            return;
        }
        if approved_builds.is_none()
            && let Some(name) = self
                .plugins_ui
                .bundles
                .as_ref()
                .and_then(|bundles| shipped_bundle_to_enable(bundles, &spec))
                .map(str::to_string)
        {
            self.plugins_ui
                .pending_bundles
                .insert(name.clone(), TogglePending::InFlight { desired: true });
            self.send(Cmd::SetBundleEnabled { name, enabled: true });
            self.plugins_ui.installing = false;
            self.plugins_ui.install_open = false;
            return;
        }
        let spec = if approved_builds.is_none() {
            self.plugins_ui
                .bundles
                .as_ref()
                .map(|bundles| install_spec_for_request(bundles, &spec))
                .unwrap_or(spec)
        } else {
            spec
        };
        let reg = active_registry_override(&self.plugins_ui);
        let req_id = uuid::Uuid::new_v4().to_string();
        self.plugins_ui.installing = true;
        self.plugins_ui.install_req_id = req_id.clone();
        self.plugins_ui.install_result = None;
        self.send(Cmd::InstallPluginBundle {
            spec,
            registry: reg,
            request_id: req_id,
            approved_builds,
        });
    }

    pub(crate) fn open_plugins_page(&mut self) {
        self.dismiss_phone_drawer();
        self.view_plugins = true;
        self.view_schedules = false;
        self.plugins_ui.notice = None;
        self.plugins_ui.selected_official = None;
        self.plugins_ui.selected_bundle = None;
        self.plugins_ui.loading = self.plugins_ui.bundles.is_none();
        self.request_plugins_refresh();
        if self.settings_ui.snapshot.is_none() {
            self.send(Cmd::FetchSettings);
        }
    }

    pub(crate) fn open_schedules_page(&mut self) {
        self.dismiss_phone_drawer();
        self.view_schedules = true;
        self.view_plugins = false;
        self.schedule_ui.notice = None;
        self.schedule_ui.detail_dismissed = false;
        self.schedule_ui.loading = self.schedule_ui.items.is_none();
        self.send(Cmd::FetchSchedules);
    }

    pub(crate) fn begin_edit_schedule(&mut self, item: &ScheduleEntryDto) {
        self.schedule_ui.editing = true;
        self.schedule_ui.edit_saving = false;
        self.schedule_ui.edit_error = None;
        self.schedule_ui.edit_title = text_edit_from(&item.title);
        self.schedule_ui.edit_prompt = text_edit_from(&item.prompt);
        let k = match item.kind.as_str() {
            "every" | "daily" | "weekly" | "cron" | "rrule" | "at" => item.kind.as_str(),
            _ => "every",
        };
        self.schedule_ui.edit_kind = k.to_string();
        self.schedule_ui.edit_weekdays = if item.weekdays.is_empty() {
            vec![1, 3, 5]
        } else {
            item.weekdays
                .iter()
                .map(|d| if *d == 0 { 7 } else { *d })
                .collect()
        };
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
                if item.time.is_empty() {
                    "09:00".to_string()
                } else {
                    item.time.clone()
                }
            }
            "cron" => item.expression.clone(),
            "rrule" => item.rrule.clone(),
            "at" => item.scheduled_at.clone(),
            _ => String::new(),
        };
        self.schedule_ui.edit_arg_edit = text_edit_from(&arg);
        let tz_str = if item.time_zone.is_empty() {
            local_timezone_fallback()
        } else {
            item.time_zone.clone()
        };
        self.schedule_ui.edit_tz_edit = text_edit_from(&tz_str);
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
        _ => p.install_registry_override.clone().filter(|s| !s.trim().is_empty()),
    }
}

/// 注册表包名。`@scope/name`、`@scope/name@version`、`name`、`name@version` 都能拆。
/// 路径、git、tarball 带 `:` 或相对路径，返回 None，安装请求原样交给 host。
pub(crate) fn registry_package_name(spec: &str) -> Option<&str> {
    let spec = spec.trim();
    if spec.is_empty()
        || spec.contains(':')
        || spec.starts_with('.')
        || spec.starts_with('/')
        || spec.starts_with('\\')
    {
        return None;
    }
    if let Some(rest) = spec.strip_prefix('@') {
        let slash = rest.find('/')?;
        let after = &rest[slash + 1..];
        let name_end = after.find('@').map(|at| 1 + slash + 1 + at).unwrap_or(spec.len());
        return Some(&spec[..name_end]);
    }
    Some(spec.split_once('@').map(|(name, _)| name).unwrap_or(spec))
}

fn registry_spec_version<'a>(spec: &'a str, name: &str) -> Option<&'a str> {
    spec.trim().get(name.len()..)?.strip_prefix('@').filter(|v| !v.is_empty())
}

/// 安装包里已经有这份插件时，启用它，而不是 `pnpm add` 包名。
/// 不带版本，或版本正好是安装包里的版本，才走这条路。用户写了别的版本就仍然交给 host 安装。
pub(crate) fn shipped_bundle_to_enable<'a>(bundles: &'a [BundleInfoDto], spec: &str) -> Option<&'a str> {
    let name = registry_package_name(spec)?;
    let asked = registry_spec_version(spec, name);
    let bundle = bundles.iter().find(|b| b.name == name)?;
    if bundle.availability.as_deref() != Some("installation") {
        return None;
    }
    if asked.is_some() && bundle.version.as_deref() != asked {
        return None;
    }
    Some(bundle.name.as_str())
}

/// 目录里的按需插件有精确 spec（`name@版本` 或 `link:`）。用户只填了包名时用那条，避免 registry 的 latest 落到不兼容的旧版本。
pub(crate) fn install_spec_for_request(bundles: &[BundleInfoDto], spec: &str) -> String {
    let spec = spec.trim();
    if registry_package_name(spec) == Some(spec)
        && let Some(bundle) = bundles.iter().find(|b| b.name == spec)
        && let Some(target) = bundle.install_target.as_deref().filter(|t| !t.is_empty())
    {
        return target.to_string();
    }
    spec.to_string()
}

fn incompatible_install_text(items: &[Value], en: bool) -> Option<String> {
    let mut lines = Vec::new();
    for item in items {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let version = item.get("version").and_then(Value::as_str).unwrap_or("");
        let runtime = item.get("runtimeVersion").and_then(Value::as_str).unwrap_or("");
        let requirements = item.get("requirements").map(|v| v.to_string()).unwrap_or_default();
        let plugin = if version.is_empty() { name.to_string() } else { format!("{name}@{version}") };
        if en {
            lines.push(format!(
                "{plugin} is incompatible with DSH {runtime} (requires {requirements}). Running it may cause crashes or data loss."
            ));
        } else {
            lines.push(format!(
                "{plugin} 与 DSH {runtime} 不兼容（要求 {requirements}）。运行它可能导致崩溃或数据丢失。"
            ));
        }
    }
    if lines.is_empty() { None } else { Some(lines.join("\n")) }
}

fn install_code_text(code: &str, en: bool) -> String {
    match code {
        "already-installed" => if en { "This plugin is already installed in the active profile." } else { "这个插件已经装在当前配置里。" },
        "not-bundle" => if en { "This package does not declare a plugin bundle." } else { "这个包没有插件清单，不能当插件安装。" },
        "invalid-spec" => if en { "The plugin address is invalid." } else { "插件地址无效。" },
        "incompatible-version" => if en { "This plugin is incompatible with the running DSH version." } else { "这个插件与当前 DSH 版本不兼容。" },
        "unsupported-platform" => if en { "This plugin does not support this operating system." } else { "此插件不支持当前操作系统。" },
        "ambiguous-install" => if en { "The install changed more than one package." } else { "这次安装改动了不止一个包。" },
        "unexpected-package" => if en { "The source installed a different package or version, so the install was undone." } else { "安装到的包或版本和请求的不一样，已撤销。" },
        "operation-error" => if en { "The Host reported an error." } else { "Host 报告了一个错误。" },
        _ => if en { "Install failed." } else { "安装失败。" },
    }
    .to_string()
}

/// `installBundle` 失败时 `error.diagnostic` 经常是空的，真正的原因在 `error.incompatible` 或 `packageResult.output`。
pub(crate) fn install_result_message(v: &Value, en: bool) -> String {
    let status = v.get("application").and_then(Value::as_str).unwrap_or("applied");
    if status == "failed" {
        if let Some(text) = v
            .get("error")
            .and_then(|e| e.get("incompatible"))
            .and_then(Value::as_array)
            .and_then(|items| incompatible_install_text(items, en))
        {
            return text;
        }
        let diagnostic = v
            .get("error")
            .and_then(|e| e.get("diagnostic"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if !diagnostic.is_empty() {
            return diagnostic.to_string();
        }
        let output = v
            .get("packageResult")
            .and_then(|p| p.get("output"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if !output.is_empty() {
            return output.lines().map(str::trim).filter(|l| !l.is_empty()).take(6).collect::<Vec<_>>().join("\n");
        }
        let code = v.get("error").and_then(|e| e.get("code")).and_then(Value::as_str).unwrap_or("");
        return install_code_text(code, en);
    }
    if status == "cancelled" {
        return if en { "Installation cancelled.".into() } else { "已取消安装。".into() };
    }
    if status == "restart-required" {
        return if en { "Installed. It takes effect on the next launch.".into() } else { "已安装，下次启动后生效。".into() };
    }
    let name = v.get("bundle").and_then(Value::as_str).unwrap_or("");
    let ver = v.get("version").and_then(Value::as_str).unwrap_or("");
    if name.is_empty() {
        if en { "Installed.".into() } else { "已安装。".into() }
    } else if ver.is_empty() {
        if en { format!("Installed {name}") } else { format!("已安装 {name}") }
    } else if en {
        format!("Installed {name} {ver}")
    } else {
        format!("已安装 {name} {ver}")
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

#[allow(clippy::too_many_arguments)]
fn form_input_box_ex(
    key_s: &str,
    aria: &str,
    edit: &TextEdit,
    placeholder: &str,
    secure: bool,
    reset_info: Option<(&str, &str, Option<u64>, bool)>,
    en_locale: &str,
    field_slot: u8,
    d: Dsw,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
) -> El {
    let en = crate::i18n::is_en(en_locale);
    let mut inp = text_input(edit, type_xs13(400.0))
        .key(key_s.to_string())
        .label(aria.to_string())
        .single_line()
        .color(d.text)
        .placeholder(placeholder, d.caption)
        .grow(1.0)
        .min_w(0.0)
        .on_edit(on_edit);
    if secure {
        inp = inp.secure();
    }
    let box_el = row()
        .w(240.0)
        .h(34.0)
        .px(10.0)
        .radius(10.0)
        .center_y()
        .fill(d.layer_1)
        .border(0.5, d.border_l3)
        .child(inp);
    if let Some((ns, key, rev, writable)) = reset_info {
        let ns_o = ns.to_string();
        let key_o = key.to_string();
        let mut wrap = row()
            .gap(6.0)
            .center_y()
            .child(
                row()
                    .h(20.0)
                    .px(6.0)
                    .radius(6.0)
                    .center()
                    .fill(d.blue_bg)
                    .child(
                        text(if en { "Overridden" } else { "已自定义" })
                            .font(type_t11(500.0))
                            .color(d.blue),
                    ),
            )
            .child(box_el);
        if writable {
            wrap = wrap.child(
                row()
                    .key(format!("{key_s}-reset"))
                    .role("button")
                    .label(if en { "Reset field" } else { "重置该项" })
                    .focusable(true)
                    .w(24.0)
                    .h(24.0)
                    .radius(6.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::CLOSE, 11.0).color(d.secondary))
                    .on_press(move |s: &mut State| {
                        if field_slot == 1 {
                            s.plugins_ui.official_f1_edit = TextEdit::default();
                        } else if field_slot == 2 {
                            s.plugins_ui.official_f2_edit = TextEdit::default();
                        }
                        s.send(Cmd::MutateSettings {
                            ns: ns_o.clone(),
                            ops: json!([{"op": "unset", "path": [key_o.clone()]}]),
                            expected_revision: rev,
                        });
                    }),
            );
        }
        return wrap.into();
    }
    box_el.into()
}

fn render_official_detail(s: &State, id: &str, d: Dsw) -> El {
    let en = crate::i18n::is_en(&s.locale);
    let mut c = col().w_full().gap(16.0);

    // 面包屑返回
    c = c.child(
        row()
            .w_full()
            .child(
                row()
                    .key("plug-back-list")
                    .role("button")
                    .label(if en { "Back to plugins" } else { "返回插件" })
                    .focusable(true)
                    .h(30.0)
                    .px(10.0)
                    .gap(5.0)
                    .radius(8.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(icon(&icons::ARROW_LEFT, 13.0).color(d.secondary))
                    .child(
                        text(if en { "Plugins" } else { "插件" })
                            .font(type_xs13(500.0))
                            .color(d.secondary),
                    )
                    .on_press(|s: &mut State| {
                        s.plugins_ui.selected_official = None;
                        s.plugins_ui.notice = None;
                    }),
            ),
    );

    let shell_ns = resolve_shell_ns(s);
    let (icon_ref, title, desc, ns_for_rev): (&'static rune::Icon, &str, &str, &str) = match id {
        "shell" => (
            &icons::TERMINAL,
            if en { "Shell" } else { "终端" },
            if en {
                "Limit how long each command may run and how much it may output."
            } else {
                "限制每条命令最多能跑多久、最多输出多少内容。"
            },
            shell_ns,
        ),
        "agent-loop" => (
            &icons::PLUGIN_PINWHEEL,
            if en { "Agent loop" } else { "Agent 循环" },
            if en {
                "Control how the Agent dispatches tool calls."
            } else {
                "控制 Agent 派发工具调用的方式。"
            },
            "agent-loop",
        ),
        "subagent" => (
            &icons::AGENT_PRESET,
            if en { "Subagent" } else { "子智能体" },
            if en {
                "Set Subagent recursion depth, count, and models."
            } else {
                "设置子智能体的递归层级、数量和模型。"
            },
            "subagent",
        ),
        _ => (
            &icons::GLOBE,
            if en { "Web search and fetch" } else { "网页搜索与获取" },
            if en {
                "Choose the providers web search and web fetch use."
            } else {
                "选择网页搜索与网页获取使用的提供方。"
            },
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
                    .radius(12.0)
                    .center()
                    .border(0.5, d.border_l3)
                    .child(icon(icon_ref, 22.0).color(d.secondary)),
            )
            .child(
                col()
                    .gap(4.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(title).font(type_s20(500.0)).color(d.text))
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
    let user_obj = s
        .settings_ui
        .snapshot
        .as_ref()
        .and_then(|sn| sn.namespaces.get(ns_for_rev))
        .and_then(|n| n.user.as_ref());
    let is_ov = |key: &str| user_obj.and_then(|u| u.get(key)).is_some_and(|v| !v.is_null());
    let ov_info = |key: &'static str| is_ov(key).then_some((ns_for_rev, key, rev, writable));
    let default_ph = if en { "Default" } else { "默认" };

    let mut fields = col().w_full().pt(4.0);
    match id {
        "shell" => {
            let timeout_lbl = if en { "Command timeout (ms)" } else { "命令超时（毫秒）" };
            let max_out_lbl = if en { "Max output bytes" } else { "最大输出字节数" };
            fields = fields
                .child(flat_divider_row(
                    timeout_lbl,
                    Some(if en {
                        "Maximum duration a single command may run before termination. Leave empty for default."
                    } else {
                        "单条命令允许运行多久，超时即终止。留空使用默认值。"
                    }),
                    form_input_box_ex(
                        "plug-off-f1",
                        timeout_lbl,
                        &s.plugins_ui.official_f1_edit,
                        default_ph,
                        false,
                        ov_info("timeoutMs"),
                        &s.locale,
                        1,
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f1_edit,
                    ),
                    true,
                    d,
                ))
                .child(flat_divider_row(
                    max_out_lbl,
                    Some(if en {
                        "Maximum bytes captured per command output. Leave empty for default."
                    } else {
                        "单条命令捕获输出的最大字节数。留空使用默认值。"
                    }),
                    form_input_box_ex(
                        "plug-off-f2",
                        max_out_lbl,
                        &s.plugins_ui.official_f2_edit,
                        default_ph,
                        false,
                        ov_info("maxOutputBytes"),
                        &s.locale,
                        2,
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f2_edit,
                    ),
                    false,
                    d,
                ));
        }
        "agent-loop" => {
            let par_lbl = if en { "Max parallel tool calls" } else { "并行工具调用数" };
            fields = fields.child(flat_divider_row(
                par_lbl,
                Some(if en {
                    "Maximum parallelizable calls running concurrently per step. Leave empty for default."
                } else {
                    "同一步内最多同时运行多少个可并行的调用。留空使用默认值。"
                }),
                form_input_box_ex(
                    "plug-off-f1",
                    par_lbl,
                    &s.plugins_ui.official_f1_edit,
                    default_ph,
                    false,
                    ov_info("maxParallelToolCalls"),
                    &s.locale,
                    1,
                    d,
                    |s: &mut State| &mut s.plugins_ui.official_f1_edit,
                ),
                false,
                d,
            ));
        }
        "subagent" => {
            let sub_model_lbl = if en {
                "Allow Agent to select models for subagents"
            } else {
                "允许 Agent 为子智能体选择模型"
            };
            let mut sub_model_sw = toggle_switch(
                "plug-off-sub-model-toggle",
                sub_model_lbl,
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
                    text(if en { "Model selection" } else { "模型选择" })
                        .font(type_s14(500.0))
                        .color(d.text),
                )
                .child(flat_divider_row(
                    sub_model_lbl,
                    Some(if en {
                        "When enabled, the Agent may choose provider, model, and reasoning effort for each subagent from allowed models below. New chats only."
                    } else {
                        "开启后，Agent 可以从下方授权模型中，为每个子智能体选择提供方、模型和推理强度。仅影响新会话。"
                    }),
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
                        .child(
                            text(if en {
                                "Saved (currently unavailable)"
                            } else {
                                "已保存但当前不可用"
                            })
                            .font(type_xxs12(600.0))
                            .color(d.warn_label),
                        );
                    for (prov_id, mdl_id) in missing {
                        let pv = prov_id.clone();
                        let mv = mdl_id.clone();
                        m_card = m_card.child(
                            row()
                                .key(format!("sub-mdl-missing-{prov_id}-{mdl_id}"))
                                .role("button")
                                .label(if en {
                                    format!("Remove {prov_id}/{mdl_id}")
                                } else {
                                    format!("移除 {prov_id}/{mdl_id}")
                                })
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
                    text(if en {
                        "When off, subagents use the configured default or inherit the parent Agent's model; saved choices are kept."
                    } else {
                        "关闭后，子智能体使用配置的默认模型或继承父 Agent 的模型；已选模型会保留。"
                    })
                    .font(type_xxs12(400.0))
                    .color(d.tertiary)
                    .wrap(),
                );
            }

            let depth_lbl = if en { "Max recursion depth" } else { "最大递归深度" };
            let active_lbl = if en { "Max active subagents" } else { "子智能体并行数量上限" };
            fields = fields
                .child(flat_divider_row(
                    depth_lbl,
                    Some(if en {
                        "Limit how deep subagents can nest (0 = disabled, 1 = main Agent only)."
                    } else {
                        "限制 Agent 创建子智能体的递归层级（0 = 禁用，1 = 仅主 Agent）。"
                    }),
                    form_input_box_ex(
                        "plug-off-f1",
                        depth_lbl,
                        &s.plugins_ui.official_f1_edit,
                        default_ph,
                        false,
                        ov_info("maxDepth"),
                        &s.locale,
                        1,
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f1_edit,
                    ),
                    true,
                    d,
                ))
                .child(flat_divider_row(
                    active_lbl,
                    Some(if en {
                        "Maximum concurrent live subagents under one main Agent (at least 1)."
                    } else {
                        "同一主 Agent 下同时存活的子智能体总数上限（不小于 1）。"
                    }),
                    form_input_box_ex(
                        "plug-off-f2",
                        active_lbl,
                        &s.plugins_ui.official_f2_edit,
                        default_ph,
                        false,
                        ov_info("maxActiveSubagents"),
                        &s.locale,
                        2,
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
                if en {
                    "Key saved. Not written to settings file; leave empty to keep the current key."
                } else {
                    "已配置密钥。不写入设置文件，留空表示保持当前密钥。"
                }
            } else if en {
                "No key configured; chats using DeepSeek account models can search via the default endpoint."
            } else {
                "未配置密钥；仅使用 DeepSeek 账号模型的对话可以通过默认接口地址搜索。"
            };
            let cred_unset = cred_ref.clone();
            let mut key_ctrl = row().gap(8.0).center_y().child(form_input_box_ex(
                "plug-off-secret",
                if en { "Web search API Key" } else { "网页搜索 API Key" },
                &s.plugins_ui.official_secret_edit,
                if configured {
                    if en { "•••••••• (leave empty to keep)" } else { "••••••••（留空保持）" }
                } else if en {
                    "Enter API Key"
                } else {
                    "输入 API Key"
                },
                true,
                None,
                &s.locale,
                0,
                d,
                |s: &mut State| &mut s.plugins_ui.official_secret_edit,
            ));
            if configured {
                key_ctrl = key_ctrl.child(
                    chip_btn(
                        "plug-off-unset-key".into(),
                        if en { "Remove key" } else { "移除密钥" }.into(),
                        false,
                        d,
                    )
                    .on_press(move |s: &mut State| {
                        if is_valid_credential_ref(&cred_unset) {
                            s.send(Cmd::UnsetCredential {
                                cred_ref: cred_unset.clone(),
                            });
                        }
                    }),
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
                    if en { "Base URL" } else { "接口地址" },
                    Some(if en { "Leave empty to use provider default." } else { "留空则使用提供方默认地址。" }),
                    form_input_box_ex(
                        "plug-off-f1",
                        if en { "Base URL" } else { "接口地址" },
                        &s.plugins_ui.official_f1_edit,
                        if en { "Default base URL" } else { "默认接口地址" },
                        false,
                        ov_info("baseURL"),
                        &s.locale,
                        1,
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f1_edit,
                    ),
                    true,
                    d,
                ))
                .child(flat_divider_row(
                    if en { "Max searches per turn" } else { "单次请求最多搜索次数" },
                    Some(if en {
                        "Maximum number of searches allowed per turn before answering. Leave blank for default."
                    } else {
                        "一次请求在必须作答前最多可以搜索多少次。留空使用默认值。"
                    }),
                    form_input_box_ex(
                        "plug-off-f2",
                        if en { "Max searches per turn" } else { "单次请求最多搜索次数" },
                        &s.plugins_ui.official_f2_edit,
                        if en { "Default" } else { "默认" },
                        false,
                        ov_info("maxUses"),
                        &s.locale,
                        2,
                        d,
                        |s: &mut State| &mut s.plugins_ui.official_f2_edit,
                    ),
                    false,
                    d,
                ));
        }
    }
    c = c.child(fields);

    let en = crate::i18n::is_en(&s.locale);
    if !writable {
        c = c.child(
            text(if en {
                "Settings for this deployment are read-only."
            } else {
                "本部署的设置为只读。"
            })
                .font(type_xxs12(400.0))
                .color(d.warn_label),
        );
    }

    let id_reset = id.to_string();
    let ns_reset = ns_for_rev.to_string();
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
                btn_md(
                    "plug-off-reset".into(),
                    if en { "Clear & reset defaults" } else { "清空并恢复默认" },
                    false,
                    d,
                )
                .on_press(move |s: &mut State| {
                    let en = crate::i18n::is_en(&s.locale);
                    s.plugins_ui.official_f1_edit = TextEdit::default();
                    s.plugins_ui.official_f2_edit = TextEdit::default();
                    s.plugins_ui.official_secret_edit = TextEdit::default();
                    s.plugins_ui.subagent_model_sel_enabled = false;
                    s.plugins_ui.subagent_allowed_models.clear();
                    let ops = match id_reset.as_str() {
                        "shell" => vec![
                            json!({"op": "unset", "path": ["timeoutMs"]}),
                            json!({"op": "unset", "path": ["maxOutputBytes"]}),
                        ],
                        "agent-loop" => vec![
                            json!({"op": "unset", "path": ["maxParallelToolCalls"]}),
                        ],
                        "subagent" => {
                            let ms_ns = s.settings_ui.snapshot.as_ref().and_then(|sn| {
                                if sn.namespaces.contains_key("subagent-model-selection-settings") {
                                    Some(("subagent-model-selection-settings", sn.namespaces.get("subagent-model-selection-settings")?.revision))
                                } else if sn.namespaces.contains_key("subagent-model-selection") {
                                    Some(("subagent-model-selection", sn.namespaces.get("subagent-model-selection")?.revision))
                                } else {
                                    None
                                }
                            });
                            if let Some((ms_ns_name, ms_rev)) = ms_ns {
                                s.send(Cmd::MutateSettings {
                                    ns: ms_ns_name.to_string(),
                                    ops: json!([
                                        {"op": "unset", "path": ["enabled"]},
                                        {"op": "unset", "path": ["allowedModels"]},
                                    ]),
                                    expected_revision: Some(ms_rev),
                                });
                            }
                            vec![
                                json!({"op": "unset", "path": ["maxDepth"]}),
                                json!({"op": "unset", "path": ["maxActiveSubagents"]}),
                            ]
                        }
                        _ => vec![
                            json!({"op": "unset", "path": ["baseURL"]}),
                            json!({"op": "unset", "path": ["maxUses"]}),
                        ],
                    };
                    s.send(Cmd::MutateSettings {
                        ns: ns_reset.clone(),
                        ops: Value::Array(ops),
                        expected_revision: rev,
                    });
                    s.plugins_ui.notice = Some(Ok(if en {
                        "Restoring defaults…"
                    } else {
                        "正在恢复默认配置…"
                    }
                    .into()));
                }),
            )
            .child(btn_md("plug-off-save".into(), if en { "Save" } else { "保存" }, true, d).on_press(
                move |s: &mut State| {
                    let en = crate::i18n::is_en(&s.locale);
                    let f1 = s.plugins_ui.official_f1_edit.text.trim().to_string();
                    let f2 = s.plugins_ui.official_f2_edit.text.trim().to_string();
                    let secret = s.plugins_ui.official_secret_edit.text.trim().to_string();
                    let mut ops = Vec::new();
                    match id_save.as_str() {
                        "shell" => {
                            if f1.is_empty() {
                                ops.push(json!({"op": "unset", "path": ["timeoutMs"]}));
                            } else if let Ok(n) = f1.parse::<u64>() {
                                ops.push(json!({"op": "set", "path": ["timeoutMs"], "value": n}));
                            } else {
                                s.plugins_ui.notice = Some(Err(if en {
                                    "Timeout must be a positive integer."
                                } else {
                                    "命令超时请填正整数。"
                                }
                                .into()));
                                return;
                            }
                            if f2.is_empty() {
                                ops.push(json!({"op": "unset", "path": ["maxOutputBytes"]}));
                            } else if let Ok(n) = f2.parse::<u64>() {
                                ops.push(json!({"op": "set", "path": ["maxOutputBytes"], "value": n}));
                            } else {
                                s.plugins_ui.notice = Some(Err(if en {
                                    "Max output bytes must be a positive integer."
                                } else {
                                    "最大输出字节数请填正整数。"
                                }
                                .into()));
                                return;
                            }
                        }
                        "agent-loop" => {
                            if f1.is_empty() {
                                ops.push(json!({"op": "unset", "path": ["maxParallelToolCalls"]}));
                            } else if let Ok(n) = f1.parse::<u64>()
                                && n >= 1
                            {
                                ops.push(json!({"op": "set", "path": ["maxParallelToolCalls"], "value": n}));
                            } else {
                                s.plugins_ui.notice = Some(Err(if en {
                                    "Parallel tool calls must be an integer >= 1."
                                } else {
                                    "并行工具调用数请填不小于 1 的整数。"
                                }
                                .into()));
                                return;
                            }
                        }
                        "subagent" => {
                            if f1.is_empty() {
                                ops.push(json!({"op": "unset", "path": ["maxDepth"]}));
                            } else if let Ok(n) = f1.parse::<u64>() {
                                ops.push(json!({"op": "set", "path": ["maxDepth"], "value": n}));
                            } else {
                                s.plugins_ui.notice = Some(Err(if en {
                                    "Enter an integer >= 0."
                                } else {
                                    "请输入不小于 0 的整数。"
                                }
                                .into()));
                                return;
                            }
                            if f2.is_empty() {
                                ops.push(json!({"op": "unset", "path": ["maxActiveSubagents"]}));
                            } else if let Ok(n) = f2.parse::<u64>()
                                && n >= 1
                            {
                                ops.push(json!({"op": "set", "path": ["maxActiveSubagents"], "value": n}));
                            } else {
                                s.plugins_ui.notice = Some(Err(if en {
                                    "Enter an integer >= 1."
                                } else {
                                    "请输入不小于 1 的整数。"
                                }
                                .into()));
                                return;
                            }
                            if s.plugins_ui.subagent_model_sel_enabled
                                && s.plugins_ui.subagent_allowed_models.is_empty()
                            {
                                s.plugins_ui.notice = Some(Err(if en {
                                    "Select at least one model before saving."
                                } else {
                                    "保存前请至少选择一个模型。"
                                }
                                .into()));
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
                                ops.push(json!({"op": "unset", "path": ["baseURL"]}));
                            } else {
                                ops.push(json!({"op": "set", "path": ["baseURL"], "value": f1}));
                            }
                            if f2.is_empty() {
                                ops.push(json!({"op": "unset", "path": ["maxUses"]}));
                            } else if let Ok(n) = f2.parse::<u64>()
                                && n >= 1
                            {
                                ops.push(json!({"op": "set", "path": ["maxUses"], "value": n}));
                            } else {
                                s.plugins_ui.notice = Some(Err(if en {
                                    "Max search count must be a positive integer."
                                } else {
                                    "搜索次数上限请填正整数。"
                                }
                                .into()));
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
                    s.plugins_ui.notice = Some(Ok(if en {
                        "Saving configuration…"
                    } else {
                        "正在保存配置…"
                    }
                    .into()));
                    s.send(Cmd::MutateSettings {
                        ns: ns_save.clone(),
                        ops: Value::Array(ops),
                        expected_revision: rev,
                    });
                },
            )),
    );

    c.into()
}

fn render_installed_bundle_row(
    b: &BundleInfoDto,
    pending_target: Option<bool>,
    locale: &str,
    d: Dsw,
) -> El {
    let is_en = crate::i18n::is_en(locale);
    let bname_open = b.name.clone();
    let bname_toggle = b.name.clone();
    let is_pending = pending_target.is_some();
    let bundle_on = pending_target.unwrap_or(b.enabled);
    let editable = b.read_only_reason.is_none();

    let mut title_line = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(text(b.title.clone()).font(type_s14(500.0)).color(d.text));
    if is_experimental_plugin_bundle(&b.name) {
        title_line = title_line.child(
            row()
                .h(18.0)
                .px(6.0)
                .radius(6.0)
                .center()
                .fill(d.blue_bg)
                .child(
                    text(if is_en { "Experimental" } else { "实验性" })
                        .font(type_t11(500.0))
                        .color(d.blue),
                ),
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
                .child(
                    text(if is_en { "Error" } else { "异常" })
                        .font(type_t11(500.0))
                        .color(d.error),
                ),
        );
    }

    let mut sub_col = col().gap(3.0).grow(1.0).min_w(0.0).child(title_line);
    if !b.description.is_empty() {
        sub_col = sub_col.child(
            text(b.description.clone())
                .font(type_xs13(400.0))
                .color(d.secondary)
                .wrap()
                .max_lines(2),
        );
    }
    if !b.overrides.is_empty() {
        sub_col = sub_col.child(
            text(if is_en {
                "Overridden by a higher-priority configuration"
            } else {
                "已被更高优先级的配置覆盖"
            })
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

    let can_check_ver = b.update.as_deref() == Some("registry");
    let locale_fetch = locale.to_string();
    let main_hit = row()
        .key(format!("plug-open-{}", b.name))
        .role("button")
        .label(if is_en {
            format!("View {}", b.title)
        } else {
            format!("查看 {}", b.title)
        })
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .gap(14.0)
        .center_y()
        .child(
            row()
                .w(48.0)
                .h(48.0)
                .radius(12.0)
                .center()
                .border(0.5, d.border_l3)
                .child(icon(&icons::PACKAGE, 22.0).color(d.secondary)),
        )
        .child(sub_col)
        .on_press(move |s: &mut State| {
            s.plugins_ui.selected_bundle = Some(bname_open.clone());
            s.plugins_ui.selected_official = None;
            s.plugins_ui.detail_more_open = false;
            s.plugins_ui.component_filter_edit = TextEdit::default();
            if !s.plugins_ui.bundle_details.contains_key(&bname_open)
                && !s.plugins_ui.bundle_detail_loading.contains(&bname_open)
            {
                s.plugins_ui.bundle_detail_loading.insert(bname_open.clone());
                s.send(Cmd::FetchBundleDetail {
                    name: bname_open.clone(),
                    language: locale_fetch.clone(),
                });
            }
            if can_check_ver
                && !s.plugins_ui.bundle_versions.contains_key(&bname_open)
                && !s.plugins_ui.bundle_version_loading.contains(&bname_open)
            {
                s.plugins_ui.bundle_version_loading.insert(bname_open.clone());
                s.send(Cmd::CheckBundleVersions {
                    name: bname_open.clone(),
                });
            }
        });

    let mut outer = row()
        .key(format!("plug-bundle-{}", b.name))
        .w_full()
        .px(8.0)
        .py(8.0)
        .gap(14.0)
        .radius(12.0)
        .center_y()
        .hover_fill(d.hover)
        .child(main_hit);

    if editable {
        if is_pending {
            outer = outer.child(
                text(if is_en { "Applying…" } else { "应用中…" })
                    .font(type_t11(500.0))
                    .color(d.blue),
            );
        }
        let mut sw = toggle_switch(
            &format!("plug-toggle-{}", b.name),
            &format!("{}{}", if is_en { "Toggle plugin " } else { "切换插件 " }, b.title),
            bundle_on,
            d,
        );
        if is_pending {
            sw = sw.focusable(false);
        } else {
            sw = sw.on_press(move |s: &mut State| {
                let next = !bundle_on;
                s.plugins_ui.pending_bundles.insert(bname_toggle.clone(), TogglePending::InFlight { desired: next });
                s.send(Cmd::SetBundleEnabled {
                    name: bname_toggle.clone(),
                    enabled: next,
                });
            });
        }
        outer = outer.child(sw);
    }
    outer.into()
}

fn render_bundle_readme_section(s: &State, b: &BundleInfoDto, d: Dsw) -> El {
    let is_en = crate::i18n::is_en(&s.locale);
    let bname = b.name.clone();
    let lang = s.locale.clone();
    let loading = s.plugins_ui.bundle_detail_loading.contains(&bname);
    let mut sec = col().w_full().gap(8.0).pt(4.0);
    if loading && !s.plugins_ui.bundle_details.contains_key(&bname) {
        return sec
            .child(text(if is_en { "Detail" } else { "详情" }).font(type_xs13(600.0)).color(d.text))
            .child(
                text(if is_en { "Loading details…" } else { "正在加载说明…" })
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            )
            .into();
    }
    match s.plugins_ui.bundle_details.get(&bname) {
        Some(Ok(Some(md))) if !md.trim().is_empty() => {
            sec = sec
                .child(text(if is_en { "Detail" } else { "详情" }).font(type_xs13(600.0)).color(d.text))
                .child(
                    col()
                        .w_full()
                        .px(16.0)
                        .py(14.0)
                        .radius(16.0)
                        .fill(d.layer_1)
                        .border(0.5, d.border_l2)
                        .child(crate::timeline::assistant_md_w(s, 991_001, md, false, 880.0)),
                );
        }
        Some(Err(_)) => {
            sec = sec
                .child(text(if is_en { "Detail" } else { "详情" }).font(type_xs13(600.0)).color(d.text))
                .child(
                    row()
                        .w_full()
                        .px(12.0)
                        .py(10.0)
                        .gap(10.0)
                        .radius(12.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.5, d.border_l2)
                        .child(
                            text(if is_en { "Could not load details" } else { "无法加载详情" })
                                .font(type_xxs12(400.0))
                                .color(d.secondary)
                                .grow(1.0),
                        )
                        .child(
                            chip_btn(
                                "plug-detail-retry".into(),
                                if is_en { "Retry" } else { "重试" }.into(),
                                false,
                                d,
                            )
                            .on_press(move |s: &mut State| {
                                s.plugins_ui.bundle_detail_loading.insert(bname.clone());
                                s.send(Cmd::FetchBundleDetail {
                                    name: bname.clone(),
                                    language: lang.clone(),
                                });
                            }),
                        ),
                );
        }
        _ => {}
    }
    sec.into()
}

fn render_bundle_version_section(s: &State, b: &BundleInfoDto, d: Dsw) -> El {
    let is_en = crate::i18n::is_en(&s.locale);
    let bname = b.name.clone();
    let loading = s.plugins_ui.bundle_version_loading.contains(&bname);
    let can_check = b.update.as_deref() == Some("registry") && b.installed;
    let cur_ver = b.version.as_deref().unwrap_or("—");

    let mut card = col()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .radius(16.0)
        .fill(d.layer_1)
        .border(0.5, d.border_l2);

    let bname_chk = bname.clone();
    let mut head = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(if is_en { "Versions" } else { "版本" }).font(type_xs13(600.0)).color(d.text))
        .child(
            text(format!("v{cur_ver}"))
                .font(mono_style(11.5, 15.0))
                .color(d.tertiary),
        )
        .child(spacer());

    if can_check {
        let chk_lbl = if loading {
            if is_en { "Checking…" } else { "正在检查更新" }
        } else if s.plugins_ui.bundle_versions.contains_key(&bname) {
            if is_en { "Recheck" } else { "重新检查" }
        } else if is_en {
            "Check for updates"
        } else {
            "检查更新"
        };
        let mut chk_btn = chip_btn("plug-ver-check".into(), chk_lbl.into(), false, d);
        if !loading {
            chk_btn = chk_btn.on_press(move |s: &mut State| {
                s.plugins_ui.bundle_version_loading.insert(bname_chk.clone());
                s.send(Cmd::CheckBundleVersions {
                    name: bname_chk.clone(),
                });
            });
        }
        head = head.child(chk_btn);
    }
    card = card.child(head);

    if let Some(res) = s.plugins_ui.bundle_versions.get(&bname) {
        match res {
            Ok(info) => {
                let newer = info
                    .versions
                    .iter()
                    .find(|v| v.bundle && v.deprecated.is_none() && !v.prerelease && v.incompatible.is_none());
                if let Some(nv) = newer {
                    let bname_up = bname.clone();
                    let ver_up = nv.version.clone();
                    let reg_up = info.registry.clone();
                    let is_updating = s.plugins_ui.updating_bundles.contains(&bname);
                    let mut up_btn = chip_btn(
                        "plug-ver-update".into(),
                        if is_updating {
                            if is_en { "Updating…" } else { "更新中…" }
                        } else if is_en {
                            "Update"
                        } else {
                            "更新"
                        }
                        .into(),
                        !is_updating,
                        d,
                    );
                    if is_updating {
                        up_btn = up_btn.focusable(false);
                    } else {
                        up_btn = up_btn.on_press(move |s: &mut State| {
                            if !s.plugins_ui.updating_bundles.insert(bname_up.clone()) {
                                return;
                            }
                            s.send(Cmd::UpdatePluginBundle {
                                name: bname_up.clone(),
                                version: ver_up.clone(),
                                registry: reg_up.clone(),
                            });
                        });
                    }
                    card = card.child(
                        row()
                            .w_full()
                            .gap(10.0)
                            .center_y()
                            .child(
                                text(if is_en {
                                    format!("Update available: v{}", nv.version)
                                } else {
                                    format!("可更新到 v{}", nv.version)
                                })
                                .font(type_xxs12(500.0))
                                .color(d.blue)
                                .grow(1.0),
                            )
                            .child(up_btn),
                    );
                } else {
                    card = card.child(
                        text(if info.status == "listed" {
                            if is_en { "Up to date" } else { "已是最新版本" }.to_string()
                        } else if let Some(r) = &info.reason {
                            if is_en { format!("Could not check updates: {r}") } else { format!("无法检查更新：{r}") }
                        } else if is_en {
                            "No newer compatible versions".to_string()
                        } else {
                            "暂无可安装的更新版本".to_string()
                        })
                        .font(type_xxs12(400.0))
                        .color(d.secondary),
                    );
                }
            }
            Err(e) => {
                card = card.child(
                    text(if is_en {
                        format!("Update check failed: {e}")
                    } else {
                        format!("无法检查更新：{e}")
                    })
                    .font(type_xxs12(400.0))
                    .color(d.error)
                    .wrap(),
                );
            }
        }
    }

    let source_kind = if !b.installed {
        if is_en { "Not installed" } else { "未安装" }
    } else if b.removable {
        if b.update.as_deref() == Some("git") { "Git" } else { "npm / Bundle" }
    } else if is_en {
        "Built-in"
    } else {
        "内置"
    };
    card = card.child(
        row()
            .w_full()
            .pt(6.0)
            .gap(12.0)
            .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l1)
            .child(text(if is_en { "Source" } else { "代码来源" }).font(type_t11(500.0)).color(d.tertiary))
            .child(text(source_kind).font(type_t11(400.0)).color(d.secondary))
            .child(spacer())
            .child(text(if is_en { "Package" } else { "包名" }).font(type_t11(500.0)).color(d.tertiary))
            .child(text(b.name.clone()).font(mono_style(11.0, 14.0)).color(d.secondary)),
    );

    card.into()
}

fn render_bundle_detail(s: &State, b: &BundleInfoDto, layers: &mut Vec<El>, d: Dsw) -> El {
    let is_en = crate::i18n::is_en(&s.locale);
    let kit = dsw_kit(s.dark);
    let mut c = col().w_full().gap(14.0);
    let bname = b.name.clone();
    let bname_toggle = b.name.clone();
    let bname_copy = b.name.clone();
    let bname_rm_req = b.name.clone();
    let bname_rm_confirm = b.name.clone();
    let pending_target = s.plugins_ui.bundle_desired(&b.name);
    let is_bundle_pending = pending_target.is_some();
    let bundle_on = pending_target.unwrap_or(b.enabled);

    let mut more_menu = Menu::new("plug-detail-more-menu")
        .label(if is_en { "Plugin actions" } else { "更多插件操作" })
        .trigger(
            row()
                .key("plug-detail-more-vis")
                .w(30.0)
                .h(30.0)
                .radius(8.0)
                .center()
                .hover_fill(d.hover)
                .fill(if s.plugins_ui.detail_more_open { d.hover } else { Color::TRANSPARENT })
                .child(icon(&icons::ELLIPSIS, 15.0).color(d.secondary)),
        )
        .open(s.plugins_ui.detail_more_open)
        .placement(Placement::BottomEnd)
        .item(
            MenuItem::new(if is_en { "Copy package name" } else { "复制包名" })
                .key("plug-detail-copy-pkg")
                .lead(icon(&icons::COPY, 14.0).color(d.menu_icon))
                .on_select_tx(move |s: &mut State, tx| {
                    s.plugins_ui.detail_more_open = false;
                    tx.copy(bname_copy.clone());
                    crate::show_toast(
                        s,
                        if is_en { "Copied package name" } else { "已复制包名" },
                    );
                }),
        )
        .item(
            MenuItem::new(if is_en { "Built-in plugin settings" } else { "内置插件配置" })
                .key("plug-detail-more-cfg")
                .lead(icon(&icons::SETTINGS_REGULAR, 14.0).color(d.menu_icon))
                .on_select(|s: &mut State| {
                    s.plugins_ui.detail_more_open = false;
                    s.open_settings("内置插件");
                }),
        );
    if b.removable {
        more_menu = more_menu.separator_keyed("plug-detail-more-sep").item(
            MenuItem::new(if is_en { "Uninstall plugin" } else { "卸载插件" })
                .key("plug-detail-more-rm")
                .lead(icon(&icons::TRASH, 14.0).color(d.error))
                .danger(true)
                .on_select(move |s: &mut State| {
                    s.plugins_ui.detail_more_open = false;
                    s.plugins_ui.uninstall_confirm = Some(bname_rm_req.clone());
                }),
        );
    }
    let more_btn = more_menu
        .on_close(|s: &mut State| s.plugins_ui.detail_more_open = false)
        .build(&kit, layers)
        .role("button")
        .label(if is_en { "More plugin actions" } else { "更多插件操作" })
        .focusable(true)
        .on_press(|s: &mut State| {
            let was = s.plugins_ui.detail_more_open;
            crate::close_all_popovers(s);
            s.plugins_ui.detail_more_open = !was;
        });

    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                row()
                    .key("plug-back-list")
                    .role("button")
                    .label(if s.plugins_ui.more_list {
                        if is_en { "Back to Experimental plugins" } else { "返回实验性插件" }
                    } else if is_en {
                        "Back to plugins"
                    } else {
                        "返回插件"
                    })
                    .focusable(true)
                    .h(30.0)
                    .px(10.0)
                    .gap(5.0)
                    .radius(8.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(icon(&icons::ARROW_LEFT, 13.0).color(d.secondary))
                    .child(
                        text(if s.plugins_ui.more_list {
                            if is_en { "Experimental plugins" } else { "实验性插件" }
                        } else if is_en {
                            "Plugins"
                        } else {
                            "插件"
                        })
                            .font(type_xs13(500.0))
                            .color(d.secondary),
                    )
                    .on_press(|s: &mut State| {
                        s.plugins_ui.selected_bundle = None;
                        s.plugins_ui.uninstall_confirm = None;
                        s.plugins_ui.detail_more_open = false;
                    }),
            )
            .child(spacer())
            .child(more_btn),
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
                    .child(icon(&icons::PACKAGE, 22.0).color(if bundle_on { d.text } else { d.tertiary })),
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
                let mut sw = toggle_switch(
                    "plug-detail-toggle",
                    if is_en {
                        "Enable or disable plugin bundle"
                    } else {
                        "启用或停用插件包"
                    },
                    bundle_on,
                    d,
                );
                if is_bundle_pending {
                    sw = sw.focusable(false);
                } else {
                    sw = sw.on_press(move |s: &mut State| {
                        let next = !bundle_on;
                        s.plugins_ui.pending_bundles.insert(bname_toggle.clone(), TogglePending::InFlight { desired: next });
                        s.send(Cmd::SetBundleEnabled {
                            name: bname_toggle.clone(),
                            enabled: next,
                        });
                    });
                }
                row()
                    .gap(8.0)
                    .center_y()
                    .child(if is_bundle_pending {
                        text(if is_en { "Applying…" } else { "应用中…" })
                            .font(type_t11(500.0))
                            .color(d.blue)
                            .into()
                    } else {
                        el().into()
                    })
                    .child(sw)
                    .into()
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
    if let Some(ro) = &b.read_only_reason {
        c = c.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(8.0)
                .radius(10.0)
                .center_y()
                .fill(d.module_platform)
                .border(0.5, d.border_l2)
                .child(icon(&icons::SHIELD, 13.0).color(d.secondary))
                .child(text(ro.clone()).font(type_t11(400.0)).color(d.secondary).grow(1.0).wrap()),
        );
    }
    if !b.overrides.is_empty() {
        c = c.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(8.0)
                .radius(10.0)
                .center_y()
                .fill(d.warn_bg)
                .child(icon(&icons::INFO, 13.0).color(d.warn_label))
                .child(
                    text(if is_en {
                        format!("Overridden by higher-priority config: {}", b.overrides.join(", "))
                    } else {
                        format!("已被更高优先级配置覆盖：{}", b.overrides.join("、"))
                    })
                    .font(type_t11(400.0))
                    .color(d.warn_label)
                    .grow(1.0)
                    .wrap(),
                ),
        );
    }
    if let Some(diag) = b.error_diagnostic.as_ref().or(b.meta_error.as_ref()) {
        c = c.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(8.0)
                .radius(10.0)
                .center_y()
                .fill(d.error_bg)
                .child(icon(&icons::WARNING_TRIANGLE, 13.0).color(d.error))
                .child(text(diag.clone()).font(type_t11(400.0)).color(d.error).grow(1.0).wrap()),
        );
    }

    if s.plugins_ui.uninstall_confirm.as_deref() == Some(bname.as_str()) {
        let confirm_uninst = crate::i18n::tr(&s.locale, "确认卸载", "Confirm uninstall");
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
                .child(
                    text(if is_en {
                        format!("Uninstall \"{}\"?", b.title)
                    } else {
                        format!("确定要卸载「{}」？", b.title)
                    })
                    .font(type_xs13(500.0))
                    .color(d.text),
                )
                .child(spacer())
                .child(
                    chip_btn(
                        "plug-rm-cancel".into(),
                        if is_en { "Cancel" } else { "取消" }.into(),
                        false,
                        d,
                    )
                    .on_press(|s: &mut State| s.plugins_ui.uninstall_confirm = None),
                )
                .child(
                    row()
                        .key("plug-rm-confirm")
                        .role("button")
                        .label(confirm_uninst)
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .radius(8.0)
                        .center()
                        .fill(d.error)
                        .child(text(confirm_uninst).font(type_xxs12(500.0)).color(Color::WHITE))
                        .on_press(move |s: &mut State| {
                            s.plugins_ui.uninstall_confirm = None;
                            s.send(Cmd::RemovePluginBundle {
                                name: bname_rm_confirm.clone(),
                            });
                        }),
                ),
        );
    }

    c = c.child(render_bundle_readme_section(s, b, d));
    c = c.child(render_bundle_version_section(s, b, d));

    let q = s.plugins_ui.component_filter_edit.text.trim().to_lowercase();
    c = c.child(
        row()
            .w_full()
            .pt(4.0)
            .gap(8.0)
            .center_y()
            .child(
                text(if is_en {
                    format!("Included components ({})", b.rows.len())
                } else {
                    format!("包含的组件（共 {} 个）", b.rows.len())
                })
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
                            .single_line()
                            .color(d.text)
                            .placeholder(if is_en { "Filter components" } else { "筛选组件" }, d.caption)
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.plugins_ui.component_filter_edit),
                    ),
            ),
    );

    if b.rows.is_empty() {
        c = c.child(
            text(if is_en {
                "This plugin bundle contains no components."
            } else {
                "这个插件包不包含任何组件。"
            })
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
            let applying = is_bundle_pending
                || r.entry_id.as_ref().is_some_and(|eid| s.plugins_ui.plugin_desired(eid).is_some());
            let phase_txt = if applying {
                if is_en { "Applying…" } else { "应用中…" }
            } else {
                match phase {
                    Some("active") => if is_en { "Running" } else { "运行中" },
                    Some("loading") => if is_en { "Loading" } else { "加载中" },
                    Some("pending") => if is_en { "Pending" } else { "等待依赖" },
                    Some("failed") => if is_en { "Error" } else { "异常" },
                    Some("unloading") => if is_en { "Unloading" } else { "卸载中" },
                    _ => if is_en { "Idle" } else { "未运行" },
                }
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
                        .color(if applying {
                            d.blue
                        } else if phase == Some("active") {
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
                let comp_pending = s.plugins_ui.plugin_desired(&eid);
                // 整包正在关掉时，组件开关跟着目标走。否则这里还显示运行时的开，
                // 包开关已经关了，看起来就是关了又开着。
                let cur_on = if is_bundle_pending && !bundle_on {
                    false
                } else {
                    comp_pending.unwrap_or(le.enabled)
                };
                let can_toggle = bundle_on && comp_pending.is_none();
                let mut sw = toggle_switch(
                    &format!("plug-comp-tog-{}", r.row_id),
                    &format!(
                        "{}{title}",
                        if is_en { "Enable component " } else { "启用组件 " }
                    ),
                    cur_on,
                    d,
                );
                if can_toggle {
                    sw = sw.on_press(move |s: &mut State| {
                        let next = !cur_on;
                        s.plugins_ui.pending_plugins.insert(eid.clone(), TogglePending::InFlight { desired: next });
                        s.send(Cmd::SetPluginEnabled {
                            id: eid.clone(),
                            enabled: next,
                        });
                    });
                } else {
                    sw = sw.focusable(false);
                }
                row_el = row_el.child(sw);
            }
            c = c.child(row_el);
        }
        if matched_count == 0 {
            c = c.child(
                text(if is_en {
                    "No matching components."
                } else {
                    "没有匹配的组件。"
                })
                .font(type_xxs12(400.0))
                .color(d.tertiary),
            );
        }
    }

    c.into()
}

fn render_market_tab(s: &State, d: Dsw) -> El {
    let en = crate::i18n::is_en(&s.locale);
    let mut c = col().w_full().gap(14.0);

    let mut top = row().w_full().gap(8.0).flex_wrap().center_y();
    if !s.plugins_ui.market_indexes.is_empty() {
        let mut idx_pills = row().gap(6.0).flex_wrap().center_y();
        for idx in &s.plugins_ui.market_indexes {
            let on = s.plugins_ui.market_selected_url.as_deref() == Some(idx.url.as_str());
            let u_sel = idx.url.clone();
            let title = if idx.title.is_empty() { idx.url.clone() } else { idx.title.clone() };
            idx_pills = idx_pills.child(
                chip_btn(format!("mkt-idx-{}", idx.url), title, on, d).on_press(move |s: &mut State| {
                    s.plugins_ui.market_selected_url = Some(u_sel.clone());
                    s.plugins_ui.market_category = None;
                    s.plugins_ui.market_loading = true;
                    s.send(Cmd::SearchPluginMarket {
                        url: u_sel.clone(),
                        text: s.plugins_ui.market_search_edit.text.clone(),
                        category: None,
                    });
                }),
            );
        }
        top = top.child(idx_pills);
    }
    top = top.child(spacer()).child(
        chip_btn(
            "mkt-manage-sources".into(),
            if en { "Manage sources…" } else { "管理索引源…" }.into(),
            false,
            d,
        )
        .on_press(|s: &mut State| {
            s.plugins_ui.market_sources_open = true;
            s.plugins_ui.market_error = None;
        }),
    );
    c = c.child(top);

    if let Some(err) = &s.plugins_ui.market_error {
        c = c.child(
            text(err.clone())
                .font(type_xxs12(400.0))
                .color(d.error)
                .wrap(),
        );
    }

    if s.plugins_ui.market_indexes.is_empty() {
        return c
            .child(
                col()
                    .w_full()
                    .py(48.0)
                    .px(20.0)
                    .gap(10.0)
                    .radius(16.0)
                    .fill(d.layer_1)
                    .border(0.5, d.border_l2)
                    .center()
                    .child(icon(&icons::PLUGIN_PINWHEEL, 28.0).color(d.tertiary))
                    .child(
                        text(if en { "No plugin indexes yet" } else { "还没有插件索引" })
                            .font(type_s16(600.0))
                            .color(d.text),
                    )
                    .child(
                        text(if en {
                            "Add a plugin index URL to browse and install community plugins here."
                        } else {
                            "添加一个插件索引，即可在这里浏览和安装其中的插件"
                        })
                        .font(type_xxs12(400.0))
                        .color(d.secondary)
                        .wrap(),
                    )
                    .child(
                        btn_md(
                            "mkt-add-first-source".into(),
                            if en { "Add index source" } else { "添加索引源" },
                            true,
                            d,
                        )
                        .on_press(|s: &mut State| {
                            s.plugins_ui.market_sources_open = true;
                            s.plugins_ui.market_error = None;
                        }),
                    ),
            )
            .into();
    }

    let sel_url = s.plugins_ui.market_selected_url.clone().unwrap_or_default();
    let sel_url_s = sel_url.clone();
    let sel_url_enter = sel_url.clone();
    c = c.child(
        row()
            .w_full()
            .h(36.0)
            .px(12.0)
            .gap(8.0)
            .radius(10.0)
            .center_y()
            .fill(d.layer_1)
            .border(0.5, d.border_l2)
            .child(icon(&icons::SEARCH, 14.0).color(d.tertiary))
            .child(
                text_input(&s.plugins_ui.market_search_edit, type_xs13(400.0))
                    .key("mkt-search-input")
                    .single_line()
                    .color(d.text)
                    .placeholder(if en { "Search plugins" } else { "搜索插件" }, d.caption)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut State| &mut s.plugins_ui.market_search_edit)
                    .on_submit(move |s: &mut State, _| {
                        if !sel_url_enter.is_empty() {
                            s.plugins_ui.market_loading = true;
                            s.send(Cmd::SearchPluginMarket {
                                url: sel_url_enter.clone(),
                                text: s.plugins_ui.market_search_edit.text.clone(),
                                category: s.plugins_ui.market_category.clone(),
                            });
                        }
                    }),
            )
            .child(
                chip_btn(
                    "mkt-search-go".into(),
                    if en { "Search" } else { "搜索" }.into(),
                    false,
                    d,
                )
                .on_press(move |s: &mut State| {
                    if !sel_url_s.is_empty() {
                        s.plugins_ui.market_loading = true;
                        s.send(Cmd::SearchPluginMarket {
                            url: sel_url_s.clone(),
                            text: s.plugins_ui.market_search_edit.text.clone(),
                            category: s.plugins_ui.market_category.clone(),
                        });
                    }
                }),
            ),
    );

    if s.plugins_ui.market_loading && s.plugins_ui.market_results.is_none() {
        return c
            .child(
                row().w_full().py(36.0).center().child(
                    text(if en { "Loading index…" } else { "正在读取索引…" })
                        .font(type_s14(400.0))
                        .color(d.tertiary),
                ),
            )
            .into();
    }

    match &s.plugins_ui.market_results {
        Some(Ok(res)) => {
            if !res.categories.is_empty() {
                let mut cat_row = row().w_full().gap(6.0).flex_wrap().center_y();
                let all_on = s.plugins_ui.market_category.is_none();
                let u_all = res.url.clone();
                cat_row = cat_row.child(
                    chip_btn("mkt-cat-all".into(), if en { "All" } else { "全部" }.into(), all_on, d)
                        .on_press(move |s: &mut State| {
                            s.plugins_ui.market_category = None;
                            s.plugins_ui.market_loading = true;
                            s.send(Cmd::SearchPluginMarket {
                                url: u_all.clone(),
                                text: s.plugins_ui.market_search_edit.text.clone(),
                                category: None,
                            });
                        }),
                );
                for (cid, clbl) in &res.categories {
                    let on = s.plugins_ui.market_category.as_deref() == Some(cid.as_str());
                    let cid_s = cid.clone();
                    let u_cat = res.url.clone();
                    cat_row = cat_row.child(
                        chip_btn(format!("mkt-cat-{cid}"), clbl.clone(), on, d).on_press(move |s: &mut State| {
                            s.plugins_ui.market_category = Some(cid_s.clone());
                            s.plugins_ui.market_loading = true;
                            s.send(Cmd::SearchPluginMarket {
                                url: u_cat.clone(),
                                text: s.plugins_ui.market_search_edit.text.clone(),
                                category: Some(cid_s.clone()),
                            });
                        }),
                    );
                }
                c = c.child(cat_row);
            }

            if res.entries.is_empty() {
                c = c.child(
                    row().w_full().py(32.0).center().child(
                        text(if en { "No matching plugins" } else { "没有符合条件的插件" })
                            .font(type_s14(400.0))
                            .color(d.tertiary),
                    ),
                );
            } else {
                for entry in &res.entries {
                    let status_lbl = match entry.install_status.as_str() {
                        "installed" => Some((if en { "Installed" } else { "已安装" }, d.success, d.success_bg)),
                        "update-available" => Some((if en { "Update" } else { "有新版本" }, d.blue, d.blue_bg)),
                        "provided" => Some((if en { "Built-in" } else { "随 DSH 提供" }, d.secondary, d.module_platform)),
                        _ => None,
                    };
                    let mut title_row = row().w_full().gap(8.0).center_y().child(
                        text(entry.title.clone()).font(type_s14(500.0)).color(d.text),
                    );
                    if let Some(dv) = &entry.default_version {
                        title_row = title_row.child(
                            text(format!("v{dv}")).font(mono_style(11.0, 14.0)).color(d.tertiary),
                        );
                    }
                    if let Some((slbl, sfg, sbg)) = status_lbl {
                        title_row = title_row.child(
                            row()
                                .h(18.0)
                                .px(6.0)
                                .radius(6.0)
                                .center()
                                .fill(sbg)
                                .child(text(slbl).font(type_t11(500.0)).color(sfg)),
                        );
                    }
                    let spec = entry.install_spec.clone().unwrap_or_else(|| entry.name.clone());
                    let is_inst = entry.install_status == "installed" || entry.install_status == "provided";
                    let mut card = row()
                        .key(format!("mkt-entry-{}", entry.name))
                        .w_full()
                        .px(12.0)
                        .py(12.0)
                        .gap(12.0)
                        .radius(16.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(
                            row()
                                .w(44.0)
                                .h(44.0)
                                .radius(12.0)
                                .center()
                                .fill(d.module_platform)
                                .child(icon(&icons::PACKAGE, 18.0).color(d.text)),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(title_row)
                                .child(
                                    text(if entry.description.is_empty() {
                                        entry.name.clone()
                                    } else {
                                        entry.description.clone()
                                    })
                                    .font(type_xxs12(400.0))
                                    .color(d.secondary)
                                    .truncate(),
                                ),
                        );
                    if !is_inst {
                        let is_upd = entry.install_status == "update-available";
                        let bname_upd = entry.name.clone();
                        let reg_inst = entry.install_registry.clone();
                        let locale_upd = s.locale.clone();
                        card = card.child(
                            chip_btn(
                                format!("mkt-inst-{}", entry.name),
                                if is_upd {
                                    if en { "Update" } else { "更新" }
                                } else if en {
                                    "Install"
                                } else {
                                    "安装"
                                }
                                .into(),
                                true,
                                d,
                            )
                            .on_press(move |s: &mut State| {
                                if is_upd {
                                    s.plugins_ui.active_tab = "installed".to_string();
                                    s.plugins_ui.selected_bundle = Some(bname_upd.clone());
                                    s.plugins_ui.selected_official = None;
                                    s.plugins_ui.component_filter_edit = TextEdit::default();
                                    if !s.plugins_ui.bundle_details.contains_key(&bname_upd)
                                        && !s.plugins_ui.bundle_detail_loading.contains(&bname_upd)
                                    {
                                        s.plugins_ui.bundle_detail_loading.insert(bname_upd.clone());
                                        s.send(Cmd::FetchBundleDetail {
                                            name: bname_upd.clone(),
                                            language: locale_upd.clone(),
                                        });
                                    }
                                    if !s.plugins_ui.bundle_version_loading.contains(&bname_upd) {
                                        s.plugins_ui.bundle_version_loading.insert(bname_upd.clone());
                                        s.send(Cmd::CheckBundleVersions {
                                            name: bname_upd.clone(),
                                        });
                                    }
                                } else {
                                    s.plugins_ui.install_open = true;
                                    s.plugins_ui.install_spec_edit = text_edit_from(&spec);
                                    s.plugins_ui.install_registry_mode = "default".to_string();
                                    s.plugins_ui.install_registry_override = reg_inst.clone();
                                    s.plugins_ui.inspect_result = None;
                                    s.plugins_ui.install_result = None;
                                }
                            }),
                        );
                    }
                    c = c.child(card);
                }
            }
        }
        Some(Err(e)) => {
            c = c.child(
                text(if en {
                    format!("Could not read index: {e}")
                } else {
                    format!("无法读取此索引：{e}")
                })
                .font(type_xxs12(400.0))
                .color(d.error)
                .wrap(),
            );
        }
        None => {}
    }
    c.into()
}

fn market_sources_dialog(s: &State, layers: &mut Vec<El>) {
    if !s.plugins_ui.market_sources_open {
        return;
    }
    let en = crate::i18n::is_en(&s.locale);
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);

    let mut body = col().w_full().px(20.0).pb(20.0).gap(12.0);
    body = body.child(
        text(if en {
            "Plugin indexes are index JSON URLs. Only add trusted third-party sources."
        } else {
            "插件索引以一个索引文件的 URL 提供，只添加你信任的来源。"
        })
        .font(type_xxs12(400.0))
        .color(d.secondary)
        .wrap(),
    );

    if s.plugins_ui.market_indexes.is_empty() {
        body = body.child(
            text(if en { "No index sources added yet." } else { "暂无已添加的索引源。" })
                .font(type_xxs12(400.0))
                .color(d.tertiary),
        );
    } else {
        for idx in &s.plugins_ui.market_indexes {
            let rm_url = idx.url.clone();
            let remaining: Vec<String> = s
                .plugins_ui
                .market_indexes
                .iter()
                .filter(|x| x.url != rm_url)
                .map(|x| x.url.clone())
                .collect();
            body = body.child(
                row()
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .gap(8.0)
                    .radius(10.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.5, d.border_l2)
                    .child(
                        text(idx.url.clone())
                            .font(mono_style(11.5, 15.0))
                            .color(d.text)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(
                        chip_btn(
                            format!("mkt-rm-{}", idx.url),
                            if en { "Remove" } else { "移除" }.into(),
                            false,
                            d,
                        )
                        .on_press(move |s: &mut State| {
                            s.send(Cmd::SetPluginMarketIndexes {
                                urls: remaining.clone(),
                            });
                        }),
                    ),
            );
        }
    }

    let mut next_urls: Vec<String> = s
        .plugins_ui
        .market_indexes
        .iter()
        .map(|x| x.url.clone())
        .collect();
    let new_url = s.plugins_ui.market_new_url_edit.text.trim().to_string();
    let can_add = (new_url.starts_with("http://") || new_url.starts_with("https://"))
        && !next_urls.iter().any(|u| u == &new_url);
    if can_add {
        next_urls.push(new_url);
    }
    let mut add_btn = btn_md(
        "mkt-src-add".into(),
        if en { "Add" } else { "添加" },
        true,
        d,
    );
    if can_add {
        add_btn = add_btn.on_press(move |s: &mut State| {
            s.plugins_ui.market_new_url_edit = TextEdit::default();
            s.send(Cmd::SetPluginMarketIndexes {
                urls: next_urls.clone(),
            });
        });
    } else {
        add_btn = add_btn.focusable(false);
    }

    body = body.child(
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
                    .border(0.5, d.border_l3)
                    .child(
                        text_input(&s.plugins_ui.market_new_url_edit, type_xxs12(400.0))
                            .key("mkt-src-input")
                            .single_line()
                            .color(d.text)
                            .placeholder("https://example.com/index.json", d.caption)
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.plugins_ui.market_new_url_edit),
                    ),
            )
            .child(add_btn),
    );

    Dialog::new(
        "market-sources-dialog",
        if en { "Index sources" } else { "索引源" },
    )
    .open(true)
    .fit()
    .width(500.0)
    .close_label(if en { "Close" } else { "关闭" })
    .on_close(|s: &mut State| s.plugins_ui.market_sources_open = false)
    .child(body)
    .build(&kit, layers);
}

pub(crate) fn plugins_page(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let mut canvas = col().w_full().max_w(960.0).gap(32.0);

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

    let en = crate::i18n::is_en(&s.locale);
    let active_tab = s.plugins_ui.active_tab.as_str();
    if !showing_detail {
        let info_pop = Popover::new("plugins-info-pop")
            .label(if en { "About plugins" } else { "插件说明" })
            .trigger(
                row()
                    .key("plugins-info-btn")
                    .w(20.0)
                    .h(20.0)
                    .radius(10.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::INFO, 11.0).color(d.caption)),
            )
            .open(s.plugins_ui.info_open)
            .placement(Placement::BottomStart)
            .gutter(6.0)
            .padding(10.0)
            .child(
                col()
                    .w(280.0)
                    .gap(8.0)
                    .child(
                        text(if en {
                            "Configure official plugins and install or manage other plugins here. View the built-in plugin list and runtime status in Settings → Built-in plugins."
                        } else {
                            "在这里配置官方插件，安装和管理其他插件。内置插件列表及运行状态可在「设置 → 内置插件」中查看"
                        })
                        .font(type_xs13(400.0))
                        .color(d.secondary)
                        .wrap(),
                    ),
            )
            .on_close(|s: &mut State| s.plugins_ui.info_open = false)
            .build(&kit, layers)
            .role("button")
            .label(if en { "About plugins" } else { "插件说明" })
            .focusable(true)
            .on_press(|s: &mut State| {
                let was = s.plugins_ui.info_open;
                crate::close_all_popovers(s);
                s.plugins_ui.info_open = !was;
            });

        let add_menu_btn = Menu::new("plugins-add-menu")
            .label(if en { "Choose add plugin method" } else { "选择添加插件方式" })
            .trigger(
                row()
                    .key("plugins-add-more-vis")
                    .w(26.0)
                    .h(32.0)
                    .center()
                    .corners([0.0, 10.0, 10.0, 0.0])
                    .fill(d.brand_primary)
                    .hover_fill(d.brand_primary_hover)
                    .border_sides([0.0, 0.0, 0.0, 0.5], Color::WHITE.alpha(0.25))
                    .child(icon(&icons::CHEVRON_DOWN, 12.0).color(d.inverted_fg)),
            )
            .open(s.plugins_ui.add_menu_open)
            .placement(Placement::BottomEnd)
            .min_width(280.0)
            .item(
                MenuItem::new(if en { "Install a third-party plugin" } else { "安装第三方插件" })
                    .key("plug-add-existing")
                    .description(if en {
                        "Supports npm packages, Git repositories, and local directories"
                    } else {
                        "支持 npm 包、Git 仓库和本地目录"
                    })
                    .lead(icon(&icons::DOWNLOAD, 14.0).color(d.menu_icon))
                    .on_select(|s: &mut State| {
                        s.plugins_ui.add_menu_open = false;
                        s.plugins_ui.install_open = true;
                        s.plugins_ui.install_registry_override = None;
                        s.plugins_ui.inspect_result = None;
                        s.plugins_ui.install_result = None;
                    }),
            )
            .on_close(|s: &mut State| s.plugins_ui.add_menu_open = false)
            .build(&kit, layers)
            .role("button")
            .label(if en { "More add plugin options" } else { "选择添加插件方式" })
            .focusable(true)
            .on_press(|s: &mut State| {
                let was = s.plugins_ui.add_menu_open;
                crate::close_all_popovers(s);
                s.plugins_ui.add_menu_open = !was;
            });

        let split_add = row()
            .center_y()
            .child(
                row()
                    .key("plugins-add-btn")
                    .role("button")
                    .label(if en { "Add plugin" } else { "添加插件" })
                    .focusable(true)
                    .h(32.0)
                    .px(12.0)
                    .gap(5.0)
                    .corners([10.0, 0.0, 0.0, 10.0])
                    .center_y()
                    .fill(d.brand_primary)
                    .hover_fill(d.brand_primary_hover)
                    .child(icon(&icons::PLUS, 13.0).color(d.inverted_fg))
                    .child(
                        text(if en { "Add plugin" } else { "添加插件" })
                            .font(type_xxs12(500.0))
                            .color(d.inverted_fg),
                    )
                    .on_press(|s: &mut State| {
                        s.plugins_ui.add_menu_open = false;
                        s.plugins_ui.install_open = true;
                        s.plugins_ui.install_registry_override = None;
                        s.plugins_ui.inspect_result = None;
                        s.plugins_ui.install_result = None;
                    }),
            )
            .child(add_menu_btn);

        let mut hdr = row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                col()
                    .gap(4.0)
                    .child(text(if en { "Plugins" } else { "插件" }).font(type_s20(500.0)).color(d.text))
                    .child(
                        row()
                            .gap(4.0)
                            .center_y()
                            .child(
                                text(if en { "Install, enable, and configure plugins" } else { "安装、启用和配置插件" })
                                    .font(type_xs13(400.0))
                                    .color(d.secondary),
                            )
                            .child(info_pop),
                    ),
            )
            .child(spacer());

        let add_control = if s.plugins_ui.installing {
            row()
                .key("plugins-view-task")
                .role("button")
                .label(if en { "View installation" } else { "查看安装任务" })
                .focusable(true)
                .h(32.0)
                .px(12.0)
                .gap(5.0)
                .radius(10.0)
                .center_y()
                .fill(d.brand_primary)
                .hover_fill(d.brand_primary_hover)
                .child(icon(&icons::PLUS, 13.0).color(d.inverted_fg))
                .child(
                    text(if en { "View installation" } else { "查看安装任务" })
                        .font(type_xxs12(500.0))
                        .color(d.inverted_fg),
                )
                .on_press(|s: &mut State| {
                    s.plugins_ui.install_open = true;
                })
        } else {
            split_add
        };
        if s.plugins_ui.more_list {
            canvas = canvas.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        row()
                            .key("plugins-more-back")
                            .role("button")
                            .label(if en { "Back to plugins" } else { "返回插件" })
                            .focusable(true)
                            .w(28.0)
                            .h(28.0)
                            .radius(8.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(icon(&icons::CHEVRON_LEFT, 20.0).color(d.secondary))
                            .on_press(|s: &mut State| s.plugins_ui.more_list = false),
                    )
                    .child(
                        text(if en { "Experimental plugins" } else { "实验性插件" })
                            .font(type_s20(500.0))
                            .color(d.text),
                    ),
            );
        } else {
            hdr = hdr
                .child(
                    row()
                        .key("plugins-refresh")
                        .role("button")
                        .label(if en { "Refresh" } else { "刷新" })
                        .focusable(true)
                        .h(32.0)
                        .px(10.0)
                        .gap(5.0)
                        .radius(10.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.5, d.border_l3)
                        .hover_fill(d.hover)
                        .child(icon(&icons::REFRESH, 13.0).color(d.secondary))
                        .child(text(if en { "Refresh" } else { "刷新" }).font(type_xxs12(500.0)).color(d.text))
                        .on_press(|s: &mut State| {
                            s.plugins_ui.loading = true;
                            s.request_plugins_refresh();
                            s.send(Cmd::FetchSettings);
                        }),
                )
                .child(add_control);
            canvas = canvas.child(hdr);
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
                        .label(if en { "Dismiss notice" } else { "关闭提示" })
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
        canvas = canvas.child(render_bundle_detail(s, b, layers, d));
    } else if active_tab == "discover" {
        canvas = canvas.child(render_market_tab(s, d));
        market_sources_dialog(s, layers);
    } else if s.plugins_ui.loading && s.plugins_ui.bundles.is_none() {
        canvas = canvas.child(
            row()
                .w_full()
                .py(48.0)
                .center()
                .child(
                    text(crate::i18n::tr(&s.locale, "正在读取插件…", "Loading plugins…"))
                        .font(type_s14(400.0))
                        .color(d.tertiary),
                ),
        );
    } else if let Some(err) = &s.plugins_ui.error {
        canvas = canvas.child(
            col()
                .w_full()
                .px(16.0)
                .py(16.0)
                .gap(10.0)
                .radius(12.0)
                .fill(d.error_bg)
                .child(
                    text(crate::i18n::tr(
                        &s.locale,
                        "可能由于网络问题，无法读取全部插件",
                        "Could not read all plugins, possibly due to a network problem",
                    ))
                        .font(type_s14(500.0))
                        .color(d.error),
                )
                .child(text(err.clone()).font(type_t11(400.0)).color(d.secondary).wrap())
                .child(
                    row().w_full().child(
                        chip_btn(
                            "plug-load-retry".into(),
                            crate::i18n::tr(&s.locale, "重试", "Retry").into(),
                            false,
                            d,
                        )
                        .on_press(|s: &mut State| {
                            s.plugins_ui.error = None;
                            s.plugins_ui.loading = true;
                            s.request_plugins_refresh();
                            s.send(Cmd::FetchSettings);
                        }),
                    ),
                ),
        );
    } else {
        // 分组跟官方插件页一致：内置配置、实验性（主列表 + 更多）、已安装（只含非官方包）。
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
                "subagent",
                if en { "Subagent" } else { "子智能体" },
                if en {
                    "Set Subagent recursion depth, count, and models."
                } else {
                    "设置子智能体的递归层级、数量和模型。"
                },
                "subagent",
                &icons::AGENT_PRESET,
            ),
            (
                "web-search",
                if en { "Web search and fetch" } else { "网页搜索与获取" },
                if en {
                    "Choose the providers web search and web fetch use."
                } else {
                    "选择网页搜索与网页获取使用的提供方。"
                },
                "web-search-deepseek",
                &icons::GLOBE,
            ),
            (
                "agent-loop",
                if en { "Agent loop" } else { "Agent 循环" },
                if en {
                    "Control how the Agent dispatches tool calls."
                } else {
                    "控制 Agent 派发工具调用的方式。"
                },
                "agent-loop",
                &icons::PLUGIN_PINWHEEL,
            ),
            (
                "shell",
                if en { "Shell" } else { "终端" },
                if en {
                    "Limit how long each command may run and how much it may output."
                } else {
                    "限制每条命令最多能跑多久、最多输出多少内容。"
                },
                shell_ns,
                &icons::TERMINAL,
            ),
        ];

        let mut official_pkgs: Vec<&BundleInfoDto> = s
            .plugins_ui
            .bundles
            .as_ref()
            .map(|bs| {
                bs.iter()
                    .filter(|b| !is_hidden_plugin_bundle(&b.name) && is_official_plugin_bundle(&b.name))
                    .collect()
            })
            .unwrap_or_default();
        official_pkgs.sort_by(|a, b| official_plugin_rank(&a.name).cmp(&official_plugin_rank(&b.name)));
        let mine: Vec<&BundleInfoDto> = s
            .plugins_ui
            .bundles
            .as_ref()
            .map(|bs| {
                bs.iter()
                    .filter(|b| {
                        !is_hidden_plugin_bundle(&b.name)
                            && !is_official_plugin_bundle(&b.name)
                            && (b.installed || b.enabled || b.error_code.is_some())
                    })
                    .collect()
            })
            .unwrap_or_default();

        if s.plugins_ui.more_list {
            let mut sec = col().w_full().gap(2.0);
            for b in &official_pkgs {
                sec = sec.child(render_installed_bundle_row(
                    b,
                    s.plugins_ui.bundle_desired(&b.name),
                    &s.locale,
                    d,
                ));
            }
            canvas = canvas.child(sec);
        } else {
            let mut basic_count = 0usize;
            let mut basic = col().w_full().gap(8.0).child(
                text(if en { "Built-in plugin settings" } else { "内置插件配置" })
                    .font(type_s14(500.0))
                    .color(d.text),
            );
            let mut basic_cards = col().w_full().gap(2.0);
            for (id, lbl, desc, ns_key, ic) in official_defs {
                let show = !any_official_served || snap.is_some_and(|sn| sn.namespaces.contains_key(ns_key));
                if !show {
                    continue;
                }
                basic_count += 1;
                let id_owned = id.to_string();
                basic_cards = basic_cards.child(
                    row()
                        .key(format!("plug-official-{id}"))
                        .role("button")
                        .label(lbl.to_string())
                        .focusable(true)
                        .w_full()
                        .px(8.0)
                        .py(8.0)
                        .gap(14.0)
                        .radius(12.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(
                            row()
                                .w(48.0)
                                .h(48.0)
                                .radius(12.0)
                                .center()
                                .border(0.5, d.border_l3)
                                .child(icon(ic, 22.0).color(d.secondary)),
                        )
                        .child(
                            col()
                                .gap(4.0)
                                .grow(1.0)
                                .min_w(0.0)
                                .child(text(lbl).font(type_s14(500.0)).color(d.text))
                                .child(
                                    text(desc)
                                        .font(type_xs13(400.0))
                                        .color(d.secondary)
                                        .wrap()
                                        .max_lines(2),
                                ),
                        )
                        .on_press(move |s: &mut State| open_official_plugin(s, &id_owned)),
                );
            }
            if basic_count > 0 {
                basic = basic.child(basic_cards);
                canvas = canvas.child(basic);
            }

            if !official_pkgs.is_empty() {
                let mut ext = col().w_full().gap(8.0).child(
                    row()
                        .w_full()
                        .center_y()
                        .child(
                            text(if en { "Experimental plugins" } else { "实验性插件" })
                                .font(type_s14(500.0))
                                .color(d.text)
                                .grow(1.0),
                        )
                        .child(
                            row()
                                .key("plugins-more")
                                .role("button")
                                .label(if en { "More" } else { "更多" })
                                .focusable(true)
                                .h(28.0)
                                .px(8.0)
                                .gap(4.0)
                                .radius(8.0)
                                .center_y()
                                .hover_fill(d.hover)
                                .child(
                                    text(if en { "More" } else { "更多" })
                                        .font(type_s14(400.0))
                                        .color(d.secondary),
                                )
                                .child(icon(&icons::CHEVRON_RIGHT, 14.0).color(d.secondary))
                                .on_press(|s: &mut State| {
                                    s.plugins_ui.more_list = true;
                                    s.plugins_ui.selected_bundle = None;
                                    s.plugins_ui.selected_official = None;
                                }),
                        ),
                );
                let mut ext_cards = col().w_full().gap(2.0);
                for b in official_pkgs.iter().filter(|b| official_plugin_on_main(b, s.plugins_ui.bundle_desired(&b.name))) {
                    ext_cards = ext_cards.child(render_installed_bundle_row(
                        b,
                        s.plugins_ui.bundle_desired(&b.name),
                        &s.locale,
                        d,
                    ));
                }
                ext = ext.child(ext_cards);
                canvas = canvas.child(ext);
            }

            if !mine.is_empty() {
                let mut installed_sec = col().w_full().gap(8.0).child(
                    text(if en { "Installed plugins" } else { "已安装插件" })
                        .font(type_s14(500.0))
                        .color(d.text),
                );
                let mut installed_cards = col().w_full().gap(2.0);
                for b in &mine {
                    installed_cards = installed_cards.child(render_installed_bundle_row(
                        b,
                        s.plugins_ui.bundle_desired(&b.name),
                        &s.locale,
                        d,
                    ));
                }
                installed_sec = installed_sec.child(installed_cards);
                canvas = canvas.child(installed_sec);
            }

            if basic_count == 0 && official_pkgs.is_empty() && mine.is_empty() {
                canvas = canvas.child(
                    text(if en { "No plugins are installed yet." } else { "还没有安装任何插件。" })
                        .font(type_xs13(400.0))
                        .color(d.tertiary),
                );
            }
        }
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
    let en = crate::i18n::is_en(&s.locale);
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let p = &s.plugins_ui;

    let mut body = col().w_full().px(20.0).pb(20.0).gap(12.0);
    body = body.child(
        text(if en {
            "Enter an npm package name, tarball/tgz, GitHub URL, or local directory path"
        } else {
            "输入 npm 包名、npm tarball / tgz、GitHub 地址或本机目录路径"
        })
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
                    .single_line()
                    .color(d.text)
                    .placeholder(
                        if en {
                            "e.g. dsh-plugin-whale-pet"
                        } else {
                            "例如 dsh-plugin-whale-pet"
                        },
                        d.caption,
                    )
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut State| &mut s.plugins_ui.install_spec_edit)
                    .on_input_change(|s: &mut State, _| {
                        s.plugins_ui.inspect_result = None;
                        s.plugins_ui.install_result = None;
                        s.plugins_ui.install_registry_override = None;
                    }),
            ),
    );

    let mut reg_row = row().w_full().gap(6.0).flex_wrap().center_y();
    reg_row = reg_row.child(
        text(if en { "Registry: " } else { "安装源：" })
            .font(type_t11(500.0))
            .color(d.secondary),
    );
    for (mode, lbl) in [
        ("default", if en { "Default registry" } else { "默认安装源" }),
        ("official", if en { "Official npm registry" } else { "npm 官方源" }),
        ("npmmirror", if en { "Mainland China mirror" } else { "中国大陆镜像源" }),
        ("custom", if en { "Custom address" } else { "自定义地址" }),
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
            text(if en {
                format!("Current default: {resolved}")
            } else {
                format!("当前默认源：{resolved}")
            })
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
                        .single_line()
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
                    if en { "Hide install guide" } else { "收起安装引导" }
                } else if en {
                    "Install guide & example"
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
                            text(if en {
                                "Example: dsh-plugin-whale-pet"
                            } else {
                                "示例：dsh-plugin-whale-pet"
                            })
                            .font(mono_style(11.5, 15.0))
                            .color(d.text),
                        )
                        .child(spacer())
                        .child(
                            chip_btn(
                                "install-fill-ex".into(),
                                if en { "Use example" } else { "填入示例" }.into(),
                                false,
                                d,
                            )
                            .on_press(|s: &mut State| {
                                s.plugins_ui.install_spec_edit =
                                    text_edit_from("dsh-plugin-whale-pet");
                            }),
                        ),
                )
                .child(
                    text(if en {
                        "Security note: verify the plugin source is trusted. Plugins run locally with your permissions, and untrusted plugins may damage DeepSeek Harness."
                    } else {
                        "安全提示：请确认插件来源可信。插件在本机以你的权限运行，来源不明的插件可能损坏 DeepSeek Harness。"
                    })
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
                    let name = v
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(if en { "plugin" } else { "插件包" });
                    let ver = v.get("version").and_then(Value::as_str).unwrap_or("");
                    let desc = v.get("description").and_then(Value::as_str).unwrap_or("");
                    if en {
                        format!("Check passed: {name} {ver} {desc}")
                    } else {
                        format!("检查通过：{name} {ver} {desc}")
                    }
                } else {
                    let reason = v
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or(if en { "Check failed" } else { "未通过检查" });
                    if en {
                        format!("Check rejected: {reason}")
                    } else {
                        format!("检查被拒：{reason}")
                    }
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

    if p.installing {
        body = body.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(8.0)
                .radius(10.0)
                .center_y()
                .fill(d.blue_bg)
                .child(icon(&icons::PLUGIN_PINWHEEL, 13.0).color(d.blue))
                .child(
                    text(if en {
                        "Downloading and installing plugin bundle…"
                    } else {
                        "正在下载并安装插件包…"
                    })
                    .font(type_xxs12(500.0))
                    .color(d.blue),
                ),
        );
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
                                text(if en {
                                    format!(
                                        "The following dependencies request build scripts: {}",
                                        pending_builds.join(", ")
                                    )
                                } else {
                                    format!("以下依赖请求执行构建脚本：{}", pending_builds.join(", "))
                                })
                                .font(type_t11(500.0))
                                .color(d.warn_label)
                                .wrap(),
                            )
                            .child(
                                chip_btn(
                                    "install-approve-builds".into(),
                                    if en {
                                        "Allow builds & retry install"
                                    } else {
                                        "允许构建并重试安装"
                                    }
                                    .into(),
                                    true,
                                    d,
                                )
                                .on_press(move |s: &mut State| {
                                    s.start_plugin_install(Some(pb.clone()));
                                }),
                            ),
                    );
                } else {
                    let status = v.get("application").and_then(Value::as_str).unwrap_or("applied");
                    let show = install_result_message(v, en);
                    let mut res_row = row()
                        .w_full()
                        .gap(10.0)
                        .center_y()
                        .child(
                            text(show)
                                .font(type_xxs12(400.0))
                                .color(if status == "failed" {
                                    d.error
                                } else if status == "cancelled" {
                                    d.secondary
                                } else {
                                    d.success
                                })
                                .grow(1.0)
                                .wrap(),
                        );
                    if !matches!(status, "failed" | "cancelled") {
                        let bname = v
                            .get("bundle")
                            .or_else(|| v.get("bundleName"))
                            .or_else(|| v.get("name"))
                            .and_then(Value::as_str)
                            .filter(|x| !x.is_empty())
                            .map(str::to_string)
                            .or_else(|| {
                                p.inspect_result
                                    .as_ref()
                                    .and_then(|r| r.as_ref().ok())
                                    .and_then(|iv| iv.get("name"))
                                    .and_then(Value::as_str)
                                    .filter(|x| !x.is_empty())
                                    .map(str::to_string)
                            })
                            .unwrap_or_else(|| p.install_spec_edit.text.trim().to_string());
                        if !bname.is_empty() {
                            res_row = res_row.child(
                                chip_btn(
                                    "install-enable-now".into(),
                                    if en { "Enable now" } else { "立即启用" }.into(),
                                    true,
                                    d,
                                )
                                .on_press(move |s: &mut State| {
                                    s.plugins_ui.pending_bundles.insert(bname.clone(), TogglePending::InFlight { desired: true });
                                    s.send(Cmd::SetBundleEnabled {
                                        name: bname.clone(),
                                        enabled: true,
                                    });
                                    s.plugins_ui.install_open = false;
                                }),
                            );
                        }
                    }
                    body = body.child(res_row);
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
                    if p.inspecting {
                        if en { "Checking…" } else { "检查中…" }
                    } else if en {
                        "Check"
                    } else {
                        "检查"
                    },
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
                btn_md(
                    "install-cancel-btn".into(),
                    if en { "Cancel install" } else { "取消安装" },
                    false,
                    d,
                )
                .on_press(|s: &mut State| {
                    let req = s.plugins_ui.install_req_id.clone();
                    if !req.is_empty() {
                        s.send(Cmd::CancelPluginInstall { request_id: req });
                    }
                })
            } else {
                btn_md("install-run-btn".into(), if en { "Install" } else { "安装" }, true, d)
                    .on_press(|s: &mut State| s.start_plugin_install(None))
            }),
    );

    Dialog::new(
        "install-plugin-dialog",
        if en { "Add plugin" } else { "添加插件" },
    )
    .open(true)
    .fit()
    .width(520.0)
    .close_label(if en { "Close add plugin dialog" } else { "关闭添加插件" })
    .on_close(|s: &mut State| s.plugins_ui.install_open = false)
    .child(body)
    .build(&kit, layers);
}

// ═════════════════════════════════════════════════════════════════════════════
// 自动化任务页面（@deepseek-ai/dsh-client-ui-schedule 1:1）
// ═════════════════════════════════════════════════════════════════════════════

fn fmt_interval_in(secs: u64, en: bool) -> String {
    if secs >= 3600 {
        let h = secs / 3600;
        let rem_m = (secs % 3600) / 60;
        let rem_s = secs % 60;
        if rem_m == 0 && rem_s == 0 {
            if en {
                if h == 1 { "1 hour".into() } else { format!("{h} hours") }
            } else {
                format!("{h} 小时")
            }
        } else if rem_s == 0 {
            if en { format!("{h}h {rem_m}m") } else { format!("{h} 小时 {rem_m} 分钟") }
        } else if en {
            format!("{h}h {rem_m}m {rem_s}s")
        } else {
            format!("{h} 小时 {rem_m} 分 {rem_s} 秒")
        }
    } else if secs >= 60 {
        let m = secs / 60;
        let rem_s = secs % 60;
        if rem_s == 0 {
            if en {
                if m == 1 { "1 minute".into() } else { format!("{m} minutes") }
            } else {
                format!("{m} 分钟")
            }
        } else if en {
            format!("{m}m {rem_s}s")
        } else {
            format!("{m} 分 {rem_s} 秒")
        }
    } else if en {
        if secs == 1 { "1 second".into() } else { format!("{secs} seconds") }
    } else {
        format!("{secs} 秒")
    }
}

fn weekday_in(day: u8, en: bool) -> &'static str {
    if en {
        match day % 7 {
            0 => "Sun",
            1 => "Mon",
            2 => "Tue",
            3 => "Wed",
            4 => "Thu",
            5 => "Fri",
            _ => "Sat",
        }
    } else {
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
}

pub(crate) fn normalize_schedule_time_hms(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.split(':').count() == 2 {
        format!("{trimmed}:00")
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn format_schedule_frequency_in(s: &ScheduleEntryDto, locale: &str) -> String {
    let en = crate::i18n::is_en(locale);
    match s.kind.as_str() {
        "after" => match s.after_seconds {
            Some(sec) => {
                let dur = fmt_interval_in(sec, en);
                if en {
                    format!("Once (after {dur})")
                } else {
                    format!("仅一次（创建后 {dur}）")
                }
            }
            None => if en { "Once" } else { "仅一次" }.to_string(),
        },
        "at" => if en { "Once" } else { "仅一次" }.to_string(),
        "every" => {
            let dur = fmt_interval_in(s.every_seconds.unwrap_or(60), en);
            if en { format!("Every {dur}") } else { format!("每 {dur}") }
        }
        "daily" => if en {
            format!("Daily {}", s.time)
        } else {
            format!("每天 {}", s.time)
        },
        "weekly" => {
            let days = s
                .weekdays
                .iter()
                .map(|w| {
                    let wd = weekday_in(*w, en);
                    if en { wd.to_string() } else { format!("周{wd}") }
                })
                .collect::<Vec<_>>()
                .join(if en { ", " } else { "、" });
            if en {
                format!("Weekly {days} {}", s.time)
            } else {
                format!("每周 {days} {}", s.time)
            }
        }
        "cron" => format!("Cron {}", s.expression),
        "rrule" => format!("RRule {}", s.rrule),
        other => other.to_string(),
    }
}

#[cfg(test)]
pub(crate) fn format_schedule_frequency(s: &ScheduleEntryDto) -> String {
    format_schedule_frequency_in(s, "zh")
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
            "paused" => it.status == "paused",
            "ended" => it.status != "active" && it.status != "paused",
            "inactive" => it.status != "active",
            _ => true,
        })
        .filter(|it| {
            q.is_empty()
                || it.title.to_lowercase().contains(&q)
                || it.prompt.to_lowercase().contains(&q)
                || it.session_id.to_lowercase().contains(&q)
        })
        .collect()
}

fn schedule_status_meta(status: &str, en: bool, d: Dsw) -> (&'static str, Color, Color) {
    match status {
        "active" => (if en { "Enabled" } else { "已开启" }, d.success, d.success_bg),
        "paused" => (if en { "Paused" } else { "已暂停" }, d.warn_label, d.warn_bg),
        _ => (if en { "Ended" } else { "已结束" }, d.secondary, d.module_platform),
    }
}

fn open_new_schedule_session(s: &mut State, tx: &mut rune::Tx) {
    s.view_schedules = false;
    s.schedule_ui.create_menu_open = false;
    let on_blank = s
        .selected
        .as_ref()
        .is_some_and(|sid| s.sessions.iter().any(|x| &x.id == sid && x.blank));
    if s.selected.is_some() && !on_blank {
        let cwd = s.current_cwd();
        s.create_or_reuse_blank_session(cwd);
    }
    let prompt = crate::i18n::tr(
        &s.locale,
        "请根据需求创建一个自动化任务。",
        "Please create an automation task based on the requirements.",
    );
    s.input = text_edit_from(prompt);
    tx.focus("composer", false);
}

fn clear_ended_schedules_dialog(s: &State, ended_count: usize, layers: &mut Vec<El>) {
    if !s.schedule_ui.clear_ended_confirm {
        return;
    }
    let en = crate::i18n::is_en(&s.locale);
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let title = if en {
        format!("Clear {ended_count} ended tasks?")
    } else {
        format!("清除 {ended_count} 个已结束任务？")
    };
    let body = col()
        .w_full()
        .px(20.0)
        .pb(20.0)
        .gap(16.0)
        .child(
            text(if en {
                "These tasks and their run records will be permanently deleted. Active or paused tasks, original sessions, and queued messages are not affected."
            } else {
                "这些任务及其运行记录将被永久删除，已开启或已暂停的任务、原会话和已排队消息等不受影响。"
            })
            .font(type_xxs12(400.0))
            .color(d.secondary)
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(spacer())
                .child(
                    chip_btn(
                        "sch-clear-cancel".into(),
                        if en { "Cancel" } else { "取消" }.into(),
                        false,
                        d,
                    )
                    .on_press(|s: &mut State| s.schedule_ui.clear_ended_confirm = false),
                )
                .child(
                    row()
                        .key("sch-clear-confirm")
                        .role("button")
                        .label(if en { "Confirm clear" } else { "确认清除" })
                        .focusable(true)
                        .h(30.0)
                        .px(14.0)
                        .radius(10.0)
                        .center()
                        .fill(d.error)
                        .child(
                            text(if en { "Confirm clear" } else { "确认清除" })
                                .font(type_xxs12(500.0))
                                .color(Color::WHITE),
                        )
                        .on_press(|s: &mut State| {
                            s.schedule_ui.clear_ended_confirm = false;
                            s.send(Cmd::ClearInactiveSchedules);
                        }),
                ),
        );
    Dialog::new("sch-clear-ended-dialog", title)
        .open(true)
        .fit()
        .width(440.0)
        .close_label(if en { "Close clear confirmation" } else { "关闭清理确认" })
        .on_close(|s: &mut State| s.schedule_ui.clear_ended_confirm = false)
        .child(body)
        .build(&kit, layers);
}

pub(crate) fn fmt_schedule_ts(raw: &str) -> String {
    let t = raw.trim();
    if let Some((d, rest)) = t.split_once('T')
        && d.len() == 10
        && rest.len() >= 5
    {
        return format!("{d} {}", &rest[..5]);
    }
    t.to_string()
}

pub(crate) fn schedule_page(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let ended_count = s
        .schedule_ui
        .items
        .as_ref()
        .map(|items| {
            items
                .iter()
                .filter(|it| it.status != "active" && it.status != "paused")
                .count()
        })
        .unwrap_or(0);

    clear_ended_schedules_dialog(s, ended_count, layers);

    let mut create_menu = Menu::new("sch-create-menu")
        .label(if en { "Choose a creation method" } else { "选择创建方式" })
        .trigger(
            row()
                .key("sch-create-more-vis")
                .w(26.0)
                .h(32.0)
                .center()
                .corners([0.0, 10.0, 10.0, 0.0])
                .fill(d.brand_primary)
                .hover_fill(d.brand_primary_hover)
                .border_sides([0.0, 0.0, 0.0, 0.5], Color::WHITE.alpha(0.25))
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(d.inverted_fg)),
        )
        .open(s.schedule_ui.create_menu_open)
        .placement(Placement::BottomEnd)
        .min_width(196.0)
        .item(
            MenuItem::new(if en { "Create in a session" } else { "在会话中创建" })
                .key("sch-create-in-chat")
                .lead(icon(&icons::PLUS, 14.0).color(d.menu_icon))
                .on_select_tx(|s: &mut State, tx| open_new_schedule_session(s, tx)),
        )
        .item(
            MenuItem::new(if en { "Refresh" } else { "刷新" })
                .key("sch-create-refresh")
                .lead(icon(&icons::REFRESH, 14.0).color(d.menu_icon))
                .on_select(|s: &mut State| {
                    s.schedule_ui.create_menu_open = false;
                    s.schedule_ui.loading = true;
                    s.send(Cmd::FetchSchedules);
                }),
        );
    if ended_count > 0 {
        create_menu = create_menu.separator_keyed("sch-create-sep").item(
            MenuItem::new(if en { "Clear all ended tasks" } else { "清除全部已结束任务" })
                .key("sch-create-clear-ended")
                .lead(icon(&icons::TRASH, 14.0).color(d.error))
                .danger(true)
                .on_select(|s: &mut State| {
                    s.schedule_ui.create_menu_open = false;
                    s.schedule_ui.clear_ended_confirm = true;
                }),
        );
    }
    let create_menu_btn = create_menu
        .on_close(|s: &mut State| s.schedule_ui.create_menu_open = false)
        .build(&kit, layers)
        .role("button")
        .label(if en { "Choose a creation method" } else { "选择创建方式" })
        .focusable(true)
        .on_press(|s: &mut State| {
            let was = s.schedule_ui.create_menu_open;
            crate::close_all_popovers(s);
            s.schedule_ui.create_menu_open = !was;
        });

    let split_new = row()
        .center_y()
        .child(
            row()
                .key("sch-new-btn")
                .role("button")
                .label(crate::i18n::tr(&s.locale, "新建", "New"))
                .focusable(true)
                .h(32.0)
                .px(12.0)
                .gap(5.0)
                .corners([10.0, 0.0, 0.0, 10.0])
                .center_y()
                .fill(d.brand_primary)
                .hover_fill(d.brand_primary_hover)
                .child(icon(&icons::PLUS, 13.0).color(d.inverted_fg))
                .child(
                    text(crate::i18n::tr(&s.locale, "新建", "New"))
                        .font(type_xxs12(500.0))
                        .color(d.inverted_fg),
                )
                .on_press_tx(|s: &mut State, tx| open_new_schedule_session(s, tx)),
        )
        .child(create_menu_btn);

    let mut left_pane = col().grow(11.0).min_w(0.0).h_full();
    left_pane = left_pane.child(
        row()
            .w_full()
            .px(20.0)
            .pt(18.0)
            .pb(12.0)
            .gap(8.0)
            .center_y()
            .child(
                text(if en { "Automation tasks" } else { "自动化任务" })
                    .font(type_s20(600.0))
                    .color(d.text),
            )
            .child(spacer())
            .child(
                row()
                    .key("sch-refresh-btn")
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "刷新", "Refresh"))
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
            .child(split_new)
            .child(
                btn_md(
                    "sch-close-btn".into(),
                    crate::i18n::tr(&s.locale, "← 返回", "← Back"),
                    false,
                    d,
                )
                .on_press(|s: &mut State| s.view_schedules = false),
            ),
    );

    // Segmented filter tabs + 36px search input (official order: active, paused, ended, all)
    let mut seg = row()
        .px(3.0)
        .py(3.0)
        .gap(2.0)
        .radius(10.0)
        .fill(d.layer_1)
        .border(0.5, d.border_l2);
    for (st_id, st_lbl) in [
        ("active", if en { "Enabled" } else { "已开启" }),
        ("paused", if en { "Paused" } else { "已暂停" }),
        ("ended", if en { "Ended" } else { "已结束" }),
        ("all", if en { "All" } else { "全部" }),
    ] {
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

    let mut search_row = row()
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
                        .single_line()
                        .color(d.text)
                        .placeholder(if en { "Search automation tasks" } else { "搜索自动化任务" }, d.caption)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(|s: &mut State| &mut s.schedule_ui.search_edit),
                )
                .child(if !s.schedule_ui.search_edit.text.is_empty() {
                    row()
                        .key("sch-search-clear")
                        .role("button")
                        .label(if en { "Clear search" } else { "清空搜索" })
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .radius(6.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 11.0).color(d.secondary))
                        .on_press(|s: &mut State| {
                            s.schedule_ui.search_edit = TextEdit::default();
                        })
                        .into()
                } else {
                    el()
                }),
        );
    if s.schedule_ui.status_filter != "active" && ended_count > 0 {
        let more_btn = Menu::new("sch-catalog-more-menu")
            .label(if en { "More task actions" } else { "更多任务操作" })
            .trigger(
                row()
                    .key("sch-catalog-more-vis")
                    .w(36.0)
                    .h(36.0)
                    .radius(10.0)
                    .center()
                    .fill(d.layer_1)
                    .border(0.5, d.border_l2)
                    .hover_fill(d.hover)
                    .child(icon(&icons::ELLIPSIS, 15.0).color(d.secondary)),
            )
            .open(s.schedule_ui.more_menu_open)
            .placement(Placement::BottomEnd)
            .item(
                MenuItem::new(if en { "Clear all ended tasks" } else { "清除全部已结束任务" })
                    .key("sch-catalog-clear-ended")
                    .lead(icon(&icons::TRASH, 14.0).color(d.error))
                    .danger(true)
                    .on_select(|s: &mut State| {
                        s.schedule_ui.more_menu_open = false;
                        s.schedule_ui.clear_ended_confirm = true;
                    }),
            )
            .on_close(|s: &mut State| s.schedule_ui.more_menu_open = false)
            .build(&kit, layers)
            .role("button")
            .label(if en { "More task actions" } else { "更多任务操作" })
            .focusable(true)
            .on_press(|s: &mut State| {
                let was = s.schedule_ui.more_menu_open;
                crate::close_all_popovers(s);
                s.schedule_ui.more_menu_open = !was;
            });
        search_row = search_row.child(more_btn);
    }

    left_pane = left_pane.child(search_row);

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
                        .child(text(if en { "Loading schedules…" } else { "正在加载任务…" }).font(type_s14(400.0)).color(d.tertiary)),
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
                        .child(text(if en { "Failed to load schedules" } else { "无法加载任务" }).font(type_s14(500.0)).color(d.error))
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
        let is_truly_empty = items.is_empty();
        let empty_msg = if !s.schedule_ui.search_edit.text.trim().is_empty() {
            if en { "No matching tasks" } else { "没有匹配的自动化任务" }
        } else if is_truly_empty {
            if en {
                "No tasks yet. Tasks created in your sessions appear here."
            } else {
                "还没有自动化任务，在会话中创建的任务会显示在这里"
            }
        } else {
            match s.schedule_ui.status_filter.as_str() {
                "active" => if en { "No active automation tasks" } else { "没有已开启的自动化任务" },
                "paused" => if en { "No paused automation tasks" } else { "没有已暂停的自动化任务" },
                "ended" | "inactive" => if en { "No ended automation tasks" } else { "没有已结束的自动化任务" },
                _ => if en { "No matching tasks" } else { "没有匹配的自动化任务" },
            }
        };
        let mut empty_col = col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(12.0)
            .child(text(empty_msg).font(type_s14(400.0)).color(d.tertiary));
        if is_truly_empty {
            empty_col = empty_col.child(
                row()
                    .key("sch-empty-create-cta")
                    .role("button")
                    .label(if en { "Create automation in current chat" } else { "在当前会话创建自动化任务" })
                    .focusable(true)
                    .h(34.0)
                    .px(14.0)
                    .gap(6.0)
                    .radius(10.0)
                    .center_y()
                    .fill(d.brand_primary)
                    .hover_fill(d.brand_primary_hover)
                    .child(icon(&icons::PLUS, 13.0).color(d.inverted_fg))
                    .child(text(if en { "Create task in chat" } else { "在会话中创建任务" }).font(type_xs13(500.0)).color(d.inverted_fg))
                    .on_press_tx(|s: &mut State, tx| {
                        s.view_schedules = false;
                        s.schedule_ui.editing = false;
                        if s.input.text.trim().is_empty() {
                            let msg = crate::i18n::tr(
                                &s.locale,
                                "帮我创建一个定时任务：",
                                "Help me create a scheduled task: ",
                            );
                            s.input.insert(msg);
                        }
                        tx.focus("composer", false);
                    }),
            );
        }
        return row()
            .key("schedules-page")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(d.base)
            .child(left_pane.child(empty_col))
            .into();
    }

    let selected_id = if s.schedule_ui.detail_dismissed {
        s.schedule_ui
            .selected_id
            .as_deref()
            .filter(|sid| filtered.iter().any(|x| x.id == *sid))
    } else {
        Some(
            s.schedule_ui
                .selected_id
                .as_deref()
                .filter(|sid| filtered.iter().any(|x| x.id == *sid))
                .unwrap_or_else(|| filtered[0].id.as_str()),
        )
    };

    let mut list_col = col().w_full().px(16.0).pb(20.0).gap(4.0);
    for it in &filtered {
        let on = selected_id == Some(it.id.as_str());
        let (st_lbl, st_fg, st_bg) = schedule_status_meta(&it.status, en, d);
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
                                .fill(st_bg)
                                .child(text(st_lbl).font(type_t11(500.0)).color(st_fg)),
                        ),
                )
                .child(
                    text(if it.scheduled_at.is_empty() {
                        format_schedule_frequency_in(it, &s.locale)
                    } else if en {
                        format!("{} · Next {}", format_schedule_frequency_in(it, &s.locale), it.scheduled_at)
                    } else {
                        format!("{} · 下次 {}", format_schedule_frequency_in(it, &s.locale), it.scheduled_at)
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
                    s.schedule_ui.detail_dismissed = false;
                    s.schedule_ui.editing = false;
                    s.schedule_ui.delete_confirm_id = None;
                    if s.schedule_ui.detail_tab == "history"
                        && !s.schedule_ui.history.contains_key(&id_sel)
                    {
                        s.schedule_ui.history_loading.insert(id_sel.clone());
                        s.schedule_ui.history_errors.remove(&id_sel);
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

    if let Some(sel_id) = selected_id
        && let Some(item) = filtered.iter().copied().find(|x| x.id == sel_id)
    {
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
    } else {
        row()
            .key("schedules-page")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(d.base)
            .child(left_pane)
            .into()
    }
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
    let en = crate::i18n::is_en(&s.locale);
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
            underline_tab("sch-tab-rule", if en { "Rule" } else { "规则" }, tab != "history", d)
                .on_press(|s: &mut State| s.schedule_ui.detail_tab = "rule".to_string()),
        )
        .child(
            underline_tab("sch-tab-hist", if en { "Run history" } else { "任务运行记录" }, tab == "history", d).on_press(
                move |s: &mut State| {
                    s.schedule_ui.detail_tab = "history".to_string();
                    if !s.schedule_ui.history.contains_key(&id_hist) {
                        s.schedule_ui.history_loading.insert(id_hist.clone());
                        s.schedule_ui.history_errors.remove(&id_hist);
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
            chip_btn(
                "sch-jump-session".into(),
                if en { "Open chat" } else { "打开原会话" }.into(),
                false,
                d,
            )
            .on_press(move |s: &mut State| {
                s.view_schedules = false;
                s.select_session(jump_sid.clone());
            }),
        );
    }
    header_bar = header_bar.child(
        row()
            .key("sch-detail-close")
            .role("button")
            .label(if en { "Close detail" } else { "关闭详情" })
            .focusable(true)
            .w(28.0)
            .h(28.0)
            .radius(8.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CLOSE, 13.0).color(d.secondary))
            .on_press(|s: &mut State| {
                s.schedule_ui.detail_dismissed = true;
                s.schedule_ui.selected_id = None;
                s.schedule_ui.editing = false;
                s.schedule_ui.delete_confirm_id = None;
            }),
    );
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
            ("every", if en { "Every" } else { "每隔" }),
            ("daily", if en { "Daily" } else { "每天" }),
            ("weekly", if en { "Weekly" } else { "每周" }),
            ("cron", "Cron"),
            ("rrule", "RRule"),
            ("at", if en { "Once" } else { "单次" }),
        ] {
            let on = s.schedule_ui.edit_kind == k;
            let k_s = k.to_string();
            kinds = kinds.child(
                chip_btn(format!("sch-ed-kind-{k}"), kl.to_string(), on, d).on_press(move |s: &mut State| {
                    s.schedule_ui.edit_kind = k_s.clone();
                    s.schedule_ui.edit_error = None;
                }),
            );
        }
        let expected_updated_at = item.updated_at.clone();
        let ed_id = item.id.clone();

        let arg_placeholder = match s.schedule_ui.edit_kind.as_str() {
            "every" => if en {
                "Interval seconds (>= 60, e.g. 1800)"
            } else {
                "间隔秒数（>= 60，例如 1800）"
            },
            "daily" | "weekly" => if en {
                "Time (HH:MM, e.g. 09:00)"
            } else {
                "执行时间（HH:MM，例如 09:00）"
            },
            "cron" => if en {
                "5-field Cron (e.g. 0 9 * * 1-5)"
            } else {
                "5 段 Cron 表达式（例如 0 9 * * 1-5）"
            },
            "rrule" => if en {
                "RRule string (e.g. FREQ=WEEKLY;BYDAY=MO,WE,FR)"
            } else {
                "RRule 规则字符串（例如 FREQ=WEEKLY;BYDAY=MO,WE,FR）"
            },
            "at" => if en {
                "Date/time (YYYY-MM-DD HH:MM or ISO)"
            } else {
                "日期时间（YYYY-MM-DD HH:MM 或 ISO 时间）"
            },
            _ => if en { "Schedule argument" } else { "时间参数" },
        };

        let mut ed_card = col()
            .w_full()
            .px(16.0)
            .py(16.0)
            .gap(10.0)
            .radius(16.0)
            .fill(d.layer_1)
            .border(0.5, d.blue)
            .child(
                text(if en { "Edit schedule" } else { "编辑自动化任务" })
                    .font(type_xs13(600.0))
                    .color(d.text),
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
                        text_input(&s.schedule_ui.edit_title, type_xxs12(400.0))
                            .key("sch-edit-title")
                            .single_line()
                            .color(d.text)
                            .placeholder(if en { "Schedule title" } else { "自动化任务名称" }, d.caption)
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.schedule_ui.edit_title),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .min_h(56.0)
                    .px(10.0)
                    .py(6.0)
                    .radius(10.0)
                    .fill(d.base)
                    .border(0.5, d.border_l3)
                    .child(rune::auto_grow(
                        text_input(&s.schedule_ui.edit_prompt, type_xxs12(400.0).lh(18.0))
                            .key("sch-edit-prompt")
                            .color(d.text)
                            .placeholder(if en { "Schedule prompt" } else { "自动化任务内容" }, d.caption)
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.schedule_ui.edit_prompt),
                        2,
                        6,
                    )),
            )
            .child(kinds);

        if s.schedule_ui.edit_kind == "weekly" {
            let mut wd_row = row().w_full().gap(6.0).flex_wrap().center_y();
            let is_workdays = {
                let mut cur = s.schedule_ui.edit_weekdays.clone();
                cur.sort();
                cur == vec![1, 2, 3, 4, 5]
            };
            wd_row = wd_row.child(
                chip_btn(
                    "sch-ed-wd-weekdays".into(),
                    if en { "Weekdays (Mon–Fri)" } else { "工作日" }.into(),
                    is_workdays,
                    d,
                )
                .on_press(|s: &mut State| {
                    s.schedule_ui.edit_error = None;
                    s.schedule_ui.edit_weekdays = vec![1, 2, 3, 4, 5];
                }),
            );
            for (wd_num, wd_lbl) in [
                (1u8, if en { "Mon" } else { "周一" }),
                (2, if en { "Tue" } else { "周二" }),
                (3, if en { "Wed" } else { "周三" }),
                (4, if en { "Thu" } else { "周四" }),
                (5, if en { "Fri" } else { "周五" }),
                (6, if en { "Sat" } else { "周六" }),
                (7, if en { "Sun" } else { "周日" }),
            ] {
                let on = s.schedule_ui.edit_weekdays.contains(&wd_num);
                wd_row = wd_row.child(
                    chip_btn(format!("sch-ed-wd-{wd_num}"), wd_lbl.to_string(), on, d).on_press(
                        move |s: &mut State| {
                            s.schedule_ui.edit_error = None;
                            if let Some(pos) = s.schedule_ui.edit_weekdays.iter().position(|d| *d == wd_num) {
                                s.schedule_ui.edit_weekdays.remove(pos);
                            } else {
                                s.schedule_ui.edit_weekdays.push(wd_num);
                                s.schedule_ui.edit_weekdays.sort();
                            }
                        },
                    ),
                );
            }
            ed_card = ed_card.child(wd_row);
        }

        ed_card = ed_card.child(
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
                                .single_line()
                                .color(d.text)
                                .placeholder(arg_placeholder, d.caption)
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
                                .single_line()
                                .color(d.text)
                                .placeholder(if en { "Time zone" } else { "时区" }, d.caption)
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.schedule_ui.edit_tz_edit),
                        ),
                ),
        );
        if let Some(err) = &s.schedule_ui.edit_error {
            ed_card = ed_card.child(
                text(err.clone())
                    .font(type_t11(500.0))
                    .color(d.error)
                    .wrap(),
            );
        }
        ed_card = ed_card.child(
            row()
                .w_full()
                .gap(8.0)
                .child(spacer())
                .child(
                    btn_md("sch-ed-cancel".into(), if en { "Cancel" } else { "取消" }, false, d).on_press(|s: &mut State| {
                        s.schedule_ui.editing = false;
                        s.schedule_ui.edit_error = None;
                    }),
                )
                .child(btn_md("sch-ed-save".into(), if en { "Save" } else { "保存" }, true, d).on_press(
                    move |s: &mut State| {
                        let en = crate::i18n::is_en(&s.locale);
                        let t = s.schedule_ui.edit_title.text.trim().to_string();
                        let p = s.schedule_ui.edit_prompt.text.trim().to_string();
                        let arg = s.schedule_ui.edit_arg_edit.text.trim().to_string();
                        let tz = s.schedule_ui.edit_tz_edit.text.trim().to_string();
                        let tz = if tz.is_empty() {
                            local_timezone_fallback()
                        } else {
                            tz
                        };
                        let valid_hms = |raw: &str| -> bool {
                            let mut it = raw.trim().split(':');
                            let Some(h) = it.next().and_then(|x| x.parse::<u8>().ok()) else {
                                return false;
                            };
                            let Some(m) = it.next().and_then(|x| x.parse::<u8>().ok()) else {
                                return false;
                            };
                            let sec_ok = match it.next() {
                                Some(sv) => sv.parse::<u8>().ok().is_some_and(|s| s < 60),
                                None => true,
                            };
                            it.next().is_none() && h < 24 && m < 60 && sec_ok
                        };
                        let valid_date = |d: &str| -> bool {
                            let parts: Vec<&str> = d.split('-').collect();
                            parts.len() == 3
                                && parts[0].len() == 4
                                && parts[1].len() == 2
                                && parts[2].len() == 2
                                && parts.iter().all(|seg| seg.chars().all(|c| c.is_ascii_digit()))
                        };
                        let change = match s.schedule_ui.edit_kind.as_str() {
                            "every" => match arg.parse::<u64>() {
                                Ok(sec) if sec >= 60 => Ok(Some(json!({"kind": "every", "every_seconds": sec}))),
                                _ => Err(if en {
                                    "Enter an integer >= 60 seconds"
                                } else {
                                    "间隔秒数请填写不少于 60 的整数"
                                }
                                .to_string()),
                            },
                            "daily" => {
                                if valid_hms(&arg) {
                                    Ok(Some(json!({
                                        "kind": "daily",
                                        "daily": {"time": normalize_schedule_time_hms(&arg), "time_zone": tz}
                                    })))
                                } else {
                                    Err(if en {
                                        "Enter a valid time (HH:MM, e.g. 09:00)"
                                    } else {
                                        "请输入有效时间（HH:MM，如 09:00）"
                                    }
                                    .to_string())
                                }
                            }
                            "weekly" => {
                                let (wds, tm_str) = if let Some((ds, tm)) = arg.split_once('|') {
                                    let parsed: Vec<u8> = ds
                                        .split(',')
                                        .filter_map(|x| x.trim().parse::<u8>().ok())
                                        .map(|d| if d == 0 { 7 } else { d })
                                        .filter(|d| (1..=7).contains(d))
                                        .collect();
                                    (parsed, tm.trim())
                                } else {
                                    (s.schedule_ui.edit_weekdays.clone(), arg.as_str())
                                };
                                if wds.is_empty() {
                                    Err(if en {
                                        "Select at least one weekday"
                                    } else {
                                        "请至少选择一个星期执行日"
                                    }
                                    .to_string())
                                } else if !valid_hms(tm_str) {
                                    Err(if en {
                                        "Enter a valid time (HH:MM, e.g. 09:00)"
                                    } else {
                                        "请输入有效执行时间（HH:MM，如 09:00）"
                                    }
                                    .to_string())
                                } else {
                                    Ok(Some(json!({
                                        "kind": "weekly",
                                        "weekly": {
                                            "time": normalize_schedule_time_hms(tm_str),
                                            "time_zone": tz,
                                            "weekdays": wds
                                        }
                                    })))
                                }
                            }
                            "cron" => {
                                if arg.split_whitespace().count() == 5 {
                                    Ok(Some(json!({"kind": "cron", "cron": {"expression": arg, "time_zone": tz}})))
                                } else {
                                    Err(if en {
                                        "Cron expression must have 5 space-separated fields"
                                    } else {
                                        "Cron 表达式需为 5 段空格分隔格式（分 时 日 月 周）"
                                    }
                                    .to_string())
                                }
                            }
                            "rrule" => {
                                if !arg.trim().is_empty() {
                                    Ok(Some(json!({"kind": "rrule", "rrule": arg.trim()})))
                                } else {
                                    Err(if en {
                                        "RRule string cannot be empty"
                                    } else {
                                        "RRule 规则不能为空"
                                    }
                                    .to_string())
                                }
                            }
                            "at" => {
                                let has_iso_offset = arg.contains('Z')
                                    || arg.split_once('T').is_some_and(|(_, rest)| rest.contains('+') || rest.contains('-'));
                                if has_iso_offset && arg.len() >= 16 {
                                    Ok(Some(json!({"kind": "at", "at": arg})))
                                } else if let Some((dt, tm)) = arg.split_once('T').or_else(|| arg.split_once(' '))
                                    && valid_date(dt.trim())
                                    && valid_hms(tm.trim())
                                {
                                    Ok(Some(json!({
                                        "kind": "at",
                                        "at": {
                                            "date": dt.trim(),
                                            "time": normalize_schedule_time_hms(tm.trim()),
                                            "time_zone": tz
                                        }
                                    })))
                                } else {
                                    Err(if en {
                                        "Enter YYYY-MM-DD HH:MM or ISO timestamp with timezone"
                                    } else {
                                        "请输入 YYYY-MM-DD HH:MM 或带时区的 ISO 时间"
                                    }
                                    .to_string())
                                }
                            }
                            _ => Ok(None),
                        };
                        match change {
                            Err(msg) => {
                                s.schedule_ui.edit_error = Some(msg);
                            }
                            Ok(ch) => {
                                if s.schedule_ui.edit_saving {
                                    return;
                                }
                                s.schedule_ui.edit_error = None;
                                s.schedule_ui.edit_saving = true;
                                s.send(Cmd::UpdateSchedule {
                                    id: ed_id.clone(),
                                    expected_updated_at: expected_updated_at.clone(),
                                    title: if t.is_empty() { None } else { Some(t) },
                                    prompt: if p.is_empty() { None } else { Some(p) },
                                    timing: ch,
                                    active: None,
                                });
                            }
                        }
                    },
                )),
        );
        rule_col = rule_col.child(ed_card);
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
        .child(kv(
            if en { "Status" } else { "状态" },
            schedule_status_meta(&item.status, en, d).0.into(),
            true,
        ))
        .child(kv(
            if en { "Frequency" } else { "提醒频率" },
            format_schedule_frequency_in(item, &s.locale),
            true,
        ))
        .child(kv(
            if en { "Next scheduled" } else { "下次计划时间" },
            if item.scheduled_at.is_empty() {
                "—".into()
            } else {
                item.scheduled_at.clone()
            },
            true,
        ))
        .child(kv(
            if en { "Time zone" } else { "时区" },
            if item.time_zone.is_empty() {
                if en { "Default" } else { "默认" }.into()
            } else {
                item.time_zone.clone()
            },
            true,
        ))
        .child(kv(
            if en { "Task ID" } else { "任务 ID" },
            item.id.clone(),
            item.last_delivery.is_some(),
        ));

    if let Some(last) = &item.last_delivery {
        summary_card = summary_card.child(kv(
            if en { "Last run" } else { "最近执行" },
            last.delivered_at.clone(),
            false,
        ));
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
            .child(
                text(if en { "Prompt" } else { "任务指令" })
                    .font(type_xxs12(500.0))
                    .color(d.tertiary),
            )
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
    let del_expected = item.updated_at.clone();
    let run_id = item.id.clone();
    let toggle_id = item.id.clone();
    let toggle_expected = item.updated_at.clone();

    let mut act = row().w_full().gap(8.0).flex_wrap().center_y().child(spacer());
    act = act.child(
        btn_md("sch-run-now-btn".into(), if en { "Run now" } else { "立即执行" }, false, d)
            .on_press(move |s: &mut State| {
                s.send(Cmd::RunScheduleNow { id: run_id.clone() });
            }),
    );
    if item.status == "active" || item.status == "paused" {
        let next_active = !is_active;
        let lbl = if is_active {
            if en { "Pause" } else { "暂停" }
        } else if en {
            "Resume"
        } else {
            "恢复"
        };
        act = act.child(
            btn_md("sch-toggle-active-btn".into(), lbl, false, d)
                .on_press(move |s: &mut State| {
                    s.send(Cmd::UpdateSchedule {
                        id: toggle_id.clone(),
                        expected_updated_at: toggle_expected.clone(),
                        title: None,
                        prompt: None,
                        timing: None,
                        active: Some(next_active),
                    });
                }),
        );
    }
    act = act.child(
        btn_md("sch-edit-btn".into(), if en { "Edit rule" } else { "编辑规则" }, false, d)
            .on_press(move |s: &mut State| s.begin_edit_schedule(&item_for_edit)),
    );
    act = act.child(
        row()
            .key("sch-del-btn")
            .role("button")
            .label(if en { "Delete schedule" } else { "删除自动化任务" })
            .focusable(true)
            .h(36.0)
            .px(14.0)
            .gap(6.0)
            .radius(12.0)
            .center_y()
            .border(0.5, d.border_l3)
            .hover_fill(d.hover_danger)
            .child(icon(&icons::TRASH, 13.0).color(d.error))
            .child(
                text(if en { "Delete" } else { "删除" })
                    .font(type_s14(400.0))
                    .color(d.error),
            )
            .on_press(move |s: &mut State| {
                s.schedule_ui.delete_confirm_id = Some(del_id.clone());
            }),
    );
    rule_col = rule_col.child(act);

    if s.schedule_ui.delete_confirm_id.as_deref() == Some(item.id.as_str()) {
        let confirm_del = crate::i18n::tr(&s.locale, "确认删除", "Confirm delete");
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
                    text(if en {
                        "Delete this schedule? Chat history stays intact, but the timer rule will be removed."
                    } else {
                        "确定删除该自动化任务？关联会话消息保留，定时规则将被移除。"
                    })
                    .font(type_t11(500.0))
                    .color(d.text)
                    .grow(1.0)
                    .wrap(),
                )
                .child(
                    chip_btn(
                        "sch-del-cancel".into(),
                        if en { "Cancel" } else { "取消" }.into(),
                        false,
                        d,
                    )
                    .on_press(|s: &mut State| s.schedule_ui.delete_confirm_id = None),
                )
                .child(
                    row()
                        .key("sch-del-confirm")
                        .role("button")
                        .label(confirm_del)
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .radius(8.0)
                        .center()
                        .fill(d.error)
                        .child(text(confirm_del).font(type_xxs12(500.0)).color(Color::WHITE))
                        .on_press(move |s: &mut State| {
                            s.schedule_ui.delete_confirm_id = None;
                            s.send(Cmd::DeleteSchedule {
                                id: del_id2.clone(),
                                expected_updated_at: del_expected.clone(),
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
    let en = crate::i18n::is_en(&s.locale);
    let mut c = col().w_full().grow(1.0).min_h(0.0).gap(10.0);
    let id_ref = item.id.clone();
    let sess_ref = item.session_id.clone();
    let id_retry = item.id.clone();
    let sess_retry = item.session_id.clone();

    c = c.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                text(if en { "Saved run history" } else { "已保存的任务运行记录" })
                    .font(type_xs13(600.0))
                    .color(d.secondary),
            )
            .child(spacer())
            .child(
                chip_btn(
                    "sch-hist-refresh".into(),
                    if en { "Refresh" } else { "刷新记录" }.into(),
                    false,
                    d,
                )
                .on_press(move |s: &mut State| {
                    s.schedule_ui.history_loading.insert(id_ref.clone());
                    s.schedule_ui.history_errors.remove(&id_ref);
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

    if s.schedule_ui.history_loading.contains(&item.id) && !s.schedule_ui.history.contains_key(&item.id) {
        return c
            .child(
                text(if en { "Loading run history…" } else { "正在加载任务运行记录…" })
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            )
            .into();
    }
    if let Some(err) = s.schedule_ui.history_errors.get(&item.id) {
        return c
            .child(
                col()
                    .w_full()
                    .gap(8.0)
                    .child(
                        text(if en {
                            format!("Failed to load run history: {err}")
                        } else {
                            format!("无法加载任务运行记录：{err}")
                        })
                        .font(type_xxs12(400.0))
                        .color(d.error)
                        .wrap(),
                    )
                    .child(
                        row().w_full().child(
                            chip_btn(
                                "sch-hist-retry".into(),
                                if en { "Retry" } else { "重试" }.into(),
                                false,
                                d,
                            )
                            .on_press(move |s: &mut State| {
                                s.schedule_ui.history_errors.remove(&id_retry);
                                s.schedule_ui.history_loading.insert(id_retry.clone());
                                s.send(Cmd::FetchScheduleHistory {
                                    session_id: sess_retry.clone(),
                                    id: id_retry.clone(),
                                    limit: 20,
                                    before: None,
                                    append: false,
                                });
                            }),
                        ),
                    ),
            )
            .into();
    }
    let Some(page) = s.schedule_ui.history.get(&item.id) else {
        return c
            .child(
                text(if en { "No run history yet" } else { "暂无任务运行记录" })
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            )
            .into();
    };

    let mut list = col().w_full().gap(6.0);
    if page.retention_days > 0 || page.retention_records > 0 {
        list = list.child(
            text(if en {
                format!(
                    "Retention: up to {} records from the last {} days per task.",
                    page.retention_records, page.retention_days
                )
            } else {
                format!(
                    "保留规则：每个任务最多保留近 {} 天内的 {} 条运行记录。",
                    page.retention_days, page.retention_records
                )
            })
            .font(type_t11(400.0))
            .color(d.tertiary),
        );
    }
    if page.earlier_pruned || page.earlier_unavailable {
        list = list.child(
            text(if en {
                "Earlier run history has been pruned"
            } else {
                "更早的运行记录已清理"
            })
            .font(type_t11(400.0))
            .color(d.caption),
        );
    }
    if page.records.is_empty() {
        list = list.child(
            text(if en { "No run history yet" } else { "暂无任务运行记录" })
                .font(type_xxs12(400.0))
                .color(d.tertiary)
                .py(16.0),
        );
    }
    for rec in &page.records {
        let exp = s.schedule_ui.expanded_delivery_ids.contains(&rec.message_id);
        let mid = rec.message_id.clone();
        let exp_lbl = if exp {
            crate::i18n::tr(&s.locale, "收起", "Collapse")
        } else {
            crate::i18n::tr(&s.locale, "展开", "Expand")
        };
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
                        text(if en {
                            format!("Delivered {}", fmt_schedule_ts(&rec.delivered_at))
                        } else {
                            format!("交付于 {}", fmt_schedule_ts(&rec.delivered_at))
                        })
                        .font(type_xxs12(500.0))
                        .color(d.text),
                    )
                    .child(
                        text(if en {
                            format!("Scheduled: {}", fmt_schedule_ts(&rec.scheduled_at))
                        } else {
                            format!("计划：{}", fmt_schedule_ts(&rec.scheduled_at))
                        })
                        .font(type_t11(400.0))
                        .color(d.tertiary),
                    )
                    .child(spacer())
                    .child(
                        row()
                            .key(format!("sch-deliv-exp-{}", rec.message_id))
                            .role("button")
                            .label(exp_lbl)
                            .focusable(true)
                            .h(22.0)
                            .px(7.0)
                            .radius(6.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(text(exp_lbl).font(type_t11(400.0)).color(d.blue))
                            .on_press(move |s: &mut State| {
                                if !s.schedule_ui.expanded_delivery_ids.remove(&mid) {
                                    s.schedule_ui.expanded_delivery_ids.insert(mid.clone());
                                }
                            }),
                    ),
            );
        if let Some(pr) = &rec.prompt
            && !pr.trim().is_empty()
        {
            if exp {
                r_card = r_card.child(
                    text(pr.clone())
                        .font(type_t11(400.0))
                        .color(d.secondary)
                        .wrap()
                        .selectable(true),
                );
            } else {
                r_card = r_card.child(
                    text(pr.clone())
                        .font(type_t11(400.0))
                        .color(d.secondary)
                        .wrap()
                        .max_lines(2),
                );
            }
        }
        list = list.child(r_card);
    }

    if let Some(nb) = &page.next_before {
        let nb_c = nb.clone();
        let id_m = item.id.clone();
        let sess_m = item.session_id.clone();
        list = list.child(
            row().w_full().center().py(6.0).child(
                chip_btn(
                    "sch-hist-more".into(),
                    if en { "Load more" } else { "加载更多" }.into(),
                    false,
                    d,
                )
                .on_press(move |s: &mut State| {
                    s.schedule_ui.history_loading.insert(id_m.clone());
                    s.schedule_ui.history_errors.remove(&id_m);
                    s.send(Cmd::FetchScheduleHistory {
                        session_id: sess_m.clone(),
                        id: id_m.clone(),
                        limit: 20,
                        before: Some(nb_c.clone()),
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
            rrule: String::new(),
            target_kind: "session".into(),
            updated_at: None,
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
        let mut sun = dummy_sched("weekly", "active", "sun");
        sun.weekdays = vec![1, 7];
        assert_eq!(
            format_schedule_frequency(&sun),
            "每周 周一、周日 09:30"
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
            dummy_sched("every", "paused", "暂停检查"),
            dummy_sched("at", "ended", "历史轮询"),
        ];
        assert_eq!(filter_schedule_items(&items, "all", "").len(), 3);
        assert_eq!(filter_schedule_items(&items, "active", "").len(), 1);
        assert_eq!(filter_schedule_items(&items, "paused", "").len(), 1);
        assert_eq!(filter_schedule_items(&items, "ended", "").len(), 1);
        assert_eq!(filter_schedule_items(&items, "inactive", "").len(), 2);
        assert_eq!(filter_schedule_items(&items, "all", "早报").len(), 1);
        assert_eq!(filter_schedule_items(&items, "all", "sess-1").len(), 3);
    }

    #[test]
    fn normalize_schedule_time_appends_seconds() {
        assert_eq!(normalize_schedule_time_hms("09:00"), "09:00:00");
        assert_eq!(normalize_schedule_time_hms(" 09:30 "), "09:30:00");
        assert_eq!(normalize_schedule_time_hms("09:30:15"), "09:30:15");
    }

    #[test]
    fn fmt_interval_in_formats_mixed_remainder_units() {
        assert_eq!(fmt_interval_in(90, true), "1m 30s");
        assert_eq!(fmt_interval_in(90, false), "1 分 30 秒");
        assert_eq!(fmt_interval_in(3665, true), "1h 1m 5s");
    }

    fn bundle_named(name: &str, availability: Option<&str>, version: Option<&str>, install_target: Option<&str>) -> BundleInfoDto {
        BundleInfoDto {
            name: name.into(),
            version: version.map(str::to_string),
            title: name.into(),
            description: String::new(),
            meta_error: None,
            enabled: false,
            installed: false,
            optional: false,
            removable: false,
            update: None,
            availability: availability.map(str::to_string),
            install_target: install_target.map(str::to_string),
            read_only_reason: None,
            error_code: None,
            error_diagnostic: None,
            rows: Vec::new(),
            overrides: Vec::new(),
        }
    }

    #[test]
    fn shipped_bundle_install_enables_the_copy_already_on_disk() {
        let bundles = vec![bundle_named(
            "@deepseek-ai/dsh-acp-app",
            Some("installation"),
            Some("0.2.2-rc.5"),
            None,
        )];
        assert_eq!(
            shipped_bundle_to_enable(&bundles, "@deepseek-ai/dsh-acp-app"),
            Some("@deepseek-ai/dsh-acp-app")
        );
        assert_eq!(
            shipped_bundle_to_enable(&bundles, "@deepseek-ai/dsh-acp-app@0.2.2-rc.5"),
            Some("@deepseek-ai/dsh-acp-app")
        );
        assert!(shipped_bundle_to_enable(&bundles, "@deepseek-ai/dsh-acp-app@0.1.2-alpha.2").is_none());
        assert!(shipped_bundle_to_enable(&bundles, "link:C:/plugins/acp").is_none());
    }

    #[test]
    fn bare_catalog_name_uses_the_exact_install_target() {
        let bundles = vec![bundle_named(
            "@deepseek-ai/dsh-subagent-codex",
            Some("missing"),
            None,
            Some("@deepseek-ai/dsh-subagent-codex@0.2.2-rc.5"),
        )];
        assert_eq!(
            install_spec_for_request(&bundles, "@deepseek-ai/dsh-subagent-codex"),
            "@deepseek-ai/dsh-subagent-codex@0.2.2-rc.5"
        );
        assert_eq!(
            install_spec_for_request(&bundles, "@deepseek-ai/dsh-subagent-codex@9.9.9"),
            "@deepseek-ai/dsh-subagent-codex@9.9.9"
        );
    }

    #[test]
    fn install_failure_shows_the_incompatible_package_instead_of_failed() {
        let v = json!({
            "application": "failed",
            "error": {
                "code": "incompatible-version",
                "incompatible": [{
                    "name": "@deepseek-ai/dsh-acp-app",
                    "version": "0.1.2-alpha.2",
                    "runtimeVersion": "0.2.2-rc.5",
                    "requirements": { "@deepseek-ai/dsh-invariants": "^0.1.2-alpha.2" }
                }]
            },
            "packageResult": {
                "output": "dsh: installation rejected: Plugin @deepseek-ai/dsh-acp-app@0.1.2-alpha.2 is incompatible with dsh 0.2.2-rc.5\ndsh: nothing was installed.\n"
            }
        });
        let text = install_result_message(&v, false);
        assert!(text.contains("0.1.2-alpha.2"));
        assert!(text.contains("0.2.2-rc.5"));
        assert!(!text.contains("failed"));

        let output_only = json!({
            "application": "failed",
            "error": { "code": "operation-error" },
            "packageResult": { "output": "ERR_PNPM_FETCH_404\n" }
        });
        assert_eq!(install_result_message(&output_only, false), "ERR_PNPM_FETCH_404");

        let code_only = json!({
            "application": "failed",
            "error": { "code": "already-installed" }
        });
        assert_eq!(install_result_message(&code_only, false), "这个插件已经装在当前配置里。");
    }

    #[test]
    fn toggle_pending_ignores_lists_from_before_the_rpc() {
        let mut pending = HashMap::from([(
            "tools".into(),
            TogglePending::InFlight { desired: false },
        )]);
        settle_toggles(&mut pending, 3);
        assert_eq!(pending["tools"].desired(), false);

        mark_toggle_confirming(&mut pending, "tools", 3);
        settle_toggles(&mut pending, 3);
        assert_eq!(pending["tools"].desired(), false);

        settle_toggles(&mut pending, 4);
        assert!(pending.is_empty());
    }

    #[test]
    fn plugin_main_list_follows_the_official_more_and_hidden_sets() {
        let mut codex = bundle_named("@deepseek-ai/dsh-subagent-codex", Some("installation"), None, None);
        assert!(!official_plugin_on_main(&codex, None));
        codex.enabled = true;
        assert!(official_plugin_on_main(&codex, None));
        assert!(official_plugin_on_main(&codex, Some(false)));
        let voice = bundle_named(
            "@deepseek-ai/dsh-experimental-voice-input-bundle",
            Some("installation"),
            None,
            None,
        );
        assert!(official_plugin_on_main(&voice, None));
        let worktree = bundle_named("@deepseek-ai/dsh-experimental-tool-worktree", Some("installation"), None, None);
        assert!(!official_plugin_on_main(&worktree, None));
        assert!(!is_official_plugin_bundle("dsh-meter"));
        assert!(official_plugin_rank(&voice.name) < official_plugin_rank(&codex.name));
        assert!(is_experimental_plugin_bundle(&voice.name));
        assert!(!is_experimental_plugin_bundle(&codex.name));
    }
}
