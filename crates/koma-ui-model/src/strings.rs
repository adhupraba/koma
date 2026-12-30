//! The text of the interface, from Fluent messages (docs/i18n.md).
//!
//! The English messages are part of the program. The static ones have a property of the same name in the `Strings`
//! global of `ui/strings.slint`; those with arguments are formatted here for the view-models.
#![forbid(unsafe_code)]

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeSet;

pub use fluent_bundle::FluentValue;

const ENGLISH: &str = include_str!("../i18n/en/koma.ftl");

/// The texts of one language, with the English ones for what it lacks.
pub struct Strings {
    /// In the order in which they are asked.
    bundles: Vec<FluentBundle<FluentResource>>,
    /// The keys whose problem is in the log already.
    reported: RefCell<BTreeSet<String>>,
}

impl Strings {
    /// The English texts.
    #[must_use]
    pub fn english() -> Self {
        Self::of(vec![bundle("en", ENGLISH)])
    }

    /// The texts in `messages`, the content of a Fluent file, and English for keys that it lacks. `language` is a
    /// BCP 47 tag; it decides the plural forms.
    #[must_use]
    pub fn translated(language: &str, messages: &str) -> Self {
        Self::of(vec![bundle(language, messages), bundle("en", ENGLISH)])
    }

    /// English with accents and about 40 % longer, to find texts that are cut off or not translated.
    #[must_use]
    pub fn pseudo() -> Self {
        let mut english = bundle("en", ENGLISH);
        english.set_transform(Some(pseudo));
        Self::of(vec![english])
    }

    /// The text of a message without arguments.
    #[must_use]
    pub fn text(&self, key: &str) -> String {
        self.format(key, &[])
    }

