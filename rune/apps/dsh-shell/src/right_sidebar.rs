//! Wave 4 右侧栏 Dock（3 栏 AppFrame、最多双分栏拖拽分割、多标签管理、
//! Guide / Files / DocumentPreview / ChangesReview / Plan / Subagent / Terminal / Browser）。
//! 对标 dsh-client-ui-sidebar-right / dockkit / layout / plan / subagent / deliverables / browser。

use crate::browser_engine::{BrowserCmd, cdp_modifiers, map_rune_key_to_cdp};
use crate::files_panel::{self, DocPreviewState, FilesTreeState};
use crate::net::{ChangesDiffHunk, Cmd, TerminalEnv, TerminalFrameKind, TerminalInfo, TerminalShell};
use crate::terminal_panel::{self, TerminalTabState};
use crate::theme::{dsw, dsw_kit, hexrgb, mono_style, type_s14, type_t11, type_xs13, type_xxs12};
use crate::{State, icons, open_in_browser, save_settings, show_toast, timeline};
use dsh_session::Timeline;
use dsh_session::reduce::RowKind;
use rune::{
    Align, Color, Cursor, Drag, El, Key, KeyEvent, NativeSurface, Phase, PointerButton,
    PointerEvent, ScrollSpec, SurfaceFit, TextEdit, Tx, WheelEvent, col, el, icon, row, spacer,
    text, text_input,
};
use rune_kit::{Placement, Popover};
use std::collections::HashMap;

pub(crate) const RIGHT_MIN_W: f32 = 300.0;
pub(crate) const RIGHT_MAX_RATIO: f32 = 0.70;
pub(crate) const RIGHT_DEFAULT_RATIO: f32 = 0.45;
pub(crate) const SPLIT_MIN_SIDEBAR_W: f32 = 440.0;
pub(crate) const SPLIT_MIN_FRAC: f32 = 0.20;
pub(crate) const SPLIT_MAX_FRAC: f32 = 0.80;

#[derive(Debug, Clone)]
pub(crate) struct ChangesReviewState {
    pub(crate) seq: u64,
    pub(crate) turn: u64,
    pub(crate) selected_index: usize,
    pub(crate) split_mode: bool,
    pub(crate) wrap: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PlanPreviewState {
    pub(crate) title: String,
    pub(crate) markdown: String,
}

pub(crate) struct SubagentPreviewState {
    pub(crate) child_id: String,
    pub(crate) label: String,
    pub(crate) mode: String,
    pub(crate) timeline: Timeline,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) reply_edit: TextEdit,
}

impl std::fmt::Debug for SubagentPreviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubagentPreviewState")
            .field("child_id", &self.child_id)
            .field("loading", &self.loading)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct BrowserTabState {
    pub(crate) tab_id: u64,
    pub(crate) url_edit: TextEdit,
    pub(crate) current_url: String,
    pub(crate) title: String,
    pub(crate) history: Vec<String>,
    pub(crate) history_pos: usize,
    pub(crate) can_go_back: bool,
    pub(crate) can_go_forward: bool,
    pub(crate) loading: bool,
    pub(crate) sandbox_enabled: bool,
    pub(crate) zoom: f32,
    pub(crate) validation_error: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) popup_notice: Option<String>,
    pub(crate) native_surface: Option<NativeSurface>,
    pub(crate) viewport_px: (u32, u32),
    pub(crate) surface_focused: bool,
}

pub(crate) fn text_edit_from(s: &str) -> TextEdit {
    let mut e = TextEdit::default();
    e.insert(s);
    e
}

impl BrowserTabState {
    pub(crate) fn new(initial_url: Option<String>) -> Self {
        let current = initial_url.unwrap_or_default();
        let history = if current.is_empty() { Vec::new() } else { vec![current.clone()] };
        Self {
            tab_id: 0,
            url_edit: text_edit_from(&current),
            current_url: current,
            title: String::new(),
            history,
            history_pos: 0,
            can_go_back: false,
            can_go_forward: false,
            loading: false,
            sandbox_enabled: true,
            zoom: 1.0,
            validation_error: None,
            error: None,
            popup_notice: None,
            native_surface: None,
            viewport_px: (0, 0),
            surface_focused: false,
        }
    }
}

#[derive(Debug)]
pub(crate) enum DockPanelKind {
    Guide,
    Files,
    DocumentPreview(DocPreviewState),
    ChangesReview(ChangesReviewState),
    Plan(PlanPreviewState),
    Subagent(SubagentPreviewState),
    Terminal(TerminalTabState),
    Browser(BrowserTabState),
}

#[derive(Debug)]
pub(crate) struct DockTab {
    pub(crate) id: u64,
    pub(crate) panel: DockPanelKind,
}

impl DockTab {
    #[allow(dead_code)]
    pub(crate) fn title(&self) -> String {
        self.title_for("zh")
    }

    pub(crate) fn title_for(&self, locale: &str) -> String {
        let en = crate::i18n::is_en(locale);
        match &self.panel {
            DockPanelKind::Guide => if en { "Start".to_string() } else { "开始".to_string() },
            DockPanelKind::Files => {
                if en { "Files".to_string() } else { "文件".to_string() }
            }
            DockPanelKind::DocumentPreview(d) => d.title.clone(),
            DockPanelKind::ChangesReview(c) => {
                if en {
                    format!("Turn {} changes", c.turn)
                } else {
                    format!("第 {} 轮改动", c.turn)
                }
            }
            DockPanelKind::Plan(p) => {
                if p.title.is_empty() {
                    if en { "Plan".to_string() } else { "计划".to_string() }
                } else {
                    p.title.clone()
                }
            }
            DockPanelKind::Subagent(sub) => {
                if sub.label.is_empty() {
                    if en { "Subagent".to_string() } else { "子智能体".to_string() }
                } else {
                    sub.label.clone()
                }
            }
            DockPanelKind::Terminal(t) => {
                if t.title.trim().is_empty() || t.title == "终端" {
                    if en { "Terminal".to_string() } else { "终端".to_string() }
                } else {
                    t.title.clone()
                }
            }
            DockPanelKind::Browser(b) => {
                let fallback = if en { "Browser" } else { "浏览器" };
                if !b.title.trim().is_empty() {
                    b.title.clone()
                } else if b.current_url.is_empty() {
                    fallback.to_string()
                } else {
                    b.current_url
                        .strip_prefix("https://")
                        .or_else(|| b.current_url.strip_prefix("http://"))
                        .unwrap_or(&b.current_url)
                        .split('/')
                        .next()
                        .unwrap_or(fallback)
                        .to_string()
                }
            }
        }
    }

    pub(crate) fn icon(&self) -> &'static rune::Icon {
        match &self.panel {
            DockPanelKind::Guide => &icons::COMPASS,
            DockPanelKind::Files => &icons::FOLDER_OPEN,
            DockPanelKind::DocumentPreview(_) => &icons::FILE_TEXT,
            DockPanelKind::ChangesReview(_) => &icons::DIFF,
            DockPanelKind::Plan(_) => &icons::PLAN,
            DockPanelKind::Subagent(_) => &icons::BRANCH,
            DockPanelKind::Terminal(_) => &icons::TERMINAL,
            DockPanelKind::Browser(_) => &icons::GLOBE,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn can_refresh(&self) -> bool {
        matches!(
            &self.panel,
            DockPanelKind::Files
                | DockPanelKind::DocumentPreview(_)
                | DockPanelKind::ChangesReview(_)
                | DockPanelKind::Subagent(_)
                | DockPanelKind::Browser(_)
        )
    }
}

#[derive(Debug, Default)]
pub(crate) struct DockPane {
    pub(crate) tabs: Vec<DockTab>,
    pub(crate) active_tab: usize,
}

impl DockPane {
    pub(crate) fn current_tab(&self) -> Option<&DockTab> {
        self.tabs.get(self.active_tab).or_else(|| self.tabs.first())
    }
}

#[derive(Debug)]
pub(crate) struct RightDockState {
    pub(crate) expanded: bool,
    pub(crate) fullscreen: bool,
    pub(crate) split_fraction: f32,
    pub(crate) split_drag_start: f32,
    pub(crate) panes: Vec<DockPane>,
    pub(crate) active_pane: usize,
    pub(crate) tab_menu: Option<(usize, usize)>,
    pub(crate) next_tab_id: u64,
}

impl Default for RightDockState {
    fn default() -> Self {
        Self {
            expanded: false,
            fullscreen: false,
            split_fraction: 0.5,
            split_drag_start: 0.5,
            panes: vec![DockPane {
                tabs: vec![DockTab { id: 1, panel: DockPanelKind::Guide }],
                active_tab: 0,
            }],
            active_pane: 0,
            tab_menu: None,
            next_tab_id: 2,
        }
    }
}

impl RightDockState {
    pub(crate) fn alloc_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    pub(crate) fn ensure_pane(&mut self) -> usize {
        if self.panes.is_empty() {
            let id = self.alloc_id();
            self.panes.push(DockPane {
                tabs: vec![DockTab { id, panel: DockPanelKind::Guide }],
                active_tab: 0,
            });
            self.active_pane = 0;
        }
        self.active_pane.min(self.panes.len().saturating_sub(1))
    }

    pub(crate) fn push_or_focus_tab(&mut self, panel: DockPanelKind) -> (usize, usize) {
        let match_idx = match &panel {
            DockPanelKind::Guide => Some("guide".to_string()),
            DockPanelKind::Files => Some("files".to_string()),
            DockPanelKind::DocumentPreview(d) => Some(format!("doc:{}", d.path)),
            DockPanelKind::ChangesReview(c) => Some(format!("chg:{}", c.seq)),
            DockPanelKind::Plan(p) => Some(format!("plan:{}", p.title)),
            DockPanelKind::Subagent(s) => Some(format!("sub:{}", s.child_id)),
            DockPanelKind::Terminal(_) | DockPanelKind::Browser(_) => None,
        };
        if let Some(needle) = &match_idx {
            let p_idx = self.active_pane.min(self.panes.len().saturating_sub(1));
            // Guide 规则：每个 pane 最多 1 个；其余单例面板优先复用并激活
            for (pi, pane) in self.panes.iter_mut().enumerate() {
                if let Some(ti) = pane.tabs.iter().position(|t| match (&t.panel, needle.as_str()) {
                    (DockPanelKind::Guide, "guide") => pi == p_idx,
                    (DockPanelKind::Files, "files") => true,
                    (DockPanelKind::DocumentPreview(d), k) => k == format!("doc:{}", d.path),
                    (DockPanelKind::ChangesReview(c), k) => k == format!("chg:{}", c.seq),
                    (DockPanelKind::Plan(p), k) => k == format!("plan:{}", p.title),
                    (DockPanelKind::Subagent(s), k) => k == format!("sub:{}", s.child_id),
                    _ => false,
                }) {
                    pane.active_tab = ti;
                    self.active_pane = pi;
                    // Updates payload for Plan / Changes selected index when re-clicked
                    if let (DockPanelKind::ChangesReview(old), DockPanelKind::ChangesReview(new)) =
                        (&mut pane.tabs[ti].panel, &panel)
                    {
                        old.selected_index = new.selected_index;
                    } else if let (DockPanelKind::Plan(old), DockPanelKind::Plan(new)) =
                        (&mut pane.tabs[ti].panel, &panel)
                    {
                        old.markdown = new.markdown.clone();
                    }
                    return (pi, ti);
                }
            }
        }
        let pi = self.ensure_pane();
        let id = self.alloc_id();
        let pane = &mut self.panes[pi];
        pane.tabs.push(DockTab { id, panel });
        pane.active_tab = pane.tabs.len() - 1;
        (pi, pane.active_tab)
    }

    /// Guide 卡片入口打开专用：遵循上游 `openTab(kind, { replaceTab: true })`，
    /// 当当前激活标签为 Guide 且目标面板未在其他标签打开时，直接原地替换该 Guide 标签。
    pub(crate) fn replace_or_open_tab(&mut self, panel: DockPanelKind) -> (usize, usize) {
        let existing = self.panes.iter().enumerate().find_map(|(pi, pane)| {
            pane.tabs
                .iter()
                .position(|t| match (&t.panel, &panel) {
                    (DockPanelKind::Files, DockPanelKind::Files) => true,
                    (DockPanelKind::DocumentPreview(a), DockPanelKind::DocumentPreview(b)) => a.path == b.path,
                    (DockPanelKind::ChangesReview(a), DockPanelKind::ChangesReview(b)) => a.seq == b.seq,
                    (DockPanelKind::Plan(a), DockPanelKind::Plan(b)) => a.title == b.title,
                    (DockPanelKind::Subagent(a), DockPanelKind::Subagent(b)) => a.child_id == b.child_id,
                    _ => false,
                })
                .map(|ti| (pi, ti))
        });
        if existing.is_some() {
            return self.push_or_focus_tab(panel);
        }
        let pi = self.ensure_pane();
        let pane = &mut self.panes[pi];
        if let Some(active) = pane.tabs.get_mut(pane.active_tab)
            && matches!(active.panel, DockPanelKind::Guide)
        {
            active.panel = panel;
            return (pi, pane.active_tab);
        }
        self.push_or_focus_tab(panel)
    }

    pub(crate) fn close_tab(&mut self, pane_idx: usize, tab_idx: usize) -> Option<DockPanelKind> {
        self.tab_menu = None;
        if self.panes.len() == 1
            && self
                .panes
                .first()
                .is_some_and(|p| p.tabs.len() == 1 && matches!(p.tabs[0].panel, DockPanelKind::Guide))
        {
            return None;
        }
        let pane = self.panes.get_mut(pane_idx)?;
        if tab_idx >= pane.tabs.len() {
            return None;
        }
        let removed = pane.tabs.remove(tab_idx).panel;
        if pane.tabs.is_empty() {
            if self.panes.len() > 1 {
                self.panes.remove(pane_idx);
                self.active_pane = self.active_pane.min(self.panes.len() - 1);
            } else {
                let id = self.alloc_id();
                self.panes[0].tabs.push(DockTab { id, panel: DockPanelKind::Guide });
                self.panes[0].active_tab = 0;
            }
        } else if tab_idx < pane.active_tab {
            pane.active_tab -= 1;
        } else if pane.active_tab >= pane.tabs.len() {
            pane.active_tab = pane.tabs.len() - 1;
        }
        Some(removed)
    }

    pub(crate) fn close_other_tabs(&mut self, pane_idx: usize, keep_ti: usize) -> Vec<DockPanelKind> {
        self.tab_menu = None;
        let Some(pane) = self.panes.get_mut(pane_idx) else {
            return Vec::new();
        };
        if keep_ti >= pane.tabs.len() || pane.tabs.len() <= 1 {
            return Vec::new();
        }
        let kept = pane.tabs.remove(keep_ti);
        let removed: Vec<DockPanelKind> = pane.tabs.drain(..).map(|t| t.panel).collect();
        pane.tabs.push(kept);
        pane.active_tab = 0;
        self.active_pane = pane_idx;
        removed
    }

    pub(crate) fn close_tabs_to_right(&mut self, pane_idx: usize, pivot_ti: usize) -> Vec<DockPanelKind> {
        self.tab_menu = None;
        let Some(pane) = self.panes.get_mut(pane_idx) else {
            return Vec::new();
        };
        if pivot_ti + 1 >= pane.tabs.len() {
            return Vec::new();
        }
        let removed: Vec<DockPanelKind> = pane.tabs.drain((pivot_ti + 1)..).map(|t| t.panel).collect();
        if pane.active_tab >= pane.tabs.len() {
            pane.active_tab = pane.tabs.len() - 1;
        }
        self.active_pane = pane_idx;
        removed
    }

    #[cfg(test)]
    pub(crate) fn split_pane(&mut self, width: f32, source_pane: usize) -> Result<(), &'static str> {
        self.split_pane_in(width, source_pane, "zh")
    }

    pub(crate) fn split_pane_in(
        &mut self,
        width: f32,
        source_pane: usize,
        locale: &str,
    ) -> Result<(), &'static str> {
        if self.panes.len() >= 2 {
            return Err(crate::i18n::tr(
                locale,
                "已达两格上限",
                "Maximum of 2 panes reached",
            ));
        }
        if !self.fullscreen && width < SPLIT_MIN_SIDEBAR_W {
            return Err(crate::i18n::tr(
                locale,
                "栏宽不足，拖宽侧边栏后再分栏",
                "Panel too narrow; widen the sidebar to split",
            ));
        }
        let src = self
            .panes
            .get_mut(source_pane)
            .ok_or_else(|| crate::i18n::tr(locale, "无效面板", "Invalid pane"))?;
        if src.tabs.len() > 1 {
            let idx = src.active_tab.min(src.tabs.len() - 1);
            let moved = src.tabs.remove(idx);
            if src.active_tab >= src.tabs.len() {
                src.active_tab = src.tabs.len() - 1;
            }
            self.panes.push(DockPane { tabs: vec![moved], active_tab: 0 });
        } else {
            let id = self.alloc_id();
            self.panes.push(DockPane {
                tabs: vec![DockTab { id, panel: DockPanelKind::Guide }],
                active_tab: 0,
            });
        }
        self.active_pane = 1;
        self.split_fraction = 0.5;
        Ok(())
    }

    pub(crate) fn move_tab_to_other_pane(&mut self, from_pane: usize, tab_idx: usize) {
        if self.panes.len() < 2 {
            return;
        }
        let to_pane = if from_pane == 0 { 1 } else { 0 };
        if tab_idx >= self.panes[from_pane].tabs.len() {
            return;
        }
        let tab = self.panes[from_pane].tabs.remove(tab_idx);
        if self.panes[from_pane].tabs.is_empty() {
            let id = self.alloc_id();
            self.panes[from_pane].tabs.push(DockTab { id, panel: DockPanelKind::Guide });
            self.panes[from_pane].active_tab = 0;
        } else if tab_idx < self.panes[from_pane].active_tab {
            self.panes[from_pane].active_tab -= 1;
        } else if self.panes[from_pane].active_tab >= self.panes[from_pane].tabs.len() {
            self.panes[from_pane].active_tab = self.panes[from_pane].tabs.len() - 1;
        }
        if matches!(tab.panel, DockPanelKind::Guide)
            && let Some(existing) = self.panes[to_pane]
                .tabs
                .iter()
                .position(|t| matches!(t.panel, DockPanelKind::Guide))
        {
            self.panes[to_pane].active_tab = existing;
        } else {
            self.panes[to_pane].tabs.push(tab);
            self.panes[to_pane].active_tab = self.panes[to_pane].tabs.len() - 1;
        }
        self.active_pane = to_pane;
        self.tab_menu = None;
    }
}

pub(crate) struct PendingDefaultTerminal {
    pub(crate) session_id: String,
    pub(crate) replace_guide: bool,
}

fn shell_executable_kind(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(lower.as_str()).to_string()
}

