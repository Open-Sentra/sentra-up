use super::{
    registry::Registry,
    terminal::{clean, Color, Role},
};
use crate::catalog;
use clap::{Arg, Command, ValueHint};
use rustyline::{
    completion::{Completer, Pair},
    highlight::{CmdKind, Highlighter},
    hint::Hinter,
    validate::Validator,
    Context, Helper,
};
use std::{borrow::Cow, path::Path};

pub(super) struct Syntax {
    pub registry: std::rc::Rc<Registry>,
    pub color: Color,
}

// Only the final word can be unfinished. Track its original byte offset while
// decoding shell quoting, including the restricted escapes inside double quotes.
fn words(input: &str) -> (Vec<String>, usize, String) {
    let mut done = Vec::new();
    let mut word = String::new();
    let mut start = 0;
    let mut active = false;
    let mut quote = None;
    let mut chars = input.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if !active {
            start = i;
            active = true;
        }
        match (quote, c) {
            (None, ' ' | '\t' | '\n') => {
                if start != i {
                    done.push(std::mem::take(&mut word));
                }
                active = false;
                start = i + c.len_utf8();
            }
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            (None, '\\') => {
                if let Some((_, c)) = chars.next() {
                    word.push(c);
                }
            }
            (Some('"'), '\\')
                if chars
                    .peek()
                    .is_some_and(|(_, x)| matches!(x, '"' | '\\' | '$' | '`' | '\n')) =>
            {
                if let Some((_, c)) = chars.next() {
                    if c != '\n' {
                        word.push(c);
                    }
                }
            }
            _ => word.push(c),
        }
    }
    (done, start, word)
}

