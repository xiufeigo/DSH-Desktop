//! Wave 3 对话时间线视图：Turn 分组、自动折叠过程节点、Markdown(Mermaid+Math)、
//! 变更文件摘要/Diff、交付物网格、单回合页脚 & 用量 Popover、TurnNavigator、消息差评弹窗。

use crate::net::{ChangesDiff, Cmd};
use crate::theme::{dsw, dsw_kit, hexrgb, scaled_text, type_s14, type_t11, type_xs13, type_xxs12};
use crate::{State, abs_time, close_all_popovers, fmt_tokens, icons, open_in_browser, tools, waterfall_for};
use dsh_session::reduce::{ApprovalInfo, Row, RowKind, TurnBoundaryInfo};
use rune::tok::{self, TextStyle};
use rune::{Color, El, ScrollSpec, TextEdit, col, el, icon, row, spacer, text, text_input};
use rune_kit::{Dialog, Markdown, MarkdownStyle, Placement, Popover};
use std::rc::Rc;

const FEEDBACK_CATEGORIES: [(&str, &str); 7] = [
    ("task-result", "任务结果"),
    ("instruction-following", "指令理解与遵循"),
    ("product-interaction", "产品功能与交互"),
    ("service-stability", "稳定性和速度"),
    ("resource-cost", "资源使用与费用"),
    ("security-privacy-permission", "安全隐私与权限"),
    ("other", "其他"),
];

pub(crate) fn md_style_scaled(dark: bool, font_size: f32) -> MarkdownStyle {
    let d = dsw(dark);
    let kit = dsw_kit(dark);
    MarkdownStyle::from_kit(&kit)
        .text(d.text)
        .muted(d.secondary)
        .link(d.blue)
        .link_underline(d.blue.alpha(0.45))
        .inline_code_bg(d.inline_code)
        .code_block(d.code_bg, d.border_l2)
        .code_block_radius(8.0)
        .body_font(scaled_text(14.0, 400.0, 22.0, font_size))
        .text_width(724.0)
        .diagram_surface(d.layer_1, d.border_l2, d.layer_2)
}

pub(crate) fn md_style(dark: bool) -> MarkdownStyle {
    md_style_scaled(dark, 14.0)
}

