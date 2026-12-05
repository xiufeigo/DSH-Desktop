//! Wave 3 执行轨迹视图（对标 @deepseek-ai/dsh-client-ui-trajectory）：
//! TrajectoryToolbar + 50px 3-lane Timeline (TTFT/Decode split) + Turn-grouped Table + Resizable Inspector。

use crate::theme::{dsw, hexrgb, type_t10, type_t11, type_xs13, type_xxs12};
use crate::{State, abs_time, fmt_tokens, icons};
use dsh_session::reduce::{TrajKind, TrajectoryEntry};
use rune::tok::TextStyle;
use rune::{Color, Cursor, Drag, El, Phase, ScrollSpec, TextEdit, col, el, icon, row, spacer, text, text_input};
use std::collections::BTreeMap;

fn mono(size: f32, lh: f32) -> TextStyle {
    TextStyle::new(size, 400.0).mono().lh(lh)
}

fn role_color(kind: TrajKind, is_error: bool, dark: bool) -> Color {
    let d = dsw(dark);
    if is_error {
        return d.error;
    }
    match kind {
        TrajKind::Assistant => hexrgb(if dark { 0x8b5cf6 } else { 0x7c3aed }, 1.0),
        TrajKind::Context => d.success,
        TrajKind::Compacted | TrajKind::Tool | TrajKind::Subtool => d.warn_label,
        TrajKind::User => d.blue,
        TrajKind::System | TrajKind::Request => d.secondary,
    }
}

fn kind_badge(kind: TrajKind, is_error: bool, dark: bool, loc: &str) -> (&'static str, Color) {
    let c = role_color(kind, is_error, dark);
    if is_error {
        return (crate::i18n::tr(loc, "失败", "Error"), c);
    }
    let lbl = match kind {
        TrajKind::Request => crate::i18n::tr(loc, "请求", "Req"),
        TrajKind::System => crate::i18n::tr(loc, "系统", "Sys"),
        TrajKind::User => crate::i18n::tr(loc, "用户", "User"),
        TrajKind::Context => crate::i18n::tr(loc, "上下文", "Ctx"),
        TrajKind::Compacted => crate::i18n::tr(loc, "压缩", "Comp"),
        TrajKind::Assistant => crate::i18n::tr(loc, "助手", "Asst"),
        TrajKind::Tool => crate::i18n::tr(loc, "工具", "Tool"),
        TrajKind::Subtool => crate::i18n::tr(loc, "子调用", "Sub"),
    };
    (lbl, c)
}

fn lane_of(kind: TrajKind) -> usize {
    match kind {
        TrajKind::System | TrajKind::User | TrajKind::Context | TrajKind::Request => 0,
        TrajKind::Assistant | TrajKind::Compacted => 1,
        TrajKind::Tool | TrajKind::Subtool => 2,
    }
}

fn localized_traj_label(e: &TrajectoryEntry, locale: &str) -> String {
    let en = crate::i18n::is_en(locale);
    if !en {
        match e.label.as_str() {
            "System Prompt" => return "系统提示词".to_string(),
            "User" => return "用户".to_string(),
            "Compacted" => return "上下文压缩".to_string(),
            s0 => {
                if let Some(rest) = s0.strip_prefix("Request #") {
                    return format!("请求 #{rest}");
                }
                if let Some(rest) = s0.strip_prefix("Assistant (step ")
                    && let Some(step) = rest.strip_suffix(')')
                {
                    return format!("助手（第 {step} 步）");
                }
                if let Some(rest) = s0.strip_prefix("Compacted (") {
                    return format!("上下文压缩 ({rest}");
                }
            }
        }
        crate::tools::localize_cap_suffix(&e.label, locale)
    } else {
        if let Some(rest) = e.label.strip_prefix("[调用 ")
            && let Some(tool) = rest.strip_suffix(']')
        {
            return format!("[call {tool}]");
        }
        crate::timeline::localize_reducer_text(&e.label, locale)
    }
}

fn localized_traj_preview(raw: &str, locale: &str) -> String {
    let cleaned = crate::tools::strip_ansi(raw);
    let cap_loc = crate::tools::localize_cap_suffix(&cleaned, locale);
    if !crate::i18n::is_en(locale) {
        return cap_loc;
    }
    if let Some(rest) = cap_loc.strip_prefix("[调用 ")
        && let Some(tool) = rest.strip_suffix(']')
    {
        return format!("[call {tool}]");
    }
    crate::timeline::localize_reducer_text(&cap_loc, locale)
}

/// Piecewise idle-gap compression for 3-lane timeline (shared between span rendering and brush selection).
/// Any uncovered gap strictly larger than `gap_threshold_ms` is compressed to `gap_threshold_ms`.
pub(crate) fn compress_timeline_coords(spans: &[(u64, u64)], gap_threshold_ms: u64) -> (Vec<(f32, f32)>, f32) {
    let n = spans.len();
    if n == 0 {
        return (Vec::new(), 0.0);
    }
    let valid: Vec<(u64, u64)> = spans
        .iter()
        .filter(|(s, _)| *s > 0)
        .map(|(s, e)| (*s, (*e).max(*s)))
        .collect();
    if valid.is_empty() {
        let out = (0..n)
            .map(|i| (i as f32 / n as f32, (i + 1) as f32 / n as f32))
            .collect();
        return (out, n as f32);
    }

    let mut sorted = valid;
    sorted.sort_by_key(|&(s, e)| (s, e));
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (s, e) in sorted {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }

    let min_t = merged[0].0;
    let mut segs: Vec<(u64, u64, f64, f64)> = Vec::with_capacity(merged.len() * 2);
    let mut comp_cursor = 0.0f64;
    let mut prev_end = min_t;
    for (s, e) in merged {
        if s > prev_end {
            let raw_gap = s - prev_end;
            let comp_gap = if gap_threshold_ms > 0 && raw_gap > gap_threshold_ms {
                gap_threshold_ms
            } else {
                raw_gap
            } as f64;
            segs.push((prev_end, s, comp_cursor, comp_cursor + comp_gap));
            comp_cursor += comp_gap;
        }
        let dur = e.saturating_sub(s) as f64;
        segs.push((s, e, comp_cursor, comp_cursor + dur));
        comp_cursor += dur;
        prev_end = e;
    }
    let total_comp = comp_cursor.max(1.0);

    let map_ts = |t: u64| -> f32 {
        if t <= min_t {
            return 0.0;
        }
        for &(os, oe, cs, ce) in &segs {
            if t <= oe {
                if oe == os {
                    return (cs / total_comp) as f32;
                }
                let ratio = (t.saturating_sub(os)) as f64 / (oe - os) as f64;
                return ((cs + ratio * (ce - cs)) / total_comp).clamp(0.0, 1.0) as f32;
            }
        }
        1.0
    };

    let out = spans
        .iter()
        .enumerate()
        .map(|(i, &(s, e))| {
            if s == 0 {
                let s0 = i as f32 / n as f32;
                let e0 = (i + 1) as f32 / n as f32;
                (s0, e0)
            } else {
                let a = map_ts(s);
                let b = map_ts(e.max(s)).max((a + 0.006).min(1.0));
                (a.clamp(0.0, 0.994), b.clamp(a, 1.0))
            }
        })
        .collect();
    (out, total_comp as f32)
}

