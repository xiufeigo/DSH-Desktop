//! 左侧边栏、Workspace 树、会话行、内联搜索、视图选项与底部账号菜单（1:1 复刻官方）。

use crate::icons;
use crate::net::{self, Cmd, SessionInfo};
use crate::theme::{
    dsw, dsw_kit, type_s14, type_s14_row, type_t10, type_t11, type_xs13, type_xxs12,
};
use crate::{
    ArchivedFilter, Conn, SessionOrderBy, State, WorkspaceGroupBy, commit_rename,
    commit_ws_rename, rel_time_compact_in, save_settings,
};
use rune::{Color, El, LoopSpec, ScrollSpec, TextEdit, col, el, icon, row, spacer, text, text_input};
use rune_kit::{Menu, MenuItem, Placement};
use std::collections::{HashMap, HashSet};

const COLLAPSED_SESSION_LIMIT: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DotState {
    Idle,
    Ongoing,
    WarningApproval,
    WarningQuestion,
    Done,
}

fn session_dot_state(s: &State, info: &SessionInfo) -> DotState {
    if s.archived.contains(&info.id) || info.blank {
        return DotState::Idle;
    }
    if s.question_cards
        .iter()
        .any(|c| c.session_id == info.id && !c.submitted)
    {
        return DotState::WarningQuestion;
    }
    if s.waterfalls
        .iter()
        .any(|w| w.session_id == info.id && w.answered.is_none())
    {
        return DotState::WarningApproval;
    }
    let child_running = s
        .sessions
        .iter()
        .any(|c| c.parent_id == info.id && c.running);
    if info.running || child_running {
        return DotState::Ongoing;
    }
    if s.unread_done.contains(&info.id) {
        return DotState::Done;
    }
    DotState::Idle
}

fn state_dot_el(dot: DotState, dark: bool) -> El {
    let d = dsw(dark);
    match dot {
        DotState::Idle => el().w(16.0).h(20.0),
        DotState::Ongoing => el().w(16.0).h(20.0).center().child(
            icon(&icons::COMPACT, 14.0)
                .color(d.tertiary)
                .looping(LoopSpec::rotation(1.0)),
        ),
        DotState::WarningApproval | DotState::WarningQuestion => el()
            .w(16.0)
            .h(20.0)
            .center()
            .child(el().w(8.0).h(8.0).radius(4.0).fill(d.warn)),
        DotState::Done => el()
            .w(16.0)
            .h(20.0)
            .center()
            .child(el().w(8.0).h(8.0).radius(4.0).fill(d.success)),
    }
}

fn display_title_for(info: &SessionInfo, locale: &str) -> String {
    if info.blank {
        crate::i18n::tr(locale, "新会话", "New Chat").to_string()
    } else if info.title.is_empty() {
        crate::i18n::tr(locale, "未命名", "Untitled").to_string()
    } else {
        info.title.clone()
    }
}

fn display_ws_title_for(ws: &net::WorkspaceInfo, locale: &str) -> String {
    if ws.title == "default-workspace" {
        crate::i18n::tr(locale, "默认工作区", "Default Workspace").to_string()
    } else {
        ws.title.clone()
    }
}

/// workspace-tree 的近似层级：按注册路径的最近祖先关系深度优先展开。
/// 顺序仍以 host workspace 数组为同级稳定序（上游 nestWorkspaces 同原则）。
pub(crate) fn workspace_tree_layout(
    workspaces: &[net::WorkspaceInfo],
) -> (
    Vec<String>,
    HashMap<String, usize>,
    HashMap<String, Vec<String>>,
) {
    let norm = |path: &str| path.replace('\\', "/").trim_end_matches('/').to_string();
    let paths: Vec<String> = workspaces.iter().map(|w| norm(&w.path)).collect();
    let parent_of = |i: usize| -> Option<usize> {
        let mut best: Option<(usize, usize)> = None;
        let child = &paths[i];
        if child.is_empty() {
            return None;
        }
        for (j, cand) in paths.iter().enumerate() {
            if i == j || cand.is_empty() || cand.len() >= child.len() {
                continue;
            }
            if child.starts_with(cand)
                && child.as_bytes().get(cand.len()) == Some(&b'/')
                && best.is_none_or(|(_, blen)| cand.len() > blen)
            {
                best = Some((j, cand.len()));
            }
        }
        best.map(|(j, _)| j)
    };
    let mut roots: Vec<usize> = Vec::new();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); workspaces.len()];
    for i in 0..workspaces.len() {
        if let Some(p) = parent_of(i) {
            children[p].push(i);
        } else {
            roots.push(i);
        }
    }
    let mut order = Vec::with_capacity(workspaces.len());
    let mut depth = HashMap::with_capacity(workspaces.len());
    let mut children_map: HashMap<String, Vec<String>> = HashMap::new();
    fn visit(
        i: usize,
        d: usize,
        workspaces: &[net::WorkspaceInfo],
        children: &[Vec<usize>],
        order: &mut Vec<String>,
        depth: &mut HashMap<String, usize>,
        children_map: &mut HashMap<String, Vec<String>>,
    ) {
        let id = workspaces[i].id.clone();
        order.push(id.clone());
        depth.insert(id.clone(), d);
        let child_ids: Vec<String> = children[i]
            .iter()
            .map(|&c| workspaces[c].id.clone())
            .collect();
        if !child_ids.is_empty() {
            children_map.insert(id, child_ids);
        }
        for &c in &children[i] {
            visit(c, d + 1, workspaces, children, order, depth, children_map);
        }
    }
    for r in roots {
        visit(r, 0, workspaces, &children, &mut order, &mut depth, &mut children_map);
    }
    (order, depth, children_map)
}

