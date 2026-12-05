//! Wave 4 右侧栏 Workspace Files 树形浏览 + DocumentPreview 多视图文档预览
//!（对标 dsh-client-ui-sidebar-files / dsh-client-ui-sidebar-documentpreview）。

use crate::browser_engine::{BrowserCmd, BrowserEngine, cdp_modifiers, map_rune_key_to_cdp};
use crate::net::{Cmd, WorkspaceDirListing};
use crate::theme::{Dsw, dsw, dsw_kit, hexrgb, mono_style, type_t11, type_xs13, type_xxs12};
use crate::{State, icons, open_in_app_dispatch, timeline};
use rune::{
    Align, Color, Drag, El, Image, KeyEvent, NativeSurface, Phase, PointerButton, PointerEvent,
    GrowthSpec, ScrollSpec, Span, SurfaceFit, TextEdit, Tx, WheelEvent, col, el, icon, row, text,
    text_input,
};
use rune_kit::zoom_pan::{Canvas, ZoomPan};
use rune_kit::{Placement, Popover};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Default)]
pub(crate) struct FilesTreeState {
    pub(crate) root_path: String,
    pub(crate) expanded_dirs: BTreeSet<String>,
    pub(crate) listings: HashMap<String, Result<WorkspaceDirListing, String>>,
    pub(crate) loading: BTreeSet<String>,
    pub(crate) auto_refresh: bool,
    pub(crate) watching: BTreeSet<String>,
    pub(crate) filter_edit: TextEdit,
    pub(crate) search_case_sensitive: bool,
    pub(crate) search_whole_word: bool,
    pub(crate) show_hidden: bool,
    pub(crate) search_settings_scope: Option<String>,
}

impl FilesTreeState {
    pub(crate) fn new(root_path: String) -> Self {
        let mut expanded_dirs = BTreeSet::new();
        if !root_path.is_empty() {
            expanded_dirs.insert(root_path.clone());
        }
        Self {
            root_path,
            expanded_dirs,
            listings: HashMap::new(),
            loading: BTreeSet::new(),
            auto_refresh: true,
            watching: BTreeSet::new(),
            filter_edit: TextEdit::default(),
            search_case_sensitive: false,
            search_whole_word: false,
            show_hidden: false,
            search_settings_scope: None,
        }
    }
}

fn name_matches_filter(name: &str, needle: &str, case_sensitive: bool, whole_word: bool) -> bool {
    if needle.is_empty() {
        return true;
    }
    if whole_word {
        let stem = name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name);
        if case_sensitive {
            name == needle || stem == needle
        } else {
            name.eq_ignore_ascii_case(needle) || stem.eq_ignore_ascii_case(needle)
        }
    } else if case_sensitive {
        name.contains(needle)
    } else {
        name.to_lowercase().contains(&needle.to_lowercase())
    }
}

fn file_icon_and_color(name: &str, d: Dsw) -> (&'static rune::Icon, Color) {
    if is_img_ext(name) {
        return (&icons::IMAGE, hexrgb(0x2DD4BF, 1.0));
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let col = match ext.as_str() {
        "rs" => hexrgb(0xE07A5F, 1.0),
        "ts" | "tsx" | "mts" | "cts" => d.blue,
        "js" | "jsx" | "mjs" | "cjs" => hexrgb(0xE5C07B, 1.0),
        "py" => hexrgb(0x7EC699, 1.0),
        "md" | "markdown" => hexrgb(0x56B6C2, 1.0),
        "json" | "jsonl" | "toml" | "yaml" | "yml" => hexrgb(0xC678DD, 1.0),
        "html" | "htm" | "css" | "scss" => hexrgb(0xF97583, 1.0),
        _ => d.secondary,
    };
    (&icons::FILE_TEXT, col)
}

fn dir_matches_filter(tree: &FilesTreeState, dir_path: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let Some(Ok(listing)) = tree.listings.get(dir_path) else {
        return false;
    };
    for e in &listing.entries {
        if !tree.show_hidden && e.name.starts_with('.') {
            continue;
        }
        if name_matches_filter(
            &e.name,
            needle,
            tree.search_case_sensitive,
            tree.search_whole_word,
        ) {
            return true;
        }
        if e.kind == "directory" {
            let child = join_child_path(&listing.path, &e.name);
            if dir_matches_filter(tree, &child, needle) {
                return true;
            }
        }
    }
    false
}

pub(crate) fn join_child_path(parent: &str, name: &str) -> String {
    if parent.is_empty() || parent == "." {
        return name.to_string();
    }
    let sep = if parent.contains('\\') { '\\' } else { '/' };
    let trimmed = parent.trim_end_matches(['/', '\\']);
    format!("{trimmed}{sep}{name}")
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", (bytes as f64) / 1024.0)
    } else {
        format!("{:.1} MB", (bytes as f64) / (1024.0 * 1024.0))
    }
}

fn render_dir_children(
    s: &State,
    tree: &FilesTreeState,
    dir_path: &str,
    depth: usize,
    filter: &str,
    out: &mut Vec<El>,
) {
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    if tree.loading.contains(dir_path) && !tree.listings.contains_key(dir_path) {
        out.push(
            row()
                .w_full()
                .h(26.0)
                .pl(12.0 + (depth as f32) * 14.0)
                .center_y()
                .child(text(if en { "Loading…" } else { "正在读取…" }).font(type_t11(400.0)).color(d.tertiary))
                .into(),
        );
        return;
    }

    let Some(res) = tree.listings.get(dir_path) else {
        return;
    };
    match res {
        Err(err) => {
            let msg = if err.contains("outside") {
                if en {
                    "This folder is outside the workspace and cannot be read.".to_string()
                } else {
                    "这个目录在工作区之外，侧栏不会读取它。".to_string()
                }
            } else if err.contains("not found") || err.contains("ENOENT") {
                if en {
                    "Directory not found. It may have been moved or deleted.".to_string()
                } else {
                    "这个目录不在了。可能已被移动或删除。".to_string()
                }
            } else if err.contains("not a directory") || err.contains("ENOTDIR") {
                if en { "Not a directory.".to_string() } else { "这不是一个目录。".to_string() }
            } else if en {
                format!("Failed to read: {err}")
            } else {
                format!("读取失败：{err}")
            };
            out.push(
                row()
                    .w_full()
                    .px(12.0)
                    .pl(12.0 + (depth as f32) * 14.0)
                    .py(6.0)
                    .child(text(msg).font(type_t11(400.0)).color(d.error).wrap())
                    .into(),
            );
        }
        Ok(listing) => {
            if listing.entries.is_empty() {
                out.push(
                    row()
                        .w_full()
                        .h(26.0)
                        .pl(12.0 + (depth as f32) * 14.0)
                        .center_y()
                        .child(text(if en { "Empty folder" } else { "空目录" }).font(type_t11(400.0)).color(d.caption))
                        .into(),
                );
                return;
            }
            let mut sorted = listing.entries.clone();
            sorted.sort_by(|a, b| {
                let da = a.kind == "directory";
                let db = b.kind == "directory";
                db.cmp(&da).then_with(|| natural_cmp(&a.name, &b.name))
            });
            for entry in sorted {
                if !tree.show_hidden && entry.name.starts_with('.') {
                    continue;
                }
                let child_path = join_child_path(&listing.path, &entry.name);
                let is_dir = entry.kind == "directory";
                let is_other = entry.kind != "file" && !is_dir;
                if !filter.is_empty() {
                    let self_match = name_matches_filter(
                        &entry.name,
                        filter,
                        tree.search_case_sensitive,
                        tree.search_whole_word,
                    );
                    let child_match = is_dir && dir_matches_filter(tree, &child_path, filter);
                    if !self_match && !child_match {
                        continue;
                    }
                }
                let expanded = is_dir && (tree.expanded_dirs.contains(&child_path) || !filter.is_empty());
                let indent = 10.0 + (depth as f32) * 14.0;
                let path_click = child_path.clone();

                let mut r = row()
                    .key(format!("file-node-{}", child_path))
                    .role("button")
                    .label(entry.name.clone())
                    .focusable(true)
                    .w_full()
                    .h(28.0)
                    .pl(indent)
                    .pr(10.0)
                    .gap(6.0)
                    .center_y()
                    .radius(6.0)
                    .hover_fill(d.hover);

                if is_dir {
                    r = r
                        .child(
                            icon(
                                if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT },
                                11.0,
                            )
                            .color(d.tertiary),
                        )
                        .child(icon(&icons::FOLDER, 13.0).color(d.blue));
                } else {
                    let (fic, fcol) = file_icon_and_color(&entry.name, d);
                    r = r.child(el().w(11.0)).child(icon(fic, 13.0).color(fcol));
                }

                r = r.child(
                    text(entry.name.clone())
                        .font(type_xxs12(400.0))
                        .color(if is_other { d.caption } else { d.text })
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                );
                if let Some(sz) = entry.size
                    && !is_dir
                {
                    r = r.child(text(format_bytes(sz)).font(type_t11(400.0)).color(d.caption));
                } else if is_other {
                    r = r.child(text(if en { "Unavailable" } else { "不可打开" }).font(type_t11(400.0)).color(d.caption));
                }

                if is_dir {
                    r = r.on_press(move |s: &mut State| {
                        s.toggle_workspace_dir(&path_click);
                    });
                } else if !is_other {
                    r = r.on_press(move |s: &mut State| {
                        s.open_file_in_right_sidebar(&path_click);
                    });
                }
                out.push(r.into());

                if expanded {
                    render_dir_children(s, tree, &child_path, depth + 1, filter, out);
                }
            }
            if listing.truncated {
                out.push(
                    row()
                        .w_full()
                        .px(12.0)
                        .pl(12.0 + (depth as f32) * 14.0)
                        .py(6.0)
                        .child(
                            text(if en { "Too many entries; showing a subset." } else { "条目太多，只显示了一部分。" })
                                .font(type_t11(400.0))
                                .color(d.warn_label),
                        )
                        .into(),
                );
            }
        }
    }
}

#[allow(dead_code)]
pub(crate) fn files_panel_view(s: &State, layers: &mut Vec<El>) -> El {
    files_panel_view_scoped(s, layers, "tab")
}

