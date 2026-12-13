fn normalized(text: &str, language: &str) -> String {
    let text: String = text
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(|ch| match ch {
            '０'..='９' => char::from(b'0' + (ch as u32 - '０' as u32) as u8),
            _ => ch,
        })
        .collect();
    if !language.eq_ignore_ascii_case("ja") {
        return text;
    }
    const CLOCK_HOURS: [&str; 25] = [
        "零",
        "一",
        "二",
        "三",
        "四",
        "五",
        "六",
        "七",
        "八",
        "九",
        "十",
        "十一",
        "十二",
        "十三",
        "十四",
        "十五",
        "十六",
        "十七",
        "十八",
        "十九",
        "二十",
        "二十一",
        "二十二",
        "二十三",
        "二十四",
    ];
    let mut result = String::with_capacity(text.len());
    for part in text.split_inclusive('時') {
        if let Some(prefix) = part.strip_suffix('時') {
            let number = prefix.trim_end_matches(['零', '一', '二', '三', '四', '五', '六', '七', '八', '九', '十', '百', '千']);
            let numeral = &prefix[number.len()..];
            if let Some(hour) = CLOCK_HOURS.iter().position(|value| *value == numeral) {
                result.push_str(number);
                result.push_str(&hour.to_string());
                result.push('時');
                continue;
            }
        }
        result.push_str(part);
    }
    result
}

pub(super) struct InterruptPolicy<'a> {
    language: &'a str,
}
impl<'a> InterruptPolicy<'a> {
    pub(super) fn new(language: &'a str) -> Self {
        Self { language: language.split(['-', '_']).next().unwrap_or(language) }
    }
    pub(super) fn confirms(&self, speech: &str, response: &str) -> bool {
        let heard = normalized(speech, self.language);
        let acknowledgement = if self.language.eq_ignore_ascii_case("ja") {
            matches!(heard.as_str(), "" | "はい" | "うん" | "ええ" | "なるほど")
        } else if self.language.eq_ignore_ascii_case("en") {
            matches!(heard.as_str(), "yes" | "yeah" | "mhm")
        } else {
            false
        };
        if heard.is_empty() || acknowledgement {
            return false;
        }
        heard.chars().count() < 4 || !normalized(response, self.language).contains(&heard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locale_specific_acknowledgements() {
        assert!(!InterruptPolicy::new("en-US").confirms("yes", "other"));
        assert!(InterruptPolicy::new("fr").confirms("yes", "other"));
    }
    #[test]
    fn japanese_clock_spellings_do_not_turn_echo_into_an_interruption() {
        let response = "明日の会議は午前9時です。資料をご確認ください。";
        assert!(!InterruptPolicy::new("ja-JP").confirms("明日の会議は午前九時です。", response));
        assert!(!InterruptPolicy::new("ja-JP").confirms("明日の会議は午前９時です。", response));
        assert!(InterruptPolicy::new("ja-JP").confirms("明日の会議は午前十時です。", response));
        assert!(InterruptPolicy::new("ja-JP").confirms("明日の会議は午後九時です。", response));
        assert!(InterruptPolicy::new("ja-JP").confirms("明日の会議は午前三十九時です。", response));
        assert!(!InterruptPolicy::new("ja-JP").confirms("午後二十一時です。", "午後21時です。"));
    }
}
