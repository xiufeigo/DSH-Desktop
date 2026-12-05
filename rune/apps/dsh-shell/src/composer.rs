//! 底部输入区与覆盖栈（1:1 复刻 @deepseek-ai/dsh-client-ui-conversation /
//! dsh-client-ui-user-questions / dsh-client-ui-approval / dsh-client-ui-goal /
//! dsh-client-ui-plan / dsh-client-ui-permission-presets / dsh-client-ui-subagent）。

use crate::icons;
use crate::net::{self, Cmd, GoalActionKind};
use crate::theme::{
    dsw, dsw_kit, dsw_kit_popover, hexrgb, type_s14, type_t11, type_xs13, type_xxs12,
};
use crate::{
    CmdPopupKind, CmdPopupSelect, ModelMenuPane, QuestionCard, State, StatsPopover, UploadStatus,
    Waterfall, active_at_token, attach_image, attach_pending, close_all_popovers, fmt_tokens,
    format_mention, format_session_ref_mention, history_key, model_nav_cell_in, model_option_row,
    model_query_rank, normalize_slash_command, rel_time_compact_in, show_toast,
};
use rune::tok;
use rune::{Color, El, ScrollSpec, TextEdit, Tx, col, el, icon, row, spacer, text, text_input};
use rune_kit::{Checkbox, Placement, Popover};

#[derive(Clone)]
enum TriggerCandidate {
    Command {
        name: String,
        display_alias: Option<String>,
        desc: String,
    },
    Skill {
        name: String,
        desc: String,
        model_invocable: bool,
    },
    File {
        path: String,
        is_dir: bool,
    },
    Session {
        id: String,
        title: String,
        same_workspace: bool,
        is_subagent: bool,
        updated_at: u64,
        cwd: String,
    },
}

fn command_zh_alias(name: &str) -> Option<&'static str> {
    match name {
        "plan" => Some("计划"),
        "goal" => Some("目标"),
        "feedback" => Some("反馈"),
        "compact" => Some("压缩"),
        "permission" => Some("权限"),
        "export" => Some("导出"),
        "model" => Some("模型"),
        _ => None,
    }
}

fn builtin_commands(locale: &str) -> Vec<(String, String)> {
    [
        ("plan", "切换计划模式", "Toggle plan mode"),
        ("goal", "设置或查看会话目标", "Set or show session goal"),
        ("compact", "压缩会话上下文", "Compact session context"),
        ("permission", "切换权限模式", "Switch permission mode"),
        ("model", "切换模型与推理等级", "Switch model & reasoning effort"),
        ("export", "导出会话日志", "Export chat log"),
        ("feedback", "提交意见反馈", "Send feedback"),
    ]
    .into_iter()
    .map(|(n, zh, en_desc)| {
        (
            n.to_string(),
            crate::i18n::tr(locale, zh, en_desc).to_string(),
        )
    })
    .collect()
}

fn collect_trigger_candidates(s: &State) -> (Vec<TriggerCandidate>, bool) {
    let mut out = Vec::new();
    let input_text = s.input.text.trim_start();
    let slash_mode = input_text.starts_with('/') && !input_text.contains(char::is_whitespace);

    if slash_mode
        && s.slash_dismissed_text.as_deref() == Some(s.input.text.as_str())
    {
        return (out, true);
    }

    if slash_mode {
        let en = crate::i18n::is_en(&s.locale);
        let prefix = input_text.trim_start_matches('/').to_lowercase();
        let mut raw_cmds: Vec<(String, String)> = s
            .selected
            .as_deref()
            .and_then(|id| s.command_catalogs.get(id))
            .cloned()
            .unwrap_or_else(|| builtin_commands(&s.locale));
        if !raw_cmds.iter().any(|(n, _)| n.eq_ignore_ascii_case("model")) {
            raw_cmds.push((
                "model".to_string(),
                crate::i18n::tr(&s.locale, "切换模型与推理等级", "Switch model & reasoning effort").to_string(),
            ));
        }
        for (name, desc) in raw_cmds
            .into_iter()
            .filter(|(n, dsc)| {
                if prefix.is_empty() {
                    return true;
                }
                let alias = command_zh_alias(&n.to_lowercase());
                n.to_lowercase().starts_with(&prefix)
                    || alias.is_some_and(|a| a.starts_with(&prefix))
                    || ((!prefix.is_ascii() || prefix.len() >= 3)
                        && dsc.to_lowercase().contains(&prefix))
            })
            .take(8)
        {
            let display_alias = (!en)
                .then(|| command_zh_alias(&name.to_lowercase()).map(str::to_string))
                .flatten();
            out.push(TriggerCandidate::Command {
                name,
                display_alias,
                desc,
            });
        }
        if let Some(id) = s.selected.as_deref() {
            let is_subagent = s
                .sessions
                .iter()
                .find(|x| x.id == id)
                .is_some_and(|x| x.is_subagent());
            if !is_subagent && let Some(skills) = s.skill_catalogs.get(id) {
                for (name, desc, model_invocable) in skills
                    .iter()
                    .filter(|(n, dsc, _)| {
                        prefix.is_empty()
                            || n.to_lowercase().starts_with(&prefix)
                            || ((!prefix.is_ascii() || prefix.len() >= 3)
                                && dsc.to_lowercase().contains(&prefix))
                    })
                    .take(6)
                {
                    out.push(TriggerCandidate::Skill {
                        name: name.clone(),
                        desc: desc.clone(),
                        model_invocable: *model_invocable,
                    });
                }
            }
        }
        return (out, true);
    }

    if !s.at_token.is_empty() {
        for (path, is_dir) in s.at_candidates.iter().take(8) {
            out.push(TriggerCandidate::File {
                path: path.clone(),
                is_dir: *is_dir,
            });
        }
        let q = s
            .at_token
            .trim_start_matches('@')
            .trim_start_matches('"')
            .to_lowercase();
        if !s.session_ref_candidates.is_empty() {
            for c in s.session_ref_candidates.iter().take(4) {
                let info = s.sessions.iter().find(|x| x.id == c.session_id);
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
                    is_subagent: info.is_some_and(|x| x.is_subagent()),
                    updated_at: info.map_or(0, |x| x.updated_at),
                    cwd: c
                        .cwd
                        .clone()
                        .unwrap_or_else(|| info.map(|x| x.cwd.clone()).unwrap_or_default()),
                });
            }
        } else {
            let cur_cwd = s.current_cwd();
            let local: Vec<TriggerCandidate> = s
                .sessions
                .iter()
                .filter(|x| !x.blank && Some(&x.id) != s.selected.as_ref())
                .filter(|x| !s.archived.contains(&x.id))
                .filter(|x| {
                    q.is_empty()
                        || x.title.to_lowercase().contains(&q)
                        || x.id.to_lowercase().contains(&q)
                })
                .take(4)
                .map(|x| {
                    let t = if x.title.is_empty() {
                        format!(
                            "{} {}",
                            crate::i18n::tr(&s.locale, "会话", "Chat"),
                            &x.id[..x.id.len().min(8)]
                        )
                    } else {
                        x.title.clone()
                    };
                    TriggerCandidate::Session {
                        id: x.id.clone(),
                        title: t,
                        same_workspace: !cur_cwd.is_empty() && x.cwd == cur_cwd,
                        is_subagent: x.is_subagent(),
                        updated_at: x.updated_at,
                        cwd: x.cwd.clone(),
                    }
                })
                .collect();
            out.extend(local);
        }
        return (out, false);
    }

    (out, false)
}

fn replace_at_prefix<'a>(text: &'a str, at_token: &str) -> &'a str {
    if !at_token.is_empty() && text.ends_with(at_token) {
        &text[..text.len() - at_token.len()]
    } else if let Some(start) = text.rfind(|c: char| c.is_whitespace()) {
        &text[..=start]
    } else {
        ""
    }
}

fn apply_trigger_candidate(s: &mut State, cand: &TriggerCandidate, drill_dir: bool) {
    match cand {
        TriggerCandidate::Command { name, .. } => {
            let mut edit = TextEdit::default();
            edit.insert(&format!("/{name} "));
            s.input = edit;
            s.slash_dismissed_text = None;
            if name == "model" {
                s.cmd_popup = Some(CmdPopupSelect {
                    kind: CmdPopupKind::Model,
                    search: TextEdit::default(),
                    highlight: 0,
                });
                s.pending_focus_key = Some("cmd-popup-search".into());
            } else if name == "permission" {
                s.cmd_popup = Some(CmdPopupSelect {
                    kind: CmdPopupKind::Permission,
                    search: TextEdit::default(),
                    highlight: 0,
                });
                s.pending_focus_key = Some("cmd-popup-search".into());
            }
        }
        TriggerCandidate::Skill { name, .. } => {
            let mut edit = TextEdit::default();
            edit.insert(&format!("/{name} "));
            s.input = edit;
            s.slash_dismissed_text = None;
        }
        TriggerCandidate::File { path, is_dir } => {
            let mention = format_mention(path, *is_dir);
            let is_dir_pick = *is_dir || mention.ends_with('/');
            let will_drill = is_dir_pick && drill_dir;
            let suffix = if will_drill { "" } else { " " };
            let prefix = replace_at_prefix(&s.input.text, &s.at_token);
            let new_text = format!("{prefix}{mention}{suffix}");
            let mut edit = TextEdit::default();
            edit.insert(&new_text);
            s.input = edit;
            if will_drill {
                s.at_token = mention;
                s.at_candidates.clear();
                s.session_ref_candidates.clear();
                if let Some(id) = s.selected.clone() {
                    let q = s
                        .at_token
                        .trim_start_matches('@')
                        .trim_start_matches('"')
                        .to_string();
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
            let prefix = replace_at_prefix(&s.input.text, &s.at_token);
            let mut edit = TextEdit::default();
            edit.insert(&format!("{prefix}{mention} "));
            s.input = edit;
            s.at_token.clear();
            s.at_candidates.clear();
            s.session_ref_candidates.clear();
        }
    }
    s.trigger_highlight = 0;
}

fn extract_plan_summary(detail: &str, locale: &str) -> (String, String) {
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
        title = crate::i18n::tr(locale, "计划方案", "Plan").to_string();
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
    let (summary_title, summary_desc) = extract_plan_summary(detail, &s.locale);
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
        .max_w(s.effective_composer_width())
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
                .child(text(crate::i18n::tr(&s.locale, "计划待审", "Plan ready for review")).font(type_xs13(500.0)).color(d.secondary))
                .child(spacer())
                .child(
                    row()
                        .key("plan-review-full")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "查看全文", "View full plan"))
                        .focusable(true)
                        .h(24.0)
                        .px(8.0)
                        .radius(6.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(text(crate::i18n::tr(&s.locale, "查看全文", "View full plan")).font(type_xxs12(400.0)).color(d.blue))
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
                    .label(crate::i18n::tr(&s.locale, "要求修改", "Request changes"))
                    .focusable(!card.submitted)
                    .h(30.0)
                    .px(12.0)
                    .gap(6.0)
                    .radius(8.0)
                    .center_y()
                    .border(0.5, d.border_l3)
                    .hover_fill(d.hover)
                    .child(icon(&icons::EDIT, 13.0).color(d.secondary))
                    .child(text(crate::i18n::tr(&s.locale, "要求修改", "Request changes")).font(type_xs13(500.0)).color(d.text))
                    .on_press(move |s: &mut State| {
                        s.dismiss_questions(&eid_discuss);
                    }),
            )
            .child(
                row()
                    .key("plan-review-approve")
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "同意执行", "Approve"))
                    .focusable(!card.submitted)
                    .h(30.0)
                    .px(14.0)
                    .radius(8.0)
                    .center_y()
                    .fill(if card.submitted { d.blue.alpha(0.5) } else { d.brand_primary })
                    .child(
                        text(if card.submitted {
                            crate::i18n::tr(&s.locale, "提交中…", "Submitting…")
                        } else {
                            crate::i18n::tr(&s.locale, "同意执行", "Approve")
                        })
                        .font(type_xs13(500.0))
                        .color(d.inverted_fg),
                    )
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
        if q.multi_select {
            crate::i18n::tr(&s.locale, "可多选问题", "Multi-select question").to_string()
        } else {
            crate::i18n::tr(&s.locale, "等待回答", "Question").to_string()
        }
    });
    let eid_min = eid.clone();
    let eid_cancel = eid.clone();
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
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text(eyebrow).font(type_xxs12(400.0)).color(d.tertiary))
                        .child(text(crate::i18n::tr(&s.locale, "慢慢回答", "Take your time")).font(type_t11(400.0)).color(d.caption)),
                )
                .child(text(q.question.clone()).font(type_s14(500.0)).color(d.text).wrap()),
        )
        .child(
            row()
                .key(format!("qa-min-{}", card.event_id))
                .role("button")
                .label(if card.minimized {
                    crate::i18n::tr(&s.locale, "展开问题卡片", "Expand question")
                } else {
                    crate::i18n::tr(&s.locale, "收起问题卡片", "Minimize question")
                })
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
        )
        .child(
            row()
                .key(format!("qa-close-{}", card.event_id))
                .role("button")
                .label(crate::i18n::tr(&s.locale, "取消提问", "Cancel question"))
                .focusable(!card.submitted)
                .w(24.0)
                .h(24.0)
                .radius(12.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CLOSE, 12.0).color(d.tertiary))
                .on_press(move |s: &mut State| {
                    s.dismiss_questions(&eid_cancel);
                }),
        );

    let mut card_box = col()
        .key(format!("qa-card-{}", card.event_id))
        .w_full()
        .max_w(s.effective_composer_width())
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
        let (display_label, is_rec) = State::parse_recommended_label(label);
        let eid_opt = card.event_id.clone();
        let qid_opt = q.id.clone();
        let lab_opt = label.clone();

        let lead = if q.multi_select {
            Checkbox::new(selected)
                .disabled(card.submitted)
                .build(&kit)
                .inert()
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
            .child(text(display_label.to_string()).font(type_xs13(500.0)).color(d.text));
        if is_rec {
            line = line.child(
                row()
                    .px(5.0)
                    .h(18.0)
                    .radius(4.0)
                    .center_y()
                    .fill(d.blue_bg)
                    .child(text(crate::i18n::tr(&s.locale, "推荐", "Recommended")).font(type_xxs12(500.0)).color(d.blue)),
            );
        }
        let mut copy = col().grow(1.0).min_w(0.0).gap(2.0).child(line);
        if let Some(desc_txt) = desc {
            copy = copy.child(text(desc_txt.clone()).font(type_xs13(400.0)).color(d.tertiary).wrap());
        }

        let mut opt_row = row()
            .key(format!("qa-{}-{qi}-{oi}", card.event_id))
            .role("button")
            .label(display_label.to_string())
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
        let eid_chg = card.event_id.clone();
        let eid_sub_input = card.event_id.clone();
        let qid_edit = q.id.clone();
        let multi = q.multi_select;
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
                        .label(crate::i18n::tr(&s.locale, "输入你的答案", "Enter your answer"))
                        .w_full()
                        .color(d.text)
                        .placeholder(
                            crate::i18n::tr(&s.locale, "输入你的答案（可选）", "Enter your answer (optional)"),
                            d.caption,
                        )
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
                        })
                        .on_input_change(move |s: &mut State, _tx| {
                            if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == eid_chg)
                                && qi < c.customs.len()
                            {
                                c.answer_error = None;
                                if qi < c.skipped.len() {
                                    c.skipped[qi] = false;
                                }
                                if !multi && !c.customs[qi].text.trim().is_empty() && qi < c.selections.len() {
                                    c.selections[qi].clear();
                                }
                            }
                        })
                        .on_submit(move |s: &mut State, _tx| {
                            let advance = if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == eid_sub_input) {
                                if c.current_index + 1 < c.questions.len() {
                                    c.current_index += 1;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                true
                            };
                            if !advance {
                                s.answer_questions(&eid_sub_input);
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
                        .label(crate::i18n::tr(&s.locale, "上一题", "Previous"))
                        .focusable(qi > 0)
                        .w(24.0)
                        .h(24.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CHEVRON_UP, 12.0).color(if qi > 0 { d.secondary } else { d.caption }))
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
                        .label(crate::i18n::tr(&s.locale, "下一题", "Next"))
                        .focusable(qi + 1 < total)
                        .w(24.0)
                        .h(24.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(if qi + 1 < total { d.secondary } else { d.caption }))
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
            .label(crate::i18n::tr(&s.locale, "跳过", "Skip"))
            .focusable(!card.submitted)
            .h(28.0)
            .px(10.0)
            .radius(7.0)
            .center_y()
            .hover_fill(d.hover)
            .child(text(crate::i18n::tr(&s.locale, "跳过", "Skip")).font(type_xs13(500.0)).color(d.secondary))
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
                .label(crate::i18n::tr(&s.locale, "下一题", "Next"))
                .focusable(!card.submitted)
                .h(28.0)
                .px(12.0)
                .radius(7.0)
                .center_y()
                .fill(d.brand_primary)
                .child(text(crate::i18n::tr(&s.locale, "下一题", "Next")).font(type_xs13(500.0)).color(d.inverted_fg))
                .on_press(move |s: &mut State| {
                    if let Some(c) = s.question_cards.iter_mut().find(|c| c.event_id == eid_adv)
                        && !c.submitted
                        && c.current_index + 1 < c.questions.len()
                    {
                        c.current_index += 1;
                    }
                }),
        );
    } else {
        let submit_lbl = if card.submitted {
            crate::i18n::tr(&s.locale, "提交中…", "Submitting…")
        } else {
            crate::i18n::tr(&s.locale, "提交回答", "Submit")
        };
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
    let eid_key = w.event_id.clone();

    let mut card = col()
        .key(format!("approval-panel-{}", w.event_id))
        .focusable(!answered)
        .w_full()
        .max_w(s.effective_composer_width())
        .radius(16.0)
        .fill(d.input)
        .border(0.5, d.border_l2)
        .shadow(10.0, 24.0, hexrgb(0x000000, if s.dark { 0.30 } else { 0.08 }))
        .px(16.0)
        .py(16.0)
        .gap(10.0)
        .on_key(move |s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            if answered || ev.mods.ctrl || ev.mods.cmd || ev.mods.alt {
                return false;
            }
            match ev.key {
                rune::Key::Escape => {
                    s.answer_waterfall(&eid_key, false);
                    true
                }
                rune::Key::Enter => {
                    if tx.focused().is_some_and(|k| k.starts_with("approve-no-")) {
                        false
                    } else {
                        s.answer_waterfall(&eid_key, true);
                        true
                    }
                }
                _ => false,
            }
        })
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().w(7.0).h(7.0).radius(3.5).fill(if answered { d.blue } else { d.warn }))
                .child(text(crate::i18n::tr(&s.locale, "等待审批", "Approval required")).font(type_xs13(500.0)).color(d.secondary)),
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
                    .label(crate::i18n::tr(&s.locale, "拒绝", "Deny"))
                    .focusable(!answered)
                    .h(30.0)
                    .px(12.0)
                    .radius(8.0)
                    .center_y()
                    .border(0.5, d.border_l3)
                    .hover_fill(d.hover)
                    .child(text(crate::i18n::tr(&s.locale, "拒绝", "Deny")).font(type_xs13(500.0)).color(d.text))
                    .on_press(move |s: &mut State| s.answer_waterfall(&eid_rej, false)),
            )
            .child(
                row()
                    .key(format!("approve-yes-{}", w.event_id))
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "允许一次", "Allow once"))
                    .focusable(!answered)
                    .h(30.0)
                    .px(14.0)
                    .radius(8.0)
                    .center_y()
                    .fill(if answered { d.blue.alpha(0.5) } else { d.brand_primary })
                    .child(
                        text(if answered {
                            crate::i18n::tr(&s.locale, "处理中…", "Submitting…")
                        } else {
                            crate::i18n::tr(&s.locale, "允许一次", "Allow once")
                        })
                        .font(type_xs13(500.0))
                        .color(d.inverted_fg),
                    )
                    .on_press(move |s: &mut State| s.answer_waterfall(&eid_allow, true)),
            ),
    );

    row().w_full().center().px(16.0).pb(10.0).child(card).into()
}

