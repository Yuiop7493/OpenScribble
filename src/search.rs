//! Finds words in the notes, with or without their capitals and accents.

use std::ops::Range;

/// `c` without its capital and its accent.
// shortcut: only the accents of western Europe, written as one character as
// Windows and Linux do. A table of Unicode if somebody needs the others.
fn plain(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    }
}

/// Where `words` is in `text`, in bytes. Nowhere if it's empty.
pub fn find(text: &str, words: &str) -> Vec<Range<usize>> {
    let words: Vec<char> = words.chars().map(plain).collect();
    let mut found = Vec::new();
    if words.is_empty() {
        return found;
    }
    let letters: Vec<(usize, char)> = text.char_indices().map(|(at, c)| (at, plain(c))).collect();
    let mut at = 0;
    while at + words.len() <= letters.len() {
        let end = at + words.len();
        if letters[at..end].iter().map(|(_, c)| c).eq(&words) {
            found.push(letters[at].0..letters.get(end).map_or(text.len(), |(at, _)| *at));
            at = end;
        } else {
            at += 1;
        }
    }
    found
}

#[cfg(test)]
#[test]
fn capitals_and_accents_do_not_count() {
    assert_eq!(
        find("Perché PERCHE perchè", "perche"),
        [0..7, 8..14, 15..22]
    );
    assert_eq!(find("京 È 東京 è", "京 È"), [0..6, 10..16]);
    assert_eq!(find("aaaaa", "aa"), [0..2, 2..4]);
    for (text, words) in [("abc", ""), ("", "a"), ("ab", "abc"), ("", "")] {
        assert!(find(text, words).is_empty());
    }
}