pub(crate) fn assistant_md(s: &State, key_id: u64, src: &str, streaming: bool) -> El {
    let dark = s.dark;
    let d = dsw(dark);
    let style = md_style_scaled(dark, s.font_size);
    let copied_key_match = s.copied_feedback.as_ref().map(|(k, _)| k.clone());
    let wrapped_set = s.wrapped_code_blocks.clone();
    let wrapped_for_frame = wrapped_set.clone();

    Markdown::new(src)
        .streaming(streaming)
        .selectable(true)
        .scroll_wide(true)
        .code_wrap(move |block_idx, _| wrapped_set.contains(&(key_id, block_idx)))
        .code_frame(move |card, c| {
            let lang = c.language.unwrap_or("code").to_string();
            let block_idx = c.index;
            let src_owned = c.source.to_string();
            let copy_key = format!("copy-code-{key_id}-{block_idx}");
            let is_copied = copied_key_match.as_deref() == Some(copy_key.as_str());
            let is_wrapped = wrapped_for_frame.contains(&(key_id, block_idx));
            let show_wrap = c.overflows() || is_wrapped;

            let mut banner = row()
                .w_full()
                .h(30.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .fill(d.code_banner)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                .child(text(lang).font(type_t11(500.0)).color(d.tertiary))
                .child(spacer());

            if show_wrap {
                banner = banner.child(
                    row()
                        .key(format!("wrap-code-{key_id}-{block_idx}"))
                        .role("button")
                        .label(if is_wrapped { "取消代码换行" } else { "代码自动换行" })
                        .focusable(true)
                        .h(22.0)
                        .px(6.0)
                        .gap(4.0)
                        .radius(5.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(
                            icon(if is_wrapped { &icons::NOWRAP_FILL } else { &icons::WRAP_FILL }, 11.5)
                                .color(d.tertiary),
                        )
                        .child(text(if is_wrapped { "不换行" } else { "换行" }).font(type_t11(500.0)).color(d.tertiary))
                        .on_press(move |s: &mut State| {
                            if !s.wrapped_code_blocks.remove(&(key_id, block_idx)) {
                                s.wrapped_code_blocks.insert((key_id, block_idx));
                            }
                        }),
                );
            }

            banner = banner.child(
                row()
                    .key(format!("btn-{copy_key}"))
                    .role("button")
                    .label("复制代码块")
                    .focusable(true)
                    .h(22.0)
                    .px(6.0)
                    .gap(4.0)
                    .radius(5.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(
                        icon(if is_copied { &icons::CHECK } else { &icons::COPY }, 11.5)
                            .color(if is_copied { d.success } else { d.tertiary }),
                    )
                    .child(
                        text(if is_copied { "已复制" } else { "复制" })
                            .font(type_t11(500.0))
                            .color(if is_copied { d.success } else { d.tertiary }),
                    )
                    .on_press_tx(move |s: &mut State, tx| {
                        tx.copy(src_owned.clone());
                        s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                    }),
            );

            col()
                .key(format!("code-wrap-{key_id}-{block_idx}"))
                .w_full()
                .radius(8.0)
                .fill(d.code_bg)
                .border(0.8, d.border_l2)
                .clip_rounded(8.0)
                .child(banner)
                .child(card)
                .into()
        })
        .diff_frame({
            let copied_key_match = s.copied_feedback.as_ref().map(|(k, _)| k.clone());
            move |card, df| {
                let copy_key = format!("copy-diff-{key_id}-{}", df.index);
                let is_copied = copied_key_match.as_deref() == Some(copy_key.as_str());
                let patch_owned = df.source.to_string();
                col()
                    .key(format!("diff-wrap-{key_id}-{}", df.index))
                    .w_full()
                    .radius(8.0)
                    .fill(d.code_bg)
                    .border(0.8, d.border_l2)
                    .clip_rounded(8.0)
                    .child(
                        row()
                            .w_full()
                            .h(30.0)
                            .px(10.0)
                            .center_y()
                            .fill(d.code_banner)
                            .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                            .child(text("diff").font(type_t11(500.0)).color(d.tertiary))
                            .child(spacer())
                            .child(
                                row()
                                    .key(format!("btn-{copy_key}"))
                                    .role("button")
                                    .label("复制 Diff")
                                    .focusable(true)
                                    .h(22.0)
                                    .px(6.0)
                                    .gap(4.0)
                                    .radius(5.0)
                                    .center_y()
                                    .hover_fill(d.hover)
                                    .child(icon(if is_copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if is_copied { d.success } else { d.tertiary }))
                                    .child(text(if is_copied { "已复制" } else { "复制" }).font(type_t11(500.0)).color(if is_copied { d.success } else { d.tertiary }))
                                    .on_press_tx(move |s: &mut State, tx| {
                                        tx.copy(patch_owned.clone());
                                        s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                                    }),
                            ),
                    )
                    .child(card)
                    .into()
            }
        })
        .diagram_frame({
            let copied_key_match = s.copied_feedback.as_ref().map(|(k, _)| k.clone());
            move |card, dg| {
                let copy_key = format!("copy-diagram-{key_id}-{}", dg.index);
                let is_copied = copied_key_match.as_deref() == Some(copy_key.as_str());
                let src_owned = dg.source.to_string();
                col()
                    .key(format!("diagram-wrap-{key_id}-{}", dg.index))
                    .w_full()
                    .radius(8.0)
                    .fill(d.layer_1)
                    .border(0.8, d.border_l2)
                    .clip_rounded(8.0)
                    .child(
                        row()
                            .w_full()
                            .h(28.0)
                            .px(10.0)
                            .center_y()
                            .fill(d.code_banner)
                            .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                            .child(text("mermaid").font(type_t11(500.0)).color(d.tertiary))
                            .child(spacer())
                            .child(
                                row()
                                    .key(format!("btn-{copy_key}"))
                                    .role("button")
                                    .label("复制图表源码")
                                    .focusable(true)
                                    .h(22.0)
                                    .px(6.0)
                                    .gap(4.0)
                                    .radius(5.0)
                                    .center_y()
                                    .hover_fill(d.hover)
                                    .child(icon(if is_copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if is_copied { d.success } else { d.tertiary }))
                                    .child(text(if is_copied { "已复制" } else { "源码" }).font(type_t11(500.0)).color(if is_copied { d.success } else { d.tertiary }))
                                    .on_press_tx(move |s: &mut State, tx| {
                                        tx.copy(src_owned.clone());
                                        s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                                    }),
                            ),
                    )
                    .child(col().w_full().px(10.0).py(8.0).child(card))
                    .into()
            }
        })
        .on_link(|s: &mut State, url| {
            if s.link_opening == "sidebar" {
                s.open_browser_tab(Some(url.to_string()));
            } else {
                open_in_browser(url);
            }
        })
        .render(&style)
}

fn format_date_time(epoch_ms: u64) -> String {
    if epoch_ms == 0 {
        return String::new();
    }
    let hm = abs_time(epoch_ms);
    let secs = (epoch_ms / 1000) as i64;
    let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(secs) else {
        return hm;
    };
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let local = utc.to_offset(offset);
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if let Ok(now_utc) = time::OffsetDateTime::from_unix_timestamp(now_secs) {
        let now_local = now_utc.to_offset(offset);
        if now_local.date() == local.date() {
            return hm;
        }
    }
    format!("{:02}-{:02} {}", local.month() as u8, local.day(), hm)
}

fn approval_card(s: &State, r: &Row, info: &ApprovalInfo) -> El {
    let d = dsw(s.dark);
    let wf = waterfall_for(s, info);
    let (accent, bg, status_label) = match info.outcome.as_deref() {
        Some("allowed-once") => (d.success, d.success_bg, "已允许".to_string()),
        Some("rejected") => (d.error, d.error_bg, "已拒绝".to_string()),
        Some("cancelled") => (d.tertiary, d.layer_1, "已取消".to_string()),
        Some("unavailable") => (d.warn, d.warn_bg, "审批通道不可用".to_string()),
        Some(other) => (d.tertiary, d.layer_1, other.to_string()),
        None => {
            if let Some(w) = wf {
                match w.answered {
                    Some(true) => (d.blue, d.blue_bg, "已发送允许…".to_string()),
                    Some(false) => (d.error, d.error_bg, "已发送拒绝…".to_string()),
                    None => (d.warn, d.warn_bg, "需要确认".to_string()),
                }
            } else {
                (d.tertiary, d.layer_1, "等待确认（只读）".to_string())
            }
        }
    };
    let body_text = wf
        .map(|w| w.display.as_str())
        .filter(|t| !t.is_empty())
        .unwrap_or(&info.reason);

    let active_idx = s.active_approval_idx;
    let pending_pos = s
        .waterfalls
        .iter()
        .filter(|x| x.session_id == s.selected.as_deref().unwrap_or("") && x.answered.is_none())
        .position(|x| wf.is_some_and(|cur| cur.event_id == x.event_id));
    let is_active_pending = wf.is_some()
        && info.outcome.is_none()
        && pending_pos.is_some_and(|p| p == active_idx);

    let mut card = col()
        .key(format!("approval-card-{}", r.id))
        .w_full()
        .radius(10.0)
        .fill(bg)
        .border(
            if is_active_pending { 1.4 } else { 0.8 },
            if is_active_pending { d.blue } else { accent.alpha(0.35) },
        )
        .px(12.0)
        .py(10.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::SHIELD, 14.0).color(accent))
                .child(text(format!("权限请求 · {}", info.tool_name)).font(type_xs13(600.0)).color(d.text))
                .child(spacer())
                .child(
                    row()
                        .px(6.0)
                        .py(2.0)
                        .radius(5.0)
                        .fill(accent.alpha(0.14))
                        .child(text(status_label).font(type_t11(500.0)).color(accent)),
                ),
        );

    if !body_text.is_empty() {
        card = card.child(
            text(body_text)
                .font(type_xxs12(400.0))
                .color(d.secondary)
                .wrap()
                .selectable(true),
        );
    }

    if let Some(w) = wf
        && info.outcome.is_none()
        && w.answered.is_none()
    {
        let eid1 = w.event_id.clone();
        let eid2 = w.event_id.clone();
        card = card.child(
            row()
                .w_full()
                .gap(8.0)
                .pt(2.0)
                .child(
                    row()
                        .key(format!("approve-{}", w.event_id))
                        .role("button")
                        .label("允许执行")
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .radius(7.0)
                        .center_y()
                        .fill(d.blue)
                        .child(text("允许").font(type_xxs12(500.0)).color(d.inverted_fg))
                        .on_press(move |s: &mut State| s.answer_waterfall(&eid1, true)),
                )
                .child(
                    row()
                        .key(format!("deny-{}", w.event_id))
                        .role("button")
                        .label("拒绝执行")
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .radius(7.0)
                        .center_y()
                        .fill(d.layer_2)
                        .border(0.8, d.border_l2)
                        .child(text("拒绝").font(type_xxs12(500.0)).color(d.text))
                        .on_press(move |s: &mut State| s.answer_waterfall(&eid2, false)),
                ),
        );
    }
    if let Some(w) = wf
        && let Some(err) = &w.answer_error
    {
        card = card.child(text(format!("应答失败: {err}")).font(type_t11(400.0)).color(d.error).wrap());
    }
    card.into()
}

fn user_bubble(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let is_reply = r.source_kind == "user-question-reply";
    let copy_key = format!("copy-user-{}", r.id);
    let copied = s.copied_feedback.as_ref().is_some_and(|(k, _)| *k == copy_key);
    let body_copy = r.text.clone();
    let ts = r.time.map(format_date_time).unwrap_or_default();

    let mut bubble = col()
        .key(format!("user-bubble-{}", r.id))
        .max_w(580.0)
        .radius(14.0)
        .fill(d.bubble)
        .border(0.8, d.border_l1)
        .px(14.0)
        .py(10.0)
        .gap(6.0);

    if is_reply {
        bubble = bubble.child(
            row()
                .gap(4.0)
                .center_y()
                .child(icon(&icons::QUESTION, 12.0).color(d.blue))
                .child(text("问答回复").font(type_t11(500.0)).color(d.blue)),
        );
    }

    if !r.attachments.is_empty() {
        let sid = s.selected.as_deref().unwrap_or("");
        let mut chips = row().gap(6.0).flex_wrap();
        for (att_idx, att) in r.attachments.iter().enumerate() {
            let att_key = att
                .attachment_id
                .as_deref()
                .filter(|aid| !aid.is_empty() && !sid.is_empty())
                .map(|aid| format!("{sid}:{aid}"));
            if att.kind == "image"
                && let Some(ref key) = att_key
                && let Some((px, (iw, ih), _)) = s.attachment_pixels.get(key)
            {
                let fw = (*iw).max(1) as f32;
                let fh = (*ih).max(1) as f32;
                let scale = (160.0 / fw).min(120.0 / fh).min(1.0);
                let tw = (fw * scale).max(36.0);
                let th = (fh * scale).max(36.0);
                let k_open = key.clone();
                let n_open = if att.name.is_empty() {
                    "图片附件".to_string()
                } else {
                    att.name.clone()
                };
                chips = chips.child(
                    row()
                        .key(format!("user-att-img-{}-{att_idx}", r.id))
                        .role("button")
                        .label(format!("预览图片：{n_open}"))
                        .focusable(true)
                        .radius(8.0)
                        .border(0.8, d.border_l2)
                        .hover_fill(d.hover)
                        .child(el().size(tw, th).radius(8.0).clip_rounded(8.0).pixels(px))
                        .on_press(move |s: &mut State| {
                            s.lightbox_attachment = Some((k_open.clone(), n_open.clone()));
                        }),
                );
                continue;
            }
            let ic = if att.kind == "image" { &icons::DELIVER_DOC } else { &icons::PAPERCLIP };
            let sz = if att.size > 0 {
                format!(" ({}KB)", (att.size / 1024).max(1))
            } else {
                String::new()
            };
            chips = chips.child(
                row()
                    .px(8.0)
                    .py(3.0)
                    .gap(5.0)
                    .radius(6.0)
                    .center_y()
                    .fill(d.layer_1)
                    .border(0.8, d.border_l2)
                    .child(icon(ic, 12.0).color(d.secondary))
                    .child(text(format!("{}{}", att.name, sz)).font(type_t11(500.0)).color(d.secondary)),
            );
        }
        bubble = bubble.child(chips);
    }

    bubble = bubble.child(
        text(r.text.clone())
            .font(type_s14(400.0))
            .color(d.text)
            .wrap()
            .selectable(true),
    );

    let meta = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(spacer())
        .child(if ts.is_empty() {
            el()
        } else {
            text(ts).font(type_t11(400.0)).color(d.caption).into()
        })
        .child(
            row()
                .key(copy_key.clone())
                .role("button")
                .label("复制用户消息")
                .focusable(true)
                .h(20.0)
                .px(5.0)
                .gap(3.0)
                .radius(5.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if copied { d.success } else { d.tertiary }))
                .on_press_tx(move |s: &mut State, tx| {
                    tx.copy(body_copy.clone());
                    s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                }),
        );

    col()
        .w_full()
        .items_end()
        .gap(3.0)
        .child(bubble)
        .child(meta)
        .into()
}

