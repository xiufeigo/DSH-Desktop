//! DeepSeek Harness Web 设计令牌（`dsh-client-ui-theme` / `index-BPHePDI_.css` 1:1）。
//! 统一 sRGB 色彩解码，禁止 Display P3 矩阵误用。

#![allow(dead_code)]

use rune::tok::{Family, type_};
use rune::{Color, Curve, Easing, Spring, TextStyle};
use rune_kit::{DialogMetrics, Kit, MenuMetrics, PopupBackdrop, PopupRowMetrics, Radius};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// 官方 DSH 动效曲线：`--ds-ease-in-out: cubic-bezier(0.4, 0, 0.2, 1)`，按物理时间驱动以自适应 30–360Hz 显示器。
pub const DS_EASE: Easing = Easing::cubic(0.4, 0.0, 0.2, 1.0);
pub const DS_FAST: f32 = 0.10;
pub const DS_BASE: f32 = 0.20;
pub const DS_SLOW: f32 = 0.30;

#[derive(Clone, Copy, Debug)]
pub struct Dsw {
    pub base: Color,
    pub sidebar: Color,
    pub layer_1: Color,
    pub layer_2: Color,
    pub layer_3: Color,
    pub module_platform: Color,
    pub overlay: Color,
    pub input: Color,
    pub elevated_fill: Color,
    pub floating_fill: Color,
    pub floating_hover: Color,
    pub card_fill: Color,
    pub card_fill_hover: Color,
    pub card_tile_fill: Color,
    pub markdown_tag: Color,
    pub primary_bluish: Color,
    pub tooltip_bg: Color,
    pub text: Color,
    pub secondary: Color,
    pub tertiary: Color,
    pub caption: Color,
    pub dimmed: Color,
    pub inverted_fg: Color,
    pub inverted_text: Color,
    pub menu_icon: Color,
    pub border_l1: Color,
    pub border_l2: Color,
    pub border_l3: Color,
    pub border_l4: Color,
    pub hover: Color,
    pub active: Color,
    pub hover_danger: Color,
    pub brand_primary: Color,
    pub brand_primary_hover: Color,
    pub blue: Color,
    pub blue_bg: Color,
    pub success: Color,
    pub success_bg: Color,
    pub warn: Color,
    pub warn_label: Color,
    pub warn_bg: Color,
    pub error: Color,
    pub error_bg: Color,
    pub idle: Color,
    pub toast_bg: Color,
    pub toast_label: Color,
    pub bubble: Color,
    pub bubble_highlight: Color,
    pub code_bg: Color,
    pub code_banner: Color,
    pub inline_code: Color,
    pub skeleton: Color,
    pub mask_1: Color,
    pub sidebar_nav_hover: Color,
    pub sidebar_nav_active: Color,
    pub selected_border: Color,
    pub switch_thumb_off: Color,
    pub doc_preview_bg: Color,
    pub file_diff_add_bg: Color,
    pub file_diff_del_bg: Color,
    pub file_diff_add_text: Color,
    pub file_diff_del_text: Color,
}

/// 精确 sRGB hex 解码（对应 CSS `#rrggbb` + alpha），确保与官方 Web 色彩逐通道一致。
#[inline]
pub fn hexrgb(hex: u32, alpha: f32) -> Color {
    let r = ((hex >> 16) & 0xff) as f32 / 255.0;
    let g = ((hex >> 8) & 0xff) as f32 / 255.0;
    let b = (hex & 0xff) as f32 / 255.0;
    Color {
        r: rune::color::srgb_decode(r),
        g: rune::color::srgb_decode(g),
        b: rune::color::srgb_decode(b),
        a: alpha.clamp(0.0, 1.0),
    }
}

