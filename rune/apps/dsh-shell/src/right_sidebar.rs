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
pub(crate) const RIGHT_MAX_W: f32 = 760.0;
pub(crate) const SPLIT_MIN_SIDEBAR_W: f32 = 520.0;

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
    pub(crate) validation_error: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) popup_notice: Option<String>,
    pub(crate) native_surface: Option<NativeSurface>,
    pub(crate) viewport_px: (u32, u32),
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
            validation_error: None,
            error: None,
            popup_notice: None,
            native_surface: None,
            viewport_px: (0, 0),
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
    pub(crate) fn title(&self) -> String {
        match &self.panel {
            DockPanelKind::Guide => "开始".to_string(),
            DockPanelKind::Files => "工作区文件".to_string(),
            DockPanelKind::DocumentPreview(d) => d.title.clone(),
            DockPanelKind::ChangesReview(c) => format!("第 {} 轮改动", c.turn),
            DockPanelKind::Plan(p) => {
                if p.title.is_empty() {
                    "计划".to_string()
                } else {
                    format!("计划 · {}", p.title)
                }
            }
            DockPanelKind::Subagent(sub) => {
                if sub.label.is_empty() {
                    "子智能体".to_string()
                } else {
                    sub.label.clone()
                }
            }
            DockPanelKind::Terminal(t) => t.title.clone(),
            DockPanelKind::Browser(b) => {
                if !b.title.trim().is_empty() {
                    b.title.clone()
                } else if b.current_url.is_empty() {
                    "浏览器".to_string()
                } else {
                    b.current_url
                        .strip_prefix("https://")
                        .or_else(|| b.current_url.strip_prefix("http://"))
                        .unwrap_or(&b.current_url)
                        .split('/')
                        .next()
                        .unwrap_or("浏览器")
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
                self.expanded = false;
                self.fullscreen = false;
                let id = self.alloc_id();
                self.panes[0].tabs.push(DockTab { id, panel: DockPanelKind::Guide });
                self.panes[0].active_tab = 0;
            }
        } else if pane.active_tab >= pane.tabs.len() {
            pane.active_tab = pane.tabs.len() - 1;
        }
        Some(removed)
    }

    pub(crate) fn split_pane(&mut self, width: f32, source_pane: usize) -> Result<(), &'static str> {
        if self.panes.len() >= 2 {
            return Err("已达两格上限");
        }
        if !self.fullscreen && width < SPLIT_MIN_SIDEBAR_W {
            return Err("栏宽不足，拖宽侧边栏后再分栏");
        }
        let src = self.panes.get_mut(source_pane).ok_or("无效面板")?;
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
        } else if self.panes[from_pane].active_tab >= self.panes[from_pane].tabs.len() {
            self.panes[from_pane].active_tab = self.panes[from_pane].tabs.len() - 1;
        }
        self.panes[to_pane].tabs.push(tab);
        self.panes[to_pane].active_tab = self.panes[to_pane].tabs.len() - 1;
        self.active_pane = to_pane;
        self.tab_menu = None;
    }
}

pub(crate) struct RightDockManager {
    pub(crate) width: f32,
    pub(crate) drag_start_w: f32,
    pub(crate) sessions: HashMap<String, RightDockState>,
    pub(crate) files_by_session: HashMap<String, FilesTreeState>,
    pub(crate) terminal_env_by_session:
        HashMap<String, (Result<TerminalEnv, String>, Vec<TerminalShell>, Vec<TerminalInfo>)>,
    pub(crate) host_origin: Option<String>,
}

