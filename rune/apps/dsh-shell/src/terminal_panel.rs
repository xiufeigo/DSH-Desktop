//! Wave 4 右侧栏 Terminal 面板与 ANSI/OSC 转义解析器（对标 dsh-client-ui-sidebar-terminal）。

use crate::net::{Cmd, TerminalInfo, TerminalShell};
use crate::right_sidebar::text_edit_from;
use crate::theme::{dsw, dsw_kit, hexrgb, mono_style, type_t11, type_xxs12};
use crate::{State, icons};
use rune::{Color, El, ScrollSpec, Span, TextEdit, col, icon, row, spacer, text, text_input};
use rune_kit::{Placement, Popover};

pub(crate) const MAX_TERMINAL_OUTPUT_BYTES: usize = 128 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct TerminalTabState {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) shell: Option<TerminalShell>,
    pub(crate) cwd: String,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    /// "creating" | "running" | "exited" | "failed" | "disconnected"
    pub(crate) state: String,
    pub(crate) exit_code: Option<i32>,
    pub(crate) error: Option<String>,
    pub(crate) controller_id: Option<String>,
    pub(crate) attachment_id: String,
    pub(crate) raw_output: String,
    pub(crate) input_edit: TextEdit,
    pub(crate) renaming: bool,
    pub(crate) rename_edit: TextEdit,
    pub(crate) shell_menu_open: bool,
}

impl TerminalTabState {
    pub(crate) fn new(id: String, attachment_id: String, shell: Option<TerminalShell>) -> Self {
        let title = shell
            .as_ref()
            .map(|s| s.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "终端".to_string());
        Self {
            id,
            title,
            shell,
            cwd: String::new(),
            cols: 80,
            rows: 24,
            state: "creating".to_string(),
            exit_code: None,
            error: None,
            controller_id: None,
            attachment_id,
            raw_output: String::new(),
            input_edit: TextEdit::default(),
            renaming: false,
            rename_edit: TextEdit::default(),
            shell_menu_open: false,
        }
    }

    pub(crate) fn apply_info(&mut self, info: &TerminalInfo) {
        if !info.title.trim().is_empty() && !self.renaming {
            self.title = info.title.clone();
        }
        if !info.shell.name.is_empty() {
            self.shell = Some(info.shell.clone());
        }
        if !info.cwd.is_empty() {
            self.cwd = info.cwd.clone();
        }
        self.cols = info.cols.max(20);
        self.rows = info.rows.max(5);
        self.state = info.state.clone();
        self.exit_code = info.exit_code;
        self.error = info.error.clone();
        self.controller_id = info.controller_id.clone();
    }

    pub(crate) fn append_output(&mut self, chunk: &str) {
        self.raw_output.push_str(chunk);
        cap_utf8_tail(&mut self.raw_output, MAX_TERMINAL_OUTPUT_BYTES);
    }

    pub(crate) fn set_screen(&mut self, screen: &str) {
        self.raw_output = screen.to_string();
        cap_utf8_tail(&mut self.raw_output, MAX_TERMINAL_OUTPUT_BYTES);
    }

    pub(crate) fn is_readonly(&self) -> bool {
        self.state == "running"
            && self
                .controller_id
                .as_deref()
                .is_some_and(|cid| !cid.is_empty() && cid != self.attachment_id)
    }
}

