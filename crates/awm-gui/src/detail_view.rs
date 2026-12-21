use std::{path::PathBuf, sync::Arc};

use awm_core::{
    task_inventory, task_overview_file, ArtifactFile, CleanupSafety, TaskInventory, TaskStatus,
    TaskSummary,
};
use gpui::{
    div, prelude::FluentBuilder as _, ClipboardItem, Context, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, WeakEntity, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    tab::{Tab, TabBar},
    text::{MarkdownExtensions, TextView},
    v_flex, ActiveTheme as _, IconName, Sizable as _,
};

use crate::{
    preview::{exact_path, FilePreview, PreviewContent},
    workspace_view::{chip, format_bytes, status_color, status_label, WorkspaceView},
};

mod body;
mod status;
mod tags;

struct DetailSnapshot {
    inventory: TaskInventory,
    overview: FilePreview,
    overview_file: ArtifactFile,
}

impl DetailSnapshot {
    fn load(task: &TaskSummary) -> Self {
        let overview_file = task_overview_file();
        Self {
            inventory: task_inventory(task),
            overview: FilePreview::report(task, &overview_file),
            overview_file,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DetailTab {
    #[default]
    Overview,
    FinalReports,
    RawInputs,
    TemporaryArtifacts,
}

impl DetailTab {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Overview, "Overview"),
        (Self::FinalReports, "Final Reports"),
        (Self::RawInputs, "Raw Inputs"),
        (Self::TemporaryArtifacts, "Temporary Artifacts"),
    ];

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|(tab, _)| *tab == self)
            .expect("each detail tab is in ALL")
    }
}

pub struct DetailView {
    task: Option<TaskSummary>,
    snapshot: Option<DetailSnapshot>,
    tab: DetailTab,
    report: Option<PathBuf>,
    preview: Option<FilePreview>,
    action_notice: Option<&'static str>,
    load_task: Option<Task<()>>,
    preview_task: Option<Task<()>>,
    workspace: WeakEntity<WorkspaceView>,
    status_draft: Option<TaskStatus>,
    tag_editor: tags::TagEditor,
    body_editor: body::BodyEditor,
}

