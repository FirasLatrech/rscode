//! A workbench as one project of a window that holds several (workbench_root.rs): whether the window draws it, what
//! it does when it leaves the window or takes it back, and the commands that switch projects. Fork-only (port/notes.md
//! "Multi-project windows"), after Zed's `MultiWorkspace::activate` (zed crates/workspace/src/multi_workspace.rs).
use gpui::{Context, Window};
use serde_json::{Value, json};

use super::Workbench;
use crate::commands::Outcome;
use crate::workbench_root::WindowRoot;

impl Workbench {
    /// Whether the window draws this workbench; a workbench without a window root (tests) is active.
    pub(crate) fn is_active_project(&self) -> bool {
        self.project.is_active()
    }

    /// Another project takes the window: what has the focus is kept for later, the extension host hears that the
    /// window lost the focus, and the timers that draw the cursors stop.
    pub(crate) fn project_deactivated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project.last_focus = window.focused(cx);
        if window.is_window_active() {
            self.host.send("ExtHostWindow", "$onDidChangeWindowFocus", vec![json!(false)]);
        }
        self.reset_keybinding_hold_mode(cx);
        self.hide_context_menu(window, cx);
        // Dropping the interval's task stops it; the next frame of this project starts it again.
        *self.cursor_blink.borrow_mut() = Default::default();
        window.blur(cx);
    }

    /// This project takes the window back: its focus, the window's title and edited dot, and its menus.
    pub(crate) fn project_activated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.project.last_focus.take() {
            Some(focus) => window.focus(&focus, cx),
            None if self.editors.active().is_some() => window.focus(&self.editor_focus, cx),
            None => {}
        }
        // The window shows the other project's title: the next frame sets this one's (`sync_window_title`).
        self.lifecycle.title.clear();
        self.lifecycle.represented_filename = Some(Default::default());
        self.installed_menubar = None;
        self.update_menubar(window, cx);
        if window.is_window_active() {
            self.host.send("ExtHostWindow", "$onDidChangeWindowFocus", vec![json!(true)]);
            self.window_activated(None, cx);
        }
        cx.notify();
    }

    /// `rscode.project.next`, `rscode.project.previous` and `rscode.project.switch` (its argument the index of the
    /// project, else the next one).
    pub(super) fn register_project_commands(&mut self) {
        self.commands.register("rscode.project.next", |_, _, window, cx| switch_project(Switch::By(1), window, cx));
        self.commands.register("rscode.project.previous", |_, _, window, cx| switch_project(Switch::By(-1), window, cx));
        self.commands.register("rscode.project.switch", |_, args, window, cx| {
            let to = match args.first().and_then(Value::as_u64) {
                Some(index) => Switch::To(index as usize),
                None => Switch::By(1),
            };
            switch_project(to, window, cx)
        });
    }
}

enum Switch {
    By(isize),
    To(usize),
}

/// Switches the window's project once this command's update of the active workbench is over: the switch updates
/// that workbench too.
fn switch_project(to: Switch, window: &mut Window, cx: &mut Context<Workbench>) -> Outcome {
    let Some(Some(root)) = window.root::<WindowRoot>() else { return Outcome::done() };
    window.defer(cx, move |window, cx| {
        root.update(cx, |root, cx| match to {
            Switch::By(step) => root.activate_relative(step, window, cx),
            Switch::To(index) => root.activate(index, window, cx),
        })
    });
    Outcome::done()
}

#[cfg(test)]
mod tests;
