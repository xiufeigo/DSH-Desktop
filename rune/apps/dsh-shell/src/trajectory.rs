//! Wave 3 执行轨迹视图（对标 @deepseek-ai/dsh-client-ui-trajectory）：
//! TrajectoryToolbar + 50px 3-lane Timeline (TTFT/Decode split) + Turn-grouped Table + Resizable Inspector。

use crate::theme::{dsw, type_t10, type_t11, type_xs13, type_xxs12};
use crate::{State, abs_time, fmt_tokens, icons};
use dsh_session::reduce::{TrajKind, TrajectoryEntry};
use rune::tok::TextStyle;
use rune::{Color, Cursor, Drag, El, Phase, ScrollSpec, TextEdit, col, el, icon, row, spacer, text, text_input};
use std::collections::BTreeMap;

fn mono(size: f32, lh: f32) -> TextStyle {
    TextStyle::new(size, 400.0).mono().lh(lh)
}

fn kind_badge(kind: TrajKind, is_error: bool, dark: bool) -> (&'static str, Color) {
    let d = dsw(dark);
    if is_error {
        return ("失败", d.error);
    }
    match kind {
        TrajKind::Request => ("请求", d.blue),
        TrajKind::System => ("系统", d.tertiary),
        TrajKind::User => ("用户", d.blue),
        TrajKind::Context => ("上下文", d.caption),
        TrajKind::Compacted => ("压缩", d.warn_label),
        TrajKind::Assistant => ("助手", d.secondary),
        TrajKind::Tool => ("工具", d.success),
        TrajKind::Subtool => ("子调用", d.blue),
    }
}

fn lane_of(kind: TrajKind) -> usize {
    match kind {
        TrajKind::System | TrajKind::User | TrajKind::Context | TrajKind::Compacted | TrajKind::Request => 0,
        TrajKind::Assistant => 1,
        TrajKind::Tool | TrajKind::Subtool => 2,
    }
}

fn matches_query(e: &TrajectoryEntry, q_lower: &str) -> bool {
    if q_lower.is_empty() {
        return true;
    }
    e.label.to_ascii_lowercase().contains(q_lower)
        || e.preview.to_ascii_lowercase().contains(q_lower)
        || e.inline_result.to_ascii_lowercase().contains(q_lower)
        || e.args_json.to_ascii_lowercase().contains(q_lower)
        || e.result_text.to_ascii_lowercase().contains(q_lower)
        || e.model.to_ascii_lowercase().contains(q_lower)
}

fn fmt_ms_dur(start_ms: u64, end_ms: u64) -> String {
    if start_ms == 0 || end_ms <= start_ms {
        return String::new();
    }
    let ms = end_ms - start_ms;
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        format!("{:.2}s", ms as f64 / 1000.0)
    }
}

fn collect_turn_keys(entries: &[&TrajectoryEntry]) -> Vec<u64> {
    let mut keys = Vec::new();
    for e in entries {
        let tk = e.turn.unwrap_or(0);
        if !keys.contains(&tk) {
            keys.push(tk);
        }
    }
    keys
}

