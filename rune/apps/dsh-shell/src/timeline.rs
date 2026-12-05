//! Wave 3 对话时间线视图：Turn 分组、自动折叠过程节点、Markdown(Mermaid+Math)、
//! 变更文件摘要/Diff、交付物网格、单回合页脚 & 用量 Popover、TurnNavigator、消息差评弹窗。

use crate::net::Cmd;
use crate::theme::{dsw, dsw_kit, hexrgb, mono_style, scaled_text, type_t10, type_t11, type_xs13, type_xxs12};
use crate::{State, abs_time, close_all_popovers, fmt_tokens, icons, open_in_browser, open_in_app_dispatch, tools, waterfall_for};
use dsh_session::reduce::{ApprovalInfo, Row, RowKind, TurnBoundaryInfo};
use rune::tok;
use rune::{Color, Cursor, Drag, El, Phase, ScrollSpec, TextEdit, col, el, icon, row, spacer, text, text_input};
use rune_kit::syntax::Syntax;
use rune_kit::{Dialog, HoverCard, Markdown, MarkdownStyle, Placement, Popover, TableShrink};
use std::rc::Rc;

const FEEDBACK_CATEGORIES: [(&str, &str); 7] = [
    ("task-result", "任务结果"),
    ("instruction-following", "指令理解与遵循"),
    ("product-interaction", "产品功能与交互"),
    ("service-stability", "稳定性和速度"),
    ("resource-cost", "资源使用与费用"),
    ("security-privacy-permission", "安全隐私与权限"),
    ("other", "其他"),
];

pub(crate) fn md_style_for_state(s: &State, max_w: f32) -> MarkdownStyle {
    md_style_scaled_w_custom(
        s.dark,
        s.font_size,
        s.code_font_size,
        &s.text_font_family,
        &s.code_font_family,
        max_w,
    )
}

pub(crate) fn md_style_scaled_w(dark: bool, font_size: f32, max_w: f32) -> MarkdownStyle {
    md_style_scaled_w_custom(dark, font_size, 13.0, "", "", max_w)
}

fn md_style_scaled_w_custom(
    dark: bool,
    font_size: f32,
    code_font_size: f32,
    text_ff: &str,
    code_ff: &str,
    max_w: f32,
) -> MarkdownStyle {
    let d = dsw(dark);
    let kit = dsw_kit(dark);
    let code_px = code_font_size.clamp(10.0, 22.0);
    MarkdownStyle::from_kit(&kit)
        .text(d.text)
        .muted(d.secondary)
        .link(d.blue)
        .link_underline(d.blue.alpha(0.45))
        .inline_code_bg(d.inline_code)
        .code_block(d.code_bg, Color::TRANSPARENT)
        .code_block_radius(16.0)
        .body_font(crate::theme::text_style_with_family(scaled_text(14.0, 400.0, 24.0, font_size), text_ff))
        .heading_font(1, crate::theme::text_style_with_family(scaled_text(22.0, 600.0, 30.0, font_size), text_ff))
        .heading_font(2, crate::theme::text_style_with_family(scaled_text(18.0, 600.0, 26.0, font_size), text_ff))
        .heading_font(3, crate::theme::text_style_with_family(scaled_text(16.0, 600.0, 24.0, font_size), text_ff))
        .heading_font(4, crate::theme::text_style_with_family(scaled_text(14.5, 600.0, 22.0, font_size), text_ff))
        .code_block_font(crate::theme::mono_style_custom(
            code_px,
            (code_px * 1.45).round(),
            code_ff,
        ))
        .syntax(Syntax::Keyword, if dark { hexrgb(0xfaa2c1, 1.0) } else { hexrgb(0xd6336c, 1.0) })
        .syntax(Syntax::String, if dark { hexrgb(0x69db7c, 1.0) } else { hexrgb(0x2f9e44, 1.0) })
        .syntax(Syntax::Number, if dark { hexrgb(0xffa94d, 1.0) } else { hexrgb(0xe8590c, 1.0) })
        .syntax(Syntax::Attribute, if dark { hexrgb(0xffa94d, 1.0) } else { hexrgb(0xe8590c, 1.0) })
        .syntax(Syntax::Comment, if dark { hexrgb(0xadb5bd, 1.0) } else { hexrgb(0x868e96, 1.0) })
        .syntax(Syntax::Type, if dark { hexrgb(0x4dabf7, 1.0) } else { hexrgb(0x1c7ed6, 1.0) })
        .syntax(Syntax::Property, if dark { hexrgb(0x4dabf7, 1.0) } else { hexrgb(0x1c7ed6, 1.0) })
        .syntax(Syntax::Function, if dark { hexrgb(0xb197fc, 1.0) } else { hexrgb(0x6741d9, 1.0) })
        .syntax(Syntax::Punctuation, if dark { hexrgb(0xced4da, 1.0) } else { hexrgb(0x495057, 1.0) })
        .syntax(Syntax::Operator, if dark { hexrgb(0xced4da, 1.0) } else { hexrgb(0x495057, 1.0) })
        .syntax(Syntax::Variable, if dark { hexrgb(0xf9fafb, 1.0) } else { hexrgb(0x0f1115, 1.0) })
        .text_width(max_w)
        .link_icons(13.0, 3.0)
        .table_outline(None)
        .table_header_fill(Color::TRANSPARENT)
        .table_header_rule(d.border_l3)
        .table_rules(d.border_l2)
        .table_flush_left(true)
        .table_cell_padding(16.0, 10.0)
        .table_shrink(TableShrink::WidestFirst)
        .table_min_column(100.0)
        .table_full_width(true)
        .table_scroll_bar(d.border_l3, d.tertiary)
        .diagram_surface(d.layer_1, d.border_l2, d.layer_2)
}

pub(crate) fn md_style_scaled(dark: bool, font_size: f32) -> MarkdownStyle {
    md_style_scaled_w(dark, font_size, 724.0)
}

pub(crate) fn md_style(dark: bool) -> MarkdownStyle {
    md_style_scaled(dark, 14.0)
}

pub(crate) fn assistant_md(s: &State, key_id: u64, src: &str, streaming: bool) -> El {
    let eff = s.effective_content_width();
    let w = if s.center_width > 0.0 {
        (s.center_width - 64.0).clamp(320.0, eff)
    } else {
        eff
    };
    assistant_md_w(s, key_id, src, streaming, w)
}

