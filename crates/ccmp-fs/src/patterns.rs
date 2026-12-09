use std::borrow::Cow;

/// Read a comma- or newline-separated list of shell exclusion patterns.
/// Separators inside balanced alternatives, character classes, or an escape
/// remain part of the pattern.
pub fn parse_exclusion_patterns(input: &str) -> Vec<String> {
    fn trim_pattern(pattern: &str) -> &str {
        pattern.trim_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
    }

    let tokens: Vec<_> = syntax_tokens(input).collect();
    let mut ends = vec![0; tokens.len()];
    let mut opens = Vec::new();
    for (index, &(_, token)) in tokens.iter().enumerate() {
        if token == b'{' {
            opens.push(index);
        } else if token == b'}'
            && let Some(open) = opens.pop()
        {
            ends[open] = index + 1;
        }
    }

    let mut patterns = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while let Some(&(at, token)) = tokens.get(index) {
        if ends[index] != 0 {
            index = ends[index];
            continue;
        }
        if matches!(token, b',' | b'\r' | b'\n') {
            let pattern = trim_pattern(&input[start..at]);
            if !pattern.is_empty() {
                patterns.push(pattern.to_owned());
            }
            start = at + 1;
        }
        index += 1;
    }
    let pattern = trim_pattern(&input[start..]);
    if !pattern.is_empty() {
        patterns.push(pattern.to_owned());
    }
    patterns
}

// Return byte positions of ASCII punctuation outside escapes and classes.
// The first class member can be a literal `]`, including in a negated class.
fn syntax_tokens(input: &str) -> impl Iterator<Item = (usize, u8)> + '_ {
    let bytes = input.as_bytes();
    let last_bracket = bytes.iter().rposition(|&byte| byte == b']');
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(&byte) = bytes.get(at) {
            let index = at;
            at += 1;
            match byte {
                b'\\' => at += 1,
                b'[' => {
                    let after_first =
                        at + 1 + usize::from(matches!(bytes.get(at), Some(b'!' | b'^')));
                    if last_bracket.is_some_and(|end| end >= after_first)
                        && let Some(end) =
                            bytes[after_first..].iter().position(|&byte| byte == b']')
                    {
                        at = after_first + end + 1;
                    }
                }
                b'{' | b'}' | b',' | b'\r' | b'\n' | b'/' => return Some((index, byte)),
                _ => {}
            }
        }
        None
    })
}

#[derive(Default)]
pub(super) struct Exclusions {
    files: Vec<FilenamePattern>,
    directories: Vec<FilenamePattern>,
    paths: Vec<RelativePattern>,
}

impl Exclusions {
    pub(super) fn extend(&mut self, pattern: &str, ignore_case: bool) {
        if pattern.contains('{')
            && pattern.contains('/')
            && let Some(relative) =
                RelativePattern::with_component_alternatives(pattern, ignore_case)
        {
            self.paths.push(relative);
            return;
        }
        for pattern in expand_braces(pattern) {
            let mut separators = syntax_tokens(&pattern)
                .filter_map(|(index, token)| (token == b'/').then_some(index));
            match separators.next() {
                None => {
                    drop(separators);
                    self.files.push(FilenamePattern::new(pattern, ignore_case));
                }
                Some(at) if at + 1 == pattern.len() => self
                    .directories
                    .push(FilenamePattern::new(pattern[..at].to_owned(), ignore_case)),
                Some(first) => {
                    let mut parts = Vec::new();
                    let mut start = 0;
                    for separator in std::iter::once(first).chain(separators) {
                        parts.push(PathComponent::new(&pattern[start..separator], ignore_case));
                        start = separator + 1;
                    }
                    let directories_only = start == pattern.len();
                    if !directories_only {
                        parts.push(PathComponent::new(&pattern[start..], ignore_case));
                    }
                    self.paths.push(RelativePattern {
                        parts,
                        directories_only,
                    });
                }
            }
        }
    }

    pub(super) fn matches_name(&self, name: &str, directory: bool) -> bool {
        let patterns = if directory {
            &self.directories
        } else {
            &self.files
        };
        patterns.iter().any(|pattern| pattern.matches(name))
    }

    pub(super) fn matches_path(&self, path: &str, directory: bool) -> bool {
        self.paths
            .iter()
            .any(|pattern| pattern.matches(path, directory))
    }
}

struct RelativePattern {
    parts: Vec<PathComponent>,
    directories_only: bool,
}

enum PathComponent {
    AnyDepth,
    Name(FilenamePattern),
}

impl PathComponent {
    fn new(part: &str, ignore_case: bool) -> Self {
        if part == "**" {
            Self::AnyDepth
        } else {
            Self::Name(FilenamePattern::new(part.to_owned(), ignore_case))
        }
    }
}

