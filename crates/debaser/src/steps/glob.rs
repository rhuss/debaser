//! File globs for temporary files, matched the way `Bun.Glob#match` matches
//! them (R22; the only user is `src/run/leftover.ts`). Paths are never walked,
//! only compared, so this is a matcher and nothing more.
//!
//! Known differences from Bun 1.4, all in patterns no recipe should need: Bun's
//! extglobs (`@(a|b)`, `*(a)`, `!(a)`, ...) are literal text here; a pattern
//! ending in `**/*` also matches an empty last segment (`a/**/*` on `a/`); a
//! class that matches `/` may follow or precede a `*` (`*[!a]*` on `x/y`); an
//! escape right after a star (`**\/b`, `*\b`) matches like the plain character;
//! and a run of four or more stars stays a plain `*` before `/**` (`****/**`).

/// A compiled glob pattern for slash-separated paths, as `new Bun.Glob(pattern)`.
///
/// Supported syntax:
///
/// - `?` matches one character other than `/`.
/// - `*` matches any run of characters other than `/`, including none.
/// - `**` as a whole path segment matches across `/`: `**/` at the start or after
///   a `/` matches nothing or any text ending in `/` (so `a/**/b` matches `a/b`),
///   and a `**` that ends the pattern matches anything (so `build/**` matches
///   `build/` and `build/x`, but not `build`). Any other run of stars (`a**`,
///   `***`) is a plain `*`, and so are stars written right beside a brace group
///   (`{a,}**`), while a `**` inside braces counts (`x/{**,y}/z`). A `**/**`
///   before a `/` or the end is one `**` segment, so `a**/**` is `a` then `**`.
/// - `[abc]`, `[a-z]`, `[!a]` and `[^a]` match one character, `/` included. A `]`
///   right after the opening (or the negation) is a member, a `-` first or last is
///   a member, a reversed range matches nothing, and `\` escapes inside.
/// - `{a,b}` matches either alternative; braces nest, an empty alternative is
///   allowed (`x{a,}` matches `x`), and a class wins over the braces around it
///   (`{[,]x,y}` has two alternatives).
/// - `\` makes the next character literal; a trailing `\` is itself literal.
/// - Each leading `!` negates the whole result.
///
/// Every pattern compiles: a `[` or `{` that is never closed is a literal
/// character, as are `}` and `,` outside braces. Dot files get no special
/// treatment, matching is case-sensitive, and only `/` separates segments.
#[derive(Debug, Clone)]
pub struct Glob {
    negated: bool,
    /// The pattern with its braces expanded; a path matching any one matches.
    alternatives: Vec<Vec<Token>>,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Char(char),
    /// `?`
    One,
    Class(Class),
    /// `*`
    Star,
    /// `**/`: nothing, or any text ending in `/`.
    AnyDirs,
    /// A final `**`: any text at all.
    AnyRest,
    /// Where a `*` touches a brace group written beside it (`{a,}**`): it keeps
    /// that star out of a `**` segment and is dropped before matching.
    BraceEdge,
}

#[derive(Debug, Clone, PartialEq)]
struct Class {
    negated: bool,
    ranges: Vec<(char, char)>,
}

/// A parsed pattern before brace expansion.
enum Node {
    Token(Token),
    Braces(Vec<Vec<Node>>),
}

impl Glob {
    /// Compiles `pattern`; never fails (see the type for the syntax).
    pub fn new(pattern: &str) -> Glob {
        let chars: Vec<char> = pattern.chars().collect();
        let bangs = chars.iter().take_while(|&&c| c == '!').count();
        let nodes = parse(&chars, bangs, chars.len());
        Glob {
            negated: bangs % 2 == 1,
            alternatives: expand(&nodes).iter().map(|raw| globstars(raw)).collect(),
        }
    }

    /// Whether `path` (relative, with `/` separators) matches the whole pattern.
    pub fn matches(&self, path: &str) -> bool {
        let path: Vec<char> = path.chars().collect();
        let found = self.alternatives.iter().any(|tokens| {
            let memo = vec![None; (tokens.len() + 1) * (path.len() + 1)];
            Matcher {
                tokens,
                path: &path,
                memo,
            }
            .at(0, 0)
        });
        found != self.negated
    }
}