impl DetailView {
    pub fn new(
        workspace: WeakEntity<WorkspaceView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            task: None,
            snapshot: None,
            tab: DetailTab::default(),
            report: None,
            preview: None,
            action_notice: None,
            load_task: None,
            preview_task: None,
            workspace,
            status_draft: None,
            tag_editor: tags::TagEditor::new(window, cx),
            body_editor: body::BodyEditor::new(window, cx),
        }
    }

    pub fn hide(&mut self, refreshed: bool, cx: &mut Context<Self>) {
        self.tag_editor.close();
        self.status_draft = None;
        if refreshed {
            self.body_editor.cancel();
            self.task = None;
            self.snapshot = None;
            self.load_task = None;
            self.preview = None;
            self.preview_task = None;
        }
        cx.notify();
    }

    pub fn set_task(&mut self, task: &TaskSummary, refresh: bool, cx: &mut Context<Self>) {
        let changed = self
            .task
            .as_ref()
            .is_none_or(|current| current.id != task.id || current.trace_dir != task.trace_dir);
        if !changed && !refresh {
            return;
        }
        if changed {
            self.tab = DetailTab::Overview;
            self.report = None;
            self.tag_editor.reset();
            self.body_editor.cancel();
            self.status_draft = None;
        }
        let task = task.clone();
        self.task = Some(task.clone());
        self.snapshot = None;
        self.preview = None;
        self.preview_task = None;
        self.action_notice = None;
        let load = cx
            .background_executor()
            .spawn(async move { DetailSnapshot::load(&task) });
        self.load_task = Some(cx.spawn(async move |view, cx| {
            let snapshot = load.await;
            let _ = view.update(cx, |view, cx| {
                if let Some(selected) = &view.report {
                    if let Some(file) = snapshot
                        .inventory
                        .final_deliverables
                        .iter()
                        .find(|file| *selected == file.relative_path)
                    {
                        view.preview_report(file.clone(), cx);
                    } else {
                        view.report = None;
                    }
                }
                view.snapshot = Some(snapshot);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn preview_report(&mut self, artifact: ArtifactFile, cx: &mut Context<Self>) {
        let Some(task) = self.task.clone() else {
            return;
        };
        self.report = Some(artifact.relative_path.clone());
        self.preview = None;
        let preview = cx
            .background_executor()
            .spawn(async move { FilePreview::report(&task, &artifact) });
        self.preview_task = Some(cx.spawn(async move |view, cx| {
            let preview = preview.await;
            let _ = view.update(cx, |view, cx| {
                view.preview = Some(preview);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn directory_action(&mut self, copy: bool, cx: &mut Context<Self>) {
        let path = self.task.as_ref().map(|task| &task.trace_dir);
        self.action_notice = match path.filter(|path| exact_path(path) && path.is_dir()) {
            Some(path) if copy => {
                cx.write_to_clipboard(ClipboardItem::new_string(clipboard_path(path)));
                Some("Directory path copied")
            }
            Some(path) => open_task_directory(path, cx),
            None => Some("Task directory is unavailable"),
        };
        cx.notify();
    }

    fn open_file(&mut self, file: &ArtifactFile, cx: &mut Context<Self>) {
        let path = self.task.as_ref().and_then(|task| file.current_path(task));
        self.action_notice = if let Some(path) = path {
            cx.open_with_system(&path);
            None
        } else {
            Some("File is unavailable")
        };
        cx.notify();
    }

    fn header(&self, task: &TaskSummary, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let status = status_color(&task.status, cx);
        let warnings: Vec<_> = task
            .warnings
            .iter()
            .map(String::as_str)
            .chain(
                self.snapshot
                    .iter()
                    .flat_map(|snapshot| snapshot.inventory.warnings.iter().map(String::as_str)),
            )
            .collect();
        v_flex()
            .gap_2()
            .child(
                div()
                    .id("task-detail-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .accessibility_id("task-detail-title")
                    .aria_label(task.title.clone())
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(task.title.clone()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .text_sm()
                    .child(chip(
                        status_label(&task.status),
                        status.opacity(0.18),
                        status,
                    ))
                    .child(task.date.clone())
                    .when_some(task.updated_at.as_ref(), |row, updated| {
                        row.child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(format!("Updated {updated}")),
                        )
                    }),
            )
            .child(self.status_editor(task, cx))
            .child(self.editable_tags(task, cx))
            .when(!warnings.is_empty(), |header| {
                let count = warnings.len();
                header.child(
                    Button::new("task-detail-warnings")
                        .small()
                        .label(format!(
                            "{count} {}",
                            if count == 1 { "warning" } else { "warnings" }
                        ))
                        .tooltip(warnings.join("\n")),
                )
            })
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("reveal-task-directory")
                            .small()
                            .primary()
                            .icon(IconName::FolderOpen)
                            .label("Open folder")
                            .on_click(
                                cx.listener(|view, _, _, cx| view.directory_action(false, cx)),
                            ),
                    )
                    .child(
                        Button::new("copy-task-directory")
                            .small()
                            .outline()
                            .icon(IconName::Copy)
                            .label("Copy path")
                            .on_click(
                                cx.listener(|view, _, _, cx| view.directory_action(true, cx)),
                            ),
                    ),
            )
            .when_some(self.action_notice, |header, message| {
                header.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(message),
                )
            })
    }

    fn overview(
        &self,
        task: &TaskSummary,
        snapshot: &DetailSnapshot,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        if self.body_editor.is_editing() {
            return self.body_editor_panel(task, cx);
        }
        let show_open = snapshot.overview.truncated
            || matches!(snapshot.overview.content, PreviewContent::Metadata);
        let edit_button = self.body_edit_button(cx);
        v_flex()
            .gap_3()
            .when(show_open || edit_button.is_some(), |overview| {
                overview.child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .children(edit_button)
                        .when(show_open, |row| {
                            row.child(self.open_button(&snapshot.overview_file, cx))
                        }),
                )
            })
            .children(self.body_error_banner(cx))
            .child(self.file_preview(task, &snapshot.overview_file, &snapshot.overview))
            .into_any_element()
    }

    fn final_reports(
        &self,
        task: &TaskSummary,
        files: &[ArtifactFile],
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .gap_2()
            .when(files.is_empty(), |list| list.child("No final reports"))
            .children(files.iter().enumerate().map(|(index, file)| {
                let selected = self
                    .report
                    .as_ref()
                    .is_some_and(|report| *report == file.relative_path);
                let clicked_file = file.clone();
                v_flex()
                    .id(("final-report", index))
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .pb_2()
                    .child(
                        file_row(file, self.open_button(file, cx), cx).child(
                            Button::new("preview-report")
                                .small()
                                .label(if selected { "Hide preview" } else { "Preview" })
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    if selected {
                                        view.report = None;
                                        view.preview = None;
                                        view.preview_task = None;
                                        cx.notify();
                                    } else {
                                        view.preview_report(clicked_file.clone(), cx);
                                    }
                                })),
                        ),
                    )
                    .when(selected, |row| {
                        if let Some(preview) = &self.preview {
                            row.child(self.file_preview(task, file, preview))
                        } else {
                            row.child("Loading preview…")
                        }
                    })
            }))
    }

    fn raw_inputs(&self, files: &[ArtifactFile], cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_2()
            .when(files.is_empty(), |list| list.child("No raw inputs"))
            .children(files.iter().enumerate().map(|(index, file)| {
                file_row(file, self.open_button(file, cx), cx)
                    .id(("raw-input", index))
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .pb_2()
            }))
    }

    fn open_button(&self, file: &ArtifactFile, cx: &Context<Self>) -> Button {
        let file = file.clone();
        Button::new("open-file")
            .small()
            .label("Open in default app")
            .on_click(cx.listener(move |view, _, _, cx| view.open_file(&file, cx)))
    }

    fn file_preview(
        &self,
        task: &TaskSummary,
        file: &ArtifactFile,
        preview: &FilePreview,
    ) -> impl IntoElement {
        let id = SharedString::from(format!("{}:{}", task.id, file.relative_path.display()));
        v_flex()
            .gap_2()
            .when(preview.truncated, |section| {
                section.child(format!(
                    "Preview truncated at 1 MB · {} total",
                    format_bytes(preview.size_bytes)
                ))
            })
            .child(match &preview.content {
                PreviewContent::Markdown(markdown) => {
                    document(id, markdown.clone()).into_any_element()
                }
                PreviewContent::Text(_) | PreviewContent::Metadata => div()
                    .child(format!(
                        "{} · {} · Inline preview unavailable",
                        file.name,
                        format_bytes(preview.size_bytes)
                    ))
                    .into_any_element(),
                PreviewContent::Unavailable => div()
                    .child(format!("{} is unavailable", file.name))
                    .into_any_element(),
            })
    }
}

impl Render for DetailView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(task) = &self.task else {
            return div().into_any_element();
        };
        let content = if self.tab == DetailTab::Overview && self.body_editor.is_editing() {
            self.body_editor_panel(task, cx)
        } else {
            match &self.snapshot {
                Some(snapshot) => match self.tab {
                    DetailTab::Overview => self.overview(task, snapshot, cx).into_any_element(),
                    DetailTab::FinalReports => self
                        .final_reports(task, &snapshot.inventory.final_deliverables, cx)
                        .into_any_element(),
                    DetailTab::RawInputs => self
                        .raw_inputs(&snapshot.inventory.raw_inputs, cx)
                        .into_any_element(),
                    DetailTab::TemporaryArtifacts => {
                        temporary_artifacts(task, &snapshot.inventory.temporary_artifacts, cx)
                            .into_any_element()
                    }
                },
                None => div().child("Loading Task details…").into_any_element(),
            }
        };
        let tabs = TabBar::new("task-detail-tabs")
            .underline()
            .small()
            .menu(true)
            .selected_index(self.tab.index())
            .children(DetailTab::ALL.map(|(_, label)| Tab::new().label(label)))
            .on_click(cx.listener(|view, index: &usize, _, cx| {
                view.tab = DetailTab::ALL[*index].0;
                cx.notify();
            }));
        v_flex()
            .size_full()
            .gap_4()
            .child(
                v_flex()
                    .flex_none()
                    .gap_3()
                    .px_4()
                    .pt_4()
                    .child(self.header(task, cx))
                    .child(tabs),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .id(SharedString::from(format!(
                        "detail:{}:{}",
                        task.id, self.tab as u8
                    )))
                    .child(div().px_4().pb_4().child(content)),
            )
            .into_any_element()
    }
}

/// The path spelling handed to users and the shell (Explorer, clipboard).
///
/// Workspace discovery canonicalizes every root, and on Windows
/// `fs::canonicalize` yields verbatim paths (`\\?\F:\...`). The canonical form
/// must stay intact for filesystem validation (`exact_path`, cleanup safety),
/// but Explorer, terminals and Agents expect the plain spelling, so it is
/// simplified only at that boundary. UNC roots become `\\server\share`.
#[cfg(windows)]
fn plain_path(path: &std::path::Path) -> &std::path::Path {
    dunce::simplified(path)
}

#[cfg(not(windows))]
fn plain_path(path: &std::path::Path) -> &std::path::Path {
    path
}

/// The text placed on the clipboard by "Copy path".
fn clipboard_path(path: &std::path::Path) -> String {
    plain_path(path).to_string_lossy().into_owned()
}

pub(crate) fn open_task_directory(path: &std::path::Path, cx: &gpui::App) -> Option<&'static str> {
    #[cfg(windows)]
    {
        let _ = cx;
        // Explorer rejects verbatim paths for local folders; pass the plain form.
        std::process::Command::new("explorer.exe")
            .arg(plain_path(path))
            .spawn()
            .err()
            .map(|_| "Could not launch File Explorer")
    }
    #[cfg(not(windows))]
    {
        cx.open_with_system(path);
        None
    }
}

fn file_row(file: &ArtifactFile, action: impl IntoElement, cx: &Context<DetailView>) -> gpui::Div {
    let theme = cx.theme();
    v_flex()
        .gap_1()
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(file.relative_path.display().to_string()),
        )
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("{} B", file.size_bytes))
                .child(
                    file.modified_at
                        .as_deref()
                        .map(|time| format!("Modified {time}"))
                        .unwrap_or_else(|| "Modified time unavailable".into()),
                ),
        )
        .child(action)
}