pub(crate) fn assistant_md_w(s: &State, key_id: u64, src: &str, streaming: bool, max_w: f32) -> El {
    let dark = s.dark;
    let d = dsw(dark);
    let style = md_style_for_state(s, max_w);
    let copied_key_match = s.copied_feedback.as_ref().map(|(k, _)| k.clone());
    let wrapped_set = s.wrapped_code_blocks.clone();
    let wrapped_for_frame = wrapped_set.clone();
    let find_highlights = if s.chat_find_open {
        let q = s.chat_find_edit.text.trim();
        if q.is_empty() {
            Vec::new()
        } else {
            rune_kit::markdown::find(src, q, rune_kit::Case::Insensitive)
        }
    } else {
        Vec::new()
    };

    let wrap_off_lbl = crate::i18n::tr(&s.locale, "取消代码换行", "Disable word wrap");
    let wrap_on_lbl = crate::i18n::tr(&s.locale, "代码自动换行", "Wrap code lines");
    let unwrap_txt = crate::i18n::tr(&s.locale, "不换行", "No wrap");
    let wrap_txt = crate::i18n::tr(&s.locale, "换行", "Wrap");
    let copy_code_lbl = crate::i18n::tr(&s.locale, "复制代码块", "Copy code block");
    let copy_diff_lbl = crate::i18n::tr(&s.locale, "复制 Diff", "Copy diff");
    let copy_diag_lbl = crate::i18n::tr(&s.locale, "复制图表源码", "Copy diagram source");
    let copied_txt = crate::i18n::tr(&s.locale, "已复制", "Copied");
    let copy_txt = crate::i18n::tr(&s.locale, "复制", "Copy");
    let src_txt = crate::i18n::tr(&s.locale, "源码", "Source");

    Markdown::new(src)
        .streaming(streaming)
        .selectable(true)
        .scroll_wide(true)
        .highlights(find_highlights)
        .code_wrap(move |block_idx, _| wrapped_set.contains(&(key_id, block_idx)))
        .code_frame(move |card, c| {
            let lang = c.language.unwrap_or("code").to_string();
            let block_idx = c.index;
            let src_owned = c.source.to_string();
            let copy_key = format!("copy-code-{key_id}-{block_idx}");
            let is_copied = copied_key_match.as_deref() == Some(copy_key.as_str());
            let is_wrapped = wrapped_for_frame.contains(&(key_id, block_idx));
            let show_wrap = c.overflows() || is_wrapped;

            let mut banner = row()
                .w_full()
                .h(30.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .fill(d.code_banner)
                .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                .child(text(lang).font(type_t11(500.0)).color(d.tertiary))
                .child(spacer());

            if show_wrap {
                banner = banner.child(
                    row()
                        .key(format!("wrap-code-{key_id}-{block_idx}"))
                        .role("button")
                        .label(if is_wrapped { wrap_off_lbl } else { wrap_on_lbl })
                        .focusable(true)
                        .h(22.0)
                        .px(6.0)
                        .gap(4.0)
                        .radius(5.0)
                        .center_y()
                        .hover_fill(d.hover)
                        .child(
                            icon(if is_wrapped { &icons::NOWRAP_FILL } else { &icons::WRAP_FILL }, 11.5)
                                .color(d.tertiary),
                        )
                        .child(text(if is_wrapped { unwrap_txt } else { wrap_txt }).font(type_t11(500.0)).color(d.tertiary))
                        .on_press(move |s: &mut State| {
                            if !s.wrapped_code_blocks.remove(&(key_id, block_idx)) {
                                s.wrapped_code_blocks.insert((key_id, block_idx));
                            }
                        }),
                );
            }

            banner = banner.child(
                row()
                    .key(format!("btn-{copy_key}"))
                    .role("button")
                    .label(copy_code_lbl)
                    .focusable(true)
                    .h(22.0)
                    .px(6.0)
                    .gap(4.0)
                    .radius(5.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(
                        icon(if is_copied { &icons::CHECK } else { &icons::COPY }, 11.5)
                            .color(if is_copied { d.success } else { d.tertiary }),
                    )
                    .child(
                        text(if is_copied { copied_txt } else { copy_txt })
                            .font(type_t11(500.0))
                            .color(if is_copied { d.success } else { d.tertiary }),
                    )
                    .on_press_tx(move |s: &mut State, tx| {
                        tx.copy(src_owned.clone());
                        s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                    }),
            );

            col()
                .key(format!("code-wrap-{key_id}-{block_idx}"))
                .w_full()
                .radius(8.0)
                .fill(d.code_bg)
                .border(0.8, d.border_l2)
                .clip_rounded(8.0)
                .child(banner)
                .child(card)
                .into()
        })
        .diff_frame({
            let copied_key_match = s.copied_feedback.as_ref().map(|(k, _)| k.clone());
            move |card, df| {
                let copy_key = format!("copy-diff-{key_id}-{}", df.index);
                let is_copied = copied_key_match.as_deref() == Some(copy_key.as_str());
                let patch_owned = df.source.to_string();
                col()
                    .key(format!("diff-wrap-{key_id}-{}", df.index))
                    .w_full()
                    .radius(8.0)
                    .fill(d.code_bg)
                    .border(0.8, d.border_l2)
                    .clip_rounded(8.0)
                    .child(
                        row()
                            .w_full()
                            .h(30.0)
                            .px(10.0)
                            .center_y()
                            .fill(d.code_banner)
                            .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                            .child(text("diff").font(type_t11(500.0)).color(d.tertiary))
                            .child(spacer())
                            .child(
                                row()
                                    .key(format!("btn-{copy_key}"))
                                    .role("button")
                                    .label(copy_diff_lbl)
                                    .focusable(true)
                                    .h(22.0)
                                    .px(6.0)
                                    .gap(4.0)
                                    .radius(5.0)
                                    .center_y()
                                    .hover_fill(d.hover)
                                    .child(icon(if is_copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if is_copied { d.success } else { d.tertiary }))
                                    .child(text(if is_copied { copied_txt } else { copy_txt }).font(type_t11(500.0)).color(if is_copied { d.success } else { d.tertiary }))
                                    .on_press_tx(move |s: &mut State, tx| {
                                        tx.copy(patch_owned.clone());
                                        s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                                    }),
                            ),
                    )
                    .child(card)
                    .into()
            }
        })
        .diagram_frame({
            let copied_key_match = s.copied_feedback.as_ref().map(|(k, _)| k.clone());
            move |card, dg| {
                let copy_key = format!("copy-diagram-{key_id}-{}", dg.index);
                let is_copied = copied_key_match.as_deref() == Some(copy_key.as_str());
                let src_owned = dg.source.to_string();
                col()
                    .key(format!("diagram-wrap-{key_id}-{}", dg.index))
                    .w_full()
                    .radius(8.0)
                    .fill(d.layer_1)
                    .border(0.8, d.border_l2)
                    .clip_rounded(8.0)
                    .child(
                        row()
                            .w_full()
                            .h(28.0)
                            .px(10.0)
                            .center_y()
                            .fill(d.code_banner)
                            .border_sides([0.0, 0.0, 0.8, 0.0], d.border_l1)
                            .child(text("mermaid").font(type_t11(500.0)).color(d.tertiary))
                            .child(spacer())
                            .child(
                                row()
                                    .key(format!("btn-{copy_key}"))
                                    .role("button")
                                    .label(copy_diag_lbl)
                                    .focusable(true)
                                    .h(22.0)
                                    .px(6.0)
                                    .gap(4.0)
                                    .radius(5.0)
                                    .center_y()
                                    .hover_fill(d.hover)
                                    .child(icon(if is_copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if is_copied { d.success } else { d.tertiary }))
                                    .child(text(if is_copied { copied_txt } else { src_txt }).font(type_t11(500.0)).color(if is_copied { d.success } else { d.tertiary }))
                                    .on_press_tx(move |s: &mut State, tx| {
                                        tx.copy(src_owned.clone());
                                        s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                                    }),
                            ),
                    )
                    .child(col().w_full().px(10.0).py(8.0).child(card))
                    .into()
            }
        })
        .images({
            let md_imgs = s.md_image_cache.clone();
            move |src| md_imgs.get(src).cloned()
        })
        .image_frame(|el, frame| {
            let src_s = frame.src.to_string();
            let alt_s = frame.alt.to_string();
            el.on_press(move |s: &mut State| {
                s.open_md_image(&src_s, &alt_s);
            })
        })
        .on_link(|s: &mut State, url| {
            if let Some((local_path, line)) = parse_local_file_link(url) {
                s.open_doc_preview_at_line(&local_path, line);
            } else if s.link_opening == "sidebar" {
                s.open_browser_tab(Some(url.to_string()));
            } else {
                open_in_browser(url);
            }
        })
        .code_link(d.blue, is_likely_code_file_ref)
        .render(&style)
}

fn is_likely_code_file_ref(code: &str) -> Option<String> {
    let t = code.trim();
    if t.is_empty() || t.len() > 180 || t.contains('\n') || t.contains('\r') || t.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with('#')
        || lower.starts_with('-')
        || t.contains('?')
    {
        return None;
    }
    let (base, _) = parse_local_file_link(t)?;
    let has_sep = base.contains('/') || base.contains('\\');
    let file_name = base.replace('\\', "/").rsplit('/').next().unwrap_or(&base).to_ascii_lowercase();
    const EXTS: &[&str] = &[
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".py", ".md", ".json", ".toml", ".yaml", ".yml",
        ".css", ".scss", ".html", ".htm", ".sh", ".ps1", ".go", ".java", ".c", ".h", ".cpp", ".hpp", ".txt",
        ".sql", ".lock", ".xml", ".svg", ".png", ".jpg", ".jpeg", ".gif", ".webp",
    ];
    let has_known_ext = EXTS.iter().any(|ext| file_name.ends_with(ext));
    let known_root = matches!(file_name.as_str(), "cargo.toml" | "cargo.lock" | "agents.md" | "readme.md" | "makefile" | "dockerfile" | "package.json");
    if has_sep || has_known_ext || known_root {
        Some(t.to_string())
    } else {
        None
    }
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    if !input.contains('%') {
        return Some(input.to_string());
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            if let Ok(val) = u8::from_str_radix(hex, 16) {
                out.push(val);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

pub(crate) fn parse_local_file_link(url: &str) -> Option<(String, Option<usize>)> {
    let raw = url.trim();
    if raw.is_empty() || raw.contains('?') {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with('#')
    {
        return None;
    }
    let stripped = if let Some(rest) = raw.strip_prefix("file:///") {
        // On Windows `file:///C:/foo` -> `C:/foo`; on Unix keep leading `/` if not `X:/`.
        if rest.as_bytes().get(1) == Some(&b':') {
            rest
        } else {
            &raw[7..]
        }
    } else if let Some(rest) = raw.strip_prefix("file://") {
        rest
    } else {
        raw
    };
    let (base, line) = if let Some((b, frag)) = stripped.split_once('#') {
        let lnum = if let Some(after_l) = frag.strip_prefix('L').or_else(|| frag.strip_prefix('l')) {
            if let Some((start_s, rest_s)) = after_l.split_once('-') {
                let start = start_s.parse::<usize>().ok()?;
                let end_s = rest_s.strip_prefix('L').or_else(|| rest_s.strip_prefix('l')).unwrap_or(rest_s);
                let end = end_s.parse::<usize>().ok()?;
                if end < start {
                    return None;
                }
                Some(start)
            } else if let Some((start_s, _)) = after_l.split_once(',') {
                start_s.parse::<usize>().ok()
            } else {
                after_l.parse::<usize>().ok()
            }
        } else {
            None
        };
        (b, lnum)
    } else if let Some((b, suffix)) = stripped.rsplit_once(':')
        && !b.is_empty()
        && suffix.chars().all(|c| c.is_ascii_digit())
        && suffix.len() <= 7
    {
        (b, suffix.parse::<usize>().ok())
    } else {
        (stripped, None)
    };
    let decoded = percent_decode_utf8(base.trim())?;
    let clean = decoded.trim();
    if clean.is_empty() {
        return None;
    }
    Some((clean.to_string(), line))
}

fn format_date_time_in(epoch_ms: u64, locale: &str) -> String {
    if epoch_ms < 1_000_000_000_000 {
        return String::new();
    }
    let hm = abs_time(epoch_ms);
    let secs = (epoch_ms / 1000) as i64;
    let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(secs) else {
        return hm;
    };
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let local = utc.to_offset(offset);
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let en = crate::i18n::is_en(locale);
    if let Ok(now_utc) = time::OffsetDateTime::from_unix_timestamp(now_secs) {
        let now_local = now_utc.to_offset(offset);
        if now_local.date() == local.date() {
            return hm;
        }
        if now_local.year() == local.year() {
            return if en {
                format!("{}/{} {}", local.month() as u8, local.day(), hm)
            } else {
                format!("{}月{}日 {}", local.month() as u8, local.day(), hm)
            };
        }
    }
    if en {
        format!("{}-{:02}-{:02} {}", local.year(), local.month() as u8, local.day(), hm)
    } else {
        format!("{}年{}月{}日 {}", local.year(), local.month() as u8, local.day(), hm)
    }
}

pub(crate) fn format_exact_tokens(value: u64) -> String {
    let s = value.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.bytes().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch as char);
    }
    out.chars().rev().collect()
}

pub(crate) fn format_cache_hit_percent(cache_read: u64, prompt_tokens: u64) -> Option<String> {
    if prompt_tokens == 0 {
        return None;
    }
    if cache_read >= prompt_tokens {
        return Some("100".to_string());
    }
    let missed = prompt_tokens - cache_read;
    let rounded_units = ((cache_read as u128 * 200 + prompt_tokens as u128) / (2 * prompt_tokens as u128)) as u64;
    if rounded_units < 100 {
        return Some(rounded_units.to_string());
    }
    let mut distinguishing_places = 1usize;
    let mut scaled_double_gap = missed as u128 * 200;
    let denom_tens = (prompt_tokens / 10) as u128;
    while scaled_double_gap <= denom_tens && distinguishing_places < 8 {
        scaled_double_gap *= 10;
        distinguishing_places += 1;
    }
    let denom_ones = (prompt_tokens % 10) as u128;
    let mut rounded_loss = 5u64;
    for loss in 1..5u64 {
        let factor = (loss * 2 + 1) as u128;
        let threshold = factor * denom_tens + (factor * denom_ones) / 10;
        if scaled_double_gap <= threshold {
            rounded_loss = loss;
            break;
        }
    }
    Some(format!("99.{}{}", "9".repeat(distinguishing_places - 1), 10 - rounded_loss))
}

fn human_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn file_ext_badge(path: &str, dark: bool) -> El {
    let ext = path
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_uppercase())
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "FILE".to_string());
    let short: String = ext.chars().take(4).collect();
    let (bg, fg) = match short.as_str() {
        "MD" | "TXT" => (hexrgb(0x4176e6, if dark { 0.22 } else { 0.14 }), hexrgb(if dark { 0x7aaaff } else { 0x4176e6 }, 1.0)),
        "RS" | "TOML" | "CARGO" => (hexrgb(0xdd8629, if dark { 0.22 } else { 0.14 }), hexrgb(if dark { 0xf59e0b } else { 0xb45309 }, 1.0)),
        "JSON" | "YAML" | "YML" => (hexrgb(0x22c55e, if dark { 0.20 } else { 0.14 }), hexrgb(if dark { 0x4ade80 } else { 0x15803d }, 1.0)),
        "PDF" => (hexrgb(0xec1313, if dark { 0.22 } else { 0.14 }), hexrgb(if dark { 0xf87171 } else { 0xb91c1c }, 1.0)),
        _ => (hexrgb(0x8b5cf6, if dark { 0.22 } else { 0.14 }), hexrgb(if dark { 0xa78bfa } else { 0x6d28d9 }, 1.0)),
    };
    row()
        .w(28.0)
        .h(28.0)
        .radius(6.0)
        .center()
        .fill(bg)
        .child(text(short).font(type_t11(600.0)).color(fg))
        .into()
}

pub(crate) fn localize_reducer_text(raw: &str, locale: &str) -> String {
    let base = tools::localize_cap_suffix(raw, locale);
    if !crate::i18n::is_en(locale) {
        return base;
    }
    let trimmed = base.trim();
    if trimmed == "已结束" {
        return "Ended".to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("已完成，用时 ") {
        return format!(
            "Completed in {}",
            rest.replace(" 分 ", "m ").replace(" 秒", "s")
        );
    }
    if let Some(rest) = trimmed.strip_prefix("turn ") {
        if let Some((tno, tail)) = rest.split_once(" 已中止")
            && tail.is_empty()
        {
            return format!("Turn {tno} aborted");
        }
        if let Some((tno, err)) = rest.split_once(" 失败: ") {
            return format!("Turn {tno} failed: {err}");
        }
    }
    if let Some(err) = trimmed.strip_prefix("LLM 请求失败: ") {
        return format!("LLM request failed: {err}");
    }
    if let Some(err) = trimmed.strip_prefix("工具错误: ") {
        return format!("Tool error: {err}");
    }
    if trimmed == "未知错误" {
        return "Unknown error".to_string();
    }
    if trimmed == "文件变更" {
        return "Changed files".to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("文件变更（")
        && let Some(cnt) = rest.strip_suffix(" 个文件）")
    {
        return format!("Changed files ({cnt} files)");
    }
    if trimmed == "请求重试中" {
        return "Retrying request".to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("模型重试 #") {
        return format!("Model retry #{rest}");
    }
    if trimmed == "工作流" {
        return "Workflow".to_string();
    }
    if trimmed == "成员" {
        return "Member".to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("权限预设已切换: ") {
        return format!("Permission mode switched: {rest}");
    }
    if let Some(rest) = trimmed.strip_prefix("审批策略已切换: ") {
        return format!("Approval policy switched: {rest}");
    }
    if let Some(rest) = trimmed.strip_prefix("agent 预设已切换: ") {
        return format!("Agent preset switched: {rest}");
    }
    base
}

fn strip_trailing_image_marker(text: &str, attachments_len: usize) -> &str {
    if attachments_len == 0 {
        return text;
    }
    if let Some((head, tail)) = text.rsplit_once("\n[")
        && tail.ends_with(" 张图片]")
        && tail[..tail.len() - " 张图片]".len()].bytes().all(|b| b.is_ascii_digit())
    {
        return head;
    }
    text
}

fn extract_leading_pills(txt: &str) -> (Vec<&str>, &str) {
    let mut pills = Vec::new();
    let mut rest = txt.trim_start();
    while let Some(first) = rest.chars().next() {
        if first != '@' && first != '/' {
            break;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let tok = &rest[..end];
        let lower = tok.to_ascii_lowercase();
        if tok.len() <= 1 || lower.starts_with("http://") || lower.starts_with("https://") {
            break;
        }
        pills.push(tok);
        rest = rest[end..].trim_start();
        if pills.len() >= 6 {
            break;
        }
    }
    (pills, rest)
}

fn approval_card(s: &State, r: &Row, info: &ApprovalInfo) -> El {
    let d = dsw(s.dark);
    let wf = waterfall_for(s, info);
    let (accent, bg, status_label) = match info.outcome.as_deref() {
        Some("allowed-once") => (d.success, d.success_bg, crate::i18n::tr(&s.locale, "已允许", "Allowed").to_string()),
        Some("rejected") => (d.error, d.error_bg, crate::i18n::tr(&s.locale, "已拒绝", "Denied").to_string()),
        Some("cancelled") => (d.tertiary, d.layer_1, crate::i18n::tr(&s.locale, "已取消", "Cancelled").to_string()),
        Some("unavailable") => (d.warn, d.warn_bg, crate::i18n::tr(&s.locale, "审批通道不可用", "Approval unavailable").to_string()),
        Some(other) => (d.tertiary, d.layer_1, other.to_string()),
        None => {
            if let Some(w) = wf {
                match w.answered {
                    Some(true) => (d.blue, d.blue_bg, crate::i18n::tr(&s.locale, "已发送允许…", "Allowing…").to_string()),
                    Some(false) => (d.error, d.error_bg, crate::i18n::tr(&s.locale, "已发送拒绝…", "Denying…").to_string()),
                    None => (d.warn, d.warn_bg, crate::i18n::tr(&s.locale, "需要确认", "Needs approval").to_string()),
                }
            } else {
                (d.tertiary, d.layer_1, crate::i18n::tr(&s.locale, "等待确认（只读）", "Pending (read-only)").to_string())
            }
        }
    };
    let body_text = wf
        .map(|w| w.display.as_str())
        .filter(|t| !t.is_empty())
        .unwrap_or(&info.reason);

    let active_idx = s.active_approval_idx;
    let pending_pos = s
        .waterfalls
        .iter()
        .filter(|x| x.session_id == s.selected.as_deref().unwrap_or("") && x.answered.is_none())
        .position(|x| wf.is_some_and(|cur| cur.event_id == x.event_id));
    let is_active_pending = wf.is_some()
        && info.outcome.is_none()
        && pending_pos.is_some_and(|p| p == active_idx);

    let req_hdr = if crate::i18n::is_en(&s.locale) {
        format!("Permission · {}", info.tool_name)
    } else {
        format!("权限请求 · {}", info.tool_name)
    };
    let mut card = col()
        .key(format!("approval-card-{}", r.id))
        .w_full()
        .radius(10.0)
        .fill(bg)
        .border(
            if is_active_pending { 1.4 } else { 0.8 },
            if is_active_pending { d.blue } else { accent.alpha(0.35) },
        )
        .px(12.0)
        .py(10.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::SHIELD, 14.0).color(accent))
                .child(text(req_hdr).font(type_xs13(600.0)).color(d.text))
                .child(spacer())
                .child(
                    row()
                        .px(6.0)
                        .py(2.0)
                        .radius(5.0)
                        .fill(accent.alpha(0.14))
                        .child(text(status_label).font(type_t11(500.0)).color(accent)),
                ),
        );

    if !body_text.is_empty() {
        card = card.child(
            text(body_text)
                .font(type_xxs12(400.0))
                .color(d.secondary)
                .wrap()
                .selectable(true),
        );
    }

    if let Some(w) = wf
        && info.outcome.is_none()
        && w.answered.is_none()
    {
        card = card.child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(6.0)
                .radius(8.0)
                .center_y()
                .fill(d.warn_bg)
                .child(el().w(6.0).h(6.0).radius(3.0).fill(d.warn))
                .child(
                    text(crate::i18n::tr(&s.locale, "请在下方输入框区域确认此审批", "Confirm this request in the composer below"))
                        .font(type_t11(500.0))
                        .color(d.warn_label),
                ),
        );
    }
    if let Some(w) = wf
        && let Some(err) = &w.answer_error
    {
        let err_msg = if crate::i18n::is_en(&s.locale) {
            format!("Failed to respond: {err}")
        } else {
            format!("应答失败: {err}")
        };
        card = card.child(text(err_msg).font(type_t11(400.0)).color(d.error).wrap());
    }
    card.into()
}

#[derive(Clone)]
pub(crate) struct ParsedQaPair {
    pub(crate) question: String,
    pub(crate) answer: String,
}

pub(crate) fn parse_user_question_reply(raw: &str, locale: &str) -> Option<Vec<ParsedQaPair>> {
    let v = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let answers = v.get("answers")?.as_array()?;
    let mut q_map = std::collections::HashMap::<String, String>::new();
    let mut q_list = Vec::<String>::new();
    let en = crate::i18n::is_en(locale);
    if let Some(qs) = v.get("questions").and_then(|x| x.as_array()) {
        for q in qs {
            let id = q.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let title = q
                .get("question")
                .or_else(|| q.get("header"))
                .and_then(|x| x.as_str())
                .unwrap_or(&id)
                .to_string();
            if !id.is_empty() {
                q_map.insert(id, title.clone());
            }
            q_list.push(title);
        }
    }
    let mut out = Vec::with_capacity(answers.len());
    for (idx, a) in answers.iter().enumerate() {
        let id = a.get("id").and_then(|x| x.as_str()).unwrap_or("");
        let question = if let Some(q_title) = q_map.get(id) {
            q_title.clone()
        } else if let Some(q_title) = q_list.get(idx) {
            q_title.clone()
        } else if !id.is_empty() {
            id.to_string()
        } else if en {
            format!("Question {}", idx + 1)
        } else {
            format!("问题 {}", idx + 1)
        };
        let mut parts: Vec<String> = a
            .get("selected")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|s| s.as_str().map(|s| State::parse_recommended_label(s).0.to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if let Some(custom) = a.get("custom").and_then(|x| x.as_str()).map(str::trim)
            && !custom.is_empty()
        {
            parts.push(custom.to_string());
        }
        let answer = if parts.is_empty() {
            if en { "Skipped".to_string() } else { "已跳过".to_string() }
        } else {
            parts.join(if en { ", " } else { "、" })
        };
        out.push(ParsedQaPair { question, answer });
    }
    Some(out)
}

fn render_attachment_strip(
    s: &State,
    row_id: u64,
    attachments: &[dsh_session::reduce::UserAttachment],
    align_end: bool,
) -> Option<El> {
    if attachments.is_empty() {
        return None;
    }
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let sid = s.selected.as_deref().unwrap_or("");
    let mut chips = row().gap(6.0).flex_wrap();
    if align_end {
        chips = chips.justify_end();
    }
    for (att_idx, att) in attachments.iter().enumerate() {
        let att_key = att
            .attachment_id
            .as_deref()
            .filter(|aid| !aid.is_empty() && !sid.is_empty())
            .map(|aid| format!("{sid}:{aid}"));
        if att.kind == "image"
            && let Some(ref key) = att_key
            && let Some((px, (iw, ih), _)) = s.attachment_pixels.get(key)
        {
            let fw = (*iw).max(1) as f32;
            let fh = (*ih).max(1) as f32;
            let scale = (160.0 / fw).min(120.0 / fh).min(1.0);
            let tw = (fw * scale).max(36.0);
            let th = (fh * scale).max(36.0);
            let k_open = key.clone();
            let n_open = if att.name.is_empty() {
                if en { "Image attachment".to_string() } else { "图片附件".to_string() }
            } else {
                att.name.clone()
            };
            chips = chips.child(
                row()
                    .key(format!("att-img-{row_id}-{att_idx}"))
                    .role("button")
                    .label(if en {
                        format!("Preview image: {n_open}")
                    } else {
                        format!("预览图片：{n_open}")
                    })
                    .focusable(true)
                    .radius(8.0)
                    .border(0.8, d.border_l2)
                    .hover_fill(d.hover)
                    .child(el().size(tw, th).radius(8.0).clip_rounded(8.0).pixels(px))
                    .on_press(move |s: &mut State| {
                        s.lightbox_attachment = Some((k_open.clone(), n_open.clone()));
                    }),
            );
            continue;
        }
        let sz = human_bytes(att.size);
        let disp_name = if att.name.is_empty() {
            if att.kind == "image" {
                crate::i18n::tr(&s.locale, "图片", "Image")
            } else {
                crate::i18n::tr(&s.locale, "附件", "Attachment")
            }
        } else {
            att.name.as_str()
        };
        chips = chips.child(
            row()
                .w(220.0)
                .h(56.0)
                .px(10.0)
                .gap(10.0)
                .radius(10.0)
                .center_y()
                .fill(d.layer_1)
                .border(0.8, d.border_l2)
                .child(file_ext_badge(disp_name, s.dark))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(disp_name).font(type_xxs12(500.0)).color(d.text).truncate())
                        .child(if sz.is_empty() { el() } else { text(sz).font(type_t11(400.0)).color(d.tertiary).into() }),
                ),
        );
    }
    let eff_w = s.effective_content_width();
    let bubble_max = (eff_w * 0.702).min(s.center_column_width() * 0.82);
    if align_end {
        Some(row().w_full().max_w(bubble_max).justify_end().child(chips).into())
    } else {
        Some(row().w_full().pt(4.0).child(chips).into())
    }
}

fn user_bubble(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let is_reply = r.source_kind == "user-question-reply";
    let parsed_reply = if is_reply {
        parse_user_question_reply(&r.text, &s.locale)
    } else {
        None
    };
    let copy_key = format!("copy-user-{}", r.id);
    let copied = s.copied_feedback.as_ref().is_some_and(|(k, _)| *k == copy_key);
    let display_text = strip_trailing_image_marker(&r.text, r.attachments.len());
    let body_copy = if let Some(pairs) = &parsed_reply {
        pairs
            .iter()
            .map(|p| format!("Q: {}\nA: {}", p.question, p.answer))
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        display_text.to_string()
    };
    let ts = r.time.map(|t| format_date_time_in(t, &s.locale)).unwrap_or_default();

    let bubble_max = (s.effective_content_width() * 0.702).min(s.center_column_width() * 0.82);
    let mut bubble = col()
        .key(format!("user-bubble-{}", r.id))
        .max_w(bubble_max)
        .radius(14.0)
        .fill(d.bubble)
        .px(16.0)
        .py(10.0)
        .gap(6.0);

    let att_strip = render_attachment_strip(s, r.id, &r.attachments, true);

    if let Some(pairs) = parsed_reply {
        let rid = r.id;
        let expanded = s.expanded_replies.contains(&rid);
        let summary_txt = pairs
            .iter()
            .map(|p| p.answer.as_str())
            .collect::<Vec<_>>()
            .join(if en { ", " } else { "、" });
        let hdr = row()
            .key(format!("reply-toggle-{rid}"))
            .role("button")
            .label(if expanded {
                if en { "Collapse details" } else { "收起详情" }
            } else if en {
                "Expand answers"
            } else {
                "展开回答详情"
            })
            .focusable(true)
            .w_full()
            .gap(6.0)
            .center_y()
            .hover_fill(d.hover)
            .radius(6.0)
            .py(2.0)
            .child(icon(&icons::QUESTION, 13.0).color(d.blue))
            .child(
                text(if en { "Answered pending question" } else { "回答先前等待中的问题" })
                    .font(type_t11(500.0))
                    .color(d.blue),
            )
            .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 12.0).color(d.tertiary))
            .on_press(move |s: &mut State| {
                if !s.expanded_replies.remove(&rid) {
                    s.expanded_replies.insert(rid);
                }
            });
        bubble = bubble.child(hdr);
        if !expanded {
            if !summary_txt.is_empty() {
                bubble = bubble.child(
                    text(summary_txt)
                        .font(scaled_text(13.0, 400.0, 19.0, s.font_size))
                        .color(d.secondary)
                        .truncate(),
                );
            }
        } else {
            let mut qa_list = col().w_full().gap(6.0);
            for p in &pairs {
                qa_list = qa_list.child(
                    col()
                        .w_full()
                        .px(10.0)
                        .py(6.0)
                        .gap(2.0)
                        .radius(8.0)
                        .fill(d.layer_1)
                        .border(0.5, d.border_l1)
                        .child(text(p.question.clone()).font(scaled_text(12.0, 400.0, 18.0, s.font_size)).color(d.secondary).wrap())
                        .child(text(p.answer.clone()).font(scaled_text(13.0, 500.0, 20.0, s.font_size)).color(d.text).wrap().selectable(true)),
                );
            }
            bubble = bubble.child(qa_list);
        }
    } else {
        let (pills, remainder) = extract_leading_pills(display_text);
        if !pills.is_empty() {
            let mut pill_row = row().gap(5.0).flex_wrap().center_y();
            for p in pills {
                let is_cmd = p.starts_with('/');
                pill_row = pill_row.child(
                    row()
                        .px(6.0)
                        .py(2.0)
                        .radius(5.0)
                        .fill(if is_cmd { d.blue_bg } else { d.layer_2 })
                        .child(text(p).font(type_xxs12(500.0)).color(if is_cmd { d.blue } else { d.text })),
                );
            }
            bubble = bubble.child(pill_row);
        }
        if !remainder.is_empty() {
            bubble = bubble.child(
                text(remainder)
                    .font(scaled_text(14.0, 400.0, 22.0, s.font_size))
                    .color(d.text)
                    .wrap()
                    .selectable(true),
            );
        }
    }

    let meta = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(spacer())
        .child(if ts.is_empty() {
            el()
        } else {
            text(ts).font(type_t11(400.0)).color(d.caption).into()
        })
        .child(
            row()
                .key(copy_key.clone())
                .role("button")
                .label(if en { "Copy message" } else { "复制用户消息" })
                .focusable(true)
                .h(20.0)
                .px(5.0)
                .gap(3.0)
                .radius(5.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 11.5).color(if copied { d.success } else { d.tertiary }))
                .on_press_tx(move |s: &mut State, tx| {
                    tx.copy(body_copy.clone());
                    s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                }),
        );

    let mut root_col = col().w_full().items_end().gap(6.0);
    if let Some(att_el) = att_strip {
        root_col = root_col.child(att_el);
    }
    if is_reply || !display_text.trim().is_empty() {
        root_col = root_col.child(bubble);
    }
    root_col.child(meta).into()
}

