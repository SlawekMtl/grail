#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub id: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub terms: &'static [&'static str],
}

const fn page_entry(
    id: &'static str,
    group: &'static str,
    label: &'static str,
    icon: &'static str,
    terms: &'static [&'static str],
) -> Page {
    Page {
        id,
        group,
        label,
        icon,
        terms,
    }
}

pub const PAGES: &[Page] = &[
    page_entry(
        "app",
        "App",
        "General",
        "product/Settings02Icon.svg",
        &[
            "Start Grail at login",
            "Download updates automatically",
            "Install updates automatically",
            "Restart automatically to install updates",
            "Automatically install updates",
            "Show in Dock",
            "Show app in Dock",
            "Show in menu bar",
            "Show in system tray",
            "Show tray icon",
            "Language & Region",
            "Language",
            "Main language",
            "Other languages in your meetings",
            "Additional spoken languages",
            "Appearance",
            "Theme",
            "Light",
            "Dark",
            "System",
            "Use 24-hour time",
            "Timezone",
            "Notes list",
            "Folder",
            "Tags",
            "App icon",
            "About",
            #[cfg(target_os = "linux")]
            "Documentation",
            #[cfg(target_os = "linux")]
            "Report a Bug",
            #[cfg(target_os = "linux")]
            "Suggest a Feature",
            #[cfg(target_os = "linux")]
            "Quit Grail",
        ],
    ),
    page_entry(
        "shortcuts",
        "App",
        "Shortcuts",
        "product/KeyboardIcon.svg",
        &[
            "Keyboard shortcuts",
            "In any app",
            "Global shortcut",
            "Recording shortcut",
            "In Grail",
            "New note",
            "New note and start recording",
            "Search",
            "Show or hide the sidebar",
            "Back",
            "Forward",
            "Zoom in",
            "Zoom out",
            "Actual size",
            "In a note",
            "Find",
            "Find and replace",
            "Previous or next tab",
            "Play or pause the recording in Transcript",
            "Formatting",
            "Bold",
            "Italic",
            "Underline",
            "Strikethrough",
            "Highlight",
            "Inline code",
            "Heading",
            "Body text",
            "Bulleted list",
            "Numbered list",
            "Checklist",
            "Quote",
        ],
    ),
    page_entry(
        "meetings",
        "Recording",
        "Meetings",
        "product/Video01Icon.svg",
        &[
            "Show the floating recording bar",
            "Show floating bar",
            "Summarize meetings automatically",
            "Automatic summary",
            "Audio",
            "Microphone",
        ],
    ),
    page_entry(
        "transcription",
        "AI",
        "Voice",
        "product/AudioWaveformIcon.svg",
        &[
            "AI",
            "Transcription",
            "Model",
            "Model being used",
            "Whisper",
            "Add model",
            "Vocabulary",
            "Dictionary",
            "Add names, jargon, or product terms to prefer",
            "On-device models",
            "Local models",
            "Manage local models",
        ],
    ),
    page_entry(
        "intelligence",
        "AI",
        "Intelligence",
        "product/SparkleIcon.svg",
        &[
            "AI",
            "Summaries",
            "Model",
            "Model being used",
            "Claude Code",
        ],
    ),
    page_entry(
        "privacy",
        "Data",
        "Privacy and data",
        "product/ShieldCheckIcon.svg",
        &[
            "Privacy",
            "Shared with Grail",
            "Share usage data",
            "Share error reports",
            "Send sanitized crash and error reports to help improve Grail.",
            "On this device",
            "Keep recordings",
            "Audio file retention",
            "Choose how long recordings stay on this device.",
            "Require unlocking to open Grail",
            "Lock app",
            "Storage",
            "Data location",
            "Notes database",
            "Export location",
            "Permissions",
            "System permissions",
            "Microphone",
            "System audio",
            #[cfg(target_os = "macos")]
            "Screen recording (optional)",
            "Accessibility",
        ],
    ),
    page_entry(
        "profile",
        "Account",
        "Profile",
        "product/UserIcon.svg",
        &["Account", "Your info", "Name"],
    ),
    page_entry(
        "templates",
        "Library",
        "Templates",
        "workspace/FileTextIcon.svg",
        &[],
    ),
];

pub const GROUPS: &[&str] = &["Account", "App", "Recording", "AI", "Data", "Library"];

const ADVANCED: &[(&str, &[&str])] = &[("app", &["Notes list", "Folder", "Tags", "App icon"])];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiPage {
    Voice,
    Intelligence,
}

impl AiPage {
    pub const ALL: [Self; 2] = [Self::Voice, Self::Intelligence];

    pub fn of(page: Page) -> Option<Self> {
        Self::ALL.into_iter().find(|ai| ai.id() == page.id)
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Voice => "transcription",
            Self::Intelligence => "intelligence",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Voice => "Used for meetings.",
            Self::Intelligence => "Used for summaries.",
        }
    }
}

pub fn former_labels(page: Page) -> &'static [&'static str] {
    match page.id {
        "app" => &["Appearance"],
        "profile" => &["Account and billing"],
        "privacy" => &["Permissions"],
        "transcription" => &["AI", "Transcription", "Dictionary"],
        "intelligence" => &["AI", "Summaries and chat"],
        _ => &[],
    }
}

pub fn opens_workspace(page: Page) -> bool {
    matches!(page.id, "templates")
}

pub fn page(id: &str) -> Page {
    let id = match id {
        "ai" | "voice" | "dictionary" | "personalization" => "transcription",
        "audio" => "meetings",
        "appearance" => "app",
        "permissions" => "privacy",
        "account" => "profile",
        "keyboard" | "hotkeys" => "shortcuts",
        id => id,
    };
    let find = |id: &str| PAGES.iter().find(|page| page.id == id).copied();
    find(id).or_else(|| find("app")).unwrap_or(PAGES[0])
}

