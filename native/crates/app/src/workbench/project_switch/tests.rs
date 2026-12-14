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
fn project(index: usize, dir: &Path, runs: &Runs, cx: &mut gpui::Context<Workbench>) -> Workbench {
    let app_root = Path::new(env!("VSCODE_SRC")).to_path_buf();
    let themes = scan_extension(&app_root.join("extensions/theme-defaults"), true).unwrap();
    let theme = load_theme(&[themes], "Dark Modern").unwrap();
    let user = dir.join(format!("User{index}"));
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("keybindings.json"), r#"[{ "key": "ctrl+alt+shift+k", "command": "port.key" }]"#).unwrap();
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
    let dir = std::env::temp_dir().join(format!("code-gpui-project-switch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let runs = Runs::default();
    let (window, projects) = cx.update(|cx| {
        let first = cx.new(|cx| project(0, &dir, &runs, cx));
        let second = cx.new(|cx| project(1, &dir, &runs, cx));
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