fn temporary_artifacts(
    task: &TaskSummary,
    files: &[ArtifactFile],
    cx: &Context<DetailView>,
) -> impl IntoElement {
    v_flex()
        .gap_2()
        .when(files.is_empty(), |list| {
            list.child("No temporary artifacts")
        })
        .children(files.iter().map(|file| {
            let safety = task.cleanup_safety(&task.trace_dir.join(&file.relative_path));
            let theme = cx.theme();
            let color = match safety {
                Some(CleanupSafety::Safe) => theme.success,
                Some(CleanupSafety::ReviewRequired) => theme.warning,
                None => theme.muted_foreground,
            };
            let label = safety.map_or("protected", CleanupSafety::as_str);
            file_row(file, chip(label, color.opacity(0.18), color).text_xs(), cx)
                .items_start()
                .border_b_1()
                .border_color(theme.border)
                .pb_2()
        }))
}

pub(crate) fn document(id: SharedString, source: SharedString) -> TextView {
    let source = match strip_yaml_frontmatter(&source) {
        Some(body) => SharedString::from(body.to_owned()),
        None => source,
    };
    TextView::markdown(id, source)
        .markdown_extensions(MarkdownExtensions::default().raw_html(false))
        .link(|_, _| None)
        .image_source(|_| gpui::ImageSource::Custom(Arc::new(|_, _| None)))
        .selectable(true)
}

