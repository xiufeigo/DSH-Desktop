//! 底部输入区与覆盖栈（1:1 复刻 @deepseek-ai/dsh-client-ui-conversation /
//! dsh-client-ui-user-questions / dsh-client-ui-approval / dsh-client-ui-goal /
//! dsh-client-ui-plan / dsh-client-ui-permission-presets / dsh-client-ui-subagent）。

use crate::icons;
use crate::net::{self, Cmd, GoalActionKind};
use crate::theme::{dsw, dsw_kit, hexrgb, type_s14, type_t11, type_xs13, type_xxs12};
use crate::{
    ModelMenuPane, QuestionCard, State, StatsPopover, UploadStatus, Waterfall, active_at_token,
    attach_image, attach_pending, close_all_popovers, fmt_tokens, format_mention,
    format_session_ref_mention, history_key, model_nav_cell, model_option_row,
    model_query_rank,
};
use rune::tok;
use rune::{Color, El, ScrollSpec, TextEdit, Tx, col, el, icon, row, spacer, text, text_input};
use rune_kit::{Checkbox, Placement, Popover};

#[derive(Clone)]
enum TriggerCandidate {
    Command { name: String, desc: String },
    Skill { name: String, desc: String },
    File { path: String, is_dir: bool },
    Session { id: String, title: String, same_workspace: bool },
}

fn collect_trigger_candidates(s: &State) -> (Vec<TriggerCandidate>, bool) {
    let mut out = Vec::new();
    let input_text = s.input.text.trim_start();
    let slash_mode = input_text.starts_with('/') && !input_text.contains(char::is_whitespace);

    if slash_mode && let Some(id) = s.selected.as_deref() {
        let prefix = input_text.trim_start_matches('/').to_lowercase();
        if let Some(cmds) = s.command_catalogs.get(id) {
            for (name, desc) in cmds
                .iter()
                .filter(|(n, _)| prefix.is_empty() || n.to_lowercase().starts_with(&prefix))
                .take(8)
            {
                out.push(TriggerCandidate::Command {
                    name: name.clone(),
                    desc: desc.clone(),
                });
            }
        }
        let is_subagent = s
            .sessions
            .iter()
            .find(|x| x.id == id)
            .is_some_and(|x| !x.parent_id.is_empty());
        if !is_subagent && let Some(skills) = s.skill_catalogs.get(id) {
            for (name, desc) in skills
                .iter()
                .filter(|(n, _)| prefix.is_empty() || n.to_lowercase().starts_with(&prefix))
                .take(6)
            {
                out.push(TriggerCandidate::Skill {
                    name: name.clone(),
                    desc: desc.clone(),
                });
            }
        }
        return (out, true);
    }

    if !s.at_token.is_empty() {
        let q = s.at_token.trim_start_matches('@').to_lowercase();
        if !s.session_ref_candidates.is_empty() {
            for c in s.session_ref_candidates.iter().take(3) {
                let title = c
                    .display_title
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .unwrap_or(&c.label)
                    .to_string();
                out.push(TriggerCandidate::Session {
                    id: c.session_id.clone(),
                    title,
                    same_workspace: c.same_workspace,
                });
            }
        } else {
            let local: Vec<(String, String)> = s
                .sessions
                .iter()
                .filter(|x| Some(&x.id) != s.selected.as_ref())
                .filter(|x| !s.archived.contains(&x.id))
                .filter(|x| {
                    q.is_empty()
                        || x.title.to_lowercase().contains(&q)
                        || x.id.to_lowercase().contains(&q)
                })
                .take(3)
                .map(|x| {
                    let t = if x.title.is_empty() {
                        format!("会话 {}", &x.id[..x.id.len().min(8)])
                    } else {
                        x.title.clone()
                    };
                    (x.id.clone(), t)
                })
                .collect();
            for (id, title) in local {
                out.push(TriggerCandidate::Session {
                    id,
                    title,
                    same_workspace: false,
                });
            }
        }
        for (path, is_dir) in s.at_candidates.iter().take(8) {
            out.push(TriggerCandidate::File {
                path: path.clone(),
                is_dir: *is_dir,
            });
        }
        return (out, false);
    }

    (out, false)
}

fn apply_trigger_candidate(s: &mut State, cand: &TriggerCandidate) {
    match cand {
        TriggerCandidate::Command { name, .. } | TriggerCandidate::Skill { name, .. } => {
            let mut edit = TextEdit::default();
            edit.insert(&format!("/{name} "));
            s.input = edit;
        }
        TriggerCandidate::File { path, is_dir } => {
            let mention = format_mention(path, *is_dir);
            let is_dir_pick = *is_dir || mention.ends_with('/');
            let suffix = if is_dir_pick { "" } else { " " };
            let new_text = if let Some(start) = s.input.text.rfind(|c: char| c.is_whitespace()) {
                format!("{}{}{}", &s.input.text[..=start], mention, suffix)
            } else {
                format!("{mention}{suffix}")
            };
            let mut edit = TextEdit::default();
            edit.insert(&new_text);
            s.input = edit;
            if is_dir_pick {
                s.at_token = mention;
                s.at_candidates.clear();
                s.session_ref_candidates.clear();
                if let Some(id) = s.selected.clone() {
                    let q = s.at_token.trim_start_matches('@').to_string();
                    s.send(Cmd::FileRefs {
                        session_id: id,
                        query: q,
                    });
                }
            } else {
                s.at_token.clear();
                s.at_candidates.clear();
                s.session_ref_candidates.clear();
            }
        }
        TriggerCandidate::Session { id, title, .. } => {
            let mention = format_session_ref_mention(id, title);
            let new_text = if let Some(start) = s.input.text.rfind(|c: char| c.is_whitespace()) {
                format!("{}{} ", &s.input.text[..=start], mention)
            } else {
                format!("{mention} ")
            };
            let mut edit = TextEdit::default();
            edit.insert(&new_text);
            s.input = edit;
            s.at_token.clear();
            s.at_candidates.clear();
            s.session_ref_candidates.clear();
        }
    }
    s.trigger_highlight = 0;
}

fn extract_plan_summary(detail: &str) -> (String, String) {
    let mut lines = detail.lines().map(str::trim);
    let mut title = String::new();
    for line in &mut lines {
        let cleaned = line.trim_start_matches('#').trim();
        if !cleaned.is_empty() {
            title = cleaned.to_string();
            break;
        }
    }
    if title.is_empty() {
        title = "计划方案".to_string();
    }
    let mut para = Vec::new();
    for line in lines {
        if line.is_empty() {
            if !para.is_empty() {
                break;
            }
            continue;
        }
        para.push(line.trim_start_matches(['#', '-', '*', '>']).trim());
        if para.len() >= 3 {
            break;
        }
    }
    let desc = para.join(" ");
    let desc = if desc == title { String::new() } else { desc };
    (title, desc)
}

fn plan_review_panel(s: &State, card: &QuestionCard, layers: &mut Vec<El>) -> Option<El> {
    let review_q = card.questions.iter().find(|q| {
        q.intent
            .as_ref()
            .is_some_and(|i| i.kind == "plan-review")
            && q.detail.is_some()
    })?;
    let intent = review_q.intent.as_ref()?;
    let detail = review_q.detail.as_deref().unwrap_or("");
    let (summary_title, summary_desc) = extract_plan_summary(detail);
    let _ = layers;
    let d = dsw(s.dark);

    let eid_discuss = card.event_id.clone();
    let eid_approve = card.event_id.clone();
    let qid_approve = review_q.id.clone();
    let approve_label = intent.approve.clone();
    let full_plan = detail.to_string();
    let plan_title = summary_title.clone();

    let mut card_box = col()
        .key(format!("plan-review-{}", card.event_id))
        .w_full()
        .max_w(748.0)
        .radius(16.0)
        .fill(d.input)
        .border(0.5, d.border_l2)
        .shadow(10.0, 24.0, hexrgb(0x000000, if s.dark { 0.30 } else { 0.08 }))
        .px(16.0)
        .py(16.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().w(7.0).h(7.0).radius(3.5).fill(if card.submitted { d.blue } else { d.warn }))
                .child(text("计划待审").font(type_xs13(500.0)).color(d.secondary))
                .child(spacer())
                .child(
                    row()
                        .key("plan-review-full")
                        .role("button")
                        .label("查看全文")
                        .focusable(true)
                        .h(24.0)
                        .px(8.0)
                        .radius(6.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(text("查看全文").font(type_xxs12(400.0)).color(d.blue))
                        .on_press(move |s: &mut State| {
                            s.open_plan_tab(plan_title.clone(), full_plan.clone());
                        }),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(text(summary_title).font(type_s14(600.0)).color(d.text).wrap())
                .child(if summary_desc.is_empty() {
                    el().w(0.0).h(0.0).into()
                } else {
                    text(summary_desc)
                        .font(type_xs13(400.0))
                        .color(d.secondary)
                        .wrap()
                }),
        );

    if let Some(err) = &card.answer_error {
        card_box = card_box.child(text(err.clone()).font(type_xxs12(400.0)).color(d.error).wrap());
    }

    card_box = card_box.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(spacer())
            .child(
                row()
                    .key("plan-review-discuss")
                    .role("button")
                    .label("要求修改")
                    .focusable(!card.submitted)
                    .h(30.0)
                    .px(12.0)
                    .gap(6.0)
                    .radius(8.0)
                    .center_y()
                    .border(0.5, d.border_l3)
                    .hover_fill(d.hover)
                    .child(icon(&icons::EDIT, 13.0).color(d.secondary))
                    .child(text("要求修改").font(type_xs13(500.0)).color(d.text))
                    .on_press(move |s: &mut State| {
                        s.dismiss_questions(&eid_discuss);
                    }),
            )
            .child(
                row()
                    .key("plan-review-approve")
                    .role("button")
                    .label("同意执行")
                    .focusable(!card.submitted)
                    .h(30.0)
                    .px(14.0)
                    .radius(8.0)
                    .center_y()
                    .fill(if card.submitted { d.blue.alpha(0.5) } else { d.brand_primary })
                    .child(text(if card.submitted { "提交中…" } else { "同意执行" }).font(type_xs13(500.0)).color(d.inverted_fg))
                    .on_press(move |s: &mut State| {
                        s.select_single_and_answer(&eid_approve, &qid_approve, &approve_label);
                    }),
            ),
    );

    Some(row().w_full().center().px(16.0).pb(10.0).child(card_box).into())
}

