use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use config::registry::Registry;
use config::service::Settings;
use exthost::scan::scan_extension;
use gpui::{AppContext, Entity, TestAppContext, VisualTestContext, WindowHandle, WindowOptions};

use crate::commands::Outcome;
use crate::host_sync::HostSync;
use crate::languages::Languages;
use crate::theme::load_theme;
use crate::workbench::Workbench;
use crate::workbench::part_view::CachedPart;
use crate::workbench_root::WindowRoot;

/// Which project ran a test command, by its index in the window.
type Runs = Rc<RefCell<Vec<usize>>>;

/// A workbench whose user keybindings bind ctrl+alt+shift+k to `port.key`, and that logs its runs of `port.key` and
/// `port.menu` as `index`.
fn project(index: usize, dir: &Path, runs: &Runs, settings_json: &str, cx: &mut gpui::Context<Workbench>) -> Workbench {
    let app_root = Path::new(env!("VSCODE_SRC")).to_path_buf();
    let themes = scan_extension(&app_root.join("extensions/theme-defaults"), true).unwrap();
    let theme = load_theme(&[themes], "Dark Modern").unwrap();
    let user = dir.join(format!("User{index}"));
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("keybindings.json"), r#"[{ "key": "ctrl+alt+shift+k", "command": "port.key" }]"#).unwrap();
    std::fs::write(user.join("settings.json"), settings_json).unwrap();
    let settings = Arc::new(Mutex::new(Settings::load(Registry::with_extensions(&[]), user.clone(), None)));
    let mut workbench = Workbench::new(theme, app_root, None, Languages::new(&[]), settings, HostSync::new(std::sync::mpsc::channel().0), cx);
    workbench.skip_dialogs = true;
    workbench.load_keybindings(crate::keybindings::default_keybindings(&[]), user.join("keybindings.json"));
    for id in ["port.key", "port.menu"] {
        let runs = runs.clone();
        workbench.commands.register(id, move |_, _, _, _| {
            runs.borrow_mut().push(index);
            Outcome::done()
        });
    }
    workbench
}

/// A window root over two projects, the first one active.
fn two_projects<'a>(name: &str, cx: &'a mut TestAppContext) -> (WindowHandle<WindowRoot>, [Entity<Workbench>; 2], Runs, PathBuf, &'a mut VisualTestContext) {
    two_projects_with(name, "{}", cx)
}