/// 交互终端的默认 shell。PowerShell 7（`pwsh`）优先，没有再用 Windows PowerShell 5（`powershell`）。
/// 两者都不在 host 的 `terminal/shells` 里时返回 None，创建请求就不带 shellPath，交给 host 自己的默认值。
pub(crate) fn preferred_user_shell(shells: &[TerminalShell]) -> Option<&TerminalShell> {
    for kind in ["pwsh", "powershell"] {
        if let Some(shell) = shells.iter().find(|sh| shell_executable_kind(&sh.path) == kind) {
            return Some(shell);
        }
    }
    None
}

pub(crate) struct RightDockManager {
    pub(crate) width: f32,
    pub(crate) width_user: Option<f32>,
    pub(crate) drag_start_w: f32,
    pub(crate) dragging: bool,
    pub(crate) sessions: HashMap<String, RightDockState>,
    pub(crate) files_by_session: HashMap<String, FilesTreeState>,
    pub(crate) terminal_env_by_session:
        HashMap<String, (Result<TerminalEnv, String>, Vec<TerminalShell>, Vec<TerminalInfo>)>,
    pub(crate) host_origin: Option<String>,
    pub(crate) guide_shell_menu_open: bool,
    pub(crate) guide_more_menu_open: bool,
    /// 用户点了「新建终端」但 `terminal/shells` 还没回来。列表到达后用 pwsh 再开。
    pub(crate) pending_default_terminal: Option<PendingDefaultTerminal>,
}

impl RightDockManager {
    pub(crate) fn new(width: f32, width_user: Option<f32>) -> Self {
        let clamped = width.max(RIGHT_MIN_W);
        Self {
            width: clamped,
            width_user: width_user.map(|w| w.max(RIGHT_MIN_W)),
            drag_start_w: clamped,
            dragging: false,
            sessions: HashMap::new(),
            files_by_session: HashMap::new(),
            terminal_env_by_session: HashMap::new(),
            host_origin: None,
            guide_shell_menu_open: false,
            guide_more_menu_open: false,
            pending_default_terminal: None,
        }
    }

    pub(crate) fn get(&self, sid: &str) -> Option<&RightDockState> {
        self.sessions.get(sid)
    }

    pub(crate) fn get_or_insert(&mut self, sid: &str) -> &mut RightDockState {
        self.sessions.entry(sid.to_string()).or_default()
    }

    pub(crate) fn is_expanded(&self, sid: Option<&str>) -> bool {
        sid.and_then(|id| self.sessions.get(id)).is_some_and(|st| st.expanded)
    }

    pub(crate) fn is_fullscreen(&self, sid: Option<&str>) -> bool {
        sid.and_then(|id| self.sessions.get(id))
            .is_some_and(|st| st.expanded && st.fullscreen)
    }

    pub(crate) fn files_tree(&self, sid: &str) -> Option<&FilesTreeState> {
        self.files_by_session.get(sid)
    }

    pub(crate) fn files_tree_mut(&mut self, sid: &str) -> Option<&mut FilesTreeState> {
        self.files_by_session.get_mut(sid)
    }

    pub(crate) fn terminal_env(
        &self,
        sid: &str,
    ) -> Option<&(Result<TerminalEnv, String>, Vec<TerminalShell>, Vec<TerminalInfo>)> {
        self.terminal_env_by_session.get(sid)
    }

    pub(crate) fn doc(&self, sid: &str, pane_idx: usize, tab_idx: usize) -> Option<&DocPreviewState> {
        let st = self.sessions.get(sid)?;
        let tab = st.panes.get(pane_idx)?.tabs.get(tab_idx)?;
        match &tab.panel {
            DockPanelKind::DocumentPreview(d) => Some(d),
            _ => None,
        }
    }

    pub(crate) fn doc_mut(&mut self, sid: &str, pane_idx: usize, tab_idx: usize) -> Option<&mut DocPreviewState> {
        let st = self.sessions.get_mut(sid)?;
        let tab = st.panes.get_mut(pane_idx)?.tabs.get_mut(tab_idx)?;
        match &mut tab.panel {
            DockPanelKind::DocumentPreview(d) => Some(d),
            _ => None,
        }
    }

    pub(crate) fn terminal_mut(
        &mut self,
        sid: &str,
        pane_idx: usize,
        tab_idx: usize,
    ) -> Option<&mut TerminalTabState> {
        let st = self.sessions.get_mut(sid)?;
        let tab = st.panes.get_mut(pane_idx)?.tabs.get_mut(tab_idx)?;
        match &mut tab.panel {
            DockPanelKind::Terminal(t) => Some(t),
            _ => None,
        }
    }

    pub(crate) fn browser_mut(
        &mut self,
        sid: &str,
        pane_idx: usize,
        tab_idx: usize,
    ) -> Option<&mut BrowserTabState> {
        let st = self.sessions.get_mut(sid)?;
        let tab = st.panes.get_mut(pane_idx)?.tabs.get_mut(tab_idx)?;
        match &mut tab.panel {
            DockPanelKind::Browser(b) => Some(b),
            _ => None,
        }
    }

    pub(crate) fn has_open_menu(&self) -> bool {
        if self.guide_shell_menu_open || self.guide_more_menu_open {
            return true;
        }
        if self.files_by_session.values().any(|f| f.search_settings_scope.is_some()) {
            return true;
        }
        self.sessions.values().any(|st| {
            st.tab_menu.is_some()
                || st.panes.iter().any(|pane| {
                    pane.tabs.iter().any(|tab| match &tab.panel {
                        DockPanelKind::Terminal(t) => t.shell_menu_open,
                        DockPanelKind::DocumentPreview(doc) => {
                            doc.viewer_menu_open || doc.open_menu_open
                        }
                        _ => false,
                    })
                })
        })
    }

    pub(crate) fn close_all_menus(&mut self) {
        self.guide_shell_menu_open = false;
        self.guide_more_menu_open = false;
        for f in self.files_by_session.values_mut() {
            f.search_settings_scope = None;
        }
        for st in self.sessions.values_mut() {
            st.tab_menu = None;
            for pane in &mut st.panes {
                for tab in &mut pane.tabs {
                    match &mut tab.panel {
                        DockPanelKind::Terminal(t) => t.shell_menu_open = false,
                        DockPanelKind::DocumentPreview(doc) => {
                            doc.viewer_menu_open = false;
                            doc.open_menu_open = false;
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    pub(crate) fn for_each_doc_mut(&mut self, mut f: impl FnMut(&str, &mut DocPreviewState)) {
        for (sid, st) in &mut self.sessions {
            for pane in &mut st.panes {
                for tab in &mut pane.tabs {
                    if let DockPanelKind::DocumentPreview(doc) = &mut tab.panel {
                        f(sid, doc);
                    }
                }
            }
        }
    }

    pub(crate) fn for_each_terminal_mut(&mut self, mut f: impl FnMut(&str, &mut TerminalTabState)) {
        for (sid, st) in &mut self.sessions {
            for pane in &mut st.panes {
                for tab in &mut pane.tabs {
                    if let DockPanelKind::Terminal(term) = &mut tab.panel {
                        f(sid, term);
                    }
                }
            }
        }
    }

    pub(crate) fn for_each_subagent_mut(&mut self, mut f: impl FnMut(&mut SubagentPreviewState)) {
        for st in self.sessions.values_mut() {
            for pane in &mut st.panes {
                for tab in &mut pane.tabs {
                    if let DockPanelKind::Subagent(sub) = &mut tab.panel {
                        f(sub);
                    }
                }
            }
        }
    }

    pub(crate) fn for_each_browser_mut(&mut self, mut f: impl FnMut(&mut BrowserTabState)) {
        for st in self.sessions.values_mut() {
            for pane in &mut st.panes {
                for tab in &mut pane.tabs {
                    if let DockPanelKind::Browser(b) = &mut tab.panel {
                        f(b);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn validate_browser_url(raw: &str, app_origin: Option<&str>) -> Result<String, &'static str> {
    validate_browser_url_in(raw, app_origin, "zh")
}

pub(crate) fn validate_browser_url_in(
    raw: &str,
    app_origin: Option<&str>,
    locale: &str,
) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(crate::i18n::tr(locale, "请输入地址。", "Enter a URL."));
    }
    if trimmed.len() > 16384 || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(crate::i18n::tr(locale, "这个地址无效或过长。", "This URL is invalid or too long."));
    }
    let lower = trimmed.to_ascii_lowercase();
    let normalized = if lower.starts_with("http://") || lower.starts_with("https://") {
        trimmed.to_string()
    } else if let Some(colon) = trimmed.find(':') {
        let scheme = &trimmed[..colon];
        let is_scheme = !scheme.is_empty()
            && scheme.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
            && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
        let host_port = &trimmed[colon + 1..];
        let first_seg = host_port.split('/').next().unwrap_or("");
        let looks_like_port = !first_seg.is_empty() && first_seg.chars().all(|c| c.is_ascii_digit());
        if is_scheme && !looks_like_port {
            return Err(crate::i18n::tr(
                locale,
                "只支持 HTTP 和 HTTPS 地址；已阻止不安全或非网页协议。",
                "Only HTTP and HTTPS URLs are supported; unsafe or non-web protocols were blocked.",
            ));
        }
        format!("https://{trimmed}")
    } else {
        format!("https://{trimmed}")
    };
    let rest = normalized
        .strip_prefix("https://")
        .or_else(|| normalized.strip_prefix("http://"))
        .ok_or_else(|| {
            crate::i18n::tr(
                locale,
                "只支持 HTTP 和 HTTPS 地址；本地文件请使用文档预览。",
                "Only HTTP and HTTPS URLs are supported; use Document Preview for local files.",
            )
        })?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err(crate::i18n::tr(locale, "这个地址无效或过长。", "This URL is invalid or too long."));
    }
    if authority.contains('@') {
        return Err(crate::i18n::tr(
            locale,
            "地址不能包含用户名或密码。",
            "URLs cannot contain a username or password.",
        ));
    }
    if let Some(origin) = app_origin
        && let Some(app_auth) = origin
            .strip_prefix("http://")
            .or_else(|| origin.strip_prefix("https://"))
            .and_then(|s| s.split(['/', '?', '#']).next())
        && authority.eq_ignore_ascii_case(app_auth)
    {
        return Err(crate::i18n::tr(
            locale,
            "不能在嵌入浏览器中打开 DSH 应用自身。",
            "Cannot open the DSH app itself inside the embedded browser.",
        ));
    }
    Ok(normalized)
}

impl State {
    pub(crate) fn auto_collapse_sidebar_if_narrow(&mut self) {
        if self.window_width > 0.0 && self.window_width < 1024.0 {
            self.sidebar_collapsed = true;
        }
    }

    pub(crate) fn mark_scroll_right_tab(&mut self, sid: &str, pi: usize, ti: usize) {
        if let Some(id) = self
            .right_dock
            .sessions
            .get(sid)
            .and_then(|st| st.panes.get(pi))
            .and_then(|p| p.tabs.get(ti))
            .map(|t| t.id)
        {
            self.pending_scroll_right_tab = Some(format!("rdock-tab-wrap-{id}"));
        }
    }

    pub(crate) fn right_sidebar_expanded(&self) -> bool {
        self.right_dock.is_expanded(self.selected.as_deref())
    }

    pub(crate) fn right_sidebar_fullscreen(&self) -> bool {
        self.right_dock.is_fullscreen(self.selected.as_deref())
            || (self.right_sidebar_expanded() && self.window_width > 1.0 && self.window_width < 768.0)
    }

    pub(crate) fn toggle_right_sidebar(&mut self) {
        if self.uses_phone_drawers() {
            self.phone_drag = None;
            self.phone_right_open = !self.phone_right_open;
            if self.phone_right_open {
                self.phone_left_open = false;
                self.phone_left_settle = false;
                self.phone_right_settle = false;
                self.phone_right_collapse_on_settle = false;
                if let Some(sid) = self.selected.clone() {
                    self.right_dock.get_or_insert(&sid).expanded = true;
                }
            } else {
                self.phone_right_settle = true;
                self.phone_settle_until = 0.0;
                self.phone_right_collapse_on_settle = true;
            }
            return;
        }
        let Some(sid) = self.selected.clone() else {
            let msg = crate::i18n::tr(&self.locale, "请先选择会话", "Select a chat first");
            show_toast(self, msg);
            return;
        };
        let opening = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = !st.expanded;
            if !st.expanded {
                st.fullscreen = false;
            } else {
                st.ensure_pane();
            }
            st.expanded
        };
        if opening {
            self.auto_collapse_sidebar_if_narrow();
            self.load_terminal_env_if_needed(&sid);
        }
    }

    pub(crate) fn toggle_right_fullscreen(&mut self) {
        let Some(sid) = self.selected.clone() else {
            let msg = crate::i18n::tr(&self.locale, "请先选择会话", "Select a chat first");
            show_toast(self, msg);
            return;
        };
        let expanded = self.right_dock.get(&sid).is_some_and(|st| st.expanded);
        if !expanded {
            let msg = crate::i18n::tr(&self.locale, "请先展开右侧栏", "Open the right sidebar first");
            show_toast(self, msg);
            return;
        }
        let st = self.right_dock.get_or_insert(&sid);
        st.fullscreen = !st.fullscreen;
    }

    fn load_terminal_env_if_needed(&self, sid: &str) {
        if !sid.is_empty() && !self.right_dock.terminal_env_by_session.contains_key(sid) {
            self.send(Cmd::TerminalLoadEnv { session_id: sid.to_string() });
        }
    }

    pub(crate) fn open_guide_tab(&mut self) {
        let Some(sid) = self.selected.clone() else {
            let msg = crate::i18n::tr(&self.locale, "请先选择会话", "Select a chat first");
            show_toast(self, msg);
            return;
        };
        let (pi, ti) = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            st.push_or_focus_tab(DockPanelKind::Guide)
        };
        self.auto_collapse_sidebar_if_narrow();
        self.load_terminal_env_if_needed(&sid);
        self.mark_scroll_right_tab(&sid, pi, ti);
    }

    pub(crate) fn open_files_tab(&mut self) {
        self.open_files_tab_ex(false);
    }

    pub(crate) fn open_files_tab_ex(&mut self, replace_guide: bool) {
        let Some(sid) = self.selected.clone() else {
            let msg = crate::i18n::tr(&self.locale, "请先选择会话", "Select a chat first");
            show_toast(self, msg);
            return;
        };
        let cwd = self
            .sessions
            .iter()
            .find(|sess| sess.id == sid)
            .map(|sess| sess.cwd.clone())
            .unwrap_or_default();
        let (pi, ti) = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            if replace_guide {
                st.replace_or_open_tab(DockPanelKind::Files)
            } else {
                st.push_or_focus_tab(DockPanelKind::Files)
            }
        };
        self.auto_collapse_sidebar_if_narrow();
        self.mark_scroll_right_tab(&sid, pi, ti);

        if cwd.is_empty() {
            self.right_dock
                .files_by_session
                .entry(sid)
                .or_insert_with(|| FilesTreeState::new(String::new()));
            return;
        }
        let need_fetch = match self.right_dock.files_by_session.get(&sid) {
            Some(tree) => !tree.listings.contains_key(&tree.root_path),
            None => true,
        };
        if need_fetch {
            self.reload_workspace_files();
        }
    }

    pub(crate) fn reload_workspace_files(&mut self) {
        let Some(sid) = self.selected.clone() else { return };
        let cwd = self
            .sessions
            .iter()
            .find(|sess| sess.id == sid)
            .map(|sess| sess.cwd.clone())
            .unwrap_or_default();
        if cwd.is_empty() {
            self.right_dock.files_by_session.insert(sid, FilesTreeState::new(String::new()));
            return;
        }
        let (to_list, to_watch) = {
            let tree = self
                .right_dock
                .files_by_session
                .entry(sid.clone())
                .or_insert_with(|| FilesTreeState::new(cwd.clone()));
            if tree.root_path != cwd {
                *tree = FilesTreeState::new(cwd.clone());
            }
            let dirs: Vec<String> = tree.expanded_dirs.iter().cloned().collect();
            let mut to_list = Vec::new();
            let mut to_watch = Vec::new();
            for dir in dirs {
                tree.loading.insert(dir.clone());
                to_list.push(dir.clone());
                if tree.auto_refresh && !tree.watching.contains(&dir) {
                    tree.watching.insert(dir.clone());
                    to_watch.push(dir);
                }
            }
            (to_list, to_watch)
        };
        for dir in to_list {
            self.send(Cmd::WorkspaceFilesList { session_id: sid.clone(), path: dir });
        }
        for dir in to_watch {
            self.send(Cmd::WorkspaceFilesWatch { session_id: sid.clone(), path: dir });
        }
    }

    pub(crate) fn toggle_workspace_dir(&mut self, dir_path: &str) {
        let Some(sid) = self.selected.clone() else { return };
        let mut to_unwatch: Vec<String> = Vec::new();
        let mut fetch_list = false;
        let mut watch = false;
        {
            let Some(tree) = self.right_dock.files_by_session.get_mut(&sid) else { return };
            if tree.expanded_dirs.contains(dir_path) {
                let prefix = dir_path.trim_end_matches(['/', '\\']);
                let slash_pref = format!("{prefix}/");
                let bslash_pref = format!("{prefix}\\");
                tree.expanded_dirs.retain(|d| {
                    d != dir_path && !d.starts_with(&slash_pref) && !d.starts_with(&bslash_pref)
                });
                let rm_watch: Vec<String> = tree
                    .watching
                    .iter()
                    .filter(|d| {
                        *d == dir_path || d.starts_with(&slash_pref) || d.starts_with(&bslash_pref)
                    })
                    .cloned()
                    .collect();
                for w in rm_watch {
                    if tree.watching.remove(&w) {
                        to_unwatch.push(w);
                    }
                }
            } else {
                tree.expanded_dirs.insert(dir_path.to_string());
                if !tree.listings.contains_key(dir_path) {
                    tree.loading.insert(dir_path.to_string());
                    fetch_list = true;
                }
                if tree.auto_refresh && !tree.watching.contains(dir_path) {
                    tree.watching.insert(dir_path.to_string());
                    watch = true;
                }
            }
        }
        for up in to_unwatch {
            self.send(Cmd::WorkspaceFilesUnwatch { session_id: sid.clone(), path: up });
        }
        if fetch_list {
            let list_path = if dir_path.is_empty() { "." } else { dir_path };
            self.send(Cmd::WorkspaceFilesList { session_id: sid.clone(), path: list_path.to_string() });
        }
        if watch {
            self.send(Cmd::WorkspaceFilesWatch { session_id: sid, path: dir_path.to_string() });
        }
    }

    pub(crate) fn toggle_files_auto_refresh(&mut self) {
        let Some(sid) = self.selected.clone() else { return };
        let mut to_watch = Vec::new();
        let mut to_unwatch = Vec::new();
        {
            let Some(tree) = self.right_dock.files_by_session.get_mut(&sid) else { return };
            tree.auto_refresh = !tree.auto_refresh;
            if tree.auto_refresh {
                let dirs: Vec<String> = tree.expanded_dirs.iter().cloned().collect();
                for d in dirs {
                    if !tree.watching.contains(&d) {
                        tree.watching.insert(d.clone());
                        to_watch.push(d);
                    }
                }
            } else {
                to_unwatch = std::mem::take(&mut tree.watching).into_iter().collect();
            }
        }
        for d in to_watch {
            self.send(Cmd::WorkspaceFilesWatch { session_id: sid.clone(), path: d });
        }
        for p in to_unwatch {
            self.send(Cmd::WorkspaceFilesUnwatch { session_id: sid.clone(), path: p });
        }
    }

    pub(crate) fn open_file_in_right_sidebar(&mut self, path: &str) {
        self.open_doc_preview_at_line(path, None);
    }

    pub(crate) fn open_doc_preview_at_line(&mut self, path: &str, target_line: Option<usize>) {
        let Some(sid) = self.selected.clone() else {
            let msg = crate::i18n::tr(&self.locale, "请先选择会话", "Select a chat first");
            show_toast(self, msg);
            return;
        };
        let mut doc = DocPreviewState::new(path.to_string());
        doc.target_line = target_line;
        if target_line.is_some() && doc.viewer == files_panel::DocViewerKind::Markdown {
            doc.source_mode = true;
        }
        let viewer = doc.viewer;
        let p_owned = doc.path.clone();
        let (pi, ti) = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            st.push_or_focus_tab(DockPanelKind::DocumentPreview(doc))
        };
        let mut start_line = 1usize;
        if let Some(dp) = self.right_dock.doc_mut(&sid, pi, ti) {
            dp.target_line = target_line;
            dp.pending_scroll_line = target_line;
            if let Some(ln) = target_line {
                if dp.viewer == files_panel::DocViewerKind::Markdown {
                    dp.source_mode = true;
                }
                if ln > 2000 {
                    start_line = ln.saturating_sub(200).max(1);
                }
            }
            dp.start_line = start_line;
        }
        self.auto_collapse_sidebar_if_narrow();
        if target_line.is_none() {
            self.mark_scroll_right_tab(&sid, pi, ti);
        }
        self.fetch_doc_preview(&sid, &p_owned, viewer, start_line);
    }

    pub(crate) fn reload_doc_preview(&mut self, path: &str) {
        let Some(sid) = self.selected.clone() else { return };
        let mut target_viewer = files_panel::detect_viewer(path);
        let mut start_line = 1usize;
        self.right_dock.for_each_doc_mut(|doc_sid, doc| {
            if doc_sid == sid && doc.path == path {
                doc.loading = true;
                doc.error = None;
                doc.disk_changed = false;
                doc.disk_absent = false;
                doc.pending_scroll_line = doc.target_line;
                start_line = doc.target_line.map_or(1, |ln| if ln > 2000 { ln.saturating_sub(200).max(1) } else { 1 });
                doc.start_line = start_line;
                target_viewer = doc.viewer;
            }
        });
        self.fetch_doc_preview(&sid, path, target_viewer, start_line);
    }

    fn fetch_doc_preview(&self, sid: &str, path: &str, viewer: files_panel::DocViewerKind, start_line: usize) {
        if files_panel::is_workbook_zip(path)
            || matches!(
            viewer,
            files_panel::DocViewerKind::Image
                | files_panel::DocViewerKind::HtmlSource
                | files_panel::DocViewerKind::Pdf
        ) {
            self.send(Cmd::WorkspaceFilesReadBytes {
                session_id: sid.to_string(),
                path: path.to_string(),
            });
            self.send(Cmd::WorkspaceFilesWatch {
                session_id: sid.to_string(),
                path: path.to_string(),
            });
        } else if viewer == files_panel::DocViewerKind::Office {
            self.send(Cmd::OfficeRender {
                session_id: sid.to_string(),
                path: path.to_string(),
            });
            self.send(Cmd::WorkspaceFilesWatch {
                session_id: sid.to_string(),
                path: path.to_string(),
            });
        } else if viewer == files_panel::DocViewerKind::Fallback {
            self.send(Cmd::WorkspaceFilesStat {
                session_id: sid.to_string(),
                path: path.to_string(),
            });
        } else {
            self.send(Cmd::WorkspaceFilesRead {
                session_id: sid.to_string(),
                path: path.to_string(),
                offset: Some(start_line.max(1) as u64),
                limit: Some(2000),
                append: false,
            });
            self.send(Cmd::WorkspaceFilesWatch {
                session_id: sid.to_string(),
                path: path.to_string(),
            });
        }
    }

    pub(crate) fn open_changes_review_tab(&mut self, seq: u64, turn: u64, index: usize) {
        let Some(sid) = self.selected.clone() else { return };
        let (pi, ti) = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            st.push_or_focus_tab(DockPanelKind::ChangesReview(ChangesReviewState {
                seq,
                turn,
                selected_index: index,
                split_mode: true,
                wrap: true,
            }))
        };
        self.auto_collapse_sidebar_if_narrow();
        self.mark_scroll_right_tab(&sid, pi, ti);
        if !self.changes_summaries.contains_key(&seq) && !self.changes_loading.contains(&seq) {
            self.changes_loading.insert(seq);
            self.send(Cmd::FetchChangesSummary { session_id: sid.clone(), seq });
        }
        if !self.changes_diffs.contains_key(&(seq, index)) {
            self.send(Cmd::FetchChangesDiff { session_id: sid, seq, index });
        }
    }

    pub(crate) fn open_plan_tab(&mut self, title: String, markdown: String) {
        let Some(sid) = self.selected.clone() else { return };
        let (pi, ti) = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            st.push_or_focus_tab(DockPanelKind::Plan(PlanPreviewState { title, markdown }))
        };
        self.auto_collapse_sidebar_if_narrow();
        self.mark_scroll_right_tab(&sid, pi, ti);
    }

    pub(crate) fn open_subagent_tab(&mut self, child_id: String, label: String, mode: String) {
        let Some(sid) = self.selected.clone() else { return };
        let (pi, ti) = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            st.push_or_focus_tab(DockPanelKind::Subagent(SubagentPreviewState {
                child_id: child_id.clone(),
                label,
                mode,
                timeline: Timeline::default(),
                loading: true,
                error: None,
                reply_edit: TextEdit::default(),
            }))
        };
        self.auto_collapse_sidebar_if_narrow();
        self.mark_scroll_right_tab(&sid, pi, ti);
        self.send(Cmd::FetchSubagentSnapshot { session_id: child_id, parent_id: sid });
    }