fn question_flow_panel(s: &State, card: &QuestionCard) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let total = card.questions.len().max(1);
    let qi = card.current_index.min(total - 1);
    let q = &card.questions[qi];
    let eid = card.event_id.clone();

    let eyebrow = q.header.clone().unwrap_or_else(|| {
        if q.multi_select { "可多选问题".to_string() } else { "等待回答".to_string() }
    });
    let eid_min = eid.clone();
    let eid_prev = eid.clone();
    let eid_next = eid.clone();

    let header = row()
        .w_full()
        .px(18.0)
        .pt(14.0)
        .pb(4.0)
        .gap(10.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(eyebrow).font(type_xxs12(400.0)).color(d.tertiary))
                .child(text(q.question.clone()).font(type_s14(500.0)).color(d.text).wrap()),
        )
        .child(
            row()
                .key(format!("qa-min-{}", card.event_id))
                .role("button")
                .label(if card.minimized { "展开问题卡片" } else { "收起问题卡片" })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(12.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(
                    if card.minimized { &icons::CHEVRON_UP } else { &icons::CHEVRON_DOWN },
                    13.0,
                ).color(d.tertiary))
                .on_press(move |s: &mut State| {
                    if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == eid_min) {
                        c.minimized = !c.minimized;
                    }
                }),
        );

    let mut card_box = col()
        .key(format!("qa-card-{}", card.event_id))
        .w_full()
        .max_w(748.0)
        .radius(16.0)
        .fill(d.input)
        .border(0.5, d.border_l2)
        .shadow(10.0, 24.0, hexrgb(0x000000, if s.dark { 0.30 } else { 0.08 }))
        .pb(10.0)
        .child(header);

    if card.minimized {
        return row().w_full().center().px(16.0).pb(10.0).child(card_box).into();
    }

    let mut body = col()
        .w_full()
        .max_h(280.0)
        .px(12.0)
        .py(6.0)
        .gap(4.0)
        .scroll(ScrollSpec { stick_bottom: false });

    if let Some(detail) = &q.detail {
        body = body.child(
            text(detail.clone())
                .font(type_xxs12(400.0))
                .color(d.secondary)
                .px(6.0)
                .pb(4.0)
                .wrap(),
        );
    }

    for (oi, (label, desc)) in q.options.iter().enumerate() {
        let selected = card.selections[qi].iter().any(|l| l == label);
        let is_rec = label.contains("(Recommended)") || label.contains("(推荐)") || label.contains("（推荐）");
        let eid_opt = card.event_id.clone();
        let qid_opt = q.id.clone();
        let lab_opt = label.clone();

        let lead = if q.multi_select {
            Checkbox::new(selected)
                .disabled(card.submitted)
                .build(&kit)
        } else {
            row()
                .w(20.0)
                .h(20.0)
                .radius(5.0)
                .center()
                .fill(if selected { d.brand_primary } else { d.hover })
                .child(
                    text(format!("{}", oi + 1))
                        .font(type_xxs12(500.0))
                        .color(if selected { d.inverted_fg } else { d.secondary }),
                )
                .into()
        };

        let mut line = row()
            .gap(6.0)
            .center_y()
            .child(text(label.clone()).font(type_xs13(500.0)).color(d.text));
        if is_rec {
            line = line.child(
                row()
                    .px(5.0)
                    .h(18.0)
                    .radius(4.0)
                    .center_y()
                    .fill(d.blue_bg)
                    .child(text("推荐").font(type_xxs12(500.0)).color(d.blue)),
            );
        }
        let mut copy = col().grow(1.0).min_w(0.0).gap(2.0).child(line);
        if let Some(desc_txt) = desc {
            copy = copy.child(text(desc_txt.clone()).font(type_xs13(400.0)).color(d.tertiary).wrap());
        }

        let mut opt_row = row()
            .key(format!("qa-{}-{qi}-{oi}", card.event_id))
            .role("button")
            .label(label.clone())
            .focusable(!card.submitted)
            .w_full()
            .min_h(36.0)
            .px(10.0)
            .py(6.0)
            .gap(10.0)
            .radius(8.0)
            .hover_fill(d.hover)
            .fill(if selected { d.hover } else { Color::TRANSPARENT })
            .border(0.5, if selected { d.border_l3 } else { Color::TRANSPARENT })
            .child(lead)
            .child(copy);
        if !card.submitted {
            opt_row = opt_row.on_press(move |s: &mut State| {
                s.toggle_option(&eid_opt, &qid_opt, &lab_opt);
            });
        }
        body = body.child(opt_row);
    }

    if !card.submitted {
        let eid_edit = card.event_id.clone();
        let qid_edit = q.id.clone();
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(8.0)
                .border(0.5, d.border_l3)
                .fill(d.module_platform)
                .child(
                    text_input(&card.customs[qi], type_xs13(400.0).lh(20.0))
                        .key(format!("qa-input-{}-{qi}", card.event_id))
                        .label("输入你的答案")
                        .w_full()
                        .color(d.text)
                        .placeholder("输入你的答案（可选）", d.caption)
                        .on_edit(move |s: &mut State| {
                            let pos = s
                                .question_cards
                                .iter()
                                .position(|c| c.event_id == eid_edit)
                                .and_then(|ci| {
                                    s.question_cards[ci]
                                        .questions
                                        .iter()
                                        .position(|q| q.id == qid_edit)
                                        .map(|qi2| (ci, qi2))
                                });
                            match pos {
                                Some((ci, qi2)) => &mut s.question_cards[ci].customs[qi2],
                                None => &mut s.orphan_edit,
                            }
                        }),
                ),
        );
    }

    card_box = card_box.child(body);

    let can_submit = State::questions_answerable(card);
    let eid_skip = card.event_id.clone();
    let eid_sub = card.event_id.clone();
    let mut footer = row().w_full().px(14.0).pt(6.0).gap(8.0).center_y();
    if total > 1 {
        footer = footer.child(
            row()
                .gap(4.0)
                .center_y()
                .child(
                    row()
                        .key("qa-prev")
                        .role("button")
                        .label("上一题")
                        .focusable(qi > 0)
                        .w(24.0)
                        .h(24.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CHEVRON_UP, 12.0).color(if qi > 0 { d.secondary } else { d.dimmed }))
                        .on_press(move |s: &mut State| {
                            if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == eid_prev)
                                && c.current_index > 0
                            {
                                c.current_index -= 1;
                            }
                        }),
                )
                .child(
                    text(format!("{} / {}", qi + 1, total))
                        .font(type_xs13(500.0))
                        .color(d.secondary),
                )
                .child(
                    row()
                        .key("qa-next")
                        .role("button")
                        .label("下一题")
                        .focusable(qi + 1 < total)
                        .w(24.0)
                        .h(24.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(if qi + 1 < total { d.secondary } else { d.dimmed }))
                        .on_press(move |s: &mut State| {
                            if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == eid_next)
                                && c.current_index + 1 < c.questions.len()
                            {
                                c.current_index += 1;
                            }
                        }),
                ),
        );
    }
    if let Some(err) = &card.answer_error {
        footer = footer.child(text(err.clone()).font(type_xxs12(400.0)).color(d.error).truncate().grow(1.0).min_w(0.0));
    } else {
        footer = footer.child(spacer());
    }
    footer = footer.child(
        row()
            .key("qa-skip")
            .role("button")
            .label("跳过")
            .focusable(!card.submitted)
            .h(28.0)
            .px(10.0)
            .radius(7.0)
            .center_y()
            .hover_fill(d.hover)
            .child(text("跳过").font(type_xs13(500.0)).color(d.secondary))
            .on_press(move |s: &mut State| {
                s.skip_or_advance_question(&eid_skip, qi);
            }),
    );

    if qi + 1 < total {
        let eid_adv = card.event_id.clone();
        footer = footer.child(
            row()
                .key("qa-advance")
                .role("button")
                .label("下一题")
                .focusable(!card.submitted)
                .h(28.0)
                .px(12.0)
                .radius(7.0)
                .center_y()
                .fill(d.brand_primary)
                .child(text("下一题").font(type_xs13(500.0)).color(d.inverted_fg))
                .on_press(move |s: &mut State| {
                    if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == eid_adv)
                        && c.current_index + 1 < c.questions.len()
                    {
                        c.current_index += 1;
                    }
                }),
        );
    } else {
        let submit_lbl = if card.submitted { "提交中…" } else { "提交回答" };
        let mut sub_btn = row()
            .key(format!("qa-submit-{}", card.event_id))
            .role("button")
            .label(submit_lbl)
            .focusable(!card.submitted && can_submit)
            .h(28.0)
            .px(12.0)
            .radius(7.0)
            .center_y()
            .fill(if !card.submitted && can_submit { d.brand_primary } else { d.dimmed })
            .child(text(submit_lbl).font(type_xs13(500.0)).color(d.inverted_fg));
        if !card.submitted && can_submit {
            sub_btn = sub_btn.on_press(move |s: &mut State| s.answer_questions(&eid_sub));
        }
        footer = footer.child(sub_btn);
    }

    card_box = card_box.child(footer);
    row().w_full().center().px(16.0).pb(10.0).child(card_box).into()
}