fn timeline_norm_ranges(entries: &[&TrajectoryEntry], seq_mode: bool) -> Vec<(f32, f32)> {
    let n = entries.len();
    if n == 0 {
        return Vec::new();
    }
    let has_ts = !seq_mode && entries.iter().any(|e| e.start_ms > 0 && e.kind != TrajKind::Request);
    if has_ts {
        let raw_spans: Vec<(u64, u64)> = entries
            .iter()
            .map(|e| {
                if e.kind == TrajKind::Request {
                    (0, 0)
                } else {
                    (e.start_ms, e.end_ms.max(e.start_ms))
                }
            })
            .collect();
        compress_timeline_coords(&raw_spans, 1500).0
    } else {
        (0..n)
            .map(|i| (i as f32 / n as f32, (i + 1) as f32 / n as f32))
            .collect()
    }
}

fn format_insp_time(epoch_ms: u64, unix_mode: bool) -> String {
    if epoch_ms == 0 {
        return "—".to_string();
    }
    if unix_mode {
        return epoch_ms.to_string();
    }
    let secs = (epoch_ms / 1000) as i64;
    let ms = epoch_ms % 1000;
    if let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(secs) {
        let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
        let local = utc.to_offset(offset);
        format!("{:02}:{:02}:{:02}.{:03}", local.hour(), local.minute(), local.second(), ms)
    } else {
        abs_time(epoch_ms)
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

    let loc = &s.locale;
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
                .label(crate::i18n::tr(loc, "搜索轨迹", "Search trajectory"))
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .color(d.text)
                .placeholder(crate::i18n::tr(loc, "过滤步骤/参数…", "Filter steps/args…"), d.caption)
                .on_edit(|s: &mut State| &mut s.traj_search_edit),
        );
    if !s.traj_search_edit.text.is_empty() {
        search_box = search_box.child(
            row()
                .key("traj-search-clear")
                .role("button")
                .label(crate::i18n::tr(loc, "清除搜索", "Clear search"))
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

    let mut tb = row()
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
                .child(mode_btn("traj-mode-dur", crate::i18n::tr(loc, "耗时", "Duration"), !seq_mode, false))
                .child(mode_btn("traj-mode-seq", crate::i18n::tr(loc, "序次", "Sequence"), seq_mode, true)),
        )
        .child(
            row()
                .key("traj-toggle-turns")
                .role("button")
                .label(if all_collapsed {
                    crate::i18n::tr(loc, "展开全部回合", "Expand all turns")
                } else {
                    crate::i18n::tr(loc, "折叠全部回合", "Collapse all turns")
                })
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .border(0.8, d.border_l1)
                .child(icon(&icons::CHEVRONS_UP_DOWN, 11.5).color(d.secondary))
                .child(
                    text(if all_collapsed {
                        crate::i18n::tr(loc, "展开回合", "Expand turns")
                    } else {
                        crate::i18n::tr(loc, "折叠回合", "Collapse turns")
                    })
                    .font(type_t11(500.0))
                    .color(d.secondary),
                )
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
                .label(if s.traj_calls_collapsed {
                    crate::i18n::tr(loc, "展开调用", "Expand calls")
                } else {
                    crate::i18n::tr(loc, "折叠调用", "Collapse calls")
                })
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .border(0.8, d.border_l1)
                .child(
                    text(if s.traj_calls_collapsed {
                        crate::i18n::tr(loc, "展开调用", "Expand calls")
                    } else {
                        crate::i18n::tr(loc, "折叠调用", "Collapse calls")
                    })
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
                        .label(crate::i18n::tr(loc, "缩小时间轴", "Zoom out timeline"))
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
                        .label(crate::i18n::tr(loc, "重置缩放", "Reset zoom"))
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
                        .label(crate::i18n::tr(loc, "放大时间轴", "Zoom in timeline"))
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
        );
    if s.traj_brush.is_some() {
        tb = tb.child(
            row()
                .key("traj-brush-reset")
                .role("button")
                .label(crate::i18n::tr(loc, "重置范围", "Reset range"))
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .radius(6.0)
                .center_y()
                .fill(d.blue.alpha(0.14))
                .border(0.8, d.blue.alpha(0.35))
                .hover_fill(d.blue.alpha(0.22))
                .child(text(crate::i18n::tr(loc, "重置范围", "Reset range")).font(type_t11(500.0)).color(d.blue))
                .on_press(|s: &mut State| {
                    s.traj_brush = None;
                }),
        );
    }
    tb.child(search_box).into()
}

fn three_lane_timeline(s: &State, entries: &[&TrajectoryEntry]) -> El {
    let d = dsw(s.dark);
    let loc = &s.locale;
    let mut box_el = col()
        .key("traj-timeline-bar")
        .w_full()
        .min_h(52.0)
        .px(12.0)
        .py(4.0)
        .gap(2.0)
        .fill(d.layer_1)
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l2);

    if entries.is_empty() {
        return box_el
            .center()
            .child(text(crate::i18n::tr(loc, "无时间轴跨度数据", "No timeline span data")).font(type_t10(400.0)).color(d.caption))
            .into();
    }

    let ranges = timeline_norm_ranges(entries, s.traj_mode_sequence);
    let win_len = (1.0 / s.traj_zoom.max(1.0)).clamp(0.1, 1.0);
    let center = s
        .traj_selected
        .and_then(|sel_id| entries.iter().enumerate().find(|(_, e)| e.id == sel_id))
        .map(|(i, _)| {
            let (a, b) = ranges[i];
            (a + b) * 0.5
        })
        .unwrap_or(0.0);
    let win_s = (center - win_len * 0.5).clamp(0.0, 1.0 - win_len);
    let win_e = win_s + win_len;

    // 计算回合分隔线坐标（归一化到当前窗口）。
    let mut turn_dividers: Vec<f32> = Vec::new();
    let mut last_turn: Option<u64> = None;
    for (i, &e) in entries.iter().enumerate() {
        if e.kind == TrajKind::Request {
            continue;
        }
        let Some(t) = e.turn else { continue };
        if last_turn != Some(t) {
            last_turn = Some(t);
            let a = ranges[i].0;
            if a > win_s + 0.002 && a < win_e {
                turn_dividers.push(((a - win_s) / win_len).clamp(0.0, 1.0));
            }
        }
    }

    let lane_names = [
        crate::i18n::tr(loc, "输入", "Input"),
        crate::i18n::tr(loc, "模型", "Model"),
        crate::i18n::tr(loc, "工具", "Tools"),
    ];
    let mut labels_col = col().w(34.0).gap(2.0);
    for lane_name in &lane_names {
        labels_col = labels_col.child(
            row()
                .h(15.0)
                .center_y()
                .child(text(*lane_name).font(type_t10(500.0)).color(d.caption)),
        );
    }

    let mut lanes_col = col()
        .key("traj-lanes-area")
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .on_layout(|s: &mut State, rect| {
            let w = rect[2];
            if w > 40.0 {
                s.traj_timeline_w = w;
            }
        })
        .on_drag(move |s: &mut State, drag: &mut Drag, _tx| {
            let w = s.traj_timeline_w.max(200.0);
            let frac = |x: f32| (win_s + (x / w).clamp(0.0, 1.0) * win_len).clamp(0.0, 1.0);
            match drag.phase {
                Phase::Down => {
                    s.traj_brush_anchor = Some(frac(drag.x));
                }
                Phase::Move => {
                    if let Some(a0) = s.traj_brush_anchor {
                        let b = frac(drag.x);
                        if (b - a0).abs() > 0.02 * win_len {
                            s.traj_brush = Some((a0.min(b), a0.max(b)));
                        }
                    }
                }
                Phase::Up => {
                    if let Some(a0) = s.traj_brush_anchor.take() {
                        let b = frac(drag.x);
                        if (b - a0).abs() > 0.02 * win_len {
                            s.traj_brush = Some((a0.min(b), a0.max(b)));
                        }
                    }
                }
            }
        });

    let tracks_w = s.traj_timeline_w.max(200.0);
    for div_x_norm in turn_dividers {
        let px_left = div_x_norm * tracks_w;
        lanes_col = lanes_col.child(
            el()
                .pin(Some(px_left), Some(0.0), None, Some(0.0))
                .w(1.0)
                .h_full()
                .fill(d.border_l2),
        );
    }

    if let Some((ba, bb)) = s.traj_brush {
        let vis_a = ((ba - win_s) / win_len).clamp(0.0, 1.0);
        let vis_b = ((bb - win_s) / win_len).clamp(vis_a, 1.0);
        if vis_b > vis_a {
            let px_left = vis_a * tracks_w;
            let px_w = ((vis_b - vis_a) * tracks_w).max(2.0);
            lanes_col = lanes_col.child(
                el()
                    .key("traj-brush-band")
                    .pin(Some(px_left), Some(0.0), None, Some(0.0))
                    .w(px_w)
                    .h_full()
                    .fill(d.blue.alpha(0.16))
                    .border_sides([0.0, 1.0, 0.0, 1.0], d.blue.alpha(0.65)),
            );
        }
    }

    for lane_idx in 0..3usize {
        let mut spans: Vec<(f32, f32, bool, &TrajectoryEntry)> = Vec::new();
        for (i, &e) in entries.iter().enumerate() {
            if e.kind == TrajKind::Request || lane_of(e.kind) != lane_idx {
                continue;
            }
            let (a, b) = ranges[i];
            if b < win_s || a > win_e {
                continue;
            }
            let na = ((a - win_s) / win_len).clamp(0.0, 1.0);
            let nb = ((b - win_s) / win_len).clamp(na, 1.0);
            let outside_brush = s.traj_brush.is_some_and(|(ba, bb)| b < ba || a > bb);
            spans.push((na, nb, outside_brush, e));
        }

        let mut track = row().w_full().h(15.0).center_y();
        let mut cursor = 0.0f32;
        for (sa, sb, dimmed, e) in spans {
            let sa_c = sa.max(cursor);
            let gap = (sa_c - cursor).max(0.0);
            if gap > 0.0005 {
                track = track.child(el().grow(gap * 1000.0).h(1.0));
            }
            let width_f = (sb - sa_c).max(0.008);
            let eid = e.id;
            let selected = s.traj_selected == Some(eid);
            let dur_s = fmt_ms_dur(e.start_ms, e.end_ms);
            let disp_lbl = localized_traj_label(e, loc);
            let tip = if dur_s.is_empty() {
                disp_lbl
            } else {
                format!("{disp_lbl} ({dur_s})")
            };
            let base_col = role_color(e.kind, e.is_error, s.dark);

            let span_el: El = if e.kind == TrajKind::Assistant {
                let total_ms = e.end_ms.saturating_sub(e.start_ms);
                let ttft_frac = e
                    .ttft_ms
                    .filter(|&tt| total_ms > 0 && tt > 0 && tt < total_ms)
                    .map(|tt| (tt as f32 / total_ms as f32).clamp(0.08, 0.92));
                if let Some(tf) = ttft_frac {
                    let a_lead = if dimmed { 0.14 } else if selected { 0.55 } else { 0.35 };
                    let a_tail = if dimmed { 0.28 } else if selected { 1.0 } else { 0.88 };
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
                        .child(el().grow(tf * 100.0).h_full().fill(base_col.alpha(a_lead)))
                        .child(el().grow((1.0 - tf) * 100.0).h_full().fill(base_col.alpha(a_tail)))
                        .on_hover_change(move |s: &mut State, inside, _tx| {
                            if inside {
                                s.traj_hover_entry = Some(eid);
                            } else if s.traj_hover_entry == Some(eid) {
                                s.traj_hover_entry = None;
                            }
                        })
                        .on_press(move |s: &mut State| {
                            s.traj_selected = Some(eid);
                            s.traj_inspector_tab = 0;
                        })
                        .into()
                } else {
                    let alpha = if dimmed { 0.26 } else if selected { 1.0 } else { 0.85 };
                    row()
                        .key(format!("traj-span-{eid}"))
                        .role("button")
                        .label(tip)
                        .focusable(true)
                        .grow(width_f * 1000.0)
                        .min_w(5.0)
                        .h(11.0)
                        .radius(2.5)
                        .fill(base_col.alpha(alpha))
                        .border(if selected { 1.2 } else { 0.0 }, d.text)
                        .on_hover_change(move |s: &mut State, inside, _tx| {
                            if inside {
                                s.traj_hover_entry = Some(eid);
                            } else if s.traj_hover_entry == Some(eid) {
                                s.traj_hover_entry = None;
                            }
                        })
                        .on_press(move |s: &mut State| {
                            s.traj_selected = Some(eid);
                            s.traj_inspector_tab = 0;
                        })
                        .into()
                }
            } else {
                let alpha = if dimmed { 0.24 } else if selected { 1.0 } else { 0.85 };
                row()
                    .key(format!("traj-span-{eid}"))
                    .role("button")
                    .label(tip)
                    .focusable(true)
                    .grow(width_f * 1000.0)
                    .min_w(5.0)
                    .h(11.0)
                    .radius(2.5)
                    .fill(base_col.alpha(alpha))
                    .border(if selected { 1.2 } else { 0.0 }, d.text)
                    .on_hover_change(move |s: &mut State, inside, _tx| {
                        if inside {
                            s.traj_hover_entry = Some(eid);
                        } else if s.traj_hover_entry == Some(eid) {
                            s.traj_hover_entry = None;
                        }
                    })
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
        lanes_col = lanes_col.child(track);
    }

    box_el = box_el.child(row().w_full().gap(8.0).child(labels_col).child(lanes_col));

    if let Some(hid) = s.traj_hover_entry
        && let Some(he) = entries.iter().find(|e| e.id == hid)
    {
        let (klabel, kcol) = kind_badge(he.kind, he.is_error, s.dark, loc);
        let dur_s = fmt_ms_dur(he.start_ms, he.end_ms);
        let ttft_s = he
            .ttft_ms
            .map(|m| format!(" · TTFT {m}ms"))
            .unwrap_or_default();
        box_el = box_el.child(
            row()
                .w_full()
                .pt(2.0)
                .gap(6.0)
                .center_y()
                .child(
                    row()
                        .px(5.0)
                        .py(1.0)
                        .radius(4.0)
                        .fill(kcol.alpha(0.14))
                        .child(text(klabel).font(type_t10(600.0)).color(kcol)),
                )
                .child(text(localized_traj_label(he, loc)).font(type_t11(500.0)).color(d.text))
                .child(
                    text(format!("{dur_s}{ttft_s}"))
                        .font(type_t10(400.0))
                        .color(d.tertiary),
                ),
        );
    }

    box_el.into()
}

fn inspector_highlighted_code(s: &State, entry_id: u64, tab: usize, lang: &str, txt: &str) -> El {
    let d = dsw(s.dark);
    let ckey = format!("traj-insp-copy-{entry_id}-{tab}");
    let copied = s.copied_feedback.as_ref().is_some_and(|(k, _)| *k == ckey);
    let payload = txt.to_string();
    let style = mono(11.5, 16.5);
    let hl = crate::files_panel::compute_line_spans(lang, txt, s.dark);

    let mut lines_col = col().w_full().gap(1.0);
    for (i, ln) in txt.lines().take(280).enumerate() {
        let spans = hl.get(i).cloned().unwrap_or_default();
        lines_col = lines_col.child(
            text(if ln.is_empty() { " " } else { ln })
                .font(style.clone())
                .color(d.text)
                .spans(spans)
                .w_full()
                .wrap()
                .selectable(true),
        );
    }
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
                        .label(crate::i18n::tr(&s.locale, "复制内容", "Copy content"))
                        .focusable(true)
                        .h(22.0)
                        .px(7.0)
                        .gap(4.0)
                        .radius(5.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .border(0.8, d.border_l1)
                        .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if copied { d.success } else { d.tertiary }))
                        .child(text(crate::i18n::tr(&s.locale, if copied { "已复制" } else { "复制" }, if copied { "Copied" } else { "Copy" })).font(type_t11(500.0)).color(if copied { d.success } else { d.tertiary }))
                        .on_press_tx(move |s: &mut State, tx| {
                            tx.copy(payload.clone());
                            s.copied_feedback = Some((ckey.clone(), s.last_clock + 1.5));
                        }),
                ),
        )
        .child(lines_col)
        .into()
}