    pub(crate) fn open_new_terminal_tab(&mut self, shell_path: Option<String>) {
        self.open_new_terminal_tab_ex(shell_path, false);
    }

    pub(crate) fn open_new_terminal_tab_ex(&mut self, shell_path: Option<String>, replace_guide: bool) {
        let Some(sid) = self.selected.clone() else {
            let msg = crate::i18n::tr(&self.locale, "请先选择会话", "Select a chat first");
            show_toast(self, msg);
            return;
        };
        self.load_terminal_env_if_needed(&sid);
        // host 的 terminal/create 在省略 shellPath 时用 defaultShell，Windows 上是 cmd.exe。
        // shellPath 还必须等于 terminal/shells 返回的路径，所以默认项从那份列表里挑。
        let shell_path = match shell_path {
            Some(path) => {
                self.right_dock.pending_default_terminal = None;
                Some(path)
            }
        None => {
            let preferred = self
                .right_dock
                .terminal_env(&sid)
                .and_then(|(_, shells, _)| preferred_user_shell(shells).map(|sh| sh.path.clone()));
            let env_ready = self.right_dock.terminal_env(&sid).is_some();
            if !env_ready {
                self.right_dock.pending_default_terminal = Some(PendingDefaultTerminal {
                    session_id: sid,
                    replace_guide,
                });
                return;
            }
            self.right_dock.pending_default_terminal = None;
            preferred
        }
        };
        let term_id = uuid::Uuid::new_v4().to_string();
        let chosen_shell = shell_path.as_ref().and_then(|sp| {
            self.right_dock
                .terminal_env(&sid)
                .and_then(|(_, shs, _)| shs.iter().find(|sh| sh.path == *sp).cloned())
        });
        let tab = TerminalTabState::new(term_id.clone(), chosen_shell);
        let (pi, ti) = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            if replace_guide {
                st.replace_or_open_tab(DockPanelKind::Terminal(tab))
            } else {
                st.push_or_focus_tab(DockPanelKind::Terminal(tab))
            }
        };
        self.auto_collapse_sidebar_if_narrow();
        self.mark_scroll_right_tab(&sid, pi, ti);
        let (init_cols, init_rows) = self
            .right_dock
            .terminal_env(&sid)
            .and_then(|(env_res, _, _)| env_res.as_ref().ok())
            .map(|env| (80u16.min(env.max_cols.max(20)), 24u16.min(env.max_rows.max(5))))
            .unwrap_or((80, 24));
        self.send(Cmd::TerminalCreate {
            session_id: sid,
            id: term_id,
            cols: init_cols,
            rows: init_rows,
            shell_path,
        });
    }

    pub(crate) fn attach_existing_terminal(&mut self, info: TerminalInfo) {
        let Some(sid) = self.selected.clone() else { return };
        let existing_pos = self.right_dock.sessions.get(&sid).and_then(|st| {
            st.panes.iter().enumerate().find_map(|(pi, pane)| {
                pane.tabs
                    .iter()
                    .position(|t| matches!(&t.panel, DockPanelKind::Terminal(tt) if tt.id == info.id))
                    .map(|ti| (pi, ti))
            })
        });
        if let Some((pi, ti)) = existing_pos {
            {
                let st = self.right_dock.get_or_insert(&sid);
                st.expanded = true;
                st.active_pane = pi;
                st.panes[pi].active_tab = ti;
            }
            self.auto_collapse_sidebar_if_narrow();
            self.mark_scroll_right_tab(&sid, pi, ti);
            self.reattach_terminal(pi, ti);
            return;
        }
        let mut tab = TerminalTabState::new(info.id.clone(), Some(info.shell.clone()));
        tab.apply_info(&info);
        let (pi, ti) = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            st.push_or_focus_tab(DockPanelKind::Terminal(tab))
        };
        self.auto_collapse_sidebar_if_narrow();
        self.mark_scroll_right_tab(&sid, pi, ti);
        let tid = info.id.clone();
        self.send(Cmd::TerminalAttach { session_id: sid, id: tid });
    }

    pub(crate) fn reattach_terminal(&mut self, pane_idx: usize, tab_idx: usize) {
        let Some(sid) = self.selected.clone() else { return };
        let Some(term) = self.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else { return };
        term.error = None;
        if term.state == "disconnected" {
            term.state = "running".to_string();
        }
        term.set_writable(true);
        let tid = term.id.clone();
        self.send(Cmd::TerminalAttach { session_id: sid, id: tid });
    }

    pub(crate) fn open_browser_tab(&mut self, initial_url: Option<String>) {
        self.open_browser_tab_ex(initial_url, false);
    }

    pub(crate) fn open_browser_tab_ex(&mut self, initial_url: Option<String>, replace_guide: bool) {
        let Some(sid) = self.selected.clone() else {
            let msg = crate::i18n::tr(&self.locale, "请先选择会话", "Select a chat first");
            show_toast(self, msg);
            return;
        };
        let mut tab = BrowserTabState::new(initial_url.clone());
        let mut start_url: Option<String> = None;
        if let Some(u) = initial_url {
            match validate_browser_url_in(&u, self.right_dock.host_origin.as_deref(), &self.locale) {
                Ok(valid) => {
                    tab.current_url = valid.clone();
                    tab.url_edit = text_edit_from(&valid);
                    start_url = Some(valid);
                }
                Err(msg) => tab.validation_error = Some(msg.to_string()),
            }
        }
        if let Some(valid) = start_url {
            let tid = self.browser_engine.alloc_tab_id();
            tab.tab_id = tid;
            tab.native_surface = self.browser_engine.start_tab(
                tid,
                tab.sandbox_enabled,
                Some(BrowserCmd::Navigate(valid)),
            );
            if tab.native_surface.is_some() {
                tab.loading = true;
                self.browser_engine.send(tid, BrowserCmd::SetColorScheme(self.dark));
                if (tab.zoom - 1.0).abs() > 0.01 {
                    self.browser_engine.send(tid, BrowserCmd::SetZoom(tab.zoom));
                }
            }
        }
        let (pi, ti) = {
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            if replace_guide {
                st.replace_or_open_tab(DockPanelKind::Browser(tab))
            } else {
                st.push_or_focus_tab(DockPanelKind::Browser(tab))
            }
        };
        self.auto_collapse_sidebar_if_narrow();
        self.mark_scroll_right_tab(&sid, pi, ti);
    }

    pub(crate) fn split_right_pane(&mut self) {
        let Some(sid) = self.selected.clone() else { return };
        let w = self.effective_right_width();
        let loc = self.locale.clone();
        let res = {
            let st = self.right_dock.get_or_insert(&sid);
            if !st.expanded {
                Err(crate::i18n::tr(&loc, "请先展开右侧栏", "Open the right sidebar first"))
            } else {
                let src_pane = st.active_pane.min(st.panes.len().saturating_sub(1));
                st.split_pane_in(w, src_pane, &loc)
                    .map(|()| (st.active_pane, st.panes[st.active_pane].active_tab))
            }
        };
        match res {
            Ok((pi, ti)) => self.mark_scroll_right_tab(&sid, pi, ti),
            Err(msg) => show_toast(self, msg),
        }
    }

    pub(crate) fn close_active_right_tab(&mut self) {
        let Some(sid) = self.selected.clone() else { return };
        let Some(st) = self.right_dock.sessions.get_mut(&sid) else { return };
        if !st.expanded {
            return;
        }
        let pi = st.active_pane.min(st.panes.len().saturating_sub(1));
        let ti = st.panes[pi].active_tab;
        if let Some(panel) = st.close_tab(pi, ti) {
            self.cleanup_closed_panel(&sid, panel);
        }
    }

    pub(crate) fn cleanup_closed_panel(&self, sid: &str, panel: DockPanelKind) {
        match panel {
            DockPanelKind::Terminal(t) => {
                self.send(Cmd::TerminalClose { session_id: sid.to_string(), id: t.id });
            }
            DockPanelKind::Browser(b) => {
                if b.tab_id != 0 {
                    self.browser_engine.close_tab(b.tab_id);
                }
            }
            DockPanelKind::DocumentPreview(d) => {
                self.send(Cmd::WorkspaceFilesUnwatch { session_id: sid.to_string(), path: d.path });
                if d.html_tab_id != 0 {
                    self.browser_engine.close_tab(d.html_tab_id);
                }
                if let Some(tmp) = d.pdf_temp_path {
                    let _ = std::fs::remove_file(tmp);
                }
            }
            DockPanelKind::Subagent(s) => {
                self.send(Cmd::CloseSubagentStream { subagent_id: s.child_id });
            }
            _ => {}
        }
    }

    pub(crate) fn refresh_active_right_tab(&mut self) {
        let Some(sid) = self.selected.clone() else { return };
        let action = {
            let Some(st) = self.right_dock.sessions.get(&sid) else { return };
            if !st.expanded {
                return;
            }
            let Some(pane) = st.panes.get(st.active_pane) else { return };
            let Some(tab) = pane.current_tab() else { return };
            match &tab.panel {
                DockPanelKind::Files => Some(1u8),
                DockPanelKind::Browser(b) => {
                    if b.tab_id != 0 {
                        self.browser_engine.send(b.tab_id, BrowserCmd::Reload);
                    }
                    None
                }
                DockPanelKind::DocumentPreview(d) => {
                    let p = d.path.clone();
                    self.reload_doc_preview(&p);
                    None
                }
                DockPanelKind::ChangesReview(c) => {
                    self.send(Cmd::FetchChangesSummary { session_id: sid.clone(), seq: c.seq });
                    self.send(Cmd::FetchChangesDiff {
                        session_id: sid.clone(),
                        seq: c.seq,
                        index: c.selected_index,
                    });
                    None
                }
                DockPanelKind::Subagent(sub) => {
                    self.send(Cmd::FetchSubagentSnapshot {
                        session_id: sub.child_id.clone(),
                        parent_id: sid.clone(),
                    });
                    None
                }
                _ => {
                    let msg = crate::i18n::tr(&self.locale, "当前页面不支持刷新", "Refresh is not supported on this page");
                    show_toast(self, msg);
                    None
                }
            }
        };
        if action == Some(1) {
            self.reload_workspace_files();
        }
    }

    pub(crate) fn handle_terminal_frame(&mut self, id: &str, frame: TerminalFrameKind) {
        let mut sync_targets: Vec<(String, usize, usize)> = Vec::new();
        for (sid, st) in &mut self.right_dock.sessions {
            for (pi, pane) in st.panes.iter_mut().enumerate() {
                for (ti, tab) in pane.tabs.iter_mut().enumerate() {
                    if let DockPanelKind::Terminal(term) = &mut tab.panel
                        && term.id == id
                    {
                        match &frame {
                            TerminalFrameKind::Snapshot { sequence, screen, info, writable } => {
                                term.last_sequence = *sequence;
                                term.apply_info(info);
                                term.set_writable(*writable);
                                if !screen.is_empty() {
                                    term.set_screen(screen);
                                }
                                sync_targets.push((sid.clone(), pi, ti));
                            }
                            TerminalFrameKind::Output { sequence, data } => {
                                if term.last_sequence > 0 && *sequence > term.last_sequence + 1 {
                                    eprintln!(
                                        "[dsh-shell] terminal {}: output sequence gap {} -> {}",
                                        term.id, term.last_sequence, sequence
                                    );
                                }
                                if *sequence > 0 {
                                    term.last_sequence = *sequence;
                                }
                                term.append_output(data);
                            }
                            TerminalFrameKind::State { info, writable } => {
                                term.apply_info(info);
                                term.set_writable(*writable);
                                sync_targets.push((sid.clone(), pi, ti));
                            }
                            TerminalFrameKind::Ack { refusal, .. } => {
                                if let Some(reason) = refusal.as_deref() {
                                    match reason {
                                        "read-only" => term.set_writable(false),
                                        "not-running" => {
                                            term.set_writable(false);
                                            if term.state == "running" {
                                                term.state = "exited".to_string();
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            TerminalFrameKind::Closed(err) => {
                                if term.state == "running" || term.state == "creating" {
                                    term.state = "disconnected".to_string();
                                    if err.is_some() {
                                        term.error = err.clone();
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for (sid, pi, ti) in sync_targets {
            terminal_panel::sync_terminal_resize(self, &sid, pi, ti);
        }
    }
}

fn format_plain_shortcut(raw: &str) -> String {
    raw.split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|part| match part {
            "Mod" => "Ctrl",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn guide_panel_view(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    // 官方 design-platform.css --dsw-specific-guide-hero: 严格无蓝调纯灰（浅 #E5E5E5 / 深 #3C3C3D）
    let hero_ink = hexrgb(if s.dark { 0x3C3C3D } else { 0xE5E5E5 }, 1.0);

    let capsule_with = |key_id: &'static str,
                        art: El,
                        title: &'static str,
                        desc: Option<&'static str>,
                        shortcut: Option<String>| {
        let mut text_col = col().grow(1.0).min_w(0.0).gap(3.0).child(
            text(title)
                .font(type_s14(400.0))
                .color(d.text)
                .truncate(),
        );
        if let Some(d_txt) = desc {
            text_col = text_col.child(text(d_txt).font(type_t11(400.0)).color(d.tertiary).truncate());
        }
        let mut card = row()
            .key(key_id)
            .role("button")
            .label(title)
            .focusable(true)
            .w_full()
            .max_w(380.0)
            .min_h(56.0)
            .px(20.0)
            .py(14.0)
            .gap(14.0)
            .radius(20.0)
            .center_y()
            .fill(d.layer_1)
            .border(0.5, d.border_l3)
            .hover_fill(d.hover)
            .child(row().w(26.0).h(26.0).center().child(art))
            .child(text_col);
        if let Some(sc_txt) = shortcut {
            card = card.child(text(sc_txt).font(type_xxs12(400.0)).color(d.tertiary));
        }
        card
    };

    let en = crate::i18n::is_en(&s.locale);
    let guide_key = |id: &str, def: &str| -> String {
        match s.custom_shortcuts.get(id).map(String::as_str) {
            Some(v) if v.eq_ignore_ascii_case("NONE") || v.trim().is_empty() => {
                if en { "Unbound".to_string() } else { "未绑定".to_string() }
            }
            Some(v) => format_plain_shortcut(v),
            None => format_plain_shortcut(def),
        }
    };

    let (shells, host_terms) = s
        .selected
        .as_deref()
        .and_then(|sid| s.right_dock.terminal_env(sid))
        .map(|(_, shs, ts)| (shs.clone(), ts.clone()))
        .unwrap_or_default();

    let mut shell_menu_col = col().min_w(170.0).max_w(260.0).py(4.0).gap(2.0);
    let running_terms: Vec<TerminalInfo> = host_terms
        .into_iter()
        .filter(|ht| ht.state == "running")
        .collect();
    if !running_terms.is_empty() {
        shell_menu_col = shell_menu_col.child(
            text(if en { "Attach running terminal" } else { "恢复运行中终端" })
                .font(type_t11(600.0))
                .color(d.tertiary)
                .px(10.0)
                .py(4.0),
        );
        for ht in running_terms {
            let ht_o = ht.clone();
            let lbl = if ht.title.trim().is_empty() {
                if en { "Terminal" } else { "终端" }.to_string()
            } else {
                ht.title.clone()
            };
            shell_menu_col = shell_menu_col.child(
                row()
                    .role("menuitem")
                    .label(lbl.clone())
                    .focusable(true)
                    .w_full()
                    .h(28.0)
                    .px(10.0)
                    .gap(6.0)
                    .center_y()
                    .radius(6.0)
                    .hover_fill(d.hover)
                    .child(el().w(6.0).h(6.0).radius(3.0).fill(d.success))
                    .child(text(lbl).font(type_xxs12(400.0)).color(d.text).truncate())
                    .on_press(move |s: &mut State| {
                        s.right_dock.guide_shell_menu_open = false;
                        s.attach_existing_terminal(ht_o.clone());
                    }),
            );
        }
        shell_menu_col = shell_menu_col.child(el().w_full().h(0.5).my(2.0).fill(d.border_l1));
    }
    if shells.is_empty() {
        let lbl = if en { "Default shell" } else { "默认 Shell" };
        shell_menu_col = shell_menu_col.child(
            row()
                .role("menuitem")
                .label(lbl)
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .hover_fill(d.hover)
                .child(icon(&icons::TERMINAL, 12.0).color(d.secondary))
                .child(text(lbl).font(type_xxs12(400.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.right_dock.guide_shell_menu_open = false;
                    s.open_new_terminal_tab_ex(None, true);
                }),
        );
    } else {
        for sh in &shells {
            let sh_path = sh.path.clone();
            let sh_name = if sh.name.is_empty() {
                sh.path
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(if en { "Terminal" } else { "终端" })
                    .to_string()
            } else {
                sh.name.clone()
            };
            shell_menu_col = shell_menu_col.child(
                row()
                    .role("menuitem")
                    .label(sh_name.clone())
                    .focusable(true)
                    .w_full()
                    .h(28.0)
                    .px(10.0)
                    .gap(6.0)
                    .center_y()
                    .radius(6.0)
                    .hover_fill(d.hover)
                    .child(icon(&icons::TERMINAL, 12.0).color(d.secondary))
                    .child(text(sh_name).font(type_xxs12(400.0)).color(d.text).truncate())
                    .on_press(move |s: &mut State| {
                        s.right_dock.guide_shell_menu_open = false;
                        s.open_new_terminal_tab_ex(Some(sh_path.clone()), true);
                    }),
            );
        }
    }

    let shell_picker = Popover::new("guide-shell-menu")
        .label(if en { "Select shell" } else { "选择 Shell" })
        .trigger(
            row()
                .w(20.0)
                .h(20.0)
                .radius(4.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CHEVRON_DOWN, 14.0).color(d.tertiary)),
        )
        .open(s.right_dock.guide_shell_menu_open)
        .placement(Placement::BottomEnd)
        .gutter(6.0)
        .padding(4.0)
        .child(rune_kit::popover::fit_scroll(shell_menu_col).max_h(260.0))
        .on_close(|s: &mut State| s.right_dock.guide_shell_menu_open = false)
        .build(&kit, layers)
        .role("button")
        .label(if en { "Choose terminal shell" } else { "选择终端 Shell" })
        .focusable(true)
        .on_press(|s: &mut State| {
            s.right_dock.guide_more_menu_open = false;
            if let Some(sid) = s.selected.clone() {
                s.send(Cmd::TerminalLoadEnv { session_id: sid });
            }
            s.right_dock.guide_shell_menu_open = !s.right_dock.guide_shell_menu_open;
        });

    let term_card = row()
        .w_full()
        .max_w(380.0)
        .min_h(56.0)
        .px(20.0)
        .py(14.0)
        .gap(14.0)
        .radius(20.0)
        .center_y()
        .fill(d.layer_1)
        .border(0.5, d.border_l3)
        .hover_fill(d.hover)
        .on_press(|s: &mut State| s.open_new_terminal_tab_ex(None, true))
        .child(
            row()
                .w(26.0)
                .h(26.0)
                .center()
                .child(icon(&icons::GUIDE_TERMINAL, 26.0).color(hexrgb(0x679EFE, 1.0))),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(
                            row()
                                .key("guide-open-terminal")
                                .role("button")
                                .label(if en { "New terminal" } else { "新建终端" })
                                .focusable(true)
                                .center_y()
                                .child(
                                    text(if en { "New terminal" } else { "新建终端" })
                                        .font(type_s14(400.0))
                                        .color(d.text)
                                        .truncate(),
                                )
                                .on_press(|s: &mut State| s.open_new_terminal_tab_ex(None, true)),
                        )
                        .child(shell_picker),
                )
                .child(
                    text(if en {
                        "Run commands in this session's workspace"
                    } else {
                        "在会话工作区运行命令"
                    })
                    .font(type_t11(400.0))
                    .color(d.tertiary)
                    .truncate(),
                ),
        )
        .child(text(guide_key("new_terminal", "Ctrl + `")).font(type_xxs12(400.0)).color(d.tertiary));

    let more_menu_col = col()
        .w(368.0)
        .max_w(380.0)
        .py(4.0)
        .gap(2.0)
        .child(
            row()
                .key("guide-more-plugins")
                .role("menuitem")
                .label(if en { "Browse other plugins" } else { "浏览更多插件" })
                .focusable(true)
                .w_full()
                .h(34.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .radius(8.0)
                .hover_fill(d.hover)
                .child(icon(&icons::PLUGIN_PINWHEEL, 16.0).color(d.secondary))
                .child(
                    text(if en { "Browse other plugins" } else { "浏览更多插件" })
                        .font(type_xxs12(400.0))
                        .color(d.text),
                )
                .on_press(|s: &mut State| {
                    s.right_dock.guide_more_menu_open = false;
                    s.open_plugins_page();
                }),
        )
        .child(
            row()
                .key("guide-more-create-plugin")
                .role("menuitem")
                .label(if en { "Create your plugin" } else { "创建你的插件" })
                .focusable(true)
                .w_full()
                .h(34.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .radius(8.0)
                .hover_fill(d.hover)
                .child(icon(&icons::PLUS, 16.0).color(d.secondary))
                .child(
                    text(if en { "Create your plugin" } else { "创建你的插件" })
                        .font(type_xxs12(400.0))
                        .color(d.text),
                )
                .on_press(|s: &mut State| {
                    s.right_dock.guide_more_menu_open = false;
                    s.view_plugins = false;
                    s.view_schedules = false;
                    let prompt = crate::i18n::tr(
                        &s.locale,
                        "创建一个带右侧栏入口的 DSH 插件。",
                        "Create a DSH plugin with a right sidebar entry.",
                    )
                    .to_string();
                    s.pending_launch_prompt = Some((prompt, Vec::new(), Vec::new(), "queue".to_string()));
                    let cwd = s
                        .selected
                        .as_deref()
                        .and_then(|sid| s.sessions.iter().find(|x| x.id == sid))
                        .map(|x| x.cwd.clone())
                        .unwrap_or_else(|| s.new_session_cwd.text.trim().to_string());
                    s.send(Cmd::CreateSession { cwd });
                }),
        );

    let more_trigger = capsule_with(
        "guide-open-more",
        icon(&icons::GUIDE_MORE, 22.0).color(hexrgb(0xA6B2C7, 1.0)).into(),
        if en { "More tools" } else { "更多工具" },
        None,
        None,
    )
    .on_press(|s: &mut State| {
        s.right_dock.guide_shell_menu_open = false;
        s.right_dock.guide_more_menu_open = !s.right_dock.guide_more_menu_open;
    });
    let more_card = Popover::new("guide-more-menu")
        .label(if en { "More tools" } else { "更多工具" })
        .trigger(more_trigger)
        .open(s.right_dock.guide_more_menu_open)
        .placement(Placement::BottomEnd)
        .gutter(6.0)
        .padding(4.0)
        .child(more_menu_col)
        .on_close(|s: &mut State| s.right_dock.guide_more_menu_open = false)
        .build(&kit, layers)
        .w_full()
        .max_w(380.0);

    let page = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .px(24.0)
        .gap(14.0)
        .child(row().mb(16.0).center().child(icon(&icons::COMPASS, 56.0).color(hero_ink)))
        .child(
            capsule_with(
                "guide-open-files",
                el().w(26.0)
                    .h(26.0)
                    .pixels_fit(&icons::guide_files_artwork(), SurfaceFit::Fit)
                    .into(),
                if en { "Workspace files" } else { "工作区文件" },
                Some(if en {
                    "Browse files in this session's workspace"
                } else {
                    "浏览会话工作区的文件"
                }),
                Some(guide_key("open_workspace_files", "Ctrl + P")),
            )
            .on_press(|s: &mut State| s.open_files_tab_ex(true)),
        )
        .child(term_card)
        .child(
            capsule_with(
                "guide-open-browser",
                icon(&icons::GUIDE_BROWSER, 26.0)
                    .color(hexrgb(0x539CFA, 1.0))
                    .into(),
                if en { "Browser" } else { "浏览器" },
                Some(if en { "Browse web pages" } else { "浏览网页" }),
                Some(guide_key("new_browser", "Ctrl + T")),
            )
            .on_press(|s: &mut State| s.open_browser_tab_ex(None, true)),
        )
        .child(more_card);

    page.child(el().h(28.0)).into()
}

fn diff_line_pair(ln: &str) -> (&str, i8) {
    if let Some(rest) = ln.strip_prefix('+') {
        (rest, 1)
    } else if let Some(rest) = ln.strip_prefix('-') {
        (rest, -1)
    } else if let Some(rest) = ln.strip_prefix(' ') {
        (rest, 0)
    } else {
        (ln, 0)
    }
}

fn render_diff_hunk(
    file_path: &str,
    hunk: &ChangesDiffHunk,
    split: bool,
    wrap: bool,
    dark: bool,
) -> El {
    let d = dsw(dark);
    let mono = mono_style(11.5, 17.5);
    let lang = files_panel::ext_lang(file_path);
    let mut c = col()
        .w_full()
        .radius(6.0)
        .border(0.8, d.border_l1)
        .clip_rounded(6.0)
        .child(
            row()
                .w_full()
                .h(24.0)
                .px(10.0)
                .center_y()
                .fill(d.code_banner)
                .child(
                    text(format!(
                        "@@ -{},{} +{},{} @@",
                        hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
                    ))
                    .font(type_t11(500.0))
                    .color(d.tertiary),
                ),
        );

    let line_text = |txt: &str, color: Color, intra: Option<(std::ops::Range<usize>, Color)>| {
        let content = if txt.is_empty() { " " } else { txt };
        let mut spans = if txt.is_empty() {
            Vec::new()
        } else {
            files_panel::highlight_single_line(lang, txt, dark)
        };
        if let Some((r, bgc)) = intra
            && r.end > r.start
            && r.end <= content.len()
        {
            spans.push(rune::Span::new(r.start, r.end).bg(bgc, 1.0));
        }
        let t = text(content.to_string())
            .font(mono.clone())
            .color(color)
            .spans(spans)
            .grow(1.0)
            .min_w(0.0)
            .selectable(true);
        if wrap { t.wrap_anywhere() } else { t }
    };

    if !split {
        let mut old_ln = hunk.old_start;
        let mut new_ln = hunk.new_start;
        for ln in &hunk.lines {
            let (body_txt, kind) = diff_line_pair(ln);
            let (old_s, new_s) = if kind > 0 {
                let s = format!("{new_ln:>3}");
                new_ln += 1;
                ("   ".to_string(), s)
            } else if kind < 0 {
                let s = format!("{old_ln:>3}");
                old_ln += 1;
                (s, "   ".to_string())
            } else {
                let so = format!("{old_ln:>3}");
                let sn = format!("{new_ln:>3}");
                old_ln += 1;
                new_ln += 1;
                (so, sn)
            };
            let (bg, fg, bar_c) = if kind > 0 {
                (d.success.alpha(0.11), d.text, d.success)
            } else if kind < 0 {
                (d.error.alpha(0.11), d.text, d.error)
            } else {
                (d.code_bg, d.secondary, Color::TRANSPARENT)
            };
            let prefix = if kind > 0 { "+" } else if kind < 0 { "-" } else { " " };
            c = c.child(
                row()
                    .w_full()
                    .fill(bg)
                    .child(el().w(2.0).min_h(19.0).fill(bar_c))
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .px(6.0)
                            .py(1.5)
                            .gap(6.0)
                            .child(text(old_s).font(mono.clone()).color(if kind < 0 { bar_c } else { d.caption }))
                            .child(text(new_s).font(mono.clone()).color(if kind > 0 { bar_c } else { d.caption }))
                            .child(text(prefix).font(mono.clone()).color(if kind == 0 { d.caption } else { bar_c }))
                            .child(line_text(body_txt, fg, None)),
                    ),
            );
        }
        return c.into();
    }

    // Split 左右并排 Diff（连续 - 块与连续 + 块逐行配对 + 行内 token 级增量高亮）
    let mut old_ln = hunk.old_start;
    let mut new_ln = hunk.new_start;
    let mut i = 0;
    while i < hunk.lines.len() {
        let (_, kind) = diff_line_pair(&hunk.lines[i]);
        if kind == 0 {
            let (txt, _) = diff_line_pair(&hunk.lines[i]);
            c = c.child(
                row()
                    .w_full()
                    .fill(d.code_bg)
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .px(6.0)
                            .py(1.5)
                            .gap(6.0)
                            .border_sides([0.0, 0.8, 0.0, 0.0], d.border_l1)
                            .child(text(format!("{old_ln:>3}")).font(mono.clone()).color(d.caption))
                            .child(line_text(txt, d.secondary, None)),
                    )
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .px(6.0)
                            .py(1.5)
                            .gap(6.0)
                            .child(text(format!("{new_ln:>3}")).font(mono.clone()).color(d.caption))
                            .child(line_text(txt, d.secondary, None)),
                    ),
            );
            old_ln += 1;
            new_ln += 1;
            i += 1;
            continue;
        }
        let mut dels = Vec::new();
        while i < hunk.lines.len() && diff_line_pair(&hunk.lines[i]).1 == -1 {
            dels.push(diff_line_pair(&hunk.lines[i]).0);
            i += 1;
        }
        let mut adds = Vec::new();
        while i < hunk.lines.len() && diff_line_pair(&hunk.lines[i]).1 == 1 {
            adds.push(diff_line_pair(&hunk.lines[i]).0);
            i += 1;
        }
        let rows_count = dels.len().max(adds.len());
        for k in 0..rows_count {
            let (old_intra, new_intra) = match (dels.get(k), adds.get(k)) {
                (Some(a), Some(b)) => files_panel::intra_line_diff_ranges(a, b),
                _ => (None, None),
            };
            let left = if let Some(txt) = dels.get(k) {
                let n = old_ln;
                old_ln += 1;
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .fill(d.error.alpha(0.11))
                    .border_sides([0.0, 0.8, 0.0, 0.0], d.border_l1)
                    .child(el().w(2.0).min_h(19.0).fill(d.error))
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .px(6.0)
                            .py(1.5)
                            .gap(6.0)
                            .child(text(format!("{n:>3}")).font(mono.clone()).color(d.error))
                            .child(line_text(txt, d.text, old_intra.map(|r| (r, d.error.alpha(0.28))))),
                    )
            } else {
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .px(6.0)
                    .py(1.5)
                    .fill(d.layer_1.alpha(0.5))
                    .border_sides([0.0, 0.8, 0.0, 0.0], d.border_l1)
                    .child(text(" ").font(mono.clone()))
            };
            let right = if let Some(txt) = adds.get(k) {
                let n = new_ln;
                new_ln += 1;
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .fill(d.success.alpha(0.11))
                    .child(el().w(2.0).min_h(19.0).fill(d.success))
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .px(6.0)
                            .py(1.5)
                            .gap(6.0)
                            .child(text(format!("{n:>3}")).font(mono.clone()).color(d.success))
                            .child(line_text(txt, d.text, new_intra.map(|r| (r, d.success.alpha(0.28))))),
                    )
            } else {
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .px(6.0)
                    .py(1.5)
                    .fill(d.layer_1.alpha(0.5))
                    .child(text(" ").font(mono.clone()))
            };
            c = c.child(row().w_full().child(left).child(right));
        }
    }
    c.into()
}

fn changes_review_view(
    s: &State,
    pane_idx: usize,
    tab_idx: usize,
    rev: &ChangesReviewState,
) -> El {
    let d = dsw(s.dark);
    let seq = rev.seq;
    let selected = rev.selected_index;
    let summary_res = s.changes_summaries.get(&seq);

    let en = crate::i18n::is_en(&s.locale);
    let mut header = row()
        .w_full()
        .min_h(34.0)
        .px(10.0)
        .py(5.0)
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(icon(&icons::DIFF, 13.0).color(d.blue))
        .child(
            text(if en {
                format!("Turn {} changes", rev.turn)
            } else {
                format!("第 {} 轮改动", rev.turn)
            })
                .font(type_xs13(600.0))
                .color(d.text),
        )
        .child(spacer())
        .child(
            row()
                .key(format!("rev-split-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Split diff" } else { "左右对比" })
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .fill(if rev.split_mode { d.blue.alpha(0.14) } else { d.layer_1 })
                .border(0.8, if rev.split_mode { d.blue.alpha(0.4) } else { d.border_l1 })
                .child(icon(&icons::COMPARE_SPLIT, 11.5).color(if rev.split_mode { d.blue } else { d.secondary }))
                .child(
                    text(if rev.split_mode {
                        if en { "Split diff" } else { "左右对比" }
                    } else if en {
                        "Unified diff"
                    } else {
                        "单栏对比"
                    })
                        .font(type_t11(500.0))
                        .color(if rev.split_mode { d.blue } else { d.secondary }),
                )
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(st) = s.right_dock.sessions.get_mut(&sid)
                        && let Some(tab) = st.panes.get_mut(pane_idx).and_then(|p| p.tabs.get_mut(tab_idx))
                        && let DockPanelKind::ChangesReview(c) = &mut tab.panel
                    {
                        c.split_mode = !c.split_mode;
                    }
                }),
        )
        .child(
            row()
                .key(format!("rev-wrap-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Word wrap" } else { "自动换行" })
                .focusable(true)
                .h(24.0)
                .px(7.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if rev.wrap { &icons::WRAP_FILL } else { &icons::NOWRAP_FILL }, 11.5).color(d.secondary))
                .child(
                    text(if rev.wrap {
                        if en { "Wrap" } else { "换行" }
                    } else if en {
                        "No wrap"
                    } else {
                        "不换行"
                    })
                    .font(type_t11(400.0))
                    .color(d.secondary),
                )
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(st) = s.right_dock.sessions.get_mut(&sid)
                        && let Some(tab) = st.panes.get_mut(pane_idx).and_then(|p| p.tabs.get_mut(tab_idx))
                        && let DockPanelKind::ChangesReview(c) = &mut tab.panel
                    {
                        c.wrap = !c.wrap;
                    }
                }),
        );

    if let Some(Ok(sum)) = summary_res
        && let Some(f) = sum.files.get(selected)
    {
        let fpath = f.path.clone();
        let fpath_ext = f.path.clone();
        header = header
            .child(
                row()
                    .key(format!("rev-open-file-{pane_idx}-{tab_idx}"))
                    .role("button")
                    .label(if en { "Open full file in sidebar" } else { "在侧边栏打开整个文件" })
                    .focusable(true)
                    .h(24.0)
                    .px(8.0)
                    .gap(4.0)
                    .radius(6.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.8, d.border_l1)
                    .hover_fill(d.hover)
                    .child(icon(&icons::FILE_TEXT, 11.5).color(d.secondary))
                    .child(text(if en { "Open file" } else { "打开文件" }).font(type_t11(500.0)).color(d.secondary))
                    .on_press(move |s: &mut State| {
                        s.open_file_in_right_sidebar(&fpath);
                    }),
            )
            .child(
                row()
                    .key(format!("rev-open-app-{pane_idx}-{tab_idx}"))
                    .role("button")
                    .label(if en { "Open in system app" } else { "在系统应用中打开" })
                    .focusable(true)
                    .w(24.0)
                    .h(24.0)
                    .radius(6.0)
                    .center()
                    .fill(d.layer_1)
                    .border(0.8, d.border_l1)
                    .hover_fill(d.hover)
                    .child(icon(&icons::RIGHT_UP, 11.5).color(d.secondary))
                    .on_press(move |s: &mut State| {
                        s.send(Cmd::OpenWorkspacePath {
                            path: fpath_ext.clone(),
                            application: None,
                            reveal: false,
                        });
                    }),
            );
    }

    let mut body = col().w_full().grow(1.0).min_h(0.0).fill(d.base).child(header);

    match summary_res {
        None => {
            return body
                .child(col().w_full().grow(1.0).center().child(text(if en { "Loading changes…" } else { "正在读取改动…" }).font(type_xxs12(400.0)).color(d.tertiary)))
                .into();
        }
        Some(Err(err)) => {
            let emsg = if en { format!("Failed to load changes: {err}") } else { format!("无法读取改动：{err}") };
            let retry_lbl = crate::i18n::tr(&s.locale, "重试", "Retry");
            return body
                .child(
                    col()
                        .w_full()
                        .grow(1.0)
                        .center()
                        .px(16.0)
                        .gap(8.0)
                        .child(text(emsg).font(type_xxs12(400.0)).color(d.error).wrap())
                        .child(
                            row()
                                .key(format!("rev-sum-retry-{pane_idx}-{tab_idx}"))
                                .role("button")
                                .label(retry_lbl)
                                .focusable(true)
                                .h(26.0)
                                .px(12.0)
                                .radius(6.0)
                                .center()
                                .fill(d.layer_1)
                                .border(0.8, d.border_l2)
                                .hover_fill(d.hover)
                                .child(text(retry_lbl).font(type_xxs12(500.0)).color(d.text))
                                .on_press(move |s: &mut State| {
                                    if let Some(sid) = s.selected.clone() {
                                        s.changes_loading.insert(seq);
                                        s.send(Cmd::FetchChangesSummary { session_id: sid, seq });
                                    }
                                }),
                        ),
                )
                .into();
        }
        Some(Ok(sum)) => {
            if !sum.files.is_empty() {
                let mut pills = row()
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .gap(6.0)
                    .flex_wrap()
                    .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1);
                for (idx, f) in sum.files.iter().enumerate() {
                    let on = idx == selected;
                    let mut p = row()
                        .key(format!("rev-file-{pane_idx}-{tab_idx}-{idx}"))
                        .role("button")
                        .label(if en { format!("View changes in {}", f.display) } else { format!("查看 {} 的改动", f.display) })
                        .focusable(true)
                        .h(24.0)
                        .px(8.0)
                        .gap(5.0)
                        .radius(6.0)
                        .center_y()
                        .fill(if on { d.blue.alpha(0.14) } else { d.layer_1 })
                        .border(0.8, if on { d.blue } else { d.border_l1 })
                        .child(text(f.display.clone()).font(type_t11(if on { 500.0 } else { 400.0 })).color(if on { d.text } else { d.secondary }));
                    if f.binary {
                        p = p.child(text(if en { "Binary" } else { "二进制" }).font(type_t11(400.0)).color(d.caption));
                    } else if f.oversized {
                        p = p.child(text(if en { "Large" } else { "过大" }).font(type_t11(400.0)).color(d.warn_label));
                    } else {
                        if f.added > 0 {
                            p = p.child(text(format!("+{}", f.added)).font(type_t11(500.0)).color(d.success));
                        }
                        if f.deleted > 0 {
                            p = p.child(text(format!("-{}", f.deleted)).font(type_t11(500.0)).color(d.error));
                        }
                    }
                    p = p.on_press(move |s: &mut State| {
                        if let Some(sid) = s.selected.clone() {
                            if let Some(st) = s.right_dock.sessions.get_mut(&sid)
                                && let Some(tab) = st.panes.get_mut(pane_idx).and_then(|p| p.tabs.get_mut(tab_idx))
                                && let DockPanelKind::ChangesReview(c) = &mut tab.panel
                            {
                                c.selected_index = idx;
                            }
                            if !s.changes_diffs.contains_key(&(seq, idx)) {
                                s.send(Cmd::FetchChangesDiff { session_id: sid, seq, index: idx });
                            }
                        }
                    });
                    pills = pills.child(p);
                }
                body = body.child(pills);
            }

            let mut diff_area = col().w_full().px(12.0).py(10.0).gap(8.0);
            match s.changes_diffs.get(&(seq, selected)) {
                None => {
                    diff_area = diff_area.child(text(if en { "Loading diff…" } else { "正在读取改动…" }).font(type_xxs12(400.0)).color(d.tertiary));
                }
                Some(Err(err)) => {
                    let emsg = if en { format!("Failed to load diff: {err}") } else { format!("无法读取改动：{err}") };
                    let retry_lbl = crate::i18n::tr(&s.locale, "重试", "Retry");
                    diff_area = diff_area.child(
                        col()
                            .w_full()
                            .gap(6.0)
                            .child(text(emsg).font(type_xxs12(400.0)).color(d.error).wrap())
                            .child(
                                row()
                                    .w_full()
                                    .child(
                                        row()
                                            .key(format!("rev-diff-retry-{pane_idx}-{tab_idx}"))
                                            .role("button")
                                            .label(retry_lbl)
                                            .focusable(true)
                                            .h(24.0)
                                            .px(10.0)
                                            .radius(6.0)
                                            .center()
                                            .fill(d.layer_1)
                                            .border(0.8, d.border_l2)
                                            .hover_fill(d.hover)
                                            .child(text(retry_lbl).font(type_t11(500.0)).color(d.text))
                                            .on_press(move |s: &mut State| {
                                                if let Some(sid) = s.selected.clone() {
                                                    s.send(Cmd::FetchChangesDiff {
                                                        session_id: sid,
                                                        seq,
                                                        index: selected,
                                                    });
                                                }
                                            }),
                                    ),
                            ),
                    );
                }
                Some(Ok(diff)) => {
                    let msg = match diff.kind.as_str() {
                        "binary" => Some(if en { "Binary file — diff not shown" } else { "二进制文件，无法显示改动" }),
                        "oversized" => Some(if en { "File too large to display diff" } else { "文件过大，无法显示改动" }),
                        "missing" => Some(if en { "Changes for this turn are no longer available" } else { "这轮改动的内容已不可用" }),
                        _ if diff.hunks.is_empty() && diff.after && !diff.before => Some(if en { "Created in this turn" } else { "本轮新建的文件" }),
                        _ if diff.hunks.is_empty() && diff.before && !diff.after => Some(if en { "Deleted in this turn" } else { "本轮删除的文件" }),
                        _ if diff.hunks.is_empty() => Some(if en { "Contents are identical" } else { "两侧内容相同" }),
                        _ => None,
                    };
                    if diff.coarse {
                        diff_area = diff_area.child(
                            text(if en {
                                "Line-by-line diff timed out; showing whole-file replacement"
                            } else {
                                "逐行对比超时，按整个文件替换显示"
                            })
                                .font(type_t11(400.0))
                                .color(d.warn_label),
                        );
                    }
                    if let Some(m) = msg {
                        diff_area = diff_area.child(text(m).font(type_xxs12(400.0)).color(d.secondary));
                    } else {
                        let effective_split = rev.split_mode && diff.before && diff.after;
                        for h in &diff.hunks {
                            diff_area = diff_area.child(render_diff_hunk(&diff.display, h, effective_split, rev.wrap, s.dark));
                        }
                    }
                }
            }
            let scroller = if rev.wrap {
                col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(diff_area)
            } else {
                col().w_full().grow(1.0).min_h(0.0).scroll_xy().child(diff_area)
            };
            body = body.child(scroller);
        }
    }
    body.into()
}

fn plan_preview_view(s: &State, pane_idx: usize, tab_idx: usize, plan: &PlanPreviewState) -> El {
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let copy_key = format!("plan-copy-{pane_idx}-{tab_idx}");
    let copied = s.copied_feedback.as_ref().is_some_and(|(k, _)| k == &copy_key);
    let md_owned = plan.markdown.clone();

    let header = row()
        .w_full()
        .h(34.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(icon(&icons::PLAN, 13.0).color(d.blue))
        .child(text(if en { "Plan · Markdown" } else { "计划 · Markdown" }).font(type_xxs12(600.0)).color(d.text))
        .child(spacer())
        .child(
            row()
                .role("button")
                .label(if en { "Copy plan markdown" } else { "复制计划正文" })
                .focusable(true)
                .h(22.0)
                .px(7.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if copied { d.success } else { d.secondary }))
                .child(
                    text(if copied {
                        if en { "Copied" } else { "已复制" }
                    } else if en {
                        "Copy"
                    } else {
                        "复制"
                    })
                    .font(type_t11(400.0))
                    .color(if copied { d.success } else { d.secondary }),
                )
                .on_press_tx(move |s: &mut State, tx| {
                    tx.copy(md_owned.clone());
                    s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                }),
        );

    let seed = 0x504C_414Eu64 ^ ((pane_idx as u64) << 12) ^ (tab_idx as u64);
    let content: El = if plan.markdown.trim().is_empty() {
        col()
            .w_full()
            .grow(1.0)
            .center()
            .child(
                text(if en { "Plan not found" } else { "未找到这份计划" })
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            )
            .into()
    } else {
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(
                col()
                    .w_full()
                    .px(16.0)
                    .py(12.0)
                    .child(timeline::assistant_md(s, seed, &plan.markdown, false)),
            )
            .into()
    };

    col().w_full().grow(1.0).min_h(0.0).fill(d.base).child(header).child(content).into()
}

fn subagent_preview_view(s: &State, pane_idx: usize, tab_idx: usize, sub: &SubagentPreviewState) -> El {
    let d = dsw(s.dark);
    let sid = s.selected.clone().unwrap_or_default();
    let en = crate::i18n::is_en(&s.locale);
    let mode_lbl = match sub.mode.as_str() {
        "continuable" => if en { "Continuable" } else { "可继续" },
        "one-shot" | "oneshot" => if en { "One-shot" } else { "一次性" },
        _ => if en { "Unknown mode" } else { "模式未知" },
    };
    let child_open = sub.child_id.clone();
    let parent_open = sid.clone();
    let child_reload = sub.child_id.clone();

    let is_running = sub.timeline.working.is_some()
        || s.sessions.iter().any(|x| x.id == sub.child_id && x.running);
    let mut header = row()
        .w_full()
        .min_h(34.0)
        .px(10.0)
        .py(5.0)
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(icon(&icons::BRANCH, 13.0).color(d.blue))
        .child(
            text(if sub.label.is_empty() { sub.child_id.clone() } else { sub.label.clone() })
                .font(type_xxs12(600.0))
                .color(d.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if is_running {
        header = header.child(
            row()
                .h(20.0)
                .px(7.0)
                .gap(4.0)
                .radius(10.0)
                .center_y()
                .fill(d.blue.alpha(0.14))
                .child(el().w(6.0).h(6.0).radius(3.0).fill(d.blue))
                .child(text(if en { "Running" } else { "运行中" }).font(type_t11(500.0)).color(d.blue)),
        );
    }
    header = header
        .child(
            row()
                .h(20.0)
                .px(7.0)
                .radius(10.0)
                .center()
                .fill(d.layer_1)
                .border(0.8, d.border_l1)
                .child(text(mode_lbl).font(type_t11(500.0)).color(d.secondary)),
        )
        .child(
            row()
                .key(format!("sub-open-main-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Open in main view" } else { "在主视图打开" })
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.8, d.border_l1)
                .hover_fill(d.hover)
                .child(icon(&icons::RIGHT_UP, 11.5).color(d.blue))
                .child(text(if en { "Open as main chat" } else { "切换为主对话" }).font(type_t11(500.0)).color(d.blue))
                .on_press(move |s: &mut State| {
                    s.select_session_with_parent(&child_open, Some(parent_open.clone()));
                }),
        )
        .child(
            row()
                .role("button")
                .label(if en { "Retry" } else { "重试" })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::REFRESH, 12.0).color(d.secondary))
                .on_press(move |s: &mut State| {
                    if let Some(pid) = s.selected.clone() {
                        s.send(Cmd::FetchSubagentSnapshot {
                            session_id: child_reload.clone(),
                            parent_id: pid,
                        });
                    }
                }),
        );

    let body = col().w_full().grow(1.0).min_h(0.0).fill(d.base).child(header);
    if let Some(err) = &sub.error {
        let emsg = if en {
            format!("Failed to load subagent: {err}")
        } else {
            format!("无法加载子智能体：{err}")
        };
        return body
            .child(col().w_full().grow(1.0).center().px(16.0).child(text(emsg).font(type_xxs12(400.0)).color(d.error).wrap()))
            .into();
    }
    if sub.loading && sub.timeline.rows.is_empty() {
        return body
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .child(text(if en { "Loading subagent…" } else { "正在加载子智能体…" }).font(type_xxs12(400.0)).color(d.tertiary)),
            )
            .into();
    }

    let mut list = col().w_full().px(12.0).py(10.0).gap(8.0);
    for r in &sub.timeline.rows {
        match &r.kind {
            RowKind::User => {
                list = list.child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(8.0)
                        .radius(8.0)
                        .fill(d.bubble)
                        .child(
                            text(r.text.clone())
                                .font(crate::theme::scaled_text(13.0, 400.0, 19.0, s.font_size))
                                .color(d.text)
                                .wrap()
                                .selectable(true),
                        ),
                );
            }
            RowKind::Assistant => {
                list = list.child(timeline::assistant_md(s, 0x5355_4200u64 ^ r.id, &r.text, r.streaming));
            }
            RowKind::Reasoning => {
                let r_lbl = if en { "Thinking" } else { "思考" };
                list = list.child(
                    col()
                        .w_full()
                        .px(8.0)
                        .py(4.0)
                        .border_sides([0.0, 0.0, 0.0, 1.5], d.border_l2)
                        .child(text(r_lbl).font(type_t11(500.0)).color(d.tertiary))
                        .child(timeline::assistant_md(s, 0x5355_5200u64 ^ r.id, &r.text, r.streaming)),
                );
            }
            RowKind::Tool => {
                if let Some(ti) = &r.tool {
                    list = list.child(crate::tools::render_tool_row(s, r, ti, 1));
                } else {
                    list = list.child(
                        text(r.text.clone())
                            .font(type_t11(400.0))
                            .color(d.secondary)
                            .wrap(),
                    );
                }
            }
            RowKind::Error => {
                list = list.child(text(r.text.clone()).font(type_xxs12(400.0)).color(d.error).wrap());
            }
            _ => {}
        }
    }
    if is_running {
        list = list.child(
            row()
                .w_full()
                .py(6.0)
                .gap(6.0)
                .center_y()
                .child(el().w(6.0).h(6.0).radius(3.0).fill(d.blue))
                .child(
                    text(if en { "Subagent streaming response…" } else { "子智能体正在响应…" })
                        .font(type_t11(500.0))
                        .color(d.secondary),
                ),
        );
    }
    let mut result_col = body.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: true })
            .child(list),
    );
    if sub.mode == "continuable" {
        let child_send = sub.child_id.clone();
        let child_stop = sub.child_id.clone();
        let parent_id_send = sid.clone();
        let parent_id_stop = sid.clone();
        let send_lbl = if en { "Send" } else { "发送" };
        let stop_lbl = if en { "Stop" } else { "停止" };
        let can_send_reply = !sub.reply_edit.text.trim().is_empty() && !parent_id_send.is_empty();
        let dispatch_sub_reply = move |s: &mut State| {
            let Some(pid) = s.selected.clone() else { return };
            let txt = s
                .right_dock
                .sessions
                .get_mut(&pid)
                .and_then(|st| st.panes.get_mut(pane_idx))
                .and_then(|p| p.tabs.get_mut(tab_idx))
                .and_then(|tab| match &mut tab.panel {
                    DockPanelKind::Subagent(sp) => {
                        let t = sp.reply_edit.text.trim().to_string();
                        if t.is_empty() {
                            None
                        } else {
                            sp.reply_edit = TextEdit::default();
                            Some(t)
                        }
                    }
                    _ => None,
                });
            if let Some(text) = txt {
                let delivery = if is_running { "steer" } else { "queue" };
                s.send(Cmd::SubagentPrompt {
                    parent_session_id: pid,
                    child_session_id: child_send.clone(),
                    text,
                    delivery: delivery.to_string(),
                });
            }
        };
        let dispatch_sub_submit = dispatch_sub_reply.clone();
        let mut bar = row()
            .w_full()
            .px(10.0)
            .py(8.0)
            .gap(6.0)
            .center_y()
            .fill(d.layer_1)
            .border_sides([0.8, 0.0, 0.0, 0.0], d.border_l1)
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .h(32.0)
                    .px(10.0)
                    .radius(8.0)
                    .center_y()
                    .fill(d.base)
                    .border(0.6, d.border_l2)
                    .child(
                        text_input(&sub.reply_edit, type_xxs12(400.0))
                            .key(format!("sub-reply-input-{pane_idx}-{tab_idx}"))
                            .label(if en { "Message subagent" } else { "回复子智能体" })
                            .color(d.text)
                            .placeholder(
                                if en { "Send follow-up to subagent…" } else { "继续向子智能体发消息…" },
                                d.caption,
                            )
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(move |s: &mut State| {
                                let sid = s.selected.clone().unwrap_or_default();
                                if let Some(st) = s.right_dock.sessions.get_mut(&sid)
                                    && let Some(tab) = st.panes.get_mut(pane_idx).and_then(|p| p.tabs.get_mut(tab_idx))
                                    && let DockPanelKind::Subagent(sp) = &mut tab.panel
                                {
                                    &mut sp.reply_edit
                                } else {
                                    &mut s.orphan_edit
                                }
                            })
                            .on_submit(move |s: &mut State, _tx| dispatch_sub_submit(s)),
                    ),
            );
        if is_running && !parent_id_stop.is_empty() {
            bar = bar.child(
                row()
                    .key(format!("sub-reply-stop-{pane_idx}-{tab_idx}"))
                    .role("button")
                    .label(stop_lbl)
                    .focusable(true)
                    .h(32.0)
                    .px(10.0)
                    .radius(8.0)
                    .center()
                    .fill(d.error_bg)
                    .border(0.6, d.error.alpha(0.35))
                    .child(text(stop_lbl).font(type_t11(500.0)).color(d.error))
                    .on_press(move |s: &mut State| {
                        s.send(Cmd::SubagentInterrupt {
                            parent_session_id: parent_id_stop.clone(),
                            child_session_id: child_stop.clone(),
                        });
                    }),
            );
        }
        bar = bar.child(
            row()
                .key(format!("sub-reply-send-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(send_lbl)
                .focusable(can_send_reply)
                .h(32.0)
                .px(12.0)
                .radius(8.0)
                .center()
                .fill(if can_send_reply { d.blue } else { d.blue.alpha(0.35) })
                .child(text(send_lbl).font(type_t11(500.0)).color(d.inverted_fg))
                .on_press(dispatch_sub_reply),
        );
        result_col = result_col.child(bar);
    }
    result_col.into()
}