fn approval_panel(s: &State, w: &Waterfall) -> El {
    let d = dsw(s.dark);
    let answered = w.answered.is_some();
    let eid_rej = w.event_id.clone();
    let eid_allow = w.event_id.clone();

    let mut card = col()
        .key(format!("approval-panel-{}", w.event_id))
        .w_full()
        .max_w(748.0)
        .radius(16.0)
        .fill(d.input)
        .border(0.5, d.border_l2)
        .shadow(10.0, 24.0, hexrgb(0x000000, if s.dark { 0.30 } else { 0.08 }))
        .px(16.0)
        .py(16.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().w(7.0).h(7.0).radius(3.5).fill(if answered { d.blue } else { d.warn }))
                .child(text("等待审批").font(type_xs13(500.0)).color(d.secondary)),
        )
        .child(
            col()
                .w_full()
                .max_h(160.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(text(w.display.clone()).font(type_s14(500.0)).color(d.text).wrap().selectable(true)),
        );

    if let Some(err) = &w.answer_error {
        card = card.child(text(err.clone()).font(type_xxs12(400.0)).color(d.error).wrap());
    }

    card = card.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(spacer())
            .child(
                row()
                    .key(format!("approve-no-{}", w.event_id))
                    .role("button")
                    .label("拒绝")
                    .focusable(!answered)
                    .h(30.0)
                    .px(12.0)
                    .radius(8.0)
                    .center_y()
                    .border(0.5, d.border_l3)
                    .hover_fill(d.hover)
                    .child(text("拒绝").font(type_xs13(500.0)).color(d.text))
                    .on_press(move |s: &mut State| s.answer_waterfall(&eid_rej, false)),
            )
            .child(
                row()
                    .key(format!("approve-yes-{}", w.event_id))
                    .role("button")
                    .label("允许一次")
                    .focusable(!answered)
                    .h(30.0)
                    .px(14.0)
                    .radius(8.0)
                    .center_y()
                    .fill(if answered { d.blue.alpha(0.5) } else { d.brand_primary })
                    .child(text(if answered { "处理中…" } else { "允许一次" }).font(type_xs13(500.0)).color(d.inverted_fg))
                    .on_press(move |s: &mut State| s.answer_waterfall(&eid_allow, true)),
            ),
    );

    row().w_full().center().px(16.0).pb(10.0).child(card).into()
}

fn subagent_readonly_banner(s: &State) -> El {
    let d = dsw(s.dark);
    let card = col()
        .w_full()
        .max_w(748.0)
        .radius(12.0)
        .fill(d.module_platform)
        .border(0.5, d.border_l2)
        .px(16.0)
        .py(12.0)
        .gap(4.0)
        .child(text("一次性子智能体记录").font(type_xs13(500.0)).color(d.text))
        .child(
            text("一次性任务不支持后续消息，可在这里查看完整执行记录。")
                .font(type_xs13(400.0))
                .color(d.secondary)
                .wrap(),
        );
    row().w_full().center().px(16.0).pb(12.0).child(card).into()
}

fn goal_bar(s: &State) -> Option<El> {
    let g = s.timeline.goal.as_ref()?;
    if g.phase == "complete" {
        return None;
    }
    let d = dsw(s.dark);
    let sid = s.selected.clone().unwrap_or_default();
    let gid = g.id.clone();
    let grev = g.revision;

    if s.goal_editing {
        let sid_save = sid.clone();
        let gid_save = gid.clone();
        let bar = row()
            .key("goal-bar-edit")
            .w_full()
            .max_w(748.0)
            .px(12.0)
            .py(6.0)
            .gap(8.0)
            .radius(10.0)
            .fill(d.module_platform)
            .border(0.5, d.border_l2)
            .center_y()
            .child(icon(&icons::GOAL, 14.0).color(d.blue))
            .child(
                text_input(&s.goal_edit, type_xs13(400.0))
                    .key("goal-objective-input")
                    .label("目标内容")
                    .grow(1.0)
                    .min_w(0.0)
                    .color(d.text)
                    .on_edit(|s: &mut State| &mut s.goal_edit),
            )
            .child(
                row()
                    .key("goal-edit-save")
                    .role("button")
                    .label("保存目标")
                    .focusable(!s.goal_edit.text.trim().is_empty())
                    .w(24.0)
                    .h(24.0)
                    .radius(6.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::CHECK, 13.0).color(d.success))
                    .on_press(move |s: &mut State| {
                        let objective = s.goal_edit.text.trim().to_string();
                        s.goal_editing = false;
                        if !objective.is_empty() && !sid_save.is_empty() {
                            s.send(Cmd::GoalAction {
                                session_id: sid_save.clone(),
                                kind: GoalActionKind::Edit {
                                    id: gid_save.clone(),
                                    revision: grev,
                                    objective,
                                },
                            });
                        }
                    }),
            )
            .child(
                row()
                    .key("goal-edit-cancel")
                    .role("button")
                    .label("取消编辑")
                    .focusable(true)
                    .w(24.0)
                    .h(24.0)
                    .radius(6.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::CLOSE, 13.0).color(d.secondary))
                    .on_press(|s: &mut State| s.goal_editing = false),
            );
        return Some(row().w_full().center().px(16.0).pb(6.0).child(bar).into());
    }

    let phase_label = match g.phase.as_str() {
        "paused" => "已暂停的目标",
        "blocked" => "受阻的目标",
        "active" if !s.goal_armed => "未运行的目标",
        _ => "进行中的目标",
    };
    let show_pause = g.phase == "active" && s.goal_armed;
    let show_resume = g.phase == "paused" || (g.phase == "active" && !s.goal_armed);
    let obj_for_edit = g.objective.clone();
    let sid_pause = sid.clone();
    let gid_pause = gid.clone();
    let sid_res = sid.clone();
    let gid_res = gid.clone();
    let sid_clr = sid.clone();
    let gid_clr = gid.clone();

    let mut bar = row()
        .key("goal-bar")
        .w_full()
        .max_w(748.0)
        .px(12.0)
        .py(6.0)
        .gap(8.0)
        .radius(10.0)
        .fill(d.module_platform)
        .border(0.5, d.border_l2)
        .center_y()
        .child(icon(&icons::GOAL, 14.0).color(d.blue))
        .child(text(phase_label).font(type_xxs12(500.0)).color(d.secondary))
        .child(
            text(g.objective.clone())
                .font(type_xs13(400.0))
                .color(d.text)
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .help(g.blocked_reason.clone().unwrap_or_default()),
        );
    if g.max_rounds > 0 {
        bar = bar.child(
            text(format!("{}/{} 轮", g.rounds_started, g.max_rounds))
                .font(type_xxs12(400.0))
                .color(d.caption),
        );
    }
    if show_pause {
        bar = bar.child(
            row()
                .key("goal-pause")
                .role("button")
                .label("暂停目标")
                .focusable(true)
                .w(22.0)
                .h(22.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::PAUSE, 13.0).color(d.secondary))
                .on_press(move |s: &mut State| {
                    if !sid_pause.is_empty() {
                        s.send(Cmd::GoalAction {
                            session_id: sid_pause.clone(),
                            kind: GoalActionKind::Pause {
                                id: gid_pause.clone(),
                                revision: grev,
                            },
                        });
                    }
                }),
        );
    }
    if show_resume {
        bar = bar.child(
            row()
                .key("goal-resume")
                .role("button")
                .label("恢复目标")
                .focusable(true)
                .w(22.0)
                .h(22.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::PLAY, 13.0).color(d.blue))
                .on_press(move |s: &mut State| {
                    if !sid_res.is_empty() {
                        s.send(Cmd::GoalAction {
                            session_id: sid_res.clone(),
                            kind: GoalActionKind::Resume {
                                id: gid_res.clone(),
                                revision: grev,
                            },
                        });
                    }
                }),
        );
    }
    bar = bar
        .child(
            row()
                .key("goal-edit-btn")
                .role("button")
                .label("编辑目标")
                .focusable(true)
                .w(22.0)
                .h(22.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::EDIT, 12.0).color(d.secondary))
                .on_press(move |s: &mut State| {
                    let mut ed = TextEdit::default();
                    ed.insert(&obj_for_edit);
                    s.goal_edit = ed;
                    s.goal_editing = true;
                }),
        )
        .child(
            row()
                .key("goal-clear-btn")
                .role("button")
                .label("清除目标")
                .focusable(true)
                .w(22.0)
                .h(22.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CLOSE, 12.0).color(d.secondary))
                .on_press(move |s: &mut State| {
                    if !sid_clr.is_empty() {
                        s.send(Cmd::GoalAction {
                            session_id: sid_clr.clone(),
                            kind: GoalActionKind::Clear {
                                id: gid_clr.clone(),
                                revision: grev,
                            },
                        });
                    }
                }),
        );

    Some(row().w_full().center().px(16.0).pb(6.0).child(bar).into())
}

fn todo_panel(s: &State) -> Option<El> {
    if s.timeline.todos.is_empty() {
        return None;
    }
    let d = dsw(s.dark);
    let mut done = 0usize;
    let mut active = 0usize;
    let mut pending = 0usize;
    for (_, st) in &s.timeline.todos {
        match st.as_str() {
            "completed" => done += 1,
            "in_progress" => active += 1,
            _ => pending += 1,
        }
    }
    let summary = format!("任务 · {done} 已完成 · {active} 进行中 · {pending} 待处理");
    let head = row()
        .key("todo-panel-toggle")
        .role("button")
        .label(summary.clone())
        .focusable(true)
        .w_full()
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .hover_fill(d.hover)
        .child(icon(&icons::CHECKLIST, 13.0).color(d.secondary))
        .child(text(summary).font(type_xxs12(500.0)).color(d.secondary))
        .child(spacer())
        .child(icon(
            if s.todo_collapsed { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_UP },
            11.0,
        ).color(d.tertiary))
        .on_press(|s: &mut State| s.todo_collapsed = !s.todo_collapsed);

    let mut card = col()
        .key("todo-panel")
        .w_full()
        .max_w(748.0)
        .radius(10.0)
        .fill(d.module_platform)
        .border(0.5, d.border_l2)
        .child(head);

    if !s.todo_collapsed {
        let mut list = col().w_full().px(10.0).pb(8.0).gap(3.0);
        for (i, (content, status)) in s.timeline.todos.iter().enumerate() {
            let (glyph, col_tint) = match status.as_str() {
                "completed" => ("✓", d.success),
                "in_progress" => ("●", d.blue),
                _ => ("○", d.tertiary),
            };
            list = list.child(
                row()
                    .key(format!("todo-{i}"))
                    .gap(6.0)
                    .center_y()
                    .child(text(glyph).font(type_xxs12(600.0)).color(col_tint))
                    .child(
                        text(content.clone())
                            .font(type_xxs12(400.0))
                            .color(if status == "completed" { d.caption } else { d.text })
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    ),
            );
        }
        card = card.child(list);
    }

    Some(row().w_full().center().px(16.0).pb(6.0).child(card).into())
}

