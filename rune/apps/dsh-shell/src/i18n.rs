//! 中英双语本地化辅助（对标 @deepseek-ai/dsh-client-locale）。
//! 默认保持 `"zh"`，所有中文文案维持原样以兼容 UIA 自动化选择器。

pub(crate) fn is_en(locale: &str) -> bool {
    locale.eq_ignore_ascii_case("en") || locale.to_ascii_lowercase().starts_with("en-")
}

pub(crate) fn tr<'a>(locale: &str, zh: &'a str, en: &'a str) -> &'a str {
    if is_en(locale) { en } else { zh }
}

pub(crate) fn rpc_locale(locale: &str) -> &'static str {
    if is_en(locale) { "en-US" } else { "zh-CN" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_helpers_switch_cleanly_and_default_zh() {
        assert!(!is_en("zh"));
        assert!(!is_en("zh-CN"));
        assert!(is_en("en"));
        assert!(is_en("en-US"));
        assert_eq!(tr("zh", "新会话", "New chat"), "新会话");
        assert_eq!(tr("en", "新会话", "New chat"), "New chat");
        assert_eq!(rpc_locale("zh"), "zh-CN");
        assert_eq!(rpc_locale("en"), "en-US");
    }
}
