//! The root view of a window: a `WindowRoot` wraps the window's `Workbench` projects. Fork-only (port/notes.md
//! "Multi-project windows"), after Zed's `MultiWorkspace` (zed crates/workspace/src/multi_workspace.rs).
use std::cell::Cell;
use std::rc::Rc;

use anyhow::{Context as _, Result};
use gpui::{AnyWindowHandle, App, AppContext, Context, Entity, EntityId, FocusHandle, IntoElement, Render, Subscription, Window, WindowHandle, WindowId};

use crate::workbench::Workbench;

/// The id of the project a window draws, shared by the window's root and each of its projects (Zed's
/// `active_workspace_id`); `None` until the first project is made.
pub(crate) type ActiveProject = Rc<Cell<Option<EntityId>>>;

/// A workbench's place among the projects of its window.
#[derive(Default)]
pub(crate) struct ProjectSlot {
    /// The window's active project and this workbench's id; `None` without a root (tests), which counts as active.
    active: Option<(ActiveProject, EntityId)>,
    /// What had the focus when another project took the window, given back when this one returns.
    pub(crate) last_focus: Option<FocusHandle>,
    /// The webview panel the extension host focused while this project was in the background, focused once it is back.
    pub(crate) pending_webview_focus: Option<String>,
    /// Whether `Workbench::hide_native_views` hid this project's native views, until `show_native_views`.
    pub(crate) native_views_hidden: bool,
}

impl ProjectSlot {
    /// Joins the window whose active project `active` names, as the workbench `id`.
    pub(crate) fn attach(&mut self, active: ActiveProject, id: EntityId) {
        self.active = Some((active, id));
    }

    /// Whether the window draws this workbench.
    pub(crate) fn is_active(&self) -> bool {
        self.active.as_ref().is_none_or(|(active, id)| active.get() == Some(*id))
    }
}

/// The root view of a workbench window: it draws its active project and holds the rest, which keep running and
/// never render.
pub(crate) struct WindowRoot {
    projects: Vec<Entity<Workbench>>,
    active: usize,
    active_id: ActiveProject,
    _appearance: Option<Subscription>,
}

impl WindowRoot {
    /// A window root over its first project, without the window-level hooks (tests).
    #[cfg(test)]
    pub(crate) fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        Self::with_active(workbench, ActiveProject::default(), None, cx)
    }

    /// A window root over its first project, made with `active` (`PreparedProject::build`); with the window, the
    /// window-level hooks every project shares.
    pub(crate) fn with_active(workbench: Entity<Workbench>, active: ActiveProject, window: Option<&mut Window>, cx: &mut Context<Self>) -> Self {
        active.set(Some(workbench.entity_id()));
        let mut root = Self { projects: Vec::new(), active: 0, active_id: active, _appearance: None };
        root.attach(workbench, cx);
        // One observer for the window: every project follows the OS appearance (themes.rs).
        root._appearance = window.map(|window| {
            cx.observe_window_appearance(window, |root, _, cx| {
                for project in root.projects.clone() {
                    project.update(cx, |workbench, cx| workbench.host_color_scheme_changed(cx));
                }
            })
        });
        root
    }

    fn attach(&mut self, workbench: Entity<Workbench>, cx: &mut Context<Self>) -> usize {
        let (active, id) = (self.active_id.clone(), workbench.entity_id());
        workbench.update(cx, |workbench, _| workbench.project.attach(active, id));
        self.projects.push(workbench);
        self.projects.len() - 1
    }

    /// The window's shared active project id, for a project made into it (`PreparedProject::build`).
    pub(crate) fn active_id(&self) -> ActiveProject {
        self.active_id.clone()
    }

    /// Adds a project in the background and gives its index.
    pub(crate) fn add_project(&mut self, workbench: Entity<Workbench>, cx: &mut Context<Self>) -> usize {
        self.attach(workbench, cx)
    }

    /// The project the window draws.
    pub(crate) fn active_project(&self) -> &Entity<Workbench> {
        &self.projects[self.active]
    }

    /// The index of the project the window draws.
    #[cfg_attr(not(test), expect(dead_code, reason = "the project picker (M4) is its first caller outside the tests"))]
    pub(crate) fn active_index(&self) -> usize {
        self.active
    }

    /// Every project of the window, the active one included.
    pub(crate) fn projects(&self) -> &[Entity<Workbench>] {
        &self.projects
    }

    /// Makes project `index` the one the window draws: the old one keeps its focus for later and hears that the
    /// window lost the focus, the new one takes its focus back, its title and its menus.
    pub(crate) fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index == self.active || index >= self.projects.len() {
            return;
        }
        let (old, new) = (self.projects[self.active].clone(), self.projects[index].clone());
        old.update(cx, |workbench, cx| workbench.project_deactivated(window, cx));
        self.active = index;
        self.active_id.set(Some(new.entity_id()));
        new.update(cx, |workbench, cx| workbench.project_activated(window, cx));
        cx.notify();
    }

    /// Makes `workbench` the project the window draws, when it is one of this window's.
    pub(crate) fn activate_project(&mut self, workbench: &Entity<Workbench>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.projects.iter().position(|project| project == workbench) {
            self.activate(index, window, cx);
        }
    }

    /// Activates the project `step` places after the active one, wrapping around (`rscode.project.next` and
    /// `rscode.project.previous`).
    pub(crate) fn activate_relative(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.projects.len() as isize;
        self.activate((self.active as isize + step).rem_euclid(count) as usize, window, cx);
    }
}

impl Render for WindowRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // Only the active project is an element: the others are in no frame, so their notifies draw nothing.
        self.active_project().clone()
    }
}