fn queue_dock(s: &State) -> Option<El> {
    let queued: Vec<&(String, String)> = s
        .timeline
        .inbox_next_step
        .iter()
        .chain(s.timeline.inbox_next_turn.iter())
        .collect();
    if queued.is_empty() {
        return None;
    }
    let d = dsw(s.dark);
    let mut dock = col()
        .key("queue-dock")
        .w_full()
        .max_w(748.0)
        .radius(10.0)
        .fill(d.module_platform)
        .border(0.5, d.border_l2)
        .px(8.0)
        .py(8.0)
        .gap(4.0);

    for (item_id, preview) in queued {
        let id_str = item_id.clone();
        if s.queue_editing.as_deref() == Some(item_id.as_str()) {
            let id_save = id_str.clone();
            let id_save2 = id_str.clone();
            let edit_row = col()
                .key(format!("queued-{item_id}"))
                .w_full()
                .gap(6.0)
                .child(
                    text_input(&s.queue_edit, type_xs13(400.0))
                        .key(format!("queue-edit-{item_id}"))
                        .label("编辑排队消息")
                        .w_full()
                        .min_w(0.0)
                        .color(d.text)
                        .on_edit(|s: &mut State| &mut s.queue_edit)
                        .on_submit(move |s: &mut State, _| {
                            let txt = s.queue_edit.text.trim().to_string();
                            s.queue_editing = None;
                            if !txt.is_empty() && let Some(sid) = s.selected.clone() {
                                s.send(Cmd::EditQueued {
                                    session_id: sid,
                                    item_id: id_save.clone(),
                                    text: txt,
                                });
                            }
                        }),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(spacer())
                        .child(
                            row()
                                .key(format!("queue-edit-confirm-{item_id}"))
                                .role("button")
                                .label("保存修改")
                                .focusable(true)
                                .h(24.0)
                                .px(8.0)
                                .radius(5.0)
                                .center_y()
                                .fill(d.blue)
                                .child(text("保存").font(type_xxs12(500.0)).color(d.inverted_fg))
                                .on_press(move |s: &mut State| {
                                    let txt = s.queue_edit.text.trim().to_string();
                                    s.queue_editing = None;
                                    if !txt.is_empty() && let Some(sid) = s.selected.clone() {
                                        s.send(Cmd::EditQueued {
                                            session_id: sid,
                                            item_id: id_save2.clone(),
                                            text: txt,
                                        });
                                    }
                                }),
                        )
                        .child(
                            row()
                                .key(format!("queue-edit-cancel-{item_id}"))
                                .role("button")
                                .label("取消编辑")
                                .focusable(true)
                                .h(24.0)
                                .px(8.0)
                                .radius(5.0)
                                .center_y()
                                .hover_fill(d.hover)
                                .child(text("取消").font(type_xxs12(400.0)).color(d.secondary))
                                .on_press(|s: &mut State| s.queue_editing = None),
                        ),
                );
            dock = dock.child(edit_row);
            continue;
        }

        let prev_for_edit = preview.clone();
        let id_steer = id_str.clone();
        let id_edit = id_str.clone();
        let id_rm = id_str.clone();
        dock = dock.child(
            row()
                .key(format!("queued-{item_id}"))
                .w_full()
                .h(28.0)
                .px(6.0)
                .gap(6.0)
                .radius(6.0)
                .center_y()
                .child(icon(&icons::QUEUE, 13.0).color(d.tertiary))
                .child(
                    row()
                        .key(format!("queued-edit-{item_id}"))
                        .role("button")
                        .label("编辑排队输入")
                        .focusable(true)
                        .grow(1.0)
                        .min_w(0.0)
                        .center_y()
                        .child(text(preview.clone()).font(type_xs13(400.0)).color(d.text).truncate())
                        .on_press(move |s: &mut State| {
                            let mut ed = TextEdit::default();
                            ed.insert(&prev_for_edit);
                            s.queue_edit = ed;
                            s.queue_editing = Some(id_edit.clone());
                        }),
                )
                .child(
                    row()
                        .key(format!("queued-steer-{item_id}"))
                        .role("button")
                        .label("插话发送")
                        .focusable(true)
                        .h(22.0)
                        .px(7.0)
                        .radius(5.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(text("插话").font(type_xxs12(500.0)).color(d.blue))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone() {
                                s.send(Cmd::SteerQueued {
                                    session_id: sid,
                                    item_id: id_steer.clone(),
                                });
                            }
                        }),
                )
                .child(
                    row()
                        .key(format!("queued-x-{item_id}"))
                        .role("button")
                        .label("移除排队消息")
                        .focusable(true)
                        .w(22.0)
                        .h(22.0)
                        .radius(5.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 11.0).color(d.tertiary))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone() {
                                s.send(Cmd::RemoveQueued {
                                    session_id: sid,
                                    item_id: id_rm.clone(),
                                });
                            }
                        }),
                ),
        );
    }

    Some(row().w_full().center().px(16.0).pb(6.0).child(dock).into())
}

fn deliverables_strip(s: &State) -> Option<El> {
    if s.timeline.deliverables.is_empty() {
        return None;
    }
    let d = dsw(s.dark);
    let mut strip = row()
        .w_full()
        .max_w(748.0)
        .px(4.0)
        .gap(6.0)
        .center_y()
        .child(icon(&icons::DELIVER_DOC, 13.0).color(d.tertiary))
        .child(text(format!("交付物 ({})", s.timeline.deliverables.len())).font(type_xxs12(500.0)).color(d.tertiary));
    for (i, (path, desc)) in s.timeline.deliverables.iter().take(6).enumerate() {
        let base = path.replace('\\', "/");
        let base = base.rsplit('/').next().unwrap_or(&base).to_string();
        let path_c = path.clone();
        strip = strip.child(
            row()
                .key(format!("dlvr-{i}"))
                .role("button")
                .label(format!("打开交付物 {base}"))
                .focusable(true)
                .h(22.0)
                .px(8.0)
                .radius(6.0)
                .center_y()
                .fill(d.module_platform)
                .border(0.5, d.border_l2)
                .hover_fill(d.hover)
                .help(if desc.is_empty() { path.clone() } else { format!("{path}\n{desc}") })
                .child(text(base).font(type_xxs12(400.0)).color(d.text))
                .on_press(move |s: &mut State| {
                    s.open_file_in_right_sidebar(&path_c);
                }),
        );
    }
    Some(row().w_full().center().px(16.0).pb(6.0).child(strip).into())
}

fn attachment_rail(s: &State) -> Option<El> {
    if s.pending_images.is_empty() && s.pending_uploads.is_empty() {
        return None;
    }
    let d = dsw(s.dark);
    let mut rail = row().w_full().pb(6.0).gap(8.0).center_y();

    for (i, pi) in s.pending_images.iter().enumerate() {
        let mut thumb = el()
            .size(44.0, 44.0)
            .radius(8.0)
            .clip_rounded(8.0)
            .fill(d.module_platform)
            .border(0.5, d.border_l2);
        if pi.pixels.size() != (0, 0) {
            thumb = thumb.pixels(&pi.pixels);
        }
        rail = rail.child(
            row()
                .key(format!("pimg-{i}"))
                .gap(4.0)
                .center_y()
                .child(
                    row()
                        .key(format!("pimg-open-{i}"))
                        .role("button")
                        .label(format!("查看原图 {}", i + 1))
                        .focusable(true)
                        .radius(8.0)
                        .child(thumb)
                        .on_press(move |s: &mut State| s.image_lightbox = Some(i)),
                )
                .child(
                    row()
                        .key(format!("pimg-x-{i}"))
                        .role("button")
                        .label(format!("移除图片 {}", i + 1))
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .radius(10.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 10.0).color(d.secondary))
                        .on_press(move |s: &mut State| {
                            if i < s.pending_images.len() {
                                s.pending_images.remove(i);
                            }
                        }),
                ),
        );
    }

    for (i, up) in s.pending_uploads.iter().enumerate() {
        let uid = up.local_id;
        let kb = (up.bytes.len() as f64 / 1024.0).max(1.0);
        let status_label = match &up.status {
            UploadStatus::Uploading => "上传中…".to_string(),
            UploadStatus::Ready(_) => format!("{kb:.0} KB"),
            UploadStatus::Failed(_) => "上传失败，点击重试".to_string(),
        };
        let is_err = matches!(up.status, UploadStatus::Failed(_));
        let mut chip = row()
            .key(format!("pfile-{i}"))
            .h(34.0)
            .px(8.0)
            .gap(6.0)
            .radius(8.0)
            .center_y()
            .fill(d.module_platform)
            .border(0.5, if is_err { d.error } else { d.border_l2 });
        if is_err {
            chip = chip
                .role("button")
                .label(format!("重试上传 {}", up.name))
                .focusable(true)
                .on_press(move |s: &mut State| s.retry_upload(uid));
        }
        chip = chip
            .child(icon(&icons::PAPERCLIP, 13.0).color(if is_err { d.error } else { d.secondary }))
            .child(
                col()
                    .gap(1.0)
                    .child(text(up.name.clone()).font(type_xxs12(500.0)).color(d.text))
                    .child(
                        text(status_label)
                            .font(tok::TextStyle {
                                size: 10.5,
                                line_height: 12.0,
                                ..tok::type_::LABEL
                            })
                            .color(if is_err { d.error } else { d.tertiary }),
                    ),
            )
            .child(
                row()
                    .key(format!("pfile-x-{i}"))
                    .role("button")
                    .label(format!("移除文件 {}", up.name))
                    .focusable(true)
                    .w(18.0)
                    .h(18.0)
                    .radius(9.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::CLOSE, 10.0).color(d.secondary))
                    .on_press(move |s: &mut State| {
                        s.pending_uploads.retain(|x| x.local_id != uid);
                    }),
            );
        rail = rail.child(chip);
    }

    Some(rail.into())
}

