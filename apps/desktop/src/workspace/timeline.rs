use std::{sync::Arc, time::Duration};

use chrono::{
    DateTime, Datelike, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc,
};
use chrono_tz::Tz;
use desktop_runtime::{SessionId, SessionSummary};
use grail_fs_sync_core::normalize_folder_path;

const UPCOMING_WINDOW_MS: i64 = 5 * 60 * 1000;
const UPCOMING_DAYS: u64 = 4;

pub fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|date| date.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(value, "%Y-%m-%d")
                .ok()
                .map(|date| date.and_hms_opt(0, 0, 0).unwrap().and_utc())
        })
}

fn all_day_span(start: &str, end: &str) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let first = NaiveDate::parse_from_str(start.trim().get(..10)?, "%Y-%m-%d").ok()?;
    let end = end.trim();
    let written = DateTime::parse_from_rfc3339(end)
        .map(|end| end.naive_local())
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(end, "%Y-%m-%dT%H:%M:%S").ok())
        .or_else(|| {
            NaiveDate::parse_from_str(end, "%Y-%m-%d")
                .ok()
                .and_then(|end| end.and_hms_opt(0, 0, 0))
        });
    let last = written.map_or(first, |end| (end - TimeDelta::seconds(1)).date());
    let midnight = |day: NaiveDate| day.and_hms_opt(0, 0, 0).map(|day| day.and_utc());
    Some((
        midnight(first)?,
        midnight(last.max(first) + chrono::Days::new(1))?,
    ))
}

pub fn local_time(date: DateTime<Utc>, timezone: Option<Tz>) -> DateTime<FixedOffset> {
    match timezone {
        Some(timezone) => date.with_timezone(&timezone).fixed_offset(),
        None => date.with_timezone(&Local).fixed_offset(),
    }
}

