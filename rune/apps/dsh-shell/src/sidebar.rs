//! 左侧边栏、Workspace 树、会话行、内联搜索、视图选项与底部账号菜单（1:1 复刻官方）。

use crate::icons;
use crate::net::{self, Cmd, SessionInfo};
use crate::theme::{
    dsw, dsw_kit, dsw_kit_popover, type_s14, type_s14_row, type_t10, type_t11, type_xs13,
    type_xxs12,
};
use crate::{
    ArchivedFilter, Conn, SessionOrderBy, State, WorkspaceGroupBy, commit_rename,
    commit_ws_rename, rel_time_compact_in, save_settings,
};
use rune::{
    Color, El, LoopSpec, ScrollSpec, TextEdit, TextStyle, col, el, icon, row, spacer, text,
    text_input,
};
use rune_kit::{Menu, MenuItem, Placement, Popover};
use std::collections::{HashMap, HashSet};

const COLLAPSED_SESSION_LIMIT: usize = 5;

/// 官方 AccountMenu 登录后按钮。高 44，内边距 6，间距 8，圆角 12，头像 24，左右再收 2。
pub(crate) const ACCOUNT_TRIGGER_H: f32 = 44.0;
pub(crate) const ACCOUNT_TRIGGER_PAD: f32 = 6.0;
pub(crate) const ACCOUNT_TRIGGER_GAP: f32 = 8.0;
pub(crate) const ACCOUNT_TRIGGER_RADIUS: f32 = 12.0;
pub(crate) const ACCOUNT_TRIGGER_INSET: f32 = 2.0;
pub(crate) const ACCOUNT_AVATAR: f32 = 24.0;
/// 官方 Menu 卡片外宽下限含 4px 内边距，圆角 16，和按钮隔 4px。
pub(crate) const ACCOUNT_MENU_RADIUS: f32 = 16.0;
pub(crate) const ACCOUNT_MENU_MIN_W: f32 = 144.0;
pub(crate) const ACCOUNT_MENU_MAX_W: f32 = 360.0;
pub(crate) const ACCOUNT_MENU_GUTTER: f32 = 4.0;
pub(crate) const ACCOUNT_MENU_ROW_H: f32 = 34.0;
pub(crate) const ACCOUNT_SETTINGS_SHORTCUT: &str = "Ctrl + ,";
pub(crate) const ACCOUNT_FEEDBACK_URL: &str = "https://trtgsjkv6r.feishu.cn/share/base/form/shrcnlCoGElW7MQznGy9r3YYXcg?hide_uid=1&hide_device_info=1&hide_harness_version=1";

/// 登录后账号菜单的三行，顺序跟官方一致。
pub(crate) fn account_menu_labels(en: bool) -> [&'static str; 3] {
    if en {
        ["Settings", "Feedback", "Sign out"]
    } else {
        ["设置", "意见反馈", "退出登录"]
    }
}

