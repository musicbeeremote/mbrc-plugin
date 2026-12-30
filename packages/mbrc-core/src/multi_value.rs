//! How a multi-value tag such as genre splits into its values.
//!
//! MusicBee shows a multi-value field joined with `; ` and a tag written by
//! another program may use `;` or a NUL. The genre list, the genre filters and
//! distinct tag values all split the same way, so they agree on what one value
//! is. Values are compared ignoring ASCII case, as MusicBee's own lookups do.

use std::collections::HashMap;

/// What joins the values of a multi-value field when one is written.
pub const SEPARATOR: &str = "; ";

pub fn preferred_genres<'a>(genre: &'a str, genres: &'a str) -> &'a str {
    if values(genres).next().is_some() {
        genres
    } else {
        genre
    }
}

/// The values of a multi-value field, trimmed, without empties.
pub fn values(raw: &str) -> impl Iterator<Item = &str> {
    raw.split([';', '\0'])
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// The values of a multi-value field as the V6 wire carries them, one array
/// entry each.
pub fn list(raw: &str) -> Vec<&str> {
    values(raw).collect()
}

/// Whether one of the field's values is `value`.
///
/// The empty name matches a field with no value, which is how the untagged
/// group is browsed.
pub fn holds(raw: &str, value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return values(raw).next().is_none();
    }
    values(raw).any(|v| v.eq_ignore_ascii_case(value))
}

/// Each distinct value across `fields`, with how many fields hold it, by name.
///
/// Values differing only in case are one, spelled the way most fields spell
/// it. A field naming a value twice counts once, and a field with no value
/// counts under the empty name.
pub fn counts<'a>(fields: impl IntoIterator<Item = &'a str>) -> Vec<(String, u32)> {
    let mut counts = Counts::default();
    for field in fields {
        counts.add(field);
    }
    counts.finish()
}

#[derive(Default)]
struct ValueCount {
    fields: u32,
    spellings: HashMap<String, u32>,
}

#[derive(Default)]
pub(crate) struct Counts {
    by_key: HashMap<String, ValueCount>,
}

impl Counts {
    pub(crate) fn add(&mut self, raw: &str) {
        self.add_repeated(raw, 1);
    }

    pub(crate) fn add_repeated(&mut self, raw: &str, fields: u32) {
        let mut values = values(raw);
        let first = values.next().unwrap_or_default();
        self.record(first, fields);
        let mut seen: Vec<&str> = Vec::new();
        for value in values {
            if first.eq_ignore_ascii_case(value)
                || seen
                    .iter()
                    .any(|previous| value.eq_ignore_ascii_case(previous))
            {
                continue;
            }
            self.record(value, fields);
            seen.push(value);
        }
    }

    fn record(&mut self, value: &str, fields: u32) {
        let entry = self.by_key.entry(value.to_ascii_lowercase()).or_default();
        entry.fields += fields;
        if let Some(n) = entry.spellings.get_mut(value) {
            *n += fields;
        } else {
            entry.spellings.insert(value.to_owned(), fields);
        }
    }

    pub(crate) fn finish(self) -> Vec<(String, u32)> {
        let mut out: Vec<(String, u32)> = self
            .by_key
            .into_values()
            .map(|count| {
                let name = count
                    .spellings
                    .into_iter()
                    .max_by(|(a, x), (b, y)| x.cmp(y).then_with(|| b.cmp(a)))
                    .map(|(name, _)| name)
                    .unwrap_or_default();
                (name, count.fields)
            })
            .collect();
        out.sort_by(|(a, _), (b, _)| {
            a.to_ascii_lowercase()
                .cmp(&b.to_ascii_lowercase())
                .then_with(|| a.cmp(b))
        });
        out
    }
}

/// Each distinct value across `fields` with how many fields hold it, by value.
///
/// Unlike [`counts`], values differing in case stay apart, so an editor shows
/// the stray spelling it can fix. `split` splits each field into its values;
/// otherwise a field is one value. Fields with no value are left out.
pub fn distinct<'a>(fields: impl IntoIterator<Item = &'a str>, split: bool) -> Vec<(String, u32)> {
    let mut counts = Distinct::default();
    for raw in fields {
        counts.add(raw, split);
    }
    counts.finish()
}

#[derive(Default)]
pub(crate) struct Distinct(HashMap<String, u32>);

impl Distinct {
    pub(crate) fn add(&mut self, raw: &str, split: bool) {
        let mut held: Vec<&str> = if split {
            values(raw).collect()
        } else {
            Some(raw.trim())
                .filter(|v| !v.is_empty())
                .into_iter()
                .collect()
        };
        held.sort_unstable();
        held.dedup();
        for value in held {
            if let Some(n) = self.0.get_mut(value) {
                *n += 1;
            } else {
                self.0.insert(value.to_owned(), 1);
            }
        }
    }

    pub(crate) fn finish(self) -> Vec<(String, u32)> {
        let mut out: Vec<_> = self.0.into_iter().collect();
        out.sort();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_the_separators_musicbee_and_other_taggers_use() {
        let split: Vec<&str> = values("Gothic Metal; Power Metal;Metal\0Folk").collect();
        assert_eq!(split, ["Gothic Metal", "Power Metal", "Metal", "Folk"]);
        assert_eq!(values(" ; ;").count(), 0);
    }

    #[test]
    fn a_field_holds_each_of_its_values_not_only_the_first() {
        let genre = "Gothic Metal; Power Metal; Metal";
        assert!(holds(genre, "Gothic Metal"));
        assert!(holds(genre, "power metal"));
        assert!(holds(genre, "Metal"));
        assert!(!holds(genre, "Gothic"));
        assert!(!holds(genre, ""));
        assert!(holds("", ""));
    }

    #[test]
    fn a_file_with_two_genres_is_counted_under_both() {
        let out = counts(["Rock; Jazz", "Rock", "Pop"]);
        assert_eq!(
            out,
            [("Jazz".into(), 1), ("Pop".into(), 1), ("Rock".into(), 2)]
        );
    }

    #[test]
    fn values_differing_in_case_are_one_spelled_as_most_spell_it() {
        let out = counts(["Trance", "trance", "Trance", "Trance; trance"]);
        assert_eq!(out, [("Trance".into(), 4)]);
    }

    #[test]
    fn distinct_values_split_count_and_keep_case_apart() {
        let out = distinct(["Bass; Cello", "Cello", " Bass ;Bass", "bass", ""], true);
        assert_eq!(
            out,
            [("Bass".into(), 2), ("Cello".into(), 2), ("bass".into(), 1)]
        );
    }

    #[test]
    fn a_single_value_field_is_not_split() {
        assert_eq!(
            distinct(["Rock; Live", " Rock; Live "], false),
            [("Rock; Live".into(), 2)]
        );
    }

    #[test]
    fn a_field_with_no_value_counts_under_the_empty_name() {
        assert_eq!(counts(["", "Rock"]), [("".into(), 1), ("Rock".into(), 1)]);
    }

    #[test]
    fn repeated_secondary_values_count_once_and_spelling_ties_are_stable() {
        let fields = ["Jazz; rock; ROCK; Pop; pop", "ROCK\0jazz\0Pop", " ; "];
        let expected = [
            ("".to_owned(), 1),
            ("Jazz".to_owned(), 2),
            ("Pop".to_owned(), 2),
            ("ROCK".to_owned(), 2),
        ];
        assert_eq!(counts(fields), expected);
        assert_eq!(counts(fields.into_iter().rev()), expected);
    }
}
