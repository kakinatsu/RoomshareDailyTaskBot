//! 請求回の期間と日付の文字。
use super::terms::kind_label;
use crate::error::{Problem, UiResult};
use roomshare_application::billing::BillingTerms;
use roomshare_domain::billing::*;

pub fn occurrence_label(o: BillingOccurrence) -> UiResult<String> {
    let period = occurrence_period(o)?;
    Ok(ja!("billing.occurrence", period = period, rule = o.rule))
}

pub fn occurrence_period(o: BillingOccurrence) -> UiResult<String> {
    let last = o
        .month
        .advance(o.interval.get().saturating_sub(1))
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    Ok(period(o.month, last))
}

pub(super) fn period(first: BillingMonth, last: BillingMonth) -> String {
    if first == last {
        ja!("billing.month", month = first.month(), year = first.year())
    } else if first.year() == last.year() {
        ja!(
            "billing.months",
            last = last.month(),
            month = first.month(),
            year = first.year()
        )
    } else {
        ja!(
            "billing.months_year",
            last = last.month(),
            last_year = last.year(),
            month = first.month(),
            year = first.year()
        )
    }
}

fn weekday_label(day: roomshare_domain::time::Weekday) -> &'static str {
    match day {
        roomshare_domain::time::Weekday::Mon => ja!("date.weekday.mon"),
        roomshare_domain::time::Weekday::Tue => ja!("date.weekday.tue"),
        roomshare_domain::time::Weekday::Wed => ja!("date.weekday.wed"),
        roomshare_domain::time::Weekday::Thu => ja!("date.weekday.thu"),
        roomshare_domain::time::Weekday::Fri => ja!("date.weekday.fri"),
        roomshare_domain::time::Weekday::Sat => ja!("date.weekday.sat"),
        roomshare_domain::time::Weekday::Sun => ja!("date.weekday.sun"),
    }
}

pub(super) fn format_jst_date(date: roomshare_domain::time::JstDate) -> String {
    ja!(
        "date.jst_date",
        day = format!("{:02}", date.day),
        month = format!("{:02}", date.month),
        weekday = weekday_label(date.weekday),
        year = format!("{:04}", date.year)
    )
}

pub(super) fn format_jst_datetime(at: roomshare_domain::time::Timestamp) -> UiResult<String> {
    let dt = at
        .jst_datetime()
        .ok_or(Problem::Ui(ja!("billing.invalid_schedule")))?;
    Ok(ja!(
        "date.jst_datetime",
        date = format_jst_date(dt.date),
        hour = format!("{:02}", dt.hour),
        minute = format!("{:02}", dt.minute)
    ))
}

pub(super) fn format_run_date(at: roomshare_domain::time::Timestamp) -> UiResult<String> {
    let dt = at
        .jst_datetime()
        .ok_or(Problem::Ui(ja!("billing.invalid_schedule")))?;
    Ok(format_jst_date(dt.date))
}

pub(super) fn plan(p: ScheduledOccurrence) -> UiResult<String> {
    Ok(ja!(
        "billing.plan",
        datetime = format_jst_datetime(p.at)?,
        period = period(p.month, p.last_month)
    ))
}

pub(super) fn schedule_summary(terms: &BillingTerms) -> UiResult<String> {
    let schedule = terms.schedule();
    let first = schedule
        .occurrence(schedule.first_month)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    Ok(ja!(
        "billing.schedule",
        datetime = format_jst_datetime(first.at)?,
        interval = schedule.interval.get(),
        kind = kind_label(terms.kind()),
        period = period(first.month, first.last_month)
    ))
}
