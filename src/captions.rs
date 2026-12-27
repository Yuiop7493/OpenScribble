//! What the photos show: a few words for what can be seen and the text that is
//! in them, so that the search finds them. `vision` makes the captions; they
//! are kept one per line, next to the notes or with the locked ones.

use std::collections::BTreeMap;

use crate::{i18n, search};

/// The things that `vision` knows, one per line. Each language has its words,
/// in the order of the languages of `i18n`: the first one is what the user
/// sees, the search finds them all.
pub const THINGS: &str = include_str!("../assets/things/words.txt");

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Caption {
    /// Which photo it's about: another one can take its name.
    pub stamp: String,
    /// The first English word of each thing.
    pub things: Vec<String>,
    /// On one line.
    pub text: String,
}

/// By the link of the photo.
pub type Captions = BTreeMap<String, Caption>;

/// The first English word of a line of `THINGS`.
pub fn name(line: &str) -> &str {
    line.split([',', '=']).next().unwrap_or_default().trim_end()
}

impl Caption {
    fn lines(&self) -> impl Iterator<Item = &'static str> {
        let line = |thing| THINGS.lines().find(|line| name(line) == thing);
        self.things
            .iter()
            .filter_map(move |thing| line(thing.as_str()))
    }

    /// The things in the user's language.
    pub fn seen(&self) -> String {
        let first = |line: &'static str| {
            let words = line.split(" = ").nth(i18n::current()).unwrap_or(line);
            name(words)
        };
        self.lines().map(first).collect::<Vec<_>>().join(", ")
    }

    /// True if the photo has all of these words.
    pub fn has(&self, words: &str) -> bool {
        let has = |word: &str| {
            let there = |text: &str| !search::find(text, word).is_empty();
            there(&self.text) || self.lines().any(there)
        };
        words.split_whitespace().all(has)
    }
}

/// Lines that say something else are left out.
pub fn read(text: &str) -> Captions {
    let caption = |line: &str| {
        let mut parts = line.splitn(4, '\t').map(str::to_owned);
        let mut next = || parts.next();
        let (link, stamp, things, text) = (next()?, next()?, next()?, next()?);
        let things = things.split(", ").filter(|thing| !thing.is_empty());
        let things = things.map(str::to_owned).collect();
        Some((
            link,
            Caption {
                stamp,
                things,
                text,
            },
        ))
    };
    text.lines().filter_map(caption).collect()
}

pub fn write(captions: &Captions) -> String {
    let line = |(link, caption): (&String, &Caption)| {
        let text: Vec<_> = caption.text.split_whitespace().collect();
        let things = caption.things.join(", ");
        format!("{link}\t{}\t{things}\t{}\n", caption.stamp, text.join(" "))
    };
    captions.iter().map(line).collect()
}

#[cfg(test)]
#[test]
fn captions_are_kept_and_found() {
    let caption = Caption {
        stamp: "12 34".to_owned(),
        things: vec!["dog".to_owned(), "beach".to_owned()],
        text: "Bagno\tPerché\n 12,50".to_owned(),
    };
    for (words, found) in [
        ("cane", true),
        ("CANI spiaggia", true),
        ("dog perche", true),
        ("12,50", true),
        ("cane gatto", false),
        ("gatto", false),
    ] {
        assert_eq!(caption.has(words), found, "{words}");
    }
    // In the language of this computer, if another test chose it.
    assert!(["dog, beach", "cane, spiaggia"].contains(&caption.seen().as_str()));

    let nothing = Caption {
        stamp: "1".to_owned(),
        ..Caption::default()
    };
    let link = |name: &str| format!("photos/{name}");
    let captions = Captions::from([(link("a.png"), caption), (link("b.png"), nothing)]);
    let kept = read(&format!("{}something else\n", write(&captions)));
    assert_eq!(kept[&link("a.png")].text, "Bagno Perché 12,50");
    assert_eq!(kept[&link("a.png")].things, captions[&link("a.png")].things);
    assert_eq!(
        (&kept[&link("b.png")], kept.len()),
        (&captions[&link("b.png")], 2)
    );
}

/// Each thing has a word in every language, and a name that no other has.
#[cfg(test)]
#[test]
fn every_thing_has_its_words() {
    let names: std::collections::BTreeSet<_> = THINGS.lines().map(name).collect();
    assert_eq!(names.len(), THINGS.lines().count());
    for line in THINGS.lines() {
        let words: Vec<_> = line.split(" = ").collect();
        assert_eq!(words.len(), i18n::languages().count(), "{line}");
        assert!(words.iter().all(|words| !name(words).is_empty()), "{line}");
    }
}
