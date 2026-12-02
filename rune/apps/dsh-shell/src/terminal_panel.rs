//! Wave 6 右侧栏 GPU VT100 终端（`vt100` + `rune::grid` + `terminal_art` 矢量字符 + IME/选区/查找/滚动）。

use crate::net::{Cmd, TerminalInfo, TerminalShell};
use crate::right_sidebar::text_edit_from;
use crate::terminal_art::{UnderlineKind, draw_cell_art, draw_special_underline};
use crate::theme::{dsw, dsw_kit, hexrgb, mono_style, type_t11, type_xxs12};
use crate::{State, icons};
use base64::Engine;
use rune::{
    Color, Cursor, Drag, El, GridRow, Ime, Key, KeyEvent, LineCap, Mods, Phase, PointerButton,
    PointerEvent, Shape, Span, TextEdit, TextStyle, Tx, WheelEvent, canvas, col, el, icon, row,
    spacer, text, text_input,
};
use rune_kit::{Placement, Popover};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use vt100::Callbacks;

pub(crate) const SCROLLBACK_CAPACITY: usize = 5000;
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 8.0;
const SCROLLBAR_W: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SelPoint {
    pub abs_row: usize,
    pub col: u16,
}

#[derive(Debug, Clone)]
pub(crate) struct VtCallbacks {
    pub(crate) title_slot: Arc<Mutex<Option<String>>>,
    pub(crate) clip_slot: Arc<Mutex<Option<String>>>,
}

impl Callbacks for VtCallbacks {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        let s = String::from_utf8_lossy(title).trim().to_string();
        if !s.is_empty()
            && let Ok(mut g) = self.title_slot.lock()
        {
            *g = Some(s);
        }
    }

    fn copy_to_clipboard(&mut self, _: &mut vt100::Screen, _ty: &[u8], data: &[u8]) {
        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(data) {
            let s = String::from_utf8_lossy(&decoded).to_string();
            if !s.is_empty()
                && let Ok(mut g) = self.clip_slot.lock()
            {
                *g = Some(s);
            }
        }
    }
}

pub(crate) struct VtInner {
    pub(crate) parser: vt100::Parser<VtCallbacks>,
    pub(crate) title_slot: Arc<Mutex<Option<String>>>,
    pub(crate) clip_slot: Arc<Mutex<Option<String>>>,
}

impl std::fmt::Debug for VtInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (rows, cols) = self.parser.screen().size();
        f.debug_struct("VtInner")
            .field("rows", &rows.get())
            .field("cols", &cols.get())
            .finish()
    }
}