fn trajectory_toolbar(s: &State, visible_turns: &[u64]) -> El {
    let d = dsw(s.dark);
    let seq_mode = s.traj_mode_sequence;
    let all_collapsed = !visible_turns.is_empty() && visible_turns.iter().all(|k| s.collapsed_turns.contains(k));
    let turns_toggle_list = visible_turns.to_vec();
    let zoom_pct = format!("{:.0}%", s.traj_zoom * 100.0);

    let mode_btn = |key: &'static str, label: &'static str, active: bool, next_seq: bool| {
        row()
            .key(key)
            .role("button")
            .label(label)
            .focusable(true)
            .h(24.0)
            .px(8.0)
            .radius(5.0)
            .center_y()
            .fill(if active { d.elevated_fill } else { Color::TRANSPARENT })
            .hover_fill(if active { d.elevated_fill } else { d.hover })
            .child(
                text(label)
                    .font(type_t11(if active { 500.0 } else { 400.0 }))
                    .color(if active { d.text } else { d.secondary }),
            )
            .on_press(move |s: &mut State| {
                s.traj_mode_sequence = next_seq;
            })
    };

    let mut search_box = row()
        .w(200.0)
        .min_w(200.0)
        .h(26.0)
        .px(8.0)
        .gap(5.0)
        .radius(6.0)
        .center_y()
        .fill(d.input)
        .border(0.8, d.border_l2)
        .child(icon(&icons::SEARCH, 12.0).color(d.tertiary))
        .child(
            text_input(&s.traj_search_edit, type_xxs12(400.0))
                .key("traj-search")
                .label("搜索轨迹")
                .grow(1.0)
                .min_w(0.0)
                .color(d.text)
                .placeholder("过滤步骤/参数…", d.caption)
                .on_edit(|s: &mut State| &mut s.traj_search_edit),
        );
    if !s.traj_search_edit.text.is_empty() {
        search_box = search_box.child(
            row()
                .key("traj-search-clear")
                .role("button")
                .label("清除搜索")
                .focusable(true)
                .w(18.0)
                .h(18.0)
                .radius(4.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CLOSE, 10.0).color(d.tertiary))
                .on_press(|s: &mut State| {
                    s.traj_search_edit = TextEdit::default();
                }),
        );
    }

    row()
        .key("traj-toolbar")
        .w_full()
        .min_h(36.0)
        .px(12.0)
        .py(5.0)
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .fill(d.base)
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(
            row()
                .px(2.0)
                .py(2.0)
                .gap(2.0)
                .radius(7.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l1)
                .child(mode_btn("traj-mode-dur", "耗时", !seq_mode, false))
                .child(mode_btn("traj-mode-seq", "序次", seq_mode, true)),
        )
        .child(
            row()
                .key("traj-toggle-turns")
                .role("button")
                .label(if all_collapsed { "展开全部回合" } else { "折叠全部回合" })
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .border(0.8, d.border_l1)
                .child(icon(&icons::CHEVRONS_UP_DOWN, 11.5).color(d.secondary))
                .child(text(if all_collapsed { "展开回合" } else { "折叠回合" }).font(type_t11(500.0)).color(d.secondary))
                .on_press(move |s: &mut State| {
                    if all_collapsed {
                        s.collapsed_turns.clear();
                    } else {
                        for k in &turns_toggle_list {
                            s.collapsed_turns.insert(*k);
                        }
                    }
                }),
        )
        .child(
            row()
                .key("traj-toggle-details")
                .role("button")
                .label(if s.traj_calls_collapsed { "展开行内摘要" } else { "收起行内摘要" })
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .border(0.8, d.border_l1)
                .child(
                    text(if s.traj_calls_collapsed { "显示详情" } else { "精简行" })
                        .font(type_t11(500.0))
                        .color(d.secondary),
                )
                .on_press(|s: &mut State| {
                    s.traj_calls_collapsed = !s.traj_calls_collapsed;
                }),
        )
        .child(
            row()
                .h(26.0)
                .px(4.0)
                .gap(2.0)
                .radius(6.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.8, d.border_l1)
                .child(
                    row()
                        .key("traj-zoom-out")
                        .role("button")
                        .label("缩小时间轴")
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(text("-").font(type_xxs12(600.0)).color(d.secondary))
                        .on_press(|s: &mut State| {
                            s.traj_zoom = (s.traj_zoom / 1.5).max(1.0);
                        }),
                )
                .child(
                    row()
                        .key("traj-zoom-reset")
                        .role("button")
                        .label("重置缩放")
                        .focusable(true)
                        .h(20.0)
                        .px(5.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(text(zoom_pct).font(type_t10(500.0)).color(d.tertiary))
                        .on_press(|s: &mut State| {
                            s.traj_zoom = 1.0;
                        }),
                )
                .child(
                    row()
                        .key("traj-zoom-in")
                        .role("button")
                        .label("放大时间轴")
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(text("+").font(type_xxs12(600.0)).color(d.secondary))
                        .on_press(|s: &mut State| {
                            s.traj_zoom = (s.traj_zoom * 1.5).min(8.0);
                        }),
                ),
        )
        .child(search_box)
        .into()
}

