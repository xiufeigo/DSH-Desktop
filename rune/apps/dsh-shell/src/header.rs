//! 顶部会话栏与 Blank Hero 视觉壳（1:1 复刻 @deepseek-ai/dsh-client-ui-conversation /
//! dsh-client-ui-workspace / dsh-client-ui-agent-preset / dsh-client-ui-open-in-app / dsh-client-ui-jobs）。

use crate::composer;
use crate::icons;
use crate::net::Cmd;
use crate::theme::{dsw, dsw_kit, hexrgb, type_s14, type_xs13, type_xxs12};
use crate::{Conn, State, ViewTab, close_all_popovers, conn_label};
use rune::tok;
use rune::{Color, El, TextEdit, col, el, icon, row, spacer, text};
use rune_kit::{Placement, Popover};

fn session_title_for(s: &State, id: &str) -> String {
    if s.selected.as_deref() == Some(id) && !s.timeline.title.is_empty() {
        return s.timeline.title.clone();
    }
    s.sessions
        .iter()
        .find(|x| x.id == id)
        .map(|x| {
            if !x.title.is_empty() {
                x.title.clone()
            } else {
                format!("会话 {}", &x.id[..x.id.len().min(8)])
            }
        })
        .unwrap_or_else(|| format!("会话 {}", &id[..id.len().min(8)]))
}

fn ancestor_chain(s: &State, start_id: &str) -> Vec<(String, String)> {
    let mut chain = Vec::new();
    let mut cur = s
        .sessions
        .iter()
        .find(|x| x.id == start_id)
        .map(|x| x.parent_id.clone())
        .unwrap_or_default();
    let mut guard = 0usize;
    while !cur.is_empty() && guard < 12 {
        guard += 1;
        chain.push((cur.clone(), session_title_for(s, &cur)));
        cur = s
            .sessions
            .iter()
            .find(|x| x.id == cur)
            .map(|x| x.parent_id.clone())
            .unwrap_or_default();
    }
    chain.reverse();
    chain
}

fn workspace_display_name(w: &crate::net::WorkspaceInfo) -> String {
    if !w.title.trim().is_empty() {
        return w.title.clone();
    }
    let tail = w
        .path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    if tail.is_empty() {
        "默认工作区".to_string()
    } else {
        tail.to_string()
    }
}

fn hero_workspace_title(s: &State) -> String {
    if let Some(sid) = &s.selected {
        if let Some(ws) = s
            .workspaces
            .iter()
            .find(|w| w.session_ids.iter().any(|id| id == sid))
        {
            return workspace_display_name(ws);
        }
        let cwd = s
            .sessions
            .iter()
            .find(|x| &x.id == sid)
            .map(|x| x.cwd.as_str())
            .unwrap_or("");
        let tail = cwd
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("");
        if !tail.is_empty() {
            return tail.to_string();
        }
    }
    "选择工作区".to_string()
}

fn switch_to_workspace(s: &mut State, workspace_id: String) {
    s.hero_workspace_open = false;
    // 官方复用逻辑：若工作区已有未开始（blank=true）且未归档会话，直接切换，不反复新建空会话。
    if let Some(ws) = s.workspaces.iter().find(|w| w.id == workspace_id)
        && let Some(blank_id) = ws.session_ids.iter().find(|sid| {
            !s.archived.contains(*sid)
                && s.sessions.iter().any(|x| &x.id == *sid && x.blank)
        })
    {
        s.select_session(blank_id.clone());
        return;
    }
    s.send(Cmd::CreateSessionInWorkspace { workspace_id });
}