fn trigger_node(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let rid = r.id;
    let exp_key = State::row_expand_key(r);
    let expanded = s.is_tool_expanded(exp_key);
    let badge = match r.source_kind.as_str() {
        "agent-message" => crate::i18n::tr(&s.locale, "收到任务消息", "Task message received"),
        "team-message" | "team" => crate::i18n::tr(&s.locale, "收到团队消息", "Team message received"),
        "subagent-settled" | "subagent" => crate::i18n::tr(&s.locale, "子任务状态更新", "Subtask status updated"),
        "tool-jobs" | "job" => crate::i18n::tr(&s.locale, "后台任务状态更新", "Background task updated"),
        "cordis-host-runner" | "plugin" => crate::i18n::tr(&s.locale, "插件状态更新", "Plugin status updated"),
        "webhook" => crate::i18n::tr(&s.locale, "收到外部事件", "External event received"),
        "github" => crate::i18n::tr(&s.locale, "收到 GitHub 事件", "GitHub event received"),
        "schedule" => crate::i18n::tr(&s.locale, "自动化任务", "Automation task"),
        "goal" => crate::i18n::tr(&s.locale, "继续目标", "Continuing goal"),
        "request" => crate::i18n::tr(&s.locale, "请求执行", "Execution requested"),
        other if !other.is_empty() => other,
        _ => crate::i18n::tr(&s.locale, "系统触发", "Trigger"),
    };
    let ts = r.time.map(|t| format_date_time_in(t, &s.locale)).unwrap_or_default();
    let preview = r.text.lines().next().unwrap_or("").trim().to_string();

    let mut hdr = row()
        .key(format!("trigger-hdr-{rid}"))
        .role("button")
        .label(format!("{badge} {preview}"))
        .focusable(true)
        .w_full()
        .px(10.0)
        .py(6.0)
        .gap(8.0)
        .center_y()
        .hover_fill(d.hover)
        .child(icon(&icons::CLOCK, 13.0).color(d.blue))
        .child(
            row()
                .px(6.0)
                .py(1.0)
                .radius(4.0)
                .fill(d.blue_bg)
                .child(text(badge).font(type_t11(500.0)).color(d.blue)),
        )
        .child(
            text(preview)
                .font(type_xxs12(400.0))
                .color(d.secondary)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        );
    if !ts.is_empty() {
        hdr = hdr.child(text(ts).font(type_t11(400.0)).color(d.caption));
    }
    hdr = hdr
        .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.5).color(d.tertiary))
        .on_press(move |s: &mut State| {
            s.toggle_tool_expanded(exp_key);
        });

    let mut card = col()
        .key(format!("trigger-row-{rid}"))
        .w_full()
        .radius(8.0)
        .fill(d.layer_1)
        .border(0.8, d.border_l1)
        .child(hdr);

    if expanded {
        let mut body = col().w_full().px(12.0).pb(8.0).gap(6.0).child(
            text(if en {
                "This notification triggered this response."
            } else {
                "这条通知触发了本轮回复。"
            })
            .font(type_t11(400.0))
            .color(d.tertiary),
        );
        if !r.text.trim().is_empty() {
            body = body.child(
                col()
                    .w_full()
                    .max_h(180.0)
                    .px(10.0)
                    .py(8.0)
                    .radius(6.0)
                    .fill(d.code_bg)
                    .border(0.6, d.border_l1)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(text(r.text.clone()).font(type_xxs12(400.0)).color(d.secondary).wrap().selectable(true)),
            );
        }
        card = card.child(body);
    }
    card.into()
}

fn strip_md_preview_markers(line: &str) -> String {
    let trimmed = line.trim().trim_start_matches(['#', '>', '-', '*', ' ']).trim();
    trimmed.replace("**", "").replace("__", "")
}

fn latest_completed_paragraph_first_line(raw: &str, streaming: bool) -> String {
    let normalized = raw.replace("\r\n", "\n");
    if streaming {
        let mut blocks = normalized.split("\n\n").filter(|b| !b.trim().is_empty()).collect::<Vec<_>>();
        if blocks.len() > 1 {
            blocks.pop();
            if let Some(last_done) = blocks.last() {
                if let Some(ln) = last_done.lines().find(|l| !l.trim().is_empty()) {
                    return strip_md_preview_markers(ln);
                }
            }
        }
    }
    normalized
        .lines()
        .find(|l| !l.trim().is_empty())
        .map(strip_md_preview_markers)
        .unwrap_or_default()
}

fn reasoning_row(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let rid = r.id;
    let exp_key = State::row_expand_key(r);
    let expanded = s.is_tool_expanded(exp_key);
    let policy = transcript_policy(&s.transcript_view);
    let is_streaming = r.streaming || s.timeline.working.is_some();
    let preview = latest_completed_paragraph_first_line(&r.text, is_streaming);
    let show_preview = !expanded && !preview.is_empty() && (is_streaming || policy.settled_reasoning_preview);
    let reason_aria = crate::i18n::tr(&s.locale, "思考过程", "Thinking");

    let mut hdr = row()
        .key(format!("reasoning-hdr-{rid}"))
        .role("button")
        .label(reason_aria)
        .focusable(true)
        .h(24.0)
        .px(6.0)
        .gap(5.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.hover)
        .child(icon(&icons::THINK, 12.0).color(d.tertiary))
        .child(text(reason_aria).font(scaled_text(12.0, 500.0, 18.0, s.font_size)).color(d.tertiary))
        .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.0).color(d.tertiary));
    if show_preview {
        hdr = hdr.child(text(preview).font(type_t11(400.0)).color(d.caption).truncate().grow(1.0).min_w(0.0));
    }
    let hdr = hdr.on_press(move |s: &mut State| {
        s.toggle_tool_expanded(exp_key);
    });

    let mut box_el = col().key(format!("reasoning-{rid}")).w_full().child(hdr);
    if expanded {
        box_el = box_el.child(
            col()
                .w_full()
                .ml(10.0)
                .pl(10.0)
                .py(4.0)
                .border_sides([0.0, 0.0, 0.0, 1.5], d.border_l2)
                .child(assistant_md(s, rid ^ 0x5245_4153_0000_0000, &r.text, r.streaming)),
        );
    }
    box_el.into()
}

fn compaction_item(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let rid = r.id;
    let exp_key = State::row_expand_key(r);
    let expanded = s.is_tool_expanded(exp_key);
    let cmp = r.compaction.as_ref();
    let en = crate::i18n::is_en(&s.locale);
    let title = if cmp.is_some_and(|c| c.active) {
        crate::i18n::tr(&s.locale, "正在压缩…", "Compacting…")
    } else {
        crate::i18n::tr(&s.locale, "上下文已压缩", "Context compacted")
    };
    let label = if let Some(c) = cmp {
        if c.shadowed_items > 0 {
            if en {
                format!("Compacted {} items (~{} tokens)", c.shadowed_items, fmt_tokens(c.shadowed_tokens))
            } else {
                format!("已压缩 {} 条历史记录（约 {} tokens）", c.shadowed_items, fmt_tokens(c.shadowed_tokens))
            }
        } else if en {
            format!("~{} tokens summarized", fmt_tokens(c.shadowed_tokens))
        } else {
            format!("约 {} tokens 已压缩为摘要", fmt_tokens(c.shadowed_tokens))
        }
    } else {
        localize_reducer_text(&r.text, &s.locale)
    };

    let hdr = row()
        .key(format!("compact-hdr-{rid}"))
        .role("button")
        .label(format!("{title} · {label}"))
        .focusable(true)
        .w_full()
        .px(8.0)
        .py(5.0)
        .gap(7.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.hover)
        .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::COMPACT }, 12.5).color(d.tertiary))
        .child(text(title).font(type_t11(500.0)).color(d.secondary))
        .child(text(label).font(type_t11(400.0)).color(d.tertiary).truncate().grow(1.0).min_w(0.0))
        .child(text(if expanded { "" } else { crate::i18n::tr(&s.locale, "点击查看压缩摘要", "View summary") }).font(type_t11(400.0)).color(d.caption))
        .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.0).color(d.tertiary))
        .on_press(move |s: &mut State| {
            s.toggle_tool_expanded(exp_key);
        });

    let mut out = col().key(format!("compact-{rid}")).w_full().py(2.0).gap(4.0).child(hdr);
    if expanded {
        let summary_txt = cmp
            .map(|c| c.summary.trim())
            .filter(|s0| !s0.is_empty())
            .unwrap_or(crate::i18n::tr(&s.locale, "压缩摘要不可用", "Compaction summary unavailable"));
        out = out.child(
            col()
                .w_full()
                .ml(10.0)
                .radius(8.0)
                .fill(d.layer_1)
                .border(0.8, d.border_l1)
                .px(12.0)
                .py(8.0)
                .child(assistant_md(s, rid ^ 0x434f_4d50_0000_0000, summary_txt, false)),
        );
    }
    out.into()
}

fn friendly_retry_error(raw: &str, locale: &str) -> String {
    let upper = raw.to_ascii_uppercase();
    let en = crate::i18n::is_en(locale);
    if upper.contains("ACCOUNT_SIGNED_OUT") {
        return if en { "Signed out — sign in to continue" } else { "账号已退出登录，请重新登录" }.to_string();
    }
    if upper.contains("ACCOUNT_SIGN_IN_REQUIRED") {
        return if en { "Sign in required" } else { "需要登录账号" }.to_string();
    }
    if upper.contains("AUTH") || upper.contains("401") || upper.contains("UNAUTHORIZED") {
        return if en { "Authentication failed — check credentials" } else { "认证失败，请检查登录状态或密钥" }.to_string();
    }
    if upper.contains("QUOTA") || upper.contains("429") || upper.contains("RATE_LIMIT") {
        return if en { "Rate limit or quota exceeded" } else { "请求过于频繁或额度不足" }.to_string();
    }
    localize_reducer_text(raw, locale)
}

fn retry_item(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let rid = r.id;
    let expanded = s.expanded_replies.contains(&rid);
    let (label, detail_opt) = if let Some(ri) = &r.retry {
        let max_s = ri
            .max_attempts
            .map(|m| format!("/{m}"))
            .unwrap_or_else(|| "/∞".to_string());
        let delay = if ri.delay_ms >= 1000 {
            if en {
                format!(" · wait {:.1}s", ri.delay_ms as f64 / 1000.0)
            } else {
                format!(" · 等待 {:.1}s", ri.delay_ms as f64 / 1000.0)
            }
        } else if ri.delay_ms > 0 {
            if en {
                format!(" · wait {}ms", ri.delay_ms)
            } else {
                format!(" · 等待 {}ms", ri.delay_ms)
            }
        } else {
            String::new()
        };
        let mapped = friendly_retry_error(&ri.error, &s.locale);
        let title = if en {
            format!("Model retry #{}{}{} — {}", ri.attempt, max_s, delay, mapped)
        } else {
            format!("模型请求重试 #{}{}{} — {}", ri.attempt, max_s, delay, mapped)
        };
        let detail = if ri.error.trim().is_empty() { None } else { Some(ri.error.clone()) };
        (title, detail)
    } else {
        (localize_reducer_text(&r.text, &s.locale), None)
    };
    let mut card = col()
        .key(format!("retry-{rid}"))
        .w_full()
        .radius(8.0)
        .fill(d.warn_bg)
        .border(0.8, d.warn.alpha(0.30))
        .child(
            row()
                .key(format!("retry-hdr-{rid}"))
                .role("button")
                .label(label.clone())
                .focusable(true)
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(7.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(&icons::REFRESH, 13.0).color(d.warn_label))
                .child(text(label).font(type_xxs12(400.0)).color(d.warn_label).truncate().grow(1.0).min_w(0.0))
                .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.0).color(d.warn_label))
                .on_press(move |s: &mut State| {
                    if !s.expanded_replies.remove(&rid) {
                        s.expanded_replies.insert(rid);
                    }
                }),
        );
    if expanded
        && let Some(raw_err) = detail_opt
    {
        card = card.child(
            text(raw_err)
                .font(type_t11(400.0))
                .color(d.secondary)
                .px(10.0)
                .pb(8.0)
                .wrap()
                .selectable(true),
        );
    }
    card.into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TranscriptPolicy {
    pub(crate) fold_completed_turns: bool,
    pub(crate) step_grouping: &'static str,
    pub(crate) live_process_detail: bool,
    pub(crate) settled_reasoning_preview: bool,
}

pub(crate) fn transcript_policy(mode: &str) -> TranscriptPolicy {
    match mode {
        "compact" => TranscriptPolicy {
            fold_completed_turns: true,
            step_grouping: "collapsed",
            live_process_detail: false,
            settled_reasoning_preview: false,
        },
        "detailed" | "normal" | "expanded" => TranscriptPolicy {
            fold_completed_turns: true,
            step_grouping: "history",
            live_process_detail: true,
            settled_reasoning_preview: true,
        },
        "verbose" => TranscriptPolicy {
            fold_completed_turns: false,
            step_grouping: "none",
            live_process_detail: false,
            settled_reasoning_preview: true,
        },
        _ => TranscriptPolicy {
            fold_completed_turns: true,
            step_grouping: "collapsed",
            live_process_detail: true,
            settled_reasoning_preview: true,
        },
    }
}

fn workflow_status_label<'a>(status: &str, en: bool) -> &'a str {
    match status {
        "running" => if en { "Running" } else { "运行中" },
        "completed" | "done" => if en { "Completed" } else { "已完成" },
        "failed" | "error" => if en { "Failed" } else { "失败" },
        "cancelled" | "aborted" => if en { "Cancelled" } else { "已取消" },
        "interrupted" => if en { "Interrupted" } else { "已中断" },
        _ => if en { "Completed" } else { "已完成" },
    }
}