fn restart_or_send_browser(s: &mut State, pane_idx: usize, tab_idx: usize, cmd: BrowserCmd) {
    let Some(sid) = s.selected.clone() else { return };
    let engine = s.browser_engine.clone();
    let dark = s.dark;
    let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx) else { return };
    if b.tab_id != 0 && b.native_surface.is_some() && engine.send(b.tab_id, cmd.clone()) {
        return;
    }
    if b.tab_id == 0 {
        b.tab_id = engine.alloc_tab_id();
    }
    let tid = b.tab_id;
    let init_cmd = match &cmd {
        BrowserCmd::Navigate(_) | BrowserCmd::SetHtml(_) => Some(cmd.clone()),
        _ if !b.current_url.is_empty() => Some(BrowserCmd::Navigate(b.current_url.clone())),
        _ => Some(cmd.clone()),
    };
    let loaded_via_nav = !matches!(&cmd, BrowserCmd::Navigate(_) | BrowserCmd::SetHtml(_))
        && !b.current_url.is_empty();
    b.native_surface = engine.start_tab(tid, b.sandbox_enabled, init_cmd);
    if b.native_surface.is_some() {
        b.error = None;
        b.loading = true;
        engine.send(tid, BrowserCmd::SetColorScheme(dark));
        if (b.zoom - 1.0).abs() > 0.01 {
            engine.send(tid, BrowserCmd::SetZoom(b.zoom));
        }
        if loaded_via_nav
            && !matches!(cmd, BrowserCmd::Reload | BrowserCmd::Stop | BrowserCmd::SetSandbox(_) | BrowserCmd::SetZoom(_))
        {
            engine.send(tid, cmd);
        }
    }
}

