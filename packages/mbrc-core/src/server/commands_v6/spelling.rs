//! The V6 names of the host's enums.
//!
//! Each enum's names are one table that printing and parsing both read, so a
//! value is never sent in a spelling a request naming it would be refused for.
//! A closed enum's unknown value is rejected, never coerced (#118 §2.1).

use mbrc_wire::v6::ErrorCode;

use super::V6Error;
use crate::protocol::messages::{LastfmStatus, PlayState, QueueType, RepeatMode, ShuffleMode};

/// An enum with a V6 name for each value a client may send or be sent.
pub(crate) trait V6Name: Copy + PartialEq + 'static {
    /// Every value with its name. A value missing here prints as its
    /// [`stand_in`](Self::stand_in).
    const NAMES: &'static [(Self, &'static str)];
    /// How an unknown name is described: "unknown {WHAT}: {name}".
    const WHAT: &'static str;

    /// The value a host-only one is shown as, such as `Undefined`.
    fn stand_in(self) -> Self {
        self
    }

    fn v6_name(self) -> &'static str {
        let shown = self.stand_in();
        Self::NAMES
            .iter()
            .find(|(value, _)| *value == shown)
            .map_or("", |(_, name)| name)
    }

    fn from_v6(name: &str) -> Result<Self, V6Error> {
        Self::NAMES
            .iter()
            .find(|(_, known)| *known == name)
            .map(|(value, _)| *value)
            .ok_or_else(|| {
                V6Error::new(
                    ErrorCode::InvalidField,
                    format!("unknown {}: {name}", Self::WHAT),
                )
            })
    }
}

impl V6Name for PlayState {
    const NAMES: &'static [(Self, &'static str)] = &[
        (PlayState::Playing, "playing"),
        (PlayState::Paused, "paused"),
        (PlayState::Stopped, "stopped"),
    ];
    const WHAT: &'static str = "play state";

    fn stand_in(self) -> Self {
        match self {
            PlayState::Undefined => PlayState::Stopped,
            other => other,
        }
    }
}

impl V6Name for ShuffleMode {
    const NAMES: &'static [(Self, &'static str)] = &[
        (ShuffleMode::Off, "off"),
        (ShuffleMode::Shuffle, "shuffle"),
        (ShuffleMode::AutoDj, "autodj"),
    ];
    const WHAT: &'static str = "shuffle mode";
}

impl V6Name for RepeatMode {
    const NAMES: &'static [(Self, &'static str)] = &[
        (RepeatMode::None, "none"),
        (RepeatMode::All, "all"),
        (RepeatMode::One, "one"),
    ];
    const WHAT: &'static str = "repeat mode";

    fn stand_in(self) -> Self {
        match self {
            RepeatMode::Undefined => RepeatMode::None,
            other => other,
        }
    }
}

/// The V4 wire spells the last one `add-all`; that spelling stays in the V4 codec.
impl V6Name for QueueType {
    const NAMES: &'static [(Self, &'static str)] = &[
        (QueueType::Next, "next"),
        (QueueType::Last, "last"),
        (QueueType::PlayNow, "now"),
        (QueueType::AddAndPlay, "add_all"),
    ];
    const WHAT: &'static str = "queue mode";
}

impl V6Name for LastfmStatus {
    const NAMES: &'static [(Self, &'static str)] = &[
        (LastfmStatus::Normal, "normal"),
        (LastfmStatus::Love, "love"),
        (LastfmStatus::Ban, "ban"),
    ];
    const WHAT: &'static str = "lfm status";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trips<T: V6Name + std::fmt::Debug>() {
        for (value, name) in T::NAMES {
            assert_eq!(value.v6_name(), *name);
            assert_eq!(T::from_v6(name).unwrap(), *value);
        }
    }

    #[test]
    fn every_name_parses_back_to_the_value_it_prints() {
        round_trips::<PlayState>();
        round_trips::<ShuffleMode>();
        round_trips::<RepeatMode>();
        round_trips::<QueueType>();
        round_trips::<LastfmStatus>();
    }

    #[test]
    fn a_host_only_value_prints_as_its_stand_in() {
        assert_eq!(PlayState::Undefined.v6_name(), "stopped");
        assert_eq!(RepeatMode::Undefined.v6_name(), "none");
    }

    #[test]
    fn an_unknown_name_is_refused_with_what_it_was_meant_to_be() {
        let refused = QueueType::from_v6("add-all").unwrap_err();
        assert_eq!(refused.code, ErrorCode::InvalidField);
        assert_eq!(refused.message, "unknown queue mode: add-all");
    }
}