pub(crate) fn files_panel_view_scoped(s: &State, layers: &mut Vec<El>, scope: &str) -> El {
    let sk = |base: &str| -> String {
        if scope == "tab" {
            base.to_string()
        } else {
            format!("{base}-{scope}")
        }
    };
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let sid = s.selected.clone().unwrap_or_default();
    let cwd = s
        .sessions
        .iter()
        .find(|sess| sess.id == sid)
        .map(|sess| sess.cwd.clone())
        .unwrap_or_default();

    let tree = s.right_dock.files_tree(&sid);
    let root_label = tree
        .map(|t| t.root_path.as_str())
        .filter(|p| !p.is_empty())
        .unwrap_or(if cwd.is_empty() { "." } else { cwd.as_str() })
        .to_string();
    let auto_on = tree.is_none_or(|t| t.auto_refresh);

    let header = row()
        .w_full()
        .min_h(36.0)
        .px(10.0)
        .py(5.0)
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(icon(&icons::FOLDER_OPEN, 13.5).color(d.blue))
        .child(
            text(root_label.clone())
                .font(type_xxs12(500.0))
                .color(d.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            row()
                .key(sk("files-auto-refresh"))
                .role("button")
                .label(if auto_on {
                    crate::i18n::tr(&s.locale, "关闭自动刷新", "Turn off auto refresh")
                } else {
                    crate::i18n::tr(&s.locale, "开启自动刷新", "Turn on auto refresh")
                })
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .radius(6.0)
                .center_y()
                .fill(if auto_on { d.blue.alpha(0.14) } else { d.layer_1 })
                .border(0.8, if auto_on { d.blue.alpha(0.4) } else { d.border_l1 })
                .child(
                    text(crate::i18n::tr(&s.locale, "自动刷新", "Auto refresh"))
                        .font(type_t11(500.0))
                        .color(if auto_on { d.blue } else { d.secondary }),
                )
                .on_press(|s: &mut State| {
                    s.toggle_files_auto_refresh();
                }),
        )
        .child(
            row()
                .key(sk("files-reload"))
                .role("button")
                .label(crate::i18n::tr(&s.locale, "重新读取", "Reload"))
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::REFRESH, 12.5).color(d.secondary))
                .on_press(|s: &mut State| {
                    s.reload_workspace_files();
                }),
        )
        .child(
            row()
                .key(sk("files-reveal"))
                .role("button")
                .label(crate::i18n::tr(&s.locale, "在文件管理器中打开", "Reveal in file manager"))
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::RIGHT_UP, 12.5).color(d.secondary))
                .on_press(move |s: &mut State| {
                    if !cwd.is_empty() {
                        s.send(crate::net::Cmd::OpenWorkspacePath {
                            path: cwd.clone(),
                            application: None,
                            reveal: true,
                        });
                    } else {
                        s.reload_workspace_files();
                    }
                }),
        );

    let mut body = col().w_full().grow(1.0).min_h(0.0).fill(d.base).child(header);
    if sid.is_empty() {
        return body
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .px(16.0)
                    .child(
                        text(crate::i18n::tr(&s.locale, "请先选择会话", "Select a chat first"))
                            .font(type_xxs12(400.0))
                            .color(d.tertiary),
                    ),
            )
            .into();
    }

    let Some(tree) = tree else {
        return body
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .px(16.0)
                    .child(
                        text(crate::i18n::tr(&s.locale, "正在读取…", "Loading…"))
                            .font(type_xxs12(400.0))
                            .color(d.tertiary),
                    ),
            )
            .into();
    };

    if tree.root_path.is_empty() {
        return body
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .px(16.0)
                    .child(
                        text(crate::i18n::tr(&s.locale, "这个会话没有工作区目录。", "This chat has no workspace folder."))
                            .font(type_xxs12(400.0))
                            .color(d.tertiary),
                    ),
            )
            .into();
    }

    let sid_f = sid.clone();
    let en = crate::i18n::is_en(&s.locale);
    let active_opts = (tree.search_case_sensitive as u8)
        + (tree.search_whole_word as u8)
        + (tree.show_hidden as u8);
    let sid_pop = sid.clone();
    let opt_row = |key_s: String, label_s: &'static str, checked: bool, on_tog: fn(&mut FilesTreeState)| {
        let sid_o = sid.clone();
        row()
            .key(key_s)
            .role("menuitemcheckbox")
            .label(label_s)
            .focusable(true)
            .w_full()
            .h(28.0)
            .px(10.0)
            .gap(8.0)
            .center_y()
            .radius(6.0)
            .hover_fill(d.hover)
            .child(
                row()
                    .w(14.0)
                    .h(14.0)
                    .radius(4.0)
                    .center()
                    .fill(if checked { d.blue } else { Color::TRANSPARENT })
                    .border(0.8, if checked { d.blue } else { d.border_l3 })
                    .child(if checked {
                        icon(&icons::CHECK, 9.5).color(d.inverted_fg).into()
                    } else {
                        el().w(0.0).h(0.0).into()
                    }),
            )
            .child(text(label_s).font(type_xxs12(400.0)).color(d.text))
            .on_press(move |s: &mut State| {
                if let Some(t) = s.right_dock.files_by_session.get_mut(&sid_o) {
                    on_tog(t);
                }
            })
    };
    let search_pop_menu = col()
        .min_w(168.0)
        .py(4.0)
        .gap(2.0)
        .child(opt_row(
            sk("files-opt-case"),
            if en { "Match case" } else { "区分大小写" },
            tree.search_case_sensitive,
            |t| t.search_case_sensitive = !t.search_case_sensitive,
        ))
        .child(opt_row(
            sk("files-opt-word"),
            if en { "Whole word / filename" } else { "全字匹配" },
            tree.search_whole_word,
            |t| t.search_whole_word = !t.search_whole_word,
        ))
        .child(opt_row(
            sk("files-opt-hidden"),
            if en { "Show hidden files" } else { "显示隐藏文件" },
            tree.show_hidden,
            |t| t.show_hidden = !t.show_hidden,
        ));
    let scope_s = scope.to_string();
    let scope_toggle = scope.to_string();
    let search_open = tree.search_settings_scope.as_deref() == Some(scope);
    let search_settings_btn = Popover::new(sk("files-search-settings-pop"))
        .label(if en { "Search settings" } else { "搜索设置" })
        .trigger(
            row()
                .key(sk("files-search-settings"))
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .fill(if active_opts > 0 { d.blue.alpha(0.14) } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .child(icon(&icons::SLIDERS_TWO, 11.5).color(if active_opts > 0 { d.blue } else { d.secondary })),
        )
        .open(search_open)
        .placement(Placement::BottomEnd)
        .gutter(4.0)
        .padding(4.0)
        .child(search_pop_menu)
        .on_close(move |s: &mut State| {
            if let Some(t) = s.right_dock.files_by_session.get_mut(&sid_pop)
                && t.search_settings_scope.as_deref() == Some(scope_s.as_str())
            {
                t.search_settings_scope = None;
            }
        })
        .build(&kit, layers)
        .role("button")
        .label(if en { "Search settings" } else { "搜索设置" })
        .focusable(true)
        .on_press(move |s: &mut State| {
            let sid_cur = s.selected.clone().unwrap_or_default();
            if let Some(t) = s.right_dock.files_by_session.get_mut(&sid_cur) {
                if t.search_settings_scope.as_deref() == Some(scope_toggle.as_str()) {
                    t.search_settings_scope = None;
                } else {
                    t.search_settings_scope = Some(scope_toggle.clone());
                }
            }
        });

    let filter_bar = row()
        .w_full()
        .px(8.0)
        .py(5.0)
        .gap(5.0)
        .center_y()
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(8.0)
                .gap(5.0)
                .radius(6.0)
                .center_y()
                .fill(d.input)
                .border(0.8, d.border_l2)
                .child(icon(&icons::SEARCH, 11.5).color(d.tertiary))
                .child(
                    text_input(&tree.filter_edit, type_xxs12(400.0))
                        .key(sk("files-filter-input"))
                        .label(crate::i18n::tr(&s.locale, "过滤文件名", "Filter files"))
                        .single_line()
                        .color(d.text)
                        .placeholder(
                            crate::i18n::tr(&s.locale, "过滤文件名称…", "Filter by filename…"),
                            d.caption,
                        )
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(move |s: &mut State| {
                            match s.right_dock.files_by_session.get_mut(&sid_f) {
                                Some(t) => &mut t.filter_edit,
                                None => &mut s.orphan_edit,
                            }
                        }),
                ),
        )
        .child(search_settings_btn);

    let filter = tree.filter_edit.text.trim().to_string();
    let mut rows = Vec::new();
    let root = tree.root_path.clone();
    render_dir_children(s, tree, &root, 0, &filter, &mut rows);
    if rows.is_empty() && !filter.is_empty() {
        rows.push(
            row()
                .w_full()
                .px(12.0)
                .py(10.0)
                .center()
                .child(
                    text(crate::i18n::tr(&s.locale, "没有匹配的已展开文件", "No matching expanded files"))
                        .font(type_t11(400.0))
                        .color(d.caption),
                )
                .into(),
        );
    }
    let tree_col = col().w_full().px(6.0).py(6.0).gap(1.0).children(rows);
    body = body.child(filter_bar).child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(tree_col),
    );
    body.into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocViewerKind {
    Markdown,
    Code,
    PlainText,
    Image,
    CsvTable,
    HtmlSource,
    Pdf,
    Office,
    Fallback,
}

impl DocViewerKind {
    pub(crate) fn label(self, en: bool) -> &'static str {
        match self {
            DocViewerKind::Markdown => "Markdown",
            DocViewerKind::Code => if en { "Code" } else { "代码" },
            DocViewerKind::PlainText => if en { "Plain text" } else { "纯文本" },
            DocViewerKind::Image => if en { "Image" } else { "图片" },
            DocViewerKind::CsvTable => if en { "Table" } else { "表格" },
            DocViewerKind::HtmlSource => "HTML",
            DocViewerKind::Pdf => "PDF",
            DocViewerKind::Office => "Office",
            DocViewerKind::Fallback => if en { "Preview" } else { "预览" },
        }
    }
}

pub(crate) struct DocPreviewState {
    pub(crate) path: String,
    pub(crate) title: String,
    pub(crate) viewer: DocViewerKind,
    pub(crate) source_mode: bool,
    pub(crate) wrap: bool,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) text_content: String,
    pub(crate) lines_loaded: u64,
    pub(crate) eof: bool,
    pub(crate) absolute_path: String,
    pub(crate) version: String,
    pub(crate) total_bytes: Option<u64>,
    pub(crate) image: Option<Image>,
    pub(crate) image_landed: bool,
    pub(crate) image_bytes: Option<Vec<u8>>,
    pub(crate) disk_changed: bool,
    pub(crate) disk_absent: bool,
    pub(crate) find_open: bool,
    pub(crate) find_edit: TextEdit,
    pub(crate) find_last_query: String,
    pub(crate) find_matches: Vec<usize>,
    pub(crate) find_idx: usize,
    pub(crate) hl_cache_key: (String, usize, bool),
    pub(crate) hl_line_spans: Vec<Vec<Span>>,
    pub(crate) open_menu_open: bool,
    pub(crate) viewer_menu_open: bool,
    pub(crate) nav_open: bool,
    pub(crate) frontmatter_open: bool,
    pub(crate) target_line: Option<usize>,
    pub(crate) svg_pixels: Option<(rune::Pixels, (u32, u32))>,
    pub(crate) zoom_pan: ZoomPan,
    pub(crate) img_viewport: [f32; 2],
    pub(crate) html_tab_id: u64,
    pub(crate) html_surface: Option<NativeSurface>,
    pub(crate) html_viewport_px: (u32, u32),
    pub(crate) html_content_hash: u64,
    pub(crate) html_focused: bool,
    pub(crate) pdf_temp_path: Option<String>,
    pub(crate) start_line: usize,
    pub(crate) pending_scroll_line: Option<usize>,
    pub(crate) sheets: Vec<SheetGrid>,
    pub(crate) sheet_index: usize,
    table_text_len: usize,
    table_bytes_len: usize,
    table_version: String,
    pdf_checked_source: Option<String>,
    pdf_nav_url: Option<String>,
    pdf_nav_dirty: bool,
    html_text_len: usize,
    html_version: String,
}

impl std::fmt::Debug for DocPreviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocPreviewState")
            .field("path", &self.path)
            .field("viewer", &self.viewer)
            .field("loading", &self.loading)
            .finish()
    }
}

pub(crate) fn ext_lang(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "py" => "python",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "jsx" => "javascript",
        "json" | "jsonl" => "json",
        "md" | "markdown" => "markdown",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "ps1" | "psm1" => "powershell",
        "html" | "htm" => "html",
        "css" | "scss" => "css",
        "cpp" | "cc" | "cxx" | "h" | "hpp" => "cpp",
        "c" => "c",
        "go" => "go",
        "java" | "kt" => "java",
        "sql" => "sql",
        "xml" | "svg" => "xml",
        _ => "",
    }
}

fn is_img_ext(path: &str) -> bool {
    matches!(
        path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg"
    )
}

pub(crate) fn is_workbook_zip(path: &str) -> bool {
    matches!(
        path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str(),
        "xlsx" | "xlsm" | "xltx" | "xltm"
    )
}

pub(crate) fn detect_viewer(path: &str) -> DocViewerKind {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" => DocViewerKind::Markdown,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" => DocViewerKind::Image,
        "csv" | "tsv" | "xlsx" | "xlsm" | "xltx" | "xltm" => DocViewerKind::CsvTable,
        "html" | "htm" => DocViewerKind::HtmlSource,
        "pdf" => DocViewerKind::Pdf,
        "doc" | "docx" | "ppt" | "pptx" => DocViewerKind::Office,
        // 官方表格预览不含旧版 xls。这里也不再把它转成 PDF。
        "xls" => DocViewerKind::Fallback,
        "zip" | "exe" | "dll" | "pdb" | "bin" => DocViewerKind::Fallback,
        _ if !ext_lang(path).is_empty() => DocViewerKind::Code,
        _ => DocViewerKind::PlainText,
    }
}

pub(crate) fn split_yaml_frontmatter(src: &str) -> (Option<Vec<(String, String)>>, &str) {
    let after_open = if let Some(rest) = src.strip_prefix("---\r\n") {
        rest
    } else if let Some(rest) = src.strip_prefix("---\n") {
        rest
    } else {
        return (None, src);
    };
    let mut scan = 0usize;
    let mut end_idx = None;
    let mut body_start = None;
    for line in after_open.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" {
            end_idx = Some(scan);
            body_start = Some(scan + line.len());
            break;
        }
        scan += line.len();
    }
    let (Some(ei), Some(bs)) = (end_idx, body_start) else {
        return (None, src);
    };
    let yaml = &after_open[..ei];
    let mut pairs = Vec::new();
    for line in yaml.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = t.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
            if !key.is_empty() {
                pairs.push((key, val));
            }
        }
    }
    if pairs.is_empty() {
        return (None, src);
    }
    (Some(pairs), &after_open[bs..])
}