/// Parses `p[i..end]` into tokens and brace groups.
fn parse(p: &[char], mut i: usize, end: usize) -> Vec<Node> {
    let mut out = Vec::new();
    while i < end {
        let (node, next) = match p[i] {
            '\\' if i + 1 < end => (Node::Token(Token::Char(p[i + 1])), i + 2),
            '*' => (Node::Token(Token::Star), i + 1),
            '?' => (Node::Token(Token::One), i + 1),
            '[' => match parse_class(p, i) {
                Some((class, next)) => (Node::Token(Token::Class(class)), next),
                None => (Node::Token(Token::Char('[')), i + 1),
            },
            '{' => match brace_delims(p, i) {
                Some(delims) => {
                    let mut start = i + 1;
                    let mut options = Vec::with_capacity(delims.len());
                    for &delim in &delims {
                        options.push(parse(p, start, delim));
                        start = delim + 1;
                    }
                    (Node::Braces(options), start)
                }
                None => (Node::Token(Token::Char('{')), i + 1),
            },
            c => (Node::Token(Token::Char(c)), i + 1),
        };
        if matches!(
            (out.last(), &node),
            (Some(Node::Braces(_)), Node::Token(Token::Star)) | (Some(Node::Token(Token::Star)), Node::Braces(_))
        ) {
            out.push(Node::Token(Token::BraceEdge));
        }
        out.push(node);
        i = next;
    }
    out
}

/// For the `{` at `open`: the positions of its own commas and, last, of its
/// closing `}`, skipping escapes, classes and nested braces. `None` when it is
/// never closed.
fn brace_delims(p: &[char], open: usize) -> Option<Vec<usize>> {
    let mut delims = Vec::new();
    let mut i = open + 1;
    while i < p.len() {
        match p[i] {
            '\\' => i += 2,
            '[' => i = parse_class(p, i).map_or(i + 1, |(_, next)| next),
            '{' => {
                i = brace_delims(p, i)
                    .and_then(|d| d.last().copied())
                    .map_or(i + 1, |close| close + 1)
            }
            ',' => {
                delims.push(i);
                i += 1;
            }
            '}' => {
                delims.push(i);
                return Some(delims);
            }
            _ => i += 1,
        }
    }
    None
}

/// The class opening at `open`, with the index after its `]`; `None` when it is
/// never closed.
fn parse_class(p: &[char], open: usize) -> Option<(Class, usize)> {
    let mut i = open + 1;
    let negated = matches!(p.get(i), Some('!' | '^'));
    if negated {
        i += 1;
    }
    let mut ranges = Vec::new();
    loop {
        if p.get(i) == Some(&']') && !ranges.is_empty() {
            return Some((Class { negated, ranges }, i + 1));
        }
        let (low, next) = class_char(p, i)?;
        i = next;
        let mut high = low;
        if p.get(i) == Some(&'-') && p.get(i + 1).is_some_and(|&c| c != ']') {
            (high, i) = class_char(p, i + 1)?;
        }
        ranges.push((low, high));
    }
}

/// The class member character at `i` (unescaping `\x`), with the index after it.
fn class_char(p: &[char], i: usize) -> Option<(char, usize)> {
    match *p.get(i)? {
        '\\' => p.get(i + 1).map(|&c| (c, i + 2)),
        c => Some((c, i + 1)),
    }
}

/// Every combination of brace alternatives, as flat token lists.
fn expand(nodes: &[Node]) -> Vec<Vec<Token>> {
    let mut alternatives = vec![Vec::new()];
    for node in nodes {
        match node {
            Node::Token(token) => alternatives.iter_mut().for_each(|alt| alt.push(token.clone())),
            Node::Braces(options) => {
                let tails: Vec<Vec<Token>> = options.iter().flat_map(|o| expand(o)).collect();
                alternatives = alternatives
                    .iter()
                    .flat_map(|head| tails.iter().map(move |tail| [head.as_slice(), tail].concat()))
                    .collect();
            }
        }
    }
    alternatives
}

