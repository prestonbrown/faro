//! A reader for the few RON shapes COSMIC's theme files use: named fields,
//! nested parentheses, quoted strings, `"#RRGGBBAA"` colors (version 2) and
//! `(red: .., green: .., blue: ..)` colors (version 1).

use egui::Color32;

/// The text of the field at `path`, from a RON value that starts with `(`.
/// `["component", "hover"]` finds `hover` inside `component`.
pub fn field<'a>(ron: &'a str, path: &[&str]) -> Option<&'a str> {
    let mut body = ron.trim_start().strip_prefix('(')?;
    let mut found = None;
    for name in path {
        let value = fields(body).find_map(|(key, value)| (key == *name).then_some(value))?;
        found = Some(value);
        body = value.strip_prefix('(').unwrap_or("");
    }
    found
}

/// The `name: value` pairs of one parenthesized body, up to its closing `)`.
fn fields(body: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = body;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.starts_with(')') || rest.is_empty() {
            return None;
        }
        let colon = rest.find(':')?;
        let key = rest[..colon].trim();
        let after = rest[colon + 1..].trim_start();
        let len = value_len(after)?;
        rest = &after[len..];
        Some((key, &after[..len]))
    })
}

/// Length of the value at the start of `text`: a string, a balanced
/// parenthesized group, or a bare token.
fn value_len(text: &str) -> Option<usize> {
    match text.chars().next()? {
        '"' => Some(text[1..].find('"')? + 2),
        '(' => {
            let mut depth = 0usize;
            let mut in_string = false;
            for (at, c) in text.char_indices() {
                match c {
                    '"' => in_string = !in_string,
                    '(' if !in_string => depth += 1,
                    ')' if !in_string => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(at + 1);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        _ => Some(text.find([',', ')', '\n']).unwrap_or(text.len())),
    }
}

/// A color value: `"#RRGGBB"`, `"#RRGGBBAA"` or `(red: .., green: .., blue: .., alpha: ..)`.
/// Alpha is 255 when the value has none.
pub fn color(value: &str) -> Option<Color32> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix("\"#") {
        let channel = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
        let alpha = channel(6).unwrap_or(255);
        return Some(Color32::from_rgba_unmultiplied(
            channel(0)?,
            channel(2)?,
            channel(4)?,
            alpha,
        ));
    }
    let channel = |name: &str| -> Option<u8> {
        let float: f32 = field(value, &[name])?.trim().parse().ok()?;
        Some((float.clamp(0.0, 1.0) * 255.0).round() as u8)
    };
    let alpha = channel("alpha").unwrap_or(255);
    Some(Color32::from_rgba_unmultiplied(
        channel("red")?,
        channel("green")?,
        channel("blue")?,
        alpha,
    ))
}

/// The color at `path`.
pub fn color_at(ron: &str, path: &[&str]) -> Option<Color32> {
    color(field(ron, path)?)
}

/// The first number of a tuple such as `(8.0, 8.0, 8.0, 8.0)`, or of a bare number.
pub fn first_number(value: &str) -> Option<f32> {
    let value = value.trim().trim_start_matches('(');
    value[..value.find([',', ')']).unwrap_or(value.len())]
        .trim()
        .parse()
        .ok()
}

/// The string at `path`, without its quotes.
pub fn string_at<'a>(ron: &'a str, path: &[&str]) -> Option<&'a str> {
    field(ron, path)?.trim().strip_prefix('"')?.strip_suffix('"')
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTAINER: &str = "(\n    base: \"#102030FF\",\n    component: (\n        base: \"#405060FF\",\n        hover: \"#010203FF\",\n        on: \"#FFFFFFFF\",\n    ),\n    divider: \"#525252FF\",\n    on: \"#0A0B0CFF\",\n)";

    #[test]
    fn a_path_names_the_field_at_its_own_depth() {
        let rgb = |path: &[&str]| color_at(CONTAINER, path).map(|c| (c.r(), c.g(), c.b()));
        assert_eq!(rgb(&["base"]), Some((0x10, 0x20, 0x30)));
        assert_eq!(rgb(&["component", "base"]), Some((0x40, 0x50, 0x60)));
        assert_eq!(rgb(&["component", "on"]), Some((0xff, 0xff, 0xff)));
        assert_eq!(rgb(&["on"]), Some((0x0a, 0x0b, 0x0c)));
        assert_eq!(rgb(&["hover"]), None);
        assert_eq!(rgb(&["component", "divider"]), None);
    }

    #[test]
    fn version_one_float_colors_and_alpha_parse() {
        let ron = "(base: (red: 1.0, green: 0.5, blue: 0.0, alpha: 0.5))";
        assert_eq!(
            color_at(ron, &["base"]),
            Some(Color32::from_rgba_unmultiplied(255, 128, 0, 128))
        );
        assert_eq!(
            color("\"#11223344\""),
            Some(Color32::from_rgba_unmultiplied(0x11, 0x22, 0x33, 0x44))
        );
        assert_eq!(color("\"#112233\""), Some(Color32::from_rgb(0x11, 0x22, 0x33)));
    }

    #[test]
    fn malformed_colors_are_rejected() {
        assert_eq!(color("\"#FFA\""), None);
        assert_eq!(color("\"#GG0000FF\""), None);
        assert_eq!(color("(red: 1.0, green: 0.0)"), None);
    }

    #[test]
    fn strings_numbers_and_tuples() {
        let ron = "(\n    family: \"Open Sans\",\n    weight: Normal,\n    radius_s: (8.0, 4.0, 4.0, 4.0),\n    nested: (note: \"a ) b\"),\n    after: 3,\n)";
        assert_eq!(string_at(ron, &["family"]), Some("Open Sans"));
        assert_eq!(first_number(field(ron, &["radius_s"]).unwrap()), Some(8.0));
        assert_eq!(field(ron, &["after"]), Some("3"));
        assert_eq!(string_at(ron, &["weight"]), None);
    }
}