fn account_menu_row(
    key: &'static str,
    label: &'static str,
    glyph: &'static rune::Icon,
    shortcut: Option<&'static str>,
    dark: bool,
) -> El {
    let d = dsw(dark);
    let mut line = row()
        .key(key)
        .role("menuitem")
        .label(label)
        .w_full()
        .min_h(ACCOUNT_MENU_ROW_H)
        .px(8.0)
        .py(6.0)
        .gap(6.0)
        .radius(12.0)
        .center_y()
        .hover_fill(d.hover)
        .focusable(true)
        .child(icon(glyph, 14.0).color(d.menu_icon))
        .child(
            text(label)
                .font(type_xs13(400.0))
                .color(d.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if let Some(hint) = shortcut {
        line = line.child(
            text(hint)
                .font(TextStyle {
                    line_height: 16.0,
                    ..type_t11(400.0)
                })
                .color(d.caption),
        );
    }
    line
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DotState {
    Idle,
    Ongoing,
    WarningApproval,
    WarningQuestion,
    WarningPlanReview,
    Done,
}

fn session_dot_state(s: &State, info: &SessionInfo) -> DotState {
    if s.archived.contains(&info.id) || info.blank {
        return DotState::Idle;
    }
    if let Some(card) = s
        .question_cards
        .iter()
        .find(|c| c.session_id == info.id && !c.submitted)
    {
        let is_plan_review = card.questions.iter().any(|q| {
            q.intent
                .as_ref()
                .is_some_and(|i| i.kind == "plan-review")
                || q.header
                    .as_deref()
                    .is_some_and(|h| h.to_lowercase().contains("plan"))
        });
        return if is_plan_review {
            DotState::WarningPlanReview
        } else {
            DotState::WarningQuestion
        };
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
        .any(|c| c.is_subagent() && c.parent_id == info.id && c.running);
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
        DotState::WarningApproval | DotState::WarningQuestion | DotState::WarningPlanReview => el()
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

fn swap_manual_order(
    order: &mut Vec<String>,
    seed_ids: Vec<String>,
    target_id: &str,
    neighbor_id: &str,
) {
    for id in seed_ids {
        if !order.iter().any(|x| x == &id) {
            order.push(id);
        }
    }
    if let (Some(i), Some(j)) = (
        order.iter().position(|x| x == target_id),
        order.iter().position(|x| x == neighbor_id),
    ) {
        order.swap(i, j);
    }
}

fn manual_session_rank(
    s: &State,
    ws: Option<&net::WorkspaceInfo>,
    info: &SessionInfo,
) -> (usize, usize) {
    if let Some(pos) = s.manual_session_order.iter().position(|x| x == &info.id) {
        return (0, pos);
    }
    if let Some(w) = ws
        && let Some(pos) = w
            .session_ids
            .iter()
            .position(|x| x == &info.id)
            .or_else(|| {
                if info.parent_id.is_empty() {
                    None
                } else {
                    w.session_ids.iter().position(|x| x == &info.parent_id)
                }
            })
    {
        return (1, pos);
    }
    (2, usize::MAX)
}

fn session_row(
    s: &State,
    info: &SessionInfo,
    index: usize,
    indent: f32,
    manual_neighbors: Option<(Option<String>, Option<String>)>,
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
                        s.pending_archive_stopped = true;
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
            .key(format!("rename-input-{}", info.id))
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
    let menu_open = s.session_menu_open.as_deref() == Some(info.id.as_str());
    let is_pinned = s.pinned.iter().any(|x| x == &info.id);
    let is_archived = s.archived.contains(&info.id);
    let has_active_work = info.running
        || s.sessions
            .iter()
            .any(|c| c.is_subagent() && c.parent_id == info.id && c.running)
        || (on
            && s.jobs
                .iter()
                .any(|j| j.status == "running" || j.status == "stopping"));
    let is_child = info.is_subagent();
    let dot = session_dot_state(s, info);
    let is_scheduled = !is_archived
        && s.schedule_ui.items.as_ref().is_some_and(|items| {
            items
                .iter()
                .any(|it| it.status == "active" && it.session_id == info.id)
        });

    let row_rest_bg = if on || menu_open {
        d.hover
    } else {
        Color::TRANSPARENT
    };
    let row_hover_bg = d.sidebar_nav_hover;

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
        .fill(row_rest_bg)
        .hover_fill(d.hover)
        .hover_group()
        .child(if is_archived {
            el().w(16.0).h(20.0)
        } else {
            state_dot_el(dot, s.dark)
        });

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
            .on_press(move |s: &mut State| {
                s.select_session(id_sel.clone());
            })
            .into();
    }

    // 静止态右侧：时间戳 / 待审批标签 + 自动化时钟 + 非交互 pinned 指示图标（hover_group 渐隐，避免视图重建）
    let (trailing_text, trailing_color) = match dot {
        DotState::WarningApproval => (crate::i18n::tr(&s.locale, "待审批", "Approval").to_string(), d.warn_label),
        DotState::WarningQuestion => (crate::i18n::tr(&s.locale, "待回答", "Question").to_string(), d.warn_label),
        DotState::WarningPlanReview => (crate::i18n::tr(&s.locale, "计划待审", "Plan review").to_string(), d.warn_label),
        _ => (rel_time_compact_in(info.updated_at, &s.locale), d.tertiary),
    };
    let mut trailing_zone = row()
        .center_y()
        .group_opacity(if menu_open { 0.0 } else { 1.0 }, 0.0);
    if is_scheduled && dot == DotState::Idle {
        trailing_zone = trailing_zone.child(
            row()
                .pr(4.0)
                .center_y()
                .child(icon(&icons::CLOCK, 11.0).color(d.caption)),
        );
    }
    if !trailing_text.is_empty() {
        trailing_zone = trailing_zone.child(
            text(trailing_text)
                .font(type_t10(400.0))
                .color(trailing_color),
        );
    }
    if is_pinned && !is_archived {
        trailing_zone = trailing_zone.child(
            row()
                .pl(6.0)
                .center_y()
                .child(icon(&icons::PIN_FILL, 14.0).color(d.caption)),
        );
    }
    r = r.child(trailing_zone);

    // 官方行尾「…」菜单 + hover 快捷按钮（已归档无置顶项）
    let id_menu = info.id.clone();
    let title_seed = if info.title.is_empty() {
        String::new()
    } else {
        info.title.clone()
    };
    let menu_trigger = row()
        .key(format!("session-menu-visual-{index}"))
        .w(20.0)
        .h(20.0)
        .radius(4.0)
        .center()
        .hover_fill(d.hover)
        .child(
            el().w(16.0)
                .h(16.0)
                .center()
                .group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
                .child(icon(&icons::ELLIPSIS, 16.0).color(d.tertiary)),
        );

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
                            &icons::PIN_FILL
                        } else {
                            &icons::PIN_OUTLINE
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
    if s.order_by == SessionOrderBy::Manual
        && !is_archived
        && let Some((prev_id, next_id)) = manual_neighbors
    {
        if let Some(prev) = prev_id {
            let sid_up = info.id.clone();
            menu = menu.item(
                MenuItem::new(crate::i18n::tr(&s.locale, "上移", "Move up"))
                    .key(format!("move-up-item-{index}"))
                    .lead(icon(&icons::CHEVRON_UP, 14.0).color(d.menu_icon))
                    .on_select(move |s: &mut State| {
                        s.session_menu_open = None;
                        let mut seed: Vec<String> = s
                            .workspaces
                            .iter()
                            .flat_map(|w| w.session_ids.iter().cloned())
                            .collect();
                        seed.extend(s.sessions.iter().map(|x| x.id.clone()));
                        swap_manual_order(&mut s.manual_session_order, seed, &sid_up, &prev);
                        save_settings(s);
                    }),
            );
        }
        if let Some(next) = next_id {
            let sid_down = info.id.clone();
            menu = menu.item(
                MenuItem::new(crate::i18n::tr(&s.locale, "下移", "Move down"))
                    .key(format!("move-down-item-{index}"))
                    .lead(icon(&icons::CHEVRON_DOWN, 14.0).color(d.menu_icon))
                    .on_select(move |s: &mut State| {
                        s.session_menu_open = None;
                        let mut seed: Vec<String> = s
                            .workspaces
                            .iter()
                            .flat_map(|w| w.session_ids.iter().cloned())
                            .collect();
                        seed.extend(s.sessions.iter().map(|x| x.id.clone()));
                        swap_manual_order(&mut s.manual_session_order, seed, &sid_down, &next);
                        save_settings(s);
                    }),
            );
        }
    }
    let id_copy_menu = info.id.clone();
    let id_reveal_menu = info.cwd.clone();
    menu = menu
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "重命名", "Rename"))
                .key(format!("rename-item-{index}"))
                .lead(icon(&icons::EDIT, 14.0).color(d.menu_icon))
                .on_select(move |s: &mut State| {
                    s.session_menu_open = None;
                    s.session_menu_open_app_sub = false;
                    s.renaming = Some(id_ren_menu.clone());
                    s.renaming_ws = None;
                    s.archive_armed = None;
                    let mut edit = TextEdit::default();
                    edit.insert(&title_seed);
                    let len = edit.text.len();
                    edit.set_selection(0, len);
                    s.rename_edit = edit;
                    s.pending_focus_key = Some(format!("rename-input-{id_ren_menu}"));
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "分叉会话", "Fork chat"))
                .key(format!("fork-item-{index}"))
                .lead(icon(&icons::BRANCH, 14.0).color(d.menu_icon))
                .on_select(move |s: &mut State| {
                    s.session_menu_open = None;
                    s.session_menu_open_app_sub = false;
                    s.send(Cmd::ForkSession {
                        session_id: id_fork_menu.clone(),
                        at_seq: None,
                    });
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "复制 Session ID", "Copy Session ID"))
                .key(format!("copy-id-item-{index}"))
                .lead(icon(&icons::COPY, 14.0).color(d.menu_icon))
                .on_select_tx(move |s: &mut State, tx| {
                    s.session_menu_open = None;
                    s.session_menu_open_app_sub = false;
                    tx.copy(id_copy_menu.clone());
                    crate::show_toast(
                        s,
                        crate::i18n::tr(&s.locale, "已复制 Session ID", "Copied Session ID"),
                    );
                }),
        );
    if !id_reveal_menu.is_empty() {
        let sub_entries = crate::header::open_in_app_submenu_entries(
            s,
            d,
            id_reveal_menu.clone(),
            &format!("sess-open-{index}"),
        );
        menu = menu
            .separator_keyed(format!("sess-menu-sep-app-{index}"))
            .item(
                MenuItem::new(crate::i18n::tr(&s.locale, "在应用中打开", "Open in app"))
                    .key(format!("sess-open-app-item-{index}"))
                    .lead(icon(&icons::FOLDER_OPEN, 14.0).color(d.menu_icon))
                    .submenu(sub_entries, menu_open && s.session_menu_open_app_sub)
                    .on_submenu(|s: &mut State, open| {
                        s.session_menu_open_app_sub = open;
                        if open && s.open_in_apps.is_empty() {
                            s.send(Cmd::FetchOpenInApps);
                        }
                    }),
            )
            .item(
                MenuItem::new(crate::i18n::tr(&s.locale, "在文件夹显示", "Reveal in folder"))
                    .key(format!("sess-reveal-item-{index}"))
                    .lead(icon(&icons::FOLDER_OPEN, 14.0).color(d.menu_icon))
                    .on_select(move |s: &mut State| {
                        s.session_menu_open = None;
                        s.session_menu_open_app_sub = false;
                        s.send(Cmd::OpenWorkspacePath {
                            path: id_reveal_menu.clone(),
                            application: None,
                            reveal: true,
                        });
                    }),
            );
    }
    menu = menu
        .separator_keyed(format!("sess-menu-sep-arch-{index}"))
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
                    s.session_menu_open_app_sub = false;
                    if is_archived {
                        s.send(Cmd::UnarchiveSession {
                            session_id: id_arch_menu.clone(),
                        });
                    } else if has_active_work {
                        s.archive_armed = Some(id_arch_menu.clone());
                    } else {
                        s.pending_archive_stopped = false;
                        s.pending_archive_toast = Some(id_arch_menu.clone());
                        s.send(Cmd::ArchiveSession {
                            session_id: id_arch_menu.clone(),
                            stop_activity: false,
                        });
                    }
                }),
        );

    let menu_el = menu
        .on_close(|s: &mut State| {
            s.session_menu_open = None;
            s.session_menu_open_app_sub = false;
        })
        .build(&kit, layers)
        .role("button")
        .label(menu_a11y)
        .focusable(true)
        .on_press(move |s: &mut State| {
            if s.session_menu_open.as_deref() == Some(id_menu.as_str()) {
                s.session_menu_open = None;
                s.session_menu_open_app_sub = false;
            } else {
                s.session_menu_open = Some(id_menu.clone());
                s.session_menu_open_app_sub = false;
            }
        });

    let id_arch_quick = info.id.clone();
    let arch_quick_el = row()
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
            } else if has_active_work {
                s.archive_armed = Some(id_arch_quick.clone());
            } else {
                s.pending_archive_stopped = false;
                s.pending_archive_toast = Some(id_arch_quick.clone());
                s.send(Cmd::ArchiveSession {
                    session_id: id_arch_quick.clone(),
                    stop_activity: false,
                });
            }
        });

    let id_pin_quick = info.id.clone();
    let mut actions_row = row()
        .center_y()
        .h(28.0)
        .pl(6.0)
        .pr(2.0)
        .gap(6.0)
        .radius(8.0)
        .pin(None, Some(2.0), Some(6.0), Some(2.0))
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(8.0)
                .fill(row_hover_bg)
                .group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
                .inert(),
        )
        .child(menu_el)
        .child(
            el().group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
                .child(arch_quick_el),
        );

    if !is_archived {
        let pin_quick_el = row()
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
            .group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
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
            });
        actions_row = actions_row.child(pin_quick_el);
    }

    let title_dbl = info.title.clone();
    r.child(actions_row)
        .on_press(move |s: &mut State| {
            if is_archived {
                crate::show_toast(
                    s,
                    crate::i18n::tr(
                        &s.locale,
                        "已归档对话暂时无法查看，请取消归档后查看",
                        "Archived chats cannot be viewed; unarchive it first",
                    ),
                );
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
                s.pending_focus_key = Some(format!("rename-input-{id_sel}"));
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
    let signed_in = !s.account_name.is_empty()
        || !s.account_contact.is_empty()
        || s.settings_ui
            .account_state
            .as_ref()
            .is_some_and(|a| a.status == "credential-stored");

    let collapsed = s.is_sidebar_collapsed();

    let account_avatar = |initial: String| -> El {
        if let Some(img) = s
            .account_avatar_img
            .as_ref()
            .filter(|i| i.is_ready() && i.size().is_some())
        {
            el().w(ACCOUNT_AVATAR)
                .h(ACCOUNT_AVATAR)
                .radius(ACCOUNT_AVATAR / 2.0)
                .clip_rounded(ACCOUNT_AVATAR / 2.0)
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill)
                .into()
        } else {
            let fallback: El = if initial.is_empty() || initial == "?" {
                icon(&icons::USER, 13.0).color(d.secondary).into()
            } else {
                text(initial).font(type_t11(500.0)).color(d.secondary).into()
            };
            row()
                .w(ACCOUNT_AVATAR)
                .h(ACCOUNT_AVATAR)
                .radius(ACCOUNT_AVATAR / 2.0)
                .center()
                .fill(d.skeleton)
                .child(fallback)
                .into()
        }
    };

    // 构建底部 AccountMenu（wide 与 56px rail 共享同一菜单模型）。
    let footer_widget = |layers: &mut Vec<El>| -> El {
        let display = if s.account_name.is_empty() {
            s.account_contact.clone()
        } else {
            s.account_name.clone()
        };
        let initial = display.chars().next().unwrap_or('?').to_string();

        let trigger = if signed_in {
            row()
                .key("account-footer-trigger")
                .w_full()
                .h(ACCOUNT_TRIGGER_H)
                .px(ACCOUNT_TRIGGER_PAD)
                .gap(ACCOUNT_TRIGGER_GAP)
                .radius(ACCOUNT_TRIGGER_RADIUS)
                .center_y()
                .hover_fill(d.hover)
                .child(account_avatar(initial))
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
            let labels = account_menu_labels(crate::i18n::is_en(&s.locale));
            let menu_label = format!("{}{display}", crate::i18n::tr(&s.locale, "账号 ", "Account "));
            Popover::new("account-menu")
                .label(menu_label.clone())
                .trigger(trigger)
                .open(s.account_menu_open)
                .placement(Placement::TopStart)
                .gutter(ACCOUNT_MENU_GUTTER)
                .padding(4.0)
                .child(
                    col()
                        .key("account-menu-rows")
                        .role("menu")
                        .label(menu_label.clone())
                        .w_full()
                        .child(
                            account_menu_row(
                                "account-menu-settings",
                                labels[0],
                                &icons::SETTINGS_MEDIUM,
                                Some(ACCOUNT_SETTINGS_SHORTCUT),
                                s.dark,
                            )
                            .on_press(|s: &mut State| {
                                s.account_menu_open = false;
                                s.open_settings("通用设置");
                            }),
                        )
                        .child(
                            account_menu_row(
                                "account-menu-feedback",
                                labels[1],
                                &icons::PAPER_PLANE,
                                None,
                                s.dark,
                            )
                            .on_press(|s: &mut State| {
                                s.account_menu_open = false;
                                crate::open_in_browser(ACCOUNT_FEEDBACK_URL);
                            }),
                        )
                        .child(
                            account_menu_row(
                                "account-menu-signout",
                                labels[2],
                                &icons::LOGOUT,
                                None,
                                s.dark,
                            )
                            .on_press(|s: &mut State| {
                                s.account_menu_open = false;
                                s.open_sign_out_dialog();
                            }),
                        ),
                )
                .on_close(|s: &mut State| s.account_menu_open = false)
                .build(
                    &{
                        let mut menu_kit =
                            dsw_kit_popover(s.dark, ACCOUNT_MENU_MIN_W, ACCOUNT_MENU_MAX_W);
                        menu_kit.radius.md = ACCOUNT_MENU_RADIUS;
                        menu_kit
                    },
                    layers,
                )
                .role("button")
                .label(format!("{}{display}", crate::i18n::tr(&s.locale, "账号 ", "Account ")))
                .focusable(true)
                .on_press(|s: &mut State| s.account_menu_open = !s.account_menu_open)
                .into()
        } else {
            let signed_out_lbl = crate::i18n::tr(&s.locale, "更多", "More");
            let more_trigger = row()
                .key("settings-footer-more-vis")
                .w(32.0)
                .h(32.0)
                .radius(10.0)
                .center()
                .hover_fill(d.hover)
                .fill(if s.account_menu_open { d.hover } else { Color::TRANSPARENT })
                .child(icon(&icons::ELLIPSIS, 16.0).color(d.secondary));
            let more_menu = Menu::new("account-menu-signed-out")
                .label(signed_out_lbl)
                .trigger(more_trigger)
                .open(s.account_menu_open)
                .placement(Placement::TopEnd)
                .min_width(184.0)
                .item(
                    MenuItem::new(crate::i18n::tr(&s.locale, "设置", "Settings"))
                        .key("signed-out-menu-settings")
                        .lead(icon(&icons::SETTINGS_REGULAR, 16.0).color(d.menu_icon))
                        .shortcut("Ctrl+,")
                        .on_select(|s: &mut State| {
                            s.account_menu_open = false;
                            s.open_settings("通用设置");
                        }),
                )
                .item(
                    MenuItem::new(crate::i18n::tr(&s.locale, "登录 DeepSeek", "Sign in"))
                        .key("signed-out-menu-signin")
                        .lead(icon(&icons::USER, 16.0).color(d.menu_icon))
                        .on_select(|s: &mut State| {
                            s.account_menu_open = false;
                            let origin = s
                                .right_dock
                                .host_origin
                                .clone()
                                .unwrap_or_else(|| "http://127.0.0.1".to_string());
                            s.send(Cmd::AccountStartSignIn { callback_origin: origin });
                        }),
                )
                .item(
                    MenuItem::new(crate::i18n::tr(&s.locale, "联系我们", "Contact us"))
                        .key("signed-out-menu-contact")
                        .lead(icon(&icons::RIGHT_UP, 16.0).color(d.menu_icon))
                        .on_select(|s: &mut State| {
                            s.account_menu_open = false;
                            crate::open_in_browser("https://chat.deepseek.com");
                        }),
                )
                .on_close(|s: &mut State| s.account_menu_open = false)
                .build(&kit, layers)
                .role("button")
                .label(signed_out_lbl)
                .focusable(true)
                .on_press(|s: &mut State| s.account_menu_open = !s.account_menu_open);

            row()
                .w_full()
                .gap(4.0)
                .center_y()
                .child(
                    row()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(trigger)
                        .role("button")
                        .label(crate::i18n::tr(&s.locale, "设置", "Settings"))
                        .focusable(true)
                        .on_press(|s: &mut State| s.open_settings("通用设置")),
                )
                .child(more_menu)
                .into()
        };

        let mut bar = row()
            .w_full()
            .gap(6.0)
            .center_y()
            .px(if signed_in { ACCOUNT_TRIGGER_INSET } else { 0.0 })
            .child(el().grow(1.0).min_w(0.0).child(footer_btn));
        if let Some(pill) = conn_pill
            && !collapsed
        {
            bar = bar.child(pill);
        }
        bar.into()
    };

    // 56px 折叠态 icon rail（官方 collapsed sidebar）
    if collapsed {
        return el().w(0.0).h(0.0);
    }

    // 宽栏会话列表构建
    let mut list = col().w_full().pb(16.0).gap(2.0);
    let mut visible = 0usize;
    let query_trimmed = s.search_edit.text.trim().to_string();
    let search_mode = s.workspace_search_open
        && (!query_trimmed.is_empty() || s.search_results.is_some() || s.search_loading);

    let session_visible = |id: &str| {
        let Some(info) = s.sessions.iter().find(|x| x.id == id) else {
            return false;
        };
        if info.is_subagent() {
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

    if search_mode {
        // 合并即时本地匹配（标题/工作区）+ 远端 session/search 结果
        let q_lower = query_trimmed.to_lowercase();
        let ws_key_of = |sid: &str| -> String {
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
                .map(|w| w.id.clone())
                .unwrap_or_default()
        };
        let ws_title_of = |sid: &str| -> String {
            let key = ws_key_of(sid);
            if key.is_empty() {
                String::new()
            } else {
                s.workspaces
                    .iter()
                    .find(|w| w.id == key)
                    .map(|w| display_ws_title_for(w, &s.locale))
                    .unwrap_or_default()
            }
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
            if !session_visible(&info.id) {
                continue;
            }
            let title = display_title_for(info, &s.locale);
            let ws_raw = ws_title_of(&info.id);
            let ws_disp = if ws_raw.is_empty() {
                crate::i18n::tr(&s.locale, "未分组", "Ungrouped").to_string()
            } else {
                ws_raw
            };
            if !q_lower.is_empty()
                && (title.to_lowercase().contains(&q_lower)
                    || ws_disp.to_lowercase().contains(&q_lower))
            {
                seen.insert(info.id.clone());
                let snip = remote_snips.get(&info.id).cloned().unwrap_or_default();
                combined.push((info.id.clone(), snip));
            }
        }
        // 2. 补充远端全文内容命中（同样遵循过滤规则）
        if let Some((_, items)) = &s.search_results {
            for (sid, snip) in items {
                let remote_allowed = if s.sessions.iter().any(|x| x.id == *sid) {
                    session_visible(sid)
                } else {
                    match s.archived_filter {
                        ArchivedFilter::Default => !s.archived.contains(sid),
                        ArchivedFilter::Show => true,
                        ArchivedFilter::Only => s.archived.contains(sid),
                    }
                };
                if remote_allowed && seen.insert(sid.clone()) {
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
            let ws_key = ws_key_of(sid);
            let ws_raw = ws_title_of(sid);
            let ws_name = if ws_raw.is_empty() {
                crate::i18n::tr(&s.locale, "未分组", "Ungrouped").to_string()
            } else {
                ws_raw
            };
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
                .child(if is_archived {
                    el().w(16.0).h(20.0)
                } else {
                    state_dot_el(dot, s.dark)
                })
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

            let mut meta = row().w_full().pl(20.0).gap(6.0).center_y();
            meta = meta.child(
                text(ws_name)
                    .font(type_xxs12(400.0))
                    .color(d.tertiary)
                    .truncate(),
            );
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
            list = list.child(item_col.on_press(move |s: &mut State| {
                if is_archived {
                    crate::show_toast(
                        s,
                        crate::i18n::tr(
                            &s.locale,
                            "已归档对话暂时无法查看，请取消归档后查看",
                            "Archived chats cannot be viewed; unarchive it first",
                        ),
                    );
                    return;
                }
                s.workspace_search_open = false;
                s.search_edit = TextEdit::default();
                s.search_results = None;
                s.search_loading = false;
                s.search_has_more = false;
                s.collapsed_groups.remove(&ws_key);
                s.open_groups.insert(ws_key.clone());
                s.select_session(id_sel.clone());
            }));
        }

        if visible == 0 {
            if s.search_loading {
                for sk_i in 0..3 {
                    list = list.child(
                        col()
                            .key(format!("search-skeleton-{sk_i}"))
                            .w_full()
                            .h(48.0)
                            .px(12.0)
                            .py(8.0)
                            .gap(6.0)
                            .radius(16.0)
                            .fill(d.module_platform)
                            .child(el().w(160.0).h(12.0).radius(6.0).fill(d.hover))
                            .child(el().w(110.0).h(10.0).radius(5.0).fill(d.hover)),
                    );
                }
            } else {
                list = list.child(
                    col()
                        .w_full()
                        .pt(60.0)
                        .center()
                        .child(text(crate::i18n::tr(&s.locale, "无匹配会话", "No matching chats")).font(type_xs13(400.0)).color(d.tertiary)),
                );
            }
        } else if s.search_has_more {
            list = list.child(
                row()
                    .key("search-has-more")
                    .w_full()
                    .px(12.0)
                    .py(8.0)
                    .center()
                    .child(
                        text(crate::i18n::tr(
                            &s.locale,
                            "仅显示部分结果，请输入更精确关键词",
                            "Showing top results; refine search for more",
                        ))
                        .font(type_xxs12(400.0))
                        .color(d.tertiary),
                    ),
            );
        }
    } else {
        // 正常分组/树/单列表渲染
        let mut order: Vec<usize> = (0..s.sessions.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(s.sessions[i].updated_at));

        let grouped: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&i| session_visible(&s.sessions[i].id))
            .collect();

        let mut row_i = 0usize;
        let owner_ws_for = |session_id: &str| -> Option<&net::WorkspaceInfo> {
            s.workspaces
                .iter()
                .find(|w| w.session_ids.iter().any(|id| id == session_id))
        };

        if s.group_by == WorkspaceGroupBy::Flat {
            let mut members = grouped.clone();
            if s.order_by == SessionOrderBy::Manual {
                let mut manual_pos: HashMap<String, usize> = HashMap::new();
                let mut next = 0usize;
                for id in &s.manual_session_order {
                    if !manual_pos.contains_key(id) {
                        manual_pos.insert(id.clone(), next);
                        next += 1;
                    }
                }
                for ws in &s.workspaces {
                    for id in &ws.session_ids {
                        if !manual_pos.contains_key(id) {
                            manual_pos.insert(id.clone(), next);
                            next += 1;
                        }
                    }
                }
                for info in &s.sessions {
                    if !manual_pos.contains_key(&info.id) {
                        manual_pos.insert(info.id.clone(), next);
                        next += 1;
                    }
                }
                members.sort_by_key(|&i| {
                    let info = &s.sessions[i];
                    let mr = manual_session_rank(s, owner_ws_for(&info.id), info);
                    (mr.0, mr.1, manual_pos.get(&info.id).copied().unwrap_or(usize::MAX))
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
            for i in blank_or_selected {
                visible += 1;
                list = list.child(session_row(s, &s.sessions[i], row_i, 0.0, None, layers));
                row_i += 1;
            }
            for (pos, &i) in pinned_members.iter().enumerate() {
                let prev = pos.checked_sub(1).map(|p| s.sessions[pinned_members[p]].id.clone());
                let next = pinned_members.get(pos + 1).map(|&idx| s.sessions[idx].id.clone());
                visible += 1;
                list = list.child(session_row(
                    s,
                    &s.sessions[i],
                    row_i,
                    0.0,
                    Some((prev, next)),
                    layers,
                ));
                row_i += 1;
            }
            for (pos, &i) in ordinary_members.iter().enumerate() {
                let prev = pos.checked_sub(1).map(|p| s.sessions[ordinary_members[p]].id.clone());
                let next = ordinary_members.get(pos + 1).map(|&idx| s.sessions[idx].id.clone());
                visible += 1;
                list = list.child(session_row(
                    s,
                    &s.sessions[i],
                    row_i,
                    0.0,
                    Some((prev, next)),
                    layers,
                ));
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
            let mut root_keys: Vec<String> = match s.group_by {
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
            if s.order_by == SessionOrderBy::Manual && !s.manual_workspace_order.is_empty() {
                let base_idx: HashMap<String, usize> = root_keys
                    .iter()
                    .enumerate()
                    .map(|(idx, k)| (k.clone(), idx))
                    .collect();
                root_keys.sort_by_key(|k| {
                    if k.is_empty() {
                        (2u8, 0usize, usize::MAX)
                    } else if let Some(pos) = s.manual_workspace_order.iter().position(|x| x == k) {
                        (0u8, pos, base_idx.get(k).copied().unwrap_or(usize::MAX))
                    } else {
                        (1u8, base_idx.get(k).copied().unwrap_or(usize::MAX), 0usize)
                    }
                });
            }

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
                ws_siblings: &[String],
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

                if s.order_by == SessionOrderBy::Manual {
                    let ws = ws_for(s, gk);
                    members.sort_by_key(|&i| manual_session_rank(s, ws, &s.sessions[i]));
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

                let mut child_ws = if s.group_by == WorkspaceGroupBy::WorkspaceTree {
                    children_map.get(gk).cloned().unwrap_or_default()
                } else {
                    Vec::new()
                };
                if s.order_by == SessionOrderBy::Manual && !s.manual_workspace_order.is_empty() {
                    let base: HashMap<String, usize> = child_ws
                        .iter()
                        .enumerate()
                        .map(|(idx, k)| (k.clone(), idx))
                        .collect();
                    child_ws.sort_by_key(|k| {
                        s.manual_workspace_order
                            .iter()
                            .position(|x| x == k)
                            .map(|p| (0u8, p))
                            .unwrap_or_else(|| (1u8, base.get(k).copied().unwrap_or(usize::MAX)))
                    });
                }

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
                    let gk_c = gk.to_string();
                    let folder_active =
                        has_child_sel || (!collapsed && selected_in_group);
                    let folder_color = if folder_active { d.blue } else { d.tertiary };
                    let ws_menu_open = ws_hit
                        .as_ref()
                        .is_some_and(|(ws_id, _)| s.workspace_menu_open.as_deref() == Some(ws_id.as_str()));

                    let lead_slot = el()
                        .w(16.0)
                        .h(20.0)
                        .child(
                            el()
                                .w(16.0)
                                .h(20.0)
                                .center()
                                .group_opacity(if ws_menu_open { 0.0 } else { 1.0 }, 0.0)
                                .child(
                                    icon(
                                        if collapsed {
                                            &icons::FOLDER_CLOSE
                                        } else {
                                            &icons::FOLDER_OPEN
                                        },
                                        16.0,
                                    )
                                    .color(folder_color),
                                ),
                        )
                        .child(
                            el()
                                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                                .center()
                                .group_opacity(if ws_menu_open { 1.0 } else { 0.0 }, 1.0)
                                .child(
                                    icon(
                                        if collapsed {
                                            &icons::TRIANGLE_RIGHT
                                        } else {
                                            &icons::TRIANGLE_DOWN
                                        },
                                        14.0,
                                    )
                                    .color(d.tertiary),
                                ),
                        );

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
                        .fill(if ws_menu_open { d.sidebar_nav_hover } else { Color::TRANSPARENT })
                        .hover_fill(d.sidebar_nav_hover)
                        .hover_group()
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
                        let menu_open = ws_menu_open;
                        let ws_menu_id = ws_id.clone();
                        let trigger = row()
                            .key(format!("ws-menu-visual-{gk}"))
                            .w(20.0)
                            .h(20.0)
                            .radius(4.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(
                                el().w(16.0)
                                    .h(16.0)
                                    .center()
                                    .group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
                                    .child(icon(&icons::ELLIPSIS, 16.0).color(d.tertiary)),
                            );
                        let ren_id = ws_id.clone();
                        let ren_seed = ws_title.clone();
                        let del_id = ws_id.clone();
                        let del_title = ws_title.clone();
                        let ws_menu_aria = if crate::i18n::is_en(&s.locale) {
                            format!("Actions for workspace “{ws_title}”")
                        } else {
                            format!("工作区“{ws_title}”的操作")
                        };
                        let mut ws_menu = Menu::new(format!("ws-menu-{gk}"))
                            .label(ws_menu_aria.clone())
                            .trigger(trigger)
                            .open(menu_open)
                            .placement(Placement::BottomEnd)
                            .min_width(156.0);
                        if s.order_by == SessionOrderBy::Manual {
                            let non_empty_sibs: Vec<String> = ws_siblings
                                .iter()
                                .filter(|k| !k.is_empty())
                                .cloned()
                                .collect();
                            if let Some(pos) = non_empty_sibs.iter().position(|k| k == ws_id) {
                                if let Some(prev_ws) = pos.checked_sub(1).and_then(|p| non_empty_sibs.get(p).cloned()) {
                                    let ws_up = ws_id.clone();
                                    let sibs_up = non_empty_sibs.clone();
                                    ws_menu = ws_menu.item(
                                        MenuItem::new(crate::i18n::tr(&s.locale, "上移", "Move up"))
                                            .key(format!("ws-move-up-{gk}"))
                                            .lead(icon(&icons::CHEVRON_UP, 14.0).color(d.menu_icon))
                                            .on_select(move |s: &mut State| {
                                                s.workspace_menu_open = None;
                                                let mut seed = sibs_up.clone();
                                                seed.extend(s.workspaces.iter().map(|w| w.id.clone()));
                                                swap_manual_order(&mut s.manual_workspace_order, seed, &ws_up, &prev_ws);
                                                save_settings(s);
                                            }),
                                    );
                                }
                                if let Some(next_ws) = non_empty_sibs.get(pos + 1).cloned() {
                                    let ws_down = ws_id.clone();
                                    let sibs_down = non_empty_sibs;
                                    ws_menu = ws_menu.item(
                                        MenuItem::new(crate::i18n::tr(&s.locale, "下移", "Move down"))
                                            .key(format!("ws-move-down-{gk}"))
                                            .lead(icon(&icons::CHEVRON_DOWN, 14.0).color(d.menu_icon))
                                            .on_select(move |s: &mut State| {
                                                s.workspace_menu_open = None;
                                                let mut seed = sibs_down.clone();
                                                seed.extend(s.workspaces.iter().map(|w| w.id.clone()));
                                                swap_manual_order(&mut s.manual_workspace_order, seed, &ws_down, &next_ws);
                                                save_settings(s);
                                            }),
                                    );
                                }
                            }
                        }
                        if let Some(ws_obj) = ws_for(s, gk)
                            && !ws_obj.path.is_empty()
                        {
                            let ws_path = ws_obj.path.clone();
                            let ws_reveal = ws_path.clone();
                            let sub_entries = crate::header::open_in_app_submenu_entries(
                                s,
                                d,
                                ws_path,
                                &format!("ws-open-{gk}"),
                            );
                            ws_menu = ws_menu
                                .item(
                                    MenuItem::new(crate::i18n::tr(&s.locale, "在应用中打开", "Open in app"))
                                        .key(format!("ws-open-app-{gk}"))
                                        .lead(icon(&icons::FOLDER_OPEN, 14.0).color(d.menu_icon))
                                        .submenu(sub_entries, menu_open && s.workspace_menu_open_app_sub)
                                        .on_submenu(|s: &mut State, open| {
                                            s.workspace_menu_open_app_sub = open;
                                            if open && s.open_in_apps.is_empty() {
                                                s.send(Cmd::FetchOpenInApps);
                                            }
                                        }),
                                )
                                .item(
                                    MenuItem::new(crate::i18n::tr(&s.locale, "在文件夹显示", "Reveal in folder"))
                                        .key(format!("ws-reveal-{gk}"))
                                        .lead(icon(&icons::FOLDER_OPEN, 14.0).color(d.menu_icon))
                                        .on_select(move |s: &mut State| {
                                            s.workspace_menu_open = None;
                                            s.workspace_menu_open_app_sub = false;
                                            s.send(Cmd::OpenWorkspacePath {
                                                path: ws_reveal.clone(),
                                                application: None,
                                                reveal: true,
                                            });
                                        }),
                                )
                                .separator_keyed(format!("ws-sep-{gk}"));
                        }
                        ws_menu = ws_menu
                            .item(
                                MenuItem::new(crate::i18n::tr(&s.locale, "重命名", "Rename"))
                                    .key(format!("wsrename-item-{gk}"))
                                    .lead(icon(&icons::EDIT, 14.0).color(d.menu_icon))
                                    .on_select(move |s: &mut State| {
                                        s.workspace_menu_open = None;
                                        s.workspace_menu_open_app_sub = false;
                                        s.renaming_ws = Some(ren_id.clone());
                                        s.renaming = None;
                                        let mut edit = TextEdit::default();
                                        edit.insert(&ren_seed);
                                        let len = edit.text.len();
                                        edit.set_selection(0, len);
                                        s.rename_edit = edit;
                                        s.pending_focus_key = Some(format!("wsrename-input-{ren_id}"));
                                    }),
                            )
                            .separator_keyed(format!("ws-del-sep-{gk}"))
                            .item(
                                MenuItem::new(crate::i18n::tr(&s.locale, "删除工作区", "Remove workspace"))
                                    .key(format!("wsdelete-item-{gk}"))
                                    .danger(true)
                                    .lead(icon(&icons::TRASH, 14.0).color(d.error))
                                    .on_select(move |s: &mut State| {
                                        s.workspace_menu_open = None;
                                        s.workspace_menu_open_app_sub = false;
                                        s.delete_workspace =
                                            Some((del_id.clone(), del_title.clone()));
                                        s.delete_workspace_pending = false;
                                        s.delete_workspace_error = None;
                                    }),
                            );
                        let ws_menu_el = ws_menu
                            .on_close(|s: &mut State| {
                                s.workspace_menu_open = None;
                                s.workspace_menu_open_app_sub = false;
                            })
                            .build(&kit, layers)
                            .role("button")
                            .label(ws_menu_aria)
                            .focusable(true)
                            .on_press(move |s: &mut State| {
                                if s.workspace_menu_open.as_deref() == Some(ws_menu_id.as_str()) {
                                    s.workspace_menu_open = None;
                                    s.workspace_menu_open_app_sub = false;
                                } else {
                                    s.workspace_menu_open = Some(ws_menu_id.clone());
                                    s.workspace_menu_open_app_sub = false;
                                }
                            });
                        let create_ws = ws_id.clone();
                        let aria = if crate::i18n::is_en(&s.locale) {
                            format!("New chat in workspace “{ws_title}”")
                        } else {
                            format!("在工作区“{ws_title}”中新建会话")
                        };
                        let ws_new_btn = row()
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
                            });
                        hdr = hdr.child(
                            row()
                                .center_y()
                                .h(28.0)
                                .pl(6.0)
                                .pr(2.0)
                                .gap(4.0)
                                .radius(8.0)
                                .pin(None, Some(3.0), Some(6.0), Some(3.0))
                                .child(
                                    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                                        .radius(8.0)
                                        .fill(d.sidebar_nav_hover)
                                        .group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
                                        .inert(),
                                )
                                .child(ws_menu_el)
                                .child(
                                    el().group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
                                        .child(ws_new_btn),
                                ),
                        );
                    }

                    list_items.push(
                        hdr.on_press(move |s: &mut State| {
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
                            &child_ws,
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
                            .any(|c| c.is_subagent() && c.parent_id == info.id && c.running);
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

                    let same_section = |idx: usize| -> (bool, bool) {
                        let info = &s.sessions[idx];
                        let bos = info.blank && Some(&info.id) == s.selected.as_ref();
                        let pin = !bos
                            && !s.archived.contains(&info.id)
                            && s.pinned.iter().any(|x| x == &info.id);
                        (bos, pin)
                    };
                    for (pos, &i) in shown_indices.iter().enumerate() {
                        let sec = same_section(i);
                        let prev = pos
                            .checked_sub(1)
                            .and_then(|p| shown_indices.get(p).copied())
                            .filter(|&pi| !s.sessions[pi].blank && !s.archived.contains(&s.sessions[pi].id) && same_section(pi) == sec)
                            .map(|pi| s.sessions[pi].id.clone());
                        let next = shown_indices
                            .get(pos + 1)
                            .copied()
                            .filter(|&ni| !s.sessions[ni].blank && !s.archived.contains(&s.sessions[ni].id) && same_section(ni) == sec)
                            .map(|ni| s.sessions[ni].id.clone());
                        *visible += 1;
                        list_items.push(session_row(
                            s,
                            &s.sessions[i],
                            *row_i,
                            indent,
                            (!s.sessions[i].blank && !s.archived.contains(&s.sessions[i].id))
                                .then_some((prev, next)),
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
                    &root_keys,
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
                        s.sidebar_collapsed = false;
                        s.narrow_sidebar_expanded = true;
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

    let more_lbl = crate::i18n::tr(&s.locale, "更多", "More");
    let more_trigger = row()
        .key("nav-more-visual")
        .w_full()
        .h(34.0)
        .px(8.0)
        .gap(8.0)
        .radius(12.0)
        .center_y()
        .fill(if s.sidebar_more_menu_open {
            d.sidebar_nav_hover
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(d.sidebar_nav_hover)
        .child(icon(&icons::APPS_ADD, 16.0).color(d.text))
        .child(text(more_lbl).font(type_s14(400.0)).color(d.text));
    let more_menu = Menu::new("sidebar-more-menu")
        .label(more_lbl)
        .trigger(more_trigger)
        .open(s.sidebar_more_menu_open)
        .placement(Placement::BottomStart)
        .min_width(220.0)
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "固定“插件”到侧栏", "Pin Plugins"))
                .key("sidebar-more-pin-plugins")
                .checked(s.pin_plugins_nav)
                .on_select(|s: &mut State| {
                    s.pin_plugins_nav = !s.pin_plugins_nav;
                    crate::save_settings(s);
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "固定“自动化任务”到侧栏", "Pin Automations"))
                .key("sidebar-more-pin-schedules")
                .checked(s.pin_schedules_nav)
                .on_select(|s: &mut State| {
                    s.pin_schedules_nav = !s.pin_schedules_nav;
                    crate::save_settings(s);
                }),
        )
        .separator_keyed("sidebar-more-sep")
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "浏览更多插件", "Browse other plugins"))
                .key("sidebar-more-browse")
                .lead(icon(&icons::PLUGIN_PINWHEEL, 16.0).color(d.menu_icon))
                .on_select(|s: &mut State| {
                    s.sidebar_more_menu_open = false;
                    s.open_plugins_page();
                }),
        )
        .item(
            MenuItem::new(crate::i18n::tr(&s.locale, "创建你的插件", "Create your plugin"))
                .key("sidebar-more-create")
                .lead(icon(&icons::PLUS, 16.0).color(d.menu_icon))
                .on_select(|s: &mut State| {
                    s.sidebar_more_menu_open = false;
                    let cwd = s.new_session_cwd.text.trim().to_string();
                    s.create_or_reuse_blank_session(cwd);
                    s.staged_agent_preset = Some("cordis".into());
                    let prompt = crate::i18n::tr(
                        &s.locale,
                        "创建一个带左侧栏入口的 DSH 插件。",
                        "Create a DSH plugin with a left sidebar entry.",
                    );
                    if s.input.text.trim().is_empty() {
                        s.input = TextEdit::default();
                    } else if !s.input.text.ends_with('\n') {
                        s.input.insert("\n");
                    }
                    s.input.insert(prompt);
                    s.pending_focus_key = Some("composer".into());
                }),
        )
        .on_close(|s: &mut State| s.sidebar_more_menu_open = false)
        .build(&kit, layers)
        .role("button")
        .label(more_lbl)
        .focusable(true)
        .on_press(|s: &mut State| {
            let was = s.sidebar_more_menu_open;
            crate::close_all_popovers(s);
            s.sidebar_more_menu_open = !was;
        });

    let mut nav_col = col().w_full().px(2.0).gap(2.0).mb(8.0);
    if s.pin_plugins_nav {
        nav_col = nav_col.child(
            row()
                .key("nav-plugins")
                .role("button")
                .label(crate::i18n::tr(&s.locale, "插件", "Plugins"))
                .focusable(true)
                .w_full()
                .h(34.0)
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
                    s.dismiss_phone_drawer();
                    if s.view_plugins {
                        s.view_plugins = false;
                    } else {
                        s.open_plugins_page();
                    }
                }),
        );
    }
    if s.pin_schedules_nav {
        nav_col = nav_col.child(
            row()
                .key("nav-schedules")
                .role("button")
                .label(crate::i18n::tr(&s.locale, "自动化任务", "Automations"))
                .focusable(true)
                .w_full()
                .h(34.0)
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
                    s.dismiss_phone_drawer();
                    if s.view_schedules {
                        s.view_schedules = false;
                    } else {
                        s.open_schedules_page();
                    }
                }),
        );
    }
    nav_col = nav_col.child(more_menu);

    let mut root = col()
        .w(s.sidebar_width)
        .h_full()
        .fill(d.sidebar)
        .px(8.0)
        .pt(6.0)
        .pb(6.0)
        .child(
            row()
                .w_full()
                .h(40.0)
                .pl(8.0)
                .gap(8.0)
                .center_y()
                .child(
                    row()
                        .key("brand")
                        .role("button")
                        .label("DeepSeek Harness")
                        .focusable(true)
                        .h(24.0)
                        .gap(5.0)
                        .center_y()
                        .child(el().w(23.16).h(17.04).pixels_fit(&icons::deepseek_logo(s.dark), rune::SurfaceFit::Fit))
                        .child(el().w(130.0).h(20.0).pixels_fit(&icons::deepseek_wordmark(s.dark), rune::SurfaceFit::Fit))
                        .on_press(|s: &mut State| {
                            let cwd = s.new_session_cwd.text.trim().to_string();
                            s.create_or_reuse_blank_session(cwd);
                        }),
                ),
        )
        .child(
            row().w_full().px(4.0).mt(6.0).mb(4.0).child(
                row()
                    .key("new-session")
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "新会话", "New Session"))
                    .focusable(true)
                    .w_full()
                    .h(38.0)
                    .px(12.0)
                    .radius(12.0)
                    .center_y()
                    .fill(d.elevated_fill)
                    .hover_fill(d.floating_hover)
                    .hover_group()
                    .border(0.5, d.border_l3)
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .center()
                            .gap(6.0)
                            .child(icon(&icons::NEW_CHAT_MEDIUM, 14.0).color(d.text))
                            .child(text(crate::i18n::tr(&s.locale, "新会话", "New Session")).font(type_s14(500.0)).color(d.text)),
                    )
                    .child(
                        row()
                            .h_full()
                            .center_y()
                            .pin(None, Some(0.0), Some(12.0), Some(0.0))
                            .group_opacity(0.0, 1.0)
                            .child(text("Ctrl+N").font(type_xxs12(400.0)).color(d.tertiary)),
                    )
                    .on_press(|s: &mut State| {
                        let cwd = s.new_session_cwd.text.trim().to_string();
                        s.create_or_reuse_blank_session(cwd);
                    }),
            ),
        )
        .child(nav_col)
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
                .clip_fade(0.0, 0.0, 0.0, 24.0)
                .child(list),
        );

    if signed_in
        && let Some(acct) = &s.settings_ui.account_state
    {
        let pos_bonus: Vec<&net::AccountWalletDto> = acct
            .bonus_wallets
            .iter()
            .filter(|w| w.balance.trim().parse::<f64>().unwrap_or(0.0) > 0.0)
            .collect();
        if !pos_bonus.is_empty() {
            let show_cur = pos_bonus.len() > 1;
            let summary = pos_bonus
                .iter()
                .map(|w| {
                    let sym = if w.currency.eq_ignore_ascii_case("USD") { "$" } else { "¥" };
                    if show_cur {
                        format!("{}{sym}{}", w.currency, w.balance)
                    } else {
                        format!("{sym}{}", w.balance)
                    }
                })
                .collect::<Vec<_>>()
                .join(" · ");
            let title_lbl = crate::i18n::tr(&s.locale, "赠金可用", "Bonus balance");
            root = root.child(
                row()
                    .key("account-bonus-notice")
                    .role("button")
                    .label(format!("{title_lbl} {summary}"))
                    .focusable(true)
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .mb(6.0)
                    .gap(8.0)
                    .radius(10.0)
                    .center_y()
                    .fill(d.blue_bg)
                    .border(0.5, d.blue.alpha(0.25))
                    .hover_fill(d.hover)
                    .child(icon(&icons::SPARKLE, 14.0).color(d.blue))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(1.0)
                            .child(text(title_lbl).font(type_xxs12(500.0)).color(d.text))
                            .child(text(summary).font(type_xxs12(400.0)).color(d.blue).truncate()),
                    )
                    .child(icon(&icons::CHEVRON_RIGHT, 12.0).color(d.tertiary))
                    .on_press(|s: &mut State| s.open_settings("账号与余额")),
            );
        }
    }

    root.child(footer_widget(layers)).into()
}

#[cfg(test)]
mod tests {
    use super::{
        ACCOUNT_AVATAR, ACCOUNT_MENU_GUTTER, ACCOUNT_MENU_MAX_W, ACCOUNT_MENU_MIN_W,
        ACCOUNT_MENU_RADIUS, ACCOUNT_MENU_ROW_H, ACCOUNT_SETTINGS_SHORTCUT, ACCOUNT_TRIGGER_GAP,
        ACCOUNT_TRIGGER_H, ACCOUNT_TRIGGER_INSET, ACCOUNT_TRIGGER_PAD, ACCOUNT_TRIGGER_RADIUS,
        account_menu_labels,
    };

    #[test]
    fn signed_in_account_launcher_uses_the_official_size() {
        assert_eq!(ACCOUNT_TRIGGER_H, 44.0);
        assert_eq!(ACCOUNT_TRIGGER_PAD, 6.0);
        assert_eq!(ACCOUNT_TRIGGER_GAP, 8.0);
        assert_eq!(ACCOUNT_TRIGGER_RADIUS, 12.0);
        assert_eq!(ACCOUNT_TRIGGER_INSET, 2.0);
        assert_eq!(ACCOUNT_AVATAR, 24.0);
        assert_eq!(ACCOUNT_MENU_MIN_W, 144.0);
        assert_eq!(ACCOUNT_MENU_MAX_W, 360.0);
        assert_eq!(ACCOUNT_MENU_GUTTER, 4.0);
        assert_eq!(ACCOUNT_MENU_RADIUS, 16.0);
        assert_eq!(ACCOUNT_MENU_ROW_H, 34.0);
        assert_eq!(ACCOUNT_SETTINGS_SHORTCUT, "Ctrl + ,");
        assert_eq!(account_menu_labels(false), ["设置", "意见反馈", "退出登录"]);
        assert_eq!(account_menu_labels(true), ["Settings", "Feedback", "Sign out"]);
    }
}