fn three_lane_timeline(s: &State, entries: &[&TrajectoryEntry]) -> El {
    let d = dsw(s.dark);
    let mut box_el = col()
        .key("traj-timeline-bar")
        .w_full()
        .h(50.0)
        .px(12.0)
        .py(2.0)
        .gap(1.0)
        .fill(d.layer_1)
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l2);

    if entries.is_empty() {
        return box_el
            .center()
            .child(text("无时间轴跨度数据").font(type_t10(400.0)).color(d.caption))
            .into();
    }

    // 计算全局时间窗口及 zoom 窗口 [win_s, win_e] in [0.0, 1.0]。
    let n = entries.len();
    let has_ts = !s.traj_mode_sequence && entries.iter().any(|e| e.start_ms > 0);
    let (t_min, t_span) = if has_ts {
        let min_t = entries.iter().filter(|e| e.start_ms > 0).map(|e| e.start_ms).min().unwrap_or(0);
        let max_t = entries
            .iter()
            .map(|e| e.end_ms.max(e.start_ms))
            .max()
            .unwrap_or(min_t + 1);
        (min_t, max_t.saturating_sub(min_t).max(1))
    } else {
        (0, n.max(1) as u64)
    };

    let norm_range = |i: usize, e: &TrajectoryEntry| -> (f32, f32) {
        if has_ts && e.start_ms > 0 {
            let s0 = e.start_ms.saturating_sub(t_min) as f32 / t_span as f32;
            let e0 = (e.end_ms.max(e.start_ms)).saturating_sub(t_min) as f32 / t_span as f32;
            let w = (e0 - s0).max(0.008);
            (s0.clamp(0.0, 0.992), (s0 + w).min(1.0))
        } else {
            let s0 = i as f32 / n as f32;
            let e0 = (i + 1) as f32 / n as f32;
            (s0, e0)
        }
    };

    let win_len = (1.0 / s.traj_zoom.max(1.0)).clamp(0.1, 1.0);
    let center = s
        .traj_selected
        .and_then(|sel_id| entries.iter().enumerate().find(|(_, e)| e.id == sel_id))
        .map(|(i, e)| {
            let (a, b) = norm_range(i, e);
            (a + b) * 0.5
        })
        .unwrap_or(0.0);
    let win_s = (center - win_len * 0.5).clamp(0.0, 1.0 - win_len);
    let win_e = win_s + win_len;

    let lane_names = ["输入", "模型", "工具"];
    for (lane_idx, lane_name) in lane_names.iter().enumerate() {
        let mut spans: Vec<(f32, f32, &TrajectoryEntry)> = Vec::new();
        for (i, &e) in entries.iter().enumerate() {
            if lane_of(e.kind) != lane_idx {
                continue;
            }
            let (a, b) = norm_range(i, e);
            if b < win_s || a > win_e {
                continue;
            }
            let na = ((a - win_s) / win_len).clamp(0.0, 1.0);
            let nb = ((b - win_s) / win_len).clamp(na, 1.0);
            spans.push((na, nb, e));
        }

        let mut track = row().grow(1.0).min_w(0.0).h(15.0).center_y();
        let mut cursor = 0.0f32;
        for (sa, sb, e) in spans {
            let sa_c = sa.max(cursor);
            let gap = (sa_c - cursor).max(0.0);
            if gap > 0.0005 {
                track = track.child(el().grow(gap * 1000.0).h(1.0));
            }
            let width_f = (sb - sa_c).max(0.008);
            let eid = e.id;
            let selected = s.traj_selected == Some(eid);
            let dur_s = fmt_ms_dur(e.start_ms, e.end_ms);
            let tip = if dur_s.is_empty() {
                e.label.clone()
            } else {
                format!("{} ({dur_s})", e.label)
            };

            let span_el: El = if lane_idx == 1 {
                // 模型通道：若具 ttft_ms，左浅右深区分 TTFT + Decode
                let total_ms = e.end_ms.saturating_sub(e.start_ms);
                let ttft_frac = e
                    .ttft_ms
                    .filter(|&tt| total_ms > 0 && tt > 0 && tt < total_ms)
                    .map(|tt| (tt as f32 / total_ms as f32).clamp(0.08, 0.92));
                if let Some(tf) = ttft_frac {
                    row()
                        .key(format!("traj-span-{eid}"))
                        .role("button")
                        .label(tip)
                        .focusable(true)
                        .grow(width_f * 1000.0)
                        .min_w(6.0)
                        .h(11.0)
                        .radius(2.5)
                        .clip_rounded(2.5)
                        .border(if selected { 1.2 } else { 0.0 }, d.text)
                        .child(el().grow(tf * 100.0).h_full().fill(d.blue.alpha(if selected { 0.55 } else { 0.35 })))
                        .child(el().grow((1.0 - tf) * 100.0).h_full().fill(d.blue.alpha(if selected { 1.0 } else { 0.85 })))
                        .on_press(move |s: &mut State| {
                            s.traj_selected = Some(eid);
                            s.traj_inspector_tab = 0;
                        })
                        .into()
                } else {
                    row()
                        .key(format!("traj-span-{eid}"))
                        .role("button")
                        .label(tip)
                        .focusable(true)
                        .grow(width_f * 1000.0)
                        .min_w(5.0)
                        .h(11.0)
                        .radius(2.5)
                        .fill(d.blue.alpha(if selected { 1.0 } else { 0.78 }))
                        .border(if selected { 1.2 } else { 0.0 }, d.text)
                        .on_press(move |s: &mut State| {
                            s.traj_selected = Some(eid);
                            s.traj_inspector_tab = 0;
                        })
                        .into()
                }
            } else {
                let colr = match lane_idx {
                    0 => match e.kind {
                        TrajKind::User => d.blue.alpha(0.65),
                        TrajKind::Request => d.caption,
                        TrajKind::Compacted => d.warn,
                        _ => d.secondary.alpha(0.45),
                    },
                    _ => {
                        if e.is_error {
                            d.error
                        } else if e.kind == TrajKind::Subtool {
                            d.blue.alpha(0.82)
                        } else {
                            d.success.alpha(0.78)
                        }
                    }
                };
                row()
                    .key(format!("traj-span-{eid}"))
                    .role("button")
                    .label(tip)
                    .focusable(true)
                    .grow(width_f * 1000.0)
                    .min_w(5.0)
                    .h(11.0)
                    .radius(2.5)
                    .fill(if selected { colr } else { colr.alpha(0.85) })
                    .border(if selected { 1.2 } else { 0.0 }, d.text)
                    .on_press(move |s: &mut State| {
                        s.traj_selected = Some(eid);
                        s.traj_inspector_tab = 0;
                    })
                    .into()
            };
            track = track.child(span_el);
            cursor = sb.max(sa_c + width_f);
        }
        if cursor < 1.0 {
            track = track.child(el().grow((1.0 - cursor) * 1000.0).h(1.0));
        }

        box_el = box_el.child(
            row()
                .w_full()
                .h(15.0)
                .gap(8.0)
                .center_y()
                .child(text(*lane_name).font(type_t10(500.0)).color(d.caption).w(26.0))
                .child(track),
        );
    }

    box_el.into()
}