/// `two_projects` whose user settings are `settings_json`.
fn two_projects_with<'a>(name: &str, settings_json: &str, cx: &'a mut TestAppContext) -> (WindowHandle<WindowRoot>, [Entity<Workbench>; 2], Runs, PathBuf, &'a mut VisualTestContext) {
    let dir = std::env::temp_dir().join(format!("code-gpui-project-switch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let runs = Runs::default();
    let (window, projects) = cx.update(|cx| {
        let first = cx.new(|cx| project(0, &dir, &runs, settings_json, cx));
        let second = cx.new(|cx| project(1, &dir, &runs, settings_json, cx));
        let window = cx
            .open_window(WindowOptions::default(), |_, cx| {
                cx.new(|cx| {
                    let mut root = WindowRoot::new(first.clone(), cx);
                    root.add_project(second.clone(), cx);
                    root
                })
            })
            .unwrap();
        (window, [first, second])
    });
    let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
    cx.run_until_parked();
    (window, projects, runs, dir, cx)
}

fn activate(window: WindowHandle<WindowRoot>, index: usize, cx: &mut VisualTestContext) {
    window.update(cx, |root, window, cx| root.activate(index, window, cx)).unwrap();
    cx.run_until_parked();
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| drop(window.draw(cx)));
}

fn status_bar_renders(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<usize> {
    workbench.read_with(cx, |workbench, cx| workbench.part_view_entity(CachedPart::StatusBar).map(|view| view.read(cx).renders))
}

/// A project in the background draws nothing: its notifies leave the window's frames alone, before it was ever shown
/// and after it was.
#[gpui::test]
fn background_project_does_not_render(cx: &mut TestAppContext) {
    let (window, [first, second], _, dir, cx) = two_projects("render", cx);
    assert!(status_bar_renders(&first, cx).is_some(), "the active project draws");
    for _ in 0..3 {
        second.update(cx, |_, cx| cx.notify());
        draw(cx);
    }
    assert_eq!(status_bar_renders(&second, cx), None, "a project never shown never renders");
    activate(window, 1, cx);
    draw(cx);
    assert!(status_bar_renders(&second, cx).is_some(), "the activated project draws");
    activate(window, 0, cx);
    draw(cx);
    let (first_renders, second_renders) = (status_bar_renders(&first, cx), status_bar_renders(&second, cx));
    for _ in 0..3 {
        second.update(cx, |_, cx| cx.notify());
        draw(cx);
    }
    assert_eq!(status_bar_renders(&second, cx), second_renders, "the background project's notifies draw none of its parts");
    assert_eq!(status_bar_renders(&first, cx), first_renders, "nor the active project's");
    let _ = std::fs::remove_dir_all(dir);
}

/// A key reaches the keybindings of the window's active project only, before and after a switch.
#[gpui::test]
fn keys_reach_only_active_project(cx: &mut TestAppContext) {
    let (window, [first, second], runs, dir, cx) = two_projects("keys", cx);
    cx.simulate_keystrokes("ctrl-alt-shift-k");
    cx.run_until_parked();
    assert_eq!(*runs.borrow(), [0]);
    activate(window, 1, cx);
    cx.simulate_keystrokes("ctrl-alt-shift-k");
    cx.run_until_parked();
    assert_eq!(*runs.borrow(), [0, 1]);
    assert!(!first.read_with(cx, |workbench, _| workbench.is_active_project()));
    assert!(second.read_with(cx, |workbench, _| workbench.is_active_project()));
    let _ = std::fs::remove_dir_all(dir);
}

/// A click in the application menu runs its command in the window's active project.
#[gpui::test]
fn menu_actions_reach_active_project(cx: &mut TestAppContext) {
    let (window, _, runs, dir, cx) = two_projects("menu", cx);
    cx.update(|_, cx| crate::workbench::menubar::install(cx));
    cx.dispatch_action(crate::workbench::menubar::RunMenuCommand { id: "port.menu".into() });
    cx.run_until_parked();
    assert_eq!(*runs.borrow(), [0]);
    activate(window, 1, cx);
    cx.dispatch_action(crate::workbench::menubar::RunMenuCommand { id: "port.menu".into() });
    cx.run_until_parked();
    assert_eq!(*runs.borrow(), [0, 1]);
    let _ = std::fs::remove_dir_all(dir);
}

/// `rscode.project.next` and `rscode.project.previous` cycle through the window's projects, `rscode.project.switch`
/// goes to the one its argument names.
#[gpui::test]
fn switch_command_activates_next_project(cx: &mut TestAppContext) {
    let (window, [first, second], _, dir, cx) = two_projects("switch", cx);
    let run = |id: &'static str, args: Vec<serde_json::Value>, cx: &mut VisualTestContext| {
        let active = window.read_with(cx, |root, _| root.active_project().clone()).unwrap();
        active.update_in(cx, |workbench, window, cx| drop(workbench.execute_command(id, args, window, cx)));
        cx.run_until_parked();
        window.read_with(cx, |root, _| root.active_index()).unwrap()
    };
    assert_eq!(run("rscode.project.next", vec![], cx), 1);
    assert!(second.read_with(cx, |workbench, _| workbench.is_active_project()) && !first.read_with(cx, |workbench, _| workbench.is_active_project()));
    assert_eq!(run("rscode.project.next", vec![], cx), 0, "next wraps around");
    assert_eq!(run("rscode.project.previous", vec![], cx), 1, "previous wraps around");
    assert_eq!(run("rscode.project.switch", vec![serde_json::json!(0)], cx), 0);
    assert_eq!(run("rscode.project.switch", vec![], cx), 1, "without an index it goes to the next one");
    let _ = std::fs::remove_dir_all(dir);
}

/// Runs the extension host's call `proxy.method(args)` in `workbench`, dropping a later answer.
fn host_request(workbench: &Entity<Workbench>, proxy: &'static str, method: &str, args: Vec<serde_json::Value>, cx: &mut VisualTestContext) {
    let request = exthost::session::ForwardedRequest { req: 1, proxy, method: method.into(), args };
    drop(workbench.update_in(cx, |workbench, window, cx| workbench.handle_host_request(request, window, cx)));
    cx.run_until_parked();
}

/// `$createWebviewPanel` of a panel `handle` that takes the focus.
fn create_webview_panel(workbench: &Entity<Workbench>, handle: &str, cx: &mut VisualTestContext) {
    let init = serde_json::json!({ "title": "Preview", "panelOptions": {}, "webviewOptions": {} });
    let args = vec![serde_json::json!({ "id": "ext" }), serde_json::json!(handle), serde_json::json!("preview"), init, serde_json::json!({ "viewColumn": 0 })];
    host_request(workbench, "MainThreadWebviewPanels", "$createWebviewPanel", args, cx);
}

fn focus_editor(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> gpui::FocusHandle {
    workbench.update_in(cx, |workbench, window, cx| {
        window.focus(&workbench.editor_focus, cx);
        workbench.editor_focus.clone()
    })
}

fn focused(cx: &mut VisualTestContext) -> Option<gpui::FocusHandle> {
    cx.update(|window, cx| window.focused(cx))
}

/// A switch hides the native views of the project it leaves, which shows them again once it is back.
#[gpui::test]
fn switch_hides_webviews_of_background_project(cx: &mut TestAppContext) {
    let (window, [first, second], _, dir, cx) = two_projects("webviews", cx);
    create_webview_panel(&first, "h1", cx);
    let hidden = |workbench: &Entity<Workbench>, cx: &mut VisualTestContext| workbench.read_with(cx, |workbench, _| workbench.project.native_views_hidden);
    activate(window, 1, cx);
    assert!(hidden(&first, cx), "the project left hides its native views");
    assert!(!hidden(&second, cx));
    activate(window, 0, cx);
    assert!(!hidden(&first, cx), "the project back shows them");
    assert!(hidden(&second, cx));
    let _ = std::fs::remove_dir_all(dir);
}

/// A panel the extension host of a project in the background makes gets no webview until its project draws, and
/// takes the focus it asked for once the project is back.
#[gpui::test]
fn background_webview_created_hidden(cx: &mut TestAppContext) {
    let (window, [first, _], _, dir, cx) = two_projects("webview-created", cx);
    activate(window, 1, cx);
    create_webview_panel(&first, "h1", cx);
    first.update_in(cx, |workbench, window, cx| workbench.update_webview_panels(window, cx));
    let (panels, pending) = first.read_with(cx, |workbench, _| (workbench.webview_panels.panels.len(), workbench.project.pending_webview_focus.clone()));
    assert_eq!(panels, 1, "the panel is made");
    assert_eq!(pending.as_deref(), Some("h1"), "its focus waits for the project");
    activate(window, 0, cx);
    assert_eq!(first.read_with(cx, |workbench, _| workbench.project.pending_webview_focus.clone()), None);
    let _ = std::fs::remove_dir_all(dir);
}

/// A terminal's cursor blinks only while its project is the window's; the terminal itself goes on.
#[gpui::test]
fn switch_stops_terminal_blink(cx: &mut TestAppContext) {
    let (window, [first, _], _, dir, cx) = two_projects("blink", cx);
    first.update_in(cx, |workbench, window, cx| drop(workbench.execute_command("workbench.action.terminal.new", Vec::new(), window, cx)));
    cx.run_until_parked();
    assert!(first.read_with(cx, |workbench, _| workbench.cursor_blink_runs()));
    activate(window, 1, cx);
    assert!(!first.read_with(cx, |workbench, _| workbench.cursor_blink_runs()), "the background project's blink stops");
    assert_eq!(first.read_with(cx, |workbench, _| workbench.terminal_view.instances.len()), 1, "its terminal stays");
    activate(window, 0, cx);
    assert!(first.read_with(cx, |workbench, _| workbench.cursor_blink_runs()), "the blink starts again with the project");
    let _ = std::fs::remove_dir_all(dir);
}

/// A host call into a project in the background leaves the window's focus with the active project.
#[gpui::test]
fn background_host_request_keeps_focus(cx: &mut TestAppContext) {
    let (window, [first, second], _, dir, cx) = two_projects("host-focus", cx);
    activate(window, 1, cx);
    let focus = focus_editor(&second, cx);
    create_webview_panel(&first, "h1", cx);
    assert_eq!(focused(cx), Some(focus), "the active project keeps the focus");
    assert_eq!(window.read_with(cx, |root, _| root.active_index()).unwrap(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

/// A modal message box the extension host of a project in the background asks for brings that project to the front.
#[gpui::test]
fn background_modal_brings_project_to_front(cx: &mut TestAppContext) {
    let (window, [first, _], _, dir, cx) = two_projects("modal", cx);
    activate(window, 1, cx);
    let args = vec![serde_json::json!(1), serde_json::json!("Continue?"), serde_json::json!({ "modal": true }), serde_json::json!([])];
    host_request(&first, "MainThreadMessageService", "$showMessage", args, cx);
    assert_eq!(window.read_with(cx, |root, _| root.active_index()).unwrap(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// `files.autoSave: onWindowChange` saves the dirty files of the project the window leaves, as a window blur does.
#[gpui::test]
fn auto_save_runs_on_switch(cx: &mut TestAppContext) {
    let (window, [first, _], _, dir, cx) = two_projects_with("auto-save", r#"{ "files.autoSave": "onWindowChange" }"#, cx);
    let file = dir.join("a.txt");
    std::fs::write(&file, "a").unwrap();
    first.update_in(cx, |workbench, window, cx| workbench.open_file(file.clone(), true, window, cx));
    cx.run_until_parked();
    first.update_in(cx, |workbench, window, cx| drop(workbench.execute_command("type", vec![serde_json::json!({ "text": "x" })], window, cx)));
    cx.run_until_parked();
    let dirty = |cx: &mut VisualTestContext| first.read_with(cx, |workbench, _| workbench.editors.model("file", &file).unwrap().is_dirty());
    assert!(dirty(cx));
    activate(window, 1, cx);
    assert!(!dirty(cx), "leaving the project saved it");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "xa");
    let _ = std::fs::remove_dir_all(dir);
}
