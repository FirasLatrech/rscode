//! The root view of a window: a `WindowRoot` wraps the window's `Workbench` projects. Fork-only (port/notes.md
//! "Multi-project windows"), after Zed's `MultiWorkspace` (zed crates/workspace/src/multi_workspace.rs).
use anyhow::{Context as _, Result};
use gpui::{AnyWindowHandle, App, AppContext, Context, Entity, IntoElement, Render, Window, WindowHandle, WindowId};

use crate::workbench::Workbench;

/// The root view of a workbench window: it draws its active project and holds the rest.
pub(crate) struct WindowRoot {
    projects: Vec<Entity<Workbench>>,
    active: usize,
}

impl WindowRoot {
    /// A window root over its first project.
    pub(crate) fn new(workbench: Entity<Workbench>) -> Self {
        Self { projects: vec![workbench], active: 0 }
    }

    /// The project the window draws.
    pub(crate) fn active_project(&self) -> &Entity<Workbench> {
        &self.projects[self.active]
    }

    /// Every project of the window, the active one included.
    #[cfg_attr(not(test), expect(dead_code, reason = "the tests are its callers until a window holds a second project"))]
    pub(crate) fn projects(&self) -> &[Entity<Workbench>] {
        &self.projects
    }
}

impl Render for WindowRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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

    /// Updates the window's active workbench with the window.
    #[track_caller]
    pub(crate) fn update<C: AppContext, R>(&self, cx: &mut C, update: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) -> R) -> Result<R> {
        self.handle.update(cx, |_, window, cx| {
            let workbench = crate::workbench::auxiliary_windows::window_workbench(window, cx).context("the window has no workbench")?;
            Ok(workbench.update(cx, |workbench, cx| update(workbench, window, cx)))
        })?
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
    workbench_windows(cx)
        .into_iter()
        .flat_map(|window| match window.handle.downcast::<WindowRoot>() {
            Some(root) => root.read_with(cx, |root, _| root.projects().to_vec()).unwrap_or_default(),
            None => window.entity(cx).into_iter().collect(),
        })
        .collect()
}

#[cfg(test)]
impl From<WindowHandle<Workbench>> for WorkbenchWindow {
    fn from(window: WindowHandle<Workbench>) -> Self {
        Self { handle: window.into() }
    }
}

#[cfg(test)]
mod tests;