fn submit_browser_url(s: &mut State, pane_idx: usize, tab_idx: usize) {
    let Some(sid) = s.selected.clone() else { return };
    let origin = s.right_dock.host_origin.clone();
    let engine = s.browser_engine.clone();
    let dark = s.dark;
    let locale = s.locale.clone();
    let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx) else { return };
    match validate_browser_url_in(&b.url_edit.text, origin.as_deref(), &locale) {
        Ok(valid) => {
            b.validation_error = None;
            b.error = None;
            b.popup_notice = None;
            if b.current_url != valid {
                if b.history_pos + 1 < b.history.len() {
                    b.history.truncate(b.history_pos + 1);
                }
                b.history.push(valid.clone());
                b.history_pos = b.history.len() - 1;
            }
            b.current_url = valid.clone();
            b.url_edit = text_edit_from(&valid);
            let sent = b.native_surface.is_some()
                && b.tab_id != 0
                && engine.send(b.tab_id, BrowserCmd::Navigate(valid.clone()));
            if !sent {
                if b.tab_id == 0 {
                    b.tab_id = engine.alloc_tab_id();
                }
                b.native_surface = engine.start_tab(
                    b.tab_id,
                    b.sandbox_enabled,
                    Some(BrowserCmd::Navigate(valid)),
                );
                if b.native_surface.is_some() {
                    engine.send(b.tab_id, BrowserCmd::SetColorScheme(dark));
                    if (b.zoom - 1.0).abs() > 0.01 {
                        engine.send(b.tab_id, BrowserCmd::SetZoom(b.zoom));
                    }
                }
            }
            if b.native_surface.is_some() {
                b.loading = true;
            }
        }
        Err(msg) => {
            b.validation_error = Some(msg.to_string());
        }
    }
}

