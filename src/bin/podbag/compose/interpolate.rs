use super::{Result, files::FileError};
use std::collections::BTreeMap;
use std::env;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::Chars;
use yaml_serde::Value;

#[derive(Default)]
pub(super) struct Environment(BTreeMap<String, String>);

impl Environment {
    pub fn load(dir: &Path, files: &[PathBuf]) -> Result<Self> {
        let mut vars = Self::default();
        if files.is_empty() {
            match vars.read(&dir.join(".env"), true) {
                Ok(()) => return Ok(vars),
                Err(error) => return Err(error),
            }
        }
        for path in files {
            match vars.read(path, false) {
                Ok(()) => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(vars)
    }

    fn read(&mut self, path: &Path, optional: bool) -> Result<()> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if optional && error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(source) => {
                return Err(FileError {
                    path: path.into(),
                    source: source.into(),
                }
                .into());
            }
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let assignment = match line.strip_prefix("export ") {
                Some(rest) => rest.trim_start(),
                None => line,
            };
            let (name, raw) = match assignment.split_once('=') {
                Some((name, raw)) if !name.trim().is_empty() => (name.trim(), raw.trim()),
                _ => return Err(format!("{}: expected NAME=VALUE", path.display()).into()),
            };
            let value = match self.env_value(raw) {
                Ok(value) => value,
                Err(source) => {
                    return Err(FileError {
                        path: path.into(),
                        source,
                    }
                    .into());
                }
            };
            self.0.insert(name.into(), value);
        }
        Ok(())
    }

    fn env_value(&self, raw: &str) -> Result<String> {
        let mut chars = raw.chars();
        let quote = match chars.next() {
            Some(quote @ ('\'' | '"')) => quote,
            _ => {
                let value = match raw.split_once(" #") {
                    Some((value, _)) => value.trim_end(),
                    None => raw,
                };
                return self.expand(value, 32);
            }
        };
        let mut text = String::new();
        loop {
            match chars.next() {
                Some(c) if c == quote => {
                    let rest = chars.as_str().trim_start();
                    if !rest.is_empty() && !rest.starts_with('#') {
                        return Err("unexpected text after quoted value".into());
                    }
                    return match quote {
                        '\'' => Ok(text),
                        _ => self.expand(&text, 32),
                    };
                }
                Some('\\') => match chars.next() {
                    Some(c) if c == quote || c == '\\' => text.push(c),
                    Some('n') if quote == '"' => text.push('\n'),
                    Some('r') if quote == '"' => text.push('\r'),
                    Some('t') if quote == '"' => text.push('\t'),
                    Some(c) => {
                        text.push('\\');
                        text.push(c);
                    }
                    None => return Err("trailing backslash in quoted value".into()),
                },
                Some(c) => text.push(c),
                None => return Err("unterminated quoted value".into()),
            }
        }
    }

    pub fn lookup(&self, key: &str) -> Result<Option<String>> {
        match env::var(key) {
            Ok(value) => Ok(Some(value)),
            Err(env::VarError::NotPresent) => Ok(self.0.get(key).cloned()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn interpolate(&self, value: &mut Value) -> Result<()> {
        match value {
            Value::Mapping(map) => map.values_mut().try_for_each(|v| self.interpolate(v)),
            Value::Sequence(seq) => seq.iter_mut().try_for_each(|v| self.interpolate(v)),
            Value::String(text) if text.contains('$') => match self.expand(text, 32) {
                Ok(expanded) => {
                    *text = expanded;
                    Ok(())
                }
                Err(error) => Err(error),
            },
            _ => Ok(()),
        }
    }

    fn expand(&self, text: &str, depth: u8) -> Result<String> {
        let mut chars = text.chars();
        let mut out = String::with_capacity(text.len());
        loop {
            match chars.next() {
                None => return Ok(out),
                Some('$') => (),
                Some(ch) => {
                    out.push(ch);
                    continue;
                }
            }
            let (first, braced) = match chars.next() {
                Some('$') => {
                    out.push('$');
                    continue;
                }
                Some('{') => match chars.next() {
                    Some(first) if first == '_' || first.is_ascii_alphabetic() => (first, true),
                    _ => return Err("invalid variable name after ${".into()),
                },
                Some(first) if first == '_' || first.is_ascii_alphabetic() => (first, false),
                Some(other) => {
                    out.push('$');
                    out.push(other);
                    continue;
                }
                None => {
                    out.push('$');
                    return Ok(out);
                }
            };
            let mut name = String::from(first);
            while chars
                .as_str()
                .starts_with(|c: char| c == '_' || c.is_ascii_alphanumeric())
            {
                match chars.next() {
                    Some(c) => name.push(c),
                    None => break,
                }
            }
            match self.variable(&name, braced, &mut chars, depth) {
                Ok(value) => out.push_str(&value),
                Err(error) => return Err(error),
            }
        }
    }

    fn variable(
        &self,
        name: &str,
        braced: bool,
        chars: &mut Chars<'_>,
        depth: u8,
    ) -> Result<String> {
        let value = match self.lookup(name) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let operator = match braced {
            true => chars.next(),
            false => None,
        };
        let (colon, op) = match operator {
            None if braced => return Err(format!("unterminated interpolation for {name}").into()),
            None | Some('}') => {
                return match value {
                    Some(text) => Ok(text),
                    None => match writeln!(
                        io::stderr().lock(),
                        "podbag compose: {name} is unset, using an empty string"
                    ) {
                        Ok(()) => Ok(String::new()),
                        Err(error) => Err(error.into()),
                    },
                };
            }
            Some(':') => (true, chars.next()),
            other => (false, other),
        };
        let op = match op {
            Some(op @ ('-' | '+' | '?')) => op,
            _ => return Err(format!("invalid interpolation for {name}").into()),
        };
        let word = match operand(chars) {
            Ok(word) => word,
            Err(error) => return Err(error),
        };
        match (op, value.filter(|s| !colon || !s.is_empty())) {
            ('+', None) => return Ok(String::new()),
            ('-' | '?', Some(value)) => return Ok(value),
            _ => (),
        }
        let next = match depth.checked_sub(1) {
            Some(next) => next,
            None => return Err("variable interpolation nested too deeply".into()),
        };
        match self.expand(&word, next) {
            Ok(message) if op == '?' => {
                Err(format!("required variable {name} is missing: {message}").into())
            }
            result => result,
        }
    }
}

fn operand(chars: &mut Chars<'_>) -> Result<String> {
    let mut word = String::new();
    let mut braces = 0u32;
    for ch in chars {
        braces = match ch {
            '}' => match braces.checked_sub(1) {
                Some(n) => n,
                None => return Ok(word),
            },
            '{' => match braces.checked_add(1) {
                Some(n) => n,
                None => return Err("too many nested braces".into()),
            },
            _ => braces,
        };
        word.push(ch);
    }
    Err("unterminated variable interpolation".into())
}