pub fn folder_label(path: &str) -> String {
    let normalized = normalize_folder_path(path.trim()).unwrap_or_default();
    if normalized.encode_utf16().count() > 200
        || normalized
            .split('/')
            .any(|segment| segment.encode_utf16().count() > 80)
    {
        String::new()
    } else {
        normalized
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    Time,
    Date,
}

#[cfg(test)]
pub fn bucket(date: NaiveDate, today: NaiveDate) -> (String, Precision) {
    let (label, _, precision) = bucket_for_locale(date, today, crate::i18n::SOURCE_LOCALE);
    (label, precision)
}

fn bucket_for_locale(
    date: NaiveDate,
    today: NaiveDate,
    locale: &str,
) -> (String, &'static str, Precision) {
    let days = date.signed_duration_since(today).num_days();
    let (label, resolved_locale) = match days {
        0 => {
            let text = crate::i18n::t_resolved_for(locale, "Today");
            (text.text.to_owned(), text.locale)
        }
        -1 => {
            let text = crate::i18n::t_resolved_for(locale, "Yesterday");
            (text.text.to_owned(), text.locale)
        }
        1 => {
            let text = crate::i18n::t_resolved_for(locale, "Tomorrow");
            (text.text.to_owned(), text.locale)
        }
        -6..=-2 => {
            let abs_days = (-days).to_string();
            crate::i18n::tf_resolved_for(
                locale,
                "{absDays} days ago",
                &[("absDays", abs_days.as_str())],
            )
        }
        2..=6 => {
            let abs_days = days.to_string();
            crate::i18n::tf_resolved_for(
                locale,
                "in {absDays} days",
                &[("absDays", abs_days.as_str())],
            )
        }
        -27..=27 => {
            let weeks = (days.unsigned_abs() + 3) / 7;
            let weeks_str = weeks.to_string();
            let (label, resolved_locale) = match (days < 0, weeks) {
                (true, 1) => {
                    let text = crate::i18n::t_resolved_for(locale, "a week ago");
                    (text.text.to_owned(), text.locale)
                }
                (true, _) => crate::i18n::tf_resolved_for(
                    locale,
                    "{weeks} weeks ago",
                    &[("weeks", weeks_str.as_str())],
                ),
                (false, 1) => {
                    let text = crate::i18n::t_resolved_for(locale, "next week");
                    (text.text.to_owned(), text.locale)
                }
                (false, _) => crate::i18n::tf_resolved_for(
                    locale,
                    "in {weeks} weeks",
                    &[("weeks", weeks_str.as_str())],
                ),
            };
            return (label, resolved_locale, Precision::Date);
        }
        _ => {
            let months = ((date.year() - today.year()) * 12 + date.month() as i32
                - today.month() as i32)
                .unsigned_abs()
                .max(1);
            let months_str = months.to_string();
            let (label, resolved_locale) = match (days < 0, months) {
                (true, 1) => {
                    let text = crate::i18n::t_resolved_for(locale, "a month ago");
                    (text.text.to_owned(), text.locale)
                }
                (true, _) => crate::i18n::tf_resolved_for(
                    locale,
                    "{months} months ago",
                    &[("months", months_str.as_str())],
                ),
                (false, 1) => {
                    let text = crate::i18n::t_resolved_for(locale, "next month");
                    (text.text.to_owned(), text.locale)
                }
                (false, _) => crate::i18n::tf_resolved_for(
                    locale,
                    "in {months} months",
                    &[("months", months_str.as_str())],
                ),
            };
            return (label, resolved_locale, Precision::Date);
        }
    };
    (label, resolved_locale, Precision::Time)
}

pub fn timestamp(
    date: DateTime<FixedOffset>,
    precision: Precision,
    current_year: i32,
    use_24_hour_time: bool,
) -> String {
    let time = date
        .format(if use_24_hour_time {
            "%H:%M"
        } else {
            "%-I:%M %p"
        })
        .to_string();
    if precision == Precision::Time {
        return time;
    }
    format!("{}, {time}", day_label(date.date_naive(), current_year))
}

pub fn item_time(
    item: &Item,
    all_day: bool,
    timezone: Option<Tz>,
    current_year: i32,
    use_24_hour_time: bool,
) -> String {
    let Some(start) = item.start else {
        return String::new();
    };
    match (all_day, item.precision) {
        (false, precision) => timestamp(
            local_time(start, timezone),
            precision,
            current_year,
            use_24_hour_time,
        ),
        (true, Precision::Time) => String::new(),
        (true, Precision::Date) => day_label(start.date_naive(), current_year),
    }
}

fn day_label(day: NaiveDate, current_year: i32) -> String {
    day.format(if day.year() == current_year {
        "%b %-d"
    } else {
        "%b %-d, %Y"
    })
    .to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Session(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub source: Source,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub precision: Precision,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Section {
        label: Arc<str>,
        locale: &'static str,
    },
    Upcoming,
    Heading {
        label: Arc<str>,
        locale: Option<&'static str>,
    },
    Item {
        item: usize,
    },
}

impl Row {
    fn label(&self) -> Option<&Arc<str>> {
        match self {
            Row::Section { label, .. } | Row::Heading { label, .. } => Some(label),
            Row::Upcoming | Row::Item { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpcomingDay {
    pub date: NaiveDate,
    pub items: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub rows: Vec<Row>,
    pub items: Vec<Item>,
    pub upcoming: Option<Vec<UpcomingDay>>,
    pub meeting: Option<usize>,
    pub now: Option<DateTime<Utc>>,
}

impl Timeline {
    pub fn order(&self) -> impl Iterator<Item = usize> + '_ {
        let upcoming = self.upcoming.iter().flatten();
        upcoming
            .flat_map(|day| day.items.iter().copied())
            .chain(self.rows.iter().filter_map(|row| match row {
                Row::Item { item } => Some(*item),
                _ => None,
            }))
    }

    pub fn label_for(&self, row: usize) -> Option<(usize, &Arc<str>)> {
        self.rows
            .get(..=row.min(self.rows.len().checked_sub(1)?))?
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, row)| row.label().map(|label| (index, label)))
    }

    pub fn label_after(&self, row: usize) -> Option<(usize, &Arc<str>)> {
        self.rows
            .iter()
            .enumerate()
            .skip(row + 1)
            .find_map(|(index, row)| row.label().map(|label| (index, label)))
    }

    pub fn next_refresh(&self) -> Duration {
        let Some(now) = self.now else {
            return Duration::from_secs(60);
        };
        let now_ms = now.timestamp_millis();
        let mut next = now_ms - now_ms.rem_euclid(60_000) + 60_000 + 100;
        for item in &self.items {
            let Some(start) = item.start.map(|start| start.timestamp_millis()) else {
                continue;
            };
            let end = item.end.map(|end| end.timestamp_millis() + 1);
            for deadline in [Some(start - UPCOMING_WINDOW_MS), Some(start), end]
                .into_iter()
                .flatten()
            {
                if deadline > now_ms && deadline < next {
                    next = deadline;
                }
            }
        }
        Duration::from_millis((next - now_ms).max(1) as u64)
    }
}

struct Bucket {
    label: Arc<str>,
    locale: Option<&'static str>,
    items: Vec<usize>,
}

pub struct SessionActivity<'a> {
    pub title: &'a str,
    pub created_at: &'a str,
    pub event_start: &'a str,
    pub event_end: &'a str,
    pub has_event: bool,
    pub has_content: bool,
}

pub fn is_empty_past_session_fields(
    activity: SessionActivity<'_>,
    now: DateTime<Utc>,
    locale: &str,
) -> bool {
    if !is_untouched(&activity, locale) {
        return false;
    }
    let start = if activity.event_start.is_empty() {
        parse_time(activity.created_at)
    } else {
        parse_time(activity.event_start)
    };
    let end = parse_time(activity.event_end).filter(|_| !activity.event_start.is_empty());
    end.or(start).is_some_and(|until| until <= now)
}

fn is_untouched(activity: &SessionActivity<'_>, locale: &str) -> bool {
    if activity.has_content {
        return false;
    }
    let title = activity.title.trim();
    activity.has_event
        || title.is_empty()
        || title.eq_ignore_ascii_case("untitled note")
        || title.eq_ignore_ascii_case("untitled")
        || title == crate::i18n::t_for(locale, "Untitled Note")
        || title == crate::i18n::t_for(locale, "Untitled")
}

fn activity(session: &SessionSummary) -> SessionActivity<'_> {
    SessionActivity {
        title: &session.title,
        created_at: &session.created_at,
        event_start: &session.event_start,
        event_end: &session.event_end,
        has_event: session.has_event,
        has_content: session.has_content,
    }
}

#[cfg(test)]
pub fn build(sessions: &[SessionSummary], now: DateTime<Utc>, timezone: Option<Tz>) -> Timeline {
    build_for_locale(sessions, now, timezone, crate::i18n::SOURCE_LOCALE, |_| {
        false
    })
}

pub fn build_for_locale(
    sessions: &[SessionSummary],
    now: DateTime<Utc>,
    timezone: Option<Tz>,
    locale: &str,
    keep_empty: impl Fn(&SessionId) -> bool,
) -> Timeline {
    let today = local_time(now, timezone).date_naive();
    let last = today + chrono::Days::new(UPCOMING_DAYS);
    let upper = day_start(last, timezone);
    let ahead = |item: &Item, all_day: bool| {
        if all_day {
            item.end.is_some_and(|end| end.date_naive() > today)
        } else {
            item.start.is_some_and(|start| start > now) || item.end.is_some_and(|end| end > now)
        }
    };
    let soon = |item: &Item, all_day: bool| {
        item.start.is_some_and(|start| {
            if all_day {
                start.date_naive() < last
            } else {
                start < upper
            }
        })
    };
    let mut items = Vec::new();
    let mut upcoming = Vec::new();
    let mut past = Vec::new();
    for (index, session) in sessions.iter().enumerate() {
        let all_day = session.event_all_day;
        let span = all_day
            .then(|| all_day_span(&session.event_start, &session.event_end))
            .flatten();
        let (start, end) = match span {
            Some((start, end)) => (Some(start), Some(end)),
            None => (
                parse_time(session.starts_at()),
                parse_time(&session.event_end).filter(|_| !session.event_start.is_empty()),
            ),
        };
        let item = Item {
            source: Source::Session(index),
            start,
            end,
            precision: Precision::Date,
        };
        let empty_past = match span {
            Some(_) => !ahead(&item, true) && is_untouched(&activity(session), locale),
            None => is_empty_past_session_fields(activity(session), now, locale),
        };
        if empty_past && !keep_empty(&session.id) {
            continue;
        }
        if !ahead(&item, all_day) {
            past.push(items.len());
        } else if soon(&item, all_day) {
            upcoming.push(items.len());
        } else {
            continue;
        }
        items.push(item);
    }
    let title = |item: &Item| -> &str {
        match item.source {
            Source::Session(index) => &sessions[index].title,
        }
    };
    let all_day = |item: &Item| match item.source {
        Source::Session(index) => sessions[index].event_all_day,
    };
    let date = |item: &Item, start: DateTime<Utc>| {
        if all_day(item) {
            start.date_naive()
        } else {
            local_time(start, timezone).date_naive()
        }
    };

    let day = |item: &Item| {
        item.start
            .map_or(today, |start| date(item, start).max(today))
    };
    let leads = |item: &Item| item.start.is_some_and(|start| start <= now) && !all_day(item);
    upcoming.sort_by(|&left, &right| {
        let (left, right) = (&items[left], &items[right]);
        day(left)
            .cmp(&day(right))
            .then_with(|| leads(right).cmp(&leads(left)))
            .then_with(|| left.start.cmp(&right.start))
            .then_with(|| title(left).cmp(title(right)))
    });
    let mut days: Vec<UpcomingDay> = Vec::new();
    for index in upcoming {
        let date = day(&items[index]);
        match days.last_mut() {
            Some(last) if last.date == date => last.items.push(index),
            _ => days.push(UpcomingDay {
                date,
                items: vec![index],
            }),
        }
    }

    past.sort_by(|&left, &right| {
        let (left, right) = (&items[left], &items[right]);
        let on = |item: &Item| item.start.map(|start| date(item, start));
        let order = on(left)
            .cmp(&on(right))
            .then_with(|| all_day(right).cmp(&all_day(left)))
            .then_with(|| left.start.cmp(&right.start));
        order.reverse().then_with(|| title(left).cmp(title(right)))
    });
    let mut buckets: Vec<Bucket> = Vec::new();
    for index in past.iter().copied() {
        let (label, resolved_locale, precision) = match items[index].start {
            Some(start) => bucket_for_locale(date(&items[index], start), today, locale),
            None => (
                "Undated".into(),
                crate::i18n::SOURCE_LOCALE,
                Precision::Date,
            ),
        };
        items[index].precision = precision;
        match buckets.last_mut() {
            Some(bucket) if *bucket.label == *label => bucket.items.push(index),
            _ => buckets.push(Bucket {
                label: label.into(),
                locale: Some(resolved_locale),
                items: vec![index],
            }),
        }
    }

    let section = |msgid| {
        let label = crate::i18n::t_resolved_for(locale, msgid);
        Row::Section {
            label: label.text.into(),
            locale: label.locale,
        }
    };
    let upcoming = (!days.is_empty()).then_some(days);
    let mut rows = Vec::new();
    if upcoming.is_some() {
        rows.extend([section("Upcoming"), Row::Upcoming]);
    }
    for bucket in buckets {
        rows.push(Row::Heading {
            label: bucket.label,
            locale: bucket.locale,
        });
        rows.extend(bucket.items.into_iter().map(|item| Row::Item { item }));
    }

    let meeting = meeting(&items, now, all_day);
    Timeline {
        rows,
        items,
        upcoming,
        meeting,
        now: Some(now),
    }
}

fn day_start(day: NaiveDate, timezone: Option<Tz>) -> DateTime<Utc> {
    let midnight = day.and_hms_opt(0, 0, 0).unwrap();
    let local = match timezone {
        Some(timezone) => timezone
            .from_local_datetime(&midnight)
            .earliest()
            .map(|date| date.with_timezone(&Utc)),
        None => Local
            .from_local_datetime(&midnight)
            .earliest()
            .map(|date| date.with_timezone(&Utc)),
    };
    local.unwrap_or_else(|| midnight.and_utc())
}

fn meeting(items: &[Item], now: DateTime<Utc>, all_day: impl Fn(&Item) -> bool) -> Option<usize> {
    let mut active: Option<(usize, DateTime<Utc>)> = None;
    let mut nearest: Option<(usize, i64)> = None;
    for (index, item) in items.iter().enumerate() {
        let Some(start) = item.start else {
            continue;
        };
        if all_day(item) {
            continue;
        }
        if let Some(end) = item.end
            && end > start
            && start <= now
            && now <= end
        {
            if active.is_none_or(|(_, current)| end < current) {
                active = Some((index, end));
            }
            continue;
        }
        let diff = (start - now).num_milliseconds();
        if diff > 0 && diff <= UPCOMING_WINDOW_MS && nearest.is_none_or(|(_, best)| diff < best) {
            nearest = Some((index, diff));
        }
    }
    active
        .map(|(index, _)| index)
        .or(nearest.map(|(index, _)| index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_runtime::SessionId;

    fn at(value: &str) -> DateTime<Utc> {
        parse_time(value).unwrap()
    }

    fn session(id: &str, title: &str, created_at: &str, folder: &str) -> SessionSummary {
        SessionSummary {
            id: SessionId(id.into()),
            title: title.into(),
            updated_at: created_at.into(),
            created_at: created_at.into(),
            folder_path: folder.into(),
            tag_line: "".into(),
            event_start: "".into(),
            event_end: "".into(),
            event_all_day: false,
            event_color: "".into(),
            has_event: false,
            has_content: false,
        }
    }

    fn labels(timeline: &Timeline, sessions: &[SessionSummary]) -> Vec<String> {
        let title = |item: usize| match timeline.items[item].source {
            Source::Session(index) => sessions[index].title.to_string(),
        };
        timeline
            .rows
            .iter()
            .flat_map(|row| match row {
                Row::Section { label, .. } => vec![format!("## {label}")],
                Row::Upcoming => match timeline.upcoming.as_deref() {
                    Some([]) => vec!["(nothing upcoming)".into()],
                    days => days
                        .unwrap_or_default()
                        .iter()
                        .flat_map(|day| {
                            day.items.iter().map(|&item| {
                                format!("{} {}", day.date.format("%m-%d"), title(item))
                            })
                        })
                        .collect(),
                },
                Row::Heading { label, .. } => vec![format!("# {label}")],
                Row::Item { item } => vec![title(*item)],
            })
            .collect()
    }

    const UTC: Option<Tz> = Some(chrono_tz::UTC);

    #[test]
    fn upcoming_lists_future_notes_by_day_and_past_notes_only_started_ones() {
        let now = at("2026-11-16T12:00:00Z");
        let mut prep = session("c", "Prep notes", "2026-11-10T09:00:00Z", "");
        prep.event_start = "2026-11-17T08:00:00Z".into();
        prep.event_end = "2026-11-17T08:30:00Z".into();
        let mut offsite = session("d", "Offsite notes", "2026-11-10T09:00:00Z", "");
        offsite.event_start = "2026-11-21T09:00:00Z".into();
        let sessions = [
            session("a", "Morning notes", "2026-11-16T09:00:00Z", ""),
            session("b", "Last week", "2026-11-09T09:00:00Z", ""),
            prep,
            offsite,
        ];
        let timeline = build(&sessions, now, UTC);
        assert_eq!(
            labels(&timeline, &sessions),
            [
                "## Upcoming",
                "11-17 Prep notes",
                "# Today",
                "Morning notes",
                "# a week ago",
                "Last week"
            ]
        );
        assert_eq!(timeline.meeting, None);
    }

    #[test]
    fn a_meeting_in_progress_leads_upcoming_then_soonest_first() {
        let now = at("2026-11-16T12:15:00Z");
        let mut design = session("a", "Design review notes", "2026-11-16T10:00:00Z", "");
        design.event_start = "2026-11-16T11:00:00Z".into();
        design.event_end = "2026-11-16T12:30:00Z".into();
        let sessions = [design];
        let mut lunch = session("b", "Lunch notes", "2026-11-16T10:00:00Z", "");
        lunch.event_start = "2026-11-16T12:30:00Z".into();
        lunch.event_end = "2026-11-16T13:00:00Z".into();
        let sessions = [lunch, sessions[0].clone()];
        let timeline = build(&sessions, now, UTC);
        assert_eq!(
            labels(&timeline, &sessions),
            [
                "## Upcoming",
                "11-16 Design review notes",
                "11-16 Lunch notes",
            ]
        );
        assert_eq!(timeline.meeting, Some(1));
    }

    #[test]
    fn all_day_notes_keep_their_dates_outside_utc() {
        let los_angeles = Some(chrono_tz::America::Los_Angeles);
        let now = at("2026-12-11T07:00:00Z");
        let mut retreat = session("a", "Retreat notes", "2026-12-01T10:00:00Z", "");
        retreat.has_event = true;
        retreat.event_all_day = true;
        retreat.event_start = "2026-12-11T00:00:00+00:00".into();
        retreat.event_end = "2026-12-12T00:00:00+00:00".into();
        let sessions = [retreat];
        let timeline = build(&sessions, now, los_angeles);
        assert_eq!(
            labels(&timeline, &sessions),
            ["## Upcoming", "12-11 Retreat notes"]
        );
    }

    #[test]
    fn empty_all_day_notes_leave_once_their_last_day_ends_here() {
        let los_angeles = Some(chrono_tz::America::Los_Angeles);
        let sessions = [
            ("a", "Holiday", "2026-12-10", "2026-12-11"),
            ("b", "Offsite", "2026-12-10T00:00:00", "2026-12-11T00:00:00"),
        ]
        .map(|(id, title, start, end)| {
            let mut note = session(id, title, "2026-12-01T10:00:00Z", "");
            note.has_event = true;
            note.event_all_day = true;
            note.event_start = start.into();
            note.event_end = end.into();
            note
        });
        let shown = |now: &str| {
            let timeline = build(&sessions, at(now), los_angeles);
            labels(&timeline, &sessions)
        };
        assert_eq!(
            shown("2026-12-11T07:59:59Z"),
            ["## Upcoming", "12-10 Holiday", "12-10 Offsite"]
        );
        assert_eq!(shown("2026-12-11T08:00:00Z"), Vec::<String>::new());
    }

    #[test]
    fn all_day_past_notes_sit_on_their_own_date_without_a_time() {
        let los_angeles = Some(chrono_tz::America::Los_Angeles);
        let now = at("2026-12-12T20:00:00Z");
        let sessions = [
            (
                "a",
                "Morning",
                "2026-12-10T18:00:00Z",
                "2026-12-10T19:00:00Z",
            ),
            ("b", "Holiday", "2026-12-10", "2026-12-11"),
            (
                "c",
                "Evening",
                "2026-12-10T01:00:00Z",
                "2026-12-10T02:00:00Z",
            ),
        ]
        .map(|(id, title, start, end)| {
            let mut note = session(id, title, "2026-12-01T10:00:00Z", "");
            note.has_event = true;
            note.has_content = true;
            note.event_all_day = !start.contains('T');
            note.event_start = start.into();
            note.event_end = end.into();
            note
        });
        let timeline = build(&sessions, now, los_angeles);
        assert_eq!(
            labels(&timeline, &sessions),
            [
                "# 2 days ago",
                "Morning",
                "Holiday",
                "# 3 days ago",
                "Evening"
            ]
        );
        let mut holiday = timeline
            .items
            .iter()
            .find(|item| item.source == Source::Session(1))
            .unwrap()
            .clone();
        assert_eq!(item_time(&holiday, true, los_angeles, 2026, false), "");
        holiday.precision = Precision::Date;
        assert_eq!(
            item_time(&holiday, true, los_angeles, 2026, false),
            "Dec 10"
        );
    }

    #[test]
    fn meetings_within_five_minutes_mark_the_upcoming_meeting() {
        let now = at("2026-11-16T11:55:30Z");
        let sessions = [
            ("a", "Soon", "2026-11-16T11:59:00Z"),
            ("b", "Later", "2026-11-16T12:01:00Z"),
        ]
        .map(|(id, title, start)| {
            let mut note = session(id, title, "2026-11-16T09:00:00Z", "");
            note.event_start = start.into();
            note.event_end = "2026-11-16T12:30:00Z".into();
            note
        });
        let timeline = build(&sessions, now, UTC);
        assert_eq!(
            timeline.items[timeline.meeting.unwrap()].start,
            Some(at("2026-11-16T11:59:00Z"))
        );
        assert_eq!(timeline.next_refresh(), Duration::from_secs(30));

        let quiet = build(&[], now, UTC);
        assert_eq!(quiet.meeting, None);
        assert_eq!(quiet.next_refresh(), Duration::from_millis(30_100));
    }

    #[test]
    fn upcoming_shows_only_while_something_is_upcoming() {
        let now = at("2026-11-16T12:00:00Z");
        let past = [session("a", "Morning notes", "2026-11-16T09:00:00Z", "")];

        let notes_only = build(&past, now, UTC);
        assert_eq!(notes_only.upcoming, None);
        assert_eq!(labels(&notes_only, &past), ["# Today", "Morning notes"]);

        assert!(build(&[], now, UTC).rows.is_empty());

        let mut standup = session("b", "Standup", "2026-11-16T09:00:00Z", "");
        standup.event_start = "2026-11-18T09:30:00Z".into();
        standup.event_end = "2026-11-18T09:45:00Z".into();
        let upcoming = [standup];
        assert_eq!(
            labels(&build(&upcoming, now, UTC), &upcoming),
            ["## Upcoming", "11-18 Standup"]
        );
    }

    #[test]
    fn the_next_bucket_pushes_the_sticky_heading_out() {
        let now = at("2026-11-16T12:00:00Z");
        let sessions = [
            session("a", "Yesterday note", "2026-11-15T09:00:00Z", ""),
            session("b", "Older", "2026-11-12T09:00:00Z", ""),
        ];
        let timeline = build(&sessions, now, UTC);
        assert_eq!(
            labels(&timeline, &sessions),
            ["# Yesterday", "Yesterday note", "# 4 days ago", "Older"]
        );
        let sticky = |row| {
            let (index, label) = timeline.label_for(row).unwrap();
            (
                label.to_string(),
                timeline.label_after(index).map(|(i, _)| i),
            )
        };
        assert_eq!(sticky(1), ("Yesterday".into(), Some(2)));
        assert_eq!(sticky(3), ("4 days ago".into(), None));
    }

    #[test]
    fn sidebar_folders_follow_shipping_normalization_and_utf16_limits() {
        for (input, expected) in [
            ("  Work\\日本語/  ", "Work/日本語"),
            ("   ", ""),
            ("/Work", ""),
            ("Work//Meetings", ""),
            ("Work/../Meetings", ""),
            ("./Work", ""),
        ] {
            assert_eq!(folder_label(input), expected);
        }
        assert_eq!(folder_label(&"🚀".repeat(40)), "🚀".repeat(40));
        assert_eq!(folder_label(&"🚀".repeat(41)), "");
        assert_eq!(folder_label(&format!("{0}/{0}/{0}", "a".repeat(70))), "");
    }

    fn time(date: DateTime<FixedOffset>, today: NaiveDate, use_24_hour_time: bool) -> String {
        let precision = bucket(date.date_naive(), today).1;
        timestamp(date, precision, today.year(), use_24_hour_time)
    }

    #[test]
    fn timeline_timestamps_keep_time_and_only_show_the_year_when_needed() {
        let today = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        for (date, twelve_hour, twenty_four_hour) in [
            ("2026-01-15T00:05:00Z", "12:05 AM", "00:05"),
            ("2026-01-15T12:05:00Z", "12:05 PM", "12:05"),
            ("2026-01-09T23:59:00Z", "11:59 PM", "23:59"),
            ("2026-01-08T13:02:00Z", "Jan 8, 1:02 PM", "Jan 8, 13:02"),
            ("2026-01-21T13:02:00Z", "1:02 PM", "13:02"),
            ("2026-01-22T13:02:00Z", "Jan 22, 1:02 PM", "Jan 22, 13:02"),
            (
                "2025-12-31T13:02:00Z",
                "Dec 31, 2025, 1:02 PM",
                "Dec 31, 2025, 13:02",
            ),
        ] {
            let date = DateTime::parse_from_rfc3339(date).unwrap();
            assert_eq!(time(date, today, false), twelve_hour);
            assert_eq!(time(date, today, true), twenty_four_hour);
        }
    }

    #[test]
    fn timeline_timezone_applies_to_grouping_year_boundaries_and_dst() {
        let zone = Some(chrono_tz::America::Los_Angeles);
        let date = |value: &str| local_time(at(value), zone);
        let previous_year = date("2026-01-01T00:30:00Z");
        let today = date("2026-01-08T00:00:00Z").date_naive();
        assert_eq!(bucket(previous_year.date_naive(), today).0, "a week ago");
        assert_eq!(time(previous_year, today, false), "Dec 31, 2025, 4:30 PM");

        let before = date("2026-03-08T09:59:00Z");
        let after = date("2026-03-08T10:00:00Z");
        assert_eq!(time(before, after.date_naive(), false), "1:59 AM");
        assert_eq!(time(after, after.date_naive(), false), "3:00 AM");
        assert_eq!(bucket(before.date_naive(), after.date_naive()).0, "Today");

        for instant in ["2026-11-01T08:30:00Z", "2026-11-01T09:30:00Z"] {
            let repeated_hour = date(instant);
            assert_eq!(
                time(repeated_hour, repeated_hour.date_naive(), true),
                "01:30"
            );
        }
    }

    #[test]
    fn timeline_buckets_match_the_source_relative_day_week_and_month_boundaries() {
        let today = NaiveDate::from_ymd_opt(2026, 9, 21).unwrap();
        for (days, label) in [
            (0, "Today"),
            (-1, "Yesterday"),
            (1, "Tomorrow"),
            (-6, "6 days ago"),
            (-7, "a week ago"),
            (-11, "2 weeks ago"),
            (-28, "a month ago"),
            (14, "in 2 weeks"),
        ] {
            assert_eq!(bucket(today + chrono::Duration::days(days), today).0, label);
        }
    }

    #[test]
    fn localized_timeline_labels_sections_and_buckets_without_english_prefix_matching() {
        let now = at("2026-11-16T12:00:00Z");
        let sessions = [
            session("a", "Morning notes", "2026-11-16T09:00:00Z", ""),
            session("b", "Last week", "2026-11-09T09:00:00Z", ""),
        ];
        let mut review = session("c", "Review", "2026-11-10T09:00:00Z", "");
        review.event_start = "2026-11-16T14:00:00Z".into();
        review.event_end = "2026-11-16T15:00:00Z".into();
        let sessions = [review, sessions[0].clone(), sessions[1].clone()];
        for (locale, upcoming, today) in
            [("ko", "## 예정", "# 오늘"), ("es", "## Próximos", "# Hoy")]
        {
            let timeline = build_for_locale(&sessions, now, UTC, locale, |_| false);
            assert_eq!(
                labels(&timeline, &sessions),
                [
                    upcoming,
                    "11-16 Review",
                    today,
                    "Morning notes",
                    "# a week ago",
                    "Last week",
                ]
            );
        }
    }

    #[test]
    fn hides_empty_past_event_and_untitled_sessions_while_keeping_upcoming_active_and_populated() {
        let now = at("2026-11-16T12:00:00Z");
        let mut past_empty_event =
            session("past-empty", "DEFCON 1", "2026-11-11T10:00:00Z", "Work");
        past_empty_event.has_event = true;
        past_empty_event.event_start = "2026-11-11T10:00:00Z".into();
        past_empty_event.event_end = "2026-11-11T11:00:00Z".into();

        let mut past_noted_event =
            session("past-noted", "1:1 Sync", "2026-11-16T09:00:00Z", "Work");
        past_noted_event.has_event = true;
        past_noted_event.has_content = true;
        past_noted_event.event_start = "2026-11-16T09:00:00Z".into();
        past_noted_event.event_end = "2026-11-16T10:00:00Z".into();

        let mut upcoming_empty_event =
            session("upcoming-empty", "DEFCON 1", "2026-11-16T14:00:00Z", "Work");
        upcoming_empty_event.has_event = true;
        upcoming_empty_event.event_start = "2026-11-16T14:00:00Z".into();
        upcoming_empty_event.event_end = "2026-11-16T15:00:00Z".into();

        let past_untitled = session("past-untitled", "Untitled note", "2026-11-15T10:00:00Z", "");
        let past_titled = session("past-titled", "Scratchpad", "2026-11-15T11:00:00Z", "");

        let sessions = [
            past_empty_event,
            past_noted_event,
            upcoming_empty_event,
            past_untitled,
            past_titled,
        ];

        let date_timeline = build(&sessions, now, UTC);
        assert_eq!(
            labels(&date_timeline, &sessions),
            [
                "## Upcoming",
                "11-16 DEFCON 1",
                "# Today",
                "1:1 Sync",
                "# Yesterday",
                "Scratchpad",
            ]
        );

        let active_id = SessionId("past-empty".into());
        let kept_while_active =
            build_for_locale(&sessions, now, UTC, crate::i18n::SOURCE_LOCALE, |id| {
                id == &active_id
            });
        assert_eq!(
            labels(&kept_while_active, &sessions)
                .iter()
                .filter(|label| label.ends_with("DEFCON 1"))
                .count(),
            2
        );
    }
}
