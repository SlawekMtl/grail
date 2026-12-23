use std::{cell::RefCell, collections::HashMap, sync::Arc};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use desktop_runtime::{CancellationToken, Result, RuntimeHandle, SessionId};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, KeyDownEvent, Render,
    SharedString, Subscription, Task, Window, div, prelude::*, px, rgb,
};
use serde_json::{Value, json};
use sqlx::SqliteConnection;

use super::super::{contacts::avatar, mutations::failure};
use crate::ui::a11y::Accessible;
use crate::{
    application::toasts,
    meeting::{
        speaker::{SelfIdentity, self_display_label},
        widgets::spinner,
    },
    ui::{
        components::floating,
        input::{InputEvent, TextInput},
        theme::{MEDIUM, Theme, radius, theme},
    },
};

const CONTENT_WIDTH: f32 = 248.;
const ADD_FAILED: &str = "meeting-info-add-participant-failed";
const REMOVE_FAILED: &str = "meeting-info-remove-participant-failed";
const DATE_FAILED: &str = "meeting-info-date-failed";
const PERSON_ROW_HEIGHT: f32 = 28.;
const PERSON_SLOT: f32 = 20.;
const PERSON_AVATAR: f32 = 18.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clock {
    pub use_24_hour_time: bool,
    pub timezone: Option<Tz>,
}

pub(super) const INFO_QUERY: &str = "SELECT s.id, s.folder_path, s.started_at, s.created_at, s.event_json, s.series_id, e.title AS calendar_title, e.started_at AS calendar_start,
               COALESCE(e.recurrence_series_id, '') AS event_series_id,
               (SELECT json_group_array(json_object('id', p.id, 'human_id', p.human_id, 'contact', p.contact,
                   'source', p.source, 'name', p.name, 'own_name', p.own_name, 'email', p.email,
                   'avatar', p.avatar))
                FROM (SELECT participant.id, participant.human_id, participant.source, human.id AS contact,
                        COALESCE(NULLIF(human.name, ''), participant.display_name) AS name,
                        COALESCE(human.name, '') AS own_name,
                        COALESCE(NULLIF(human.email, ''), participant.email) AS email,
                        CASE WHEN json_valid(human.metadata_json)
                          THEN json_extract(human.metadata_json, '$.avatarDataUrl') END AS avatar
                      FROM session_participants AS participant
                      LEFT JOIN humans AS human
                        ON human.id = participant.human_id AND human.deleted_at IS NULL
                      WHERE participant.session_id = s.id AND participant.deleted_at IS NULL
                      ORDER BY name, email, participant.id) p) AS participants,
               me.id AS self_human_id, me.name AS self_name, s.owner_user_id AS owner_id,
               (SELECT json_group_array(human.email) FROM humans AS human
                 WHERE human.deleted_at IS NULL AND human.email <> ''
                   AND (human.id = s.owner_user_id OR human.id = me.id)) AS self_emails,
               COALESCE(
                 (SELECT COALESCE(event.participants_json, '[]') FROM events AS event
                   WHERE event.deleted_at IS NULL AND event.id = s.event_id),
                 (SELECT event.participants_json FROM events AS event
                   WHERE event.deleted_at IS NULL AND event.tracking_id_event <> ''
                     AND event.tracking_id_event = CASE WHEN json_valid(s.event_json)
                       THEN json_extract(s.event_json, '$.tracking_id') ELSE '' END
                     AND event.calendar_id = CASE WHEN json_valid(s.event_json)
                       THEN json_extract(s.event_json, '$.calendar_id') ELSE '' END
                   ORDER BY event.started_at, event.id
                   LIMIT 1)) AS attendees
             FROM sessions s
             LEFT JOIN events e ON e.id = s.event_id AND e.deleted_at IS NULL
             LEFT JOIN (SELECT human.id, human.name FROM app_settings AS setting
                 JOIN humans AS human ON human.deleted_at IS NULL AND human.id = CASE
                   WHEN json_valid(setting.value_json) THEN json_extract(setting.value_json, '$')
                   ELSE trim(setting.value_json) END
                 WHERE setting.id = 'self_human_id') AS me ON 1
             WHERE s.id = ? AND s.deleted_at IS NULL";

impl Clock {
    fn format(&self, at: DateTime<Utc>, date: bool) -> String {
        let time = if self.use_24_hour_time {
            "%H:%M"
        } else {
            "%-I:%M %p"
        };
        let pattern = if date {
            format!("%b %-d, %Y {time}")
        } else {
            time.to_owned()
        };
        match self.timezone {
            Some(zone) => at.with_timezone(&zone).format(&pattern).to_string(),
            None => at.with_timezone(&Local).format(&pattern).to_string(),
        }
    }

    fn time(&self, at: DateTime<Utc>, locale: &str) -> String {
        let at = match self.timezone {
            Some(zone) => at.with_timezone(&zone).fixed_offset(),
            None => at.with_timezone(&Local).fixed_offset(),
        };
        if self.use_24_hour_time {
            return at.format("%H:%M").to_string();
        }
        let msgid = if at.hour() < 12 {
            "{time} AM"
        } else {
            "{time} PM"
        };
        crate::i18n::tf_for(locale, msgid, &[("time", &at.format("%-I:%M").to_string())])
    }

    fn day(&self, at: DateTime<Utc>) -> chrono::NaiveDate {
        match self.timezone {
            Some(zone) => at.with_timezone(&zone).date_naive(),
            None => at.with_timezone(&Local).date_naive(),
        }
    }
}

fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|date| date.with_timezone(&Utc))
        .ok()
}

fn event_time(start: &str, end: &str, clock: Clock) -> String {
    let Some(start) = parse_time(start) else {
        return String::new();
    };
    let first = clock.format(start, true);
    match parse_time(end) {
        Some(end) => {
            let same_day = clock.day(start) == clock.day(end);
            format!("{first} to {}", clock.format(end, !same_day))
        }
        None => first,
    }
}

fn parse_local(value: &str) -> Option<DateTime<Utc>> {
    let value = value.trim();
    let naive = ["%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M:%S"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(value, format).ok())?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|local| local.with_timezone(&Utc))
}

fn link_domain(link: &str) -> Option<String> {
    url::Url::parse(link)
        .ok()?
        .host_str()
        .map(|host| host.replacen("www.", "", 1))
}

