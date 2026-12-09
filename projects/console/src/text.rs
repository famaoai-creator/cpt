//! Panels as text: what `cpt-console show` prints, and what a TUI starts from. Columns are
//! measured by display width (CJK counts two).

use crate::model::{Panel, View};
use serde_json::Value;

/// Display width of a character (wide East Asian: 2).
fn cw(c: char) -> usize {
    let u = c as u32;
    if c.is_control() {
        0
    } else if (0x1100..=0x115F).contains(&u)
        || (0x2E80..=0xA4CF).contains(&u)
        || (0xAC00..=0xD7A3).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFE30..=0xFE4F).contains(&u)
        || (0xFF00..=0xFF60).contains(&u)
        || (0xFFE0..=0xFFE6).contains(&u)
        || (0x1F300..=0x1FAFF).contains(&u)
        || (0x20000..=0x3FFFD).contains(&u)
    {
        2
    } else {
        1
    }
}

pub fn width(s: &str) -> usize {
    s.chars().map(cw).sum()
}

/// `s` cut to `w` columns (with … when cut) and padded to exactly `w`.
pub fn fit(s: &str, w: usize) -> String {
    let s = s.replace(['\n', '\t'], " ");
    if width(&s) <= w {
        return format!("{s}{}", " ".repeat(w - width(&s)));
    }
    let mut out = String::new();
    let mut n = 0;
    for c in s.chars() {
        if n + cw(c) + 1 > w {
            break;
        }
        n += cw(c);
        out.push(c);
    }
    out.push('…');
    n += 1;
    format!("{out}{}", " ".repeat(w.saturating_sub(n)))
}

/// A cell as text, by its column's kind.
pub fn cell(v: &Value, kind: &str) -> String {
    match (v, kind) {
        (Value::Null, _) => "—".into(),
        (Value::Number(n), "ratio") => n
            .as_f64()
            .map(|r| format!("{:.0}%", r * 100.0))
            .unwrap_or_default(),
        (Value::Number(n), "tokens") => n.as_f64().map(tokens).unwrap_or_default(),
        (Value::String(s), "time") => s
            .replace('T', " ")
            .trim_end_matches('Z')
            .chars()
            .take(16)
            .collect(),
        (Value::String(s), _) => s.clone(),
        (Value::Number(n), _) => n.to_string(),
        (Value::Bool(b), _) => if *b { "yes" } else { "no" }.into(),
        (other, _) => other.to_string(),
    }
}

fn tokens(n: f64) -> String {
    if n >= 1e6 {
        format!("{:.1}M", n / 1e6)
    } else if n >= 1e3 {
        format!("{:.0}k", n / 1e3)
    } else {
        format!("{n:.0}")
    }
}

fn mark(tone: Option<&str>, unicode: bool) -> &'static str {
    match (tone, unicode) {
        (Some("bad"), true) => "●",
        (Some("warn"), true) => "▲",
        (Some("ok"), true) => "✓",
        (Some("info"), true) => "·",
        (Some("bad"), false) => "!",
        (Some("warn"), false) => "^",
        (Some("ok"), false) => "+",
        _ => " ",
    }
}