pub(crate) fn normalize_rel_path(base_dir: &str, rel: &str) -> String {
    let sep = if base_dir.contains('\\') { '\\' } else { '/' };
    let mut parts: Vec<String> = Vec::new();
    if !base_dir.is_empty() && base_dir != "." {
        for p in base_dir.split(['/', '\\']).filter(|s| !s.is_empty()) {
            parts.push(p.to_string());
        }
    }
    for seg in rel.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                if !parts.is_empty() {
                    parts.pop();
                }
            }
            other => parts.push(other.to_string()),
        }
    }
    if parts.is_empty() {
        rel.to_string()
    } else if base_dir.starts_with('/') {
        format!("/{}", parts.join("/"))
    } else {
        parts.join(&sep.to_string())
    }
}

/// 将 Markdown 内相对路径图片（`![alt](./foo.png)` / `assets/bar.png`）解析为工作区路径，供预览缓存拉取。
pub(crate) fn resolve_md_relative_images(doc_path: &str, md: &str) -> String {
    let dir = doc_path
        .rsplit_once(['/', '\\'])
        .map(|(d, _)| d)
        .unwrap_or("");
    if dir.is_empty() {
        return md.to_string();
    }
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(idx) = rest.find("![") {
        out.push_str(&rest[..idx]);
        let after = &rest[idx..];
        let Some(close_br) = after.find("](") else {
            out.push_str("![");
            rest = &after[2..];
            continue;
        };
        let paren_start = close_br + 2;
        let Some(rel_end) = after[paren_start..].find(')') else {
            out.push_str("![");
            rest = &after[2..];
            continue;
        };
        let target_raw = after[paren_start..paren_start + rel_end].trim();
        let (url_part, title_part) = if let Some((u, t)) = target_raw.split_once(char::is_whitespace) {
            (u, Some(t))
        } else {
            (target_raw, None)
        };
        let clean = url_part.trim_matches(|c| c == '<' || c == '>');
        let lower = clean.to_ascii_lowercase();
        let is_abs_or_remote = clean.is_empty()
            || clean.starts_with('/')
            || clean.starts_with('\\')
            || lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("data:")
            || clean.get(1..3) == Some(":\\")
            || clean.get(1..3) == Some(":/");
        if is_abs_or_remote {
            out.push_str(&after[..paren_start + rel_end + 1]);
        } else {
            let resolved = normalize_rel_path(dir, clean);
            out.push_str(&after[..paren_start]);
            out.push_str(&resolved);
            if let Some(t) = title_part {
                out.push(' ');
                out.push_str(t);
            }
            out.push(')');
        }
        rest = &after[paren_start + rel_end + 1..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn is_svg_path(path: &str) -> bool {
    path.rsplit('.')
        .next()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

pub(crate) fn fnv1a_bytes(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub(crate) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        let ca = ab[i];
        let cb = bb[j];
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let mut ia = i;
            while ia < ab.len() && ab[ia].is_ascii_digit() {
                ia += 1;
            }
            let mut jb = j;
            while jb < bb.len() && bb[jb].is_ascii_digit() {
                jb += 1;
            }
            let na = &ab[i..ia];
            let nb = &bb[j..jb];
            let sa = na.iter().position(|&c| c != b'0').unwrap_or(na.len());
            let sb = nb.iter().position(|&c| c != b'0').unwrap_or(nb.len());
            let ord = (na.len() - sa)
                .cmp(&(nb.len() - sb))
                .then_with(|| na[sa..].cmp(&nb[sb..]))
                .then_with(|| na.len().cmp(&nb.len()));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            i = ia;
            j = jb;
        } else {
            let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len()).then_with(|| a.cmp(b))
}

impl DocPreviewState {
    pub(crate) fn new(path: String) -> Self {
        let title = path
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&path)
            .to_string();
        let viewer = detect_viewer(&path);
        Self {
            path,
            title,
            viewer,
            source_mode: false,
            wrap: true,
            loading: true,
            error: None,
            text_content: String::new(),
            lines_loaded: 0,
            eof: true,
            absolute_path: String::new(),
            version: String::new(),
            total_bytes: None,
            image: None,
            image_landed: false,
            image_bytes: None,
            disk_changed: false,
            disk_absent: false,
            find_open: false,
            find_edit: TextEdit::default(),
            find_last_query: String::new(),
            find_matches: Vec::new(),
            find_idx: 0,
            hl_cache_key: (String::new(), 0, false),
            hl_line_spans: Vec::new(),
            open_menu_open: false,
            viewer_menu_open: false,
            nav_open: false,
            frontmatter_open: false,
            target_line: None,
            svg_pixels: None,
            zoom_pan: ZoomPan::new(),
            img_viewport: [480.0, 360.0],
            html_tab_id: 0,
            html_surface: None,
            html_viewport_px: (0, 0),
            html_content_hash: 0,
            html_focused: false,
            pdf_temp_path: None,
            start_line: 1,
            pending_scroll_line: None,
            sheets: Vec::new(),
            sheet_index: 0,
            table_text_len: usize::MAX,
            table_bytes_len: usize::MAX,
            table_version: String::new(),
            pdf_checked_source: None,
            pdf_nav_url: None,
            pdf_nav_dirty: false,
            html_text_len: usize::MAX,
            html_version: String::new(),
        }
    }

    pub(crate) fn recompute_find(&mut self) {
        self.find_matches.clear();
        self.find_idx = 0;
        let q = self.find_edit.text.trim().to_lowercase();
        if q.is_empty() {
            return;
        }
        for (idx, ln) in self.text_content.lines().enumerate() {
            if ln.to_lowercase().contains(&q) {
                self.find_matches.push(idx);
            }
        }
    }

    pub(crate) fn sync_state(&mut self, dark: bool, developer_tools: bool, engine: &BrowserEngine) -> bool {
        let mut changed = false;
        if let Some(img) = &self.image
            && !self.image_landed
            && (img.is_ready() || img.error().is_some())
        {
            self.image_landed = true;
            changed = true;
        }
        let lang = ext_lang(&self.path);
        let desired_key = (self.path.clone(), self.text_content.len(), dark);
        if self.hl_cache_key != desired_key {
            self.hl_cache_key = desired_key;
            let previewing_html = self.viewer == DocViewerKind::HtmlSource && !self.source_mode && developer_tools;
            self.hl_line_spans = if lang.is_empty() || self.text_content.is_empty() || previewing_html {
                Vec::new()
            } else {
                compute_line_spans(lang, &self.text_content, dark)
            };
            if self.find_open {
                self.recompute_find();
            }
            changed = true;
        }
        if self.find_open && self.find_last_query != self.find_edit.text {
            self.find_last_query = self.find_edit.text.clone();
            self.recompute_find();
            changed = true;
        }
        if self.viewer == DocViewerKind::CsvTable {
            self.refresh_sheets();
        }
        // Keep 表示浏览器已经开着，这一帧内容没变，不要再克隆 HTML 或探测文件。
        let browser_want = if self.source_mode || rune::is_headless() || self.error.is_some() {
            BrowserWant::Off
        } else if self.viewer == DocViewerKind::HtmlSource && developer_tools && !self.text_content.is_empty() {
            if self.html_tab_id == 0
                || self.html_text_len != self.text_content.len()
                || self.html_version != self.version
            {
                self.html_text_len = self.text_content.len();
                self.html_version = self.version.clone();
                self.html_content_hash = fnv1a_bytes(self.text_content.as_bytes());
                BrowserWant::Send(BrowserCmd::SetHtml(self.text_content.clone()))
            } else {
                BrowserWant::Keep
            }
        } else if matches!(self.viewer, DocViewerKind::Pdf | DocViewerKind::Office) {
            let source = self.pdf_temp_path.clone().filter(|p| !p.is_empty()).or_else(|| {
                (self.viewer == DocViewerKind::Pdf && !self.absolute_path.is_empty()).then(|| self.absolute_path.clone())
            });
            if self.pdf_checked_source != source {
                self.pdf_checked_source = source.clone();
                self.pdf_nav_url = source.as_deref().filter(|p| std::path::Path::new(p).is_file()).map(file_url_for);
                self.pdf_nav_dirty = true;
            }
            if self.pdf_nav_url.is_some() {
                if self.html_tab_id == 0 || self.pdf_nav_dirty {
                    let url = self.pdf_nav_url.clone().unwrap_or_default();
                    self.pdf_nav_dirty = false;
                    self.html_content_hash = fnv1a_bytes(url.as_bytes());
                    BrowserWant::Send(BrowserCmd::Navigate(url))
                } else {
                    BrowserWant::Keep
                }
            } else {
                BrowserWant::Off
            }
        } else {
            BrowserWant::Off
        };

        if let BrowserWant::Send(cmd) = browser_want {
            if self.html_tab_id == 0 {
                let tid = engine.alloc_tab_id();
                self.html_tab_id = tid;
                self.html_surface = engine.start_tab(tid, true, Some(cmd));
                if self.html_surface.is_some() {
                    engine.send(tid, BrowserCmd::SetColorScheme(dark));
                }
                self.html_viewport_px = (0, 0);
                changed = true;
            } else {
                engine.send(self.html_tab_id, cmd);
            }
        } else if matches!(browser_want, BrowserWant::Off) && self.html_tab_id != 0 {
            engine.close_tab(self.html_tab_id);
            self.html_tab_id = 0;
            self.html_surface = None;
            self.html_viewport_px = (0, 0);
            self.html_content_hash = 0;
            self.html_text_len = usize::MAX;
            self.html_version.clear();
            changed = true;
        }
        changed
    }

    fn refresh_sheets(&mut self) {
        let bytes_len = self.image_bytes.as_ref().map(|b| b.len()).unwrap_or(0);
        if self.table_text_len == self.text_content.len()
            && self.table_bytes_len == bytes_len
            && self.table_version == self.version
        {
            return;
        }
        self.table_text_len = self.text_content.len();
        self.table_bytes_len = bytes_len;
        self.table_version = self.version.clone();
        if is_workbook_zip(&self.path) {
            if let Some(bytes) = &self.image_bytes {
                match sheets_from_xlsx(bytes) {
                    Ok(sheets) => {
                        self.sheets = sheets;
                        self.error = None;
                    }
                    Err(()) => {
                        self.sheets.clear();
                        self.error = Some("这个表格打不开".to_string());
                    }
                }
            }
            return;
        }
        if self.text_content.is_empty() {
            self.sheets.clear();
            return;
        }
        let tab = self.path.to_ascii_lowercase().ends_with(".tsv");
        let (rows, truncated) = parse_csv_rows_limited(&self.text_content, tab, MAX_SHEET_ROWS, MAX_SHEET_COLS);
        self.sheets = vec![SheetGrid {
            name: String::new(),
            rows,
            truncated,
        }];
    }
}

enum BrowserWant {
    Off,
    Keep,
    Send(BrowserCmd),
}

fn file_url_for(path: &str) -> String {
    let encoded = encode_file_url_path(&path.replace('\\', "/"));
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

fn encode_file_url_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        match b {
            b'%' => out.push_str("%25"),
            b'#' => out.push_str("%23"),
            b'?' => out.push_str("%3F"),
            b' ' => out.push_str("%20"),
            _ => out.push(b as char),
        }
    }
    out
}

pub(crate) fn highlight_single_line(lang: &str, line: &str, dark: bool) -> Vec<Span> {
    if lang.is_empty() || line.is_empty() {
        return Vec::new();
    }
    let theme = rune_kit::syntax::SyntaxTheme::from_kit(&dsw_kit(dark));
    let hls = rune_kit::syntax::highlight(Some(lang), line);
    theme.spans(&hls, 0)
}

pub(crate) fn compute_line_spans(lang: &str, code: &str, dark: bool) -> Vec<Vec<Span>> {
    if code.is_empty() {
        return Vec::new();
    }
    let theme = rune_kit::syntax::SyntaxTheme::from_kit(&dsw_kit(dark));
    let hls = rune_kit::syntax::highlight(Some(lang), code);
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut line_start = 0usize;
    for part in code.split('\n') {
        let len_no_cr = part.strip_suffix('\r').unwrap_or(part).len();
        ranges.push((line_start, line_start + len_no_cr));
        line_start += part.len() + 1;
    }
    let mut out = vec![Vec::new(); ranges.len()];
    let mut li = 0usize;
    for &(ref range, paint) in hls.iter() {
        while li < ranges.len() && ranges[li].1 <= range.start {
            li += 1;
        }
        let mut cur_li = li;
        while cur_li < ranges.len() && ranges[cur_li].0 < range.end {
            let (ls, le) = ranges[cur_li];
            let s = range.start.max(ls);
            let e = range.end.min(le);
            if e > s {
                let mut sp = Span::new(s - ls, e - ls).color(theme.paint(paint));
                if let rune_kit::syntax::Paint::Kind(k) = paint {
                    sp.weight = theme.weight(k);
                }
                out[cur_li].push(sp);
            }
            cur_li += 1;
        }
    }
    out
}

pub(crate) fn intra_line_diff_ranges(
    old: &str,
    new: &str,
) -> (Option<std::ops::Range<usize>>, Option<std::ops::Range<usize>>) {
    if old == new {
        return (None, None);
    }
    let old_chars: Vec<(usize, char)> = old.char_indices().collect();
    let new_chars: Vec<(usize, char)> = new.char_indices().collect();
    let mut pref = 0usize;
    while pref < old_chars.len() && pref < new_chars.len() && old_chars[pref].1 == new_chars[pref].1 {
        pref += 1;
    }
    let mut suf = 0usize;
    while suf + pref < old_chars.len()
        && suf + pref < new_chars.len()
        && old_chars[old_chars.len() - 1 - suf].1 == new_chars[new_chars.len() - 1 - suf].1
    {
        suf += 1;
    }
    let old_start = old_chars.get(pref).map_or(old.len(), |x| x.0);
    let old_end = old_chars
        .get(old_chars.len().saturating_sub(suf))
        .map_or(old.len(), |x| x.0);
    let new_start = new_chars.get(pref).map_or(new.len(), |x| x.0);
    let new_end = new_chars
        .get(new_chars.len().saturating_sub(suf))
        .map_or(new.len(), |x| x.0);
    let r_old = (old_end > old_start).then_some(old_start..old_end);
    let r_new = (new_end > new_start).then_some(new_start..new_end);
    (r_old, r_new)
}

const MAX_SHEET_ROWS: usize = 2000;
const MAX_SHEET_COLS: usize = 32;

#[derive(Clone)]
pub(crate) struct SheetGrid {
    pub(crate) name: String,
    pub(crate) rows: Vec<Vec<String>>,
    pub(crate) truncated: bool,
}

pub(crate) fn parse_csv_rows_limited(
    src: &str,
    tab_delim: bool,
    max_rows: usize,
    max_cols: usize,
) -> (Vec<Vec<String>>, bool) {
    let delim = if tab_delim { '\t' } else { ',' };
    let mut truncated = false;
    let mut rows = Vec::new();
    let mut cur_row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = src.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            in_quotes = true;
        } else if c == delim {
            if cur_row.len() < max_cols {
                cur_row.push(std::mem::take(&mut field));
            } else {
                truncated = true;
                field.clear();
            }
        } else if c == '\n' {
            if cur_row.len() < max_cols {
                cur_row.push(std::mem::take(&mut field));
            } else {
                truncated = true;
                field.clear();
            }
            rows.push(std::mem::take(&mut cur_row));
            if rows.len() >= max_rows {
                truncated = true;
                return (rows, truncated);
            }
        } else if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            if cur_row.len() < max_cols {
                cur_row.push(std::mem::take(&mut field));
            } else {
                truncated = true;
                field.clear();
            }
            rows.push(std::mem::take(&mut cur_row));
            if rows.len() >= max_rows {
                truncated = true;
                return (rows, truncated);
            }
        } else {
            if cur_row.len() < max_cols {
                field.push(c);
            } else {
                truncated = true;
            }
        }
    }
    if !field.is_empty() || !cur_row.is_empty() {
        if cur_row.len() < max_cols {
            cur_row.push(field);
        } else {
            truncated = true;
        }
        rows.push(cur_row);
    }
    (rows, truncated)
}

