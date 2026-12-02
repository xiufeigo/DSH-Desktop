//! 50+ 工具调用特化卡片与 PTC 嵌套子调用渲染器（对标 dsh-client-ui-tools / dsh-client-ui-timeline）。

use crate::theme::{dsw, mono_style, scaled_text, type_t11, type_xxs12};
use crate::{State, icons};
use dsh_session::reduce::{Row, ToolRowInfo, ToolStage};
use rune::{Color, El, ScrollSpec, col, el, icon, row, spacer, text};
use serde_json::Value;

fn fnv1a_sub_key(call_id: &str, depth: usize) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in call_id.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^= depth as u64;
    h | (1u64 << 63)
}

fn format_dur_ms(start_ms: u64, end_ms: u64) -> Option<String> {
    if start_ms == 0 || end_ms <= start_ms {
        return None;
    }
    let ms = end_ms - start_ms;
    if ms < 1000 {
        Some(format!("{ms}ms"))
    } else if ms < 60_000 {
        Some(format!("{:.1}s", ms as f64 / 1000.0))
    } else {
        Some(format!("{}m{}s", ms / 60_000, (ms % 60_000) / 1000))
    }
}

fn scaled_mono(font_scale: f32, base: f32, lh: f32) -> rune::tok::TextStyle {
    let scale = (font_scale / 14.0).clamp(10.0 / 14.0, 22.0 / 14.0);
    mono_style((base * scale * 2.0).round() / 2.0, (lh * scale * 2.0).round() / 2.0)
}

fn parse_json_args(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str::<Value>(trimmed).ok()
}

fn arg_str<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(Value::as_str)
            && !s.is_empty()
        {
            return Some(s);
        }
    }
    None
}