impl RightDockManager {
    pub(crate) fn new(width: f32) -> Self {
        Self {
            width: width.clamp(RIGHT_MIN_W, RIGHT_MAX_W),
            drag_start_w: width.clamp(RIGHT_MIN_W, RIGHT_MAX_W),
            sessions: HashMap::new(),
            files_by_session: HashMap::new(),
            terminal_env_by_session: HashMap::new(),
            host_origin: None,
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

    pub(crate) fn close_all_menus(&mut self) {
        for st in self.sessions.values_mut() {
            st.tab_menu = None;
            for pane in &mut st.panes {
                for tab in &mut pane.tabs {
                    if let DockPanelKind::Terminal(t) = &mut tab.panel {
                        t.shell_menu_open = false;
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

pub(crate) fn validate_browser_url(raw: &str, app_origin: Option<&str>) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入地址。");
    }
    if trimmed.len() > 2048 || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("这个地址无效或过长。");
    }
    let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.contains("://") {
        return Err("只支持 HTTP 和 HTTPS 地址；本地文件请使用文档预览。");
    } else {
        format!("https://{trimmed}")
    };
    let rest = normalized
        .strip_prefix("https://")
        .or_else(|| normalized.strip_prefix("http://"))
        .ok_or("只支持 HTTP 和 HTTPS 地址；本地文件请使用文档预览。")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err("这个地址无效或过长。");
    }
    if authority.contains('@') {
        return Err("地址不能包含用户名或密码。");
    }
    if let Some(origin) = app_origin
        && let Some(app_auth) = origin
            .strip_prefix("http://")
            .or_else(|| origin.strip_prefix("https://"))
            .and_then(|s| s.split(['/', '?', '#']).next())
        && authority.eq_ignore_ascii_case(app_auth)
    {
        return Err("不能在嵌入浏览器中打开 DSH 应用自身。");
    }
    Ok(normalized)
}

impl State {
    pub(crate) fn right_sidebar_expanded(&self) -> bool {
        self.right_dock.is_expanded(self.selected.as_deref())
    }

    pub(crate) fn right_sidebar_fullscreen(&self) -> bool {
        self.right_dock.is_fullscreen(self.selected.as_deref())
    }

    pub(crate) fn toggle_right_sidebar(&mut self) {
        let Some(sid) = self.selected.clone() else {
            show_toast(self, "请先选择会话");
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
            self.load_terminal_env_if_needed(&sid);
        }
    }

    pub(crate) fn toggle_right_fullscreen(&mut self) {
        let Some(sid) = self.selected.clone() else {
            show_toast(self, "请先选择会话");
            return;
        };
        let expanded = self.right_dock.get(&sid).is_some_and(|st| st.expanded);
        if !expanded {
            show_toast(self, "请先展开右侧栏");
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
            show_toast(self, "请先选择会话");
            return;
        };
        let st = self.right_dock.get_or_insert(&sid);
        st.expanded = true;
        st.push_or_focus_tab(DockPanelKind::Guide);
    }

    pub(crate) fn open_files_tab(&mut self) {
        self.open_files_tab_ex(false);
    }

    pub(crate) fn open_files_tab_ex(&mut self, replace_guide: bool) {
        let Some(sid) = self.selected.clone() else {
            show_toast(self, "请先选择会话");
            return;
        };
        let cwd = self
            .sessions
            .iter()
            .find(|sess| sess.id == sid)
            .map(|sess| sess.cwd.clone())
            .unwrap_or_default();
        let st = self.right_dock.get_or_insert(&sid);
        st.expanded = true;
        if replace_guide {
            st.replace_or_open_tab(DockPanelKind::Files);
        } else {
            st.push_or_focus_tab(DockPanelKind::Files);
        }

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
        let mut unwatch = false;
        let mut fetch_list = false;
        let mut watch = false;
        {
            let Some(tree) = self.right_dock.files_by_session.get_mut(&sid) else { return };
            if tree.expanded_dirs.contains(dir_path) {
                tree.expanded_dirs.remove(dir_path);
                if tree.watching.remove(dir_path) {
                    unwatch = true;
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
        if unwatch {
            self.send(Cmd::WorkspaceFilesUnwatch { path: dir_path.to_string() });
        }
        if fetch_list {
            self.send(Cmd::WorkspaceFilesList { session_id: sid.clone(), path: dir_path.to_string() });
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
            self.send(Cmd::WorkspaceFilesUnwatch { path: p });
        }
    }

    pub(crate) fn open_file_in_right_sidebar(&mut self, path: &str) {
        let Some(sid) = self.selected.clone() else {
            show_toast(self, "请先选择会话");
            return;
        };
        let doc = DocPreviewState::new(path.to_string());
        let viewer = doc.viewer;
        let p_owned = doc.path.clone();
        let st = self.right_dock.get_or_insert(&sid);
        st.expanded = true;
        st.push_or_focus_tab(DockPanelKind::DocumentPreview(doc));
        self.fetch_doc_preview(&sid, &p_owned, viewer);
    }

    pub(crate) fn reload_doc_preview(&mut self, path: &str) {
        let Some(sid) = self.selected.clone() else { return };
        let mut target_viewer = files_panel::detect_viewer(path);
        self.right_dock.for_each_doc_mut(|doc_sid, doc| {
            if doc_sid == sid && doc.path == path {
                doc.loading = true;
                doc.error = None;
                doc.disk_changed = false;
                doc.disk_absent = false;
                target_viewer = doc.viewer;
            }
        });
        self.fetch_doc_preview(&sid, path, target_viewer);
    }

    fn fetch_doc_preview(&self, sid: &str, path: &str, viewer: files_panel::DocViewerKind) {
        if viewer == files_panel::DocViewerKind::Image {
            self.send(Cmd::WorkspaceFilesReadBytes {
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
                offset: Some(0),
                limit: Some(500),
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
        let st = self.right_dock.get_or_insert(&sid);
        st.expanded = true;
        st.push_or_focus_tab(DockPanelKind::ChangesReview(ChangesReviewState {
            seq,
            turn,
            selected_index: index,
            split_mode: true,
            wrap: true,
        }));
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
        let st = self.right_dock.get_or_insert(&sid);
        st.expanded = true;
        st.push_or_focus_tab(DockPanelKind::Plan(PlanPreviewState { title, markdown }));
    }

    pub(crate) fn open_subagent_tab(&mut self, child_id: String, label: String, mode: String) {
        let Some(sid) = self.selected.clone() else { return };
        let st = self.right_dock.get_or_insert(&sid);
        st.expanded = true;
        st.push_or_focus_tab(DockPanelKind::Subagent(SubagentPreviewState {
            child_id: child_id.clone(),
            label,
            mode,
            timeline: Timeline::default(),
            loading: true,
            error: None,
        }));
        self.send(Cmd::FetchSubagentSnapshot { session_id: child_id, parent_id: sid });
    }

    pub(crate) fn open_new_terminal_tab(&mut self, shell_path: Option<String>) {
        self.open_new_terminal_tab_ex(shell_path, false);
    }

    pub(crate) fn open_new_terminal_tab_ex(&mut self, shell_path: Option<String>, replace_guide: bool) {
        let Some(sid) = self.selected.clone() else {
            show_toast(self, "请先选择会话");
            return;
        };
        self.load_terminal_env_if_needed(&sid);
        let term_id = uuid::Uuid::new_v4().to_string();
        let att_id = uuid::Uuid::new_v4().to_string();
        let chosen_shell = shell_path.as_ref().and_then(|sp| {
            self.right_dock
                .terminal_env(&sid)
                .and_then(|(_, shs, _)| shs.iter().find(|sh| sh.path == *sp).cloned())
        });
        let tab = TerminalTabState::new(term_id.clone(), att_id, chosen_shell);
        let st = self.right_dock.get_or_insert(&sid);
        st.expanded = true;
        if replace_guide {
            st.replace_or_open_tab(DockPanelKind::Terminal(tab));
        } else {
            st.push_or_focus_tab(DockPanelKind::Terminal(tab));
        }
        self.send(Cmd::TerminalCreate {
            session_id: sid,
            id: term_id,
            cols: 90,
            rows: 26,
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
            let st = self.right_dock.get_or_insert(&sid);
            st.expanded = true;
            st.active_pane = pi;
            st.panes[pi].active_tab = ti;
            self.reattach_terminal(pi, ti);
            return;
        }
        let att_id = uuid::Uuid::new_v4().to_string();
        let mut tab = TerminalTabState::new(info.id.clone(), att_id.clone(), Some(info.shell.clone()));
        tab.apply_info(&info);
        let st = self.right_dock.get_or_insert(&sid);
        st.expanded = true;
        let tid = info.id.clone();
        st.push_or_focus_tab(DockPanelKind::Terminal(tab));
        self.send(Cmd::TerminalAttach { session_id: sid, id: tid, attachment_id: att_id });
    }

    pub(crate) fn reattach_terminal(&mut self, pane_idx: usize, tab_idx: usize) {
        let Some(sid) = self.selected.clone() else { return };
        let Some(term) = self.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else { return };
        let new_att = uuid::Uuid::new_v4().to_string();
        term.attachment_id = new_att.clone();
        term.error = None;
        if term.state == "disconnected" {
            term.state = "running".to_string();
        }
        let tid = term.id.clone();
        self.send(Cmd::TerminalAttach { session_id: sid, id: tid, attachment_id: new_att });
    }

    pub(crate) fn close_terminal_and_tab(&mut self, pane_idx: usize, tab_idx: usize) {
        let Some(sid) = self.selected.clone() else { return };
        let removed = self.right_dock.get_or_insert(&sid).close_tab(pane_idx, tab_idx);
        if let Some(DockPanelKind::Terminal(t)) = removed {
            self.send(Cmd::TerminalClose { session_id: sid, id: t.id });
        }
    }

    pub(crate) fn open_browser_tab(&mut self, initial_url: Option<String>) {
        self.open_browser_tab_ex(initial_url, false);
    }

    pub(crate) fn open_browser_tab_ex(&mut self, initial_url: Option<String>, replace_guide: bool) {
        let Some(sid) = self.selected.clone() else {
            show_toast(self, "请先选择会话");
            return;
        };
        let mut tab = BrowserTabState::new(initial_url.clone());
        let mut start_url: Option<String> = None;
        if let Some(u) = initial_url {
            match validate_browser_url(&u, self.right_dock.host_origin.as_deref()) {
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
            }
        }
        let st = self.right_dock.get_or_insert(&sid);
        st.expanded = true;
        if replace_guide {
            st.replace_or_open_tab(DockPanelKind::Browser(tab));
        } else {
            st.push_or_focus_tab(DockPanelKind::Browser(tab));
        }
    }

    pub(crate) fn split_right_pane(&mut self) {
        let Some(sid) = self.selected.clone() else { return };
        let w = self.right_dock.width;
        let st = self.right_dock.get_or_insert(&sid);
        if !st.expanded {
            show_toast(self, "请先展开右侧栏");
            return;
        }
        let src_pane = st.active_pane.min(st.panes.len().saturating_sub(1));
        if let Err(msg) = st.split_pane(w, src_pane) {
            show_toast(self, msg);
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
                self.send(Cmd::WorkspaceFilesUnwatch { path: d.path });
                if d.html_tab_id != 0 {
                    self.browser_engine.close_tab(d.html_tab_id);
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
                    show_toast(self, "当前页面不支持刷新");
                    None
                }
            }
        };
        if action == Some(1) {
            self.reload_workspace_files();
        }
    }

    pub(crate) fn handle_terminal_frame(&mut self, id: &str, frame: TerminalFrameKind) {
        self.right_dock.for_each_terminal_mut(|_, term| {
            if term.id != id {
                return;
            }
            match &frame {
                TerminalFrameKind::Snapshot { screen, info, .. } => {
                    term.apply_info(info);
                    if !screen.is_empty() {
                        term.set_screen(screen);
                    }
                }
                TerminalFrameKind::Output { data, .. } => {
                    term.append_output(data);
                }
                TerminalFrameKind::State { info } => {
                    term.apply_info(info);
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
        });
    }
}

fn guide_panel_view(s: &State) -> El {
    let d = dsw(s.dark);
    let hero_ink = hexrgb(if s.dark { 0x404040 } else { 0xe5e7eb }, 1.0);

    let capsule = |key_id: &'static str,
                   ic: &'static rune::Icon,
                   title: &'static str,
                   desc: &'static str,
                   shortcut: &'static str| {
        row()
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
            .child(row().w(26.0).h(26.0).center().child(icon(ic, 24.0).color(d.secondary)))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(text(title).font(type_s14(400.0)).color(d.text).truncate())
                    .child(text(desc).font(type_t11(400.0)).color(d.tertiary).truncate()),
            )
            .child(
                row()
                    .h(20.0)
                    .px(6.0)
                    .radius(4.0)
                    .center()
                    .fill(d.base)
                    .border(0.5, d.border_l1)
                    .child(text(shortcut).font(mono_style(10.5, 14.0)).color(d.tertiary)),
            )
    };

    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .px(24.0)
        .gap(14.0)
        .child(row().mb(16.0).center().child(icon(&icons::COMPASS, 56.0).color(hero_ink)))
        .child(
            capsule(
                "guide-open-files",
                &icons::FOLDER_OPEN,
                "工作区文件",
                "浏览会话工作区的文件",
                "Ctrl+P",
            )
            .on_press(|s: &mut State| s.open_files_tab_ex(true)),
        )
        .child(
            capsule(
                "guide-open-terminal",
                &icons::TERMINAL,
                "终端",
                "在会话工作区运行命令",
                "Ctrl+`",
            )
            .on_press(|s: &mut State| s.open_new_terminal_tab_ex(None, true)),
        )
        .child(
            capsule(
                "guide-open-browser",
                &icons::GLOBE,
                "浏览器",
                "浏览网页",
                "Ctrl+T",
            )
            .on_press(|s: &mut State| s.open_browser_tab_ex(None, true)),
        )
        .child(el().h(28.0))
        .into()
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
        for ln in &hunk.lines {
            let (body_txt, kind) = diff_line_pair(ln);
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
                            .px(8.0)
                            .py(1.5)
                            .gap(6.0)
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
            text(format!("第 {} 轮改动", rev.turn))
                .font(type_xs13(600.0))
                .color(d.text),
        )
        .child(spacer())
        .child(
            row()
                .key(format!("rev-split-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("左右对比")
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
                    text(if rev.split_mode { "左右对比" } else { "单栏对比" })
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
                .label("自动换行")
                .focusable(true)
                .h(24.0)
                .px(7.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if rev.wrap { &icons::WRAP_FILL } else { &icons::NOWRAP_FILL }, 11.5).color(d.secondary))
                .child(text(if rev.wrap { "换行" } else { "不换行" }).font(type_t11(400.0)).color(d.secondary))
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
        header = header.child(
            row()
                .key(format!("rev-open-file-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("在侧边栏打开整个文件")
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
                .child(text("打开文件").font(type_t11(500.0)).color(d.secondary))
                .on_press(move |s: &mut State| {
                    s.open_file_in_right_sidebar(&fpath);
                }),
        );
    }

    let mut body = col().w_full().grow(1.0).min_h(0.0).fill(d.base).child(header);

    match summary_res {
        None => {
            return body
                .child(col().w_full().grow(1.0).center().child(text("正在读取改动…").font(type_xxs12(400.0)).color(d.tertiary)))
                .into();
        }
        Some(Err(err)) => {
            return body
                .child(col().w_full().grow(1.0).center().px(16.0).child(text(format!("无法读取改动：{err}")).font(type_xxs12(400.0)).color(d.error).wrap()))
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
                        .label(format!("查看 {} 的改动", f.display))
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
                        p = p.child(text("二进制").font(type_t11(400.0)).color(d.caption));
                    } else if f.oversized {
                        p = p.child(text("过大").font(type_t11(400.0)).color(d.warn_label));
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
                    diff_area = diff_area.child(text("正在读取改动…").font(type_xxs12(400.0)).color(d.tertiary));
                }
                Some(Err(err)) => {
                    diff_area = diff_area.child(text(format!("无法读取改动：{err}")).font(type_xxs12(400.0)).color(d.error).wrap());
                }
                Some(Ok(diff)) => {
                    let msg = match diff.kind.as_str() {
                        "binary" => Some("二进制文件，无法显示改动"),
                        "oversized" => Some("文件过大，无法显示改动"),
                        "missing" => Some("这轮改动的内容已不可用"),
                        _ if diff.hunks.is_empty() && diff.after && !diff.before => Some("本轮新建的文件"),
                        _ if diff.hunks.is_empty() && diff.before && !diff.after => Some("本轮删除的文件"),
                        _ if diff.hunks.is_empty() => Some("两侧内容相同"),
                        _ => None,
                    };
                    if diff.coarse {
                        diff_area = diff_area.child(
                            text("逐行对比超时，按整个文件替换显示")
                                .font(type_t11(400.0))
                                .color(d.warn_label),
                        );
                    }
                    if let Some(m) = msg {
                        diff_area = diff_area.child(text(m).font(type_xxs12(400.0)).color(d.secondary));
                    } else {
                        for h in &diff.hunks {
                            diff_area = diff_area.child(render_diff_hunk(&diff.display, h, rev.split_mode, rev.wrap, s.dark));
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
        .child(text("计划 · Markdown").font(type_xxs12(600.0)).color(d.text))
        .child(spacer())
        .child(
            row()
                .role("button")
                .label("复制计划正文")
                .focusable(true)
                .h(22.0)
                .px(7.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if copied { d.success } else { d.secondary }))
                .child(text(if copied { "已复制" } else { "复制" }).font(type_t11(400.0)).color(if copied { d.success } else { d.secondary }))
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
            .child(text("未找到这份计划").font(type_xxs12(400.0)).color(d.tertiary))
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
    let mode_zh = match sub.mode.as_str() {
        "continuable" => "可继续",
        "one-shot" | "oneshot" => "一次性",
        _ => "模式未知",
    };
    let child_open = sub.child_id.clone();
    let parent_open = sid.clone();
    let child_reload = sub.child_id.clone();

    let header = row()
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
        )
        .child(
            row()
                .h(20.0)
                .px(7.0)
                .radius(10.0)
                .center()
                .fill(d.layer_1)
                .border(0.8, d.border_l1)
                .child(text(mode_zh).font(type_t11(500.0)).color(d.secondary)),
        )
        .child(
            row()
                .key(format!("sub-open-main-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("在主视图打开")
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
                .child(text("切换为主对话").font(type_t11(500.0)).color(d.blue))
                .on_press(move |s: &mut State| {
                    s.select_session_with_parent(&child_open, Some(parent_open.clone()));
                }),
        )
        .child(
            row()
                .role("button")
                .label("重试")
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
        return body
            .child(col().w_full().grow(1.0).center().px(16.0).child(text(format!("无法加载子智能体：{err}")).font(type_xxs12(400.0)).color(d.error).wrap()))
            .into();
    }
    if sub.loading && sub.timeline.rows.is_empty() {
        return body
            .child(col().w_full().grow(1.0).center().child(text("正在加载子智能体…").font(type_xxs12(400.0)).color(d.tertiary)))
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
                        .child(text(r.text.clone()).font(type_xxs12(400.0)).color(d.text).wrap().selectable(true)),
                );
            }
            RowKind::Assistant => {
                list = list.child(timeline::assistant_md(s, 0x5355_4200u64 ^ r.id, &r.text, false));
            }
            RowKind::Tool => {
                let (name, is_err) = if let Some(ti) = &r.tool {
                    (
                        ti.name.as_str(),
                        matches!(ti.stage, dsh_session::reduce::ToolStage::Error | dsh_session::reduce::ToolStage::Denied)
                            || ti.result_full.as_ref().is_some_and(|(_, err)| *err),
                    )
                } else {
                    ("工具", false)
                };
                let st_col = if is_err { d.error } else { d.success };
                list = list.child(
                    row()
                        .w_full()
                        .px(9.0)
                        .py(6.0)
                        .gap(6.0)
                        .radius(6.0)
                        .center_y()
                        .fill(d.layer_1)
                        .border(0.8, d.border_l1)
                        .child(el().w(6.0).h(6.0).radius(3.0).fill(st_col))
                        .child(text(name.to_string()).font(type_t11(600.0)).color(d.text))
                        .child(text(r.text.clone()).font(type_t11(400.0)).color(d.secondary).grow(1.0).min_w(0.0).truncate()),
                );
            }
            RowKind::Error => {
                list = list.child(text(r.text.clone()).font(type_xxs12(400.0)).color(d.error).wrap());
            }
            _ => {}
        }
    }
    body.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(list),
    )
    .into()
}

fn submit_browser_url(s: &mut State, pane_idx: usize, tab_idx: usize) {
    let Some(sid) = s.selected.clone() else { return };
    let origin = s.right_dock.host_origin.clone();
    let engine = s.browser_engine.clone();
    let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx) else { return };
    match validate_browser_url(&b.url_edit.text, origin.as_deref()) {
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
            if b.native_surface.is_none() {
                if b.tab_id == 0 {
                    b.tab_id = engine.alloc_tab_id();
                }
                b.native_surface = engine.start_tab(
                    b.tab_id,
                    b.sandbox_enabled,
                    Some(BrowserCmd::Navigate(valid)),
                );
            } else {
                engine.send(b.tab_id, BrowserCmd::Navigate(valid));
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
    let can_back = (b.tab_id != 0 && b.can_go_back) || b.history_pos > 0;
    let can_fwd = (b.tab_id != 0 && b.can_go_forward)
        || (!b.history.is_empty() && b.history_pos + 1 < b.history.len());
    let has_engine = b.native_surface.is_some() && b.tab_id != 0;
    let is_loading = b.loading;
    let tid = b.tab_id;
    let ext_bar_url = b.current_url.clone();

    let bar = row()
        .w_full()
        .min_h(36.0)
        .px(8.0)
        .py(5.0)
        .gap(5.0)
        .flex_wrap()
        .center_y()
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(
            row()
                .role("button")
                .label("后退")
                .focusable(can_back)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::ARROW_LEFT, 12.0).color(if can_back { d.text } else { d.caption }))
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                    {
                        if b.tab_id != 0 && b.native_surface.is_some() && b.can_go_back {
                            s.browser_engine.send(b.tab_id, BrowserCmd::Back);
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
                .label("前进")
                .focusable(can_fwd)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::ARROW_RIGHT, 12.0).color(if can_fwd { d.text } else { d.caption }))
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(b) = s.right_dock.browser_mut(&sid, pane_idx, tab_idx)
                    {
                        if b.tab_id != 0 && b.native_surface.is_some() && b.can_go_forward {
                            s.browser_engine.send(b.tab_id, BrowserCmd::Forward);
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
                .label(if is_loading { "停止加载" } else { "刷新页面" })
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
                        s.browser_engine.send(
                            tid,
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
                .min_w(140.0)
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
                        .label("浏览器地址栏")
                        .color(d.text)
                        .placeholder("输入 HTTP(S) 地址", d.caption)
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
                .label("前往")
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .radius(5.0)
                .center()
                .fill(d.blue)
                .child(text("前往").font(type_t11(500.0)).color(d.inverted_fg))
                .on_press(move |s: &mut State| submit_browser_url(s, pane_idx, tab_idx)),
        )
        .child(
            row()
                .key(format!("browser-sandbox-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if b.sandbox_enabled { "关闭沙箱限制" } else { "恢复沙箱限制" })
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
                    text(if b.sandbox_enabled { "沙箱开" } else { "沙箱关" })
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
                .role("button")
                .label("在系统浏览器中打开")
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
                    text("沙箱限制已关闭；页面可允许弹窗、文件下载及非受限脚本交互。")
                        .font(type_t11(400.0))
                        .color(d.warn_label)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        );
    }

    if let Some(pop_note) = &b.popup_notice {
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
                .child(text(format!("已拦截：{pop_note}")).font(type_t11(400.0)).color(d.secondary).grow(1.0).truncate())
                .child(
                    row()
                        .role("button")
                        .label("关闭提示")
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
        return body
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .px(20.0)
                    .gap(8.0)
                    .child(icon(&icons::GLOBE, 26.0).color(d.tertiary))
                    .child(text("输入 HTTP(S) 地址开始浏览").font(type_xs13(500.0)).color(d.text))
                    .child(
                        text("支持页面内点击、滚轮、键鼠输入与沙箱防护（Edge/Chrome headless CDP 内嵌渲染）。")
                            .font(type_xxs12(400.0))
                            .color(d.secondary)
                            .wrap(),
                    ),
            )
            .into();
    }

    if let Some(surface) = &b.native_surface
        && tid != 0
    {
        let surf_key = format!("browser-surface-{tid}");
        let s_key_focus = surf_key.clone();
        let s_key_drag = surf_key.clone();
        let s_key_rclick = surf_key.clone();

        let page_el = el()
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
            .surface_unscaled(true)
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
                    .label("在系统浏览器中打开")
                    .focusable(true)
                    .h(32.0)
                    .px(14.0)
                    .gap(6.0)
                    .radius(8.0)
                    .center_y()
                    .fill(d.blue)
                    .child(icon(&icons::RIGHT_UP, 13.0).color(d.inverted_fg))
                    .child(text("在系统浏览器中打开").font(type_xxs12(500.0)).color(d.inverted_fg))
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
    let pane = &st.panes[pane_idx];
    let active_tab_idx = pane.active_tab.min(pane.tabs.len().saturating_sub(1));
    let is_active_pane = st.active_pane == pane_idx;

    let mut tabs_row = row().grow(1.0).min_w(0.0).h(34.0).gap(3.0).center_y().scroll_x();
    for (ti, tab) in pane.tabs.iter().enumerate() {
        let on = ti == active_tab_idx;
        let title = tab.title();
        let menu_open = st.tab_menu == Some((pane_idx, ti));
        let tab_id = tab.id;
        let tab_pill = row()
            .key(format!("rdock-tab-{tab_id}"))
            .h(26.0)
            .px(8.0)
            .gap(5.0)
            .radius(6.0)
            .center_y()
            .fill(if on { d.base } else { Color::TRANSPARENT })
            .border(0.8, if on { d.border_l1 } else { Color::TRANSPARENT })
            .hover_fill(if on { d.base } else { d.hover })
            .child(icon(tab.icon(), 12.0).color(if on { d.blue } else { d.tertiary }))
            .child(
                text(title.clone())
                    .font(type_t11(if on { 600.0 } else { 400.0 }))
                    .color(if on { d.text } else { d.secondary })
                    .max_w(130.0)
                    .truncate(),
            )
            .child(
                row()
                    .key(format!("rdock-tab-close-{tab_id}"))
                    .role("button")
                    .label("关闭")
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

        // 仅在多栏切换后且为当前活动标签页上挂载菜单（避免每栏嵌套按钮冲突）
        let wrapped = if st.panes.len() > 1 && on {
            Popover::new(format!("rdock-tab-pop-{tab_id}"))
                .label(title.clone())
                .trigger(tab_pill)
                .open(menu_open)
                .placement(Placement::BottomStart)
                .gutter(4.0)
                .padding(4.0)
                .child(
                    col()
                        .min_w(140.0)
                        .py(4.0)
                        .gap(2.0)
                        .child(
                            row()
                                .role("menuitem")
                                .label("移到另一栏")
                                .focusable(true)
                                .w_full()
                                .h(28.0)
                                .px(10.0)
                                .center_y()
                                .radius(6.0)
                                .hover_fill(d.hover)
                                .child(text("移到另一栏").font(type_xxs12(400.0)).color(d.text))
                                .on_press(move |s: &mut State| {
                                    if let Some(sid) = s.selected.clone() {
                                        s.right_dock.get_or_insert(&sid).move_tab_to_other_pane(pane_idx, ti);
                                    }
                                }),
                        ),
                )
                .on_close(|s: &mut State| s.right_dock.close_all_menus())
                .build(&kit, layers)
                .role("tab")
                .label(title)
                .focusable(true)
                .on_press(move |s: &mut State| {
                    let Some(sid) = s.selected.clone() else { return };
                    let dock = s.right_dock.get_or_insert(&sid);
                    let next = if dock.tab_menu == Some((pane_idx, ti)) { None } else { Some((pane_idx, ti)) };
                    dock.tab_menu = next;
                })
        } else {
            tab_pill
                .role("tab")
                .label(title)
                .focusable(true)
                .on_press(move |s: &mut State| {
                    let Some(sid) = s.selected.clone() else { return };
                    let dock = s.right_dock.get_or_insert(&sid);
                    if let Some(p) = dock.panes.get_mut(pane_idx) {
                        p.active_tab = ti;
                        dock.active_pane = pane_idx;
                    }
                    dock.tab_menu = None;
                })
                .into()
        };
        tabs_row = tabs_row.child(wrapped);
    }

    let can_split = st.panes.len() < 2 && (st.fullscreen || s.right_dock.width >= SPLIT_MIN_SIDEBAR_W);
    let can_refresh = pane.current_tab().is_some_and(DockTab::can_refresh);
    let ctrl_btn = |key_s: String, ic: &'static rune::Icon, aria: &'static str, active_hl: bool, enabled: bool| {
        row()
            .key(key_s)
            .role("button")
            .label(aria)
            .focusable(enabled)
            .w(24.0)
            .h(24.0)
            .radius(5.0)
            .center()
            .fill(if active_hl { d.hover } else { Color::TRANSPARENT })
            .hover_fill(d.hover)
            .child(icon(ic, 12.5).color(if !enabled { d.caption } else if active_hl { d.text } else { d.secondary }))
    };

    let mut strip = row()
        .w_full()
        .h(34.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .fill(d.layer_1)
        .border_sides([0.0, 0.0, 0.8, 0.0], if is_active_pane { d.border_l2 } else { d.border_l1 })
        .child(tabs_row)
        .child(
            ctrl_btn(format!("rdock-add-{pane_idx}"), &icons::PLUS, "新标签页", false, true).on_press(move |s: &mut State| {
                if let Some(sid) = s.selected.clone() {
                    let st = s.right_dock.get_or_insert(&sid);
                    st.active_pane = pane_idx;
                    st.push_or_focus_tab(DockPanelKind::Guide);
                }
            }),
        );

    if can_refresh {
        strip = strip.child(
            ctrl_btn(format!("rdock-refresh-{pane_idx}"), &icons::REFRESH, "刷新当前页面", false, true)
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone() {
                        s.right_dock.get_or_insert(&sid).active_pane = pane_idx;
                        s.refresh_active_right_tab();
                    }
                }),
        );
    }

    strip = strip.child(
        ctrl_btn(
            format!("rdock-split-{pane_idx}"),
            &icons::SPLIT_PANE,
            if st.panes.len() >= 2 { "已达两格上限" } else if !can_split { "栏宽不足，拖宽侧边栏后再分栏" } else { "分栏" },
            false,
            true,
        )
        .on_press(move |s: &mut State| {
            if let Some(sid) = s.selected.clone() {
                s.right_dock.get_or_insert(&sid).active_pane = pane_idx;
                s.split_right_pane();
            }
        }),
    );

    if is_rightmost {
        strip = strip
            .child(
                ctrl_btn(
                    format!("rdock-fs-{pane_idx}"),
                    if st.fullscreen { &icons::EXIT_FULLSCREEN } else { &icons::FULLSCREEN },
                    if st.fullscreen { "退出全屏" } else { "全屏" },
                    st.fullscreen,
                    true,
                )
                .on_press(|s: &mut State| s.toggle_right_fullscreen()),
            )
            .child(
                ctrl_btn(format!("rdock-collapse-{pane_idx}"), &icons::CLOSE, "收起侧边栏", false, true)
                    .on_press(|s: &mut State| s.toggle_right_sidebar()),
            );
    }

    let body = if let Some(tab) = pane.current_tab() {
        match &tab.panel {
            DockPanelKind::Guide => guide_panel_view(s),
            DockPanelKind::Files => files_panel::files_panel_view(s),
            DockPanelKind::DocumentPreview(doc) => files_panel::document_preview_view(s, pane_idx, active_tab_idx, doc, layers),
            DockPanelKind::ChangesReview(rev) => changes_review_view(s, pane_idx, active_tab_idx, rev),
            DockPanelKind::Plan(plan) => plan_preview_view(s, pane_idx, active_tab_idx, plan),
            DockPanelKind::Subagent(sub) => subagent_preview_view(s, pane_idx, active_tab_idx, sub),
            DockPanelKind::Terminal(term) => terminal_panel::terminal_view(s, pane_idx, active_tab_idx, term, layers),
            DockPanelKind::Browser(b) => browser_panel_view(s, pane_idx, active_tab_idx, b),
        }
    } else {
        col().w_full().grow(1.0).center().child(text("空面板").font(type_xxs12(400.0)).color(d.caption)).into()
    };

    col()
        .key(format!("rdock-pane-{pane_idx}"))
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(d.base)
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
        let f = st.split_fraction.clamp(0.25, 0.75);
        let left_pane = col()
            .grow(f)
            .h_full()
            .min_w(120.0)
            .min_h(0.0)
            .clip_rounded(0.0)
            .child(pane_view(s, st, 0, false, layers));
        let divider = el()
            .key("rdock-split-resize")
            .w(5.0)
            .h_full()
            .fill(d.layer_1)
            .border_sides([0.0, 0.8, 0.0, 0.8], d.border_l1)
            .cursor(Cursor::ResizeEw)
            .on_drag(move |s: &mut State, drag: &mut Drag, _tx| {
                let Some(sid) = s.selected.clone() else { return };
                let dock_w = if s.right_dock.get(&sid).is_some_and(|x| x.fullscreen) {
                    900.0
                } else {
                    s.right_dock.width.max(300.0)
                };
                let dstate = s.right_dock.get_or_insert(&sid);
                match drag.phase {
                    Phase::Down => dstate.split_drag_start = dstate.split_fraction,
                    Phase::Move | Phase::Up => {
                        if drag.phase == Phase::Up && drag.cancelled() {
                            dstate.split_fraction = dstate.split_drag_start;
                        } else {
                            dstate.split_fraction = (dstate.split_drag_start + drag.dx / dock_w).clamp(0.25, 0.75);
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
        .border_sides([0.0, 0.0, 0.0, 0.8], d.border_l1)
        .child(content);

    if st.fullscreen {
        shell = shell.grow(1.0).min_w(0.0);
    } else {
        shell = shell.w(s.right_dock.width).shrink().min_w(RIGHT_MIN_W).clip_rounded(0.0);
    }
    shell.into()
}

pub(crate) fn right_resize_handle(s: &State) -> El {
    let d = dsw(s.dark);
    el()
        .key("right-sidebar-resize")
        .w(5.0)
        .h_full()
        .fill(d.base)
        .border_sides([0.0, 0.0, 0.0, 0.8], d.border_l1)
        .cursor(Cursor::ResizeEw)
        .on_drag(|s: &mut State, drag: &mut Drag, _tx| match drag.phase {
            Phase::Down => {
                s.right_dock.drag_start_w = s.right_dock.width;
            }
            Phase::Move => {
                s.right_dock.width = (s.right_dock.drag_start_w - drag.dx).clamp(RIGHT_MIN_W, RIGHT_MAX_W);
            }
            Phase::Up => {
                if drag.cancelled() {
                    s.right_dock.width = s.right_dock.drag_start_w;
                } else {
                    s.right_dock.width = (s.right_dock.drag_start_w - drag.dx).clamp(RIGHT_MIN_W, RIGHT_MAX_W);
                    save_settings(s);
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
        let mut mgr = RightDockManager::new(560.0);
        assert!(!mgr.is_expanded(Some("s1")));

        let d = mgr.get_or_insert("s1");
        d.expanded = true;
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
    }

    #[test]
    fn browser_url_validator_matches_official_rules() {
        assert_eq!(
            validate_browser_url("example.com/docs", Some("http://127.0.0.1:57346")),
            Ok("https://example.com/docs".to_string())
        );
        assert!(validate_browser_url("", None).is_err());
        assert!(validate_browser_url("file:///etc/passwd", None).is_err());
        assert!(validate_browser_url("https://user:pass@example.com", None).is_err());
        assert!(validate_browser_url("http://127.0.0.1:57346/foo", Some("http://127.0.0.1:57346")).is_err());
    }
}