fn trigger_node(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let badge = match r.source_kind.as_str() {
        "schedule" => "定时任务触发",
        "goal" => "自主目标推进",
        "webhook" => "Webhook 触发",
        "github" => "GitHub 事件",
        "subagent" => "子智能体委派",
        "job" => "后台任务",
        "plugin" => "插件事件",
        "team" => "团队协同",
        other => other,
    };
    row()
        .key(format!("trigger-row-{}", r.id))
        .w_full()
        .px(10.0)
        .py(6.0)
        .gap(8.0)
        .radius(8.0)
        .center_y()
        .fill(d.layer_1)
        .border(0.8, d.border_l1)
        .child(icon(&icons::CLOCK, 13.0).color(d.blue))
        .child(
            row()
                .px(6.0)
                .py(1.0)
                .radius(4.0)
                .fill(d.blue.alpha(0.14))
                .child(text(badge).font(type_t11(500.0)).color(d.blue)),
        )
        .child(
            text(r.text.lines().next().unwrap_or("").trim().to_string())
                .font(type_xxs12(400.0))
                .color(d.secondary)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .into()
}

fn reasoning_row(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let rid = r.id;
    let expanded = s.is_tool_expanded(rid);
    let chars = r.text.chars().count();
    let preview = r.text.lines().next().unwrap_or("").trim();

    let hdr = row()
        .key(format!("reasoning-hdr-{rid}"))
        .role("button")
        .label(format!("思考过程（{chars} 字）"))
        .focusable(true)
        .w_full()
        .h(26.0)
        .px(8.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.hover)
        .child(icon(&icons::THINK, 12.5).color(d.tertiary))
        .child(text("思考过程").font(type_xxs12(500.0)).color(d.tertiary))
        .child(text(format!("· {chars} 字")).font(type_t11(400.0)).color(d.caption))
        .child(if !expanded && !preview.is_empty() {
            text(preview).font(type_t11(400.0)).color(d.caption).truncate().grow(1.0).min_w(0.0).into()
        } else {
            spacer().into()
        })
        .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.5).color(d.tertiary))
        .on_press(move |s: &mut State| {
            s.toggle_tool_expanded(rid);
        });

    let mut box_el = col().key(format!("reasoning-{rid}")).w_full().child(hdr);
    if expanded {
        box_el = box_el.child(
            col()
                .w_full()
                .ml(10.0)
                .pl(10.0)
                .py(4.0)
                .border_sides([0.0, 0.0, 0.0, 1.5], d.border_l2)
                .child(
                    text(r.text.clone())
                        .font(type_xxs12(400.0))
                        .color(d.tertiary)
                        .wrap()
                        .selectable(true),
                ),
        );
    }
    box_el.into()
}

fn compaction_item(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let rid = r.id;
    let expanded = s.is_tool_expanded(rid);
    let cmp = r.compaction.as_ref();
    let label = if let Some(c) = cmp {
        if c.shadowed_items > 0 {
            format!("上下文已压缩：{} 条内容 · {} tokens 折叠为摘要", c.shadowed_items, fmt_tokens(c.shadowed_tokens))
        } else {
            format!("上下文已压缩：{} tokens 折叠为摘要", fmt_tokens(c.shadowed_tokens))
        }
    } else {
        r.text.clone()
    };

    let hdr = row()
        .key(format!("compact-hdr-{rid}"))
        .role("button")
        .label(label.clone())
        .focusable(true)
        .w_full()
        .py(4.0)
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0).h(0.8).fill(d.border_l2))
        .child(icon(&icons::COMPACT, 12.0).color(d.tertiary))
        .child(text(label).font(type_t11(500.0)).color(d.tertiary))
        .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.0).color(d.tertiary))
        .child(el().grow(1.0).h(0.8).fill(d.border_l2))
        .on_press(move |s: &mut State| {
            s.toggle_tool_expanded(rid);
        });

    let mut out = col().key(format!("compact-{rid}")).w_full().py(4.0).gap(4.0).child(hdr);
    if expanded
        && let Some(c) = cmp
        && !c.summary.is_empty()
    {
        out = out.child(
            col()
                .w_full()
                .radius(8.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l1)
                .px(12.0)
                .py(8.0)
                .child(text(c.summary.clone()).font(type_xxs12(400.0)).color(d.secondary).wrap().selectable(true)),
        );
    }
    out.into()
}

fn retry_item(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let label = if let Some(ri) = &r.retry {
        let max_s = ri.max_attempts.map(|m| format!("/{m}")).unwrap_or_default();
        let delay = if ri.delay_ms >= 1000 {
            format!(" · 等待 {:.1}s", ri.delay_ms as f64 / 1000.0)
        } else if ri.delay_ms > 0 {
            format!(" · 等待 {}ms", ri.delay_ms)
        } else {
            String::new()
        };
        format!("模型请求重试 #{}{}{} — {}", ri.attempt, max_s, delay, ri.error)
    } else {
        r.text.clone()
    };
    row()
        .key(format!("retry-{}", r.id))
        .w_full()
        .px(10.0)
        .py(6.0)
        .gap(7.0)
        .radius(8.0)
        .center_y()
        .fill(d.warn_bg)
        .border(0.8, d.warn.alpha(0.30))
        .child(icon(&icons::REFRESH, 13.0).color(d.warn_label))
        .child(text(label).font(type_xxs12(400.0)).color(d.warn_label).wrap().grow(1.0).min_w(0.0))
        .into()
}

fn workflow_panel(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let Some(wf) = &r.workflow else {
        return el();
    };
    let (st_label, st_col) = match wf.status.as_str() {
        "running" => ("执行中", d.blue),
        "error" | "failed" => ("失败", d.error),
        "aborted" | "cancelled" => ("已中止", d.warn_label),
        _ => ("已完成", d.success),
    };
    let mut card = col()
        .key(format!("workflow-{}", r.id))
        .w_full()
        .radius(10.0)
        .fill(d.layer_1)
        .border(0.8, d.border_l2)
        .px(12.0)
        .py(9.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::AGENT_PRESET, 14.0).color(st_col))
                .child(text(format!("工作流 · {}", wf.name)).font(type_xs13(600.0)).color(d.text))
                .child(spacer())
                .child(
                    row()
                        .px(6.0)
                        .py(2.0)
                        .radius(5.0)
                        .fill(st_col.alpha(0.14))
                        .child(text(st_label).font(type_t11(500.0)).color(st_col)),
                ),
        );
    for m in &wf.members {
        let (mc, mg) = match m.status.as_str() {
            "running" => (d.blue, "◉"),
            "error" | "failed" => (d.error, "✗"),
            _ => (d.success, "✓"),
        };
        let phase_s = m.phase.as_deref().map(|p| format!(" ({p})")).unwrap_or_default();
        card = card.child(
            row()
                .w_full()
                .gap(7.0)
                .center_y()
                .pl(4.0)
                .child(text(mg).font(type_t11(600.0)).color(mc).w(12.0))
                .child(text(format!("{}{}", m.label, phase_s)).font(type_xxs12(400.0)).color(d.secondary).grow(1.0).min_w(0.0).truncate())
                .child(text(m.status.clone()).font(type_t11(400.0)).color(mc)),
        );
    }
    card.into()
}

fn render_process_item(s: &State, r: &Row, streaming: bool) -> El {
    let d = dsw(s.dark);
    if r.kind == RowKind::Reasoning {
        return reasoning_row(s, r);
    }
    if r.kind == RowKind::Retry {
        return retry_item(s, r);
    }
    if r.kind == RowKind::WorkflowRun {
        return workflow_panel(s, r);
    }
    if let Some(ti) = &r.tool {
        return tools::render_tool_row(s, r, ti, 0);
    }
    if r.kind == RowKind::Assistant {
        return col()
            .key(format!("proc-asst-{}", r.id))
            .w_full()
            .pl(10.0)
            .border_sides([0.0, 0.0, 0.0, 1.5], d.border_l2)
            .child(assistant_md(s, r.id, &r.text, streaming))
            .into();
    }
    if r.kind == RowKind::Error {
        return row()
            .key(format!("proc-err-{}", r.id))
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(6.0)
            .radius(8.0)
            .fill(d.error_bg)
            .border(0.8, d.error.alpha(0.30))
            .child(icon(&icons::CLOSE_CIRCLE_FILL, 13.0).color(d.error))
            .child(text(r.text.clone()).font(type_xxs12(400.0)).color(d.error).wrap().selectable(true).grow(1.0).min_w(0.0))
            .into();
    }
    text(r.text.clone()).font(type_xxs12(400.0)).color(d.tertiary).wrap().into()
}

