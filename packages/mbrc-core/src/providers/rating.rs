use std::num::NonZeroU8;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum TrackRating {
    Unrated,
    Bomb,
    Stars(HalfStars),
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct HalfStars(NonZeroU8);

impl TryFrom<u8> for HalfStars {
    type Error = u8;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        NonZeroU8::new(value)
            .filter(|n| n.get() <= 10)
            .map(Self)
            .ok_or(value)
    }
}

impl From<HalfStars> for u8 {
    fn from(value: HalfStars) -> Self {
        value.0.get()
    }
}

impl TrackRating {
    pub(crate) fn from_number(value: f64) -> Option<Self> {
        if value == 0.0 {
            return Some(Self::Bomb);
        }
        let halves = value * 2.0;
        if !(1.0..=10.0).contains(&halves) || halves.fract() != 0.0 {
            return None;
        }
        HalfStars::try_from(halves as u8).ok().map(Self::Stars)
    }

    pub(crate) fn from_tag(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Some(Self::Unrated);
        }
        if !raw
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b','))
        {
            return None;
        }
        Self::from_number(raw.replace(',', ".").parse().ok()?)
    }

    pub(crate) fn number(self) -> Option<f64> {
        match self {
            Self::Unrated => None,
            Self::Bomb => Some(0.0),
            Self::Stars(halves) => Some(f64::from(u8::from(halves)) / 2.0),
        }
    }

    pub(crate) fn tag(self) -> String {
        self.number().map(|n| n.to_string()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_round_trip_preserves_clear_bomb_and_every_half_star() {
        assert_eq!(TrackRating::from_tag(""), Some(TrackRating::Unrated));
        assert_eq!(TrackRating::Unrated.tag(), "");
        assert_eq!(TrackRating::from_tag("0,0"), Some(TrackRating::Bomb));
        for halves in 0..=10 {
            let number = f64::from(halves) / 2.0;
            let rating = TrackRating::from_number(number).unwrap();
            assert_eq!(rating.number(), Some(number));
            assert_eq!(TrackRating::from_tag(&rating.tag()), Some(rating));
            assert_eq!(
                TrackRating::from_tag(&rating.tag().replace('.', ",")),
                Some(rating)
            );
        }
    }

    #[test]
    fn invalid_host_values_are_neither_clears_nor_bombs() {
        for raw in ["-1", "7", "NaN", "inf", "3.7", "bad", "1e-500", "0,0.0"] {
            assert_eq!(TrackRating::from_tag(raw), None);
        }
    }
}