fn trigger_menu_panel(s: &State, cands: &[TriggerCandidate]) -> Option<El> {
    if cands.is_empty() {
        return None;
    }
    let d = dsw(s.dark);
    let hl = s.trigger_highlight.min(cands.len() - 1);
    let mut list = col()
        .key("trigger-menu")
        .w_full()
        .max_w(748.0)
        .max_h(220.0)
        .radius(12.0)
        .fill(d.elevated_fill)
        .border(0.5, d.border_l2)
        .shadow(8.0, 20.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.12 }))
        .px(4.0)
        .py(4.0)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });

    for (idx, c) in cands.iter().enumerate() {
        let active = idx == hl;
        let cand_clone = c.clone();
        let (key, label, left_el, title_txt, right_txt) = match c {
            TriggerCandidate::Command { name, desc } => (
                format!("cmd-sug-{name}"),
                format!("补全 /{name}"),
                icon(&icons::CODE, 13.0).color(d.secondary).into(),
                format!("/{name}"),
                desc.clone(),
            ),
            TriggerCandidate::Skill { name, desc } => (
                format!("skill-sug-{name}"),
                format!("补全 skill /{name}"),
                icon(&icons::SKILL, 13.0).color(d.blue).into(),
                format!("/{name}"),
                format!("技能 · {desc}"),
            ),
            TriggerCandidate::File { path, is_dir } => (
                format!("at-sug-{idx}"),
                format!("引用 {path}"),
                icon(
                    if *is_dir { &icons::FOLDER_CLOSE } else { &icons::PAPERCLIP },
                    13.0,
                )
                .color(if *is_dir { d.blue } else { d.secondary })
                .into(),
                format!("@{path}{}", if *is_dir && !path.ends_with('/') { "/" } else { "" }),
                if *is_dir { "目录".to_string() } else { "文件".to_string() },
            ),
            TriggerCandidate::Session { id, title, same_workspace } => (
                format!("at-sess-{id}"),
                format!("引用会话 {title}"),
                icon(&icons::QUEUE, 13.0).color(d.blue).into(),
                title.clone(),
                if *same_workspace { "当前工作区对话".to_string() } else { "会话".to_string() },
            ),
        };
        let _ = idx;
        let row_btn: El = row()
            .key(key)
            .role("button")
            .label(label)
            .focusable(true)
            .w_full()
            .h(28.0)
            .px(8.0)
            .gap(8.0)
            .radius(7.0)
            .center_y()
            .hover_fill(d.floating_hover)
            .fill(if active { d.floating_hover } else { Color::TRANSPARENT })
            .child(left_el)
            .child(text(title_txt).font(type_xs13(500.0)).color(d.text))
            .child(text(right_txt).font(type_xxs12(400.0)).color(d.tertiary).truncate().grow(1.0).min_w(0.0))
            .on_press(move |s: &mut State| apply_trigger_candidate(s, &cand_clone))
            .into();
        list = list.child(row_btn);
    }

    Some(row().w_full().center().px(16.0).pb(6.0).child(list).into())
}

fn permission_chip(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let cur = s.timeline.permission_preset().unwrap_or("workspace-write").to_string();

    let perm_name = |val: &str| -> String {
        if let Some(cat) = &s.perm_catalog
            && let Some(opt) = cat.options.iter().find(|o| o.value == val)
        {
            return match opt.value.as_str() {
                "read-only" => "仅可查看".to_string(),
                "workspace-write" => "工作区内修改".to_string(),
                "danger-full-access" => "完全权限".to_string(),
                _ => opt.name.clone(),
            };
        }
        match val {
            "read-only" => "仅可查看".to_string(),
            "danger-full-access" => "完全权限".to_string(),
            _ => "工作区内修改".to_string(),
        }
    };

    let cur_label = perm_name(&cur);
    let trigger = row()
        .key("perm-chip-vis")
        .h(28.0)
        .px(8.0)
        .gap(5.0)
        .radius(8.0)
        .center_y()
        .hover_fill(d.hover)
        .fill(if s.perm_menu_open { d.hover } else { Color::TRANSPARENT })
        .child(icon(&icons::SHIELD, 13.0).color(if cur == "danger-full-access" { d.warn_label } else { d.secondary }))
        .child(text(cur_label.clone()).font(type_xs13(500.0)).color(d.secondary))
        .child(icon(&icons::CHEVRON_DOWN, 11.0).color(d.tertiary));

    let items: Vec<(String, String, Option<String>, bool)> = if let Some(cat) = &s.perm_catalog
        && !cat.options.is_empty()
    {
        cat.options
            .iter()
            .map(|o| (o.value.clone(), perm_name(&o.value), o.description.clone(), o.value == "danger-full-access"))
            .collect()
    } else {
        vec![
            ("read-only".into(), "仅可查看".into(), Some("只读查看文件与状态".into()), false),
            ("workspace-write".into(), "工作区内修改".into(), Some("允许编辑当前工作区内文件".into()), false),
            ("danger-full-access".into(), "完全权限".into(), Some("减少确认步骤，允许跨区修改与外部命令".into()), true),
        ]
    };

    let sid = s.selected.clone().unwrap_or_default();
    let mut menu = col().w(260.0).py(4.0).gap(2.0);
    for (val, label, desc, danger) in items {
        let on = cur == val;
        let line = format!("/permission {val}");
        let sid_c = sid.clone();
        let mut item = row()
            .key(format!("perm-opt-{val}"))
            .role("button")
            .label(format!("{label}（权限模式）"))
            .focusable(true)
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(8.0)
            .radius(6.0)
            .center_y()
            .hover_fill(d.floating_hover)
            .fill(if on { d.floating_hover } else { Color::TRANSPARENT })
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(text(label).font(type_xs13(500.0)).color(if danger { d.warn_label } else { d.text }))
                    .child(match desc {
                        Some(ds) if !ds.is_empty() => text(ds).font(type_xxs12(400.0)).color(d.caption).wrap(),
                        _ => el().w(0.0).h(0.0).into(),
                    }),
            );
        if on {
            item = item.child(icon(&icons::CHECK, 13.0).color(d.blue));
        }
        menu = menu.child(item.on_press(move |s: &mut State| {
            s.perm_menu_open = false;
            if !on && !sid_c.is_empty() {
                if danger {
                    s.perm_risk_ack = false;
                    s.perm_risk_pending = Some(line.clone());
                } else {
                    s.send(Cmd::RunCommand { session_id: sid_c.clone(), line: line.clone() });
                }
            }
        }));
    }

    Popover::new("perm-menu-pop")
        .label("访问模式")
        .trigger(trigger)
        .open(s.perm_menu_open)
        .placement(Placement::TopStart)
        .gutter(8.0)
        .padding(4.0)
        .child(
            col()
                .w(260.0)
                .max_h(320.0)
                .shrink()
                .min_h(0.0)
                .child(rune_kit::popover::fit_scroll(menu)),
        )
        .on_close(|s: &mut State| s.perm_menu_open = false)
        .build(&kit, layers)
        .role("button")
        .label(format!("访问模式，当前：{cur_label}"))
        .focusable(true)
        .focus_ring_radius(8.0)
        .on_press(|s: &mut State| {
            let next = !s.perm_menu_open;
            close_all_popovers(s);
            s.perm_menu_open = next;
        })
        .into()
}