fn render_inspector_drawer(s: &State, entry: &TrajectoryEntry) -> El {
    let d = dsw(s.dark);
    let loc = &s.locale;
    let en = crate::i18n::is_en(loc);
    let (klabel, kcol) = kind_badge(entry.kind, entry.is_error, s.dark, loc);
    let dur_s = fmt_ms_dur(entry.start_ms, entry.end_ms);
    let tabs: Vec<(&'static str, usize)> = match entry.kind {
        TrajKind::Tool | TrajKind::Subtool => vec![
            (crate::i18n::tr(loc, "参数", "Args"), 0),
            (crate::i18n::tr(loc, "结果", "Result"), 1),
            (crate::i18n::tr(loc, "耗时", "Timing"), 2),
            (crate::i18n::tr(loc, "原始", "Raw"), 3),
        ],
        TrajKind::Assistant => vec![
            (crate::i18n::tr(loc, "预览", "Preview"), 0),
            (crate::i18n::tr(loc, "思考", "Thinking"), 1),
            (crate::i18n::tr(loc, "用量", "Usage"), 2),
            (crate::i18n::tr(loc, "原始", "Raw"), 3),
        ],
        TrajKind::System => vec![
            (crate::i18n::tr(loc, "内容", "Content"), 0),
            (crate::i18n::tr(loc, "差异", "Diff"), 1),
            (crate::i18n::tr(loc, "原始 JSON", "Raw JSON"), 2),
        ],
        TrajKind::Request => vec![
            (crate::i18n::tr(loc, "概览", "Overview"), 0),
            (crate::i18n::tr(loc, "消息", "Messages"), 1),
            (crate::i18n::tr(loc, "工具", "Tools"), 2),
            (crate::i18n::tr(loc, "原始 JSON", "Raw JSON"), 3),
        ],
        _ => vec![
            (crate::i18n::tr(loc, "内容", "Content"), 0),
            (crate::i18n::tr(loc, "原始 JSON", "Raw JSON"), 1),
        ],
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
            if entry.args_json.is_empty() {
                inspector_copy_text(s, entry.id, active_tab, crate::i18n::tr(loc, "（无参数）", "(no arguments)"), true)
            } else {
                let lang = if entry.label.eq_ignore_ascii_case("run_code") || entry.label.eq_ignore_ascii_case("execute_code") {
                    "ts"
                } else {
                    "json"
                };
                inspector_highlighted_code(s, entry.id, active_tab, lang, &entry.args_json)
            }
        }
        (TrajKind::Tool | TrajKind::Subtool, 1) => {
            let clean = crate::tools::localize_cap_suffix(&crate::tools::strip_ansi(&entry.result_text), loc);
            let txt = if clean.is_empty() {
                crate::i18n::tr(loc, "（尚无结果）", "(no result yet)")
            } else {
                &clean
            };
            inspector_copy_text(s, entry.id, active_tab, txt, true)
        }
        (TrajKind::Tool | TrajKind::Subtool, 2) => {
            let started_str = format_insp_time(entry.start_ms, s.traj_ts_unix);
            let total_s = if dur_s.is_empty() { "—".to_string() } else { dur_s.clone() };
            let status_s = if entry.is_error {
                crate::i18n::tr(loc, "失败", "Failed")
            } else if entry.end_ms > 0 {
                crate::i18n::tr(loc, "已完成", "Completed")
            } else {
                crate::i18n::tr(loc, "等待中", "Pending")
            };
            let parent_asst = s
                .timeline
                .trajectory
                .iter()
                .rev()
                .find(|e| e.kind == TrajKind::Assistant && e.turn == entry.turn && e.seq <= entry.seq)
                .map(|e| (e.id, localized_traj_label(e, loc)));
            let parent_tool = entry
                .parent_call_id
                .as_deref()
                .and_then(|pcid| {
                    s.timeline
                        .trajectory
                        .iter()
                        .find(|e| e.call_id.as_deref() == Some(pcid))
                })
                .map(|e| (e.id, localized_traj_label(e, loc)));

            let mut panel = col()
                .w_full()
                .px(12.0)
                .py(12.0)
                .gap(8.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(text(crate::i18n::tr(loc, "开始时刻", "Started")).font(type_xxs12(400.0)).color(d.tertiary))
                        .child(spacer())
                        .child(
                            row()
                                .key("traj-insp-ts-toggle")
                                .role("button")
                                .label(started_str.clone())
                                .focusable(true)
                                .px(6.0)
                                .py(2.0)
                                .radius(4.0)
                                .hover_fill(d.hover)
                                .child(text(started_str).font(type_xxs12(500.0)).color(d.blue))
                                .on_press(|s: &mut State| s.traj_ts_unix = !s.traj_ts_unix),
                        ),
                )
                .child(insp_kv(crate::i18n::tr(loc, "耗时", "Duration"), &total_s, d))
                .child(insp_kv(crate::i18n::tr(loc, "状态", "Status"), status_s, d))
                .child(insp_kv("Seq", &entry.seq.to_string(), d));
            if parent_asst.is_some() || parent_tool.is_some() {
                panel = panel.child(el().w_full().h(0.8).fill(d.border_l1).pt(4.0));
                panel = panel.child(text(crate::i18n::tr(loc, "调用层级", "Hierarchy")).font(type_t11(600.0)).color(d.secondary));
                if let Some((pid, plbl)) = parent_asst {
                    panel = panel.child(
                        row()
                            .key(format!("traj-jump-asst-{pid}"))
                            .role("button")
                            .label(plbl.clone())
                            .focusable(true)
                            .w_full()
                            .px(8.0)
                            .py(5.0)
                            .gap(6.0)
                            .radius(6.0)
                            .fill(d.layer_1)
                            .hover_fill(d.hover)
                            .child(icon(&icons::ARROW_LEFT, 11.5).color(d.blue))
                            .child(text(plbl).font(type_xxs12(500.0)).color(d.blue).truncate())
                            .on_press(move |s: &mut State| {
                                s.traj_selected = Some(pid);
                                s.traj_inspector_tab = 0;
                            }),
                    );
                }
                if let Some((ptid, ptlbl)) = parent_tool {
                    panel = panel.child(
                        row()
                            .key(format!("traj-jump-tool-{ptid}"))
                            .role("button")
                            .label(ptlbl.clone())
                            .focusable(true)
                            .w_full()
                            .px(8.0)
                            .py(5.0)
                            .gap(6.0)
                            .radius(6.0)
                            .fill(d.layer_1)
                            .hover_fill(d.hover)
                            .child(icon(&icons::ARROW_LEFT, 11.5).color(d.blue))
                            .child(text(ptlbl).font(type_xxs12(500.0)).color(d.blue).truncate())
                            .on_press(move |s: &mut State| {
                                s.traj_selected = Some(ptid);
                                s.traj_inspector_tab = 0;
                            }),
                    );
                }
            }
            panel.into()
        }
        (TrajKind::Tool | TrajKind::Subtool, 3) => {
            let txt = crate::tools::localize_cap_suffix(
                if entry.raw_json.is_empty() { &entry.preview } else { &entry.raw_json },
                loc,
            );
            inspector_copy_text(s, entry.id, active_tab, &txt, true)
        }
        (TrajKind::Assistant, 0) => {
            let body_src = if !entry.raw_json.is_empty() {
                crate::tools::localize_cap_suffix(&entry.raw_json, loc)
            } else {
                localized_traj_preview(&entry.preview, loc)
            };
            let pos = s.timeline.trajectory.iter().position(|e| e.id == entry.id);
            let child_tools: Vec<(u64, String, bool)> = pos
                .map(|idx| {
                    s.timeline.trajectory[idx + 1..]
                        .iter()
                        .take_while(|e| e.turn == entry.turn && matches!(e.kind, TrajKind::Tool | TrajKind::Subtool))
                        .map(|e| (e.id, localized_traj_label(e, loc), e.is_error))
                        .collect()
                })
                .unwrap_or_default();
            let mut panel = col().w_full().px(12.0).py(12.0).gap(10.0);
            if !body_src.trim().is_empty() {
                panel = panel.child(crate::timeline::assistant_md(s, entry.id ^ 0x5452_414a, &body_src, false));
            } else {
                panel = panel.child(
                    text(crate::i18n::tr(loc, "（仅含推理或工具调用）", "(reasoning or tool calls only)"))
                        .font(type_xxs12(400.0))
                        .color(d.tertiary),
                );
            }
            if !child_tools.is_empty() {
                let mut tc = col().w_full().gap(4.0).pt(4.0);
                tc = tc.child(text(crate::i18n::tr(loc, "本步工具调用", "Tool calls in this step")).font(type_t11(600.0)).color(d.secondary));
                for (cid, clbl, cerr) in child_tools {
                    tc = tc.child(
                        row()
                            .key(format!("traj-insp-ctool-{cid}"))
                            .role("button")
                            .label(clbl.clone())
                            .focusable(true)
                            .w_full()
                            .px(8.0)
                            .py(5.0)
                            .gap(6.0)
                            .radius(6.0)
                            .fill(d.layer_1)
                            .hover_fill(d.hover)
                            .child(el().w(6.0).h(6.0).radius(3.0).fill(if cerr { d.error } else { d.warn_label }))
                            .child(text(clbl).font(type_xxs12(500.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
                            .child(icon(&icons::ARROW_RIGHT, 11.0).color(d.tertiary))
                            .on_press(move |s: &mut State| {
                                s.traj_selected = Some(cid);
                                s.traj_inspector_tab = 0;
                            }),
                    );
                }
                panel = panel.child(tc);
            }
            panel.into()
        }
        (TrajKind::Assistant, 1) => {
            let txt = if entry.reasoning_text.is_empty() {
                crate::i18n::tr(loc, "（无推理文本）", "(no reasoning text)")
            } else {
                &entry.reasoning_text
            };
            inspector_copy_text(s, entry.id, active_tab, txt, false)
        }
        (TrajKind::Assistant, 2) => {
            let ttft_s = entry.ttft_ms.map(|m| format!("{m}ms")).unwrap_or_else(|| "—".to_string());
            let total_ms = entry.end_ms.saturating_sub(entry.start_ms);
            let total_s = if dur_s.is_empty() { "—".to_string() } else { dur_s.clone() };
            let gen_ms = entry.ttft_ms.filter(|&t| total_ms > t).map(|t| total_ms - t);
            let gen_s = gen_ms
                .map(|ms| if ms < 1000 { format!("{ms}ms") } else { format!("{:.2}s", ms as f64 / 1000.0) })
                .unwrap_or_else(|| total_s.clone());
            let tps_ms = gen_ms.unwrap_or(total_ms);
            let tps_s = if entry.output_tokens > 0 && tps_ms > 0 {
                format!("{:.1} tok/s", entry.output_tokens as f64 / (tps_ms as f64 / 1000.0))
            } else {
                "—".to_string()
            };
            let started_str = format_insp_time(entry.start_ms, s.traj_ts_unix);
            let step_prompt = entry.input_tokens + entry.cache_read + entry.cache_write;
            let hit_pct = crate::timeline::format_cache_hit_percent(entry.cache_read, step_prompt)
                .map(|p| format!("{p}%"))
                .unwrap_or_else(|| "—".to_string());

            let (mut cum_in, mut cum_out, mut cum_cr, mut cum_cw) = (0u64, 0u64, 0u64, 0u64);
            for e in &s.timeline.trajectory {
                if e.kind == TrajKind::Assistant && e.seq <= entry.seq {
                    cum_in += e.input_tokens;
                    cum_out += e.output_tokens;
                    cum_cr += e.cache_read;
                    cum_cw += e.cache_write;
                }
            }

            let mut panel = col()
                .w_full()
                .px(12.0)
                .py(12.0)
                .gap(8.0);
            if !entry.model.is_empty() {
                let mdl_lbl = if !entry.provider.is_empty() {
                    format!("{} / {}", entry.provider, entry.model)
                } else {
                    entry.model.clone()
                };
                panel = panel.child(insp_kv(crate::i18n::tr(loc, "模型", "Model"), &mdl_lbl, d));
            }
            panel
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(text(crate::i18n::tr(loc, "开始时刻", "Started")).font(type_xxs12(400.0)).color(d.tertiary))
                        .child(spacer())
                        .child(
                            row()
                                .key("traj-insp-ts-toggle")
                                .role("button")
                                .label(started_str.clone())
                                .focusable(true)
                                .px(6.0)
                                .py(2.0)
                                .radius(4.0)
                                .hover_fill(d.hover)
                                .child(text(started_str).font(type_xxs12(500.0)).color(d.blue))
                                .on_press(|s: &mut State| s.traj_ts_unix = !s.traj_ts_unix),
                        ),
                )
                .child(insp_kv(crate::i18n::tr(loc, "TTFT 首字延迟", "TTFT"), &ttft_s, d))
                .child(insp_kv(crate::i18n::tr(loc, "生成耗时", "Generation"), &gen_s, d))
                .child(insp_kv(crate::i18n::tr(loc, "Step 总耗时", "Step Duration"), &total_s, d))
                .child(insp_kv(crate::i18n::tr(loc, "生成速度", "Throughput"), &tps_s, d))
                .child(insp_kv(crate::i18n::tr(loc, "输入 Tokens", "Input Tokens"), &crate::timeline::format_exact_tokens(entry.input_tokens), d))
                .child(insp_kv(crate::i18n::tr(loc, "缓存读取", "Cache Read"), &crate::timeline::format_exact_tokens(entry.cache_read), d))
                .child(insp_kv(crate::i18n::tr(loc, "缓存写入", "Cache Write"), &crate::timeline::format_exact_tokens(entry.cache_write), d))
                .child(insp_kv(crate::i18n::tr(loc, "输出 Tokens", "Output Tokens"), &crate::timeline::format_exact_tokens(entry.output_tokens), d))
                .child(insp_kv(crate::i18n::tr(loc, "缓存命中率", "Cache Hit"), &hit_pct, d))
                .child(el().w_full().h(0.8).fill(d.border_l1).pt(4.0))
                .child(text(crate::i18n::tr(loc, "会话累计用量", "Session cumulative")).font(type_t11(600.0)).color(d.secondary))
                .child(insp_kv(crate::i18n::tr(loc, "累计输入", "Total Input"), &crate::timeline::format_exact_tokens(cum_in), d))
                .child(insp_kv(crate::i18n::tr(loc, "累计缓存读取", "Total Cache Read"), &crate::timeline::format_exact_tokens(cum_cr), d))
                .child(insp_kv(crate::i18n::tr(loc, "累计缓存写入", "Total Cache Write"), &crate::timeline::format_exact_tokens(cum_cw), d))
                .child(insp_kv(crate::i18n::tr(loc, "累计输出", "Total Output"), &crate::timeline::format_exact_tokens(cum_out), d))
                .into()
        }
        (TrajKind::Assistant, 3) => {
            let txt = crate::tools::localize_cap_suffix(
                if entry.raw_json.is_empty() { &entry.preview } else { &entry.raw_json },
                loc,
            );
            inspector_copy_text(s, entry.id, active_tab, &txt, true)
        }
        (TrajKind::System, 1) => {
            let cur_txt = if entry.raw_json.is_empty() { &entry.preview } else { &entry.raw_json };
            let prev_txt = s
                .timeline
                .trajectory
                .iter()
                .rev()
                .find(|e| e.kind == TrajKind::System && e.seq < entry.seq)
                .map(|e| if e.raw_json.is_empty() { e.preview.as_str() } else { e.raw_json.as_str() });
            if let Some(prev) = prev_txt {
                let diff = crate::tools::compute_unified_diff(prev, cur_txt);
                let mut diff_col = col().w_full().px(12.0).py(10.0).gap(2.0);
                for (sign, ln) in diff.iter().take(240) {
                    let (bg, fg, pre) = match sign {
                        '+' => (d.file_diff_add_bg, d.file_diff_add_text, "+"),
                        '-' => (d.file_diff_del_bg, d.file_diff_del_text, "-"),
                        _ => (Color::TRANSPARENT, d.secondary, " "),
                    };
                    diff_col = diff_col.child(
                        row()
                            .w_full()
                            .px(6.0)
                            .py(1.0)
                            .gap(6.0)
                            .fill(bg)
                            .child(text(pre).font(mono(11.0, 15.5)).color(fg).w(10.0))
                            .child(text(if ln.is_empty() { " " } else { ln }).font(mono(11.0, 15.5)).color(if *sign == ' ' { d.secondary } else { d.text }).wrap().grow(1.0).min_w(0.0)),
                    );
                }
                diff_col.into()
            } else {
                col()
                    .w_full()
                    .px(12.0)
                    .py(16.0)
                    .child(
                        text(if en {
                            "First system prompt (no prior version to diff)"
                        } else {
                            "首个系统提示词（无前序版本可对比）"
                        })
                        .font(type_xxs12(400.0))
                        .color(d.tertiary),
                    )
                    .into()
            }
        }
        (TrajKind::System, 2) => {
            let txt = crate::tools::localize_cap_suffix(
                if entry.raw_json.is_empty() { &entry.preview } else { &entry.raw_json },
                loc,
            );
            inspector_copy_text(s, entry.id, active_tab, &txt, true)
        }
        (TrajKind::Request, 0) => {
            let prov = if entry.provider.is_empty() { "—" } else { &entry.provider };
            let mdl = if entry.model.is_empty() { "—" } else { &entry.model };
            let ts = format_insp_time(entry.start_ms, s.traj_ts_unix);
            col()
                .w_full()
                .px(12.0)
                .py(12.0)
                .gap(8.0)
                .child(insp_kv(crate::i18n::tr(loc, "请求序号", "Request #"), &entry.request_num.map(|n| n.to_string()).unwrap_or_else(|| "—".into()), d))
                .child(insp_kv(crate::i18n::tr(loc, "Provider", "Provider"), prov, d))
                .child(insp_kv(crate::i18n::tr(loc, "模型", "Model"), mdl, d))
                .child(insp_kv(crate::i18n::tr(loc, "触发时刻", "Timestamp"), &ts, d))
                .child(insp_kv("Seq", &entry.seq.to_string(), d))
                .into()
        }
        (TrajKind::Request, 1) => {
            let txt = if entry.messages_json.is_empty() {
                crate::i18n::tr(loc, "（未记录请求消息体）", "(no request messages recorded)")
            } else {
                &entry.messages_json
            };
            inspector_copy_text(s, entry.id, active_tab, txt, true)
        }
        (TrajKind::Request, 2) => {
            if entry.tools_json.is_empty() {
                inspector_copy_text(s, entry.id, active_tab, crate::i18n::tr(loc, "（未声明工具定义）", "(no tool definitions declared)"), true)
            } else if let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(&entry.tools_json) {
                let mut catalog = col().w_full().px(12.0).py(12.0).gap(6.0);
                catalog = catalog.child(
                    text(if en { format!("{} tools declared", arr.len()) } else { format!("共声明 {} 个工具", arr.len()) })
                        .font(type_t11(600.0))
                        .color(d.secondary),
                );
                for item in arr.iter().take(120) {
                    let tname = item
                        .get("name")
                        .or_else(|| item.get("function").and_then(|f| f.get("name")))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("tool");
                    let tdesc = item
                        .get("description")
                        .or_else(|| item.get("function").and_then(|f| f.get("description")))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    let short_desc: String = tdesc.lines().next().unwrap_or("").chars().take(110).collect();
                    catalog = catalog.child(
                        col()
                            .w_full()
                            .px(8.0)
                            .py(6.0)
                            .gap(2.0)
                            .radius(6.0)
                            .fill(d.layer_1)
                            .border(0.6, d.border_l1)
                            .child(text(tname.to_string()).font(mono(11.5, 16.0)).color(d.text))
                            .child(if short_desc.is_empty() {
                                el()
                            } else {
                                text(short_desc).font(type_t11(400.0)).color(d.tertiary).wrap().into()
                            }),
                    );
                }
                catalog.into()
            } else {
                inspector_copy_text(s, entry.id, active_tab, &entry.tools_json, true)
            }
        }
        (TrajKind::Request, 3) => {
            let txt = if entry.raw_json.is_empty() { &entry.preview } else { &entry.raw_json };
            inspector_copy_text(s, entry.id, active_tab, txt, true)
        }
        (_, 1) => {
            let txt = crate::tools::localize_cap_suffix(
                if entry.raw_json.is_empty() { &entry.preview } else { &entry.raw_json },
                loc,
            );
            inspector_copy_text(s, entry.id, active_tab, &txt, true)
        }
        _ => {
            let txt = localized_traj_preview(
                if entry.raw_json.is_empty() { &entry.preview } else { &entry.raw_json },
                loc,
            );
            inspector_copy_text(s, entry.id, active_tab, &txt, false)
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
                .child(text(localized_traj_label(entry, loc)).font(type_xs13(600.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
                .child(if dur_s.is_empty() { el() } else { text(dur_s).font(type_t11(400.0)).color(d.caption).into() })
                .child(
                    row()
                        .key("traj-insp-close")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "关闭检查器", "Close inspector"))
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
                        .label(crate::i18n::tr(&s.locale, "复制内容", "Copy content"))
                        .focusable(true)
                        .h(22.0)
                        .px(7.0)
                        .gap(4.0)
                        .radius(5.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .border(0.8, d.border_l1)
                        .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if copied { d.success } else { d.tertiary }))
                        .child(text(crate::i18n::tr(&s.locale, if copied { "已复制" } else { "复制" }, if copied { "Copied" } else { "Copy" })).font(type_t11(500.0)).color(if copied { d.success } else { d.tertiary }))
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
    let loc = &s.locale;
    let q = s.traj_search_edit.text.trim().to_ascii_lowercase();
    let queried: Vec<&TrajectoryEntry> = s
        .timeline
        .trajectory
        .iter()
        .filter(|e| matches_query(e, &q))
        .collect();
    let filtered: Vec<&TrajectoryEntry> = if let Some((ba, bb)) = s.traj_brush {
        let ranges = timeline_norm_ranges(&queried, s.traj_mode_sequence);
        queried
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                let (sa, sb) = ranges[*i];
                sb >= ba && sa <= bb
            })
            .map(|(_, e)| *e)
            .collect()
    } else {
        queried.clone()
    };
    let turn_keys = collect_turn_keys(&filtered);

    // 按 turn 分组（保持时间正序）。
    let mut grouped: BTreeMap<u64, Vec<&TrajectoryEntry>> = BTreeMap::new();
    for &e in &filtered {
        grouped.entry(e.turn.unwrap_or(0)).or_default().push(e);
    }

    let mut table = col().w_full().px(12.0).py(8.0).gap(3.0);
    if s.timeline.has_more {
        let busy = s.page_loading;
        let can_page = s.timeline.oldest_seq.is_some();
        let lbl = if busy {
            crate::i18n::tr(loc, "正在加载更早轨迹…", "Loading older trajectory…")
        } else {
            crate::i18n::tr(loc, "加载更早", "Load older")
        };
        table = table.child(
            row().w_full().pb(6.0).center().child(
                row()
                    .key("traj-load-older")
                    .role("button")
                    .label(lbl)
                    .focusable(!busy && can_page)
                    .h(26.0)
                    .px(12.0)
                    .radius(13.0)
                    .center_y()
                    .fill(d.layer_1)
                    .hover_fill(d.hover)
                    .border(0.8, d.border_l2)
                    .child(text(lbl).font(type_t11(500.0)).color(if busy { d.caption } else { d.secondary }))
                    .on_press(|s: &mut State| {
                        s.load_older();
                    }),
            ),
        );
    }
    for tkey in &turn_keys {
        let Some(members) = grouped.get(tkey) else {
            continue;
        };
        let collapsed = s.collapsed_turns.contains(tkey);
        let arrow = if collapsed { &icons::TRIANGLE_RIGHT } else { &icons::TRIANGLE_DOWN };
        let title = if *tkey == 0 {
            crate::i18n::tr(loc, "会话引导 / 系统上下文", "Session bootstrap / context").to_string()
        } else {
            format!("{}{tkey}", crate::i18n::tr(loc, "回合 ", "Turn "))
        };
        let total_tok: u64 = members.iter().map(|m| m.input_tokens + m.output_tokens).sum();
        let steps_unit = crate::i18n::tr(loc, " 步", " steps");
        let meta_s = if total_tok > 0 {
            format!("{}{steps_unit} · {} tok", members.len(), fmt_tokens(total_tok))
        } else {
            format!("{}{steps_unit}", members.len())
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

        let mut i = 0usize;
        while i < members.len() {
            let e = members[i];
            let eid = e.id;
            let selected = s.traj_selected == Some(eid);
            let ts = abs_time(e.start_ms);
            let dur_s = fmt_ms_dur(e.start_ms, e.end_ms);
            let disp_lbl = localized_traj_label(e, loc);

            if s.traj_calls_collapsed && matches!(e.kind, TrajKind::Tool | TrajKind::Subtool) {
                let start_i = i;
                while i < members.len() && matches!(members[i].kind, TrajKind::Tool | TrajKind::Subtool) {
                    i += 1;
                }
                let group = &members[start_i..i];
                let first = group[0];
                let first_id = first.id;
                let any_selected = group.iter().any(|g| s.traj_selected == Some(g.id));
                let any_error = group.iter().any(|g| g.is_error);
                let g_start = group.iter().filter(|g| g.start_ms > 0).map(|g| g.start_ms).min().unwrap_or(0);
                let g_end = group.iter().map(|g| g.end_ms.max(g.start_ms)).max().unwrap_or(0);
                let g_dur = fmt_ms_dur(g_start, g_end);
                let mut names: Vec<String> = Vec::new();
                for g in group {
                    let nl = localized_traj_label(g, loc);
                    if !names.contains(&nl) && names.len() < 3 {
                        names.push(nl);
                    }
                }
                let summary_lbl = if crate::i18n::is_en(loc) {
                    let unit = if group.len() == 1 { "call" } else { "calls" };
                    format!("{} tool {unit} · {}", group.len(), names.join(", "))
                } else {
                    format!("{} 次工具调用 · {}", group.len(), names.join("、"))
                };
                let badge_col = role_color(TrajKind::Tool, any_error, s.dark);
                let mut sum_row = row()
                    .key(format!("traj-call-group-{first_id}"))
                    .role("button")
                    .label(summary_lbl.clone())
                    .focusable(true)
                    .w_full()
                    .min_h(26.0)
                    .px(8.0)
                    .py(3.0)
                    .gap(8.0)
                    .center_y()
                    .radius(6.0)
                    .fill(if any_selected { d.blue_bg.alpha(0.65) } else { d.layer_1 })
                    .border(if any_selected { 0.8 } else { 0.0 }, d.blue.alpha(0.45))
                    .hover_fill(if any_selected { d.blue_bg.alpha(0.75) } else { d.hover })
                    .child(text(abs_time(g_start)).font(type_t10(400.0)).color(if any_selected { d.text } else { d.caption }).w(40.0))
                    .child(
                        row()
                            .px(5.0)
                            .py(1.0)
                            .radius(4.0)
                            .fill(badge_col.alpha(0.14))
                            .child(text(crate::i18n::tr(loc, "调用", "Calls")).font(type_t10(600.0)).color(badge_col)),
                    )
                    .child(text(summary_lbl).font(type_xxs12(500.0)).color(d.text).truncate().grow(1.0).min_w(0.0));
                if !g_dur.is_empty() {
                    sum_row = sum_row.child(text(g_dur).font(type_t10(400.0)).color(if any_selected { d.secondary } else { d.tertiary }).w(46.0));
                }
                sum_row = sum_row
                    .child(text(crate::i18n::tr(loc, "展开", "Expand")).font(type_t10(500.0)).color(d.blue))
                    .on_press(move |s: &mut State| {
                        s.traj_selected = Some(first_id);
                        s.traj_calls_collapsed = false;
                        s.traj_inspector_tab = 0;
                    });
                table = table.child(sum_row);
                continue;
            }
            i += 1;

            if e.kind == TrajKind::Request {
                let prev_loc = localized_traj_preview(&e.preview, loc);
                table = table.child(
                    row()
                        .key(format!("traj-req-{eid}"))
                        .role("button")
                        .label(disp_lbl.clone())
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
                        .child(text(format!("{disp_lbl} · {prev_loc}")).font(type_t10(500.0)).color(d.blue))
                        .child(el().grow(1.0).h(0.8).fill(d.border_l1))
                        .on_press(move |s: &mut State| {
                            s.traj_selected = Some(eid);
                            s.traj_inspector_tab = 0;
                        }),
                );
                continue;
            }

            let (klabel, kcol) = kind_badge(e.kind, e.is_error, s.dark, loc);
            let indent = if e.kind == TrajKind::Subtool { 16.0 } else { 0.0 };
            let mut left_col = row()
                .w(210.0)
                .pl(indent)
                .gap(6.0)
                .center_y()
                .child(text(ts).font(type_t10(400.0)).color(if selected { d.secondary } else { d.caption }).w(40.0))
                .child(
                    row()
                        .px(5.0)
                        .py(1.0)
                        .radius(4.0)
                        .fill(kcol.alpha(0.14))
                        .child(text(klabel).font(type_t10(600.0)).color(kcol)),
                )
                .child(text(disp_lbl.clone()).font(type_xxs12(500.0)).color(d.text).truncate().grow(1.0).min_w(0.0));

            if e.is_error {
                left_col = left_col.child(icon(&icons::CLOSE_CIRCLE_FILL, 11.0).color(d.error));
            }

            let p_str = localized_traj_preview(&e.preview, loc);
            let r_str = localized_traj_preview(&e.inline_result, loc);
            let raw_preview = if !r_str.is_empty() && !p_str.is_empty() {
                format!("{p_str}  →  {r_str}")
            } else if !p_str.is_empty() {
                p_str
            } else {
                r_str
            };
            let right_preview: String = raw_preview
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");

            let mut row_el = row()
                .key(format!("traj-row-{eid}"))
                .role("button")
                .label(format!("{klabel} {disp_lbl}"))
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
                        .color(if selected { d.text } else { d.secondary })
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                );

            if e.input_tokens + e.output_tokens > 0 {
                row_el = row_el.child(
                    text(fmt_tokens(e.input_tokens + e.output_tokens))
                        .font(type_t10(400.0))
                        .color(if selected { d.secondary } else { d.caption }),
                );
            }
            if !dur_s.is_empty() {
                row_el = row_el.child(
                    text(dur_s)
                        .font(type_t10(400.0))
                        .color(if selected { d.text } else { d.tertiary })
                        .w(46.0),
                );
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
                        crate::i18n::tr(loc, "本会话暂无 Trajectory 记录", "No trajectory entries in this session")
                    } else {
                        crate::i18n::tr(loc, "没有匹配的轨迹条目", "No matching trajectory entries")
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
        .child(three_lane_timeline(s, &queried))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compress_timeline_coords_compresses_long_idle_gaps_preserving_order() {
        let spans = vec![(1000, 1200), (50_000, 50_400)];
        let (coords, total_ms) = compress_timeline_coords(&spans, 1500);
        assert_eq!(coords.len(), 2);
        // Active 200ms + compressed gap 1500ms + active 400ms = 2100ms
        assert!((total_ms - 2100.0).abs() < 1e-3);
        let (a0, a1) = coords[0];
        let (b0, b1) = coords[1];
        assert!(a0 >= 0.0 && a0 < a1);
        assert!(a1 < b0 && b0 < b1 && b1 <= 1.0);
        // First span shouldn't be squashed into <5% of width as it would be without idle compression
        assert!((a1 - a0) > 0.05);
    }
}
