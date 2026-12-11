//! Content lines (RFC 5545 §3.1): a name, parameters and a value, escaped and folded so that no
//! input, however hostile, can end a line, add a property or a parameter, or break the file.

use laravel::time::civil::{Date, DateTime};
use laravel::time::{SignedDuration, Timestamp, tz::Offset};

/// One logical line, before folding.
pub(crate) struct Line {
    text: String,
}

impl Line {
    /// A property whose name and parameter names are the writer's own constants.
    pub(crate) fn new(name: &str) -> Self {
        Self {
            text: name.to_owned(),
        }
    }

    /// Adds `;NAME=value`, quoting the value when it holds `:`, `;` or `,`. A parameter value
    /// can't hold a line break, a control character or a double quote, so those are dropped and
    /// `"` becomes `'`.
    pub(crate) fn param(mut self, name: &str, value: &str) -> Self {
        let value: String = value
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| if c == '"' { '\'' } else { c })
            .collect();
        self.text.push(';');
        self.text.push_str(name);
        self.text.push('=');
        if value.contains([':', ';', ',']) {
            self.text.push('"');
            self.text.push_str(&value);
            self.text.push('"');
        } else {
            self.text.push_str(&value);
        }
        self
    }

    /// Ends the line with a TEXT value (§3.3.11), escaped.
    pub(crate) fn text(mut self, value: &str) -> String {
        self.text.push(':');
        escape_into(&mut self.text, value);
        self.text
    }

    /// Ends the line with a TEXT list, such as CATEGORIES, each item escaped.
    pub(crate) fn texts<'a>(mut self, values: impl IntoIterator<Item = &'a str>) -> String {
        self.text.push(':');
        for (i, value) in values.into_iter().enumerate() {
            if i > 0 {
                self.text.push(',');
            }
            escape_into(&mut self.text, value);
        }
        self.text
    }

    /// Ends the line with a value that isn't TEXT: one the writer made (a date, a number, a rule)
    /// or a URI. A URI can't hold control characters or spaces, so those are dropped or encoded.
    pub(crate) fn value(mut self, value: &str) -> String {
        self.text.push(':');
        for c in value.chars() {
            match c {
                ' ' => self.text.push_str("%20"),
                c if c.is_control() => {}
                c => self.text.push(c),
            }
        }
        self.text
    }
}

/// Escapes TEXT: `\`, `;`, `,` and line breaks (CRLF, LF or a lone CR become `\n`). Other control
/// characters aren't allowed in TEXT, so they are dropped; a tab stays.
fn escape_into(out: &mut String, value: &str) {
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push_str("\\n");
            }
            '\n' => out.push_str("\\n"),
            '\t' => out.push('\t'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
}

/// Writes `line` folded at 75 octets, never inside a UTF-8 character, each continuation starting
/// with a space, and ends it with CRLF.
pub(crate) fn fold_into(out: &mut String, line: &str) {
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += c.len_utf8();
    }
    out.push_str("\r\n");
}

pub(crate) fn utc(at: Timestamp) -> String {
    at.strftime("%Y%m%dT%H%M%SZ").to_string()
}

pub(crate) fn local(at: DateTime) -> String {
    at.strftime("%Y%m%dT%H%M%S").to_string()
}

pub(crate) fn date(at: Date) -> String {
    at.strftime("%Y%m%d").to_string()
}

/// A UTC offset as `+HHMM`, or `+HHMMSS` when it has seconds (§3.3.14).
pub(crate) fn offset(offset: Offset) -> String {
    let seconds = offset.seconds();
    let sign = if seconds < 0 { '-' } else { '+' };
    let seconds = seconds.unsigned_abs();
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if rest == 0 {
        format!("{sign}{hours:02}{minutes:02}")
    } else {
        format!("{sign}{hours:02}{minutes:02}{rest:02}")
    }
}