fn clip_single(s: &str, max_chars: usize) -> String {
    let line = s.lines().next().unwrap_or("").trim();
    let mut chars = line.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

fn basename_or_tail(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').filter(|p| !p.is_empty()).collect();
    match parts.len() {
        0 => path.to_string(),
        1 => parts[0].to_string(),
        n => format!("{}/{}", parts[n - 2], parts[n - 1]),
    }
}

fn tool_presentation(locale: &str, name: &str, args: Option<&Value>, fallback_args: &str) -> (&'static rune::Icon, &'static str, String) {
    let lower = name.to_ascii_lowercase();
    let path_target = args
        .and_then(|v| arg_str(v, &["file_path", "path", "target_file", "filename", "directory", "cwd"]))
        .map(basename_or_tail);
    match lower.as_str() {
        "bash" | "pwsh" | "powershell" | "shell" | "run_command" | "terminal_exec" | "terminal_run" => {
            let cmd = args
                .and_then(|v| arg_str(v, &["command", "cmd", "CommandLine", "script"]))
                .map(|c| clip_single(c, 58))
                .unwrap_or_else(|| clip_single(fallback_args, 48));
            (&icons::TERMINAL, crate::i18n::tr(locale, "运行命令", "Run command"), cmd)
        }
        "terminal_open" => {
            let cwd = args.and_then(|v| arg_str(v, &["cwd", "path"])).map(basename_or_tail).unwrap_or_default();
            (&icons::TERMINAL, crate::i18n::tr(locale, "打开终端", "Open terminal"), cwd)
        }
        "terminal_send" | "terminal_write" => {
            let tid = args
                .and_then(|v| arg_str(v, &["input", "text", "id", "terminalId"]))
                .map(|t| clip_single(t, 44))
                .unwrap_or_default();
            (&icons::TERMINAL, crate::i18n::tr(locale, "发送终端输入", "Send terminal input"), tid)
        }
        "terminal_close" | "terminal_kill" => (&icons::TERMINAL, crate::i18n::tr(locale, "关闭终端", "Close terminal"), String::new()),
        "terminal_read" | "terminal_list" | "command_status" => {
            let tid = args.and_then(|v| arg_str(v, &["id", "CommandId", "terminalId"])).unwrap_or("");
            (&icons::TERMINAL, crate::i18n::tr(locale, "查看终端状态", "Terminal status"), tid.to_string())
        }
        "read" | "read_file" | "view_file" | "read_document" => {
            let mut tgt = path_target.unwrap_or_default();
            if let Some(v) = args {
                let off = v.get("offset").or_else(|| v.get("StartLine")).and_then(Value::as_u64);
                let lim = v.get("limit").or_else(|| v.get("EndLine")).and_then(Value::as_u64);
                if let (Some(o), Some(l)) = (off, lim) {
                    tgt = format!("{tgt} ({o}..{l})");
                } else if let Some(o) = off {
                    tgt = format!("{tgt} (+{o})");
                }
            }
            (&icons::FILE_TEXT, crate::i18n::tr(locale, "读取文件", "Read file"), tgt)
        }
        "read_image" | "view_image" | "inspect_image" => {
            (&icons::FILE_TEXT, crate::i18n::tr(locale, "查看图片", "View image"), path_target.unwrap_or_default())
        }
        "edit" | "str_replace_editor" | "str_replace" | "multi_edit" | "replace_file_content" | "patch" | "apply_patch" => {
            (&icons::EDIT, crate::i18n::tr(locale, "编辑文件", "Edit file"), path_target.unwrap_or_default())
        }
        "write" | "create_file" | "write_to_file" | "write_file" => {
            (&icons::EDIT, crate::i18n::tr(locale, "写入文件", "Write file"), path_target.unwrap_or_default())
        }
        "delete_file" | "remove_file" => {
            (&icons::TRASH, crate::i18n::tr(locale, "删除文件", "Delete file"), path_target.unwrap_or_default())
        }
        "grep" | "ripgrep" | "grep_search" | "search_grep" | "find_in_files" => {
            let pat = args
                .and_then(|v| arg_str(v, &["pattern", "query", "Query", "regex"]))
                .map(|p| clip_single(p, 44))
                .unwrap_or_default();
            let tgt = match (pat.is_empty(), path_target) {
                (false, Some(p)) => format!("{pat} · {p}"),
                (false, None) => pat,
                (true, Some(p)) => p,
                _ => String::new(),
            };
            (&icons::SEARCH, crate::i18n::tr(locale, "搜索内容", "Search"), tgt)
        }
        "glob" | "find_files" | "find_by_name" | "list_dir" | "ls" => {
            let pat = args
                .and_then(|v| arg_str(v, &["pattern", "Pattern", "glob", "path"]))
                .map(|p| clip_single(p, 44))
                .unwrap_or_default();
            (&icons::FOLDER_OPEN, crate::i18n::tr(locale, "查找文件", "Find files"), pat)
        }
        "web_search" | "search_web" => {
            let q = args.and_then(|v| arg_str(v, &["query", "q"])).map(|q| clip_single(q, 52)).unwrap_or_default();
            (&icons::GLOBE, crate::i18n::tr(locale, "网页搜索", "Web search"), q)
        }
        "web_fetch" | "fetch_url" | "read_url" | "open_url" => {
            let u = args.and_then(|v| arg_str(v, &["url", "Url"])).map(|u| clip_single(u, 52)).unwrap_or_default();
            (&icons::LINK, crate::i18n::tr(locale, "抓取网页", "Fetch page"), u)
        }
        "todo_write" | "write_todos" => {
            let count = args
                .and_then(|v| v.get("todos").and_then(Value::as_array))
                .map(|a| {
                    if crate::i18n::is_en(locale) {
                        format!("{} items", a.len())
                    } else {
                        format!("{} 项", a.len())
                    }
                })
                .unwrap_or_default();
            (&icons::CHECKLIST, crate::i18n::tr(locale, "更新任务列表", "Update tasks"), count)
        }
        "ask_user_question" | "user_question" => {
            let q = args
                .and_then(|v| v.get("questions").and_then(Value::as_array))
                .and_then(|a| a.first())
                .and_then(|q| q.get("question").and_then(Value::as_str))
                .map(|s| clip_single(s, 48))
                .unwrap_or_default();
            (&icons::QUESTION, crate::i18n::tr(locale, "向用户提问", "Ask user"), q)
        }
        "run_code" | "execute_code" | "python" | "eval" => {
            let lang = args.and_then(|v| arg_str(v, &["language", "lang"])).unwrap_or("PTC");
            (&icons::CODE, crate::i18n::tr(locale, "执行代码", "Run code"), lang.to_string())
        }
        "present" | "present_files" | "deliver" => {
            let cnt = args
                .and_then(|v| v.get("files").and_then(Value::as_array))
                .map(|a| {
                    if crate::i18n::is_en(locale) {
                        format!("{} deliverables", a.len())
                    } else {
                        format!("{} 个交付物", a.len())
                    }
                })
                .unwrap_or_default();
            (&icons::DELIVER_DOC, crate::i18n::tr(locale, "展示交付物", "Deliverables"), cnt)
        }
        "skill" | "load_skill" | "invoke_skill" => {
            let sk = args.and_then(|v| arg_str(v, &["name", "skill", "id"])).unwrap_or("");
            (&icons::SKILL, crate::i18n::tr(locale, "加载技能", "Load skill"), sk.to_string())
        }
        "task" | "spawn_subagent" | "invoke_subagent" | "subagent" | "send_message" | "wait_subagent" | "list_subagents" => {
            let tgt = args
                .and_then(|v| arg_str(v, &["role", "Role", "label", "description", "type", "TypeName"]))
                .map(|s| clip_single(s, 44))
                .unwrap_or_else(|| name.to_string());
            (&icons::AGENT_PRESET, crate::i18n::tr(locale, "子智能体调度", "Subagent"), tgt)
        }
        "goal_set" | "goal_update" | "goal_clear" | "plan_enter" | "plan_exit" | "exit_plan_mode" | "enter_plan_mode" => {
            let obj = args
                .and_then(|v| arg_str(v, &["objective", "reason", "title"]))
                .map(|s| clip_single(s, 44))
                .unwrap_or_else(|| name.to_string());
            (&icons::GOAL, crate::i18n::tr(locale, "目标与计划", "Goal & plan"), obj)
        }
        "schedule_create" | "schedule_list" | "schedule_delete" | "cron" | "sleep" => {
            (&icons::CLOCK, crate::i18n::tr(locale, "计划任务", "Scheduled task"), clip_single(fallback_args, 42))
        }
        _ if lower.starts_with("cordis_") => {
            let sub = name.strip_prefix("cordis_").unwrap_or(name);
            (&icons::SPARKLE, crate::i18n::tr(locale, "Cordis 工具", "Cordis tool"), sub.to_string())
        }
        _ if lower.starts_with("mcp_") || lower.contains("__") => {
            (&icons::PLUGIN_PINWHEEL, crate::i18n::tr(locale, "MCP 调用", "MCP tool"), name.to_string())
        }
        _ => (&icons::SLIDERS_TWO, crate::i18n::tr(locale, "工具调用", "Tool call"), format!("{name}  {}", clip_single(fallback_args, 42))),
    }
}

fn copy_chip(s: &State, key: String, payload: String, tip: &'static str) -> El {
    let d = dsw(s.dark);
    let copied = s.copied_feedback.as_ref().is_some_and(|(k, _)| *k == key);
    row()
        .key(key.clone())
        .role("button")
        .label(tip)
        .focusable(true)
        .h(22.0)
        .px(6.0)
        .gap(4.0)
        .radius(5.0)
        .center_y()
        .hover_fill(d.hover)
        .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if copied { d.success } else { d.tertiary }))
        .child(
            text(if copied {
                crate::i18n::tr(&s.locale, "已复制", "Copied")
            } else {
                crate::i18n::tr(&s.locale, "复制", "Copy")
            })
            .font(type_t11(500.0))
            .color(if copied { d.success } else { d.tertiary }),
        )
        .on_press_tx(move |s: &mut State, tx| {
            tx.copy(payload.clone());
            s.copied_feedback = Some((key.clone(), s.last_clock + 1.5));
        })
        .into()
}