/// 按 tail 语义安全截断 UTF-8 缓冲区，保证首字节永远落到字符边界且不破坏 ANSI 转义半截。
pub(crate) fn cap_utf8_tail(buf: &mut String, max_bytes: usize) {
    if buf.len() <= max_bytes {
        return;
    }
    let mut start = buf.len() - max_bytes;
    while start < buf.len() && !buf.is_char_boundary(start) {
        start += 1;
    }
    if let Some(nl) = buf[start..].find('\n') {
        start += nl + 1;
    }
    buf.drain(..start);
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AnsiLine {
    pub(crate) text: String,
    pub(crate) spans: Vec<Span>,
}

fn ansi_base_color(idx: u8, bright: bool) -> Color {
    match (idx, bright) {
        (0, false) => hexrgb(0x4E5561, 1.0),
        (1, false) => hexrgb(0xE06C75, 1.0),
        (2, false) => hexrgb(0x7EC699, 1.0),
        (3, false) => hexrgb(0xE5C07B, 1.0),
        (4, false) => hexrgb(0x61AFEF, 1.0),
        (5, false) => hexrgb(0xC678DD, 1.0),
        (6, false) => hexrgb(0x56B6C2, 1.0),
        (7, false) => hexrgb(0xD7DAE0, 1.0),
        (0, true) => hexrgb(0x7F8796, 1.0),
        (1, true) => hexrgb(0xFF7B86, 1.0),
        (2, true) => hexrgb(0x98ECAD, 1.0),
        (3, true) => hexrgb(0xFFD68A, 1.0),
        (4, true) => hexrgb(0x7CC4FF, 1.0),
        (5, true) => hexrgb(0xE19EFF, 1.0),
        (6, true) => hexrgb(0x72E0EC, 1.0),
        (7, true) => hexrgb(0xF6F8FC, 1.0),
        _ => hexrgb(0xE4E8F0, 1.0),
    }
}

fn xterm_256_color(n: u8) -> Color {
    if n < 16 {
        return ansi_base_color(n % 8, n >= 8);
    }
    if n < 232 {
        let v = n - 16;
        let r = v / 36;
        let g = (v / 6) % 6;
        let b = v % 6;
        let map = |c: u8| if c == 0 { 0u32 } else { 55 + (c as u32) * 40 };
        let rgb = (map(r) << 16) | (map(g) << 8) | map(b);
        return hexrgb(rgb, 1.0);
    }
    let gray = 8 + ((n - 232) as u32) * 10;
    let rgb = (gray << 16) | (gray << 8) | gray;
    hexrgb(rgb, 1.0)
}

#[derive(Clone, Copy, Default)]
struct SgrStyle {
    fg: Option<Color>,
    bold: bool,
    dim: bool,
}

fn apply_sgr(params_str: &str, style: &mut SgrStyle) {
    if params_str.is_empty() {
        *style = SgrStyle::default();
        return;
    }
    let nums: Vec<u16> = params_str
        .split(';')
        .map(|s| s.parse::<u16>().unwrap_or(0))
        .collect();
    let mut i = 0;
    while i < nums.len() {
        match nums[i] {
            0 => *style = SgrStyle::default(),
            1 => style.bold = true,
            2 => style.dim = true,
            22 => {
                style.bold = false;
                style.dim = false;
            }
            30..=37 => style.fg = Some(ansi_base_color((nums[i] - 30) as u8, false)),
            39 => style.fg = None,
            90..=97 => style.fg = Some(ansi_base_color((nums[i] - 90) as u8, true)),
            38 if nums.get(i + 1) == Some(&5) && i + 2 < nums.len() => {
                style.fg = Some(xterm_256_color((nums[i + 2] & 0xFF) as u8));
                i += 2;
            }
            38 if nums.get(i + 1) == Some(&2) && i + 4 < nums.len() => {
                let r = (nums[i + 2].min(255)) as u32;
                let g = (nums[i + 3].min(255)) as u32;
                let b = (nums[i + 4].min(255)) as u32;
                style.fg = Some(hexrgb((r << 16) | (g << 8) | b, 1.0));
                i += 4;
            }
            _ => {}
        }
        i += 1;
    }
}

/// 解析终端输出的 ANSI CSI/OSC 转义、回车覆盖 (`\r`)、退格 (`\x08`) 与清屏序列 (`ESC[2J`)。
pub(crate) fn parse_ansi_lines(raw: &str, default_fg: Color) -> Vec<AnsiLine> {
    struct StyledChar {
        ch: char,
        style: SgrStyle,
    }
    let mut lines: Vec<Vec<StyledChar>> = vec![Vec::new()];
    let mut cur_line = 0usize;
    let mut col = 0usize;
    let mut style = SgrStyle::default();
    let bytes = raw.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == 0x1B {
            if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                // CSI 序列：ESC [ params <final byte 0x40..=0x7E>
                let mut j = i + 2;
                while j < bytes.len() && !(0x40..=0x7E).contains(&bytes[j]) {
                    j += 1;
                }
                if j < bytes.len() {
                    let final_byte = bytes[j];
                    let params = std::str::from_utf8(&bytes[i + 2..j]).unwrap_or("");
                    match final_byte {
                        b'm' => apply_sgr(params, &mut style),
                        b'J' if params == "2" || params == "3" => {
                            lines.clear();
                            lines.push(Vec::new());
                            cur_line = 0;
                            col = 0;
                        }
                        b'K' => {
                            if params.is_empty() || params == "0" {
                                lines[cur_line].truncate(col);
                            } else if params == "2" {
                                lines[cur_line].clear();
                                col = 0;
                            }
                        }
                        _ => {}
                    }
                    i = j + 1;
                    continue;
                }
            } else if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                // OSC 序列：ESC ] ... BEL(\x07) 或 ST(ESC \)
                let mut j = i + 2;
                while j < bytes.len() {
                    if bytes[j] == 0x07 {
                        j += 1;
                        break;
                    }
                    if bytes[j] == 0x1B && j + 1 < bytes.len() && bytes[j + 1] == b'\\' {
                        j += 2;
                        break;
                    }
                    j += 1;
                }
                i = j;
                continue;
            }
            i += 1;
            continue;
        }
        match b {
            b'\r' => {
                col = 0;
                i += 1;
            }
            b'\n' => {
                cur_line += 1;
                if cur_line >= lines.len() {
                    lines.push(Vec::new());
                }
                col = 0;
                i += 1;
            }
            0x08 => {
                col = col.saturating_sub(1);
                i += 1;
            }
            b'\t' => {
                let spaces = 4 - (col % 4);
                for _ in 0..spaces {
                    if col < lines[cur_line].len() {
                        lines[cur_line][col] = StyledChar { ch: ' ', style };
                    } else {
                        lines[cur_line].push(StyledChar { ch: ' ', style });
                    }
                    col += 1;
                }
                i += 1;
            }
            0x00..=0x1F | 0x7F => {
                i += 1;
            }
            _ => {
                let ch = raw[i..].chars().next().unwrap_or(' ');
                let step = ch.len_utf8();
                if col < lines[cur_line].len() {
                    lines[cur_line][col] = StyledChar { ch, style };
                } else {
                    while lines[cur_line].len() < col {
                        lines[cur_line].push(StyledChar { ch: ' ', style: SgrStyle::default() });
                    }
                    lines[cur_line].push(StyledChar { ch, style });
                }
                col += 1;
                i += step;
            }
        }
    }

    lines
        .into_iter()
        .map(|cells| {
            let mut text = String::with_capacity(cells.len());
            let mut spans = Vec::new();
            let mut run_start = 0usize;
            let mut prev: Option<SgrStyle> = None;

            let push_span = |spans: &mut Vec<Span>, start: usize, end: usize, st: SgrStyle| {
                if start >= end {
                    return;
                }
                let mut sp = Span::new(start, end);
                if let Some(fg) = st.fg {
                    sp = sp.color(if st.dim { fg.alpha(0.62) } else { fg });
                } else if st.dim {
                    sp = sp.color(default_fg.alpha(0.62));
                }
                if st.bold {
                    sp = sp.bold();
                }
                if st.fg.is_some() || st.bold || st.dim {
                    spans.push(sp);
                }
            };

            for sc in cells {
                let pos = text.len();
                let changed = prev.is_some_and(|p| {
                    p.fg != sc.style.fg || p.bold != sc.style.bold || p.dim != sc.style.dim
                });
                if changed && let Some(p) = prev {
                    push_span(&mut spans, run_start, pos, p);
                    run_start = pos;
                }
                text.push(sc.ch);
                prev = Some(sc.style);
            }
            if let Some(p) = prev {
                push_span(&mut spans, run_start, text.len(), p);
            }
            AnsiLine { text, spans }
        })
        .collect()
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

