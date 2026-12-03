//! 顶部会话栏与 Blank Hero 视觉壳（1:1 复刻 @deepseek-ai/dsh-client-ui-conversation /
//! dsh-client-ui-workspace / dsh-client-ui-agent-preset / dsh-client-ui-open-in-app / dsh-client-ui-jobs）。

use crate::composer;
use crate::icons;
use crate::net::Cmd;
use crate::theme::{dsw, dsw_kit, type_s14, type_xs13, type_xxs12};
use crate::{Conn, State, ViewTab, close_all_popovers, conn_label};
use rune::tok;
use rune::{Color, El, col, el, icon, row, spacer, text};
use rune_kit::{Placement, Popover};

fn localized_preset_name(id: &str, name: &str, locale: &str) -> String {
    match id.to_ascii_lowercase().as_str() {
        "standard" => crate::i18n::tr(locale, "标准模式", "Standard mode").to_string(),
        "ptc" => crate::i18n::tr(locale, "PTC 模式", "PTC mode").to_string(),
        "minimal" => crate::i18n::tr(locale, "极简模式", "Minimal mode").to_string(),
        "cordis" => crate::i18n::tr(locale, "创造模式", "Creator mode").to_string(),
        _ => {
            if !name.is_empty() {
                name.to_string()
            } else {
                id.to_string()
            }
        }
    }
}

fn session_title_for(s: &State, id: &str) -> String {
    if s.selected.as_deref() == Some(id) && !s.timeline.title.is_empty() {
        return s.timeline.title.clone();
    }
    let short_id = |raw: &str| {
        if crate::i18n::is_en(&s.locale) {
            format!("Chat {}", &raw[..raw.len().min(8)])
        } else {
            format!("会话 {}", &raw[..raw.len().min(8)])
        }
    };
    s.sessions
        .iter()
        .find(|x| x.id == id)
        .map(|x| {
            if !x.title.is_empty() {
                x.title.clone()
            } else {
                short_id(&x.id)
            }
        })
        .unwrap_or_else(|| short_id(id))
}

fn ancestor_chain(s: &State, start_id: &str) -> Vec<(String, String)> {
    let mut chain = Vec::new();
    let mut cur = s
        .sessions
        .iter()
        .find(|x| x.id == start_id && x.is_subagent())
        .map(|x| x.parent_id.clone())
        .unwrap_or_default();
    let mut guard = 0usize;
    while !cur.is_empty() && guard < 12 {
        guard += 1;
        chain.push((cur.clone(), session_title_for(s, &cur)));
        cur = s
            .sessions
            .iter()
            .find(|x| x.id == cur && x.is_subagent())
            .map(|x| x.parent_id.clone())
            .unwrap_or_default();
    }
    chain.reverse();
    chain
}

fn workspace_display_name(w: &crate::net::WorkspaceInfo, locale: &str) -> String {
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
        crate::i18n::tr(locale, "默认工作区", "Default Workspace").to_string()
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
            return workspace_display_name(ws, &s.locale);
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
    crate::i18n::tr(&s.locale, "选择工作区", "Select workspace").to_string()
}