fn details_table(s: &State, pairs: Vec<(String, String)>, is_error: bool) -> El {
    let d = dsw(s.dark);
    let m_font = scaled_mono(s.font_size, 11.5, 16.0);
    let mut table = col()
        .w_full()
        .radius(8.0)
        .fill(d.layer_1)
        .border(0.8, if is_error { d.error.alpha(0.28) } else { d.border_l1 })
        .px(10.0)
        .py(8.0)
        .gap(5.0);
    for (k, v) in pairs {
        table = table.child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    text(k)
                        .font(type_t11(500.0))
                        .color(d.tertiary)
                        .w(96.0)
                        .truncate(),
                )
                .child(
                    text(v)
                        .font(m_font.clone())
                        .color(d.secondary)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap()
                        .selectable(true),
                ),
        );
    }
    table.into()
}

fn code_or_output_box(s: &State, key: &str, header_label: &str, body: &str, is_error: bool, max_h: f32) -> El {
    let d = dsw(s.dark);
    let m_font = scaled_mono(s.font_size, 11.5, 16.5);
    let empty_msg = crate::i18n::tr(&s.locale, "（无输出）", "(no output)");
    let trimmed = if body.is_empty() { empty_msg } else { body };
    col()
        .w_full()
        .radius(8.0)
        .fill(d.code_bg)
        .border(0.8, if is_error { d.error.alpha(0.32) } else { d.border_l2 })
        .child(
            row()
                .w_full()
                .h(28.0)
                .px(10.0)
                .center_y()
                .fill(d.code_banner)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                .child(text(header_label).font(type_t11(500.0)).color(if is_error { d.error } else { d.tertiary }))
                .child(spacer())
                .child(copy_chip(
                    s,
                    format!("{key}-copy"),
                    trimmed.to_string(),
                    crate::i18n::tr(&s.locale, "复制输出", "Copy output"),
                )),
        )
        .child(
            col()
                .w_full()
                .max_h(max_h)
                .px(10.0)
                .py(8.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(
                    text(trimmed)
                        .font(m_font)
                        .color(if is_error { d.error } else { d.secondary })
                        .w_full()
                        .wrap()
                        .selectable(true),
                ),
        )
        .into()
}

fn render_diff_lines(s: &State, lines: &[(char, &str)], max_h: f32) -> El {
    let d = dsw(s.dark);
    let m_font = scaled_mono(s.font_size, 11.5, 16.0);
    let mut body = col()
        .w_full()
        .max_h(max_h)
        .py(4.0)
        .scroll(ScrollSpec { stick_bottom: false });
    for (sign, ln) in lines.iter().take(240) {
        let (bg, fg, prefix) = match sign {
            '+' => (d.success_bg.alpha(0.65), d.success, "+"),
            '-' => (d.error_bg, d.error, "-"),
            _ => (Color::TRANSPARENT, d.secondary, " "),
        };
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(1.0)
                .gap(6.0)
                .fill(bg)
                .child(text(prefix).font(m_font.clone()).color(fg).w(10.0))
                .child(
                    text(*ln)
                        .font(m_font.clone())
                        .color(if *sign == ' ' { d.secondary } else { d.text })
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap()
                        .selectable(true),
                ),
        );
    }
    if lines.len() > 240 {
        let more_msg = if crate::i18n::is_en(&s.locale) {
            format!("… {} more lines collapsed", lines.len() - 240)
        } else {
            format!("… 已折叠其余 {} 行", lines.len() - 240)
        };
        body = body.child(
            row()
                .px(10.0)
                .py(4.0)
                .child(text(more_msg).font(type_t11(400.0)).color(d.tertiary)),
        );
    }
    body.into()
}

