//! Wave 4 右侧栏 Workspace Files 树形浏览 + DocumentPreview 多视图文档预览
//!（对标 dsh-client-ui-sidebar-files / dsh-client-ui-sidebar-documentpreview）。

use crate::net::{Cmd, WorkspaceDirListing};
use crate::theme::{dsw, mono_style, type_t11, type_xs13, type_xxs12};
use crate::{State, icons, open_in_app_dispatch, open_reveal_path, timeline};
use rune::{El, Image, ScrollSpec, SurfaceFit, col, el, icon, row, text};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Default)]
pub(crate) struct FilesTreeState {
    pub(crate) root_path: String,
    pub(crate) expanded_dirs: BTreeSet<String>,
    pub(crate) listings: HashMap<String, Result<WorkspaceDirListing, String>>,
    pub(crate) loading: BTreeSet<String>,
    pub(crate) auto_refresh: bool,
    pub(crate) watching: BTreeSet<String>,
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
        }
    }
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
    out: &mut Vec<El>,
) {
    let d = dsw(s.dark);
    if tree.loading.contains(dir_path) && !tree.listings.contains_key(dir_path) {
        out.push(
            row()
                .w_full()
                .h(26.0)
                .pl(12.0 + (depth as f32) * 14.0)
                .center_y()
                .child(text("正在读取…").font(type_t11(400.0)).color(d.tertiary))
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
                "这个目录在工作区之外，侧栏不会读取它。".to_string()
            } else if err.contains("not found") || err.contains("ENOENT") {
                "这个目录不在了。可能已被移动或删除。".to_string()
            } else if err.contains("not a directory") || err.contains("ENOTDIR") {
                "这不是一个目录。".to_string()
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
                        .child(text("空目录").font(type_t11(400.0)).color(d.caption))
                        .into(),
                );
                return;
            }
            let mut sorted = listing.entries.clone();
            sorted.sort_by(|a, b| {
                let da = a.kind == "directory";
                let db = b.kind == "directory";
                db.cmp(&da).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            for entry in sorted {
                let child_path = join_child_path(&listing.path, &entry.name);
                let is_dir = entry.kind == "directory";
                let is_other = entry.kind != "file" && !is_dir;
                let expanded = is_dir && tree.expanded_dirs.contains(&child_path);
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
                } else if is_img_ext(&entry.name) {
                    r = r
                        .child(el().w(11.0))
                        .child(icon(&icons::IMAGE, 13.0).color(d.secondary));
                } else {
                    r = r
                        .child(el().w(11.0))
                        .child(icon(&icons::FILE_TEXT, 13.0).color(d.secondary));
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
                    r = r.child(text("不可打开").font(type_t11(400.0)).color(d.caption));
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
                    render_dir_children(s, tree, &child_path, depth + 1, out);
                }
            }
            if listing.truncated {
                out.push(
                    row()
                        .w_full()
                        .px(12.0)
                        .pl(12.0 + (depth as f32) * 14.0)
                        .py(6.0)
                        .child(text("条目太多，只显示了一部分。").font(type_t11(400.0)).color(d.warn_label))
                        .into(),
                );
            }
        }
    }
}