pub fn dsw(dark: bool) -> Dsw {
    if dark {
        Dsw {
            base: hexrgb(0x151517, 1.0),
            sidebar: hexrgb(0x1b1b1c, 1.0),
            layer_1: hexrgb(0x232324, 1.0),
            layer_2: hexrgb(0x2c2c2e, 1.0),
            layer_3: hexrgb(0x353638, 1.0),
            module_platform: hexrgb(0x353638, 1.0),
            overlay: hexrgb(0x61666b, 1.0),
            input: hexrgb(0x2c2c2e, 1.0),
            elevated_fill: hexrgb(0x43454a, 1.0),
            floating_fill: hexrgb(0x2c2c2e, 1.0),
            floating_hover: hexrgb(0x353638, 1.0),
            card_fill: hexrgb(0x212123, 1.0),
            card_fill_hover: hexrgb(0x292929, 1.0),
            card_tile_fill: hexrgb(0x2a2a2d, 1.0),
            markdown_tag: hexrgb(0x2c2c2e, 1.0),
            primary_bluish: hexrgb(0xf9fafb, 1.0),
            tooltip_bg: hexrgb(0x43454a, 1.0),
            text: hexrgb(0xf9fafb, 1.0),
            secondary: hexrgb(0xcfd3d6, 1.0),
            tertiary: hexrgb(0xadb2b8, 1.0),
            caption: hexrgb(0x81858c, 1.0),
            dimmed: hexrgb(0x43454a, 1.0),
            inverted_fg: hexrgb(0x0f1115, 1.0),
            inverted_text: hexrgb(0x353638, 1.0),
            menu_icon: hexrgb(0xebeef2, 1.0),
            border_l1: hexrgb(0xffffff, 0.06),
            border_l2: hexrgb(0xffffff, 0.12),
            border_l3: hexrgb(0xffffff, 0.16),
            border_l4: hexrgb(0xffffff, 0.20),
            hover: hexrgb(0xffffff, 0.078),
            active: hexrgb(0xffffff, 0.141),
            hover_danger: hexrgb(0xf25a5a, 0.15),
            brand_primary: hexrgb(0xf9fafb, 1.0),
            brand_primary_hover: hexrgb(0xebeef2, 1.0),
            blue: hexrgb(0x7aaaff, 1.0),
            blue_bg: hexrgb(0x34415b, 1.0),
            success: hexrgb(0x22c55e, 1.0),
            success_bg: hexrgb(0x233c2c, 1.0),
            warn: hexrgb(0xf59e0b, 1.0),
            warn_label: hexrgb(0xdd8629, 1.0),
            warn_bg: hexrgb(0x27241f, 1.0),
            error: hexrgb(0xf25a5a, 1.0),
            error_bg: hexrgb(0xf25a5a, 0.12),
            idle: hexrgb(0x545557, 1.0),
            toast_bg: hexrgb(0x43454a, 1.0),
            toast_label: hexrgb(0xffffff, 1.0),
            bubble: hexrgb(0x2c2c2e, 1.0),
            bubble_highlight: hexrgb(0x43454a, 1.0),
            code_bg: hexrgb(0x1b1b1c, 1.0),
            code_banner: hexrgb(0x2c2c2e, 1.0),
            inline_code: hexrgb(0x292929, 1.0),
            skeleton: hexrgb(0xffffff, 0.08),
            mask_1: hexrgb(0x000000, 0.50),
            sidebar_nav_hover: hexrgb(0x2c2c2e, 1.0),
            sidebar_nav_active: hexrgb(0x43454a, 1.0),
            selected_border: hexrgb(0xadb2b8, 1.0),
            switch_thumb_off: hexrgb(0xadb2b8, 1.0),
            doc_preview_bg: hexrgb(0x151517, 1.0),
            file_diff_add_bg: hexrgb(0x1f3124, 1.0),
            file_diff_del_bg: hexrgb(0x3c1f1b, 1.0),
            file_diff_add_text: hexrgb(0x41c977, 1.0),
            file_diff_del_text: hexrgb(0xfa423e, 1.0),
        }
    } else {
        Dsw {
            base: hexrgb(0xffffff, 1.0),
            sidebar: hexrgb(0xf9fafb, 1.0),
            layer_1: hexrgb(0xffffff, 1.0),
            layer_2: hexrgb(0xffffff, 1.0),
            layer_3: hexrgb(0xffffff, 1.0),
            module_platform: hexrgb(0xf5f6f7, 1.0),
            overlay: hexrgb(0xe9ecf2, 1.0),
            input: hexrgb(0xffffff, 1.0),
            elevated_fill: hexrgb(0xffffff, 1.0),
            floating_fill: hexrgb(0xffffff, 1.0),
            floating_hover: hexrgb(0xf1f3f5, 1.0),
            card_fill: hexrgb(0xfafafa, 1.0),
            card_fill_hover: hexrgb(0xf5f5f5, 1.0),
            card_tile_fill: hexrgb(0xffffff, 1.0),
            markdown_tag: hexrgb(0xf1f3f5, 1.0),
            primary_bluish: hexrgb(0x0e3074, 1.0),
            tooltip_bg: hexrgb(0x2c2c2e, 1.0),
            text: hexrgb(0x0f1115, 1.0),
            secondary: hexrgb(0x61666b, 1.0),
            tertiary: hexrgb(0x81858c, 1.0),
            caption: hexrgb(0xadb2b8, 1.0),
            dimmed: hexrgb(0xe1e5ee, 1.0),
            inverted_fg: hexrgb(0xffffff, 1.0),
            inverted_text: hexrgb(0xffffff, 1.0),
            menu_icon: hexrgb(0x353638, 1.0),
            border_l1: hexrgb(0x000000, 0.04),
            border_l2: hexrgb(0x000000, 0.10),
            border_l3: hexrgb(0x000000, 0.12),
            border_l4: hexrgb(0x000000, 0.16),
            hover: hexrgb(0x263148, 0.059),
            active: hexrgb(0x263148, 0.102),
            hover_danger: hexrgb(0xec1313, 0.05),
            brand_primary: hexrgb(0x0f1115, 1.0),
            brand_primary_hover: hexrgb(0x43454a, 1.0),
            blue: hexrgb(0x4176e6, 1.0),
            blue_bg: hexrgb(0xe4edfd, 1.0),
            success: hexrgb(0x22c55e, 1.0),
            success_bg: hexrgb(0xe6faed, 1.0),
            warn: hexrgb(0xf59e0b, 1.0),
            warn_label: hexrgb(0xdd8629, 1.0),
            warn_bg: hexrgb(0xfef5e7, 1.0),
            error: hexrgb(0xec1313, 1.0),
            error_bg: hexrgb(0xec1313, 0.08),
            idle: hexrgb(0xd4d4d4, 1.0),
            toast_bg: hexrgb(0x353638, 1.0),
            toast_label: hexrgb(0xffffff, 1.0),
            bubble: hexrgb(0xedf3fe, 1.0),
            bubble_highlight: hexrgb(0xd3e2ff, 1.0),
            code_bg: hexrgb(0xf9fafb, 1.0),
            code_banner: hexrgb(0xf9fafb, 1.0),
            inline_code: hexrgb(0xfafafa, 1.0),
            skeleton: hexrgb(0x000000, 0.04),
            mask_1: hexrgb(0x000000, 0.24),
            sidebar_nav_hover: hexrgb(0xf1f3f5, 1.0),
            sidebar_nav_active: hexrgb(0xebeef2, 1.0),
            selected_border: hexrgb(0xadb2b8, 1.0),
            switch_thumb_off: hexrgb(0xffffff, 1.0),
            doc_preview_bg: hexrgb(0xebeef2, 1.0),
            file_diff_add_bg: hexrgb(0xe6f4e7, 1.0),
            file_diff_del_bg: hexrgb(0xfce6e2, 1.0),
            file_diff_add_text: hexrgb(0x01a241, 1.0),
            file_diff_del_text: hexrgb(0xba2723, 1.0),
        }
    }
}