fn subagent_readonly_banner(s: &State) -> El {
    let d = dsw(s.dark);
    let card = col()
        .w_full()
        .max_w(s.effective_composer_width())
        .radius(12.0)
        .fill(d.module_platform)
        .border(0.5, d.border_l2)
        .px(16.0)
        .py(12.0)
        .gap(4.0)
        .child(text(crate::i18n::tr(&s.locale, "一次性子智能体记录", "One-shot subagent transcript")).font(type_xs13(500.0)).color(d.text))
        .child(
            text(crate::i18n::tr(
                &s.locale,
                "一次性任务不支持后续消息，可在这里查看完整执行记录。",
                "One-shot tasks cannot receive follow-up messages. View the full execution record here.",
            ))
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
        let sid_sub = sid.clone();
        let gid_sub = gid.clone();
        let bar = row()
            .key("goal-bar-edit")
            .w_full()
            .max_w(s.effective_composer_width())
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
                    .label(crate::i18n::tr(&s.locale, "目标内容", "Goal objective"))
                    .grow(1.0)
                    .min_w(0.0)
                    .color(d.text)
                    .on_edit(|s: &mut State| &mut s.goal_edit)
                    .on_submit(move |s: &mut State, _tx| {
                        let objective = s.goal_edit.text.trim().to_string();
                        s.goal_editing = false;
                        if !objective.is_empty() && !sid_sub.is_empty() {
                            s.send(Cmd::GoalAction {
                                session_id: sid_sub.clone(),
                                kind: GoalActionKind::Edit {
                                    id: gid_sub.clone(),
                                    revision: grev,
                                    objective,
                                },
                            });
                        }
                    }),
            )
            .child(
                row()
                    .key("goal-edit-save")
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "保存目标", "Save goal"))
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
                    .label(crate::i18n::tr(&s.locale, "取消编辑", "Cancel edit"))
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
        "paused" => crate::i18n::tr(&s.locale, "已暂停的目标", "Paused goal"),
        "blocked" => crate::i18n::tr(&s.locale, "受阻的目标", "Blocked goal"),
        "active" if !s.goal_armed => crate::i18n::tr(&s.locale, "未运行的目标", "Inactive goal"),
        _ => crate::i18n::tr(&s.locale, "进行中的目标", "Active goal"),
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
        .max_w(s.effective_composer_width())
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
        let rounds_lbl = if crate::i18n::is_en(&s.locale) {
            format!("{}/{} rounds", g.rounds_started, g.max_rounds)
        } else {
            format!("{}/{} 轮", g.rounds_started, g.max_rounds)
        };
        bar = bar.child(
            text(rounds_lbl)
                .font(type_xxs12(400.0))
                .color(d.caption),
        );
    }
    if show_pause {
        bar = bar.child(
            row()
                .key("goal-pause")
                .role("button")
                .label(crate::i18n::tr(&s.locale, "暂停目标", "Pause goal"))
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
                .label(crate::i18n::tr(&s.locale, "恢复目标", "Resume goal"))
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
                .label(crate::i18n::tr(&s.locale, "编辑目标", "Edit goal"))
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
                .label(crate::i18n::tr(&s.locale, "清除目标", "Clear goal"))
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

/// 进度段之间才加间隔号。标题「任务」单独放，所以全完成时是「任务  5 已完成」，不是「任务 · 5 已完成」。
pub(crate) fn todo_progress_label(en: bool, done: usize, active: usize, pending: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    if done > 0 {
        parts.push(if en { format!("{done} completed") } else { format!("{done} 已完成") });
    }
    if active > 0 {
        parts.push(if en { format!("{active} in progress") } else { format!("{active} 进行中") });
    }
    if pending > 0 {
        parts.push(if en { format!("{pending} pending") } else { format!("{pending} 待处理") });
    }
    parts.join("\u{2002}·\u{2002}")
}

fn todo_panel(s: &State) -> Option<El> {
    if s.timeline.todos.is_empty() {
        return None;
    }
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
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
    let title = crate::i18n::tr(&s.locale, "任务", "Tasks").to_string();
    let progress = todo_progress_label(en, done, active, pending);
    let summary = if progress.is_empty() { title.clone() } else { format!("{title} {progress}") };
    let head = row()
        .key("todo-panel-toggle")
        .role("button")
        .label(summary)
        .focusable(true)
        .w_full()
        .gap(10.0)
        .center_y()
        .hover_fill(d.hover)
        .child(icon(&icons::CHECKLIST, 14.0).color(d.tertiary))
        .child(text(title).font(type_xs13(500.0)).color(d.text))
        .child(
            text(progress)
                .font(type_xs13(400.0))
                .color(d.tertiary)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            icon(
                if s.todo_collapsed { &icons::CHEVRON_UP } else { &icons::CHEVRON_DOWN },
                12.0,
            )
            .color(d.tertiary),
        )
        .on_press(|s: &mut State| s.todo_collapsed = !s.todo_collapsed);

    let mut card = col()
        .key("todo-panel")
        .w_full()
        .max_w(s.effective_composer_width())
        .radius(16.0)
        .fill(d.input)
        .shadow(8.0, 20.0, hexrgb(0x000000, if s.dark { 0.28 } else { 0.06 }))
        .px(12.0)
        .py(6.0)
        .gap(8.0)
        .child(head);

    if !s.todo_collapsed {
        let mut list = col().w_full().gap(8.0);
        for (i, (content, status)) in s.timeline.todos.iter().enumerate() {
            let dot_el: El = match status.as_str() {
                "completed" => el().w(8.0).h(8.0).radius(4.0).fill(d.success).into(),
                "in_progress" => el().w(8.0).h(8.0).radius(4.0).fill(d.blue).into(),
                _ => el().w(8.0).h(8.0).radius(4.0).border(1.2, d.tertiary).into(),
            };
            list = list.child(
                row()
                    .key(format!("todo-{i}"))
                    .gap(10.0)
                    .center_y()
                    .child(row().w(16.0).h(16.0).center().child(dot_el))
                    .child(
                        text(content.clone())
                            .font(type_xs13(400.0))
                            .color(d.secondary)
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
    let queued: Vec<(&str, &str, bool)> = s
        .timeline
        .inbox_next_step
        .iter()
        .map(|(id, prev)| (id.as_str(), prev.as_str(), true))
        .chain(
            s.timeline
                .inbox_next_turn
                .iter()
                .map(|(id, prev)| (id.as_str(), prev.as_str(), false)),
        )
        .collect();
    if queued.is_empty() {
        return None;
    }
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let running = s.current_session_running();
    let multi = queued.len() > 1;
    let mut dock = col()
        .key("queue-dock")
        .w_full()
        .max_w(s.effective_composer_width())
        .radius(10.0)
        .fill(d.module_platform)
        .border(0.5, d.border_l2)
        .px(8.0)
        .py(6.0)
        .gap(4.0);

    if multi {
        let hdr_lbl = if en {
            format!("{} queued messages", queued.len())
        } else {
            format!("已排队 {} 条消息", queued.len())
        };
        dock = dock.child(
            row()
                .key("queue-dock-toggle")
                .role("button")
                .label(hdr_lbl.clone())
                .focusable(true)
                .w_full()
                .h(24.0)
                .px(6.0)
                .gap(6.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(&icons::QUEUE, 13.0).color(d.tertiary))
                .child(text(hdr_lbl).font(type_xxs12(500.0)).color(d.secondary))
                .child(spacer())
                .child(
                    icon(
                        if s.queue_collapsed { &icons::CHEVRON_UP } else { &icons::CHEVRON_DOWN },
                        11.0,
                    )
                    .color(d.tertiary),
                )
                .on_press(|s: &mut State| s.queue_collapsed = !s.queue_collapsed),
        );
    }

    if !multi || !s.queue_collapsed {
        let mut items_col = col()
            .w_full()
            .max_h(180.0)
            .gap(4.0)
            .scroll(ScrollSpec { stick_bottom: false });

        for (item_id, preview, is_next_step) in queued {
            let id_str = item_id.to_string();
            if s.queue_editing.as_deref() == Some(item_id) {
                let id_save = id_str.clone();
                let id_save2 = id_str.clone();
                let edit_row = col()
                    .key(format!("queued-{item_id}"))
                    .w_full()
                    .gap(6.0)
                    .child(
                        text_input(&s.queue_edit, type_xs13(400.0))
                            .key(format!("queue-edit-{item_id}"))
                            .label(crate::i18n::tr(&s.locale, "编辑排队消息", "Edit queued message"))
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
                                    .label(crate::i18n::tr(&s.locale, "保存修改", "Save changes"))
                                    .focusable(true)
                                    .h(24.0)
                                    .px(8.0)
                                    .radius(5.0)
                                    .center_y()
                                    .fill(d.blue)
                                    .child(text(crate::i18n::tr(&s.locale, "保存", "Save")).font(type_xxs12(500.0)).color(d.inverted_fg))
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
                                    .label(crate::i18n::tr(&s.locale, "取消编辑", "Cancel edit"))
                                    .focusable(true)
                                    .h(24.0)
                                    .px(8.0)
                                    .radius(5.0)
                                    .center_y()
                                    .hover_fill(d.hover)
                                    .child(text(crate::i18n::tr(&s.locale, "取消", "Cancel")).font(type_xxs12(400.0)).color(d.secondary))
                                    .on_press(|s: &mut State| s.queue_editing = None),
                            ),
                    );
                items_col = items_col.child(edit_row);
                continue;
            }

            let prev_for_edit = preview.to_string();
            let id_steer = id_str.clone();
            let id_edit = id_str.clone();
            let id_rm = id_str.clone();
            let mut q_row = row()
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
                        .label(crate::i18n::tr(&s.locale, "编辑排队输入", "Edit queued input"))
                        .focusable(true)
                        .grow(1.0)
                        .min_w(0.0)
                        .center_y()
                        .child(text(prev_for_edit.clone()).font(type_xs13(400.0)).color(d.text).truncate())
                        .on_press(move |s: &mut State| {
                            let mut ed = TextEdit::default();
                            ed.insert(&prev_for_edit);
                            s.queue_edit = ed;
                            s.queue_editing = Some(id_edit.clone());
                            s.pending_focus_key = Some(format!("queue-edit-{id_edit}"));
                        }),
                );
            if !is_next_step && running {
                q_row = q_row.child(
                    row()
                        .key(format!("queued-steer-{item_id}"))
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "插话发送", "Steer now"))
                        .focusable(true)
                        .h(22.0)
                        .px(7.0)
                        .radius(5.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(text(crate::i18n::tr(&s.locale, "插话", "Steer")).font(type_xxs12(500.0)).color(d.blue))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone() {
                                s.send(Cmd::SteerQueued {
                                    session_id: sid,
                                    item_id: id_steer.clone(),
                                });
                            }
                        }),
                );
            }
            items_col = items_col.child(
                q_row.child(
                    row()
                        .key(format!("queued-x-{item_id}"))
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "移除排队消息", "Remove queued message"))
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
        dock = dock.child(items_col);
    }

    Some(row().w_full().center().px(16.0).pb(6.0).child(dock).into())
}

fn attachment_rail(s: &State) -> Option<El> {
    if s.pending_images.is_empty() && s.pending_uploads.is_empty() {
        return None;
    }
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let mut rail = row().w_full().min_w(0.0).pb(6.0).gap(8.0).flex_wrap().center_y();

    for (i, pi) in s.pending_images.iter().enumerate() {
        let mut thumb = el()
            .size(54.0, 54.0)
            .radius(10.0)
            .clip_rounded(10.0)
            .fill(d.module_platform)
            .border(0.5, d.border_l2);
        if pi.pixels.size() != (0, 0) {
            thumb = thumb.pixels(&pi.pixels);
        }
        let open_img_lbl = if en {
            format!("Preview image {}", i + 1)
        } else {
            format!("查看原图 {}", i + 1)
        };
        let rm_img_lbl = if en {
            format!("Remove image {}", i + 1)
        } else {
            format!("移除图片 {}", i + 1)
        };
        rail = rail.child(
            el().key(format!("pimg-{i}"))
                .size(54.0, 54.0)
                .shrink()
                .child(
                    row()
                        .key(format!("pimg-open-{i}"))
                        .role("button")
                        .label(open_img_lbl)
                        .focusable(true)
                        .size(54.0, 54.0)
                        .radius(10.0)
                        .child(thumb)
                        .on_press(move |s: &mut State| s.image_lightbox = Some(i)),
                )
                .child(
                    row()
                        .key(format!("pimg-x-{i}"))
                        .role("button")
                        .label(rm_img_lbl)
                        .focusable(true)
                        .pin(None, Some(4.0), Some(4.0), None)
                        .w(18.0)
                        .h(18.0)
                        .radius(9.0)
                        .center()
                        .fill(hexrgb(0x000000, 0.55))
                        .hover_fill(hexrgb(0x000000, 0.78))
                        .child(icon(&icons::CLOSE, 10.0).color(Color::WHITE))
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
            UploadStatus::Uploading => crate::i18n::tr(&s.locale, "上传中…", "Uploading…").to_string(),
            UploadStatus::PendingLocal => {
                if en {
                    format!("{kb:.0} KB · Pending")
                } else {
                    format!("{kb:.0} KB · 待上传")
                }
            }
            UploadStatus::Ready(_) => format!("{kb:.0} KB"),
            UploadStatus::Failed(_) => crate::i18n::tr(&s.locale, "上传失败，点击重试", "Upload failed, click to retry").to_string(),
        };
        let is_err = matches!(up.status, UploadStatus::Failed(_));
        let retry_lbl = if en {
            format!("Retry upload {}", up.name)
        } else {
            format!("重试上传 {}", up.name)
        };
        let rm_lbl = if en {
            format!("Remove file {}", up.name)
        } else {
            format!("移除文件 {}", up.name)
        };
        let mut chip = row()
            .key(format!("pfile-{i}"))
            .min_w(116.0)
            .max_w(210.0)
            .h(54.0)
            .px(10.0)
            .gap(8.0)
            .radius(10.0)
            .shrink()
            .center_y()
            .fill(d.module_platform)
            .border(0.5, if is_err { d.error } else { d.border_l2 });
        if is_err {
            chip = chip
                .role("button")
                .label(retry_lbl)
                .focusable(true)
                .on_press(move |s: &mut State| s.retry_upload(uid));
        }
        chip = chip
            .child(icon(&icons::PAPERCLIP, 14.0).color(if is_err { d.error } else { d.secondary }))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(up.name.clone()).font(type_xxs12(500.0)).color(d.text).truncate().min_w(0.0))
                    .child(
                        text(status_label)
                            .font(tok::TextStyle {
                                size: 10.5,
                                line_height: 12.0,
                                ..tok::type_::LABEL
                            })
                            .color(if is_err { d.error } else { d.tertiary })
                            .truncate()
                            .min_w(0.0),
                    ),
            )
            .child(
                row()
                    .key(format!("pfile-x-{i}"))
                    .role("button")
                    .label(rm_lbl)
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
    let en = crate::i18n::is_en(&s.locale);
    let hl = s.trigger_highlight.min(cands.len() - 1);
    let mut list = col()
        .key("trigger-menu")
        .w_full()
        .max_w(s.effective_composer_width())
        .max_h(240.0)
        .radius(12.0)
        .fill(d.elevated_fill)
        .border(0.5, d.border_l2)
        .shadow(8.0, 20.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.12 }))
        .px(4.0)
        .py(4.0)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });

    let at_raw = s.at_token.trim_start_matches('@').trim_start_matches('"');
    if !s.at_token.is_empty() && at_raw.contains('/') {
        let cur_dir = if let Some(pos) = at_raw.rfind('/') {
            &at_raw[..=pos]
        } else {
            ""
        };
        if !cur_dir.is_empty() {
            let trimmed = cur_dir.trim_end_matches('/');
            let parent_dir = if let Some(pos) = trimmed.rfind('/') {
                format!("{}/", &trimmed[..pos])
            } else {
                String::new()
            };
            let at_tok_now = s.at_token.clone();
            list = list.child(
                row()
                    .key("at-drill-breadcrumb")
                    .w_full()
                    .h(24.0)
                    .px(8.0)
                    .gap(6.0)
                    .center_y()
                    .child(icon(&icons::FOLDER_OPEN, 12.0).color(d.blue))
                    .child(
                        text(cur_dir.to_string())
                            .font(type_xxs12(500.0))
                            .color(d.secondary)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(
                        row()
                            .key("at-drill-up")
                            .role("button")
                            .label(crate::i18n::tr(&s.locale, "返回上级目录", "Up one folder"))
                            .focusable(true)
                            .h(20.0)
                            .px(6.0)
                            .radius(4.0)
                            .center_y()
                            .hover_fill(d.floating_hover)
                            .child(text("..").font(type_xxs12(500.0)).color(d.blue))
                            .on_press(move |s: &mut State| {
                                let new_mention = if parent_dir.is_empty() {
                                    "@".to_string()
                                } else {
                                    format_mention(&parent_dir, true)
                                };
                                let prefix = replace_at_prefix(&s.input.text, &at_tok_now);
                                let mut edit = TextEdit::default();
                                edit.insert(&format!("{prefix}{new_mention}"));
                                s.input = edit;
                                s.at_token = new_mention;
                                s.at_candidates.clear();
                                s.session_ref_candidates.clear();
                                if let Some(id) = s.selected.clone() {
                                    s.send(Cmd::FileRefs {
                                        session_id: id,
                                        query: parent_dir.clone(),
                                    });
                                }
                            }),
                    ),
            );
        }
    }

    for (idx, c) in cands.iter().enumerate() {
        let active = idx == hl;
        let cand_clone = c.clone();
        let (key, label, left_el, title_txt, right_txt) = match c {
            TriggerCandidate::Command {
                name,
                display_alias,
                desc,
            } => {
                let title_disp = if let Some(alias) = display_alias {
                    format!("/{name}  /{alias}")
                } else {
                    format!("/{name}")
                };
                (
                    format!("cmd-sug-{name}"),
                    if en { format!("Complete /{name}") } else { format!("补全 /{name}") },
                    icon(&icons::CODE, 13.0).color(d.secondary).into(),
                    title_disp,
                    desc.clone(),
                )
            }
            TriggerCandidate::Skill {
                name,
                desc,
                model_invocable,
            } => {
                let tag = if !*model_invocable {
                    crate::i18n::tr(&s.locale, "仅用户 · ", "user-only · ")
                } else {
                    ""
                };
                let kind_lbl = if en { "Skill" } else { "技能" };
                let right = if desc.is_empty() {
                    format!("{tag}{kind_lbl}")
                } else {
                    format!("{tag}{kind_lbl} · {desc}")
                };
                (
                    format!("skill-sug-{name}"),
                    if en { format!("Complete skill /{name}") } else { format!("补全 skill /{name}") },
                    icon(&icons::SKILL, 13.0).color(d.blue).into(),
                    format!("/{name}"),
                    right,
                )
            }
            TriggerCandidate::File { path, is_dir } => (
                format!("at-sug-{idx}"),
                if en { format!("Mention {path}") } else { format!("引用 {path}") },
                icon(
                    if *is_dir { &icons::FOLDER_CLOSE } else { &icons::PAPERCLIP },
                    13.0,
                )
                .color(if *is_dir { d.blue } else { d.secondary })
                .into(),
                format!("@{path}{}", if *is_dir && !path.ends_with('/') { "/" } else { "" }),
                if *is_dir {
                    crate::i18n::tr(&s.locale, "目录", "Folder").to_string()
                } else {
                    crate::i18n::tr(&s.locale, "文件", "File").to_string()
                },
            ),
            TriggerCandidate::Session {
                id,
                title,
                same_workspace,
                is_subagent,
                updated_at,
                cwd,
            } => {
                let mut meta_parts: Vec<String> = Vec::new();
                if *is_subagent {
                    meta_parts.push(crate::i18n::tr(&s.locale, "子智能体", "Subagent").to_string());
                } else if *same_workspace {
                    meta_parts.push(crate::i18n::tr(&s.locale, "当前工作区对话", "Current workspace chat").to_string());
                } else if !cwd.is_empty() {
                    let norm = cwd.replace('\\', "/");
                    let tail = norm.rsplit('/').find(|p| !p.is_empty()).unwrap_or(&norm);
                    meta_parts.push(tail.to_string());
                } else {
                    meta_parts.push(crate::i18n::tr(&s.locale, "会话", "Chat").to_string());
                }
                if *updated_at > 0 {
                    let t = rel_time_compact_in(*updated_at, &s.locale);
                    if !t.is_empty() {
                        meta_parts.push(t);
                    }
                }
                (
                    format!("at-sess-{id}"),
                    if en { format!("Reference chat {title}") } else { format!("引用会话 {title}") },
                    icon(&icons::QUEUE, 13.0).color(d.blue).into(),
                    title.clone(),
                    meta_parts.join(" · "),
                )
            }
        };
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
            .on_press(move |s: &mut State| apply_trigger_candidate(s, &cand_clone, true))
            .into();
        list = list.child(row_btn);
    }

    Some(row().w_full().center().px(16.0).pb(6.0).child(list).into())
}