fn stats_footer(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);

    let (ui, out, cr, cw, reas) = s.timeline.token_usage_detailed();
    let billed_in = ui + cr + cw;
    let has_tokens = billed_in > 0 || out > 0;
    let steps = s.timeline.step_count.max(s.timeline.turn_step_counts().1 as u64);
    let turns = s.timeline.turn_count.max(s.timeline.turn_step_counts().0 as u64);
    let hit_pct = if billed_in == 0 {
        None
    } else {
        Some(cr as f64 / billed_in as f64 * 100.0)
    };
    let tps_opt = if s.timeline.decode_ms > 0 && s.timeline.decode_tokens > 0 {
        Some(s.timeline.decode_tokens as f64 / (s.timeline.decode_ms as f64 / 1000.0))
    } else {
        s.timeline.tok_rate()
    };

    let mut pills = row().gap(12.0).center_y().center().min_w(0.0);

    if s.performance_usage == "compact" {
        if let Some(tps) = tps_opt {
            pills = pills.child(
                row()
                    .key("stats-compact-speed")
                    .h(22.0)
                    .px(6.0)
                    .gap(4.0)
                    .center_y()
                    .min_w(0.0)
                    .child(icon(&icons::GAUGE, 12.0).color(d.tertiary))
                    .child(
                        text(format!("{tps:.1} tok/s"))
                            .font(type_xxs12(400.0))
                            .color(d.tertiary)
                            .truncate()
                            .min_w(0.0),
                    ),
            );
        }
        if let Some(pct) = hit_pct
            && has_tokens
        {
            pills = pills.child(
                row()
                    .key("stats-compact-cache")
                    .h(22.0)
                    .px(6.0)
                    .gap(4.0)
                    .center_y()
                    .min_w(0.0)
                    .child(icon(&icons::DATABASE, 12.0).color(d.tertiary))
                    .child(
                        text(format!("缓存命中 {pct:.0}%"))
                            .font(type_xxs12(400.0))
                            .color(d.tertiary)
                            .truncate()
                            .min_w(0.0),
                    ),
            );
        }
    } else {
        if steps > 0 {
            let mut summary = format!("{turns} 轮 · {steps} 步");
            if let Some(tps) = tps_opt {
                summary.push_str(&format!(" · {tps:.1} tok/s"));
            }
            let open = s.stats_popover == Some(StatsPopover::Time);
            let trigger = row()
                .key("stats-time-vis")
                .h(22.0)
                .px(6.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .min_w(0.0)
                .hover_fill(d.hover)
                .fill(if open { d.hover } else { Color::TRANSPARENT })
                .child(icon(&icons::GAUGE, 12.0).color(d.tertiary))
                .child(
                    text(summary.clone())
                        .font(type_xxs12(400.0))
                        .color(d.tertiary)
                        .truncate()
                        .min_w(0.0),
                );

            let avg_ttft = if s.timeline.ttft_steps > 0 {
                format!("{}ms", s.timeline.ttft_ms / s.timeline.ttft_steps)
            } else {
                "—".to_string()
            };
            let panel = col()
                .w(230.0)
                .px(8.0)
                .py(8.0)
                .gap(6.0)
                .child(text("耗时与速率统计").font(type_xxs12(500.0)).color(d.text))
                .child(stat_kv("LLM 耗时", &format!("{:.1}s", s.timeline.llm_ms as f64 / 1000.0), d))
                .child(stat_kv("工具执行", &format!("{:.1}s", s.timeline.tool_ms as f64 / 1000.0), d))
                .child(stat_kv("平均首字延迟", &avg_ttft, d))
                .child(stat_kv("总耗时", &format!("{:.1}s", s.timeline.total_duration_ms as f64 / 1000.0), d));

            pills = pills.child(
                Popover::new("stats-time-pop")
                    .label("时间统计")
                    .trigger(trigger)
                    .open(open)
                    .placement(Placement::TopStart)
                    .gutter(8.0)
                    .padding(4.0)
                    .child(panel)
                    .on_close(|s: &mut State| {
                        if s.stats_popover == Some(StatsPopover::Time) {
                            s.stats_popover = None;
                        }
                    })
                    .build(&kit, layers)
                    .role("button")
                    .label(summary)
                    .focusable(true)
                    .focus_ring_radius(5.0)
                    .shrink()
                    .on_press(|s: &mut State| {
                        let next = s.stats_popover != Some(StatsPopover::Time);
                        close_all_popovers(s);
                        s.stats_popover = next.then_some(StatsPopover::Time);
                    }),
            );
        }

        if has_tokens {
            let total_tok = fmt_tokens(billed_in + out);
            let pill_txt = match hit_pct {
                Some(pct) => format!("{total_tok} tok · 缓存命中 {pct:.0}%"),
                None => format!("{total_tok} tok"),
            };
            let open = s.stats_popover == Some(StatsPopover::Usage);
            let trigger = row()
                .key("stats-usage-vis")
                .h(22.0)
                .px(6.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .min_w(0.0)
                .hover_fill(d.hover)
                .fill(if open { d.hover } else { Color::TRANSPARENT })
                .child(icon(&icons::DATABASE, 12.0).color(d.tertiary))
                .child(
                    text(pill_txt.clone())
                        .font(type_xxs12(400.0))
                        .color(d.tertiary)
                        .truncate()
                        .min_w(0.0),
                );

            let mut panel = col()
                .w(240.0)
                .px(8.0)
                .py(8.0)
                .gap(5.0)
                .child(text("Token 用量详情").font(type_xxs12(500.0)).color(d.text))
                .child(stat_kv("未缓存输入", &fmt_tokens(ui), d))
                .child(stat_kv("缓存命中读取", &fmt_tokens(cr), d))
                .child(stat_kv("缓存写入", &fmt_tokens(cw), d))
                .child(stat_kv("输出", &fmt_tokens(out), d));
            if reas > 0 {
                panel = panel.child(stat_kv("含思考 tokens", &fmt_tokens(reas), d));
            }

            pills = pills.child(
                Popover::new("stats-usage-pop")
                    .label("Token 用量")
                    .trigger(trigger)
                    .open(open)
                    .placement(Placement::TopStart)
                    .gutter(8.0)
                    .padding(4.0)
                    .child(panel)
                    .on_close(|s: &mut State| {
                        if s.stats_popover == Some(StatsPopover::Usage) {
                            s.stats_popover = None;
                        }
                    })
                    .build(&kit, layers)
                    .role("button")
                    .label(pill_txt)
                    .focusable(true)
                    .focus_ring_radius(5.0)
                    .shrink()
                    .on_press(|s: &mut State| {
                        let next = s.stats_popover != Some(StatsPopover::Usage);
                        close_all_popovers(s);
                        s.stats_popover = next.then_some(StatsPopover::Usage);
                    }),
            );
        }
    }

    let used = s.timeline.latest_input();
    let window = s.timeline.context_window;
    if window > 0 && used > 0 {
        let pct = ((used as f64 / window as f64) * 100.0).round().clamp(0.0, 100.0) as u8;
        let open = s.stats_popover == Some(StatsPopover::Context);
        let ring = icons::context_ring(pct, s.dark);
        let trigger = row()
            .key("stats-context-vis")
            .h(22.0)
            .px(6.0)
            .gap(5.0)
            .radius(5.0)
            .center_y()
            .hover_fill(d.hover)
            .fill(if open { d.hover } else { Color::TRANSPARENT })
            .child(el().w(14.0).h(14.0).pixels(&ring))
            .child(text(format!("{pct}%")).font(type_xxs12(400.0)).color(d.tertiary));

        let mut panel = col()
            .w(248.0)
            .px(8.0)
            .py(8.0)
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(4.0)
                    .center_y()
                    .child(text("上下文已用").font(type_xxs12(400.0)).color(d.tertiary))
                    .child(text(format!("{pct}%")).font(type_xxs12(500.0)).color(d.text))
                    .child(spacer())
                    .child(
                        text(format!("~{} / {}", fmt_tokens(used), fmt_tokens(window)))
                            .font(type_xxs12(500.0))
                            .color(d.text),
                    ),
            );

        let sys_c = hexrgb(0x61666b, 1.0);
        let tool_c = hexrgb(0xa78bfa, 1.0);
        let msg_c = hexrgb(0x4176e6, 1.0);
        if let Some(bd) = &s.timeline.context_breakdown {
            let sum = (bd.system_tokens + bd.tools_tokens + bd.message_tokens).max(1) as f32;
            let bar = row()
                .w_full()
                .h(4.0)
                .radius(2.0)
                .gap(1.0)
                .fill(d.hover)
                .child(el().h_full().grow(bd.system_tokens as f32 / sum * pct as f32).fill(sys_c))
                .child(el().h_full().grow(bd.tools_tokens as f32 / sum * pct as f32).fill(tool_c))
                .child(el().h_full().grow(bd.message_tokens as f32 / sum * pct as f32).fill(msg_c))
                .child(el().h_full().grow((100 - pct) as f32).fill(Color::TRANSPARENT));
            panel = panel
                .child(bar)
                .child(context_row("系统提示词", sys_c, &fmt_tokens(bd.system_tokens), d))
                .child(context_row("工具定义", tool_c, &fmt_tokens(bd.tools_tokens), d))
                .child(context_row("对话消息", msg_c, &fmt_tokens(bd.message_tokens), d));
        }

        pills = pills.child(
            Popover::new("stats-context-pop")
                .label("上下文详情")
                .trigger(trigger)
                .open(open)
                .placement(Placement::TopEnd)
                .gutter(8.0)
                .padding(4.0)
                .child(panel)
                .on_close(|s: &mut State| {
                    if s.stats_popover == Some(StatsPopover::Context) {
                        s.stats_popover = None;
                    }
                })
                .build(&kit, layers)
                .role("button")
                .label(format!("上下文已用 {pct}%"))
                .focusable(true)
                .focus_ring_radius(5.0)
                .on_press(|s: &mut State| {
                    let next = s.stats_popover != Some(StatsPopover::Context);
                    close_all_popovers(s);
                    s.stats_popover = next.then_some(StatsPopover::Context);
                }),
        );
    }

    row()
        .w_full()
        .max_w(748.0)
        .min_h(24.0)
        .px(6.0)
        .pt(4.0)
        .center()
        .min_w(0.0)
        .child(pills)
        .into()
}

fn stat_kv(label: &str, value: &str, d: crate::theme::Dsw) -> El {
    row()
        .w_full()
        .center_y()
        .child(text(label.to_string()).font(type_xxs12(400.0)).color(d.secondary))
        .child(spacer())
        .child(text(value.to_string()).font(type_xxs12(500.0)).color(d.text))
        .into()
}

fn context_row(label: &str, tint: Color, value: &str, d: crate::theme::Dsw) -> El {
    row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(el().w(8.0).h(8.0).radius(2.0).fill(tint))
        .child(text(label.to_string()).font(type_xxs12(400.0)).color(d.secondary))
        .child(spacer())
        .child(text(value.to_string()).font(type_xxs12(500.0)).color(d.text))
        .into()
}