/// 基于 `Kit::neutral` 构建 DeepSeek 语义化 `Kit`：统一 Dialog / Menu / Popover / Switch / Checkbox 视觉。
pub fn dsw_kit(dark: bool) -> Kit {
    let d = dsw(dark);
    let mut k = Kit::neutral(dark);

    k.c.page = d.base;
    k.c.bg_base = d.layer_2;
    k.c.bg_deep = d.sidebar;
    k.c.layer_01 = d.layer_1;
    k.c.layer_02 = d.layer_2;
    k.c.layer_03 = d.layer_3;
    k.c.layer_04 = d.elevated_fill;
    k.c.bg_inverse = d.brand_primary;
    k.c.bg_contrast = d.brand_primary;
    k.c.bg_button_neutral = d.elevated_fill;
    k.c.bg_icon_button_contrast = d.brand_primary;
    k.c.bg_accent = d.blue;
    k.c.submit_fg = d.inverted_fg;
    k.c.submit_icon = d.inverted_fg;

    k.c.text_base = d.text;
    k.c.text_muted = d.secondary;
    k.c.text_faint = d.tertiary;
    k.c.text_inverse = d.inverted_fg;
    k.c.text_contrast = d.inverted_fg;
    k.c.text_accent = d.blue;

    k.c.icon_base = d.menu_icon;
    k.c.icon_muted = d.tertiary;
    k.c.icon_faint = d.caption;
    k.c.icon_inverse = d.inverted_fg;
    k.c.icon_contrast = d.inverted_fg;
    k.c.icon_accent = d.blue;

    k.c.border_muted = d.border_l1;
    k.c.border_base = d.border_l2;
    k.c.border_strong = d.border_l3;
    k.c.border_focus = d.blue;

    k.c.hover = d.hover;
    k.c.pressed = d.active;
    k.c.scrim = d.mask_1;

    k.c.success.bg = d.success_bg;
    k.c.success.fg = d.success;
    k.c.success.icon = d.success;
    k.c.success.border = d.success.alpha(0.30);

    k.c.warning.bg = d.warn_bg;
    k.c.warning.fg = d.warn_label;
    k.c.warning.icon = d.warn;
    k.c.warning.border = d.warn.alpha(0.30);

    k.c.danger.bg = d.error_bg;
    k.c.danger.fg = d.error;
    k.c.danger.icon = d.error;
    k.c.danger.border = d.error.alpha(0.30);

    k.c.info.bg = d.blue_bg;
    k.c.info.fg = d.blue;
    k.c.info.icon = d.blue;
    k.c.info.border = d.blue.alpha(0.30);

    k.c.surface_base = d.module_platform;
    k.c.surface_weak = d.module_platform;
    k.c.surface_hover = d.hover;
    k.c.surface_raised = d.layer_2;
    k.c.surface_raised_base = d.layer_1;
    k.c.surface_raised_hover = d.floating_hover;
    k.c.surface_float = d.toast_bg;
    k.c.surface_disabled = d.dimmed;
    k.c.border_weak = d.border_l3;
    k.c.border_hover = d.border_l3;
    k.c.border_active = d.blue;
    k.c.border_disabled = d.border_l1;
    k.c.text_strong = d.text;
    k.c.text_weak = d.secondary;
    k.c.text_invert_strong = d.inverted_fg;
    k.c.icon_weaker = d.caption;
    k.c.std_border = if dark { hexrgb(0x4a4a4e, 1.0) } else { hexrgb(0xd4d7dc, 1.0) };
    k.c.std_icon = d.menu_icon;
    k.c.std_icon_invert = d.inverted_fg;
    k.c.std_icon_strong = d.text;
    k.c.std_text = d.text;

    k.radius = Radius { xs: 4.0, sm: 8.0, md: 12.0, lg: 16.0, xl: 20.0 };
    k.metrics.dialog = Some(DialogMetrics {
        radius: 28.0,
        padding: 20.0,
        title: Some(type_s16(600.0)),
    });
    k.metrics.popup_row = Some(PopupRowMetrics {
        height: 34.0,
        radius: 8.0,
    });
    k.metrics.menu = Some(MenuMetrics {
        padding: 4.0,
        ..MenuMetrics::kit(&k)
    });
    k.metrics.popup_backdrop = Some(PopupBackdrop {
        sigma: 32.0,
        fill_alpha: 1.0,
        fill: Some(if dark {
            hexrgb(0x303136, 0.86)
        } else {
            hexrgb(0xfcfdfe, 0.90)
        }),
    });

    k.motion = k
        .motion
        .hover_motion(rune::Anim::INSTANT, Curve::tween(0.08, DS_EASE))
        .press_motion(rune::Anim::INSTANT, Curve::tween(0.08, DS_EASE));
    k.motion.control = Spring::new(0.10, 0.0);
    k.motion.overlay = Spring::NONE;
    k.motion.disclosure = Spring::new(0.14, 0.0);

    k
}

