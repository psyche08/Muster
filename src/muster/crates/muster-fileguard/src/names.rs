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
//! decomposition tables are Unicode 17.0. An APFS volume whose tables are
//! older folds fewer characters, and a case-sensitive one folds none, so on
//! APFS this treats at least as many names as one as the volume does: rules
//! can only cover more. Code points that are unassigned in Unicode 17.0 and
//! that a later version gives a case or a decomposition are compared byte
//! for byte. Other file systems compare differently and may treat names as
//! one that this keeps apart: case-insensitive HFS+ ignores U+200C–U+200F,
//! U+202A–U+202E, U+206A–U+206F and U+FEFF and folds with its own older
//! table (TN1150), and exFAT upper-cases with the volume's own table. Block
//! rules are only allowed on the startup disk, which is APFS; an audit rule
//! on such a volume can miss a name spelled that way.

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

/// Combining marks that fold to a base character: U+0345 COMBINING GREEK
/// YPOGEGRAMMENI (the iota subscript, ccc 240) folds to ι, and it is the
/// only one (a test checks). Canonical ordering puts it after every other
/// mark on its base character, so an accent typed after it still lands on
/// that base character, ahead of the ι it folds to: `ᾳ` + U+0313 is `ἀ` + ι.
fn folds_to_base(mark: char) -> bool {
    canonical_combining_class(mark) != 0
        && fold(mark)
            .next()
            .is_some_and(|c| canonical_combining_class(c) == 0)
}