fn render_diff_view(s: &State, diff: &ChangesDiff) -> El {
    let d = dsw(s.dark);
    let mut box_el = col()
        .w_full()
        .radius(7.0)
        .fill(d.code_bg)
        .border(0.8, d.border_l2)
        .py(4.0);
    if diff.kind == "binary" {
        return box_el
            .px(10.0)
            .py(8.0)
            .child(text("二进制文件，暂不支持文本 Diff").font(type_t11(400.0)).color(d.tertiary))
            .into();
    }
    if diff.kind == "oversized" {
        return box_el
            .px(10.0)
            .py(8.0)
            .child(text("文件过大，请点击「打开」查看全文").font(type_t11(400.0)).color(d.tertiary))
            .into();
    }
    if diff.hunks.is_empty() {
        return box_el
            .px(10.0)
            .py(8.0)
            .child(text("无文本差异 hunks").font(type_t11(400.0)).color(d.tertiary))
            .into();
    }
    let mono = TextStyle::new(11.5, 400.0).mono().lh(16.0);
    let badge = if !diff.before && diff.after {
        Some(("新增文件", d.success))
    } else if diff.before && !diff.after {
        Some(("已删除", d.error))
    } else if diff.coarse {
        Some(("粗略对比", d.warn_label))
    } else {
        None
    };
    if let Some((blabel, bcol)) = badge {
        box_el = box_el.child(
            row()
                .w_full()
                .px(10.0)
                .py(2.0)
                .gap(6.0)
                .child(text(diff.display.clone()).font(type_t11(500.0)).color(d.tertiary))
                .child(text(blabel).font(type_t11(500.0)).color(bcol)),
        );
    }
    let lang = crate::files_panel::ext_lang(&diff.display);
    for h in &diff.hunks {
        box_el = box_el.child(
            text(format!("@@ -{},{} +{},{} @@", h.old_start, h.old_lines, h.new_start, h.new_lines))
                .font(mono)
                .color(d.blue)
                .px(10.0)
                .py(2.0),
        );
        for ln in h.lines.iter().take(120) {
            let (body_txt, kind) = if let Some(rest) = ln.strip_prefix('+') {
                (rest, 1i8)
            } else if let Some(rest) = ln.strip_prefix('-') {
                (rest, -1i8)
            } else if let Some(rest) = ln.strip_prefix(' ') {
                (rest, 0i8)
            } else {
                (ln.as_str(), 0i8)
            };
            let (bg, fg, bar_c, prefix) = if kind > 0 {
                (d.success_bg.alpha(0.65), d.text, d.success, "+")
            } else if kind < 0 {
                (d.error_bg, d.text, d.error, "-")
            } else {
                (Color::TRANSPARENT, d.secondary, Color::TRANSPARENT, " ")
            };
            let spans = crate::files_panel::highlight_single_line(lang, body_txt, s.dark);
            let txt = if body_txt.is_empty() { " ".to_string() } else { body_txt.to_string() };
            box_el = box_el.child(
                row()
                    .w_full()
                    .fill(bg)
                    .child(el().w(2.0).min_h(18.0).fill(bar_c))
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .px(8.0)
                            .py(1.0)
                            .gap(6.0)
                            .child(text(prefix).font(mono).color(if kind == 0 { d.caption } else { bar_c }))
                            .child(text(txt).font(mono).color(fg).spans(spans).wrap().selectable(true).grow(1.0).min_w(0.0)),
                    ),
            );
        }
    }
    box_el.into()
}

fn changed_files_card(s: &State, seq: u64, turn: u64, fallback_text: &str) -> El {
    let d = dsw(s.dark);
    let expanded = s.expanded_change_cards.contains(&seq);
    let summary = s.changes_summaries.get(&seq);
    let loading = s.changes_loading.contains(&seq);
    let header_title = match summary {
        Some(Ok(sum)) => format!("{} 个文件已变更 (+{} -{})", sum.total.max(sum.files.len() as u64), sum.added, sum.deleted),
        _ => fallback_text.to_string(),
    };

    let hdr = row()
        .w_full()
        .h(34.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .child(
            row()
                .key(format!("changes-card-hdr-{seq}"))
                .role("button")
                .label(header_title.clone())
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .h(28.0)
                .px(6.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(&icons::EDIT, 13.5).color(d.blue))
                .child(text(header_title).font(type_xxs12(500.0)).color(d.text))
                .child(text(format!("回合 {turn}")).font(type_t11(400.0)).color(d.caption))
                .child(spacer())
                .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 12.0).color(d.tertiary))
                .on_press(move |s: &mut State| {
                    if s.expanded_change_cards.remove(&seq) {
                        return;
                    }
                    s.expanded_change_cards.insert(seq);
                    if !s.changes_summaries.contains_key(&seq)
                        && !s.changes_loading.contains(&seq)
                        && let Some(sid) = s.selected.clone()
                    {
                        s.changes_loading.insert(seq);
                        s.send(Cmd::FetchChangesSummary { session_id: sid, seq });
                    }
                }),
        )
        .child(
            row()
                .key(format!("changes-card-side-{seq}"))
                .role("button")
                .label("在侧边栏查看")
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(&icons::PANEL_RIGHT, 12.0).color(d.secondary))
                .child(text("在侧边栏查看").font(type_t11(500.0)).color(d.secondary))
                .on_press(move |s: &mut State| {
                    s.open_changes_review_tab(seq, turn, 0);
                }),
        );

    let mut card = col()
        .key(format!("changes-card-{seq}"))
        .w_full()
        .radius(10.0)
        .fill(d.layer_1)
        .border(0.8, d.border_l2)
        .child(hdr);

    if expanded {
        let mut body = col().w_full().px(12.0).pb(10.0).gap(6.0);
        match summary {
            None if loading => {
                body = body.child(text("正在加载变更文件列表…").font(type_xxs12(400.0)).color(d.tertiary));
            }
            None => {
                body = body.child(text("等待加载变更摘要…").font(type_xxs12(400.0)).color(d.tertiary));
            }
            Some(Err(err)) => {
                body = body.child(text(format!("加载变更失败: {err}")).font(type_xxs12(400.0)).color(d.error).wrap());
            }
            Some(Ok(sum)) => {
                for (idx, f) in sum.files.iter().enumerate() {
                    let file_open = s.expanded_change_files.contains(&(seq, idx));
                    let tag = if f.binary {
                        Some("二进制")
                    } else if f.oversized {
                        Some("过大")
                    } else {
                        None
                    };
                    let mut f_row = row()
                        .key(format!("chg-file-{seq}-{idx}"))
                        .role("button")
                        .label(format!("展开变更文件 {}", f.display))
                        .focusable(true)
                        .w_full()
                        .h(28.0)
                        .px(8.0)
                        .gap(8.0)
                        .radius(6.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(icon(&icons::FILE_TEXT, 12.5).color(d.secondary))
                        .child(text(f.display.clone()).font(type_xxs12(500.0)).color(d.text).truncate().grow(1.0).min_w(0.0));
                    if let Some(tg) = tag {
                        f_row = f_row.child(text(tg).font(type_t11(400.0)).color(d.caption));
                    }
                    let f_row = f_row
                        .child(text(format!("+{}", f.added)).font(type_t11(500.0)).color(d.success))
                        .child(text(format!("-{}", f.deleted)).font(type_t11(500.0)).color(d.error))
                        .child(
                            row()
                                .key(format!("chg-open-{seq}-{idx}"))
                                .role("button")
                                .label(format!("在编辑器打开 {}", f.display))
                                .focusable(true)
                                .h(20.0)
                                .px(6.0)
                                .radius(4.0)
                                .center_y()
                                .hover_fill(d.active)
                                .child(text("打开").font(type_t11(500.0)).color(d.blue))
                                .on_press(move |s: &mut State| {
                                    if let Some(sid) = s.selected.clone() {
                                        s.send(Cmd::OpenChangedFile { session_id: sid, seq, index: idx });
                                    }
                                }),
                        )
                        .on_press(move |s: &mut State| {
                            if s.expanded_change_files.remove(&(seq, idx)) {
                                return;
                            }
                            s.expanded_change_files.insert((seq, idx));
                            if !s.changes_diffs.contains_key(&(seq, idx))
                                && let Some(sid) = s.selected.clone()
                            {
                                s.send(Cmd::FetchChangesDiff { session_id: sid, seq, index: idx });
                            }
                        });
                    body = body.child(f_row);
                    if file_open {
                        if let Some(res) = s.changes_diffs.get(&(seq, idx)) {
                            match res {
                                Ok(diff) => body = body.child(render_diff_view(s, diff)),
                                Err(e) => {
                                    body = body.child(text(format!("加载 Diff 失败: {e}")).font(type_t11(400.0)).color(d.error));
                                }
                            }
                        } else {
                            body = body.child(text("正在加载 Diff…").font(type_t11(400.0)).color(d.tertiary).px(8.0));
                        }
                    }
                }
            }
        }
        card = card.child(body);
    }

    card.into()
}

fn deliverables_grid(s: &State) -> El {
    let d = dsw(s.dark);
    if s.timeline.deliverables.is_empty() {
        return el();
    }
    let make_card = |i: usize, path: &String, desc: &String| -> El {
        let p_click = path.clone();
        let name = path.replace('\\', "/").rsplit('/').next().unwrap_or(path).to_string();
        row()
            .key(format!("deliverable-card-{i}"))
            .role("button")
            .label(format!("交付物 {name}"))
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .px(12.0)
            .py(9.0)
            .gap(10.0)
            .radius(10.0)
            .center_y()
            .fill(d.layer_1)
            .hover_fill(d.hover)
            .border(0.8, d.border_l2)
            .child(icon(&icons::DELIVER_DOC, 16.0).color(d.blue))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(name).font(type_xs13(500.0)).color(d.text).truncate())
                    .child(
                        text(if desc.is_empty() { path.clone() } else { desc.clone() })
                            .font(type_t11(400.0))
                            .color(d.tertiary)
                            .truncate(),
                    ),
            )
            .child(icon(&icons::RIGHT_UP, 12.0).color(d.tertiary))
            .on_press(move |s: &mut State| {
                s.open_file_in_right_sidebar(&p_click);
            })
            .into()
    };
    let mut grid = col().w_full().gap(8.0);
    for (pair_idx, pair) in s.timeline.deliverables.chunks(2).enumerate() {
        let mut r = row().w_full().gap(8.0);
        for (j, (path, desc)) in pair.iter().enumerate() {
            r = r.child(make_card(pair_idx * 2 + j, path, desc));
        }
        if pair.len() == 1 {
            r = r.child(el().grow(1.0).min_w(0.0));
        }
        grid = grid.child(r);
    }
    col().w_full().gap(4.0).child(text("交付物").font(type_t11(600.0)).color(d.tertiary)).child(grid).into()
}