/// 放宽 `Popover` 宽度的 `Kit`（默认 `Kit::neutral` 上限仅 320px）。
pub fn dsw_kit_popover(dark: bool, min_width: f32, max_width: f32) -> Kit {
    let mut k = dsw_kit(dark);
    k.metrics.popover = Some(rune_kit::PopoverMetrics { min_width, max_width });
    k
}

pub fn type_s24(weight: f32) -> TextStyle {
    TextStyle { size: 24.0, weight, line_height: 32.0, ..type_::BODY }
}

pub fn type_s20(weight: f32) -> TextStyle {
    TextStyle { size: 20.0, weight, line_height: 28.0, ..type_::BODY }
}

pub fn type_s16(weight: f32) -> TextStyle {
    TextStyle { size: 16.0, weight, line_height: 24.0, ..type_::BODY }
}

pub fn type_s14(weight: f32) -> TextStyle {
    TextStyle { size: 14.0, weight, line_height: 22.0, ..type_::BODY }
}

pub fn type_s14_row(weight: f32) -> TextStyle {
    TextStyle { size: 14.0, weight, line_height: 20.0, ..type_::BODY }
}

pub fn type_xs13(weight: f32) -> TextStyle {
    TextStyle { size: 13.0, weight, line_height: 20.0, ..type_::BODY }
}

