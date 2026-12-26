use std::io::IsTerminal;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const PINK: &str = "\x1b[38;5;175m";
pub const PINK_DIM: &str = "\x1b[38;5;132m";
pub const OK: &str = "\x1b[38;5;78m";
pub const WARN: &str = "\x1b[38;5;214m";
pub const ERR: &str = "\x1b[38;5;197m";

pub fn paint(text: &str, color: &str) -> String {
    if color_enabled() {
        format!("{color}{text}{RESET}")
    } else {
        text.to_string()
    }
}

fn color_enabled() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

fn unicode_enabled() -> bool {
    matches!(
        std::env::var("PIXIE_UNICODE")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "on" | "true" | "yes" | "unicode"
    )
}

pub fn term_width() -> usize {
    crossterm::terminal::size()
        .ok()
        .map(|(width, _)| usize::from(width).saturating_sub(1))
        .filter(|value| *value >= 20)
        .or_else(|| {
            std::env::var("COLUMNS")
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
                .map(|value| value.saturating_sub(1))
                .filter(|value| *value >= 20)
        })
        .unwrap_or(79)
        .clamp(20, 120)
}

pub fn box_text(lines: &[String], title: &str, subtitle: Option<&str>, width: usize) -> String {
    box_text_mode(lines, title, subtitle, width, unicode_enabled())
}

pub fn selection_marker() -> &'static str {
    if unicode_enabled() {
        "►"
    } else {
        ">"
    }
}

fn box_text_mode(
    lines: &[String],
    title: &str,
    subtitle: Option<&str>,
    width: usize,
    unicode: bool,
) -> String {
    let width = width.clamp(20, 120);
    let inner = width.saturating_sub(4);
    let (left, right, horizontal, vertical, marker, soft) = if unicode {
        ('╭', '╮', '─', '│', "✦", '·')
    } else {
        ('+', '+', '-', '|', "*", '-')
    };

    let mut output = Vec::new();
    let heading = display_text_mode(title, unicode);
    let heading = fit_text(&heading, inner.saturating_sub(4), unicode);
    let label = format!(" {marker} {heading} {marker} ");
    let label_width = UnicodeWidthStr::width(label.as_str()).min(width.saturating_sub(2));
    let fill = width.saturating_sub(2).saturating_sub(label_width);
    let lead = format!("{left}{}", horizontal.to_string().repeat(fill / 2));
    let tail = format!("{}{right}", horizontal.to_string().repeat(fill - fill / 2));
    output.push(format!(
        "{}{}{}",
        paint(&lead, PINK_DIM),
        paint(&format!("{BOLD}{label}"), PINK),
        paint(&tail, PINK_DIM)
    ));

    if let Some(subtitle) = subtitle {
        let subtitle = display_text_mode(subtitle, unicode);
        for row in wrap_line(&subtitle, inner) {
            output.push(render_body_row(&row, inner, vertical, Some(PINK_DIM)));
        }
        output.push(render_body_row(
            &soft.to_string().repeat(inner),
            inner,
            vertical,
            Some(PINK_DIM),
        ));
    }

    for line in lines {
        let style = match line.chars().next() {
            Some('✓') => Some(OK),
            Some('✗') => Some(ERR),
            Some('▶' | '►' | '>') => Some(PINK),
            _ => None,
        };
        let line = display_text_mode(line, unicode);
        for row in wrap_line(&line, inner) {
            output.push(render_body_row(&row, inner, vertical, style));
        }
    }

    let bottom = format!(
        "{}{}{}",
        if unicode { '╰' } else { '+' },
        horizontal.to_string().repeat(width.saturating_sub(2)),
        if unicode { '╯' } else { '+' }
    );
    output.push(paint(&bottom, PINK_DIM));
    output.join("\n")
}

fn render_body_row(text: &str, inner: usize, vertical: char, style: Option<&str>) -> String {
    let used = UnicodeWidthStr::width(text);
    let padding = inner.saturating_sub(used);
    let row = format!("{vertical} {text}{}{vertical}", " ".repeat(padding + 1));
    style.map(|color| paint(&row, color)).unwrap_or(row)
}

fn display_text_mode(text: &str, unicode: bool) -> String {
    if unicode {
        return strip_ansi(text);
    }
    [
        ("╭", "+"),
        ("╮", "+"),
        ("╰", "+"),
        ("╯", "+"),
        ("─", "-"),
        ("│", "|"),
        ("├", "+"),
        ("┤", "+"),
        ("✦", "*"),
        ("✓", "+"),
        ("✗", "x"),
        ("▶", ">"),
        ("►", ">"),
        ("◀", "<"),
        ("▰", "#"),
        ("█", "#"),
        ("░", "-"),
        ("·", "."),
        ("—", "-"),
        ("→", "->"),
        ("↑", "^"),
        ("↓", "v"),
        ("•", "*"),
        ("…", "..."),
        ("↔", "<->"),
        ("↕", "<->"),
    ]
    .iter()
    .fold(strip_ansi(text), |text, (from, to)| text.replace(from, to))
}