/// Turns runs of stars into `*`, `**/` or a final `**`, and drops brace edges.
/// Only a run of exactly two stars that fills a whole segment crosses `/`; this
/// runs after brace expansion, so `x/{**,y}/z` has a real `**`.
fn globstars(raw: &[Token]) -> Vec<Token> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] != Token::Star {
            if raw[i] != Token::BraceEdge {
                out.push(raw[i].clone());
            }
            i += 1;
            continue;
        }
        let stars_at = |i: usize| {
            raw.get(i..)
                .map_or(0, |rest| rest.iter().take_while(|&t| *t == Token::Star).count())
        };
        let run = stars_at(i);
        let mut starts_segment = i == 0 || raw[i - 1] == Token::Char('/');
        // Bun reads `**/**` before a `/` or the end as one `**` that starts a
        // segment: `a**/**` is `a` then `**`.
        while run == 2
            && raw.get(i + 2) == Some(&Token::Char('/'))
            && stars_at(i + 3) == 2
            && matches!(raw.get(i + 5), None | Some(Token::Char('/')))
        {
            i += 3;
            starts_segment = true;
        }
        let whole_segment = run == 2 && starts_segment;
        i += run;
        match raw.get(i) {
            None if whole_segment => out.push(Token::AnyRest),
            Some(Token::Char('/')) if whole_segment => {
                out.push(Token::AnyDirs);
                i += 1;
            }
            _ => out.push(Token::Star),
        }
    }
    out
}

/// Matches one alternative against a path, remembering each (token, position)
/// pair's answer so chains of `*` and `**` stay polynomial.
struct Matcher<'a> {
    tokens: &'a [Token],
    path: &'a [char],
    memo: Vec<Option<bool>>,
}

impl Matcher<'_> {
    /// Whether `tokens[t..]` matches `path[p..]`.
    fn at(&mut self, t: usize, p: usize) -> bool {
        let Some(token) = self.tokens.get(t) else {
            return p == self.path.len();
        };
        let key = t * (self.path.len() + 1) + p;
        if let Some(known) = self.memo[key] {
            return known;
        }
        let len = self.path.len();
        let here = self.path.get(p).copied();
        let found = match token {
            Token::Char(c) => here == Some(*c) && self.at(t + 1, p + 1),
            Token::One => here.is_some_and(|c| c != '/') && self.at(t + 1, p + 1),
            Token::Class(class) => here.is_some_and(|c| class.contains(c)) && self.at(t + 1, p + 1),
            Token::Star => {
                let end = self.path[p..].iter().position(|&c| c == '/').map_or(len, |i| p + i);
                (p..=end).any(|q| self.at(t + 1, q))
            }
            Token::AnyDirs => self.at(t + 1, p) || (p..len).any(|q| self.path[q] == '/' && self.at(t + 1, q + 1)),
            Token::AnyRest => (p..=len).any(|q| self.at(t + 1, q)),
            Token::BraceEdge => self.at(t + 1, p),
        };
        self.memo[key] = Some(found);
        found
    }
}