const WORD_TERMS: &[(&str, &[&str])] = &[("shortcuts", &["Settings", "Heading 1–6", "Code block"])];

pub fn matches(page: Page, query: &str, locale: &str) -> bool {
    let words = WORD_TERMS
        .iter()
        .find(|(id, _)| *id == page.id)
        .map(|(_, terms)| search_text(terms.iter(), locale))
        .unwrap_or_default();
    let text = search_text([page.group, page.label].iter().chain(page.terms), locale);
    query.trim().to_lowercase().split_whitespace().all(|term| {
        text.contains(term)
            || words.match_indices(term).any(|(at, _)| {
                words[..at]
                    .chars()
                    .next_back()
                    .is_none_or(|before| !before.is_ascii_alphanumeric())
            })
    })
}

pub fn opens_advanced(page: Page, query: &str, locale: &str) -> bool {
    matches(page, query, locale)
        && ADVANCED
            .iter()
            .find(|(id, _)| *id == page.id)
            .is_some_and(|(_, terms)| {
                query
                    .split_whitespace()
                    .any(|word| matches_terms(terms.iter(), word, locale))
            })
}

fn matches_terms<'a>(
    entries: impl Iterator<Item = &'a &'static str>,
    query: &str,
    locale: &str,
) -> bool {
    let text = search_text(entries, locale);
    query
        .trim()
        .to_lowercase()
        .split_whitespace()
        .all(|term| text.contains(term))
}

fn search_text<'a>(entries: impl Iterator<Item = &'a &'static str>, locale: &str) -> String {
    let locale = crate::i18n::resolve_display_locale(locale);
    let mut parts: Vec<&str> = Vec::with_capacity(entries.size_hint().0 * 2);
    for &entry in entries {
        parts.push(entry);
        let translated = crate::i18n::t_static(locale, entry);
        if translated != entry {
            parts.push(translated);
        }
    }
    parts.join(" ").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found_in(query: &str, locale: &str) -> Vec<&'static str> {
        PAGES
            .iter()
            .filter(|page| matches(**page, query, locale))
            .map(|page| page.id)
            .collect()
    }

    fn found(query: &str) -> Vec<&'static str> {
        found_in(query, crate::i18n::SOURCE_LOCALE)
    }

    #[test]
    fn aliases_resolve_like_shipping_navigation() {
        for (alias, canonical) in [
            ("ai", "transcription"),
            ("voice", "transcription"),
            ("dictionary", "transcription"),
            ("personalization", "transcription"),
            ("audio", "meetings"),
            ("appearance", "app"),
            ("permissions", "privacy"),
            ("account", "profile"),
            ("keyboard", "shortcuts"),
        ] {
            assert_eq!(page(alias), page(canonical));
        }
        assert_eq!(page("unknown").id, "app");
    }

    #[test]
    fn search_finds_pages_by_the_controls_they_contain() {
        assert_eq!(found("dock"), ["app"]);
        assert_eq!(found(" 24-HOUR "), ["app"]);
        assert_eq!(found("whisper"), ["transcription"]);
        assert_eq!(found("claude code"), ["intelligence"]);
        assert_eq!(found("dictionary"), ["transcription"]);
        assert_eq!(found("summaries"), ["intelligence"]);
        assert_eq!(found("your info"), ["profile"]);
        assert_eq!(found("global shortcut"), ["shortcuts"]);
        assert_eq!(found("recording shortcut").first(), Some(&"shortcuts"));
        assert_eq!(found("floating bar"), ["meetings"]);
        assert_eq!(found("app lock"), ["privacy"]);
        assert_eq!(found("cuts"), ["shortcuts"]);
        assert_eq!(found("phone"), ["meetings", "privacy"]);
        assert_eq!(found("retention"), ["privacy"]);
        assert_eq!(found("data location"), ["privacy"]);
        assert_eq!(found("microphone"), ["meetings", "privacy"]);
        assert!(found("no such setting").is_empty());
        assert_eq!(found("").len(), PAGES.len());
    }

    #[test]
    fn search_naming_an_advanced_row_opens_advanced() {
        let general = page("app");
        assert!(opens_advanced(general, "tags", crate::i18n::SOURCE_LOCALE));
        assert!(opens_advanced(
            general,
            "general tags",
            crate::i18n::SOURCE_LOCALE
        ));
        assert!(opens_advanced(
            general,
            "app icon",
            crate::i18n::SOURCE_LOCALE
        ));
        assert!(!opens_advanced(general, "tray", crate::i18n::SOURCE_LOCALE));
        assert!(!opens_advanced(general, "week", crate::i18n::SOURCE_LOCALE));
        assert!(!opens_advanced(
            general,
            "general",
            crate::i18n::SOURCE_LOCALE
        ));
        assert!(!opens_advanced(general, " ", crate::i18n::SOURCE_LOCALE));
    }

    #[test]
    fn search_matches_translated_controls_and_keeps_english_terms_searchable() {
        assert_eq!(found_in("기본 언어", "ko"), ["app"]);
        assert_eq!(found_in("Main language", "ko"), ["app"]);
        assert_eq!(found_in("앱 기본 언어", "ko"), ["app"]);
        assert_eq!(found_in("メイン言語", "ja"), ["app"]);
        assert_eq!(found_in("地域", "ja"), ["app"]);
        assert!(found_in("기본 언어", "en").is_empty());
    }
}