pub(crate) fn files_panel_view(s: &State) -> El {
    let d = dsw(s.dark);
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
                .key("files-auto-refresh")
                .role("button")
                .label(if auto_on { "关闭自动刷新" } else { "开启自动刷新" })
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .radius(6.0)
                .center_y()
                .fill(if auto_on { d.blue.alpha(0.14) } else { d.layer_1 })
                .border(0.8, if auto_on { d.blue.alpha(0.4) } else { d.border_l1 })
                .child(
                    text("自动刷新")
                        .font(type_t11(500.0))
                        .color(if auto_on { d.blue } else { d.secondary }),
                )
                .on_press(|s: &mut State| {
                    s.toggle_files_auto_refresh();
                }),
        )
        .child(
            row()
                .key("files-reload")
                .role("button")
                .label("重新读取")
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
                .key("files-reveal")
                .role("button")
                .label("在文件管理器中打开")
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::RIGHT_UP, 12.5).color(d.secondary))
                .on_press(move |s: &mut State| {
                    if !cwd.is_empty() {
                        open_reveal_path(&cwd);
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
                    .child(text("请先选择会话").font(type_xxs12(400.0)).color(d.tertiary)),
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
                    .child(text("正在读取…").font(type_xxs12(400.0)).color(d.tertiary)),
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
                    .child(text("这个会话没有工作区目录。").font(type_xxs12(400.0)).color(d.tertiary)),
            )
            .into();
    }

    let mut rows = Vec::new();
    let root = tree.root_path.clone();
    render_dir_children(s, tree, &root, 0, &mut rows);
    let tree_col = col().w_full().px(6.0).py(6.0).gap(1.0).children(rows);
    body = body.child(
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
    Fallback,
}

#[derive(Clone)]
pub(crate) struct DocPreviewState {
    pub(crate) path: String,
    pub(crate) title: String,
    pub(crate) viewer: DocViewerKind,
    pub(crate) source_mode: bool,
    pub(crate) wrap: bool,
    pub(crate) zoom: f32,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) text_content: String,
    pub(crate) lines_loaded: u64,
    pub(crate) eof: bool,
    pub(crate) absolute_path: String,
    pub(crate) version: String,
    pub(crate) total_bytes: Option<u64>,
    pub(crate) image: Option<Image>,
    pub(crate) image_bytes: Option<Vec<u8>>,
    pub(crate) disk_changed: bool,
    pub(crate) disk_absent: bool,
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

pub(crate) fn detect_viewer(path: &str) -> DocViewerKind {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" => DocViewerKind::Markdown,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" => DocViewerKind::Image,
        "csv" | "tsv" => DocViewerKind::CsvTable,
        "html" | "htm" => DocViewerKind::HtmlSource,
        "pdf" | "doc" | "docx" | "ppt" | "pptx" | "xls" | "xlsx" | "zip" | "exe" | "dll" | "pdb"
        | "bin" => DocViewerKind::Fallback,
        _ if !ext_lang(path).is_empty() => DocViewerKind::Code,
        _ => DocViewerKind::PlainText,
    }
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
            zoom: 1.0,
            loading: true,
            error: None,
            text_content: String::new(),
            lines_loaded: 0,
            eof: true,
            absolute_path: String::new(),
            version: String::new(),
            total_bytes: None,
            image: None,
            image_bytes: None,
            disk_changed: false,
            disk_absent: false,
        }
    }
}

pub(crate) fn parse_csv_rows(src: &str, tab_delim: bool) -> Vec<Vec<String>> {
    let delim = if tab_delim { '\t' } else { ',' };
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
            cur_row.push(std::mem::take(&mut field));
        } else if c == '\n' {
            cur_row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut cur_row));
        } else if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            cur_row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut cur_row));
        } else {
            field.push(c);
        }
    }
    if !field.is_empty() || !cur_row.is_empty() {
        cur_row.push(field);
        rows.push(cur_row);
    }
    rows
}