impl Class {
    fn contains(&self, c: char) -> bool {
        self.ranges.iter().any(|&(low, high)| low <= c && c <= high) != self.negated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Case {
        pattern: String,
        path: String,
        matches: bool,
    }

    #[test]
    fn every_entry_of_the_glob_corpus_matches_as_bun_does() {
        let corpus: Vec<Case> =
            serde_json::from_str(include_str!("../../tests/data/glob-corpus.json")).expect("corpus is JSON");
        assert_eq!(corpus.len(), 912);
        let wrong: Vec<String> = corpus
            .iter()
            .filter(|case| Glob::new(&case.pattern).matches(&case.path) != case.matches)
            .map(|case| format!("{:?} on {:?}: Bun says {}", case.pattern, case.path, case.matches))
            .collect();
        assert!(
            wrong.is_empty(),
            "{} corpus entries differ from Bun:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    fn check(pattern: &str, yes: &[&str], no: &[&str]) {
        let glob = Glob::new(pattern);
        for path in yes {
            assert!(glob.matches(path), "{pattern:?} should match {path:?}");
        }
        for path in no {
            assert!(!glob.matches(path), "{pattern:?} should not match {path:?}");
        }
    }

    #[test]
    fn star_does_not_cross_a_slash() {
        check("*.tmp", &["a.tmp", ".tmp", ".hidden.tmp"], &["src/a.tmp", "a.tmp/"]);
        check("*", &["", ".", ".env"], &["a/b", "a/"]);
        check("a/*/b", &["a/x/b", "a//b"], &["a/x/y/b"]);
        check("a**", &["abc"], &["a/b"]);
        check("***", &["abc"], &["a/b"]);
    }

    #[test]
    fn double_star_matches_any_depth() {
        check("**", &["", "a", "a/b/c", "/"], &[]);
        check("**/*.tmp", &["a.tmp", "src/a.tmp", "x/y/z.tmp", "/a.tmp"], &["a.txt"]);
        check("a/**/b", &["a/b", "a/x/b", "a/x/y/b", "a//b"], &["a/bb", "ab", "a/x/y"]);
        check("build/**", &["build/", "build/x", "build/x/y"], &["build", "builder/x"]);
        check("**/", &["", "a/", "a/b/"], &["a"]);
        check("**/**", &["", "a", "a/b"], &[]);
        check("a**/**", &["a", "ab", "a/b"], &["b"]);
    }

    #[test]
    fn braces_choose_one_alternative() {
        check("*.{tmp,bak}", &["a.tmp", "a.bak"], &["a.tmpbak", "a.{tmp,bak}"]);
        check("{a,b}{c,d}", &["ac", "bd"], &["ab", "a"]);
        check("a{b,c{d,e}f}g", &["abg", "acdfg", "acefg"], &["acfg"]);
        check("x{a,}", &["x", "xa"], &["xax"]);
        check("{}", &[""], &["{}"]);
        check("x/{**,y}/z", &["x/z", "x/q/z", "x/q/r/z", "x/y/z"], &["x/yz"]);
        check("{a,}**", &["a", "ab", "b"], &["x/y", "a/b"]);
        check("*{,}*", &["ab"], &["a/b"]);
        check("{a\\,b,c}", &["a,b", "c"], &["a"]);
        check("{[,]x,y}", &[",x", "y"], &["[x"]);
    }

    #[test]
    fn unclosed_brackets_and_braces_are_literal() {
        check("[a", &["[a"], &["a"]);
        check("[]", &["[]"], &["]"]);
        check("{a,b", &["{a,b"], &["a"]);
        check("{a,{b,c}", &["{a,b", "{a,c"], &["b"]);
        check("a,b}", &["a,b}"], &[]);
        check("a\\", &["a\\"], &["a"]);
    }

    #[test]
    fn classes_take_ranges_negation_and_any_character() {
        check("[a-c]x", &["ax", "bx", "cx"], &["dx", "Ax"]);
        check("[!a]", &["b", "/"], &["a"]);
        check("[^a]", &["b"], &["a"]);
        check("[]a]", &["]", "a"], &["b"]);
        check("[a-]", &["a", "-"], &["b"]);
        check("[c-a]", &[], &["a", "b", "c"]);
        check("[α-ω]", &["β"], &["a"]);
        check("a[/]b", &["a/b"], &[]);
        check("?", &["é", "日"], &["/", ""]);
    }

    #[test]
    fn escapes_and_leading_bangs() {
        check("\\*", &["*"], &["a"]);
        check("\\{a,b}", &["{a,b}"], &["a"]);
        check("!*.tmp", &["a.txt", "src/a.tmp"], &["a.tmp"]);
        check("!!a", &["a"], &["b"]);
        check("x!a", &["x!a"], &[]);
    }

    #[test]
    fn long_star_chains_stay_fast() {
        let glob = Glob::new(&"**/".repeat(30));
        assert!(glob.matches(&"a/".repeat(200)));
        let glob = Glob::new(&format!("{}b", "a*".repeat(30)));
        assert!(!glob.matches(&"a".repeat(200)));
    }
}