pub(crate) fn sheets_from_xlsx(bytes: &[u8]) -> Result<Vec<SheetGrid>, ()> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| ())?;
    let shared = zip_text(&mut archive, "xl/sharedStrings.xml")
        .map(|xml| shared_strings(&xml))
        .unwrap_or_default();
    let sheets = workbook_sheets(&mut archive);
    if sheets.is_empty() {
        return Err(());
    }
    let mut out = Vec::new();
    for (name, path) in sheets.into_iter().take(8) {
        let Some(xml) = zip_text(&mut archive, &path) else {
            continue;
        };
        out.push(sheet_from_xml(&name, &xml, &shared));
    }
    if out.is_empty() { Err(()) } else { Ok(out) }
}

fn zip_text(archive: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>, name: &str) -> Option<String> {
    let mut file = archive.by_name(name).ok()?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut file, &mut text).ok()?;
    Some(text)
}

fn workbook_sheets(archive: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>) -> Vec<(String, String)> {
    let Some(book) = zip_text(archive, "xl/workbook.xml") else {
        return vec![("Sheet1".into(), "xl/worksheets/sheet1.xml".into())];
    };
    let rels = zip_text(archive, "xl/_rels/workbook.xml.rels").unwrap_or_default();
    let mut id_to_target = std::collections::HashMap::<String, String>::new();
    let mut reader = quick_xml::Reader::from_str(&rels);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Empty(e)) | Ok(quick_xml::events::Event::Start(e))
                if local_xml_name(e.name().as_ref()) == b"Relationship" =>
            {
                let mut id = String::new();
                let mut target = String::new();
                for attr in e.attributes().flatten() {
                    match local_xml_name(attr.key.as_ref()) {
                        b"Id" => id = attr_string(&attr),
                        b"Target" => target = attr_string(&attr),
                        _ => {}
                    }
                }
                if !id.is_empty() && !target.is_empty() {
                    id_to_target.insert(id, xl_target(&target));
                }
            }
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    let mut sheets = Vec::new();
    let mut reader = quick_xml::Reader::from_str(&book);
    buf.clear();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Empty(e)) | Ok(quick_xml::events::Event::Start(e))
                if local_xml_name(e.name().as_ref()) == b"sheet" =>
            {
                let mut name = String::new();
                let mut id = String::new();
                for attr in e.attributes().flatten() {
                    match local_xml_name(attr.key.as_ref()) {
                        b"name" => name = attr_string(&attr),
                        b"id" => id = attr_string(&attr),
                        _ => {}
                    }
                }
                if let Some(path) = id_to_target.get(&id) {
                    sheets.push((if name.is_empty() { format!("Sheet{}", sheets.len() + 1) } else { name }, path.clone()));
                }
            }
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    if sheets.is_empty() {
        vec![("Sheet1".into(), "xl/worksheets/sheet1.xml".into())]
    } else {
        sheets
    }
}

fn xl_target(target: &str) -> String {
    let t = target.trim_start_matches('/');
    if t.starts_with("xl/") { t.to_string() } else { format!("xl/{t}") }
}

fn local_xml_name(qname: &[u8]) -> &[u8] {
    qname.rsplit(|b| *b == b':').next().unwrap_or(qname)
}

fn xml_text(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn attr_string(attr: &quick_xml::events::attributes::Attribute<'_>) -> String {
    xml_text(&attr.value)
}

fn shared_strings(xml: &str) -> Vec<String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut out = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut cur = String::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e)) => match local_xml_name(e.name().as_ref()) {
                b"si" => {
                    in_si = true;
                    cur.clear();
                }
                b"t" if in_si => in_t = true,
                _ => {}
            },
            Ok(quick_xml::events::Event::Text(t)) if in_t => {
                cur.push_str(&xml_text(t.as_ref()));
            }
            Ok(quick_xml::events::Event::End(e)) => match local_xml_name(e.name().as_ref()) {
                b"t" => in_t = false,
                b"si" => {
                    in_si = false;
                    in_t = false;
                    out.push(std::mem::take(&mut cur));
                }
                _ => {}
            },
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn sheet_from_xml(name: &str, xml: &str, shared: &[String]) -> SheetGrid {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;
    let mut row_idx = 0usize;
    let mut in_c = false;
    let mut kind = String::new();
    let mut col = 0usize;
    let mut value = String::new();
    let mut in_v = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e)) => match local_xml_name(e.name().as_ref()) {
                b"row" => {
                    row_idx = e
                        .attributes()
                        .flatten()
                        .find(|a| local_xml_name(a.key.as_ref()) == b"r")
                        .and_then(|a| attr_string(&a).parse::<usize>().ok())
                        .map(|n| n.saturating_sub(1))
                        .unwrap_or(rows.len());
                }
                b"c" => {
                    in_c = true;
                    kind.clear();
                    value.clear();
                    col = 0;
                    for attr in e.attributes().flatten() {
                        match local_xml_name(attr.key.as_ref()) {
                            b"r" => col = col_index(&attr_string(&attr)).unwrap_or(0),
                            b"t" => kind = attr_string(&attr),
                            _ => {}
                        }
                    }
                }
                b"v" | b"t" if in_c => in_v = true,
                _ => {}
            },
            Ok(quick_xml::events::Event::Text(t)) if in_v => {
                value.push_str(&xml_text(t.as_ref()));
            }
            Ok(quick_xml::events::Event::End(e)) => match local_xml_name(e.name().as_ref()) {
                b"v" | b"t" => in_v = false,
                b"c" => {
                    let shown = if kind == "s" {
                        value.parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default()
                    } else {
                        std::mem::take(&mut value)
                    };
                    if put_sheet_cell(&mut rows, row_idx, col, shown) {
                        truncated = true;
                    }
                    in_c = false;
                    in_v = false;
                    kind.clear();
                }
                _ => {}
            },
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    SheetGrid { name: name.to_string(), rows, truncated }
}

fn col_index(cell_ref: &str) -> Option<usize> {
    let mut n = 0usize;
    let mut any = false;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            any = true;
            n = n.saturating_mul(26).saturating_add((b.to_ascii_uppercase() - b'A') as usize + 1);
        } else {
            break;
        }
    }
    any.then(|| n.saturating_sub(1))
}

fn put_sheet_cell(rows: &mut Vec<Vec<String>>, row: usize, col: usize, value: String) -> bool {
    if row >= MAX_SHEET_ROWS || col >= MAX_SHEET_COLS {
        return true;
    }
    while rows.len() <= row {
        rows.push(Vec::new());
    }
    let line = &mut rows[row];
    while line.len() <= col {
        line.push(String::new());
    }
    line[col] = value;
    false
}