fn description_parts(description: &str) -> Vec<(String, bool)> {
    let pattern = regex::Regex::new(r#"(?i)https?://[^\s<>"'`]+"#).expect("constant expression");
    let mut parts = Vec::new();
    let mut last = 0;
    for found in pattern.find_iter(description) {
        if found.start() > last {
            parts.push((description[last..found.start()].to_owned(), false));
        }
        let mut url = found.as_str();
        while !url.is_empty() && url::Url::parse(url).is_err() {
            if !url.ends_with(['.', ',', '!', '?', ';', ':', ')', ']', '}']) {
                break;
            }
            url = &url[..url.len() - 1];
        }
        if url.is_empty() || url::Url::parse(url).is_err() {
            parts.push((found.as_str().to_owned(), false));
        } else {
            parts.push((url.to_owned(), true));
            if url.len() < found.as_str().len() {
                parts.push((found.as_str()[url.len()..].to_owned(), false));
            }
        }
        last = found.end();
    }
    if last < description.len() {
        parts.push((description[last..].to_owned(), false));
    }
    parts
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Event {
    title: String,
    started_at: String,
    ended_at: String,
    location: String,
    meeting_link: String,
    description: String,
}

impl Event {
    fn parse(raw: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(raw).ok()?;
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
        value.is_object().then(|| Self {
            title: text("title"),
            started_at: text("started_at"),
            ended_at: text("ended_at"),
            location: text("location"),
            meeting_link: text("meeting_link"),
            description: text("description"),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Participant {
    id: Arc<str>,
    human: Arc<str>,
    name: Arc<str>,
    own_name: Arc<str>,
    is_me: bool,
    contact: bool,
    avatar: Option<SharedString>,
}

struct People {
    me: SelfIdentity,
    participants: Vec<Participant>,
    attended: bool,
    visible: Vec<(Arc<str>, Arc<str>)>,
}

fn people(row: &Value) -> People {
    let rows: Vec<Value> = row["participants"]
        .as_str()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    let me = SelfIdentity::from_human(
        row["self_human_id"].as_str().map(str::to_owned),
        row["self_name"].as_str(),
    );
    let ids: Vec<&str> = [me.human_id.as_deref(), row["owner_id"].as_str()]
        .into_iter()
        .flatten()
        .filter(|id| !id.is_empty())
        .collect();
    let normalized = |email: &str| email.trim().to_lowercase();
    let emails: Vec<String> = row["self_emails"]
        .as_str()
        .and_then(|json| serde_json::from_str::<Vec<String>>(json).ok())
        .unwrap_or_default()
        .iter()
        .map(|email| normalized(email))
        .filter(|email| !email.is_empty())
        .collect();
    let is_me =
        |human: &str, email: &str| ids.contains(&human) || emails.contains(&normalized(email));
    let mut visible = Vec::new();
    let participants = rows
        .iter()
        .filter(|p| p["source"] != "excluded")
        .filter_map(|p| {
            let id = p["id"].as_str()?;
            let human = p["human_id"].as_str().unwrap_or_default();
            let name = p["name"].as_str().unwrap_or_default().trim();
            let email = p["email"].as_str().unwrap_or_default().trim();
            let is_me = is_me(human, email);
            let label = if name.is_empty() { email } else { name };
            if !is_me && !label.is_empty() {
                visible.push((
                    p["contact"].as_str().unwrap_or_default().into(),
                    label.into(),
                ));
            }
            Some(Participant {
                id: id.into(),
                human: human.into(),
                name: name.into(),
                own_name: p["own_name"].as_str().unwrap_or_default().trim().into(),
                is_me,
                contact: p["contact"].as_str().is_some_and(|id| !id.is_empty()),
                avatar: p["avatar"]
                    .as_str()
                    .filter(|avatar| !avatar.is_empty())
                    .map(|avatar| SharedString::from(avatar.to_owned())),
            })
        })
        .collect();
    let attendees: Vec<Value> = row["attendees"]
        .as_str()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    let current_user = |attendee: &Value| {
        attendee["is_current_user"] == true
            || attendee["is_current_user"] == 1
            || is_me("", attendee["email"].as_str().unwrap_or_default())
    };
    let attended = attendees.iter().any(current_user);
    if visible.is_empty() && !rows.iter().any(|row| row["source"] == "excluded") {
        visible.extend(
            attendees
                .iter()
                .filter(|entry| !current_user(entry))
                .filter_map(|entry| {
                    let name = [entry["name"].as_str(), entry["email"].as_str()]
                        .into_iter()
                        .flatten()
                        .map(str::trim)
                        .find(|s| !s.is_empty())?;
                    Some(("".into(), name.into()))
                }),
        );
    }
    People {
        me,
        participants,
        attended,
        visible,
    }
}

impl Participant {
    fn shown(&self) -> bool {
        self.is_me || !self.name.is_empty()
    }
}

#[derive(Default)]
pub(super) struct Metadata {
    pub event: Option<SharedString>,
    pub people: Vec<(Arc<str>, Arc<str>)>,
    start: Option<DateTime<Utc>>,
}

impl Metadata {
    pub fn from_row(row: &Value) -> Self {
        let event = row["event_json"].as_str().and_then(Event::parse);
        let title = row["calendar_title"]
            .as_str()
            .or_else(|| event.as_ref().map(|e| e.title.as_str()));
        let start = [
            row["calendar_start"].as_str(),
            event.as_ref().map(|e| e.started_at.as_str()),
            row["started_at"].as_str(),
            row["created_at"].as_str(),
        ]
        .into_iter()
        .flatten()
        .find_map(parse_time);
        Self {
            event: title.map(|s| SharedString::from(s.trim().to_owned())),
            people: people(row).visible,
            start,
        }
    }

    pub fn date(&self, clock: Clock, cx: &gpui::App) -> Option<String> {
        self.date_for(clock, crate::i18n::current_locale(cx))
    }

    fn date_for(&self, clock: Clock, locale: &str) -> Option<String> {
        let start = self.start?;
        let days = (clock.day(start) - clock.day(Utc::now())).num_days();
        let day = match days {
            0 => crate::i18n::t_static(locale, "Today").to_owned(),
            1 => crate::i18n::t_static(locale, "Tomorrow").to_owned(),
            -1 => crate::i18n::t_static(locale, "Yesterday").to_owned(),
            _ => clock.day(start).format("%b %-d, %Y").to_string(),
        };
        Some(crate::i18n::tf_for(
            locale,
            "{day}, {time}",
            &[("day", &day), ("time", &clock.time(start, locale))],
        ))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Candidate {
    id: Arc<str>,
    name: Arc<str>,
    email: Arc<str>,
    phone: Arc<str>,
    job_title: Arc<str>,
}

pub(super) fn options(input: &str, humans: &[Candidate], added: &[Arc<str>]) -> Vec<Candidate> {
    let search = input.to_lowercase();
    let mut matches: Vec<Candidate> = humans
        .iter()
        .filter(|human| !added.contains(&human.id))
        .filter(|human| {
            [&human.name, &human.email, &human.phone]
                .iter()
                .any(|field| field.to_lowercase().contains(&search))
        })
        .cloned()
        .collect();
    let trimmed = input.trim();
    if !trimmed.is_empty()
        && !matches
            .iter()
            .any(|human| human.name.to_lowercase() == search)
    {
        matches.insert(
            0,
            Candidate {
                id: "".into(),
                name: trimmed.into(),
                email: "".into(),
                phone: "".into(),
                job_title: "".into(),
            },
        );
    }
    matches
}

pub enum MeetingInfoEvent {
    DateChanged,
}

struct Pending {
    key: usize,
    human: Option<Arc<str>>,
    name: Arc<str>,
}

pub struct MeetingInfo {
    runtime: RuntimeHandle,
    session: SessionId,
    clock: Clock,
    created_at: Arc<str>,
    pending_created_at: Option<Arc<str>>,
    event: Option<Event>,
    focus: FocusHandle,
    participants: Vec<Participant>,
    me: SelfIdentity,
    attended: bool,
    humans: Vec<Candidate>,
    input: Entity<TextInput>,
    dropdown: bool,
    selected: usize,
    pending: Vec<Pending>,
    next_pending: usize,
    date: Option<(Entity<TextInput>, Subscription)>,
    date_error: Option<&'static str>,
    message: Option<String>,
    window: gpui::AnyWindowHandle,
    remove_focus: RefCell<HashMap<Arc<str>, FocusHandle>>,
    cancel: CancellationToken,
    _watch: Option<Task<()>>,
    _input: Subscription,
}

impl EventEmitter<MeetingInfoEvent> for MeetingInfo {}

impl MeetingInfo {
    pub fn new(
        runtime: RuntimeHandle,
        session: SessionId,
        clock: Clock,
        window: gpui::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let participants_label = crate::i18n::t("Participants", cx);
        let input = cx.new(|cx| {
            TextInput::new("Add participants", cx)
                .inline()
                .label(participants_label)
        });
        let subscription = cx.subscribe(&input, |this, _, event, cx| match event {
            InputEvent::Changed => {
                this.dropdown = true;
                this.selected = 0;
                cx.notify();
            }
            InputEvent::Submitted => this.add_selected(cx),
            InputEvent::Rejected => {}
        });
        let mut this = Self {
            runtime,
            session,
            clock,
            created_at: "".into(),
            pending_created_at: None,
            event: None,
            focus: cx.focus_handle(),
            participants: Vec::new(),
            me: SelfIdentity::default(),
            attended: false,
            humans: Vec::new(),
            input,
            dropdown: false,
            selected: 0,
            pending: Vec::new(),
            next_pending: 0,
            date: None,
            date_error: None,
            message: None,
            window,
            remove_focus: RefCell::default(),
            cancel: CancellationToken::new(),
            _watch: None,
            _input: subscription,
        };
        this.watch(cx);
        this.load_humans(cx);
        this
    }

    pub fn set_clock(&mut self, clock: Clock, cx: &mut Context<Self>) {
        self.clock = clock;
        cx.notify();
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        let reply = self
            .runtime
            .watch_query(INFO_QUERY.into(), vec![json!(self.session)]);
        self._watch = Some(cx.spawn(async move |this, cx| {
            let Ok(mut watch) = async { reply?.receive().await }.await else {
                return;
            };
            loop {
                let rows = watch.snapshots.borrow_and_update().rows.clone();
                let terminal = watch
                    .terminal_error()
                    .or_else(|| watch.errors.try_recv().ok());
                if this
                    .update(cx, |this, cx| {
                        if let Some(error) = &terminal {
                            this.message = Some(format!("Meeting info unavailable: {error}"));
                        } else if let Some(row) = rows.first() {
                            this.apply(row, cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                    || terminal.is_some()
                    || watch.snapshots.changed().await.is_err()
                {
                    break;
                }
            }
            let _ = watch.unsubscribe().await;
        }));
    }

    fn apply(&mut self, row: &Value, _cx: &mut Context<Self>) {
        let created = row["created_at"].as_str().unwrap_or_default();
        if self.pending_created_at.as_deref() == Some(created) {
            self.pending_created_at = None;
        }
        self.created_at = created.into();
        let event_json = row["event_json"].as_str().unwrap_or_default();
        self.event = Event::parse(event_json);
        let people = people(row);
        self.me = people.me;
        self.participants = people.participants;
        self.attended = people.attended;
        self.remove_focus.borrow_mut().retain(|id, _| {
            self.participants.iter().any(|participant| {
                &participant.id == id && !participant.is_me && participant.shown()
            })
        });
        let added: Vec<Arc<str>> = self.participants.iter().map(|p| p.human.clone()).collect();
        self.pending.retain(|pending| {
            pending
                .human
                .as_ref()
                .is_none_or(|human| !added.contains(human))
        });
    }

    fn load_humans(&mut self, cx: &mut Context<Self>) {
        let reply = self
            .runtime
            .read(self.cancel.clone(), |services| async move {
                services
                .executor
                .execute(
                    "SELECT id, name, email, phone, job_title FROM humans WHERE deleted_at IS NULL
                     ORDER BY name, email, id LIMIT 5000"
                        .into(),
                    vec![],
                )
                .await
                .map_err(failure)
            });
        cx.spawn(async move |this, cx| {
            if let Ok(rows) = async { reply?.receive().await }.await {
                let _ = this.update(cx, |this, cx| {
                    let text = |row: &Value, key: &str| -> Arc<str> {
                        row[key].as_str().unwrap_or_default().into()
                    };
                    this.humans = rows
                        .iter()
                        .map(|row| Candidate {
                            id: text(row, "id"),
                            name: text(row, "name"),
                            email: text(row, "email"),
                            phone: text(row, "phone"),
                            job_title: text(row, "job_title"),
                        })
                        .collect();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn options(&self, cx: &gpui::App) -> Vec<Candidate> {
        let added: Vec<Arc<str>> = self.participants.iter().map(|p| p.human.clone()).collect();
        options(&self.input.read(cx).buffer.text, &self.humans, &added)
    }

    fn add_selected(&mut self, cx: &mut Context<Self>) {
        if self.input.read(cx).buffer.text.trim().is_empty() {
            return;
        }
        let options = self.options(cx);
        if let Some(option) = options.get(self.selected.min(options.len().saturating_sub(1))) {
            self.add(option.clone(), cx);
        }
    }

    fn reset_input(&mut self, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self.dropdown = false;
        self.selected = 0;
        cx.notify();
    }

    fn add(&mut self, option: Candidate, cx: &mut Context<Self>) {
        let key = self.next_pending;
        self.next_pending += 1;
        let new = option.id.is_empty();
        self.pending.push(Pending {
            key,
            human: (!new).then(|| option.id.clone()),
            name: option.name.clone(),
        });
        self.reset_input(cx);
        let reply = add_participant(
            &self.runtime,
            self.session.clone(),
            (!new).then(|| option.id.clone()),
            option.name.clone(),
        );
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let result = async { reply?.receive().await }.await;
            let error = result.as_ref().err().map(ToString::to_string);
            let _ = this.update(cx, |this, cx| {
                let added: Vec<Arc<str>> =
                    this.participants.iter().map(|p| p.human.clone()).collect();
                this.pending.retain_mut(|pending| {
                    if pending.key != key {
                        return true;
                    }
                    pending.human = result.as_ref().ok().cloned();
                    pending
                        .human
                        .as_ref()
                        .is_some_and(|human| !added.contains(human))
                });
                if result.is_ok() && new {
                    this.load_humans(cx);
                }
                cx.notify();
            });
            if let Some(error) = error {
                cx.update(|cx| {
                    fail(
                        window,
                        ADD_FAILED,
                        format!("Could not add participant: {error}"),
                        cx,
                    )
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn remove(&mut self, participant: Participant, cx: &mut Context<Self>) {
        self.participants.retain(|p| p.id != participant.id);
        let reply = remove_participant(
            &self.runtime,
            self.session.clone(),
            participant.id,
            participant.human,
        );
        let window = self.window;
        cx.spawn(async move |_, cx| {
            if let Err(error) = async { reply?.receive().await }.await {
                cx.update(|cx| {
                    fail(
                        window,
                        REMOVE_FAILED,
                        format!("Could not remove participant: {error}"),
                        cx,
                    )
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn edit_date(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = parse_time(self.shown_created_at())
            .map(|at| {
                at.with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let date_label = crate::i18n::t("Date", cx);
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx).inline().label(date_label);
            input.set_text(value, cx);
            input
        });
        let subscription = cx.subscribe(&input, |this, _, event, cx| match event {
            InputEvent::Submitted => this.save_date(cx),
            _ => {
                this.validate_date(cx);
                cx.notify();
            }
        });
        cx.focus_view(&input, window);
        self.date = Some((input, subscription));
        self.date_error = None;
        cx.notify();
    }

    fn validate_date(&mut self, cx: &gpui::App) -> Option<DateTime<Utc>> {
        let text = self
            .date
            .as_ref()
            .map(|(input, _)| input.read(cx).buffer.text.clone())
            .unwrap_or_default();
        let parsed = parse_local(&text);
        self.date_error = if text.trim().is_empty() {
            Some("Date and time are required")
        } else if parsed.is_none() {
            Some("Enter a valid date and time")
        } else {
            None
        };
        parsed
    }

    fn save_date(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.validate_date(cx) else {
            cx.notify();
            return;
        };
        let value: Arc<str> = at
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            .into();
        self.date = None;
        self.pending_created_at = Some(value.clone());
        let session = self.session.clone();
        let reply = self.runtime.submit(move |services| async move {
            let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            services
                .executor
                .execute(
                    "UPDATE sessions SET created_at = ?, updated_at = ? WHERE id = ? AND deleted_at IS NULL"
                        .into(),
                    vec![json!(value), json!(now), json!(session)],
                )
                .await
                .map_err(failure)?;
            Ok(())
        });
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let saved = async { reply?.receive().await }.await;
            let _ = this.update(cx, |this, cx| match saved {
                Ok(()) => cx.emit(MeetingInfoEvent::DateChanged),
                Err(_) => {
                    this.pending_created_at = None;
                    cx.notify();
                }
            });
            if saved.is_err() {
                cx.update(|cx| {
                    let message = crate::i18n::t("Could not update the note date.", cx);
                    fail(window, DATE_FAILED, message, cx)
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn shown_created_at(&self) -> &str {
        self.pending_created_at
            .as_deref()
            .unwrap_or(&self.created_at)
    }

    fn input_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input.focus_handle(cx).is_focused(window) {
            return;
        }
        let empty = self.input.read(cx).buffer.text.is_empty();
        let count = self.options(cx).len();
        match event.keystroke.key.as_str() {
            "down" => self.selected = (self.selected + 1).min(count.saturating_sub(1)),
            "up" => self.selected = self.selected.saturating_sub(1),
            "escape" if !empty || self.dropdown => self.reset_input(cx),
            "tab" if !empty => self.add_selected(cx),
            "backspace" if empty => {
                if let Some(last) = self
                    .participants
                    .iter()
                    .rfind(|participant| !participant.is_me && participant.shown())
                    .cloned()
                {
                    self.remove(last, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn tab_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "tab" {
            return;
        }
        let input = self.input.focus_handle(cx);
        if input.is_focused(window) && !self.input.read(cx).buffer.text.is_empty() {
            return;
        }
        let mut stops = Vec::new();
        stops.extend(self.remove_stops().into_iter().map(|(_, focus)| focus));
        stops.push(input);
        let count = stops.len();
        let next = match (
            stops.iter().position(|stop| stop.is_focused(window)),
            event.keystroke.modifiers.shift,
        ) {
            (Some(index), false) => (index + 1) % count,
            (Some(index), true) => (index + count - 1) % count,
            (None, false) => 0,
            (None, true) => count - 1,
        };
        stops[next].focus(window, cx);
        cx.stop_propagation();
    }

    fn remove_stops(&self) -> Vec<(Arc<str>, FocusHandle)> {
        let remove = self.remove_focus.borrow();
        self.participants
            .iter()
            .filter(|participant| !participant.is_me && participant.shown())
            .filter_map(|participant| {
                remove
                    .get(&participant.id)
                    .map(|focus| (participant.id.clone(), focus.clone()))
            })
            .collect()
    }

    fn date_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.date.is_some() {
            self.date = None;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn date_editor(&self, colors: Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
        let muted = colors.muted_foreground;
        if let Some((input, _)) = &self.date {
            let red: Hsla = rgb(0xdc2626).into();
            let dark = colors.background.l < 0.5;
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .capture_key_down(cx.listener(Self::date_key))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .h(px(28.))
                                .w_full()
                                .flex()
                                .items_center()
                                .text_sm()
                                .line_height(px(20.))
                                .child(input.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .justify_end()
                                .child({
                                    let cancel_date =
                                        crate::i18n::t_resolved("Cancel date edit", cx);
                                    round_button("cancel-date-edit", "editor/XIcon.svg", colors)
                                        .a11y_button(cancel_date.text)
                                        .a11y_language(cancel_date.locale)
                                        .hover(move |style| {
                                            style
                                                .bg(rgb(if dark { 0x450a0a } else { 0xfef2f2 }))
                                                .text_color(rgb(if dark {
                                                    0xfca5a5
                                                } else {
                                                    0xdc2626
                                                }))
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.date = None;
                                            cx.notify();
                                        }))
                                })
                                .child({
                                    let save_date = crate::i18n::t_resolved("Save date", cx);
                                    round_button("save-date", "editor/CheckIcon.svg", colors)
                                        .a11y_button(save_date.text)
                                        .a11y_language(save_date.locale)
                                        .when(self.date_error.is_some(), |button| {
                                            button.opacity(0.5)
                                        })
                                        .hover(move |style| {
                                            style
                                                .bg(rgb(if dark { 0x052e16 } else { 0xf0fdf4 }))
                                                .text_color(rgb(if dark {
                                                    0x86efac
                                                } else {
                                                    0x16a34a
                                                }))
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.save_date(cx)))
                                }),
                        ),
                )
                .when_some(self.date_error, |view, error| {
                    let error = crate::i18n::t_resolved(error, cx);
                    view.child(crate::i18n::locale_scope(
                        "date-error-locale",
                        error.locale,
                        div()
                            .id("date-error")
                            .a11y_status(error.text, true)
                            .text_xs()
                            .text_color(red)
                            .child(error.text),
                    ))
                })
                .into_any_element();
        }
        let date = parse_time(self.shown_created_at())
            .map(|at| self.clock.format(at, true))
            .unwrap_or_else(|| crate::i18n::t("Unknown date", cx).to_owned());
        let edit_date = crate::i18n::t_resolved("Edit date", cx);
        div()
            .h(px(28.))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .id("meeting-date")
                    .a11y_text(date.clone())
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .line_height(px(20.))
                    .text_color(muted)
                    .child(date),
            )
            .child(
                round_button("edit-date", "workspace/PencilIcon.svg", colors)
                    .a11y_button(edit_date.text)
                    .a11y_language(edit_date.locale)
                    .on_click(cx.listener(|this, _, window, cx| this.edit_date(window, cx))),
            )
            .into_any_element()
    }

    fn event_display(
        &self,
        event: &Event,
        colors: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let muted = colors.muted_foreground;
        let location = (!event.location.is_empty() && url::Url::parse(&event.location).is_err())
            .then(|| event.location.clone());
        let link = (!event.meeting_link.is_empty()).then(|| event.meeting_link.clone());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .min_w_0()
                    .text_base()
                    .font_weight(MEDIUM)
                    .text_color(colors.foreground)
                    .child(if event.title.is_empty() {
                        "Untitled Event".to_owned()
                    } else {
                        event.title.clone()
                    }),
            )
            .child(separator(colors))
            .when_some(location, |view, location| {
                view.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .line_height(px(20.))
                        .text_color(muted)
                        .child(icon("workspace/MapPinIcon.svg", 16., muted))
                        .child(div().min_w_0().child(location)),
                )
            })
            .when_some(link, |view, link| {
                let domain = link_domain(&link).unwrap_or_else(|| "Meeting link".into());
                view.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .line_height(px(20.))
                                .text_color(muted)
                                .child(icon("workspace/Video01Icon.svg", 16., muted))
                                .child(div().min_w_0().truncate().child(domain)),
                        )
                        .child(
                            div()
                                .id("join-meeting")
                                .a11y_link("Join")
                                .h(px(28.))
                                .px_3()
                                .rounded(radius::FULL)
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .bg(colors.primary)
                                .text_color(colors.primary_foreground)
                                .text_xs()
                                .font_weight(MEDIUM)
                                .shadow_xs()
                                .cursor_pointer()
                                .hover(move |style| style.bg(colors.primary.opacity(0.9)))
                                .child("Join")
                                .on_click(move |_, _, cx| cx.open_url(&link)),
                        ),
                )
            })
            .when(!event.started_at.is_empty(), |view| {
                view.child(
                    div()
                        .text_sm()
                        .line_height(px(20.))
                        .text_color(muted)
                        .child(event_time(&event.started_at, &event.ended_at, self.clock)),
                )
            })
            .child(self.participants_view(colors, window, cx))
            .when(!event.description.is_empty(), |view| {
                view.child(separator(colors))
                    .child(description(&event.description, colors))
            })
            .into_any_element()
    }

    fn person_row(
        &self,
        key: SharedString,
        label: SharedString,
        avatar: gpui::AnyElement,
        remove: Option<Participant>,
        colors: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let group = SharedString::from(format!("participant-row:{key}"));
        let name = div()
            .id(SharedString::from(format!("participant:{key}")))
            .flex_1()
            .min_w_0()
            .truncate()
            .text_sm()
            .line_height(px(20.))
            .text_color(colors.popover_foreground)
            .child(label.clone());
        let name = name.a11y_text(label.clone());
        let slot = match remove {
            Some(participant) => {
                let focus = self
                    .remove_focus
                    .borrow_mut()
                    .entry(participant.id.clone())
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                let revealed = focus.is_focused(window) && window.last_input_was_keyboard();
                div()
                    .id(SharedString::from(format!("remove-participant:{key}")))
                    .a11y_button(crate::i18n::tf("Remove {0}", &[("0", label.as_ref())], cx))
                    .track_focus(&focus)
                    .tab_index(0)
                    .relative()
                    .size_full()
                    .rounded(radius::FULL)
                    .cursor_pointer()
                    .hover(move |style| style.bg(colors.accent))
                    .focus_visible(move |style| style.bg(colors.accent))
                    .on_key_down(|event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                        }
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        let stops = this.remove_stops();
                        let next = stops
                            .iter()
                            .position(|(id, focus)| {
                                *id == participant.id && focus.is_focused(window)
                            })
                            .map(|index| {
                                stops
                                    .get(index + 1)
                                    .or(index.checked_sub(1).and_then(|before| stops.get(before)))
                                    .map(|(_, focus)| focus.clone())
                                    .unwrap_or_else(|| this.input.focus_handle(cx))
                            });
                        this.remove(participant.clone(), cx);
                        if let Some(next) = next {
                            next.focus(window, cx);
                        }
                    }))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(revealed, |view| view.opacity(0.))
                            .group_hover(group.clone(), |style| style.opacity(0.))
                            .child(avatar),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!revealed, |view| view.opacity(0.))
                            .group_hover(group.clone(), |style| style.opacity(1.))
                            .child(icon("editor/XIcon.svg", 12., colors.foreground)),
                    )
                    .into_any_element()
            }
            None => div()
                .flex()
                .items_center()
                .justify_center()
                .child(avatar)
                .into_any_element(),
        };
        div()
            .group(group)
            .relative()
            .h(px(PERSON_ROW_HEIGHT))
            .pl(px(PERSON_SLOT + 8.))
            .flex()
            .items_center()
            .child(name)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px((PERSON_ROW_HEIGHT - PERSON_SLOT) / 2.))
                    .size(px(PERSON_SLOT))
                    .child(slot),
            )
            .into_any_element()
    }

    fn self_row(
        &self,
        colors: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.attended
            || self
                .participants
                .iter()
                .any(|participant| participant.is_me)
        {
            return None;
        }
        let label = SharedString::from(self_display_label(self.me.name.as_deref(), cx));
        let avatar = avatar::facehash(&label, PERSON_AVATAR).into_any_element();
        Some(self.person_row("self".into(), label, avatar, None, colors, window, cx))
    }

    fn participants_view(
        &self,
        colors: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let options = self.options(cx);
        let typed = !self.input.read(cx).buffer.text.trim().is_empty();
        let selected = self.selected.min(options.len().saturating_sub(1));
        let rows: Vec<gpui::AnyElement> = self
            .participants
            .iter()
            .filter(|participant| participant.shown())
            .map(|participant| {
                let name: SharedString = if participant.is_me {
                    let own = participant.own_name.as_ref();
                    self_display_label(self.me.name.as_deref().or(Some(own)), cx).into()
                } else {
                    participant.name.clone().into()
                };
                let avatar = avatar::person(participant.avatar.as_ref(), &name, PERSON_AVATAR)
                    .into_any_element();
                self.person_row(
                    participant.id.to_string().into(),
                    name,
                    avatar,
                    (!participant.is_me).then(|| participant.clone()),
                    colors,
                    window,
                    cx,
                )
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(separator(colors))
            .child(
                div()
                    .relative()
                    .capture_key_down(cx.listener(Self::input_key))
                    .child(
                        div()
                            .id("participants-field")
                            .w_full()
                            .flex()
                            .flex_col()
                            .children(self.self_row(colors, window, cx))
                            .children(rows)
                            .children(
                                self.pending
                                    .iter()
                                    .filter(|pending| {
                                        pending.human.as_ref().is_none_or(|human| {
                                            !self.participants.iter().any(|p| &p.human == human)
                                        })
                                    })
                                    .map(|pending| {
                                        div()
                                            .id(("pending-participant", pending.key))
                                            .a11y_text(format!("Adding {}", pending.name))
                                            .h(px(PERSON_ROW_HEIGHT))
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .opacity(0.6)
                                            .text_sm()
                                            .line_height(px(20.))
                                            .text_color(colors.popover_foreground)
                                            .child(
                                                div()
                                                    .size(px(PERSON_SLOT))
                                                    .flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(spinner(
                                                        SharedString::from(format!(
                                                            "pending-spinner-{}",
                                                            pending.key
                                                        )),
                                                        12.,
                                                        colors.muted_foreground,
                                                    )),
                                            )
                                            .child(
                                                div().min_w_0().truncate().child(
                                                    SharedString::from(pending.name.clone()),
                                                ),
                                            )
                                    }),
                            )
                            .child(
                                div()
                                    .id("participants-input")
                                    .min_h(px(PERSON_ROW_HEIGHT))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_text()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.focus_view(&this.input, window);
                                        this.dropdown = true;
                                    }))
                                    .child(
                                        div()
                                            .size(px(PERSON_SLOT))
                                            .flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(
                                                "workspace/PlusIcon.svg",
                                                14.,
                                                colors.muted_foreground,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_sm()
                                            .line_height(px(20.))
                                            .child(self.input.clone()),
                                    ),
                            ),
                    )
                    .when(self.dropdown && typed && !options.is_empty(), |view| {
                        view.child(
                            div().absolute().top_full().left_0().child(
                                gpui::deferred(
                                    gpui::anchored()
                                        .snap_to_window()
                                        .child(self.dropdown_view(&options, selected, colors, cx)),
                                )
                                .with_priority(3),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }

    fn dropdown_view(
        &self,
        options: &[Candidate],
        selected: usize,
        colors: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let contacts_label = crate::i18n::t_resolved("Contacts", cx);
        let add_template = crate::i18n::t("Add \"{0}\"", cx);
        let (add_prefix, add_suffix) = add_template.split_once("{0}").unwrap_or(("Add \"", "\""));
        div()
            .id("participant-dropdown")
            .a11y_group(gpui::Role::ListBox, contacts_label.text)
            .a11y_language(contacts_label.locale)
            .mt_1()
            .w(px(CONTENT_WIDTH))
            .occlude()
            .rounded(radius::LG)
            .overflow_hidden()
            .border_1()
            .border_color(colors.border)
            .bg(colors.popover)
            .shadow_md()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("participant-options")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .py_1()
                    .children(options.iter().enumerate().map(|(index, option)| {
                        let chosen = option.clone();
                        let active = index == selected;
                        div()
                            .id(("participant-option", index))
                            .a11y_option(
                                if option.id.is_empty() {
                                    crate::i18n::tf(
                                        "Add \"{0}\"",
                                        &[("0", option.name.as_ref())],
                                        cx,
                                    )
                                } else if option.job_title.is_empty() {
                                    option.name.to_string()
                                } else {
                                    format!("{}, {}", option.name, option.job_title)
                                },
                                active,
                            )
                            .w_full()
                            .px_3()
                            .py(px(6.))
                            .text_sm()
                            .line_height(px(20.))
                            .line_height(px(20.))
                            .text_color(colors.popover_foreground)
                            .cursor_pointer()
                            .when_else(
                                active,
                                |row| row.bg(colors.muted),
                                |row| row.hover(move |style| style.bg(colors.accent)),
                            )
                            .on_hover(cx.listener(move |this, hovering: &bool, _, cx| {
                                if *hovering {
                                    this.selected = index;
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.add(chosen.clone(), cx);
                                cx.focus_view(&this.input, window);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .child(if option.id.is_empty() {
                                        div()
                                            .flex()
                                            .child(add_prefix)
                                            .child(
                                                div()
                                                    .font_weight(MEDIUM)
                                                    .child(SharedString::from(option.name.clone())),
                                            )
                                            .child(add_suffix)
                                    } else {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .font_weight(MEDIUM)
                                                    .child(SharedString::from(option.name.clone())),
                                            )
                                            .when(!option.job_title.is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(colors.muted_foreground)
                                                        .child(SharedString::from(
                                                            option.job_title.clone(),
                                                        )),
                                                )
                                            })
                                    })
                                    .when(active, |row| {
                                        row.child(icon(
                                            "workspace/ArrowTurnBackwardIcon.svg",
                                            12.,
                                            colors.muted_foreground,
                                        ))
                                    }),
                            )
                    })),
            )
    }
}

impl Focusable for MeetingInfo {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Drop for MeetingInfo {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Render for MeetingInfo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(window);
        let event = self.event.clone();
        floating::panel(colors)
            .id("meeting-info")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::tab_key))
            .max_h(window.viewport_size().height * 0.8)
            .overflow_y_scroll()
            .text_color(colors.popover_foreground)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .flex_col()
                    .gap_4()
                    .p_4()
                    .map(|view| match &event {
                        Some(event) => view.child(self.event_display(event, colors, window, cx)),
                        None => view
                            .child(self.date_editor(colors, cx))
                            .child(self.participants_view(colors, window, cx)),
                    })
                    .when_some(self.message.clone(), |view, message| {
                        view.child(
                            div()
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .child(message),
                        )
                    }),
            )
    }
}

fn fail(
    window: gpui::AnyWindowHandle,
    id: &'static str,
    message: impl Into<SharedString>,
    cx: &mut gpui::App,
) {
    toasts::show_for(window, toasts::Toast::error(message).id(id), cx);
}

fn separator(colors: Theme) -> gpui::Div {
    div().h(px(1.)).bg(colors.accent)
}

fn round_button(id: &'static str, path: &'static str, colors: Theme) -> gpui::Stateful<gpui::Div> {
    let muted = colors.muted_foreground;
    div()
        .id(id)
        .group(id)
        .size(px(28.))
        .rounded(radius::FULL)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .text_color(muted)
        .cursor_pointer()
        .hover(move |style| style.bg(colors.accent).text_color(colors.foreground))
        .child(
            icon(path, 16., muted)
                .group_hover(id, move |style| style.text_color(colors.foreground)),
        )
}

fn description(text: &str, colors: Theme) -> impl IntoElement {
    let parts = description_parts(text);
    let mut runs = Vec::new();
    let mut links = Vec::new();
    let mut flat = String::new();
    for (part, link) in parts {
        let start = flat.len();
        flat.push_str(&part);
        if link {
            links.push((start..flat.len(), part.clone()));
        }
        runs.push((start..flat.len(), link));
    }
    let highlights = links
        .iter()
        .map(|(range, _)| {
            (
                range.clone(),
                gpui::HighlightStyle {
                    underline: Some(gpui::UnderlineStyle {
                        thickness: px(1.),
                        color: Some(colors.muted_foreground),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            )
        })
        .collect::<Vec<_>>();
    let ranges: Vec<_> = links.iter().map(|(range, _)| range.clone()).collect();
    let urls: Vec<String> = links.into_iter().map(|(_, url)| url).collect();
    div()
        .text_sm()
        .line_height(px(20.))
        .text_color(colors.muted_foreground)
        .child(
            gpui::InteractiveText::new(
                "meeting-description",
                gpui::StyledText::new(flat).with_highlights(highlights),
            )
            .on_click(ranges, move |index, _, cx| cx.open_url(&urls[index])),
        )
}

fn icon(path: &'static str, size: f32, color: Hsla) -> gpui::Svg {
    gpui::svg()
        .path(path)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

fn add_participant(
    runtime: &RuntimeHandle,
    session: SessionId,
    human: Option<Arc<str>>,
    name: Arc<str>,
) -> Result<desktop_runtime::Reply<Arc<str>>> {
    runtime.submit(move |services| async move {
        let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut transaction = services
            .db
            .pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(failure)?;
        let result = async {
            let conn: &mut SqliteConnection = &mut transaction;
            let human = match human {
                Some(human) => human,
                None => {
                    let owner: Option<String> = sqlx::query_scalar(
                        "SELECT owner_user_id FROM sessions WHERE id = ? AND deleted_at IS NULL",
                    )
                    .bind(&session.0)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(failure)?;
                    let owner = owner.ok_or_else(|| failure("This note is unavailable"))?;
                    let id = uuid::Uuid::new_v4().to_string();
                    grail_db_app::create_human(conn, &id, &owner, &name, "", &now)
                        .await
                        .map_err(failure)?;
                    id.into()
                }
            };
            grail_db_app::revive_excluded_session_participant(
                conn, &session.0, &human, "manual", &now,
            )
            .await
            .map_err(failure)?;
            let id = uuid::Uuid::new_v4().to_string();
            grail_db_app::insert_manual_session_participant(
                conn, &id, &session.0, &human, "manual", &now,
            )
            .await
            .map_err(failure)?;
            Ok::<_, desktop_runtime::ServiceError>(human)
        }
        .await;
        match result {
            Ok(human) => {
                transaction.commit().await.map_err(failure)?;
                Ok(human)
            }
            Err(error) => {
                let _ = transaction.rollback().await;
                Err(error)
            }
        }
    })
}

fn remove_participant(
    runtime: &RuntimeHandle,
    session: SessionId,
    mapping: Arc<str>,
    human: Arc<str>,
) -> Result<desktop_runtime::Reply<()>> {
    runtime.submit(move |services| async move {
        let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut transaction = services
            .db
            .pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(failure)?;
        let conn: &mut SqliteConnection = &mut transaction;
        if !human.is_empty() {
            let transcripts: Vec<(String, String)> = sqlx::query_as(
                "SELECT id, speaker_hints_json FROM transcripts
                 WHERE session_id = ? AND deleted_at IS NULL AND instr(speaker_hints_json, ?) > 0",
            )
            .bind(&session.0)
            .bind(human.as_ref())
            .fetch_all(&mut *conn)
            .await
            .map_err(failure)?;
            for (id, hints) in transcripts {
                let Some(kept) = without_assignments(&hints, &human) else {
                    continue;
                };
                sqlx::query(
                    "UPDATE transcripts SET speaker_hints_json = ?, updated_at = ? WHERE id = ?",
                )
                .bind(kept)
                .bind(&now)
                .bind(id)
                .execute(&mut *conn)
                .await
                .map_err(failure)?;
            }
        }
        grail_db_app::remove_session_participant_mapping(conn, &mapping, &now)
            .await
            .map_err(failure)?;
        transaction.commit().await.map_err(failure)
    })
}

fn without_assignments(hints: &str, human: &str) -> Option<String> {
    let hints: Vec<Value> = serde_json::from_str(hints).ok()?;
    let assigned = |hint: &Value| {
        if !matches!(
            hint["type"].as_str(),
            Some("automatic_speaker_assignment" | "user_speaker_assignment")
        ) {
            return false;
        }
        let value = match &hint["value"] {
            Value::String(encoded) => serde_json::from_str(encoded).unwrap_or(Value::Null),
            value => value.clone(),
        };
        value["human_id"] == human
    };
    let kept: Vec<&Value> = hints.iter().filter(|hint| !assigned(hint)).collect();
    (kept.len() != hints.len()).then(|| json!(kept).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::wait_until;

    fn human(id: &str, name: &str, email: &str) -> Candidate {
        Candidate {
            id: id.into(),
            name: name.into(),
            email: email.into(),
            phone: "".into(),
            job_title: "".into(),
        }
    }

    #[test]
    fn participant_search_offers_new_contacts_first_and_skips_added_people() {
        let humans = [
            human("maya", "Maya Chen", "maya@northwind.example"),
            human("priya", "Priya Patel", "priya@northwind.example"),
            human("mark", "Mark", ""),
        ];
        let names = |input: &str, added: &[Arc<str>]| {
            options(input, &humans, added)
                .into_iter()
                .map(|option| (option.id.to_string(), option.name.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names("northwind", &["priya".into()]),
            [
                ("".into(), "northwind".into()),
                ("maya".into(), "Maya Chen".into())
            ]
        );
        assert_eq!(names("mark", &[]), [("mark".into(), "Mark".into())]);
    }

    #[test]
    fn note_metadata_omits_self_and_does_not_restore_excluded_invitees() {
        let mut row = json!({
            "created_at": "2026-01-12T02:00:00Z",
            "event_json": json!({"title":"Project kickoff","started_at":"2026-01-13T03:00:00Z"}).to_string(),
            "owner_id": "me",
            "self_emails": "[\"me@example.com\"]",
            "attendees": json!([{"email":"ME@example.com"}, {"email":"guest@example.com"}]).to_string()
        });
        let event = Metadata::from_row(&row);
        assert_eq!(event.event.as_deref(), Some("Project kickoff"));
        assert_eq!(event.start, parse_time("2026-01-13T03:00:00Z"));
        assert_eq!(event.people, vec![("".into(), "guest@example.com".into())]);
        row["participants"] = json!(
            json!([
                {"id":"p1","human_id":"me","name":"Host"},
                {"id":"p2","source":"excluded","name":"Guest"}
            ])
            .to_string()
        );
        assert!(Metadata::from_row(&row).people.is_empty());
        row["event_json"] = json!("");
        row["attendees"] = Value::Null;
        let plain = Metadata::from_row(&row);
        assert!(plain.event.is_none());
        assert_eq!(plain.start, parse_time("2026-01-12T02:00:00Z"));
    }

    #[test]
    fn event_details_follow_shipping_formats() {
        let clock = Clock {
            use_24_hour_time: false,
            timezone: Some(chrono_tz::UTC),
        };
        assert_eq!(
            event_time("2026-11-16T15:00:00Z", "2026-11-16T16:30:00Z", clock),
            "Nov 16, 2026 3:00 PM to 4:30 PM"
        );
        assert_eq!(
            event_time("2026-11-16T15:00:00Z", "2026-11-17T09:00:00Z", clock),
            "Nov 16, 2026 3:00 PM to Nov 17, 2026 9:00 AM"
        );
        let morning = parse_time("2026-11-16T09:05:00Z").unwrap();
        let evening = parse_time("2026-11-16T15:00:00Z").unwrap();
        assert_eq!(clock.time(morning, "en"), "9:05 AM");
        assert_eq!(clock.time(morning, "ko"), "오전 9:05");
        assert_eq!(clock.time(evening, "ko"), "오후 3:00");
        let midnight = parse_time("2026-11-16T00:05:00Z").unwrap();
        let noon = parse_time("2026-11-16T12:00:00Z").unwrap();
        assert_eq!(clock.time(midnight, "ko"), "오전 12:05");
        assert_eq!(clock.time(noon, "ko"), "오후 12:00");
        let use_24_hour_time = Clock {
            use_24_hour_time: true,
            ..clock
        };
        assert_eq!(use_24_hour_time.time(evening, "ko"), "15:00");
        let now = Utc::now();
        let today = Metadata {
            event: None,
            people: Vec::new(),
            start: Some(now),
        };
        assert_eq!(
            today.date_for(clock, "en").unwrap(),
            format!("Today, {}", clock.time(now, "en"))
        );
        assert_eq!(
            today.date_for(clock, "ko").unwrap(),
            format!("오늘 {}", clock.time(now, "ko"))
        );
        assert_eq!(
            link_domain("https://www.zoom.us/j/1").as_deref(),
            Some("zoom.us")
        );
        assert_eq!(
            description_parts("Agenda: https://example.com/doc. Thanks"),
            [
                ("Agenda: ".to_owned(), false),
                ("https://example.com/doc.".to_owned(), true),
                (" Thanks".to_owned(), false)
            ]
        );
    }

    #[test]
    fn typed_participants_become_contacts_and_removed_attendees_stay_excluded() {
        futures::executor::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let (runtime, ready) = RuntimeHandle::start(desktop_runtime::Profile {
                database: directory.path().join("library.sqlite"),
            })
            .unwrap();
            ready.receive().await.unwrap();
            let sql = |sql: &'static str| {
                let runtime = runtime.clone();
                async move {
                    runtime
                        .submit(move |services| async move {
                            services
                                .executor
                                .execute(sql.into(), vec![])
                                .await
                                .map_err(failure)
                        })
                        .unwrap()
                        .receive()
                        .await
                        .unwrap()
                }
            };
            sql("INSERT INTO sessions(id,title,owner_user_id) VALUES ('s','Sync','me')").await;
            sql("INSERT INTO humans(id,name) VALUES ('maya','Maya Chen')").await;
            sql("INSERT INTO session_participants(id,session_id,human_id,display_name,source) VALUES ('p','s','maya','Maya Chen','auto')").await;
            sql(r#"INSERT INTO transcripts(id,session_id,speaker_hints_json) VALUES ('t','s','[{"type":"user_speaker_assignment","value":"{\"human_id\":\"maya\"}"}]')"#).await;
            let session = SessionId("s".into());
            let human = add_participant(&runtime, session.clone(), None, "Lee".into())
                .unwrap()
                .receive()
                .await
                .unwrap();
            let added = sql("SELECT h.name, p.source FROM session_participants p JOIN humans h ON h.id = p.human_id WHERE p.session_id = 's' AND h.name = 'Lee' AND p.deleted_at IS NULL").await;
            assert_eq!(added.len(), 1);
            assert_eq!(added[0]["source"], "manual");
            assert!(!human.is_empty());
            remove_participant(&runtime, session, "p".into(), "maya".into())
                .unwrap()
                .receive()
                .await
                .unwrap();
            let removed =
                sql("SELECT source, deleted_at FROM session_participants WHERE id = 'p'").await;
            assert_eq!(removed[0]["source"], "excluded");
            assert_eq!(removed[0]["deleted_at"], Value::Null);
            assert_eq!(
                sql("SELECT speaker_hints_json FROM transcripts WHERE id = 't'").await[0]["speaker_hints_json"],
                "[]"
            );
            runtime.shutdown().await.unwrap();
        });
    }

    #[test]
    fn backspace_on_a_focused_remove_button_keeps_every_participant() {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(desktop_runtime::Profile {
            database: directory.path().join("meeting_info_backspace.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let sql = |query: &'static str| {
            let runtime = runtime.clone();
            futures::executor::block_on(
                runtime
                    .submit(move |services| async move {
                        services
                            .executor
                            .execute(query.into(), vec![])
                            .await
                            .map_err(failure)
                    })
                    .unwrap()
                    .receive(),
            )
            .unwrap()
        };
        sql("INSERT INTO humans (id,name,email) VALUES
             ('h-maya','Maya Chen','maya@northwind.example'),
             ('h-jordan','Jordan Lee','jordan@initech.example')");
        sql("INSERT INTO sessions (id,title) VALUES ('s','Pricing sync')");
        sql(
            "INSERT INTO session_participants (id,session_id,human_id,display_name,source) VALUES
             ('p-maya','s','h-maya','Maya Chen','manual'),
             ('p-jordan','s','h-jordan','Jordan Lee','manual')",
        );

        let view_runtime = runtime.clone();
        let window = crate::ui::a11y::TestA11yWindow::open(
            gpui::size(px(320.), px(500.)),
            |cx| cx.set_global(crate::i18n::LocaleState::new("en")),
            move |window, cx| {
                MeetingInfo::new(
                    view_runtime,
                    SessionId("s".into()),
                    Clock::default(),
                    window.window_handle(),
                    cx,
                )
            },
        );
        crate::test_support::block_until("both participants with remove buttons", || {
            window.draw_tree();
            window.update_view(|view, _, _| view.remove_focus.borrow().len() == 2)
        });
        window.update_view(|view, window, cx| {
            let maya = view.remove_focus.borrow()["p-maya"].clone();
            maya.focus(window, cx);
        });
        window.draw_tree();
        let handle: gpui::AnyWindowHandle = window.window.into();
        window.app.update(|cx| {
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse("backspace").unwrap(), cx);
            })
            .unwrap()
        });
        window.draw_tree();
        let ids = window.update_view(|view, _, _| {
            view.participants
                .iter()
                .map(|participant| participant.id.to_string())
                .collect::<Vec<_>>()
        });
        assert_eq!(ids, ["p-jordan", "p-maya"]);

        let tree = window.draw_tree();
        window.press(tree.find(gpui::Role::Button, "Remove Maya Chen").id);
        window.draw_tree();
        assert!(window.update_view(|view, window, _| {
            view.participants.len() == 1
                && view.remove_focus.borrow()["p-jordan"].is_focused(window)
        }));
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[test]
    fn backspace_in_the_empty_add_field_never_removes_the_user() {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(desktop_runtime::Profile {
            database: directory.path().join("meeting_info_backspace_self.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let sql = |query: &'static str| {
            let runtime = runtime.clone();
            futures::executor::block_on(
                runtime
                    .submit(move |services| async move {
                        services
                            .executor
                            .execute(query.into(), vec![])
                            .await
                            .map_err(failure)
                    })
                    .unwrap()
                    .receive(),
            )
            .unwrap()
        };
        sql("INSERT INTO humans (id,name,email) VALUES
             ('h-ana','Ana Lima','ana@initech.example'),
             ('h-zoe','Zoe Park','zoe@lumen.example')");
        sql(r#"INSERT INTO app_settings (id,value_json) VALUES ('self_human_id','"h-zoe"')"#);
        sql("INSERT INTO sessions (id,title) VALUES ('s','Pricing sync')");
        sql(
            "INSERT INTO session_participants (id,session_id,human_id,display_name,source) VALUES
             ('p-ana','s','h-ana','Ana Lima','manual'),
             ('p-zoe','s','h-zoe','Zoe Park','manual')",
        );

        let view_runtime = runtime.clone();
        let window = crate::ui::a11y::TestA11yWindow::open(
            gpui::size(px(320.), px(500.)),
            |cx| cx.set_global(crate::i18n::LocaleState::new("en")),
            move |window, cx| {
                MeetingInfo::new(
                    view_runtime,
                    SessionId("s".into()),
                    Clock::default(),
                    window.window_handle(),
                    cx,
                )
            },
        );
        crate::test_support::block_until("both participants", || {
            window.draw_tree();
            window.update_view(|view, _, _| view.participants.len() == 2)
        });
        window.update_view(|view, window, cx| cx.focus_view(&view.input, window));
        window.draw_tree();
        let handle: gpui::AnyWindowHandle = window.window.into();
        for _ in 0..2 {
            window.app.update(|cx| {
                cx.update_window(handle, |_, window, cx| {
                    window.dispatch_keystroke(gpui::Keystroke::parse("backspace").unwrap(), cx);
                })
                .unwrap()
            });
            window.draw_tree();
        }
        let ids = window.update_view(|view, _, _| {
            view.participants
                .iter()
                .map(|participant| participant.id.to_string())
                .collect::<Vec<_>>()
        });
        assert_eq!(ids, ["p-zoe"]);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[test]
    fn meeting_info_shows_the_user_first_among_attendees_without_writing_a_participant() {
        use gpui::Role;

        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(desktop_runtime::Profile {
            database: directory.path().join("meeting_info_self.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let sql = |query: &'static str| {
            let runtime = runtime.clone();
            futures::executor::block_on(
                runtime
                    .submit(move |services| async move {
                        services
                            .executor
                            .execute(query.into(), vec![])
                            .await
                            .map_err(failure)
                    })
                    .unwrap()
                    .receive(),
            )
            .unwrap()
        };
        sql("INSERT INTO humans (id,name,email) VALUES
             ('h-alex','Alex Rivera','alex@lumen.example'),
             ('h-maya','Maya Chen','maya@northwind.example')");
        sql(r#"INSERT INTO app_settings (id,value_json) VALUES ('self_human_id','"h-alex"')"#);
        sql(
            r#"INSERT INTO events (id,title,participants_json) VALUES ('e','Pricing sync',
             '[{"name":"Maya Chen","email":"maya@northwind.example"},{"name":"Alex Rivera","email":"alex@lumen.example","is_current_user":true}]')"#,
        );
        sql(
            r#"INSERT INTO sessions (id,title,event_id,event_json) VALUES
             ('s','Pricing sync','e','{"title":"Pricing sync"}')"#,
        );
        sql(
            "INSERT INTO session_participants (id,session_id,human_id,display_name,source) VALUES
             ('p-maya','s','h-maya','Maya Chen','auto')",
        );
        let participants = || sql("SELECT id, human_id, source FROM session_participants");
        let before = participants();

        let view_runtime = runtime.clone();
        let window = crate::ui::a11y::TestA11yWindow::open(
            gpui::size(px(320.), px(500.)),
            |cx| cx.set_global(crate::i18n::LocaleState::new("en")),
            move |window, cx| {
                MeetingInfo::new(
                    view_runtime,
                    SessionId("s".into()),
                    Clock {
                        use_24_hour_time: false,
                        timezone: Some(chrono_tz::UTC),
                    },
                    window.window_handle(),
                    cx,
                )
            },
        );
        let settle = |done: &dyn Fn(&MeetingInfo) -> bool| {
            for _ in 0..400 {
                window.platform.dispatcher.run_until_parked();
                if window.update_view(|view, _, _| done(view)) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("Meeting info did not settle");
        };
        let chips = || {
            let tree = window.draw_tree();
            let chips: Vec<String> = tree
                .all()
                .iter()
                .filter_map(|node| match node.role() {
                    Role::Button => Some(node.label().to_owned()),
                    Role::Label => node.value().map(str::to_owned),
                    _ => None,
                })
                .filter(|label| {
                    ["Maya Chen", "Alex Rivera", "You"].iter().any(|name| {
                        label.starts_with(name) || label.starts_with(&format!("Remove {name}"))
                    })
                })
                .collect();
            chips
        };
        settle(&|view| view.attended && !view.participants.is_empty());
        assert_eq!(
            chips(),
            ["Alex Rivera (you)", "Maya Chen", "Remove Maya Chen"]
        );
        assert_eq!(participants(), before);

        sql(
            r#"UPDATE sessions SET event_json = '{"title":"Pricing sync","tracking_id":"trk","calendar_id":"cal"}' WHERE id = 's'"#,
        );
        sql(
            r#"UPDATE events SET tracking_id_event = 'trk', calendar_id = 'cal',
             participants_json = '[{"name":"Maya Chen","email":"maya@northwind.example"}]' WHERE id = 'e'"#,
        );
        sql(
            r#"INSERT INTO events (id,title,tracking_id_event,calendar_id,participants_json)
             VALUES ('e-copy','Pricing sync','trk','cal',
             '[{"name":"Alex Rivera","email":"alex@lumen.example","is_current_user":true}]')"#,
        );
        settle(&|view| !view.attended);
        assert_eq!(chips(), ["Maya Chen", "Remove Maya Chen"]);

        sql(
            r#"UPDATE events SET participants_json = '[{"name":"Maya Chen","email":"maya@northwind.example"},{"name":"Alex Rivera","email":" Alex@Lumen.example "}]' WHERE id = 'e'"#,
        );
        sql("DELETE FROM app_settings WHERE id = 'self_human_id'");
        sql("UPDATE sessions SET owner_user_id = 'h-alex' WHERE id = 's'");
        sql(
            "INSERT INTO session_participants (id,session_id,human_id,display_name,source) VALUES
             ('p-alex','s','h-alex','Alex Rivera','manual')",
        );
        settle(&|view| view.attended && view.me.human_id.is_none() && view.participants.len() == 2);
        assert_eq!(
            chips(),
            ["Alex Rivera (you)", "Maya Chen", "Remove Maya Chen"]
        );

        sql("UPDATE sessions SET owner_user_id = '' WHERE id = 's'");
        sql(r#"INSERT INTO app_settings (id,value_json) VALUES ('self_human_id','"h-alex"')"#);
        sql(
            "UPDATE session_participants SET human_id = '', email = 'ALEX@lumen.example' WHERE id = 'p-alex'",
        );
        settle(&|view| {
            view.me.human_id.is_some() && view.participants.iter().any(|p| p.human.is_empty())
        });
        assert_eq!(
            chips(),
            ["Alex Rivera (you)", "Maya Chen", "Remove Maya Chen"]
        );

        sql("UPDATE session_participants SET human_id = 'h-alex', email = '' WHERE id = 'p-alex'");
        sql("UPDATE humans SET name = '' WHERE id = 'h-alex'");
        settle(&|view| {
            view.me.name.is_none() && view.participants.iter().all(|p| !p.human.is_empty())
        });
        assert_eq!(chips(), ["You", "Maya Chen", "Remove Maya Chen"]);
        sql("UPDATE session_participants SET display_name = '' WHERE id = 'p-alex'");
        settle(&|view| view.participants.iter().any(|p| p.name.is_empty()));
        assert_eq!(chips(), ["You", "Maya Chen", "Remove Maya Chen"]);

        window.update_view(|view, _, _| {
            view._watch = None;
            view.cancel.cancel();
        });
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[gpui::test]
    fn a_rename_after_changing_the_date_is_saved(cx: &mut gpui::TestAppContext) {
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(desktop_runtime::Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let open =
            futures::executor::block_on(runtime.create_note("Sync".into()).unwrap().receive())
                .unwrap();
        let created_at = open.summary.created_at.clone();
        let (note, cx) = cx
            .add_window_view(|window, cx| super::super::NoteView::new(runtime.clone(), window, cx));
        note.update(cx, |note, cx| {
            note.show(open, cx);
            note.open_meeting_info(cx);
        });
        let info = note.read_with(cx, |note, _| note.meeting_info.as_ref().unwrap().0.clone());
        cx.update(|window, cx| info.update(cx, |info, cx| info.edit_date(window, cx)));
        info.update(cx, |info, cx| {
            let input = info.date.as_ref().unwrap().0.clone();
            input.update(cx, |input, cx| {
                input.set_text("2026-01-02 10:00".into(), cx)
            });
            info.save_date(cx);
        });
        wait_until(cx.executor(), "the new date saved", || {
            note.read_with(cx, |note, _| {
                note.current.as_ref().unwrap().summary.created_at != created_at
            })
        });
        note.update(cx, |note, cx| {
            note.title
                .update(cx, |title, cx| title.set_text("Renamed".into(), cx));
            note.rename(cx);
        });
        wait_until(cx.executor(), "the rename finish", || {
            note.read_with(cx, |note, _| !note.is_renaming())
        });
        note.read_with(cx, |note, _| {
            assert!(!note.rename_state.is_failed(), "{}", note.message);
            assert_eq!(
                note.current.as_ref().unwrap().summary.title.as_ref(),
                "Renamed"
            );
        });
        shut_down(&runtime, cx);
    }

    #[gpui::test]
    fn a_date_change_shows_a_rename_made_in_another_window(cx: &mut gpui::TestAppContext) {
        let (note, runtime, _directory, cx) = change_date_after_a_rename_elsewhere(None, cx);
        note.read_with(cx, |note, cx| {
            assert_eq!(
                note.current.as_ref().unwrap().summary.title.as_ref(),
                "Renamed elsewhere"
            );
            assert_eq!(note.title.read(cx).buffer.text, "Renamed elsewhere");
            assert!(!note.has_unsaved_title(cx));
        });
        shut_down(&runtime, cx);
    }

    #[gpui::test]
    fn discarding_a_title_draft_after_a_date_change_shows_the_rename(
        cx: &mut gpui::TestAppContext,
    ) {
        let (note, runtime, _directory, cx) =
            change_date_after_a_rename_elsewhere(Some("Draft"), cx);
        note.update(cx, |note, cx| {
            assert_eq!(
                note.current.as_ref().unwrap().summary.title.as_ref(),
                "Sync"
            );
            note.restore_title(cx);
            assert_eq!(note.title.read(cx).buffer.text, "Renamed elsewhere");
            assert!(!note.has_unsaved_title(cx));
        });
        shut_down(&runtime, cx);
    }

    fn change_date_after_a_rename_elsewhere<'a>(
        draft: Option<&str>,
        cx: &'a mut gpui::TestAppContext,
    ) -> (
        Entity<super::super::NoteView>,
        RuntimeHandle,
        tempfile::TempDir,
        &'a mut gpui::VisualTestContext,
    ) {
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(desktop_runtime::Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let open =
            futures::executor::block_on(runtime.create_note("Sync".into()).unwrap().receive())
                .unwrap();
        let renamed = desktop_runtime::RenameSession {
            base: open.summary.clone(),
            title: "Renamed elsewhere".into(),
        };
        futures::executor::block_on(runtime.rename_session(renamed).unwrap().receive()).unwrap();
        let (note, cx) = cx
            .add_window_view(|window, cx| super::super::NoteView::new(runtime.clone(), window, cx));
        note.update(cx, |note, cx| {
            note.show(open, cx);
            if let Some(draft) = draft {
                note.title
                    .update(cx, |title, cx| title.set_text(draft.into(), cx));
            }
            note.open_meeting_info(cx);
        });
        let info = note.read_with(cx, |note, _| note.meeting_info.as_ref().unwrap().0.clone());
        cx.update(|window, cx| info.update(cx, |info, cx| info.edit_date(window, cx)));
        info.update(cx, |info, cx| {
            let input = info.date.as_ref().unwrap().0.clone();
            input.update(cx, |input, cx| {
                input.set_text("2026-01-02 10:00".into(), cx)
            });
            info.save_date(cx);
        });
        wait_until(cx.executor(), "the note read the session back", || {
            note.read_with(cx, |note, _| {
                note.newer_session.is_some()
                    || note.current.as_ref().unwrap().summary.title.as_ref() == "Renamed elsewhere"
            })
        });
        (note, runtime, directory, cx)
    }

    fn shut_down(runtime: &RuntimeHandle, cx: &mut gpui::VisualTestContext) {
        let (done, result) = std::sync::mpsc::channel();
        let runtime = runtime.clone();
        std::thread::spawn(move || {
            let _ = done.send(futures::executor::block_on(runtime.shutdown()));
        });
        let mut shutdown = None;
        wait_until(cx.executor(), "the runtime shut down", || {
            shutdown = result.try_recv().ok();
            shutdown.is_some()
        });
        shutdown.unwrap().unwrap();
    }

    #[test]
    fn a_failed_add_of_an_existing_contact_drops_its_pending_chip() {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(desktop_runtime::Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let view_runtime = runtime.clone();
        let window = crate::ui::a11y::TestA11yWindow::open(
            gpui::size(px(320.), px(500.)),
            |cx| cx.set_global(crate::i18n::LocaleState::new("en")),
            move |window, cx| {
                MeetingInfo::new(
                    view_runtime,
                    SessionId("s".into()),
                    Clock {
                        use_24_hour_time: false,
                        timezone: Some(chrono_tz::UTC),
                    },
                    window.window_handle(),
                    cx,
                )
            },
        );
        window.update_view(|view, _, _| view._watch = None);
        let stack =
            window.update_view(|_, window, cx| toasts::window_stack(window.window_handle(), cx));
        futures::executor::block_on(runtime.shutdown()).unwrap();

        window.update_view(|view, _, cx| {
            view.add(human("h-maya", "Maya Chen", "maya@northwind.example"), cx)
        });
        crate::test_support::block_until("the add fail", || {
            window.update_view(|_, _, cx| stack.read(cx).showing(ADD_FAILED))
        });
        let tree = window.draw_tree();
        assert!(
            tree.all()
                .iter()
                .all(|node| node.value() != Some("Adding Maya Chen")),
            "{}",
            tree.outline()
        );
    }
}