    /// The text of a message with its arguments. A key that the language lacks gives the English text, and one that
    /// English lacks too gives the key; the log says so once for each key.
    #[must_use]
    pub fn format(&self, key: &str, arguments: &[(&str, FluentValue<'_>)]) -> String {
        let mut found = self
            .bundles
            .iter()
            .enumerate()
            .filter_map(|(index, bundle)| {
                let pattern = bundle.get_message(key)?.value()?;
                Some((index, bundle, pattern))
            });
        let Some((index, bundle, pattern)) = found.next() else {
            self.report(key, "no text");
            return key.to_owned();
        };
        if index > 0 {
            self.report(key, "no translation");
        }
        let arguments: FluentArgs = arguments.iter().cloned().collect();
        let mut errors = Vec::new();
        let text = bundle.format_pattern(pattern, Some(&arguments), &mut errors);
        if !errors.is_empty() {
            self.report(key, "an argument is missing or wrong");
        }
        text.into_owned()
    }

    fn of(bundles: Vec<FluentBundle<FluentResource>>) -> Self {
        Self {
            bundles,
            reported: RefCell::default(),
        }
    }

    fn report(&self, key: &str, problem: &str) {
        if self.reported.borrow_mut().insert(key.to_owned()) {
            tracing::warn!(key, problem, "text");
        }
    }
}

/// The messages of a Fluent file. What cannot be read is logged and left out.
fn bundle(language: &str, messages: &str) -> FluentBundle<FluentResource> {
    // A tag that cannot be read gives the neutral language.
    let mut bundle = FluentBundle::new(vec![language.parse().unwrap_or_default()]);
    // Marks around arguments are for text of mixed direction, which phase 1 does not support.
    bundle.set_use_isolating(false);
    let (resource, unread) = match FluentResource::try_new(messages.to_owned()) {
        Ok(resource) => (resource, 0),
        Err((resource, errors)) => (resource, errors.len()),
    };
    let repeated = bundle
        .add_resource(resource)
        .map_or_else(|errors| errors.len(), |()| 0);
    if unread + repeated > 0 {
        tracing::warn!(language, unread, repeated, "messages left out");
    }
    bundle
}

/// Accents on the vowels and two fifths more characters.
fn pseudo(text: &str) -> Cow<'_, str> {
    let accents = text.chars().map(|letter| match letter {
        'a' => 'á',
        'e' => 'é',
        'i' => 'í',
        'o' => 'ó',
        'u' => 'ú',
        'A' => 'Á',
        'E' => 'É',
        'I' => 'Í',
        'O' => 'Ó',
        'U' => 'Ú',
        other => other,
    });
    let more = (text.chars().count() * 2).div_ceil(5);
    accents.chain(std::iter::repeat_n('~', more)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluent_bundle::FluentError;
    use fluent_bundle::resolver::ResolverError;
    use fluent_bundle::resolver::errors::ReferenceKind;
    use fluent_syntax::ast::Entry;
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    /// Collects the log of the code that runs in it, one string for each line.
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn logged(run: impl FnOnce()) -> Vec<String> {
        let mut log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            // The colours of koma-viewer's features would split the fields.
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, run);
        log.flush().unwrap();
        let bytes = log.0.lock().unwrap().clone();
        let text = String::from_utf8(bytes).unwrap();
        text.lines().map(str::to_owned).collect()
    }

    /// The keys of the messages without variables, in order.
    fn static_keys(messages: &str) -> Vec<String> {
        let resource = FluentResource::try_new(messages.to_owned()).unwrap();
        let keys = resource.entries().filter_map(|entry| match entry {
            Entry::Message(message) => Some(message.id.name.to_owned()),
            _ => None,
        });
        let bundle = bundle("en", messages);
        keys.filter(|key| !uses_variables(&bundle, key)).collect()
    }

    /// Whether the text of a message asks for an argument.
    fn uses_variables(bundle: &FluentBundle<FluentResource>, key: &str) -> bool {
        let text = bundle.get_message(key).unwrap().value().unwrap();
        let mut errors = Vec::new();
        bundle.format_pattern(text, None, &mut errors);
        errors.iter().any(|error| {
            matches!(
                error,
                FluentError::ResolverError(ResolverError::Reference(
                    ReferenceKind::Variable { .. }
                ))
            )
        })
    }

    #[test]
    fn messages_with_variables_need_no_property() {
        let messages = "\
# Comment = no key
plain = Plain
named = To { $name }
left = { $minutes ->
    [one] One minute left
   *[other] Some minutes left
 }
long =
    On two
    lines
-term = Koma
about = About { -term }
broken = See { nothing }
";
        // The broken one stays, so that the test of the English texts finds it.
        assert_eq!(static_keys(messages), ["plain", "long", "about", "broken"]);
    }

    #[test]
    fn every_static_key_has_a_property_and_every_property_a_key() {
        let slint = include_str!("../../koma-ui/ui/strings.slint");
        let properties: Vec<&str> = slint
            .lines()
            .filter_map(|line| line.trim().strip_prefix("in property <string> "))
            .map(|name| name.trim_end_matches(';'))
            .collect();
        assert_eq!(properties, static_keys(ENGLISH));
        assert!(properties.contains(&"tab-home"));
    }

    #[test]
    fn every_english_message_has_a_text() {
        let log = logged(|| {
            let strings = Strings::english();
            for key in static_keys(ENGLISH) {
                let text = strings.text(&key);
                assert!(!text.is_empty() && text != key, "{key}");
            }
            assert_eq!(strings.text("tab-films"), "Films");
        });
        assert_eq!(log, [""; 0]);
    }

    #[test]
    fn a_missing_key_gives_the_english_text_and_one_log_line() {
        let log = logged(|| {
            let strings = Strings::translated("de", "tab-films = Filme");
            assert_eq!(strings.text("tab-films"), "Filme");
            assert_eq!(strings.text("tab-shows"), "Shows");
            assert_eq!(strings.text("tab-shows"), "Shows");
        });
        assert_eq!(log.len(), 1, "{log:?}");
        assert!(log[0].contains("tab-shows") && log[0].contains("no translation"));
    }

    #[test]
    fn a_key_without_any_text_gives_the_key() {
        let log = logged(|| {
            // A message with only an attribute has no text of its own.
            let strings = Strings::translated("de", "odd =\n    .hint = Hinweis");
            assert_eq!(strings.text("nothing"), "nothing");
            assert_eq!(strings.text("odd"), "odd");
        });
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(log[0].contains("no text"));
    }

    #[test]
    fn an_argument_is_inserted() {
        let messages = "left = { $minutes ->\n    [one] One minute left\n   *[other] { $minutes } minutes left\n }";
        let log = logged(|| {
            let strings = Strings::translated("en", messages);
            let left = |minutes: i32| strings.format("left", &[("minutes", minutes.into())]);
            assert_eq!(left(1), "One minute left");
            assert_eq!(left(47), "47 minutes left");
        });
        assert_eq!(log, [""; 0]);
    }

    #[test]
    fn a_missing_argument_is_logged() {
        let log = logged(|| {
            let strings = Strings::translated("en", "greeting = To { $name }");
            assert_eq!(strings.text("greeting"), "To {$name}");
        });
        assert_eq!(log.len(), 1, "{log:?}");
        assert!(log[0].contains("greeting") && log[0].contains("argument"));
    }

    #[test]
    fn messages_that_cannot_be_read_are_logged_and_the_others_kept() {
        for (messages, problem) in [
            ("tab-films = Filme\n= broken\n", "unread=1 repeated=0"),
            (
                "tab-films = Filme\ntab-films = Kino\n",
                "unread=0 repeated=1",
            ),
        ] {
            let log = logged(|| {
                let strings = Strings::translated("no language", messages);
                assert_eq!(strings.text("tab-films"), "Filme");
            });
            assert_eq!(log.len(), 1, "{log:?}");
            assert!(log[0].contains(problem), "{log:?}");
        }
    }

    #[test]
    fn the_pseudo_locale_is_longer_and_has_accents() {
        let strings = Strings::pseudo();
        assert_eq!(strings.text("tab-home"), "Hómé~~");
        // 18 characters and 8 more.
        assert_eq!(
            strings.text("menu-keyboard-shortcuts"),
            "Kéybóárd shórtcúts~~~~~~~~"
        );
        assert_eq!(pseudo("aeiouAEIOU xyz"), "áéíóúÁÉÍÓÚ xyz~~~~~~");
    }

    #[test]
    fn the_pseudo_locale_keeps_arguments() {
        let mut bundle = bundle("en", "season = Season { $name }");
        bundle.set_transform(Some(pseudo));
        let strings = Strings::of(vec![bundle]);
        let text = strings.format("season", &[("name", "one".into())]);
        assert_eq!(text, "Séásón ~~~one");
    }
}
