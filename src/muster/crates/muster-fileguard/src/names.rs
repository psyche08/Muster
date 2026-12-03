//! Names as APFS compares them, and how to watch every spelling of one.
//!
//! On a case-insensitive volume (the macOS default, and so the startup
//! disk) APFS treats two names as one when they are equal after canonical
//! decomposition and full Unicode case folding: `ß` is `ss`, `ſ` is `s`, the
//! Kelvin sign is `k`, `ﬁ` is `fi`, and a precomposed `é` is `e` followed by
//! its accent. A rule names its path in one spelling while a process may
//! create or rename it in any other, so the engine compares names by their
//! key, NFD(fold(NFD(name))), Unicode's canonical caseless match (D145).
//! The kernel's watch list compares bytes, so it gets every way the start
//! of an equivalent name can be spelled ([`spellings`]).
//!
//! The folding table (`fold.rs`, from `scripts/gen-fold.py`) and the
//! decomposition tables are Unicode 17.0. A volume whose tables are older
//! folds fewer characters, and a case-sensitive volume folds none, so this
//! treats at least as many names as one as the volume does: rules can only
//! cover more. Code points that are unassigned in Unicode 17.0 and that a
//! later version gives a case or a decomposition are compared byte for byte.

use std::collections::HashMap;
use std::sync::OnceLock;

use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::{canonical_combining_class, decompose_canonical};

use crate::fold::{MULTI, RUNS, UNICODE};

// The folding table and the decomposition tables must be one Unicode
// version: regenerate `fold.rs` when unicode-normalization moves.
const _: () = assert!(
    UNICODE.0 == unicode_normalization::UNICODE_VERSION.0
        && UNICODE.1 == unicode_normalization::UNICODE_VERSION.1
        && UNICODE.2 == unicode_normalization::UNICODE_VERSION.2
);

/// The one to three characters a character folds to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Folded {
    chars: [char; 3],
    len: u8,
    at: u8,
}

impl Folded {
    fn one(c: char) -> Folded {
        Folded {
            chars: [c, '\0', '\0'],
            len: 1,
            at: 0,
        }
    }
}

impl Iterator for Folded {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        let c = self.chars.get(usize::from(self.at)).copied();
        if self.at < self.len {
            self.at += 1;
            c
        } else {
            None
        }
    }
}

/// Full case folding (statuses C and F, not the Turkic T).
pub(crate) fn fold(c: char) -> Folded {
    if c.is_ascii() {
        return Folded::one(c.to_ascii_lowercase());
    }
    let cp = u32::from(c);
    if let Ok(at) = MULTI.binary_search_by_key(&cp, |&(from, _)| from) {
        let mut folded = Folded::one(c);
        folded.len = 0;
        for to in MULTI[at].1.iter().filter_map(|&to| char::from_u32(to)) {
            if to != '\0' {
                folded.chars[usize::from(folded.len)] = to;
                folded.len += 1;
            }
        }
        return folded;
    }
    let at = RUNS.partition_point(|&(first, ..)| first <= cp);
    if let Some(&(first, last, stride, delta)) = at.checked_sub(1).map(|at| &RUNS[at])
        && cp <= last
        && (cp - first) % stride == 0
        && let Some(to) = cp.checked_add_signed(delta).and_then(char::from_u32)
    {
        return Folded::one(to);
    }
    Folded::one(c)
}

/// The key names are compared by. Allocates nothing unless a character is
/// followed by more than three combining marks.
pub(crate) fn key(name: &str) -> impl Iterator<Item = char> + '_ {
    name.chars().nfd().flat_map(fold).nfd()
}

/// Whether two names are the same entry on APFS.
pub fn same_name(a: &str, b: &str) -> bool {
    a == b || key(a).eq(key(b))
}

/// Whether `path` is `root` or lies below it, comparing each component as
/// APFS compares names. Both are absolute.
pub fn within(path: &str, root: &str) -> bool {
    let mut path = path.split('/').filter(|c| !c.is_empty());
    root.split('/')
        .filter(|c| !c.is_empty())
        .all(|name| path.next().is_some_and(|c| same_name(c, name)))
}

/// One component of a rule's path, ready for the hot path.
#[derive(Clone, Debug)]
pub(crate) struct Name {
    bytes: Box<[u8]>,
    key: Box<str>,
}

impl Name {
    pub(crate) fn new(name: &str) -> Name {
        Name {
            bytes: name.as_bytes().into(),
            key: key(name).collect::<String>().into(),
        }
    }

    /// Whether `other`, a component as the kernel reports it, names the
    /// same entry. Allocates nothing (see [`key`]).
    pub(crate) fn matches(&self, other: &[u8]) -> bool {
        if *other == *self.bytes {
            return true;
        }
        if other.is_ascii() {
            // An ASCII name's key is its ASCII lowercase.
            return other.len() == self.key.len()
                && other
                    .iter()
                    .zip(self.key.bytes())
                    .all(|(o, k)| o.to_ascii_lowercase() == k);
        }
        match std::str::from_utf8(other) {
            Ok(other) => key(other).eq(self.key.chars()),
            // APFS names are UTF-8; anything else only matches itself.
            Err(_) => false,
        }
    }
}

