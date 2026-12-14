//! What a page says about the account's library: a song row's "Save to library" item and its
//! tokens, an album's or playlist's save toggle, and an artist's subscribe button. Each is
//! read by its icon or its endpoint, never by its words, so a page in any language reads.

use std::sync::Arc;

use featherplay_core::model::{ArtistId, LibraryToggle, PlaylistId};
use serde_json::Value;

use super::text;

/// A row menu's toggle items.
const ROW_MENU: &str = "/menu/menuRenderer/items";
/// The toggle's icons: the bookmark today, the books on older pages (the history still has
/// them). A default icon of `LIBRARY_SAVED` or `LIBRARY_REMOVE` means the song is in the
/// library already, and the two endpoints are the other way round (as ytmusicapi reads them).
const ADD_ICONS: [&str; 2] = ["BOOKMARK_BORDER", "LIBRARY_ADD"];
const SAVED_ICONS: [&str; 2] = ["LIBRARY_SAVED", "LIBRARY_REMOVE"];
const FEEDBACK_TOKEN: &str = "/feedbackEndpoint/feedbackToken";

/// The library item of a song row's menu (`musicResponsiveListItemRenderer`,
/// `playlistPanelVideoRenderer`, `musicTwoRowItemRenderer`): whether the song is saved, and
/// the tokens that save and remove it. `None` when the menu has no such item, or either
/// token is missing.
pub(super) fn row_library(r: &Value) -> Option<Arc<LibraryToggle>> {
    r.pointer(ROW_MENU)?
        .as_array()?
        .iter()
        .filter_map(|item| item.get("toggleMenuServiceItemRenderer"))
        .find_map(toggle)
        .map(Arc::new)
}

fn toggle(t: &Value) -> Option<LibraryToggle> {
    let icon = t.pointer("/defaultIcon/iconType")?.as_str()?;
    let token = |endpoint: &str| {
        t.get(endpoint)?
            .pointer(FEEDBACK_TOKEN)?
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let (first, second) = (
        token("defaultServiceEndpoint")?,
        token("toggledServiceEndpoint")?,
    );
    if SAVED_ICONS.contains(&icon) {
        return Some(LibraryToggle {
            saved: true,
            add: second,
            remove: first,
        });
    }
    ADD_ICONS.contains(&icon).then(|| LibraryToggle {
        saved: t.get("isToggled").and_then(Value::as_bool).unwrap_or(false),
        add: first,
        remove: second,
    })
}

/// An album's or a playlist's header save toggle (`toggleButtonRenderer` with the bookmark,
/// whose endpoints like the list or set it back to indifferent): whether it's saved, and the
/// playlist a save rates (an album's audio playlist, `OLAK5uy_…`). `None` without the toggle
/// (the account's own playlists, Liked songs, a signed-out page).
pub(super) fn header_save(buttons: Option<&Value>) -> Option<(bool, PlaylistId)> {
    buttons?
        .as_array()?
        .iter()
        .filter_map(|b| b.get("toggleButtonRenderer"))
        .find_map(|t| {
            let icon = t.pointer("/defaultIcon/iconType")?.as_str()?;
            if !ADD_ICONS.contains(&icon) {
                return None;
            }
            let like = t.pointer("/defaultServiceEndpoint/likeEndpoint")?;
            let id = like.pointer("/target/playlistId")?.as_str()?;
            (!id.is_empty()).then(|| {
                let saved = t.get("isToggled").and_then(Value::as_bool).unwrap_or(false);
                (saved, PlaylistId(id.to_string()))
            })
        })
}

/// What an artist page's subscribe button says: the channel it subscribes to, whether the
/// account is subscribed, and the count as the button words it ("7.2M subscribers").
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Subscription {
    pub channel: ArtistId,
    pub subscribed: bool,
    pub subscribers: Option<String>,
}

/// The artist header's `subscriptionButton`, from the page `v`.
pub(super) fn subscription(v: &Value) -> Option<Subscription> {
    let header = v.get("header")?.as_object()?.values().next()?;
    let b = header.pointer("/subscriptionButton/subscribeButtonRenderer")?;
    let channel = b
        .get("channelId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())?;
    Some(Subscription {
        channel: ArtistId(channel.to_string()),
        subscribed: b
            .get("subscribed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        subscribers: text(b.get("longSubscriberCountText"))
            .or_else(|| text(b.get("subscriberCountText")))
            .filter(|t| !t.trim().is_empty()),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn row(default: &str, toggled: Option<bool>) -> Value {
        let mut t = json!({
            "defaultIcon": {"iconType": default},
            "defaultServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": "first"}},
            "toggledServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": "second"}},
        });
        if let Some(on) = toggled {
            t["isToggled"] = json!(on);
        }
        json!({"menu": {"menuRenderer": {"items": [
            {"menuNavigationItemRenderer": {}},
            {"toggleMenuServiceItemRenderer": {
                "defaultIcon": {"iconType": "KEEP"},
                "defaultServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": "pin"}},
                "toggledServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": "unpin"}},
            }},
            {"toggleMenuServiceItemRenderer": t},
        ]}}})
    }

    #[test]
    fn the_bookmark_says_saved_by_its_toggle_and_the_books_by_their_icon() {
        let toggle = |saved: bool, add: &str, remove: &str| {
            Some(Arc::new(LibraryToggle {
                saved,
                add: add.into(),
                remove: remove.into(),
            }))
        };
        // (default icon, isToggled, want)
        let cases = [
            (
                "BOOKMARK_BORDER",
                Some(false),
                toggle(false, "first", "second"),
            ),
            (
                "BOOKMARK_BORDER",
                Some(true),
                toggle(true, "first", "second"),
            ),
            ("BOOKMARK_BORDER", None, toggle(false, "first", "second")),
            ("LIBRARY_ADD", None, toggle(false, "first", "second")),
            ("LIBRARY_SAVED", None, toggle(true, "second", "first")),
            ("LIBRARY_REMOVE", None, toggle(true, "second", "first")),
            // Pin to Listen again and anything else isn't the library's.
            ("KEEP", None, None),
        ];
        for (icon, on, want) in cases {
            assert_eq!(row_library(&row(icon, on)), want, "{icon} {on:?}");
        }
    }

    #[test]
    fn a_toggle_without_both_tokens_is_none() {
        let mut r = row("BOOKMARK_BORDER", Some(false));
        r["menu"]["menuRenderer"]["items"][2]["toggleMenuServiceItemRenderer"]["toggledServiceEndpoint"] =
            json!({});
        assert_eq!(row_library(&r), None);
        assert_eq!(row_library(&json!({})), None);
    }
}