pub(crate) fn document_preview_view(
    s: &State,
    pane_idx: usize,
    tab_idx: usize,
    doc: &DocPreviewState,
    layers: &mut Vec<El>,
) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let path_owned = doc.path.clone();
    let abs_or_rel = if !doc.absolute_path.is_empty() {
        doc.absolute_path.clone()
    } else if !std::path::Path::new(&doc.path).is_absolute()
        && let Some(cwd) = s
            .selected
            .as_ref()
            .and_then(|sid| s.sessions.iter().find(|ss| &ss.id == sid))
            .map(|ss| ss.cwd.as_str())
            .filter(|c| !c.is_empty())
    {
        std::path::Path::new(cwd)
            .join(&doc.path)
            .to_string_lossy()
            .into_owned()
    } else {
        doc.path.clone()
    };
    let is_svg = is_svg_path(&doc.path);
    let detected = detect_viewer(&doc.path);
    let active_kind = if doc.viewer == DocViewerKind::HtmlSource && !s.developer_tools && !doc.source_mode {
        DocViewerKind::Code
    } else {
        doc.viewer
    };

    // Viewer mode dropdown options
    let mut viewer_opts: Vec<(DocViewerKind, bool)> = Vec::new();
    match detected {
        DocViewerKind::Markdown => {
            viewer_opts.push((DocViewerKind::Markdown, false));
            viewer_opts.push((DocViewerKind::Code, true));
            viewer_opts.push((DocViewerKind::PlainText, true));
        }
        DocViewerKind::CsvTable => {
            viewer_opts.push((DocViewerKind::CsvTable, false));
            viewer_opts.push((DocViewerKind::PlainText, true));
        }
        DocViewerKind::HtmlSource => {
            if s.developer_tools {
                viewer_opts.push((DocViewerKind::HtmlSource, false));
            }
            viewer_opts.push((DocViewerKind::Code, true));
            viewer_opts.push((DocViewerKind::PlainText, true));
        }
        DocViewerKind::Image => {
            viewer_opts.push((DocViewerKind::Image, false));
            if is_svg {
                viewer_opts.push((DocViewerKind::Code, true));
            }
        }
        DocViewerKind::Pdf => {
            viewer_opts.push((DocViewerKind::Pdf, false));
            viewer_opts.push((DocViewerKind::Fallback, false));
        }
        DocViewerKind::Office => {
            viewer_opts.push((DocViewerKind::Office, false));
            viewer_opts.push((DocViewerKind::Fallback, false));
        }
        DocViewerKind::Code => {
            viewer_opts.push((DocViewerKind::Code, false));
            viewer_opts.push((DocViewerKind::PlainText, false));
        }
        DocViewerKind::PlainText => {
            viewer_opts.push((DocViewerKind::PlainText, false));
            viewer_opts.push((DocViewerKind::Code, false));
        }
        DocViewerKind::Fallback => {
            viewer_opts.push((DocViewerKind::Fallback, false));
            viewer_opts.push((DocViewerKind::PlainText, false));
        }
    }

    let mut viewer_menu_col = col().min_w(130.0).py(4.0).gap(2.0);
    for (vk, src_mode_flag) in viewer_opts {
        let lbl = vk.label(en);
        let selected = active_kind == vk;
        let path_v = doc.path.clone();
        viewer_menu_col = viewer_menu_col.child(
            row()
                .role("menuitemradio")
                .label(lbl)
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(if selected { d.hover } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .child(text(lbl).font(type_xxs12(if selected { 500.0 } else { 400.0 })).color(d.text).grow(1.0))
                .child(if selected {
                    icon(&icons::CHECK, 11.0).color(d.blue).into()
                } else {
                    el().w(11.0).h(11.0).into()
                })
                .on_press(move |s: &mut State| {
                    let needs_reload = {
                        let Some(sid) = s.selected.clone() else { return };
                        let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx) else { return };
                        let was_empty = dp.text_content.is_empty();
                        dp.viewer = vk;
                        dp.source_mode = src_mode_flag;
                        dp.viewer_menu_open = false;
                        !src_mode_flag
                            && ((matches!(vk, DocViewerKind::Pdf | DocViewerKind::Office) && dp.pdf_temp_path.is_none())
                                || (matches!(vk, DocViewerKind::Code | DocViewerKind::PlainText) && was_empty))
                    };
                    if needs_reload {
                        s.reload_doc_preview(&path_v);
                    }
                }),
        );
    }
    let viewer_dropdown = Popover::new(format!("doc-viewer-pop-{pane_idx}-{tab_idx}"))
        .label(if en { "Viewer mode" } else { "预览模式" })
        .trigger(
            row()
                .key(format!("doc-viewer-btn-{pane_idx}-{tab_idx}"))
                .h(24.0)
                .px(8.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .fill(d.layer_1)
                .hover_fill(d.hover)
                .child(text(active_kind.label(en)).font(type_t11(400.0)).color(d.secondary))
                .child(icon(&icons::CHEVRON_DOWN, 10.0).color(d.tertiary)),
        )
        .open(doc.viewer_menu_open)
        .placement(Placement::BottomEnd)
        .gutter(4.0)
        .padding(4.0)
        .child(viewer_menu_col)
        .on_close(move |s: &mut State| {
            if let Some(sid) = s.selected.clone()
                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
            {
                dp.viewer_menu_open = false;
            }
        })
        .build(&kit, layers)
        .role("button")
        .label(if en { "Switch viewer" } else { "切换预览器" })
        .focusable(true)
        .on_press(move |s: &mut State| {
            if let Some(sid) = s.selected.clone()
                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
            {
                dp.viewer_menu_open = !dp.viewer_menu_open;
            }
        });

    let mut bar = row()
        .w_full()
        .h(36.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .fill(d.base)
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(
            icon(
                if doc.viewer == DocViewerKind::Image {
                    &icons::IMAGE
                } else {
                    &icons::FILE_TEXT
                },
                13.0,
            )
            .color(d.blue),
        )
        .child(
            text(doc.path.clone())
                .font(type_xxs12(500.0))
                .color(d.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .help(abs_or_rel.clone()),
        )
        .child(viewer_dropdown);

    let show_wrap_btn = matches!(active_kind, DocViewerKind::Code | DocViewerKind::PlainText) || doc.source_mode;
    if show_wrap_btn {
        let wrap_tip = if doc.wrap {
            if en { "Disable word wrap" } else { "关闭自动换行" }
        } else if en {
            "Enable word wrap"
        } else {
            "开启自动换行"
        };
        bar = bar.child(
            row()
                .key(format!("doc-wrap-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(wrap_tip)
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .fill(if doc.wrap { d.hover } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .help(wrap_tip)
                .child(icon(if doc.wrap { &icons::WRAP_FILL } else { &icons::NOWRAP_FILL }, 12.0).color(d.secondary))
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                    {
                        dp.wrap = !dp.wrap;
                    }
                }),
        );
    }

    let can_find = matches!(
        doc.viewer,
        DocViewerKind::Code | DocViewerKind::PlainText | DocViewerKind::HtmlSource
    ) || ((doc.viewer == DocViewerKind::Markdown || doc.viewer == DocViewerKind::CsvTable || is_svg) && doc.source_mode);

    let reload_path = doc.path.clone();
    let default_open_target = abs_or_rel.clone();
    let open_trigger = row()
        .key(format!("doc-open-app-{pane_idx}-{tab_idx}"))
        .h(24.0)
        .px(5.0)
        .radius(5.0)
        .center()
        .hover_fill(d.hover)
        .child(icon(&icons::CHEVRON_DOWN, 10.0).color(d.tertiary));

    let cached_apps = s.path_apps.get(&abs_or_rel);
    let mut open_menu = col().min_w(196.0).py(4.0).gap(1.0);
    {
        let target = abs_or_rel.clone();
        let reveal_lbl = crate::i18n::tr(&s.locale, "在文件管理器中显示", "Reveal in file manager");
        open_menu = open_menu.child(
            row()
                .role("menuitem")
                .label(reveal_lbl)
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .hover_fill(d.hover)
                .child(icon(&icons::FOLDER_OPEN, 12.0).color(d.secondary))
                .child(text(reveal_lbl).font(type_xxs12(400.0)).color(d.text))
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                    {
                        dp.open_menu_open = false;
                    }
                    s.send(crate::net::Cmd::OpenWorkspacePath {
                        path: target.clone(),
                        application: None,
                        reveal: true,
                    });
                }),
        );
    }
    if let Some(apps) = cached_apps
        && !apps.is_empty()
    {
        let en = crate::i18n::is_en(&s.locale);
        open_menu = open_menu.child(el().w_full().h(0.5).my(2.0).fill(d.border_l1));
        for app in apps {
            let aid = app.id.clone();
            let aname = app.name.clone();
            let target = abs_or_rel.clone();
            let mut item = row()
                .role("menuitem")
                .label(if en { format!("Open in {aname}") } else { format!("在 {aname} 中打开") })
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .hover_fill(d.hover)
                .child(icon(&icons::RIGHT_UP, 11.5).color(d.secondary))
                .child(text(aname).font(type_xxs12(400.0)).color(d.text).truncate().grow(1.0).min_w(0.0));
            if app.is_default {
                item = item.child(
                    text(crate::i18n::tr(&s.locale, "默认", "Default"))
                        .font(type_t11(500.0))
                        .color(d.tertiary),
                );
            }
            open_menu = open_menu.child(item.on_press(move |s: &mut State| {
                if let Some(sid) = s.selected.clone()
                    && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                {
                    dp.open_menu_open = false;
                }
                s.send(crate::net::Cmd::OpenWorkspacePath {
                    path: target.clone(),
                    application: Some(aid.clone()),
                    reveal: false,
                });
            }));
        }
    } else if !s.open_in_apps.is_empty() {
        let en = crate::i18n::is_en(&s.locale);
        open_menu = open_menu.child(el().w_full().h(0.5).my(2.0).fill(d.border_l1));
        for app in &s.open_in_apps {
            let aid = app.id.clone();
            let lbl = icons::open_in_app_label_for(&aid, &s.locale);
            let target = abs_or_rel.clone();
            open_menu = open_menu.child(
                row()
                    .role("menuitem")
                    .label(if en { format!("Open in {lbl}") } else { format!("在 {lbl} 中打开") })
                    .focusable(true)
                    .w_full()
                    .h(28.0)
                    .px(10.0)
                    .gap(6.0)
                    .center_y()
                    .radius(6.0)
                    .hover_fill(d.hover)
                    .child(icon(&icons::RIGHT_UP, 11.5).color(d.secondary))
                    .child(text(lbl.to_string()).font(type_xxs12(400.0)).color(d.text))
                    .on_press(move |s: &mut State| {
                        if let Some(sid) = s.selected.clone()
                            && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                        {
                            dp.open_menu_open = false;
                        }
                        open_in_app_dispatch(s, &aid, Some(target.clone()));
                    }),
            );
        }
    }

    let fetch_path = abs_or_rel.clone();
    let open_pop = Popover::new(format!("doc-open-pop-{pane_idx}-{tab_idx}"))
        .label(crate::i18n::tr(&s.locale, "选择应用打开文件", "Choose application to open file"))
        .trigger(open_trigger)
        .open(doc.open_menu_open)
        .placement(Placement::BottomEnd)
        .gutter(6.0)
        .padding(4.0)
        .child(rune_kit::popover::fit_scroll(open_menu).max_h(260.0))
        .on_close(move |s: &mut State| {
            if let Some(sid) = s.selected.clone()
                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
            {
                dp.open_menu_open = false;
            }
        })
        .build(&kit, layers)
        .role("button")
        .label(crate::i18n::tr(&s.locale, "使用系统应用打开", "Open with system app"))
        .focusable(true)
        .on_press(move |s: &mut State| {
            let opening = if let Some(sid) = s.selected.clone()
                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
            {
                dp.open_menu_open = !dp.open_menu_open;
                dp.open_menu_open
            } else {
                false
            };
            if opening && !fetch_path.is_empty() && !s.path_apps.contains_key(&fetch_path) {
                s.send(crate::net::Cmd::FetchPathApps { path: fetch_path.clone() });
            }
        });

    let open_split = row()
        .h(24.0)
        .radius(5.0)
        .fill(d.layer_1)
        .center_y()
        .child(
            row()
                .key(format!("doc-open-default-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Open with default app" } else { "使用默认应用打开" })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::RIGHT_UP, 12.0).color(d.secondary))
                .on_press(move |s: &mut State| {
                    let app_id = s
                        .path_apps
                        .get(&default_open_target)
                        .and_then(|apps| apps.iter().find(|a| a.is_default).or_else(|| apps.first()))
                        .map(|a| a.id.clone());
                    s.send(Cmd::OpenWorkspacePath {
                        path: default_open_target.clone(),
                        application: app_id.clone(),
                        reveal: false,
                    });
                }),
        )
        .child(open_pop);

    bar = bar
        .child(
            row()
                .key(format!("doc-reload-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(crate::i18n::tr(&s.locale, "重新加载", "Reload"))
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::REFRESH, 12.0).color(d.secondary))
                .on_press(move |s: &mut State| {
                    s.reload_doc_preview(&reload_path);
                }),
        )
        .child(open_split)
        .child(
            row()
                .key(format!("doc-nav-toggle-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Toggle file tree" } else { "展开/收起工作区文件树" })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .fill(if doc.nav_open { d.hover } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .child(icon(&icons::PANEL_LEFT, 12.0).color(if doc.nav_open { d.text } else { d.secondary }))
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                    {
                        dp.nav_open = !dp.nav_open;
                    }
                }),
        );

    if can_find {
        bar = bar.child(
            row()
                .key(format!("doc-find-btn-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if en { "Find in document" } else { "在文档中查找" })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .fill(if doc.find_open { d.hover } else { Color::TRANSPARENT })
                .hover_fill(d.hover)
                .child(icon(&icons::SEARCH, 12.0).color(if doc.find_open { d.text } else { d.secondary }))
                .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                    {
                        dp.find_open = !dp.find_open;
                        if dp.find_open {
                            dp.recompute_find();
                            tx.focus(&format!("doc-find-input-{pane_idx}-{tab_idx}"), true);
                        }
                    }
                }),
        );
    }

    let mut root = col()
        .key(format!("doc-preview-{pane_idx}-{tab_idx}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .focusable(true)
        .no_focus_ring()
        .fill(d.base)
        .child(bar)
        .on_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if can_find && ev.mods.ctrl && !ev.mods.alt && ev.is_command('f') {
                if let Some(sid) = s.selected.clone()
                    && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                {
                    dp.find_open = !dp.find_open;
                    if dp.find_open {
                        dp.recompute_find();
                        tx.focus(&format!("doc-find-input-{pane_idx}-{tab_idx}"), true);
                    }
                }
                return true;
            }
            false
        });

    if doc.find_open && can_find {
        let count_txt = if doc.find_matches.is_empty() {
            "0/0".to_string()
        } else {
            format!("{}/{}", doc.find_idx + 1, doc.find_matches.len())
        };
        let total_matches = doc.find_matches.len();
        let en = crate::i18n::is_en(&s.locale);
        root = root.child(
            row()
                .w_full()
                .h(32.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .fill(d.layer_1)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                .child(icon(&icons::SEARCH, 12.0).color(d.tertiary))
                .child(
                    text_input(&doc.find_edit, type_xxs12(400.0))
                        .key(format!("doc-find-input-{pane_idx}-{tab_idx}"))
                        .label(if en { "Find in document" } else { "文档内查找" })
                        .single_line()
                        .color(d.text)
                        .placeholder(if en { "Find in document…" } else { "查找文档内容…" }, d.caption)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(move |s: &mut State| {
                            let sid = s.selected.clone().unwrap_or_default();
                            match s.right_dock.doc_mut(&sid, pane_idx, tab_idx) {
                                Some(dp) => &mut dp.find_edit,
                                None => &mut s.orphan_edit,
                            }
                        })
                        .on_input_key(move |s: &mut State, ev: &rune::KeyEvent, _tx| {
                            if matches!(ev.key, rune::Key::Escape) {
                                if let Some(sid) = s.selected.clone()
                                    && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                                {
                                    dp.find_open = false;
                                }
                                return true;
                            }
                            false
                        })
                        .on_submit(move |s: &mut State, tx| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                            {
                                dp.recompute_find();
                                if !dp.find_matches.is_empty() {
                                    dp.find_idx = (dp.find_idx + 1) % dp.find_matches.len();
                                    let line_no = dp.find_matches[dp.find_idx];
                                    tx.scroll_into_view(format!("doc-line-{pane_idx}-{tab_idx}-{line_no}"));
                                }
                            }
                        }),
                )
                .child(text(count_txt).font(type_t11(400.0)).color(d.tertiary))
                .child(
                    row()
                        .role("button")
                        .label(if en { "Previous match" } else { "上一处" })
                        .focusable(total_matches > 0)
                        .w(22.0)
                        .h(22.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CHEVRON_UP, 11.0).color(d.secondary))
                        .on_press_tx(move |s: &mut State, tx| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                                && !dp.find_matches.is_empty()
                            {
                                dp.find_idx = if dp.find_idx == 0 {
                                    dp.find_matches.len() - 1
                                } else {
                                    dp.find_idx - 1
                                };
                                let line_no = dp.find_matches[dp.find_idx];
                                tx.scroll_into_view(format!("doc-line-{pane_idx}-{tab_idx}-{line_no}"));
                            }
                        }),
                )
                .child(
                    row()
                        .role("button")
                        .label(if en { "Next match" } else { "下一处" })
                        .focusable(total_matches > 0)
                        .w(22.0)
                        .h(22.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CHEVRON_DOWN, 11.0).color(d.secondary))
                        .on_press_tx(move |s: &mut State, tx| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                                && !dp.find_matches.is_empty()
                            {
                                dp.find_idx = (dp.find_idx + 1) % dp.find_matches.len();
                                let line_no = dp.find_matches[dp.find_idx];
                                tx.scroll_into_view(format!("doc-line-{pane_idx}-{tab_idx}-{line_no}"));
                            }
                        }),
                )
                .child(
                    row()
                        .role("button")
                        .label(if en { "Close find" } else { "关闭查找" })
                        .focusable(true)
                        .w(22.0)
                        .h(22.0)
                        .radius(4.0)
                        .center()
                        .hover_fill(d.hover)
                        .child(icon(&icons::CLOSE, 11.0).color(d.secondary))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                            {
                                dp.find_open = false;
                            }
                        }),
                ),
        );
    }

    if doc.disk_changed || doc.disk_absent {
        let p_rel = path_owned.clone();
        let en = crate::i18n::is_en(&s.locale);
        let reload_lbl = if en { "Reload" } else { "重新加载" };
        root = root.child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .fill(if doc.disk_absent { d.error_bg } else { d.warn_bg })
                .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                .child(icon(&icons::INFO, 12.0).color(if doc.disk_absent { d.error } else { d.warn_label }))
                .child(
                    text(if doc.disk_absent {
                        if en {
                            "File has been removed or renamed on disk."
                        } else {
                            "文件已在磁盘被移除或重命名。"
                        }
                    } else if en {
                        "File changed on disk. Reload for the latest content."
                    } else {
                        "文件已在磁盘更新，可重新加载最新内容。"
                    })
                    .font(type_t11(400.0))
                    .color(if doc.disk_absent { d.error } else { d.warn_label })
                    .grow(1.0),
                )
                .child(
                    row()
                        .key(format!("doc-banner-reload-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label(reload_lbl)
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(5.0)
                        .center()
                        .fill(d.blue)
                        .child(text(reload_lbl).font(type_t11(500.0)).color(d.inverted_fg))
                        .on_press(move |s: &mut State| {
                            s.reload_doc_preview(&p_rel);
                        }),
                ),
        );
    }

    if doc.loading && doc.text_content.is_empty() && doc.image.is_none() && doc.svg_pixels.is_none() && doc.pdf_temp_path.is_none() {
        return root
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .child(
                        text(crate::i18n::tr(&s.locale, "文档渲染中...", "Rendering document…"))
                            .font(type_xxs12(400.0))
                            .color(d.tertiary),
                    ),
            )
            .into();
    }

    if let Some(err) = &doc.error {
        let retry_lbl = crate::i18n::tr(&s.locale, "重试", "Retry");
        return root
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .px(18.0)
                    .gap(8.0)
                    .child(icon(&icons::WARNING_TRIANGLE, 20.0).color(d.error))
                    .child(text(err.clone()).font(type_xxs12(400.0)).color(d.error).wrap())
                    .child(
                        row()
                            .role("button")
                            .label(retry_lbl)
                            .focusable(true)
                            .h(28.0)
                            .px(12.0)
                            .radius(6.0)
                            .center()
                            .fill(d.layer_1)
                            .border(0.8, d.border_l2)
                            .child(text(retry_lbl).font(type_xxs12(500.0)).color(d.text))
                            .on_press(move |s: &mut State| {
                                s.reload_doc_preview(&path_owned);
                            }),
                    ),
            )
            .into();
    }

    let content: El = match doc.viewer {
        DocViewerKind::Image if !doc.source_mode => {
            if let Some((px, [iw, ih])) = doc
                .svg_pixels
                .as_ref()
                .map(|(px, (w, h))| (px, [*w, *h]))
                .or_else(|| {
                    doc.image
                        .as_ref()
                        .filter(|img| img.is_ready() && img.size().is_some())
                        .map(|img| (img.pixels(), img.size().unwrap_or([320, 240])))
                })
            {
                let nat_w = (iw.max(1) as f32).max(16.0);
                let nat_h = (ih.max(1) as f32).max(16.0);
                let vp = doc.img_viewport;
                let pct = (doc.zoom_pan.scale() * 100.0).round() as u32;
                let img_canvas = Canvas::new(
                    move |s: &mut State| {
                        let sid = s.selected.clone().unwrap_or_default();
                        match s.right_dock.doc_mut(&sid, pane_idx, tab_idx) {
                            Some(dp) => &mut dp.zoom_pan,
                            None => &mut s.orphan_zoom_pan,
                        }
                    },
                    [nat_w, nat_h],
                    el().w(nat_w)
                        .h(nat_h)
                        .radius(6.0)
                        .border(0.8, d.border_l1)
                        .pixels_fit(px, SurfaceFit::Fit)
                        .into(),
                )
                .key(format!("doc-img-zoom-{pane_idx}-{tab_idx}"))
                .padding(16.0)
                .label(doc.title.clone())
                .build(&doc.zoom_pan, vp);

                let zoom_controls = row()
                    .pin(None, None, Some(14.0), Some(14.0))
                    .h(30.0)
                    .px(6.0)
                    .gap(4.0)
                    .radius(999.0)
                    .center_y()
                    .fill(d.floating_fill)
                    .border(0.5, d.border_l3)
                    .child(
                        row()
                            .key(format!("doc-zoom-out-{pane_idx}-{tab_idx}"))
                            .role("button")
                            .label(if en { "Zoom out" } else { "缩小" })
                            .focusable(true)
                            .w(22.0)
                            .h(22.0)
                            .radius(11.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(icon(&icons::ZOOM_OUT, 12.0).color(d.secondary))
                            .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                                if let Some(sid) = s.selected.clone()
                                    && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                                {
                                    dp.zoom_pan.zoom_by(1.0 / 1.25, tx);
                                }
                            }),
                    )
                    .child(
                        row()
                            .key(format!("doc-img-fit-{pane_idx}-{tab_idx}"))
                            .role("button")
                            .label(if en { "Fit image" } else { "适应窗口" })
                            .focusable(true)
                            .h(22.0)
                            .px(6.0)
                            .radius(11.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(text(format!("{pct}%")).font(mono_style(11.0, 14.0)).color(d.text))
                            .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                                if let Some(sid) = s.selected.clone()
                                    && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                                {
                                    dp.zoom_pan.fit(tx);
                                }
                            }),
                    )
                    .child(
                        row()
                            .key(format!("doc-zoom-in-{pane_idx}-{tab_idx}"))
                            .role("button")
                            .label(if en { "Zoom in" } else { "放大" })
                            .focusable(true)
                            .w(22.0)
                            .h(22.0)
                            .radius(11.0)
                            .center()
                            .hover_fill(d.hover)
                            .child(icon(&icons::ZOOM_IN, 12.0).color(d.secondary))
                            .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                                if let Some(sid) = s.selected.clone()
                                    && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                                {
                                    dp.zoom_pan.zoom_by(1.25, tx);
                                }
                            }),
                    );

                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .on_layout_tx(move |s: &mut State, rect: [f32; 4], tx: &mut Tx| {
                        let [_, _, w, h] = rect;
                        if w > 10.0 && h > 10.0
                            && let Some(sid) = s.selected.clone()
                            && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                            && ((dp.img_viewport[0] - w).abs() > 1.0 || (dp.img_viewport[1] - h).abs() > 1.0)
                        {
                            dp.img_viewport = [w, h];
                            tx.instant();
                        } else {
                            tx.live_only();
                        }
                    })
                    .child(img_canvas)
                    .child(zoom_controls)
                    .into()
            } else if let Some(err) = doc.image.as_ref().and_then(|img| img.error()) {
                let msg = if en {
                    format!("Image decode failed: {err}")
                } else {
                    format!("图片解码失败：{err}")
                };
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .child(text(msg).font(type_xxs12(400.0)).color(d.error))
                    .into()
            } else {
                let msg = if doc.image.is_some() {
                    if en { "Decoding image…" } else { "正在解码图片…" }
                } else if en {
                    "Loading image data…"
                } else {
                    "正在读取图片数据…"
                };
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .child(text(msg).font(type_xxs12(400.0)).color(d.tertiary))
                    .into()
            }
        }
        DocViewerKind::Markdown if !doc.source_mode => {
            let key_seed = 0x5052_4556u64 ^ ((pane_idx as u64) << 16) ^ (tab_idx as u64);
            let nav_sub = if doc.nav_open { 196.0 } else { 0.0 };
            let avail_w = (s.effective_right_width() - nav_sub - 48.0).max(280.0);
            let (fm_opt, md_body_raw) = split_yaml_frontmatter(&doc.text_content);
            let md_body = resolve_md_relative_images(&doc.path, md_body_raw);
            let mut inner = col().w_full().px(16.0).py(12.0).gap(10.0);
            if let Some(fm) = fm_opt {
                let fm_open = doc.frontmatter_open;
                let mut fm_card = col()
                    .w_full()
                    .px(12.0)
                    .py(8.0)
                    .gap(6.0)
                    .radius(10.0)
                    .fill(d.layer_1)
                    .border(0.5, d.border_l2)
                    .child(
                        row()
                            .key(format!("doc-fm-tog-{pane_idx}-{tab_idx}"))
                            .role("button")
                            .label(if en { "Toggle frontmatter" } else { "展开/收起文档属性" })
                            .focusable(true)
                            .gap(6.0)
                            .center_y()
                            .child(
                                icon(
                                    if fm_open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT },
                                    11.0,
                                )
                                .color(d.tertiary),
                            )
                            .child(text("Frontmatter").font(type_t11(500.0)).color(d.secondary))
                            .child(
                                text(format!("· {}", fm.len()))
                                    .font(type_t11(400.0))
                                    .color(d.tertiary),
                            )
                            .on_press(move |s: &mut State| {
                                if let Some(sid) = s.selected.clone()
                                    && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                                {
                                    dp.frontmatter_open = !dp.frontmatter_open;
                                }
                            }),
                    );
                if fm_open {
                    for (k, v) in fm {
                        fm_card = fm_card.child(
                            row()
                                .w_full()
                                .gap(10.0)
                                .child(text(k).font(mono_style(11.0, 15.0)).color(d.tertiary).w(110.0).truncate())
                                .child(text(v).font(mono_style(11.0, 15.0)).color(d.text).wrap().grow(1.0).min_w(0.0)),
                        );
                    }
                }
                inner = inner.child(fm_card);
            }
            inner = inner.child(timeline::assistant_md_w(s, key_seed, &md_body, false, avail_w));
            if !doc.eof {
                let next_off = (doc.start_line.max(1) as u64).saturating_add(doc.lines_loaded).max(1);
                let p_more = doc.path.clone();
                let more_lbl = crate::i18n::tr(&s.locale, "加载更多", "Load more");
                inner = inner.child(
                    row()
                        .role("button")
                        .label(more_lbl)
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .radius(6.0)
                        .center()
                        .fill(d.layer_1)
                        .border(0.8, d.border_l2)
                        .child(text(more_lbl).font(type_xxs12(500.0)).color(d.secondary))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone() {
                                s.send(Cmd::WorkspaceFilesRead {
                                    session_id: sid,
                                    path: p_more.clone(),
                                    offset: Some(next_off),
                                    limit: Some(400),
                                    append: true,
                                });
                            }
                        }),
                );
            }
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(inner)
                .into()
        }
        DocViewerKind::CsvTable if !doc.source_mode => sheet_grid_el(s, doc, pane_idx, tab_idx, d),
        DocViewerKind::Fallback | DocViewerKind::Pdf | DocViewerKind::Office => {
            if matches!(doc.viewer, DocViewerKind::Pdf | DocViewerKind::Office)
                && !doc.source_mode
                && let Some(surface) = &doc.html_surface
                && doc.html_tab_id != 0
            {
                browser_surface_preview_el(doc.html_tab_id, surface, pane_idx, tab_idx, doc.html_focused)
            } else {
                let abs = abs_or_rel.clone();
                let ext = doc.path.rsplit('.').next().unwrap_or("file").to_ascii_uppercase();
                let note = match ext.as_str() {
                    "XLS" => {
                        if en {
                            "Legacy Excel workbooks open in the system spreadsheet app.".to_string()
                        } else {
                            "旧版 xls 用系统里的表格应用打开。".to_string()
                        }
                    }
                    "DOC" | "DOCX" | "PPT" | "PPTX" => {
                        if en {
                            format!("Unable to render {ext} inline here. Open it in a system app for full formatting and formulas.")
                        } else {
                            format!("{ext} Office 文档当前可点击下方按钮使用系统应用打开以获得完整排版与公式视图。")
                        }
                    }
                    "PDF" => {
                        if en {
                            "Click below to open this PDF in your default system reader.".to_string()
                        } else {
                            "PDF 文档点击下方按钮即可在系统默认阅读器中打开。".to_string()
                        }
                    }
                    _ => {
                        if en {
                            "Inline text preview is not available for this file format or binary file. Open it in a system app.".to_string()
                        } else {
                            "该文件格式或二进制内容暂不支持内嵌文本预览，请使用系统应用打开。".to_string()
                        }
                    }
                };
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .px(20.0)
                    .gap(10.0)
                    .child(icon(&icons::FILE_TEXT, 24.0).color(d.tertiary))
                    .child(text(doc.title.clone()).font(type_xs13(600.0)).color(d.text))
                    .child(text(note).font(type_xxs12(400.0)).color(d.secondary).wrap())
                    .child(
                        row()
                            .key(format!("doc-fallback-open-{pane_idx}-{tab_idx}"))
                            .role("button")
                            .label(if en { "Open with system app" } else { "使用系统应用打开" })
                            .focusable(true)
                            .h(30.0)
                            .px(12.0)
                            .gap(6.0)
                            .radius(7.0)
                            .center_y()
                            .fill(d.blue)
                            .child(icon(&icons::RIGHT_UP, 12.5).color(d.inverted_fg))
                            .child(
                                text(if en { "Open in system app" } else { "在系统应用中打开" })
                                    .font(type_xxs12(500.0))
                                    .color(d.inverted_fg),
                            )
                            .on_press(move |s: &mut State| {
                                let app_id = s
                                    .path_apps
                                    .get(&abs)
                                    .and_then(|apps| apps.iter().find(|a| a.is_default).or_else(|| apps.first()))
                                    .map(|a| a.id.clone());
                                s.send(Cmd::OpenWorkspacePath {
                                    path: abs.clone(),
                                    application: app_id.clone(),
                                    reveal: false,
                                });
                            }),
                    )
                    .into()
            }
        }
        DocViewerKind::HtmlSource if !doc.source_mode && s.developer_tools => {
            if let Some(surface) = &doc.html_surface
                && doc.html_tab_id != 0
            {
                browser_surface_preview_el(doc.html_tab_id, surface, pane_idx, tab_idx, doc.html_focused)
            } else {
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .px(20.0)
                    .gap(8.0)
                    .child(icon(&icons::GLOBE, 22.0).color(d.blue))
                    .child(
                        text(if en { "Preparing HTML sandbox preview" } else { "HTML 实时沙箱预览准备中" })
                            .font(type_xs13(500.0))
                            .color(d.text),
                    )
                    .child(
                        text(if en {
                            "Switch to desktop window view to interactively render this HTML page."
                        } else {
                            "切至桌面运行窗口即可实时交互渲染该 HTML 页面。"
                        })
                        .font(type_t11(400.0))
                        .color(d.secondary),
                    )
                    .into()
            }
        }
        _ => {
            // Code / PlainText / HtmlSource(源码) / Markdown(源码)
            let lang = ext_lang(&doc.path);
            let is_plain = active_kind == DocViewerKind::PlainText;
            let show_nums = !is_plain
                && (!lang.is_empty() || active_kind == DocViewerKind::Code || active_kind == DocViewerKind::HtmlSource);
            let mono = crate::theme::mono_style_custom(
                s.code_font_size.clamp(10.0, 22.0),
                (s.code_font_size.clamp(10.0, 22.0) * 1.45).round(),
                &s.code_font_family,
            );
            let mut code_col = col().w_full().px(10.0).py(8.0).gap(1.0);
            if doc.text_content.is_empty() {
                code_col = code_col.child(
                    text(crate::i18n::tr(&s.locale, "（空文件）", "(Empty file)"))
                        .font(type_xxs12(400.0))
                        .color(d.caption),
                );
            } else {
                let fallback_hl;
                let line_spans: &[Vec<Span>] = if is_plain {
                    &[]
                } else if !doc.hl_line_spans.is_empty() || lang.is_empty() {
                    &doc.hl_line_spans
                } else {
                    fallback_hl = compute_line_spans(lang, &doc.text_content, s.dark);
                    &fallback_hl
                };
                let needle = if doc.find_open {
                    doc.find_edit.text.trim().to_lowercase()
                } else {
                    String::new()
                };
                let cur_match_line = doc.find_matches.get(doc.find_idx).copied();
                let start_line = doc.start_line.max(1);
                let target_zero = doc.target_line.and_then(|l| l.checked_sub(start_line));
                for (i, ln) in doc.text_content.lines().enumerate() {
                    let is_cur = cur_match_line == Some(i);
                    let is_target = target_zero == Some(i);
                    let has_match = !needle.is_empty() && doc.find_matches.contains(&i);
                    let row_bg = if is_target {
                        d.blue.alpha(0.16)
                    } else if is_cur {
                        hexrgb(0xE5C07B, 0.25)
                    } else if has_match {
                        hexrgb(0xE5C07B, 0.12)
                    } else {
                        rune::Color::TRANSPARENT
                    };
                    let mut line_row = row()
                        .key(format!("doc-line-{pane_idx}-{tab_idx}-{i}"))
                        .w_full()
                        .gap(10.0)
                        .radius(3.0)
                        .fill(row_bg);
                    if is_target {
                        line_row = line_row.border_sides([0.0, 0.0, 0.0, 2.0], d.blue);
                        if doc.pending_scroll_line.is_some() {
                            let line_key = format!("doc-line-{pane_idx}-{tab_idx}-{i}");
                            line_row = line_row.on_layout_tx(move |s: &mut State, _, tx: &mut Tx| {
                                if let Some(sid) = s.selected.clone()
                                    && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                                    && dp.pending_scroll_line.take().is_some()
                                {
                                    tx.scroll_into_view(line_key.clone());
                                }
                            });
                        }
                    }
                    if show_nums {
                        line_row = line_row.child(
                            text(format!("{:>4}", start_line + i))
                                .font(mono.clone())
                                .color(d.caption)
                                .w(34.0),
                        );
                    }
                    let txt = if ln.is_empty() { " ".to_string() } else { ln.to_string() };
                    let mut spans = line_spans.get(i).cloned().unwrap_or_default();
                    if !needle.is_empty() && !ln.is_empty() {
                        let lower = ln.to_lowercase();
                        let mut start = 0usize;
                        while let Some(pos) = lower[start..].find(&needle) {
                            let s0 = start + pos;
                            let e0 = (s0 + needle.len()).min(ln.len());
                            if ln.is_char_boundary(s0) && ln.is_char_boundary(e0) {
                                spans.push(Span::new(s0, e0).bg(hexrgb(0xE5C07B, if is_cur { 0.55 } else { 0.30 }), 1.0));
                            }
                            start = s0 + needle.len().max(1);
                        }
                    }
                    let mut t_el = text(txt)
                        .font(mono.clone())
                        .color(d.text)
                        .spans(spans)
                        .selectable(true)
                        .grow(1.0)
                        .min_w(0.0);
                    if doc.wrap {
                        t_el = t_el.wrap_anywhere();
                    }
                    code_col = code_col.child(line_row.child(t_el));
                }
            }
            if !doc.eof {
                let next_off = (doc.start_line.max(1) as u64).saturating_add(doc.lines_loaded).max(1);
                let p_more = doc.path.clone();
                let more_lbl = crate::i18n::tr(&s.locale, "加载更多", "Load more");
                code_col = code_col.child(
                    row()
                        .role("button")
                        .label(more_lbl)
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .mt(6.0)
                        .radius(6.0)
                        .center()
                        .fill(d.layer_1)
                        .border(0.8, d.border_l2)
                        .child(text(more_lbl).font(type_xxs12(500.0)).color(d.secondary))
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone() {
                                s.send(Cmd::WorkspaceFilesRead {
                                    session_id: sid,
                                    path: p_more.clone(),
                                    offset: Some(next_off),
                                    limit: Some(400),
                                    append: true,
                                });
                            }
                        }),
                );
            }
            if doc.wrap {
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(code_col)
                    .into()
            } else {
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll_xy()
                    .child(code_col)
                    .into()
            }
        }
    };

    if doc.nav_open {
        let nav_tree = col()
            .w(196.0)
            .h_full()
            .min_h(0.0)
            .border_sides([0.0, 0.8, 0.0, 0.0], d.border_l1)
            .child(files_panel_view_scoped(
                s,
                layers,
                &format!("nav-{pane_idx}-{tab_idx}"),
            ));
        root.child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(nav_tree)
                .child(content),
        )
        .into()
    } else {
        root.child(content).into()
    }
}

