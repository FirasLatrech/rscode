//! A workbench as one project of a window that holds several (workbench_root.rs): whether the window draws it, what
//! it does when it leaves the window or takes it back, and the commands that switch projects. Fork-only (port/notes.md
//! "Multi-project windows"), after Zed's `MultiWorkspace::activate` (zed crates/workspace/src/multi_workspace.rs).
use gpui::{Context, FocusHandle, Window};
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
    /// window lost the focus, dirty files auto save as on a window change, the native views hide and the timers that
    /// draw the cursors stop. The extension host, the PTYs and their output go on.
    pub(crate) fn project_deactivated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project.last_focus = window.focused(cx);
        if window.is_window_active() {
            self.host.send("ExtHostWindow", "$onDidChangeWindowFocus", vec![json!(false)]);
        }
        // editorAutoSave.ts runs `onWindowChange` as the window blurs; leaving the project is this project's blur.
        self.window_lost_focus_auto_save(cx);
        self.reset_keybinding_hold_mode(cx);
        self.hide_context_menu(window, cx);
        self.hide_native_views();
        // Dropping the interval's task stops it; the next frame of this project starts it again.
        *self.cursor_blink.borrow_mut() = Default::default();
        self.stop_cursor_blink();
        window.blur(cx);
    }

    /// Hides every native view of this project that GPUI does not hide by itself: the webviews placed over GPUI's
    /// view (every webview on Linux and Windows; on macOS the insets, the notebook back layer, the welcome media and
    /// the extension readme), as a frame that does not paint a webview panel's element hides it on macOS.
    pub(crate) fn hide_native_views(&mut self) {
        self.hide_webview_panels();
        self.hide_editor_insets();
        self.hide_notebook_webviews();
        self.hide_welcome_media();
        self.hide_extension_editor_webviews();
        self.project.native_views_hidden = true;
    }

    /// This project's native views show again: the next frame makes, places and shows them (the paint callbacks of
    /// `webview::place` and `ClipView::place`, GPUI for an element's view).
    pub(crate) fn show_native_views(&mut self, cx: &mut Context<Self>) {
        self.project.native_views_hidden = false;
        cx.notify();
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
        self.show_native_views(cx);
        self.start_cursor_blink(cx);
        if let Some(handle) = self.project.pending_webview_focus.take() {
            self.focus_webview_panel(&handle, window, cx);
        }
    }

    /// What a call into this project in the background must not change: the window's focus, which is the active
    /// project's. `None` for the active project.
    pub(crate) fn begin_background_call(&self, window: &Window, cx: &gpui::App) -> Option<BackgroundCall> {
        (!self.is_active_project()).then(|| BackgroundCall { focused: window.focused(cx), modals: crate::dialog::modal_requests(), dialogs: self.dialogs.len(), quick_input: self.quick_inputs.current().is_some() })
    }

    /// After a call into this project in the background (a host request, the startup of a project added to the
    /// window): the window's focus goes back to the active project, and what the call focused waits for this project
    /// to come back. A modal the call opened (a message box, a dialog, a quick input) brings this project to the front.
    pub(crate) fn end_background_call(&mut self, call: Option<BackgroundCall>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(call) = call else { return };
        self.give_focus_back(call.focused, window, cx);
        let opened_modal = crate::dialog::modal_requests() != call.modals || self.dialogs.len() > call.dialogs || (!call.quick_input && self.quick_inputs.current().is_some());
        if opened_modal {
            self.bring_project_to_front(window, cx);
        }
    }

    /// The window's focus moved while this project was in the background: it goes back to `before`, and the handle
    /// it moved to is this project's focus for when it comes back.
    pub(crate) fn give_focus_back(&mut self, before: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        let after = window.focused(cx);
        if after == before {
            return;
        }
        if after.is_some() {
            self.project.last_focus = after;
        }
        match &before {
            Some(focus) => window.focus(focus, cx),
            None => window.blur(cx),
        }
    }

    /// Makes this project the window's, after the current update: a modal of a project in the background shows with
    /// its project, never over another one.
    pub(crate) fn bring_project_to_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_active_project() {
            return;
        }
        let Some(Some(root)) = window.root::<WindowRoot>() else { return };
        let workbench = cx.entity();
        window.defer(cx, move |window, cx| root.update(cx, |root, cx| root.activate_project(&workbench, window, cx)));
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

/// The state `begin_background_call` keeps for `end_background_call`.
pub(crate) struct BackgroundCall {
    focused: Option<FocusHandle>,
    modals: u64,
    dialogs: usize,
    quick_input: bool,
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