fn workflow_panel(s: &State, r: &Row) -> El {
    let d = dsw(s.dark);
    let Some(wf) = &r.workflow else {
        return el();
    };
    let en = crate::i18n::is_en(&s.locale);
    let rid = r.id;
    let is_clean_done = matches!(wf.status.as_str(), "completed" | "done");
    let run_expanded = if is_clean_done {
        s.expanded_replies.contains(&rid)
    } else {
        !s.collapsed_chat_turns.contains(&rid)
    };
    let (st_label, st_col) = match wf.status.as_str() {
        "running" => (workflow_status_label("running", en), d.blue),
        "error" | "failed" => (workflow_status_label("failed", en), d.error),
        "aborted" | "cancelled" => (workflow_status_label("cancelled", en), d.warn_label),
        "interrupted" => (workflow_status_label("interrupted", en), d.warn_label),
        _ => (workflow_status_label("completed", en), d.success),
    };
    let wf_name = localize_reducer_text(&wf.name, &s.locale);
    let run_hdr = row()
        .key(format!("workflow-hdr-{rid}"))
        .role("button")
        .label(format!("{wf_name} · {st_label}"))
        .focusable(true)
        .w_full()
        .gap(8.0)
        .center_y()
        .hover_fill(d.hover)
        .radius(6.0)
        .px(4.0)
        .py(2.0)
        .child(icon(if run_expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 12.0).color(d.tertiary))
        .child(icon(&icons::AGENT_PRESET, 14.0).color(st_col))
        .child(
            text(if en {
                format!("Workflow · {wf_name}")
            } else {
                format!("工作流 · {wf_name}")
            })
            .font(scaled_text(13.0, 600.0, 18.0, s.font_size))
            .color(d.text),
        )
        .child(spacer())
        .child(
            text(if en {
                format!("{} members", wf.members.len())
            } else {
                format!("{} 个成员", wf.members.len())
            })
            .font(type_t11(400.0))
            .color(d.caption),
        )
        .child(
            row()
                .px(6.0)
                .py(2.0)
                .radius(5.0)
                .fill(st_col.alpha(0.14))
                .child(text(st_label).font(type_t11(500.0)).color(st_col)),
        )
        .on_press(move |s: &mut State| {
            if is_clean_done {
                if !s.expanded_replies.remove(&rid) {
                    s.expanded_replies.insert(rid);
                }
            } else if !s.collapsed_chat_turns.remove(&rid) {
                s.collapsed_chat_turns.insert(rid);
            }
        });

    let mut card = col()
        .key(format!("workflow-{rid}"))
        .w_full()
        .radius(10.0)
        .fill(d.layer_1)
        .border(0.8, d.border_l2)
        .px(10.0)
        .py(8.0)
        .gap(6.0)
        .child(run_hdr);

    if !run_expanded {
        return card.into();
    }

    // Group members by phase preserving first-seen phase order.
    let mut phases: Vec<(String, Vec<&dsh_session::reduce::WorkflowMember>)> = Vec::new();
    for m in &wf.members {
        let pname = m.phase.clone().unwrap_or_default();
        if let Some((_, group)) = phases.iter_mut().find(|(p, _)| *p == pname) {
            group.push(m);
        } else {
            phases.push((pname, vec![m]));
        }
    }
    let show_phase_headers = phases.len() > 1 || phases.first().is_some_and(|(p, _)| !p.is_empty());
    for (p_idx, (pname, members)) in phases.into_iter().enumerate() {
        let phase_has_header = show_phase_headers && !pname.is_empty();
        let phase_open = if !phase_has_header {
            true
        } else {
            let clean_phase = members.iter().all(|m| matches!(m.status.as_str(), "completed" | "done"));
            let toggled = s.expanded_workflow_phases.contains(&(rid, pname.clone()));
            if clean_phase { toggled } else { !toggled }
        };
        if phase_has_header {
            let n_run = members.iter().filter(|m| m.status == "running").count();
            let n_done = members.iter().filter(|m| matches!(m.status.as_str(), "completed" | "done")).count();
            let n_fail = members.iter().filter(|m| matches!(m.status.as_str(), "failed" | "error" | "cancelled" | "interrupted")).count();
            let mut sum_parts = Vec::new();
            if n_run > 0 {
                sum_parts.push(if en { format!("Running {n_run}") } else { format!("运行中 {n_run}") });
            }
            if n_done > 0 {
                sum_parts.push(if en { format!("Completed {n_done}") } else { format!("已完成 {n_done}") });
            }
            if n_fail > 0 {
                sum_parts.push(if en { format!("Failed {n_fail}") } else { format!("异常 {n_fail}") });
            }
            let summary_s = sum_parts.join(" · ");
            let pkey = pname.clone();
            card = card.child(
                row()
                    .key(format!("wf-phase-{rid}-{p_idx}"))
                    .role("button")
                    .label(format!("{pname} {summary_s}"))
                    .focusable(true)
                    .w_full()
                    .px(6.0)
                    .py(3.0)
                    .gap(6.0)
                    .radius(5.0)
                    .center_y()
                    .hover_fill(d.hover)
                    .child(icon(if phase_open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.0).color(d.tertiary))
                    .child(
                        row()
                            .px(6.0)
                            .py(1.0)
                            .radius(4.0)
                            .fill(d.layer_2)
                            .child(text(pname).font(type_t11(500.0)).color(d.tertiary)),
                    )
                    .child(text(summary_s).font(type_t11(400.0)).color(d.caption))
                    .child(spacer())
                    .on_press(move |s: &mut State| {
                        let k = (rid, pkey.clone());
                        if !s.expanded_workflow_phases.remove(&k) {
                            s.expanded_workflow_phases.insert(k);
                        }
                    }),
            );
        }
        if !phase_open {
            continue;
        }
        for m in members {
            let (mc, mg) = match m.status.as_str() {
                "running" => (d.blue, "◉"),
                "error" | "failed" => (d.error, "✗"),
                "cancelled" | "aborted" | "interrupted" => (d.warn_label, "!"),
                _ => (d.success, "✓"),
            };
            let m_label = localize_reducer_text(&m.label, &s.locale);
            let m_st = workflow_status_label(&m.status, en);
            let mut mrow = row()
                .w_full()
                .gap(7.0)
                .px(8.0)
                .py(2.0)
                .radius(5.0)
                .center_y()
                .child(text(mg).font(type_t11(600.0)).color(mc).w(12.0))
                .child(
                    text(m_label.clone())
                        .font(scaled_text(12.0, 400.0, 18.0, s.font_size))
                        .color(d.secondary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(text(m_st).font(type_t11(400.0)).color(mc));
            if !m.child_id.is_empty() {
                let cid = m.child_id.clone();
                let clbl = m_label;
                mrow = mrow
                    .role("button")
                    .label(if en {
                        format!("Inspect subagent {clbl}")
                    } else {
                        format!("查看子智能体 {clbl}")
                    })
                    .focusable(true)
                    .hover_fill(d.hover)
                    .child(icon(&icons::RIGHT_UP, 11.0).color(d.blue))
                    .on_press(move |s: &mut State| {
                        s.open_subagent_tab(cid.clone(), clbl.clone(), "one-shot".to_string());
                    });
            }
            card = card.child(mrow);
        }
    }
    card.into()
}

fn render_process_item(s: &State, r: &Row, streaming: bool) -> El {
    let d = dsw(s.dark);
    if r.kind == RowKind::Reasoning {
        return reasoning_row(s, r);
    }
    if r.kind == RowKind::Retry {
        return retry_item(s, r);
    }
    if r.kind == RowKind::WorkflowRun {
        return workflow_panel(s, r);
    }
    if let Some(ti) = &r.tool {
        return tools::render_tool_row(s, r, ti, 0);
    }
    if r.kind == RowKind::Assistant {
        let mut msg_col = col()
            .key(format!("proc-asst-{}", r.id))
            .w_full()
            .pl(10.0)
            .gap(6.0)
            .border_sides([0.0, 0.0, 0.0, 1.5], d.border_l2);
        if !r.text.is_empty() {
            msg_col = msg_col.child(assistant_md(s, r.id, &r.text, streaming));
        }
        if let Some(strip) = render_attachment_strip(s, r.id, &r.attachments, false) {
            msg_col = msg_col.child(strip);
        }
        return msg_col.into();
    }
    if r.kind == RowKind::Approval {
        if let Some(info) = &r.approval {
            return approval_card(s, r, info);
        }
    }
    if r.kind == RowKind::Error {
        return row()
            .key(format!("proc-err-{}", r.id))
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(6.0)
            .radius(8.0)
            .fill(d.error_bg)
            .border(0.8, d.error.alpha(0.30))
            .child(icon(&icons::CLOSE_CIRCLE_FILL, 13.0).color(d.error))
            .child(text(localize_reducer_text(&r.text, &s.locale)).font(type_xxs12(400.0)).color(d.error).wrap().selectable(true).grow(1.0).min_w(0.0))
            .into();
    }
    text(localize_reducer_text(&r.text, &s.locale)).font(type_xxs12(400.0)).color(d.tertiary).wrap().into()
}

fn resolve_deliverable_path(s: &State, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let p = std::path::Path::new(trimmed);
    if p.is_absolute() {
        return trimmed.to_string();
    }
    let cwd = s.current_cwd();
    if cwd.is_empty() {
        trimmed.to_string()
    } else {
        std::path::Path::new(&cwd)
            .join(trimmed)
            .to_string_lossy()
            .into_owned()
    }
}

/// 官方 `classifyFileType` 里交付物卡片会画到的那几类。
pub(crate) fn presented_file_kind(path: &str) -> &'static str {
    let name = path
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "md" | "mdx" | "markdown" => "markdown",
        "csv" | "tsv" | "xls" | "xlsx" | "xlsm" | "xlsb" | "xlt" | "xltx" | "xltm" | "ods" | "ots"
        | "fods" | "numbers" => "excel",
        "doc" | "docx" | "rtf" | "odt" | "pages" => "word",
        "pdf" => "pdf",
        "ppt" | "pptx" | "key" => "ppt",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "avif" | "bmp" | "ico" | "tif" | "tiff"
        | "heic" | "heif" => "image",
        "rs" | "py" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "go" | "java" | "kt" | "c" | "h"
        | "cpp" | "cc" | "cs" | "rb" | "php" | "swift" | "json" | "yml" | "yaml" | "toml" | "css"
        | "scss" | "sass" | "less" | "vue" | "svelte" | "sh" | "bash" | "ps1" | "sql" | "html"
        | "htm" | "bat" | "cmd" => "code",
        _ => {
            if matches!(name.as_str(), "readme" | "changelog" | "contributing") {
                "markdown"
            } else {
                "other"
            }
        }
    }
}

/// 官方 `cardDescription`：去掉末尾的（说明）或 (note)，空了才退回扩展名。
pub(crate) fn presented_file_description(description: &str, path: &str) -> String {
    let stripped = strip_trailing_note(description.trim());
    if !stripped.is_empty() {
        return stripped.to_string();
    }
    let kind_ext = path
        .rsplit(['/', '\\'])
        .next()
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e)
        .filter(|e| !e.is_empty());
    kind_ext.map(|e| e.to_ascii_uppercase()).unwrap_or_else(|| "FILE".to_string())
}

fn strip_trailing_note(value: &str) -> &str {
    let t = value.trim_end();
    if let Some(rest) = t.strip_suffix('）')
        && let Some(i) = rest.rfind('（')
    {
        let inner = &rest[i + '（'.len_utf8()..];
        if !inner.contains('（') && !inner.contains('）') {
            return rest[..i].trim_end();
        }
    }
    if let Some(rest) = t.strip_suffix(')')
        && let Some(i) = rest.rfind('(')
    {
        let inner = &rest[i + 1..];
        if !inner.contains('(') && !inner.contains(')') {
            return rest[..i].trim_end();
        }
    }
    t.trim()
}

fn deliverable_file_icon_tile(s: &State, path: &str) -> El {
    let d = dsw(s.dark);
    row()
        .w(40.0)
        .h(40.0)
        .radius(10.0)
        .shrink()
        .center()
        .fill(d.card_tile_fill)
        .border(0.5, d.border_l1)
        .child(icon(icons::file_type_glyph(presented_file_kind(path)), 20.0))
        .into()
}

fn remember_path_apps(s: &State, path: &str) {
    if path.is_empty() || s.path_apps.contains_key(path) {
        return;
    }
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let set = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    if set.lock().unwrap().insert(path.to_string()) {
        s.send(Cmd::FetchPathApps { path: path.to_string() });
    }
}

fn changed_files_card(
    s: &State,
    layers: &mut Vec<El>,
    seq: u64,
    turn: u64,
    fallback_text: &str,
) -> El {
    if !s.developer_tools {
        return el();
    }
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let summary = s.changes_summaries.get(&seq);
    let loading = s.changes_loading.contains(&seq);
    match summary {
        Some(Ok(sum)) if sum.files.is_empty() => return el(),
        Some(Err(err))
            if err.contains("404")
                || err.to_ascii_lowercase().contains("not found")
                || err.to_ascii_lowercase().contains("not-found") =>
        {
            return el();
        }
        _ => {}
    }

    let expanded = s.expanded_change_cards.contains(&seq);
    let fallback_loc = localize_reducer_text(fallback_text, &s.locale);

    let header_title = match summary {
        Some(Ok(sum)) => {
            let n = sum.total.max(sum.files.len() as u64);
            if n == 1 {
                if en {
                    format!("Edited {}", sum.files[0].display)
                } else {
                    format!("已编辑 {}", sum.files[0].display)
                }
            } else if en {
                format!("Edited {n} files")
            } else {
                format!("已编辑 {n} 个文件")
            }
        }
        _ => fallback_loc,
    };
    let (add_sum, del_sum) = match summary {
        Some(Ok(sum)) => (Some(sum.added), Some(sum.deleted)),
        _ => (None, None),
    };
    let side_lbl = crate::i18n::tr(&s.locale, "在侧边栏预览", "Preview in sidebar");

    let mut title_col = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(header_title)
                .font(type_xs13(500.0))
                .color(d.text)
                .truncate()
                .min_w(0.0),
        );
    if let (Some(a), Some(del)) = (add_sum, del_sum) {
        title_col = title_col.child(
            row()
                .gap(6.0)
                .center_y()
                .child(text(format!("+{a}")).font(type_t11(500.0)).color(d.file_diff_add_text))
                .child(text(format!("-{del}")).font(type_t11(500.0)).color(d.file_diff_del_text)),
        );
    }

    let hdr = row()
        .w_full()
        .px(12.0)
        .pt(12.0)
        .pb(8.0)
        .gap(10.0)
        .center_y()
        .hover_group()
        .child(
            row()
                .w(40.0)
                .h(40.0)
                .radius(10.0)
                .shrink()
                .center()
                .fill(d.card_tile_fill)
                .child(icon(&icons::EDIT, 16.0).color(d.blue)),
        )
        .child(title_col)
        .child(
            row()
                .key(format!("changes-card-side-{seq}"))
                .role("button")
                .label(side_lbl)
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .group_opacity(0.0, 1.0)
                .child(icon(&icons::PANEL_RIGHT, 12.0).color(d.secondary))
                .child(text(side_lbl).font(type_t11(500.0)).color(d.secondary))
                .on_press(move |s: &mut State| {
                    s.open_changes_review_tab(seq, turn, 0);
                }),
        );

    let mut card = col()
        .key(format!("changes-card-{seq}"))
        .w_full()
        .radius(16.0)
        .fill(d.card_fill)
        .border(0.5, d.border_l2)
        .child(hdr);

    let mut body = col().w_full().px(10.0).pb(10.0).gap(2.0);
    match summary {
        None if loading => {
            body = body.child(
                text(crate::i18n::tr(&s.locale, "正在加载变更文件列表…", "Loading changed files…"))
                    .font(type_t11(400.0))
                    .color(d.tertiary)
                    .px(6.0),
            );
        }
        None => {}
        Some(Err(err)) => {
            let msg = if en {
                format!("Failed to load changes: {err}")
            } else {
                format!("加载变更失败: {err}")
            };
            body = body.child(text(msg).font(type_xxs12(400.0)).color(d.error).px(6.0).wrap());
        }
        Some(Ok(sum)) => {
            const COLLAPSED_ROWS: usize = 4;
            let limit = if expanded {
                sum.files.len()
            } else {
                COLLAPSED_ROWS.min(sum.files.len())
            };
            for (idx, f) in sum.files.iter().take(limit).enumerate() {
                let tag = if f.binary {
                    Some(crate::i18n::tr(&s.locale, "二进制", "binary"))
                } else if f.oversized {
                    Some(crate::i18n::tr(&s.locale, "过大", "too large"))
                } else {
                    None
                };
                let view_lbl = if en {
                    format!("View changes to {}", f.display)
                } else {
                    format!("查看 {} 的改动", f.display)
                };
                let mut f_row = row()
                    .key(format!("chg-file-{seq}-{idx}"))
                    .role("button")
                    .label(view_lbl)
                    .focusable(true)
                    .w_full()
                    .h(26.0)
                    .px(8.0)
                    .gap(8.0)
                    .radius(6.0)
                    .center_y()
                    .hover_fill(d.card_fill_hover)
                    .child(text(f.display.clone()).font(type_xxs12(400.0)).color(d.secondary).truncate().grow(1.0).min_w(0.0));
                if let Some(tg) = tag {
                    f_row = f_row.child(text(tg).font(type_t11(400.0)).color(d.caption));
                }
                if !f.binary {
                    f_row = f_row
                        .child(text(format!("+{}", f.added)).font(type_t11(500.0)).color(d.file_diff_add_text))
                        .child(text(format!("-{}", f.deleted)).font(type_t11(500.0)).color(d.file_diff_del_text));
                }
                let open_lbl = if en {
                    format!("Open {} in editor", f.display)
                } else {
                    format!("在编辑器打开 {}", f.display)
                };
                f_row = f_row
                    .child(
                        row()
                            .key(format!("chg-open-{seq}-{idx}"))
                            .role("button")
                            .label(open_lbl)
                            .focusable(true)
                            .w(20.0)
                            .h(20.0)
                            .radius(4.0)
                            .center()
                            .hover_fill(d.active)
                            .child(icon(&icons::RIGHT_UP, 11.0).color(d.tertiary))
                            .on_press(move |s: &mut State| {
                                if let Some(sid) = s.selected.clone() {
                                    s.send(Cmd::OpenChangedFile { session_id: sid, seq, index: idx });
                                }
                            }),
                    )
                    .on_hover_change(move |s: &mut State, inside, _tx| {
                        if inside {
                            s.hovered_change_diff = Some((seq, idx));
                            if !s.changes_diffs.contains_key(&(seq, idx))
                                && let Some(sid) = s.selected.clone()
                            {
                                s.send(Cmd::FetchChangesDiff { session_id: sid, seq, index: idx });
                            }
                        } else if s.hovered_change_diff == Some((seq, idx)) {
                            s.hovered_change_diff = None;
                        }
                    })
                    .on_press(move |s: &mut State| {
                        s.hovered_change_diff = None;
                        s.open_changes_review_tab(seq, turn, idx);
                    });

                let hover_open = s.hovered_change_diff == Some((seq, idx));
                let mut diff_card_body = col().w(420.0).px(10.0).py(8.0).gap(4.0).child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(text(f.display.clone()).font(type_xxs12(600.0)).color(d.text).truncate().grow(1.0).min_w(0.0))
                        .child(text(format!("+{}", f.added)).font(type_t11(500.0)).color(d.file_diff_add_text))
                        .child(text(format!("-{}", f.deleted)).font(type_t11(500.0)).color(d.file_diff_del_text)),
                );
                match s.changes_diffs.get(&(seq, idx)) {
                    None => {
                        diff_card_body = diff_card_body.child(
                            text(crate::i18n::tr(&s.locale, "正在加载 Diff 预览…", "Loading diff preview…"))
                                .font(type_t11(400.0))
                                .color(d.tertiary),
                        );
                    }
                    Some(Err(e)) => {
                        diff_card_body = diff_card_body.child(
                            text(e.clone()).font(type_t11(400.0)).color(d.error).wrap(),
                        );
                    }
                    Some(Ok(diff)) => {
                        let mut preview_lines = col().w_full().gap(1.0);
                        let mut shown = 0usize;
                        'hunk_loop: for hunk in &diff.hunks {
                            for raw in &hunk.lines {
                                let (color, text_line) = if raw.starts_with('+') {
                                    (d.file_diff_add_text, raw.as_str())
                                } else if raw.starts_with('-') {
                                    (d.file_diff_del_text, raw.as_str())
                                } else {
                                    (d.tertiary, raw.as_str())
                                };
                                preview_lines = preview_lines.child(
                                    text(text_line.to_string())
                                        .font(mono_style(11.0, 15.0))
                                        .color(color)
                                        .truncate(),
                                );
                                shown += 1;
                                if shown >= 12 {
                                    break 'hunk_loop;
                                }
                            }
                        }
                        if shown == 0 {
                            preview_lines = preview_lines.child(
                                text(crate::i18n::tr(&s.locale, "无文本差异", "No textual diff"))
                                    .font(type_t11(400.0))
                                    .color(d.caption),
                            );
                        }
                        diff_card_body = diff_card_body.child(preview_lines);
                    }
                }
                let f_wrapped = HoverCard::new(format!("chg-hover-{seq}-{idx}"))
                    .label(f.display.clone())
                    .trigger(f_row)
                    .child(diff_card_body)
                    .open(hover_open)
                    .width(428.0)
                    .placement(Placement::TopStart)
                    .gutter(6.0)
                    .build(&kit, layers);
                body = body.child(f_wrapped);
            }

            if sum.files.len() > COLLAPSED_ROWS {
                let total_n = sum.files.len();
                let toggle_lbl = if expanded {
                    crate::i18n::tr(&s.locale, "收起", "Collapse").to_string()
                } else if en {
                    format!("All {total_n} files")
                } else {
                    format!("全部 {total_n} 个文件")
                };
                body = body.child(
                    row()
                        .key(format!("changes-card-all-{seq}"))
                        .role("button")
                        .label(toggle_lbl.clone())
                        .focusable(true)
                        .h(24.0)
                        .mt(2.0)
                        .px(8.0)
                        .gap(4.0)
                        .radius(6.0)
                        .center_y()
                        .hover_fill(d.card_fill_hover)
                        .child(text(toggle_lbl).font(type_t11(500.0)).color(d.secondary))
                        .child(
                            icon(
                                if expanded { &icons::CHEVRON_UP } else { &icons::CHEVRON_DOWN },
                                10.5,
                            )
                            .color(d.secondary),
                        )
                        .on_press(move |s: &mut State| {
                            if !s.expanded_change_cards.remove(&seq) {
                                s.expanded_change_cards.insert(seq);
                            }
                        }),
                );
            }
        }
    }
    card = card.child(body);
    card.into()
}