/// A key as base characters (canonical combining class 0), each with the
/// accents that follow it, sorted. None when it starts with an accent.
type Segments = Vec<(char, Vec<char>)>;

fn segments(key: impl Iterator<Item = char>) -> Option<Segments> {
    let mut out: Segments = Vec::new();
    for c in key {
        if canonical_combining_class(c) == 0 {
            out.push((c, Vec::new()));
        } else {
            out.last_mut()?.1.push(c);
        }
    }
    for (_, accents) in &mut out {
        accents.sort_unstable();
    }
    Some(out)
}

/// The accents in `wanted` that `got` lacks; None when `got` has one
/// `wanted` does not. Both sorted.
fn missing(got: &[char], wanted: &[char]) -> Option<Vec<char>> {
    let mut rest = Vec::new();
    let mut got = got.iter().peekable();
    for &w in wanted {
        if got.peek() == Some(&&w) {
            got.next();
        } else {
            rest.push(w);
        }
    }
    got.next().is_none().then_some(rest)
}

/// How many base characters of `target` the key of `prefix` covers, when
/// some continuation of `prefix` has `target`'s key. Accents attach to the
/// base character before them and are put in canonical order within it, so
/// every base character but the last must match with all its accents, and
/// the last may still lack some.
fn covers(prefix: &str, target: &Segments) -> Option<usize> {
    let got = segments(key(prefix))?;
    if got.is_empty() || got.len() > target.len() {
        return None;
    }
    let last = got.len() - 1;
    for (at, ((base, accents), (want, wanted))) in got.iter().zip(target).enumerate() {
        let fits = base == want
            && if at == last {
                missing(accents, wanted).is_some()
            } else {
                accents == wanted
            };
        if !fits {
            return None;
        }
    }
    Some(got.len())
}

/// The characters (other than `first` itself) whose key starts with
/// `first`: its other cases, precomposed letters, ligatures and the like.
fn starting_with(first: char) -> &'static [char] {
    static INDEX: OnceLock<HashMap<char, Vec<char>>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            let mut index: HashMap<char, Vec<char>> = HashMap::new();
            let mut buffer = [0; 4];
            for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
                if !changes(c) {
                    continue;
                }
                if let Some(head) = key(c.encode_utf8(&mut buffer)).next() {
                    index.entry(head).or_default().push(c);
                }
            }
            index
        })
        .get(&first)
        .map_or(&[], Vec::as_slice)
}

/// Whether a character's key is anything but the character itself.
fn changes(c: char) -> bool {
    let mut folded = fold(c);
    if folded.next() != Some(c) || folded.next().is_some() {
        return true;
    }
    let mut decomposes = false;
    decompose_canonical(c, |d| decomposes |= d != c);
    decomposes
}