impl RelativePattern {
    fn with_component_alternatives(pattern: &str, ignore_case: bool) -> Option<Self> {
        // Escapes and classes can affect how separators are recognized after
        // expansion. Keep the full-pattern compiler for those cases.
        if pattern.contains(['[', '\\']) {
            return None;
        }
        let mut depth = 0usize;
        let mut start = 0;
        let mut components = Vec::new();
        for (at, token) in syntax_tokens(pattern) {
            match token {
                b'{' => depth += 1,
                b'}' => depth = depth.checked_sub(1)?,
                b'/' if depth == 0 => {
                    components.push(&pattern[start..at]);
                    start = at + 1;
                }
                b'/' => return None,
                _ => {}
            }
        }
        if depth != 0 || components.is_empty() {
            return None;
        }
        let directories_only = start == pattern.len();
        if !directories_only {
            components.push(&pattern[start..]);
        }
        if components.len() < 2 {
            return None;
        }

        let mut parts = Vec::with_capacity(components.len());
        for (index, component) in components.iter().enumerate() {
            let mut choices = expand_braces(component);
            if !directories_only
                && index + 1 == components.len()
                && choices.iter().any(String::is_empty)
            {
                // An empty final choice makes the preceding slash terminal
                // and can even turn this rule into a directory basename.
                return None;
            }
            let part = if choices.iter().any(|choice| choice == "**") {
                PathComponent::AnyDepth
            } else if choices.len() == 1 {
                PathComponent::Name(FilenamePattern::new(choices.remove(0), ignore_case))
            } else {
                PathComponent::Name(FilenamePattern::Choices(
                    choices
                        .into_iter()
                        .map(|choice| FilenamePattern::new(choice, ignore_case))
                        .collect(),
                ))
            };
            parts.push(part);
        }
        Some(Self {
            parts,
            directories_only,
        })
    }

    fn matches(&self, mut path: &str, directory: bool) -> bool {
        if self.directories_only && !directory {
            return false;
        }
        let mut parts = self.parts.as_slice();
        let mut wildcard = None::<(&[PathComponent], &str)>;
        loop {
            if matches!(parts.first(), Some(PathComponent::AnyDepth)) {
                parts = &parts[1..];
                wildcard = Some((parts, path));
                continue;
            }
            if path.is_empty() {
                return parts.is_empty();
            }
            let (name, remainder) = path.split_once('/').unwrap_or((path, ""));
            if let Some(PathComponent::Name(pattern)) = parts.first()
                && pattern.matches(name)
            {
                parts = &parts[1..];
                path = remainder;
                continue;
            }
            let Some((remaining, retry)) = &mut wildcard else {
                return false;
            };
            if retry.is_empty() {
                return false;
            }
            *retry = retry.split_once('/').map_or("", |(_, tail)| tail);
            parts = remaining;
            path = retry;
        }
    }
}

/// Match a filename against a shell-style glob.
///
/// Supports `*`, `?`, character classes (`[abc]`, `[a-z]`, `[!abc]`),
/// backslash escapes, and brace alternatives (`{a,b}`). Matching is
/// case-insensitive when `ignore_case` is set.
pub fn glob_match(pattern: &str, name: &str, ignore_case: bool) -> bool {
    let name = match_case(name, ignore_case);
    expand_braces(pattern)
        .into_iter()
        .any(|expanded| FilenamePattern::new(expanded, ignore_case).matches(&name))
}

pub(super) fn match_case(text: &str, ignore_case: bool) -> Cow<'_, str> {
    if ignore_case && (!text.is_ascii() || text.bytes().any(|byte| byte.is_ascii_uppercase())) {
        Cow::Owned(text.to_lowercase())
    } else {
        Cow::Borrowed(text)
    }
}

enum FilenamePattern {
    Literal(String),
    Prefix(String),
    Suffix(String),
    Glob(Vec<char>),
    Choices(Vec<FilenamePattern>),
}

impl FilenamePattern {
    fn new(pattern: String, ignore_case: bool) -> Self {
        fn is_literal(pattern: &str) -> bool {
            !pattern.contains(['*', '?', '[', '\\'])
        }

        let pattern = if ignore_case {
            pattern.to_lowercase()
        } else {
            pattern
        };
        if is_literal(&pattern) {
            Self::Literal(pattern)
        } else if let Some(suffix) = pattern.strip_prefix('*').filter(|s| is_literal(s)) {
            Self::Suffix(suffix.to_owned())
        } else if let Some(prefix) = pattern.strip_suffix('*').filter(|s| is_literal(s)) {
            Self::Prefix(prefix.to_owned())
        } else {
            Self::Glob(pattern.chars().collect())
        }
    }

    fn matches(&self, name: &str) -> bool {
        match self {
            Self::Literal(literal) => name == literal,
            Self::Prefix(prefix) => name.starts_with(prefix.as_str()),
            Self::Suffix(suffix) => name.ends_with(suffix.as_str()),
            Self::Glob(pattern) => match_pattern(pattern, name),
            Self::Choices(choices) => choices.iter().any(|pattern| pattern.matches(name)),
        }
    }
}