fn deliverables_grid_for(
    s: &State,
    layers: &mut Vec<El>,
    items: &[(String, String)],
    key_prefix: &str,
) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    if items.is_empty() {
        return el();
    }
    let en = crate::i18n::is_en(&s.locale);
    let mut collapse_key: u64 = 0xcbf29ce484222325;
    for b in key_prefix.as_bytes() {
        collapse_key ^= *b as u64;
        collapse_key = collapse_key.wrapping_mul(0x100000001b3);
    }
    const COLLAPSED_PRESENTED_COUNT: usize = 4;
    let expanded = s.expanded_deliverable_cards.contains(&collapse_key);
    let visible_len = if expanded {
        items.len()
    } else {
        items.len().min(COLLAPSED_PRESENTED_COUNT)
    };
    let one_col = visible_len == 1 || s.effective_content_width() < 620.0;

    let make_card = |layers: &mut Vec<El>, i: usize, path: &String, desc: &String| -> El {
        let p_click = path.clone();
        let resolved_abs = resolve_deliverable_path(s, path);
        let name = path.replace('\\', "/").rsplit('/').next().unwrap_or(path).to_string();
        let menu_id = format!("{key_prefix}-{i}");
        let menu_open = s.open_deliverable_menu.as_deref() == Some(menu_id.as_str());

        remember_path_apps(s, &resolved_abs);
        let cached_apps = s.path_apps.get(&resolved_abs);
        let mut open_menu = col().min_w(196.0).py(4.0).gap(1.0);
        {
            let target = resolved_abs.clone();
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
                        s.open_deliverable_menu = None;
                        s.send(Cmd::OpenWorkspacePath {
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
            open_menu = open_menu.child(el().w_full().h(0.5).my(2.0).fill(d.border_l1));
            for app in apps {
                let aid = app.id.clone();
                let aname = app.name.clone();
                let target = resolved_abs.clone();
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
                    s.open_deliverable_menu = None;
                    s.send(Cmd::OpenWorkspacePath {
                        path: target.clone(),
                        application: Some(aid.clone()),
                        reveal: false,
                    });
                }));
            }
        } else if !s.open_in_apps.is_empty() {
            open_menu = open_menu.child(el().w_full().h(0.5).my(2.0).fill(d.border_l1));
            for app in &s.open_in_apps {
                let aid = app.id.clone();
                let lbl = icons::open_in_app_label_for(&aid, &s.locale);
                let target = resolved_abs.clone();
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
                            s.open_deliverable_menu = None;
                            open_in_app_dispatch(s, &aid, Some(target.clone()));
                        }),
                );
            }
        }

        let menu_id_c = menu_id.clone();
        let menu_id_close = menu_id.clone();
        let fetch_target = resolved_abs.clone();
        let chev_trigger = row()
            .key(format!("{key_prefix}-ext-chev-{i}"))
            .w(18.0)
            .h(24.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CHEVRON_DOWN, 10.0).color(d.secondary));
        let open_pop = Popover::new(format!("{key_prefix}-ext-pop-{i}"))
            .label(crate::i18n::tr(&s.locale, "选择应用打开交付物", "Open deliverable with app"))
            .trigger(chev_trigger)
            .open(menu_open)
            .placement(Placement::BottomEnd)
            .gutter(6.0)
            .padding(4.0)
            .child(rune_kit::popover::fit_scroll(open_menu).max_h(260.0))
            .on_close(move |s: &mut State| {
                if s.open_deliverable_menu.as_deref() == Some(menu_id_close.as_str()) {
                    s.open_deliverable_menu = None;
                }
            })
            .build(&kit, layers)
            .role("button")
            .label(crate::i18n::tr(&s.locale, "选择应用打开", "Choose app to open"))
            .focusable(true)
            .on_press(move |s: &mut State| {
                let opening = s.open_deliverable_menu.as_deref() != Some(menu_id_c.as_str());
                close_all_popovers(s);
                if opening {
                    s.open_deliverable_menu = Some(menu_id_c.clone());
                    if !fetch_target.is_empty() && !s.path_apps.contains_key(&fetch_target) {
                        s.send(Cmd::FetchPathApps { path: fetch_target.clone() });
                    }
                }
            });

        let default_target = resolved_abs.clone();
        let preferred = cached_apps.and_then(|apps| {
            apps.iter().find(|a| a.is_default).or_else(|| apps.first())
        });
        let app_px = preferred.and_then(|app| {
            app.icon_data_url
                .as_deref()
                .and_then(|url| icons::cached_data_url_icon(&app.id, url))
        });
        let apps_known = cached_apps.is_some();
        let open_glyph: El = if let Some(px) = app_px {
            el().w(13.0).h(13.0).pixels(&px).into()
        } else if apps_known {
            icon(&icons::FOLDER_OPEN, 13.0).color(d.text)
        } else {
            el().w(13.0).h(13.0).radius(4.0).fill(d.hover).into()
        };
        let split_btn = row()
            .h(24.0)
            .radius(8.0)
            .border(0.5, d.border_l4)
            .center_y()
            .child(
                row()
                    .key(format!("{key_prefix}-ext-{i}"))
                    .role("button")
                    .label(crate::i18n::tr(&s.locale, "使用默认应用打开", "Open with default app"))
                    .focusable(true)
                    .w(22.0)
                    .h(24.0)
                    .center()
                    .hover_fill(d.hover)
                    .child(open_glyph)
                    .on_press(move |s: &mut State| {
                        let app_id = s
                            .path_apps
                            .get(&default_target)
                            .and_then(|apps| apps.iter().find(|a| a.is_default).or_else(|| apps.first()))
                            .map(|a| a.id.clone());
                        s.send(Cmd::OpenWorkspacePath {
                            path: default_target.clone(),
                            application: app_id.clone(),
                            reveal: app_id.is_none(),
                        });
                    }),
            )
            .child(el().w(0.5).h(24.0).fill(d.border_l4))
            .child(open_pop);

        row()
            .key(format!("{key_prefix}-{i}"))
            .role("button")
            .label(if en {
                format!("Deliverable {name}")
            } else {
                format!("交付物 {name}")
            })
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .h(60.0)
            .px(10.0)
            .gap(10.0)
            .radius(16.0)
            .center_y()
            .fill(d.card_fill)
            .hover_fill(d.card_fill_hover)
            .border(0.5, d.border_l1)
            .child(deliverable_file_icon_tile(s, path))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(name).font(type_xs13(500.0)).color(d.text).truncate())
                    .child(
                        text(presented_file_description(desc, path))
                            .font(type_t10(400.0))
                            .color(d.tertiary)
                            .truncate(),
                    ),
            )
            .child(split_btn)
            .on_press(move |s: &mut State| {
                s.open_file_in_right_sidebar(&p_click);
            })
            .into()
    };

    let mut grid = col().w_full().gap(10.0);
    if one_col {
        for (i, (path, desc)) in items[..visible_len].iter().enumerate() {
            grid = grid.child(make_card(layers, i, path, desc));
        }
    } else {
        for (pair_idx, pair) in items[..visible_len].chunks(2).enumerate() {
            let mut r = row().w_full().gap(10.0);
            for (j, (path, desc)) in pair.iter().enumerate() {
                r = r.child(make_card(layers, pair_idx * 2 + j, path, desc));
            }
            if pair.len() == 1 {
                r = r.child(el().grow(1.0).min_w(0.0));
            }
            grid = grid.child(r);
        }
    }
    if items.len() > COLLAPSED_PRESENTED_COUNT {
        let lbl = if expanded {
            crate::i18n::tr(&s.locale, "收起", "Collapse").to_string()
        } else if en {
            format!("Show all {} deliverables", items.len())
        } else {
            format!("展开全部 {} 个交付物", items.len())
        };
        grid = grid.child(
            row()
                .key(format!("{key_prefix}-more"))
                .role("button")
                .label(lbl.clone())
                .focusable(true)
                .px(8.0)
                .py(4.0)
                .radius(6.0)
                .hover_fill(d.hover)
                .child(text(lbl).font(type_t11(500.0)).color(d.blue))
                .on_press(move |s: &mut State| {
                    if !s.expanded_deliverable_cards.remove(&collapse_key) {
                        s.expanded_deliverable_cards.insert(collapse_key);
                    }
                }),
        );
    }
    grid.into()
}

fn deliverables_grid(s: &State, layers: &mut Vec<El>) -> El {
    deliverables_grid_for(s, layers, &s.timeline.deliverables, "deliverable-card")
}

#[allow(clippy::too_many_arguments)]
fn turn_footer(
    s: &State,
    layers: &mut Vec<El>,
    turn_key: u64,
    copy_text: String,
    msg_id: Option<String>,
    fork_seq: Option<u64>,
    branch_unavailable: bool,
    boundary: Option<&TurnBoundaryInfo>,
    boundary_text: Option<&str>,
    turn_time: Option<u64>,
    route_info: Option<String>,
) -> El {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let copy_key = format!("copy-turn-{turn_key}");
    let copied = s.copied_feedback.as_ref().is_some_and(|(k, _)| *k == copy_key);

    let en = crate::i18n::is_en(&s.locale);
    let mut bar = row().w_full().pt(4.0).gap(4.0).center_y();

    if !copy_text.is_empty() {
        let payload = copy_text;
        bar = bar.child(
            row()
                .key(copy_key.clone())
                .role("button")
                .label(if en { "Copy assistant reply" } else { "复制助手回答" })
                .focusable(true)
                .h(24.0)
                .px(6.0)
                .gap(4.0)
                .radius(6.0)
                .center_y()
                .hover_fill(d.hover)
                .child(icon(if copied { &icons::CHECK } else { &icons::COPY }, 12.5).color(if copied { d.success } else { d.tertiary }))
                .child(if copied {
                    text(if en { "Copied" } else { "已复制" })
                        .font(type_t11(500.0))
                        .color(d.success)
                        .into()
                } else {
                    el()
                })
                .on_press_tx(move |s: &mut State, tx| {
                    tx.copy(payload.clone());
                    s.copied_feedback = Some((copy_key.clone(), s.last_clock + 1.5));
                }),
        );
    }

    if let Some(mid) = msg_id.filter(|m| !m.is_empty()) {
        let cur_rating = s.feedback.get(&mid).map(|(r, _)| r.as_str());
        let like_on = cur_rating == Some("positive");
        let dislike_on = cur_rating == Some("negative");
        let m1 = mid.clone();
        let m2 = mid.clone();

        bar = bar.child(
            row()
                .key(format!("like-msg-{mid}"))
                .role("button")
                .label(if like_on {
                    if en { "Remove upvote" } else { "取消赞" }
                } else if en {
                    "Like this reply"
                } else {
                    "赞此回复"
                })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(if like_on { &icons::LIKE_FILL } else { &icons::LIKE_OUTLINE }, 13.0).color(if like_on { d.blue } else { d.tertiary }))
                .on_press(move |s: &mut State| {
                    if like_on {
                        s.toggle_feedback(m1.clone(), "positive");
                    } else {
                        close_all_popovers(s);
                        s.msg_feedback_target = Some((m1.clone(), "positive".to_string()));
                        s.msg_feedback_category.clear();
                        s.msg_feedback_edit = TextEdit::default();
                    }
                }),
        );

        bar = bar.child(
            row()
                .key(format!("dislike-msg-{mid}"))
                .role("button")
                .label(if dislike_on {
                    if en { "Remove downvote" } else { "取消踩" }
                } else if en {
                    "Report issue"
                } else {
                    "反馈问题"
                })
                .focusable(true)
                .w(24.0)
                .h(24.0)
                .radius(6.0)
                .center()
                .hover_fill(d.hover)
                .child(icon(if dislike_on { &icons::DISLIKE_FILL } else { &icons::DISLIKE_OUTLINE }, 13.0).color(if dislike_on { d.error } else { d.tertiary }))
                .on_press(move |s: &mut State| {
                    if dislike_on {
                        s.toggle_feedback(m2.clone(), "negative");
                    } else {
                        close_all_popovers(s);
                        s.msg_feedback_target = Some((m2.clone(), "negative".to_string()));
                        s.msg_feedback_category.clear();
                        s.msg_feedback_edit = TextEdit::default();
                    }
                }),
        );
    }

    if let Some(at_seq) = fork_seq
        && at_seq > 0
    {
        let mut branch_btn = row()
            .key(format!("fork-turn-{turn_key}"))
            .role("button")
            .label(if branch_unavailable {
                if en { "Branch unavailable (later messages exist)" } else { "已有后续对话，暂不可从此分支" }
            } else if en {
                "Branch new chat from here"
            } else {
                "从此分支新建会话"
            })
            .focusable(!branch_unavailable)
            .w(24.0)
            .h(24.0)
            .radius(6.0)
            .center()
            .child(icon(&icons::BRANCH, 12.5).color(if branch_unavailable { d.caption } else { d.tertiary }));
        if !branch_unavailable {
            branch_btn = branch_btn.hover_fill(d.hover).on_press(move |s: &mut State| {
                if let Some(sid) = s.selected.clone() {
                    s.send(Cmd::ForkSession { session_id: sid, at_seq: Some(at_seq) });
                }
            });
        }
        bar = bar.child(branch_btn);
    }

    let ts = turn_time.map(|t| format_date_time_in(t, &s.locale)).unwrap_or_default();

    if let Some(bi) = boundary
        && s.performance_usage != "compact"
    {
        let total_in = bi.input_tokens + bi.cache_read + bi.cache_write;
        let tok_summary = if total_in + bi.output_tokens > 0 {
            format!("{} tok", fmt_tokens(total_in + bi.output_tokens))
        } else {
            String::new()
        };
        let bt_loc = boundary_text.map(|bt| localize_reducer_text(bt, &s.locale)).unwrap_or_default();
        let chip_label = if !tok_summary.is_empty() {
            if en {
                format!("Usage {tok_summary}")
            } else {
                format!("用量 {tok_summary}")
            }
        } else if !bt_loc.is_empty() {
            bt_loc
        } else if en {
            "Turn stats".to_string()
        } else {
            "本轮统计".to_string()
        };
        let open = s.turn_usage_popover == Some(turn_key);
        let hit_pct = format_cache_hit_percent(bi.cache_read, total_in)
            .map(|p| format!("{p}%"))
            .unwrap_or_else(|| "—".to_string());

        let mut panel = col()
            .w(252.0)
            .px(12.0)
            .py(10.0)
            .gap(6.0)
            .child(
                text(if en {
                    format!("Turn {} usage stats", bi.turn)
                } else {
                    format!("回合 {} 用量统计", bi.turn)
                })
                .font(type_xxs12(600.0))
                .color(d.text),
            );
        if let Some(ref rt) = route_info
            && !rt.trim().is_empty()
        {
            panel = panel.child(stat_kv(if en { "Model" } else { "模型路由" }, rt, d));
        }
        panel = panel
            .child(stat_kv(if en { "Uncached input" } else { "未缓存输入" }, &format_exact_tokens(bi.input_tokens), d))
            .child(stat_kv(if en { "Cache read" } else { "缓存读取" }, &format_exact_tokens(bi.cache_read), d))
            .child(stat_kv(if en { "Cache write" } else { "缓存写入" }, &format_exact_tokens(bi.cache_write), d))
            .child(stat_kv(if en { "Output" } else { "输出" }, &format_exact_tokens(bi.output_tokens), d))
            .child(stat_kv(if en { "Reasoning" } else { "推理思考" }, &format_exact_tokens(bi.reasoning_tokens), d))
            .child(stat_kv(if en { "Cache hit rate" } else { "缓存命中率" }, &hit_pct, d));
        if !ts.is_empty() {
            panel = panel.child(stat_kv(if en { "Completed at" } else { "完成时刻" }, &ts, d));
        }

        let trigger = row()
            .h(22.0)
            .px(7.0)
            .gap(4.0)
            .radius(5.0)
            .center_y()
            .hover_fill(d.hover)
            .child(icon(&icons::GAUGE, 11.5).color(d.caption))
            .child(text(chip_label.clone()).font(type_t11(400.0)).color(d.caption));

        bar = bar.child(
            row().pl(4.0).child(
                Popover::new(format!("turn-usage-pop-{turn_key}"))
                    .label(if en { "Turn usage details" } else { "本轮统计详情" })
                    .trigger(trigger)
                    .open(open)
                    .placement(Placement::TopEnd)
                    .gutter(6.0)
                    .padding(4.0)
                    .child(rune_kit::popover::fit_scroll(panel))
                    .on_close(move |s: &mut State| {
                        if s.turn_usage_popover == Some(turn_key) {
                            s.turn_usage_popover = None;
                        }
                    })
                    .build(&kit, layers)
                    .role("button")
                    .label(chip_label)
                    .focusable(true)
                    .focus_ring_radius(5.0)
                    .on_press(move |s: &mut State| {
                        let next = s.turn_usage_popover != Some(turn_key);
                        close_all_popovers(s);
                        s.turn_usage_popover = next.then_some(turn_key);
                    }),
            ),
        );
    } else if let Some(bt) = boundary_text
        && !bt.is_empty()
    {
        let bt_loc = localize_reducer_text(bt, &s.locale);
        bar = bar.child(text(bt_loc).font(type_t11(400.0)).color(d.caption).pl(4.0));
    }

    if !ts.is_empty() {
        bar = bar.child(text(ts).font(type_t11(400.0)).color(d.caption).pl(4.0));
    }

    bar.into()
}

fn stat_kv(k: &str, v: &str, d: crate::theme::Dsw) -> El {
    row()
        .w_full()
        .center_y()
        .child(text(k).font(type_t11(400.0)).color(d.tertiary))
        .child(spacer())
        .child(text(v).font(type_t11(500.0)).color(d.text))
        .into()
}

struct TurnSegment<'a> {
    key: u64,
    turn_num: Option<u64>,
    indices: Vec<usize>,
    boundary_row: Option<(usize, &'a Row)>,
}

fn group_turns(rows: &[Row]) -> Vec<TurnSegment<'_>> {
    let mut out: Vec<TurnSegment<'_>> = Vec::new();
    let mut cur: Option<TurnSegment<'_>> = None;

    for (i, r) in rows.iter().enumerate() {
        let starts_new = matches!(r.kind, RowKind::User | RowKind::Trigger);
        if starts_new && cur.as_ref().is_some_and(|c| !c.indices.is_empty() || c.boundary_row.is_some()) {
            if let Some(finished) = cur.take() {
                out.push(finished);
            }
        }
        let seg = cur.get_or_insert_with(|| TurnSegment {
            key: r.id,
            turn_num: r.turn,
            indices: Vec::new(),
            boundary_row: None,
        });
        if seg.turn_num.is_none() {
            seg.turn_num = r.turn;
        }
        let is_boundary = r.kind == RowKind::Boundary || (r.kind == RowKind::Error && r.boundary.is_some());
        if is_boundary {
            seg.key = r.id;
            seg.boundary_row = Some((i, r));
            if let Some(finished) = cur.take() {
                out.push(finished);
            }
        } else {
            seg.indices.push(i);
        }
    }
    if let Some(rem) = cur
        && (!rem.indices.is_empty() || rem.boundary_row.is_some())
    {
        out.push(rem);
    }
    out
}