impl VtInner {
    fn new(cols: u16, rows: u16) -> Self {
        let r = NonZeroU16::new(rows.max(2)).expect("rows >= 2");
        let c = NonZeroU16::new(cols.max(10)).expect("cols >= 10");
        let title_slot = Arc::new(Mutex::new(None));
        let clip_slot = Arc::new(Mutex::new(None));
        let cb = VtCallbacks {
            title_slot: Arc::clone(&title_slot),
            clip_slot: Arc::clone(&clip_slot),
        };
        Self {
            parser: vt100::Parser::new_with_callbacks(r, c, SCROLLBACK_CAPACITY, cb),
            title_slot,
            clip_slot,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TerminalTabState {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) shell: Option<TerminalShell>,
    pub(crate) cwd: String,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    pub(crate) last_sent_size: (u16, u16),
    /// "creating" | "running" | "exited" | "failed" | "disconnected"
    pub(crate) state: String,
    pub(crate) exit_code: Option<i32>,
    pub(crate) error: Option<String>,
    pub(crate) controller_id: Option<String>,
    pub(crate) attachment_id: String,
    pub(crate) vt: Arc<Mutex<VtInner>>,
    pub(crate) selection: Option<(SelPoint, SelPoint)>,
    pub(crate) dragging: bool,
    pub(crate) drag_anchor: Option<SelPoint>,
    pub(crate) find_open: bool,
    pub(crate) find_edit: TextEdit,
    pub(crate) find_last_query: String,
    pub(crate) find_matches: Vec<(usize, u16, u16)>,
    pub(crate) find_idx: usize,
    pub(crate) ime_preedit: Option<String>,
    pub(crate) renaming: bool,
    pub(crate) rename_edit: TextEdit,
    pub(crate) shell_menu_open: bool,
    pub(crate) last_scale: f32,
    pub(crate) pane_width: f32,
    pub(crate) pane_height: f32,
    pub(crate) last_sequence: u64,
}

impl TerminalTabState {
    pub(crate) fn new(id: String, attachment_id: String, shell: Option<TerminalShell>) -> Self {
        let title = shell
            .as_ref()
            .map(|s| s.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_default();
        Self {
            id,
            title,
            shell,
            cwd: String::new(),
            cols: 80,
            rows: 24,
            last_sent_size: (0, 0),
            state: "creating".to_string(),
            exit_code: None,
            error: None,
            controller_id: None,
            attachment_id,
            vt: Arc::new(Mutex::new(VtInner::new(80, 24))),
            selection: None,
            dragging: false,
            drag_anchor: None,
            find_open: false,
            find_edit: TextEdit::default(),
            find_last_query: String::new(),
            find_matches: Vec::new(),
            find_idx: 0,
            ime_preedit: None,
            renaming: false,
            rename_edit: TextEdit::default(),
            shell_menu_open: false,
            last_scale: 1.0,
            pane_width: 0.0,
            pane_height: 0.0,
            last_sequence: 0,
        }
    }

    pub(crate) fn apply_info(&mut self, info: &TerminalInfo) {
        if !info.title.trim().is_empty() && !self.renaming {
            let t = info.title.trim();
            self.title = if t.ends_with(".exe") && (t.contains('\\') || t.contains('/')) {
                t.rsplit(['\\', '/']).next().unwrap_or(t).to_string()
            } else {
                t.to_string()
            };
        }
        if !info.shell.name.is_empty() {
            self.shell = Some(info.shell.clone());
        }
        if !info.cwd.is_empty() {
            self.cwd = info.cwd.clone();
        }
        let was_writable = self.is_writable();
        self.state = info.state.clone();
        self.exit_code = info.exit_code;
        self.error = info.error.clone();
        self.controller_id = info.controller_id.clone();
        let cols = info.cols.max(20);
        let rows = info.rows.max(5);
        // 仅非控制方跟随远端窗口尺寸；控制方本地测量是权威源，防止延迟回声抽搐。
        if !self.is_writable() && (cols, rows) != (self.cols, self.rows) {
            self.resize_local(cols, rows);
        }
        if !was_writable && self.is_writable() {
            self.last_sent_size = (0, 0);
        }
    }

    pub(crate) fn resize_local(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(10);
        let rows = rows.max(2);
        self.cols = cols;
        self.rows = rows;
        if let Ok(mut guard) = self.vt.lock()
            && let (Some(r), Some(c)) = (NonZeroU16::new(rows), NonZeroU16::new(cols))
        {
            guard.parser.set_size(r, c);
        }
    }

    pub(crate) fn append_output(&mut self, chunk: &str) {
        if let Ok(mut guard) = self.vt.lock() {
            guard.parser.process(chunk.as_bytes());
            if let Ok(mut slot) = guard.title_slot.lock() {
                let _ = slot.take();
            }
        }
        if self.find_open && !self.find_edit.text.trim().is_empty() {
            self.recompute_find_matches();
        }
    }

    pub(crate) fn set_screen(&mut self, screen: &str) {
        let normalized;
        let bytes = if !screen.contains('\r') && screen.contains('\n') {
            normalized = screen.replace('\n', "\r\n");
            normalized.as_bytes()
        } else {
            screen.as_bytes()
        };
        let mut inner = VtInner::new(self.cols, self.rows);
        inner.parser.process(bytes);
        if let Ok(mut slot) = inner.title_slot.lock() {
            let _ = slot.take();
        }
        self.vt = Arc::new(Mutex::new(inner));
        self.selection = None;
        if self.find_open && !self.find_edit.text.trim().is_empty() {
            self.recompute_find_matches();
        }
    }

    pub(crate) fn take_pending_osc52(&mut self) -> Option<String> {
        self.vt
            .lock()
            .ok()
            .and_then(|g| g.clip_slot.lock().ok().and_then(|mut s| s.take()))
    }

    pub(crate) fn is_writable(&self) -> bool {
        self.state == "running" && self.controller_id.as_deref() == Some(self.attachment_id.as_str())
    }

    pub(crate) fn is_readonly(&self) -> bool {
        self.state == "running"
            && self
                .controller_id
                .as_deref()
                .is_some_and(|cid| !cid.is_empty() && cid != self.attachment_id)
    }

    pub(crate) fn scrollback_delta(&mut self, delta_lines: isize) {
        if let Ok(mut guard) = self.vt.lock() {
            let screen = guard.parser.screen_mut();
            let cur = screen.scrollback();
            let max_sb = screen.scrollback_len();
            let next = if delta_lines < 0 {
                cur.saturating_add((-delta_lines) as usize).min(max_sb)
            } else {
                cur.saturating_sub(delta_lines as usize)
            };
            screen.set_scrollback(next);
        }
    }

    pub(crate) fn scroll_to_bottom(&mut self) {
        if let Ok(mut guard) = self.vt.lock() {
            guard.parser.screen_mut().set_scrollback(0);
        }
    }

    pub(crate) fn sync_find_query(&mut self) {
        if self.find_last_query != self.find_edit.text {
            self.find_last_query = self.find_edit.text.clone();
            self.find_idx = 0;
            self.recompute_find_matches();
            if !self.find_matches.is_empty() {
                self.jump_to_find_match(0);
            }
        }
    }

    pub(crate) fn recompute_find_matches(&mut self) {
        self.find_matches.clear();
        let needle = self.find_edit.text.trim().to_lowercase();
        if needle.is_empty() {
            self.find_idx = 0;
            return;
        }
        if let Ok(mut guard) = self.vt.lock() {
            let orig_sb = guard.parser.screen().scrollback();
            let sb_len = guard.parser.screen().scrollback_len();
            let (rows, cols) = {
                let sz = guard.parser.screen().size();
                (sz.0.get(), sz.1.get())
            };
            // 遍历完整缓冲区（scrollback_len + visible rows）
            guard.parser.screen_mut().set_scrollback(sb_len);
            let total_rows = sb_len + rows as usize;
            let mut abs_r = 0usize;
            while abs_r < total_rows {
                let offset = sb_len.saturating_sub(abs_r).min(sb_len);
                let vis_r = if abs_r < sb_len {
                    0
                } else {
                    (abs_r - sb_len) as u16
                };
                if abs_r <= sb_len {
                    guard.parser.screen_mut().set_scrollback(offset);
                }
                let mut line = String::new();
                let mut col_map: Vec<u16> = Vec::new();
                for c in 0..cols {
                    if let Some(cell) = guard.parser.screen().cell(vis_r, c) {
                        if cell.is_wide_continuation() {
                            continue;
                        }
                        let txt = if cell.has_contents() {
                            cell.contents()
                        } else {
                            " "
                        };
                        let w = if cell.is_wide() { 2 } else { 1 };
                        for _ in txt.chars() {
                            col_map.push(c);
                        }
                        line.push_str(txt);
                        let _ = w;
                    }
                }
                let lower = line.to_lowercase();
                let mut start = 0usize;
                while let Some(pos) = lower[start..].find(&needle) {
                    let byte_idx = start + pos;
                    let ch_idx = lower[..byte_idx].chars().count();
                    let n_chars = needle.chars().count().max(1);
                    let c0 = col_map.get(ch_idx).copied().unwrap_or(0);
                    let c1 = col_map
                        .get((ch_idx + n_chars).saturating_sub(1))
                        .copied()
                        .unwrap_or(c0);
                    self.find_matches.push((abs_r, c0, c1));
                    start = byte_idx + needle.len().max(1);
                }
                abs_r += 1;
            }
            guard.parser.screen_mut().set_scrollback(orig_sb);
        }
        if self.find_matches.is_empty() {
            self.find_idx = 0;
        } else if self.find_idx >= self.find_matches.len() {
            self.find_idx = self.find_matches.len() - 1;
        }
    }

    pub(crate) fn jump_to_find_match(&mut self, idx: usize) {
        if self.find_matches.is_empty() {
            return;
        }
        self.find_idx = idx % self.find_matches.len();
        let (abs_r, _, _) = self.find_matches[self.find_idx];
        if let Ok(mut guard) = self.vt.lock() {
            let screen = guard.parser.screen_mut();
            let sb_len = screen.scrollback_len();
            let (rows, _) = screen.size();
            let rows_u = rows.get() as usize;
            // 目标：令 abs_r 尽量处于可视窗口中央
            let desired_top = abs_r.saturating_sub(rows_u / 2);
            let target_sb = sb_len.saturating_sub(desired_top).min(sb_len);
            screen.set_scrollback(target_sb);
        }
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let Ok(mut guard) = self.vt.lock() else {
            return None;
        };
        let orig_sb = guard.parser.screen().scrollback();
        let sb_len = guard.parser.screen().scrollback_len();
        let (rows, cols) = {
            let sz = guard.parser.screen().size();
            (sz.0.get(), sz.1.get())
        };
        let mut out = Vec::new();
        for abs_r in start.abs_row..=end.abs_row {
            let (sb_off, vis_r) = if abs_r < sb_len {
                (sb_len - abs_r, 0u16)
            } else {
                (0usize, (abs_r - sb_len) as u16)
            };
            if vis_r >= rows {
                continue;
            }
            guard.parser.screen_mut().set_scrollback(sb_off);
            let c0 = if abs_r == start.abs_row { start.col } else { 0 };
            let c1 = if abs_r == end.abs_row {
                end.col.min(cols.saturating_sub(1))
            } else {
                cols.saturating_sub(1)
            };
            let mut row_txt = String::new();
            for c in c0..=c1 {
                if let Some(cell) = guard.parser.screen().cell(vis_r, c) {
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    if cell.has_contents() {
                        row_txt.push_str(cell.contents());
                    } else {
                        row_txt.push(' ');
                    }
                }
            }
            out.push(row_txt.trim_end_matches(' ').to_string());
        }
        guard.parser.screen_mut().set_scrollback(orig_sb);
        let joined = out.join("\n");
        if joined.is_empty() { None } else { Some(joined) }
    }

    pub(crate) fn all_text(&self) -> String {
        let Ok(mut guard) = self.vt.lock() else {
            return String::new();
        };
        let orig_sb = guard.parser.screen().scrollback();
        let sb_len = guard.parser.screen().scrollback_len();
        let (rows, cols) = {
            let sz = guard.parser.screen().size();
            (sz.0.get(), sz.1.get())
        };
        let mut lines = Vec::new();
        for abs_r in 0..(sb_len + rows as usize) {
            let (sb_off, vis_r) = if abs_r < sb_len {
                (sb_len - abs_r, 0u16)
            } else {
                (0usize, (abs_r - sb_len) as u16)
            };
            guard.parser.screen_mut().set_scrollback(sb_off);
            let mut row_txt = String::new();
            for c in 0..cols {
                if let Some(cell) = guard.parser.screen().cell(vis_r, c) {
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    if cell.has_contents() {
                        row_txt.push_str(cell.contents());
                    } else {
                        row_txt.push(' ');
                    }
                }
            }
            lines.push(row_txt.trim_end_matches(' ').to_string());
        }
        guard.parser.screen_mut().set_scrollback(orig_sb);
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }

    pub(crate) fn word_selection_at(&self, pt: SelPoint) -> Option<(SelPoint, SelPoint)> {
        let Ok(mut guard) = self.vt.lock() else {
            return None;
        };
        let orig_sb = guard.parser.screen().scrollback();
        let sb_len = guard.parser.screen().scrollback_len();
        let (rows, cols) = {
            let sz = guard.parser.screen().size();
            (sz.0.get(), sz.1.get())
        };
        let (sb_off, vis_r) = if pt.abs_row < sb_len {
            (sb_len - pt.abs_row, 0u16)
        } else {
            (0usize, (pt.abs_row - sb_len) as u16)
        };
        if vis_r >= rows || cols == 0 {
            return None;
        }
        guard.parser.screen_mut().set_scrollback(sb_off);
        let mut cell_chars: Vec<(u16, u16, bool)> = vec![(0, 1, false); cols as usize];
        let is_word_ch = |s: &str| -> bool {
            let Some(ch) = s.chars().next() else { return false };
            ch.is_alphanumeric() || ch == '_' || ch == '-' || ch == '.' || ch == '/' || !ch.is_ascii()
        };
        for c in 0..cols {
            if let Some(cell) = guard.parser.screen().cell(vis_r, c) {
                if cell.is_wide_continuation() {
                    if c > 0 {
                        let prev = cell_chars[(c - 1) as usize];
                        cell_chars[c as usize] = prev;
                    }
                    continue;
                }
                let w = if cell.is_wide() { 2 } else { 1 };
                let word = cell.has_contents() && is_word_ch(cell.contents());
                cell_chars[c as usize] = (c, w, word);
            }
        }
        guard.parser.screen_mut().set_scrollback(orig_sb);
        let idx = (pt.col as usize).min(cols as usize - 1);
        let (anchor_c, anchor_w, target_word) = cell_chars[idx];
        if !target_word {
            return Some((
                SelPoint { abs_row: pt.abs_row, col: anchor_c },
                SelPoint { abs_row: pt.abs_row, col: (anchor_c + anchor_w - 1).min(cols - 1) },
            ));
        }
        let mut start_c = anchor_c;
        while start_c > 0 && cell_chars[(start_c - 1) as usize].2 {
            start_c = cell_chars[(start_c - 1) as usize].0;
        }
        let mut end_c = (anchor_c + anchor_w - 1).min(cols - 1);
        while end_c + 1 < cols && cell_chars[(end_c + 1) as usize].2 {
            let (base, w, _) = cell_chars[(end_c + 1) as usize];
            end_c = (base + w - 1).min(cols - 1);
        }
        Some((
            SelPoint { abs_row: pt.abs_row, col: start_c },
            SelPoint { abs_row: pt.abs_row, col: end_c },
        ))
    }
}

fn term_style(size: f32) -> TextStyle {
    let mut st = mono_style(size, (size * 1.38).round());
    st.features = "'calt' 0, 'liga' 0";
    st
}

fn measure_cell(size: f32, scale: f32) -> (f32, f32, TextStyle) {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let mut st = term_style(size);
    let mut st0 = st;
    st0.tracking = 0.0;
    let adv = rune::text::advance("MMMMMMMMMM", st0) / 10.0;
    let adv = if adv > 1.0 { adv } else { (size * 0.6).max(6.0) };
    let cw = (adv * scale).round().max(1.0) / scale;
    let ch = st.line_height.max(size.ceil() + 3.0);
    st.tracking = cw - adv;
    st.line_height = ch;
    (cw, ch, st)
}

fn rgb_u8(r: u8, g: u8, b: u8) -> Color {
    hexrgb(((r as u32) << 16) | ((g as u32) << 8) | (b as u32), 1.0)
}

fn vt_color_to_rune(c: vt100::Color, fallback: Color, dark: bool) -> Color {
    match c {
        vt100::Color::Default => fallback,
        vt100::Color::Rgb(r, g, b) => rgb_u8(r, g, b),
        vt100::Color::Idx(idx) => xterm_256_color(idx, dark),
    }
}

fn xterm_256_color(idx: u8, dark: bool) -> Color {
    match idx {
        0 => hexrgb(if dark { 0x1C1E26 } else { 0x0F1115 }, 1.0),
        1 => hexrgb(if dark { 0xE06C75 } else { 0xC81E1E }, 1.0),
        2 => hexrgb(if dark { 0x7EC699 } else { 0x15803D }, 1.0),
        3 => hexrgb(if dark { 0xE5C07B } else { 0xB45309 }, 1.0),
        4 => hexrgb(if dark { 0x61AFEF } else { 0x1D4ED8 }, 1.0),
        5 => hexrgb(if dark { 0xC678DD } else { 0x7E22CE }, 1.0),
        6 => hexrgb(if dark { 0x56B6C2 } else { 0x0E7490 }, 1.0),
        7 => hexrgb(if dark { 0xABB2BF } else { 0x475569 }, 1.0),
        8 => hexrgb(if dark { 0x5C6370 } else { 0x64748B }, 1.0),
        9 => hexrgb(if dark { 0xF97583 } else { 0xDC2626 }, 1.0),
        10 => hexrgb(if dark { 0x85E89D } else { 0x16A34A }, 1.0),
        11 => hexrgb(if dark { 0xFFAB70 } else { 0xC2410C }, 1.0),
        12 => hexrgb(if dark { 0x79B8FF } else { 0x2563EB }, 1.0),
        13 => hexrgb(if dark { 0xB392F0 } else { 0x9333EA }, 1.0),
        14 => hexrgb(if dark { 0x76E4F7 } else { 0x0891B2 }, 1.0),
        15 => hexrgb(0xFFFFFF, 1.0),
        16..=231 => {
            let n = idx - 16;
            let ri = n / 36;
            let gi = (n / 6) % 6;
            let bi = n % 6;
            let lut = |i: u8| if i == 0 { 0u8 } else { 55 + 40 * i };
            rgb_u8(lut(ri), lut(gi), lut(bi))
        }
        232..=255 => {
            let v = 8 + (idx - 232) * 10;
            rgb_u8(v, v, v)
        }
    }
}

fn ensure_min_contrast(fg: Color, bg: Color) -> Color {
    let lum = |c: Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    let l_fg = lum(fg);
    let l_bg = lum(bg);
    let ratio = (l_fg.max(l_bg) + 0.05) / (l_fg.min(l_bg) + 0.05);
    if ratio >= 4.5 {
        return fg;
    }
    let dark_target = hexrgb(0x0F1115, 1.0);
    let light_target = hexrgb(0xFFFFFF, 1.0);
    let end = if l_bg > 0.179 { dark_target } else { light_target };
    let l_end = lum(end);
    let target_l = if l_bg > 0.179 {
        ((l_bg + 0.05) / 4.5 - 0.05).max(l_end)
    } else {
        (4.5 * (l_bg + 0.05) - 0.05).min(l_end)
    };
    let denom = l_end - l_fg;
    let t = if denom.abs() < 1e-4 {
        1.0
    } else {
        ((target_l - l_fg) / denom).clamp(0.0, 1.0)
    };
    Color {
        r: fg.r + (end.r - fg.r) * t,
        g: fg.g + (end.g - fg.g) * t,
        b: fg.b + (end.b - fg.b) * t,
        a: fg.a,
    }
}

fn is_grid_safe_monospaced(s: &str) -> bool {
    let mut it = s.chars();
    let Some(ch) = it.next() else { return false };
    if it.next().is_some() {
        return false;
    }
    ch.is_ascii_graphic() || ch == ' ' || ('\u{00A0}'..='\u{024F}').contains(&ch)
}

fn build_grid_rows(
    term: &TerminalTabState,
    base_style: TextStyle,
    cell_w: f32,
    cell_h: f32,
    scale: f32,
    dark: bool,
    default_fg: Color,
    default_bg: Color,
    sel_bg: Color,
    find_bg: Color,
    find_cur_bg: Color,
) -> (Vec<std::rc::Rc<GridRow>>, u16, u16, bool, (u16, u16), usize, usize) {
    let Ok(guard) = term.vt.lock() else {
        return (Vec::new(), term.cols, term.rows, true, (0, 0), 0, 0);
    };
    let screen = guard.parser.screen();
    let (r_nz, c_nz) = screen.size();
    let rows = r_nz.get();
    let cols = c_nz.get();
    let sb_len = screen.scrollback_len();
    let sb_off = screen.scrollback();
    let abs_top = sb_len.saturating_sub(sb_off);
    let hide_cur = screen.hide_cursor() || sb_off > 0;
    let cur_pos = screen.cursor_position();

    let sel_norm = term.selection.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
    let mut out = Vec::with_capacity(rows as usize);

    for r in 0..rows {
        let abs_r = abs_top + r as usize;
        let mut shape = Shape::new();
        let mut line_text = String::with_capacity(cols as usize);
        let mut line_spans: Vec<Span> = Vec::new();
        let mut pinned: Vec<(u16, u16, String, TextStyle, Color)> = Vec::new();
        let mut bg_runs: Vec<(u16, u16, Color)> = Vec::new();

        for c in 0..cols {
            let Some(cell) = screen.cell(r, c) else {
                line_text.push(' ');
                continue;
            };
            if cell.is_wide_continuation() {
                line_text.push(' ');
                continue;
            }
            let width = if cell.is_wide() { 2u16 } else { 1u16 };
            let mut fg = vt_color_to_rune(cell.fgcolor(), default_fg, dark);
            let mut bg = match cell.bgcolor() {
                vt100::Color::Default => None,
                other => Some(vt_color_to_rune(other, default_bg, dark)),
            };
            if cell.inverse() {
                let old_fg = fg;
                fg = bg.unwrap_or(default_bg);
                bg = Some(old_fg);
            }
            if cell.dim() {
                fg = fg.alpha(0.55);
            }
            let eff_bg = bg.unwrap_or(default_bg);
            fg = ensure_min_contrast(fg, eff_bg);
            if let Some(bgc) = bg {
                let end_c = (c + width).min(cols);
                if let Some(last) = bg_runs.last_mut()
                    && last.1 == c
                    && last.2 == bgc
                {
                    last.1 = end_c;
                } else {
                    bg_runs.push((c, end_c, bgc));
                }
            }

            let raw_txt = if cell.has_contents() {
                cell.contents()
            } else {
                " "
            };
            if cell.underline() {
                shape = draw_special_underline(
                    shape,
                    UnderlineKind::Single,
                    f32::from(c) * cell_w,
                    f32::from(width) * cell_w,
                    cell_h,
                    fg,
                );
                let uy = (cell_h - 1.5).max(1.0);
                shape = shape.line(
                    [f32::from(c) * cell_w, uy],
                    [f32::from(c + width) * cell_w, uy],
                    1.0,
                    LineCap::Butt,
                    fg,
                );
            }

            let mut single_ch = None;
            {
                let mut chs = raw_txt.chars();
                if let Some(ch) = chs.next()
                    && chs.next().is_none()
                {
                    single_ch = Some(ch);
                }
            }
            if let Some(ch) = single_ch
                && draw_cell_art(&mut shape, ch, f32::from(c) * cell_w, cell_w, cell_h, scale, fg)
            {
                line_text.push(' ');
                continue;
            }

            if width != 1 || !is_grid_safe_monospaced(raw_txt) {
                line_text.push(' ');
                if !raw_txt.is_empty() && raw_txt != " " {
                    let mut cst = base_style;
                    if cell.bold() {
                        cst.weight = 700.0;
                    }
                    if cell.italic() {
                        cst.italic = true;
                    }
                    pinned.push((c, width, raw_txt.to_string(), cst, fg));
                }
                continue;
            }

            let bs = line_text.len();
            line_text.push_str(raw_txt);
            let be = line_text.len();
            let weight = cell.bold().then_some(700.0);
            let italic = cell.italic();
            if let Some(last) = line_spans.last_mut()
                && last.end as usize == bs
                && last.color == Some(fg)
                && last.weight == weight
                && last.italic == italic
            {
                last.end = be as u32;
            } else {
                let mut sp = Span::new(bs, be).color(fg);
                sp.weight = weight;
                sp.italic = italic;
                line_spans.push(sp);
            }
        }

        let trimmed_len = line_text.trim_end_matches(' ').len();
        line_text.truncate(trimmed_len);
        line_spans.retain_mut(|sp| {
            if sp.start as usize >= trimmed_len {
                return false;
            }
            sp.end = sp.end.min(trimmed_len as u32);
            sp.end > sp.start
        });

        let mut grow = GridRow::new(line_text, line_spans, base_style).wraps(screen.row_wrapped(r));
        for (c0, c1, col) in bg_runs {
            grow = grow.fill(c0, c1, col);
        }
        // 查找高亮（宽字符末尾需多占 1 continuation 格）
        if term.find_open {
            for (mi, &(mr, mc0, mc1)) in term.find_matches.iter().enumerate() {
                if mr == abs_r {
                    let fill_c = if mi == term.find_idx {
                        find_cur_bg
                    } else {
                        find_bg
                    };
                    let span_w = if screen.cell(r, mc1).is_some_and(|c| c.is_wide()) { 2 } else { 1 };
                    grow = grow.fill(mc0, (mc1 + span_w).min(cols), fill_c);
                }
            }
        }
        // 选区高亮
        if let Some((sa, sb)) = sel_norm
            && abs_r >= sa.abs_row
            && abs_r <= sb.abs_row
        {
            let sc0 = if abs_r == sa.abs_row { sa.col } else { 0 };
            let sc1 = if abs_r == sb.abs_row {
                (sb.col + 1).min(cols)
            } else {
                cols
            };
            if sc1 > sc0 {
                grow = grow.fill(sc0, sc1, sel_bg);
            }
        }
        for (c, w, txt, cst, fg) in pinned {
            grow = grow.cell(c, w, txt, cst, fg);
        }
        grow = grow.shape(shape);
        out.push(std::rc::Rc::new(grow));
    }

    (out, cols, rows, hide_cur, cur_pos, sb_len, sb_off)
}

fn parse_grid_key(key: &str) -> Option<(usize, usize)> {
    let rest = key.strip_prefix("term-grid-")?;
    let (a, b) = rest.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

pub(crate) fn handle_app_ime(s: &mut State, ime: &Ime, tx: &mut Tx) -> bool {
    let Some((pane_idx, tab_idx)) = tx.focused().and_then(parse_grid_key) else {
        return false;
    };
    let Some(sid) = s.selected.clone() else {
        return false;
    };
    let Some(term) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else {
        return false;
    };
    match ime {
        Ime::Preedit(text, _, _) => {
            let next = (!text.is_empty()).then(|| text.clone());
            let changed = term.ime_preedit != next;
            term.ime_preedit = next;
            changed || !text.is_empty()
        }
        Ime::Commit(text) => {
            term.ime_preedit = None;
            if text.is_empty() || !term.is_writable() {
                return false;
            }
            term.selection = None;
            term.scroll_to_bottom();
            let bracketed = term
                .vt
                .lock()
                .ok()
                .is_some_and(|g| g.parser.screen().bracketed_paste());
            let data = if bracketed && text.contains(['\n', '\r']) {
                format!("\x1b[200~{text}\x1b[201~")
            } else {
                text.clone()
            };
            let tid = term.id.clone();
            let aid = term.attachment_id.clone();
            s.send(Cmd::TerminalWrite {
                session_id: sid,
                id: tid,
                attachment_id: aid,
                data,
            });
            true
        }
        Ime::Disabled => {
            term.ime_preedit = None;
            false
        }
        _ => false,
    }
}

fn encode_terminal_key(ev: &KeyEvent, app_cursor: bool) -> Option<String> {
    let m = ev.mods;
    // AltGr / layout text
    if let Key::Text(txt) = &ev.key {
        let layout_char = m.ctrl && m.alt && !txt.is_empty() && !txt.chars().any(char::is_control);
        if layout_char {
            return Some(txt.clone());
        }
        if m.ctrl && !m.alt && !m.cmd {
            let ch = txt.chars().next()?;
            return ctrl_byte_seq(ch);
        }
        if m.alt && !m.ctrl && !m.cmd {
            return Some(format!("\x1b{txt}"));
        }
        if !m.ctrl && !m.cmd {
            return Some(txt.clone());
        }
        return None;
    }

    if let Key::Command(ch) = ev.key {
        if m.ctrl && !m.alt {
            return ctrl_byte_seq(ch);
        }
        if m.alt && !m.ctrl {
            return Some(format!("\x1b{ch}"));
        }
        return None;
    }

    match ev.key {
        Key::Enter => {
            if m.shift && !m.ctrl && !m.alt {
                Some("\x1b\r".to_string())
            } else {
                Some("\r".to_string())
            }
        }
        Key::Backspace => {
            if m.alt {
                Some("\x1b\x7f".to_string())
            } else {
                Some("\x7f".to_string())
            }
        }
        Key::Tab => {
            if m.shift {
                Some("\x1b[Z".to_string())
            } else {
                Some("\t".to_string())
            }
        }
        Key::Escape => Some("\x1b".to_string()),
        Key::Up => Some(if app_cursor { "\x1bOA" } else { "\x1b[A" }.to_string()),
        Key::Down => Some(if app_cursor { "\x1bOB" } else { "\x1b[B" }.to_string()),
        Key::Right => Some(if app_cursor { "\x1bOC" } else { "\x1b[C" }.to_string()),
        Key::Left => Some(if app_cursor { "\x1bOD" } else { "\x1b[D" }.to_string()),
        Key::Home => Some(if app_cursor { "\x1bOH" } else { "\x1b[H" }.to_string()),
        Key::End => Some(if app_cursor { "\x1bOF" } else { "\x1b[F" }.to_string()),
        Key::Insert => Some("\x1b[2~".to_string()),
        Key::Delete => Some("\x1b[3~".to_string()),
        Key::PageUp => Some("\x1b[5~".to_string()),
        Key::PageDown => Some("\x1b[6~".to_string()),
        Key::Function(n) => Some(
            match n {
                1 => "\x1bOP",
                2 => "\x1bOQ",
                3 => "\x1bOR",
                4 => "\x1bOS",
                5 => "\x1b[15~",
                6 => "\x1b[17~",
                7 => "\x1b[18~",
                8 => "\x1b[19~",
                9 => "\x1b[20~",
                10 => "\x1b[21~",
                11 => "\x1b[23~",
                12 => "\x1b[24~",
                _ => return None,
            }
            .to_string(),
        ),
        _ => None,
    }
}

fn ctrl_byte_seq(ch: char) -> Option<String> {
    let lc = ch.to_ascii_lowercase();
    let byte = match lc {
        'a'..='z' => (lc as u8) - b'a' + 1,
        '[' => 0x1b,
        '\\' => 0x1c,
        ']' => 0x1d,
        '^' | '6' => 0x1e,
        '_' => 0x1f,
        ' ' | '2' => 0x00,
        _ => return None,
    };
    Some(String::from(byte as char))
}

fn paste_text_into_terminal(s: &mut State, pane_idx: usize, tab_idx: usize, text: String) {
    if text.is_empty() {
        return;
    }
    let Some(sid) = s.selected.clone() else { return };
    let Some(term) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else { return };
    if term.is_readonly() || term.state != "running" {
        return;
    }
    term.selection = None;
    term.scroll_to_bottom();
    let bracketed = term
        .vt
        .lock()
        .ok()
        .is_some_and(|g| g.parser.screen().bracketed_paste());
    let data = if bracketed {
        format!("\x1b[200~{text}\x1b[201~")
    } else {
        text
    };
    let tid = term.id.clone();
    let aid = term.attachment_id.clone();
    s.send(Cmd::TerminalWrite {
        session_id: sid,
        id: tid,
        attachment_id: aid,
        data,
    });
}

fn handle_terminal_key(
    s: &mut State,
    pane_idx: usize,
    tab_idx: usize,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    let Some(sid) = s.selected.clone() else { return false };
    let mods: Mods = ev.mods;

    // Ctrl+F 打开终端内查找
    if mods.ctrl && !mods.alt && ev.is_command('f') {
        if let Some(term) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
            term.find_open = !term.find_open;
            if term.find_open {
                tx.focus(&format!("term-find-input-{pane_idx}-{tab_idx}"), true);
            } else {
                tx.focus(&format!("term-grid-{pane_idx}-{tab_idx}"), false);
            }
            return true;
        }
    }

    // 复制选区 (Ctrl+Shift+C，或有选区时 Ctrl+C)
    let copy_chord = (mods.ctrl && mods.shift && ev.is_command('c'))
        || (mods.ctrl && !mods.shift && !mods.alt && ev.is_command('c'));
    if copy_chord {
        if let Some(term) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx)
            && let Some(sel) = term.selected_text()
        {
            tx.copy(sel);
            term.selection = None;
            return true;
        }
        if mods.shift {
            return true;
        }
    }

    // 粘贴 (Ctrl+Shift+V 或 Ctrl+V)
    if mods.ctrl && !mods.alt && ev.is_command('v') {
        tx.read_clipboard(move |st: &mut State, content, _| {
            paste_text_into_terminal(st, pane_idx, tab_idx, content.text().to_string());
        });
        return true;
    }

    // Shift + PageUp/PageDown/Home/End 翻阅回滚缓冲区
    if mods.shift && !mods.ctrl && !mods.alt {
        let Some(term) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else {
            return false;
        };
        let page = term.rows.saturating_sub(2).max(1) as isize;
        match ev.key {
            Key::PageUp => {
                term.scrollback_delta(-page);
                return true;
            }
            Key::PageDown => {
                term.scrollback_delta(page);
                return true;
            }
            Key::Home => {
                let sb_len = term
                    .vt
                    .lock()
                    .ok()
                    .map_or(0, |g| g.parser.screen().scrollback_len());
                term.scrollback_delta(-(sb_len as isize));
                return true;
            }
            Key::End => {
                term.scroll_to_bottom();
                return true;
            }
            _ => {}
        }
    }

    // 仅保留面板切换/设置全局快捷键（Ctrl+` / Ctrl+,），其余 Ctrl+B/K/N/T/W/P 放行进 PTY（bash/vim/tmux）
    if mods.ctrl && !mods.shift && !mods.alt && matches!(ev.key, Key::Command('`' | ',')) {
        return false;
    }
    if mods.ctrl && mods.alt {
        return false;
    }

    let Some(term) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else {
        return false;
    };
    if !term.is_writable() {
        return false;
    }
    let app_cursor = term
        .vt
        .lock()
        .ok()
        .is_some_and(|g| g.parser.screen().application_cursor());
    let Some(payload) = encode_terminal_key(ev, app_cursor) else {
        return false;
    };
    term.selection = None;
    term.scroll_to_bottom();
    let tid = term.id.clone();
    let aid = term.attachment_id.clone();
    s.send(Cmd::TerminalWrite {
        session_id: sid,
        id: tid,
        attachment_id: aid,
        data: payload,
    });
    true
}

fn pointer_to_sel(
    term: &TerminalTabState,
    lx: f32,
    ly: f32,
    cell_w: f32,
    cell_h: f32,
) -> Option<SelPoint> {
    let guard = term.vt.lock().ok()?;
    let screen = guard.parser.screen();
    let (r_nz, c_nz) = screen.size();
    let max_c = c_nz.get().saturating_sub(1);
    let max_r = r_nz.get().saturating_sub(1);
    let col = ((lx.max(0.0) / cell_w).floor() as u16).min(max_c);
    let vis_r = ((ly.max(0.0) / cell_h).floor() as u16).min(max_r);
    let abs_top = screen.scrollback_len().saturating_sub(screen.scrollback());
    Some(SelPoint {
        abs_row: abs_top + vis_r as usize,
        col,
    })
}

fn commit_terminal_rename(s: &mut State, pane_idx: usize, tab_idx: usize) {
    let Some(sid) = s.selected.clone() else { return };
    let Some(term) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else { return };
    let next = term.rename_edit.text.trim().to_string();
    term.renaming = false;
    if !next.is_empty() && next != term.title {
        let tid = term.id.clone();
        term.title = next.clone();
        s.send(Cmd::TerminalRename { session_id: sid, id: tid, title: next });
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_terminal_drag(
    s: &mut State,
    pane_idx: usize,
    tab_idx: usize,
    grid_key: &str,
    d: &mut Drag,
    tx: &mut Tx,
    origin_x: f32,
    origin_y: f32,
    cell_w: f32,
    cell_h: f32,
) {
    tx.instant();
    tx.focus(grid_key, false);
    let Some(sid) = s.selected.clone() else { return };
    let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else { return };
    let lx = d.x - origin_x;
    let ly = d.y - origin_y;
    let Some(pt) = pointer_to_sel(t, lx, ly, cell_w, cell_h) else { return };
    if tx.button() != PointerButton::Primary {
        return;
    }
    match d.phase {
        Phase::Down => {
            t.dragging = true;
            t.drag_anchor = Some(pt);
            if d.clicks >= 3 {
                let max_c = t.cols.saturating_sub(1);
                t.selection = Some((
                    SelPoint { abs_row: pt.abs_row, col: 0 },
                    SelPoint { abs_row: pt.abs_row, col: max_c },
                ));
            } else if d.clicks == 2 {
                t.selection = t.word_selection_at(pt);
            } else {
                t.selection = None;
            }
        }
        Phase::Move => {
            if t.dragging
                && d.dx.hypot(d.dy) > 2.5
                && let Some(anchor) = t.drag_anchor
            {
                t.selection = Some((anchor, pt));
            }
        }
        Phase::Up => {
            t.dragging = false;
        }
    }
}

pub(crate) fn sync_terminal_resize(s: &mut State, sid: &str, pane_idx: usize, tab_idx: usize) {
    let (max_cols, max_rows) = s
        .right_dock
        .terminal_env(sid)
        .and_then(|(env_res, _, _)| env_res.as_ref().ok())
        .map(|env| (env.max_cols.max(20), env.max_rows.max(5)))
        .unwrap_or((240, 120));
    let req = s.right_dock.terminal_mut(sid, pane_idx, tab_idx).and_then(|t| {
        if t.pane_width <= 40.0 || t.pane_height <= 20.0 || !t.is_writable() {
            return None;
        }
        let scale = if t.last_scale > 0.0 { t.last_scale } else { 1.0 };
        let (cw, ch, _) = measure_cell(12.5, scale);
        let bw = (t.pane_width - PAD_X * 2.0).max(cw * 20.0);
        let bh = (t.pane_height - PAD_Y * 2.0).max(ch * 5.0);
        let fit_cols = ((bw / cw).floor() as u16).clamp(20, max_cols);
        let fit_rows = ((bh / ch).floor() as u16).clamp(5, max_rows);
        if t.last_sent_size != (fit_cols, fit_rows) {
            t.last_sent_size = (fit_cols, fit_rows);
            t.resize_local(fit_cols, fit_rows);
            Some((t.id.clone(), t.attachment_id.clone(), fit_cols, fit_rows))
        } else {
            None
        }
    });
    if let Some((tid, aid, fit_cols, fit_rows)) = req {
        s.send(Cmd::TerminalResize {
            session_id: sid.to_string(),
            id: tid,
            attachment_id: aid,
            cols: fit_cols,
            rows: fit_rows,
        });
    }
}

pub(crate) fn terminal_view(
    s: &State,
    pane_idx: usize,
    tab_idx: usize,
    term: &TerminalTabState,
    layers: &mut Vec<El>,
) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let sid = s.selected.clone().unwrap_or_default();
    let (shells, host_terminals) = s
        .right_dock
        .terminal_env(&sid)
        .map(|(_, sh, ts)| (sh.clone(), ts.clone()))
        .unwrap_or_else(|| (Vec::new(), Vec::new()));

    // 终端画布深/浅与官方 xterm 主题一致
    let term_bg = if s.dark { d.base } else { hexrgb(0xFFFFFF, 1.0) };
    let term_bar = if s.dark { d.layer_1 } else { hexrgb(0xF9FAFB, 1.0) };
    let term_fg = if s.dark { d.text } else { hexrgb(0x0F1115, 1.0) };
    let term_muted = if s.dark { hexrgb(0x959DAB, 1.0) } else { hexrgb(0x61666B, 1.0) };
    let term_border = d.border_l2;
    let term_hover = hexrgb(if s.dark { 0xFFFFFF } else { 0x000000 }, 0.08);
    let term_chip_bg = hexrgb(if s.dark { 0xFFFFFF } else { 0x000000 }, 0.07);
    let sel_bg = d.blue.alpha(if s.dark { 0.32 } else { 0.22 });
    let find_bg = hexrgb(0xE5C07B, 0.30);
    let find_cur_bg = hexrgb(0xE5C07B, 0.58);
    let compact_bar = term.pane_width > 0.0 && term.pane_width < 360.0;

    let en = crate::i18n::is_en(&s.locale);
    let (badge_txt, badge_fg, badge_bg) = match term.state.as_str() {
        "running" if term.is_readonly() => (if en { "Read-only" } else { "只读" }, d.warn_label, d.warn.alpha(0.18)),
        "running" => (if en { "Running" } else { "运行中" }, d.success, d.success.alpha(0.16)),
        "exited" => (if en { "Exited" } else { "已退出" }, term_muted, term_chip_bg),
        "failed" => (if en { "Error" } else { "错误" }, d.error, d.error.alpha(0.18)),
        "disconnected" => (if en { "Disconnected" } else { "已断开" }, d.error, d.error.alpha(0.18)),
        _ => (if en { "Starting" } else { "启动中" }, term_muted, term_chip_bg),
    };

    let mut header = row()
        .w_full()
        .min_h(34.0)
        .px(10.0)
        .py(4.0)
        .gap(6.0)
        .center_y()
        .fill(term_bar)
        .border_sides([0.0, 0.0, 0.8, 0.0], term_border)
        .child(icon(&icons::TERMINAL, 13.0).color(term_muted));

    if term.renaming {
        header = header.child(
            row()
                .w(150.0)
                .shrink()
                .min_w(60.0)
                .h(24.0)
                .px(6.0)
                .radius(5.0)
                .center_y()
                .fill(if s.dark { hexrgb(0x000000, 0.3) } else { d.base })
                .border(0.8, d.blue)
                .child(
                    text_input(&term.rename_edit, type_xxs12(500.0))
                        .key(format!("term-rename-input-{pane_idx}-{tab_idx}"))
                        .label(if en { "Terminal name" } else { "终端名称" })
                        .single_line()
                        .color(term_fg)
                        .w_full()
                        .on_edit(move |s: &mut State| {
                            let sid = s.selected.clone().unwrap_or_default();
                            match s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                                Some(t) => &mut t.rename_edit,
                                None => &mut s.orphan_edit,
                            }
                        })
                        .on_input_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                            if matches!(ev.key, Key::Escape) {
                                let sid = s.selected.clone().unwrap_or_default();
                                if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                                    t.renaming = false;
                                }
                                tx.focus(&format!("term-grid-{pane_idx}-{tab_idx}"), false);
                                return true;
                            }
                            false
                        })
                        .on_submit(move |s: &mut State, tx| {
                            commit_terminal_rename(s, pane_idx, tab_idx);
                            tx.focus(&format!("term-grid-{pane_idx}-{tab_idx}"), false);
                        }),
                ),
        );
    } else {
        let title_label = if term.title.trim().is_empty() || term.title == "终端" {
            if en { "Terminal".to_string() } else { "终端".to_string() }
        } else {
            term.title.clone()
        };
        header = header.child(
            row()
                .key(format!("term-title-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Rename terminal" } else { "重命名终端" })
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .gap(4.0)
                .radius(5.0)
                .shrink()
                .min_w(0.0)
                .center_y()
                .hover_fill(term_hover)
                .child(text(title_label).font(type_xxs12(500.0)).color(term_fg).truncate().min_w(0.0))
                .child(icon(&icons::EDIT, 11.0).color(term_muted))
                .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                    let Some(sid) = s.selected.clone() else { return };
                    if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                        t.renaming = true;
                        t.rename_edit = text_edit_from(&t.title);
                        tx.focus(&format!("term-rename-input-{pane_idx}-{tab_idx}"), true);
                    }
                }),
        );
    }

    if !term.cwd.is_empty() && !compact_bar {
        let short_cwd = term
            .cwd
            .rsplit(['/', '\\'])
            .find(|s| !s.is_empty())
            .unwrap_or(&term.cwd)
            .to_string();
        header = header.child(
            text(short_cwd)
                .font(type_t11(400.0))
                .color(term_muted)
                .truncate()
                .min_w(0.0),
        );
    }

    header = header
        .child(
            row()
                .h(20.0)
                .px(7.0)
                .radius(10.0)
                .center()
                .fill(badge_bg)
                .child(text(badge_txt).font(type_t11(500.0)).color(badge_fg)),
        )
        .child(spacer());

    // "+ 新建 / 恢复" Popover：含可恢复终端（terminal/list）+ 可用 Shell
    let en = crate::i18n::is_en(&s.locale);
    let mut new_btn = row()
        .key(format!("term-new-{pane_idx}-{tab_idx}"))
        .h(24.0)
        .px(if compact_bar { 6.0 } else { 7.0 })
        .gap(4.0)
        .radius(5.0)
        .center_y()
        .hover_fill(term_hover)
        .help(if en { "New or attach terminal" } else { "新建或恢复终端" })
        .child(icon(&icons::PLUS, 11.5).color(term_muted));
    if !compact_bar {
        new_btn = new_btn.child(text(if en { "New" } else { "新建" }).font(type_t11(500.0)).color(term_muted));
    }

    let mut pop_col = col().min_w(200.0).max_w(280.0).py(4.0).gap(2.0);
    let recoverable: Vec<TerminalInfo> = host_terminals
        .into_iter()
        .filter(|ht| ht.state == "running" && ht.id != term.id)
        .collect();
    if !recoverable.is_empty() {
        pop_col = pop_col.child(
            text(if en { "Attach running terminal" } else { "恢复运行中终端" })
                .font(type_t11(600.0))
                .color(d.tertiary)
                .px(10.0)
                .py(4.0),
        );
        for ht in recoverable {
            let ht_c = ht.clone();
            let lbl = if ht.title.trim().is_empty() {
                if en {
                    format!("Terminal {}", &ht.id[..ht.id.len().min(6)])
                } else {
                    format!("终端 {}", &ht.id[..ht.id.len().min(6)])
                }
            } else {
                ht.title.clone()
            };
            pop_col = pop_col.child(
                row()
                    .role("menuitem")
                    .label(if en { format!("Attach {lbl}") } else { format!("恢复 {lbl}") })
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
                        let sid_cur = s.selected.clone().unwrap_or_default();
                        if let Some(t) = s.right_dock.terminal_mut(&sid_cur, pane_idx, tab_idx) {
                            t.shell_menu_open = false;
                        }
                        s.attach_existing_terminal(ht_c.clone());
                    }),
            );
        }
        pop_col = pop_col.child(el().w_full().h(0.5).my(3.0).fill(d.border_l1));
    }
    if shells.is_empty() {
        let def_lbl = if en { "New default terminal" } else { "新建默认终端" };
        pop_col = pop_col.child(
            row()
                .role("menuitem")
                .label(def_lbl)
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .hover_fill(d.hover)
                .child(icon(&icons::TERMINAL, 12.0).color(d.secondary))
                .child(text(def_lbl).font(type_xxs12(400.0)).color(d.text))
                .on_press(move |s: &mut State| {
                    let sid_cur = s.selected.clone().unwrap_or_default();
                    if let Some(t) = s.right_dock.terminal_mut(&sid_cur, pane_idx, tab_idx) {
                        t.shell_menu_open = false;
                    }
                    s.open_new_terminal_tab(None);
                }),
        );
    } else {
        for sh in &shells {
            let sh_path = sh.path.clone();
            let sh_name = sh.name.clone();
            pop_col = pop_col.child(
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
                        let sid_cur = s.selected.clone().unwrap_or_default();
                        if let Some(t) = s.right_dock.terminal_mut(&sid_cur, pane_idx, tab_idx) {
                            t.shell_menu_open = false;
                        }
                        s.open_new_terminal_tab(Some(sh_path.clone()));
                    }),
            );
        }
    }

    let en = crate::i18n::is_en(&s.locale);
    let shell_menu = Popover::new(format!("term-shell-pop-{pane_idx}-{tab_idx}"))
        .label(if en { "Terminal actions" } else { "终端操作" })
        .trigger(new_btn)
        .open(term.shell_menu_open)
        .placement(Placement::BottomEnd)
        .gutter(6.0)
        .padding(4.0)
        .child(rune_kit::popover::fit_scroll(pop_col).max_h(320.0))
        .on_close(move |s: &mut State| {
            let Some(sid) = s.selected.clone() else { return };
            if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                t.shell_menu_open = false;
            }
        })
        .build(&kit, layers)
        .role("button")
        .label(if en { "New or attach terminal" } else { "新建或恢复终端" })
        .focusable(true)
        .on_press(move |s: &mut State| {
            let Some(sid) = s.selected.clone() else { return };
            s.send(Cmd::TerminalLoadEnv { session_id: sid.clone() });
            if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                t.shell_menu_open = !t.shell_menu_open;
            }
        });

    let copy_key = format!("copy-term-{}", term.id);
    let is_copied = s
        .copied_feedback
        .as_ref()
        .is_some_and(|(k, _)| k == &copy_key);

    let mut copy_btn = row()
        .key(format!("term-copy-{pane_idx}-{tab_idx}"))
        .role("button")
        .label(if en { "Copy terminal text" } else { "复制终端文本" })
        .focusable(true)
        .h(24.0)
        .px(if compact_bar { 6.0 } else { 6.0 })
        .gap(4.0)
        .radius(5.0)
        .center_y()
        .hover_fill(term_hover)
        .help(if en { "Copy selection or all terminal output" } else { "复制选中或全部终端文本" })
        .child(icon(if is_copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if is_copied { d.success } else { term_muted }));
    if !compact_bar {
        copy_btn = copy_btn.child(
            text(if is_copied {
                if en { "Copied" } else { "已复制" }
            } else if en {
                "Copy"
            } else {
                "复制"
            })
            .font(type_t11(400.0))
            .color(if is_copied { d.success } else { term_muted }),
        );
    }
    let copy_btn = copy_btn.on_press_tx(move |s: &mut State, tx| {
        let Some(sid) = s.selected.clone() else { return };
        if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
            let payload = t.selected_text().unwrap_or_else(|| t.all_text());
            tx.copy(payload);
            s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
        }
    });

    header = header
        .child(
            row()
                .key(format!("term-find-btn-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Find terminal text" } else { "查找终端文本" })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .fill(if term.find_open {
                    term_hover
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(term_hover)
                .help(if en { "Find in terminal buffer" } else { "在终端缓冲区中查找" })
                .child(icon(&icons::SEARCH, 11.5).color(term_muted))
                .on_press_tx(move |s: &mut State, tx| {
                    let Some(sid) = s.selected.clone() else { return };
                    if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                        t.find_open = !t.find_open;
                        if t.find_open {
                            tx.focus(&format!("term-find-input-{pane_idx}-{tab_idx}"), true);
                        } else {
                            tx.focus(&format!("term-grid-{pane_idx}-{tab_idx}"), false);
                        }
                    }
                }),
        )
        .child(shell_menu)
        .child(copy_btn)
        .child(
            row()
                .key(format!("term-close-pty-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Close terminal" } else { "关闭终端" })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.error.alpha(0.22))
                .help(if en { "Close terminal" } else { "关闭终端" })
                .child(icon(&icons::TRASH, 11.5).color(d.error))
                .on_press(move |s: &mut State| {
                    s.close_terminal_and_tab(pane_idx, tab_idx);
                }),
        );

    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(term_bg)
        .child(header);

    // 终端内 Find 搜索条
    if term.find_open {
        let count_txt = if term.find_matches.is_empty() {
            "0/0".to_string()
        } else {
            format!("{}/{}", term.find_idx + 1, term.find_matches.len())
        };
        body = body.child(
            row()
                .w_full()
                .h(32.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .fill(term_bar)
                .border_sides([0.0, 0.0, 0.8, 0.0], term_border)
                .child(icon(&icons::SEARCH, 12.0).color(term_muted))
                .child(
                    text_input(&term.find_edit, type_xxs12(400.0))
                        .key(format!("term-find-input-{pane_idx}-{tab_idx}"))
                        .label(crate::i18n::tr(&s.locale, "搜索终端输出", "Search terminal output"))
                        .single_line()
                        .color(term_fg)
                        .placeholder(
                            crate::i18n::tr(&s.locale, "在终端缓冲区中查找…", "Find in terminal buffer…"),
                            term_muted,
                        )
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(move |s: &mut State| {
                            let sid = s.selected.clone().unwrap_or_default();
                            match s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                                Some(t) => &mut t.find_edit,
                                None => &mut s.orphan_edit,
                            }
                        })
                        .on_input_key(move |s: &mut State, ev: &rune::KeyEvent, tx| {
                            if matches!(ev.key, rune::Key::Escape) {
                                let sid = s.selected.clone().unwrap_or_default();
                                if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                                    t.find_open = false;
                                }
                                tx.focus(&format!("term-grid-{pane_idx}-{tab_idx}"), false);
                                return true;
                            }
                            false
                        })
                        .on_submit(move |s: &mut State, _| {
                            let sid = s.selected.clone().unwrap_or_default();
                            if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                                let next = t.find_idx + 1;
                                t.jump_to_find_match(next);
                            }
                        }),
                )
                .child(text(count_txt).font(type_t11(400.0)).color(term_muted))
                .child(
                    row()
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "上一处", "Previous match"))
                        .focusable(true)
                        .w(22.0)
                        .h(22.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(term_hover)
                        .child(icon(&icons::CHEVRON_UP, 11.0).color(term_muted))
                        .on_press(move |s: &mut State| {
                            let sid = s.selected.clone().unwrap_or_default();
                            if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx)
                                && !t.find_matches.is_empty()
                            {
                                let prev = if t.find_idx == 0 {
                                    t.find_matches.len() - 1
                                } else {
                                    t.find_idx - 1
                                };
                                t.jump_to_find_match(prev);
                            }
                        }),
                )
                .child(
                    row()
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "下一处", "Next match"))
                        .focusable(true)
                        .w(22.0)
                        .h(22.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(term_hover)
                        .child(icon(&icons::CHEVRON_DOWN, 11.0).color(term_muted))
                        .on_press(move |s: &mut State| {
                            let sid = s.selected.clone().unwrap_or_default();
                            if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                                let next = t.find_idx + 1;
                                t.jump_to_find_match(next);
                            }
                        }),
                )
                .child(
                    row()
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "关闭查找", "Close find"))
                        .focusable(true)
                        .w(22.0)
                        .h(22.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(term_hover)
                        .child(icon(&icons::CLOSE, 11.0).color(term_muted))
                        .on_press_tx(move |s: &mut State, tx| {
                            let sid = s.selected.clone().unwrap_or_default();
                            if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                                t.find_open = false;
                            }
                            tx.focus(&format!("term-grid-{pane_idx}-{tab_idx}"), false);
                        }),
                ),
        );
    }

    // 状态提示条
    if term.is_readonly() {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .fill(d.warn_bg)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.warn.alpha(0.35))
                .child(icon(&icons::INFO, 12.0).color(d.warn_label))
                .child(
                    text(crate::i18n::tr(&s.locale, "此终端当前为只读观察视图。", "This terminal is currently in read-only mode."))
                        .font(type_t11(400.0))
                        .color(d.warn_label)
                        .grow(1.0),
                )
                .child(
                    row()
                        .key(format!("term-takeover-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "接管输入", "Take control"))
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(5.0)
                        .center()
                        .fill(d.blue)
                        .child(text(crate::i18n::tr(&s.locale, "接管输入", "Take control")).font(type_t11(500.0)).color(d.inverted_fg))
                        .on_press(move |s: &mut State| {
                            s.reattach_terminal(pane_idx, tab_idx);
                        }),
                ),
        );
    } else if term.state == "disconnected" {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .fill(d.error_bg)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.error.alpha(0.35))
                .child(icon(&icons::WARNING_TRIANGLE, 12.0).color(d.error))
                .child(
                    text(
                        term.error
                            .as_deref()
                            .unwrap_or(crate::i18n::tr(&s.locale, "连接已断开。", "Disconnected."))
                            .to_string(),
                    )
                        .font(type_t11(400.0))
                        .color(d.error)
                        .grow(1.0),
                )
                .child(
                    row()
                        .key(format!("term-reconnect-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "重新连接", "Reconnect"))
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(5.0)
                        .center()
                        .fill(d.blue)
                        .child(text(crate::i18n::tr(&s.locale, "重新连接", "Reconnect")).font(type_t11(500.0)).color(d.inverted_fg))
                        .on_press(move |s: &mut State| {
                            s.reattach_terminal(pane_idx, tab_idx);
                        }),
                ),
        );
    } else if term.state == "exited" {
        let code_str = term.exit_code.map(|c| c.to_string()).unwrap_or_else(|| "?".to_string());
        let exited_msg = if crate::i18n::is_en(&s.locale) {
            format!("Process exited ({code_str})")
        } else {
            format!("进程已退出（{code_str}）")
        };
        let new_term_lbl = crate::i18n::tr(&s.locale, "新建终端", "New terminal");
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(5.0)
                .gap(8.0)
                .center_y()
                .fill(term_chip_bg)
                .child(text(exited_msg).font(type_t11(400.0)).color(term_muted).grow(1.0).min_w(0.0))
                .child(
                    row()
                        .key(format!("term-restart-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label(new_term_lbl)
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(5.0)
                        .center()
                        .fill(d.blue)
                        .child(text(new_term_lbl).font(type_t11(500.0)).color(d.inverted_fg))
                        .on_press(move |s: &mut State| {
                            s.open_new_terminal_tab(None);
                        }),
                ),
        );
    } else if let Some(err) = &term.error {
        let err_msg = if crate::i18n::is_en(&s.locale) {
            format!("Terminal error: {err}")
        } else {
            format!("终端错误：{err}")
        };
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(5.0)
                .gap(6.0)
                .center_y()
                .fill(d.error_bg)
                .child(icon(&icons::WARNING_TRIANGLE, 12.0).color(d.error))
                .child(text(err_msg).font(type_t11(400.0)).color(d.error).wrap().grow(1.0).min_w(0.0)),
        );
    }

    // 测量字符盒并构建 rune::grid GPU 网格
    let scale = if term.last_scale > 0.0 { term.last_scale } else { 1.0_f32 };
    let (cell_w, cell_h, base_style) = measure_cell(12.5, scale);
    let (grid_rows, cols, rows, hide_cur, (cur_row, cur_col), sb_len, sb_off) = build_grid_rows(
        term,
        base_style,
        cell_w,
        cell_h,
        scale,
        s.dark,
        term_fg,
        term_bg,
        sel_bg,
        find_bg,
        find_cur_bg,
    );

    let grid_w = cols as f32 * cell_w;
    let grid_h = rows as f32 * cell_h;
    let grid_key = format!("term-grid-{pane_idx}-{tab_idx}");
    let gkey_grid = grid_key.clone();
    let gkey_outer = grid_key.clone();

    let mut grid_el = rune::grid(cols, cell_w, cell_h, grid_rows)
        .key(grid_key.clone())
        .w(grid_w)
        .h(grid_h)
        .focusable(true)
        .no_focus_ring()
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            handle_terminal_drag(s, pane_idx, tab_idx, &gkey_grid, d, tx, 0.0, 0.0, cell_w, cell_h);
        });
    if !hide_cur {
        grid_el = grid_el.grid_caret(cur_col.min(cols.saturating_sub(1)), cur_row.min(rows.saturating_sub(1)));
    }

    let mut screen_layer = el()
        .key(format!("term-canvas-{pane_idx}-{tab_idx}"))
        .w(grid_w)
        .h(grid_h)
        .child(grid_el);

    if !hide_cur {
        let cx = cur_col.min(cols.saturating_sub(1)) as f32 * cell_w;
        let cy = cur_row.min(rows.saturating_sub(1)) as f32 * cell_h;
        let cur_shape = Shape::new().fill(
            vec![[0.0, 0.0], [cell_w, 0.0], [cell_w, cell_h], [0.0, cell_h]],
            if s.dark { hexrgb(0xE6E9F0, 0.65) } else { hexrgb(0x0F1115, 0.45) },
        );
        screen_layer = screen_layer
            .child(
                canvas(cur_shape)
                    .key(format!("term-cursor-{pane_idx}-{tab_idx}"))
                    .a11y_hidden()
                    .absolute(cx, cy)
                    .size(cell_w, cell_h)
                    .inert(),
            )
            .child(
                el().key(format!("term-ime-{pane_idx}-{tab_idx}"))
                    .absolute(cx, cy)
                    .size(cell_w, cell_h)
                    .a11y_hidden()
                    .ime_cursor(),
            );
        if let Some(pre) = &term.ime_preedit
            && !pre.is_empty()
        {
            screen_layer = screen_layer.child(
                row()
                    .absolute(cx, cy)
                    .h(cell_h)
                    .px(3.0)
                    .fill(term_bar)
                    .border(0.6, d.blue)
                    .inert()
                    .child(text(pre.clone()).font(base_style).color(term_fg)),
            );
        }
    }

    let mut viewport_stack = col()
        .key(format!("term-viewport-inner-{pane_idx}-{tab_idx}"))
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .clip_rounded(0.0)
        .child(screen_layer);

    if sb_off > 0 {
        let bottom_lbl = crate::i18n::tr(&s.locale, "回到底部", "Scroll to bottom");
        viewport_stack = viewport_stack.child(
            row()
                .key(format!("term-scroll-bottom-{pane_idx}-{tab_idx}"))
                .pin(None, None, Some(10.0), Some(10.0))
                .role("button")
                .label(bottom_lbl)
                .focusable(true)
                .h(24.0)
                .px(9.0)
                .gap(4.0)
                .radius(12.0)
                .center_y()
                .fill(term_bar.alpha(0.92))
                .border(0.8, term_border)
                .hover_fill(d.hover)
                .child(icon(&icons::ARROW_DOWN, 11.0).color(term_fg))
                .child(text(bottom_lbl).font(type_t11(500.0)).color(term_fg))
                .on_press_tx(move |s: &mut State, tx| {
                    let Some(sid) = s.selected.clone() else { return };
                    if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                        t.scroll_to_bottom();
                    }
                    tx.focus(&format!("term-grid-{pane_idx}-{tab_idx}"), false);
                }),
        );
    }

    let scrollbar_el = if sb_len > 0 {
        let total = (sb_len + rows as usize) as f32;
        let track_h = (term.pane_height - PAD_Y * 2.0)
            .max(rows as f32 * cell_h)
            .max(40.0);
        let thumb_h = ((rows as f32 / total) * track_h).clamp(18.0, track_h);
        let travel = (track_h - thumb_h).max(0.0);
        let from_top = sb_len.saturating_sub(sb_off) as f32;
        let thumb_y = ((from_top / sb_len.max(1) as f32) * travel).clamp(0.0, travel);
        el().key(format!("term-scrollbar-{pane_idx}-{tab_idx}"))
            .w(SCROLLBAR_W)
            .h_full()
            .child(
                el().absolute(2.0, thumb_y)
                    .size(4.0, thumb_h)
                    .radius(2.0)
                    .fill(term_muted.alpha(0.55)),
            )
            .on_drag(move |s: &mut State, dr: &mut Drag, tx: &mut Tx| {
                tx.instant();
                let Some(sid) = s.selected.clone() else { return };
                let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else { return };
                let frac = ((dr.y - thumb_h * 0.5) / travel.max(1.0)).clamp(0.0, 1.0);
                if let Ok(mut guard) = t.vt.lock() {
                    let screen = guard.parser.screen_mut();
                    let max_sb = screen.scrollback_len();
                    let target_from_top = (frac * max_sb as f32).round() as usize;
                    screen.set_scrollback(max_sb.saturating_sub(target_from_top));
                }
            })
    } else {
        el().w(SCROLLBAR_W).h_full()
    };

    let outer = row()
        .key(format!("term-outer-{pane_idx}-{tab_idx}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .pl(PAD_X)
        .pr(PAD_X - SCROLLBAR_W)
        .pt(PAD_Y)
        .pb(PAD_Y)
        .cursor(Cursor::Text)
        .pointer_buttons([PointerButton::Middle])
        .child(viewport_stack)
        .child(scrollbar_el)
        .on_layout_tx(move |s: &mut State, rect: [f32; 4], tx: &mut Tx| {
            let [_, _, w, h] = rect;
            if w <= 40.0 || h <= 20.0 {
                return;
            }
            let scale = tx.scale().max(1.0);
            let Some(sid) = s.selected.clone() else { return };
            let clip = {
                let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else {
                    return;
                };
                t.last_scale = scale;
                if (t.pane_width - w).abs() > 1.0 {
                    t.pane_width = w;
                }
                if (t.pane_height - h).abs() > 1.0 {
                    t.pane_height = h;
                }
                t.take_pending_osc52()
            };
            if let Some(txt) = clip {
                tx.copy(txt);
            }
            sync_terminal_resize(s, &sid, pane_idx, tab_idx);
        })
        .on_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            handle_terminal_key(s, pane_idx, tab_idx, ev, tx)
        })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            handle_terminal_drag(s, pane_idx, tab_idx, &gkey_outer, d, tx, PAD_X, PAD_Y, cell_w, cell_h);
        })
        .on_wheel(move |s: &mut State, ev: WheelEvent, _tx: &mut Tx| {
            let Some(sid) = s.selected.clone() else { return false };
            let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else {
                return false;
            };
            let steps = if ev.dy.abs() >= 1.0 {
                (ev.dy / cell_h).round() as isize
            } else {
                0
            };
            let delta = if steps == 0 {
                if ev.dy > 0.0 { 1 } else if ev.dy < 0.0 { -1 } else { 0 }
            } else {
                steps
            };
            if delta == 0 {
                return false;
            }
            let mouse_mode = t
                .vt
                .lock()
                .ok()
                .map(|g| g.parser.screen().mouse_protocol_mode())
                .unwrap_or(vt100::MouseProtocolMode::None);
            if !matches!(mouse_mode, vt100::MouseProtocolMode::None) && t.state == "running" && !t.is_readonly() {
                let lx = (ev.x - PAD_X).max(0.0);
                let ly = (ev.y - PAD_Y).max(0.0);
                let c = ((lx / cell_w).floor() as u16) + 1;
                let r = ((ly / cell_h).floor() as u16) + 1;
                let btn = if delta < 0 { 64 } else { 65 };
                let seq = format!("\x1b[<{btn};{c};{r}M");
                let tid = t.id.clone();
                let aid = t.attachment_id.clone();
                s.send(Cmd::TerminalWrite {
                    session_id: sid,
                    id: tid,
                    attachment_id: aid,
                    data: seq,
                });
                return true;
            }
            t.scrollback_delta(delta);
            true
        })
        .on_secondary_press_local(move |s: &mut State, _p: PointerEvent, tx: &mut Tx| {
            let Some(sid) = s.selected.clone() else { return };
            if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx)
                && let Some(sel) = t.selected_text()
            {
                tx.copy(sel);
                t.selection = None;
                return;
            }
            tx.read_clipboard(move |st: &mut State, content, _| {
                paste_text_into_terminal(st, pane_idx, tab_idx, content.text().to_string());
            });
        });

    body.child(outer).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vt100_ansi_sgr_cr_osc_title_and_scrollback() {
        let mut t = TerminalTabState::new(
            "t1".into(),
            "a1".into(),
            Some(TerminalShell { path: r"C:\WINDOWS\system32\cmd.exe".into(), args: vec![], name: "cmd.exe".into() }),
        );
        t.append_output("\x1b]0;C:\\WINDOWS\\system32\\cmd.exe\x07\x1b[1;32mok\x1b[0m\r\nline2\r\n中文测试");
        // OSC 0/2 must not clobber authoritative shell/info title with a raw executable path
        assert_eq!(t.title, "cmd.exe");
        let txt = t.all_text();
        assert!(txt.contains("ok"));
        assert!(txt.contains("line2"));
        assert!(txt.contains("中文测试"));
    }

    #[test]
    fn vt100_cjk_wide_and_find_matches() {
        let mut t = TerminalTabState::new("t2".into(), "a2".into(), None);
        t.append_output("alpha 中文 beta\r\nsecond alpha line\r\n");
        t.find_open = true;
        t.find_edit = text_edit_from("alpha");
        t.recompute_find_matches();
        assert_eq!(t.find_matches.len(), 2);
        assert_eq!(t.find_matches[0], (0, 0, 4));
        assert_eq!(t.find_matches[1], (1, 7, 11));
        t.find_idx = 1;
        t.append_output("alpha again\r\n");
        assert_eq!(t.find_idx, 1);
    }

    #[test]
    fn vt100_grid_row_rendering_safe_with_art_and_cjk() {
        let mut t = TerminalTabState::new("t3".into(), "a3".into(), None);
        t.append_output("┌──┐\r\n│中│\r\n└──┘");
        let base_style = term_style(12.5);
        let (rows, cols, rcnt, _, _, _, _) = build_grid_rows(
            &t,
            base_style,
            7.8,
            18.0,
            1.0,
            true,
            hexrgb(0xFFFFFF, 1.0),
            hexrgb(0x111317, 1.0),
            hexrgb(0x4176e6, 0.3),
            hexrgb(0xE5C07B, 0.3),
            hexrgb(0xE5C07B, 0.6),
        );
        assert_eq!(cols, 80);
        assert_eq!(rcnt, 24);
        assert_eq!(rows.len(), 24);
    }

    #[test]
    fn vt100_double_click_word_and_running_resize_reset() {
        let mut t = TerminalTabState::new("t5".into(), "a5".into(), None);
        t.last_sent_size = (90, 26);
        let info_no_ctrl = TerminalInfo {
            id: "t5".into(),
            title: r"C:\Windows\System32\cmd.exe".into(),
            shell: TerminalShell { path: "pwsh".into(), args: vec![], name: "pwsh".into() },
            cwd: ".".into(),
            cols: 90,
            rows: 26,
            state: "running".into(),
            exit_code: None,
            error: None,
            controller_id: None,
        };
        t.apply_info(&info_no_ctrl);
        assert!(!t.is_writable());
        assert_eq!(t.title, "cmd.exe");
        assert_eq!(t.cols, 90);
        // Attaching controllerId transitions writable false -> true and resets last_sent_size
        let info_ctrl = TerminalInfo {
            controller_id: Some("a5".into()),
            ..info_no_ctrl.clone()
        };
        t.apply_info(&info_ctrl);
        assert!(t.is_writable());
        assert_eq!(t.last_sent_size, (0, 0));
        // Delayed State frames must not shrink/overwrite VT size while writable
        t.resize_local(120, 48);
        t.apply_info(&info_ctrl);
        assert_eq!((t.cols, t.rows), (120, 48));
        t.append_output("foo_bar baz");
        t.selection = t.word_selection_at(SelPoint { abs_row: 0, col: 4 });
        assert_eq!(t.selected_text().as_deref(), Some("foo_bar"));
    }

    #[test]
    fn vt100_cursor_position_and_ctrl_sequences() {
        let mut t = TerminalTabState::new("t4".into(), "a4".into(), None);
        t.append_output("hello");
        let guard = t.vt.lock().unwrap();
        assert_eq!(guard.parser.screen().cursor_position(), (0, 5));
        assert_eq!(ctrl_byte_seq('c'), Some("\x03".to_string()));
        assert_eq!(ctrl_byte_seq('d'), Some("\x04".to_string()));
    }
}