fn session_row(
    s: &State,
    info: &SessionInfo,
    index: usize,
    indent: f32,
    layers: &mut Vec<El>,
) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let on = s.selected.as_deref() == Some(info.id.as_str());
    let title = display_title_for(info, &s.locale);

    // 运行中会话归档二段确认（无 modal 退化 path——后续 Wave 2 可升 Modal）。
    if s.archive_armed.as_deref() == Some(info.id.as_str()) {
        let id_yes = info.id.clone();
        return row()
            .key(format!("session-{index}"))
            .w_full()
            .h(32.0)
            .pl(8.0 + indent)
            .pr(8.0)
            .gap(6.0)
            .radius(12.0)
            .center_y()
            .fill(d.error_bg)
            .child(text(crate::i18n::tr(&s.locale, "归档？", "Archive?")).font(type_xxs12(500.0)).color(d.error))
            .child(spacer())
            .child(
                row()
                    .key(format!("arch-yes-{index}"))
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "确认归档", "Confirm archive"))
                    .focusable(true)
                    .h(22.0)
                    .px(8.0)
                    .radius(6.0)
                    .center_y()
                    .fill(d.error)
                    .child(text(crate::i18n::tr(&s.locale, "归档", "Archive")).font(type_xxs12(500.0)).color(Color::WHITE))
                    .on_press(move |s: &mut State| {
                        s.archive_armed = None;
                        s.pending_archive_toast = Some(id_yes.clone());
                        s.send(Cmd::ArchiveSession {
                            session_id: id_yes.clone(),
                            stop_activity: true,
                        });
                    }),
            )
            .child(
                row()
                    .key(format!("arch-no-{index}"))
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "取消归档", "Cancel archive"))
                    .focusable(true)
                    .h(22.0)
                    .px(6.0)
                    .radius(6.0)
                    .center_y()
                    .fill(d.hover)
                    .child(icon(&icons::CLOSE, 12.0).color(d.secondary))
                    .on_press(|s: &mut State| s.archive_armed = None),
            )
            .into();
    }

    // 行内重命名编辑态：保持 32px 高度零跳变。
    if s.renaming.as_deref() == Some(info.id.as_str()) {
        let id_commit = info.id.clone();
        let id_commit2 = info.id.clone();
        let field = text_input(&s.rename_edit, type_s14_row(400.0))
            .key(format!("rename-input-{index}"))
            .label(crate::i18n::tr(&s.locale, "重命名会话", "Rename chat"))
            .single_line()
            .grow(1.0)
            .min_w(0.0)
            .color(d.text)
            .on_edit(|s: &mut State| &mut s.rename_edit)
            .on_input_key(|s: &mut State, ev: &rune::KeyEvent, _tx| {
                if matches!(ev.key, rune::Key::Escape) {
                    s.renaming = None;
                    s.rename_edit = TextEdit::default();
                    return true;
                }
                false
            })
            .on_submit(move |s: &mut State, _tx| {
                commit_rename(s, &id_commit);
            });
        return row()
            .key(format!("session-{index}"))
            .w_full()
            .h(32.0)
            .pl(8.0 + indent)
            .pr(8.0)
            .gap(6.0)
            .radius(12.0)
            .center_y()
            .fill(d.hover)
            .border(0.5, d.blue)
            .child(field)
            .child(
                row()
                    .key(format!("rename-yes-{index}"))
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "确认重命名", "Confirm rename"))
                    .focusable(true)
                    .w(20.0)
                    .h(20.0)
                    .radius(4.0)
                    .center()
                    .fill(d.blue)
                    .child(icon(&icons::CHECK, 12.0).color(Color::WHITE))
                    .on_press(move |s: &mut State| commit_rename(s, &id_commit2)),
            )
            .child(
                row()
                    .key(format!("rename-no-{index}"))
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "取消重命名", "Cancel rename"))
                    .focusable(true)
                    .w(20.0)
                    .h(20.0)
                    .radius(4.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::CLOSE, 12.0).color(d.secondary))
                    .on_press(|s: &mut State| {
                        s.renaming = None;
                        s.rename_edit = TextEdit::default();
                    }),
            )
            .into();
    }

    let id_sel = info.id.clone();
    let id_hover = info.id.clone();
    let hovered = s.hovered_session.as_deref() == Some(info.id.as_str());
    let menu_open = s.session_menu_open.as_deref() == Some(info.id.as_str());
    let actions_visible = !info.blank && (hovered || menu_open);
    let is_pinned = s.pinned.iter().any(|x| x == &info.id);
    let is_archived = s.archived.contains(&info.id);
    let running = info.running;
    let is_child = !info.parent_id.is_empty();
    let dot = session_dot_state(s, info);

    let mut r = row()
        .key(format!("session-{index}"))
        .role("button")
        .label(title.clone())
        .w_full()
        .h(32.0)
        .pl(8.0 + indent + if is_child { 12.0 } else { 0.0 })
        .pr(8.0)
        .gap(0.0)
        .radius(12.0)
        .center_y()
        .fill(if on { d.hover } else { Color::TRANSPARENT })
        .hover_fill(d.hover)
        .child(state_dot_el(dot, s.dark));

    if is_child {
        r = r.child(
            text("↳ ")
                .font(type_xxs12(400.0))
                .color(d.tertiary),
        );
    }

    // 标题：官方 margin: 0 6px 0 4px，明暗主题均使用 label-primary（已归档用 label-caption）
    let title_color = if is_archived { d.caption } else { d.text };
    r = r.child(
        row()
            .grow(1.0)
            .min_w(0.0)
            .pl(4.0)
            .pr(6.0)
            .center_y()
            .child(
                text(title.clone())
                    .font(type_s14_row(400.0))
                    .color(title_color)
                    .truncate(),
            ),
    );

    if info.blank {
        // 官方 blank 占位行：无时间、无 hover 操作菜单
        return r
            .on_hover_change(move |s: &mut State, inside, _tx| {
                if inside {
                    s.hovered_session = Some(id_hover.clone());
                } else if s.hovered_session.as_deref() == Some(id_hover.as_str()) {
                    s.hovered_session = None;
                }
            })
            .on_press(move |s: &mut State| {
                s.select_session(id_sel.clone());
            })
            .into();
    }

    // 静止态右侧：时间戳 / 待审批标签 + 非交互 pinned 指示图标
    if !actions_visible {
        let (trailing_text, trailing_color) = match dot {
            DotState::WarningApproval => (crate::i18n::tr(&s.locale, "待审批", "Approval").to_string(), d.warn_label),
            DotState::WarningQuestion => (crate::i18n::tr(&s.locale, "待回答", "Question").to_string(), d.warn_label),
            _ => (rel_time_compact_in(info.updated_at, &s.locale), d.tertiary),
        };
        if !trailing_text.is_empty() {
            r = r.child(
                text(trailing_text)
                    .font(type_t10(400.0))
                    .color(trailing_color),
            );
        }
        if is_pinned && !is_archived {
            r = r.child(
                row()
                    .pl(6.0)
                    .center_y()
                    .child(icon(&icons::PIN_FILL, 14.0).color(d.caption)),
            );
        }
    }

    // 官方行尾「…」菜单 + hover 快捷按钮（已归档无置顶项）
    let id_menu = info.id.clone();
    let title_seed = if info.title.is_empty() {
        String::new()
    } else {
        info.title.clone()
    };
    let menu_trigger = if actions_visible {
        row()
            .key(format!("session-menu-visual-{index}"))
            .w(20.0)
            .h(20.0)
            .radius(4.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::ELLIPSIS, 16.0).color(d.tertiary))
    } else {
        el().key(format!("session-menu-trigger-{index}")).w(0.0).h(0.0)
    };

    let id_pin_menu = info.id.clone();
    let id_ren_menu = info.id.clone();
    let id_fork_menu = info.id.clone();
    let id_arch_menu = info.id.clone();
    let menu_a11y = if crate::i18n::is_en(&s.locale) {
        format!("Actions for chat “{title}”")
    } else {
        format!("会话“{title}”的操作")
    };
    let mut menu = Menu::new(format!("session-menu-{index}"))
        .label(menu_a11y.clone())
        .trigger(menu_trigger)
        .open(menu_open)
        .placement(Placement::BottomEnd)
        .min_width(172.0);
    if !is_archived {
        menu = menu.item(
            MenuItem::new(if is_pinned {
                crate::i18n::tr(&s.locale, "取消置顶", "Unpin chat")
            } else {
                crate::i18n::tr(&s.locale, "置顶会话", "Pin chat")
            })
                .key(format!("pin-item-{index}"))
                .lead(
                    icon(
                        if is_pinned {
                            &icons::PIN_OUTLINE
                        } else {
                            &icons::PIN_FILL
                        },
                        14.0,
                    )
                    .color(d.menu_icon),
                )
                .on_select(move |s: &mut State| {
                    s.session_menu_open = None;
                    if is_pinned {
                        s.send(Cmd::UnpinSession {
                            session_id: id_pin_menu.clone(),
                        });
                    } else {
                        s.send(Cmd::PinSession {
                            session_id: id_pin_menu.clone(),
                        });
                    }
                }),
        );
    }
    menu = menu
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "重命名", "Rename"))
                .key(format!("rename-item-{index}"))
                .lead(icon(&icons::EDIT, 14.0).color(d.menu_icon))
                .on_select(move |s: &mut State| {
                    s.session_menu_open = None;
                    s.renaming = Some(id_ren_menu.clone());
                    s.renaming_ws = None;
                    s.archive_armed = None;
                    let mut edit = TextEdit::default();
                    edit.insert(&title_seed);
                    let len = edit.text.len();
                    edit.set_selection(0, len);
                    s.rename_edit = edit;
                    s.pending_focus_key = Some(format!("rename-input-{index}"));
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "分叉会话", "Fork chat"))
                .key(format!("fork-item-{index}"))
                .lead(icon(&icons::BRANCH, 14.0).color(d.menu_icon))
                .on_select(move |s: &mut State| {
                    s.session_menu_open = None;
                    s.send(Cmd::ForkSession {
                        session_id: id_fork_menu.clone(),
                        at_seq: None,
                    });
                }),
        )
        .item(
            MenuItem::new(if is_archived {
                crate::i18n::tr(&s.locale, "取消归档", "Unarchive")
            } else {
                crate::i18n::tr(&s.locale, "归档会话", "Archive chat")
            })
                .key(format!("archive-item-{index}"))
                .lead(
                    icon(
                        if is_archived {
                            &icons::UNARCHIVE
                        } else {
                            &icons::ARCHIVE
                        },
                        14.0,
                    )
                    .color(d.menu_icon),
                )
                .on_select(move |s: &mut State| {
                    s.session_menu_open = None;
                    if is_archived {
                        s.send(Cmd::UnarchiveSession {
                            session_id: id_arch_menu.clone(),
                        });
                    } else if running {
                        s.archive_armed = Some(id_arch_menu.clone());
                    } else {
                        s.pending_archive_toast = Some(id_arch_menu.clone());
                        s.send(Cmd::ArchiveSession {
                            session_id: id_arch_menu.clone(),
                            stop_activity: false,
                        });
                    }
                }),
        );

    let menu_el = menu
        .on_close(|s: &mut State| s.session_menu_open = None)
        .build(&kit, layers)
        .role("button")
        .label(menu_a11y)
        .focusable(actions_visible)
        .on_press(move |s: &mut State| {
            if s.session_menu_open.as_deref() == Some(id_menu.as_str()) {
                s.session_menu_open = None;
            } else {
                s.session_menu_open = Some(id_menu.clone());
            }
        });

    let id_arch_quick = info.id.clone();
    let arch_quick_el = if actions_visible {
        row()
            .key(format!("arch-arm-{index}"))
            .role("button")
            .label(if is_archived {
                crate::i18n::tr(&s.locale, "取消归档", "Unarchive")
            } else {
                crate::i18n::tr(&s.locale, "归档会话", "Archive chat")
            })
            .focusable(true)
            .w(20.0)
            .h(20.0)
            .radius(4.0)
            .center()
            .hover_fill(d.hover)
            .child(
                icon(
                    if is_archived {
                        &icons::UNARCHIVE
                    } else {
                        &icons::ARCHIVE
                    },
                    14.0,
                )
                .color(d.tertiary),
            )
            .on_press(move |s: &mut State| {
                if is_archived {
                    s.send(Cmd::UnarchiveSession {
                        session_id: id_arch_quick.clone(),
                    });
                } else if running {
                    s.archive_armed = Some(id_arch_quick.clone());
                } else {
                    s.pending_archive_toast = Some(id_arch_quick.clone());
                    s.send(Cmd::ArchiveSession {
                        session_id: id_arch_quick.clone(),
                        stop_activity: false,
                    });
                }
            })
    } else {
        row().key(format!("arch-arm-{index}")).w(0.0).h(0.0)
    };

    let id_pin_quick = info.id.clone();
    let pin_quick_el = if actions_visible && !is_archived {
        row()
            .key(format!("pin-arm-{index}"))
            .role("button")
            .label(if is_pinned {
                crate::i18n::tr(&s.locale, "取消置顶会话", "Unpin chat")
            } else {
                crate::i18n::tr(&s.locale, "置顶会话", "Pin chat")
            })
            .focusable(true)
            .w(20.0)
            .h(20.0)
            .radius(4.0)
            .center()
            .hover_fill(d.hover)
            .child(
                icon(
                    if is_pinned {
                        &icons::PIN_FILL
                    } else {
                        &icons::PIN_OUTLINE
                    },
                    14.0,
                )
                .color(d.tertiary),
            )
            .on_press(move |s: &mut State| {
                if is_pinned {
                    s.send(Cmd::UnpinSession {
                        session_id: id_pin_quick.clone(),
                    });
                } else {
                    s.send(Cmd::PinSession {
                        session_id: id_pin_quick.clone(),
                    });
                }
            })
    } else {
        row().key(format!("pin-arm-{index}")).w(0.0).h(0.0)
    };

    let mut actions_row = row().center_y().gap(if actions_visible { 10.0 } else { 0.0 });
    actions_row = actions_row.child(menu_el).child(arch_quick_el).child(pin_quick_el);

    let title_dbl = info.title.clone();
    r.child(actions_row)
        .on_hover_change(move |s: &mut State, inside, _tx| {
            if inside {
                s.hovered_session = Some(id_hover.clone());
            } else if s.hovered_session.as_deref() == Some(id_hover.as_str()) {
                s.hovered_session = None;
            }
        })
        .on_press(move |s: &mut State| {
            if is_archived {
                return;
            }
            let now = std::time::Instant::now();
            let double_click = s.last_session_click.as_ref().is_some_and(|(prev, t0)| {
                prev == &id_sel && now.duration_since(*t0) <= std::time::Duration::from_millis(400)
            });
            if double_click {
                s.last_session_click = None;
                s.renaming = Some(id_sel.clone());
                s.renaming_ws = None;
                s.archive_armed = None;
                let mut edit = TextEdit::default();
                edit.insert(&title_dbl);
                let len = edit.text.len();
                edit.set_selection(0, len);
                s.rename_edit = edit;
                s.pending_focus_key = Some(format!("rename-input-{index}"));
            } else {
                s.last_session_click = Some((id_sel.clone(), now));
                s.select_session(id_sel.clone());
            }
        })
        .into()
}