/// The panel as lines of at most `w` columns.
pub fn render(p: &Panel, w: usize, unicode: bool) -> Vec<String> {
    let w = w.max(30);
    let mut out = Vec::new();
    let badge = p.badge.map(|b| format!(" ({b})")).unwrap_or_default();
    let rule = if unicode { "─" } else { "-" };
    let head = format!("{}{} ", p.title, badge);
    out.push(format!(
        "{head}{}",
        rule.repeat(w.saturating_sub(width(&head)))
    ));
    if let Some(hint) = &p.hint {
        out.push(format!("  {}", fit(hint, w.saturating_sub(2)).trim_end()));
    }
    match &p.view {
        View::Table {
            columns,
            rows,
            empty,
        } => {
            if rows.is_empty() {
                out.push(format!("  {}", empty.as_deref().unwrap_or("—")));
            } else {
                let texts: Vec<Vec<String>> = rows
                    .iter()
                    .map(|r| {
                        columns
                            .iter()
                            .map(|c| cell(r.cells.get(&c.key).unwrap_or(&Value::Null), &c.kind))
                            .collect()
                    })
                    .collect();
                let mut ws: Vec<usize> = columns
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        texts
                            .iter()
                            .map(|t| width(&t[i]))
                            .max()
                            .unwrap_or(0)
                            .max(width(&c.label))
                            .min(40)
                    })
                    .collect();
                // Shrink the widest columns until the row fits.
                let room = w.saturating_sub(2 + columns.len());
                while ws.iter().sum::<usize>() > room {
                    let (i, m) = ws
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, x)| **x)
                        .map(|(i, m)| (i, *m))
                        .unwrap_or((0, 0));
                    if m <= 4 {
                        break;
                    }
                    ws[i] = m - 1;
                }
                out.push(
                    format!(
                        "  {}",
                        columns
                            .iter()
                            .zip(&ws)
                            .map(|(c, w)| fit(&c.label, *w))
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                    .trim_end()
                    .to_owned(),
                );
                for (r, t) in rows.iter().zip(&texts) {
                    out.push(
                        format!(
                            "{} {}",
                            mark(r.tone.as_deref(), unicode),
                            t.iter()
                                .zip(&ws)
                                .map(|(x, w)| fit(x, *w))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                        .trim_end()
                        .to_owned(),
                    );
                }
            }
        }
        View::Tiles { tiles } => {
            for t in tiles {
                out.push(format!(
                    "{} {}  {}",
                    mark(t.tone.as_deref(), unicode),
                    fit(&t.label, 24),
                    cell(&t.value, "number")
                ));
            }
        }
        View::List { items, empty } => {
            if items.is_empty() {
                out.push(format!("  {}", empty.as_deref().unwrap_or("—")));
            }
            for i in items {
                let b = if i.badges.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", i.badges.join(", "))
                };
                out.push(
                    fit(
                        &format!("{} {}{b}", mark(i.tone.as_deref(), unicode), i.title),
                        w,
                    )
                    .trim_end()
                    .to_owned(),
                );
                if let Some(s) = &i.subtitle {
                    out.push(fit(&format!("    {s}"), w).trim_end().to_owned());
                }
            }
        }
        View::Board { lanes, empty } => {
            if lanes.iter().all(|l| l.items.is_empty()) {
                out.push(format!("  {}", empty.as_deref().unwrap_or("—")));
            }
            for l in lanes.iter().filter(|l| !l.items.is_empty()) {
                out.push(format!("{} {} ({})", mark(l.tone.as_deref(), unicode), l.title, l.items.len()));
                for i in &l.items {
                    let b = if i.badges.is_empty() { String::new() } else { format!(" [{}]", i.badges.join(", ")) };
                    out.push(fit(&format!("    {} {}{b}", mark(i.tone.as_deref(), unicode), i.title), w).trim_end().to_owned());
                    if let Some(s) = i.subtitle.as_deref().filter(|s| !s.is_empty()) {
                        out.push(fit(&format!("      {s}"), w).trim_end().to_owned());
                    }
                }
            }
        }
        View::Timeline { events, empty } => {
            if events.is_empty() {
                out.push(format!("  {}", empty.as_deref().unwrap_or("—")));
            }
            for e in events {
                let line = format!(
                    "{} {}  {}{}",
                    mark(e.tone.as_deref(), unicode),
                    cell(&Value::String(e.time.clone()), "time"),
                    e.title,
                    e.body
                        .as_deref()
                        .map(|b| format!("  {b}"))
                        .unwrap_or_default()
                );
                out.push(fit(&line, w).trim_end().to_owned());
            }
        }
        View::Calendar { entries, empty } => {
            if entries.is_empty() {
                out.push(format!("  {}", empty.as_deref().unwrap_or("—")));
            }
            let mut day = String::new();
            for e in entries {
                let d = e.start.get(..10).unwrap_or_default();
                if d != day {
                    day = d.to_owned();
                    out.push(format!("  {day}"));
                }
                let time = e.start.get(11..16).unwrap_or("");
                let b = if e.badges.is_empty() {
                    String::new()
                } else {
                    format!("  [{}]", e.badges.join("] ["))
                };
                let line = format!(
                    "{} {:5} {}{b}",
                    mark(e.tone.as_deref(), unicode),
                    time,
                    e.title
                );
                out.push(fit(&format!("  {line}"), w).trim_end().to_owned());
            }
        }
        View::Text { text } => out.extend(text.lines().map(|l| format!("  {l}"))),
        View::Error { message, hint } => {
            out.push(format!("{} {message}", mark(Some("bad"), unicode)));
            if let Some(h) = hint {
                out.push(format!("  {h}"));
            }
        }
        View::A2ui { text, components } => match text {
            Some(t) => out.extend(t.lines().map(|l| format!("  {l}"))),
            None => out.push(format!("  ({} components: open the GUI)", components.len())),
        },
        View::Custom(m) => out.push(format!(
            "  {}",
            fit(&Value::Object(m.clone()).to_string(), w.saturating_sub(2))
        )),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_characters_take_two_columns() {
        assert_eq!(width("会社a"), 5);
        assert_eq!(fit("会社の作業", 6), "会社… ");
        assert_eq!(width(&fit("会社の作業", 6)), 6);
        assert_eq!(fit("ab", 4), "ab  ");
        assert_eq!(cell(&serde_json::json!(0.81), "ratio"), "81%");
        assert_eq!(cell(&serde_json::json!(152000), "tokens"), "152k");
    }

    #[test]
    fn a_panel_hint_is_shown_in_the_text_face_too() {
        let p: Panel = serde_json::from_value(serde_json::json!({
            "schema": crate::model::SCHEMA,
            "title": "Documents",
            "hint": "replace the placeholders before running",
            "view": { "type": "text", "text": "body" }
        }))
        .unwrap();
        let lines = render(&p, 60, true);
        assert!(lines.iter().any(|l| l.contains("replace the placeholders")));
    }
}