pub(crate) fn conversation_view(s: &State, layers: &mut Vec<El>) -> El {
    let d = dsw(s.dark);
    let t = tok::theme(s.dark);
    let open_range = s.timeline.open_rows();

    let eff_w = s.effective_content_width();
    let mut column = col().w_full().max_w(eff_w).py(16.0).gap(14.0);

    if s.timeline.has_more {
        let label = if s.page_loading {
            crate::i18n::tr(&s.locale, "加载更早消息中…", "Loading earlier messages…")
        } else {
            crate::i18n::tr(&s.locale, "↑ 加载更早消息", "↑ Load earlier messages")
        };
        let mut btn = row()
            .key("load-older")
            .role("button")
            .label(label)
            .focusable(true)
            .w_full()
            .h(30.0)
            .radius(8.0)
            .center()
            .fill(d.layer_1)
            .border(0.8, d.border_l1)
            .child(text(label).font(type_xxs12(500.0)).color(d.secondary));
        if !s.page_loading {
            btn = btn.hover_fill(d.hover).on_press(|s: &mut State| s.load_older());
        }
        column = column.child(btn);
    }

    let segments = group_turns(&s.timeline.rows);
    let total_turns = segments.len();
    let mut nav_items: Vec<(Option<u64>, Option<u64>, u64, String)> = Vec::new();

    for (seg_idx, seg) in segments.iter().enumerate() {
        let is_last_seg = seg_idx + 1 == total_turns;
        let completed = seg.boundary_row.is_some();
        let reason_kind = seg
            .boundary_row
            .and_then(|(_, br)| br.boundary.as_ref())
            .map(|b| b.reason_kind.as_str());
        let turn_key = seg.key;

        // 寻找关闭本回合的最终 Assistant 文本索引（若存在，总在 TurnProcessNodeView 之外保持可见）。
        let closing_asst_idx = seg
            .indices
            .iter()
            .rev()
            .copied()
            .find(|&idx| s.timeline.rows[idx].kind == RowKind::Assistant);

        // 对标上游 transcriptView POLICIES：
        // compact / standard / detailed / verbose 四档行为由 `transcript_policy` 统一裁剪。
        let policy = transcript_policy(&s.transcript_view);
        let has_interleaved = seg
            .indices
            .iter()
            .filter(|&&idx| s.timeline.rows[idx].kind == RowKind::User)
            .count()
            > 1;
        let force_open = has_interleaved || matches!(reason_kind, Some("aborted" | "interrupted" | "error"));
        let timing_fold = if s.collapse_timing == "next-input" {
            completed && !is_last_seg
        } else {
            completed
        };
        let grouped = match policy.step_grouping {
            "collapsed" => true,
            "history" => timing_fold,
            _ => false,
        };
        let auto_fold = grouped
            && policy.fold_completed_turns
            && timing_fold
            && !force_open;
        let fold_intermediate_replies = s.folded_replies == "final";

        // 提取第一句用户输入标题供 TurnNavigator 使用。
        let disp_turn = seg.turn_num.unwrap_or((seg_idx + 1) as u64);
        let first_seq = seg
            .indices
            .iter()
            .filter_map(|&idx| s.timeline.rows[idx].seq)
            .min()
            .or_else(|| seg.boundary_row.and_then(|(_, br)| br.seq));
        if let Some(uidx) = seg.indices.iter().copied().find(|&idx| matches!(s.timeline.rows[idx].kind, RowKind::User | RowKind::Trigger)) {
            let preview = s.timeline.rows[uidx].text.lines().next().unwrap_or("").trim();
            let short: String = preview.chars().take(28).collect();
            let fallback = if crate::i18n::is_en(&s.locale) {
                format!("Turn {disp_turn}")
            } else {
                format!("第 {disp_turn} 轮")
            };
            nav_items.push((
                seg.turn_num,
                first_seq,
                turn_key,
                if short.is_empty() { fallback } else { short },
            ));
        } else {
            let fallback = if crate::i18n::is_en(&s.locale) {
                format!("Turn {disp_turn}")
            } else {
                format!("第 {disp_turn} 轮")
            };
            nav_items.push((seg.turn_num, first_seq, turn_key, fallback));
        }

        let mut turn_col = col().key(format!("turn-sec-{turn_key}")).w_full().gap(10.0);
        let turn_dur = seg.boundary_row.and_then(|(_, br)| br.turn_dur);
        let mut cur_run: Vec<usize> = Vec::new();
        let mut run_seq: u64 = 0;

        let flush_run = |mut tc: El, run: &mut Vec<usize>, r_seq: &mut u64| -> El {
            if run.is_empty() {
                return tc;
            }
            if grouped {
                let drawer_key = if *r_seq == 0 {
                    turn_key
                } else {
                    turn_key ^ ((*r_seq).wrapping_mul(0x9e37_79b9_7f4a_7c15))
                };
                tc = tc.child(render_process_drawer(
                    s,
                    drawer_key,
                    auto_fold,
                    reason_kind,
                    run,
                    open_range,
                    turn_dur,
                ));
            } else {
                for &pidx in run.iter() {
                    let pr = &s.timeline.rows[pidx];
                    let st = pr.streaming || open_range.is_some_and(|(st, en)| pidx >= st && pidx < en);
                    tc = tc.child(wrap_tl_row(s, pr.id, render_process_item(s, pr, st)));
                }
            }
            *r_seq += 1;
            run.clear();
            tc
        };

        for &idx in &seg.indices {
            let r = &s.timeline.rows[idx];
            let streaming = r.streaming || open_range.is_some_and(|(st, en)| idx >= st && idx < en);
            let decided_permission = r.kind == RowKind::Approval
                && r.approval.as_ref().is_some_and(|info| info.outcome.is_some());
            let is_process = Some(idx) != closing_asst_idx
                && (decided_permission_stays_in_turn(grouped, decided_permission)
                    || matches!(
                        r.kind,
                        RowKind::Reasoning | RowKind::Tool | RowKind::WorkflowRun | RowKind::Retry
                    )
                    || (r.kind == RowKind::Assistant && fold_intermediate_replies)
                    || (r.kind == RowKind::Error && r.tool.is_some() && r.boundary.is_none()));
            if is_process {
                cur_run.push(idx);
                continue;
            }
            turn_col = flush_run(turn_col, &mut cur_run, &mut run_seq);

            if Some(idx) == closing_asst_idx {
                let mut msg_col = col().key(format!("asst-closing-{}", r.id)).w_full().gap(6.0);
                if !r.text.is_empty() {
                    msg_col = msg_col.child(assistant_md(s, r.id, &r.text, streaming));
                }
                if let Some(strip) = render_attachment_strip(s, r.id, &r.attachments, false) {
                    msg_col = msg_col.child(strip);
                }
                if r.stopped {
                    msg_col = msg_col.child(
                        row()
                            .px(8.0)
                            .py(2.0)
                            .radius(5.0)
                            .fill(d.layer_1)
                            .border(0.8, d.border_l2)
                            .child(
                                text(crate::i18n::tr(&s.locale, "已停止", "Stopped"))
                                    .font(type_t11(500.0))
                                    .color(d.tertiary),
                            ),
                    );
                }
                turn_col = turn_col.child(wrap_tl_row(s, r.id, msg_col.into()));
                continue;
            }

            match r.kind {
                RowKind::Assistant => {
                    if !r.text.is_empty() {
                        turn_col = turn_col.child(wrap_tl_row(
                            s,
                            r.id,
                            assistant_md(s, r.id, &r.text, streaming),
                        ));
                    }
                }
                RowKind::User => turn_col = turn_col.child(wrap_tl_row(s, r.id, user_bubble(s, r))),
                RowKind::Trigger => turn_col = turn_col.child(wrap_tl_row(s, r.id, trigger_node(s, r))),
                RowKind::Approval => {
                    if let Some(info) = &r.approval
                        && info.outcome.is_some()
                    {
                        turn_col = turn_col.child(wrap_tl_row(s, r.id, approval_card(s, r, info)));
                    }
                }
                RowKind::Compaction => turn_col = turn_col.child(wrap_tl_row(s, r.id, compaction_item(s, r))),
                RowKind::ChangedFiles => {
                    if let Some(cf) = r.changed_files {
                        turn_col = turn_col.child(changed_files_card(s, layers, cf.seq, cf.turn, &r.text));
                    }
                }
                RowKind::Error => {
                    turn_col = turn_col.child(wrap_tl_row(
                        s,
                        r.id,
                        row()
                            .key(format!("err-row-{}", r.id))
                            .w_full()
                            .px(12.0)
                            .py(8.0)
                            .gap(8.0)
                            .radius(8.0)
                            .fill(d.error_bg)
                            .border(0.8, d.error.alpha(0.32))
                            .child(icon(&icons::CLOSE_CIRCLE_FILL, 14.0).color(d.error))
                            .child(text(localize_reducer_text(&r.text, &s.locale)).font(type_xxs12(400.0)).color(d.error).wrap().selectable(true).grow(1.0).min_w(0.0))
                            .into(),
                    ));
                }
                RowKind::Log => {
                    turn_col = turn_col.child(
                        text(localize_reducer_text(&r.text, &s.locale))
                            .key(format!("log-row-{}", r.id))
                            .font(type_t11(400.0))
                            .color(d.tertiary)
                            .px(4.0)
                            .wrap(),
                    );
                }
                _ => {}
            }
        }
        turn_col = flush_run(turn_col, &mut cur_run, &mut run_seq);

        // TurnTailNodeView：错误/超长告警 + 交付物 + 单回合页脚
        if let Some((_, br)) = seg.boundary_row {
            if let Some(bi) = &br.boundary {
                if bi.reason_kind == "error" {
                    let msg = bi
                        .error_message
                        .as_deref()
                        .map(|m| localize_reducer_text(m, &s.locale))
                        .unwrap_or_else(|| crate::i18n::tr(&s.locale, "回合因错误终止", "Turn failed").to_string());
                    let mut err_row = row()
                        .w_full()
                        .px(12.0)
                        .py(8.0)
                        .gap(8.0)
                        .radius(8.0)
                        .center_y()
                        .fill(d.error_bg)
                        .border(0.8, d.error.alpha(0.35))
                        .child(icon(&icons::WARNING_TRIANGLE, 14.0).color(d.error));
                    if let Some(code) = bi.error_code.as_deref().filter(|c| !c.trim().is_empty()) {
                        err_row = err_row.child(
                            row()
                                .px(6.0)
                                .py(1.0)
                                .radius(4.0)
                                .fill(d.error.alpha(0.16))
                                .child(text(code.to_string()).font(type_t11(600.0)).color(d.error)),
                        );
                    }
                    err_row = err_row.child(text(msg).font(type_xxs12(400.0)).color(d.error).wrap().selectable(true).grow(1.0).min_w(0.0));
                    turn_col = turn_col.child(err_row);
                } else if matches!(bi.reason_kind.as_str(), "max_tokens" | "max-tokens") {
                    turn_col = turn_col.child(
                        row()
                            .w_full()
                            .px(12.0)
                            .py(8.0)
                            .gap(8.0)
                            .radius(8.0)
                            .fill(d.warn_bg)
                            .border(0.8, d.warn.alpha(0.32))
                            .child(icon(&icons::WARNING_TRIANGLE, 13.5).color(d.warn_label))
                            .child(
                                text(crate::i18n::tr(
                                    &s.locale,
                                    "回答被截断，已有输出保留在对话中。发送“继续”可让模型接着输出。",
                                    "Response was truncated; output so far is kept. Send \"continue\" to let the model keep going.",
                                ))
                                .font(type_xxs12(500.0))
                                .color(d.warn_label)
                                .wrap()
                                .grow(1.0)
                                .min_w(0.0),
                            ),
                    );
                }
            }
        }

        let turn_deliv = seg
            .turn_num
            .and_then(|t| s.timeline.turn_deliverables.get(&t))
            .filter(|list| !list.is_empty());
        if let Some(list) = turn_deliv {
            turn_col = turn_col.child(deliverables_grid_for(
                s,
                layers,
                list,
                &format!("turn-deliv-{turn_key}"),
            ));
        } else if is_last_seg
            && s.timeline.turn_deliverables.is_empty()
            && !s.timeline.deliverables.is_empty()
        {
            turn_col = turn_col.child(deliverables_grid(s, layers));
        }

        let copy_text = closing_asst_idx.map(|i| s.timeline.rows[i].text.clone()).unwrap_or_default();
        let msg_id = closing_asst_idx.and_then(|i| s.timeline.rows[i].message_id.clone());
        let fork_seq = seg
            .boundary_row
            .and_then(|(_, b)| b.seq)
            .or_else(|| closing_asst_idx.and_then(|i| s.timeline.rows[i].seq));
        let branch_unavailable = !is_last_seg;
        let boundary = seg.boundary_row.and_then(|(_, b)| b.boundary.as_ref());
        let boundary_text = seg.boundary_row.map(|(_, b)| b.text.as_str());
        let turn_time = seg
            .boundary_row
            .and_then(|(_, b)| b.time)
            .or_else(|| closing_asst_idx.and_then(|i| s.timeline.rows[i].time));
        let route_info = s
            .timeline
            .trajectory
            .iter()
            .rev()
            .find(|e| {
                (!e.model.is_empty() || !e.provider.is_empty())
                    && (seg.turn_num.is_none() || e.turn == seg.turn_num)
            })
            .map(|e| {
                if !e.provider.is_empty() && !e.model.is_empty() {
                    format!("{} / {}", e.provider, e.model)
                } else if !e.model.is_empty() {
                    e.model.clone()
                } else {
                    e.provider.clone()
                }
            })
            .or_else(|| {
                s.timeline
                    .model_spec
                    .clone()
                    .or_else(|| s.catalog.as_ref().and_then(|c| c.default_spec.clone()))
            });

        if closing_asst_idx.is_some() || boundary.is_some() {
            turn_col = turn_col.child(turn_footer(
                s,
                layers,
                turn_key,
                copy_text,
                msg_id,
                fork_seq,
                branch_unavailable,
                boundary,
                boundary_text,
                turn_time,
                route_info,
            ));
        }

        column = column.child(turn_col);
    }

    if let Some(ref _working) = s.timeline.working {
        let en = crate::i18n::is_en(&s.locale);
        let elapsed_str = s
            .timeline
            .turn_start_ms
            .and_then(|t0| {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|dur| dur.as_millis() as u64)
                    .unwrap_or(0);
                if t0 >= 1_000_000_000_000 && now_ms > t0 && (now_ms - t0) < 86_400_000 {
                    let secs = (now_ms - t0) / 1000;
                    Some(if en {
                        if secs >= 60 { format!("{}m {}s", secs / 60, secs % 60) } else { format!("{}s", secs.max(1)) }
                    } else if secs >= 60 {
                        format!("{}分{}秒", secs / 60, secs % 60)
                    } else {
                        format!("{}秒", secs.max(1))
                    })
                } else {
                    None
                }
            })
            .unwrap_or_default();
        let label = if s.timeline.compaction_active.is_some() {
            crate::i18n::tr(&s.locale, "正在压缩上下文…", "Compacting context…").to_string()
        } else if en {
            if !elapsed_str.is_empty() {
                format!("Deep diving for {elapsed_str} ···")
            } else {
                "Deep diving ···".to_string()
            }
        } else if !elapsed_str.is_empty() {
            format!("深度求索中，用时 {elapsed_str} ···")
        } else {
            "深度求索中 ···".to_string()
        };
        column = column.child(
            row()
                .key("running-status")
                .w_full()
                .py(6.0)
                .gap(8.0)
                .center_y()
                .child({
                    const WHALE_SWIM: &[rune::Beat] = &[
                        rune::Beat::new(0.0).rotate(-0.08).translate(0.0, 0.4),
                        rune::Beat::new(0.8).rotate(0.09).translate(0.0, -0.6).easing(rune::Easing::EASE_IN_OUT),
                        rune::Beat::new(1.6).rotate(-0.08).translate(0.0, 0.4).easing(rune::Easing::EASE_IN_OUT),
                    ];
                    el().key("running-whale")
                        .size(15.0, 15.0)
                        .center()
                        .child(icon(&icons::WHALE_TAIL, 15.0).color(d.secondary))
                        .sequence(rune::Sequence::new(WHALE_SWIM).repeating())
                })
                .child(text(label).font(type_xxs12(500.0)).color(d.secondary)),
        );
    } else if s.timeline.compaction_active.is_some() {
        column = column.child(
            row()
                .key("compaction-status")
                .w_full()
                .py(6.0)
                .gap(8.0)
                .center_y()
                .child(icon(&icons::COMPACT, 13.0).color(d.blue))
                .child(
                    text(crate::i18n::tr(&s.locale, "正在压缩上下文摘要…", "Summarizing context…"))
                        .font(type_xxs12(500.0))
                        .color(d.secondary),
                ),
        );
    }

    if s.timeline.rows.is_empty() {
        column = column.child(
            row()
                .w_full()
                .pt(80.0)
                .center()
                .child(
                    text(empty_timeline_copy(s.timeline.history_loaded, crate::i18n::is_en(&s.locale)))
                        .font(type_xs13(400.0))
                        .color(d.tertiary),
                ),
        );
    }

    column = column.child(el().key("timeline-bottom-anchor").w_full().h(1.0));

    let off = Rc::clone(&s.scroll_off);
    let max = Rc::clone(&s.scroll_max);
    let nav_turns = Rc::new(std::cell::Cell::new(0usize));
    let nav_turns_scroll = Rc::clone(&nav_turns);
    let nav_shift = s.turn_nav_shift.clone();
    let nav_thumb = s.turn_nav_thumb.clone();
    let scroller = col()
        .key("timeline-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(32.0)
        .items_center()
        .scroll(ScrollSpec { stick_bottom: true })
        .on_at_bottom_if(move |s: &mut State, at| {
            if at && s.turn_nav_active.is_some() {
                s.turn_nav_active = None;
                true
            } else {
                false
            }
        })
        .on_scroll_offset(move |pos: rune::ScrollPos| {
            off.set(pos.offset[1]);
            max.set(pos.max[1]);
            // 滚动不重建视图。刻度位置写进 Live，这一帧就画到对应回合。
            let (shift_y, thumb_y) = turn_nav_follow(
                nav_turns_scroll.get(),
                pos.offset[1],
                pos.max[1],
                nav_shift.get()[1],
            );
            nav_shift.set([0.0, shift_y]);
            nav_thumb.set([0.0, thumb_y]);
        })
        .child(column);

    let mut container = col().w_full().grow(1.0).min_h(0.0).child(scroller);
    let eff_w = s.effective_content_width();
    let col_w = s.center_column_width();
    let margin_each = (col_w - eff_w) * 0.5;
    if margin_each >= 48.0 {
        let strip_offset = (margin_each - 29.0).max(0.0);
        let glow = col()
            .w(2.0)
            .h(72.0)
            .radius(1.0)
            .fill(d.border_l4)
            .group_opacity(0.0, 1.0);
        container = container
            .child(
                col()
                    .key("content-w-resize-left")
                    .pin(Some(strip_offset), Some(0.0), None, Some(0.0))
                    .w(10.0)
                    .center()
                    .hover_group()
                    .cursor(Cursor::ResizeEw)
                    .child(glow.clone())
                    .on_drag(|s: &mut State, drag: &mut Drag, _tx| match drag.phase {
                        Phase::Down => {
                            s.content_drag_start_w = s.effective_content_width();
                        }
                        Phase::Move => {
                            let max_w = (s.center_column_width() - 176.0).max(640.0);
                            let next = (s.content_drag_start_w - drag.dx * 2.0).clamp(640.0, max_w);
                            s.content_width_user = Some(next);
                            s.content_width = next;
                        }
                        Phase::Up => {
                            if drag.cancelled() {
                                s.content_width = s.content_drag_start_w;
                            } else {
                                let max_w = (s.center_column_width() - 176.0).max(640.0);
                                let next = (s.content_drag_start_w - drag.dx * 2.0).clamp(640.0, max_w);
                                s.content_width_user = Some(next);
                                s.content_width = next;
                                crate::save_settings(s);
                            }
                        }
                    }),
            )
            .child(
                col()
                    .key("content-w-resize-right")
                    .pin(None, Some(0.0), Some(strip_offset), Some(0.0))
                    .w(10.0)
                    .center()
                    .hover_group()
                    .cursor(Cursor::ResizeEw)
                    .child(glow)
                    .on_drag(|s: &mut State, drag: &mut Drag, _tx| match drag.phase {
                        Phase::Down => {
                            s.content_drag_start_w = s.effective_content_width();
                        }
                        Phase::Move => {
                            let max_w = (s.center_column_width() - 176.0).max(640.0);
                            let next = (s.content_drag_start_w + drag.dx * 2.0).clamp(640.0, max_w);
                            s.content_width_user = Some(next);
                            s.content_width = next;
                        }
                        Phase::Up => {
                            if drag.cancelled() {
                                s.content_width = s.content_drag_start_w;
                            } else {
                                let max_w = (s.center_column_width() - 176.0).max(640.0);
                                let next = (s.content_drag_start_w + drag.dx * 2.0).clamp(640.0, max_w);
                                s.content_width_user = Some(next);
                                s.content_width = next;
                                crate::save_settings(s);
                            }
                        }
                    }),
            );
    }

    // Scroll-to-bottom FAB（滚离底部 > 80px 时浮现）
    if s.scroll_max.get() - s.scroll_off.get() > 80.0 {
        container = container.child(
            row()
                .key("scroll-bottom-fab")
                .pin(None, None, Some(20.0), Some(14.0))
                .role("button")
                .label(crate::i18n::tr(&s.locale, "回到底部", "Scroll to bottom"))
                .focusable(true)
                .w(34.0)
                .h(34.0)
                .radius(17.0)
                .center()
                .fill(d.floating_fill)
                .hover_fill(d.floating_hover)
                .border(0.8, d.border_l2)
                .shadow(4.0, 14.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.14 }))
                .child(icon(&icons::ARROW_DOWN, 14.0).color(d.text))
                .on_press_tx(|s: &mut State, tx| {
                    s.turn_nav_active = None;
                    tx.scroll_into_view("timeline-bottom-anchor");
                }),
        );
    }

    let live_resp_snip = |turn_num: Option<u64>, seq: Option<u64>| -> String {
        let joined = s
            .timeline
            .rows
            .iter()
            .filter(|r| {
                r.kind == RowKind::Assistant
                    && ((turn_num.is_some() && r.turn == turn_num)
                        || (seq.is_some_and(|sq| sq > 0) && r.seq == seq))
            })
            .flat_map(|r| r.text.lines())
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(3)
            .collect::<Vec<_>>()
            .join(" ");
        joined.chars().take(120).collect()
    };

    // TurnNavigator（融合 turn_outline 与 live nav_items，生成右侧居中竖向刻度尺 + 独立浮层预览卡）
    let loc = &s.locale;
    let mut outline_entries: Vec<(u64, u64, String, String, Option<u64>)> = Vec::new();
    if !s.timeline.turn_outline.is_empty() {
        for o in &s.timeline.turn_outline {
            let first_line = o.prompt.lines().next().unwrap_or("").trim();
            let short: String = first_line.chars().take(28).collect();
            let label = if short.is_empty() {
                format!("{}{}", crate::i18n::tr(loc, "第 ", "Turn "), o.turn)
            } else {
                short
            };
            let resp_line = o
                .response
                .lines()
                .filter(|l| !l.trim().is_empty())
                .take(3)
                .map(|l| l.trim())
                .collect::<Vec<_>>()
                .join(" ");
            let mut resp_snip: String = resp_line.chars().take(120).collect();
            if resp_snip.is_empty() {
                resp_snip = live_resp_snip(Some(o.turn), Some(o.seq));
            }
            let loaded_key = nav_items
                .iter()
                .find(|(tn, seq, _, _)| *tn == Some(o.turn) || *seq == Some(o.seq))
                .map(|(_, _, tk, _)| *tk)
                .or_else(|| {
                    s.timeline
                        .rows
                        .iter()
                        .find(|r| r.turn == Some(o.turn) || r.seq == Some(o.seq))
                        .map(|r| r.id)
                });
            outline_entries.push((o.turn, o.seq, label, resp_snip, loaded_key));
        }
        // 追加尚未写入 turn_outline 投影的实时最新轮次。
        for (idx, (tn, seq, tk, summary)) in nav_items.iter().enumerate() {
            let tnum = tn.unwrap_or((idx + 1) as u64);
            let tseq = seq.unwrap_or(0);
            if !outline_entries
                .iter()
                .any(|(et, es, _, _, _)| *et == tnum || (tseq > 0 && *es == tseq))
            {
                let resp_snip = live_resp_snip(*tn, *seq);
                outline_entries.push((tnum, tseq, summary.clone(), resp_snip, Some(*tk)));
            }
        }
    } else {
        for (idx, (tn, seq, tk, summary)) in nav_items.iter().enumerate() {
            let resp_snip = live_resp_snip(*tn, *seq);
            outline_entries.push((
                tn.unwrap_or((idx + 1) as u64),
                seq.unwrap_or(0),
                summary.clone(),
                resp_snip,
                Some(*tk),
            ));
        }
    }

    let right_dock_expanded = s
        .selected
        .as_deref()
        .and_then(|id| s.right_dock.get(id))
        .is_some_and(|st| st.expanded);
    let has_turn_nav = outline_entries.len() >= 2
        && !right_dock_expanded
        && (s.center_width == 0.0 || s.center_width > 900.0);
    if has_turn_nav {
        let is_busy = s.timeline.working.is_some();
        let total_turns = outline_entries.len();
        nav_turns.set(total_turns);
        let (shift_y, _thumb_y) = turn_nav_follow(
            total_turns,
            s.scroll_off.get(),
            s.scroll_max.get(),
            s.turn_nav_shift.get()[1],
        );
        s.turn_nav_shift.set([0.0, shift_y]);
        s.turn_nav_thumb.set([0.0, _thumb_y]);
        let at_tail = s.scroll_max.get() <= 1.0 || s.scroll_max.get() - s.scroll_off.get() <= 24.0;
        let thumb_color = if at_tail && is_busy { d.warn_label } else { d.text };

        // 右侧垂直居中透明刻度尺：10px 间距 / 2px 刻线。当前刻是叠在上面的长线，位置由滚动 Live 驱动。
        let mut tick_items = col().gap(0.0).items_end();
        for (idx, (tturn, tseq, _summary, _resp, loaded_key)) in outline_entries.iter().enumerate() {
            let is_hovered = s.turn_nav_hovered == Some(idx);
            let tick_w = if is_hovered {
                18.0
            } else if loaded_key.is_some() {
                12.0
            } else {
                8.0
            };
            let tick_col = if is_hovered {
                d.tertiary
            } else if loaded_key.is_some() {
                d.caption.alpha(0.75)
            } else {
                d.caption.alpha(0.45)
            };
            let mut tick_btn = row()
                .key(format!("turn-tick-{tturn}-{idx}"))
                .role("button")
                .label(format!("{}{}", crate::i18n::tr(loc, "第 ", "Turn "), tturn))
                .focusable(true)
                .w(24.0)
                .h(10.0)
                .justify_end()
                .center_y()
                .child(el().w(tick_w).h(2.0).radius(1.0).fill(tick_col))
                .on_hover_change(move |s: &mut State, inside, _tx| {
                    if inside {
                        s.turn_nav_hovered = Some(idx);
                    } else if s.turn_nav_hovered == Some(idx) {
                        s.turn_nav_hovered = None;
                    }
                });
            if let Some(tkey) = loaded_key {
                let tk_v = *tkey;
                let is_seg = nav_items.iter().any(|(_, _, k, _)| *k == tk_v);
                let target_id = if is_seg {
                    format!("turn-sec-{tk_v}")
                } else {
                    format!("tl-{tk_v}")
                };
                tick_btn = tick_btn.on_press_tx(move |s: &mut State, tx| {
                    s.turn_nav_open = false;
                    s.turn_nav_active = Some(idx);
                    tx.scroll_into_view(target_id.clone());
                });
            } else {
                let tn = *tturn;
                let ts = *tseq;
                tick_btn = tick_btn.on_press(move |s: &mut State| {
                    s.turn_nav_open = false;
                    s.turn_nav_active = Some(idx);
                    s.load_older_through(tn, ts);
                });
            }
            tick_items = tick_items.child(tick_btn);
        }
        let rail_h = turn_nav_rail_height(total_turns);
        let tick_rail = col()
            .key("turn-nav-rail")
            .w(28.0)
            .h(rail_h)
            .clip_rounded(0.0)
            .items_end()
            .child(
                col()
                    .key("turn-nav-ladder")
                    .pt(TURN_NAV_INSET)
                    .pb(TURN_NAV_INSET)
                    .items_end()
                    .live_offset(&s.turn_nav_shift)
                    .child(tick_items)
                    .child(
                        row()
                            .key("turn-nav-thumb")
                            .pin(None, Some(TURN_NAV_INSET), Some(0.0), None)
                            .w(24.0)
                            .h(TURN_NAV_PITCH)
                            .justify_end()
                            .center_y()
                            .inert()
                            .live_offset(&s.turn_nav_thumb)
                            .child(el().w(20.0).h(2.0).radius(1.0).fill(thumb_color)),
                    ),
            );

        // 悬停卡片独立置于不响应指针的 overlay 层，按 hovered tick 索引垂直跟随定位。
        if let Some(hidx) = s.turn_nav_hovered
            && let Some((_hturn, _hseq, hsum, hresp, hloaded)) = outline_entries.get(hidx)
        {
            let mut card = col()
                .key("turn-nav-hover-preview")
                .w(260.0)
                .max_h(100.0)
                .clip_rounded(10.0)
                .px(12.0)
                .py(10.0)
                .gap(4.0)
                .radius(10.0)
                .fill(d.layer_2)
                .border(0.8, d.border_l2)
                .shadow(6.0, 14.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.14 }))
                .child(text(hsum.clone()).font(type_xxs12(500.0)).color(d.text).wrap());
            if !hresp.is_empty() {
                card = card.child(text(hresp.clone()).font(type_t11(400.0)).color(d.secondary).wrap());
            }
            if hloaded.is_none() {
                card = card.child(
                    text(crate::i18n::tr(loc, "点击加载", "Click to load"))
                        .font(type_t11(400.0))
                        .color(d.caption),
                );
            }
            let rail_h = turn_nav_rail_height(total_turns);
            let tick_y = (TURN_NAV_INSET + (hidx as f32 + 0.5) * TURN_NAV_PITCH + s.turn_nav_shift.get()[1])
                .clamp(0.0, rail_h);
            let y_shift = tick_y - rail_h * 0.5;
            container = container.child(
                col()
                    .pin(None, Some(0.0), Some(42.0), Some(0.0))
                    .justify_center()
                    .items_end()
                    .inert()
                    .child(
                        col()
                            .pt(if y_shift > 0.0 { y_shift * 2.0 } else { 0.0 })
                            .pb(if y_shift < 0.0 { -y_shift * 2.0 } else { 0.0 })
                            .child(card),
                    ),
            );
        }

        container = container.child(
            col()
                .pin(None, Some(0.0), Some(10.0), Some(0.0))
                .justify_center()
                .items_end()
                .child(tick_rail),
        );
    }

    if s.chat_find_open {
        let top_pin = 10.0;
        let total = s.chat_find_matches.len();
        let cur_num = if total == 0 {
            0
        } else {
            s.chat_find_idx.min(total - 1) + 1
        };
        let count_lbl = format!("{cur_num}/{total}");
        let prev_btn = row()
            .key("chat-find-prev")
            .role("button")
            .label(crate::i18n::tr(loc, "上一匹配", "Previous match"))
            .focusable(true)
            .w(22.0)
            .h(22.0)
            .radius(5.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CHEVRON_UP, 11.0).color(d.secondary))
            .on_press(|s: &mut State| {
                let n = s.chat_find_matches.len();
                if n > 0 {
                    let next = if s.chat_find_idx == 0 { n - 1 } else { s.chat_find_idx - 1 };
                    s.focus_chat_find_match(next);
                }
            });
        let next_btn = row()
            .key("chat-find-next")
            .role("button")
            .label(crate::i18n::tr(loc, "下一匹配", "Next match"))
            .focusable(true)
            .w(22.0)
            .h(22.0)
            .radius(5.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CHEVRON_DOWN, 11.0).color(d.secondary))
            .on_press(|s: &mut State| {
                let n = s.chat_find_matches.len();
                if n > 0 {
                    let next = (s.chat_find_idx + 1) % n;
                    s.focus_chat_find_match(next);
                }
            });
        let close_btn = row()
            .key("chat-find-close")
            .role("button")
            .label(crate::i18n::tr(loc, "关闭会话内搜索", "Close find"))
            .focusable(true)
            .w(22.0)
            .h(22.0)
            .radius(5.0)
            .center()
            .hover_fill(d.hover)
            .child(icon(&icons::CLOSE, 11.0).color(d.secondary))
            .on_press(|s: &mut State| {
                s.chat_find_open = false;
                s.chat_find_matches.clear();
                s.chat_find_last_query.clear();
            });
        container = container.child(
            row()
                .key("chat-find-bar")
                .pin(None, Some(top_pin), Some(14.0), None)
                .h(34.0)
                .px(8.0)
                .gap(5.0)
                .radius(10.0)
                .center_y()
                .fill(d.elevated_fill)
                .border(0.8, d.border_l2)
                .shadow(4.0, 14.0, hexrgb(0x000000, if s.dark { 0.35 } else { 0.14 }))
                .child(icon(&icons::SEARCH, 13.0).color(d.tertiary))
                .child(
                    text_input(&s.chat_find_edit, type_xxs12(400.0))
                        .key("chat-find-input")
                        .label(crate::i18n::tr(loc, "在当前对话中搜索", "Find in chat"))
                        .single_line()
                        .color(d.text)
                        .placeholder(crate::i18n::tr(loc, "搜索对话内容…", "Search messages…"), d.caption)
                        .w(164.0)
                        .on_edit(|s: &mut State| &mut s.chat_find_edit)
                        .on_submit(|s: &mut State, _| {
                            let n = s.chat_find_matches.len();
                            if n > 0 {
                                let next = (s.chat_find_idx + 1) % n;
                                s.focus_chat_find_match(next);
                            }
                        }),
                )
                .child(text(count_lbl).font(type_t11(500.0)).color(d.tertiary))
                .child(prev_btn)
                .child(next_btn)
                .child(close_btn),
        );
    }

    let _ = (t, type_xs13(400.0));
    container.into()
}

