//! The emoji picker's Rust side: fills the window's `Emo` global with the
//! tabs, the emoji of a tab or of a search, and the quick reactions, and
//! remembers the ones used last (`emoji-recenti.txt`, next to the chats).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::emoji::{self, Emoji};
use crate::{Emo, EmojiCell, EmojiTab, MainWindow};

pub fn wire(window: &MainWindow, recent_file: PathBuf) {
    let emo = window.global::<Emo>();
    let recent = Rc::new(RefCell::new(load(&recent_file)));
    let cells = Rc::new(VecModel::<EmojiCell>::default());

    let tabs: Vec<EmojiTab> = std::iter::once(("Recenti", ""))
        .chain(emoji::GROUPS)
        .map(|(label, icon)| EmojiTab {
            icon: icon.into(),
            label: label.into(),
        })
        .collect();
    emo.set_tabs(ModelRc::new(VecModel::from(tabs)));
    let quick: Vec<SharedString> = emoji::QUICK.iter().map(|e| (*e).into()).collect();
    emo.set_quick(ModelRc::new(VecModel::from(quick)));
    emo.set_cells(ModelRc::from(cells.clone()));
    cells.set_vec(shown(0, "", &recent.borrow()));

    emo.on_show({
        let recent = recent.clone();
        move |tab, query| cells.set_vec(shown(tab, query.as_str(), &recent.borrow()))
    });
    emo.on_used(move |used| {
        let mut recent = recent.borrow_mut();
        emoji::remember(&mut recent, used.as_str());
        if let Err(e) = std::fs::write(&recent_file, recent.join("\n")) {
            tracing::warn!("emoji recenti non salvate: {e}");
        }
    });
    emo.on_insert(|text, at, emoji| {
        emoji::insert_at(text.as_str(), at.max(0) as usize, emoji.as_str()).into()
    });
    emo.on_byte_length(|text| text.len() as i32);
}

/// What the grid shows: a search when something is typed, else the tab
/// ("Recenti" first, then the groups).
fn shown(tab: i32, query: &str, recent: &[String]) -> Vec<EmojiCell> {
    let cell = |e: &Emoji| EmojiCell {
        text: e.text.into(),
        label: e.label.into(),
    };
    if !query.trim().is_empty() {
        return emoji::search(query).into_iter().map(cell).collect();
    }
    match tab {
        1.. => emoji::in_group(tab as u8 - 1).map(cell).collect(),
        _ => emoji::recents(recent)
            .into_iter()
            .map(|text| EmojiCell {
                label: emoji::label(&text).into(),
                text: text.into(),
            })
            .collect(),
    }
}

fn load(file: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        // Only emoji: the file is plain text anyone could have edited.
        .filter(|line| emoji::only_emoji(line) == Some(1))
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_search_and_recents() {
        let recent = vec!["🍕".to_string()];
        let first = shown(0, "", &recent);
        assert_eq!(first[0].text, "🍕");
        assert_eq!(first[0].label, "pizza");
        assert!(first.len() > 10, "filled up with common ones");
        assert_eq!(shown(1, "", &recent)[0].text, "😀");
        assert!(shown(9, "", &recent).iter().any(|c| c.text == "🇮🇹"));
        // Typing wins over the tab.
        assert_eq!(shown(9, "pizza", &recent)[0].text, "🍕");
        assert!(shown(0, "zzzqqq", &recent).is_empty());
    }

    #[test]
    fn the_recent_file_keeps_only_emoji() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("emoji-recenti.txt");
        assert!(load(&file).is_empty());
        std::fs::write(&file, "👍\nciao\n\n ❤️ \n👍👍\n").unwrap();
        assert_eq!(load(&file), ["👍", "❤️"]);
    }
}