pub(crate) fn document_preview_view(
    s: &State,
    pane_idx: usize,
    tab_idx: usize,
    doc: &DocPreviewState,
) -> El {
    let d = dsw(s.dark);
    let path_owned = doc.path.clone();
    let abs_or_rel = if doc.absolute_path.is_empty() {
        doc.path.clone()
    } else {
        doc.absolute_path.clone()
    };

    let mut bar = row()
        .w_full()
        .min_h(34.0)
        .px(10.0)
        .py(4.0)
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .fill(d.base)
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(icon(if doc.viewer == DocViewerKind::Image { &icons::IMAGE } else { &icons::FILE_TEXT }, 13.0).color(d.blue))
        .child(
            text(doc.path.clone())
                .font(type_xxs12(500.0))
                .color(d.text)
                .grow(1.0)
                .min_w(84.0)
                .truncate(),
        );

    if matches!(
        doc.viewer,
        DocViewerKind::Markdown | DocViewerKind::CsvTable | DocViewerKind::HtmlSource
    ) {
        let is_src = doc.source_mode;
        bar = bar.child(
            row()
                .px(2.0)
                .py(2.0)
                .gap(2.0)
                .radius(6.0)
                .fill(d.layer_1)
                .child(
                    row()
                        .key(format!("doc-mode-preview-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label("渲染视图")
                        .focusable(true)
                        .h(20.0)
                        .px(7.0)
                        .radius(5.0)
                        .center()
                        .fill(if !is_src { d.active } else { d.layer_1 })
                        .child(
                            text(if doc.viewer == DocViewerKind::CsvTable { "表格" } else { "预览" })
                                .font(type_t11(if !is_src { 500.0 } else { 400.0 }))
                                .color(if !is_src { d.text } else { d.secondary }),
                        )
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                            {
                                dp.source_mode = false;
                            }
                        }),
                )
                .child(
                    row()
                        .key(format!("doc-mode-source-{pane_idx}-{tab_idx}"))
                        .role("button")
                        .label("源码视图")
                        .focusable(true)
                        .h(20.0)
                        .px(7.0)
                        .radius(5.0)
                        .center()
                        .fill(if is_src { d.active } else { d.layer_1 })
                        .child(
                            text("源码")
                                .font(type_t11(if is_src { 500.0 } else { 400.0 }))
                                .color(if is_src { d.text } else { d.secondary }),
                        )
                        .on_press(move |s: &mut State| {
                            if let Some(sid) = s.selected.clone()
                                && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                            {
                                dp.source_mode = true;
                            }
                        }),
                ),
        );
    }

    if doc.viewer == DocViewerKind::Image {
        bar = bar
            .child(
                row()
                    .key(format!("doc-zoom-out-{pane_idx}-{tab_idx}"))
                    .role("button")
                    .label("缩小")
                    .focusable(true)
                    .w(22.0)
                    .h(22.0)
                    .radius(5.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::ZOOM_OUT, 12.0).color(d.secondary))
                    .on_press(move |s: &mut State| {
                        if let Some(sid) = s.selected.clone()
                            && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                        {
                            dp.zoom = (dp.zoom - 0.25).clamp(0.25, 3.0);
                        }
                    }),
            )
            .child(
                text(format!("{}%", (doc.zoom * 100.0).round() as u32))
                    .font(type_t11(500.0))
                    .color(d.secondary),
            )
            .child(
                row()
                    .key(format!("doc-zoom-in-{pane_idx}-{tab_idx}"))
                    .role("button")
                    .label("放大")
                    .focusable(true)
                    .w(22.0)
                    .h(22.0)
                    .radius(5.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(icon(&icons::ZOOM_IN, 12.0).color(d.secondary))
                    .on_press(move |s: &mut State| {
                        if let Some(sid) = s.selected.clone()
                            && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                        {
                            dp.zoom = (dp.zoom + 0.25).clamp(0.25, 3.0);
                        }
                    }),
            );
    } else if doc.viewer != DocViewerKind::Fallback {
        bar = bar.child(
            row()
                .key(format!("doc-wrap-{pane_idx}-{tab_idx}"))
                .role("button")
                .label(if doc.wrap { "关闭自动换行" } else { "开启自动换行" })
                .focusable(true)
                .h(22.0)
                .px(6.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if doc.wrap { &icons::WRAP_FILL } else { &icons::NOWRAP_FILL }, 11.5).color(d.secondary))
                .child(text(if doc.wrap { "换行" } else { "不换行" }).font(type_t11(400.0)).color(d.secondary))
                .on_press(move |s: &mut State| {
                    if let Some(sid) = s.selected.clone()
                        && let Some(dp) = s.right_dock.doc_mut(&sid, pane_idx, tab_idx)
                    {
                        dp.wrap = !dp.wrap;
                    }
                }),
        );
    }

    let copy_key = format!("doc-copy-{}", doc.path);
    let copied = s.copied_feedback.as_ref().is_some_and(|(k, _)| k == &copy_key);
    if !doc.text_content.is_empty() {
        let to_copy = doc.text_content.clone();
        bar = bar.child(
            row()
                .key(format!("doc-copy-btn-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("复制文件内容")
                .focusable(true)
                .h(22.0)
                .px(6.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if copied { d.success } else { d.secondary }))
                .child(text(if copied { "已复制" } else { "复制" }).font(type_t11(400.0)).color(if copied { d.success } else { d.secondary }))
                .on_press_tx(move |s: &mut State, tx| {
                    tx.copy(to_copy.clone());
                    s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                }),
        );
    }

    let reload_path = doc.path.clone();
    bar = bar
        .child(
            row()
                .key(format!("doc-reload-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("重新加载")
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
        .child(
            row()
                .key(format!("doc-open-app-{pane_idx}-{tab_idx}"))
                .role("button")
                .label("使用系统应用打开")
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(5.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(&icons::RIGHT_UP, 12.0).color(d.secondary))
                .on_press(move |s: &mut State| {
                    if let Some(app) = s.open_in_apps.first() {
                        let id = app.id.clone();
                        open_in_app_dispatch(s, &id, Some(abs_or_rel.clone()));
                    } else {
                        open_reveal_path(&abs_or_rel);
                    }
                }),
        );

    let mut root = col().w_full().grow(1.0).min_h(0.0).fill(d.base).child(bar);

    if doc.disk_changed || doc.disk_absent {
        let p_rel = path_owned.clone();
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
                        "文件已在磁盘被移除或重命名。"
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
                        .label("重新加载")
                        .focusable(true)
                        .h(22.0)
                        .px(8.0)
                        .radius(5.0)
                        .center()
                        .fill(d.blue)
                        .child(text("重新加载").font(type_t11(500.0)).color(d.inverted_fg))
                        .on_press(move |s: &mut State| {
                            s.reload_doc_preview(&p_rel);
                        }),
                ),
        );
    }

    if doc.loading && doc.text_content.is_empty() && doc.image.is_none() {
        return root
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .child(text("文档渲染中...").font(type_xxs12(400.0)).color(d.tertiary)),
            )
            .into();
    }

    if let Some(err) = &doc.error {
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
                            .label("重试")
                            .focusable(true)
                            .h(28.0)
                            .px(12.0)
                            .radius(6.0)
                            .center()
                            .fill(d.layer_1)
                            .border(0.8, d.border_l2)
                            .child(text("重试").font(type_xxs12(500.0)).color(d.text))
                            .on_press(move |s: &mut State| {
                                s.reload_doc_preview(&path_owned);
                            }),
                    ),
            )
            .into();
    }

    let content: El = match doc.viewer {
        DocViewerKind::Image => {
            if let Some(img) = &doc.image {
                if img.is_ready() {
                    let [iw, ih] = img.size().unwrap_or([320, 240]);
                    let dw = ((iw as f32) * doc.zoom).clamp(48.0, 1800.0);
                    let dh = ((ih as f32) * doc.zoom).clamp(48.0, 1800.0);
                    col()
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .scroll_xy()
                        .child(
                            col()
                                .w_full()
                                .p_or_zero(16.0)
                                .center()
                                .child(
                                    el()
                                        .w(dw)
                                        .h(dh)
                                        .radius(6.0)
                                        .border(0.8, d.border_l1)
                                        .pixels_fit(img.pixels(), SurfaceFit::Fit),
                                ),
                        )
                        .into()
                } else if let Some(err) = img.error() {
                    col()
                        .w_full()
                        .grow(1.0)
                        .center()
                        .child(text(format!("图片解码失败：{err}")).font(type_xxs12(400.0)).color(d.error))
                        .into()
                } else {
                    col()
                        .w_full()
                        .grow(1.0)
                        .center()
                        .child(text("正在解码图片…").font(type_xxs12(400.0)).color(d.tertiary))
                        .into()
                }
            } else {
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .child(text("正在读取图片数据…").font(type_xxs12(400.0)).color(d.tertiary))
                    .into()
            }
        }
        DocViewerKind::Markdown if !doc.source_mode => {
            let key_seed = 0x5052_4556u64 ^ ((pane_idx as u64) << 16) ^ (tab_idx as u64);
            let mut inner = col()
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(8.0)
                .child(timeline::assistant_md(s, key_seed, &doc.text_content, false));
            if !doc.eof {
                let next_off = doc.lines_loaded;
                let p_more = doc.path.clone();
                inner = inner.child(
                    row()
                        .role("button")
                        .label("加载更多")
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .radius(6.0)
                        .center()
                        .fill(d.layer_1)
                        .border(0.8, d.border_l2)
                        .child(text("加载更多").font(type_xxs12(500.0)).color(d.secondary))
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
        DocViewerKind::CsvTable if !doc.source_mode => {
            let is_tsv = doc.path.to_ascii_lowercase().ends_with(".tsv");
            let parsed = parse_csv_rows(&doc.text_content, is_tsv);
            let mut tbl = col().w_full().px(12.0).py(10.0).gap(0.0);
            for (r_idx, r_cells) in parsed.iter().take(200).enumerate() {
                let mut tr = row()
                    .w_full()
                    .min_h(26.0)
                    .px(6.0)
                    .gap(8.0)
                    .center_y()
                    .fill(if r_idx == 0 {
                        d.layer_2
                    } else if r_idx % 2 == 1 {
                        d.base
                    } else {
                        d.layer_1
                    })
                    .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1);
                for cell in r_cells {
                    tr = tr.child(
                        text(cell.clone())
                            .font(type_xxs12(if r_idx == 0 { 600.0 } else { 400.0 }))
                            .color(if r_idx == 0 { d.text } else { d.secondary })
                            .grow(1.0)
                            .min_w(72.0)
                            .truncate()
                            .selectable(true),
                    );
                }
                tbl = tbl.child(tr);
            }
            if parsed.len() > 200 {
                tbl = tbl.child(
                    text(format!("仅显示前 200 行（共 {} 行）", parsed.len()))
                        .font(type_t11(400.0))
                        .color(d.caption)
                        .py(6.0),
                );
            }
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll_xy()
                .child(tbl)
                .into()
        }
        DocViewerKind::Fallback => {
            let abs = if doc.absolute_path.is_empty() {
                doc.path.clone()
            } else {
                doc.absolute_path.clone()
            };
            let ext = doc.path.rsplit('.').next().unwrap_or("file").to_ascii_uppercase();
            let note = match ext.as_str() {
                "DOC" | "DOCX" | "PPT" | "PPTX" | "XLS" | "XLSX" => {
                    format!("{ext} Office 文档建议使用系统应用打开以获得完整排版与公式视图。")
                }
                "PDF" => "PDF 文档点击下方按钮即可在系统默认阅读器中打开。".to_string(),
                _ => "该文件格式或二进制内容暂不支持内嵌文本预览，请使用系统应用打开。".to_string(),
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
                        .label("使用系统应用打开")
                        .focusable(true)
                        .h(30.0)
                        .px(12.0)
                        .gap(6.0)
                        .radius(7.0)
                        .center_y()
                        .fill(d.blue)
                        .child(icon(&icons::RIGHT_UP, 12.5).color(d.inverted_fg))
                        .child(text("在系统应用中打开").font(type_xxs12(500.0)).color(d.inverted_fg))
                        .on_press(move |s: &mut State| {
                            if let Some(app) = s.open_in_apps.first() {
                                let id = app.id.clone();
                                open_in_app_dispatch(s, &id, Some(abs.clone()));
                            } else {
                                open_reveal_path(&abs);
                            }
                        }),
                )
                .into()
        }
        _ => {
            // Code / PlainText / HtmlSource(源码) / Markdown(源码)
            let lang = ext_lang(&doc.path);
            let show_nums = !lang.is_empty() || doc.viewer == DocViewerKind::Code || doc.viewer == DocViewerKind::HtmlSource;
            let mono = mono_style(12.0, 18.0);
            let mut code_col = col().w_full().px(10.0).py(8.0).gap(1.0);
            if doc.text_content.is_empty() {
                code_col = code_col.child(text("（空文件）").font(type_xxs12(400.0)).color(d.caption));
            } else {
                for (i, ln) in doc.text_content.lines().enumerate() {
                    let mut line_row = row().w_full().gap(10.0);
                    if show_nums {
                        line_row = line_row.child(
                            text(format!("{:>4}", i + 1))
                                .font(mono.clone())
                                .color(d.caption)
                                .w(34.0),
                        );
                    }
                    let txt = if ln.is_empty() { " ".to_string() } else { ln.to_string() };
                    let mut t_el = text(txt).font(mono.clone()).color(d.text).selectable(true).grow(1.0).min_w(0.0);
                    if doc.wrap {
                        t_el = t_el.wrap_anywhere();
                    }
                    code_col = code_col.child(line_row.child(t_el));
                }
            }
            if !doc.eof {
                let next_off = doc.lines_loaded;
                let p_more = doc.path.clone();
                code_col = code_col.child(
                    row()
                        .role("button")
                        .label("加载更多")
                        .focusable(true)
                        .h(28.0)
                        .px(12.0)
                        .mt(6.0)
                        .radius(6.0)
                        .center()
                        .fill(d.layer_1)
                        .border(0.8, d.border_l2)
                        .child(text("加载更多").font(type_xxs12(500.0)).color(d.secondary))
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

    root.child(content).into()
}

trait ElPadCompat {
    fn p_or_zero(self, v: f32) -> Self;
}

impl ElPadCompat for rune::El {
    fn p_or_zero(self, v: f32) -> Self {
        self.px(v).py(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_parser_handles_quotes_and_tabs() {
        let csv = "name,desc,score\n\"alice, a\",\"says \"\"hi\"\"\",98\nbob,plain,100";
        let rows = parse_csv_rows(csv, false);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], vec!["name", "desc", "score"]);
        assert_eq!(rows[1], vec!["alice, a", "says \"hi\"", "98"]);
        assert_eq!(rows[2], vec!["bob", "plain", "100"]);

        let tsv = "col1\tcol2\nv1\tv2";
        let trows = parse_csv_rows(tsv, true);
        assert_eq!(trows, vec![vec!["col1", "col2"], vec!["v1", "v2"]]);
    }

    #[test]
    fn viewer_kind_detects_official_extensions() {
        assert_eq!(detect_viewer("README.md"), DocViewerKind::Markdown);
        assert_eq!(detect_viewer("logo.png"), DocViewerKind::Image);
        assert_eq!(detect_viewer("src/main.rs"), DocViewerKind::Code);
        assert_eq!(detect_viewer("metrics.csv"), DocViewerKind::CsvTable);
        assert_eq!(detect_viewer("index.html"), DocViewerKind::HtmlSource);
        assert_eq!(detect_viewer("spec.pdf"), DocViewerKind::Fallback);
        assert_eq!(detect_viewer("NOTES"), DocViewerKind::PlainText);
    }
}