fn path_candidates(prefix: &str) -> Vec<String> {
    if clean(prefix) != prefix {
        return vec![];
    }
    let (base, leaf) = prefix
        .rsplit_once('/')
        .map_or(("", prefix), |(dir, leaf)| (&prefix[..dir.len() + 1], leaf));
    let dir = if base.is_empty() {
        Path::new(".")
    } else {
        Path::new(base)
    };
    let Ok(entries) = dir.read_dir() else {
        return vec![];
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if !name.starts_with(leaf)
                || (name.starts_with('.') && !leaf.starts_with('.'))
                || clean(&name) != name
            {
                return None;
            }
            Some(format!(
                "{base}{name}{}",
                if e.path().is_dir() { "/" } else { "" }
            ))
        })
        .collect()
}
fn values(arg: &Arg, prefix: &str, paths: bool) -> Vec<String> {
    if arg.get_id() == "component" {
        return catalog::ENGINES
            .iter()
            .map(|e| e.id.to_owned())
            .chain(std::iter::once("all".into()))
            .collect();
    }
    let enums = arg.get_possible_values();
    if !enums.is_empty() {
        return enums
            .into_iter()
            .filter(|v| !v.is_hide_set())
            .map(|v| v.get_name().to_string())
            .collect();
    }
    if paths
        && matches!(
            arg.get_value_hint(),
            ValueHint::AnyPath | ValueHint::FilePath | ValueHint::DirPath
        )
    {
        return path_candidates(prefix);
    }
    vec![]
}
fn flag<'a>(cmd: &'a Command, s: &str) -> Option<&'a Arg> {
    let name = s.strip_prefix("--")?.split('=').next()?;
    cmd.get_arguments().find(|a| a.get_long() == Some(name))
}
impl Syntax {
    fn candidates(&self, line: &str, pos: usize, paths: bool) -> (usize, Vec<Pair>) {
        let Some(input) = line.get(..pos) else {
            return (pos, vec![]);
        };
        let (previous, mut start, prefix) = words(input);
        let mut names = vec![];
        // Global source/output options can precede the subcommand.
        let mut cmd = None;
        let mut expecting = None;
        let mut position = 0;
        let mut literal = false;
        let mut help = false;
        let mut local = None;
        for token in &previous {
            if expecting.take().is_some() {
                continue;
            }
            if !literal && token == "--" {
                literal = true;
                continue;
            }
            if !literal && token.starts_with('-') {
                if let Some(arg) = flag(cmd.unwrap_or(&self.registry.parser), token) {
                    if arg.get_action().takes_values() && !token.contains('=') {
                        expecting = Some(arg);
                    }
                }
                continue;
            }
            if cmd.is_none() && local.is_none() && !help {
                if token == "help" {
                    help = true;
                    continue;
                }
                if !self
                    .registry
                    .names()
                    .any(|n| n == token || n.split_once(' ').is_some_and(|(v, _)| v == token))
                {
                    return (pos, vec![]);
                }
                cmd = self.registry.parser.find_subcommand(token);
                if cmd.is_none() {
                    local = Some(token.as_str());
                }
            } else {
                position += 1;
            }
        }
        let current = cmd.unwrap_or(&self.registry.parser);
        if !literal && expecting.is_none() && prefix.starts_with("--") {
            if let Some((key, value)) = prefix.split_once('=') {
                names = flag(current, key)
                    .map(|a| values(a, value, paths))
                    .unwrap_or_default();
                // A complete assignment can be quoted as one shell word.
                names = names.into_iter().map(|v| format!("{key}={v}")).collect();
            } else {
                names = current
                    .get_arguments()
                    .filter(|a| !a.is_hide_set())
                    .filter_map(|a| a.get_long().map(|s| format!("--{s}")))
                    .collect();
            }
        } else if let Some(arg) = expecting {
            names = values(arg, &prefix, paths);
        } else if let Some(verb) = local {
            if position == 0 {
                names = self
                    .registry
                    .names()
                    .filter_map(|n| n.split_once(' '))
                    .filter(|(v, _)| *v == verb)
                    .map(|(_, v)| v.to_owned())
                    .collect();
            }
        } else if help && position > 0 {
            if let Some(topic) = previous.last() {
                names = self
                    .registry
                    .names()
                    .filter_map(|n| n.split_once(' '))
                    .filter(|(v, _)| v == topic)
                    .map(|(_, v)| v.to_owned())
                    .collect();
            }
        } else if cmd.is_none() {
            names = self
                .registry
                .names()
                .map(|n| n.split(' ').next().unwrap_or(n).to_owned())
                .collect();
        } else if let Some(arg) = current.get_positionals().nth(position) {
            names = values(arg, &prefix, paths);
        }
        names.sort();
        names.dedup();
        // A bare quote is not part of the decoded prefix. Requote the whole word
        // on replacement so paths with spaces still reach the original parser.
        let suffix = line[pos..].split_whitespace().next().unwrap_or("");
        let mid = line[pos..]
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace());
        let mut result = Vec::new();
        for name in names.into_iter().filter(|n| n.starts_with(&prefix)) {
            let mut replacement = shell_words::quote(&name).into_owned();
            if mid {
                if let Some(valid) = replacement.strip_suffix(suffix) {
                    replacement = valid.into();
                } else {
                    continue;
                }
            }
            result.push(Pair {
                display: name,
                replacement,
            });
        }
        if prefix.is_empty() && result.is_empty() {
            start = pos;
        }
        (start, result)
    }
    pub fn remember(&self, line: &str) -> bool {
        // Persist only public command words. In particular, never save a shell
        // comment, which the tokenizer may omit from its returned arguments.
        if line.len() > 4096
            || line.starts_with(' ')
            || !line
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b" ._-+=".contains(&c))
        {
            return false;
        }
        let Ok(words) = shell_words::split(line) else {
            return false;
        };
        let mut tokens = words.iter();
        let Some(first) = tokens.next() else {
            return false;
        };
        if !self
            .registry
            .names()
            .any(|n| n.split(' ').next() == Some(first))
        {
            return false;
        }
        while let Some(w) = tokens.next() {
            if w == "--version" || w.starts_with("--version=") {
                let value = w
                    .strip_prefix("--version=")
                    .or_else(|| tokens.next().map(String::as_str));
                if !value.is_some_and(|v| catalog::valid_version(v).is_ok()) {
                    return false;
                }
            } else if !self.registry.names().any(|n| n.split(' ').any(|t| t == w))
                && catalog::engine(w).is_err()
                && !matches!(
                    w.as_str(),
                    "all"
                        | "--from"
                        | "release"
                        | "source"
                        | "--help"
                        | "--url"
                        | "--full"
                        | "--service"
                        | "--dry-run"
                        | "check"
                        | "apply"
                )
            {
                return false;
            }
        }
        true
    }
}
impl Helper for Syntax {}
impl Validator for Syntax {
    fn validate(
        &self,
        ctx: &mut rustyline::validate::ValidationContext<'_>,
    ) -> rustyline::Result<rustyline::validate::ValidationResult> {
        use rustyline::validate::ValidationResult;
        Ok(
            if ctx.input().chars().any(|c| c.is_control() && c != '\t') {
                ValidationResult::Invalid(Some("  Remove the control character.".into()))
            } else {
                ValidationResult::Valid(None)
            },
        )
    }
}
impl Completer for Syntax {
    type Candidate = Pair;
    fn complete(
        &self,
        line: &str,
        pos: usize,
        _: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        Ok(self.candidates(line, pos, true))
    }
}
impl Hinter for Syntax {
    type Hint = String;
    fn hint(&self, line: &str, pos: usize, _: &Context<'_>) -> Option<String> {
        if pos != line.len() || line.ends_with(char::is_whitespace) || line.is_empty() {
            return None;
        }
        let (start, names) = self.candidates(line, pos, false);
        if names.len() != 1 {
            return None;
        }
        names[0]
            .replacement
            .strip_prefix(&line[start..])
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    }
}
impl Highlighter for Syntax {
    fn highlight<'a>(&self, line: &'a str, _: usize) -> Cow<'a, str> {
        let mut text = String::new();
        for (i, word) in line.split_inclusive(char::is_whitespace).enumerate() {
            let token = word.trim_end();
            let role = if i == 0 {
                if self
                    .registry
                    .names()
                    .any(|n| n.split(' ').next() == Some(token))
                {
                    Role::Accent
                } else if self.registry.names().any(|n| n.starts_with(token)) {
                    Role::Secondary
                } else {
                    Role::Warn
                }
            } else if token.starts_with('-') {
                Role::Accent
            } else if catalog::engine(token).is_ok() || token == "all" {
                Role::Brand
            } else {
                Role::Secondary
            };
            text.push_str(&self.color.paint(role, &clean(token)));
            text.push_str(&clean(&word[token.len()..].replace('\t', " ")));
        }
        Cow::Owned(text)
    }
    fn highlight_char(&self, _: &str, _: usize, _: CmdKind) -> bool {
        true
    }
    fn highlight_prompt<'b, 's: 'b, 'p: 'b>(&'s self, p: &'p str, _: bool) -> Cow<'b, str> {
        Cow::Owned(self.color.paint(Role::Accent, p))
    }
    fn highlight_hint<'h>(&self, h: &'h str) -> Cow<'h, str> {
        Cow::Owned(self.color.paint(Role::Secondary, h))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_paths_and_empty_values() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("sample 📦 package");
        std::fs::create_dir(&folder).unwrap();
        let s = Syntax {
            registry: Registry::new().into(),
            color: Color::Plain,
        };
        let input = format!("install '{}/sample 📦 p", tmp.path().display());
        let (start, items) = s.candidates(&input, input.len(), true);
        assert_eq!(items.len(), 1);
        let completed = format!("{}{}", &input[..start], items[0].replacement);
        assert_eq!(
            shell_words::split(&completed).unwrap()[1],
            format!("{}/", folder.display())
        );
        assert!(s.candidates("run file -- ", 12, true).1.is_empty());
        assert!(s
            .candidates("get --from ", 11, true)
            .1
            .iter()
            .any(|p| p.display == "source"));
    }
    #[test]
    fn contexts() {
        let s = Syntax {
            registry: Registry::new().into(),
            color: Color::Plain,
        };
        for (input, expected) in [
            ("ge", "get"),
            ("get phy", "physics"),
            ("get physics --fr", "--from"),
            ("get physics --from re", "release"),
            ("status ca", "cartograph"),
            ("help ins", "install-policy"),
            ("open w", "web"),
            ("get 'phy", "physics"),
            ("--source-root '📦 sources' status ca", "cartograph"),
            ("get --from=re", "--from=release"),
        ] {
            assert!(
                s.candidates(input, input.len(), true)
                    .1
                    .iter()
                    .any(|p| p.display == expected),
                "{input}"
            );
        }
        assert!(s.candidates("unknown ", 8, false).1.is_empty());
        assert!(s.candidates("📦", 1, false).1.is_empty());
        let (start, v) = s.candidates("get physics", 6, false);
        assert_eq!(start, 4);
        assert_eq!(v[0].replacement, "ph");
        assert!(!s.remember("run file -- secret"));
        assert!(!s.remember("get --token fake"));
        assert!(s.remember("get physics --from release"));
        assert!(s.remember("build web --version 0.6.13"));
        assert!(s.remember("prepare web --from source --version=1.2.3"));
        assert!(!s.remember("status all # private note"));
        assert!(!s.remember("build web --version invalid"));
    }
}
