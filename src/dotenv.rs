//! The `.env` file. Values are read literally, so a password works as it is
//! written, and an error names a line but never shows what is on it.

use std::collections::HashMap;

/// Reads `NAME=value` lines. Blank lines and `#` comments are skipped, and
/// `export` may come first. A value ends at the end of its line or at a
/// comment (` #`); one pair of quotes around it is removed.
pub fn parse(text: &str) -> Result<HashMap<String, String>, String> {
    let mut vars = HashMap::new();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, value) = line
            .strip_prefix("export ")
            .unwrap_or(line)
            .split_once('=')
            .map(|(name, value)| (name.trim(), value.trim()))
            .filter(|(name, _)| !name.is_empty() && !name.contains(char::is_whitespace))
            .ok_or_else(|| format!(".env: line {} is not NAME=value", index + 1))?;
        let value = quoted(value).unwrap_or_else(|| without_comment(value).to_owned());
        vars.insert(name.to_owned(), value);
    }
    Ok(vars)
}

/// The text between a value's quotes. In double quotes a backslash keeps the
/// next character. None when the value is not one quoted text, such as a
/// password that only starts with an apostrophe.
fn quoted(value: &str) -> Option<String> {
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let mut text = String::new();
    let mut chars = value[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quote == '"' => text.push(chars.next()?),
            c if c == quote => {
                let rest = chars.as_str().trim_start();
                return (rest.is_empty() || rest.starts_with('#')).then_some(text);
            }
            c => text.push(c),
        }
    }
    None
}

fn without_comment(value: &str) -> &str {
    if value.starts_with('#') {
        return "";
    }
    let ends = [value.find(" #"), value.find("\t#")];
    let end = ends.into_iter().flatten().min().unwrap_or(value.len());
    value[..end].trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_literal() {
        for (line, want) in [
            ("P=my pass phrase", "my pass phrase"),
            ("P=p$w0rd", "p$w0rd"),
            ("P='tis", "'tis"),
            ("P=a=b#c", "a=b#c"),
            ("  export P = x  ", "x"),
            ("P=x # note", "x"),
            ("P=x\t# viewer #1", "x"),
            ("P=# note", ""),
            ("P=", ""),
            ("P='a # b' # note", "a # b"),
            (r#"P="a \"b\" \\ c""#, r#"a "b" \ c"#),
            (r"P='a\b'", r"a\b"),
            ("P='a'b", "'a'b"),
            ("P=\"open", "\"open"),
            ("\u{feff}P=x\r\n", "x"),
        ] {
            assert_eq!(parse(line).unwrap()["P"], want, "{line:?}");
        }
    }

    #[test]
    fn a_bad_line_is_named_but_not_shown() {
        for text in [
            "A=1\n\nsecret words\n",
            "A=1\n\nse cret=x",
            "A=1\n\n=secret",
        ] {
            assert_eq!(parse(text).unwrap_err(), ".env: line 3 is not NAME=value");
        }
    }
}
