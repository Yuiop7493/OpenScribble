//! The web addresses in the text of a note.

use std::ops::Range;

/// Where each address is in `line`, in bytes, and what it opens. In Markdown
/// also the words of `[words](address)` are part of it.
pub fn find(line: &str) -> Vec<(Range<usize>, String)> {
    // As long as the line: only the letters of English change.
    let lower = line.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    loop {
        let starts = ["https://", "http://", "www."]
            .into_iter()
            .filter_map(|start| {
                let mut places = lower[from..].match_indices(start).map(|(at, _)| from + at);
                let word = |at: &usize| !line[..*at].ends_with(char::is_alphanumeric);
                Some((places.find(word)?, start))
            });
        let Some((at, start)) = starts.min() else {
            return found;
        };
        let address = &line[at + start.len()..];
        let address = &address[..length(address)];
        from = at + start.len() + address.len();
        if address.is_empty() {
            continue;
        }
        let start = if start == "www." {
            "https://www."
        } else {
            start
        };
        let words = line[..at]
            .strip_suffix("](")
            .and_then(|before| before.rfind('['));
        let place = match words {
            Some(words) if line[from..].starts_with(')') => words..from + 1,
            _ => at..from,
        };
        found.push((place, format!("{start}{address}")));
    }
}

/// Where an address ends: before a space or a bracket that closes one opened
/// earlier, and without the full stop of the sentence.
fn length(text: &str) -> usize {
    let mut open = 0;
    let ends = |c: char| {
        match c {
            '(' => open += 1,
            ')' if open == 0 => return true,
            ')' => open -= 1,
            _ => {}
        }
        c.is_whitespace() || c.is_control() || "<>\"`[]{}|\\^«»“”".contains(c)
    };
    let end = text.find(ends).unwrap_or(text.len());
    text[..end]
        .trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '’', '*', '…'])
        .len()
}

#[cfg(test)]
#[test]
fn addresses_are_found_in_a_line() {
    for (line, expected) in [
        (
            "vedi https://a.it/b?c=1&d=è.",
            &[("https://a.it/b?c=1&d=è", "https://a.it/b?c=1&d=è")][..],
        ),
        (
            "(http://a.it/x_(y)), dopo",
            &[("http://a.it/x_(y)", "http://a.it/x_(y)")],
        ),
        (
            "Www.A.it e Https://B.it!",
            &[
                ("Www.A.it", "https://www.A.it"),
                ("Https://B.it", "https://B.it"),
            ],
        ),
        (
            "un [bel sito](https://a.it), e ![](photos/a.png)",
            &[("[bel sito](https://a.it)", "https://a.it")],
        ),
        (
            "**https://a.it** <https://b.it>",
            &[
                ("https://a.it", "https://a.it"),
                ("https://b.it", "https://b.it"),
            ],
        ),
        ("https:// www. awww.a.it file://a javascript:x", &[]),
        ("", &[]),
    ] {
        let found = find(line);
        let found: Vec<_> = found
            .iter()
            .map(|(at, url)| (&line[at.clone()], url.as_str()))
            .collect();
        assert_eq!(found, expected, "{line}");
    }
}