fn strip_ansi(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for character in chars.by_ref() {
                if ('@'..='~').contains(&character) {
                    break;
                }
            }
        } else if !character.is_control() {
            output.push(character);
        }
    }
    output
}

fn fit_text(text: &str, width: usize, unicode: bool) -> String {
    if UnicodeWidthStr::width(text) <= width {
        return text.to_string();
    }
    let ellipsis = if unicode { "…" } else { "..." };
    let ellipsis_width = UnicodeWidthStr::width(ellipsis);
    if width <= ellipsis_width {
        return ".".repeat(width);
    }
    let mut output = String::new();
    let mut used = 0;
    for character in text.chars() {
        let character_width = UnicodeWidthChar::width(character).unwrap_or(0);
        if used + character_width + ellipsis_width > width {
            break;
        }
        output.push(character);
        used += character_width;
    }
    output.push_str(ellipsis);
    output
}

fn wrap_line(text: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut used = 0usize;
    for character in text.chars() {
        let character_width = UnicodeWidthChar::width(character).unwrap_or(0);
        if used > 0 && used + character_width > width {
            rows.push(std::mem::take(&mut row));
            used = 0;
        }
        row.push(character);
        used += character_width;
    }
    if !row.is_empty() || rows.is_empty() {
        rows.push(row);
    }
    rows
}

pub fn tui_line_endings(text: &str) -> String {
    text.replace('\n', "\r\n")
}

pub fn banner(title: &str, subtitle: &str) {
    println!();
    println!("{}", box_text(&[], title, Some(subtitle), term_width()));
    println!();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_has_shared_ascii_default_and_pink_theme() {
        let text = box_text_mode(&["wifi".into()], "Ether", Some("status"), 48, false);
        let plain = strip_ansi(&text);
        assert!(plain.contains("* Ether *"), "{plain:?}");
        assert!(plain.contains("status"));
        assert!(plain.contains("wifi"));
        assert!(plain.starts_with('+'));
        assert!(plain.ends_with('+'));
        assert!(text
            .lines()
            .all(|line| UnicodeWidthStr::width(strip_ansi(line).as_str()) == 48));
    }

    #[test]
    fn unicode_mode_uses_rounded_frames() {
        assert_eq!(display_text_mode("wifi · up", false), "wifi . up");
        let text = box_text_mode(&["wifi · up".into()], "Ether", None, 48, true);
        let plain = strip_ansi(&text);
        assert!(plain.starts_with('╭'));
        assert!(plain.contains("wifi · up"));
        assert!(!plain.contains('\x1b'));
        assert!(text
            .lines()
            .all(|line| UnicodeWidthStr::width(strip_ansi(line).as_str()) == 48));
    }

    #[test]
    fn title_only_panels_have_no_extra_divider() {
        let text = box_text_mode(&["body".into()], "wifi", None, 32, false);
        let lines: Vec<_> = text.lines().map(|line| strip_ansi(line)).collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("* wifi *"));
        assert!(lines[1].contains("body"));
    }

    #[test]
    fn frames_stay_within_narrow_and_wide_terminal_widths() {
        for width in [20, 32, 48, 88, 119] {
            for unicode in [false, true] {
                let text = box_text_mode(
                    &["▶ Vanguarda  39%  ███░░".into(), "café界".into()],
                    "Ether",
                    Some("status"),
                    width,
                    unicode,
                );
                assert!(text
                    .lines()
                    .all(|line| UnicodeWidthStr::width(strip_ansi(line).as_str()) == width));
            }
        }
    }

    #[test]
    fn ansi_is_removed_before_padding() {
        assert_eq!(strip_ansi("\x1b[32mOK\x1b[0m"), "OK");
    }

    #[test]
    fn wraps_wide_characters_by_terminal_columns() {
        let rows = wrap_line("a界b", 3);
        assert_eq!(rows, vec!["a界", "b"]);
    }

    #[test]
    fn raw_tty_rows_use_carriage_return_line_feed() {
        assert_eq!(tui_line_endings("first\nsecond"), "first\r\nsecond");
        assert_eq!(tui_line_endings("one\ntwo\n"), "one\r\ntwo\r\n");
    }
}