fn switch_to_workspace(s: &mut State, workspace_id: String) {
    s.hero_workspace_open = false;
    s.create_or_reuse_blank_in_workspace(&workspace_id);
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
        .child(
            icon(
                if active_ws_id.is_some() {
                    &icons::FOLDER_OPEN
                } else {
                    &icons::FOLDER_CLOSE
                },
                16.0,
            )
            .color(d.text),
        )
        .child(text(ws_label).font(type_xs13(500.0)).color(d.text))
        .child(icon(&icons::CHEVRON_DOWN, 14.0).color(d.tertiary));

    let mut ws_menu = col().w(260.0).max_h(360.0).shrink().min_h(0.0).py(4.0).gap(2.0);
    if s.workspaces.is_empty() {
        ws_menu = ws_menu.child(
            row().px(10.0).py(6.0).child(
                text(crate::i18n::tr(&s.locale, "暂无已注册工作区", "No registered workspaces"))
                    .font(type_xxs12(400.0))
                    .color(d.tertiary),
            ),
        );
    } else {
        let mut ws_list = col().w_full().gap(1.0);
        for w in &s.workspaces {
            let wid = w.id.clone();
            let title = workspace_display_name(w, &s.locale);
            let on = active_ws_id.as_deref() == Some(wid.as_str());
            let switch_lbl = if crate::i18n::is_en(&s.locale) {
                format!("Switch to workspace {title}")
            } else {
                format!("切换到工作区 {title}")
            };
            let mut item = row()
                .key(format!("hero-ws-opt-{wid}"))
                .role("button")
                .label(switch_lbl)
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
                .label(crate::i18n::tr(&s.locale, "打开默认工作区", "Open default workspace"))
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::FOLDER_OPEN, 14.0).color(d.secondary))
                .child(text(crate::i18n::tr(&s.locale, "使用默认工作区", "Use default workspace")).font(type_xs13(400.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.hero_workspace_open = false;
                    s.send(Cmd::InitializeDefaultWorkspace);
                }),
        )
        .child(
            row()
                .key("hero-ws-add")
                .role("button")
                .label(crate::i18n::tr(&s.locale, "添加工作区…", "Add workspace…"))
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::PROJECT_ADD, 14.0).color(d.secondary))
                .child(text(crate::i18n::tr(&s.locale, "添加工作区…", "Add workspace…")).font(type_xs13(400.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.hero_workspace_open = false;
                    s.open_dir_picker(crate::settings_view::DirPickerTarget::SetNewSessionCwd);
                }),
        );

    let ws_chip = Popover::new("hero-workspace-pop")
        .label(crate::i18n::tr(&s.locale, "选择工作区", "Select workspace"))
        .trigger(ws_trigger)
        .open(s.hero_workspace_open)
        .placement(Placement::BottomStart)
        .gutter(6.0)
        .padding(4.0)
        .child(ws_menu)
        .on_close(|s: &mut State| s.hero_workspace_open = false)
        .build(&kit, layers)
        .role("button")
        .label(crate::i18n::tr(&s.locale, "选择工作区", "Select workspace"))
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
            .find(|p| p.id == cur_preset)
            .map(|p| localized_preset_name(&p.id, &p.name, &s.locale))
            .unwrap_or_else(|| localized_preset_name(cur_preset, cur_preset, &s.locale))
    } else {
        s.agent_presets
            .iter()
            .find(|p| p.is_default)
            .map(|p| localized_preset_name(&p.id, &p.name, &s.locale))
            .unwrap_or_else(|| localized_preset_name("standard", "Standard mode", &s.locale))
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
                .child(
                    text(crate::i18n::tr(&s.locale, "预设目录加载中…", "Loading presets…"))
                        .font(type_xs13(400.0))
                        .color(d.secondary),
                ),
        );
    } else {
        for p in &s.agent_presets {
            let pid = &p.id;
            let pname = &p.name;
            let pdesc = &p.description;
            let is_default = p.is_default;
            let is_broken = p.broken.is_some();
            let pid_c = pid.clone();
            let on = cur_preset == pid || (cur_preset.is_empty() && is_default);
            let title = localized_preset_name(pid, pname, &s.locale);
            let aria = if is_broken {
                if crate::i18n::is_en(&s.locale) {
                    format!("{title} (broken agent preset)")
                } else {
                    format!("{title}（异常 agent 预设）")
                }
            } else if crate::i18n::is_en(&s.locale) {
                format!("{title} (agent preset)")
            } else {
                format!("{title}（agent 预设）")
            };
            let mut item = row()
                .key(format!("hero-preset-opt-{pid}"))
                .role("button")
                .label(aria)
                .focusable(!is_broken)
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(if is_broken { Color::TRANSPARENT } else { d.floating_hover })
                .fill(if on && !is_broken { d.floating_hover } else { Color::TRANSPARENT })
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(title)
                                .font(type_xs13(500.0))
                                .color(if is_broken { d.tertiary } else { d.text }),
                        )
                        .child(if let Some(reason) = &p.broken {
                            text(reason.clone()).font(type_xxs12(400.0)).color(d.error).wrap()
                        } else if pdesc.is_empty() {
                            el().w(0.0).h(0.0).into()
                        } else {
                            text(pdesc.clone()).font(type_xxs12(400.0)).color(d.caption).wrap()
                        }),
                );
            if is_broken {
                item = item.child(
                    row()
                        .h(18.0)
                        .px(6.0)
                        .radius(4.0)
                        .center_y()
                        .fill(d.error_bg)
                        .child(
                            text(crate::i18n::tr(&s.locale, "异常", "Broken"))
                                .font(type_xxs12(500.0))
                                .color(d.error),
                        ),
                );
            } else if on {
                item = item.child(icon(&icons::CHECK, 13.0).color(d.blue));
            }
            let item = if is_broken {
                item
            } else {
                item.on_press(move |s: &mut State| {
                    s.hero_preset_open = false;
                    s.staged_agent_preset = Some(pid_c.clone());
                    if let Some(sid) = s.selected.clone() {
                        s.send(Cmd::SelectAgentPreset { session_id: sid, preset: pid_c.clone() });
                    }
                })
            };
            preset_menu = preset_menu.child(item);
        }
    }

    let preset_chip = Popover::new("hero-preset-pop")
        .label(crate::i18n::tr(&s.locale, "Agent 预设", "Agent preset"))
        .trigger(preset_trigger)
        .open(s.hero_preset_open)
        .placement(Placement::BottomStart)
        .gutter(6.0)
        .padding(4.0)
        .child(
            col()
                .w(280.0)
                .max_h(360.0)
                .shrink()
                .min_h(0.0)
                .child(rune_kit::popover::fit_scroll(preset_menu)),
        )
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
    let mut hero_row = row()
        .w_full()
        .max_w(s.effective_composer_width())
        .gap(8.0)
        .center_y()
        .child(ws_chip);
    if s.developer_tools {
        hero_row = hero_row.child(preset_chip);
    }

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
                    text(crate::i18n::tr(&s.locale, "探索未至之境", "Into the Unknown"))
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
                        .mt(2.0)
                        .px(7.0)
                        .h(20.0)
                        .radius(10.0)
                        .center()
                        .fill(d.blue_bg)
                        .border(0.5, d.hover)
                        .child(
                            text(crate::i18n::tr(&s.locale, "预览版", "Preview"))
                                .font(crate::theme::type_xxs12(500.0))
                                .color(d.primary_bluish),
                        ),
                ),
        )
        .child(hero_row)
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
    let label = icons::open_in_app_label_for(&cur_id, &s.locale).to_string();
    let px = s
        .open_in_apps
        .iter()
        .find(|a| a.id == cur_id)
        .and_then(|a| a.icon_png.as_deref())
        .and_then(|bytes| icons::cached_png_icon(&cur_id, bytes));
    (cur_id, label, px)
}