/// Every way the start of a name equivalent to `name` can be spelled: each
/// name APFS treats as `name` begins with one of these. They cover its
/// first `starters` base characters with their accents (all of it when it
/// is shorter); one may already begin an equivalent name that goes on
/// differently, which only watches more. None when the name starts with a
/// combining mark, or more than `limit` spellings would be needed.
pub(crate) fn spellings(name: &str, starters: usize, limit: usize) -> Option<Vec<String>> {
    let target = segments(key(name))?;
    let want = starters.min(target.len());
    if want == 0 {
        return None;
    }
    let mut done = Vec::new();
    let mut open = vec![String::new()];
    while let Some(prefix) = open.pop() {
        let got = segments(key(&prefix)).unwrap_or_default();
        // The next character's key starts with the next base character, or
        // with an accent the last one still lacks.
        let mut firsts: Vec<char> = target
            .get(got.len())
            .map(|(base, _)| *base)
            .into_iter()
            .collect();
        if let Some((_, accents)) = got.last() {
            firsts.extend(missing(accents, &target[got.len() - 1].1).unwrap_or_default());
        }
        firsts.sort_unstable();
        firsts.dedup();
        for first in firsts {
            for &c in std::iter::once(&first).chain(starting_with(first)) {
                let candidate = format!("{prefix}{c}");
                let Some(covered) = covers(&candidate, &target) else {
                    continue;
                };
                if covered >= want {
                    done.push(candidate);
                } else {
                    open.push(candidate);
                }
                if done.len() + open.len() > limit {
                    return None;
                }
            }
        }
    }
    done.sort();
    done.dedup();
    Some(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folded(c: char) -> String {
        fold(c).collect()
    }

    #[test]
    fn the_folding_table_is_sorted_and_disjoint() {
        for pair in RUNS.windows(2) {
            assert!(pair[0].1 < pair[1].0, "runs overlap: {pair:?}");
        }
        assert!(MULTI.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }

    #[test]
    fn folding_is_full_case_folding() {
        assert_eq!(folded('A'), "a");
        assert_eq!(folded('ß'), "ss");
        assert_eq!(folded('ẞ'), "ss");
        assert_eq!(folded('ſ'), "s");
        assert_eq!(folded('\u{212A}'), "k");
        assert_eq!(folded('ﬁ'), "fi");
        assert_eq!(folded('ﬆ'), "st");
        assert_eq!(folded('İ'), "i\u{307}");
        assert_eq!(folded('Σ'), "σ");
        assert_eq!(folded('ς'), "σ");
        assert_eq!(folded('Ꭰ'), "Ꭰ");
        assert_eq!(folded('ꭰ'), "Ꭰ");
        assert_eq!(folded('Ā'), "ā");
        assert_eq!(folded('ā'), "ā");
        // Turkic dotless i keeps its own case pair, as APFS does.
        assert_eq!(folded('ı'), "ı");
        assert_eq!(folded('中'), "中");
    }

    #[test]
    fn names_are_the_same_as_apfs_says() {
        for (a, b) in [
            (".ssh", ".ßh"),
            (".ssh", ".ẞH"),
            (".ssh", ".sſh"),
            ("secret", "ſecret"),
            ("keys", "\u{212A}eys"),
            ("profile", "proﬁle"),
            ("st", "ﬆ"),
            ("Été", "été"),
            ("Verträge", "Vertra\u{308}ge"),
            ("Ö-1 Archiv", "o\u{308}-1 archiv"),
            ("LaunchAgents", "LaunchAgentſ"),
        ] {
            assert!(same_name(a, b), "{a} = {b}");
        }
        for (a, b) in [("ssh", "sh"), ("é", "e"), ("ı", "i"), ("ｓsh", "ssh")] {
            assert!(!same_name(a, b), "{a} ≠ {b}");
        }
        assert!(within("/Users/example/ſecret/a", "/users/EXAMPLE/Secret"));
        assert!(within("/Users/example", "/Users/example"));
        assert!(!within("/Users/example", "/Users/example/a"));
        assert!(!within("/Users/examples", "/Users/example"));
    }

    #[test]
    fn rule_components_match_without_allocating_for_ascii() {
        let name = Name::new("Verträge");
        assert!(name.matches("Verträge".as_bytes()));
        assert!(name.matches("VERTRA\u{308}GE".as_bytes()));
        assert!(!name.matches(b"Vertrage"));
        assert!(!name.matches(&[0xff, 0xfe]));
        let ascii = Name::new("LaunchAgents");
        assert!(ascii.matches(b"launchagents"));
        assert!(ascii.matches("LaunchAgentſ".as_bytes()));
        assert!(!ascii.matches(b"LaunchAgent"));
    }

    /// Every equivalent spelling starts with one of the spellings.
    fn covered(name: &str, others: &[&str]) {
        let starts = spellings(name, 3, 64).unwrap();
        for other in others.iter().chain([&name]) {
            assert!(same_name(name, other), "{other} is not {name}");
            assert!(
                starts.iter().any(|s| other.starts_with(s.as_str())),
                "{other} starts with none of {starts:?}"
            );
        }
    }

    #[test]
    fn spellings_cover_every_equivalent_name() {
        covered(
            ".ssh",
            &[".SSH", ".ßh", ".ẞh", ".sſh", ".ſſh", ".Sſh", ".ſSH"],
        );
        covered(".zshenv", &[".zſhenv", ".ZSHENV", ".Zſhenv"]);
        covered("keys", &["\u{212A}eys", "KEYS", "Keys"]);
        covered("profile", &["proﬁle", "PROFILE"]);
        covered("Été", &["été", "E\u{301}te\u{301}", "e\u{301}TÉ"]);
        covered("Verträge", &["Vertra\u{308}ge", "VERTRÄGE"]);
        covered("Ö-1 Archiv", &["ö-1 archiv", "O\u{308}-1 Archiv"]);
        covered(
            "한글",
            &[
                "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}",
                "하\u{11AB}글",
            ],
        );
        covered("中文", &["中文"]);
        covered("x", &["X"]);
        // A base character with two accents in either order.
        covered("ạ́b", &["a\u{301}\u{323}b", "á\u{323}b", "ạ\u{301}B"]);
    }

    #[test]
    fn spellings_stay_few_and_precise() {
        let ssh = spellings(".ssh", 3, 64).unwrap();
        assert!(ssh.contains(&".ß".to_string()));
        assert!(ssh.contains(&".sſ".to_string()));
        assert!(ssh.len() <= 16, "{ssh:?}");
        // Accents the name lacks are not spellings of it.
        assert!(!ssh.iter().any(|s| s.contains('ś')));
        assert_eq!(spellings("Logs", 3, 64).unwrap().len(), 8);
        assert_eq!(spellings("中文", 3, 64).unwrap(), vec!["中文".to_string()]);
        // Too many spellings, or a name that begins with an accent.
        assert_eq!(spellings("ssssss", 3, 4), None);
        assert_eq!(spellings("\u{301}x", 3, 64), None);
    }
}