pub fn type_xxs12(weight: f32) -> TextStyle {
    TextStyle { size: 12.0, weight, line_height: 18.0, ..type_::BODY }
}

pub fn type_t11(weight: f32) -> TextStyle {
    TextStyle { size: 11.0, weight, line_height: 14.0, ..type_::LABEL }
}

pub fn type_t10(weight: f32) -> TextStyle {
    TextStyle { size: 10.0, weight, line_height: 16.0, ..type_::LABEL }
}

pub fn scaled_text(base_size: f32, weight: f32, lh: f32, font_scale: f32) -> TextStyle {
    let delta = font_scale.clamp(10.0, 22.0) - 14.0;
    TextStyle {
        size: ((base_size + delta).max(8.0) * 2.0).round() / 2.0,
        weight,
        line_height: ((lh + delta).max(12.0) * 2.0).round() / 2.0,
        ..type_::BODY
    }
}

static FONT_INTERN: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();

pub fn intern_font_family(name: &str) -> Option<Family> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let map = FONT_INTERN.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().ok()?;
    if let Some(&existing) = guard.get(trimmed) {
        return Some(Family::Named(existing));
    }
    if guard.len() >= 64 {
        return None;
    }
    let leaked: &'static str = Box::leak(trimmed.to_string().into_boxed_str());
    guard.insert(trimmed.to_string(), leaked);
    Some(Family::Named(leaked))
}

pub fn text_style_with_family(mut st: TextStyle, family: &str) -> TextStyle {
    if let Some(f) = intern_font_family(family) {
        st.family = f;
    }
    st
}

pub fn mono_style(size: f32, lh: f32) -> TextStyle {
    TextStyle::new(size, 400.0).mono().lh(lh)
}

pub fn mono_style_custom(size: f32, lh: f32, family: &str) -> TextStyle {
    text_style_with_family(mono_style(size, lh), family)
}