/// 底部/Hero 统一的 Composer 与覆盖交互栈入口。
pub(crate) fn composer_area(s: &State, layers: &mut Vec<El>, hero_mode: bool) -> El {
    let d = dsw(s.dark);

    // Takeover 栈（非 hero 且当前选中会话有高优先交互卡片时替换 composer）
    if !hero_mode && let Some(sid) = s.selected.as_deref() {
        if let Some(card) = s.question_cards.iter().find(|c| c.session_id == sid) {
            if let Some(plan_el) = plan_review_panel(s, card, layers) {
                return plan_el;
            }
            return question_flow_panel(s, card);
        }
        if let Some(w) = s
            .waterfalls
            .iter()
            .find(|w| w.session_id == sid && w.answered.is_none())
        {
            return approval_panel(s, w);
        }
        if s.timeline.subagent_mode.as_deref() == Some("one-shot") {
            return subagent_readonly_banner(s);
        }
    }

    let running = s.current_session_running();
    let has_session = s.selected.is_some();
    let has_queue = !s.timeline.inbox_next_step.is_empty() || !s.timeline.inbox_next_turn.is_empty();
    let subagent_mode = s.timeline.subagent_mode.as_deref();
    let parent_offline = subagent_mode == Some("continuable")
        && s.selected
            .as_deref()
            .and_then(|id| s.sessions.iter().find(|x| x.id == id))
            .is_some_and(|x| !x.parent_id.is_empty() && !s.sessions.iter().any(|p| p.id == x.parent_id));
    let draft_empty = s.input.text.trim().is_empty() && s.pending_images.is_empty() && s.pending_uploads.is_empty();
    let uploads_pending = s
        .pending_uploads
        .iter()
        .any(|u| matches!(u.status, UploadStatus::Uploading));
    let has_upload_error = s
        .pending_uploads
        .iter()
        .any(|u| matches!(u.status, UploadStatus::Failed(_)));

    let (trigger_cands, _is_slash) = collect_trigger_candidates(s);
    let menu_open = !trigger_cands.is_empty();

    let placeholder = if parent_offline {
        "父会话已离线，无法继续发送；仍可停止当前运行"
    } else if !has_session && !hero_mode {
        "选择一个工作区开始"
    } else if running && draft_empty && has_queue && !menu_open {
        "Cmd/Ctrl+Enter 插话发送全部排队消息"
    } else if s.timeline.plan_active {
        "描述你的任务以生成计划"
    } else if hero_mode {
        "描述你想要构建的内容, / 调用指令, @ 文件或对话"
    } else {
        "发消息或创建任务, / 调用指令, @ 文件或对话"
    };

    let cands_for_keys = trigger_cands.clone();
    let field = text_input(&s.input, type_s14(400.0).lh(22.0))
        .key("composer")
        .label("输入消息")
        .w_full()
        .min_h(if hero_mode { 52.0 } else { 36.0 })
        .color(d.text)
        .placeholder(placeholder, d.caption)
        .on_edit(|s: &mut State| &mut s.input)
        .on_input_key(move |s: &mut State, ev: &rune::KeyEvent, _tx| {
            // 触发菜单（/ 或 @）键盘仲裁
            if !cands_for_keys.is_empty() {
                match ev.key {
                    rune::Key::Up => {
                        if s.trigger_highlight > 0 {
                            s.trigger_highlight -= 1;
                        } else {
                            s.trigger_highlight = cands_for_keys.len() - 1;
                        }
                        return true;
                    }
                    rune::Key::Down => {
                        s.trigger_highlight = (s.trigger_highlight + 1) % cands_for_keys.len();
                        return true;
                    }
                    rune::Key::Tab | rune::Key::Enter if !ev.mods.ctrl && !ev.mods.cmd => {
                        let pick = s.trigger_highlight.min(cands_for_keys.len() - 1);
                        apply_trigger_candidate(s, &cands_for_keys[pick]);
                        return true;
                    }
                    rune::Key::Escape => {
                        s.at_token.clear();
                        s.at_candidates.clear();
                        s.session_ref_candidates.clear();
                        return true;
                    }
                    _ => {}
                }
            }
            if matches!(ev.key, rune::Key::Enter) && (ev.mods.ctrl || ev.mods.cmd) {
                s.submit_complementary();
                return true;
            }
            match ev.key {
                rune::Key::Up => history_key(s, true),
                rune::Key::Down => history_key(s, false),
                _ => false,
            }
        })
        .on_input_paste(|s: &mut State, content: &rune::ClipboardContent, _tx| {
            if let Some(img) = content.image() {
                attach_image(s, img.png().to_vec(), img.size());
                return true;
            }
            false
        })
        .on_input_change(|s: &mut State, _tx| {
            s.history_nav = None;
            s.trigger_highlight = 0;
            let token = active_at_token(&s.input.text);
            match &token {
                Some(t) if *t != s.at_token => {
                    s.at_token = t.clone();
                    s.at_candidates.clear();
                    s.session_ref_candidates.clear();
                    if let Some(id) = s.selected.clone() {
                        let q = t[1..].to_string();
                        s.send(Cmd::FileRefs {
                            session_id: id.clone(),
                            query: q.clone(),
                        });
                        s.send(Cmd::SessionRefCandidates {
                            session_id: id,
                            query: q,
                        });
                    }
                }
                None if !s.at_token.is_empty() => {
                    s.at_token.clear();
                    s.at_candidates.clear();
                    s.session_ref_candidates.clear();
                }
                _ => {}
            }
            if s.input.text.starts_with('/')
                && let Some(id) = s.selected.clone()
                && !s.catalog_requested.contains(&id)
            {
                s.catalog_requested.insert(id.clone());
                s.send(Cmd::FetchCommands { session_id: id.clone() });
                s.send(Cmd::FetchSkills { session_id: id });
            }
        })
        .on_submit(|s: &mut State, _tx| s.submit_prompt());

    let primary_stops = running && subagent_mode.is_none() && draft_empty;
    let trimmed = s.input.text.trim();
    let is_slash_cmd = s.pending_images.is_empty()
        && s.pending_uploads.is_empty()
        && trimmed.starts_with('/')
        && trimmed.len() > 1
        && trimmed.chars().nth(1).is_some_and(|c| c.is_ascii_alphabetic());
    let can_send = !draft_empty && !uploads_pending && !has_upload_error && !parent_offline;

    let action_btn = if primary_stops {
        row()
            .key("send-stop-btn")
            .ml(8.0)
            .role("button")
            .label("停止生成")
            .focusable(true)
            .w(32.0)
            .h(32.0)
            .radius(16.0)
            .center()
            .fill(d.brand_primary)
            .child(icon(&icons::STOP, 13.0).color(d.inverted_fg))
            .on_press(|s: &mut State| {
                if let Some(sid) = s.selected.clone() {
                    s.send(Cmd::CancelSession { session_id: sid });
                }
            })
    } else {
        let lbl = if running && !draft_empty && !is_slash_cmd {
            if s.busy_enter_mode == "steer" { "插话发送" } else { "排队发送" }
        } else {
            "发送消息"
        };
        row()
            .key("send")
            .ml(8.0)
            .role("button")
            .label(lbl)
            .focusable(can_send)
            .w(32.0)
            .h(32.0)
            .radius(16.0)
            .center()
            .fill(if can_send { d.blue } else { d.blue.alpha(0.35) })
            .child(icon(&icons::SEND, 14.0).color(d.inverted_fg))
            .on_press(|s: &mut State| s.submit_prompt())
    };

    let mut toolbar = row()
        .w_full()
        .pt(4.0)
        .pb(4.0)
        .gap(4.0)
        .center_y()
        .child(
            row()
                .key("attach-file")
                .role("button")
                .label("添加文件附件")
                .focusable(!parent_offline && subagent_mode.is_none())
                .w(28.0)
                .h(28.0)
                .radius(14.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::PLUS, 14.0).color(d.text))
                .on_press_tx(|_s: &mut State, tx: &mut Tx| {
                    let options = rune::FileDialogOptions {
                        title: "添加文件附件".into(),
                        ..Default::default()
                    };
                    tx.open_files(options, |s: &mut State, result, _| {
                        if let Ok(Some(paths)) = result {
                            for path in paths {
                                attach_pending(s, &path);
                            }
                        }
                    });
                }),
        );

    if !hero_mode && has_session {
        toolbar = toolbar.child(permission_chip(s, layers));
    }

    if s.timeline.plan_active && has_session {
        toolbar = toolbar.child(
            row()
                .key("plan-active-chip")
                .role("button")
                .label("计划模式已开启，按下关闭")
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .gap(5.0)
                .radius(8.0)
                .center_y()
                .fill(d.blue_bg)
                .help("计划模式已开启 — 点击关闭（/plan off）")
                .child(icon(&icons::PLAN, 12.0).color(d.blue))
                .child(text("计划").font(type_xs13(500.0)).color(d.blue))
                .child(icon(&icons::CLOSE, 10.0).color(d.blue))
                .on_press(|s: &mut State| {
                    if let Some(sid) = s.selected.clone() {
                        s.send(Cmd::RunCommand {
                            session_id: sid,
                            line: "/plan off".into(),
                        });
                    }
                }),
        );
    }

    toolbar = toolbar
        .child(spacer())
        .child(model_select(s, layers))
        .child(action_btn);

    let mut card = col()
        .w_full()
        .max_w(748.0)
        .radius(24.0)
        .fill(d.input)
        .border(0.5, d.border_l2)
        .shadow(10.0, 28.0, hexrgb(0x000000, if s.dark { 0.28 } else { 0.08 }))
        .px(14.0)
        .pt(10.0)
        .pb(6.0);
    if let Some(rail) = attachment_rail(s) {
        card = card.child(rail);
    }
    card = card.child(field).child(toolbar);

    let mut stack = col().w_full();
    if !hero_mode {
        if let Some(dlv) = deliverables_strip(s) {
            stack = stack.child(dlv);
        }
        if let Some(gb) = goal_bar(s) {
            stack = stack.child(gb);
        }
        if let Some(tp) = todo_panel(s) {
            stack = stack.child(tp);
        }
        if let Some(qd) = queue_dock(s) {
            stack = stack.child(qd);
        }
    }
    if let Some(tm) = trigger_menu_panel(s, &trigger_cands) {
        stack = stack.child(tm);
    }
    stack = stack.child(row().w_full().center().px(16.0).child(card));
    if !hero_mode {
        stack = stack.child(row().w_full().center().px(16.0).child(stats_footer(s, layers)));
    } else {
        stack = stack.pb(12.0);
    }

    stack.pb(6.0).into()
}