fn sheet_grid_el(s: &State, doc: &DocPreviewState, pane_idx: usize, tab_idx: usize, d: crate::theme::Dsw) -> El {
    let en = crate::i18n::is_en(&s.locale);
    let active = doc.sheet_index.min(doc.sheets.len().saturating_sub(1));
    let sheet = doc.sheets.get(active);
    let row_count = sheet.map(|g| g.rows.len()).unwrap_or(0);
    let truncated = sheet.is_some_and(|g| g.truncated);
    let mut body = col().w_full().grow(1.0).min_h(0.0);
    if doc.sheets.len() > 1 {
        let mut tabs = row().w_full().px(8.0).py(6.0).gap(6.0).scroll_x();
        for (idx, grid) in doc.sheets.iter().enumerate() {
            let name = if grid.name.is_empty() {
                format!("Sheet{}", idx + 1)
            } else {
                grid.name.clone()
            };
            let on = idx == active;
            tabs = tabs.child(
                row()
                    .key(format!("sheet-tab-{pane_idx}-{tab_idx}-{idx}"))
                    .role("button")
                    .label(name.clone())
                    .focusable(true)
                    .h(24.0)
                    .px(8.0)
                    .radius(6.0)
                    .center_y()
                    .fill(if on { d.layer_2 } else { Color::TRANSPARENT })
                    .hover_fill(d.hover)
                    .child(text(name).font(type_xxs12(if on { 600.0 } else { 400.0 })).color(d.text))
                    .on_press(move |s: &mut State| {
                        if let Some(sid) = s.selected.clone()
                            && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                        {
                            dp.sheet_index = idx;
                        }
                    }),
            );
        }
        body = body.child(tabs);
    }
    let rows = if row_count == 0 {
        col()
    } else {
        col()
        .key(format!("sheet-rows-{pane_idx}-{tab_idx}-{active}"))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            row_count,
            26.0,
            move |_s: &State, i| std::borrow::Cow::Owned(format!("sheet-row-{pane_idx}-{tab_idx}-{active}-{i}")),
            move |s: &State, i| {
                let Some(sid) = s.selected.as_deref() else {
                    return el();
                };
                let Some(dp) = s.right_dock.doc(sid, pane_idx, tab_idx) else {
                    return el();
                };
                let Some(cells) = dp.sheets.get(active).and_then(|g| g.rows.get(i)) else {
                    return el();
                };
                let mut tr = row()
                    .w_full()
                    .min_h(26.0)
                    .px(8.0)
                    .gap(8.0)
                    .center_y()
                    .fill(if i == 0 {
                        d.layer_2
                    } else if i % 2 == 1 {
                        d.base
                    } else {
                        d.layer_1
                    })
                    .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1);
                for cell in cells {
                    tr = tr.child(
                        text(cell.clone())
                            .font(type_xxs12(if i == 0 { 600.0 } else { 400.0 }))
                            .color(if i == 0 { d.text } else { d.secondary })
                            .grow(1.0)
                            .min_w(72.0)
                            .truncate()
                            .selectable(true),
                    );
                }
                tr.into()
            },
        )
    };
    let mut scroller = col().w_full().grow(1.0).min_h(0.0).scroll_xy().child(rows);
    if truncated {
        let note = if en {
            format!("Showing the first {MAX_SHEET_ROWS} rows and {MAX_SHEET_COLS} columns")
        } else {
            format!("只显示前 {MAX_SHEET_ROWS} 行、{MAX_SHEET_COLS} 列")
        };
        scroller = scroller.child(text(note).font(type_t11(400.0)).color(d.caption).px(12.0).py(6.0));
    }
    if row_count == 0 {
        scroller = scroller.child(
            text(if en { "This sheet is empty" } else { "这张表是空的" })
                .font(type_xxs12(400.0))
                .color(d.tertiary)
                .px(12.0)
                .py(10.0),
        );
    }
    body.child(scroller).into()
}