pub(crate) fn sidebar(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let signed_in = !s.account_name.is_empty() || !s.account_contact.is_empty();

    // 构建底部 AccountMenu（wide 与 56px rail 共享同一菜单模型）。
    let footer_widget = |layers: &mut Vec<El>| -> El {
        let display = if s.account_name.is_empty() {
            s.account_contact.clone()
        } else {
            s.account_name.clone()
        };
        let initial = display.chars().next().unwrap_or('?').to_string();

        let trigger = if s.sidebar_collapsed {
            if signed_in {
                row()
                    .key("rail-account-trigger")
                    .w(36.0)
                    .h(36.0)
                    .radius(12.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(
                        row()
                            .w(24.0)
                            .h(24.0)
                            .radius(12.0)
                            .center()
                            .fill(d.module_platform)
                            .border(0.5, d.border_l2)
                            .child(text(initial).font(type_t11(500.0)).color(d.secondary)),
                    )
            } else {
                row()
                    .key("rail-settings-trigger")
                    .w(36.0)
                    .h(36.0)
                    .radius(12.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::SETTINGS_MEDIUM, 18.0).color(d.text))
            }
        } else if signed_in {
            row()
                .key("account-footer-trigger")
                .w_full()
                .h(44.0)
                .px(6.0)
                .gap(8.0)
                .radius(12.0)
                .center_y()
                .hover_fill(d.hover)
                .child(
                    row()
                        .w(24.0)
                        .h(24.0)
                        .radius(12.0)
                        .center()
                        .fill(d.module_platform)
                        .border(0.5, d.border_l2)
                        .child(text(initial).font(type_t11(500.0)).color(d.secondary)),
                )
                .child(
                    text(display.clone())
                        .font(type_s14_row(400.0))
                        .color(d.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
        } else {
            row()
                .key("settings-footer-trigger")
                .w_full()
                .h(42.0)
                .px(8.0)
                .gap(8.0)
                .radius(12.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(&icons::SETTINGS_MEDIUM, 16.0).color(d.text))
                .child(text(crate::i18n::tr(&s.locale, "设置", "Settings")).font(type_s14_row(400.0)).color(d.text))
        };

        let conn_pill = match &s.conn {
            Conn::Reconnecting(_) | Conn::Failed(_) => {
                let label = if matches!(s.conn, Conn::Reconnecting(_)) {
                    crate::i18n::tr(&s.locale, "重连中", "Reconnecting")
                } else {
                    crate::i18n::tr(&s.locale, "未连接", "Offline")
                };
                Some(
                    row()
                        .h(28.0)
                        .px(8.0)
                        .radius(8.0)
                        .center_y()
                        .fill(d.warn_bg)
                        .child(text(label).font(type_xxs12(500.0)).color(d.warn_label)),
                )
            }
            _ => None,
        };

        let footer_btn: El = if signed_in {
            Menu::new("account-menu")
                .label(format!("{}{display}", crate::i18n::tr(&s.locale, "账号 ", "Account ")))
                .trigger(trigger)
                .open(s.account_menu_open)
                .placement(Placement::TopStart)
                .min_width(184.0)
                .item(
                    MenuItem::new(crate::i18n::tr(&s.locale, "设置", "Settings"))
                        .key("account-menu-settings")
                        .lead(icon(&icons::SETTINGS_REGULAR, 16.0).color(d.menu_icon))
                        .shortcut("Ctrl+,")
                        .on_select(|s: &mut State| {
                            s.account_menu_open = false;
                            s.open_settings("通用设置");
                        }),
                )
                .item(
                    MenuItem::new(crate::i18n::tr(&s.locale, "账号与余额", "Account & Balance"))
                        .key("account-menu-account")
                        .lead(icon(&icons::USER, 16.0).color(d.menu_icon))
                        .on_select(|s: &mut State| {
                            s.account_menu_open = false;
                            s.open_settings("账号与余额");
                        }),
                )
                .item(
                    MenuItem::new(crate::i18n::tr(&s.locale, "意见反馈", "Feedback"))
                        .key("account-menu-feedback")
                        .lead(icon(&icons::RIGHT_UP, 16.0).color(d.menu_icon))
                        .on_select(|s: &mut State| {
                            s.account_menu_open = false;
                            s.feedback_dialog_open = true;
                        }),
                )
                .item(
                    MenuItem::new(crate::i18n::tr(&s.locale, "退出登录", "Sign out"))
                        .key("account-menu-signout")
                        .lead(icon(&icons::POWER, 16.0).color(d.error))
                        .on_select(|s: &mut State| {
                            s.account_menu_open = false;
                            s.open_sign_out_dialog();
                        }),
                )
                .on_close(|s: &mut State| s.account_menu_open = false)
                .build(&kit, layers)
                .role("button")
                .label(format!("{}{display}", crate::i18n::tr(&s.locale, "账号 ", "Account ")))
                .focusable(true)
                .on_press(|s: &mut State| s.account_menu_open = !s.account_menu_open)
                .into()
        } else {
            trigger
                .role("button")
                .label(crate::i18n::tr(&s.locale, "设置", "Settings"))
                .focusable(true)
                .on_press(|s: &mut State| {
                    s.open_settings("通用设置");
                })
                .into()
        };

        let mut bar = row().w_full().gap(6.0).center_y().child(el().grow(1.0).min_w(0.0).child(footer_btn));
        if let Some(pill) = conn_pill
            && !s.sidebar_collapsed
        {
            bar = bar.child(pill);
        }
        bar.into()
    };

    // 56px 折叠态 icon rail（官方 collapsed sidebar）
    if s.sidebar_collapsed {
        return col()
            .w(56.0)
            .h_full()
            .fill(d.sidebar)
            .border_sides([0.0, 0.5, 0.0, 0.0], d.border_l2)
            .px(10.0)
            .pt(18.0)
            .pb(6.0)
            .child(
                row().w_full().h(36.0).mb(12.0).center().child(
                    row()
                        .key("rail-brand")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "打开侧边栏", "Open sidebar"))
                        .focusable(true)
                        .w(36.0)
                        .h(36.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(if s.rail_brand_hovered {
                            icon(&icons::PANEL_LEFT, 18.0).color(d.text)
                        } else {
                            el().w(24.0).h(17.7).pixels(&icons::deepseek_logo(s.dark))
                        })
                        .on_hover_change(|s: &mut State, inside, _tx| {
                            s.rail_brand_hovered = inside;
                        })
                        .on_press(|s: &mut State| s.sidebar_collapsed = false),
                ),
            )
            .child(
                row().w_full().mb(12.0).center().child(
                    row()
                        .key("rail-new-session")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "新会话", "New Chat"))
                        .focusable(true)
                        .w(36.0)
                        .h(36.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::NEW_CHAT_REGULAR, 18.0).color(d.text))
                        .on_press(|s: &mut State| {
                            let cwd = s.new_session_cwd.text.trim().to_string();
                            s.create_or_reuse_blank_session(cwd);
                        }),
                ),
            )
            .child(
                col()
                    .w_full()
                    .gap(12.0)
                    .mb(12.0)
                    .center()
                    .child(
                        row()
                            .key("rail-plugins")
                            .role("button")
                            .label(crate::i18n::tr(&s.locale, "插件", "Plugins"))
                            .focusable(true)
                            .w(36.0)
                            .h(36.0)
                            .radius(12.0)
                            .center()
                            .fill(if s.view_plugins { d.hover } else { Color::TRANSPARENT })
                            .hover_fill(d.hover)
                            .child(icon(&icons::PLUGIN_PINWHEEL, 18.0).color(d.text))
                            .on_press(|s: &mut State| {
                                if s.view_plugins {
                                    s.view_plugins = false;
                                } else {
                                    s.open_plugins_page();
                                }
                            }),
                    )
                    .child(
                        row()
                            .key("rail-schedules")
                            .role("button")
                            .label(crate::i18n::tr(&s.locale, "自动化任务", "Automations"))
                            .focusable(true)
                            .w(36.0)
                            .h(36.0)
                            .radius(12.0)
                            .center()
                            .fill(if s.view_schedules { d.hover } else { Color::TRANSPARENT })
                            .hover_fill(d.hover)
                            .child(icon(&icons::CLOCK, 18.0).color(d.text))
                            .on_press(|s: &mut State| {
                                if s.view_schedules {
                                    s.view_schedules = false;
                                } else {
                                    s.open_schedules_page();
                                }
                            }),
                    ),
            )
            .child(
                row().w_full().center().mb(8.0).child(
                    row()
                        .key("rail-add-workspace")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "添加工作区", "Add workspace"))
                        .focusable(true)
                        .w(36.0)
                        .h(36.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::PROJECT_ADD, 18.0).color(d.text))
                        .on_press(|s: &mut State| {
                            s.open_dir_picker(crate::settings_view::DirPickerTarget::AddWorkspace);
                        }),
                ),
            )
            .child(
                row().w_full().center().child(
                    row()
                        .key("rail-search")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "搜索会话", "Search chats"))
                        .focusable(true)
                        .w(36.0)
                        .h(36.0)
                        .radius(12.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::SEARCH, 18.0).color(d.text))
                        .on_press_tx(|s: &mut State, tx| {
                            s.sidebar_collapsed = false;
                            s.workspace_search_open = true;
                            tx.focus("session-search", false);
                        }),
                ),
            )
            .child(spacer())
            .child(row().w_full().center().child(footer_widget(layers)))
            .into();
    }

    // 宽栏会话列表构建
    let mut list = col().w_full().pb(16.0).gap(2.0);
    let mut visible = 0usize;
    let query_trimmed = s.search_edit.text.trim().to_string();
    let search_mode = s.workspace_search_open && (!query_trimmed.is_empty() || s.search_results.is_some());

    if search_mode {
        // 合并即时本地匹配（标题/工作区）+ 远端 session/search 结果
        let q_lower = query_trimmed.to_lowercase();
        let ws_title_of = |sid: &str| -> String {
            let pid = s
                .sessions
                .iter()
                .find(|x| x.id == sid)
                .map(|x| x.parent_id.as_str())
                .unwrap_or("");
            s.workspaces
                .iter()
                .find(|w| {
                    w.session_ids.iter().any(|id| id == sid)
                        || (!pid.is_empty() && w.session_ids.iter().any(|id| id == pid))
                })
                .map(|w| display_ws_title_for(w, &s.locale))
                .unwrap_or_default()
        };

        let mut remote_snips: HashMap<String, String> = HashMap::new();
        let mut combined: Vec<(String, String)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        if let Some((_, items)) = &s.search_results {
            for (sid, snip) in items {
                remote_snips.insert(sid.clone(), snip.clone());
            }
        }
        // 1. 本地匹配优先
        for info in &s.sessions {
            if info.blank {
                continue;
            }
            let title = display_title_for(info, &s.locale);
            let ws_name = ws_title_of(&info.id);
            if !q_lower.is_empty()
                && (title.to_lowercase().contains(&q_lower)
                    || ws_name.to_lowercase().contains(&q_lower))
            {
                seen.insert(info.id.clone());
                let snip = remote_snips.get(&info.id).cloned().unwrap_or_default();
                combined.push((info.id.clone(), snip));
            }
        }
        // 2. 补充远端全文内容命中
        if let Some((_, items)) = &s.search_results {
            for (sid, snip) in items {
                if seen.insert(sid.clone()) {
                    combined.push((sid.clone(), snip.clone()));
                }
            }
        }

        for (row_i, (sid, snippet)) in combined.iter().enumerate() {
            visible += 1;
            let info_opt = s.sessions.iter().find(|x| &x.id == sid);
            let title = info_opt
                .map(|info| display_title_for(info, &s.locale))
                .unwrap_or_else(|| sid.clone());
            let ws_name = ws_title_of(sid);
            let is_archived = s.archived.contains(sid);
            let on = s.selected.as_deref() == Some(sid.as_str());
            let dot = info_opt
                .map(|inf| session_dot_state(s, inf))
                .unwrap_or(DotState::Idle);
            let id_sel = sid.clone();
            let id_unarch = sid.clone();
            let snip = snippet.chars().take(120).collect::<String>();

            let mut top_line = row()
                .w_full()
                .center_y()
                .child(state_dot_el(dot, s.dark))
                .child(
                    text(title)
                        .font(type_s14_row(400.0))
                        .color(if is_archived { d.caption } else { d.text })
                        .truncate()
                        .pl(4.0)
                        .grow(1.0)
                        .min_w(0.0),
                );
            if is_archived {
                top_line = top_line.child(
                    row()
                        .key(format!("search-unarch-{row_i}"))
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "取消归档", "Unarchive"))
                        .focusable(true)
                        .w(20.0)
                        .h(20.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::UNARCHIVE, 14.0).color(d.tertiary))
                        .on_press(move |s: &mut State| {
                            s.send(Cmd::UnarchiveSession {
                                session_id: id_unarch.clone(),
                            });
                        }),
                );
            }

            let res_a11y = if crate::i18n::is_en(&s.locale) {
                format!("Open search result {sid}")
            } else {
                format!("打开搜索结果 {sid}")
            };
            let mut item_col = col()
                .key(format!("search-{row_i}"))
                .role("button")
                .label(res_a11y)
                .focusable(true)
                .w_full()
                .min_h(48.0)
                .px(8.0)
                .py(4.0)
                .gap(2.0)
                .radius(16.0)
                .fill(if on { d.hover } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .child(top_line);

            if !ws_name.is_empty() || !snip.is_empty() {
                let mut meta = row().w_full().pl(20.0).gap(6.0).center_y();
                if !ws_name.is_empty() {
                    meta = meta.child(
                        text(ws_name)
                            .font(type_xxs12(400.0))
                            .color(d.tertiary)
                            .truncate(),
                    );
                }
                if !snip.is_empty() {
                    meta = meta.child(
                        text(snip)
                            .font(type_xxs12(400.0))
                            .color(d.secondary)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    );
                }
                item_col = item_col.child(meta);
            }
            list = list.child(item_col.on_press(move |s: &mut State| {
                if !is_archived {
                    s.select_session(id_sel.clone());
                }
            }));
        }

        if visible == 0 {
            list = list.child(
                col()
                    .w_full()
                    .pt(60.0)
                    .center()
                    .child(text(crate::i18n::tr(&s.locale, "无匹配会话", "No matching chats")).font(type_xs13(400.0)).color(d.tertiary)),
            );
        }
    } else {
        // 正常分组/树/单列表渲染
        let mut order: Vec<usize> = (0..s.sessions.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(s.sessions[i].updated_at));

        let session_visible = |id: &str| {
            let Some(info) = s.sessions.iter().find(|x| x.id == id) else {
                return false;
            };
            if !info.parent_id.is_empty() {
                return false;
            }
            if info.blank && Some(&info.id) != s.selected.as_ref() {
                return false;
            }
            match s.archived_filter {
                ArchivedFilter::Default => !s.archived.contains(id),
                ArchivedFilter::Show => true,
                ArchivedFilter::Only => s.archived.contains(id),
            }
        };

        let grouped: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&i| session_visible(&s.sessions[i].id))
            .collect();

        let mut row_i = 0usize;

        if s.group_by == WorkspaceGroupBy::Flat {
            let mut members = grouped.clone();
            if s.order_by == SessionOrderBy::Manual {
                let mut manual_pos: HashMap<String, usize> = HashMap::new();
                let mut next = 0usize;
                for ws in &s.workspaces {
                    for id in &ws.session_ids {
                        manual_pos.insert(id.clone(), next);
                        next += 1;
                    }
                }
                for info in &s.sessions {
                    if !manual_pos.contains_key(&info.id) {
                        manual_pos.insert(info.id.clone(), next);
                        next += 1;
                    }
                }
                members.sort_by_key(|&i| {
                    manual_pos.get(&s.sessions[i].id).copied().unwrap_or(usize::MAX)
                });
            }
            let blank_or_selected: Vec<usize> = members
                .iter()
                .copied()
                .filter(|&i| s.sessions[i].blank && Some(&s.sessions[i].id) == s.selected.as_ref())
                .collect();
            let pinned_members: Vec<usize> = members
                .iter()
                .copied()
                .filter(|&i| {
                    !blank_or_selected.contains(&i)
                        && !s.archived.contains(&s.sessions[i].id)
                        && s.pinned.iter().any(|x| x == &s.sessions[i].id)
                })
                .collect();
            let ordinary_members: Vec<usize> = members
                .iter()
                .copied()
                .filter(|&i| !blank_or_selected.contains(&i) && !pinned_members.contains(&i))
                .collect();
            for i in blank_or_selected
                .into_iter()
                .chain(pinned_members)
                .chain(ordinary_members)
            {
                visible += 1;
                list = list.child(session_row(s, &s.sessions[i], row_i, 0.0, layers));
                row_i += 1;
            }
        } else {
            let owner_key = |session_id: &str| -> Option<String> {
                s.workspaces.iter().find_map(|w| {
                    w.session_ids
                        .iter()
                        .any(|id| id == session_id)
                        .then(|| w.id.clone())
                })
            };
            let group_key = |i: usize| -> String {
                let info = &s.sessions[i];
                if let Some(k) = owner_key(&info.id) {
                    return k;
                }
                if !info.parent_id.is_empty()
                    && let Some(k) = owner_key(&info.parent_id)
                {
                    return k;
                }
                String::new()
            };

            let (tree_order, _tree_depth, children_map) = workspace_tree_layout(&s.workspaces);
            let root_keys: Vec<String> = match s.group_by {
                WorkspaceGroupBy::Workspace => {
                    let mut ks: Vec<String> = s.workspaces.iter().map(|w| w.id.clone()).collect();
                    if grouped.iter().any(|&i| group_key(i).is_empty()) {
                        ks.push(String::new());
                    }
                    ks
                }
                WorkspaceGroupBy::WorkspaceTree => {
                    let all_children: HashSet<String> = children_map
                        .values()
                        .flat_map(|v| v.iter().cloned())
                        .collect();
                    let mut ks: Vec<String> = tree_order
                        .iter()
                        .filter(|id| !all_children.contains(*id))
                        .cloned()
                        .collect();
                    if grouped.iter().any(|&i| group_key(i).is_empty()) {
                        ks.push(String::new());
                    }
                    ks
                }
                WorkspaceGroupBy::Flat => Vec::new(),
            };

            fn ws_for<'a>(s: &'a State, key: &str) -> Option<&'a net::WorkspaceInfo> {
                s.workspaces.iter().find(|w| w.id == key)
            }

            // 计算每组是否包含当前选中会话（含后代树）
            let mut direct_selected: HashMap<String, bool> = HashMap::new();
            for gk in s.workspaces.iter().map(|w| w.id.clone()).chain(std::iter::once(String::new())) {
                let sel = grouped.iter().any(|&i| {
                    group_key(i) == gk && Some(&s.sessions[i].id) == s.selected.as_ref()
                });
                direct_selected.insert(gk, sel);
            }

            fn has_descendant_selected(
                gk: &str,
                direct: &HashMap<String, bool>,
                children_map: &HashMap<String, Vec<String>>,
            ) -> bool {
                if let Some(ch) = children_map.get(gk) {
                    for c in ch {
                        if *direct.get(c).unwrap_or(&false)
                            || has_descendant_selected(c, direct, children_map)
                        {
                            return true;
                        }
                    }
                }
                false
            }

            // 递归渲染组：Workspace row -> 子 Workspace 树 -> 本组 Sessions -> Overflow 按钮
            #[allow(clippy::too_many_arguments)]
            fn render_group(
                s: &State,
                gk: &str,
                depth: usize,
                first_root: bool,
                grouped: &[usize],
                group_key: &dyn Fn(usize) -> String,
                children_map: &HashMap<String, Vec<String>>,
                direct_selected: &HashMap<String, bool>,
                list_items: &mut Vec<El>,
                row_i: &mut usize,
                visible: &mut usize,
                layers: &mut Vec<El>,
            ) {
                let d = dsw(s.dark);
                let kit = dsw_kit(s.dark);
                let indent = if s.group_by == WorkspaceGroupBy::WorkspaceTree {
                    depth as f32 * 12.0
                } else {
                    0.0
                };

                let mut members: Vec<usize> = grouped
                    .iter()
                    .copied()
                    .filter(|&i| group_key(i) == gk)
                    .collect();

                if s.order_by == SessionOrderBy::Manual
                    && let Some(ws) = ws_for(s, gk)
                {
                    members.sort_by_key(|&i| {
                        let info = &s.sessions[i];
                        ws.session_ids
                            .iter()
                            .position(|x| x == &info.id)
                            .or_else(|| {
                                if info.parent_id.is_empty() {
                                    None
                                } else {
                                    ws.session_ids.iter().position(|x| x == &info.parent_id)
                                }
                            })
                            .unwrap_or(usize::MAX)
                    });
                }

                let blank_or_selected: Vec<usize> = members
                    .iter()
                    .copied()
                    .filter(|&i| {
                        s.sessions[i].blank && Some(&s.sessions[i].id) == s.selected.as_ref()
                    })
                    .collect();
                let pinned_members: Vec<usize> = members
                    .iter()
                    .copied()
                    .filter(|&i| {
                        !blank_or_selected.contains(&i)
                            && !s.archived.contains(&s.sessions[i].id)
                            && s.pinned.iter().any(|x| x == &s.sessions[i].id)
                    })
                    .collect();
                let ordinary_members: Vec<usize> = members
                    .iter()
                    .copied()
                    .filter(|&i| !blank_or_selected.contains(&i) && !pinned_members.contains(&i))
                    .collect();
                members = blank_or_selected
                    .into_iter()
                    .chain(pinned_members)
                    .chain(ordinary_members)
                    .collect();

                let child_ws = if s.group_by == WorkspaceGroupBy::WorkspaceTree {
                    children_map.get(gk).cloned().unwrap_or_default()
                } else {
                    Vec::new()
                };

                if s.archived_filter == ArchivedFilter::Only && members.is_empty() && child_ws.is_empty() {
                    return;
                }

                let selected_in_group = *direct_selected.get(gk).unwrap_or(&false);
                let has_child_sel = has_descendant_selected(gk, direct_selected, children_map);
                let has_children = !child_ws.is_empty();

                let collapsed = if s.open_groups.contains(gk) {
                    false
                } else if s.collapsed_groups.contains(gk) {
                    true
                } else if selected_in_group {
                    false
                } else {
                    !(s.group_by == WorkspaceGroupBy::WorkspaceTree && has_children)
                };

                let label = if gk.is_empty() {
                    crate::i18n::tr(&s.locale, "未分组", "Ungrouped").to_string()
                } else if let Some(ws) = ws_for(s, gk) {
                    display_ws_title_for(ws, &s.locale)
                } else {
                    let norm = gk.replace('\\', "/");
                    norm.rsplit('/').find(|x| !x.is_empty()).unwrap_or(&norm).to_string()
                };

                let ws_hit = ws_for(s, gk).map(|w| (w.id.clone(), w.title.clone()));
                if let Some((ws_id, _)) = &ws_hit
                    && s.renaming_ws.as_deref() == Some(ws_id.as_str())
                {
                    let id_commit = ws_id.clone();
                    let id_commit2 = ws_id.clone();
                    let field = text_input(&s.rename_edit, type_s14_row(400.0))
                        .key(format!("wsrename-input-{gk}"))
                        .label(crate::i18n::tr(&s.locale, "重命名工作区", "Rename workspace"))
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .color(d.text)
                        .on_edit(|s: &mut State| &mut s.rename_edit)
                        .on_submit(move |s: &mut State, _tx| {
                            commit_ws_rename(s, &id_commit);
                        });
                    list_items.push(
                        row()
                            .key(format!("group-{gk}"))
                            .w_full()
                            .h(34.0)
                            .mt(if first_root { 0.0 } else { 4.0 })
                            .pl(8.0 + indent)
                            .pr(8.0)
                            .gap(6.0)
                            .radius(12.0)
                            .center_y()
                            .fill(d.hover)
                            .border(0.5, d.blue)
                            .child(field)
                            .child(
                                row()
                                    .key(format!("wsrename-yes-{gk}"))
                                    .role("button")
                                    .label(crate::i18n::tr(&s.locale, "确认重命名工作区", "Confirm workspace rename"))
                                    .focusable(true)
                                    .w(20.0)
                                    .h(20.0)
                                    .radius(4.0)
                                    .center()
                                    .fill(d.blue)
                                    .child(icon(&icons::CHECK, 12.0).color(Color::WHITE))
                                    .on_press(move |s: &mut State| commit_ws_rename(s, &id_commit2)),
                            )
                            .child(
                                row()
                                    .key(format!("wsrename-no-{gk}"))
                                    .role("button")
                                    .label(crate::i18n::tr(&s.locale, "取消重命名工作区", "Cancel workspace rename"))
                                    .focusable(true)
                                    .w(20.0)
                                    .h(20.0)
                                    .radius(4.0)
                                    .center()
                                    .hover_fill(d.hover)
                                    .child(icon(&icons::CLOSE, 12.0).color(d.secondary))
                                    .on_press(|s: &mut State| {
                                        s.renaming_ws = None;
                                        s.rename_edit = TextEdit::default();
                                    }),
                            )
                            .into(),
                    );
                } else {
                    let group_hovered = s.hovered_group.as_deref() == Some(gk);
                    let gk_hover = gk.to_string();
                    let gk_c = gk.to_string();
                    let folder_active =
                        has_child_sel || (!collapsed && selected_in_group);
                    let folder_color = if folder_active { d.blue } else { d.tertiary };

                    let lead_slot = el().w(16.0).h(20.0).center().child(if group_hovered {
                        icon(
                            if collapsed {
                                &icons::TRIANGLE_RIGHT
                            } else {
                                &icons::TRIANGLE_DOWN
                            },
                            14.0,
                        )
                        .color(d.tertiary)
                    } else {
                        icon(
                            if collapsed {
                                &icons::FOLDER_CLOSE
                            } else {
                                &icons::FOLDER_OPEN
                            },
                            16.0,
                        )
                        .color(folder_color)
                    });

                    let mut hdr = row()
                        .key(format!("group-{gk}"))
                        .role("button")
                        .label(label.clone())
                        .help(ws_for(s, gk).map(|w| w.path.clone()).unwrap_or_default())
                        .focusable(true)
                        .w_full()
                        .h(34.0)
                        .mt(if first_root { 0.0 } else { 4.0 })
                        .pl(8.0 + indent)
                        .pr(8.0)
                        .gap(6.0)
                        .radius(12.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(lead_slot)
                        .child(
                            text(label.clone())
                                .font(type_s14_row(400.0))
                                .color(d.text)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        );

                    if let Some((ws_id, ws_title)) = &ws_hit {
                        let menu_open = s.workspace_menu_open.as_deref() == Some(ws_id.as_str());
                        let actions_visible = group_hovered || menu_open;
                        let ws_menu_id = ws_id.clone();
                        let trigger = if actions_visible {
                            row()
                                .key(format!("ws-menu-visual-{gk}"))
                                .w(20.0)
                                .h(20.0)
                                .radius(4.0)
                                .center()
                                .hover_fill(d.hover)
                                .child(icon(&icons::ELLIPSIS, 16.0).color(d.tertiary))
                        } else {
                            el().key(format!("ws-menu-trigger-{gk}")).w(0.0).h(0.0)
                        };
                        let ren_id = ws_id.clone();
                        let ren_seed = ws_title.clone();
                        let del_id = ws_id.clone();
                        let del_title = ws_title.clone();
                        let ws_menu_aria = if crate::i18n::is_en(&s.locale) {
                            format!("Actions for workspace “{ws_title}”")
                        } else {
                            format!("工作区“{ws_title}”的操作")
                        };
                        hdr = hdr.child(
                            Menu::new(format!("ws-menu-{gk}"))
                                .label(ws_menu_aria.clone())
                                .trigger(trigger)
                                .open(menu_open)
                                .placement(Placement::BottomEnd)
                                .min_width(156.0)
                                .item(
                                    MenuItem::new(crate::i18n::tr(&s.locale, "重命名", "Rename"))
                                        .key(format!("wsrename-item-{gk}"))
                                        .lead(icon(&icons::EDIT, 14.0).color(d.menu_icon))
                                        .on_select(move |s: &mut State| {
                                            s.workspace_menu_open = None;
                                            s.renaming_ws = Some(ren_id.clone());
                                            s.renaming = None;
                                            let mut edit = TextEdit::default();
                                            edit.insert(&ren_seed);
                                            let len = edit.text.len();
                                            edit.set_selection(0, len);
                                            s.rename_edit = edit;
                                        }),
                                )
                                .item(
                                    MenuItem::new(crate::i18n::tr(&s.locale, "删除工作区", "Remove workspace"))
                                        .key(format!("wsdelete-item-{gk}"))
                                        .danger(true)
                                        .lead(icon(&icons::TRASH, 14.0).color(d.error))
                                        .on_select(move |s: &mut State| {
                                            s.workspace_menu_open = None;
                                            s.delete_workspace =
                                                Some((del_id.clone(), del_title.clone()));
                                            s.delete_workspace_pending = false;
                                            s.delete_workspace_error = None;
                                        }),
                                )
                                .on_close(|s: &mut State| s.workspace_menu_open = None)
                                .build(&kit, layers)
                                .role("button")
                                .label(ws_menu_aria)
                                .focusable(actions_visible)
                                .on_press(move |s: &mut State| {
                                    if s.workspace_menu_open.as_deref() == Some(ws_menu_id.as_str()) {
                                        s.workspace_menu_open = None;
                                    } else {
                                        s.workspace_menu_open = Some(ws_menu_id.clone());
                                    }
                                }),
                        );
                        if actions_visible {
                            let create_ws = ws_id.clone();
                            let aria = if crate::i18n::is_en(&s.locale) {
                                format!("New chat in workspace “{ws_title}”")
                            } else {
                                format!("在工作区“{ws_title}”中新建会话")
                            };
                            hdr = hdr.child(
                                row()
                                    .key(format!("ws-new-session-{gk}"))
                                    .role("button")
                                    .label(aria)
                                    .focusable(true)
                                    .w(20.0)
                                    .h(20.0)
                                    .radius(4.0)
                                    .center()
                                    .hover_fill(d.hover)
                                    .child(icon(&icons::NEW_CHAT_REGULAR, 16.0).color(d.tertiary))
                                    .on_press(move |s: &mut State| {
                                        s.create_or_reuse_blank_in_workspace(&create_ws);
                                    }),
                            );
                        } else {
                            hdr = hdr.child(el().key(format!("ws-new-session-{gk}")).w(0.0).h(0.0));
                        }
                    }

                    list_items.push(
                        hdr.on_hover_change(move |s: &mut State, inside, _tx| {
                            if inside {
                                s.hovered_group = Some(gk_hover.clone());
                            } else if s.hovered_group.as_deref() == Some(gk_hover.as_str()) {
                                s.hovered_group = None;
                            }
                        })
                        .on_press(move |s: &mut State| {
                            if collapsed {
                                s.collapsed_groups.remove(&gk_c);
                                s.open_groups.insert(gk_c.clone());
                            } else {
                                s.open_groups.remove(&gk_c);
                                s.collapsed_groups.insert(gk_c.clone());
                                s.group_limits.remove(&gk_c);
                            }
                            save_settings(s);
                        })
                        .into(),
                    );
                }

                if !collapsed {
                    // 官方顺序：子工作区在前，自身会话在后
                    for c in &child_ws {
                        render_group(
                            s,
                            c,
                            depth + 1,
                            false,
                            grouped,
                            group_key,
                            children_map,
                            direct_selected,
                            list_items,
                            row_i,
                            visible,
                            layers,
                        );
                    }

                    // blank 与 running 会话不占 5 条空闲名额
                    let limit = s
                        .group_limits
                        .get(gk)
                        .copied()
                        .unwrap_or(COLLAPSED_SESSION_LIMIT);
                    let mut idle_seen = 0usize;
                    let mut shown_indices: Vec<usize> = Vec::new();
                    let mut total_idle = 0usize;
                    for &i in &members {
                        let info = &s.sessions[i];
                        let child_running = s
                            .sessions
                            .iter()
                            .any(|c| c.parent_id == info.id && c.running);
                        let exempt = info.blank || info.running || child_running;
                        if !exempt {
                            total_idle += 1;
                        }
                        if exempt || idle_seen < limit {
                            if !exempt {
                                idle_seen += 1;
                            }
                            shown_indices.push(i);
                        }
                    }

                    for i in &shown_indices {
                        *visible += 1;
                        list_items.push(session_row(
                            s,
                            &s.sessions[*i],
                            *row_i,
                            indent,
                            layers,
                        ));
                        *row_i += 1;
                    }

                    let hidden_count = members.len().saturating_sub(shown_indices.len());
                    if hidden_count > 0 || total_idle > COLLAPSED_SESSION_LIMIT {
                        let fully_expanded = hidden_count == 0;
                        let gk_e = gk.to_string();
                        let label_text = if fully_expanded {
                            crate::i18n::tr(&s.locale, "收起", "Show less").to_string()
                        } else if crate::i18n::is_en(&s.locale) {
                            format!("Show {hidden_count} more")
                        } else {
                            format!("展开其余 {hidden_count} 个会话")
                        };
                        list_items.push(
                            row()
                                .key(format!("expand-{gk}"))
                                .role("button")
                                .label(label_text.clone())
                                .focusable(true)
                                .w_full()
                                .h(28.0)
                                .pl(28.0 + indent)
                                .pr(12.0)
                                .center_y()
                                .child(
                                    text(label_text)
                                        .font(type_xxs12(400.0))
                                        .color(d.tertiary),
                                )
                                .on_press(move |s: &mut State| {
                                    if fully_expanded {
                                        s.group_limits.remove(&gk_e);
                                    } else {
                                        let next = if hidden_count <= COLLAPSED_SESSION_LIMIT {
                                            usize::MAX / 2
                                        } else {
                                            s.group_limits
                                                .get(&gk_e)
                                                .copied()
                                                .unwrap_or(COLLAPSED_SESSION_LIMIT)
                                                + COLLAPSED_SESSION_LIMIT
                                        };
                                        s.group_limits.insert(gk_e.clone(), next);
                                    }
                                })
                                .into(),
                        );
                    }
                }
            }

            let mut list_items = Vec::new();
            for (gi, gk) in root_keys.iter().enumerate() {
                render_group(
                    s,
                    gk,
                    0,
                    gi == 0,
                    &grouped,
                    &group_key,
                    &children_map,
                    &direct_selected,
                    &mut list_items,
                    &mut row_i,
                    &mut visible,
                    layers,
                );
            }
            list = list.children(list_items);
        }

        if visible == 0 {
            if !matches!(s.conn, Conn::Ready(_)) {
                list = list.child(
                    text(crate::i18n::tr(&s.locale, "加载中…", "Loading…"))
                        .font(type_xs13(400.0))
                        .color(d.tertiary)
                        .px(12.0)
                        .py(16.0),
                );
            } else {
                let archived_only = s.archived_filter == ArchivedFilter::Only;
                let mut empty = col()
                    .w_full()
                    .pt(80.0)
                    .px(12.0)
                    .gap(8.0)
                    .center()
                    .child(
                        icon(
                            if archived_only {
                                &icons::ARCHIVE
                            } else {
                                &icons::QUEUE
                            },
                            24.0,
                        )
                        .color(d.caption),
                    )
                    .child(
                        text(if archived_only {
                            crate::i18n::tr(&s.locale, "暂无已归档会话", "No archived chats")
                        } else {
                            crate::i18n::tr(&s.locale, "暂无会话", "No chats yet")
                        })
                        .font(type_xs13(400.0))
                        .color(d.tertiary),
                    );
                if archived_only {
                    empty = empty.child(
                        row()
                            .key("leave-archived-only")
                            .role("button")
                            .label(crate::i18n::tr(&s.locale, "查看其他会话", "View active chats"))
                            .focusable(true)
                            .h(20.0)
                            .px(2.0)
                            .center()
                            .child(
                                text(crate::i18n::tr(&s.locale, "查看其他会话", "View active chats"))
                                    .font(type_xs13(400.0))
                                    .color(d.blue),
                            )
                            .on_press(|s: &mut State| {
                                s.archived_filter = ArchivedFilter::Default;
                                save_settings(s);
                            }),
                    );
                }
                list = list.child(empty);
            }
        }
    }

    let view_trigger = row()
        .key("workspace-view-visual")
        .w(28.0)
        .h(28.0)
        .radius(8.0)
        .center()
        .hover_fill(d.hover)
        .child(icon(&icons::SLIDERS_TWO, 16.0).color(d.secondary));
    let view_menu = Menu::new("workspace-view-options")
        .label(crate::i18n::tr(&s.locale, "视图选项", "View options"))
        .trigger(view_trigger)
        .open(s.view_options_open)
        .placement(Placement::BottomEnd)
        .min_width(200.0)
        .group_label(crate::i18n::tr(&s.locale, "分组方式", "Group by"))
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "按工作区", "Workspace"))
                .key("group-by-workspace")
                .lead(icon(&icons::FOLDER_CLOSE, 14.0).color(d.menu_icon))
                .checked(s.group_by == WorkspaceGroupBy::Workspace)
                .on_select(|s: &mut State| {
                    s.view_options_open = false;
                    s.group_by = WorkspaceGroupBy::Workspace;
                    save_settings(s);
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "按工作区树", "Workspace tree"))
                .key("group-by-workspace-tree")
                .lead(icon(&icons::WORKSPACE_TREE, 14.0).color(d.menu_icon))
                .checked(s.group_by == WorkspaceGroupBy::WorkspaceTree)
                .on_select(|s: &mut State| {
                    s.view_options_open = false;
                    s.group_by = WorkspaceGroupBy::WorkspaceTree;
                    save_settings(s);
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "单列表", "Flat list"))
                .key("group-by-flat")
                .lead(icon(&icons::FLAT_LIST, 14.0).color(d.menu_icon))
                .checked(s.group_by == WorkspaceGroupBy::Flat)
                .on_select(|s: &mut State| {
                    s.view_options_open = false;
                    s.group_by = WorkspaceGroupBy::Flat;
                    save_settings(s);
                }),
        )
        .separator_keyed("order-by-separator")
        .group_label(crate::i18n::tr(&s.locale, "排序方式", "Order by"))
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "手动排序", "Manual"))
                .key("order-by-manual")
                .lead(icon(&icons::CHEVRONS_UP_DOWN, 14.0).color(d.menu_icon))
                .checked(s.order_by == SessionOrderBy::Manual)
                .on_select(|s: &mut State| {
                    s.view_options_open = false;
                    s.order_by = SessionOrderBy::Manual;
                    save_settings(s);
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "最近更新", "Updated"))
                .key("order-by-updated")
                .lead(icon(&icons::CLOCK, 14.0).color(d.menu_icon))
                .checked(s.order_by == SessionOrderBy::Updated)
                .on_select(|s: &mut State| {
                    s.view_options_open = false;
                    s.order_by = SessionOrderBy::Updated;
                    save_settings(s);
                }),
        )
        .separator_keyed("archived-filter-separator")
        .group_label(crate::i18n::tr(&s.locale, "筛选会话", "Filter chats"))
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "隐藏已归档", "Hide archived"))
                .key("filter-hide-archived")
                .lead(icon(&icons::ARCHIVE_OFF, 14.0).color(d.menu_icon))
                .checked(s.archived_filter == ArchivedFilter::Default)
                .on_select(|s: &mut State| {
                    s.view_options_open = false;
                    s.archived_filter = ArchivedFilter::Default;
                    save_settings(s);
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "全部对话（显示已归档）", "All chats (show archived)"))
                .key("filter-show-archived")
                .lead(icon(&icons::QUEUE, 14.0).color(d.menu_icon))
                .checked(s.archived_filter == ArchivedFilter::Show)
                .on_select(|s: &mut State| {
                    s.view_options_open = false;
                    s.archived_filter = ArchivedFilter::Show;
                    save_settings(s);
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "仅显示已归档", "Archived only"))
                .key("filter-only-archived")
                .lead(icon(&icons::ARCHIVE_CHECK, 14.0).color(d.menu_icon))
                .checked(s.archived_filter == ArchivedFilter::Only)
                .on_select(|s: &mut State| {
                    s.view_options_open = false;
                    s.archived_filter = ArchivedFilter::Only;
                    save_settings(s);
                }),
        )
        .on_close(|s: &mut State| s.view_options_open = false)
        .build(&kit, layers)
        .role("button")
        .label(crate::i18n::tr(&s.locale, "视图选项", "View options"))
        .focusable(true)
        .on_press(|s: &mut State| s.view_options_open = !s.view_options_open);

    // 内联式 Section Header（官方展开搜索框替代区头控件）
    let section_header: El = if s.workspace_search_open {
        row()
            .w_full()
            .h(36.0)
            .mt(2.0)
            .mb(4.0)
            .center_y()
            .child(
                row()
                    .w_full()
                    .h(30.0)
                    .pl(10.0)
                    .pr(4.0)
                    .gap(6.0)
                    .radius(12.0)
                    .border(0.5, d.border_l4)
                    .center_y()
                    .child(icon(&icons::SEARCH, 12.0).color(d.tertiary))
                    .child(
                        text_input(&s.search_edit, type_xs13(400.0))
                            .key("session-search")
                            .label(crate::i18n::tr(&s.locale, "搜索会话名称", "Search chats"))
                            .single_line()
                            .grow(1.0)
                            .min_w(0.0)
                            .color(d.text)
                            .placeholder(crate::i18n::tr(&s.locale, "搜索会话名称", "Search chats"), d.caption)
                            .on_edit(|s: &mut State| &mut s.search_edit)
                            .on_input_key(|s: &mut State, ev: &rune::KeyEvent, _tx| {
                                if ev.key == rune::Key::Escape {
                                    s.search_edit = TextEdit::default();
                                    s.search_results = None;
                                    s.search_debounce_due = None;
                                    s.workspace_search_open = false;
                                    return true;
                                }
                                false
                            })
                            .on_input_change(|s: &mut State, _tx| {
                                let q = s.search_edit.text.trim().to_string();
                                if q.is_empty() {
                                    s.search_results = None;
                                    s.search_debounce_due = None;
                                } else {
                                    // 250ms 防抖远端搜索；本地标题立即过滤
                                    s.search_debounce_due = Some(s.last_clock + 0.25);
                                }
                            })
                            .on_submit(|s: &mut State, _tx| {
                                let q = s.search_edit.text.trim().to_string();
                                s.search_debounce_due = None;
                                if !q.is_empty() {
                                    s.send(Cmd::SearchSessions { query: q });
                                }
                            }),
                    )
                    .child(
                        row()
                            .key("clear-search")
                            .role("button")
                            .label(crate::i18n::tr(&s.locale, "清除搜索", "Clear search"))
                            .focusable(true)
                            .w(24.0)
                            .h(24.0)
                            .radius(8.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(icon(&icons::CLOSE, 12.0).color(d.tertiary))
                            .on_press(|s: &mut State| {
                                s.search_edit = TextEdit::default();
                                s.search_results = None;
                                s.search_debounce_due = None;
                                s.workspace_search_open = false;
                            }),
                    ),
            )
            .into()
    } else {
        let section_title = if s.group_by == WorkspaceGroupBy::Flat {
            crate::i18n::tr(&s.locale, "会话", "Chats")
        } else {
            crate::i18n::tr(&s.locale, "工作区", "Workspaces")
        };
        row()
            .w_full()
            .h(36.0)
            .mt(2.0)
            .mb(4.0)
            .pl(4.0)
            .gap(4.0)
            .center_y()
            .child(
                text(section_title)
                    .font(type_s14_row(400.0))
                    .color(d.tertiary)
                    .truncate(),
            )
            .child(spacer())
            .child(
                row()
                    .key("focus-search")
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "搜索会话", "Search chats"))
                    .focusable(true)
                    .w(28.0)
                    .h(28.0)
                    .radius(8.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::SEARCH, 16.0).color(d.secondary))
                    .on_press_tx(|s: &mut State, tx| {
                        s.workspace_search_open = true;
                        tx.focus("session-search", false);
                    }),
            )
            .child(view_menu)
            .child(
                row()
                    .key("add-workspace")
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "添加工作区", "Add workspace"))
                    .focusable(true)
                    .w(28.0)
                    .h(28.0)
                    .radius(8.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::PROJECT_ADD, 16.0).color(d.secondary))
                    .on_press(|s: &mut State| {
                        s.open_dir_picker(crate::settings_view::DirPickerTarget::AddWorkspace);
                    }),
            )
            .into()
    };

    col()
        .w(s.sidebar_width)
        .h_full()
        .fill(d.sidebar)
        .border_sides([0.0, 0.5, 0.0, 0.0], d.border_l2)
        .px(12.0)
        .py(6.0)
        .child(
            row()
                .w_full()
                .h(60.0)
                .pl(4.0)
                .py(8.0)
                .mb(4.0)
                .gap(8.0)
                .center_y()
                .child(
                    row()
                        .key("brand")
                        .role("button")
                        .label("DeepSeek Harness")
                        .focusable(true)
                        .h(24.0)
                        .gap(8.0)
                        .center_y()
                        .child(el().w(24.0).h(17.7).pixels(&icons::deepseek_logo(s.dark)))
                        .child(el().w(130.0).h(20.0).pixels(&icons::deepseek_wordmark(s.dark)))
                        .on_press(|s: &mut State| {
                            let cwd = s.new_session_cwd.text.trim().to_string();
                            s.create_or_reuse_blank_session(cwd);
                        }),
                )
                .child(spacer())
                .child(
                    row()
                        .key("collapse-sidebar")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "收起侧边栏", "Collapse sidebar"))
                        .focusable(true)
                        .w(28.0)
                        .h(28.0)
                        .radius(8.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::PANEL_LEFT, 16.0).color(d.secondary))
                        .on_press(|s: &mut State| s.sidebar_collapsed = true),
                ),
        )
        .child(
            row().w_full().px(2.0).mb(12.0).child(
                row()
                    .key("new-session")
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "新会话", "New chat"))
                    .focusable(true)
                    .w_full()
                    .h(38.0)
                    .px(12.0)
                    .radius(12.0)
                    .center_y()
                    .fill(d.elevated_fill)
                    .hover_fill(d.floating_hover)
                    .border(0.5, d.border_l3)
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .center()
                            .gap(6.0)
                            .child(icon(&icons::NEW_CHAT_MEDIUM, 16.0).color(d.text))
                            .child(text(crate::i18n::tr(&s.locale, "新会话", "New chat")).font(type_s14(500.0)).color(d.text)),
                    )
                    .child(if s.new_session_hovered {
                        text("Ctrl+N").font(type_xxs12(400.0)).color(d.tertiary).into()
                    } else {
                        el().w(0.0).h(0.0)
                    })
                    .on_hover_change(|s: &mut State, inside, _tx| {
                        s.new_session_hovered = inside;
                    })
                    .on_press(|s: &mut State| {
                        let cwd = s.new_session_cwd.text.trim().to_string();
                        s.create_or_reuse_blank_session(cwd);
                    }),
            ),
        )
        .child(
            col()
                .w_full()
                .px(2.0)
                .gap(4.0)
                .mb(8.0)
                .child(
                    row()
                        .key("nav-plugins")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "插件", "Plugins"))
                        .focusable(true)
                        .w_full()
                        .h(36.0)
                        .px(8.0)
                        .gap(8.0)
                        .radius(12.0)
                        .center_y()
                        .fill(if s.view_plugins {
                            d.hover
                        } else {
                            Color::TRANSPARENT
                        })
                        .hover_fill(d.hover)
                        .child(icon(&icons::PLUGIN_PINWHEEL, 16.0).color(d.text))
                        .child(text(crate::i18n::tr(&s.locale, "插件", "Plugins")).font(type_s14(400.0)).color(d.text))
                        .on_press(|s: &mut State| {
                            if s.view_plugins {
                                s.view_plugins = false;
                            } else {
                                s.open_plugins_page();
                            }
                        }),
                )
                .child(
                    row()
                        .key("nav-schedules")
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "自动化任务", "Automations"))
                        .focusable(true)
                        .w_full()
                        .h(36.0)
                        .px(8.0)
                        .gap(8.0)
                        .radius(12.0)
                        .center_y()
                        .fill(if s.view_schedules {
                            d.hover
                        } else {
                            Color::TRANSPARENT
                        })
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOCK, 16.0).color(d.text))
                        .child(text(crate::i18n::tr(&s.locale, "自动化任务", "Automations")).font(type_s14(400.0)).color(d.text))
                        .on_press(|s: &mut State| {
                            if s.view_schedules {
                                s.view_schedules = false;
                            } else {
                                s.open_schedules_page();
                            }
                        }),
                ),
        )
        .child(section_header)
        .child(
            col()
                .key("session-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
        .child(footer_widget(layers))
        .into()
}