pub(crate) fn launch_open_in_app(s: &mut State, app_id: &str, cwd: &str) {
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

fn format_job_duration_in(status: &str, detail: Option<&str>, locale: &str) -> String {
    match status {
        "running" => crate::i18n::tr(locale, "运行中", "Running").to_string(),
        "stopping" => crate::i18n::tr(locale, "正在停止", "Stopping").to_string(),
        "completed" => detail
            .map(|d| {
                if crate::i18n::is_en(locale) {
                    format!("Completed · {d}")
                } else {
                    format!("已完成 · {d}")
                }
            })
            .unwrap_or_else(|| crate::i18n::tr(locale, "已完成", "Completed").to_string()),
        "killed" => crate::i18n::tr(locale, "已取消", "Cancelled").to_string(),
        "failed" => detail
            .map(|d| {
                if crate::i18n::is_en(locale) {
                    format!("Failed · {d}")
                } else {
                    format!("已失败 · {d}")
                }
            })
            .unwrap_or_else(|| crate::i18n::tr(locale, "已失败", "Failed").to_string()),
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
    let en = crate::i18n::is_en(&s.locale);
    let badge_text = if right_open {
        if !live_jobs.is_empty() {
            if en { format!("{} jobs", live_jobs.len()) } else { format!("{} 任务", live_jobs.len()) }
        } else if en {
            format!("{visible_total} jobs")
        } else {
            format!("{visible_total} 任务")
        }
    } else if !live_jobs.is_empty() {
        if en {
            format!("{} background jobs running", live_jobs.len())
        } else {
            format!("{} 个后台任务运行中", live_jobs.len())
        }
    } else if en {
        format!("{visible_total} background jobs")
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
                .child(text(crate::i18n::tr(&s.locale, "进行中", "In progress")).font(type_xxs12(500.0)).color(d.tertiary)),
        );
        for j in &live_jobs {
            panel = panel.child(render_job_row(s, j));
        }
    }
    if !settled_jobs.is_empty() {
        let settled_count = settled_jobs.len();
        let settled_lbl = if en {
            format!("Settled {settled_count}")
        } else {
            format!("已结束 {settled_count}")
        };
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
                        .label(settled_lbl.clone())
                        .focusable(true)
                        .gap(4.0)
                        .center_y()
                        .child(icon(
                            if settled_expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT },
                            11.0,
                        ).color(d.tertiary))
                        .child(text(settled_lbl).font(type_xxs12(500.0)).color(d.tertiary))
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
                        .label(crate::i18n::tr(&s.locale, "清空已结束任务", "Clear settled jobs"))
                        .focusable(true)
                        .px(6.0)
                        .h(20.0)
                        .radius(4.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(text(crate::i18n::tr(&s.locale, "清空", "Clear")).font(type_xxs12(400.0)).color(d.tertiary))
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
        .label(crate::i18n::tr(&s.locale, "后台任务", "Background jobs"))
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
    let en = crate::i18n::is_en(&s.locale);
    let d = dsw(s.dark);
    let expanded = s.job_expanded.as_deref() == Some(j.id.as_str());
    let is_live = j.status == "running" || j.status == "stopping";
    let status_text = format_job_duration_in(&j.status, j.detail.as_deref(), &s.locale);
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
                    if en {
                        format!("Collapse live output for {title}")
                    } else {
                        format!("收起 {} 的实时输出", title)
                    }
                } else if en {
                    format!("Expand live output for {title}")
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
                    if en { "Confirm stop" } else { "确认停止" }.to_string()
                } else if en {
                    format!("Stop job {title}")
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
                    text(if armed {
                        if en { "Confirm stop" } else { "确认停止" }
                    } else if en {
                        "Stop"
                    } else {
                        "停止"
                    })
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
            if is_live {
                if en { "Waiting for output…" } else { "等待输出…" }.to_string()
            } else if en {
                "(No output)".to_string()
            } else {
                "（无输出）".to_string()
            }
        } else if s.job_output_lossy {
            if en {
                format!("……Earlier output truncated……\n{}", s.job_output)
            } else {
                format!("……较早的输出已丢弃……\n{}", s.job_output)
            }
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
        let short = &id[..id.len().min(12)];
        if crate::i18n::is_en(&s.locale) {
            format!("Chat {short}")
        } else {
            format!("会话 {short}")
        }
    } else {
        crate::i18n::tr(&s.locale, "未选择会话", "No chat selected").to_string()
    };

    // 1. 左侧：多级 subagent 面包屑 + 当前标题 + 子智能体数量徽标 + 只读 preset 标签
    let mut left = row().gap(8.0).center_y().grow(1.0).min_w(0.0).clip_rounded(0.0);
    if let Some(sid) = &s.selected {
        for (aid, atitle) in ancestor_chain(s, sid) {
            let back_lbl = if crate::i18n::is_en(&s.locale) {
                format!("Back to parent chat {atitle}")
            } else {
                format!("返回父会话 {atitle}")
            };
            left = left.child(
                row()
                    .key(format!("crumb-{aid}"))
                    .role("button")
                    .label(back_lbl)
                    .focusable(true)
                    .h(24.0)
                    .px(6.0)
                    .gap(4.0)
                    .radius(6.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(text(atitle).font(type_xs13(400.0)).color(d.secondary).truncate())
                    .child(text("/").font(type_xs13(400.0)).color(d.caption))
                    .on_press(move |s: &mut State| s.select_session(aid.clone())),
            );
        }
    }
    let title_el = text(title)
        .font(type_s14(500.0))
        .color(d.text)
        .truncate()
        .shrink()
        .min_w(0.0);
    left = left.child(title_el);

    // 子智能体数量徽标：优先用 timeline.subagents，补充 s.sessions 里的直属子会话
    if let Some(sid) = &s.selected {
        let mut child_rows: Vec<(String, String, String, bool)> = Vec::new();
        let en = crate::i18n::is_en(&s.locale);
        let fallback_sub_name = |raw: &str| {
            let short = &raw[..raw.len().min(8)];
            if en { format!("Subagent {short}") } else { format!("子智能体 {short}") }
        };
        for e in &s.timeline.subagents {
            let running = s.sessions.iter().find(|x| x.id == e.id).is_some_and(|x| x.running);
            let lbl = if e.label.is_empty() {
                fallback_sub_name(&e.id)
            } else {
                e.label.clone()
            };
            child_rows.push((e.id.clone(), lbl, e.mode.clone(), running));
        }
        for x in &s.sessions {
            if x.is_subagent() && x.parent_id == *sid && !child_rows.iter().any(|c| c.0 == x.id) {
                let lbl = if x.title.is_empty() {
                    fallback_sub_name(&x.id)
                } else {
                    x.title.clone()
                };
                child_rows.push((x.id.clone(), lbl, "unknown".to_string(), x.running));
            }
        }
        if !child_rows.is_empty() {
            let any_running = child_rows.iter().any(|c| c.3);
            let count = child_rows.len();
            let badge_label = if en {
                if any_running {
                    format!("{count} subagents running")
                } else {
                    format!("{count} subagents")
                }
            } else if any_running {
                format!("{count} 个子智能体，正在运行")
            } else {
                format!("{count} 个子智能体")
            };
            let chip_lbl = if right_open {
                if en { format!("{count} sub") } else { format!("子体 {count}") }
            } else if en {
                format!("{count} subagents")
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
                    text(chip_lbl)
                        .font(type_xxs12(500.0))
                        .color(d.secondary),
                )
                .child(icon(&icons::CHEVRON_DOWN, 11.0).color(d.tertiary));

            let mut sub_menu = col().w(260.0).py(4.0).gap(2.0);
            for (cid, clbl, mode, running) in child_rows {
                let mode_tag = match mode.as_str() {
                    "one-shot" => crate::i18n::tr(&s.locale, "一次性", "One-shot"),
                    "continuable" => crate::i18n::tr(&s.locale, "可继续", "Continuable"),
                    _ => crate::i18n::tr(&s.locale, "子会话", "Sub-session"),
                };
                let switch_sub_lbl = if en {
                    format!("Switch to subagent {clbl}")
                } else {
                    format!("切换到子智能体 {clbl}")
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
                                .label(switch_sub_lbl)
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
                                .label(crate::i18n::tr(&s.locale, "在侧边栏打开", "Open in sidebar"))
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
                    .label(crate::i18n::tr(&s.locale, "子智能体列表", "Subagent list"))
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
            .find(|p| &p.id == pid)
            .map(|p| localized_preset_name(&p.id, &p.name, &s.locale))
            .unwrap_or_else(|| localized_preset_name(pid, pid, &s.locale));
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
    let show_open_in_app =
        !cwd.is_empty() && (!matches!(s.conn, Conn::Ready(_)) || !s.open_in_apps.is_empty());
    let open_in_app_el: Option<El> = if show_open_in_app {
        let (default_app_id, default_app_label, default_app_icon) = open_app_trigger_view(s);
        let cwd_main = cwd.clone();
        let app_main = default_app_id.clone();

        let open_in_lbl = if crate::i18n::is_en(&s.locale) {
            format!("Open in {default_app_label}")
        } else {
            format!("用 {default_app_label} 打开")
        };
        let open_app_main = row()
            .key("open-in-explorer")
            .role("button")
            .label(open_in_lbl.clone())
            .help(open_in_lbl)
            .focusable(true)
            .h(24.0)
            .px(7.0)
            .radius(4.0)
            .center_y()
            .hover_fill(d.hover)
            .child(match &default_app_icon {
                Some(px) => el().w(13.0).h(13.0).pixels(px).into(),
                None => icon(&icons::FOLDER_CLOSE, 13.0).color(d.secondary).into(),
            });
        Some(
            row()
                .key("open-in-app-split")
                .h(24.0)
                .center_y()
                .radius(4.0)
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
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CHEVRON_DOWN, 10.0).color(d.secondary));

                    let mut app_menu = col().w(220.0).py(4.0).gap(1.0);
                    if s.open_in_apps.is_empty() {
                        for (aid, albl) in [
                            ("explorer", crate::i18n::tr(&s.locale, "文件资源管理器", "File Explorer")),
                            ("vscode", "VS Code"),
                            ("cursor", "Cursor"),
                            ("gitbash", "Git Bash"),
                        ] {
                            let cwd_c = cwd.clone();
                            let on = default_app_id == aid;
                            let disp = if on {
                                format!("{albl}{}", crate::i18n::tr(&s.locale, "（默认）", " (Default)"))
                            } else {
                                albl.to_string()
                            };
                            let mut opt = row()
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
                                .child(text(disp).font(type_xs13(400.0)).color(d.text).grow(1.0).min_w(0.0));
                            if on {
                                opt = opt.child(icon(&icons::CHECK, 12.0).color(d.blue));
                            }
                            app_menu = app_menu.child(opt.on_press(move |s: &mut State| {
                                s.open_in_app_open = false;
                                s.open_in_app_choice = aid.to_string();
                                launch_open_in_app(s, aid, &cwd_c);
                            }));
                        }
                    } else {
                        for app in &s.open_in_apps {
                            let aid = app.id.clone();
                            let albl = icons::open_in_app_label_for(&aid, &s.locale).to_string();
                            let px = app
                                .icon_png
                                .as_deref()
                                .and_then(|bytes| icons::cached_png_icon(&aid, bytes));
                            let cwd_c = cwd.clone();
                            let on = default_app_id == aid;
                            let disp = if on {
                                format!("{albl}{}", crate::i18n::tr(&s.locale, "（默认）", " (Default)"))
                            } else {
                                albl.clone()
                            };
                            let mut opt = row()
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
                                .child(match &px {
                                    Some(p) => el().w(14.0).h(14.0).pixels(p).into(),
                                    None => icon(&icons::FOLDER_CLOSE, 13.0).color(d.secondary).into(),
                                })
                                .child(text(disp).font(type_xs13(400.0)).color(d.text).grow(1.0).min_w(0.0));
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
                        .label(crate::i18n::tr(&s.locale, "更多打开方式", "More open options"))
                        .trigger(chev_trigger)
                        .open(s.open_in_app_open)
                        .placement(Placement::BottomEnd)
                        .gutter(6.0)
                        .padding(4.0)
                        .child(rune_kit::popover::fit_scroll(app_menu))
                        .on_close(|s: &mut State| s.open_in_app_open = false)
                        .build(&kit, layers)
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "更多打开方式", "More open options"))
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
                })
                .into(),
        )
    } else {
        None
    };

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
                .label(crate::i18n::tr(&s.locale, "分叉会话", "Fork chat"))
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::BRANCH, 13.0).color(d.secondary))
                .child(text(crate::i18n::tr(&s.locale, "分叉会话", "Fork chat")).font(type_xs13(400.0)).color(d.text))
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
                .label(crate::i18n::tr(&s.locale, "导出会话日志", "Export chat log"))
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::DOWNLOAD, 13.0).color(d.secondary))
                .child(text(crate::i18n::tr(&s.locale, "导出会话日志", "Export chat log")).font(type_xs13(400.0)).color(d.text))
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
                .label(crate::i18n::tr(&s.locale, "提交反馈", "Submit feedback"))
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.floating_hover)
                .child(icon(&icons::EDIT, 13.0).color(d.secondary))
                .child(text(crate::i18n::tr(&s.locale, "提交反馈", "Submit feedback")).font(type_xs13(400.0)).color(d.text))
                .on_press(|s: &mut State| {
                    s.header_more_open = false;
                    s.feedback_dialog_open = true;
                }),
        );

    let more_btn = Popover::new("header-more-pop")
        .label(crate::i18n::tr(&s.locale, "会话操作菜单", "Chat actions menu"))
        .trigger(more_trigger)
        .open(s.header_more_open)
        .placement(Placement::BottomEnd)
        .gutter(6.0)
        .padding(4.0)
        .child(more_menu)
        .on_close(|s: &mut State| s.header_more_open = false)
        .build(&kit, layers)
        .role("button")
        .label(crate::i18n::tr(&s.locale, "更多会话操作", "More chat actions"))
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
        .label(if right_open {
            crate::i18n::tr(&s.locale, "收起右侧栏", "Collapse right sidebar")
        } else {
            crate::i18n::tr(&s.locale, "打开右侧栏", "Expand right sidebar")
        })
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

    let mut top_row = row()
        .w_full()
        .h(46.0)
        .px(if right_open { 12.0 } else { 20.0 })
        .gap(if right_open { 6.0 } else { 8.0 })
        .center_y()
        .clip_rounded(0.0)
        .child(left)
        .child(status_el)
        .child(jobs_popover_action(s, layers));
    if let Some(open_el) = open_in_app_el {
        top_row = top_row.child(open_el);
    }
    top_row = top_row.child(more_btn).child(right_sidebar_btn);

    if !s.developer_tools {
        return top_row
            .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l3)
            .into();
    }

    let chat_tab_lbl = crate::i18n::tr(&s.locale, "对话", "Chat");
    let traj_tab_lbl = crate::i18n::tr(&s.locale, "轨迹", "Trajectory");
    let tab_row = row()
        .w_full()
        .h(34.0)
        .px(20.0)
        .gap(36.0)
        .center_y()
        .border_sides([0.0, 0.0, 0.5, 0.0], d.border_l3)
        .child(
            row()
                .key("tab-chat")
                .role("button")
                .label(chat_tab_lbl)
                .focusable(true)
                .px(4.0)
                .h_full()
                .center_y()
                .child(
                    col()
                        .gap(4.0)
                        .child(
                            text(chat_tab_lbl)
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
                .label(traj_tab_lbl)
                .focusable(true)
                .px(4.0)
                .h_full()
                .center_y()
                .child(
                    col()
                        .gap(4.0)
                        .child(
                            text(traj_tab_lbl)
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