fn turn_footer(
    s: &State,
    layers: &mut Vec<El>,
    turn_key: u64,
    copy_text: String,
    msg_id: Option<String>,
    fork_seq: Option<u64>,
    boundary: Option<&TurnBoundaryInfo>,
    boundary_text: Option<&str>,
    turn_time: Option<u64>,
) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let copy_key = format!("copy-turn-{turn_key}");
    let copied = s.copied_feedback.as_ref().is_some_and(|(k, _)| *k == copy_key);

    let mut bar = row().w_full().pt(4.0).gap(4.0).center_y();

    if !copy_text.is_empty() {
        let payload = copy_text;
        bar = bar.child(
            row()
                .key(copy_key.clone())
                .role("button")
                .label("复制助手回答")
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 12.5).color(if copied { d.success } else { d.tertiary }))
                .child(if copied { text("已复制").font(type_t11(500.0)).color(d.success).into() } else { el() })
                .on_press_tx(move |s: &mut State, tx| {
                    tx.copy(payload.clone());
                    s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                }),
        );
    }

    if let Some(mid) = msg_id.filter(|m| !m.is_empty()) {
        let cur_rating = s.feedback.get(&mid).map(|(r, _)| r.as_str());
        let like_on = cur_rating == Some("positive");
        let dislike_on = cur_rating == Some("negative");
        let m1 = mid.clone();
        let m2 = mid.clone();

        bar = bar.child(
            row()
                .key(format!("like-msg-{mid}"))
                .role("button")
                .label(if like_on { "取消赞" } else { "赞此回复" })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(if like_on { &icons::LIKE_FILL } else { &icons::LIKE_OUTLINE }, 13.0).color(if like_on { d.blue } else { d.tertiary }))
                .on_press(move |s: &mut State| s.toggle_feedback(m1.clone(), "positive")),
        );

        bar = bar.child(
            row()
                .key(format!("dislike-msg-{mid}"))
                .role("button")
                .label(if dislike_on { "取消踩" } else { "反馈问题" })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(if dislike_on { &icons::DISLIKE_FILL } else { &icons::DISLIKE_OUTLINE }, 13.0).color(if dislike_on { d.error } else { d.tertiary }))
                .on_press(move |s: &mut State| {
                    if dislike_on {
                        s.toggle_feedback(m2.clone(), "negative");
                    } else {
                        close_all_popovers(s);
                        s.msg_feedback_target = Some(m2.clone());
                        s.msg_feedback_category.clear();
                        s.msg_feedback_edit = TextEdit::default();
                    }
                }),
        );
    }

    if let Some(at_seq) = fork_seq
        && at_seq > 0
    {
        bar = bar.child(
            row()
                .key(format!("fork-turn-{turn_key}"))
                .role("button")
                .label("从此分支新建会话")
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(&icons::BRANCH, 12.5).color(d.tertiary))
                .child(text("分支").font(type_t11(400.0)).color(d.tertiary))
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone() {
                        s.send(Cmd::ForkSession { session_id: sid, at_seq: Some(at_seq) });
                    }
                }),
        );
    }

    bar = bar.child(spacer());

    if let Some(bi) = boundary
        && s.performance_usage != "compact"
    {
        let total_in = bi.input_tokens + bi.cache_read + bi.cache_write;
        let tok_summary = if total_in + bi.output_tokens > 0 {
            format!("{} tok", fmt_tokens(total_in + bi.output_tokens))
        } else {
            String::new()
        };
        let dur_s = if bi.duration_ms > 0 {
            let secs = bi.duration_ms / 1000;
            if secs >= 60 {
                format!("{}分{}秒", secs / 60, secs % 60)
            } else {
                format!("{}秒", secs.max(1))
            }
        } else {
            String::new()
        };
        let chip_label = if !tok_summary.is_empty() {
            tok_summary.clone()
        } else if let Some(bt) = boundary_text
            && !bt.is_empty()
        {
            bt.to_string()
        } else {
            "本轮统计".to_string()
        };
        let open = s.turn_usage_popover == Some(turn_key);
        let hit_pct = if total_in > 0 {
            format!("{:.0}%", (bi.cache_read as f64 / total_in as f64) * 100.0)
        } else {
            "—".to_string()
        };
        let ts = turn_time.map(format_date_time).unwrap_or_default();

        let panel = col()
            .w(230.0)
            .px(12.0)
            .py(10.0)
            .gap(6.0)
            .child(text(format!("回合 {} 用量统计", bi.turn)).font(type_xxs12(600.0)).color(d.text))
            .child(stat_kv("耗时", if dur_s.is_empty() { "—" } else { &dur_s }, d))
            .child(stat_kv("未缓存输入", &fmt_tokens(bi.input_tokens), d))
            .child(stat_kv("缓存读取", &fmt_tokens(bi.cache_read), d))
            .child(stat_kv("缓存写入", &fmt_tokens(bi.cache_write), d))
            .child(stat_kv("输出", &fmt_tokens(bi.output_tokens), d))
            .child(stat_kv("推理思考", &fmt_tokens(bi.reasoning_tokens), d))
            .child(stat_kv("缓存命中率", &hit_pct, d))
            .child(if ts.is_empty() { el() } else { stat_kv("完成时刻", &ts, d) });

        let trigger = row()
            .h(22.0)
            .px(7.0)
            .gap(4.0)
            .radius(5.0)
            .center_y()
            .hover_fill(d.hover)
            .child(icon(&icons::GAUGE, 11.5).color(d.caption))
            .child(text(chip_label.clone()).font(type_t11(400.0)).color(d.caption));

        bar = bar.child(
            Popover::new(format!("turn-usage-pop-{turn_key}"))
                .label("本轮统计详情")
                .trigger(trigger)
                .open(open)
                .placement(Placement::TopEnd)
                .gutter(6.0)
                .padding(4.0)
                .child(rune_kit::popover::fit_scroll(panel))
                .on_close(move |s: &mut State| {
                    if s.turn_usage_popover == Some(turn_key) {
                        s.turn_usage_popover = None;
                    }
                })
                .build(&kit, layers)
                .role("button")
                .label(chip_label)
                .focusable(true)
                .focus_ring_radius(5.0)
                .on_press(move |s: &mut State| {
                    let next = s.turn_usage_popover != Some(turn_key);
                    close_all_popovers(s);
                    s.turn_usage_popover = next.then_some(turn_key);
                }),
        );
    } else if let Some(bt) = boundary_text
        && !bt.is_empty()
    {
        bar = bar.child(text(bt.to_string()).font(type_t11(400.0)).color(d.caption));
    }

    bar.into()
}

fn stat_kv(k: &str, v: &str, d: crate::theme::Dsw) -> El {
    row()
        .w_full()
        .center_y()
        .child(text(k).font(type_t11(400.0)).color(d.tertiary))
        .child(spacer())
        .child(text(v).font(type_t11(500.0)).color(d.text))
        .into()
}

struct TurnSegment<'a> {
    key: u64,
    turn_num: Option<u64>,
    indices: Vec<usize>,
    boundary_row: Option<(usize, &'a Row)>,
}

fn group_turns(rows: &[Row]) -> Vec<TurnSegment<'_>> {
    let mut out: Vec<TurnSegment<'_>> = Vec::new();
    let mut cur: Option<TurnSegment<'_>> = None;

    for (i, r) in rows.iter().enumerate() {
        let starts_new = matches!(r.kind, RowKind::User | RowKind::Trigger);
        if starts_new && cur.as_ref().is_some_and(|c| !c.indices.is_empty() || c.boundary_row.is_some()) {
            if let Some(finished) = cur.take() {
                out.push(finished);
            }
        }
        let seg = cur.get_or_insert_with(|| TurnSegment {
            key: r.id,
            turn_num: r.turn,
            indices: Vec::new(),
            boundary_row: None,
        });
        if seg.turn_num.is_none() {
            seg.turn_num = r.turn;
        }
        let is_boundary = r.kind == RowKind::Boundary || (r.kind == RowKind::Error && r.boundary.is_some());
        if is_boundary {
            seg.key = r.id;
            seg.boundary_row = Some((i, r));
            if let Some(finished) = cur.take() {
                out.push(finished);
            }
        } else {
            seg.indices.push(i);
        }
    }
    if let Some(rem) = cur
        && (!rem.indices.is_empty() || rem.boundary_row.is_some())
    {
        out.push(rem);
    }
    out
}

