use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const MAX_MENU_BAR_LABEL_WIDTH: usize = 30;

pub fn menu_bar_title(recording: bool, recording_title: Option<&str>) -> Option<String> {
    if !recording {
        return None;
    }
    let title = recording_title?.trim();
    (!title.is_empty()).then(|| compact(title, MAX_MENU_BAR_LABEL_WIDTH))
}

fn compact(title: &str, max_width: usize) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.width() <= max_width {
        return title;
    }
    if max_width <= 1 {
        return "…".into();
    }
    let mut compact = String::new();
    let mut width = 0;
    for character in title.chars() {
        let character_width = character.width().unwrap_or(0);
        if width + character_width >= max_width {
            break;
        }
        compact.push(character);
        width += character_width;
    }
    format!("{compact}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_bar_shows_the_recording_title_only_while_recording() {
        assert_eq!(menu_bar_title(false, Some("Customer call")), None);
        assert_eq!(
            menu_bar_title(true, Some("Customer call")).as_deref(),
            Some("Customer call")
        );
        assert_eq!(menu_bar_title(true, Some("  ")), None);
        assert_eq!(menu_bar_title(true, None), None);
    }

    #[test]
    fn menu_bar_titles_are_capped_by_display_width() {
        for (title, expected) in [
            (
                "  Sprint   retrospective and planning for next quarter  ",
                "Sprint retrospective and plan…",
            ),
            (
                "[실뻘한] char 정치현 대표님 컨콜 그리고 다음 분기",
                "[실뻘한] char 정치현 대표님 …",
            ),
        ] {
            let label = menu_bar_title(true, Some(title)).unwrap();
            assert_eq!(label, expected);
            assert!(label.width() <= MAX_MENU_BAR_LABEL_WIDTH);
        }
    }
}