fn permission_mode_icon(val: &str) -> &'static rune::Icon {
    match val {
        "read-only" => &icons::PERM_READ,
        "workspace-write" => &icons::PERM_WRITE,
        "auto" => &icons::PERM_AUTO,
        "danger-full-access" => &icons::PERM_FULL,
        _ => &icons::PERM_FULL,
    }
}

/// 内置权限名。`auto` 永远走语言包。其余三项只在宿主名是机器值或英文默认名时改写。
pub(crate) fn permission_builtin_label(en: bool, val: &str) -> Option<&'static str> {
    Some(match val {
        "read-only" => {
            if en {
                "Read Only"
            } else {
                "仅可查看"
            }
        }
        "workspace-write" => {
            if en {
                "Workspace Write"
            } else {
                "工作区内修改"
            }
        }
        "danger-full-access" => {
            if en {
                "Full access"
            } else {
                "完全权限"
            }
        }
        "auto" => {
            if en {
                "Auto review"
            } else {
                "自动审查"
            }
        }
        _ => return None,
    })
}

fn permission_english_default(val: &str) -> Option<&'static str> {
    match val {
        "read-only" => Some("Read Only"),
        "workspace-write" => Some("Workspace Write"),
        "danger-full-access" => Some("Full access"),
        _ => None,
    }
}

fn permission_display_name(s: &State, val: &str) -> String {
    let en = crate::i18n::is_en(&s.locale);
    if val == "auto" {
        return permission_builtin_label(en, val).unwrap_or(val).to_string();
    }
    if let Some(cat) = &s.perm_catalog
        && let Some(opt) = cat.options.iter().find(|o| o.value == val)
    {
        let name = opt.name.as_str();
        if let Some(label) = permission_builtin_label(en, val)
            && (name == val || permission_english_default(val) == Some(name))
        {
            return label.to_string();
        }
        if !name.is_empty() {
            return opt.name.clone();
        }
    }
    permission_builtin_label(en, val).unwrap_or(val).to_string()
}

fn permission_items(s: &State) -> Vec<(String, String, Option<String>, bool, bool)> {
    if let Some(cat) = &s.perm_catalog
        && !cat.options.is_empty()
    {
        cat.options
            .iter()
            .map(|o| {
                let is_auto = o.value == "auto";
                let danger = o.value == "danger-full-access" || is_auto;
                let desc = if is_auto && o.description.as_deref().unwrap_or("").is_empty() {
                    Some(
                        crate::i18n::tr(
                            &s.locale,
                            "无沙箱运行；每次原生工具调用和 PTC 内层调用前由同一模型进行实验性审查。",
                            "Runs without sandbox; experimental review by the same model before each native and nested PTC tool call.",
                        )
                        .to_string(),
                    )
                } else {
                    o.description.clone()
                };
                (o.value.clone(), permission_display_name(s, &o.value), desc, danger, is_auto)
            })
            .collect()
    } else {
        vec![
            (
                "read-only".into(),
                crate::i18n::tr(&s.locale, "仅可查看", "Read Only").into(),
                Some(crate::i18n::tr(&s.locale, "只读查看文件与状态", "Read files and status only").into()),
                false,
                false,
            ),
            (
                "workspace-write".into(),
                crate::i18n::tr(&s.locale, "工作区内修改", "Workspace Write").into(),
                Some(crate::i18n::tr(&s.locale, "允许编辑当前工作区内文件", "Allow edits within current workspace").into()),
                false,
                false,
            ),
            (
                "danger-full-access".into(),
                crate::i18n::tr(&s.locale, "完全权限", "Full access").into(),
                Some(crate::i18n::tr(&s.locale, "减少确认步骤，允许跨区修改与外部命令", "Fewer confirmations; allows external writes and commands").into()),
                true,
                false,
            ),
            (
                "auto".into(),
                permission_display_name(s, "auto"),
                Some(
                    crate::i18n::tr(
                        &s.locale,
                        "无沙箱运行；每次原生工具调用和 PTC 内层调用前由同一模型进行实验性审查。",
                        "Runs without sandbox; experimental review by the same model before each native and nested PTC tool call.",
                    )
                    .into(),
                ),
                true,
                true,
            ),
        ]
    }
}

fn select_permission_preset(s: &mut State, val: &str, danger: bool, is_auto: bool) {
    let sid = s.selected.clone().unwrap_or_default();
    if sid.is_empty() {
        if danger {
            s.perm_risk_ack = false;
            s.perm_risk_pending = Some(if is_auto {
                "__default_auto__".to_string()
            } else {
                "__default__".to_string()
            });
        } else {
            s.default_permission = val.to_string();
            crate::save_settings(s);
            let rev = s
                .settings_ui
                .snapshot
                .as_ref()
                .and_then(|sn| sn.namespaces.get("permission"))
                .map(|n| n.revision);
            s.send(Cmd::MutateSettings {
                ns: "permission".into(),
                ops: serde_json::json!([{"op": "set", "path": ["defaultPreset"], "value": val}]),
                expected_revision: rev,
            });
        }
    } else if danger {
        s.perm_risk_ack = false;
        s.perm_risk_pending = Some(format!("/permission {val}"));
    } else {
        s.send(Cmd::RunCommand {
            session_id: sid,
            line: format!("/permission {val}"),
        });
    }
}

fn exp_mark(d: crate::theme::Dsw) -> El {
    text("EXP")
        .font(rune::TextStyle {
            size: 8.0,
            weight: 500.0,
            line_height: 10.0,
            tracking: 0.2,
            ..tok::type_::LABEL
        })
        .color(d.tertiary)
        .into()
}

/// 官方 Menu 行：14px 图标、13/400 主色、右侧 14px 对勾。说明不进菜单。
fn permission_option_row(
    key: String,
    aria: String,
    val: &str,
    label: &str,
    is_auto: bool,
    checked: bool,
    hot: bool,
    dark: bool,
) -> El {
    let d = dsw(dark);
    let mut title = row().gap(4.0).center_y().min_w(0.0).grow(1.0).child(
        text(label.to_string())
            .font(type_xs13(400.0))
            .color(d.text)
            .truncate(),
    );
    if is_auto {
        title = title.child(exp_mark(d));
    }
    row()
        .key(key)
        .role("menuitemradio")
        .label(aria)
        .focusable(true)
        .checked(checked)
        .w_full()
        .min_h(34.0)
        .px(8.0)
        .py(6.0)
        .gap(6.0)
        .radius(12.0)
        .center_y()
        .hover_fill(d.hover)
        .focus_highlight(d.hover)
        .fill(if hot { d.hover } else { Color::TRANSPARENT })
        .child(icon(permission_mode_icon(val), 14.0).color(d.menu_icon))
        .child(title)
        .child(
            el()
                .w(14.0)
                .h(14.0)
                .center()
                .child(icon(&icons::CHECK, 14.0).color(d.text).opacity(if checked { 1.0 } else { 0.0 })),
        )
}