pub(crate) fn conversation_view(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let t = tok::theme(s.dark);
    let open_range = s.timeline.open_rows();

    let mut column = col().w_full().max_w(748.0).px(16.0).py(16.0).gap(14.0);

    if s.timeline.has_more {
        let label = if s.page_loading { "加载更早消息中…" } else { "↑ 加载更早消息" };
        let mut btn = row()
            .key("load-older")
            .role("button")
            .label(label)
            .focusable(true)
            .w_full()
            .h(30.0)
            .radius(8.0)
            .center()
            .fill(d.layer_1)
            .border(0.8, d.border_l1)
            .child(text(label).font(type_xxs12(500.0)).color(d.secondary));
        if !s.page_loading {
            btn = btn.hover_fill(d.hover).on_press(|s: &mut State| s.load_older());
        }
        column = column.child(btn);
    }

    let segments = group_turns(&s.timeline.rows);
    let total_turns = segments.len();
    let mut nav_items: Vec<(Option<u64>, Option<u64>, u64, String)> = Vec::new();

    for (seg_idx, seg) in segments.iter().enumerate() {
        let is_last_seg = seg_idx + 1 == total_turns;
        let completed = seg.boundary_row.is_some();
        let reason_kind = seg
            .boundary_row
            .and_then(|(_, br)| br.boundary.as_ref())
            .map(|b| b.reason_kind.as_str());
        let turn_key = seg.key;

        // 寻找关闭本回合的最终 Assistant 文本索引（若存在，总在 TurnProcessNodeView 之外保持可见）。
        let closing_asst_idx = seg
            .indices
            .iter()
            .rev()
            .copied()
            .find(|&idx| s.timeline.rows[idx].kind == RowKind::Assistant);

        // 对标上游 transcriptView（compact/standard/detailed/verbose）与 turnProcessAlwaysOpen：
        // detailed/verbose 展开过程抽屉；compact 已完结且非失败自动折叠；standard（默认）仅在已完结、非中止/失败且存在最终正文回答时自动折叠。
        let auto_fold = match s.transcript_view.as_str() {
            "detailed" | "verbose" => false,
            "compact" => completed && !matches!(reason_kind, Some("error")),
            _ => completed
                && closing_asst_idx.is_some()
                && !matches!(reason_kind, Some("aborted" | "interrupted" | "error")),
        };

        // 提取第一句用户输入标题供 TurnNavigator 使用。
        let disp_turn = seg.turn_num.unwrap_or((seg_idx + 1) as u64);
        let first_seq = seg
            .indices
            .iter()
            .filter_map(|&idx| s.timeline.rows[idx].seq)
            .min()
            .or_else(|| seg.boundary_row.and_then(|(_, br)| br.seq));
        if let Some(uidx) = seg.indices.iter().copied().find(|&idx| matches!(s.timeline.rows[idx].kind, RowKind::User | RowKind::Trigger)) {
            let preview = s.timeline.rows[uidx].text.lines().next().unwrap_or("").trim();
            let short: String = preview.chars().take(28).collect();
            nav_items.push((
                seg.turn_num,
                first_seq,
                turn_key,
                if short.is_empty() { format!("第 {disp_turn} 轮") } else { short },
            ));
        } else {
            nav_items.push((seg.turn_num, first_seq, turn_key, format!("第 {disp_turn} 轮")));
        }

        let mut process_indices: Vec<usize> = Vec::new();
        for &idx in &seg.indices {
            let r = &s.timeline.rows[idx];
            if Some(idx) == closing_asst_idx {
                continue;
            }
            if matches!(r.kind, RowKind::User | RowKind::Trigger | RowKind::Compaction | RowKind::ChangedFiles) {
                continue;
            }
            if r.kind == RowKind::Approval {
                continue;
            }
            if r.kind == RowKind::Error && r.tool.is_none() && r.boundary.is_none() {
                continue;
            }
            if r.kind == RowKind::Log {
                continue;
            }
            process_indices.push(idx);
        }

        let mut turn_col = col().key(format!("turn-sec-{turn_key}")).w_full().gap(10.0);
        let mut process_rendered = false;

        for &idx in &seg.indices {
            let r = &s.timeline.rows[idx];
            let streaming = open_range.is_some_and(|(st, en)| idx >= st && idx < en);

            if Some(idx) == closing_asst_idx {
                if !process_indices.is_empty() && !process_rendered {
                    turn_col = turn_col.child(render_process_drawer(s, turn_key, auto_fold, reason_kind, &process_indices, open_range, seg.boundary_row.and_then(|(_, br)| br.turn_dur)));
                    process_rendered = true;
                }
                let mut msg_col = col().key(format!("asst-closing-{}", r.id)).w_full().gap(6.0);
                msg_col = msg_col.child(assistant_md(s, r.id, &r.text, streaming));
                if r.stopped {
                    msg_col = msg_col.child(
                        row()
                            .px(8.0)
                            .py(2.0)
                            .radius(5.0)
                            .fill(d.layer_1)
                            .border(0.8, d.border_l2)
                            .child(text("已停止").font(type_t11(500.0)).color(d.tertiary)),
                    );
                }
                turn_col = turn_col.child(wrap_tl_row(s, r.id, msg_col.into()));
                continue;
            }

            if process_indices.contains(&idx) {
                if !process_rendered {
                    turn_col = turn_col.child(render_process_drawer(s, turn_key, auto_fold, reason_kind, &process_indices, open_range, seg.boundary_row.and_then(|(_, br)| br.turn_dur)));
                    process_rendered = true;
                }
                continue;
            }

            match r.kind {
                RowKind::User => turn_col = turn_col.child(wrap_tl_row(s, r.id, user_bubble(s, r))),
                RowKind::Trigger => turn_col = turn_col.child(wrap_tl_row(s, r.id, trigger_node(s, r))),
                RowKind::Approval => {
                    if let Some(info) = &r.approval {
                        turn_col = turn_col.child(wrap_tl_row(s, r.id, approval_card(s, r, info)));
                    }
                }
                RowKind::Compaction => turn_col = turn_col.child(wrap_tl_row(s, r.id, compaction_item(s, r))),
                RowKind::ChangedFiles => {
                    if let Some(cf) = r.changed_files {
                        turn_col = turn_col.child(changed_files_card(s, cf.seq, cf.turn, &r.text));
                    }
                }
                RowKind::Error => {
                    turn_col = turn_col.child(wrap_tl_row(
                        s,
                        r.id,
                        row()
                            .key(format!("err-row-{}", r.id))
                            .w_full()
                            .px(12.0)
                            .py(8.0)
                            .gap(8.0)
                            .radius(8.0)
                            .fill(d.error_bg)
                            .border(0.8, d.error.alpha(0.32))
                            .child(icon(&icons::CLOSE_CIRCLE_FILL, 14.0).color(d.error))
                            .child(text(r.text.clone()).font(type_xxs12(400.0)).color(d.error).wrap().selectable(true).grow(1.0).min_w(0.0))
                            .into(),
                    ));
                }
                RowKind::Log => {
                    turn_col = turn_col.child(
                        text(r.text.clone())
                            .key(format!("log-row-{}", r.id))
                            .font(type_t11(400.0))
                            .color(d.tertiary)
                            .px(4.0)
                            .wrap(),
                    );
                }
                _ => {}
            }
        }

        if !process_indices.is_empty() && !process_rendered {
            turn_col = turn_col.child(render_process_drawer(s, turn_key, auto_fold, reason_kind, &process_indices, open_range, seg.boundary_row.and_then(|(_, br)| br.turn_dur)));
        }

        // TurnTailNodeView：错误/超长告警 + 交付物 + 单回合页脚
        if let Some((_, br)) = seg.boundary_row {
            if let Some(bi) = &br.boundary {
                if bi.reason_kind == "error" {
                    let msg = bi.error_message.as_deref().unwrap_or("回合因错误终止");
                    turn_col = turn_col.child(
                        row()
                            .w_full()
                            .px(12.0)
                            .py(8.0)
                            .gap(8.0)
                            .radius(8.0)
                            .fill(d.error_bg)
                            .border(0.8, d.error.alpha(0.35))
                            .child(icon(&icons::WARNING_TRIANGLE, 14.0).color(d.error))
                            .child(text(msg.to_string()).font(type_xxs12(400.0)).color(d.error).wrap().selectable(true).grow(1.0).min_w(0.0)),
                    );
                } else if matches!(bi.reason_kind.as_str(), "max_tokens" | "max-tokens") {
                    turn_col = turn_col.child(
                        row()
                            .w_full()
                            .px(12.0)
                            .py(7.0)
                            .gap(7.0)
                            .radius(8.0)
                            .fill(d.warn_bg)
                            .border(0.8, d.warn.alpha(0.32))
                            .child(icon(&icons::WARNING_TRIANGLE, 13.5).color(d.warn_label))
                            .child(text("已达到单回合最大输出限制").font(type_xxs12(500.0)).color(d.warn_label)),
                    );
                }
            }
        }

        if is_last_seg && !s.timeline.deliverables.is_empty() {
            turn_col = turn_col.child(deliverables_grid(s));
        }

        let copy_text = closing_asst_idx.map(|i| s.timeline.rows[i].text.clone()).unwrap_or_default();
        let msg_id = closing_asst_idx.and_then(|i| s.timeline.rows[i].message_id.clone());
        let fork_seq = closing_asst_idx
            .and_then(|i| s.timeline.rows[i].seq)
            .or_else(|| seg.boundary_row.and_then(|(_, b)| b.seq));
        let boundary = seg.boundary_row.and_then(|(_, b)| b.boundary.as_ref());
        let boundary_text = seg.boundary_row.map(|(_, b)| b.text.as_str());
        let turn_time = seg.boundary_row.and_then(|(_, b)| b.time);

        if closing_asst_idx.is_some() || boundary.is_some() {
            turn_col = turn_col.child(turn_footer(
                s,
                layers,
                turn_key,
                copy_text,
                msg_id,
                fork_seq,
                boundary,
                boundary_text,
                turn_time,
            ));
        }

        column = column.child(turn_col);
    }

    if let Some(ref working) = s.timeline.working {
        let label = if s.timeline.compaction_active.is_some() {
            "正在压缩上下文…".to_string()
        } else {
            working.label()
        };
        let elapsed = s
            .timeline
            .turn_start_ms
            .and_then(|t0| {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|dur| dur.as_millis() as u64)
                    .unwrap_or(0);
                if t0 >= 1_000_000_000_000 && now_ms > t0 && (now_ms - t0) < 86_400_000 {
                    let secs = (now_ms - t0) / 1000;
                    Some(format!("{secs}s"))
                } else {
                    None
                }
            })
            .unwrap_or_default();
        let dots = match s.tick % 4 {
            0 => "·",
            1 => "··",
            2 => "···",
            _ => "····",
        };
        column = column.child(
            row()
                .key("running-status")
                .w_full()
                .py(6.0)
                .gap(8.0)
                .center_y()
                .child(el().w(8.0).h(8.0).radius(4.0).fill(d.blue))
                .child(text(format!("{label} {dots}")).font(type_xxs12(500.0)).color(d.secondary))
                .child(if elapsed.is_empty() { el() } else { text(elapsed).font(type_t11(400.0)).color(d.caption).into() }),
        );
    } else if s.timeline.compaction_active.is_some() {
        column = column.child(
            row()
                .key("compaction-status")
                .w_full()
                .py(6.0)
                .gap(8.0)
                .center_y()
                .child(icon(&icons::COMPACT, 13.0).color(d.blue))
                .child(text("正在压缩上下文摘要…").font(type_xxs12(500.0)).color(d.secondary)),
        );
    }

    if s.timeline.rows.is_empty() {
        column = column.child(
            row()
                .w_full()
                .pt(80.0)
                .center()
                .child(text("本会话尚无消息").font(type_xs13(400.0)).color(d.tertiary)),
        );
    }

    column = column.child(el().key("timeline-bottom-anchor").w_full().h(1.0));

    let off = Rc::clone(&s.scroll_off);
    let max = Rc::clone(&s.scroll_max);
    let scroller = col()
        .key("timeline-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .scroll(ScrollSpec { stick_bottom: true })
        .on_scroll_offset(move |pos: rune::ScrollPos| {
            off.set(pos.offset[1]);
            max.set(pos.max[1]);
        })
        .child(column);

    let mut container = col().w_full().grow(1.0).min_h(0.0).child(scroller);

    // Scroll-to-bottom FAB（滚离底部 > 80px 时浮现）
    if s.scroll_max.get() - s.scroll_off.get() > 80.0 {
        container = container.child(
            row()
                .key("scroll-bottom-fab")
                .pin(None, None, Some(20.0), Some(14.0))
                .role("button")
                .label("回到底部")
                .focusable(true)
                .w(34.0)
                .h(34.0)
                .radius(17.0)
                .center()
                .fill(d.elevated_fill)
                .hover_fill(d.floating_hover)
                .border(0.8, d.border_l2)
                .shadow(4.0, 14.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.14 }))
                .child(icon(&icons::ARROW_DOWN, 14.0).color(d.text))
                .on_press_tx(|_s: &mut State, tx| tx.scroll_into_view("timeline-bottom-anchor")),
        );
    }

    // TurnNavigator（多轮对话右上角快速定位条，由 turn_outline 与已加载段落共同驱动）
    let mut outline_entries: Vec<(u64, u64, String, Option<u64>)> = Vec::new();
    if !s.timeline.turn_outline.is_empty() {
        for o in &s.timeline.turn_outline {
            let first_line = o.prompt.lines().next().unwrap_or("").trim();
            let short: String = first_line.chars().take(28).collect();
            let label = if short.is_empty() {
                format!("第 {} 轮", o.turn)
            } else {
                short
            };
            let loaded_key = nav_items
                .iter()
                .find(|(tn, seq, _, _)| *tn == Some(o.turn) || *seq == Some(o.seq))
                .map(|(_, _, tk, _)| *tk)
                .or_else(|| {
                    s.timeline
                        .rows
                        .iter()
                        .find(|r| r.turn == Some(o.turn) || r.seq == Some(o.seq))
                        .map(|r| r.id)
                });
            outline_entries.push((o.turn, o.seq, label, loaded_key));
        }
    } else {
        for (idx, (tn, seq, tk, summary)) in nav_items.iter().enumerate() {
            outline_entries.push((
                tn.unwrap_or((idx + 1) as u64),
                seq.unwrap_or(0),
                summary.clone(),
                Some(*tk),
            ));
        }
    }

    let has_turn_nav = outline_entries.len() >= 2;
    if has_turn_nav {
        let open_nav = s.turn_nav_open;
        let nav_trigger = row()
            .key("turn-nav-pill")
            .role("button")
            .label("对话轮次导航")
            .focusable(true)
            .h(26.0)
            .px(9.0)
            .gap(4.0)
            .radius(13.0)
            .center_y()
            .fill(d.elevated_fill)
            .hover_fill(d.floating_hover)
            .border(0.8, d.border_l2)
            .shadow(4.0, 12.0, hexrgb(0x000000, if s.dark { 0.30 } else { 0.10 }))
            .child(icon(&icons::FLAT_LIST, 11.5).color(d.secondary))
            .child(text(format!("{} 轮", outline_entries.len())).font(type_t11(500.0)).color(d.secondary))
            .on_press(|s: &mut State| {
                s.turn_nav_open = !s.turn_nav_open;
            });

        let mut nav_wrap = col().pin(None, Some(10.0), Some(14.0), None).items_end().gap(6.0).child(nav_trigger);
        if open_nav {
            let mut list = col()
                .w(216.0)
                .max_h(260.0)
                .px(6.0)
                .py(6.0)
                .gap(2.0)
                .radius(10.0)
                .fill(d.layer_2)
                .border(0.8, d.border_l2)
                .shadow(8.0, 18.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.14 }))
                .scroll(ScrollSpec { stick_bottom: false });
            for (idx, (tturn, tseq, summary, loaded_key)) in outline_entries.into_iter().enumerate() {
                let mut item_row = row()
                    .key(format!("turn-nav-jump-{tturn}-{idx}"))
                    .role("button")
                    .label(format!("跳转到第 {tturn} 轮"))
                    .focusable(true)
                    .w_full()
                    .h(26.0)
                    .px(8.0)
                    .gap(6.0)
                    .radius(6.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(text(format!("#{tturn}")).font(type_t11(600.0)).color(d.blue))
                    .child(text(summary).font(type_t11(400.0)).color(d.text).truncate().grow(1.0).min_w(0.0));
                if let Some(tkey) = loaded_key {
                    let is_seg = nav_items.iter().any(|(_, _, k, _)| *k == tkey);
                    let target_id = if is_seg {
                        format!("turn-sec-{tkey}")
                    } else {
                        format!("tl-{tkey}")
                    };
                    item_row = item_row.on_press_tx(move |s: &mut State, tx| {
                        s.turn_nav_open = false;
                        tx.scroll_into_view(target_id.clone());
                    });
                } else {
                    item_row = item_row
                        .child(text("更早").font(type_t11(400.0)).color(d.caption))
                        .on_press(move |s: &mut State| {
                            s.turn_nav_open = false;
                            s.load_older_through(tturn, tseq);
                        });
                }
                list = list.child(item_row);
            }
            nav_wrap = nav_wrap.child(list);
        }
        container = container.child(nav_wrap);
    }

    if s.chat_find_open {
        let top_pin = if has_turn_nav { 44.0 } else { 10.0 };
        let total = s.chat_find_matches.len();
        let cur_num = if total == 0 {
            0
        } else {
            s.chat_find_idx.min(total - 1) + 1
        };
        let count_lbl = format!("{cur_num}/{total}");
        let prev_btn = row()
            .key("chat-find-prev")
            .role("button")
            .label("上一匹配")
            .focusable(true)
            .w(22.0)
            .h(22.0)
            .radius(5.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CHEVRON_UP, 11.0).color(d.secondary))
            .on_press(|s: &mut State| {
                let n = s.chat_find_matches.len();
                if n > 0 {
                    s.chat_find_idx = if s.chat_find_idx == 0 { n - 1 } else { s.chat_find_idx - 1 };
                    s.pending_scroll_row = s.chat_find_matches.get(s.chat_find_idx).copied();
                }
            });
        let next_btn = row()
            .key("chat-find-next")
            .role("button")
            .label("下一匹配")
            .focusable(true)
            .w(22.0)
            .h(22.0)
            .radius(5.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CHEVRON_DOWN, 11.0).color(d.secondary))
            .on_press(|s: &mut State| {
                let n = s.chat_find_matches.len();
                if n > 0 {
                    s.chat_find_idx = (s.chat_find_idx + 1) % n;
                    s.pending_scroll_row = s.chat_find_matches.get(s.chat_find_idx).copied();
                }
            });
        let close_btn = row()
            .key("chat-find-close")
            .role("button")
            .label("关闭会话内搜索")
            .focusable(true)
            .w(22.0)
            .h(22.0)
            .radius(5.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CLOSE, 11.0).color(d.secondary))
            .on_press(|s: &mut State| {
                s.chat_find_open = false;
                s.chat_find_matches.clear();
                s.chat_find_last_query.clear();
            });
        container = container.child(
            row()
                .key("chat-find-bar")
                .pin(None, Some(top_pin), Some(14.0), None)
                .h(34.0)
                .px(8.0)
                .gap(5.0)
                .radius(10.0)
                .center_y()
                .fill(d.elevated_fill)
                .border(0.8, d.border_l2)
                .shadow(4.0, 14.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.14 }))
                .child(icon(&icons::SEARCH, 13.0).color(d.tertiary))
                .child(
                    text_input(&s.chat_find_edit, type_xxs12(400.0))
                        .key("chat-find-input")
                        .label("在当前对话中搜索")
                        .color(d.text)
                        .placeholder("搜索对话内容…", d.caption)
                        .w(164.0)
                        .on_edit(|s: &mut State| &mut s.chat_find_edit)
                        .on_submit(|s: &mut State, _| {
                            let n = s.chat_find_matches.len();
                            if n > 0 {
                                s.chat_find_idx = (s.chat_find_idx + 1) % n;
                                s.pending_scroll_row = s.chat_find_matches.get(s.chat_find_idx).copied();
                            }
                        }),
                )
                .child(text(count_lbl).font(type_t11(500.0)).color(d.tertiary))
                .child(prev_btn)
                .child(next_btn)
                .child(close_btn),
        );
    }

    let _ = (t, type_xs13(400.0));
    container.into()
}

