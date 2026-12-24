//! Splits a name into words.

/// A word of a name.
#[derive(Clone, Copy, Debug)]
pub(super) struct Token<'a> {
    pub(super) text: &'a str,
    /// What stands between the word before and this one: separators and brackets.
    pub(super) gap: &'a str,
    /// Where the word starts in the name, in bytes.
    pub(super) start: usize,
    /// The bracket the word is in.
    pub(super) bracket: Option<Bracket>,
}

impl Token<'_> {
    /// Where the word ends in the name, in bytes.
    pub(super) fn end(&self) -> usize {
        self.start + self.text.len()
    }
}

/// An opened bracket. Brackets inside it only separate words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bracket {
    /// Where it opens in the name, in bytes.
    at: usize,
    /// The character that closes it.
    closing: char,
}

impl Bracket {
    /// Whether it is `(`, which may belong to a title.
    pub(super) fn is_round(self) -> bool {
        self.closing == ')'
    }

    /// Whether it is `[`, which release groups and checksums stand in.
    pub(super) fn is_square(self) -> bool {
        self.closing == ']'
    }
}

/// The words of `name`. A bracket that is not closed reaches to the end of the name.
pub(super) fn tokenize(name: &str) -> Vec<Token<'_>> {
    let mut tokens: Vec<Token<'_>> = Vec::new();
    let mut bracket: Option<Bracket> = None;
    let mut word: Option<usize> = None;
    let mut last_end = 0;
    // The space at the end finishes the last word.
    for (at, c) in name.char_indices().chain([(name.len(), ' ')]) {
        if !separates(name, at, c) {
            word.get_or_insert(at);
            continue;
        }
        if let Some(start) = word.take() {
            tokens.push(Token {
                text: &name[start..at],
                gap: &name[last_end..start],
                start,
                bracket,
            });
            last_end = at;
        }
        bracket = match (bracket, c) {
            (None, '(') => Some(Bracket { at, closing: ')' }),
            (None, '[') => Some(Bracket { at, closing: ']' }),
            (None, '{') => Some(Bracket { at, closing: '}' }),
            (Some(open), c) if c == open.closing => None,
            (unchanged, _) => unchanged,
        };
    }
    tokens
}

fn separates(name: &str, at: usize, c: char) -> bool {
    match c {
        '.' => !is_channel_dot(&name[..at], &name[at + 1..]),
        '_' | '-' | '–' | ',' | '(' | ')' | '[' | ']' | '{' | '}' => true,
        c => c.is_whitespace(),
    }
}

/// Whether a dot stands inside a channel layout such as `AAC5.1` or `7.1`: one digit before it, 0 or 1 after it.
fn is_channel_dot(before: &str, after: &str) -> bool {
    let digit = |c: char| c.is_ascii_digit();
    before
        .strip_suffix(digit)
        .is_some_and(|front| !front.ends_with(digit))
        && after
            .strip_prefix(['0', '1'])
            .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
}