fn render_inspector_drawer(s: &State, entry: &TrajectoryEntry) -> El {
    let d = dsw(s.dark);
    let (klabel, kcol) = kind_badge(entry.kind, entry.is_error, s.dark);
    let dur_s = fmt_ms_dur(entry.start_ms, entry.end_ms);
    let tabs: Vec<(&'static str, usize)> = match entry.kind {
        TrajKind::Tool | TrajKind::Subtool => vec![("参数", 0), ("结果", 1), ("原始 JSON", 2)],
        TrajKind::Assistant => vec![("正文", 0), ("推理", 1), ("用量", 2)],
        _ => vec![("内容", 0), ("原始 JSON", 1)],
    };
    let active_tab = tabs.iter().find(|(_, id)| *id == s.traj_inspector_tab).map(|(_, id)| *id).unwrap_or(0);

    let mut tab_bar = row()
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(4.0)
        .center_y()
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1);
    for (tname, tid) in &tabs {
        let on = *tid == active_tab;
        let tid_c = *tid;
        tab_bar = tab_bar.child(
            row()
                .key(format!("traj-insp-tab-{tid_c}"))
                .role("button")
                .label(*tname)
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .radius(5.0)
                .center_y()
                .fill(if on { d.hover } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .child(text(*tname).font(type_t11(if on { 600.0 } else { 400.0 })).color(if on { d.text } else { d.tertiary }))
                .on_press(move |s: &mut State| {
                    s.traj_inspector_tab = tid_c;
                }),
        );
    }

    let body_content: El = match (entry.kind, active_tab) {
        (TrajKind::Tool | TrajKind::Subtool, 0) => {
            let txt = if entry.args_json.is_empty() { "（无参数）" } else { &entry.args_json };
            inspector_copy_text(s, entry.id, active_tab, txt, true)
        }
        (TrajKind::Tool | TrajKind::Subtool, 1) => {
            let txt = if entry.result_text.is_empty() { "（尚无结果）" } else { &entry.result_text };
            inspector_copy_text(s, entry.id, active_tab, txt, true)
        }
        (TrajKind::Assistant, 0) => {
            let txt = if entry.raw_json.is_empty() { "（仅含推理或工具调用）" } else { &entry.raw_json };
            inspector_copy_text(s, entry.id, active_tab, txt, false)
        }
        (TrajKind::Assistant, 1) => {
            let txt = if entry.reasoning_text.is_empty() { "（无推理文本）" } else { &entry.reasoning_text };
            inspector_copy_text(s, entry.id, active_tab, txt, false)
        }
        (TrajKind::Assistant, 2) => {
            let ttft_s = entry.ttft_ms.map(|m| format!("{m}ms")).unwrap_or_else(|| "—".to_string());
            let total_s = if dur_s.is_empty() { "—".to_string() } else { dur_s.clone() };
            col()
                .w_full()
                .px(12.0)
                .py(12.0)
                .gap(8.0)
                .child(insp_kv("TTFT 首字延迟", &ttft_s, d))
                .child(insp_kv("Step 总耗时", &total_s, d))
                .child(insp_kv("输入 Tokens", &fmt_tokens(entry.input_tokens), d))
                .child(insp_kv("缓存读取", &fmt_tokens(entry.cache_read), d))
                .child(insp_kv("缓存写入", &fmt_tokens(entry.cache_write), d))
                .child(insp_kv("输出 Tokens", &fmt_tokens(entry.output_tokens), d))
                .into()
        }
        (_, 1) => {
            let txt = if entry.raw_json.is_empty() { &entry.preview } else { &entry.raw_json };
            inspector_copy_text(s, entry.id, active_tab, txt, true)
        }
        _ => {
            let txt = if entry.raw_json.is_empty() { &entry.preview } else { &entry.raw_json };
            inspector_copy_text(s, entry.id, active_tab, txt, false)
        }
    };

    let drawer = col()
        .key(format!("traj-inspector-{}", entry.id))
        .w(s.traj_inspector_w)
        .h_full()
        .fill(d.sidebar)
        .border_sides([0.0, 0.0, 0.0, 0.8], d.border_l2)
        .child(
            row()
                .w_full()
                .px(12.0)
                .py(9.0)
                .gap(7.0)
                .center_y()
                .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                .child(
                    row()
                        .px(6.0)
                        .py(2.0)
                        .radius(4.0)
                        .fill(kcol.alpha(0.16))
                        .child(text(klabel).font(type_t11(600.0)).color(kcol)),
                )
                .child(text(entry.label.clone()).font(type_xs13(600.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
                .child(if dur_s.is_empty() { el() } else { text(dur_s).font(type_t11(400.0)).color(d.caption).into() })
                .child(
                    row()
                        .key("traj-insp-close")
                        .role("button")
                        .label("关闭检查器")
                        .focusable(true)
                        .w(24.0)
                        .h(24.0)
                        .radius(6.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 12.0).color(d.secondary))
                        .on_press(|s: &mut State| {
                            s.traj_selected = None;
                        }),
                ),
        )
        .child(tab_bar)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(body_content),
        );

    let handle = el()
        .key("traj-inspector-resize")
        .w(4.0)
        .h_full()
        .fill(d.base)
        .cursor(Cursor::ResizeEw)
        .on_drag(|s: &mut State, drag: &mut Drag, _tx| match drag.phase {
            Phase::Down => s.traj_inspector_drag_start_w = s.traj_inspector_w,
            Phase::Move | Phase::Up => {
                if drag.cancelled() {
                    s.traj_inspector_w = s.traj_inspector_drag_start_w;
                } else {
                    s.traj_inspector_w = (s.traj_inspector_drag_start_w - drag.dx).clamp(280.0, 640.0);
                }
            }
        });

    row().h_full().child(handle).child(drawer).into()
}

fn insp_kv(k: &str, v: &str, d: crate::theme::Dsw) -> El {
    row()
        .w_full()
        .center_y()
        .child(text(k).font(type_xxs12(400.0)).color(d.tertiary))
        .child(spacer())
        .child(text(v).font(type_xxs12(500.0)).color(d.text))
        .into()
}

fn inspector_copy_text(s: &State, entry_id: u64, tab: usize, txt: &str, monospace: bool) -> El {
    let d = dsw(s.dark);
    let ckey = format!("traj-insp-copy-{entry_id}-{tab}");
    let copied = s.copied_feedback.as_ref().is_some_and(|(k, _)| *k == ckey);
    let payload = txt.to_string();
    let style = if monospace { mono(11.5, 16.5) } else { type_xxs12(400.0) };

    col()
        .w_full()
        .px(12.0)
        .py(12.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .child(spacer())
                .child(
                    row()
                        .key(ckey.clone())
                        .role("button")
                        .label("复制内容")
                        .focusable(true)
                        .h(22.0)
                        .px(7.0)
                        .gap(4.0)
                        .radius(5.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .border(0.8, d.border_l1)
                        .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if copied { d.success } else { d.tertiary }))
                        .child(text(if copied { "已复制" } else { "复制" }).font(type_t11(500.0)).color(if copied { d.success } else { d.tertiary }))
                        .on_press_tx(move |s: &mut State, tx| {
                            tx.copy(payload.clone());
                            s.copied_feedback = Some((ckey.clone(), s.last_clock + 1.5));
                        }),
                ),
        )
        .child(text(txt).font(style).color(d.secondary).w_full().wrap().selectable(true))
        .into()
}