/// A window whose root is a `WindowRoot` or, in tests, a `Workbench`; the API of `WindowHandle<Workbench>` over the
/// window's active project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WorkbenchWindow {
    handle: AnyWindowHandle,
}

impl WorkbenchWindow {
    /// The window of `handle`, or `None` when its root is neither a `WindowRoot` nor a `Workbench`.
    pub(crate) fn from_any(handle: AnyWindowHandle) -> Option<Self> {
        (handle.downcast::<WindowRoot>().is_some() || handle.downcast::<Workbench>().is_some()).then_some(Self { handle })
    }

    /// The window's id.
    pub(crate) fn window_id(&self) -> WindowId {
        self.handle.window_id()
    }

    /// The window's active workbench.
    pub(crate) fn entity<C: AppContext>(&self, cx: &C) -> Result<Entity<Workbench>> {
        match self.handle.downcast::<WindowRoot>() {
            Some(root) => root.read_with(cx, |root, _| root.active_project().clone()),
            None => self.handle.downcast::<Workbench>().context("not a workbench window")?.entity(cx),
        }
    }

    /// Every workbench of the window, the active one included.
    pub(crate) fn projects<C: AppContext>(&self, cx: &C) -> Vec<Entity<Workbench>> {
        match self.handle.downcast::<WindowRoot>() {
            Some(root) => root.read_with(cx, |root, _| root.projects().to_vec()).unwrap_or_default(),
            None => self.entity(cx).into_iter().collect(),
        }
    }

    /// Updates the window's active workbench with the window.
    #[track_caller]
    pub(crate) fn update<C: AppContext, R>(&self, cx: &mut C, update: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) -> R) -> Result<R> {
        self.handle.update(cx, |_, window, cx| {
            let workbench = crate::workbench::auxiliary_windows::window_workbench(window, cx).context("the window has no workbench")?;
            Ok(workbench.update(cx, |workbench, cx| update(workbench, window, cx)))
        })?
    }

    /// Updates every workbench of the window with the window.
    pub(crate) fn update_projects(&self, cx: &mut App, mut update: impl FnMut(&mut Workbench, &mut Window, &mut Context<Workbench>)) {
        let projects = self.projects(cx);
        let _ = self.handle.update(cx, |_, window, cx| {
            for project in projects {
                project.update(cx, |workbench, cx| update(workbench, window, cx));
            }
        });
    }

    /// The window's active workbench; an error, never a panic, while the window is being updated.
    pub(crate) fn read<'a>(&self, cx: &'a App) -> Result<&'a Workbench> {
        match self.handle.downcast::<WindowRoot>() {
            Some(root) => Ok(root.read(cx)?.active_project().read(cx)),
            None => self.handle.downcast::<Workbench>().context("not a workbench window")?.read(cx),
        }
    }

    /// Reads the window's active workbench.
    #[cfg_attr(not(test), expect(dead_code, reason = "the tests are its callers until a window holds a second project"))]
    pub(crate) fn read_with<C: AppContext, R>(&self, cx: &C, read: impl FnOnce(&Workbench, &App) -> R) -> Result<R> {
        Ok(self.entity(cx)?.read_with(cx, read))
    }
}

impl From<WindowHandle<WindowRoot>> for WorkbenchWindow {
    fn from(window: WindowHandle<WindowRoot>) -> Self {
        Self { handle: window.into() }
    }
}

impl From<WorkbenchWindow> for AnyWindowHandle {
    fn from(window: WorkbenchWindow) -> Self {
        window.handle
    }
}

/// Every workbench window, in `cx.windows()` order.
pub(crate) fn workbench_windows(cx: &App) -> Vec<WorkbenchWindow> {
    cx.windows().into_iter().filter_map(WorkbenchWindow::from_any).collect()
}

/// The workbench of every project of every window.
#[cfg_attr(not(test), expect(dead_code, reason = "the tests are its callers until a window holds a second project"))]
pub(crate) fn all_projects(cx: &App) -> Vec<Entity<Workbench>> {
    workbench_windows(cx).into_iter().flat_map(|window| window.projects(cx)).collect()
}

/// Updates every project of every window with its window, as a broadcast to every window did before a window held
/// several projects.
pub(crate) fn update_every_project(cx: &mut App, mut update: impl FnMut(&mut Workbench, &mut Window, &mut Context<Workbench>)) {
    for window in workbench_windows(cx) {
        window.update_projects(cx, &mut update);
    }
}

/// `--add-project <folder>` (repeatable, for trying several projects by hand): opens each folder as a project of
/// `window` in the background.
pub(crate) fn add_projects(window: WorkbenchWindow, requests: Vec<crate::WindowRequest>, cx: &mut App) {
    let Some(root) = window.handle.downcast::<WindowRoot>() else { return };
    for request in requests {
        let added = crate::project_open::prepare_project(request, cx).and_then(|prepared| {
            let active = root.read(cx)?.active_id();
            // Built through the any-window handle: the root is not borrowed while the project is made.
            let workbench = window.handle.update(cx, |_, window, cx| prepared.build(active, window, cx))?;
            root.update(cx, |root, _, cx| root.add_project(workbench, cx))
        });
        if let Err(error) = added {
            eprintln!("[windows] adding a project: {error:#}");
        }
    }
}

#[cfg(test)]
impl From<WindowHandle<Workbench>> for WorkbenchWindow {
    fn from(window: WindowHandle<Workbench>) -> Self {
        Self { handle: window.into() }
    }
}

#[cfg(test)]
mod tests;