fn permission_chip(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let has_session = s.selected.is_some();
    let locked = s.timeline.subagent_mode.is_some();
    let cur = if has_session {
        s.timeline
            .permission_preset()
            .unwrap_or(&s.default_permission)
            .to_string()
    } else {
        s.default_permission.clone()
    };

    let compact_chip = s.center_width > 0.0 && s.center_width <= 460.0;
    let cur_label = permission_display_name(s, &cur);
    let items = permission_items(s);
    let cur_help = items
        .iter()
        .find(|(val, _, _, _, _)| val == &cur)
        .and_then(|(_, _, desc, _, _)| desc.clone())
        .filter(|ds| !ds.is_empty())
        .unwrap_or_else(|| cur_label.clone());
    let cur_icon_tint = if locked { d.caption } else { d.secondary };
    let mut trigger = row()
        .key("perm-chip-vis")
        .h(28.0)
        .pl(8.0)
        .pr(4.0)
        .gap(4.0)
        .radius(8.0)
        .center_y()
        .shrink()
        .hover_fill(if locked { Color::TRANSPARENT } else { d.hover })
        .fill(if s.perm_menu_open && !locked { d.hover } else { Color::TRANSPARENT })
        .help(cur_help)
        .child(icon(permission_mode_icon(&cur), 14.0).color(cur_icon_tint));
    if !compact_chip {
        trigger = trigger.child(
            text(cur_label.clone())
                .font(type_xs13(500.0))
                .color(if locked { d.caption } else { d.secondary })
                .truncate(),
        );
    }
    if !locked {
        trigger = trigger.child(
            icon(&icons::CHEVRON_DOWN, 12.0)
                .color(d.caption)
                .rotate(if s.perm_menu_open { std::f32::consts::PI } else { 0.0 }),
        );
    }

    let mut menu = col().min_w(144.0);
    for (val, label, _desc, danger, is_auto) in items {
        let on = cur == val;
        let val_c = val.clone();
        let opt_aria = if crate::i18n::is_en(&s.locale) {
            format!("{label} (permission mode)")
        } else {
            format!("{label}（权限模式）")
        };
        menu = menu.child(
            permission_option_row(
                format!("perm-opt-{val}"),
                opt_aria,
                &val,
                &label,
                is_auto,
                on,
                false,
                s.dark,
            )
            .on_press(move |s: &mut State| {
                s.perm_menu_open = false;
                if on {
                    return;
                }
                select_permission_preset(s, &val_c, danger, is_auto);
            }),
        );
    }

    Popover::new("perm-menu-pop")
        .label(crate::i18n::tr(&s.locale, "访问模式", "Access mode"))
        .trigger(trigger)
        .open(s.perm_menu_open && !locked)
        .placement(Placement::TopStart)
        .gutter(4.0)
        .padding(4.0)
        .child(
            col()
                .min_w(144.0)
                .max_h(320.0)
                .shrink()
                .min_h(0.0)
                .child(rune_kit::popover::fit_scroll(menu)),
        )
        .on_close(|s: &mut State| s.perm_menu_open = false)
        .build(&kit, layers)
        .role("button")
        .label(if crate::i18n::is_en(&s.locale) {
            format!("Access mode, current: {cur_label}")
        } else {
            format!("访问模式，当前：{cur_label}")
        })
        .focusable(!locked)
        .focus_ring_radius(8.0)
        .shrink()
        .on_press(move |s: &mut State| {
            if locked {
                return;
            }
            let next = !s.perm_menu_open;
            close_all_popovers(s);
            s.perm_menu_open = next;
        })
        .into()
}

/// 按官方 formatTokensPerSecond 对齐：>= 10 取整数，< 10 保留至多一位小数。
fn format_tps(tps: f64) -> String {
    let clamped = tps.max(0.0);
    if clamped >= 10.0 {
        format!("{}", clamped.round() as u64)
    } else {
        let v = (clamped * 10.0).round() / 10.0;
        if (v.fract()).abs() < 1e-6 {
            format!("{}", v as u64)
        } else {
            format!("{v:.1}")
        }
    }
}

