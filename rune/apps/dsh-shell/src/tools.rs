//! 50+ 工具调用特化卡片与 PTC 嵌套子调用渲染器（对标 dsh-client-ui-tools / dsh-client-ui-timeline）。

use crate::theme::{dsw, mono_style, scaled_text, type_t11, type_xxs12};
use crate::{State, icons};
use dsh_session::reduce::{Row, ToolRowInfo, ToolStage};
use rune::{Color, El, ScrollSpec, col, el, icon, row, spacer, text};
use serde_json::Value;

pub(crate) fn strip_ansi(input: &str) -> String {
    if !input.contains('\x1b') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut last = 0usize;
    let mut i = 0usize;
    while i < len {
        if bytes[i] != 0x1b {
            i += 1;
            continue;
        }
        out.push_str(&input[last..i]);
        i += 1;
        if i >= len {
            last = i;
            break;
        }
        match bytes[i] {
            b'[' => {
                // CSI sequence: ESC [ params final(0x40..=0x7E)
                i += 1;
                while i < len && !(0x40..=0x7E).contains(&bytes[i]) {
                    i += 1;
                }
                if i < len {
                    i += 1;
                }
            }
            b']' => {
                // OSC sequence: ESC ] ... BEL or ESC \
                i += 1;
                while i < len {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && i + 1 < len && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
            }
            _ => {
                i += 1;
            }
        }
        last = i;
    }
    if last < len {
        out.push_str(&input[last..]);
    }
    out
}

pub(crate) fn localize_cap_suffix(text: &str, locale: &str) -> String {
    if !crate::i18n::is_en(locale) {
        return text.to_string();
    }
    const PREFIX: &str = "…（全文 ";
    const SUFFIX: &str = " 字符，截断至 32KB）";
    if let Some(pos) = text.rfind(PREFIX) {
        let after = &text[pos + PREFIX.len()..];
        if let Some(end_off) = after.find(SUFFIX) {
            let digits = &after[..end_off];
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                let tail = &after[end_off + SUFFIX.len()..];
                return format!("{}… (full {digits} chars, truncated to 32KB){tail}", &text[..pos]);
            }
        }
    }
    text.to_string()
}

pub(crate) fn compute_unified_diff(old: &str, new: &str) -> Vec<(char, String)> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix + prefix < old_lines.len()
        && suffix + prefix < new_lines.len()
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let a = &old_lines[prefix..old_lines.len() - suffix];
    let b = &new_lines[prefix..new_lines.len() - suffix];

    let mut raw_ops: Vec<(char, &str)> = Vec::with_capacity(old_lines.len() + new_lines.len());
    for l in &old_lines[..prefix] {
        raw_ops.push((' ', *l));
    }
    if a.is_empty() && b.is_empty() {
        // identical files
    } else if a.len() * b.len() <= 250_000 {
        let m = a.len();
        let n = b.len();
        let stride = n + 1;
        let mut dp = vec![0u32; (m + 1) * stride];
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i * stride + j] = if a[i] == b[j] {
                    dp[(i + 1) * stride + (j + 1)] + 1
                } else {
                    dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0usize, 0usize);
        while i < m && j < n {
            if a[i] == b[j] {
                raw_ops.push((' ', a[i]));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
                raw_ops.push(('-', a[i]));
                i += 1;
            } else {
                raw_ops.push(('+', b[j]));
                j += 1;
            }
        }
        while i < m {
            raw_ops.push(('-', a[i]));
            i += 1;
        }
        while j < n {
            raw_ops.push(('+', b[j]));
            j += 1;
        }
    } else {
        for l in a {
            raw_ops.push(('-', *l));
        }
        for l in b {
            raw_ops.push(('+', *l));
        }
    }
    for l in &old_lines[old_lines.len() - suffix..] {
        raw_ops.push((' ', *l));
    }

    let change_indices: Vec<usize> = raw_ops
        .iter()
        .enumerate()
        .filter_map(|(idx, (ch, _))| (*ch != ' ').then_some(idx))
        .collect();
    if change_indices.is_empty() {
        return raw_ops.into_iter().map(|(c, s)| (c, s.to_string())).collect();
    }

    let mut keep = vec![false; raw_ops.len()];
    for idx in change_indices {
        let lo = idx.saturating_sub(3);
        let hi = (idx + 4).min(raw_ops.len());
        for slot in &mut keep[lo..hi] {
            *slot = true;
        }
    }

    let mut out = Vec::new();
    let mut skipped_gap = false;
    for (idx, (ch, ln)) in raw_ops.into_iter().enumerate() {
        if keep[idx] {
            if skipped_gap {
                out.push((' ', "…".to_string()));
                skipped_gap = false;
            }
            out.push((ch, ln.to_string()));
        } else if !out.is_empty() {
            skipped_gap = true;
        }
    }
    out
}

fn diff_counts(lower: &str, args: Option<&Value>) -> Option<(usize, usize)> {
    let v = args?;
    match lower {
        "write" | "create_file" | "write_to_file" | "write_file" => {
            if let Some(c) = arg_str(v, &["content", "new_str", "new_string", "newText", "Replacement", "ReplacementContent"]) {
                Some((c.lines().count(), 0))
            } else {
                None
            }
        }
        "edit" | "str_replace_editor" | "str_replace" | "multi_edit" | "replace_file_content" | "patch" | "apply_patch" => {
            let old_s = arg_str(v, &["old_str", "old_string", "oldText", "Target", "TargetContent"]);
            let new_s = arg_str(v, &["new_str", "new_string", "newText", "Replacement", "ReplacementContent", "content"]);
            if old_s.is_some() || new_s.is_some() {
                let diff = compute_unified_diff(old_s.unwrap_or(""), new_s.unwrap_or(""));
                let add = diff.iter().filter(|(c, _)| *c == '+').count();
                let del = diff.iter().filter(|(c, _)| *c == '-').count();
                if add > 0 || del > 0 { Some((add, del)) } else { None }
            } else if let Some(patch) = arg_str(v, &["patch", "diff"]) {
                let add = patch.lines().filter(|l| l.starts_with('+') && !l.starts_with("+++")).count();
                let del = patch.lines().filter(|l| l.starts_with('-') && !l.starts_with("---")).count();
                if add > 0 || del > 0 { Some((add, del)) } else { None }
            } else {
                None
            }
        }
        _ => None,
    }
}

fn strip_read_xml(raw: &str) -> (Option<String>, String) {
    let trimmed = raw.trim_start();
    let mut path_out = None;
    let mut rest = trimmed;
    if let Some(after_open) = rest.strip_prefix("<path>") {
        if let Some(close_idx) = after_open.find("</path>") {
            let p = after_open[..close_idx].trim();
            if !p.is_empty() {
                path_out = Some(p.to_string());
            }
            rest = after_open[close_idx + "</path>".len()..].trim_start();
        }
    }
    if let Some(after_open) = rest.strip_prefix("<content>") {
        let inner = if let Some(close_idx) = after_open.rfind("</content>") {
            &after_open[..close_idx]
        } else {
            after_open
        };
        return (path_out, inner.trim_start_matches(['\r', '\n']).to_string());
    }
    (path_out, rest.to_string())
}

fn strip_line_number_prefix(line: &str) -> (Option<usize>, &str) {
    let trimmed = line.trim_start();
    let digits_len = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return (None, line);
    }
    let after = &trimmed[digits_len..];
    for sep in ["|", "\t", "→"] {
        if let Some(body) = after.strip_prefix(sep) {
            if let Ok(num) = trimmed[..digits_len].parse::<usize>() {
                return (Some(num), body);
            }
        }
    }
    (None, line)
}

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