/// A DURATION value (§3.3.6), such as `PT1H30M`, `P1D` or `-PT15M`.
pub(crate) fn duration(duration: SignedDuration) -> String {
    let seconds = duration.as_secs();
    let sign = if seconds < 0 { "-" } else { "" };
    let seconds = seconds.unsigned_abs();
    let (days, hours, minutes, rest) = (
        seconds / 86_400,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60,
    );
    let mut text = format!("{sign}P");
    if days > 0 {
        text.push_str(&format!("{days}D"));
    }
    if hours > 0 || minutes > 0 || rest > 0 || days == 0 {
        text.push('T');
        if hours > 0 {
            text.push_str(&format!("{hours}H"));
        }
        if minutes > 0 {
            text.push_str(&format!("{minutes}M"));
        }
        if rest > 0 || (hours == 0 && minutes == 0) {
            text.push_str(&format!("{rest}S"));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folded(line: &str) -> String {
        let mut out = String::new();
        fold_into(&mut out, line);
        out
    }

    #[test]
    fn text_is_escaped_so_it_stays_one_value() {
        let line = Line::new("SUMMARY").text("a\\b;c,d\r\ne\rf\ng\u{0}h\u{1b}i\tj");
        assert_eq!(line, "SUMMARY:a\\\\b\\;c\\,d\\ne\\nf\\nghi\tj");
    }

    #[test]
    fn hostile_text_cant_end_the_line() {
        for attack in [
            "Launch\r\nATTENDEE:mailto:evil@example.com",
            "Launch\rATTENDEE:mailto:evil@example.com",
            "Launch\nEND:VEVENT\nBEGIN:VEVENT",
            "Launch\u{85}X-NEL:1",
            "Launch\u{b}\u{c}X:1",
        ] {
            let line = Line::new("SUMMARY").text(attack);
            assert!(
                !line.contains(['\r', '\n', '\u{85}', '\u{b}', '\u{c}']),
                "{line:?}"
            );
        }
    }

    #[test]
    fn parameter_values_cant_add_parameters_or_lines() {
        let line = Line::new("ATTENDEE")
            .param("CN", "\"x\";ROLE=CHAIR;X=\"y\"")
            .value("mailto:a@example.com");
        assert_eq!(
            line,
            "ATTENDEE;CN=\"'x';ROLE=CHAIR;X='y'\":mailto:a@example.com"
        );

        let line = Line::new("ATTENDEE")
            .param("CN", "Ann\r\nX-INJECTED:1")
            .value("mailto:a@example.com");
        assert_eq!(line, "ATTENDEE;CN=\"AnnX-INJECTED:1\":mailto:a@example.com");

        let plain = Line::new("ATTENDEE")
            .param("CN", "Ann Lee")
            .value("mailto:a@example.com");
        assert_eq!(plain, "ATTENDEE;CN=Ann Lee:mailto:a@example.com");
    }

    #[test]
    fn uris_cant_end_the_line() {
        let line = Line::new("URL").value("https://example.com/a b\r\nX-INJECTED:1");
        assert_eq!(line, "URL:https://example.com/a%20bX-INJECTED:1");
    }

    #[test]
    fn lines_fold_at_75_octets_on_character_boundaries() {
        let long = format!("DESCRIPTION:{}", "é".repeat(100));
        let out = folded(&long);
        for physical in out.split("\r\n").filter(|line| !line.is_empty()) {
            assert!(
                physical.len() <= 75,
                "{} octets: {physical}",
                physical.len()
            );
        }
        let unfolded = out.trim_end_matches("\r\n").replace("\r\n ", "");
        assert_eq!(unfolded, long);

        assert_eq!(folded(&"x".repeat(75)), format!("{}\r\n", "x".repeat(75)));
        assert_eq!(
            folded(&"x".repeat(76)),
            format!("{}\r\n x\r\n", "x".repeat(75))
        );
        let emoji = format!("SUMMARY:{}", "🎉".repeat(30));
        assert_eq!(
            folded(&emoji).trim_end().replace("\r\n ", ""),
            emoji,
            "four-octet characters stay whole"
        );
    }

    #[test]
    fn durations_and_offsets() {
        assert_eq!(duration(SignedDuration::from_mins(-15)), "-PT15M");
        assert_eq!(duration(SignedDuration::from_hours(1)), "PT1H");
        assert_eq!(duration(SignedDuration::from_hours(24)), "P1D");
        assert_eq!(duration(SignedDuration::from_secs(90_061)), "P1DT1H1M1S");
        assert_eq!(duration(SignedDuration::ZERO), "PT0S");
        assert_eq!(offset(Offset::constant(-5)), "-0500");
        assert_eq!(offset(Offset::from_seconds(19_800).unwrap()), "+0530");
        assert_eq!(offset(Offset::from_seconds(-1_095).unwrap()), "-001815");
    }
}