fn wrap_tl_row(s: &State, rid: u64, child: El) -> El {
    let is_match = s.chat_find_open && s.chat_find_matches.contains(&rid);
    if !is_match {
        return col().key(format!("tl-{rid}")).w_full().child(child).into();
    }
    let d = dsw(s.dark);
    let is_active = s.chat_find_matches.get(s.chat_find_idx).copied() == Some(rid);
    col()
        .key(format!("tl-{rid}"))
        .w_full()
        .radius(10.0)
        .px(3.0)
        .py(3.0)
        .fill(d.blue.alpha(if is_active { 0.10 } else { 0.05 }))
        .border(
            if is_active { 1.2 } else { 0.8 },
            d.blue.alpha(if is_active { 0.55 } else { 0.25 }),
        )
        .child(child)
        .into()
}

fn semantic_activity_subtitle(s: &State, process_indices: &[usize]) -> String {
    let en = crate::i18n::is_en(&s.locale);
    let mut tags: Vec<&'static str> = Vec::new();
    let mut push_tag = |tag: &'static str| {
        if !tags.contains(&tag) && tags.len() < 2 {
            tags.push(tag);
        }
    };
    for &idx in process_indices {
        let Some(r) = s.timeline.rows.get(idx) else {
            continue;
        };
        if let Some(ti) = &r.tool {
            let lower = ti.name.to_ascii_lowercase();
            let tag = match lower.as_str() {
                "read" | "read_file" | "view_file" | "read_document" => if en { "Read files" } else { "已读取文件" },
                "read_image" | "view_image" | "inspect_image" => if en { "Read images" } else { "已读取图片" },
                "write" | "create_file" | "write_to_file" | "write_file" => if en { "Wrote files" } else { "已写入文件" },
                "edit" | "str_replace_editor" | "str_replace" | "multi_edit" | "replace_file_content" | "patch" | "apply_patch" => if en { "Edited files" } else { "修改了文件" },
                "bash" | "pwsh" | "powershell" | "shell" | "run_command" | "terminal_exec" | "terminal_run" => if en { "Ran commands" } else { "执行了命令" },
                "run_code" | "execute_code" | "python" | "eval" => if en { "Ran code" } else { "运行了代码" },
                "grep" | "ripgrep" | "grep_search" | "search_grep" | "find_in_files" | "glob" | "find_files" | "find_by_name" | "lsp" => if en { "Searched code" } else { "已搜索代码" },
                "web_search" | "search_web" => if en { "Searched the web" } else { "已搜索网页" },
                "web_fetch" | "fetch_url" | "read_url" | "open_url" => if en { "Visited web pages" } else { "已访问网页" },
                "subagent" | "task" | "spawn_subagent" | "invoke_subagent" | "spawn_teammate" | "workflow" => if en { "Coordinated subagents" } else { "已协调子智能体" },
                "todo_write" | "write_todos" | "create_goal" | "update_goal" => if en { "Updated plan" } else { "更新了计划" },
                _ => "",
            };
            if !tag.is_empty() {
                push_tag(tag);
            }
        } else if r.kind == RowKind::Reasoning && !r.text.trim().is_empty() {
            push_tag(if en { "Analysis completed" } else { "已完成分析" });
        } else if r.kind == RowKind::WorkflowRun {
            push_tag(if en { "Coordinated subagents" } else { "已协调子智能体" });
        }
    }
    tags.join(if en { ", " } else { "、" })
}