fn browser_panel_view(s: &State, pane_idx: usize, tab_idx: usize, b: &BrowserTabState) -> El {
    let d = dsw(s.dark);
    let has_engine = b.native_surface.is_some() && b.tab_id != 0;
    let can_back = if has_engine { b.can_go_back } else { b.history_pos > 0 };
    let can_fwd = if has_engine {
        b.can_go_forward
    } else {
        !b.history.is_empty() && b.history_pos + 1 < b.history.len()
    };
    let is_loading = b.loading;
    let tid = b.tab_id;
    let ext_bar_url = b.current_url.clone();

    let en = crate::i18n::is_en(&s.locale);
    let bar = row()
        .w_full()
        .min_h(36.0)
        .px(8.0)
        .py(5.0)
        .gap(5.0)
        .center_y()
        .flex_wrap()
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(
            row()
                .role("button")
                .label(if en { "Back" } else { "后退" })
                .focusable(can_back)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CHEVRON_LEFT, 12.0).color(if can_back { d.text } else { d.caption }))
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                    {
                        if b.tab_id != 0 && b.native_surface.is_some() {
                            if b.can_go_back {
                                restart_or_send_browser(s, pane_idx, tab_idx, BrowserCmd::Back);
                            }
                        } else if b.history_pos > 0 {
                            b.history_pos -= 1;
                            let u = b.history[b.history_pos].clone();
                            b.current_url = u.clone();
                            b.url_edit = text_edit_from(&u);
                            b.validation_error = None;
                        }
                    }
                }),
        )
        .child(
            row()
                .role("button")
                .label(if en { "Forward" } else { "前进" })
                .focusable(can_fwd)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CHEVRON_RIGHT, 12.0).color(if can_fwd { d.text } else { d.caption }))
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                    {
                        if b.tab_id != 0 && b.native_surface.is_some() {
                            if b.can_go_forward {
                                restart_or_send_browser(s, pane_idx, tab_idx, BrowserCmd::Forward);
                            }
                        } else if b.history_pos + 1 < b.history.len() {
                            b.history_pos += 1;
                            let u = b.history[b.history_pos].clone();
                            b.current_url = u.clone();
                            b.url_edit = text_edit_from(&u);
                            b.validation_error = None;
                        }
                    }
                }),
        )
        .child(
            row()
                .role("button")
                .label(if is_loading {
                    if en { "Stop loading" } else { "停止加载" }
                } else if en {
                    "Reload page"
                } else {
                    "刷新页面"
                })
                .focusable(!b.current_url.is_empty())
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(
                    icon(if is_loading { &icons::CLOSE } else { &icons::REFRESH }, 12.0)
                        .color(if b.current_url.is_empty() { d.caption } else { d.text }),
                )
                .on_press(move |s: &mut State| {
                    if has_engine {
                        restart_or_send_browser(
                            s,
                            pane_idx,
                            tab_idx,
                            if is_loading { BrowserCmd::Stop } else { BrowserCmd::Reload },
                        );
                    } else {
                        submit_browser_url(s, pane_idx, tab_idx);
                    }
                }),
        )
        .child(
            row()
                .grow(1.0)
                .min_w(60.0)
                .h(26.0)
                .px(8.0)
                .gap(5.0)
                .radius(6.0)
                .center_y()
                .fill(d.input)
                .border(0.8, if b.validation_error.is_some() { d.error } else { d.border_l2 })
                .child(icon(&icons::GLOBE, 12.0).color(d.tertiary))
                .child(
                    text_input(&b.url_edit, type_xxs12(400.0))
                        .key(format!("browser-url-{pane_idx}-{tab_idx}"))
                        .label(if en { "Browser address bar" } else { "浏览器地址栏" })
                        .single_line()
                        .color(d.text)
                        .placeholder(if en { "Enter HTTP(S) URL" } else { "输入 HTTP(S) 地址" }, d.caption)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(move |s: &mut State| {
                            let sid = s.selected.clone().unwrap_or_default();
                            match s.right_dock.browser_mut(&sid, pane_idx, tab_idx) {
                                Some(b) => &mut b.url_edit,
                                None => &mut s.orphan_edit,
                            }
                        })
                        .on_submit(move |s: &mut State, _tx| submit_browser_url(s, pane_idx, tab_idx)),
                ),
        )
        .child(
            row()
                .key(format!("browser-go-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Go" } else { "前往" })
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .radius(5.0)
                .center()
                .fill(d.blue)
                .child(text(if en { "Go" } else { "前往" }).font(type_t11(500.0)).color(d.inverted_fg))
                .on_press(move |s: &mut State| submit_browser_url(s, pane_idx, tab_idx)),
        )
        .child(
            row()
                .key(format!("browser-sandbox-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if b.sandbox_enabled {
                    if en { "Disable sandbox" } else { "关闭沙箱限制" }
                } else if en {
                    "Enable sandbox"
                } else {
                    "恢复沙箱限制"
                })
                .focusable(true)
                .h(24.0)
                .px(7.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .fill(if b.sandbox_enabled { d.layer_1 } else { d.warn_bg })
                .border(0.8, if b.sandbox_enabled { d.border_l1 } else { d.warn.alpha(0.4) })
                .child(icon(&icons::SHIELD, 11.5).color(if b.sandbox_enabled { d.secondary } else { d.warn_label }))
                .child(
                    text(if b.sandbox_enabled {
                        if en { "Sandbox on" } else { "沙箱开" }
                    } else if en {
                        "Sandbox off"
                    } else {
                        "沙箱关"
                    })
                        .font(type_t11(500.0))
                        .color(if b.sandbox_enabled { d.secondary } else { d.warn_label }),
                )
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                    {
                        b.sandbox_enabled = !b.sandbox_enabled;
                        let sb = b.sandbox_enabled;
                        let tid = b.tab_id;
                        if tid != 0 {
                            s.browser_engine.send(tid, BrowserCmd::SetSandbox(sb));
                        }
                    }
                }),
        )
        .child(
            row()
                .gap(2.0)
                .center_y()
                .child(
                    row()
                        .key(format!("browser-zoom-out-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label(if en { "Zoom out page" } else { "缩小页面" })
                        .focusable(b.zoom > 0.51)
                        .w(20.0)
                        .h(24.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(text("-").font(type_t11(500.0)).color(if b.zoom > 0.51 { d.text } else { d.caption }))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(tab) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                            {
                                tab.zoom = ((tab.zoom - 0.1).max(0.5) * 10.0).round() / 10.0;
                                let z = tab.zoom;
                                let tid = tab.tab_id;
                                if tid != 0 {
                                    s.browser_engine.send(tid, BrowserCmd::SetZoom(z));
                                }
                            }
                        }),
                )
                .child(
                    row()
                        .key(format!("browser-zoom-reset-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label(if en { "Reset zoom" } else { "重置缩放" })
                        .focusable((b.zoom - 1.0).abs() > 0.01)
                        .h(24.0)
                        .px(4.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(
                            text(format!("{}%", (b.zoom * 100.0).round() as u32))
                                .font(mono_style(10.5, 14.0))
                                .color(d.secondary),
                        )
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(tab) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                            {
                                tab.zoom = 1.0;
                                let tid = tab.tab_id;
                                if tid != 0 {
                                    s.browser_engine.send(tid, BrowserCmd::SetZoom(1.0));
                                }
                            }
                        }),
                )
                .child(
                    row()
                        .key(format!("browser-zoom-in-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label(if en { "Zoom in page" } else { "放大页面" })
                        .focusable(b.zoom < 1.99)
                        .w(20.0)
                        .h(24.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(text("+").font(type_t11(500.0)).color(if b.zoom < 1.99 { d.text } else { d.caption }))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(tab) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                            {
                                tab.zoom = ((tab.zoom + 0.1).min(2.0) * 10.0).round() / 10.0;
                                let z = tab.zoom;
                                let tid = tab.tab_id;
                                if tid != 0 {
                                    s.browser_engine.send(tid, BrowserCmd::SetZoom(z));
                                }
                            }
                        }),
                ),
        )
        .child(
            row()
                .role("button")
                .label(if en { "Open in system browser" } else { "在系统浏览器中打开" })
                .focusable(!ext_bar_url.is_empty())
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::RIGHT_UP, 12.0).color(if ext_bar_url.is_empty() { d.caption } else { d.secondary }))
                .on_press(move |_s: &mut State| {
                    if !ext_bar_url.is_empty() {
                        open_in_browser(&ext_bar_url);
                    }
                }),
        );

    let mut body = col().w_full().grow(1.0).min_h(0.0).fill(d.base).child(bar);
    if !b.sandbox_enabled {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(6.0)
                .center_y()
                .fill(d.warn_bg)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.warn.alpha(0.3))
                .child(icon(&icons::WARNING_TRIANGLE, 12.0).color(d.warn_label))
                .child(
                    text(crate::i18n::tr(
                        &s.locale,
                        "沙箱限制已关闭；页面可允许弹窗、文件下载及非受限脚本交互。",
                        "Sandbox disabled; page may allow popups, file downloads, and unrestricted scripting.",
                    ))
                        .font(type_t11(400.0))
                        .color(d.warn_label)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        );
    }

    if let Some(pop_note) = &b.popup_notice {
        let display_note = if let Some(msg) = pop_note.strip_prefix("dialog:") {
            let trimmed = msg.trim();
            if crate::i18n::is_en(&s.locale) {
                if trimmed.is_empty() {
                    "Blocked page dialog".to_string()
                } else {
                    format!("Blocked page dialog: {trimmed}")
                }
            } else if trimmed.is_empty() {
                "已拦截页面对话框".to_string()
            } else {
                format!("已拦截页面对话框：{trimmed}")
            }
        } else if crate::i18n::is_en(&s.locale) {
            format!("Blocked popup: {pop_note}")
        } else {
            format!("已拦截弹窗：{pop_note}")
        };
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(5.0)
                .gap(6.0)
                .center_y()
                .fill(d.layer_1)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                .child(icon(&icons::SHIELD, 12.0).color(d.secondary))
                .child(
                    text(display_note)
                    .font(type_t11(400.0))
                    .color(d.secondary)
                    .grow(1.0)
                    .truncate(),
                )
                .child(
                    row()
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "关闭提示", "Dismiss notice"))
                        .focusable(true)
                        .w(18.0)
                        .h(18.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 10.0).color(d.tertiary))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                            {
                                b.popup_notice = None;
                            }
                        }),
                ),
        );
    }

    if let Some(err) = b.validation_error.as_ref().or(b.error.as_ref()) {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(6.0)
                .center_y()
                .fill(d.error_bg)
                .child(icon(&icons::WARNING_TRIANGLE, 12.0).color(d.error))
                .child(text(err.clone()).font(type_t11(400.0)).color(d.error).wrap().grow(1.0).min_w(0.0)),
        );
    }

    if b.current_url.is_empty() {
        let mut idle = col()
            .w_full()
            .grow(1.0)
            .center()
            .px(20.0)
            .gap(10.0)
            .child(icon(&icons::GLOBE, 26.0).color(d.tertiary))
            .child(
                text(crate::i18n::tr(&s.locale, "输入 HTTP(S) 地址开始浏览", "Enter an HTTP(S) URL to browse"))
                    .font(type_xs13(500.0))
                    .color(d.text),
            )
            .child(
                text(crate::i18n::tr(
                    &s.locale,
                    "支持页面内点击、滚轮、键鼠输入与沙箱防护（Edge/Chrome headless CDP 内嵌渲染）。",
                    "Supports clicks, scroll, keyboard/mouse input, and sandbox protection (headless Edge/Chrome CDP).",
                ))
                    .font(type_xxs12(400.0))
                    .color(d.secondary)
                    .wrap(),
            );
        if let Some(last_url) = b.history.last().filter(|u| !u.is_empty()).cloned() {
            let restore_u = last_url.clone();
            idle = idle.child(
                row()
                    .w_full()
                    .max_w(360.0)
                    .px(12.0)
                    .py(10.0)
                    .gap(10.0)
                    .radius(12.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.5, d.border_l2)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(if en { "Last opened" } else { "上次打开" })
                                    .font(type_t11(500.0))
                                    .color(d.tertiary),
                            )
                            .child(text(last_url).font(type_xxs12(400.0)).color(d.text).truncate()),
                    )
                    .child(
                        row()
                            .key(format!("browser-restore-{pane_idx}-{tab_idx}"))
                            .role("button")
                            .label(if en { "Restore page" } else { "恢复页面" })
                            .focusable(true)
                            .h(26.0)
                            .px(10.0)
                            .radius(6.0)
                            .center()
                            .fill(d.blue)
                            .child(
                                text(if en { "Restore" } else { "恢复页面" })
                                    .font(type_t11(500.0))
                                    .color(d.inverted_fg),
                            )
                            .on_press(move |s: &mut State| {
                                if let Some(sid) = s.selected.clone()
                                    && let Some(tab) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                                {
                                    tab.url_edit = text_edit_from(&restore_u);
                                }
                                submit_browser_url(s, pane_idx, tab_idx);
                            }),
                    ),
            );
        }
        return body.child(idle).into();
    }

    if let Some(surface) = &b.native_surface
        && tid != 0
    {
        let surf_key = format!("browser-surface-{tid}");
        let s_key_focus = surf_key.clone();
        let s_key_drag = surf_key.clone();
        let s_key_rclick = surf_key.clone();

        let mut page_el = el()
            .key(surf_key)
            .w_full()
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .focusable(true)
            .no_focus_ring()
            .pointer_buttons([PointerButton::Middle])
            .native_surface(surface, SurfaceFit::Fill)
            .surface_anchor(Align::Start, Align::Start)
            .on_focus_change(move |s: &mut State, focused, _| {
                if let Some(sid) = s.selected.clone()
                    && let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                {
                    b.surface_focused = focused;
                }
            })
            .on_layout_tx(move |s: &mut State, [_, _, w, h], tx: &mut Tx| {
                let dpr = tx.scale().max(1.0);
                let pw = (w * dpr).round().max(120.0) as u32;
                let ph = (h * dpr).round().max(120.0) as u32;
                let logical_w = w.round().max(120.0) as u32;
                let logical_h = h.round().max(120.0) as u32;
                if let Some(sid) = s.selected.clone()
                    && let Some(tab) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                    && tab.viewport_px != (pw, ph)
                {
                    tab.viewport_px = (pw, ph);
                    s.browser_engine.send(
                        tid,
                        BrowserCmd::Resize {
                            width: logical_w,
                            height: logical_h,
                            dpr,
                        },
                    );
                }
                tx.live_only();
            })
            .on_pointer_move_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
                s.browser_engine.send(
                    tid,
                    BrowserCmd::MouseMove {
                        x: p.x,
                        y: p.y,
                        mods: cdp_modifiers(tx.mods()),
                    },
                );
                tx.live_only();
            })
            .on_hover_change(move |s: &mut State, inside: bool, tx: &mut Tx| {
                if !inside {
                    s.browser_engine.send(
                        tid,
                        BrowserCmd::MouseMove {
                            x: -1.0,
                            y: -1.0,
                            mods: cdp_modifiers(tx.mods()),
                        },
                    );
                }
                tx.live_only();
            })
            .on_drag(move |s: &mut State, dr: &mut Drag, tx: &mut Tx| {
                let mods = cdp_modifiers(tx.mods());
                let btn = match tx.button() {
                    PointerButton::Middle => "middle",
                    PointerButton::Secondary => "right",
                    _ => "left",
                };
                match dr.phase {
                    Phase::Down => {
                        tx.focus(&s_key_drag, false);
                        s.browser_engine.send(
                            tid,
                            BrowserCmd::MouseButton {
                                x: dr.x,
                                y: dr.y,
                                button: btn,
                                down: true,
                                clicks: dr.clicks.clamp(1, 3),
                                mods,
                            },
                        );
                    }
                    Phase::Move => {
                        s.browser_engine.send(
                            tid,
                            BrowserCmd::MouseMove { x: dr.x, y: dr.y, mods },
                        );
                        tx.live_only();
                    }
                    Phase::Up => {
                        s.browser_engine.send(
                            tid,
                            BrowserCmd::MouseButton {
                                x: dr.x,
                                y: dr.y,
                                button: btn,
                                down: false,
                                clicks: dr.clicks.clamp(1, 3),
                                mods,
                            },
                        );
                        tx.live_only();
                    }
                }
            })
            .on_secondary_press_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
                tx.focus(&s_key_rclick, false);
                let mods = cdp_modifiers(tx.mods());
                for down in [true, false] {
                    s.browser_engine.send(
                        tid,
                        BrowserCmd::MouseButton {
                            x: p.x,
                            y: p.y,
                            button: "right",
                            down,
                            clicks: 1,
                            mods,
                        },
                    );
                }
            })
            .on_wheel(move |s: &mut State, w: WheelEvent, tx: &mut Tx| {
                s.browser_engine.send(
                    tid,
                    BrowserCmd::Wheel {
                        x: w.x,
                        y: w.y,
                        dx: -w.dx,
                        dy: -w.dy,
                        mods: cdp_modifiers(w.mods),
                    },
                );
                tx.live_only();
                true
            })
            .on_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                if ev.mods.ctrl && !ev.mods.shift && !ev.mods.alt
                    && matches!(ev.key, Key::Command('b' | 't' | 'w' | 'p' | 'k' | 'n' | ','))
                {
                    return false;
                }
                if ev.mods.ctrl && ev.mods.alt {
                    return false;
                }
                if ev.mods.ctrl && !ev.mods.alt && ev.is_command('v') {
                    tx.read_clipboard(move |st: &mut State, content, _| {
                        let txt = content.text().to_string();
                        if !txt.is_empty() {
                            st.browser_engine.send(tid, BrowserCmd::InsertText(txt));
                        }
                    });
                    return true;
                }
                if ev.mods.ctrl && !ev.mods.alt {
                    let zoom_delta = match ev.key {
                        Key::Command('=' | '+') => Some(0.1f32),
                        Key::Command('-') => Some(-0.1f32),
                        Key::Command('0') => Some(0.0f32),
                        _ => None,
                    };
                    if let Some(delta) = zoom_delta {
                        if let Some(sid) = s.selected.clone()
                            && let Some(tab) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                        {
                            tab.zoom = if delta == 0.0 {
                                1.0
                            } else {
                                ((tab.zoom + delta).clamp(0.5, 2.0) * 10.0).round() / 10.0
                            };
                            s.browser_engine.send(tid, BrowserCmd::SetZoom(tab.zoom));
                        }
                        return true;
                    }
                }
                let Some((key, text)) = map_rune_key_to_cdp(ev) else {
                    return false;
                };
                s.browser_engine.send(
                    tid,
                    BrowserCmd::Key {
                        down: true,
                        key,
                        text,
                        mods: cdp_modifiers(ev.mods),
                    },
                );
                tx.live_only();
                true
            })
            .on_key_up(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                let Some((key, _)) = map_rune_key_to_cdp(ev) else {
                    return false;
                };
                s.browser_engine.send(
                    tid,
                    BrowserCmd::Key {
                        down: false,
                        key,
                        text: None,
                        mods: cdp_modifiers(ev.mods),
                    },
                );
                tx.live_only();
                true
            })
            .on_press_tx(move |_s: &mut State, tx| {
                tx.focus(&s_key_focus, false);
            });
        if b.surface_focused {
            page_el = page_el.child(
                el().key(format!("browser-ime-{tid}"))
                    .absolute(0.0, 0.0)
                    .size(1.0, 1.0)
                    .a11y_hidden()
                    .ime_cursor(),
            );
        }

        return body.child(page_el).into();
    }

    let ext_url = b.current_url.clone();
    body.child(
        col()
            .w_full()
            .grow(1.0)
            .center()
            .px(20.0)
            .gap(12.0)
            .child(icon(&icons::GLOBE, 26.0).color(d.blue))
            .child(text(b.current_url.clone()).font(type_xs13(600.0)).color(d.text).wrap())
            .child(
                row()
                    .key(format!("browser-ext-{pane_idx}-{tab_idx}"))
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "在系统浏览器中打开", "Open in system browser"))
                    .focusable(true)
                    .h(32.0)
                    .px(14.0)
                    .gap(6.0)
                    .radius(8.0)
                    .center_y()
                    .fill(d.blue)
                    .child(icon(&icons::RIGHT_UP, 13.0).color(d.inverted_fg))
                    .child(
                        text(crate::i18n::tr(&s.locale, "在系统浏览器中打开", "Open in system browser"))
                            .font(type_xxs12(500.0))
                            .color(d.inverted_fg),
                    )
                    .on_press(move |_s: &mut State| {
                        open_in_browser(&ext_url);
                    }),
            ),
    )
    .into()
}