fn browser_surface_preview_el(
    htid: u64,
    surface: &NativeSurface,
    pane_idx: usize,
    tab_idx: usize,
    html_focused: bool,
) -> El {
    let surf_key = format!("html-preview-surface-{htid}");
    let surf_key_focus = surf_key.clone();
    let mut el_root = el().key(surf_key)
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .focusable(true)
        .no_focus_ring()
        .native_surface(surface, SurfaceFit::Fill)
        .surface_anchor(Align::Start, Align::Start)
        .on_focus_change(move |s: &mut State, focused, _| {
            if let Some(sid) = s.selected.clone()
                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
            {
                dp.html_focused = focused;
            }
        })
        .on_press_tx(move |_s: &mut State, tx: &mut Tx| {
            tx.focus(&surf_key_focus, false);
        })
        .on_layout_tx(move |s: &mut State, [_, _, w, h], tx: &mut Tx| {
            let dpr = tx.scale().max(1.0);
            let pw = (w * dpr).round().max(120.0) as u32;
            let ph = (h * dpr).round().max(120.0) as u32;
            if let Some(sid) = s.selected.clone()
                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                && dp.html_viewport_px != (pw, ph)
            {
                dp.html_viewport_px = (pw, ph);
                s.browser_engine.send(
                    htid,
                    BrowserCmd::Resize {
                        width: w.round().max(120.0) as u32,
                        height: h.round().max(120.0) as u32,
                        dpr,
                    },
                );
            }
            tx.live_only();
        })
        .on_pointer_move_local(move |s: &mut State, p: PointerEvent, tx: &mut Tx| {
            s.browser_engine.send(
                htid,
                BrowserCmd::MouseMove {
                    x: p.x,
                    y: p.y,
                    mods: cdp_modifiers(tx.mods()),
                },
            );
            tx.live_only();
        })
        .on_drag(move |s: &mut State, dr: &mut Drag, tx: &mut Tx| {
            let mods = cdp_modifiers(tx.mods());
            let btn = match tx.button() {
                PointerButton::Middle => "middle",
                PointerButton::Secondary => "right",
                _ => "left",
            };
            let down = match dr.phase {
                Phase::Down => Some(true),
                Phase::Up => Some(false),
                Phase::Move => {
                    s.browser_engine.send(htid, BrowserCmd::MouseMove { x: dr.x, y: dr.y, mods });
                    tx.live_only();
                    None
                }
            };
            if let Some(d_flag) = down {
                s.browser_engine.send(
                    htid,
                    BrowserCmd::MouseButton {
                        x: dr.x,
                        y: dr.y,
                        button: btn,
                        down: d_flag,
                        clicks: dr.clicks.clamp(1, 3),
                        mods,
                    },
                );
            }
        })
        .on_wheel(move |s: &mut State, w: WheelEvent, tx: &mut Tx| {
            s.browser_engine.send(
                htid,
                BrowserCmd::Wheel {
                    x: w.x,
                    y: w.y,
                    dx: -w.dx,
                    dy: -w.dy,
                    mods: cdp_modifiers(w.mods),
                },
            );
            tx.live_only();
            true
        })
        .on_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            let Some((key, txt)) = map_rune_key_to_cdp(ev) else {
                return false;
            };
            s.browser_engine.send(
                htid,
                BrowserCmd::Key {
                    down: true,
                    key,
                    text: txt,
                    mods: cdp_modifiers(ev.mods),
                },
            );
            tx.live_only();
            true
        })
        .on_key_up(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            let Some((key, _)) = map_rune_key_to_cdp(ev) else {
                return false;
            };
            s.browser_engine.send(
                htid,
                BrowserCmd::Key {
                    down: false,
                    key,
                    text: None,
                    mods: cdp_modifiers(ev.mods),
                },
            );
            tx.live_only();
            true
        });
    if html_focused {
        el_root = el_root.child(
            el().key(format!("html-preview-ime-{htid}"))
                .absolute(0.0, 0.0)
                .size(1.0, 1.0)
                .a11y_hidden()
                .ime_cursor(),
        );
    }
    el_root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_parser_handles_quotes_and_tabs() {
        let csv = "name,desc,score\n\"alice, a\",\"says \"\"hi\"\"\",98\nbob,plain,100";
        let rows = parse_csv_rows_limited(csv, false, usize::MAX, usize::MAX).0;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], vec!["name", "desc", "score"]);
        assert_eq!(rows[1], vec!["alice, a", "says \"hi\"", "98"]);
        assert_eq!(rows[2], vec!["bob", "plain", "100"]);

        let tsv = "col1\tcol2\nv1\tv2";
        let trows = parse_csv_rows_limited(tsv, true, usize::MAX, usize::MAX).0;
        assert_eq!(trows, vec![vec!["col1", "col2"], vec!["v1", "v2"]]);
    }

    #[test]
    fn an_xlsx_workbook_opens_as_a_sheet_not_a_pdf() {
        assert_eq!(detect_viewer("usage.xlsx"), DocViewerKind::CsvTable);
        assert_ne!(detect_viewer("usage.xlsx"), DocViewerKind::Office);
        let bytes = tiny_xlsx();
        let sheets = sheets_from_xlsx(&bytes).unwrap();
        assert_eq!(sheets.len(), 1);
        assert_eq!(sheets[0].name, "用量");
        assert_eq!(sheets[0].rows[0], vec!["name".to_string(), "score".to_string()]);
        assert_eq!(sheets[0].rows[1], vec!["alice".to_string(), "98".to_string()]);
    }

    fn tiny_xlsx() -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            let files = [
                (
                    "xl/sharedStrings.xml",
                    r#"<?xml version="1.0" encoding="UTF-8"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>name</t></si><si><t>score</t></si><si><t>alice</t></si></sst>"#,
                ),
                (
                    "xl/workbook.xml",
                    r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="用量" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
                ),
                (
                    "xl/worksheets/sheet1.xml",
                    r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row><row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2"><v>98</v></c></row></sheetData></worksheet>"#,
                ),
            ];
            for (name, body) in files {
                zip.start_file(name, opts).unwrap();
                std::io::Write::write_all(&mut zip, body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn viewer_kind_detects_official_extensions() {
        assert_eq!(detect_viewer("README.md"), DocViewerKind::Markdown);
        assert_eq!(detect_viewer("logo.png"), DocViewerKind::Image);
        assert_eq!(detect_viewer("src/main.rs"), DocViewerKind::Code);
        assert_eq!(detect_viewer("metrics.csv"), DocViewerKind::CsvTable);
        assert_eq!(detect_viewer("index.html"), DocViewerKind::HtmlSource);
        assert_eq!(detect_viewer("spec.pdf"), DocViewerKind::Pdf);
        assert_eq!(detect_viewer("sheet.xlsx"), DocViewerKind::CsvTable);
        assert_eq!(detect_viewer("deck.pptx"), DocViewerKind::Office);
        assert_eq!(detect_viewer("legacy.xls"), DocViewerKind::Fallback);
        assert_eq!(detect_viewer("NOTES"), DocViewerKind::PlainText);
    }

    #[test]
    fn compute_line_spans_preserves_lines_and_tokens() {
        let code = "fn main() {\n    let x = 42;\n}";
        let lines = compute_line_spans("rust", code, false);
        assert_eq!(lines.len(), 3);
        let dark_lines = compute_line_spans("rust", code, true);
        assert_eq!(dark_lines.len(), 3);
        let empty = compute_line_spans("rust", "", false);
        assert!(empty.is_empty());
    }

    #[test]
    fn intra_line_diff_ranges_identifies_changed_span() {
        assert_eq!(intra_line_diff_ranges("same", "same"), (None, None));
        let (old_r, new_r) = intra_line_diff_ranges("let count = 10;", "let count = 42;");
        assert!(old_r.is_some() && new_r.is_some());
        let old_r = old_r.unwrap();
        let new_r = new_r.unwrap();
        assert_eq!(&"let count = 10;"[old_r], "10");
        assert_eq!(&"let count = 42;"[new_r], "42");
    }

    #[test]
    fn natural_cmp_orders_numbers_numerically() {
        let mut names = vec!["file10.rs", "file2.rs", "file1.rs", "file02.rs", "README.md"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, vec!["file1.rs", "file2.rs", "file02.rs", "file10.rs", "README.md"]);
    }

    #[test]
    fn encode_file_url_path_escapes_reserved_chars() {
        assert_eq!(
            encode_file_url_path("C:/docs/50% #1?test.pdf"),
            "C:/docs/50%25%20%231%3Ftest.pdf"
        );
    }
}