fn wrap_tl_row(s: &State, rid: u64, child: El) -> El {
    let is_match = s.chat_find_open && s.chat_find_matches.contains(&rid);
    if !is_match {
        return col().key(format!("tl-{rid}")).w_full().child(child).into();
    }
    let d = dsw(s.dark);
    let is_active = s.chat_find_matches.get(s.chat_find_idx).copied() == Some(rid);
    col()
        .key(format!("tl-{rid}"))
        .w_full()
        .radius(10.0)
        .px(3.0)
        .py(3.0)
        .fill(d.blue.alpha(if is_active { 0.10 } else { 0.05 }))
        .border(
            if is_active { 1.2 } else { 0.8 },
            d.blue.alpha(if is_active { 0.55 } else { 0.25 }),
        )
        .child(child)
        .into()
}

fn render_process_drawer(
    s: &State,
    turn_key: u64,
    auto_fold: bool,
    reason_kind: Option<&str>,
    process_indices: &[usize],
    open_range: Option<(usize, usize)>,
    turn_dur: Option<u64>,
) -> El {
    let d = dsw(s.dark);
    let expanded = if auto_fold {
        s.expanded_chat_turns.contains(&turn_key)
    } else {
        !s.collapsed_chat_turns.contains(&turn_key)
    };
    let step_count = process_indices.len();
    let dur_suffix = turn_dur
        .map(|ms| {
            let secs = ms / 1000;
            if secs >= 60 {
                format!("（用时 {} 分 {} 秒）", secs / 60, secs % 60)
            } else {
                format!("（用时 {} 秒）", secs.max(1))
            }
        })
        .unwrap_or_default();
    let hdr_label = match reason_kind {
        Some("aborted" | "interrupted") => format!("已停止 · {step_count} 个过程步骤{dur_suffix}"),
        Some("error") => format!("执行失败 · {step_count} 个过程步骤{dur_suffix}"),
        None => format!("正在执行过程步骤（{step_count}）"),
        Some(_) => format!("已完成 {step_count} 个过程步骤{dur_suffix}"),
    };

    let hdr = row()
        .key(format!("process-toggle-{turn_key}"))
        .role("button")
        .label(hdr_label.clone())
        .focusable(true)
        .h(26.0)
        .px(8.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.hover)
        .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.5).color(d.tertiary))
        .child(text(hdr_label).font(type_xxs12(500.0)).color(d.tertiary))
        .on_press(move |s: &mut State| {
            if auto_fold {
                if !s.expanded_chat_turns.remove(&turn_key) {
                    s.expanded_chat_turns.insert(turn_key);
                }
            } else if !s.collapsed_chat_turns.remove(&turn_key) {
                s.collapsed_chat_turns.insert(turn_key);
            }
        });

    let mut box_el = col().key(format!("process-node-{turn_key}")).w_full().gap(6.0).child(hdr);
    if expanded {
        let mut inner = col()
            .w_full()
            .ml(6.0)
            .pl(10.0)
            .gap(6.0)
            .border_sides([0.0, 0.0, 0.0, 1.0], d.border_l1);
        for &idx in process_indices {
            let r = &s.timeline.rows[idx];
            let streaming = open_range.is_some_and(|(st, en)| idx >= st && idx < en);
            inner = inner.child(render_process_item(s, r, streaming));
        }
        box_el = box_el.child(inner);
    }
    box_el.into()
}