fn code_mono(s: &State, base: f32, lh: f32) -> rune::tok::TextStyle {
    let scale = (s.code_font_size / 13.0).clamp(10.0 / 13.0, 22.0 / 13.0);
    crate::theme::mono_style_custom(
        (base * scale * 2.0).round() / 2.0,
        (lh * scale * 2.0).round() / 2.0,
        &s.code_font_family,
    )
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

fn todo_summary_text(locale: &str, v: &Value, prev: Option<&[(String, String)]>) -> String {
    let en = crate::i18n::is_en(locale);
    let Some(arr) = v.get("todos").and_then(Value::as_array) else {
        return String::new();
    };
    let mut done = 0usize;
    let total = arr.len();
    let mut active = None::<String>;
    let mut next_items: Vec<(String, String)> = Vec::with_capacity(total);
    for it in arr {
        let content = it.get("content").and_then(Value::as_str).unwrap_or("").to_string();
        let st = it.get("status").and_then(Value::as_str).unwrap_or("pending").to_string();
        if st == "completed" {
            done += 1;
        } else if st == "in_progress" && active.is_none() && !content.is_empty() {
            active = Some(clip_single(&content, 28));
        }
        next_items.push((content, st));
    }
    let mut parts = vec![if en {
        format!("{done}/{total} done")
    } else {
        format!("{done}/{total} 已完成")
    }];
    if let Some(act) = active {
        parts.push(act);
    }
    if let Some(pv) = prev {
        let mut added = 0usize;
        let mut updated = 0usize;
        for (c, st) in &next_items {
            match pv.iter().find(|(pc, _)| pc == c) {
                None => added += 1,
                Some((_, ps)) if ps != st => updated += 1,
                _ => {}
            }
        }
        let removed = pv.iter().filter(|(pc, _)| !next_items.iter().any(|(nc, _)| nc == pc)).count();
        let mut delta = Vec::new();
        if added > 0 {
            delta.push(format!("+{added}"));
        }
        if updated > 0 {
            delta.push(format!("~{updated}"));
        }
        if removed > 0 {
            delta.push(format!("-{removed}"));
        }
        if !delta.is_empty() {
            parts.push(delta.join(" "));
        }
    }
    parts.join(" · ")
}

fn tool_presentation(
    locale: &str,
    name: &str,
    args: Option<&Value>,
    fallback_args: &str,
    prev_todos: Option<&[(String, String)]>,
) -> (&'static rune::Icon, &'static str, String) {
    let lower = name.to_ascii_lowercase();
    let path_target = args
        .and_then(|v| arg_str(v, &["file_path", "path", "target_file", "filename", "directory", "cwd", "workdir"]))
        .map(basename_or_tail);
    match lower.as_str() {
        "bash" | "pwsh" | "powershell" | "shell" | "run_command" | "terminal_exec" | "terminal_run" => {
            let cmd = args
                .and_then(|v| arg_str(v, &["description", "command", "cmd", "CommandLine", "script"]))
                .map(|c| clip_single(c, 58))
                .unwrap_or_else(|| clip_single(fallback_args, 48));
            let title = if lower == "pwsh" || lower == "powershell" {
                crate::i18n::tr(locale, "运行命令", "Pwsh")
            } else {
                crate::i18n::tr(locale, "运行命令", "Bash")
            };
            (&icons::TERMINAL, title, cmd)
        }
        "terminal_open" => {
            let cwd = args.and_then(|v| arg_str(v, &["cwd", "workdir", "path"])).map(basename_or_tail).unwrap_or_default();
            (&icons::TERMINAL, crate::i18n::tr(locale, "创建终端", "Open terminal"), cwd)
        }
        "terminal_send" | "terminal_write" => {
            let tid = args
                .and_then(|v| arg_str(v, &["input", "text", "id", "terminalId"]))
                .map(|t| clip_single(t, 44))
                .unwrap_or_default();
            (&icons::TERMINAL, crate::i18n::tr(locale, "发送终端输入", "Send terminal input"), tid)
        }
        "terminal_signal" => {
            let sig = args.and_then(|v| arg_str(v, &["signal", "id", "terminalId"])).unwrap_or("");
            (&icons::TERMINAL, crate::i18n::tr(locale, "发送终端信号", "Signal terminal"), sig.to_string())
        }
        "terminal_close" | "terminal_kill" => (&icons::TERMINAL, crate::i18n::tr(locale, "关闭终端", "Close terminal"), String::new()),
        "terminal_list" => (&icons::TERMINAL, crate::i18n::tr(locale, "查看终端", "List terminals"), String::new()),
        "terminal_read" | "command_status" => {
            let tid = args.and_then(|v| arg_str(v, &["id", "CommandId", "terminalId"])).unwrap_or("");
            (&icons::TERMINAL, crate::i18n::tr(locale, "读取终端", "Read terminal"), tid.to_string())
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
            (&icons::FILE_TEXT, crate::i18n::tr(locale, "读取文件", "Read"), tgt)
        }
        "read_image" | "view_image" | "inspect_image" => {
            (&icons::IMAGE, crate::i18n::tr(locale, "读取图片", "Read image"), path_target.unwrap_or_default())
        }
        "edit" | "str_replace_editor" | "str_replace" | "multi_edit" | "replace_file_content" | "patch" | "apply_patch" => {
            (&icons::EDIT, crate::i18n::tr(locale, "编辑文件", "Edit"), path_target.unwrap_or_default())
        }
        "write" | "create_file" | "write_to_file" | "write_file" => {
            (&icons::EDIT, crate::i18n::tr(locale, "写入文件", "Write"), path_target.unwrap_or_default())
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
            (&icons::SEARCH, crate::i18n::tr(locale, "搜索文件内容", "Grep"), tgt)
        }
        "glob" | "find_files" | "find_by_name" | "list_dir" | "ls" => {
            let pat = args
                .and_then(|v| arg_str(v, &["pattern", "Pattern", "glob", "path"]))
                .map(|p| clip_single(p, 44))
                .unwrap_or_default();
            (&icons::FOLDER_OPEN, crate::i18n::tr(locale, "查找文件", "Glob"), pat)
        }
        "web_search" | "search_web" => {
            let q = args
                .and_then(|v| arg_str(v, &["query", "q"]))
                .map(|q| clip_single(q, 52))
                .or_else(|| {
                    args.and_then(|v| v.get("queries").and_then(Value::as_array)).map(|arr| {
                        let joined = arr
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ");
                        clip_single(&joined, 52)
                    })
                })
                .unwrap_or_default();
            (&icons::GLOBE, crate::i18n::tr(locale, "网页搜索", "Search the web"), q)
        }
        "web_fetch" | "fetch_url" | "read_url" | "open_url" => {
            let u = args.and_then(|v| arg_str(v, &["url", "Url"])).map(|u| clip_single(u, 52)).unwrap_or_default();
            (&icons::LINK, crate::i18n::tr(locale, "网页获取", "Fetch page"), u)
        }
        "todo_write" | "write_todos" => {
            let summary = args.map(|v| todo_summary_text(locale, v, prev_todos)).unwrap_or_default();
            (&icons::CHECKLIST, crate::i18n::tr(locale, "更新任务清单", "Update task list"), summary)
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
            (&icons::CODE, crate::i18n::tr(locale, "执行代码", "Code"), lang.to_string())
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
            (&icons::DELIVER_DOC, crate::i18n::tr(locale, "交付文件", "Present files"), cnt)
        }
        "skill" | "load_skill" | "invoke_skill" => {
            let sk = args.and_then(|v| arg_str(v, &["name", "skill", "id"])).unwrap_or("");
            (&icons::SKILL, crate::i18n::tr(locale, "加载技能", "Skill"), sk.to_string())
        }
        "subagent" | "task" | "spawn_subagent" | "invoke_subagent" => {
            let tgt = args
                .and_then(|v| arg_str(v, &["role", "Role", "label", "description", "type", "TypeName"]))
                .map(|s| clip_single(s, 44))
                .unwrap_or_default();
            (&icons::AGENT_PRESET, crate::i18n::tr(locale, "创建子智能体", "Create subagent"), tgt)
        }
        "list_agents" | "list_subagents" => {
            (&icons::USERS, crate::i18n::tr(locale, "查看子智能体", "List subagents"), String::new())
        }
        "send_message" => {
            let tgt = args.and_then(|v| arg_str(v, &["to", "recipient", "Recipient", "role", "id"])).unwrap_or("");
            (&icons::AGENT_PRESET, crate::i18n::tr(locale, "发送消息", "Send message"), clip_single(tgt, 40))
        }
        "interrupt_agent" => {
            let tgt = args.and_then(|v| arg_str(v, &["id", "agentId", "sessionId"])).unwrap_or("");
            (&icons::AGENT_PRESET, crate::i18n::tr(locale, "中断智能体", "Interrupt agent"), clip_single(tgt, 40))
        }
        "wait_agent" | "wait_subagent" => {
            let tgt = args.and_then(|v| arg_str(v, &["id", "agentId", "sessionId"])).unwrap_or("");
            (&icons::AGENT_PRESET, crate::i18n::tr(locale, "等待子智能体", "Wait for subagent"), clip_single(tgt, 40))
        }
        "list_subagent_models" => {
            (&icons::SPARKLE, crate::i18n::tr(locale, "查看可用模型", "List models"), String::new())
        }
        "spawn_teammate" => {
            let tgt = args.and_then(|v| arg_str(v, &["name", "role", "label", "description"])).unwrap_or("");
            (&icons::USERS, crate::i18n::tr(locale, "创建队友", "Create teammate"), clip_single(tgt, 44))
        }
        "team_task_create" => {
            let tgt = args.and_then(|v| arg_str(v, &["title", "subject", "description"])).unwrap_or("");
            (&icons::CHECKLIST, crate::i18n::tr(locale, "创建团队任务", "Create team task"), clip_single(tgt, 44))
        }
        "team_task_get" => {
            let tgt = args.and_then(|v| arg_str(v, &["id", "taskId", "title"])).unwrap_or("");
            (&icons::CHECKLIST, crate::i18n::tr(locale, "读取团队任务", "Read team task"), clip_single(tgt, 44))
        }
        "team_task_update" => {
            let tgt = args.and_then(|v| arg_str(v, &["status", "title", "id", "taskId"])).unwrap_or("");
            (&icons::CHECKLIST, crate::i18n::tr(locale, "更新团队任务", "Update team task"), clip_single(tgt, 44))
        }
        "team_task_list" => {
            (&icons::CHECKLIST, crate::i18n::tr(locale, "查看团队任务", "List team tasks"), String::new())
        }
        "create_goal" => {
            let obj = args.and_then(|v| arg_str(v, &["objective", "goal", "title"])).map(|s| clip_single(s, 44)).unwrap_or_default();
            (&icons::GOAL, crate::i18n::tr(locale, "创建目标", "Create goal"), obj)
        }
        "get_goal" => (&icons::GOAL, crate::i18n::tr(locale, "查看目标", "View goal"), String::new()),
        "update_goal" | "goal_set" | "goal_update" | "goal_clear" => {
            let obj = args.and_then(|v| arg_str(v, &["objective", "reason", "status", "title"])).map(|s| clip_single(s, 44)).unwrap_or_default();
            (&icons::GOAL, crate::i18n::tr(locale, "更新目标", "Update goal"), obj)
        }
        "plan_enter" | "plan_exit" | "exit_plan_mode" | "enter_plan_mode" => {
            let obj = args.and_then(|v| arg_str(v, &["reason", "objective", "title"])).map(|s| clip_single(s, 44)).unwrap_or_else(|| name.to_string());
            (&icons::PLAN, crate::i18n::tr(locale, "目标与计划", "Goal & plan"), obj)
        }
        "job_list" => (&icons::CHECKLIST, crate::i18n::tr(locale, "查看后台任务", "List background jobs"), String::new()),
        "job_output" => {
            let jid = args.and_then(|v| arg_str(v, &["id", "jobId", "job_id"])).unwrap_or("");
            (&icons::CHECKLIST, crate::i18n::tr(locale, "读取任务输出", "Read job output"), clip_single(jid, 36))
        }
        "job_kill" => {
            let jid = args.and_then(|v| arg_str(v, &["id", "jobId", "job_id"])).unwrap_or("");
            (&icons::CHECKLIST, crate::i18n::tr(locale, "取消后台任务", "Cancel background job"), clip_single(jid, 36))
        }
        "session_event_read" => {
            let tgt = args.and_then(|v| arg_str(v, &["sessionId", "session_id"])).unwrap_or("");
            (&icons::HISTORY, crate::i18n::tr(locale, "读取事件", "Read event"), clip_single(tgt, 40))
        }
        "session_event_search" => {
            let tgt = args.and_then(|v| arg_str(v, &["query", "q", "pattern"])).unwrap_or("");
            (&icons::SEARCH, crate::i18n::tr(locale, "搜索事件", "Search events"), clip_single(tgt, 44))
        }
        "session_event_trace" => {
            let tgt = args.and_then(|v| arg_str(v, &["sessionId", "session_id", "eventId"])).unwrap_or("");
            (&icons::HISTORY, crate::i18n::tr(locale, "追踪事件", "Trace event"), clip_single(tgt, 40))
        }
        "session_search" => {
            let tgt = args.and_then(|v| arg_str(v, &["query", "q"])).unwrap_or("");
            (&icons::SEARCH, crate::i18n::tr(locale, "搜索会话", "Search sessions"), clip_single(tgt, 44))
        }
        "session_trace" => {
            let tgt = args.and_then(|v| arg_str(v, &["sessionId", "session_id"])).unwrap_or("");
            (&icons::HISTORY, crate::i18n::tr(locale, "追踪会话", "Trace session"), clip_single(tgt, 40))
        }
        "lsp" => {
            let op = args.and_then(|v| arg_str(v, &["operation", "op"])).unwrap_or("");
            let title = match op {
                "goToDefinition" => crate::i18n::tr(locale, "查找定义", "Find definition"),
                "findReferences" => crate::i18n::tr(locale, "查找引用", "Find references"),
                "goToImplementation" => crate::i18n::tr(locale, "查找实现", "Find implementation"),
                "hover" => crate::i18n::tr(locale, "查看符号信息", "Inspect symbol"),
                _ => crate::i18n::tr(locale, "查询代码符号", "Query code symbols"),
            };
            let tgt = args
                .and_then(|v| arg_str(v, &["symbol", "name", "query"]))
                .map(|s| clip_single(s, 40))
                .or(path_target)
                .unwrap_or_default();
            (&icons::CODE, title, tgt)
        }
        "workflow" => {
            let tgt = args.and_then(|v| arg_str(v, &["name", "workflow", "title", "goal"])).unwrap_or("");
            (&icons::AGENT_PRESET, crate::i18n::tr(locale, "运行工作流", "Run workflow"), clip_single(tgt, 44))
        }
        "ralph" => {
            let tgt = args.and_then(|v| arg_str(v, &["objective", "prompt", "name"])).unwrap_or("");
            (&icons::REFRESH, crate::i18n::tr(locale, "运行循环工作流", "Run ralph loop"), clip_single(tgt, 44))
        }
        "schedule_create" => {
            let tgt = args.and_then(|v| arg_str(v, &["name", "title", "cron", "prompt"])).unwrap_or("");
            (&icons::CLOCK, crate::i18n::tr(locale, "创建定时任务", "Create reminder"), clip_single(tgt, 42))
        }
        "schedule_list" => (&icons::CLOCK, crate::i18n::tr(locale, "查看定时任务", "List reminders"), String::new()),
        "schedule_delete" => {
            let tgt = args.and_then(|v| arg_str(v, &["id", "name"])).unwrap_or("");
            (&icons::CLOCK, crate::i18n::tr(locale, "删除定时任务", "Delete reminder"), clip_single(tgt, 42))
        }
        "schedule_update" => {
            let tgt = args.and_then(|v| arg_str(v, &["name", "title", "id"])).unwrap_or("");
            (&icons::CLOCK, crate::i18n::tr(locale, "修改定时任务", "Update reminder"), clip_single(tgt, 42))
        }
        "cron" | "sleep" => {
            (&icons::CLOCK, crate::i18n::tr(locale, "计划任务", "Scheduled task"), clip_single(fallback_args, 42))
        }
        "cordis_define" => {
            let id = args.and_then(|v| arg_str(v, &["pluginId", "name", "id"])).unwrap_or("");
            (&icons::SPARKLE, crate::i18n::tr(locale, "注册 Cordis 插件", "Register Cordis Plugin"), id.to_string())
        }
        "cordis_run" => {
            let id = args.and_then(|v| arg_str(v, &["pluginId", "name", "id"])).unwrap_or("");
            (&icons::SPARKLE, crate::i18n::tr(locale, "运行 Cordis 插件", "Run Cordis Plugin"), id.to_string())
        }
        "cordis_stop" => {
            let id = args.and_then(|v| arg_str(v, &["pluginId", "name", "id"])).unwrap_or("");
            (&icons::STOP, crate::i18n::tr(locale, "停止 Cordis 插件", "Stop Cordis Plugin"), id.to_string())
        }
        "cordis_undefine" => {
            let id = args.and_then(|v| arg_str(v, &["pluginId", "name", "id"])).unwrap_or("");
            (&icons::TRASH, crate::i18n::tr(locale, "移除 Cordis 插件", "Remove Cordis Plugin"), id.to_string())
        }
        "cordis_inspect_list" => (&icons::PLUGIN_PINWHEEL, crate::i18n::tr(locale, "检查提供方", "Inspect providers"), String::new()),
        "cordis_inspect_query" => (&icons::PLUGIN_PINWHEEL, crate::i18n::tr(locale, "查询运行时", "Query runtime"), String::new()),
        "cordis_inspect_self" => (&icons::PLUGIN_PINWHEEL, crate::i18n::tr(locale, "检查动态插件", "Inspect plugins"), String::new()),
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
    let m_font = code_mono(s, 11.5, 16.0);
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
    let m_font = code_mono(s, 11.5, 16.5);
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

fn render_diff_lines(s: &State, lang: &str, lines: &[(char, String)], max_h: f32) -> El {
    let d = dsw(s.dark);
    let m_font = code_mono(s, 11.5, 16.0);
    let mut body = col()
        .w_full()
        .max_h(max_h)
        .py(4.0)
        .scroll(ScrollSpec { stick_bottom: false });
    for (sign, ln) in lines.iter().take(240) {
        let (bg, fg, prefix) = match sign {
            '+' => (d.file_diff_add_bg, d.file_diff_add_text, "+"),
            '-' => (d.file_diff_del_bg, d.file_diff_del_text, "-"),
            _ => (Color::TRANSPARENT, d.secondary, " "),
        };
        let txt_display = if ln.is_empty() { " " } else { ln.as_str() };
        let spans = if *sign != ' ' || ln != "…" {
            crate::files_panel::highlight_single_line(lang, txt_display, s.dark)
        } else {
            Vec::new()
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
                    text(txt_display)
                        .font(m_font.clone())
                        .color(if *sign == ' ' { d.secondary } else { d.text })
                        .spans(spans)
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

fn open_file_preview_chip(s: &State, key: String, path: String, line: Option<usize>) -> El {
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
            s.open_doc_preview_at_line(&path, line);
        })
        .into()
}

fn render_read_block(s: &State, key_base: &str, path: &str, offset_opt: Option<usize>, raw: &str, is_err: bool) -> El {
    let d = dsw(s.dark);
    let m_font = code_mono(s, 11.5, 16.0);
    let (xml_path, cleaned_raw) = strip_read_xml(raw);
    let cleaned = localize_cap_suffix(&strip_ansi(&cleaned_raw), &s.locale);
    let effective_path = if !path.is_empty() {
        path
    } else {
        xml_path.as_deref().unwrap_or("")
    };
    let lang = crate::files_panel::ext_lang(effective_path);
    let header_title = if !effective_path.is_empty() {
        effective_path.to_string()
    } else {
        crate::i18n::tr(&s.locale, "文件内容", "File content").to_string()
    };

    let mut hdr = row()
        .w_full()
        .h(28.0)
        .px(10.0)
        .center_y()
        .gap(8.0)
        .fill(d.code_banner)
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
        .child(text(header_title).font(type_t11(500.0)).color(if is_err { d.error } else { d.text }).truncate().grow(1.0).min_w(0.0));
    if !effective_path.is_empty() {
        hdr = hdr.child(open_file_preview_chip(s, format!("{key_base}-prev"), effective_path.to_string(), offset_opt));
    }
    hdr = hdr.child(copy_chip(
        s,
        format!("{key_base}-copy"),
        cleaned.clone(),
        crate::i18n::tr(&s.locale, "复制文件内容", "Copy file content"),
    ));

    if is_err || cleaned.trim().is_empty() {
        let body_txt = if cleaned.trim().is_empty() {
            crate::i18n::tr(&s.locale, "（无内容）", "(empty file)").to_string()
        } else {
            cleaned
        };
        return col()
            .w_full()
            .radius(8.0)
            .fill(d.code_bg)
            .border(0.8, if is_err { d.error.alpha(0.32) } else { d.border_l2 })
            .child(hdr)
            .child(
                col()
                    .w_full()
                    .max_h(220.0)
                    .px(10.0)
                    .py(8.0)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(text(body_txt).font(m_font).color(if is_err { d.error } else { d.secondary }).wrap().selectable(true)),
            )
            .into();
    }

    let lines: Vec<&str> = cleaned.lines().collect();
    let parsed: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let (n_opt, body) = strip_line_number_prefix(l);
            (n_opt.unwrap_or_else(|| offset_opt.unwrap_or(1) + i), body)
        })
        .collect();
    let code_for_hl = parsed.iter().map(|(_, b)| *b).collect::<Vec<_>>().join("\n");
    let hl_lines = crate::files_panel::compute_line_spans(lang, &code_for_hl, s.dark);

    let mut body = col()
        .w_full()
        .max_h(240.0)
        .py(4.0)
        .scroll(ScrollSpec { stick_bottom: false });
    for (i, (lineno, text_ln)) in parsed.iter().take(160).enumerate() {
        let spans = hl_lines.get(i).cloned().unwrap_or_default();
        let display_ln = if text_ln.is_empty() { " " } else { *text_ln };
        body = body.child(
            row()
                .w_full()
                .px(10.0)
                .py(1.0)
                .gap(8.0)
                .child(text(format!("{lineno:>4}")).font(m_font.clone()).color(d.caption).w(34.0))
                .child(text(display_ln).font(m_font.clone()).color(d.text).spans(spans).grow(1.0).min_w(0.0).wrap().selectable(true)),
        );
    }
    if parsed.len() > 160 {
        let more_msg = if crate::i18n::is_en(&s.locale) {
            format!("… {} more lines", parsed.len() - 160)
        } else {
            format!("… 其余 {} 行已折叠", parsed.len() - 160)
        };
        body = body.child(text(more_msg).font(type_t11(400.0)).color(d.tertiary).px(10.0).py(4.0));
    }

    col()
        .w_full()
        .radius(8.0)
        .fill(d.code_bg)
        .border(0.8, d.border_l2)
        .child(hdr)
        .child(body)
        .into()
}

fn render_search_block(s: &State, key_base: &str, is_glob: bool, raw: &str, is_err: bool) -> El {
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let cleaned = localize_cap_suffix(&strip_ansi(raw), &s.locale);
    if is_err {
        return code_or_output_box(s, key_base, crate::i18n::tr(&s.locale, "搜索错误", "Search error"), &cleaned, true, 160.0);
    }
    let mut truncated = false;
    let mut groups: Vec<(String, Vec<(Option<usize>, String)>)> = Vec::new();
    let mut group_idx = std::collections::HashMap::<String, usize>::new();
    let mut total_matches = 0usize;

    for ln in cleaned.lines() {
        let t = ln.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with("… (full ") || t.starts_with("…（全文 ") || t.contains("truncated") || t.contains("已截断") {
            truncated = true;
            continue;
        }
        if !is_glob {
            if let Some((f, rest)) = t.split_once(':') {
                let mut file_part = f;
                let mut line_part = rest;
                // Handle Windows drive letter prefix like C:\foo:12:text
                if f.len() == 1 && f.chars().all(|c| c.is_ascii_alphabetic()) {
                    if let Some((f2, rest2)) = rest.split_once(':') {
                        file_part = &t[..f.len() + 1 + f2.len()];
                        line_part = rest2;
                    }
                }
                if let Some((lno_s, snippet)) = line_part.split_once(':')
                    && let Ok(lno) = lno_s.trim().parse::<usize>()
                {
                    total_matches += 1;
                    let idx = *group_idx.entry(file_part.to_string()).or_insert_with(|| {
                        let i = groups.len();
                        groups.push((file_part.to_string(), Vec::new()));
                        i
                    });
                    groups[idx].1.push((Some(lno), snippet.trim().to_string()));
                    continue;
                }
            }
        }
        total_matches += 1;
        let idx = *group_idx.entry(t.to_string()).or_insert_with(|| {
            let i = groups.len();
            groups.push((t.to_string(), Vec::new()));
            i
        });
        if !is_glob {
            groups[idx].1.push((None, t.to_string()));
        }
    }

    if groups.is_empty() {
        return code_or_output_box(
            s,
            key_base,
            crate::i18n::tr(&s.locale, "搜索结果", "Search results"),
            if cleaned.trim().is_empty() {
                crate::i18n::tr(&s.locale, "无匹配结果", "No matches found")
            } else {
                &cleaned
            },
            false,
            180.0,
        );
    }

    let summary_hdr = if en {
        if is_glob {
            format!("{} files", groups.len())
        } else {
            format!("{} matches across {} files", total_matches, groups.len())
        }
    } else if is_glob {
        format!("共 {} 个文件", groups.len())
    } else {
        format!("在 {} 个文件中找到 {} 处匹配", groups.len(), total_matches)
    };

    let mut list = col().w_full().max_h(230.0).py(4.0).scroll(ScrollSpec { stick_bottom: false });
    for (gi, (path, hits)) in groups.iter().take(40).enumerate() {
        let fp = path.clone();
        let first_line = hits.first().and_then(|(l, _)| *l);
        list = list.child(
            row()
                .key(format!("{key_base}-sf-{gi}"))
                .role("button")
                .label(path.clone())
                .focusable(true)
                .w_full()
                .px(10.0)
                .py(3.0)
                .gap(6.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(&icons::FILE_TEXT, 12.0).color(d.blue))
                .child(text(path.clone()).font(scaled_mono(s.font_size, 11.5, 16.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
                .on_press(move |s: &mut State| s.open_doc_preview_at_line(&fp, first_line)),
        );
        for (hi, (lno_opt, snippet)) in hits.iter().take(8).enumerate() {
            let fp_hit = path.clone();
            let ln_jump = *lno_opt;
            let mut hit_row = row()
                .key(format!("{key_base}-sh-{gi}-{hi}"))
                .role("button")
                .label(snippet.clone())
                .focusable(true)
                .w_full()
                .pl(28.0)
                .pr(10.0)
                .py(1.5)
                .gap(8.0)
                .hover_fill(d.hover)
                .on_press(move |s: &mut State| s.open_doc_preview_at_line(&fp_hit, ln_jump));
            if let Some(ln) = lno_opt {
                hit_row = hit_row.child(text(format!(":{ln}")).font(scaled_mono(s.font_size, 11.0, 15.0)).color(d.caption));
            }
            hit_row = hit_row.child(text(snippet.clone()).font(scaled_mono(s.font_size, 11.0, 15.0)).color(d.secondary).truncate().grow(1.0).min_w(0.0));
            list = list.child(hit_row);
        }
    }
    if truncated || groups.len() > 40 {
        let banner = if en { "Results truncated — refine pattern to see more" } else { "结果已截断，请缩小范围查看完整结果" };
        list = list.child(text(banner).font(type_t11(400.0)).color(d.warn_label).px(10.0).py(4.0));
    }

    col()
        .w_full()
        .radius(8.0)
        .fill(d.code_bg)
        .border(0.8, d.border_l2)
        .child(
            row()
                .w_full()
                .h(28.0)
                .px(10.0)
                .center_y()
                .fill(d.code_banner)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                .child(text(summary_hdr).font(type_t11(500.0)).color(d.tertiary))
                .child(spacer())
                .child(copy_chip(s, format!("{key_base}-copy"), cleaned, crate::i18n::tr(&s.locale, "复制结果", "Copy results"))),
        )
        .child(list)
        .into()
}

fn render_web_block(s: &State, key_base: &str, is_fetch: bool, url_arg: Option<&str>, raw: &str, is_err: bool) -> El {
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let cleaned = localize_cap_suffix(&strip_ansi(raw), &s.locale);
    if is_err {
        return code_or_output_box(s, key_base, crate::i18n::tr(&s.locale, "网络请求错误", "Web error"), &cleaned, true, 160.0);
    }

    let mut status_code: Option<u64> = None;
    let mut sources: Vec<(String, String, String)> = Vec::new();
    let mut truncated = cleaned.contains("truncated") || cleaned.contains("截断至 32KB");
    if let Ok(val) = serde_json::from_str::<Value>(&cleaned) {
        status_code = val.get("status").or_else(|| val.get("statusCode")).and_then(Value::as_u64);
        if val.get("truncated").and_then(Value::as_bool) == Some(true) {
            truncated = true;
        }
        let arr_opt = val
            .as_array()
            .or_else(|| val.get("results").and_then(Value::as_array))
            .or_else(|| val.get("sources").and_then(Value::as_array))
            .or_else(|| val.get("items").and_then(Value::as_array));
        if let Some(arr) = arr_opt {
            for item in arr {
                let url = item.get("url").or_else(|| item.get("link")).and_then(Value::as_str).unwrap_or("").to_string();
                let title = item.get("title").and_then(Value::as_str).unwrap_or(&url).to_string();
                let snippet = item.get("snippet").or_else(|| item.get("summary")).or_else(|| item.get("content")).and_then(Value::as_str).unwrap_or("").to_string();
                if !title.is_empty() || !url.is_empty() {
                    sources.push((title, url, snippet));
                }
            }
        }
    }

    if !is_fetch && !sources.is_empty() {
        let mut list = col().w_full().max_h(240.0).py(6.0).gap(6.0).scroll(ScrollSpec { stick_bottom: false });
        for (i, (title, url, snippet)) in sources.iter().take(20).enumerate() {
            let u_open = url.clone();
            let mut item_col = col()
                .w_full()
                .px(10.0)
                .py(4.0)
                .gap(2.0);
            let mut title_row = row().w_full().gap(6.0).center_y();
            if !url.is_empty() {
                title_row = title_row.child(
                    row()
                        .key(format!("{key_base}-ws-{i}"))
                        .role("button")
                        .label(title.clone())
                        .focusable(true)
                        .gap(5.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .radius(4.0)
                        .px(4.0)
                        .py(1.0)
                        .child(icon(&icons::GLOBE, 11.5).color(d.blue))
                        .child(text(title.clone()).font(type_xxs12(500.0)).color(d.blue).truncate())
                        .on_press(move |s: &mut State| {
                            if s.link_opening == "sidebar" {
                                s.open_browser_tab(Some(u_open.clone()));
                            } else {
                                crate::open_in_browser(&u_open);
                            }
                        }),
                );
            } else {
                title_row = title_row.child(text(title.clone()).font(type_xxs12(500.0)).color(d.text));
            }
            item_col = item_col.child(title_row);
            if !url.is_empty() {
                item_col = item_col.child(text(url.clone()).font(type_t11(400.0)).color(d.caption).truncate().px(4.0));
            }
            if !snippet.is_empty() {
                item_col = item_col.child(text(clip_single(snippet, 160)).font(type_t11(400.0)).color(d.secondary).wrap().px(4.0));
            }
            list = list.child(item_col);
        }
        if truncated {
            list = list.child(text(if en { "Results truncated" } else { "搜索结果已截断" }).font(type_t11(400.0)).color(d.warn_label).px(10.0));
        }
        return col()
            .w_full()
            .radius(8.0)
            .fill(d.code_bg)
            .border(0.8, d.border_l2)
            .child(
                row()
                    .w_full()
                    .h(28.0)
                    .px(10.0)
                    .center_y()
                    .fill(d.code_banner)
                    .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                    .child(text(if en { format!("{} sources", sources.len()) } else { format!("共 {} 条来源", sources.len()) }).font(type_t11(500.0)).color(d.tertiary))
                    .child(spacer())
                    .child(copy_chip(s, format!("{key_base}-copy"), cleaned, crate::i18n::tr(&s.locale, "复制内容", "Copy content"))),
            )
            .child(list)
            .into();
    }

    let mut hdr = row()
        .w_full()
        .h(28.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(d.code_banner)
        .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1);
    if let Some(u) = url_arg.filter(|s| !s.is_empty()) {
        let u_open = u.to_string();
        hdr = hdr.child(
            row()
                .key(format!("{key_base}-url"))
                .role("button")
                .label(u.to_string())
                .focusable(true)
                .gap(4.0)
                .center_y()
                .grow(1.0)
                .min_w(0.0)
                .hover_fill(d.hover)
                .radius(4.0)
                .px(4.0)
                .child(icon(&icons::LINK, 11.5).color(d.blue))
                .child(text(u.to_string()).font(type_t11(500.0)).color(d.blue).truncate().grow(1.0).min_w(0.0))
                .on_press(move |s: &mut State| {
                    if s.link_opening == "sidebar" {
                        s.open_browser_tab(Some(u_open.clone()));
                    } else {
                        crate::open_in_browser(&u_open);
                    }
                }),
        );
    } else {
        hdr = hdr.child(text(crate::i18n::tr(&s.locale, "网页内容", "Web content")).font(type_t11(500.0)).color(d.tertiary)).child(spacer());
    }
    if let Some(code) = status_code {
        let ok = (200..400).contains(&code);
        hdr = hdr.child(
            row()
                .px(5.0)
                .py(1.0)
                .radius(4.0)
                .fill(if ok { d.success_bg } else { d.error_bg })
                .child(text(format!("HTTP {code}")).font(type_t11(600.0)).color(if ok { d.success } else { d.error })),
        );
    }
    hdr = hdr.child(copy_chip(s, format!("{key_base}-copy"), cleaned.clone(), crate::i18n::tr(&s.locale, "复制内容", "Copy content")));

    col()
        .w_full()
        .radius(8.0)
        .fill(d.code_bg)
        .border(0.8, d.border_l2)
        .child(hdr)
        .child(
            col()
                .w_full()
                .max_h(220.0)
                .px(10.0)
                .py(8.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(text(if cleaned.trim().is_empty() { crate::i18n::tr(&s.locale, "（无内容）", "(no content)") } else { &cleaned }).font(code_mono(s, 11.5, 16.5)).color(d.secondary).wrap().selectable(true)),
        )
        .into()
}

fn render_expanded_body(s: &State, key_base: &str, ti: &ToolRowInfo, args: Option<&Value>) -> El {
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let lower = ti.name.to_ascii_lowercase();
    let mut wrap = col().w_full().pt(6.0).gap(6.0);

    match lower.as_str() {
        "bash" | "pwsh" | "powershell" | "shell" | "run_command" | "terminal_exec" | "terminal_run" | "terminal_send" | "terminal_write" => {
            let cmd = args
                .and_then(|v| arg_str(v, &["command", "cmd", "CommandLine", "script", "input", "text"]))
                .unwrap_or(&ti.args_full);
            let cwd = args.and_then(|v| arg_str(v, &["workdir", "cwd"]));
            let mut header = format!("$ {}", cmd.trim());
            if let Some(c) = cwd {
                header = format!("{c}  {header}");
            }
            let running_msg = crate::i18n::tr(&s.locale, "（执行中…）", "(running…)");
            let (out_raw, err) = ti
                .result_full
                .as_ref()
                .map(|(t, e)| (localize_cap_suffix(&strip_ansi(t), &s.locale), *e))
                .unwrap_or_else(|| (running_msg.to_string(), false));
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
                                    .font(code_mono(s, 11.5, 16.0))
                                    .color(d.text)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .wrap()
                                    .selectable(true),
                            )
                            .child(copy_chip(
                                s,
                                format!("{key_base}-term-copy"),
                                out_raw.clone(),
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
                                text(if out_raw.is_empty() {
                                    crate::i18n::tr(&s.locale, "（无输出）", "(no output)")
                                } else {
                                    &out_raw
                                })
                                    .font(code_mono(s, 11.5, 16.5))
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
            let lang = crate::files_panel::ext_lang(path);
            let is_write = matches!(lower.as_str(), "write" | "create_file" | "write_to_file" | "write_file");
            let mut diff_lines: Vec<(char, String)> = Vec::new();
            if let Some(v) = args {
                let old_s = arg_str(v, &["old_str", "old_string", "oldText", "Target", "TargetContent"]);
                let new_s = arg_str(v, &["new_str", "new_string", "newText", "Replacement", "ReplacementContent", "content"]);
                if is_write {
                    if let Some(ns) = new_s {
                        diff_lines = ns.lines().map(|l| ('+', l.to_string())).collect();
                    }
                } else if old_s.is_some() || new_s.is_some() {
                    diff_lines = compute_unified_diff(old_s.unwrap_or(""), new_s.unwrap_or(""));
                } else if let Some(patch) = arg_str(v, &["patch", "diff"]) {
                    for l in patch.lines() {
                        let ch = if l.starts_with('+') && !l.starts_with("+++") {
                            '+'
                        } else if l.starts_with('-') && !l.starts_with("---") {
                            '-'
                        } else {
                            ' '
                        };
                        diff_lines.push((ch, l.to_string()));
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
                .child(if path.is_empty() { el() } else { open_file_preview_chip(s, format!("{key_base}-prev"), path.to_string(), None) });
            let card = col()
                .w_full()
                .radius(8.0)
                .fill(d.code_bg)
                .border(0.8, d.border_l2)
                .child(hdr)
                .child(if diff_lines.is_empty() {
                    text(&ti.args_full).font(mono_style(11.5, 16.0)).color(d.secondary).px(10.0).py(8.0).wrap().selectable(true).into()
                } else {
                    render_diff_lines(s, lang, &diff_lines, 240.0)
                });
            wrap = wrap.child(card);
            if let Some((res, true)) = &ti.result_full {
                let res_clean = localize_cap_suffix(&strip_ansi(res), &s.locale);
                wrap = wrap.child(code_or_output_box(
                    s,
                    &format!("{key_base}-err"),
                    crate::i18n::tr(&s.locale, "错误输出", "Error output"),
                    &res_clean,
                    true,
                    140.0,
                ));
            }
        }
        "read" | "read_file" | "view_file" | "read_document" => {
            let path = args.and_then(|v| arg_str(v, &["file_path", "path", "target_file"])).unwrap_or("");
            let offset_opt = args
                .and_then(|v| v.get("offset").or_else(|| v.get("StartLine")).and_then(Value::as_u64))
                .map(|n| n as usize);
            if let Some((res, is_err)) = &ti.result_full {
                wrap = wrap.child(render_read_block(s, key_base, path, offset_opt, res, *is_err));
            } else if !path.is_empty() {
                wrap = wrap.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .flex_wrap()
                        .child(text(path).font(code_mono(s, 11.5, 16.0)).color(d.secondary).truncate().grow(1.0).min_w(0.0))
                        .child(open_file_preview_chip(s, format!("{key_base}-prev"), path.to_string(), offset_opt)),
                );
            }
        }
        "read_image" | "view_image" | "inspect_image" => {
            let path = args.and_then(|v| arg_str(v, &["file_path", "path", "target_file"])).unwrap_or("");
            let sid = s.selected.as_deref().unwrap_or("");
            let mut gallery = row().w_full().wrap().gap(8.0).py(2.0);
            let mut has_thumb = false;
            for (idx, att) in ti.result_images.iter().enumerate() {
                if let Some(aid) = att.attachment_id.as_deref().filter(|a| !a.is_empty()) {
                    let key = format!("{sid}:{aid}");
                    if let Some((px, (w, h), _)) = s.attachment_pixels.get(&key) {
                        has_thumb = true;
                        let aspect = (*w as f32 / (*h).max(1) as f32).clamp(0.4, 2.5);
                        let th = 104.0;
                        let tw = (th * aspect).clamp(64.0, 220.0);
                        let k_open = key.clone();
                        let n_open = if att.name.is_empty() { basename_or_tail(path) } else { att.name.clone() };
                        gallery = gallery.child(
                            col()
                                .key(format!("{key_base}-img-{idx}"))
                                .role("button")
                                .label(n_open.clone())
                                .focusable(true)
                                .gap(4.0)
                                .px(4.0)
                                .py(4.0)
                                .radius(8.0)
                                .fill(d.layer_1)
                                .border(0.8, d.border_l2)
                                .hover_fill(d.hover)
                                .child(el().size(tw, th).radius(6.0).clip_rounded(6.0).pixels(px))
                                .child(text(format!("{w}×{h}")).font(type_t11(400.0)).color(d.caption))
                                .on_press(move |s: &mut State| {
                                    s.lightbox_attachment = Some((k_open.clone(), n_open.clone()));
                                }),
                        );
                    }
                }
            }
            if has_thumb {
                wrap = wrap.child(gallery);
            } else if !path.is_empty() {
                wrap = wrap.child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(6.0)
                        .radius(8.0)
                        .fill(d.layer_1)
                        .border(0.8, d.border_l1)
                        .gap(8.0)
                        .center_y()
                        .child(icon(&icons::IMAGE, 14.0).color(d.blue))
                        .child(text(path).font(mono_style(11.5, 16.0)).color(d.secondary).truncate().grow(1.0).min_w(0.0))
                        .child(open_file_preview_chip(s, format!("{key_base}-imgp"), path.to_string(), None)),
                );
            }
            if let Some((res, is_err)) = &ti.result_full {
                let cleaned = localize_cap_suffix(&strip_ansi(res), &s.locale);
                if *is_err || !has_thumb {
                    wrap = wrap.child(code_or_output_box(
                        s,
                        &format!("{key_base}-imgr"),
                        crate::i18n::tr(&s.locale, "图片信息", "Image info"),
                        &cleaned,
                        *is_err,
                        140.0,
                    ));
                }
            }
        }
        "grep" | "ripgrep" | "grep_search" | "search_grep" | "find_in_files" | "glob" | "find_files" | "find_by_name" | "list_dir" | "ls" => {
            let is_glob = matches!(lower.as_str(), "glob" | "find_files" | "find_by_name" | "list_dir" | "ls");
            if let Some((res, is_err)) = &ti.result_full {
                wrap = wrap.child(render_search_block(s, key_base, is_glob, res, *is_err));
            }
        }
        "web_search" | "search_web" | "web_fetch" | "fetch_url" | "read_url" | "open_url" => {
            let is_fetch = matches!(lower.as_str(), "web_fetch" | "fetch_url" | "read_url" | "open_url");
            let url_arg = args.and_then(|v| arg_str(v, &["url", "Url"]));
            if let Some((res, is_err)) = &ti.result_full {
                wrap = wrap.child(render_web_block(s, key_base, is_fetch, url_arg, res, *is_err));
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
                .gap(5.0);
            let mut unchanged_cnt = 0usize;
            for (content, status) in &next_todos {
                let prev_st = ti
                    .prev_todos
                    .as_ref()
                    .and_then(|pv| pv.iter().find(|(pc, _)| pc == content).map(|(_, ps)| ps.as_str()));
                let st_icon: El = match status.as_str() {
                    "completed" => icon(&icons::CHECK, 13.0).color(d.success).into(),
                    "in_progress" => el().w(8.0).h(8.0).radius(4.0).fill(d.blue).into(),
                    _ => el().w(8.0).h(8.0).radius(4.0).border(1.2, d.tertiary).into(),
                };
                let delta_tag = match prev_st {
                    None => Some((crate::i18n::tr(&s.locale, "新增", "Added"), d.blue)),
                    Some(ps) if ps != status.as_str() && status == "completed" => {
                        Some((crate::i18n::tr(&s.locale, "已完成", "Done"), d.success))
                    }
                    Some(ps) if ps != status.as_str() && status == "in_progress" => {
                        Some((crate::i18n::tr(&s.locale, "进行中", "In progress"), d.blue))
                    }
                    Some(ps) if ps != status.as_str() => {
                        Some((crate::i18n::tr(&s.locale, "状态变化", "Updated"), d.warn_label))
                    }
                    _ => {
                        unchanged_cnt += 1;
                        None
                    }
                };
                let mut r = row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(row().w(14.0).center().child(st_icon))
                    .child(text(content.clone()).font(type_xxs12(400.0)).color(if status == "completed" { d.secondary } else { d.text }).grow(1.0).min_w(0.0).wrap());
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
            if let Some(pv) = &ti.prev_todos {
                for (old_c, _) in pv {
                    if !next_todos.iter().any(|(nc, _)| nc == old_c) {
                        list = list.child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .center_y()
                                .child(row().w(14.0).center().child(icon(&icons::CLOSE, 11.0).color(d.caption)))
                                .child(text(old_c.clone()).font(type_xxs12(400.0)).color(d.caption).grow(1.0).min_w(0.0).wrap())
                                .child(
                                    row()
                                        .px(5.0)
                                        .py(1.0)
                                        .radius(4.0)
                                        .fill(d.hover)
                                        .child(text(crate::i18n::tr(&s.locale, "移除", "Removed")).font(type_t11(500.0)).color(d.caption)),
                                ),
                        );
                    }
                }
            }
            if unchanged_cnt > 0 && next_todos.len() > 8 {
                let msg = if en {
                    format!("{unchanged_cnt} unchanged")
                } else {
                    format!("{unchanged_cnt} 项未变化")
                };
                list = list.child(text(msg).font(type_t11(400.0)).color(d.caption).pt(2.0));
            }
            wrap = wrap.child(list);
        }
        "ask_user_question" | "user_question" => {
            let mut qbox = col().w_full().radius(8.0).fill(d.layer_1).border(0.8, d.border_l1).px(10.0).py(8.0).gap(6.0);
            if let Some((res, is_err)) = &ti.result_full {
                let res_clean = localize_cap_suffix(&strip_ansi(res), &s.locale);
                if let Some(pairs) = crate::timeline::parse_user_question_reply(&res_clean, &s.locale)
                    && !pairs.is_empty()
                {
                    for pair in pairs {
                        qbox = qbox.child(
                            col()
                                .w_full()
                                .gap(2.0)
                                .child(text(pair.question).font(type_t11(500.0)).color(d.tertiary).wrap())
                                .child(text(pair.answer).font(type_xxs12(500.0)).color(d.text).wrap().selectable(true)),
                        );
                    }
                } else {
                    if let Some(arr) = args.and_then(|v| v.get("questions").and_then(Value::as_array)) {
                        for q in arr {
                            let qt = q.get("question").and_then(Value::as_str).unwrap_or("");
                            let hdr = q.get("header").and_then(Value::as_str).unwrap_or("");
                            if !hdr.is_empty() {
                                qbox = qbox.child(text(hdr).font(type_t11(600.0)).color(d.blue));
                            }
                            qbox = qbox.child(text(qt).font(type_xxs12(500.0)).color(d.text).wrap());
                        }
                    }
                    let state_badge = match ti.stage {
                        ToolStage::Denied => Some(crate::i18n::tr(&s.locale, "已取消", "Cancelled")),
                        ToolStage::Error => Some(crate::i18n::tr(&s.locale, "已中断", "Interrupted")),
                        _ => None,
                    };
                    if let Some(lbl) = state_badge {
                        qbox = qbox.child(text(lbl).font(type_t11(500.0)).color(d.warn_label));
                    }
                    let ans = if en { format!("Answer: {res_clean}") } else { format!("回答：{res_clean}") };
                    qbox = qbox.child(
                        text(ans)
                            .font(type_xxs12(400.0))
                            .color(if *is_err { d.error } else { d.secondary })
                            .wrap()
                            .selectable(true),
                    );
                }
            } else if let Some(arr) = args.and_then(|v| v.get("questions").and_then(Value::as_array)) {
                for q in arr {
                    let qt = q.get("question").and_then(Value::as_str).unwrap_or("");
                    let hdr = q.get("header").and_then(Value::as_str).unwrap_or("");
                    if !hdr.is_empty() {
                        qbox = qbox.child(text(hdr).font(type_t11(600.0)).color(d.blue));
                    }
                    qbox = qbox.child(text(qt).font(type_xxs12(500.0)).color(d.text).wrap());
                }
                qbox = qbox.child(
                    text(crate::i18n::tr(&s.locale, "等待回答", "Waiting for answer"))
                        .font(type_t11(500.0))
                        .color(d.blue),
                );
            }
            wrap = wrap.child(qbox);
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
                            .child(if fp.is_empty() { el() } else { open_file_preview_chip(s, format!("{key_base}-p{i}"), fp.to_string(), None) }),
                    );
                }
                wrap = wrap.child(fbox);
            }
        }
        "run_code" | "execute_code" | "python" | "eval" => {
            let code = args.and_then(|v| arg_str(v, &["code", "script", "source"])).unwrap_or(&ti.args_full);
            let code_lang = if lower == "python" { "python" } else { "ts" };
            let m_font = code_mono(s, 11.5, 16.5);
            let hl = crate::files_panel::compute_line_spans(code_lang, code, s.dark);
            let mut code_body = col().w_full().max_h(190.0).py(6.0).scroll(ScrollSpec { stick_bottom: false });
            for (li, ln) in code.lines().take(200).enumerate() {
                let spans = hl.get(li).cloned().unwrap_or_default();
                code_body = code_body.child(
                    text(if ln.is_empty() { " " } else { ln })
                        .font(m_font.clone())
                        .color(d.text)
                        .spans(spans)
                        .px(10.0)
                        .wrap()
                        .selectable(true),
                );
            }
            wrap = wrap.child(
                col()
                    .w_full()
                    .radius(8.0)
                    .fill(d.code_bg)
                    .border(0.8, d.border_l2)
                    .child(
                        row()
                            .w_full()
                            .h(28.0)
                            .px(10.0)
                            .center_y()
                            .fill(d.code_banner)
                            .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                            .child(text(crate::i18n::tr(&s.locale, "代码", "Code")).font(type_t11(500.0)).color(d.tertiary))
                            .child(spacer())
                            .child(copy_chip(s, format!("{key_base}-code-copy"), code.to_string(), crate::i18n::tr(&s.locale, "复制代码", "Copy code"))),
                    )
                    .child(code_body),
            );
            if let Some((res, is_err)) = &ti.result_full {
                let res_clean = localize_cap_suffix(&strip_ansi(res), &s.locale);
                wrap = wrap.child(code_or_output_box(
                    s,
                    &format!("{key_base}-out"),
                    crate::i18n::tr(&s.locale, "执行结果", "Output"),
                    &res_clean,
                    *is_err,
                    180.0,
                ));
            }
        }
        "skill" | "load_skill" | "invoke_skill" => {
            if let Some((res, is_err)) = &ti.result_full {
                let res_clean = localize_cap_suffix(&strip_ansi(res), &s.locale);
                wrap = wrap.child(code_or_output_box(
                    s,
                    &format!("{key_base}-skill"),
                    crate::i18n::tr(&s.locale, "说明", "Instructions"),
                    &res_clean,
                    *is_err,
                    260.0,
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
                let res_clean = localize_cap_suffix(&strip_ansi(res), &s.locale);
                wrap = wrap.child(code_or_output_box(
                    s,
                    &format!("{key_base}-res"),
                    crate::i18n::tr(&s.locale, "返回结果", "Result"),
                    &res_clean,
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
    let expand_key = if depth == 0 {
        State::row_expand_key(r)
    } else {
        fnv1a_sub_key(&ti.call_id, depth)
    };
    let expanded = s.is_tool_expanded(expand_key);
    let parsed_args = parse_json_args(&ti.args_full);
    let (sem_icon, action_label, target) = tool_presentation(
        &s.locale,
        &ti.name,
        parsed_args.as_ref(),
        &ti.args_full,
        ti.prev_todos.as_deref(),
    );
    let lower = ti.name.to_ascii_lowercase();
    let full_path = parsed_args
        .as_ref()
        .and_then(|v| arg_str(v, &["file_path", "path", "target_file", "filename"]))
        .map(str::to_string);
    let offset_line = parsed_args
        .as_ref()
        .and_then(|v| v.get("offset").or_else(|| v.get("StartLine")).and_then(Value::as_u64))
        .map(|n| n as usize);
    let is_read_tool = matches!(lower.as_str(), "read" | "read_file" | "view_file" | "read_document");
    let is_edit_or_write = matches!(
        lower.as_str(),
        "edit" | "str_replace_editor" | "str_replace" | "multi_edit" | "replace_file_content" | "patch" | "apply_patch"
            | "write" | "create_file" | "write_to_file" | "write_file"
    );
    let diff_stat = diff_counts(&lower, parsed_args.as_ref());

    let (stage_el, border_col, bg_col) = match ti.stage {
        ToolStage::Preparing | ToolStage::Running => (
            el().w(7.0).h(7.0).radius(4.0).fill(d.blue).into(),
            d.blue.alpha(0.25),
            d.blue.alpha(0.05),
        ),
        ToolStage::Done => (
            icon(&icons::CHECK, 12.0).color(d.tertiary).into(),
            if expanded { d.border_l1 } else { Color::TRANSPARENT },
            if expanded { d.layer_1 } else { Color::TRANSPARENT },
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
        .min_h(24.0)
        .px(if expanded { 10.0 } else { 6.0 })
        .py(if expanded { 5.0 } else { 2.0 })
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.hover)
        .child(stage_el)
        .child(icon(sem_icon, 13.0).color(if ti.stage == ToolStage::Error { d.error } else { d.tertiary }))
        .child(text(action_label).font(scaled_text(12.0, 500.0, 18.0, s.font_size)).color(if ti.stage == ToolStage::Error { d.error } else { d.secondary }));

    if !target.is_empty() {
        if let Some(fp) = full_path.filter(|_| is_read_tool || is_edit_or_write) {
            let line_jump = if is_read_tool { offset_line } else { None };
            hdr = hdr
                .child(
                    row()
                        .key(format!("tool-open-{expand_key}"))
                        .role("button")
                        .label(fp.clone())
                        .focusable(true)
                        .px(4.0)
                        .py(1.0)
                        .radius(4.0)
                        .hover_fill(d.active)
                        .shrink()
                        .min_w(0.0)
                        .child(text(target).font(scaled_mono(s.font_size, 11.5, 16.0)).color(d.blue).truncate().shrink().min_w(0.0))
                        .on_press(move |s: &mut State| {
                            s.open_doc_preview_at_line(&fp, line_jump);
                        }),
                )
                .child(spacer());
        } else {
            hdr = hdr.child(
                text(target)
                    .font(scaled_mono(s.font_size, 11.5, 16.0))
                    .color(d.tertiary)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            );
        }
    } else {
        hdr = hdr.child(spacer());
    }

    if let Some((add, del)) = diff_stat {
        if add > 0 {
            hdr = hdr.child(text(format!("+{add}")).font(type_t11(500.0)).color(d.file_diff_add_text));
        }
        if del > 0 {
            hdr = hdr.child(text(format!("-{del}")).font(type_t11(500.0)).color(d.file_diff_del_text));
        }
    }

    if matches!(lower.as_str(), "ask_user_question" | "user_question") {
        let q_lbl = if matches!(ti.stage, ToolStage::Preparing | ToolStage::Running) {
            crate::i18n::tr(&s.locale, "回答", "Answer")
        } else {
            crate::i18n::tr(&s.locale, "查看回答", "View answer")
        };
        hdr = hdr.child(
            row()
                .key(format!("tool-qa-{expand_key}"))
                .role("button")
                .label(q_lbl)
                .focusable(true)
                .h(20.0)
                .px(6.0)
                .radius(4.0)
                .center_y()
                .fill(d.blue_bg)
                .hover_fill(d.active)
                .child(text(q_lbl).font(type_t11(500.0)).color(d.blue))
                .on_press(move |s: &mut State| s.toggle_tool_expanded(expand_key)),
        );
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

    if expanded && s.developer_tools && !call_id_for_inspect.is_empty() {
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

    let frameless_done = ti.stage == ToolStage::Done && !expanded && ti.sub_calls.is_empty();
    let mut card = col()
        .key(format!("tool-card-{expand_key}"))
        .w_full()
        .radius(if frameless_done { 6.0 } else { 8.0 })
        .fill(bg_col)
        .border(if frameless_done { 0.0 } else { 0.8 }, border_col)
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
            let cleaned = localize_cap_suffix(&strip_ansi(res), &s.locale);
            let first = clip_single(&cleaned, 110);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_ansi_removes_csi_and_osc_keeping_utf8() {
        let s = "\x1b[32m✓\x1b[0m 编译成功 \x1b]0;title\x07\x1b[1;34mdsh-shell\x1b[0m";
        assert_eq!(strip_ansi(s), "✓ 编译成功 dsh-shell");
        let st_osc = "\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\";
        assert_eq!(strip_ansi(st_osc), "link");
    }

    #[test]
    fn compute_unified_diff_tracks_context_delete_add_and_replace() {
        let old = "a\nb\nc\nd\ne\nf";
        let new = "a\nb\nc_edit\nd\ne\ng\nh";
        let ops = compute_unified_diff(old, new);
        assert!(ops.iter().any(|(c, l)| *c == ' ' && l == "b"));
        assert!(ops.iter().any(|(c, l)| *c == '-' && l == "c"));
        assert!(ops.iter().any(|(c, l)| *c == '+' && l == "c_edit"));
        assert!(ops.iter().any(|(c, l)| *c == '-' && l == "f"));
        assert!(ops.iter().any(|(c, l)| *c == '+' && l == "g"));
        assert!(ops.iter().any(|(c, l)| *c == '+' && l == "h"));
    }
}