fn expand_braces(pattern: &str) -> Vec<String> {
    let mut syntax = syntax_tokens(pattern);
    let Some((open, _)) = syntax.find(|&(_, token)| token == b'{') else {
        return vec![pattern.to_owned()];
    };
    let mut depth = 1usize;
    let mut close = None;
    let mut alternatives = Vec::new();
    let mut start = open + 1;
    for (at, token) in syntax {
        match token {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    alternatives.push(&pattern[start..at]);
                    close = Some(at);
                    break;
                }
            }
            b',' if depth == 1 => {
                alternatives.push(&pattern[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return vec![pattern.to_owned()];
    };
    let mut out = Vec::new();
    for alternative in alternatives {
        let combined = format!(
            "{}{}{}",
            &pattern[..open],
            alternative,
            &pattern[close + 1..]
        );
        out.extend(expand_braces(&combined));
    }
    out
}

fn match_pattern(mut pattern: &[char], mut name: &str) -> bool {
    // Every token other than '*' consumes one character. Remember only the
    // most recent star and extend it a character at a time on a mismatch.
    let mut star = None::<(&[char], &str)>;
    loop {
        if pattern.first() == Some(&'*') {
            pattern = &pattern[1..];
            star = Some((pattern, name));
            continue;
        }
        let Some(ch) = name.chars().next() else {
            return pattern.is_empty();
        };
        if let Some(consumed) = matched_atom(pattern, ch) {
            pattern = &pattern[consumed..];
            name = &name[ch.len_utf8()..];
            continue;
        }
        let Some((remaining, trial)) = &mut star else {
            return false;
        };
        let Some(next) = trial.chars().next() else {
            return false;
        };
        *trial = &trial[next.len_utf8()..];
        pattern = remaining;
        name = trial;
    }
}

fn matched_atom(pattern: &[char], ch: char) -> Option<usize> {
    match pattern {
        ['?', ..] => Some(1),
        ['[', body @ ..] => match match_class(body, ch) {
            Some((matched, consumed)) => matched.then_some(1 + consumed),
            None => (ch == '[').then_some(1),
        },
        ['\\', expected, ..] => (ch == *expected).then_some(2),
        [expected, ..] => (ch == *expected).then_some(1),
        [] => None,
    }
}

/// Match one character against a class body starting after `[`.
/// Returns whether it matched and how many pattern characters the class used.
fn match_class(body: &[char], candidate: char) -> Option<(bool, usize)> {
    let mut index = 0;
    let mut negated = false;
    if body.first() == Some(&'!') || body.first() == Some(&'^') {
        negated = true;
        index += 1;
    }
    let mut matched = false;
    let mut first = true;
    while index < body.len() {
        let ch = body[index];
        if ch == ']' && !first {
            return Some((matched != negated, index + 1));
        }
        first = false;
        if index + 2 < body.len() && body[index + 1] == '-' && body[index + 2] != ']' {
            let low = body[index];
            let high = body[index + 2];
            if low <= candidate && candidate <= high {
                matched = true;
            }
            index += 3;
        } else {
            if ch == candidate {
                matched = true;
            }
            index += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::Exclusions;

    #[test]
    fn relative_choices_compile_independently_even_for_many_components() {
        let mut rules = Exclusions::default();
        let pattern = "{src,gen}/".repeat(24) + "{debug,release}/build*/**";
        rules.extend(&pattern, false);
        assert_eq!(rules.paths.len(), 1);

        let path = "src/gen/".repeat(12);
        assert!(rules.matches_path(&format!("{path}release/build-47"), true));
        assert!(rules.matches_path(&format!("{path}debug/build-47/deep/file.txt"), false));
        assert!(!rules.matches_path(&format!("{path}release/output/deep/file.txt"), false));
    }

    #[test]
    fn relative_choices_keep_depth_wildcards_and_directory_rules() {
        let mut rules = Exclusions::default();
        rules.extend("SRC/{support,**}/{Cache,Temp}/", true);
        assert!(rules.matches_path("src/cache", true));
        assert!(rules.matches_path("src/deep/other/temp", true));
        assert!(!rules.matches_path("src/deep/other/temp", false));
        assert!(!rules.matches_path("docs/temp", true));

        let mut mixed_scope = Exclusions::default();
        mixed_scope.extend("{src,gen}/{,cache}", false);
        assert!(mixed_scope.matches_name("src", true));
        assert!(mixed_scope.matches_path("gen/cache", false));
        assert!(!mixed_scope.matches_name("src", false));

        let mut mixed_depth = Exclusions::default();
        mixed_depth.extend("{src,lib/nested}/{bin,build}", false);
        assert!(mixed_depth.matches_path("src/build", false));
        assert!(mixed_depth.matches_path("lib/nested/bin", false));
        assert!(!mixed_depth.matches_path("nested/bin", false));
    }
}
