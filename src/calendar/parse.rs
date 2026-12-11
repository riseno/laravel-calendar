//! Reading iCalendar text back: content lines into components and properties. It reads what other
//! calendars send (an RSVP reply) and what this package wrote (in tests).

use crate::Error;

/// A component of iCalendar text, such as `VCALENDAR`, `VEVENT` or `VALARM`, with its properties
/// and the components inside it.
///
/// ```
/// let calendar = laravel_calendar::parse("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Launch\\, day 1\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")?;
///
/// assert_eq!(calendar.events()[0].get("SUMMARY"), Some("Launch, day 1"));
/// # Ok::<(), laravel_calendar::Error>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Component {
    /// The component's name, in capitals: `VEVENT`.
    pub name: String,
    pub properties: Vec<Property>,
    pub components: Vec<Self>,
}

/// A property: its name in capitals, its parameters, and its value, with TEXT escapes undone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    /// Each parameter's name, in capitals, and value, without its quotes.
    pub params: Vec<(String, String)>,
    pub value: String,
}

impl Component {
    /// The value of the first property named `name`, such as `SUMMARY`.
    ///
    /// ```
    /// let calendar = laravel_calendar::parse("BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nEND:VCALENDAR\r\n")?;
    /// assert_eq!(calendar.get("METHOD"), Some("REQUEST"));
    /// # Ok::<(), laravel_calendar::Error>(())
    /// ```
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.all(name)
            .next()
            .map(|property| property.value.as_str())
    }

    /// Every property named `name`, such as each `ATTENDEE`.
    ///
    /// ```
    /// let calendar = laravel_calendar::parse("BEGIN:VEVENT\r\nATTENDEE:mailto:a@example.com\r\nATTENDEE:mailto:b@example.com\r\nEND:VEVENT\r\n")?;
    /// assert_eq!(calendar.all("ATTENDEE").count(), 2);
    /// # Ok::<(), laravel_calendar::Error>(())
    /// ```
    pub fn all(&self, name: &str) -> impl Iterator<Item = &Property> {
        self.properties
            .iter()
            .filter(move |property| property.name.eq_ignore_ascii_case(name))
    }

    /// The `VEVENT`s in this component and the components inside it.
    ///
    /// ```
    /// let calendar = laravel_calendar::parse("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")?;
    /// assert_eq!(calendar.events().len(), 1);
    /// # Ok::<(), laravel_calendar::Error>(())
    /// ```
    #[must_use]
    pub fn events(&self) -> Vec<&Self> {
        let mut events = Vec::new();
        for component in &self.components {
            if component.name == "VEVENT" {
                events.push(component);
            }
            events.extend(component.events());
        }
        events
    }
}