fn submit_terminal_input(s: &mut State, pane_idx: usize, tab_idx: usize) {
    let Some(sid) = s.selected.clone() else { return };
    let Some(term) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else { return };
    if term.is_readonly() || term.state != "running" {
        return;
    }
    let tid = term.id.clone();
    let aid = term.attachment_id.clone();
    let line = term.input_edit.text.clone();
    term.input_edit = TextEdit::default();
    let payload = format!("{line}\r");
    s.send(Cmd::TerminalWrite { session_id: sid, id: tid, attachment_id: aid, data: payload });
}

fn send_terminal_raw(s: &mut State, pane_idx: usize, tab_idx: usize, seq: &str) {
    let Some(sid) = s.selected.clone() else { return };
    let Some(term) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) else { return };
    if term.is_readonly() || term.state != "running" {
        return;
    }
    let tid = term.id.clone();
    let aid = term.attachment_id.clone();
    s.send(Cmd::TerminalWrite { session_id: sid, id: tid, attachment_id: aid, data: seq.to_string() });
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
    let shells: Vec<TerminalShell> = s
        .right_dock
        .terminal_env(&sid)
        .map(|(_, sh, _)| sh.clone())
        .unwrap_or_default();

    // 终端画布固定深色（1:1 匹配官方 xterm 深色终端面板）。
    let term_bg = if s.dark { hexrgb(0x111317, 1.0) } else { hexrgb(0x181B22, 1.0) };
    let term_bar = if s.dark { hexrgb(0x181B21, 1.0) } else { hexrgb(0x20242D, 1.0) };
    let term_fg = hexrgb(0xE6E9F0, 1.0);
    let term_muted = hexrgb(0x959DAB, 1.0);
    let term_border = if s.dark { d.border_l2 } else { hexrgb(0x2E3440, 1.0) };

    let (badge_txt, badge_fg, badge_bg) = match term.state.as_str() {
        "running" if term.is_readonly() => ("只读", d.warn_label, d.warn.alpha(0.18)),
        "running" => ("运行中", d.success, d.success.alpha(0.16)),
        "exited" => ("已退出", term_muted, hexrgb(0xFFFFFF, 0.08)),
        "failed" => ("错误", d.error, d.error.alpha(0.18)),
        "disconnected" => ("已断开", d.error, d.error.alpha(0.18)),
        _ => ("启动中", term_muted, hexrgb(0xFFFFFF, 0.08)),
    };

    let mut header = row()
        .w_full()
        .min_h(34.0)
        .px(10.0)
        .py(4.0)
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .fill(term_bar)
        .border_sides([0.0, 0.0, 0.8, 0.0], term_border)
        .child(icon(&icons::TERMINAL, 13.0).color(term_muted));

    if term.renaming {
        header = header.child(
            row()
                .w(150.0)
                .h(24.0)
                .px(6.0)
                .radius(5.0)
                .center_y()
                .fill(hexrgb(0x000000, 0.3))
                .border(0.8, d.blue)
                .child(
                    text_input(&term.rename_edit, type_xxs12(500.0))
                        .key(format!("term-rename-input-{pane_idx}-{tab_idx}"))
                        .label("终端名称")
                        .color(term_fg)
                        .w_full()
                        .on_edit(move |s: &mut State| {
                            let sid = s.selected.clone().unwrap_or_default();
                            match s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                                Some(t) => &mut t.rename_edit,
                                None => &mut s.orphan_edit,
                            }
                        })
                        .on_submit(move |s: &mut State, _tx| commit_terminal_rename(s, pane_idx, tab_idx)),
                ),
        );
    } else {
        let title_label = term.title.clone();
        header = header.child(
            row()
                .key(format!("term-title-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("重命名终端")
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .hover_fill(hexrgb(0xFFFFFF, 0.08))
                .child(text(title_label).font(type_xxs12(500.0)).color(term_fg).truncate())
                .child(icon(&icons::EDIT, 11.0).color(term_muted))
                .on_press(move |s: &mut State| {
                    let Some(sid) = s.selected.clone() else { return };
                    if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                        t.renaming = true;
                        t.rename_edit = text_edit_from(&t.title);
                    }
                }),
        );
    }

    if !term.cwd.is_empty() {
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
                .truncate(),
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

    // "+ 新建终端" + Shell 选择 Popover
    let new_btn = row()
        .key(format!("term-new-{pane_idx}-{tab_idx}"))
        .h(24.0)
        .px(7.0)
        .gap(4.0)
        .radius(5.0)
        .center_y()
        .hover_fill(hexrgb(0xFFFFFF, 0.08))
        .child(icon(&icons::PLUS, 11.5).color(term_muted))
        .child(text("新建").font(type_t11(500.0)).color(term_muted));

    let mut pop_col = col().min_w(180.0).max_w(260.0).py(4.0).gap(2.0);
    if shells.is_empty() {
        pop_col = pop_col.child(
            text("没有可用的 Shell")
                .font(type_xxs12(400.0))
                .color(d.tertiary)
                .px(10.0)
                .py(6.0),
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

    let shell_menu = Popover::new(format!("term-shell-pop-{pane_idx}-{tab_idx}"))
        .label("选择 Shell")
        .trigger(new_btn)
        .open(term.shell_menu_open)
        .placement(Placement::BottomEnd)
        .gutter(6.0)
        .padding(4.0)
        .child(rune_kit::popover::fit_scroll(pop_col).max_h(300.0))
        .on_close(move |s: &mut State| {
            let Some(sid) = s.selected.clone() else { return };
            if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                t.shell_menu_open = false;
            }
        })
        .build(&kit, layers)
        .role("button")
        .label("选择 Shell")
        .focusable(true)
        .on_press(move |s: &mut State| {
            let Some(sid) = s.selected.clone() else { return };
            if s.right_dock
                .terminal_env(&sid)
                .is_none_or(|(_, sh, _)| sh.is_empty())
            {
                s.open_new_terminal_tab(None);
                return;
            }
            if let Some(t) = s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                t.shell_menu_open = !t.shell_menu_open;
            }
        });

    let copy_key = format!("copy-term-{}", term.id);
    let is_copied = s
        .copied_feedback
        .as_ref()
        .is_some_and(|(k, _)| k == &copy_key);
    let raw_for_copy = parse_ansi_lines(&term.raw_output, term_fg)
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join("\n");

    header = header
        .child(shell_menu)
        .child(
            row()
                .key(format!("term-copy-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("复制终端输出")
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .hover_fill(hexrgb(0xFFFFFF, 0.08))
                .child(icon(if is_copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if is_copied { d.success } else { term_muted }))
                .child(text(if is_copied { "已复制" } else { "复制" }).font(type_t11(400.0)).color(if is_copied { d.success } else { term_muted }))
                .on_press_tx(move |s: &mut State, tx| {
                    tx.copy(raw_for_copy.clone());
                    s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                }),
        )
        .child(
            row()
                .key(format!("term-close-pty-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("关闭终端")
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .radius(5.0)
                .center()
                .hover_fill(d.error.alpha(0.22))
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

    // 状态提示条（只读/断连/退出/报错）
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
                .child(text("此页面当前只读。").font(type_t11(400.0)).color(d.warn_label).grow(1.0))
                .child(
                    row()
                        .key(format!("term-takeover-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label("接管输入")
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(5.0)
                        .center()
                        .fill(d.blue)
                        .child(text("接管输入").font(type_t11(500.0)).color(d.inverted_fg))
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
                    text(term.error.as_deref().unwrap_or("连接已断开。").to_string())
                        .font(type_t11(400.0))
                        .color(d.error)
                        .grow(1.0),
                )
                .child(
                    row()
                        .key(format!("term-reconnect-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label("重新连接")
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(5.0)
                        .center()
                        .fill(d.blue)
                        .child(text("重新连接").font(type_t11(500.0)).color(d.inverted_fg))
                        .on_press(move |s: &mut State| {
                            s.reattach_terminal(pane_idx, tab_idx);
                        }),
                ),
        );
    } else if term.state == "exited" {
        let code_str = term.exit_code.map(|c| c.to_string()).unwrap_or_else(|| "?".to_string());
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(5.0)
                .gap(8.0)
                .center_y()
                .fill(hexrgb(0xFFFFFF, 0.06))
                .child(text(format!("进程已退出（{code_str}）")).font(type_t11(400.0)).color(term_muted)),
        );
    } else if let Some(err) = &term.error {
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(5.0)
                .gap(6.0)
                .center_y()
                .fill(d.error_bg)
                .child(icon(&icons::WARNING_TRIANGLE, 12.0).color(d.error))
                .child(text(format!("终端错误：{err}")).font(type_t11(400.0)).color(d.error).wrap().grow(1.0).min_w(0.0)),
        );
    }

    // 滚动终端缓冲区（ANSI 彩色行，stick_bottom: true）
    let parsed = parse_ansi_lines(&term.raw_output, term_fg);
    let mut screen_col = col().w_full().px(10.0).py(8.0).gap(1.0);
    let font = mono_style(12.0, 17.5);
    if parsed.is_empty() || (parsed.len() == 1 && parsed[0].text.is_empty()) {
        let msg = if term.state == "creating" {
            "正在启动…"
        } else {
            "终端就绪，可在下方输入命令并回车执行。"
        };
        screen_col = screen_col.child(text(msg).font(font.clone()).color(term_muted));
    } else {
        for line in parsed {
            let txt = if line.text.is_empty() { " ".to_string() } else { line.text };
            screen_col = screen_col.child(
                text(txt)
                    .font(font.clone())
                    .color(term_fg)
                    .spans(line.spans)
                    .wrap_anywhere()
                    .selectable(true),
            );
        }
    }

    let scroller = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: true })
        .child(screen_col);

    // 底部交互命令栏 + 常用控制键
    let quick_btn = |key_suffix: &'static str, lbl: &'static str, seq: &'static str| {
        row()
            .key(format!("term-ctl-{key_suffix}-{pane_idx}-{tab_idx}"))
            .role("button")
            .label(lbl)
            .focusable(true)
            .h(24.0)
            .px(6.0)
            .radius(5.0)
            .center()
            .fill(hexrgb(0xFFFFFF, 0.06))
            .hover_fill(hexrgb(0xFFFFFF, 0.14))
            .child(text(lbl).font(type_t11(500.0)).color(term_muted))
            .on_press(move |s: &mut State| send_terminal_raw(s, pane_idx, tab_idx, seq))
    };

    let input_bar = row()
        .w_full()
        .min_h(36.0)
        .px(10.0)
        .py(5.0)
        .gap(6.0)
        .center_y()
        .fill(term_bar)
        .border_sides([0.8, 0.0, 0.0, 0.0], term_border)
        .child(text("$").font(mono_style(12.5, 18.0)).color(hexrgb(0x7EC699, 1.0)))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(8.0)
                .radius(6.0)
                .center_y()
                .fill(hexrgb(0x000000, 0.28))
                .border(0.8, term_border)
                .child(
                    text_input(&term.input_edit, mono_style(12.0, 18.0))
                        .key(format!("term-cmd-{pane_idx}-{tab_idx}"))
                        .label("终端命令输入")
                        .color(term_fg)
                        .placeholder("输入命令并按回车执行…", term_muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(move |s: &mut State| {
                            let sid = s.selected.clone().unwrap_or_default();
                            match s.right_dock.terminal_mut(&sid, pane_idx, tab_idx) {
                                Some(t) => &mut t.input_edit,
                                None => &mut s.orphan_edit,
                            }
                        })
                        .on_submit(move |s: &mut State, _tx| submit_terminal_input(s, pane_idx, tab_idx)),
                ),
        )
        .child(quick_btn("sigint", "Ctrl+C", "\x03"))
        .child(quick_btn("eof", "Ctrl+D", "\x04"))
        .child(quick_btn("tab", "Tab", "\t"))
        .child(
            row()
                .key(format!("term-send-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("发送命令")
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .radius(5.0)
                .center()
                .fill(d.blue)
                .child(text("执行").font(type_t11(500.0)).color(d.inverted_fg))
                .on_press(move |s: &mut State| submit_terminal_input(s, pane_idx, tab_idx)),
        );

    body.child(scroller).child(input_bar).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_sgr_colors_and_bold() {
        let fg = hexrgb(0xFFFFFF, 1.0);
        let lines = parse_ansi_lines("ok \x1b[1;32mpass\x1b[0m end\n\x1b[91merr\x1b[39m", fg);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "ok pass end");
        assert_eq!(lines[0].spans.len(), 1);
        assert_eq!(lines[0].spans[0].start, 3);
        assert_eq!(lines[0].spans[0].end, 7);
        assert_eq!(lines[0].spans[0].weight, Some(600.0));
        assert_eq!(lines[0].spans[0].color, Some(ansi_base_color(2, false)));
        assert_eq!(lines[1].text, "err");
        assert_eq!(lines[1].spans[0].color, Some(ansi_base_color(1, true)));
    }

    #[test]
    fn ansi_cr_backspace_osc_and_clear() {
        let fg = hexrgb(0xFFFFFF, 1.0);
        let raw = "\x1b]0;win-title\x07old line\x1b[2J10%\r50%\nabc\x08d";
        let lines = parse_ansi_lines(raw, fg);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "50%");
        assert_eq!(lines[1].text, "abd");
    }

    #[test]
    fn ansi_utf8_cap_preserves_boundaries() {
        let mut s = "中文第一行\n中文第二行\n".repeat(120);
        cap_utf8_tail(&mut s, 64);
        assert!(s.len() <= 64);
        assert!(std::str::from_utf8(s.as_bytes()).is_ok());
    }
}
