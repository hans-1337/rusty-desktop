// SPDX-License-Identifier: GPL-3.0-only

//! What changes in the evening: warmer colors, and dark mode.

use chrono::{Local, NaiveTime};

use crate::config::{Evening, NightLight};

/// "20:30", also "8:05".
pub fn parse_time(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text.trim(), "%H:%M").ok()
}

impl Evening {
    pub fn is_now(&self) -> bool {
        self.is_at(Local::now().time())
    }

    fn is_at(&self, now: NaiveTime) -> bool {
        let (Some(from), Some(to)) = (parse_time(&self.from), parse_time(&self.to)) else {
            return false;
        };
        match from <= to {
            true => from <= now && now < to,
            // Over midnight, which is the usual case.
            false => now >= from || now < to,
        }
    }

    /// In percent, zero is off.
    pub fn warmth(&self) -> u32 {
        let on = match self.night_light {
            NightLight::Off => false,
            NightLight::Evening => self.is_now(),
            NightLight::Always => true,
        };
        if on { self.strength.min(100) } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn over_midnight() {
        let evening = |from: &str, to: &str| Evening {
            from: from.into(),
            to: to.into(),
            ..Default::default()
        };
        let at = |evening: &Evening, time| evening.is_at(parse_time(time).unwrap());
        let usual = evening("20:00", "7:00");
        assert!(at(&usual, "20:00") && at(&usual, "23:59") && at(&usual, "00:00"));
        assert!(at(&usual, "6:59") && !at(&usual, "7:00") && !at(&usual, "19:59"));
        let day = evening("8:00", "16:00");
        assert!(at(&day, "12:00") && !at(&day, "17:00") && !at(&day, "0:00"));
        // A mistake, or no time at all.
        assert!(!at(&evening("25:00", "7:00"), "23:00"));
        assert!(!at(&evening("7:00", "7:00"), "7:00"));
    }
}