/// 整千分位格式化精确 token 数（如 6,412,340）。
fn format_exact_tokens(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// 对齐官方 formatCacheHitPercent：未满 100% 时不四舍五入进位成 100%。
fn format_cache_hit_pct(cache_read: u64, prompt_tokens: u64) -> Option<String> {
    if prompt_tokens == 0 {
        return None;
    }
    let missed = prompt_tokens.saturating_sub(cache_read);
    if missed == 0 {
        return Some("100".to_string());
    }
    let pct = (cache_read as f64 / prompt_tokens as f64) * 100.0;
    let rounded = pct.round() as u64;
    if rounded < 100 {
        return Some(format!("{rounded}"));
    }
    for decimals in 1usize..=4 {
        let scale = 10f64.powi(decimals as i32);
        let scaled = (pct * scale).round() / scale;
        if scaled < 100.0 {
            return Some(format!("{scaled:.decimals$}"));
        }
    }
    Some("99.9999".to_string())
}

fn format_duration_compact(ms: u64, en: bool) -> String {
    let s = ms as f64 / 1000.0;
    if s < 60.0 {
        let v = (s * 10.0).round() / 10.0;
        let num = if (v.fract()).abs() < 1e-6 {
            format!("{}", v as u64)
        } else {
            format!("{v:.1}")
        };
        if en { format!("{num}s") } else { format!("{num}秒") }
    } else {
        let whole = s.round() as u64;
        let m = whole / 60;
        let rem = whole % 60;
        if en { format!("{m}m{rem}s") } else { format!("{m}分{rem}秒") }
    }
}

fn stats_footer(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let narrow = s.center_width > 0.0 && s.center_width <= 480.0;

    let (ui, out, cr, cw, reas) = s.timeline.token_usage_detailed();
    let billed_in = ui + cr + cw;
    let has_tokens = billed_in > 0 || out > 0;
    let steps = s.timeline.step_count.max(s.timeline.turn_step_counts().1 as u64);
    let turns = s.timeline.turn_count.max(s.timeline.turn_step_counts().0 as u64);
    let hit_pct = format_cache_hit_pct(cr, billed_in);
    let tps_opt = if s.timeline.decode_ms > 0 && s.timeline.decode_tokens > 0 {
        Some(s.timeline.decode_tokens as f64 / (s.timeline.decode_ms as f64 / 1000.0))
    } else {
        s.timeline.tok_rate()
    };

    let mut pills = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .gap(if narrow { 6.0 } else { 10.0 })
        .center_y()
        .center();

    if s.performance_usage == "compact" {
        if let Some(tps) = tps_opt {
            let tps_str = format_tps(tps);
            pills = pills.child(
                row()
                    .key("stats-compact-speed")
                    .h(22.0)
                    .px(6.0)
                    .gap(4.0)
                    .center_y()
                    .shrink()
                    .min_w(0.0)
                    .child(icon(&icons::GAUGE, 12.0).color(d.tertiary))
                    .child(
                        text(format!("{tps_str} tok/s"))
                            .font(type_xxs12(400.0))
                            .color(d.tertiary)
                            .truncate()
                            .min_w(0.0),
                    ),
            );
        }
        if let Some(pct) = &hit_pct
            && has_tokens
        {
            let cache_txt = if crate::i18n::is_en(&s.locale) {
                format!("Cache hit {pct}%")
            } else {
                format!("缓存命中 {pct}%")
            };
            pills = pills.child(
                row()
                    .key("stats-compact-cache")
                    .h(22.0)
                    .px(6.0)
                    .gap(4.0)
                    .center_y()
                    .shrink()
                    .min_w(0.0)
                    .child(icon(&icons::DATABASE, 12.0).color(d.tertiary))
                    .child(
                        text(cache_txt)
                            .font(type_xxs12(400.0))
                            .color(d.tertiary)
                            .truncate()
                            .min_w(0.0),
                    ),
            );
        }
    } else {
        let en = crate::i18n::is_en(&s.locale);
        if steps > 0 {
            let counts = if en {
                format!("{turns} turns {steps} steps")
            } else {
                format!("{turns} 轮 {steps} 步")
            };
            let mut summary = counts.clone();
            let speed_str = tps_opt.map(|tps| format!("{} tok/s", format_tps(tps)));
            if let Some(sp) = &speed_str {
                summary.push_str(&format!(" · {sp}"));
            }
            let open = s.stats_popover == Some(StatsPopover::Time);
            let trigger = row()
                .key("stats-time-vis")
                .h(22.0)
                .px(6.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .max_w(if narrow { 185.0 } else { 320.0 })
                .shrink()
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
                let ms = s.timeline.ttft_ms / s.timeline.ttft_steps;
                if ms >= 1000 {
                    format_duration_compact(ms, en)
                } else if en {
                    format!("{ms}ms")
                } else {
                    format!("{ms}毫秒")
                }
            } else {
                "—".to_string()
            };
            let mut panel = col()
                .w(244.0)
                .px(10.0)
                .py(8.0)
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(icon(&icons::GAUGE, 12.0).color(d.secondary))
                        .child(
                            text(crate::i18n::tr(&s.locale, "会话统计", "Session stats"))
                                .font(type_xxs12(600.0))
                                .color(d.text),
                        )
                        .child(spacer())
                        .child(text(counts).font(type_xxs12(400.0)).color(d.tertiary)),
                )
                .child(el().w_full().h(0.5).fill(d.border_l1));
            if s.timeline.llm_ms > 0 {
                panel = panel.child(stat_kv(
                    crate::i18n::tr(&s.locale, "模型用时", "Model time"),
                    &format_duration_compact(s.timeline.llm_ms, en),
                    d,
                ));
            }
            if s.timeline.tool_ms > 0 {
                panel = panel.child(stat_kv(
                    crate::i18n::tr(&s.locale, "工具调用用时", "Tool time"),
                    &format_duration_compact(s.timeline.tool_ms, en),
                    d,
                ));
            }
            if s.timeline.ttft_steps > 0 {
                panel = panel.child(stat_kv(
                    crate::i18n::tr(&s.locale, "首 token 平均（TTFT）", "Avg TTFT"),
                    &avg_ttft,
                    d,
                ));
            }
            if let Some(sp) = &speed_str {
                panel = panel.child(stat_kv(
                    crate::i18n::tr(&s.locale, "输出速度（TPS）", "Output speed (TPS)"),
                    sp,
                    d,
                ));
            }

            pills = pills.child(
                Popover::new("stats-time-pop")
                    .label(crate::i18n::tr(&s.locale, "会话统计", "Session stats"))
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
                    .min_w(0.0)
                    .on_press(|s: &mut State| {
                        let next = s.stats_popover != Some(StatsPopover::Time);
                        close_all_popovers(s);
                        s.stats_popover = next.then_some(StatsPopover::Time);
                    }),
            );
        }

        if has_tokens {
            let total_exact = billed_in + out;
            let total_tok = fmt_tokens(total_exact);
            let pill_txt = match &hit_pct {
                Some(pct) => {
                    if en {
                        format!("{total_tok} tok · Cache {pct}%")
                    } else {
                        format!("{total_tok} tok · 缓存命中 {pct}%")
                    }
                }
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
                .max_w(if narrow { 175.0 } else { 320.0 })
                .shrink()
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
                .w(244.0)
                .px(10.0)
                .py(8.0)
                .gap(5.0)
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(icon(&icons::DATABASE, 12.0).color(d.secondary))
                        .child(
                            text(crate::i18n::tr(&s.locale, "Token 用量", "Token usage"))
                                .font(type_xxs12(600.0))
                                .color(d.text),
                        )
                        .child(spacer())
                        .child(
                            text(format!("{} tok", format_exact_tokens(total_exact)))
                                .font(type_xxs12(400.0))
                                .color(d.tertiary),
                        ),
                )
                .child(el().w_full().h(0.5).fill(d.border_l1));
            if let Some(pct) = &hit_pct {
                panel = panel.child(stat_kv(
                    crate::i18n::tr(&s.locale, "缓存命中", "Cache hit"),
                    &format!("{pct}%"),
                    d,
                ));
            }
            panel = panel
                .child(stat_kv(
                    crate::i18n::tr(&s.locale, "输入", "Input"),
                    &format_exact_tokens(ui),
                    d,
                ))
                .child(stat_kv(
                    crate::i18n::tr(&s.locale, "缓存读取", "Cache read"),
                    &format_exact_tokens(cr),
                    d,
                ));
            if cw > 0 {
                panel = panel.child(stat_kv(
                    crate::i18n::tr(&s.locale, "缓存写入", "Cache write"),
                    &format_exact_tokens(cw),
                    d,
                ));
            }
            panel = panel.child(stat_kv(
                crate::i18n::tr(&s.locale, "输出", "Output"),
                &format_exact_tokens(out),
                d,
            ));
            if reas > 0 {
                panel = panel.child(stat_kv(
                    crate::i18n::tr(&s.locale, "含思考 tokens", "Reasoning tokens"),
                    &format_exact_tokens(reas),
                    d,
                ));
            }

            pills = pills.child(
                Popover::new("stats-usage-pop")
                    .label(crate::i18n::tr(&s.locale, "Token 用量", "Token usage"))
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
                    .min_w(0.0)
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
            .shrink()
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
                    .child(text(crate::i18n::tr(&s.locale, "上下文已用", "Context used")).font(type_xxs12(400.0)).color(d.tertiary))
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
                .child(context_row(crate::i18n::tr(&s.locale, "系统提示词", "System prompt"), sys_c, &fmt_tokens(bd.system_tokens), d))
                .child(context_row(crate::i18n::tr(&s.locale, "工具定义", "Tool definitions"), tool_c, &fmt_tokens(bd.tools_tokens), d))
                .child(context_row(crate::i18n::tr(&s.locale, "对话消息", "Messages"), msg_c, &fmt_tokens(bd.message_tokens), d));
        }

        pills = pills.child(
            Popover::new("stats-context-pop")
                .label(crate::i18n::tr(&s.locale, "上下文详情", "Context details"))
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
                .label(if crate::i18n::is_en(&s.locale) {
                    format!("Context used {pct}%")
                } else {
                    format!("上下文已用 {pct}%")
                })
                .focusable(true)
                .focus_ring_radius(5.0)
                .shrink()
                .on_press(|s: &mut State| {
                    let next = s.stats_popover != Some(StatsPopover::Context);
                    close_all_popovers(s);
                    s.stats_popover = next.then_some(StatsPopover::Context);
                }),
        );
    }

    if let Some(q) = &s.meter_quota {
        let en = crate::i18n::is_en(&s.locale);
        let title_str = if !q.provider_label.is_empty() {
            q.provider_label.clone()
        } else if !q.family.is_empty() {
            q.family.clone()
        } else {
            q.provider.clone()
        };
        let open = s.stats_popover == Some(StatsPopover::MeterQuota);
        let pct_wins: Vec<&net::MeterQuotaWindowDto> =
            q.windows.iter().filter(|w| w.percent.is_some()).collect();
        let txt_wins: Vec<&net::MeterQuotaWindowDto> =
            q.windows.iter().filter(|w| w.percent.is_none() && w.text.as_deref().is_some_and(|t| !t.is_empty())).collect();
        let primary = meter_primary_remaining(q);
        let primary_rem = primary.as_ref().map(|(r, _)| *r);

        let mut panel = col()
            .w(268.0)
            .px(12.0)
            .py(10.0)
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(
                        text(if title_str.is_empty() {
                            if en { "Quota".into() } else { "额度限制".into() }
                        } else {
                            title_str.clone()
                        })
                        .font(type_xxs12(600.0))
                        .color(d.text),
                    )
                    .child(text(if en { "Usage limits" } else { "额度限制" }).font(type_t11(400.0)).color(d.tertiary))
                    .child(spacer())
                    .child(if let Some(rem) = primary_rem {
                        text(if en { format!("{rem}% left") } else { format!("剩余 {rem}%") })
                            .font(type_t11(500.0))
                            .color(if rem <= 10 { d.error } else if rem <= 30 { d.warn_label } else { d.secondary })
                            .into()
                    } else {
                        el().into()
                    }),
            );

        if q.status == "no-credential" {
            let note = q.message.clone().unwrap_or_else(|| {
                if en { "No console cookie yet".into() } else { "尚未绑定控制台凭据".into() }
            });
            panel = panel.child(text(note).font(type_xxs12(400.0)).color(d.secondary).wrap());
            if q.setup_family.is_some() {
                panel = panel.child(
                    row()
                        .key("meter-open-bind-settings")
                        .role("button")
                        .label(if en { "Bind" } else { "去绑定" })
                        .focusable(true)
                        .h(26.0)
                        .px(10.0)
                        .radius(6.0)
                        .center()
                        .fill(d.brand_primary)
                        .hover_fill(d.brand_primary_hover)
                        .child(text(if en { "Open quota settings" } else { "打开额度徽章设置" }).font(type_t11(500.0)).color(d.inverted_fg))
                        .on_press(|s: &mut State| {
                            close_all_popovers(s);
                            s.settings_ui.plugin_sub_tab = "quota-meter".into();
                            s.open_settings("内置插件");
                        }),
                );
            }
        } else if q.status == "error" {
            let msg = q.message.clone().unwrap_or_else(|| {
                if en { "Quota query failed".into() } else { "额度查询失败".into() }
            });
            panel = panel.child(text(msg).font(type_xxs12(400.0)).color(d.error).wrap());
        } else if q.status == "loading" {
            panel = panel.child(text(if en { "Loading…" } else { "正在加载…" }).font(type_xxs12(400.0)).color(d.tertiary));
        } else if pct_wins.is_empty() && txt_wins.is_empty() {
            panel = panel.child(text(if en { "This plan reports no usage windows." } else { "该套餐未上报用量窗口。" }).font(type_xxs12(400.0)).color(d.tertiary).wrap());
        } else {
            if pct_wins.len() == 1 {
                let win = pct_wins[0];
                let rem = (100.0 - win.percent.unwrap_or(0.0)).clamp(0.0, 100.0) as f32;
                let fill_col = if rem <= 10.0 { d.error } else if rem <= 30.0 { d.warn_label } else { d.blue };
                panel = panel.child(
                    el().w_full()
                        .h(4.0)
                        .radius(2.0)
                        .fill(d.border_l2)
                        .child(el().w(244.0 * (rem / 100.0)).h(4.0).radius(2.0).fill(fill_col)),
                );
                if let Some(ra) = &win.resets_at {
                    let rl = format_meter_reset(ra, en);
                    if !rl.is_empty() {
                        panel = panel.child(text(rl).font(type_t11(400.0)).color(d.tertiary));
                    }
                }
            } else {
                for w in &pct_wins {
                    let w_lbl = meter_window_label(&w.key, en);
                    let rem = (100.0 - w.percent.unwrap_or(0.0)).clamp(0.0, 100.0);
                    let rem_u = rem.round() as u8;
                    let fill_col = if rem_u <= 10 { d.error } else if rem_u <= 30 { d.warn_label } else { d.blue };
                    let rl = w.resets_at.as_deref().map(|r| format_meter_reset(r, en)).unwrap_or_default();
                    panel = panel.child(
                        col()
                            .w_full()
                            .gap(3.0)
                            .child(
                                row()
                                    .w_full()
                                    .gap(4.0)
                                    .center_y()
                                    .child(text(w_lbl).font(type_t11(500.0)).color(d.secondary))
                                    .child(text(&w.key).font(type_t11(400.0)).color(d.caption))
                                    .child(spacer())
                                    .child(if rl.is_empty() { el() } else { text(rl).font(type_t11(400.0)).color(d.caption).into() })
                                    .child(text(format!("{rem_u}%")).font(type_t11(500.0)).color(if rem_u <= 10 { d.error } else if rem_u <= 30 { d.warn_label } else { d.text })),
                            )
                            .child(
                                el().w_full()
                                    .h(3.0)
                                    .radius(1.5)
                                    .fill(d.border_l2)
                                    .child(el().w(244.0 * (rem as f32 / 100.0)).h(3.0).radius(1.5).fill(fill_col)),
                            ),
                    );
                }
            }
            for w in &txt_wins {
                let w_lbl = meter_window_label(&w.key, en);
                panel = panel.child(stat_kv(&w_lbl, w.text.as_deref().unwrap_or(""), d));
            }
        }

        let updated_str = q
            .fetched_at
            .map(|ms| format_meter_fetched_time(ms, en))
            .unwrap_or_else(|| if en { "Live".into() } else { "实时".into() });
        panel = panel.child(
            row()
                .w_full()
                .pt(4.0)
                .border_sides([0.5, 0.0, 0.0, 0.0], d.border_l1)
                .center_y()
                .child(text(updated_str).font(type_t11(400.0)).color(d.caption))
                .child(spacer())
                .child(
                    row()
                        .key("stats-meter-refresh")
                        .role("button")
                        .label(if en { "Refresh" } else { "刷新" })
                        .focusable(true)
                        .px(6.0)
                        .h(20.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(text(if en { "Refresh" } else { "刷新" }).font(type_t11(500.0)).color(d.blue))
                        .on_press(|s: &mut State| {
                            s.refresh_meter_quota(true);
                        }),
                ),
        );

        let bal_text = txt_wins
            .iter()
            .find(|w| w.key == "balance")
            .or_else(|| txt_wins.first())
            .and_then(|w| w.text.as_deref())
            .unwrap_or("")
            .to_string();

        let (lbl_txt, ring_pct, ring_tone, val_color) = if q.status == "no-credential" {
            let label = if q.setup_family.is_some() {
                if q.login_window.as_deref() == Some("opened") {
                    if en { "Waiting…".into() } else { "登录中…".into() }
                } else if en {
                    "Bind".into()
                } else {
                    "绑定".into()
                }
            } else if en {
                "Disconnected".into()
            } else {
                "未连接".into()
            };
            (label, Some(0), 0u8, d.tertiary)
        } else if q.status == "error" {
            ("!".to_string(), Some(0), 2u8, d.error)
        } else if q.status == "loading" {
            ("…".to_string(), Some(0), 0u8, d.tertiary)
        } else if let Some((rem, _)) = primary {
            let (tone, col) = if rem <= 10 {
                (2u8, d.error)
            } else if rem <= 30 {
                (1u8, d.warn_label)
            } else {
                (0u8, d.tertiary)
            };
            (format!("{rem}%"), Some(rem), tone, col)
        } else {
            (bal_text, None, 0u8, d.tertiary)
        };

        if !lbl_txt.is_empty() {
            let mut trig = row()
                .key("stats-meter-vis")
                .h(22.0)
                .px(6.0)
                .gap(5.0)
                .radius(5.0)
                .center_y()
                .shrink()
                .hover_fill(d.hover)
                .fill(if open { d.hover } else { Color::TRANSPARENT });
            if let Some(rem) = ring_pct {
                let ring = icons::quota_ring(rem, s.dark, ring_tone);
                trig = trig.child(el().w(14.0).h(14.0).pixels(&ring));
            }
            trig = trig.child(text(lbl_txt.clone()).font(type_xxs12(400.0)).color(val_color));

            pills = pills.child(
                Popover::new("stats-meter-pop")
                    .label(crate::i18n::tr(&s.locale, "模型额度", "Model quota"))
                    .trigger(trig)
                    .open(open)
                    .placement(Placement::TopEnd)
                    .gutter(8.0)
                    .padding(4.0)
                    .child(panel)
                    .on_close(|s: &mut State| {
                        if s.stats_popover == Some(StatsPopover::MeterQuota) {
                            s.stats_popover = None;
                        }
                    })
                    .build(&kit, layers)
                    .role("button")
                    .label(lbl_txt)
                    .focusable(true)
                    .focus_ring_radius(5.0)
                    .shrink()
                    .on_press(|s: &mut State| {
                        let next = s.stats_popover != Some(StatsPopover::MeterQuota);
                        close_all_popovers(s);
                        s.stats_popover = next.then_some(StatsPopover::MeterQuota);
                    }),
            );
        }
    }

    row()
        .w_full()
        .max_w(s.effective_composer_width())
        .min_h(24.0)
        .px(4.0)
        .pt(4.0)
        .center()
        .min_w(0.0)
        .child(pills)
        .into()
}

pub(crate) fn meter_period_minutes(key: &str) -> u64 {
    let text = key.trim().to_ascii_lowercase();
    match text.as_str() {
        "minute" => return 1,
        "hour" => return 60,
        "day" => return 1440,
        "week" => return 10_080,
        "month" => return 43_200,
        "year" => return 525_600,
        _ => {}
    }
    let Some(unit) = text.chars().last() else {
        return u64::MAX;
    };
    let mult = match unit {
        'm' => 1,
        'h' => 60,
        'd' => 1440,
        'w' => 10_080,
        'y' => 525_600,
        _ => return u64::MAX,
    };
    let num: u64 = text[..text.len() - 1].trim().parse().ok().unwrap_or(0);
    if num == 0 { u64::MAX } else { num.saturating_mul(mult) }
}

pub(crate) fn meter_window_label(key: &str, en: bool) -> String {
    match key.trim().to_ascii_lowercase().as_str() {
        "5h" => if en { "5h window".into() } else { "5 小时窗口".into() },
        "1h" => if en { "1h window".into() } else { "1 小时窗口".into() },
        "1d" | "today" => if en { "Daily".into() } else { "今日".into() },
        "7d" | "week" => if en { "7d window".into() } else { "7 天窗口".into() },
        "30d" | "month" => if en { "30d window".into() } else { "30 天窗口".into() },
        "1y" => if en { "Annual".into() } else { "年度".into() },
        "balance" => if en { "Balance".into() } else { "余额".into() },
        "bonus" => if en { "Bonus".into() } else { "赠金".into() },
        "plan" => if en { "Plan".into() } else { "套餐".into() },
        "quota" => if en { "Quota".into() } else { "额度".into() },
        "used" => if en { "Used".into() } else { "已用".into() },
        other if !other.is_empty() => other.to_string(),
        _ => if en { "Quota".into() } else { "额度".into() },
    }
}

pub(crate) fn meter_primary_remaining(q: &net::MeterQuotaDto) -> Option<(u8, String)> {
    let best = q
        .windows
        .iter()
        .filter_map(|w| w.percent.map(|p| (w, p)))
        .min_by_key(|(w, _)| meter_period_minutes(&w.key));
    if let Some((win, used_pct)) = best {
        let rem = (100.0 - used_pct).clamp(0.0, 100.0).round() as u8;
        return Some((rem, win.key.clone()));
    }
    None
}

fn format_meter_fetched_time(ms: u64, en: bool) -> String {
    let secs = (ms / 1000) as i64;
    if let Ok(dt) = time::OffsetDateTime::from_unix_timestamp(secs) {
        let local = time::UtcOffset::current_local_offset()
            .map(|o| dt.to_offset(o))
            .unwrap_or(dt);
        if en {
            format!("updated {:02}:{:02}", local.hour(), local.minute())
        } else {
            format!("更新于 {:02}:{:02}", local.hour(), local.minute())
        }
    } else if en {
        "updated".into()
    } else {
        "已更新".into()
    }
}

fn parse_iso8601_utc(iso: &str) -> Option<time::OffsetDateTime> {
    let s = iso.trim();
    let (date_s, rest) = s.split_once('T')?;
    let mut dp = date_s.split('-');
    let year: i32 = dp.next()?.parse().ok()?;
    let month_num: u8 = dp.next()?.parse().ok()?;
    let day: u8 = dp.next()?.parse().ok()?;
    let month = time::Month::try_from(month_num).ok()?;
    let date = time::Date::from_calendar_date(year, month, day).ok()?;

    let (time_part, off) = if let Some(t) = rest.strip_suffix('Z') {
        (t, time::UtcOffset::UTC)
    } else if let Some((t, o)) = rest.rsplit_once('+') {
        let mut op = o.split(':');
        let oh: i8 = op.next()?.parse().ok()?;
        let om: i8 = op.next().unwrap_or("0").parse().ok()?;
        (t, time::UtcOffset::from_hms(oh, om, 0).ok()?)
    } else if let Some((t, o)) = rest.rsplit_once('-') {
        let mut op = o.split(':');
        let oh: i8 = op.next()?.parse().ok()?;
        let om: i8 = op.next().unwrap_or("0").parse().ok()?;
        (t, time::UtcOffset::from_hms(-oh, -om, 0).ok()?)
    } else {
        (rest, time::UtcOffset::UTC)
    };
    let time_hms = time_part.split('.').next().unwrap_or(time_part);
    let mut tp = time_hms.split(':');
    let hour: u8 = tp.next()?.parse().ok()?;
    let min: u8 = tp.next()?.parse().ok()?;
    let sec: u8 = tp.next().unwrap_or("0").parse().ok()?;
    let tm = time::Time::from_hms(hour, min, sec).ok()?;
    Some(time::PrimitiveDateTime::new(date, tm).assume_offset(off))
}

fn format_meter_reset(iso: &str, en: bool) -> String {
    if let Some(dt) = parse_iso8601_utc(iso) {
        let now = time::OffsetDateTime::now_utc();
        let diff_secs = (dt - now).whole_seconds();
        if diff_secs <= 0 {
            return if en { "resets soon".into() } else { "即将重置".into() };
        }
        if diff_secs < 86_400 {
            let h = diff_secs / 3600;
            let m = (diff_secs % 3600) / 60;
            let dur = if h > 0 { format!("{h}h{m:02}m") } else { format!("{m}m") };
            return if en { format!("resets in {dur}") } else { format!("{dur}后重置") };
        }
        let local = time::UtcOffset::current_local_offset()
            .map(|o| dt.to_offset(o))
            .unwrap_or(dt);
        let stamp = format!("{:02}-{:02} {:02}:{:02}", local.month() as u8, local.day(), local.hour(), local.minute());
        return if en { format!("resets {stamp}") } else { format!("重置 {stamp}") };
    }
    iso.split('T').next().unwrap_or(iso).to_string()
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

fn apply_cmd_popup_model(
    s: &mut State,
    provider: &str,
    model: &str,
    effort: Option<String>,
) {
    if let Some(session_id) = s.selected.clone() {
        s.send(Cmd::SelectModel {
            session_id,
            provider: provider.to_string(),
            model: model.to_string(),
            effort,
        });
    }
    if normalize_slash_command(&s.input.text).is_some_and(|(c, _)| c == "model") {
        s.input.clear();
        s.slash_dismissed_text = None;
    }
    s.cmd_popup = None;
}

fn apply_cmd_popup_permission(s: &mut State, val: &str, danger: bool, is_auto: bool) {
    s.cmd_popup = None;
    if normalize_slash_command(&s.input.text).is_some_and(|(c, _)| c == "permission") {
        s.input.clear();
        s.slash_dismissed_text = None;
    }
    select_permission_preset(s, val, danger, is_auto);
}

fn cmd_popup_panel(s: &State) -> Option<El> {
    let pop = s.cmd_popup.as_ref()?;
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let q = pop.search.text.trim().to_lowercase();

    let (title_lbl, placeholder_lbl) = match pop.kind {
        CmdPopupKind::Model => (
            crate::i18n::tr(&s.locale, "选择模型", "Select model"),
            crate::i18n::tr(&s.locale, "搜索模型…", "Search models…"),
        ),
        CmdPopupKind::Permission => (
            crate::i18n::tr(&s.locale, "切换权限模式", "Switch permission mode"),
            crate::i18n::tr(&s.locale, "筛选权限模式…", "Filter permission modes…"),
        ),
    };

    #[derive(Clone)]
    enum PopupAction {
        Model {
            provider: String,
            model: String,
            effort: Option<String>,
            display: String,
            group: String,
            checked: bool,
        },
        Permission {
            val: String,
            label: String,
            danger: bool,
            is_auto: bool,
            checked: bool,
        },
    }

    let mut actions: Vec<PopupAction> = Vec::new();
    match pop.kind {
        CmdPopupKind::Model => {
            if let Some(cat) = &s.catalog {
                let current_spec = s
                    .timeline
                    .model_spec
                    .as_deref()
                    .or(cat.default_spec.as_deref())
                    .unwrap_or("");
                let mut ordered_groups: Vec<(usize, &net::CatalogGroup)> =
                    cat.groups.iter().enumerate().collect();
                ordered_groups.sort_by_key(|(idx, g)| match g.id.as_str() {
                    "deepseek-account" => (0u8, *idx),
                    "deepseek-official" => (1u8, *idx),
                    _ => (2u8, *idx),
                });
                for (_, g) in ordered_groups {
                    let g_label = if g.id == "deepseek-account" {
                        crate::i18n::tr(&s.locale, "DeepSeek 账号", "DeepSeek Account").to_string()
                    } else if !g.name.is_empty() {
                        g.name.clone()
                    } else {
                        g.id.clone()
                    };
                    for m in &g.models {
                        let mname = if m.name.is_empty() { m.id.clone() } else { m.name.clone() };
                        if !q.is_empty()
                            && !mname.to_lowercase().contains(&q)
                            && !m.id.to_lowercase().contains(&q)
                            && !g.id.to_lowercase().contains(&q)
                            && !g_label.to_lowercase().contains(&q)
                        {
                            continue;
                        }
                        let checked = current_spec == format!("{}/{}", g.id, m.id);
                        actions.push(PopupAction::Model {
                            provider: g.id.clone(),
                            model: m.id.clone(),
                            effort: m.default_effort.clone(),
                            display: mname,
                            group: g_label.clone(),
                            checked,
                        });
                    }
                }
            }
        }
        CmdPopupKind::Permission => {
            let cur = if s.selected.is_some() {
                s.timeline
                    .permission_preset()
                    .unwrap_or(&s.default_permission)
                    .to_string()
            } else {
                s.default_permission.clone()
            };
            for (val, label, desc, danger, is_auto) in permission_items(s) {
                if !q.is_empty()
                    && !val.to_lowercase().contains(&q)
                    && !label.to_lowercase().contains(&q)
                    && !desc.as_deref().unwrap_or("").to_lowercase().contains(&q)
                {
                    continue;
                }
                actions.push(PopupAction::Permission {
                    checked: cur == val,
                    val,
                    label,
                    danger,
                    is_auto,
                });
            }
        }
    }

    let count = actions.len();
    let hl = if count == 0 { 0 } else { pop.highlight.min(count - 1) };
    let key_actions = actions.clone();

    let mut panel = col()
        .key("cmd-popup")
        .w_full()
        .max_w(s.effective_composer_width())
        .max_h(280.0)
        .radius(12.0)
        .fill(d.elevated_fill)
        .border(0.5, d.border_l2)
        .shadow(8.0, 20.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.12 }))
        .px(6.0)
        .py(6.0)
        .gap(4.0)
        .child(
            row()
                .w_full()
                .px(6.0)
                .center_y()
                .child(text(title_lbl).font(type_t11(500.0)).color(d.secondary))
                .child(spacer())
                .child(
                    row()
                        .key("cmd-popup-close")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "关闭", "Close"))
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .radius(5.0)
                        .center()
                        .hover_fill(d.floating_hover)
                        .child(icon(&icons::CLOSE, 11.0).color(d.tertiary))
                        .on_press(|s: &mut State| s.cmd_popup = None),
                ),
        )
        .child(
            row()
                .w_full()
                .h(30.0)
                .px(8.0)
                .gap(6.0)
                .radius(8.0)
                .fill(d.module_platform)
                .center_y()
                .child(icon(&icons::SEARCH, 13.0).color(d.tertiary))
                .child(
                    text_input(&pop.search, type_xs13(400.0))
                        .key("cmd-popup-search")
                        .label(title_lbl)
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .color(d.text)
                        .placeholder(placeholder_lbl, d.caption)
                        .on_edit(|s: &mut State| {
                            s.cmd_popup
                                .as_mut()
                                .map(|p| &mut p.search)
                                .unwrap_or(&mut s.model_search_edit)
                        })
                        .on_input_change(|s: &mut State, _tx| {
                            if let Some(p) = &mut s.cmd_popup {
                                p.highlight = 0;
                            }
                        })
                        .on_input_key(move |s: &mut State, ev: &rune::KeyEvent, _tx| {
                            match ev.key {
                                rune::Key::Escape => {
                                    s.cmd_popup = None;
                                    true
                                }
                                rune::Key::Up if !key_actions.is_empty() => {
                                    if let Some(p) = &mut s.cmd_popup {
                                        if p.highlight > 0 {
                                            p.highlight -= 1;
                                        } else {
                                            p.highlight = key_actions.len() - 1;
                                        }
                                    }
                                    true
                                }
                                rune::Key::Down if !key_actions.is_empty() => {
                                    if let Some(p) = &mut s.cmd_popup {
                                        p.highlight = (p.highlight + 1) % key_actions.len();
                                    }
                                    true
                                }
                                rune::Key::Enter if !ev.mods.ctrl && !ev.mods.cmd && !key_actions.is_empty() => {
                                    let idx = s
                                        .cmd_popup
                                        .as_ref()
                                        .map_or(0, |p| p.highlight.min(key_actions.len() - 1));
                                    match &key_actions[idx] {
                                        PopupAction::Model {
                                            provider,
                                            model,
                                            effort,
                                            ..
                                        } => {
                                            apply_cmd_popup_model(s, provider, model, effort.clone());
                                        }
                                        PopupAction::Permission {
                                            val,
                                            danger,
                                            is_auto,
                                            ..
                                        } => {
                                            apply_cmd_popup_permission(s, val, *danger, *is_auto);
                                        }
                                    }
                                    true
                                }
                                _ => false,
                            }
                        }),
                ),
        );

    let mut list = col()
        .w_full()
        .min_h(0.0)
        .max_h(196.0)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });
    if actions.is_empty() {
        list = list.child(
            row().px(8.0).py(10.0).child(
                text(crate::i18n::tr(&s.locale, "无匹配项", "No matches"))
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            ),
        );
    } else {
        for (idx, act) in actions.into_iter().enumerate() {
            let active = idx == hl;
            match act {
                PopupAction::Model {
                    provider,
                    model,
                    effort,
                    display,
                    group,
                    checked,
                } => {
                    let aria = if en {
                        format!("Select model {display}")
                    } else {
                        format!("选择模型 {display}")
                    };
                    let mut r = row()
                        .key(format!("cmd-pop-model-{idx}"))
                        .role("button")
                        .label(aria)
                        .focusable(true)
                        .w_full()
                        .h(30.0)
                        .px(8.0)
                        .gap(8.0)
                        .radius(7.0)
                        .center_y()
                        .hover_fill(d.floating_hover)
                        .fill(if active { d.floating_hover } else { Color::TRANSPARENT })
                        .child(icon(&icons::SPARKLE, 13.0).color(if checked { d.blue } else { d.secondary }))
                        .child(text(display).font(type_xs13(500.0)).color(d.text).truncate())
                        .child(text(group).font(type_xxs12(400.0)).color(d.tertiary).truncate().grow(1.0).min_w(0.0));
                    if checked {
                        r = r.child(icon(&icons::CHECK, 13.0).color(d.blue));
                    }
                    list = list.child(r.on_press(move |s: &mut State| {
                        apply_cmd_popup_model(s, &provider, &model, effort.clone());
                    }));
                }
                PopupAction::Permission {
                    val,
                    label,
                    danger,
                    is_auto,
                    checked,
                } => {
                    let aria = if en {
                        format!("{label} (permission mode)")
                    } else {
                        format!("{label}（权限模式）")
                    };
                    list = list.child(
                        permission_option_row(
                            format!("cmd-pop-perm-{val}"),
                            aria,
                            &val,
                            &label,
                            is_auto,
                            checked,
                            active,
                            s.dark,
                        )
                        .on_press(move |s: &mut State| {
                            apply_cmd_popup_permission(s, &val, danger, is_auto);
                        }),
                    );
                }
            }
        }
    }
    panel = panel.child(list);

    Some(row().w_full().center().px(16.0).pb(6.0).child(panel).into())
}

