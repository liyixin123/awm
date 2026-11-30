use std::collections::HashMap;

use awm_core::{TagColor, TagDictionary, TaskFilter, WorkspaceStats};
use gpui::{
    div, px, rgb, AnyElement, App, Div, FontWeight, Hsla, InteractiveElement as _,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _,
};
use gpui_component::{scroll::ScrollableElement as _, v_flex, ActiveTheme as _};

pub(crate) fn tag_trigger_label(filter: &TaskFilter) -> String {
    if filter.untagged {
        return "未打标".into();
    }
    match filter.tags.as_slice() {
        [] => "Tags".into(),
        [first] => first.clone(),
        [first, rest @ ..] => format!("{first} +{}", rest.len()),
    }
}

pub(crate) fn task_row_tags(tags: &[String]) -> (&[String], usize) {
    let count = tags.len().min(3);
    (&tags[..count], tags.len() - count)
}

pub(crate) fn tag_color(dictionary: Option<&TagDictionary>, tag: &str) -> Option<TagColor> {
    dictionary?.group_for(tag).map(|group| group.color)
}

pub(crate) fn tag_matches_query(tag: &str, query: &str) -> bool {
    tag.to_lowercase().contains(query)
}

pub(crate) struct FilterTagCounts {
    by_tag: HashMap<String, usize>,
    pub untagged: usize,
}

impl FilterTagCounts {
    pub fn from_stats(stats: WorkspaceStats) -> Self {
        Self {
            by_tag: stats
                .by_tag
                .into_iter()
                .map(|tag| (tag.tag.to_ascii_lowercase(), tag.count))
                .collect(),
            untagged: stats.untagged_tasks,
        }
    }

    pub fn count(&self, tag: &str) -> usize {
        self.by_tag
            .get(&tag.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
    }
}

pub(crate) fn tag_palette(color: Option<TagColor>, cx: &App) -> (Hsla, Hsla) {
    let dark = cx.theme().is_dark();
    let (background, foreground) = tag_palette_hex(color, dark);
    (rgb(background).into(), rgb(foreground).into())
}

fn tag_palette_hex(color: Option<TagColor>, dark: bool) -> (u32, u32) {
    use TagColor::*;
    match (color.unwrap_or(Slate), dark) {
        (Blue, false) => (0xdbeafe, 0x1e40af),
        (Blue, true) => (0x172554, 0x93c5fd),
        (Emerald, false) => (0xd1fae5, 0x065f46),
        (Emerald, true) => (0x022c22, 0x6ee7b7),
        (Amber, false) => (0xfef3c7, 0x854d0e),
        (Amber, true) => (0x451a03, 0xfcd34d),
        (Violet, false) => (0xede9fe, 0x5b21b6),
        (Violet, true) => (0x2e1065, 0xc4b5fd),
        (Rose, false) => (0xffe4e6, 0x9f1239),
        (Rose, true) => (0x4c0519, 0xfda4af),
        (Slate, false) => (0xe2e8f0, 0x334155),
        (Slate, true) => (0x1e293b, 0xcbd5e1),
    }
}

pub(crate) fn tag_dot(color: Option<TagColor>, cx: &App) -> Div {
    div()
        .size(px(8.))
        .rounded_full()
        .flex_none()
        .bg(tag_palette(color, cx).1)
}

// Keep the scroll container separate from the grouped rows so the search and controls stay visible.
pub(crate) fn grouped_tag_list(
    id: &'static str,
    height: f32,
    groups: impl IntoIterator<Item = (String, Vec<AnyElement>)>,
    empty: &'static str,
    cx: &App,
) -> impl gpui::IntoElement {
    let mut groups = groups
        .into_iter()
        .enumerate()
        .filter(|(_, (_, rows))| !rows.is_empty())
        .peekable();
    v_flex()
        .id(id)
        .max_h(px(height))
        .overflow_y_scrollbar()
        .gap_2()
        .pr_2()
        .children(groups.peek().is_none().then(|| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(empty)
        }))
        .children(groups.map(|(index, (label, rows))| {
            v_flex()
                .id(("tag-choice-group", index))
                .gap_1()
                .flex_none()
                .child(group_heading(label, cx))
                .children(rows)
        }))
}

pub(crate) fn group_heading(label: String, cx: &App) -> impl gpui::IntoElement {
    div()
        .id("tag-group-heading")
        .role(Role::Heading)
        .aria_level(3)
        .aria_label(label.clone())
        .px_1()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_and_list_capsules_preserve_selection_and_tag_order() {
        let mut filter = TaskFilter::default();
        assert_eq!(tag_trigger_label(&filter), "Tags");
        filter.tags.push("问题排查".into());
        assert_eq!(tag_trigger_label(&filter), "问题排查");
        filter.tags.push("awm".into());
        assert_eq!(tag_trigger_label(&filter), "问题排查 +1");
        assert_eq!(task_row_tags(&filter.tags), (filter.tags.as_slice(), 0));
        filter
            .tags
            .extend(["评审".into(), "复盘".into(), "发测".into()]);
        let (tags, extra) = task_row_tags(&filter.tags);
        assert_eq!(tags, ["问题排查", "awm", "评审"]);
        assert_eq!(extra, 2);
        filter.tags.clear();
        filter.untagged = true;
        assert_eq!(tag_trigger_label(&filter), "未打标");
        assert_eq!(task_row_tags(&filter.tags), (&[][..], 0));
    }

    #[test]
    fn capsule_text_and_bar_fill_contrast_with_their_background_in_both_themes() {
        use TagColor::*;
        let luminance = |rgb: u32| {
            [16, 8, 0]
                .into_iter()
                .zip([0.2126, 0.7152, 0.0722])
                .map(|(shift, weight)| {
                    let component = f64::from((rgb >> shift) & 0xff) / 255.;
                    let linear = if component <= 0.04045 {
                        component / 12.92
                    } else {
                        ((component + 0.055) / 1.055).powf(2.4)
                    };
                    weight * linear
                })
                .sum::<f64>()
        };
        for color in [
            Some(Blue),
            Some(Emerald),
            Some(Amber),
            Some(Violet),
            Some(Rose),
            Some(Slate),
            None,
        ] {
            for dark in [false, true] {
                let (background, foreground) = tag_palette_hex(color, dark);
                let l1 = luminance(background);
                let l2 = luminance(foreground);
                assert!(
                    (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05) >= 4.5,
                    "{color:?}, dark={dark}"
                );
            }
        }
    }
}
