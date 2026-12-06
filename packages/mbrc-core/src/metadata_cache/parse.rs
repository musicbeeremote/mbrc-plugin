//! The one parser per tag a track carries as text: year, duration, rating.

/// The first four-digit year in a MusicBee year tag, which may be a full date
/// (`"12/03/2007"` -> 2007). A 2-digit year yields `None`.
///
/// The one parser for every year tag, so a track reads the same from the cache
/// as from the host.
pub(crate) fn parse_year(raw: &str) -> Option<i64> {
    raw.split(|c: char| !c.is_ascii_digit())
        .filter(|t| t.len() == 4)
        .filter_map(|t| t.parse::<i64>().ok())
        .find(|y| (1000..=9999).contains(y))
}

/// [`parse_year`] as the cache stores it: zero when the tag says nothing.
pub(crate) fn year_or_zero(raw: &str) -> i32 {
    parse_year(raw).map_or(0, |y| y as i32)
}

/// `"m:ss"`, `"h:mm:ss"` or `"ss"` to milliseconds; `None` for an empty,
/// zero, negative or overflowing value.
///
/// MusicBee reports an unknown length, such as a stream's, as zero.
///
/// The one parser for a duration tag, so a cached track and a live read of it agree.
pub(crate) fn parse_duration_ms(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let mut total_secs: i64 = 0;
    for part in raw.split(':') {
        let n: i64 = part.trim().parse().ok()?;
        if n < 0 {
            return None;
        }
        total_secs = total_secs.checked_mul(60)?.checked_add(n)?;
    }
    total_secs.checked_mul(1000).filter(|&ms| ms > 0)
}

/// A rating tag, under either decimal separator, as 0-5; `None` when unrated.
///
/// The one parser for a rating, so a cached track and a live read of it agree.
pub(crate) fn parse_rating(raw: &str) -> Option<f64> {
    let value: f64 = raw.trim().replace(',', ".").parse().ok()?;
    (value > 0.0).then(|| value.min(5.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_year_tag_that_is_a_whole_date_still_yields_its_year() {
        assert_eq!(parse_year("2007"), Some(2007));
        assert_eq!(parse_year("12/03/2007"), Some(2007));
        assert_eq!(parse_year("2007-03-12"), Some(2007));
        assert_eq!(parse_year("[1998]"), Some(1998));
        assert_eq!(parse_year("1998;2001"), Some(1998));
        // Nothing four-digit to take, so the album is undated rather than wrong.
        assert_eq!(year_or_zero(""), 0);
        assert_eq!(year_or_zero("07"), 0);
        assert_eq!(year_or_zero("12345"), 0);
        assert_eq!(year_or_zero("unknown"), 0);
    }

    /// MusicBee reports a rating in the running culture, so half a star arrives
    /// with either separator.
    #[test]
    fn a_rating_parses_under_either_decimal_separator() {
        assert_eq!(parse_rating("3.5"), Some(3.5));
        assert_eq!(parse_rating("3,5"), Some(3.5));
        assert_eq!(parse_rating(""), None);
        assert_eq!(parse_rating("none"), None);
        assert_eq!(parse_rating("0"), None);
        assert_eq!(parse_rating("7"), Some(5.0));
    }
}
