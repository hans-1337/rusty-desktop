// SPDX-License-Identifier: GPL-3.0-only

//! The desktop speaks English and Czech. Every text is written in both
//! languages at the place where it is used: `t("Sound", "Zvuk")`.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::Language;

static CZECH: AtomicBool = AtomicBool::new(false);

pub fn set(language: Language) {
    CZECH.store(language == Language::Czech, Ordering::Relaxed);
}

pub fn is_czech() -> bool {
    CZECH.load(Ordering::Relaxed)
}

pub fn t(english: &'static str, czech: &'static str) -> &'static str {
    if is_czech() { czech } else { english }
}

/// `month` goes from 1 to 12.
pub fn month(month: u32) -> &'static str {
    const ENGLISH: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const CZECH: [&str; 12] = [
        "leden",
        "únor",
        "březen",
        "duben",
        "květen",
        "červen",
        "červenec",
        "srpen",
        "září",
        "říjen",
        "listopad",
        "prosinec",
    ];
    let index = (month as usize).clamp(1, 12) - 1;
    t(ENGLISH[index], CZECH[index])
}

/// For a date: "26. prosince" instead of "prosinec".
pub fn month_of(number: u32) -> &'static str {
    const CZECH: [&str; 12] = [
        "ledna",
        "února",
        "března",
        "dubna",
        "května",
        "června",
        "července",
        "srpna",
        "září",
        "října",
        "listopadu",
        "prosince",
    ];
    let index = (number as usize).clamp(1, 12) - 1;
    t(month(number), CZECH[index])
}

/// `day` goes from 0 (Monday) to 6.
pub fn weekday_name(day: usize) -> &'static str {
    const ENGLISH: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    const CZECH: [&str; 7] = [
        "Pondělí",
        "Úterý",
        "Středa",
        "Čtvrtek",
        "Pátek",
        "Sobota",
        "Neděle",
    ];
    t(ENGLISH[day.min(6)], CZECH[day.min(6)])
}

/// Two letters, `day` goes from 0 (Monday) to 6.
pub fn weekday(day: usize) -> &'static str {
    const ENGLISH: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
    const CZECH: [&str; 7] = ["Po", "Út", "St", "Čt", "Pá", "So", "Ne"];
    t(ENGLISH[day % 7], CZECH[day % 7])
}
