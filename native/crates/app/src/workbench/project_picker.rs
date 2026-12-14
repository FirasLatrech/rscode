//! Fork-only (port/multi-workspace-plan.md M4): the project picker of a window with several projects, after Zed's
//! recent_projects picker. `rscode.project.showPicker` lists the window's open projects, the recently opened folders
//! that are not open, and Open Folder...; the title bar's project button runs it on macOS.

use std::path::PathBuf;

use gpui::{Context, Div, Entity, InteractiveElement, IntoElement, MouseButton, ParentElement, Rgba, StatefulInteractiveElement, Styled, Window, div, px};

use serde_json::json;

use super::Workbench;
use super::file_dialogs::Pick;
use super::hover::HoverOptions;
use super::workspace_actions::{Openable, split_recent_label};
use crate::commands::Outcome;
use crate::main_thread_quick_open::Owner;
use crate::quick_input::{Button, Entry, Event, Item, Kind, QuickInput, path_label};
use crate::recently_opened::{self, Kind as RecentKind};
use crate::workbench_root::{WindowRoot, WorkbenchWindow, add_projects};

/// The command that shows the picker.
pub(crate) const SHOW_PICKER: &str = "rscode.project.showPicker";

/// What accepting a picker row does.
#[derive(Clone, Debug, PartialEq)]
pub enum ProjectPick {
    /// Activates the window's project at this index.
    Open(usize),
    /// Adds the recently opened folder as a project of the window.
    Recent(PathBuf),
    /// Picks a folder with the folder dialog and adds it.
    OpenFolder,
}

/// The window's root, when the window holds its projects in one (not a bare workbench, as in most tests).
fn window_root(window: &Window) -> Option<Entity<WindowRoot>> {
    window.root::<WindowRoot>().flatten()
}

impl Workbench {
    pub(super) fn register_project_picker_commands(&mut self) {
        self.commands.register(SHOW_PICKER, |workbench, _, window, cx| {
            workbench.show_project_picker(window, cx);
            Outcome::done()
        });
    }

    /// The name the title bar's project button shows: the workspace's label.
    pub(super) fn project_name(&self) -> String {
        self.workspace().map(config::workspace::Workspace::label).unwrap_or_else(|| "Empty Window".into())
    }