/// Strips a leading closed YAML frontmatter block (`--- ... ---` or `--- ... ...`)
/// so the CommonMark renderer does not turn it into a horizontal rule plus Setext heading.
fn strip_yaml_frontmatter(contents: &str) -> Option<&str> {
    let text = contents.trim_start_matches('\u{feff}');
    let first_end = text.find('\n')?;
    if text[..first_end].trim() != "---" {
        return None;
    }

    let mut offset = first_end + 1;
    let mut has_key_value = false;
    for raw_line in text[offset..].split_inclusive('\n') {
        let trimmed = raw_line.trim();
        offset += raw_line.len();
        if matches!(trimmed, "---" | "...") {
            if !has_key_value {
                return None;
            }
            return Some(text[offset..].trim_start_matches(['\r', '\n']));
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let is_indented = raw_line.starts_with([' ', '\t']);
        if is_indented || trimmed.starts_with("- ") || trimmed == "-" {
            continue;
        }
        let (key, _) = trimmed.split_once(':')?;
        if key.trim().is_empty() {
            return None;
        }
        has_key_value = true;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{clipboard_path, strip_yaml_frontmatter, DetailSnapshot};
    use crate::preview::PreviewContent;
    use awm_core::{scan_workspace, Workspace};
    use std::{fs, path::Path};

    #[test]
    fn copied_directory_path_drops_the_verbatim_prefix_and_still_resolves() {
        // Canonicalized roots are what `TaskSummary::trace_dir` carries.
        let fixture = tempfile::tempdir().unwrap();
        let canonical = fixture.path().canonicalize().unwrap();
        let copied = clipboard_path(&canonical);
        assert!(
            !copied.starts_with(r"\\?\"),
            "clipboard must not carry a verbatim path: {copied}"
        );
        // The plain spelling must still point at the same directory.
        assert_eq!(Path::new(&copied).canonicalize().unwrap(), canonical);
    }

    #[test]
    fn loads_readme_overview_and_keeps_reports_distinct_by_relative_path() {
        let fixture = tempfile::tempdir().unwrap();
        let tasks = fixture.path().canonicalize().unwrap().join("tasks");
        let trace = tasks.join("2026-11-25/overview");
        let readme = "# Task Title\n- **Date**: 2026-11-25\n- **Status**: completed\n";
        fs::create_dir_all(trace.join("final")).unwrap();
        fs::create_dir(trace.join("output")).unwrap();
        fs::write(trace.join("README.md"), readme).unwrap();
        fs::write(trace.join("context.md"), "# Historical context").unwrap();
        fs::write(trace.join("task.json"), "{malformed").unwrap();
        fs::write(trace.join("final/report.md"), "# Current report").unwrap();
        fs::write(trace.join("output/report.md"), "# Historical report").unwrap();

        let scan = scan_workspace(&Workspace {
            trace_root: Some(tasks),
            ..Workspace::default()
        });
        let task = &scan.tasks[0];
        let detail = DetailSnapshot::load(task);
        assert_eq!(detail.overview_file.relative_path, Path::new("README.md"));
        let PreviewContent::Markdown(markdown) = detail.overview.content else {
            panic!("expected README Markdown");
        };
        assert_eq!(markdown.as_ref(), readme);
        let reports = &detail.inventory.final_deliverables;
        assert_eq!(reports.len(), 2);
        for (report, path) in reports.iter().zip(["final/report.md", "output/report.md"]) {
            assert_eq!(report.relative_path, Path::new(path));
            assert_eq!(report.current_path(task), Some(trace.join(path)));
        }
    }

    #[test]
    fn strip_yaml_frontmatter_removes_closed_metadata_block_for_rendering() {
        let readme = "\u{feff}---\r\ndate: 2026-11-25\r\ncreated_at: 2026-11-25T09:40:38+08:00\r\nupdated_at: 2026-11-25T10:20:50+08:00\r\nstatus: completed\r\nworkflow_record: null\r\n---\r\n\r\n# Task Title\r\n\r\nBody text.\r\n";
        assert_eq!(
            strip_yaml_frontmatter(readme),
            Some("# Task Title\r\n\r\nBody text.\r\n")
        );

        let with_yaml_list = "---\ntags:\n  - awm\n  - trace\nstatus: in_progress\n...\n\n# Body\n";
        assert_eq!(strip_yaml_frontmatter(with_yaml_list), Some("# Body\n"));

        let legacy_readme = "# Legacy Task\n\n- **状态**：completed\n";
        assert_eq!(strip_yaml_frontmatter(legacy_readme), None);

        let unclosed = "---\ndate: 2026-11-25\nstatus: completed\n\n# Body\n";
        assert_eq!(strip_yaml_frontmatter(unclosed), None);

        let horizontal_rules = "---\nPlain paragraph without key value\n---\n\n# Body\n";
        assert_eq!(strip_yaml_frontmatter(horizontal_rules), None);
    }
}