fn render_process_drawer(
    s: &State,
    turn_key: u64,
    auto_fold: bool,
    reason_kind: Option<&str>,
    process_indices: &[usize],
    open_range: Option<(usize, usize)>,
    turn_dur: Option<u64>,
) -> El {
    let d = dsw(s.dark);
    let expanded = if auto_fold {
        s.expanded_chat_turns.contains(&turn_key)
    } else {
        !s.collapsed_chat_turns.contains(&turn_key)
    };
    let policy = transcript_policy(&s.transcript_view);
    let en = crate::i18n::is_en(&s.locale);
    let title = match reason_kind {
        Some(reason) => settled_process_header(reason, turn_dur, en),
        None => crate::i18n::tr(&s.locale, "正在处理", "Working").to_string(),
    };
    // 已结束的回合按钮只有「已完成，用时 …」。活动摘要是展开后的内容，不写在按钮上。
    let subtitle = if reason_kind.is_some() {
        String::new()
    } else if policy.live_process_detail {
        process_indices
            .iter()
            .rev()
            .filter_map(|&idx| s.timeline.rows.get(idx))
            .find_map(|r| {
                if let Some(ti) = &r.tool {
                    Some(ti.name.clone())
                } else if r.kind == RowKind::Reasoning && !r.text.trim().is_empty() {
                    let s0 = latest_completed_paragraph_first_line(&r.text, true);
                    let short: String = s0.chars().take(36).collect();
                    (!short.is_empty()).then_some(short)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| semantic_activity_subtitle(s, process_indices))
    } else {
        semantic_activity_subtitle(s, process_indices)
    };

    let mut hdr = row()
        .key(format!("process-toggle-{turn_key}"))
        .role("button")
        .label(if subtitle.is_empty() { title.clone() } else { format!("{title} {subtitle}") })
        .focusable(true)
        .h(24.0)
        .px(6.0)
        .gap(5.0)
        .radius(6.0)
        .center_y()
        .hover_fill(d.hover)
        .child(text(title).font(type_xxs12(400.0)).color(d.tertiary))
        .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.0).color(d.tertiary));
    if !subtitle.is_empty() {
        hdr = hdr
            .child(text("·").font(type_t11(400.0)).color(d.caption))
            .child(text(subtitle).font(type_t11(400.0)).color(d.caption).truncate());
    }
    hdr = hdr.on_press(move |s: &mut State| {
        if auto_fold {
            if !s.expanded_chat_turns.remove(&turn_key) {
                s.expanded_chat_turns.insert(turn_key);
            }
        } else if !s.collapsed_chat_turns.remove(&turn_key) {
            s.collapsed_chat_turns.insert(turn_key);
        }
    });

    let mut box_el = col().key(format!("process-node-{turn_key}")).w_full().gap(6.0).child(hdr);
    if expanded {
        let mut inner = col()
            .w_full()
            .ml(6.0)
            .pl(10.0)
            .gap(6.0)
            .border_sides([0.0, 0.0, 0.0, 1.0], d.border_l1);
        for &idx in process_indices {
            let r = &s.timeline.rows[idx];
            let streaming = open_range.is_some_and(|(st, en)| idx >= st && idx < en);
            inner = inner.child(render_process_item(s, r, streaming));
        }
        box_el = box_el.child(inner);
    }
    box_el.into()
}

pub(crate) fn message_feedback_dialog(s: &State, layers: &mut Vec<El>) {
    let d = dsw(s.dark);
    let kit = dsw_kit(s.dark);
    let en = crate::i18n::is_en(&s.locale);
    let dlg_title = if en { "Submit feedback" } else { "提交反馈" };
    if s.msg_feedback_target.is_none() {
        Dialog::new("msg-feedback-dialog", dlg_title).open(false).build(&kit, layers);
        return;
    }

    let mut cats = row().w_full().gap(6.0).flex_wrap().center_y();
    for (val, label_zh) in FEEDBACK_CATEGORIES {
        let label = if en {
            match val {
                "task-result" => "Task result",
                "instruction-following" => "Instruction following",
                "product-interaction" => "Product & UX",
                "service-stability" => "Stability & speed",
                "resource-cost" => "Usage & cost",
                "security-privacy-permission" => "Security & permissions",
                _ => "Other",
            }
        } else {
            label_zh
        };
        let on = s.msg_feedback_category == val;
        let val_s = val.to_string();
        cats = cats.child(
            row()
                .key(format!("msg-fb-cat-{val}"))
                .role("button")
                .label(if en {
                    format!("Feedback category {label}")
                } else {
                    format!("反馈分类 {label}")
                })
                .focusable(true)
                .h(28.0)
                .px(10.0)
                .radius(14.0)
                .center_y()
                .fill(if on { d.blue.alpha(0.16) } else { d.hover })
                .border(0.8, if on { d.blue } else { d.border_l2 })
                .child(
                    text(label)
                        .font(type_xxs12(if on { 500.0 } else { 400.0 }))
                        .color(if on { d.blue } else { d.secondary }),
                )
                .on_press(move |s: &mut State| {
                    if s.msg_feedback_category == val_s {
                        s.msg_feedback_category.clear();
                    } else {
                        s.msg_feedback_category = val_s.clone();
                    }
                }),
        );
    }

    let input_box = col()
        .w_full()
        .px(10.0)
        .py(10.0)
        .radius(10.0)
        .fill(d.input)
        .border(0.8, d.border_l2)
        .child(
            text_input(&s.msg_feedback_edit, type_xs13(400.0))
                .key("msg-feedback-input")
                .label(if en { "Feedback details" } else { "反馈详情" })
                .w_full()
                .min_h(116.0)
                .color(d.text)
                .placeholder(
                    if en {
                        "Tell us more (optional)…"
                    } else {
                        "填写详情以帮助我们改进体验（可选）…"
                    },
                    d.caption,
                )
                .on_edit(|s: &mut State| &mut s.msg_feedback_edit),
        );

    let submit_btn = row()
        .key("msg-feedback-submit")
        .role("button")
        .label(if en { "Submit feedback" } else { "提交反馈" })
        .focusable(true)
        .w_full()
        .h(44.0)
        .radius(10.0)
        .center()
        .fill(d.blue)
        .child(
            text(if en { "Submit" } else { "提交" })
                .font(type_xs13(500.0))
                .color(d.inverted_fg),
        )
        .on_press(|s: &mut State| {
            let Some((mid, rating)) = s.msg_feedback_target.take() else {
                return;
            };
            let cat_opt = if s.msg_feedback_category.trim().is_empty() {
                None
            } else {
                Some(s.msg_feedback_category.clone())
            };
            let note_trimmed = s.msg_feedback_edit.text.trim().to_string();
            let note_opt = if note_trimmed.is_empty() {
                None
            } else {
                Some(note_trimmed)
            };
            if let Some(sid) = s.selected.clone() {
                let ver = s.feedback.get(&mid).map(|(_, v)| v.clone());
                s.send(Cmd::FeedbackPut {
                    session_id: sid,
                    message_id: mid,
                    rating,
                    version: ver,
                    category: cat_opt,
                    note: note_opt,
                });
            }
            s.msg_feedback_edit = TextEdit::default();
            s.msg_feedback_category.clear();
            let msg = crate::i18n::tr(&s.locale, "感谢你的反馈", "Thank you for your feedback").to_string();
            crate::show_toast(s, msg);
        });

    let body = col()
        .w_full()
        .px(20.0)
        .pb(20.0)
        .gap(12.0)
        .child(
            text(if en {
                "Add details to help us improve. Your submission will include the current conversation log."
            } else {
                "填写详情以帮助我们改进体验，提交内容会包括当前对话的日志"
            })
            .font(type_t11(400.0))
            .color(d.tertiary)
            .wrap(),
        )
        .child(
            text(if en { "Feedback category" } else { "反馈分类" })
                .font(type_xxs12(500.0))
                .color(d.secondary),
        )
        .child(cats)
        .child(input_box)
        .child(submit_btn);

    Dialog::new("msg-feedback-dialog", dlg_title)
        .open(true)
        .fit()
        .width(488.0)
        .close_label(if en { "Close feedback dialog" } else { "关闭反馈对话框" })
        .on_close(|s: &mut State| {
            s.msg_feedback_target = None;
        })
        .child(body)
        .build(&kit, layers);
}

const TURN_NAV_PITCH: f32 = 10.0;
const TURN_NAV_INSET: f32 = 6.0;
const TURN_NAV_VIEW: f32 = 360.0;
const TURN_NAV_BAND: f32 = 24.0;

fn turn_nav_content_height(n: usize) -> f32 {
    TURN_NAV_INSET * 2.0 + n as f32 * TURN_NAV_PITCH
}

fn turn_nav_rail_height(n: usize) -> f32 {
    turn_nav_content_height(n).min(TURN_NAV_VIEW)
}

/// 对话滚动位置对应的刻度尺平移和当前刻偏移。
/// 当前刻已经落在可见带内时保持原来的平移，避免尺子在每一格都跳动。
/// 滚到顶时第一格可见，贴底时最后一格可见。
pub(crate) fn turn_nav_follow(n: usize, off: f32, max: f32, shift_y: f32) -> (f32, f32) {
    if n == 0 {
        return (0.0, 0.0);
    }
    let frac = if max <= 1.0 || max - off <= 24.0 || n <= 1 {
        1.0
    } else {
        (off / max).clamp(0.0, 1.0)
    };
    let thumb_y = frac * (n - 1) as f32 * TURN_NAV_PITCH;
    let content_h = turn_nav_content_height(n);
    let view_h = turn_nav_rail_height(n);
    let center = TURN_NAV_INSET + thumb_y + TURN_NAV_PITCH * 0.5;
    let top = -shift_y;
    let bottom = top + view_h;
    let pad = TURN_NAV_BAND.min(view_h * 0.5);
    let shift = if center >= top + pad && center <= bottom - pad {
        shift_y
    } else {
        (view_h * 0.5 - center).clamp(view_h - content_h, 0.0)
    };
    (shift, thumb_y)
}

/// 已结束回合的按钮文案。官方只有这一句，活动摘要不写在按钮上。
pub(crate) fn settled_process_header(reason: &str, duration_ms: Option<u64>, en: bool) -> String {
    if matches!(reason, "aborted" | "interrupted") {
        return if en { "Stopped".to_string() } else { "已停止".to_string() };
    }
    if reason == "error" {
        return if en { "Failed".to_string() } else { "处理失败".to_string() };
    }
    let Some(ms) = duration_ms.filter(|ms| *ms > 0) else {
        return if en { "Completed".to_string() } else { "已完成".to_string() };
    };
    let secs = ms / 1000;
    let dur = if en {
        if secs >= 60 {
            format!("{}m {}s", secs / 60, secs % 60)
        } else {
            format!("{}s", secs.max(1))
        }
    } else if secs >= 60 {
        format!("{}分{}秒", secs / 60, secs % 60)
    } else {
        format!("{}秒", secs.max(1))
    };
    if en {
        format!("Completed in {dur}")
    } else {
        format!("已完成，用时 {dur}")
    }
}

/// 已经允许或拒绝的权限请求收进回合折叠。还没回答的留在外面。
pub(crate) fn decided_permission_stays_in_turn(grouped: bool, decided: bool) -> bool {
    grouped && decided
}

/// 快照还没到时，空时间线不是「没有消息」。
pub(crate) fn empty_timeline_copy(history_loaded: bool, en: bool) -> &'static str {
    if history_loaded {
        if en { "No messages in this session" } else { "本会话尚无消息" }
    } else if en {
        "Opening this session…"
    } else {
        "正在打开会话…"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_presented_file_drops_the_trailing_note() {
        let raw = "Devin Token 用量统计报告（按模型/按日期×模型 / Top 会话 + 数据来源与覆盖说明）";
        assert_eq!(
            presented_file_description(raw, "Devin-Token用量统计-20261101-20261202.md"),
            "Devin Token 用量统计报告"
        );
        assert_eq!(
            presented_file_description("Devin 按模型汇总的 CSV 明细", "a.csv"),
            "Devin 按模型汇总的 CSV 明细"
        );
        assert_eq!(presented_file_description("", "notes.md"), "MD");
        assert_eq!(presented_file_kind("report.md"), "markdown");
        assert_eq!(presented_file_kind("sheet.CSV"), "excel");
    }

    #[test]
    fn a_completed_turn_header_is_the_elapsed_time() {
        // session-ef8b1970 回合 1：结束 1796289440327 − 开始 1796288375554 = 1064773ms。
        let label = settled_process_header("completed", Some(1_064_773), false);
        assert_eq!(label, "已完成，用时 17分44秒");
        assert!(!label.contains('·'));
        assert_eq!(settled_process_header("completed", None, false), "已完成");
        assert_eq!(settled_process_header("error", Some(1_064_773), false), "处理失败");
        assert_eq!(settled_process_header("aborted", Some(1_064_773), false), "已停止");
    }

    #[test]
    fn a_decided_permission_stays_inside_the_completed_turn() {
        assert!(decided_permission_stays_in_turn(true, true));
        assert!(!decided_permission_stays_in_turn(true, false));
        assert!(!decided_permission_stays_in_turn(false, true));
    }

    #[test]
    fn an_unloaded_session_is_not_described_as_empty() {
        assert_eq!(empty_timeline_copy(false, false), "正在打开会话…");
        assert_eq!(empty_timeline_copy(true, false), "本会话尚无消息");
        assert_eq!(empty_timeline_copy(false, true), "Opening this session…");
        assert_eq!(empty_timeline_copy(true, true), "No messages in this session");
    }

    #[test]
    fn turn_nav_at_the_top_shows_the_first_tick() {
        let tail = turn_nav_follow(40, 4800.0, 5000.0, 0.0).0;
        assert!(tail < 0.0, "a long rail parked at the bottom shift {tail}");
        let (shift, thumb) = turn_nav_follow(40, 0.0, 5000.0, tail);
        assert_eq!(thumb, 0.0, "top of the transcript is the first tick");
        assert_eq!(shift, 0.0, "the first tick has to sit inside the rail");
        let (short_shift, short_thumb) = turn_nav_follow(4, 0.0, 800.0, 0.0);
        assert_eq!(short_shift, 0.0);
        assert_eq!(short_thumb, 0.0);
    }

    #[test]
    fn turn_nav_at_the_bottom_keeps_the_last_tick_visible() {
        let (shift, thumb) = turn_nav_follow(40, 4980.0, 5000.0, 0.0);
        let content = turn_nav_content_height(40);
        let view = turn_nav_rail_height(40);
        let center = TURN_NAV_INSET + thumb + TURN_NAV_PITCH * 0.5;
        assert!(center > content - TURN_NAV_INSET - TURN_NAV_PITCH, "thumb {thumb} is not the last tick");
        let visible_top = -shift;
        let visible_bottom = visible_top + view;
        assert!(
            center >= visible_top && center <= visible_bottom,
            "last tick center {center} outside {visible_top}..{visible_bottom}"
        );
    }

    #[test]
    fn turn_nav_holds_still_while_the_active_tick_stays_in_view() {
        let (shift, _) = turn_nav_follow(40, 200.0, 5000.0, 0.0);
        assert_eq!(shift, 0.0);
        let again = turn_nav_follow(40, 400.0, 5000.0, shift).0;
        assert_eq!(again, 0.0);
    }

    #[test]
    fn transcript_policy_matches_all_upstream_modes() {
        let c = transcript_policy("compact");
        assert!(c.fold_completed_turns);
        assert_eq!(c.step_grouping, "collapsed");
        assert!(!c.live_process_detail);
        assert!(!c.settled_reasoning_preview);

        let s = transcript_policy("standard");
        assert!(s.fold_completed_turns);
        assert_eq!(s.step_grouping, "collapsed");
        assert!(s.live_process_detail);
        assert!(s.settled_reasoning_preview);

        let d = transcript_policy("detailed");
        assert!(d.fold_completed_turns);
        assert_eq!(d.step_grouping, "history");
        assert!(d.live_process_detail);
        assert!(d.settled_reasoning_preview);
        assert_eq!(transcript_policy("normal"), d);
        assert_eq!(transcript_policy("expanded"), d);

        let v = transcript_policy("verbose");
        assert!(!v.fold_completed_turns);
        assert_eq!(v.step_grouping, "none");
        assert!(!v.live_process_detail);
        assert!(v.settled_reasoning_preview);
    }

    #[test]
    fn parse_local_file_link_extracts_paths_and_line_anchors() {
        assert_eq!(
            parse_local_file_link("src/main.rs#L42"),
            Some(("src/main.rs".into(), Some(42)))
        );
        assert_eq!(
            parse_local_file_link("rune/apps/dsh-shell/src/timeline.rs#L12-L30"),
            Some(("rune/apps/dsh-shell/src/timeline.rs".into(), Some(12)))
        );
        assert_eq!(
            parse_local_file_link("src/lib.rs:88"),
            Some(("src/lib.rs".into(), Some(88)))
        );
        assert_eq!(
            parse_local_file_link("file:///C:/repo/README.md#L5"),
            Some(("C:/repo/README.md".into(), Some(5)))
        );
        assert_eq!(parse_local_file_link("https://example.com#L10"), None);
        assert_eq!(parse_local_file_link("#heading"), None);
        assert_eq!(
            parse_local_file_link("docs/my%20file.md#L12"),
            Some(("docs/my file.md".into(), Some(12)))
        );
        assert_eq!(parse_local_file_link("src/a.rs?foo=1"), None);
        assert_eq!(parse_local_file_link("src/a.rs#L10-L5"), None);
        assert_eq!(
            parse_local_file_link("src/a.rs#L5-L10"),
            Some(("src/a.rs".into(), Some(5)))
        );
    }

    #[test]
    fn exact_tokens_and_cache_hit_formatting_match_upstream() {
        assert_eq!(format_exact_tokens(0), "0");
        assert_eq!(format_exact_tokens(999), "999");
        assert_eq!(format_exact_tokens(12345), "12,345");
        assert_eq!(format_exact_tokens(1234567), "1,234,567");

        assert_eq!(format_cache_hit_percent(0, 0), None);
        assert_eq!(format_cache_hit_percent(100, 100), Some("100".into()));
        assert_eq!(format_cache_hit_percent(999, 1000), Some("99.9".into()));
        assert_eq!(format_cache_hit_percent(9999, 10000), Some("99.99".into()));
        assert_eq!(format_cache_hit_percent(50, 100), Some("50".into()));
    }
}
