//! UI text lives in `locales/<language>/main.ftl` (Fluent), so adding a
//! language means adding a file, not touching the code.

use std::sync::OnceLock;

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource};
use unic_langid::LanguageIdentifier;

/// Every translation shipped with the app. The first one is the fallback
/// for unknown languages and for strings a translation is missing.
const LOCALES: &[(&str, &str)] = &[
    ("en-US", include_str!("../locales/en-US/main.ftl")),
    ("it-IT", include_str!("../locales/it-IT/main.ftl")),
];

static BUNDLES: OnceLock<Vec<FluentBundle<FluentResource>>> = OnceLock::new();

/// Picks the system language, or `NOTES_LANG` if set (e.g. `NOTES_LANG=en`).
pub fn init() {
    let wanted = std::env::var("NOTES_LANG")
        .ok()
        .or_else(sys_locale::get_locale)
        .unwrap_or_default();
    let language = wanted
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let chosen = LOCALES
        .iter()
        .position(|(tag, _)| tag.split('-').next() == Some(language.as_str()))
        .unwrap_or(0);

    let mut order = vec![chosen];
    if chosen != 0 {
        order.push(0);
    }
    let bundles = order
        .into_iter()
        .map(|i| bundle(LOCALES[i].0, LOCALES[i].1))
        .collect();
    let _ = BUNDLES.set(bundles);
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
    let bundles = BUNDLES.get().expect("i18n::init() runs first");
    let mut values = FluentArgs::new();
    for (name, value) in args {
        values.set(*name, value.clone());
    }
    bundles
        .iter()
        .find_map(|bundle| {
            let pattern = bundle.get_message(id)?.value()?;
            Some(
                bundle
                    .format_pattern(pattern, Some(&values), &mut vec![])
                    .into_owned(),
            )
        })
        .unwrap_or_else(|| id.to_owned())
}
