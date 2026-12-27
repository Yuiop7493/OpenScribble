//! UI text lives in `locales/<language>/main.ftl` (Fluent), so adding a
//! language means adding a file, not touching the code.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource};
use unic_langid::LanguageIdentifier;

/// Every translation shipped with the app. The first one is the fallback
/// for unknown languages and for strings a translation is missing.
const LOCALES: [(&str, &str); 2] = [
    ("en-US", include_str!("../locales/en-US/main.ftl")),
    ("it-IT", include_str!("../locales/it-IT/main.ftl")),
];

static BUNDLES: LazyLock<[FluentBundle<FluentResource>; LOCALES.len()]> =
    LazyLock::new(|| LOCALES.map(|(tag, source)| bundle(tag, source)));

/// Which of them the app shows.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// Picks `NOTES_LANG` if set (e.g. `NOTES_LANG=en`), otherwise the language
/// `chosen` in the settings, otherwise the system's.
pub fn init(chosen: Option<&str>) {
    let forced = std::env::var("NOTES_LANG").ok();
    let wanted = [forced, chosen.map(str::to_owned), sys_locale::get_locale()];
    let known = wanted.iter().flatten().find_map(|language| find(language));
    CURRENT.store(known.unwrap_or(0), Ordering::Relaxed);
}

/// The translation for a language written as `it`, `it-IT`, `it_IT.UTF-8`...
fn find(language: &str) -> Option<usize> {
    let short = |tag: &str| tag.split(['-', '_']).next().map(str::to_ascii_lowercase);
    LOCALES
        .iter()
        .position(|(tag, _)| short(tag) == short(language))
}

/// Shows the app in one of its languages from now on.
pub fn choose(language: &str) {
    if let Some(index) = find(language) {
        CURRENT.store(index, Ordering::Relaxed);
    }
}

/// The place of the language that shows among all of them.
pub fn current() -> usize {
    CURRENT.load(Ordering::Relaxed)
}

/// The text for `id` in all the languages.
pub fn everywhere(id: &str) -> impl Iterator<Item = String> {
    (0..LOCALES.len()).map(move |i| translated(i, id, &FluentArgs::new()).unwrap_or_default())
}

/// All the languages, each with its name in that language.
pub fn languages() -> impl Iterator<Item = (&'static str, String)> {
    LOCALES.iter().map(|(tag, _)| *tag).zip(everywhere("language-name"))
}

fn bundle(tag: &str, source: &str) -> FluentBundle<FluentResource> {
    let language: LanguageIdentifier = tag.parse().expect("valid language tag");
    let mut bundle = FluentBundle::new_concurrent(vec![language]);
    let resource = FluentResource::try_new(source.to_owned())
        .unwrap_or_else(|(_, errors)| panic!("bad {tag} translation file: {errors:?}"));
    bundle
        .add_resource(resource)
        .unwrap_or_else(|errors| panic!("bad {tag} translation file: {errors:?}"));
    bundle
}

/// The text for `id` in the user's language.
pub fn t(id: &str) -> String {
    t_with(id, &[])
}

/// The text for `id`, filling in `{ $name }` placeholders.
pub fn t_with(id: &str, args: &[(&str, String)]) -> String {
    let mut values = FluentArgs::new();
    for (name, value) in args {
        values.set(*name, value.clone());
    }
    [CURRENT.load(Ordering::Relaxed), 0]
        .into_iter()
        .find_map(|index| translated(index, id, &values))
        .unwrap_or_else(|| id.to_owned())
}

fn translated(index: usize, id: &str, values: &FluentArgs) -> Option<String> {
    let bundle = &BUNDLES[index];
    let pattern = bundle.get_message(id)?.value()?;
    let text = bundle.format_pattern(pattern, Some(values), &mut vec![]);
    Some(text.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_found_and_complete() {
        assert_eq!(find("it_IT.UTF-8"), find("it"));
        assert_eq!(find("xx"), None);
        let names: Vec<_> = languages().map(|(_, name)| name).collect();
        assert_eq!(names, ["English", "Italiano"]);
        let [english, italian] = LOCALES.map(|(_, source)| {
            let ids = source.lines().filter_map(|line| line.split_once(" = "));
            ids.map(|(id, _)| id).collect::<Vec<_>>()
        });
        assert_eq!(english, italian);
    }
}
