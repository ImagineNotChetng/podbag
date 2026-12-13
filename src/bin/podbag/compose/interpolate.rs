use super::{Result, files::FileError};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::env;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::Chars;
use yaml_serde::{Mapping, Value};

#[derive(Default)]
pub(super) struct Environment<'a> {
    values: BTreeMap<String, String>,
    project: Option<&'a BTreeMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum EnvFile {
    Path(PathBuf),
    Options {
        path: PathBuf,
        required: Option<bool>,
        #[serde(default)]
        format: Format,
    },
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Format {
    #[default]
    Compose,
    Raw,
}

impl Environment<'_> {
    pub fn load(dir: &Path, files: &[PathBuf]) -> Result<Self> {
        let mut vars = Self::default();
        if files.is_empty() {
            match vars.read(&dir.join(".env"), true, Format::Compose) {
                Ok(()) => return Ok(vars),
                Err(error) => return Err(error),
            }
        }
        for path in files {
            match vars.read(path, false, Format::Compose) {
                Ok(()) => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(vars)
    }

    pub fn service(&self, dir: &Path, files: &[EnvFile], environment: &mut Mapping) -> Result<()> {
        let mut vars = Environment {
            values: BTreeMap::new(),
            project: Some(&self.values),
        };
        for file in files {
            let (path, optional, format) = match file {
                EnvFile::Path(path) => (path, false, Format::Compose),
                EnvFile::Options {
                    path,
                    required,
                    format,
                } => (path, *required == Some(false), *format),
            };
            if path.as_os_str().is_empty() {
                return Err("env_file path is empty".into());
            }
            match vars.read(&dir.join(path), optional, format) {
                Ok(()) => continue,
                Err(error) => return Err(error),
            }
        }
        for (name, value) in vars.values {
            environment
                .entry(name.into())
                .or_insert(Value::String(value));
        }
        Ok(())
    }

    fn read(&mut self, path: &Path, optional: bool, format: Format) -> Result<()> {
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
            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let assignment = match (format, line.strip_prefix("export ")) {
                (Format::Compose, Some(rest)) => rest.trim_start(),
                _ => line,
            };
            let (name, raw) = match assignment.split_once('=') {
                Some((name, raw)) => (name.trim(), Some(raw)),
                None if self.project.is_some() => (assignment.trim(), None),
                None => return Err(format!("{}: expected NAME=VALUE", path.display()).into()),
            };
            if name.is_empty() || name.contains(char::is_whitespace) || name.contains('\0') {
                return Err(format!("{}: invalid variable name", path.display()).into());
            }
            let value = match (format, raw) {
                (_, None) => {
                    self.values.remove(name);
                    continue;
                }
                (Format::Raw, Some(raw)) => Ok(raw.to_owned()),
                (Format::Compose, Some(raw)) => self.env_value(raw.trim()),
            };
            let value = match value {
                Ok(value) => value,
                Err(source) => {
                    return Err(FileError {
                        path: path.into(),
                        source,
                    }
                    .into());
                }
            };
            self.values.insert(name.into(), value);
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
        let defaults = match self.project {
            Some(project) => match self.values.get(key) {
                Some(value) => return Ok(Some(value.clone())),
                None => project,
            },
            None => &self.values,
        };
        match env::var(key) {
            Ok(value) => Ok(Some(value)),
            Err(env::VarError::NotPresent) => Ok(defaults.get(key).cloned()),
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