/// Blank / 新会话 Hero 视图（HeroShell + WorkspacePicker + AgentPresetSeat + ComposerBar）。
pub(crate) fn hero_view(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);

    let ws_label = hero_workspace_title(s);
    let active_ws_id = s.selected.as_ref().and_then(|sid| {
        s.workspaces
            .iter()
            .find(|w| w.session_ids.iter().any(|id| id == sid))
            .map(|w| w.id.clone())
    });

    // 1. WorkspacePicker Popover
    let ws_trigger = row()
        .key("hero-workspace-vis")
        .h(28.0)
        .px(8.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.hover)
        .fill(if s.hero_workspace_open { d.hover } else { Color::TRANSPARENT })
        .child(icon(&icons::FOLDER_OPEN, 16.0).color(d.blue))
        .child(text(ws_label).font(type_xs13(500.0)).color(d.text))
        .child(icon(&icons::CHEVRON_DOWN, 14.0).color(d.tertiary));

    let mut ws_menu = col().w(260.0).py(4.0).gap(2.0);
    if s.workspaces.is_empty() {
        ws_menu = ws_menu.child(
            row().px(10.0).py(6.0).child(
                text("暂无已注册工作区")
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            ),
        );
    } else {
        let mut ws_list = col().w_full().gap(1.0);
        for w in &s.workspaces {
            let wid = w.id.clone();
            let title = workspace_display_name(w);
            let on = active_ws_id.as_deref() == Some(wid.as_str());
            let mut item = row()
                .key(format!("hero-ws-opt-{wid}"))
                .role("button")
                .label(format!("切换到工作区 {title}"))
                .focusable(true)
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .fill(if on { d.floating_hover } else { Color::TRANSPARENT })
                .child(icon(&icons::FOLDER_CLOSE, 14.0).color(if on { d.blue } else { d.secondary }))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(text(title).font(type_xs13(500.0)).color(d.text).truncate())
                        .child(text(w.path.clone()).font(type_xxs12(400.0)).color(d.caption).truncate()),
                );
            if on {
                item = item.child(icon(&icons::CHECK, 13.0).color(d.blue));
            }
            ws_list = ws_list.child(item.on_press(move |s: &mut State| {
                switch_to_workspace(s, wid.clone());
            }));
        }
        ws_menu = ws_menu.child(rune_kit::popover::fit_scroll(ws_list));
    }
    ws_menu = ws_menu
        .child(el().w_full().h(1.0).mt(3.0).mb(3.0).fill(d.border_l1))
        .child(
            row()
                .key("hero-ws-init-default")
                .role("button")
                .label("打开默认工作区")
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::FOLDER_OPEN, 14.0).color(d.secondary))
                .child(text("使用默认工作区").font(type_xs13(400.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.hero_workspace_open = false;
                    s.send(Cmd::InitializeDefaultWorkspace);
                }),
        )
        .child(
            row()
                .key("hero-ws-add")
                .role("button")
                .label("添加工作区…")
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::PROJECT_ADD, 14.0).color(d.secondary))
                .child(text("添加工作区…").font(type_xs13(400.0)).color(d.text))
                .on_press_tx(|s: &mut State, tx| {
                    s.hero_workspace_open = false;
                    let options = rune::FileDialogOptions {
                        title: "选择工作区".into(),
                        ..Default::default()
                    };
                    tx.open_folder(options, |s: &mut State, result, _| {
                        if let Ok(Some(path)) = result {
                            let path = path.display().to_string();
                            let mut edit = TextEdit::default();
                            edit.insert(&path);
                            s.new_session_cwd = edit;
                            s.send(Cmd::CreateWorkspace { path });
                        }
                    });
                }),
        );

    let ws_chip = Popover::new("hero-workspace-pop")
        .label("选择工作区")
        .trigger(ws_trigger)
        .open(s.hero_workspace_open)
        .placement(Placement::BottomStart)
        .gutter(6.0)
        .padding(4.0)
        .child(ws_menu)
        .on_close(|s: &mut State| s.hero_workspace_open = false)
        .build(&kit, layers)
        .role("button")
        .label("选择工作区")
        .focusable(true)
        .focus_ring_radius(6.0)
        .on_press(|s: &mut State| {
            let next = !s.hero_workspace_open;
            close_all_popovers(s);
            s.hero_workspace_open = next;
        });

    // 2. AgentPresetSeat Popover（仅在有空会话或尚未开始首轮时显示/可选）
    let cur_preset = s
        .timeline
        .agent_preset
        .as_deref()
        .or(s.staged_agent_preset.as_deref())
        .unwrap_or("");
    let preset_display = if !cur_preset.is_empty() {
        s.agent_presets
            .iter()
            .find(|p| p.0 == cur_preset)
            .map(|p| if p.1.is_empty() { p.0.clone() } else { p.1.clone() })
            .unwrap_or_else(|| cur_preset.to_string())
    } else {
        s.agent_presets
            .iter()
            .find(|p| p.3)
            .map(|p| if p.1.is_empty() { p.0.clone() } else { p.1.clone() })
            .unwrap_or_else(|| "Standard mode".to_string())
    };
    let preset_trigger = row()
        .key("hero-agent-preset-vis")
        .h(28.0)
        .px(8.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.hover)
        .fill(if s.hero_preset_open { d.hover } else { Color::TRANSPARENT })
        .child(icon(&icons::AGENT_PRESET, 15.0).color(d.text))
        .child(text(preset_display.clone()).font(type_xs13(500.0)).color(d.text))
        .child(icon(&icons::CHEVRON_DOWN, 14.0).color(d.tertiary));

    let mut preset_menu = col().w(280.0).py(4.0).gap(2.0);
    if s.agent_presets.is_empty() {
        preset_menu = preset_menu.child(
            row()
                .px(10.0)
                .py(6.0)
                .child(text("预设目录加载中…").font(type_xs13(400.0)).color(d.secondary)),
        );
    } else {
        for (pid, pname, pdesc, is_default) in &s.agent_presets {
            let pid_c = pid.clone();
            let on = cur_preset == pid || (cur_preset.is_empty() && *is_default);
            let title = if pname.is_empty() { pid.clone() } else { pname.clone() };
            let mut item = row()
                .key(format!("hero-preset-opt-{pid}"))
                .role("button")
                .label(format!("{title}（agent 预设）"))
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
                        .child(text(title).font(type_xs13(500.0)).color(d.text))
                        .child(if pdesc.is_empty() {
                            el().w(0.0).h(0.0).into()
                        } else {
                            text(pdesc.clone()).font(type_xxs12(400.0)).color(d.caption).wrap()
                        }),
                );
            if on {
                item = item.child(icon(&icons::CHECK, 13.0).color(d.blue));
            }
            preset_menu = preset_menu.child(item.on_press(move |s: &mut State| {
                s.hero_preset_open = false;
                s.staged_agent_preset = Some(pid_c.clone());
                if let Some(sid) = s.selected.clone() {
                    s.send(Cmd::SelectAgentPreset { session_id: sid, preset: pid_c.clone() });
                }
            }));
        }
    }

    let preset_chip = Popover::new("hero-preset-pop")
        .label("Agent 预设")
        .trigger(preset_trigger)
        .open(s.hero_preset_open)
        .placement(Placement::BottomStart)
        .gutter(6.0)
        .padding(4.0)
        .child(preset_menu)
        .on_close(|s: &mut State| s.hero_preset_open = false)
        .build(&kit, layers)
        .role("button")
        .label(preset_display)
        .focusable(true)
        .focus_ring_radius(6.0)
        .on_press(|s: &mut State| {
            let next = !s.hero_preset_open;
            close_all_popovers(s);
            s.hero_preset_open = next;
            if next && !s.agent_presets_fetched {
                s.agent_presets_fetched = true;
                s.send(Cmd::FetchAgentPresets);
            }
        });

    let composer_in_hero = composer::composer_area(s, layers, true);

    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .px(16.0)
        .gap(14.0)
        .child(
            row()
                .w_full()
                .center()
                .gap(10.0)
                .center_y()
                .child(el().w(34.0).h(25.0).pixels(&icons::deepseek_logo(s.dark)))
                .child(
                    text("探索未至之境")
                        .font(tok::TextStyle {
                            size: 26.0,
                            weight: 500.0,
                            line_height: 32.0,
                            ..tok::type_::BODY
                        })
                        .color(d.text),
                )
                .child(
                    row()
                        .px(7.0)
                        .h(20.0)
                        .radius(10.0)
                        .center_y()
                        .fill(if s.dark { hexrgb(0x4d7cfe, 0.20) } else { hexrgb(0xe4edfd, 1.0) })
                        .child(
                            text("预览版")
                                .font(type_xxs12(500.0))
                                .color(if s.dark { hexrgb(0x93c5fd, 1.0) } else { hexrgb(0x0e3074, 1.0) }),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .max_w(748.0)
                .gap(8.0)
                .center_y()
                .child(ws_chip)
                .child(preset_chip),
        )
        .child(composer_in_hero)
        .into()
}

fn open_app_trigger_view(s: &State) -> (String, String, Option<rune::Pixels>) {
    let cur_id = if !s.open_in_app_choice.is_empty()
        && s.open_in_apps.iter().any(|a| a.id == s.open_in_app_choice)
    {
        s.open_in_app_choice.clone()
    } else if let Some(first) = s.open_in_apps.first() {
        first.id.clone()
    } else {
        "explorer".to_string()
    };
    let label = icons::open_in_app_label(&cur_id).to_string();
    let px = s
        .open_in_apps
        .iter()
        .find(|a| a.id == cur_id)
        .and_then(|a| a.icon_png.as_deref())
        .and_then(|bytes| icons::cached_png_icon(&cur_id, bytes));
    (cur_id, label, px)
}

fn launch_open_in_app(s: &mut State, app_id: &str, cwd: &str) {
    if cwd.is_empty() {
        return;
    }
    if s.open_in_apps.iter().any(|a| a.id == app_id) {
        s.send(Cmd::OpenInApp {
            app_id: app_id.to_string(),
            path: cwd.to_string(),
        });
        return;
    }
    #[cfg(windows)]
    {
        let native = cwd.replace('/', "\\");
        let _ = std::process::Command::new("explorer.exe").arg(&native).spawn();
    }
}

fn format_job_duration(status: &str, detail: Option<&str>) -> String {
    match status {
        "running" => "运行中".to_string(),
        "stopping" => "正在停止".to_string(),
        "completed" => detail.map(|d| format!("已完成 · {d}")).unwrap_or_else(|| "已完成".to_string()),
        "killed" => "已取消".to_string(),
        "failed" => detail.map(|d| format!("已失败 · {d}")).unwrap_or_else(|| "已失败".to_string()),
        other => other.to_string(),
    }
}

fn jobs_popover_action(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);

    let live_jobs: Vec<&crate::net::JobInfo> = s
        .jobs
        .iter()
        .filter(|j| j.status == "running" || j.status == "stopping")
        .collect();
    let settled_jobs: Vec<&crate::net::JobInfo> = s
        .jobs
        .iter()
        .filter(|j| {
            j.status != "running"
                && j.status != "stopping"
                && !s.cleared_job_ids.contains(&j.id)
        })
        .collect();
    let visible_total = live_jobs.len() + settled_jobs.len();
    if visible_total == 0 {
        return el().w(0.0).h(0.0).into();
    }

    let right_open = s.right_sidebar_expanded();
    let badge_text = if right_open {
        if !live_jobs.is_empty() {
            format!("{} 任务", live_jobs.len())
        } else {
            format!("{visible_total} 任务")
        }
    } else if !live_jobs.is_empty() {
        format!("{} 个后台任务运行中", live_jobs.len())
    } else {
        format!("{visible_total} 个后台任务")
    };
    let dot_color = if !live_jobs.is_empty() { d.blue } else { d.idle };
    let trigger = row()
        .key("header-jobs-btn-vis")
        .h(24.0)
        .px(8.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .border(0.5, d.border_l3)
        .hover_fill(d.hover)
        .fill(if s.jobs_popover_open { d.hover } else { Color::TRANSPARENT })
        .child(el().w(6.0).h(6.0).radius(3.0).fill(dot_color))
        .child(text(badge_text.clone()).font(type_xxs12(500.0)).color(d.secondary))
        .child(icon(&icons::CHEVRON_DOWN, 11.0).color(d.tertiary));

    let settled_expanded = s.jobs_settled_open.unwrap_or(live_jobs.is_empty());
    let mut panel = col().w(480.0).py(4.0).gap(4.0);
    if !live_jobs.is_empty() {
        panel = panel.child(
            row()
                .w_full()
                .px(10.0)
                .py(2.0)
                .child(text("进行中").font(type_xxs12(500.0)).color(d.tertiary)),
        );
        for j in &live_jobs {
            panel = panel.child(render_job_row(s, j));
        }
    }
    if !settled_jobs.is_empty() {
        let settled_count = settled_jobs.len();
        let settled_ids: Vec<String> = settled_jobs.iter().map(|j| j.id.clone()).collect();
        panel = panel.child(
            row()
                .w_full()
                .px(10.0)
                .py(2.0)
                .gap(6.0)
                .center_y()
                .child(
                    row()
                        .key("jobs-settled-toggle")
                        .role("button")
                        .label(format!("已结束 {settled_count}"))
                        .focusable(true)
                        .gap(4.0)
                        .center_y()
                        .child(icon(
                            if settled_expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT },
                            11.0,
                        ).color(d.tertiary))
                        .child(text(format!("已结束 {settled_count}")).font(type_xxs12(500.0)).color(d.tertiary))
                        .on_press(move |s: &mut State| {
                            let cur = s.jobs_settled_open.unwrap_or(live_jobs_empty(s));
                            s.jobs_settled_open = Some(!cur);
                        }),
                )
                .child(spacer())
                .child(
                    row()
                        .key("jobs-settled-clear")
                        .role("button")
                        .label("清空已结束任务")
                        .focusable(true)
                        .px(6.0)
                        .h(20.0)
                        .radius(4.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(text("清空").font(type_xxs12(400.0)).color(d.tertiary))
                        .on_press(move |s: &mut State| {
                            for id in &settled_ids {
                                s.cleared_job_ids.insert(id.clone());
                            }
                        }),
                ),
        );
        if settled_expanded {
            for j in &settled_jobs {
                panel = panel.child(render_job_row(s, j));
            }
        }
    }

    Popover::new("header-jobs-pop")
        .label("后台任务")
        .trigger(trigger)
        .open(s.jobs_popover_open)
        .placement(Placement::BottomEnd)
        .gutter(6.0)
        .padding(6.0)
        .child(rune_kit::popover::fit_scroll(panel))
        .on_close(|s: &mut State| s.jobs_popover_open = false)
        .build(&kit, layers)
        .role("button")
        .label(badge_text)
        .focusable(true)
        .focus_ring_radius(6.0)
        .on_press(|s: &mut State| {
            let next = !s.jobs_popover_open;
            close_all_popovers(s);
            s.jobs_popover_open = next;
        })
        .into()
}

fn live_jobs_empty(s: &State) -> bool {
    !s.jobs.iter().any(|j| j.status == "running" || j.status == "stopping")
}

fn render_job_row(s: &State, j: &crate::net::JobInfo) -> El {
    let d = dsw(s.dark);
    let expanded = s.job_expanded.as_deref() == Some(j.id.as_str());
    let is_live = j.status == "running" || j.status == "stopping";
    let status_text = format_job_duration(&j.status, j.detail.as_deref());
    let armed = s
        .job_kill_armed
        .as_ref()
        .is_some_and(|(id, _)| id == &j.id);
    let jid_exp = j.id.clone();
    let jid_kill = j.id.clone();
    let title = if j.label.is_empty() {
        j.id.clone()
    } else {
        j.label.clone()
    };

    let mut head = row()
        .w_full()
        .min_h(32.0)
        .px(8.0)
        .py(4.0)
        .gap(8.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.floating_hover)
        .child(
            row()
                .key(format!("job-exp-{}", j.id))
                .role("button")
                .label(if expanded {
                    format!("收起 {} 的实时输出", title)
                } else {
                    format!("展开 {} 的实时输出", title)
                })
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(icon(
                    if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT },
                    12.0,
                ).color(d.tertiary))
                .child(
                    el().w(6.0).h(6.0).radius(3.0).fill(match j.status.as_str() {
                        "running" => d.blue,
                        "stopping" => d.warn,
                        "completed" => d.success,
                        "failed" => d.error,
                        _ => d.idle,
                    }),
                )
                .child(text(title.clone()).font(type_xs13(500.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
                .child(
                    text(
                        j.progress
                            .as_deref()
                            .map(|p| format!("{p} · {status_text}"))
                            .unwrap_or(status_text),
                    )
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
                )
                .on_press(move |s: &mut State| {
                    if s.job_expanded.as_deref() == Some(jid_exp.as_str()) {
                        s.job_expanded = None;
                        s.job_output.clear();
                        s.job_output_lossy = false;
                        s.send(Cmd::UnfollowJob);
                    } else if let Some(sid) = s.selected.clone() {
                        s.job_expanded = Some(jid_exp.clone());
                        s.job_output.clear();
                        s.job_output_lossy = false;
                        s.send(Cmd::FollowJob {
                            session_id: sid,
                            job_id: jid_exp.clone(),
                        });
                    }
                }),
        );

    if j.status == "running" {
        head = head.child(
            row()
                .key(format!("job-kill-{}", j.id))
                .role("button")
                .label(if armed {
                    "确认停止".to_string()
                } else {
                    format!("停止任务 {title}")
                })
                .focusable(true)
                .h(22.0)
                .px(8.0)
                .radius(5.0)
                .center_y()
                .fill(if armed { d.error } else { d.hover_danger })
                .child(
                    text(if armed { "确认停止" } else { "停止" })
                        .font(type_xxs12(500.0))
                        .color(if armed { d.toast_label } else { d.error }),
                )
                .on_press(move |s: &mut State| {
                    if s.job_kill_armed.as_ref().is_some_and(|(id, _)| id == &jid_kill) {
                        s.job_kill_armed = None;
                        if let Some(sid) = s.selected.clone() {
                            s.send(Cmd::KillJob {
                                session_id: sid,
                                job_id: jid_kill.clone(),
                            });
                        }
                    } else {
                        s.job_kill_armed = Some((jid_kill.clone(), s.last_clock + 4.0));
                    }
                }),
        );
    }

    let mut card = col().w_full().child(head);
    if expanded {
        let out_txt = if s.job_output.is_empty() {
            if is_live { "等待输出…".to_string() } else { "（无输出）".to_string() }
        } else if s.job_output_lossy {
            format!("……较早的输出已丢弃……\n{}", s.job_output)
        } else {
            s.job_output.clone()
        };
        card = card.child(
            col()
                .w_full()
                .ml(8.0)
                .mr(8.0)
                .mb(4.0)
                .px(8.0)
                .py(8.0)
                .radius(6.0)
                .fill(d.code_bg)
                .border(0.5, d.border_l2)
                .max_h(160.0)
                .scroll(rune::ScrollSpec { stick_bottom: true })
                .child(
                    text(out_txt)
                        .font(tok::TextStyle::new(11.5, 400.0).mono().lh(16.0))
                        .color(d.secondary)
                        .wrap()
                        .selectable(true),
                ),
        );
    }
    card.into()
}

/// 活跃会话顶栏（子智能体面包屑 + 子智能体徽标 Popover + AgentPresetLabel + 对话/轨迹 Tab + JobList + OpenInApp + `...` + 右侧栏开关）。
pub(crate) fn session_header(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let cur_tab = s.view_tab();
    let right_open = s.right_sidebar_expanded();

    let title = if !s.timeline.title.is_empty() {
        s.timeline.title.clone()
    } else if let Some(id) = &s.selected {
        format!("会话 {}", &id[..id.len().min(12)])
    } else {
        "未选择会话".to_string()
    };

    // 1. 左侧：多级 subagent 面包屑 + 当前标题 + 子智能体数量徽标 + 只读 preset 标签
    let mut left = row().gap(8.0).center_y().grow(1.0).min_w(0.0);
    if let Some(sid) = &s.selected {
        for (aid, atitle) in ancestor_chain(s, sid) {
            left = left.child(
                row()
                    .key(format!("crumb-{aid}"))
                    .role("button")
                    .label(format!("返回父会话 {atitle}"))
                    .focusable(true)
                    .h(24.0)
                    .px(6.0)
                    .gap(4.0)
                    .radius(6.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(text(atitle).font(type_xs13(400.0)).color(d.secondary).truncate())
                    .child(icon(&icons::CHEVRON_RIGHT, 11.0).color(d.caption))
                    .on_press(move |s: &mut State| s.select_session(aid.clone())),
            );
        }
    }
    let mut title_el = text(title).font(type_s14(500.0)).color(d.text).truncate().min_w(0.0);
    if right_open {
        title_el = title_el.max_w(108.0);
    }
    left = left.child(title_el);

    // 子智能体数量徽标：优先用 timeline.subagents，补充 s.sessions 里的直属子会话
    if let Some(sid) = &s.selected {
        let mut child_rows: Vec<(String, String, String, bool)> = Vec::new();
        for e in &s.timeline.subagents {
            let running = s.sessions.iter().find(|x| x.id == e.id).is_some_and(|x| x.running);
            let lbl = if e.label.is_empty() {
                format!("子智能体 {}", &e.id[..e.id.len().min(8)])
            } else {
                e.label.clone()
            };
            child_rows.push((e.id.clone(), lbl, e.mode.clone(), running));
        }
        for x in &s.sessions {
            if x.parent_id == *sid && !child_rows.iter().any(|c| c.0 == x.id) {
                let lbl = if x.title.is_empty() {
                    format!("子智能体 {}", &x.id[..x.id.len().min(8)])
                } else {
                    x.title.clone()
                };
                child_rows.push((x.id.clone(), lbl, "unknown".to_string(), x.running));
            }
        }
        if !child_rows.is_empty() {
            let any_running = child_rows.iter().any(|c| c.3);
            let count = child_rows.len();
            let badge_label = if any_running {
                format!("{count} 个子智能体，正在运行")
            } else {
                format!("{count} 个子智能体")
            };
            let trigger = row()
                .key("subagent-badge-vis")
                .h(22.0)
                .px(7.0)
                .gap(5.0)
                .radius(6.0)
                .center_y()
                .fill(if s.subagent_popover_open { d.hover } else { d.module_platform })
                .hover_fill(d.hover)
                .child(el().w(6.0).h(6.0).radius(3.0).fill(if any_running { d.blue } else { d.caption }))
                .child(
                    text(if right_open {
                        format!("子体 {count}")
                    } else {
                        format!("{count} 个子智能体")
                    })
                    .font(type_xxs12(500.0))
                    .color(d.secondary),
                )
                .child(icon(&icons::CHEVRON_DOWN, 11.0).color(d.tertiary));

            let mut sub_menu = col().w(260.0).py(4.0).gap(2.0);
            for (cid, clbl, mode, running) in child_rows {
                let mode_tag = match mode.as_str() {
                    "one-shot" => "一次性",
                    "continuable" => "可继续",
                    _ => "子会话",
                };
                let cid_jump = cid.clone();
                let cid_side = cid.clone();
                let clbl_side = clbl.clone();
                let mode_side = mode.clone();
                sub_menu = sub_menu.child(
                    row()
                        .w_full()
                        .h(30.0)
                        .px(4.0)
                        .gap(4.0)
                        .center_y()
                        .child(
                            row()
                                .key(format!("sub-jump-{cid}"))
                                .role("button")
                                .label(format!("切换到子智能体 {clbl}"))
                                .focusable(true)
                                .grow(1.0)
                                .min_w(0.0)
                                .h(28.0)
                                .px(6.0)
                                .gap(6.0)
                                .radius(6.0)
                                .center_y()
                                .hover_fill(d.floating_hover)
                                .child(el().w(6.0).h(6.0).radius(3.0).fill(if running { d.blue } else { d.idle }))
                                .child(text(clbl).font(type_xs13(400.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
                                .child(text(mode_tag).font(type_xxs12(400.0)).color(d.caption))
                                .on_press(move |s: &mut State| {
                                    s.subagent_popover_open = false;
                                    s.select_session(cid_jump.clone());
                                }),
                        )
                        .child(
                            row()
                                .key(format!("sub-side-{cid}"))
                                .role("button")
                                .label("在侧边栏打开")
                                .focusable(true)
                                .w(24.0)
                                .h(24.0)
                                .radius(5.0)
                                .center()
                                .hover_fill(d.floating_hover)
                                .child(icon(&icons::PANEL_RIGHT, 13.0).color(d.secondary))
                                .on_press(move |s: &mut State| {
                                    s.subagent_popover_open = false;
                                    s.open_subagent_tab(cid_side.clone(), clbl_side.clone(), mode_side.clone());
                                }),
                        ),
                );
            }
            left = left.child(
                Popover::new("subagent-list-pop")
                    .label("子智能体列表")
                    .trigger(trigger)
                    .open(s.subagent_popover_open)
                    .placement(Placement::BottomStart)
                    .gutter(6.0)
                    .padding(4.0)
                    .child(rune_kit::popover::fit_scroll(sub_menu))
                    .on_close(|s: &mut State| s.subagent_popover_open = false)
                    .build(&kit, layers)
                    .role("button")
                    .label(badge_label)
                    .focusable(true)
                    .focus_ring_radius(6.0)
                    .on_press(|s: &mut State| {
                        let next = !s.subagent_popover_open;
                        close_all_popovers(s);
                        s.subagent_popover_open = next;
                    }),
            );
        }
    }

    // 只读 AgentPresetLabel（会话启动后展示，不可编辑）
    if let Some(pid) = &s.timeline.agent_preset {
        let pname = s
            .agent_presets
            .iter()
            .find(|p| &p.0 == pid)
            .map(|p| if p.1.is_empty() { p.0.clone() } else { p.1.clone() })
            .unwrap_or_else(|| pid.clone());
        left = left.child(
            row()
                .h(22.0)
                .px(6.0)
                .gap(4.0)
                .center_y()
                .child(icon(&icons::AGENT_PRESET, 13.0).color(d.tertiary))
                .child(text(pname).font(type_xxs12(400.0)).color(d.tertiary)),
        );
    }

    // 2. 右侧动作簇：连接状态 + JobList + OpenInApp + `...` 菜单 + 右侧栏开关
    let cwd = s.current_cwd();
    let (default_app_id, default_app_label, default_app_icon) = open_app_trigger_view(s);
    let cwd_main = cwd.clone();
    let app_main = default_app_id.clone();

    let mut open_app_main = row()
        .key("open-in-explorer")
        .role("button")
        .label(format!("用 {default_app_label} 打开"))
        .focusable(!cwd.is_empty())
        .h(24.0)
        .pl(7.0)
        .pr(if right_open { 7.0 } else { 6.0 })
        .gap(5.0)
        .center_y()
        .hover_fill(d.hover)
        .child(match &default_app_icon {
            Some(px) => el().w(13.0).h(13.0).pixels(px).into(),
            None => icon(&icons::FOLDER_CLOSE, 13.0).color(d.secondary).into(),
        });
    if !right_open {
        open_app_main = open_app_main.child(text(default_app_label).font(type_xxs12(400.0)).color(d.text));
    }
    let open_in_app_split = row()
        .key("open-in-app-split")
        .h(24.0)
        .center_y()
        .radius(6.0)
        .border(0.5, d.border_l4)
        .child(open_app_main.on_press(move |s: &mut State| {
            launch_open_in_app(s, &app_main, &cwd_main);
        }))
        .child(el().w(0.5).h(14.0).fill(d.border_l4))
        .child({
            let chev_trigger = row()
                .key("open-in-app-more-vis")
                .w(20.0)
                .h(24.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::CHEVRON_DOWN, 10.0).color(d.secondary));

            let mut app_menu = col().w(210.0).py(4.0).gap(1.0);
            if s.open_in_apps.is_empty() {
                for (aid, albl) in [
                    ("explorer", "文件资源管理器"),
                    ("vscode", "VS Code"),
                    ("cursor", "Cursor"),
                    ("gitbash", "Git Bash"),
                ] {
                    let cwd_c = cwd.clone();
                    app_menu = app_menu.child(
                        row()
                            .key(format!("open-app-{aid}"))
                            .role("button")
                            .label(albl)
                            .focusable(true)
                            .w_full()
                            .h(28.0)
                            .px(10.0)
                            .gap(8.0)
                            .radius(6.0)
                            .center_y()
                            .hover_fill(d.floating_hover)
                            .child(icon(&icons::FOLDER_OPEN, 13.0).color(d.secondary))
                            .child(text(albl).font(type_xs13(400.0)).color(d.text))
                            .on_press(move |s: &mut State| {
                                s.open_in_app_open = false;
                                s.open_in_app_choice = aid.to_string();
                                launch_open_in_app(s, aid, &cwd_c);
                            }),
                    );
                }
            } else {
                for app in &s.open_in_apps {
                    let aid = app.id.clone();
                    let albl = icons::open_in_app_label(&aid).to_string();
                    let px = app
                        .icon_png
                        .as_deref()
                        .and_then(|bytes| icons::cached_png_icon(&aid, bytes));
                    let cwd_c = cwd.clone();
                    let on = default_app_id == aid;
                    let mut opt = row()
                        .key(format!("open-app-{aid}"))
                        .role("button")
                        .label(albl.clone())
                        .focusable(true)
                        .w_full()
                        .h(28.0)
                        .px(10.0)
                        .gap(8.0)
                        .radius(6.0)
                        .center_y()
                        .hover_fill(d.floating_hover)
                        .child(match &px {
                            Some(p) => el().w(14.0).h(14.0).pixels(p).into(),
                            None => icon(&icons::FOLDER_CLOSE, 13.0).color(d.secondary).into(),
                        })
                        .child(text(albl).font(type_xs13(400.0)).color(d.text).grow(1.0).min_w(0.0));
                    if on {
                        opt = opt.child(icon(&icons::CHECK, 12.0).color(d.blue));
                    }
                    app_menu = app_menu.child(opt.on_press(move |s: &mut State| {
                        s.open_in_app_open = false;
                        s.open_in_app_choice = aid.clone();
                        save_and_launch(s, &aid, &cwd_c);
                    }));
                }
            }
            Popover::new("open-in-app-pop")
                .label("更多打开方式")
                .trigger(chev_trigger)
                .open(s.open_in_app_open)
                .placement(Placement::BottomEnd)
                .gutter(6.0)
                .padding(4.0)
                .child(rune_kit::popover::fit_scroll(app_menu))
                .on_close(|s: &mut State| s.open_in_app_open = false)
                .build(&kit, layers)
                .role("button")
                .label("更多打开方式")
                .focusable(true)
                .focus_ring_radius(6.0)
                .on_press(|s: &mut State| {
                    let next = !s.open_in_app_open;
                    close_all_popovers(s);
                    s.open_in_app_open = next;
                    if next && s.open_in_apps.is_empty() {
                        s.send(Cmd::FetchOpenInApps);
                    }
                })
        });

    let more_trigger = row()
        .key("header-more-btn-vis")
        .w(26.0)
        .h(26.0)
        .radius(6.0)
        .center()
        .hover_fill(d.hover)
        .fill(if s.header_more_open { d.hover } else { Color::TRANSPARENT })
        .child(icon(&icons::ELLIPSIS, 14.0).color(d.secondary));

    let more_menu = col()
        .w(180.0)
        .py(4.0)
        .gap(1.0)
        .child(
            row()
                .key("header-more-fork")
                .role("button")
                .label("分叉会话")
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::BRANCH, 13.0).color(d.secondary))
                .child(text("分叉会话").font(type_xs13(400.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.header_more_open = false;
                    if let Some(sid) = s.selected.clone() {
                        s.send(Cmd::ForkSession { session_id: sid, at_seq: None });
                    }
                }),
        )
        .child(
            row()
                .key("header-more-export")
                .role("button")
                .label("导出会话日志")
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::DOWNLOAD, 13.0).color(d.secondary))
                .child(text("导出会话日志").font(type_xs13(400.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.header_more_open = false;
                    if let Some(sid) = s.selected.clone() {
                        let base = std::env::var("USERPROFILE")
                            .map(std::path::PathBuf::from)
                            .unwrap_or_else(|_| std::env::temp_dir())
                            .join("Downloads");
                        let dir = if base.is_dir() { base } else { std::env::temp_dir() };
                        let short = &sid[..sid.len().min(10)];
                        let dest = dir.join(format!("dsh-session-{short}.zip")).to_string_lossy().to_string();
                        s.send(Cmd::ExportSession { session_id: sid, dest_path: dest });
                    }
                }),
        )
        .child(
            row()
                .key("header-more-feedback")
                .role("button")
                .label("提交反馈")
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::EDIT, 13.0).color(d.secondary))
                .child(text("提交反馈").font(type_xs13(400.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.header_more_open = false;
                    s.feedback_dialog_open = true;
                }),
        );

    let more_btn = Popover::new("header-more-pop")
        .label("会话操作菜单")
        .trigger(more_trigger)
        .open(s.header_more_open)
        .placement(Placement::BottomEnd)
        .gutter(6.0)
        .padding(4.0)
        .child(more_menu)
        .on_close(|s: &mut State| s.header_more_open = false)
        .build(&kit, layers)
        .role("button")
        .label("更多会话操作")
        .focusable(s.selected.is_some())
        .focus_ring_radius(6.0)
        .on_press(|s: &mut State| {
            if s.selected.is_none() {
                return;
            }
            let next = !s.header_more_open;
            close_all_popovers(s);
            s.header_more_open = next;
        });

    let right_sidebar_btn = row()
        .key("header-right-sidebar")
        .role("button")
        .label(if right_open { "收起右侧栏" } else { "打开右侧栏" })
        .focusable(true)
        .w(26.0)
        .h(26.0)
        .radius(6.0)
        .center()
        .hover_fill(d.hover)
        .fill(if right_open { d.hover } else { Color::TRANSPARENT })
        .child(icon(&icons::PANEL_RIGHT, 15.0).color(if right_open { d.text } else { d.secondary }))
        .on_press(|s: &mut State| s.toggle_right_sidebar());

    let status_el = if matches!(s.conn, Conn::Ready(_)) {
        el().w(0.0).h(0.0).into()
    } else {
        text(conn_label(s)).font(type_xxs12(400.0)).color(d.tertiary)
    };

    let top_row = row()
        .w_full()
        .h(46.0)
        .px(if right_open { 12.0 } else { 18.0 })
        .gap(if right_open { 6.0 } else { 8.0 })
        .center_y()
        .child(left)
        .child(status_el)
        .child(jobs_popover_action(s, layers))
        .child(open_in_app_split)
        .child(more_btn)
        .child(right_sidebar_btn);

    let tab_row = row()
        .w_full()
        .h(34.0)
        .px(18.0)
        .gap(18.0)
        .center_y()
        .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l1)
        .child(
            row()
                .key("tab-chat")
                .role("button")
                .label("对话")
                .focusable(true)
                .px(4.0)
                .h_full()
                .center_y()
                .child(
                    col()
                        .gap(4.0)
                        .child(
                            text("对话")
                                .font(type_xs13(500.0))
                                .color(if cur_tab == ViewTab::Conversation { d.blue } else { d.tertiary }),
                        )
                        .child(el().w_full().h(2.0).fill(if cur_tab == ViewTab::Conversation {
                            d.blue
                        } else {
                            Color::TRANSPARENT
                        })),
                )
                .on_press(|s: &mut State| {
                    s.set_view_tab(ViewTab::Conversation);
                }),
        )
        .child(
            row()
                .key("tab-trajectory")
                .role("button")
                .label("轨迹")
                .focusable(true)
                .px(4.0)
                .h_full()
                .center_y()
                .child(
                    col()
                        .gap(4.0)
                        .child(
                            text("轨迹")
                                .font(type_xs13(500.0))
                                .color(if cur_tab == ViewTab::Trajectory { d.blue } else { d.tertiary }),
                        )
                        .child(el().w_full().h(2.0).fill(if cur_tab == ViewTab::Trajectory {
                            d.blue
                        } else {
                            Color::TRANSPARENT
                        })),
                )
                .on_press(|s: &mut State| {
                    s.set_view_tab(ViewTab::Trajectory);
                }),
        );

    col().w_full().child(top_row).child(tab_row).into()
}

fn save_and_launch(s: &mut State, app_id: &str, cwd: &str) {
    crate::save_settings(s);
    launch_open_in_app(s, app_id, cwd);
}