fn pane_view(
    s: &State,
    st: &RightDockState,
    pane_idx: usize,
    is_rightmost: bool,
    layers: &mut Vec<El>,
) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let pane = &st.panes[pane_idx];
    let active_tab_idx = pane.active_tab.min(pane.tabs.len().saturating_sub(1));
    let is_active_pane = st.active_pane == pane_idx;
    let is_split = st.panes.len() > 1;
    let max_tab_w = if is_split { 128.0 } else { 170.0 };
    let min_tab_w = if is_split { 54.0 } else { 80.0 };

    let mut tabs_row = row()
        .key(format!("rdock-tabs-{pane_idx}"))
        .shrink()
        .min_w(0.0)
        .h(28.0)
        .gap(4.0)
        .center_y()
        .clip_rounded(0.0)
        .scroll_x();
    for (ti, tab) in pane.tabs.iter().enumerate() {
        let on = ti == active_tab_idx;
        let title = tab.title_for(&s.locale);
        let menu_open = st.tab_menu == Some((pane_idx, ti));
        let tab_id = tab.id;
        let wrap_key = format!("rdock-tab-wrap-{tab_id}");
        let wrap_key_layout = wrap_key.clone();
        let is_guide = matches!(tab.panel, DockPanelKind::Guide);
        let quiet = !is_split && pane.tabs.len() == 1 && is_guide;
        let show_close = !quiet;

        let (term_renaming, term_edit_opt, is_agent_term, is_sandbox_term) = match &tab.panel {
            DockPanelKind::Terminal(t) => (
                t.renaming,
                Some(&t.rename_edit),
                t.origin.as_deref() == Some("agent") && t.control.as_deref() == Some("agent"),
                t.sandboxed,
            ),
            _ => (false, None, false, false),
        };
        let is_term = matches!(&tab.panel, DockPanelKind::Terminal(_));

        let tab_trigger: El = if term_renaming && let Some(ren_ed) = term_edit_opt {
            row()
                .key(format!("rdock-tab-{tab_id}"))
                .grow(1.0)
                .min_w(60.0)
                .h(24.0)
                .px(6.0)
                .radius(5.0)
                .center_y()
                .fill(d.base)
                .border(0.8, d.blue)
                .child(
                    text_input(ren_ed, type_t11(500.0))
                        .key(format!("term-tab-rename-{tab_id}"))
                        .label(if en { "Rename terminal" } else { "重命名终端" })
                        .single_line()
                        .color(d.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(move |s: &mut State| {
                            let sid = s.selected.clone().unwrap_or_default();
                            match s.right_dock.terminal_mut(&sid, pane_idx, ti) {
                                Some(t) => &mut t.rename_edit,
                                None => &mut s.orphan_edit,
                            }
                        })
                        .on_input_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                            if matches!(ev.key, Key::Escape) {
                                let sid = s.selected.clone().unwrap_or_default();
                                if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, ti) {
                                    t.renaming = false;
                                }
                                tx.focus(&format!("term-grid-{pane_idx}-{ti}"), false);
                                return true;
                            }
                            false
                        })
                        .on_submit(move |s: &mut State, tx| {
                            terminal_panel::commit_terminal_rename(s, pane_idx, ti);
                            tx.focus(&format!("term-grid-{pane_idx}-{ti}"), false);
                        })
                        .on_focus_change(move |s: &mut State, focused, _| {
                            if !focused {
                                terminal_panel::commit_terminal_rename(s, pane_idx, ti);
                            }
                        }),
                )
                .into()
        } else {
            let icon_size = if is_guide { 16.0 } else { 13.0 };
            let icon_col = if quiet || !on {
                d.tertiary
            } else if is_guide {
                d.tertiary
            } else {
                d.blue
            };
            let mut tab_face = row()
                .key(format!("rdock-tab-{tab_id}"))
                .grow(1.0)
                .min_w(0.0)
                .h(28.0)
                .pl(if quiet { 4.0 } else { 10.0 })
                .pr(if show_close { 2.0 } else { 10.0 })
                .gap(6.0)
                .center_y()
                .child(icon(tab.icon(), icon_size).color(icon_col))
                .child(
                    text(title.clone())
                        .font(type_xs13(if quiet { 400.0 } else if on { 500.0 } else { 400.0 }))
                        .color(if on { d.text } else { d.secondary })
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                );
            if is_agent_term {
                tab_face = tab_face.child(
                    row()
                        .h(16.0)
                        .px(4.0)
                        .radius(4.0)
                        .center()
                        .fill(d.blue.alpha(0.14))
                        .child(text("Agent").font(type_t11(500.0)).color(d.blue)),
                );
            }
            if is_sandbox_term {
                tab_face = tab_face.child(
                    row()
                        .h(16.0)
                        .px(4.0)
                        .radius(4.0)
                        .center()
                        .fill(d.module_platform)
                        .child(text(if en { "Sandbox" } else { "沙箱" }).font(type_t11(400.0)).color(d.secondary)),
                );
            }
            tab_face = tab_face.on_secondary_press_local(move |s: &mut State, _, _| {
                let Some(sid) = s.selected.clone() else { return };
                let dock = s.right_dock.get_or_insert(&sid);
                if let Some(p) = dock.panes.get_mut(pane_idx) {
                    p.active_tab = ti;
                    dock.active_pane = pane_idx;
                }
                dock.tab_menu = Some((pane_idx, ti));
            });

            let has_others = pane.tabs.len() > 1;
            let has_right = ti + 1 < pane.tabs.len();
            let close_lbl = if en { "Close" } else { "关闭" };
            let close_others_lbl = if en { "Close other tabs" } else { "关闭其他标签页" };
            let close_right_lbl = if en { "Close tabs to the right" } else { "关闭右侧标签页" };
            let move_lbl = if en { "Move to other pane" } else { "移到另一栏" };

            let mut menu_col = col()
                .min_w(150.0)
                .py(4.0)
                .gap(2.0)
                .child(
                    row()
                        .role("menuitem")
                        .label(close_lbl)
                        .focusable(show_close)
                        .w_full()
                        .h(28.0)
                        .px(10.0)
                        .center_y()
                        .radius(6.0)
                        .hover_fill(if show_close { d.hover } else { Color::TRANSPARENT })
                        .child(text(close_lbl).font(type_xxs12(400.0)).color(if show_close { d.text } else { d.caption }))
                        .on_press(move |s: &mut State| {
                            if !show_close {
                                return;
                            }
                            if let Some(sid) = s.selected.clone() {
                                let removed = s.right_dock.get_or_insert(&sid).close_tab(pane_idx, ti);
                                if let Some(p) = removed {
                                    s.cleanup_closed_panel(&sid, p);
                                }
                            }
                        }),
                )
                .child(
                    row()
                        .role("menuitem")
                        .label(close_others_lbl)
                        .focusable(has_others)
                        .w_full()
                        .h(28.0)
                        .px(10.0)
                        .center_y()
                        .radius(6.0)
                        .hover_fill(if has_others { d.hover } else { Color::TRANSPARENT })
                        .child(text(close_others_lbl).font(type_xxs12(400.0)).color(if has_others { d.text } else { d.caption }))
                        .on_press(move |s: &mut State| {
                            if !has_others {
                                return;
                            }
                            if let Some(sid) = s.selected.clone() {
                                let removed = s.right_dock.get_or_insert(&sid).close_other_tabs(pane_idx, ti);
                                for p in removed {
                                    s.cleanup_closed_panel(&sid, p);
                                }
                            }
                        }),
                )
                .child(
                    row()
                        .role("menuitem")
                        .label(close_right_lbl)
                        .focusable(has_right)
                        .w_full()
                        .h(28.0)
                        .px(10.0)
                        .center_y()
                        .radius(6.0)
                        .hover_fill(if has_right { d.hover } else { Color::TRANSPARENT })
                        .child(text(close_right_lbl).font(type_xxs12(400.0)).color(if has_right { d.text } else { d.caption }))
                        .on_press(move |s: &mut State| {
                            if !has_right {
                                return;
                            }
                            if let Some(sid) = s.selected.clone() {
                                let removed = s.right_dock.get_or_insert(&sid).close_tabs_to_right(pane_idx, ti);
                                for p in removed {
                                    s.cleanup_closed_panel(&sid, p);
                                }
                            }
                        }),
                );
            if is_split {
                menu_col = menu_col
                    .child(el().w_full().h(0.5).my(2.0).fill(d.border_l1))
                    .child(
                        row()
                            .role("menuitem")
                            .label(move_lbl)
                            .focusable(true)
                            .w_full()
                            .h(28.0)
                            .px(10.0)
                            .center_y()
                            .radius(6.0)
                            .hover_fill(d.hover)
                            .child(text(move_lbl).font(type_xxs12(400.0)).color(d.text))
                            .on_press(move |s: &mut State| {
                                if let Some(sid) = s.selected.clone() {
                                    s.right_dock.get_or_insert(&sid).move_tab_to_other_pane(pane_idx, ti);
                                }
                            }),
                    );
            }

            // 右键菜单挂在仅含标题的 tab_face 上，关闭按钮 × 保留为兄弟节点避免 AccessKit 叶子遮挡
            let mut tab_el = Popover::new(format!("rdock-tab-pop-{tab_id}"))
                .label(title.clone())
                .trigger(tab_face)
                .open(menu_open)
                .placement(Placement::BottomStart)
                .gutter(4.0)
                .padding(4.0)
                .child(menu_col)
                .on_close(|s: &mut State| s.right_dock.close_all_menus())
                .build(&kit, layers)
                .role("tab")
                .label(title.clone())
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .on_press(move |s: &mut State| {
                    let Some(sid) = s.selected.clone() else { return };
                    {
                        let dock = s.right_dock.get_or_insert(&sid);
                        if let Some(p) = dock.panes.get_mut(pane_idx) {
                            p.active_tab = ti;
                            dock.active_pane = pane_idx;
                        }
                        dock.tab_menu = None;
                    }
                    s.mark_scroll_right_tab(&sid, pane_idx, ti);
                });
            if is_term {
                let fallback_title = title.clone();
                tab_el = tab_el.on_double_press_tx(move |s: &mut State, tx: &mut Tx| {
                    let Some(sid) = s.selected.clone() else { return };
                    if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, ti) {
                        let seed = if t.title.trim().is_empty() {
                            fallback_title.clone()
                        } else {
                            t.title.clone()
                        };
                        t.renaming = true;
                        t.rename_edit = text_edit_from(&seed);
                        let len = t.rename_edit.text.len();
                        t.rename_edit.set_selection(0, len);
                        tx.focus(&format!("term-tab-rename-{tab_id}"), true);
                    }
                });
            }
            tab_el
        };

        let mut tab_pill = row()
            .key(wrap_key)
            .min_w(if quiet { 0.0 } else { min_tab_w })
            .max_w(max_tab_w)
            .h(28.0)
            .pr(if show_close { 4.0 } else { 0.0 })
            .gap(2.0)
            .radius(8.0)
            .shrink()
            .center_y()
            .fill(if quiet || !on { Color::TRANSPARENT } else { d.markdown_tag })
            .hover_fill(if quiet {
                Color::TRANSPARENT
            } else if on {
                d.markdown_tag
            } else {
                d.hover
            })
            .pointer_buttons([PointerButton::Middle])
            .on_drag(move |s: &mut State, dr: &mut Drag, tx: &mut Tx| {
                if show_close && dr.phase == Phase::Down && tx.button() == PointerButton::Middle {
                    let Some(sid) = s.selected.clone() else { return };
                    let removed = s.right_dock.get_or_insert(&sid).close_tab(pane_idx, ti);
                    if let Some(p) = removed {
                        s.cleanup_closed_panel(&sid, p);
                    }
                }
            })
            .on_layout_tx(move |s: &mut State, _rect, tx: &mut Tx| {
                if s.pending_scroll_right_tab.as_deref() == Some(wrap_key_layout.as_str()) {
                    s.pending_scroll_right_tab = None;
                    tx.scroll_into_view(wrap_key_layout.clone());
                }
            })
            .child(tab_trigger);

        if show_close {
            tab_pill = tab_pill.child(
                row()
                    .key(format!("rdock-tab-close-{tab_id}"))
                    .role("button")
                    .label(if en { "Close" } else { "关闭" })
                    .focusable(true)
                    .w(16.0)
                    .h(16.0)
                    .radius(4.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::CLOSE, 9.5).color(d.tertiary))
                    .on_press(move |s: &mut State| {
                        let Some(sid) = s.selected.clone() else { return };
                        let removed = s.right_dock.get_or_insert(&sid).close_tab(pane_idx, ti);
                        if let Some(p) = removed {
                            s.cleanup_closed_panel(&sid, p);
                        }
                    }),
            );
        }
        tabs_row = tabs_row.child(tab_pill);
    }

    let can_split_width = !is_split && (s.right_sidebar_fullscreen() || s.effective_right_width() >= SPLIT_MIN_SIDEBAR_W);
    let can_split = can_split_width && !pane.tabs.is_empty();
    let has_guide = pane.tabs.iter().any(|t| matches!(t.panel, DockPanelKind::Guide));
    let _ = is_active_pane;
    let ctrl_btn = |key_s: String, ic: &'static rune::Icon, aria: &'static str, active_hl: bool, enabled: bool| {
        row()
            .key(key_s)
            .role("button")
            .label(aria)
            .focusable(enabled)
            .w(28.0)
            .h(28.0)
            .radius(8.0)
            .center()
            .fill(if active_hl { d.hover } else { Color::TRANSPARENT })
            .hover_fill(if enabled { d.hover } else { Color::TRANSPARENT })
            .child(icon(ic, 15.0).color(if !enabled { d.caption } else if active_hl { d.text } else { d.secondary }))
    };

    let mut strip = row()
        .w_full()
        .h(38.0)
        .pl(10.0)
        .pr(6.0)
        .pt(10.0)
        .gap(8.0)
        .center_y()
        .fill(d.base)
        .child(tabs_row);
    if !has_guide {
        strip = strip.child(
            ctrl_btn(
                format!("rdock-add-{pane_idx}"),
                &icons::PLUS,
                if en { "New tab" } else { "新标签页" },
                false,
                true,
            )
            .on_press(move |s: &mut State| {
                if let Some(sid) = s.selected.clone() {
                    let (pi, ti) = {
                        let st = s.right_dock.get_or_insert(&sid);
                        st.active_pane = pane_idx;
                        st.push_or_focus_tab(DockPanelKind::Guide)
                    };
                    s.mark_scroll_right_tab(&sid, pi, ti);
                }
            }),
        );
    }
    strip = strip.child(spacer());

    if !is_split {
        let split_tip = if !can_split_width {
            if en {
                "Panel too narrow; widen sidebar to split"
            } else {
                "当前面板宽度不足，无法分屏"
            }
        } else if en {
            "Split view"
        } else {
            "分栏"
        };
        strip = strip.child(
            ctrl_btn(
                format!("rdock-split-{pane_idx}"),
                &icons::SPLIT_PANE,
                split_tip,
                false,
                can_split,
            )
            .help(split_tip)
            .on_press(move |s: &mut State| {
                if !can_split {
                    return;
                }
                if let Some(sid) = s.selected.clone() {
                    s.right_dock.get_or_insert(&sid).active_pane = pane_idx;
                    s.split_right_pane();
                }
            }),
        );
    }

    if is_rightmost {
        strip = strip
            .child(
                ctrl_btn(
                    format!("rdock-fs-{pane_idx}"),
                    if st.fullscreen { &icons::EXIT_FULLSCREEN } else { &icons::FULLSCREEN },
                    if st.fullscreen {
                        if en { "Exit fullscreen" } else { "退出全屏" }
                    } else if en {
                        "Fullscreen"
                    } else {
                        "全屏"
                    },
                    st.fullscreen,
                    true,
                )
                .on_press(|s: &mut State| s.toggle_right_fullscreen()),
            )
            .child(
                ctrl_btn(
                    format!("rdock-collapse-{pane_idx}"),
                    &icons::PANEL_RIGHT,
                    if en { "Collapse sidebar" } else { "收起侧边栏" },
                    false,
                    true,
                )
                    .on_press_tx(|s: &mut State, tx: &mut Tx| {
                        s.toggle_right_sidebar();
                        if s.phone_left_settle || s.phone_right_settle {
                            crate::arm_phone_settle(tx);
                        }
                    }),
            );
    }

    let body = if let Some(tab) = pane.current_tab() {
        match &tab.panel {
            DockPanelKind::Guide => guide_panel_view(s, layers),
            DockPanelKind::Files => files_panel::files_panel_view_scoped(s, layers, "tab"),
            DockPanelKind::DocumentPreview(doc) => files_panel::document_preview_view(s, pane_idx, active_tab_idx, doc, layers),
            DockPanelKind::ChangesReview(rev) => changes_review_view(s, pane_idx, active_tab_idx, rev),
            DockPanelKind::Plan(plan) => plan_preview_view(s, pane_idx, active_tab_idx, plan),
            DockPanelKind::Subagent(sub) => subagent_preview_view(s, pane_idx, active_tab_idx, sub),
            DockPanelKind::Terminal(term) => terminal_panel::terminal_view(s, pane_idx, active_tab_idx, term, layers),
            DockPanelKind::Browser(b) => browser_panel_view(s, pane_idx, active_tab_idx, b),
        }
    } else {
        col()
            .w_full()
            .grow(1.0)
            .center()
            .child(text(if en { "Empty pane" } else { "空面板" }).font(type_xxs12(400.0)).color(d.caption))
            .into()
    };

    col()
        .key(format!("rdock-pane-{pane_idx}"))
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(d.base)
        .on_focus_within_change(move |s: &mut State, within, _| {
            if within && let Some(sid) = s.selected.clone() {
                let dock = s.right_dock.get_or_insert(&sid);
                if pane_idx < dock.panes.len() {
                    dock.active_pane = pane_idx;
                }
            }
        })
        .child(strip)
        .child(body)
        .into()
}