/// 底部/Hero 统一的 Composer 与覆盖交互栈入口。
pub(crate) fn composer_area(s: &State, layers: &mut Vec<El>, hero_mode: bool) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);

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
        if s.timeline
            .subagent_mode
            .as_deref()
            .is_some_and(|m| m != "continuable")
        {
            return subagent_readonly_banner(s);
        }
    }

    if hero_mode
        && s.selected.is_none()
        && s.new_session_cwd.text.trim().is_empty()
        && s.workspaces.is_empty()
    {
        return row()
            .w_full()
            .min_w(0.0)
            .center()
            .px(16.0)
            .pb(18.0)
            .child(
                col()
                    .key("hero-inert-workspace")
                    .w_full()
                    .max_w(s.effective_composer_width())
                    .radius(24.0)
                    .fill(d.module_platform)
                    .border(1.0, d.border_l3)
                    .px(20.0)
                    .py(22.0)
                    .gap(8.0)
                    .center()
                    .child(icon(&icons::FOLDER_CLOSE, 22.0).color(d.secondary))
                    .child(
                        text(crate::i18n::tr(
                            &s.locale,
                            "请先选择一个工作区",
                            "Select a workspace to get started",
                        ))
                        .font(type_s14(500.0))
                        .color(d.text),
                    )
                    .child(
                        text(crate::i18n::tr(
                            &s.locale,
                            "添加项目目录后即可发起对话、引用文件或运行任务。",
                            "Choose a project folder to start chatting, mentioning files, or running tasks.",
                        ))
                        .font(type_xs13(400.0))
                        .color(d.secondary)
                        .wrap(),
                    )
                    .child(
                        row()
                            .key("hero-choose-workspace-btn")
                            .role("button")
                            .label(crate::i18n::tr(&s.locale, "选择工作区", "Choose workspace"))
                            .focusable(true)
                            .mt(4.0)
                            .h(32.0)
                            .px(14.0)
                            .gap(6.0)
                            .radius(10.0)
                            .center_y()
                            .fill(d.brand_primary)
                            .child(icon(&icons::PROJECT_ADD, 14.0).color(d.inverted_fg))
                            .child(
                                text(crate::i18n::tr(&s.locale, "选择工作区…", "Choose workspace…"))
                                    .font(type_xs13(500.0))
                                    .color(d.inverted_fg),
                            )
                            .on_press(|s: &mut State| {
                                s.open_dir_picker(crate::settings_view::DirPickerTarget::SetNewSessionCwd);
                            }),
                    ),
            )
            .into();
    }

    let running = s.current_session_running();
    let has_session = s.selected.is_some();
    let has_queue = !s.timeline.inbox_next_step.is_empty() || !s.timeline.inbox_next_turn.is_empty();
    let subagent_mode = s.timeline.subagent_mode.as_deref();
    let parent_offline = subagent_mode == Some("continuable")
        && s.selected
            .as_deref()
            .and_then(|id| s.sessions.iter().find(|x| x.id == id))
            .is_some_and(|x| x.is_subagent() && !x.parent_id.is_empty() && !s.sessions.iter().any(|p| p.id == x.parent_id));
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
    let menu_open = !trigger_cands.is_empty() && s.cmd_popup.is_none();

    let en = crate::i18n::is_en(&s.locale);
    let placeholder = if parent_offline {
        if en {
            "Parent session is offline; cannot send more messages (stop is still available)"
        } else {
            "父会话已离线，无法继续发送；仍可停止当前运行"
        }
    } else if !has_session && !hero_mode {
        if en { "Select a workspace to begin" } else { "选择一个工作区开始" }
    } else if running && draft_empty && has_queue && !menu_open {
        if en {
            "Cmd/Ctrl+Enter to steer and send all queued messages"
        } else {
            "Cmd/Ctrl+Enter 插话发送全部排队消息"
        }
    } else if s.timeline.plan_active {
        if en { "Describe your task to build a plan" } else { "描述你的任务以生成计划" }
    } else if hero_mode {
        if en {
            "Describe what you want to build, / for commands, @ for files or chats"
        } else {
            "描述你想要构建的内容, / 调用指令, @ 文件或对话"
        }
    } else {
        if en {
            "Message or create a task, / for commands, @ for files or chats"
        } else {
            "发消息或创建任务, / 调用指令, @ 文件或对话"
        }
    };

    let cands_for_keys = trigger_cands.clone();
    let field = text_input(&s.input, crate::theme::scaled_text(14.0, 400.0, 24.0, s.font_size))
        .key("composer")
        .label(if en { "Type a message" } else { "输入消息" })
        .read_only(parent_offline)
        .w_full()
        .min_h(if hero_mode { 52.0 } else { 36.0 })
        .color(d.text)
        .placeholder(placeholder, d.caption)
        .on_edit(|s: &mut State| &mut s.input)
        .on_input_key(move |s: &mut State, ev: &rune::KeyEvent, _tx| {
            // 触发菜单（/ 或 @）键盘仲裁
            if !cands_for_keys.is_empty() && s.cmd_popup.is_none() {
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
                    rune::Key::Tab if ev.mods.shift => {
                        s.slash_dismissed_text = Some(s.input.text.clone());
                        s.at_token.clear();
                        s.at_candidates.clear();
                        s.session_ref_candidates.clear();
                        return true;
                    }
                    rune::Key::Tab if !ev.mods.ctrl && !ev.mods.cmd => {
                        let pick = s.trigger_highlight.min(cands_for_keys.len() - 1);
                        apply_trigger_candidate(s, &cands_for_keys[pick], true);
                        return true;
                    }
                    rune::Key::Enter if !ev.mods.ctrl && !ev.mods.cmd => {
                        let pick = s.trigger_highlight.min(cands_for_keys.len() - 1);
                        apply_trigger_candidate(s, &cands_for_keys[pick], false);
                        return true;
                    }
                    rune::Key::Escape => {
                        s.slash_dismissed_text = Some(s.input.text.clone());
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
            let files = content.files();
            if !files.is_empty() {
                for path in files {
                    attach_pending(s, path);
                }
                return true;
            }
            if let Some(img) = content.image() {
                attach_image(s, img.png().to_vec(), img.size());
                return true;
            }
            false
        })
        .on_input_change(|s: &mut State, _tx| {
            s.history_nav = None;
            s.trigger_highlight = 0;
            s.slash_dismissed_text = None;
            s.plus_menu_open = false;
            s.cmd_popup = None;
            let token = active_at_token(&s.input.text);
            match &token {
                Some(t) if *t != s.at_token => {
                    s.at_token = t.clone();
                    s.at_candidates.clear();
                    s.session_ref_candidates.clear();
                    if let Some(id) = s.selected.clone() {
                        let q = t.trim_start_matches('@').trim_start_matches('"').to_string();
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
            if s.input.text.trim_start().starts_with('/')
                && let Some(id) = s.selected.clone()
                && !s.catalog_requested.contains(&id)
            {
                s.catalog_requested.insert(id.clone());
                s.send(Cmd::FetchCommands { session_id: id.clone() });
                s.send(Cmd::FetchSkills { session_id: id });
            }
        })
        .on_submit(|s: &mut State, _tx| s.submit_prompt());

    let interruptible = running && subagent_mode.is_none_or(|m| m == "continuable");
    let primary_stops = interruptible && draft_empty;
    let has_queue = !s.timeline.inbox_next_step.is_empty() || !s.timeline.inbox_next_turn.is_empty();
    let retryable_failure = !running
        && subagent_mode.is_none()
        && draft_empty
        && !has_queue
        && !parent_offline
        && s.timeline
            .rows
            .iter()
            .rev()
            .find(|r| r.kind == dsh_session::reduce::RowKind::Boundary)
            .is_some_and(|r| {
                r.boundary
                    .as_ref()
                    .is_some_and(|b| b.reason_kind == "error" || b.reason_kind == "max-tokens")
            });
    let trimmed = s.input.text.trim();
    let is_slash_cmd = s.pending_images.is_empty()
        && s.pending_uploads.is_empty()
        && normalize_slash_command(trimmed).is_some();
    let can_send = (!draft_empty || retryable_failure) && !uploads_pending && !has_upload_error && !parent_offline;

    let stop_btn = |key: &str| {
        row()
            .key(key.to_string())
            .ml(6.0)
            .role("button")
            .label(if en { "Stop generating" } else { "停止生成" })
            .focusable(true)
            .w(34.0)
            .h(34.0)
            .radius(17.0)
            .center()
            .fill(d.brand_primary)
            .child(icon(&icons::STOP, 13.0).color(d.inverted_fg))
            .on_press(|s: &mut State| {
                if let Some(sid) = s.selected.clone() {
                    s.send(Cmd::CancelSession { session_id: sid });
                }
            })
    };

    let action_btn = if primary_stops {
        stop_btn("send-stop-btn")
    } else {
        let lbl = if retryable_failure {
            if en { "Continue generating" } else { "继续生成" }
        } else if running && !draft_empty && !is_slash_cmd {
            if s.busy_enter_mode == "steer" {
                if en { "Steer message" } else { "插话发送" }
            } else if en {
                "Queue message"
            } else {
                "排队发送"
            }
        } else if en {
            "Send message"
        } else {
            "发送消息"
        };
        row()
            .key("send")
            .ml(6.0)
            .role("button")
            .label(lbl)
            .focusable(can_send)
            .w(34.0)
            .h(34.0)
            .radius(17.0)
            .center()
            .fill(if can_send { d.blue } else { d.blue.alpha(0.35) })
            .child(icon(&icons::SEND, 14.0).color(d.inverted_fg))
            .on_press(move |s: &mut State| {
                if retryable_failure && s.input.text.trim().is_empty() {
                    if let Some(sid) = s.selected.clone() {
                        s.send(Cmd::Prompt {
                            session_id: sid,
                            text: "继续".to_string(),
                            images: Vec::new(),
                            files: Vec::new(),
                            file_receipts: Vec::new(),
                            mode: "queue".to_string(),
                        });
                    }
                } else {
                    s.submit_prompt();
                }
            })
    };

    let plus_disabled = parent_offline || subagent_mode.is_some();
    let plus_trigger = row()
        .key("attach-file-vis")
        .w(28.0)
        .h(28.0)
        .radius(14.0)
        .center()
        .fill(if plus_disabled {
            d.module_platform.alpha(0.55)
        } else if s.plus_menu_open {
            d.hover
        } else {
            d.module_platform
        })
        .hover_fill(if plus_disabled {
            d.module_platform.alpha(0.55)
        } else {
            d.hover
        })
        .child(icon(&icons::PLUS, 14.0).color(if plus_disabled { d.caption } else { d.text }));

    let plus_item = |key: &str, ic: &'static rune::Icon, label: &str, tint: Color| {
        row()
            .key(key.to_string())
            .role("button")
            .label(label.to_string())
            .focusable(true)
            .w_full()
            .h(30.0)
            .px(8.0)
            .gap(8.0)
            .radius(6.0)
            .center_y()
            .hover_fill(d.floating_hover)
            .child(icon(ic, 14.0).color(tint))
            .child(text(label.to_string()).font(type_xs13(400.0)).color(d.text))
    };

    let plus_menu = col()
        .w(212.0)
        .py(4.0)
        .gap(1.0)
        .child(
            row()
                .px(8.0)
                .pt(2.0)
                .pb(2.0)
                .child(text(crate::i18n::tr(&s.locale, "添加", "Add")).font(type_t11(500.0)).color(d.tertiary)),
        )
        .child(
            plus_item(
                "plus-attach-files",
                &icons::PAPERCLIP,
                crate::i18n::tr(&s.locale, "添加文件", "Attach files"),
                d.secondary,
            )
            .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                s.plus_menu_open = false;
                let options = rune::FileDialogOptions {
                    title: if en { "Attach files" } else { "添加文件附件" }.into(),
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
        )
        .child(
            plus_item(
                "plus-goal",
                &icons::GOAL,
                crate::i18n::tr(&s.locale, "目标", "Goal"),
                d.secondary,
            )
            .on_press_tx(|s: &mut State, tx: &mut Tx| {
                s.plus_menu_open = false;
                let mut edit = TextEdit::default();
                edit.insert("/goal ");
                s.input = edit;
                s.slash_dismissed_text = None;
                tx.focus("composer", false);
            }),
        )
        .child(
            plus_item(
                "plus-plan",
                &icons::PLAN,
                if s.timeline.plan_active {
                    crate::i18n::tr(&s.locale, "关闭计划模式", "Exit plan mode")
                } else {
                    crate::i18n::tr(&s.locale, "计划模式", "Plan mode")
                },
                if s.timeline.plan_active { d.blue } else { d.secondary },
            )
            .on_press_tx(|s: &mut State, tx: &mut Tx| {
                s.plus_menu_open = false;
                let line = if s.timeline.plan_active { "/plan off" } else { "/plan on" };
                if let Some(sid) = s.selected.clone() {
                    s.send(Cmd::RunCommand {
                        session_id: sid,
                        line: line.into(),
                    });
                } else {
                    let mut edit = TextEdit::default();
                    edit.insert("/plan ");
                    s.input = edit;
                    s.slash_dismissed_text = None;
                    tx.focus("composer", false);
                }
            }),
        )
        .child(
            plus_item(
                "plus-feedback",
                &icons::EDIT,
                crate::i18n::tr(&s.locale, "意见反馈", "Feedback"),
                d.secondary,
            )
            .on_press(|s: &mut State| {
                s.plus_menu_open = false;
                if s.selected.is_some() {
                    s.feedback_dialog_open = true;
                } else {
                    show_toast(
                        s,
                        crate::i18n::tr(&s.locale, "请先打开一个会话再提交反馈", "Open a chat session first to submit feedback"),
                    );
                }
            }),
        )
        .child(el().w_full().h(1.0).my(3.0).fill(d.border_l1))
        .child(
            row()
                .px(8.0)
                .pt(2.0)
                .pb(2.0)
                .child(text(crate::i18n::tr(&s.locale, "指令", "Commands")).font(type_t11(500.0)).color(d.tertiary)),
        )
        .child(
            plus_item(
                "plus-compact",
                &icons::COMPACT,
                crate::i18n::tr(&s.locale, "压缩上下文", "Compact context"),
                d.secondary,
            )
            .on_press_tx(|s: &mut State, tx: &mut Tx| {
                s.plus_menu_open = false;
                if let Some(sid) = s.selected.clone() {
                    s.send(Cmd::RunCommand {
                        session_id: sid,
                        line: "/compact".into(),
                    });
                } else {
                    let mut edit = TextEdit::default();
                    edit.insert("/compact ");
                    s.input = edit;
                    s.slash_dismissed_text = None;
                    tx.focus("composer", false);
                }
            }),
        )
        .child(
            plus_item(
                "plus-permission",
                &icons::SHIELD,
                crate::i18n::tr(&s.locale, "权限模式", "Permission mode"),
                d.secondary,
            )
            .on_press_tx(|s: &mut State, tx: &mut Tx| {
                s.plus_menu_open = false;
                s.cmd_popup = Some(CmdPopupSelect {
                    kind: CmdPopupKind::Permission,
                    search: TextEdit::default(),
                    highlight: 0,
                });
                tx.focus("cmd-popup-search", false);
            }),
        )
        .child(
            plus_item(
                "plus-model",
                &icons::SPARKLE,
                crate::i18n::tr(&s.locale, "切换模型", "Switch model"),
                d.secondary,
            )
            .on_press_tx(|s: &mut State, tx: &mut Tx| {
                s.plus_menu_open = false;
                s.cmd_popup = Some(CmdPopupSelect {
                    kind: CmdPopupKind::Model,
                    search: TextEdit::default(),
                    highlight: 0,
                });
                tx.focus("cmd-popup-search", false);
            }),
        )
        .child(
            plus_item(
                "plus-export",
                &icons::DOWNLOAD,
                crate::i18n::tr(&s.locale, "导出会话", "Export chat"),
                d.secondary,
            )
            .on_press(|s: &mut State| {
                s.plus_menu_open = false;
                if let Some(sid) = s.selected.clone() {
                    s.send(Cmd::RunCommand {
                        session_id: sid,
                        line: "/export".into(),
                    });
                } else {
                    show_toast(
                        s,
                        crate::i18n::tr(&s.locale, "请先打开一个会话再导出", "Open a chat session first to export"),
                    );
                }
            }),
        );

    let plus_btn = Popover::new("composer-plus-pop")
        .label(if en { "Add or run command" } else { "添加内容或执行指令" })
        .trigger(plus_trigger)
        .open(s.plus_menu_open && !plus_disabled)
        .placement(Placement::TopStart)
        .gutter(8.0)
        .padding(4.0)
        .child(plus_menu)
        .on_close(|s: &mut State| s.plus_menu_open = false)
        .build(&kit, layers)
        .role("button")
        .label(if en { "Add or run command" } else { "添加内容或执行指令" })
        .focusable(!plus_disabled)
        .focus_ring_radius(14.0)
        .shrink()
        .on_press(move |s: &mut State| {
            if plus_disabled {
                return;
            }
            let next = !s.plus_menu_open;
            close_all_popovers(s);
            s.plus_menu_open = next;
        });

    let mut toolbar = row()
        .w_full()
        .min_w(0.0)
        .pl(12.0)
        .pr(10.0)
        .pt(2.0)
        .pb(0.0)
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(plus_btn);

    if has_session || hero_mode {
        toolbar = toolbar.child(permission_chip(s, layers));
    }

    if s.timeline.plan_active && has_session {
        toolbar = toolbar.child(
            row()
                .key("plan-active-chip")
                .role("button")
                .label(if en {
                    "Plan mode is active, press to turn off"
                } else {
                    "计划模式已开启，按下关闭"
                })
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .gap(5.0)
                .radius(8.0)
                .shrink()
                .center_y()
                .fill(d.blue_bg)
                .help(if en {
                    "Plan mode active — click to turn off (/plan off)"
                } else {
                    "计划模式已开启 — 点击关闭（/plan off）"
                })
                .child(icon(&icons::PLAN, 12.0).color(d.blue))
                .child(
                    text(if en { "Plan" } else { "计划" })
                        .font(type_xs13(500.0))
                        .color(d.blue),
                )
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
        .child(model_select(s, layers));
    let voice_plugin_on = s.plugins_ui.bundles.as_ref().is_some_and(|list| {
        list.iter().any(|b| b.name.contains("voice-input") && b.enabled)
    }) || s.plugins_ui.inventory.as_ref().is_some_and(|inv| {
        inv.entries.iter().any(|p| {
            (p.entry_id == "ui-voice-input" || p.module_name.contains("voice-input"))
                && p.enabled
        })
    });
    if voice_plugin_on {
        let voice_locked = parent_offline || !has_session;
        toolbar = toolbar.child(
            row()
                .key("composer-voice-input-btn")
                .role("button")
                .label(if en { "Voice input" } else { "语音输入" })
                .focusable(!voice_locked)
                .focus_ring_radius(14.0)
                .w(28.0)
                .h(28.0)
                .radius(14.0)
                .center()
                .hover_fill(if voice_locked { Color::TRANSPARENT } else { d.hover })
                .help(if en {
                    "Voice input (configure in Plugins settings)"
                } else {
                    "语音输入（请在插件设置中配置）"
                })
                .child(icon(&icons::MIC, 16.0).color(if voice_locked { d.caption } else { d.secondary }))
                .on_press(move |s: &mut State| {
                    if voice_locked {
                        return;
                    }
                    s.open_settings("内置插件");
                    show_toast(
                        s,
                        crate::i18n::tr(
                            &s.locale,
                            "语音输入需要配置本地识别模型，已在插件设置中打开",
                            "Voice input requires a configured speech model; opened Plugins settings",
                        ),
                    );
                }),
        );
    }
    if interruptible && !primary_stops {
        toolbar = toolbar.child(stop_btn("send-stop-secondary"));
    }
    toolbar = toolbar.child(action_btn);

    let mut card = col()
        .w_full()
        .min_w(0.0)
        .max_w(s.effective_composer_width())
        .radius(28.0)
        .fill(d.input)
        .border(0.5, d.border_l2)
        .shadow(10.0, 28.0, hexrgb(0x000000, if s.dark { 0.28 } else { 0.08 }))
        .pt(8.0)
        .pb(8.0)
        .gap(10.0);
    if let Some(rail) = attachment_rail(s) {
        card = card.child(col().w_full().px(12.0).child(rail));
    }
    card = card
        .child(col().w_full().pl(16.0).pr(14.0).pt(6.0).child(field))
        .child(toolbar);

    let mut stack = col().w_full().min_w(0.0);
    if !hero_mode {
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
    if let Some(cp) = cmd_popup_panel(s) {
        stack = stack.child(cp);
    } else if let Some(tm) = trigger_menu_panel(s, &trigger_cands) {
        stack = stack.child(tm);
    }
    stack = stack.child(row().w_full().min_w(0.0).center().px(16.0).child(card));
    if !hero_mode {
        stack = stack.child(row().w_full().min_w(0.0).center().px(16.0).child(stats_footer(s, layers)));
    } else {
        stack = stack.pb(12.0);
    }

    stack.pb(6.0).into()
}

pub(crate) fn model_select(s: &State, layers: &mut Vec<El>) -> El {
    if s.timeline.subagent_mode.is_some() {
        return el().w(0.0).h(0.0).into();
    }
    let Some(cat) = &s.catalog else {
        if let Some(_err) = &s.catalog_error {
            let d = dsw(s.dark);
            return row()
                .key("model-catalog-retry")
                .role("button")
                .label(crate::i18n::tr(&s.locale, "模型目录加载失败，点击重试", "Failed to load models, click to retry"))
                .focusable(true)
                .h(28.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .fill(d.error_bg)
                .border(0.8, d.error.alpha(0.3))
                .hover_fill(d.hover)
                .child(icon(&icons::REFRESH, 12.0).color(d.error))
                .child(text(crate::i18n::tr(&s.locale, "重试加载模型", "Retry models")).font(type_xs13(500.0)).color(d.error))
                .on_press(|s: &mut State| {
                    s.catalog_error = None;
                    s.send(Cmd::RefreshCatalog);
                })
                .into();
        }
        return el().w(0.0).h(0.0).into();
    };
    let staged_spec = if s.selected.is_none() {
        s.staged_model
            .as_ref()
            .map(|(p, m, _)| format!("{p}/{m}"))
    } else {
        None
    };
    let current_spec = staged_spec
        .as_deref()
        .or(s.timeline.model_spec.as_deref())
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
                crate::i18n::tr(&s.locale, "选择模型", "Select model").to_string()
            } else {
                current_spec
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(current_spec)
                    .to_string()
            }
        });
    let effective_effort = current.and_then(|(g, m)| {
        if s.selected.is_none()
            && let Some((sp, sm, se)) = s.staged_model.as_ref()
            && sp == &g.id
            && sm == &m.id
        {
            se.clone().or_else(|| m.default_effort.clone())
        } else {
            s.timeline
                .model_effort
                .clone()
                .or_else(|| m.default_effort.clone())
        }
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
    let has_session = s.selected.is_some() || s.is_hero_mode();
    let d = dsw(s.dark);
    let ultra_narrow = s.center_width > 0.0 && s.center_width <= 380.0;
    let narrow_model = s.center_width > 0.0 && s.center_width <= 460.0;

    let en = crate::i18n::is_en(&s.locale);
    let mut trigger_label = if en {
        format!("Select model, current {model_label}")
    } else {
        format!("选择模型，当前 {model_label}")
    };
    if let Some(eff) = &effort_label {
        trigger_label = if en {
            format!("{trigger_label}, effort {eff}")
        } else {
            format!("{trigger_label}，推理等级 {eff}")
        };
    }
    let trigger = if ultra_narrow {
        row()
            .key("model-select-visual")
            .h(28.0)
            .px(6.0)
            .gap(3.0)
            .radius(6.0)
            .shrink()
            .center_y()
            .hover_fill(d.hover)
            .fill(if s.model_open { d.hover } else { Color::TRANSPARENT })
            .help(trigger_label.clone())
            .child(icon(&icons::SPARKLE, 14.0).color(if has_session { d.secondary } else { d.caption }))
            .child(icon(&icons::CHEVRON_DOWN, 12.0).color(d.tertiary))
    } else {
        let mut t = row()
            .key("model-select-visual")
            .h(28.0)
            .pl(8.0)
            .pr(4.0)
            .gap(4.0)
            .radius(6.0)
            .max_w(if narrow_model { 136.0 } else { 220.0 })
            .shrink()
            .min_w(0.0)
            .center_y()
            .hover_fill(d.hover)
            .fill(if s.model_open { d.hover } else { Color::TRANSPARENT })
            .child(
                text(model_label.clone())
                    .font(type_xs13(400.0))
                    .color(if has_session { d.secondary } else { d.caption })
                    .truncate()
                    .min_w(0.0),
            );
        if let Some(eff) = &effort_label {
            t = t.child(text(eff.clone()).font(type_xs13(400.0)).color(d.caption).truncate().min_w(0.0));
        }
        t.child(icon(&icons::CHEVRON_DOWN, 12.0).color(d.tertiary))
    };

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
                model_nav_cell_in(
                    "model-root-model".into(),
                    if en { "Model" } else { "模型" },
                    &model_label,
                    s.dark,
                    &s.locale,
                )
                .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                    s.model_menu_pane = ModelMenuPane::Model;
                    s.model_search_edit = TextEdit::default();
                    tx.focus("model-menu-search", false);
                }),
            );
            if let Some(eff) = &effort_label {
                body = body.child(
                    model_nav_cell_in(
                        "model-root-effort".into(),
                        if en { "Effort" } else { "推理等级" },
                        eff,
                        s.dark,
                        &s.locale,
                    )
                    .on_press(|s: &mut State| s.model_menu_pane = ModelMenuPane::Effort),
                );
            }
        }
        ModelMenuPane::Model => {
            let total_models: usize = cat.groups.iter().map(|g| g.models.len()).sum();
            let show_search = total_models > 4;
            let query = s.model_search_edit.text.trim().to_string();
            let mut ordered_groups: Vec<(usize, &net::CatalogGroup)> =
                cat.groups.iter().enumerate().collect();
            ordered_groups.sort_by_key(|(idx, g)| match g.id.as_str() {
                "deepseek-account" => (0u8, *idx),
                "deepseek-official" => (1u8, *idx),
                _ => (2u8, *idx),
            });
            let mut matched_groups: Vec<(usize, &net::CatalogGroup, Vec<usize>)> = Vec::new();
            let mut flat_models: Vec<(String, String, Option<String>)> = Vec::new();
            for (gi, g) in ordered_groups {
                let mut matched: Vec<(usize, (u8, usize))> = g
                    .models
                    .iter()
                    .enumerate()
                    .filter_map(|(mi, m)| {
                        let name = if m.name.is_empty() { &m.id } else { &m.name };
                        let best = [name, m.id.as_str(), g.name.as_str(), g.id.as_str()]
                            .into_iter()
                            .filter(|cand| !cand.is_empty())
                            .filter_map(|cand| model_query_rank(cand, &query))
                            .min();
                        best.map(|rk| (mi, rk))
                    })
                    .collect();
                if matched.is_empty() {
                    continue;
                }
                if !query.is_empty() {
                    matched.sort_by_key(|(mi, rk)| (*rk, *mi));
                }
                let idxs: Vec<usize> = matched.into_iter().map(|(mi, _)| mi).collect();
                for &mi in &idxs {
                    let m = &g.models[mi];
                    flat_models.push((g.id.clone(), m.id.clone(), m.default_effort.clone()));
                }
                matched_groups.push((gi, g, idxs));
            }
            let hi_idx = if flat_models.is_empty() {
                0
            } else {
                s.model_highlight.min(flat_models.len() - 1)
            };
            let flat_for_keys = flat_models.clone();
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
                                    .label(if en { "Search models" } else { "搜索模型" })
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .color(d.text)
                                    .placeholder(
                                        if en { "Search models…" } else { "搜索模型…" },
                                        d.caption,
                                    )
                                    .on_edit(|s: &mut State| &mut s.model_search_edit)
                                    .on_input_change(|s: &mut State, _tx| {
                                        s.model_highlight = 0;
                                    })
                                    .on_input_key(move |s: &mut State, ev: &rune::KeyEvent, _tx| {
                                        if matches!(ev.key, rune::Key::Tab) && ev.mods.shift && has_current {
                                            s.model_menu_pane = ModelMenuPane::Root;
                                            s.model_search_edit = TextEdit::default();
                                            s.model_highlight = 0;
                                            return true;
                                        }
                                        if flat_for_keys.is_empty() {
                                            return false;
                                        }
                                        match ev.key {
                                            rune::Key::Up => {
                                                if s.model_highlight > 0 {
                                                    s.model_highlight -= 1;
                                                } else {
                                                    s.model_highlight = flat_for_keys.len() - 1;
                                                }
                                                true
                                            }
                                            rune::Key::Down => {
                                                s.model_highlight =
                                                    (s.model_highlight + 1) % flat_for_keys.len();
                                                true
                                            }
                                            rune::Key::Enter if !ev.mods.ctrl && !ev.mods.cmd => {
                                                let pick = s.model_highlight.min(flat_for_keys.len() - 1);
                                                let (provider, model, effort) = &flat_for_keys[pick];
                                                if let Some(session_id) = s.selected.clone() {
                                                    s.send(Cmd::SelectModel {
                                                        session_id,
                                                        provider: provider.clone(),
                                                        model: model.clone(),
                                                        effort: effort.clone(),
                                                    });
                                                } else {
                                                    s.staged_model = Some((
                                                        provider.clone(),
                                                        model.clone(),
                                                        effort.clone(),
                                                    ));
                                                }
                                                s.model_open = false;
                                                s.model_menu_pane = ModelMenuPane::Root;
                                                s.model_search_edit = TextEdit::default();
                                                s.model_highlight = 0;
                                                true
                                            }
                                            _ => false,
                                        }
                                    }),
                            )
                            .child(if !query.is_empty() {
                                row()
                                    .key("model-search-clear")
                                    .role("button")
                                    .label(crate::i18n::tr(&s.locale, "清除搜索", "Clear search"))
                                    .focusable(true)
                                    .w(20.0)
                                    .h(20.0)
                                    .radius(5.0)
                                    .center()
                                    .hover_fill(d.hover)
                                    .child(icon(&icons::CLOSE, 11.0).color(d.tertiary))
                                    .on_press_tx(|s: &mut State, tx: &mut Tx| {
                                        s.model_search_edit = TextEdit::default();
                                        s.model_highlight = 0;
                                        tx.focus("model-menu-search", false);
                                    })
                                    .into()
                            } else {
                                el().w(0.0).h(0.0)
                            }),
                    )
                    .child(el().w_full().h(1.0).mb(2.0).fill(d.border_l1));
            }
            let mut hdr_row = row()
                .w_full()
                .px(8.0)
                .pt(4.0)
                .pb(2.0)
                .gap(4.0)
                .center_y();
            if has_current {
                hdr_row = hdr_row.child(
                    row()
                        .key("model-pane-back")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "返回", "Back"))
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .radius(5.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CHEVRON_LEFT, 12.0).color(d.secondary))
                        .on_press(|s: &mut State| {
                            s.model_menu_pane = ModelMenuPane::Root;
                            s.model_search_edit = TextEdit::default();
                            s.model_highlight = 0;
                        }),
                );
            }
            let mut groups_el = col().w_full().min_w(0.0).child(
                hdr_row
                    .child(
                        text(crate::i18n::tr(&s.locale, "选择模型", "Select model"))
                            .font(type_t11(500.0))
                            .color(d.secondary),
                    )
                    .child(spacer())
                    .child(
                        row()
                            .key("model-catalog-refresh")
                            .role("button")
                            .label(crate::i18n::tr(&s.locale, "刷新模型列表", "Refresh models"))
                            .focusable(true)
                            .w(22.0)
                            .h(22.0)
                            .radius(5.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(icon(&icons::REFRESH, 11.5).color(d.tertiary))
                            .on_press(|s: &mut State| {
                                s.send(Cmd::RefreshCatalog);
                            }),
                    ),
            );
            let mut visible_count = 0usize;
            for (group_ordinal, (gi, g, matched_idxs)) in matched_groups.into_iter().enumerate() {
                if group_ordinal > 0 {
                    groups_el = groups_el.child(el().w_full().h(1.0).mt(3.0).mb(3.0).fill(d.border_l1));
                }
                let g_label = if g.id == "deepseek-account" {
                    crate::i18n::tr(&s.locale, "DeepSeek 账号", "DeepSeek Account").to_string()
                } else if !g.name.is_empty() {
                    g.name.clone()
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
                for mi in matched_idxs {
                    let row_idx = visible_count;
                    visible_count += 1;
                    let m = &g.models[mi];
                    let checked = current_idx == Some((gi, mi));
                    let highlighted = show_search && row_idx == hi_idx;
                    let name = if m.name.is_empty() { m.id.clone() } else { m.name.clone() };
                    let provider = g.id.clone();
                    let model = m.id.clone();
                    let effort = m.default_effort.clone();
                    let mut row_el = model_option_row(format!("model-option-{gi}-{mi}"), &name, checked, s.dark);
                    if highlighted {
                        row_el = row_el.fill(d.hover);
                    }
                    groups_el = groups_el.child(
                        row_el.on_press(move |s: &mut State| {
                            if let Some(session_id) = s.selected.clone() {
                                s.send(Cmd::SelectModel {
                                    session_id,
                                    provider: provider.clone(),
                                    model: model.clone(),
                                    effort: effort.clone(),
                                });
                            } else {
                                s.staged_model = Some((
                                    provider.clone(),
                                    model.clone(),
                                    effort.clone(),
                                ));
                            }
                            s.model_open = false;
                            s.model_menu_pane = ModelMenuPane::Root;
                            s.model_search_edit = TextEdit::default();
                            s.model_highlight = 0;
                        }),
                    );
                }
            }
            if visible_count == 0 {
                groups_el = groups_el.child(
                    row().key("model-empty").w_full().px(8.0).py(8.0).child(
                        text(if total_models == 0 {
                            crate::i18n::tr(&s.locale, "没有可用的模型。", "No available models.")
                        } else {
                            crate::i18n::tr(&s.locale, "没有匹配的模型。", "No matching models.")
                        })
                            .font(type_xxs12(400.0))
                            .color(d.tertiary),
                    ),
                );
            }
            body = body.child(rune_kit::popover::fit_scroll(groups_el));
        }
        ModelMenuPane::Effort => {
            if let Some((g, m)) = current {
                let mut rows = col().w_full().min_w(0.0).child(
                    row()
                        .w_full()
                        .px(8.0)
                        .pt(4.0)
                        .pb(2.0)
                        .gap(4.0)
                        .center_y()
                        .child(
                            row()
                                .key("effort-pane-back")
                                .role("button")
                                .label(crate::i18n::tr(&s.locale, "返回", "Back"))
                                .focusable(true)
                                .w(20.0)
                                .h(20.0)
                                .radius(5.0)
                                .center()
                                .hover_fill(d.hover)
                                .child(icon(&icons::CHEVRON_LEFT, 12.0).color(d.secondary))
                                .on_press(|s: &mut State| {
                                    s.model_menu_pane = ModelMenuPane::Root;
                                }),
                        )
                        .child(
                            text(crate::i18n::tr(&s.locale, "推理等级", "Reasoning effort"))
                                .font(type_t11(500.0))
                                .color(d.secondary),
                        ),
                );
                let mut count = 0usize;
                if m.default_effort.is_none() {
                    count += 1;
                    let checked = effective_effort.is_none();
                    let provider = g.id.clone();
                    let model = m.id.clone();
                    rows = rows.child(
                        model_option_row("effort-provider-default".into(), "Default", checked, s.dark)
                            .on_press(move |s: &mut State| {
                                if !checked {
                                    if let Some(session_id) = s.selected.clone() {
                                        s.send(Cmd::SelectModel {
                                            session_id,
                                            provider: provider.clone(),
                                            model: model.clone(),
                                            effort: None,
                                        });
                                    } else {
                                        s.staged_model = Some((provider.clone(), model.clone(), None));
                                    }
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
                                if !checked {
                                    if let Some(session_id) = s.selected.clone() {
                                        s.send(Cmd::SelectModel {
                                            session_id,
                                            provider: provider.clone(),
                                            model: model.clone(),
                                            effort: Some(effort.clone()),
                                        });
                                    } else {
                                        s.staged_model = Some((
                                            provider.clone(),
                                            model.clone(),
                                            Some(effort.clone()),
                                        ));
                                    }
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
                            text(crate::i18n::tr(
                                &s.locale,
                                "当前模型未提供推理等级。",
                                "No reasoning effort options for this model.",
                            ))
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
        .label(crate::i18n::tr(&s.locale, "模型与推理等级", "Model & reasoning effort"))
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
        .build(&dsw_kit_popover(s.dark, 280.0, 432.0), layers)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_quota_shortest_window_and_remaining() {
        assert!(meter_period_minutes("5h") < meter_period_minutes("7d"));
        assert!(meter_period_minutes("7d") < meter_period_minutes("30d"));
        let dto = net::MeterQuotaDto {
            family: "stepfun".into(),
            provider_label: "StepFun".into(),
            provider: "stepfun".into(),
            windows: vec![
                net::MeterQuotaWindowDto {
                    key: "30d".into(),
                    percent: Some(40.0),
                    resets_at: None,
                    text: None,
                },
                net::MeterQuotaWindowDto {
                    key: "5h".into(),
                    percent: Some(3.2),
                    resets_at: Some("2026-12-03T00:00:00Z".into()),
                    text: None,
                },
            ],
            ..Default::default()
        };
        let (rem, k) = meter_primary_remaining(&dto).unwrap();
        assert_eq!(k, "5h");
        assert_eq!(rem, 97);
    }

    #[test]
    fn permission_labels_follow_the_official_copy() {
        assert_eq!(permission_builtin_label(false, "auto"), Some("自动审查"));
        assert_eq!(permission_builtin_label(true, "auto"), Some("Auto review"));
        assert_eq!(permission_builtin_label(false, "danger-full-access"), Some("完全权限"));
        assert_eq!(permission_builtin_label(true, "danger-full-access"), Some("Full access"));
        assert_eq!(permission_builtin_label(false, "read-only"), Some("仅可查看"));
        assert_eq!(permission_builtin_label(false, "workspace-write"), Some("工作区内修改"));
    }

    #[test]
    fn todo_progress_keeps_the_title_separate() {
        assert_eq!(todo_progress_label(false, 5, 0, 0), "5 已完成");
        assert_eq!(
            todo_progress_label(false, 3, 1, 1),
            "3 已完成\u{2002}·\u{2002}1 进行中\u{2002}·\u{2002}1 待处理"
        );
        assert_eq!(todo_progress_label(true, 5, 0, 0), "5 completed");
    }
}
