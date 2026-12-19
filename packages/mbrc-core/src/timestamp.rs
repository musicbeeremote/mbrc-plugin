use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

fn elapsed_since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UnixSecs(i64);

impl UnixSecs {
    pub fn now() -> Self {
        Self::from_epoch(elapsed_since_epoch())
    }

    fn from_epoch(elapsed: Duration) -> Self {
        Self(i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
    }

    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn get(self) -> i64 {
        self.0
    }

    pub fn offset(self, seconds: i64) -> Self {
        Self(self.0.saturating_add(seconds))
    }

    pub fn since(self, earlier: Self) -> i64 {
        self.0.saturating_sub(earlier.0)
    }

    pub fn from_nonzero(value: i64) -> Option<Self> {
        (value != 0).then_some(Self(value))
    }

    pub fn or_zero(value: Option<Self>) -> i64 {
        value.map_or(0, Self::get)
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UnixMillis(i64);

impl UnixMillis {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn now() -> Self {
        Self::from_epoch(elapsed_since_epoch())
    }

    pub fn from_epoch(elapsed: Duration) -> Self {
        Self(i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
    }

    pub fn get(self) -> i64 {
        self.0
    }

    pub fn since(self, earlier: Self) -> i64 {
        self.0.saturating_sub(earlier.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_units_stay_numeric_in_json_and_messagepack() {
        let elapsed = Duration::from_millis(12345);
        let seconds = UnixSecs::from_epoch(elapsed);
        let millis = UnixMillis::from_epoch(elapsed);
        assert_eq!(
            serde_json::to_value((seconds, millis)).unwrap(),
            serde_json::json!([12, 12345])
        );
        let bytes = rmp_serde::to_vec_named(&(seconds, millis)).unwrap();
        assert_eq!(
            rmp_serde::from_slice::<(i64, i64)>(&bytes).unwrap(),
            (12, 12345)
        );
    }

    #[test]
    fn unseen_devices_keep_the_legacy_zero_at_the_panel_boundary() {
        assert_eq!(UnixSecs::from_nonzero(0), None);
        assert_eq!(UnixSecs::or_zero(None), 0);
        assert_eq!(UnixSecs::or_zero(UnixSecs::from_nonzero(123)), 123);
    }
}