pub(crate) fn right_sidebar_view(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let Some(sid) = s.selected.as_deref() else {
        return el();
    };
    let Some(st) = s.right_dock.get(sid) else {
        return el();
    };
    if !st.expanded {
        return el();
    }

    let mut content = row().w_full().grow(1.0).min_h(0.0).min_w(0.0);
    if st.panes.len() <= 1 {
        content = content.child(pane_view(s, st, 0, true, layers));
    } else {
        let f = st.split_fraction.clamp(SPLIT_MIN_FRAC, SPLIT_MAX_FRAC);
        let left_pane = col()
            .grow(f)
            .h_full()
            .min_w(120.0)
            .min_h(0.0)
            .clip_rounded(0.0)
            .child(pane_view(s, st, 0, false, layers));
        let divider = row()
            .key("rdock-split-resize")
            .w(4.0)
            .h_full()
            .center()
            .hover_group()
            .cursor(Cursor::ResizeEw)
            .child(
                el().w(1.0)
                    .h_full()
                    .fill(d.border_l4)
                    .child(
                        el().w(1.0)
                            .h_full()
                            .fill(d.caption)
                            .group_opacity(0.0, 1.0),
                    ),
            )
            .on_drag(move |s: &mut State, drag: &mut Drag, _tx| {
                let Some(sid) = s.selected.clone() else { return };
                let dock_w = if s.right_sidebar_fullscreen() {
                    s.window_width.max(400.0)
                } else {
                    s.effective_right_width().max(300.0)
                };
                let dstate = s.right_dock.get_or_insert(&sid);
                match drag.phase {
                    Phase::Down => dstate.split_drag_start = dstate.split_fraction,
                    Phase::Move | Phase::Up => {
                        if drag.phase == Phase::Up && drag.cancelled() {
                            dstate.split_fraction = dstate.split_drag_start;
                        } else {
                            dstate.split_fraction = (dstate.split_drag_start + drag.dx / dock_w)
                                .clamp(SPLIT_MIN_FRAC, SPLIT_MAX_FRAC);
                        }
                    }
                }
            });
        let right_pane = col()
            .grow(1.0 - f)
            .h_full()
            .min_w(120.0)
            .min_h(0.0)
            .clip_rounded(0.0)
            .child(pane_view(s, st, 1, true, layers));
        content = content.child(left_pane).child(divider).child(right_pane);
    }

    let mut shell = col()
        .key("right-sidebar-root")
        .h_full()
        .min_h(0.0)
        .fill(d.base)
        .child(content);

    if s.right_sidebar_fullscreen() {
        shell = shell.grow(1.0).min_w(0.0);
    } else {
        let min_w = if st.panes.len() >= 2 { SPLIT_MIN_SIDEBAR_W } else { RIGHT_MIN_W };
        let w = s.effective_right_width();
        shell = shell.w(w).shrink().min_w(min_w).clip_rounded(0.0);
    }
    shell.into()
}

pub(crate) fn right_resize_handle(s: &State) -> El {
    let d = dsw(s.dark);
    row()
        .key("right-sidebar-resize")
        .w(4.0)
        .h_full()
        .center()
        .hover_group()
        .fill(d.base)
        .cursor(Cursor::ResizeEw)
        .child(
            el().w(1.0)
                .h_full()
                .fill(d.border_l4)
                .child(
                    el().w(1.0)
                        .h_full()
                        .fill(d.caption)
                        .group_opacity(0.0, 1.0),
                ),
        )
        .on_drag(|s: &mut State, drag: &mut Drag, _tx| {
            let split_active = s
                .selected
                .as_deref()
                .and_then(|sid| s.right_dock.get(sid))
                .is_some_and(|st| st.panes.len() >= 2);
            let min_w = if split_active { SPLIT_MIN_SIDEBAR_W } else { RIGHT_MIN_W };
            let max_w = s.max_right_sidebar_width(split_active);
            match drag.phase {
                Phase::Down => {
                    s.right_dock.dragging = true;
                    s.right_dock.drag_start_w = s.effective_right_width();
                }
                Phase::Move => {
                    let next = (s.right_dock.drag_start_w - drag.dx).clamp(min_w, max_w);
                    s.right_dock.width = next;
                    s.right_dock.width_user = Some(next);
                }
                Phase::Up => {
                    s.right_dock.dragging = false;
                    if drag.cancelled() {
                        s.right_dock.width = s.right_dock.drag_start_w;
                    } else {
                        let next = (s.right_dock.drag_start_w - drag.dx).clamp(min_w, max_w);
                        s.right_dock.width = next;
                        s.right_dock.width_user = Some(next);
                        save_settings(s);
                    }
                }
            }
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_dock_tabs_split_and_close_collapse() {
        let mut mgr = RightDockManager::new(560.0, Some(560.0));
        assert!(!mgr.is_expanded(Some("s1")));

        let d = mgr.get_or_insert("s1");
        d.expanded = true;
        // 唯一 Guide 开始页不可被 close_tab 关闭
        assert!(d.close_tab(0, 0).is_none());
        assert_eq!(d.panes[0].tabs.len(), 1);
        assert!(matches!(d.panes[0].tabs[0].panel, DockPanelKind::Guide));

        d.push_or_focus_tab(DockPanelKind::Files);
        let (_, ti) = d.push_or_focus_tab(DockPanelKind::Files);
        assert_eq!(d.panes[0].tabs.len(), 2); // Guide + deduplicated Files
        assert_eq!(ti, 1);

        // 宽度 >= 520 允许拆分；第三次禁止
        assert!(d.split_pane(560.0, 0).is_ok());
        assert_eq!(d.panes.len(), 2);
        assert!(d.split_pane(560.0, 0).is_err());

        // 窄栏禁止拆分
        let mut narrow = RightDockState::default();
        assert!(narrow.split_pane(400.0, 0).is_err());

        // 关闭第 2 格唯一标签页自动收合分栏；per-session s2 仍未展开
        d.close_tab(1, 0);
        assert_eq!(d.panes.len(), 1);
        assert!(!mgr.is_expanded(Some("s2")));

        // 仅剩非 Guide 标签页时，关闭最后标签页不收起右侧栏，而是切回「开始」页
        let d = mgr.get_or_insert("s1");
        d.push_or_focus_tab(DockPanelKind::Files);
        assert_eq!(d.panes[0].tabs.len(), 2);
        let removed_guide = d.close_tab(0, 0);
        assert!(matches!(removed_guide, Some(DockPanelKind::Guide)));
        assert_eq!(d.panes[0].tabs.len(), 1);
        assert!(matches!(d.panes[0].tabs[0].panel, DockPanelKind::Files));
        let removed_files = d.close_tab(0, 0);
        assert!(matches!(removed_files, Some(DockPanelKind::Files)));
        assert!(d.expanded);
        assert_eq!(d.panes[0].tabs.len(), 1);
        assert!(matches!(d.panes[0].tabs[0].panel, DockPanelKind::Guide));
    }

    #[test]
    fn browser_url_validator_matches_official_rules() {
        assert_eq!(
            validate_browser_url("example.com/docs", Some("http://127.0.0.1:57346")),
            Ok("https://example.com/docs".to_string())
        );
        assert_eq!(
            validate_browser_url("localhost:8080/foo", None),
            Ok("https://localhost:8080/foo".to_string())
        );
        let long_ok = format!("https://example.com/{}", "a".repeat(3000));
        assert!(validate_browser_url(&long_ok, None).is_ok());
        let too_long = format!("https://example.com/{}", "a".repeat(17000));
        assert!(validate_browser_url(&too_long, None).is_err());

        assert!(validate_browser_url("", None).is_err());
        assert!(validate_browser_url("file:///etc/passwd", None).is_err());
        assert!(validate_browser_url("javascript:alert(1)", None).is_err());
        assert!(validate_browser_url("data:text/html,hi", None).is_err());
        assert!(validate_browser_url("https://user:pass@example.com", None).is_err());
        assert!(validate_browser_url("http://127.0.0.1:57346/foo", Some("http://127.0.0.1:57346")).is_err());
    }

    #[test]
    fn preferred_user_shell_picks_pwsh_then_windows_powershell() {
        let cmd = TerminalShell { path: r"C:\Windows\System32\cmd.exe".into(), args: vec![], name: "cmd".into() };
        let ps5 = TerminalShell {
            path: r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe".into(),
            args: vec!["-NoLogo".into()],
            name: "powershell".into(),
        };
        let pwsh = TerminalShell {
            path: r"C:\Program Files\PowerShell\7\pwsh.exe".into(),
            args: vec!["-NoLogo".into()],
            name: "pwsh".into(),
        };
        assert_eq!(preferred_user_shell(&[cmd.clone(), ps5.clone(), pwsh.clone()]).map(|s| s.path.as_str()), Some(pwsh.path.as_str()));
        assert_eq!(preferred_user_shell(&[cmd.clone(), ps5.clone()]).map(|s| s.path.as_str()), Some(ps5.path.as_str()));
        assert!(preferred_user_shell(&[cmd]).is_none());
        assert_eq!(
            preferred_user_shell(&[TerminalShell { path: "PWSH.EXE".into(), args: vec![], name: "pwsh".into() }]).map(|s| s.path.as_str()),
            Some("PWSH.EXE")
        );
    }

    #[test]
    fn dock_tab_titles_match_official_locale() {
        let files = DockTab { id: 1, panel: DockPanelKind::Files };
        assert_eq!(files.title_for("zh"), "文件");
        assert_eq!(files.title_for("en"), "Files");

        let plan_named = DockTab {
            id: 2,
            panel: DockPanelKind::Plan(PlanPreviewState {
                title: "Refactor".into(),
                markdown: String::new(),
            }),
        };
        assert_eq!(plan_named.title_for("zh"), "Refactor");
        assert_eq!(plan_named.title_for("en"), "Refactor");

        let plan_empty = DockTab {
            id: 3,
            panel: DockPanelKind::Plan(PlanPreviewState {
                title: String::new(),
                markdown: String::new(),
            }),
        };
        assert_eq!(plan_empty.title_for("zh"), "计划");
        assert_eq!(plan_empty.title_for("en"), "Plan");

        let term_empty = DockTab {
            id: 4,
            panel: DockPanelKind::Terminal(TerminalTabState::new("t1".into(), None)),
        };
        assert_eq!(term_empty.title_for("zh"), "终端");
        assert_eq!(term_empty.title_for("en"), "Terminal");

        let term_named = DockTab {
            id: 5,
            panel: DockPanelKind::Terminal(TerminalTabState::new(
                "t2".into(),
                Some(TerminalShell { path: "pwsh.exe".into(), args: vec![], name: "PowerShell 7".into() }),
            )),
        };
        assert_eq!(term_named.title_for("zh"), "PowerShell 7");
        assert_eq!(term_named.title_for("en"), "PowerShell 7");
    }

    #[test]
    fn close_and_move_tab_left_of_active_adjusts_active_index() {
        let mut dock = RightDockState::default();
        dock.push_or_focus_tab(DockPanelKind::Files);
        dock.push_or_focus_tab(DockPanelKind::Browser(BrowserTabState::new(None)));
        // Now pane 0 has [Guide, Files, Browser] and active_tab == 2 (Browser).
        assert_eq!(dock.panes[0].tabs.len(), 3);
        assert_eq!(dock.panes[0].active_tab, 2);

        // Closing index 0 (left of active) must shift active_tab from 2 to 1.
        dock.close_tab(0, 0);
        assert_eq!(dock.panes[0].tabs.len(), 2);
        assert_eq!(dock.panes[0].active_tab, 1);
        assert!(matches!(dock.panes[0].tabs[1].panel, DockPanelKind::Browser(_)));

        // Add Terminal so pane 0 has [Files, Browser, Terminal] with active_tab == 2.
        dock.push_or_focus_tab(DockPanelKind::Terminal(TerminalTabState::new("t1".into(), None)));
        assert!(dock.split_pane(600.0, 0).is_ok());
        // Pane 0 now has [Files, Browser], active_tab == 1 (Browser). Move index 0 -> pane 1.
        dock.panes[0].active_tab = 1;
        dock.move_tab_to_other_pane(0, 0);
        assert_eq!(dock.panes[0].tabs.len(), 1);
        assert_eq!(dock.panes[0].active_tab, 0);
        assert!(matches!(dock.panes[0].tabs[0].panel, DockPanelKind::Browser(_)));
    }
}