fn open_file_preview_chip(s: &State, key: String, path: String) -> El {
    let d = dsw(s.dark);
    let preview_lbl = if crate::i18n::is_en(&s.locale) {
        format!("Preview {path}")
    } else {
        format!("预览文件 {path}")
    };
    row()
        .key(key)
        .role("button")
        .label(preview_lbl)
        .focusable(true)
        .h(22.0)
        .px(7.0)
        .gap(4.0)
        .radius(5.0)
        .center_y()
        .hover_fill(d.hover)
        .border(0.8, d.border_l2)
        .child(icon(&icons::FULLSCREEN, 11.0).color(d.secondary))
        .child(text(crate::i18n::tr(&s.locale, "查看全文", "Full file")).font(type_t11(500.0)).color(d.secondary))
        .on_press(move |s: &mut State| {
            s.open_file_in_right_sidebar(&path);
        })
        .into()
}

fn render_expanded_body(s: &State, key_base: &str, ti: &ToolRowInfo, args: Option<&Value>) -> El {
    let d = dsw(s.dark);
    let lower = ti.name.to_ascii_lowercase();
    let mut wrap = col().w_full().pt(6.0).gap(6.0);

    match lower.as_str() {
        "bash" | "pwsh" | "powershell" | "shell" | "run_command" | "terminal_exec" | "terminal_run" | "terminal_send" | "terminal_write" => {
            let cmd = args
                .and_then(|v| arg_str(v, &["command", "cmd", "CommandLine", "script", "input", "text"]))
                .unwrap_or(&ti.args_full);
            let cwd = args.and_then(|v| arg_str(v, &["cwd"]));
            let mut header = format!("$ {}", cmd.trim());
            if let Some(c) = cwd {
                header = format!("{c}  {header}");
            }
            let running_msg = crate::i18n::tr(&s.locale, "（执行中…）", "(running…)");
            let (out, err) = ti
                .result_full
                .as_ref()
                .map(|(t, e)| (t.as_str(), *e))
                .unwrap_or((running_msg, false));
            wrap = wrap.child(
                col()
                    .w_full()
                    .radius(8.0)
                    .fill(d.code_bg)
                    .border(0.8, if err { d.error.alpha(0.32) } else { d.border_l2 })
                    .child(
                        row()
                            .w_full()
                            .px(10.0)
                            .py(6.0)
                            .gap(8.0)
                            .center_y()
                            .fill(d.code_banner)
                            .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                            .child(
                                text(header)
                                    .font(scaled_mono(s.font_size, 11.5, 16.0))
                                    .color(d.text)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .wrap()
                                    .selectable(true),
                            )
                            .child(copy_chip(
                                s,
                                format!("{key_base}-term-copy"),
                                out.to_string(),
                                crate::i18n::tr(&s.locale, "复制终端输出", "Copy terminal output"),
                            )),
                    )
                    .child(
                        col()
                            .w_full()
                            .max_h(260.0)
                            .px(10.0)
                            .py(8.0)
                            .scroll(ScrollSpec { stick_bottom: false })
                            .child(
                                text(if out.is_empty() {
                                    crate::i18n::tr(&s.locale, "（无输出）", "(no output)")
                                } else {
                                    out
                                })
                                    .font(scaled_mono(s.font_size, 11.5, 16.5))
                                    .color(if err { d.error } else { d.secondary })
                                    .w_full()
                                    .wrap()
                                    .selectable(true),
                            ),
                    ),
            );
        }
        "edit" | "str_replace_editor" | "str_replace" | "multi_edit" | "replace_file_content" | "patch" | "apply_patch" | "write" | "create_file" | "write_to_file" | "write_file" => {
            let path = args.and_then(|v| arg_str(v, &["file_path", "path", "target_file", "filename"])).unwrap_or("");
            let mut diff_lines: Vec<(char, &str)> = Vec::new();
            if let Some(v) = args {
                if let Some(old_s) = arg_str(v, &["old_str", "old_string", "oldText", "Target", "TargetContent"]) {
                    for l in old_s.lines() {
                        diff_lines.push(('-', l));
                    }
                }
                if let Some(new_s) = arg_str(v, &["new_str", "new_string", "newText", "Replacement", "ReplacementContent", "content"]) {
                    for l in new_s.lines() {
                        diff_lines.push(('+', l));
                    }
                }
                if diff_lines.is_empty()
                    && let Some(patch) = arg_str(v, &["patch", "diff"])
                {
                    for l in patch.lines() {
                        let ch = if l.starts_with('+') && !l.starts_with("+++") {
                            '+'
                        } else if l.starts_with('-') && !l.starts_with("---") {
                            '-'
                        } else {
                            ' '
                        };
                        diff_lines.push((ch, l));
                    }
                }
            }
            let hdr = row()
                .w_full()
                .h(28.0)
                .px(10.0)
                .center_y()
                .fill(d.code_banner)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                .child(
                    text(if path.is_empty() {
                        crate::i18n::tr(&s.locale, "代码变更", "Code changes")
                    } else {
                        path
                    })
                    .font(mono_style(11.5, 16.0))
                    .color(d.text)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(if path.is_empty() { el() } else { open_file_preview_chip(s, format!("{key_base}-prev"), path.to_string()) });
            let card = col()
                .w_full()
                .radius(8.0)
                .fill(d.code_bg)
                .border(0.8, d.border_l2)
                .child(hdr)
                .child(if diff_lines.is_empty() {
                    text(&ti.args_full).font(mono_style(11.5, 16.0)).color(d.secondary).px(10.0).py(8.0).wrap().selectable(true).into()
                } else {
                    render_diff_lines(s, &diff_lines, 240.0)
                });
            wrap = wrap.child(card);
            if let Some((res, true)) = &ti.result_full {
                wrap = wrap.child(code_or_output_box(
                    s,
                    &format!("{key_base}-err"),
                    crate::i18n::tr(&s.locale, "错误输出", "Error output"),
                    res,
                    true,
                    140.0,
                ));
            }
        }
        "read" | "read_file" | "view_file" | "read_document" => {
            let path = args.and_then(|v| arg_str(v, &["file_path", "path", "target_file"])).unwrap_or("");
            if !path.is_empty() {
                wrap = wrap.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text(path).font(mono_style(11.5, 16.0)).color(d.secondary).truncate().grow(1.0).min_w(0.0))
                        .child(open_file_preview_chip(s, format!("{key_base}-prev"), path.to_string())),
                );
            }
            if let Some((res, is_err)) = &ti.result_full {
                wrap = wrap.child(code_or_output_box(
                    s,
                    &format!("{key_base}-read"),
                    crate::i18n::tr(&s.locale, "文件内容", "File content"),
                    res,
                    *is_err,
                    220.0,
                ));
            }
        }
        "todo_write" | "write_todos" => {
            let next_todos: Vec<(String, String)> = args
                .and_then(|v| v.get("todos").and_then(Value::as_array))
                .map(|arr| {
                    arr.iter()
                        .filter_map(|it| {
                            let c = it.get("content").and_then(Value::as_str)?.to_string();
                            let st = it.get("status").and_then(Value::as_str).unwrap_or("pending").to_string();
                            Some((c, st))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut list = col()
                .w_full()
                .radius(8.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l1)
                .px(10.0)
                .py(8.0)
                .gap(4.0);
            for (content, status) in &next_todos {
                let prev_st = ti
                    .prev_todos
                    .as_ref()
                    .and_then(|pv| pv.iter().find(|(pc, _)| pc == content).map(|(_, ps)| ps.as_str()));
                let (glyph, colr) = match status.as_str() {
                    "completed" => ("✓", d.success),
                    "in_progress" => ("◉", d.blue),
                    _ => ("○", d.tertiary),
                };
                let delta_tag = match prev_st {
                    None => Some((crate::i18n::tr(&s.locale, "新增", "New"), d.blue)),
                    Some(ps) if ps != status.as_str() && status == "completed" => {
                        Some((crate::i18n::tr(&s.locale, "已完成", "Done"), d.success))
                    }
                    Some(ps) if ps != status.as_str() && status == "in_progress" => {
                        Some((crate::i18n::tr(&s.locale, "进行中", "In progress"), d.blue))
                    }
                    _ => None,
                };
                let mut r = row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(text(glyph).font(type_xxs12(600.0)).color(colr).w(14.0))
                    .child(text(content.clone()).font(type_xxs12(400.0)).color(d.text).grow(1.0).min_w(0.0).wrap());
                if let Some((tag, tcol)) = delta_tag {
                    r = r.child(
                        row()
                            .px(5.0)
                            .py(1.0)
                            .radius(4.0)
                            .fill(tcol.alpha(0.14))
                            .child(text(tag).font(type_t11(500.0)).color(tcol)),
                    );
                }
                list = list.child(r);
            }
            wrap = wrap.child(list);
        }
        "ask_user_question" | "user_question" => {
            if let Some(arr) = args.and_then(|v| v.get("questions").and_then(Value::as_array)) {
                let mut qbox = col().w_full().radius(8.0).fill(d.layer_1).border(0.8, d.border_l1).px(10.0).py(8.0).gap(6.0);
                for q in arr {
                    let qt = q.get("question").and_then(Value::as_str).unwrap_or("");
                    let hdr = q.get("header").and_then(Value::as_str).unwrap_or("");
                    if !hdr.is_empty() {
                        qbox = qbox.child(text(hdr).font(type_t11(600.0)).color(d.blue));
                    }
                    qbox = qbox.child(text(qt).font(type_xxs12(500.0)).color(d.text).wrap());
                }
                if let Some((res, is_err)) = &ti.result_full {
                    let ans = if crate::i18n::is_en(&s.locale) {
                        format!("Answer: {res}")
                    } else {
                        format!("回答：{res}")
                    };
                    qbox = qbox.child(
                        text(ans)
                            .font(type_xxs12(400.0))
                            .color(if *is_err { d.error } else { d.secondary })
                            .wrap()
                            .selectable(true),
                    );
                }
                wrap = wrap.child(qbox);
            }
        }
        "present" | "present_files" | "deliver" => {
            if let Some(files) = args.and_then(|v| v.get("files").and_then(Value::as_array)) {
                let mut fbox = col().w_full().gap(4.0);
                for (i, f) in files.iter().enumerate() {
                    let fp = f.get("path").and_then(Value::as_str).unwrap_or("");
                    let desc = f.get("description").and_then(Value::as_str).unwrap_or("");
                    fbox = fbox.child(
                        row()
                            .w_full()
                            .px(10.0)
                            .py(6.0)
                            .radius(8.0)
                            .fill(d.layer_1)
                            .border(0.8, d.border_l1)
                            .gap(8.0)
                            .center_y()
                            .child(icon(&icons::DELIVER_DOC, 14.0).color(d.blue))
                            .child(
                                col()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .child(text(fp).font(type_xxs12(500.0)).color(d.text).truncate())
                                    .child(if desc.is_empty() { el() } else { text(desc).font(type_t11(400.0)).color(d.tertiary).wrap().into() }),
                            )
                            .child(if fp.is_empty() { el() } else { open_file_preview_chip(s, format!("{key_base}-p{i}"), fp.to_string()) }),
                    );
                }
                wrap = wrap.child(fbox);
            }
        }
        "run_code" | "execute_code" | "python" | "eval" => {
            let code = args.and_then(|v| arg_str(v, &["code", "script", "source"])).unwrap_or(&ti.args_full);
            wrap = wrap.child(code_or_output_box(
                s,
                &format!("{key_base}-code"),
                crate::i18n::tr(&s.locale, "代码", "Code"),
                code,
                false,
                180.0,
            ));
            if let Some((res, is_err)) = &ti.result_full {
                wrap = wrap.child(code_or_output_box(
                    s,
                    &format!("{key_base}-out"),
                    crate::i18n::tr(&s.locale, "执行结果", "Output"),
                    res,
                    *is_err,
                    180.0,
                ));
            }
        }
        _ => {
            // 结构化 JSON 参数 DetailsRow；同时保留结果框。
            if let Some(Value::Object(map)) = args
                && !map.is_empty()
            {
                let pairs: Vec<(String, String)> = map
                    .iter()
                    .take(12)
                    .map(|(k, v)| {
                        let vs = if let Some(s) = v.as_str() {
                            s.to_string()
                        } else {
                            serde_json::to_string(v).unwrap_or_else(|_| v.to_string())
                        };
                        (k.clone(), vs)
                    })
                    .collect();
                wrap = wrap.child(details_table(s, pairs, false));
            } else if !ti.args_full.trim().is_empty() && ti.args_full.trim() != "{}" {
                wrap = wrap.child(code_or_output_box(
                    s,
                    &format!("{key_base}-args"),
                    crate::i18n::tr(&s.locale, "参数", "Arguments"),
                    &ti.args_full,
                    false,
                    140.0,
                ));
            }
            if let Some((res, is_err)) = &ti.result_full {
                wrap = wrap.child(code_or_output_box(
                    s,
                    &format!("{key_base}-res"),
                    crate::i18n::tr(&s.locale, "返回结果", "Result"),
                    res,
                    *is_err,
                    220.0,
                ));
            }
        }
    }

    if ti.result_full.is_none() && !matches!(lower.as_str(), "bash" | "pwsh" | "powershell" | "shell" | "run_command" | "terminal_exec" | "terminal_run") {
        wrap = wrap.child(
            text(crate::i18n::tr(&s.locale, "正在执行中…", "Running…"))
                .font(type_t11(400.0))
                .color(d.tertiary)
                .px(4.0),
        );
    }

    wrap.into()
}

/// 单行工具调用卡片（可递归承载 PTC `sub_calls`）。
pub(crate) fn render_tool_row(s: &State, r: &Row, ti: &ToolRowInfo, depth: usize) -> El {
    let d = dsw(s.dark);
    let expand_key = if depth == 0 { r.id } else { fnv1a_sub_key(&ti.call_id, depth) };
    let expanded = s.is_tool_expanded(expand_key);
    let parsed_args = parse_json_args(&ti.args_full);
    let (sem_icon, action_label, target) = tool_presentation(&s.locale, &ti.name, parsed_args.as_ref(), &ti.args_full);

    let (stage_el, border_col, bg_col) = match ti.stage {
        ToolStage::Preparing | ToolStage::Running => (
            el().w(7.0).h(7.0).radius(4.0).fill(d.blue).into(),
            d.blue.alpha(0.25),
            d.blue.alpha(0.05),
        ),
        ToolStage::Done => (
            icon(&icons::CHECK, 12.0).color(d.tertiary).into(),
            d.border_l1,
            d.layer_1,
        ),
        ToolStage::Error => (
            icon(&icons::CLOSE_CIRCLE_FILL, 13.0).color(d.error).into(),
            d.error.alpha(0.32),
            d.error_bg,
        ),
        ToolStage::Denied => (
            icon(&icons::SHIELD, 12.5).color(d.warn).into(),
            d.warn.alpha(0.30),
            d.warn_bg,
        ),
    };

    let dur_label = format_dur_ms(ti.start_ms, ti.end_ms);
    let call_id_for_inspect = ti.call_id.clone();

    let mut hdr = row()
        .key(format!("tool-hdr-{expand_key}"))
        .role("button")
        .label(format!("{action_label} {target}"))
        .focusable(true)
        .w_full()
        .min_h(30.0)
        .px(10.0)
        .py(5.0)
        .gap(7.0)
        .center_y()
        .hover_fill(d.hover)
        .child(stage_el)
        .child(icon(sem_icon, 13.5).color(if ti.stage == ToolStage::Error { d.error } else { d.secondary }))
        .child(text(action_label).font(scaled_text(12.0, 500.0, 18.0, s.font_size)).color(if ti.stage == ToolStage::Error { d.error } else { d.text }));

    if !target.is_empty() {
        hdr = hdr.child(
            text(target)
                .font(scaled_mono(s.font_size, 11.5, 16.0))
                .color(d.tertiary)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        );
    } else {
        hdr = hdr.child(spacer());
    }

    if !ti.sub_calls.is_empty() {
        let sub_lbl = if crate::i18n::is_en(&s.locale) {
            format!("{} subcalls", ti.sub_calls.len())
        } else {
            format!("{} 子调用", ti.sub_calls.len())
        };
        hdr = hdr.child(
            row()
                .px(5.0)
                .py(1.0)
                .radius(4.0)
                .fill(d.hover)
                .child(text(sub_lbl).font(type_t11(500.0)).color(d.tertiary)),
        );
    }

    if let Some(dur) = dur_label {
        hdr = hdr.child(text(dur).font(type_t11(400.0)).color(d.caption));
    }

    if !call_id_for_inspect.is_empty() {
        hdr = hdr.child(
            row()
                .key(format!("tool-inspect-{expand_key}"))
                .role("button")
                .label(crate::i18n::tr(&s.locale, "在 Trajectory 中检查", "Inspect in Trajectory"))
                .focusable(true)
                .h(20.0)
                .px(5.0)
                .gap(3.0)
                .radius(4.0)
                .center_y()
                .hover_fill(d.active)
                .child(icon(&icons::INSPECT, 11.0).color(d.tertiary))
                .child(text(crate::i18n::tr(&s.locale, "检查", "Inspect")).font(type_t11(500.0)).color(d.tertiary))
                .on_press(move |s: &mut State| s.inspect_call_in_trajectory(&call_id_for_inspect)),
        );
    }

    hdr = hdr
        .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 12.0).color(d.tertiary))
        .on_press(move |s: &mut State| {
            s.toggle_tool_expanded(expand_key);
        });

    let mut card = col()
        .key(format!("tool-card-{expand_key}"))
        .w_full()
        .radius(8.0)
        .fill(bg_col)
        .border(0.8, border_col)
        .child(hdr);

    if expanded {
        card = card.child(
            col()
                .w_full()
                .px(10.0)
                .pb(10.0)
                .child(render_expanded_body(s, &format!("tool-{expand_key}"), ti, parsed_args.as_ref())),
        );
    }

    if !ti.sub_calls.is_empty() {
        let mut sub_list = col()
            .w_full()
            .ml(14.0)
            .pl(10.0)
            .pt(4.0)
            .pb(6.0)
            .pr(8.0)
            .gap(4.0)
            .border_sides([0.0, 0.0, 0.0, 1.0], d.border_l2);
        for sub in &ti.sub_calls {
            sub_list = sub_list.child(render_tool_row(s, r, sub, depth + 1));
        }
        card = card.child(sub_list);
    }

    if ti.stage == ToolStage::Error && !expanded {
        if let Some((res, true)) = &ti.result_full {
            let first = clip_single(res, 110);
            if !first.is_empty() {
                card = card.child(
                    text(first)
                        .font(type_t11(400.0))
                        .color(d.error)
                        .px(10.0)
                        .pb(6.0)
                        .truncate(),
                );
            }
        }
    }

    card.into()
}
