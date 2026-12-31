use crate::prefs::CandidateItem;
use crate::settings::CustomPhraseEntry;
use chrono::{Datelike, Local, Timelike, Weekday};

fn weekday_cn(w: Weekday) -> &'static str {
    match w {
        Weekday::Mon => "星期一",
        Weekday::Tue => "星期二",
        Weekday::Wed => "星期三",
        Weekday::Thu => "星期四",
        Weekday::Fri => "星期五",
        Weekday::Sat => "星期六",
        Weekday::Sun => "星期日",
    }
}

/// Strictly whitelisted template expansion (zero script execution).
pub fn expand_phrase_template(tpl: &str) -> String {
    if !tpl.contains('$') {
        return tpl.to_string();
    }
    let now = Local::now();
    tpl.replace("$year", &format!("{:04}", now.year()))
        .replace("$month", &format!("{:02}", now.month()))
        .replace("$day", &format!("{:02}", now.day()))
        .replace("$hour", &format!("{:02}", now.hour()))
        .replace("$minute", &format!("{:02}", now.minute()))
        .replace("$second", &format!("{:02}", now.second()))
        .replace("$weekday", weekday_cn(now.weekday()))
}

/// Returns matching custom phrase candidates `(1-based rank, CandidateItem)` for `raw_input`.
pub fn match_custom_phrases(
    entries: &[CustomPhraseEntry],
    raw_input: &str,
) -> Vec<(usize, CandidateItem)> {
    if raw_input.is_empty() || entries.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(usize, CandidateItem)> = entries
        .iter()
        .filter(|e| e.enabled && !e.abbr.is_empty() && !e.text.is_empty() && e.abbr.eq_ignore_ascii_case(raw_input))
        .map(|e| {
            let expanded = expand_phrase_template(&e.text);
            (
                e.rank.max(1) as usize,
                CandidateItem {
                    text: expanded,
                    comment: String::new(),
                    kind: "custom_phrase".into(),
                    is_pinned: false,
                },
            )
        })
        .collect();
    hits.sort_by_key(|(rank, _)| *rank);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_date_and_symbol_custom_phrases() {
        let entries = vec![
            CustomPhraseEntry { abbr: "rq".into(), rank: 1, text: "$year-$month-$day".into(), enabled: true, updated_at_ms: 0 },
            CustomPhraseEntry { abbr: "aerfa".into(), rank: 1, text: "α".into(), enabled: true, updated_at_ms: 0 },
            CustomPhraseEntry { abbr: "off".into(), rank: 1, text: "hidden".into(), enabled: false, updated_at_ms: 0 },
        ];
        let rq = match_custom_phrases(&entries, "rq");
        assert_eq!(rq.len(), 1);
        assert_eq!(rq[0].1.text.len(), 10);
        assert_eq!(match_custom_phrases(&entries, "aerfa")[0].1.text, "α");
        assert!(match_custom_phrases(&entries, "off").is_empty());
    }
}
