# GPUI / gpui-component gotchas (locked versions)

Applies to the pinned set in `crates/awm-gui/Cargo.toml`: `gpui = gpui-pre 0.3.12`,
`gpui-component 0.10.0`, `gpui-kit-assets 0.10.0`, `gpui_platform = gpui-pre-platform 0.3.12`.
All items below are verifiable in `crates/awm-gui/src/`.

- Text input: `input::InputState` is single-line only. Multi-line body editing uses
  `input::{Textarea, TextareaState}` (`detail_view/body.rs`).
- `Enter` bubbles to the dialog: `Dialog` binds Enter → `Confirm`, so an `Input` inside a dialog
  can double-submit. Guard by wrapping the input in a `div().on_action(|a: &Enter, _, cx| ...)` and
  calling `cx.stop_propagation()` (see `should_handle_enter` in `workspace_dialog.rs`; Shift+Enter
  is allowed through). To trigger the dialog's `on_ok` from code, `cx.defer` then
  `dispatch_action(&Confirm { secondary: false })`.
- `Dialog` `on_ok` + footer button double-fire: the cleanup confirm dialog wraps execution in an
  `Rc<Cell<bool>>` latch so the footer button and `on_ok` execute at most once
  (`workspace_view.rs::confirm_cleanup_execution`).
- `Button` variants come from `ButtonVariants`: use `.danger()` for destructive confirms,
  `.primary()` otherwise; `.ghost()`/`.outline()`/`.toggled(bool)` as needed.
- Menus: `PopupMenuItem::separator()` draws the divider; `.checked()`/`.disabled()` for state.
- Markdown: render with `TextView::markdown(id, source)` plus
  `.markdown_extensions(MarkdownExtensions::default().raw_html(false))`, `.link(|_, _| None)`,
  `.image_source(|_| ImageSource::Custom(...))`, `.selectable(true)` (`detail_view::document`).
  Strip YAML frontmatter first, or it renders as an `<hr>` plus Setext heading.
- Icons: `gpui_component::IconName` only exposes the default subset (gpui-kit-assets
  `default-icons.txt`). E.g. `Tags`/`ListFilter` exist in the full asset catalog but are NOT
  variants of `gpui_component::IconName` — it fails to compile. Pick from the default list.
- Background work: `cx.background_executor().spawn(...)` for IO, then
  `cx.spawn(async move |view, cx| view.update(cx, ...))` to apply. A dropped gpui `Task` is
  cancelled — keep it in view state (`set_loading(task)`) or `.detach()` it.
- Async results must be generation-guarded: check the panel is still open / the selection still
  matches before applying (`WorkflowsViewState::finish_loading` / `finish_document_load`).
- Windows paths: `fs::canonicalize` returns verbatim `\\?\C:\...`; simplify with `dunce::simplified`
  before spawning `explorer.exe` or writing to the clipboard (`detail_view::plain_path`).
- `Context<T>` derefs to `App`, so `&mut Context<WorkspaceView>` satisfies `&App` parameters
  (e.g. `open_task_directory(path, cx)`).
- `uniform_list` scrolling: `UniformListScrollHandle::scroll_to_item_strict(ix, strategy)` with
  `ScrollStrategy::Top`/`Nearest`; call it after filter changes, not inside the list builder.