    /// The macOS title bar's project button, after the traffic lights (12px from the edge in full screen, where they
    /// hide): the active project's name and a chevron, centered in a bar `height` high; a click shows the picker.
    pub(super) fn project_title_button(&self, height: f32, foreground: Rgba, window: &Window, cx: &mut Context<Self>) -> Div {
        let left = if crate::full_screen::is_full_screen(window) { 12. } else { 70. };
        let button = div()
            .id("project-picker-button")
            .debug_selector(|| "project-picker-button".into())
            .flex()
            .items_center()
            .h(px(22.))
            .pl(px(6.))
            .pr(px(2.))
            .rounded(px(4.))
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(foreground)
            .hover(|button| button.bg(self.color("toolbar.hoverBackground")))
            .child(div().max_w(px(200.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(self.project_name()))
            .child(self.icon("chevron-down", 16., 14., foreground))
            .child(self.action_hover("Switch Project", SHOW_PICKER, HoverOptions::instant()))
            // The bar drags the window on a press: the button keeps its own.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|workbench, _, window, cx| drop(workbench.execute_command(SHOW_PICKER, Vec::new(), window, cx))));
        div().absolute().top(px((height - 22.) / 2.)).left(px(left)).child(button.into_any_element())
    }

    /// The window's projects as (name, location, active), this workbench alone without a window root.
    fn open_projects(&self, window: &Window, cx: &Context<Self>) -> Vec<(String, Option<PathBuf>, bool)> {
        let (projects, active) = match window_root(window) {
            Some(root) => {
                let root = root.read(cx);
                (root.projects().to_vec(), root.active_index())
            }
            None => (vec![cx.entity()], 0),
        };
        let this = cx.entity_id();
        projects
            .iter()
            .enumerate()
            .map(|(index, project)| {
                // This workbench is the one being updated: it reads itself, not through its entity.
                let workbench = if project.entity_id() == this { self } else { project.read(cx) };
                (workbench.project_name(), workbench.workspace_location(), index == active)
            })
            .collect()
    }

    fn show_project_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_projects(window, cx);
        let recent = recently_opened::load(&mut self.shared_storage.lock().unwrap());
        let mut entries = vec![Entry::Separator(Some("Open Projects".into()))];
        let mut picks = Vec::new();
        // As Switch Window: the cursor starts on the project after the active one.
        let active = open.iter().position(|(.., active)| *active).unwrap_or(0);
        let next = (open.len() > 1).then(|| (active + 1) % open.len());
        for (index, (name, location, active)) in open.iter().enumerate() {
            let button = active.then(|| Button { codicon: Some("window-active".into()), tooltip: Some("Active Project".into()), always_visible: true, ..Button::default() });
            entries.push(Entry::Item(Item {
                handle: picks.len() as i64,
                label: name.clone(),
                description: location.as_deref().map(|location| path_label(location, None)),
                buttons: button.into_iter().collect(),
                ..Item::default()
            }));
            picks.push(ProjectPick::Open(index));
        }
        // Open Recent's folders, `file` ones only, without the ones open here.
        let recent_folders: Vec<_> = recent
            .workspaces
            .iter()
            .filter(|entry| recently_opened::kind(entry) == Some(RecentKind::Folder))
            .filter_map(|entry| recently_opened::path(entry).map(|path| (path, recently_opened::label(entry))))
            .filter(|(path, _)| !open.iter().any(|(_, location, _)| location.as_ref() == Some(path)))
            .collect();
        if !recent_folders.is_empty() {
            entries.push(Entry::Separator(Some("Recent Projects".into())));
        }
        for (path, label) in recent_folders {
            let (name, parent) = split_recent_label(&label);
            entries.push(Entry::Item(Item { handle: picks.len() as i64, label: name, description: Some(parent), ..Item::default() }));
            picks.push(ProjectPick::Recent(path));
        }
        entries.push(Entry::Separator(Some("Open Local Folders".into())));
        entries.push(Entry::Item(Item { handle: picks.len() as i64, label: "Open Folder...".into(), icon: Some("folder-opened".into()), ..Item::default() }));
        picks.push(ProjectPick::OpenFolder);
        let mut input = QuickInput::new(0, Kind::QuickPick);
        input.placeholder = Some("Search Projects...".into());
        input.match_on_description = true;
        input.set_items(entries);
        if let Some(next) = next {
            input.set_active_items(&[next as i64]);
        }
        let id = self.quick_inputs.add(input, Owner::ProjectPicker(picks));
        self.show_quick_input(id, window, cx);
        self.flush_quick_input_events(window, cx);
    }

    pub fn project_picker_event(&mut self, id: i64, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Owner::ProjectPicker(picks)) = self.quick_inputs.owner(id) else { return };
        match event {
            Event::Accept(_) => {
                let Some(input) = self.quick_inputs.get(id) else { return };
                let Some(pick) = input.selected_handles().first().and_then(|handle| picks.get(*handle as usize)).cloned() else { return };
                self.hide_quick_input_by_id(id, window, cx);
                self.accept_project_pick(pick, window, cx);
            }
            Event::Hide => self.quick_inputs.remove(id),
            _ => {}
        }
    }

    fn accept_project_pick(&mut self, pick: ProjectPick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            ProjectPick::Open(index) => _ = self.execute_command("rscode.project.switch", vec![json!(index)], window, cx),
            ProjectPick::Recent(folder) => self.add_project(folder, window, cx),
            ProjectPick::OpenFolder => {
                let picked = self.pick_to_open(Pick::Folder, cx);
                cx.spawn_in(window, async move |workbench, cx| {
                    let Ok(paths) = picked.await else { return };
                    let Some(folder) = paths.into_iter().next() else { return };
                    let _ = workbench.update_in(cx, |workbench, window, cx| workbench.add_project(folder, window, cx));
                })
                .detach();
            }
        }
    }

    /// Opens `folder` as a project of this window and activates it; a window without a root (tests) opens it as Open
    /// Folder does.
    fn add_project(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project_window) = WorkbenchWindow::from_any(window.window_handle()).filter(|_| window_root(window).is_some()) else {
            _ = self.open_window(vec![Openable::Workspace(folder)], None, false, window, cx);
            return;
        };
        // `add_projects` updates the window: after this update of it ends.
        cx.defer(move |cx| {
            let request = crate::WindowRequest { workspace: Some(config::workspace::Workspace::open(folder)), ..Default::default() };
            let before = project_window.projects(cx).len();
            add_projects(project_window, vec![request], cx);
            // `add_projects` logs a project it could not open.
            if project_window.projects(cx).len() == before {
                return;
            }
            let added = before;
            _ = project_window.update(cx, |workbench, window, cx| workbench.execute_command("rscode.project.switch", vec![json!(added)], window, cx));
        });
    }
}

#[cfg(test)]
mod tests;