pub(crate) fn model_select(s: &State, layers: &mut Vec<El>) -> El {
    let Some(cat) = &s.catalog else {
        return el().w(0.0).h(0.0).into();
    };
    let current_spec = s
        .timeline
        .model_spec
        .as_deref()
        .or(cat.default_spec.as_deref())
        .unwrap_or("");
    let mut current_idx: Option<(usize, usize)> = None;
    for (gi, g) in cat.groups.iter().enumerate() {
        for (mi, m) in g.models.iter().enumerate() {
            if current_spec == format!("{}/{}", g.id, m.id) {
                current_idx = Some((gi, mi));
            }
        }
    }
    let current = current_idx.map(|(gi, mi)| (&cat.groups[gi], &cat.groups[gi].models[mi]));
    let model_label = current
        .map(|(g, m)| if m.name.is_empty() { format!("{}/{}", g.id, m.id) } else { m.name.clone() })
        .unwrap_or_else(|| {
            if current_spec.is_empty() {
                "选择模型".to_string()
            } else {
                current_spec
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(current_spec)
                    .to_string()
            }
        });
    let effective_effort = current.and_then(|(_, m)| {
        s.timeline
            .model_effort
            .clone()
            .or_else(|| m.default_effort.clone())
    });
    let effort_label = current.and_then(|(_, m)| {
        if m.efforts.is_empty() && m.default_effort.is_none() {
            None
        } else {
            Some(match effective_effort.as_deref() {
                None => "Default".to_string(),
                Some(id) => m
                    .efforts
                    .iter()
                    .find(|(eid, _)| eid == id)
                    .map(|(_, name)| name.clone())
                    .unwrap_or_else(|| id.to_string()),
            })
        }
    });
    let has_current = current.is_some() || !current_spec.is_empty();
    let has_session = s.selected.is_some();
    let d = dsw(s.dark);

    let mut trigger_label = format!("选择模型，当前 {model_label}");
    if let Some(eff) = &effort_label {
        trigger_label = format!("{trigger_label}，推理等级 {eff}");
    }
    let mut trigger = row()
        .key("model-select-visual")
        .h(28.0)
        .pl(8.0)
        .pr(4.0)
        .gap(4.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.hover)
        .fill(if s.model_open { d.hover } else { Color::TRANSPARENT })
        .child(
            text(model_label.clone())
                .font(type_xs13(400.0))
                .color(if has_session { d.secondary } else { d.caption })
                .truncate(),
        );
    if let Some(eff) = &effort_label {
        trigger = trigger.child(text(eff.clone()).font(type_xs13(400.0)).color(d.caption).truncate());
    }
    trigger = trigger.child(icon(&icons::CHEVRON_DOWN, 12.0).color(d.tertiary));

    let mut body = col()
        .min_w(240.0)
        .max_w(420.0)
        .max_h(360.0)
        .shrink()
        .min_h(0.0)
        .clip_rounded(12.0);
    match s.model_menu_pane {
        ModelMenuPane::Root => {
            body = body.child(
                model_nav_cell("model-root-model".into(), "模型", &model_label, s.dark).on_press_tx(
                    move |s: &mut State, tx: &mut Tx| {
                        s.model_menu_pane = ModelMenuPane::Model;
                        s.model_search_edit = TextEdit::default();
                        tx.focus("model-menu-search", false);
                    },
                ),
            );
            if let Some(eff) = &effort_label {
                body = body.child(
                    model_nav_cell("model-root-effort".into(), "推理等级", eff, s.dark).on_press(
                        |s: &mut State| s.model_menu_pane = ModelMenuPane::Effort,
                    ),
                );
            }
        }
        ModelMenuPane::Model => {
            let total_models: usize = cat.groups.iter().map(|g| g.models.len()).sum();
            let show_search = total_models > 4;
            let query = s.model_search_edit.text.trim().to_string();
            if show_search {
                body = body
                    .child(
                        row()
                            .w_full()
                            .h(34.0)
                            .px(10.0)
                            .gap(8.0)
                            .center_y()
                            .child(icon(&icons::SEARCH, 14.0).color(d.tertiary))
                            .child(
                                text_input(&s.model_search_edit, type_xs13(400.0))
                                    .key("model-menu-search")
                                    .label("搜索模型")
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .color(d.text)
                                    .placeholder("搜索模型…", d.caption)
                                    .on_edit(|s: &mut State| &mut s.model_search_edit),
                            ),
                    )
                    .child(el().w_full().h(1.0).mb(2.0).fill(d.border_l1));
            }
            let mut ordered_groups: Vec<(usize, &net::CatalogGroup)> =
                cat.groups.iter().enumerate().collect();
            ordered_groups.sort_by_key(|(idx, g)| match g.id.as_str() {
                "deepseek-account" => (0u8, *idx),
                "deepseek-official" => (1u8, *idx),
                _ => (2u8, *idx),
            });
            let mut groups_el = col().w_full().min_w(0.0);
            let mut visible_count = 0usize;
            for (gi, g) in ordered_groups {
                let mut matched: Vec<(usize, (u8, usize))> = g
                    .models
                    .iter()
                    .enumerate()
                    .filter_map(|(mi, m)| {
                        let name = if m.name.is_empty() { &m.id } else { &m.name };
                        model_query_rank(name, &query).map(|rk| (mi, rk))
                    })
                    .collect();
                if matched.is_empty() {
                    continue;
                }
                if !query.is_empty() {
                    matched.sort_by_key(|(mi, rk)| (*rk, *mi));
                }
                if visible_count > 0 {
                    groups_el = groups_el.child(el().w_full().h(1.0).mt(3.0).mb(3.0).fill(d.border_l1));
                }
                let g_label = if !g.name.is_empty() {
                    g.name.clone()
                } else if g.id == "deepseek-account" {
                    "DeepSeek 账号".to_string()
                } else {
                    g.id.clone()
                };
                groups_el = groups_el.child(
                    row().w_full().px(8.0).pt(4.0).pb(2.0).center_y().child(
                        text(g_label)
                            .font(type_t11(500.0))
                            .color(d.tertiary),
                    ),
                );
                for (mi, _) in matched {
                    visible_count += 1;
                    let m = &g.models[mi];
                    let checked = current_idx == Some((gi, mi));
                    let name = if m.name.is_empty() { m.id.clone() } else { m.name.clone() };
                    let provider = g.id.clone();
                    let model = m.id.clone();
                    let effort = m.default_effort.clone();
                    groups_el = groups_el.child(
                        model_option_row(format!("model-option-{gi}-{mi}"), &name, checked, s.dark).on_press(
                            move |s: &mut State| {
                                if let Some(session_id) = s.selected.clone() {
                                    s.send(Cmd::SelectModel {
                                        session_id,
                                        provider: provider.clone(),
                                        model: model.clone(),
                                        effort: effort.clone(),
                                    });
                                }
                                s.model_open = false;
                                s.model_menu_pane = ModelMenuPane::Root;
                                s.model_search_edit = TextEdit::default();
                            },
                        ),
                    );
                }
            }
            if visible_count == 0 {
                groups_el = groups_el.child(
                    row().key("model-empty").w_full().px(8.0).py(8.0).child(
                        text(if total_models == 0 { "没有可用的模型。" } else { "没有匹配的模型。" })
                            .font(type_xxs12(400.0))
                            .color(d.tertiary),
                    ),
                );
            }
            body = body.child(rune_kit::popover::fit_scroll(groups_el));
        }
        ModelMenuPane::Effort => {
            if let Some((g, m)) = current {
                let mut rows = col().w_full().min_w(0.0);
                let mut count = 0usize;
                if m.default_effort.is_none() {
                    count += 1;
                    let checked = effective_effort.is_none();
                    let provider = g.id.clone();
                    let model = m.id.clone();
                    rows = rows.child(
                        model_option_row("effort-provider-default".into(), "Default", checked, s.dark)
                            .on_press(move |s: &mut State| {
                                if !checked && let Some(session_id) = s.selected.clone() {
                                    s.send(Cmd::SelectModel {
                                        session_id,
                                        provider: provider.clone(),
                                        model: model.clone(),
                                        effort: None,
                                    });
                                }
                                s.model_open = false;
                                s.model_menu_pane = ModelMenuPane::Root;
                            }),
                    );
                }
                for (ei, (eid, ename)) in m.efforts.iter().enumerate() {
                    count += 1;
                    let checked = effective_effort.as_deref() == Some(eid.as_str());
                    let provider = g.id.clone();
                    let model = m.id.clone();
                    let effort = eid.clone();
                    rows = rows.child(
                        model_option_row(format!("effort-option-{ei}"), ename, checked, s.dark).on_press(
                            move |s: &mut State| {
                                if !checked && let Some(session_id) = s.selected.clone() {
                                    s.send(Cmd::SelectModel {
                                        session_id,
                                        provider: provider.clone(),
                                        model: model.clone(),
                                        effort: Some(effort.clone()),
                                    });
                                }
                                s.model_open = false;
                                s.model_menu_pane = ModelMenuPane::Root;
                            },
                        ),
                    );
                }
                if count == 0 {
                    rows = rows.child(
                        row().px(8.0).py(8.0).child(
                            text("当前模型未提供推理等级。")
                                .font(type_xxs12(400.0))
                                .color(d.tertiary),
                        ),
                    );
                }
                body = body.child(rune_kit::popover::fit_scroll(rows));
            }
        }
    }

    Popover::new("model-select")
        .label("模型与推理等级")
        .trigger(trigger)
        .open(s.model_open)
        .placement(Placement::TopEnd)
        .gutter(8.0)
        .padding(4.0)
        .child(body)
        .on_close(|s: &mut State| {
            s.model_open = false;
            s.model_menu_pane = ModelMenuPane::Root;
            s.model_search_edit = TextEdit::default();
        })
        .build(&dsw_kit(s.dark), layers)
        .role("button")
        .label(trigger_label)
        .focusable(has_session)
        .focus_ring_radius(6.0)
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            if !has_session {
                return;
            }
            let was_open = s.model_open;
            close_all_popovers(s);
            if was_open {
                return;
            }
            s.model_open = true;
            s.model_search_edit = TextEdit::default();
            s.model_menu_pane = if has_current {
                ModelMenuPane::Root
            } else {
                ModelMenuPane::Model
            };
            if s.model_menu_pane == ModelMenuPane::Model {
                tx.focus("model-menu-search", false);
            }
        })
        .into()
}