impl Property {
    /// The value of the parameter `name`, such as `PARTSTAT` or `TZID`.
    ///
    /// ```
    /// let calendar = laravel_calendar::parse("BEGIN:VEVENT\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:a@example.com\r\nEND:VEVENT\r\n")?;
    /// let attendee = calendar.all("ATTENDEE").next().unwrap();
    /// assert_eq!(attendee.param("partstat"), Some("ACCEPTED"));
    /// # Ok::<(), laravel_calendar::Error>(())
    /// ```
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(param, _)| param.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Reads iCalendar text into its outermost component, usually `VCALENDAR`. Lines may end in CRLF
/// or LF and be folded with a space or a tab.
///
/// ```
/// let calendar = laravel_calendar::parse("BEGIN:VCALENDAR\r\nX-WR-CALNAME:Te\r\n am\r\nEND:VCALENDAR\r\n")?;
/// assert_eq!(calendar.get("X-WR-CALNAME"), Some("Team"));
/// # Ok::<(), laravel_calendar::Error>(())
/// ```
///
/// # Errors
///
/// Fails when the text doesn't start with `BEGIN`, a component isn't closed, or a line has no
/// `:`; the message gives the line.
pub fn parse(text: &str) -> Result<Component, Error> {
    let unfolded = text
        .replace("\r\n ", "")
        .replace("\r\n\t", "")
        .replace("\n ", "")
        .replace("\n\t", "");
    let mut stack: Vec<Component> = Vec::new();
    let mut done = None;
    for (number, line) in unfolded
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
    {
        let fail = |reason: &str| Error::Parse {
            reason: format!("line {} ({line:?}) {reason}", number + 1),
        };
        if done.is_some() {
            return Err(fail("comes after the calendar ended"));
        }
        let property = property(line).ok_or_else(|| fail("isn't a property: it has no `:`"))?;
        if property.name == "BEGIN" {
            stack.push(Component {
                name: property.value.to_ascii_uppercase(),
                ..Component::default()
            });
            continue;
        }
        let Some(current) = stack.last_mut() else {
            return Err(fail("comes before any BEGIN"));
        };
        if property.name == "END" {
            if !current.name.eq_ignore_ascii_case(&property.value) {
                return Err(fail(&format!(
                    "ends {} inside {}",
                    property.value, current.name
                )));
            }
            let finished = stack.pop().expect("a component is open");
            match stack.last_mut() {
                Some(parent) => parent.components.push(finished),
                None => done = Some(finished),
            }
            continue;
        }
        current.properties.push(property);
    }
    done.ok_or_else(|| Error::Parse {
        reason: match stack.last() {
            Some(open) => format!("{} isn't closed with END:{}", open.name, open.name),
            None => "it's empty".to_owned(),
        },
    })
}

/// `NAME *(";" param) ":" value`, with quoted parameter values that may hold `;`, `:` and `,`.
fn property(line: &str) -> Option<Property> {
    let mut rest = line;
    let end = rest.find([';', ':'])?;
    let name = rest[..end].trim().to_ascii_uppercase();
    rest = &rest[end..];
    let mut params = Vec::new();
    while let Some(after) = rest.strip_prefix(';') {
        let equals = after.find('=')?;
        let param = after[..equals].to_ascii_uppercase();
        let mut value = String::new();
        let mut quoted = false;
        let mut end = after.len();
        for (i, c) in after[equals + 1..].char_indices() {
            match c {
                '"' => quoted = !quoted,
                ';' | ':' if !quoted => {
                    end = equals + 1 + i;
                    break;
                }
                c => value.push(c),
            }
        }
        params.push((param, value));
        rest = &after[end..];
    }
    let value = rest.strip_prefix(':')?;
    Some(Property {
        name,
        params,
        value: unescape(value),
    })
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_nest_and_properties_keep_their_parameters() {
        let calendar = parse(
            "BEGIN:VCALENDAR\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nATTENDEE;CN=\"Lee, Ann\";PARTSTAT=ACCEPTED:mailto:ann@example.com\r\nDESCRIPTION:one\\ntwo\\; three\\\\\r\nBEGIN:VALARM\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        )
        .unwrap();
        let event = calendar.events()[0];
        let attendee = event.all("ATTENDEE").next().unwrap();
        assert_eq!(attendee.param("CN"), Some("Lee, Ann"));
        assert_eq!(attendee.param("PARTSTAT"), Some("ACCEPTED"));
        assert_eq!(attendee.value, "mailto:ann@example.com");
        assert_eq!(event.get("DESCRIPTION"), Some("one\ntwo; three\\"));
        assert_eq!(event.components[0].get("TRIGGER"), Some("-PT15M"));
    }

    #[test]
    fn broken_text_says_where() {
        for (text, says) in [
            ("", "empty"),
            ("SUMMARY:x\r\n", "before any BEGIN"),
            ("BEGIN:VCALENDAR\r\nSUMMARY\r\nEND:VCALENDAR\r\n", "line 2"),
            (
                "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nEND:VCALENDAR\r\n",
                "ends VCALENDAR inside VEVENT",
            ),
            ("BEGIN:VCALENDAR\r\n", "isn't closed"),
        ] {
            let error = parse(text).unwrap_err().to_string();
            assert!(error.contains(says), "{text:?}: {error}");
        }
    }
}