pub(crate) fn trajectory_view(s: &State, _layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let q = s.traj_search_edit.text.trim().to_ascii_lowercase();
    let filtered: Vec<&TrajectoryEntry> = s
        .timeline
        .trajectory
        .iter()
        .filter(|e| matches_query(e, &q))
        .collect();
    let turn_keys = collect_turn_keys(&filtered);

    // 按 turn 分组（保持时间正序）。
    let mut grouped: BTreeMap<u64, Vec<&TrajectoryEntry>> = BTreeMap::new();
    for &e in &filtered {
        grouped.entry(e.turn.unwrap_or(0)).or_default().push(e);
    }

    let mut table = col().w_full().px(12.0).py(8.0).gap(3.0);
    for tkey in &turn_keys {
        let Some(members) = grouped.get(tkey) else {
            continue;
        };
        let collapsed = s.collapsed_turns.contains(tkey);
        let arrow = if collapsed { &icons::TRIANGLE_RIGHT } else { &icons::TRIANGLE_DOWN };
        let title = if *tkey == 0 {
            "会话引导 / 系统上下文".to_string()
        } else {
            format!("回合 {tkey}")
        };
        let total_tok: u64 = members.iter().map(|m| m.input_tokens + m.output_tokens).sum();
        let meta_s = if total_tok > 0 {
            format!("{} 步 · {} tok", members.len(), fmt_tokens(total_tok))
        } else {
            format!("{} 步", members.len())
        };
        let tk = *tkey;

        table = table.child(
            col()
                .key(format!("traj-turn-hdr-{tk}"))
                .w_full()
                .pt(6.0)
                .child(
                    row()
                        .role("button")
                        .label(format!("{title} ({meta_s})"))
                        .focusable(true)
                        .w_full()
                        .h(26.0)
                        .px(6.0)
                        .gap(6.0)
                        .radius(6.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(icon(arrow, 12.0).color(d.tertiary))
                        .child(text(title).font(type_xxs12(600.0)).color(d.text))
                        .child(text(meta_s).font(type_t11(400.0)).color(d.caption))
                        .child(spacer())
                        .on_press(move |s: &mut State| {
                            if !s.collapsed_turns.remove(&tk) {
                                s.collapsed_turns.insert(tk);
                            }
                        }),
                )
                .child(el().w_full().h(0.8).fill(d.border_l1)),
        );

        if collapsed {
            continue;
        }

        for e in members {
            let eid = e.id;
            let selected = s.traj_selected == Some(eid);
            let ts = abs_time(e.start_ms);
            let dur_s = fmt_ms_dur(e.start_ms, e.end_ms);

            if e.kind == TrajKind::Request {
                table = table.child(
                    row()
                        .key(format!("traj-req-{eid}"))
                        .role("button")
                        .label(e.label.clone())
                        .focusable(true)
                        .w_full()
                        .h(22.0)
                        .px(10.0)
                        .gap(8.0)
                        .radius(5.0)
                        .center_y()
                        .fill(if selected { d.blue_bg } else { d.layer_1 })
                        .hover_fill(d.hover)
                        .child(el().grow(1.0).h(0.8).fill(d.border_l1))
                        .child(text(format!("{} · {}", e.label, e.preview)).font(type_t10(500.0)).color(d.blue))
                        .child(el().grow(1.0).h(0.8).fill(d.border_l1))
                        .on_press(move |s: &mut State| {
                            s.traj_selected = Some(eid);
                            s.traj_inspector_tab = 0;
                        }),
                );
                continue;
            }

            let (klabel, kcol) = kind_badge(e.kind, e.is_error, s.dark);
            let indent = if e.kind == TrajKind::Subtool { 16.0 } else { 0.0 };
            let mut left_col = row()
                .w(210.0)
                .pl(indent)
                .gap(6.0)
                .center_y()
                .child(text(ts).font(type_t10(400.0)).color(d.caption).w(40.0))
                .child(
                    row()
                        .px(5.0)
                        .py(1.0)
                        .radius(4.0)
                        .fill(kcol.alpha(0.14))
                        .child(text(klabel).font(type_t10(600.0)).color(kcol)),
                )
                .child(text(e.label.clone()).font(type_xxs12(500.0)).color(d.text).truncate().grow(1.0).min_w(0.0));

            if e.is_error {
                left_col = left_col.child(icon(&icons::CLOSE_CIRCLE_FILL, 11.0).color(d.error));
            }

            let right_preview = if s.traj_calls_collapsed {
                e.label.clone()
            } else if !e.inline_result.is_empty() && !e.preview.is_empty() {
                format!("{}  →  {}", e.preview, e.inline_result)
            } else if !e.preview.is_empty() {
                e.preview.clone()
            } else {
                e.inline_result.clone()
            };

            let mut row_el = row()
                .key(format!("traj-row-{eid}"))
                .role("button")
                .label(format!("{klabel} {}", e.label))
                .focusable(true)
                .w_full()
                .min_h(26.0)
                .px(8.0)
                .py(3.0)
                .gap(10.0)
                .radius(6.0)
                .center_y()
                .fill(if selected { d.blue_bg.alpha(0.60) } else { Color::TRANSPARENT })
                .border(if selected { 0.8 } else { 0.0 }, d.blue.alpha(0.45))
                .hover_fill(if selected { d.blue_bg.alpha(0.72) } else { d.hover })
                .child(left_col)
                .child(
                    text(right_preview)
                        .font(mono(11.5, 16.0))
                        .color(d.secondary)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                );

            if e.input_tokens + e.output_tokens > 0 {
                row_el = row_el.child(
                    text(fmt_tokens(e.input_tokens + e.output_tokens))
                        .font(type_t10(400.0))
                        .color(d.caption),
                );
            }
            if !dur_s.is_empty() {
                row_el = row_el.child(text(dur_s).font(type_t10(400.0)).color(d.tertiary).w(46.0));
            }

            table = table.child(row_el.on_press(move |s: &mut State| {
                s.traj_selected = Some(eid);
                s.traj_inspector_tab = 0;
            }));
        }
    }

    if filtered.is_empty() {
        table = table.child(
            row()
                .w_full()
                .pt(64.0)
                .center()
                .child(
                    text(if s.timeline.trajectory.is_empty() {
                        "本会话暂无 Trajectory 记录"
                    } else {
                        "没有匹配的轨迹条目"
                    })
                    .font(type_xs13(400.0))
                    .color(d.tertiary),
                ),
        );
    }

    let left_pane = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(trajectory_toolbar(s, &turn_keys))
        .child(three_lane_timeline(s, &filtered))
        .child(
            col()
                .key("trajectory-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(table),
        );

    let mut split = row().key("trajectory-view").w_full().grow(1.0).min_h(0.0).child(left_pane);
    if let Some(sel_id) = s.traj_selected
        && let Some(entry) = s.timeline.trajectory.iter().find(|e| e.id == sel_id)
    {
        split = split.child(render_inspector_drawer(s, entry));
    }

    split.into()
}