pub(crate) fn message_feedback_dialog(s: &State, layers: &mut Vec<El>) {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    if s.msg_feedback_target.is_none() {
        Dialog::new("msg-feedback-dialog", "帮助我们改进").open(false).build(&kit, layers);
        return;
    }

    let mut cats = row().w_full().gap(6.0).flex_wrap().center_y();
    for (val, label) in FEEDBACK_CATEGORIES {
        let on = s.msg_feedback_category == val;
        let val_s = val.to_string();
        cats = cats.child(
            row()
                .key(format!("msg-fb-cat-{val}"))
                .role("button")
                .label(format!("反馈分类 {label}"))
                .focusable(true)
                .h(28.0)
                .px(10.0)
                .radius(14.0)
                .center_y()
                .fill(if on { d.blue.alpha(0.16) } else { d.hover })
                .border(0.8, if on { d.blue } else { d.border_l2 })
                .child(
                    text(label)
                        .font(type_xxs12(if on { 500.0 } else { 400.0 }))
                        .color(if on { d.blue } else { d.secondary }),
                )
                .on_press(move |s: &mut State| {
                    if s.msg_feedback_category == val_s {
                        s.msg_feedback_category.clear();
                    } else {
                        s.msg_feedback_category = val_s.clone();
                    }
                }),
        );
    }

    let input_box = col()
        .w_full()
        .px(10.0)
        .py(10.0)
        .radius(10.0)
        .fill(d.input)
        .border(0.8, d.border_l2)
        .child(
            text_input(&s.msg_feedback_edit, type_xs13(400.0))
                .key("msg-feedback-input")
                .label("补充说明")
                .w_full()
                .min_h(116.0)
                .color(d.text)
                .placeholder("请告诉我们哪里出了问题（可选）…", d.caption)
                .on_edit(|s: &mut State| &mut s.msg_feedback_edit),
        );

    let actions = row()
        .w_full()
        .gap(8.0)
        .child(spacer())
        .child(
            row()
                .key("msg-feedback-cancel")
                .role("button")
                .label("取消反馈")
                .focusable(true)
                .h(32.0)
                .px(14.0)
                .radius(8.0)
                .center_y()
                .hover_fill(d.hover)
                .border(0.8, d.border_l2)
                .child(text("取消").font(type_xs13(500.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.msg_feedback_target = None;
                }),
        )
        .child(
            row()
                .key("msg-feedback-submit")
                .role("button")
                .label("提交差评反馈")
                .focusable(true)
                .h(32.0)
                .px(16.0)
                .radius(8.0)
                .center_y()
                .fill(d.blue)
                .child(text("提交").font(type_xs13(500.0)).color(d.inverted_fg))
                .on_press(|s: &mut State| {
                    let Some(mid) = s.msg_feedback_target.take() else {
                        return;
                    };
                    let Some(sid) = s.selected.clone() else {
                        return;
                    };
                    let ver = s.feedback.get(&mid).map(|(_, v)| v.clone());
                    let cat_opt = if s.msg_feedback_category.trim().is_empty() {
                        None
                    } else {
                        Some(s.msg_feedback_category.clone())
                    };
                    let note_trimmed = s.msg_feedback_edit.text.trim().to_string();
                    let note_opt = if note_trimmed.is_empty() {
                        None
                    } else {
                        Some(note_trimmed)
                    };
                    s.send(Cmd::FeedbackPut {
                        session_id: sid,
                        message_id: mid,
                        rating: "negative".to_string(),
                        version: ver,
                        category: cat_opt,
                        note: note_opt,
                    });
                    s.msg_feedback_edit = TextEdit::default();
                    s.msg_feedback_category.clear();
                }),
        );

    let body = col()
        .w_full()
        .px(20.0)
        .pb(20.0)
        .gap(12.0)
        .child(text("选择问题类别").font(type_xxs12(500.0)).color(d.secondary))
        .child(cats)
        .child(input_box)
        .child(actions);

    Dialog::new("msg-feedback-dialog", "帮助我们改进")
        .open(true)
        .fit()
        .width(488.0)
        .close_label("关闭反馈对话框")
        .on_close(|s: &mut State| {
            s.msg_feedback_target = None;
        })
        .child(body)
        .build(&kit, layers);
}