/// How far `prefix` gets toward `target`, when some continuation of it has
/// `target`'s key: how many of `target`'s base characters it covers, and
/// the accents its last open base character may still gain. Accents attach
/// to the base character before them and are put in canonical order within
/// it, so every base character but the last open one must match with all
/// its accents. The marks that end `prefix` and fold to a base character
/// (U+0345) are not settled yet: later accents still sort ahead of them, so
/// the base character before them stays open and they only cover the plain
/// ι that `target` has there.
fn reach(prefix: &str, target: &Segments) -> Option<(usize, Vec<char>)> {
    let got = segments(key(prefix))?;
    if got.is_empty() || got.len() > target.len() {
        return None;
    }
    let decomposed: Vec<char> = prefix.chars().nfd().collect();
    let pending = decomposed
        .iter()
        .rev()
        .take_while(|c| canonical_combining_class(**c) != 0)
        .filter(|c| folds_to_base(**c))
        .count();
    let open = got.len().checked_sub(pending)?;
    if got[open..] != target[open..got.len()] {
        return None;
    }
    let mut lacking = Vec::new();
    for (at, ((base, accents), (want, wanted))) in got[..open].iter().zip(target).enumerate() {
        if base != want {
            return None;
        }
        if at + 1 == open {
            lacking = missing(accents, wanted)?;
        } else if accents != wanted {
            return None;
        }
    }
    Some((got.len(), lacking))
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
    let mut open = vec![(String::new(), 0, Vec::new())];
    while let Some((prefix, covered, lacking)) = open.pop() {
        // The next character's key starts with the next base character, or
        // with an accent the last open one still lacks.
        let mut firsts: Vec<char> = target
            .get(covered)
            .map(|(base, _)| *base)
            .into_iter()
            .collect();
        firsts.extend(lacking);
        firsts.sort_unstable();
        firsts.dedup();
        for first in firsts {
            for &c in std::iter::once(&first).chain(starting_with(first)) {
                let candidate = format!("{prefix}{c}");
                let Some((covered, lacking)) = reach(&candidate, &target) else {
                    continue;
                };
                if covered >= want {
                    done.push(candidate);
                } else {
                    open.push((candidate, covered, lacking));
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
        assert!(!within("/Users/example/Notes2", "/Users/example/Notes"));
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

    /// The spellings the watch list takes (`engine::watch_prefixes`):
    /// three base characters, or fewer when that needs too many.
    fn watched(name: &str) -> Vec<String> {
        (1..=3)
            .rev()
            .find_map(|starters| spellings(name, starters, 64))
            .unwrap()
    }

    /// Every equivalent spelling starts with one of the spellings.
    fn covered(name: &str, others: &[&str]) {
        let starts = watched(name);
        for other in others.iter().chain([&name]) {
            assert!(same_name(name, other), "{other} is not {name}");
            assert!(
                starts.iter().any(|s| other.starts_with(s.as_str())),
                "{other} starts with none of {starts:?}"
            );
        }
    }

    /// Ways to type `first` followed by `rest`: its base character in
    /// either case with its marks in every order, each with the leading
    /// part precomposed where Unicode has a character for it, and the whole
    /// composed. Only the equivalent ones are kept.
    fn typed(first: char, rest: &str) -> Vec<String> {
        fn orders(marks: &[char]) -> Vec<Vec<char>> {
            if marks.is_empty() {
                return vec![Vec::new()];
            }
            let mut out = Vec::new();
            for at in 0..marks.len() {
                let mut others = marks.to_vec();
                let mark = others.remove(at);
                for mut order in orders(&others) {
                    order.insert(0, mark);
                    out.push(order);
                }
            }
            out
        }
        let decomposed: Vec<char> = first.to_string().nfd().collect();
        let (base, marks) = decomposed.split_first().unwrap();
        let mut cases = vec![*base];
        cases.extend(base.to_uppercase().filter(|c| c != base));
        cases.extend(base.to_lowercase().filter(|c| c != base));
        let mut out = Vec::new();
        for base in cases {
            for order in &orders(marks) {
                for split in 0..=order.len() {
                    let head: String = std::iter::once(base)
                        .chain(order[..split].iter().copied())
                        .collect();
                    let tail: String = order[split..].iter().collect();
                    let spelled = format!("{}{tail}{rest}", head.nfc().collect::<String>());
                    out.push(spelled.nfc().collect::<String>());
                    out.push(spelled);
                }
            }
        }
        let name = format!("{first}{rest}");
        out.retain(|other| same_name(&name, other));
        out.sort();
        out.dedup();
        out
    }

    #[test]
    fn only_the_iota_subscript_folds_to_a_base_character() {
        let marks: Vec<char> = (0..=0x10_FFFF)
            .filter_map(char::from_u32)
            .filter(|c| folds_to_base(*c))
            .collect();
        assert_eq!(marks, ['\u{345}']);
        // It sorts after every other mark, so it ends a run of them.
        let highest = (0..=0x10_FFFF)
            .filter_map(char::from_u32)
            .map(canonical_combining_class)
            .max();
        assert_eq!(highest, Some(canonical_combining_class('\u{345}')));
    }

    #[test]
    fn spellings_cover_the_iota_subscript_however_it_is_typed() {
        covered(
            "ᾄδω",
            &[
                "ᾳ\u{313}\u{301}δω",
                "α\u{345}\u{313}\u{301}δω",
                "ᾀ\u{301}δω",
                "ἀ\u{345}\u{301}δω",
                "ᾼ\u{313}\u{301}δω",
                "ἄ\u{345}δω",
            ],
        );
        covered(
            "ᾨδεῖον",
            &[
                "\u{1FF3}\u{313}δεῖον",
                "ᾠδεῖον",
                "ω\u{345}\u{313}δει\u{342}ον",
                "Ὠ\u{345}ΔΕΙ\u{342}ΟΝ",
            ],
        );
        covered("ᾠδαί", &["\u{1FF3}\u{313}δαί", "ὠ\u{345}δαί"]);
        covered("ῷx", &["ῳ\u{342}x", "ω\u{345}\u{342}x"]);
        covered("\u{345}x", &["ιx", "Ιx"]);
    }

    #[test]
    fn every_character_with_an_iota_subscript_is_watched_however_typed() {
        let mut checked = 0;
        for first in (0..=0x10_FFFF).filter_map(char::from_u32) {
            let decomposed: Vec<char> = first.to_string().nfd().collect();
            if first == '\u{345}' || !decomposed.contains(&'\u{345}') {
                continue;
            }
            for rest in ["", "δω", "x"] {
                let name = format!("{first}{rest}");
                let starts = watched(&name);
                for other in typed(first, rest) {
                    assert!(
                        starts.iter().any(|s| other.starts_with(s.as_str())),
                        "{other:?} ({name}) starts with none of {starts:?}"
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 1000, "{checked}");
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
