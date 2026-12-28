// 独立的汉字、数字可以复用字形。保留拉丁单词内部的字距和连字，
// 带组合符、变体选择符、双向文字或其他复杂脚本的行交给浏览器整体排版。
pub fn text_runs(mut text: &str, split: bool) -> impl Iterator<Item = &str> {
    let simple = split
        && text.len() <= 192
        && text.chars().all(|c| {
            c.is_ascii_graphic()
                || c == ' '
                || is_han(c)
                || matches!(c, '、' | '。' | '，' | '：' | '！' | '？' | '·')
        });
    std::iter::from_fn(move || {
        let first = text.chars().next()?;
        let length = if !simple {
            text.len()
        } else if is_han(first) || first.is_ascii_digit() {
            first.len_utf8()
        } else {
            text.find(|c: char| is_han(c) || c.is_ascii_digit())
                .unwrap_or(text.len())
        };
        let (run, rest) = text.split_at(length);
        text = rest;
        Some(run)
    })
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_runs_preserve_order_and_latin_words() {
        assert_eq!(
            text_runs("任务 Office 42", true).collect::<Vec<_>>(),
            ["任", "务", " Office ", "4", "2"]
        );
        assert_eq!(text_runs("123", true).collect::<Vec<_>>(), ["1", "2", "3"]);
        assert_eq!(text_runs("123", false).collect::<Vec<_>>(), ["123"]);
        assert_eq!(
            text_runs("工单：123", true).collect::<String>(),
            "工单：123"
        );
        assert_eq!(text_runs("", true).count(), 0);
    }

    #[test]
    fn shaped_and_long_lines_are_indivisible() {
        for line in [
            "第1名👩‍💻",
            "设置e\u{301}",
            "任务12مرحبا",
            "中文\u{fe00}12",
            "任务 1️⃣",
            &"中".repeat(100),
        ] {
            assert_eq!(text_runs(line, true).collect::<Vec<_>>(), [line]);
        }
    }
}
