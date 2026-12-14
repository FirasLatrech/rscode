use std::path::{Path, PathBuf};

use config::workspace::Workspace;
use exthost::scan::scan_extension;
use gpui::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};

use super::SHOW_PICKER;
use crate::host_sync::HostSync;
use crate::languages::Languages;
use crate::recently_opened::{self, Kind as RecentKind};
use crate::theme::load_theme;
use crate::workbench::Workbench;
use crate::workbench_root::WindowRoot;

/// A fresh folder per test and name, so parallel tests do not share one.
fn folder(test: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rscode-project-picker-{test}-{}", std::process::id())).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_workbench(folder: Option<&Path>, cx: &mut gpui::Context<Workbench>) -> Workbench {
    let app_root = Path::new(env!("VSCODE_SRC")).to_path_buf();
    let theme = load_theme(&[scan_extension(&app_root.join("extensions/theme-defaults"), true).unwrap()], "Dark Modern").unwrap();
    let workspace = folder.map(|folder| Workspace::open(folder.to_path_buf()));
    Workbench::new(theme, app_root, workspace, Languages::new(&[]), crate::default_settings(), HostSync::new(std::sync::mpsc::channel().0), cx)
}

/// A window root over a project of each folder, the first one active.
fn root_window(folders: &[PathBuf], cx: &mut TestAppContext) -> (AnyWindowHandle, Vec<Entity<Workbench>>) {
    cx.update(|cx| {
        let projects: Vec<_> = folders.iter().map(|folder| cx.new(|cx| new_workbench(Some(folder), cx))).collect();
        let root = projects.clone();
        let window = cx
            .open_window(WindowOptions::default(), |_, cx| {
                cx.new(|cx| {
                    let mut window_root = WindowRoot::new(root[0].clone(), cx);
                    for project in &root[1..] {
                        window_root.add_project(project.clone(), cx);
                    }
                    window_root
                })
            })
            .unwrap();
        (window.into(), projects)
    })
}

fn show_picker(window: AnyWindowHandle, workbench: &Entity<Workbench>, cx: &mut TestAppContext) {
    window.update(cx, |_, window, cx| workbench.update(cx, |workbench, cx| _ = workbench.execute_command(SHOW_PICKER, vec![], window, cx))).unwrap();
    cx.run_until_parked();
}

/// The picker's rows: the separator above each, its label and description.
fn rows(workbench: &Entity<Workbench>, cx: &mut TestAppContext) -> Vec<(Option<String>, String, Option<String>)> {
    workbench.read_with(cx, |workbench, _| {
        let input = workbench.quick_inputs.current().expect("the project picker");
        input.order.iter().map(|row| &input.rows[*row]).map(|row| (row.separator.clone(), row.item.label.clone(), row.item.description.clone())).collect()
    })
}

/// The window's projects first, the active one marked and the next one under the cursor, then the recently opened
/// folders that are not open here (no files), then Open Folder...
#[gpui::test]
fn picker_lists_open_and_recent(cx: &mut TestAppContext) {
    let (alpha, beta, gamma) = (folder("list", "alpha"), folder("list", "beta"), folder("list", "gamma"));
    let (window, projects) = root_window(&[alpha.clone(), beta.clone()], cx);
    projects[0].update(cx, |workbench, _| {
        let entries = vec![
            recently_opened::entry(RecentKind::Folder, &gamma, None),
            recently_opened::entry(RecentKind::Folder, &alpha, None),
            recently_opened::entry(RecentKind::File, &gamma.join("notes.txt"), None),
        ];
        recently_opened::add(&mut workbench.shared_storage.lock().unwrap(), entries);
    });
    show_picker(window, &projects[0], cx);
    let label = |path: &Path| crate::quick_input::path_label(path, None);
    let parent = |path: &Path| crate::quick_input::path_label(path.parent().unwrap(), None);
    assert_eq!(rows(&projects[0], cx), [
        (Some("Open Projects".into()), "alpha".into(), Some(label(&alpha))),
        (None, "beta".into(), Some(label(&beta))),
        (Some("Recent Projects".into()), "gamma".into(), Some(parent(&gamma))),
        (Some("Open Local Folders".into()), "Open Folder...".into(), None),
    ]);
    let (placeholder, active, buttons) = projects[0].read_with(cx, |workbench, _| {
        let input = workbench.quick_inputs.current().unwrap();
        let buttons: Vec<usize> = input.order.iter().map(|row| input.rows[*row].item.buttons.len()).collect();
        (input.placeholder.clone(), input.active_handles(), buttons)
    });
    assert_eq!(placeholder.as_deref(), Some("Search Projects..."));
    assert_eq!(active, [1], "the project after the active one");
    assert_eq!(buttons, [1, 0, 0, 0], "only the active project is marked");
    std::fs::remove_dir_all(alpha.parent().unwrap()).unwrap();
}

/// Accepting another open project activates it in the window root and hides the picker.
#[gpui::test]
fn picker_accept_switches(cx: &mut TestAppContext) {
    let (alpha, beta) = (folder("accept", "alpha"), folder("accept", "beta"));
    let (window, projects) = root_window(&[alpha.clone(), beta], cx);
    show_picker(window, &projects[0], cx);
    window
        .update(cx, |_, window, cx| {
            projects[0].update(cx, |workbench, cx| {
                let id = workbench.quick_inputs.current().unwrap().id;
                let input = workbench.quick_inputs.get_mut(id).unwrap();
                input.set_active_items(&[1]);
                input.accept(false);
                workbench.flush_quick_input_events(window, cx);
            })
        })
        .unwrap();
    cx.run_until_parked();
    let root = window.downcast::<WindowRoot>().unwrap();
    let active = root.read_with(cx, |root, _| (root.active_index(), root.active_project().clone())).unwrap();
    assert_eq!(active, (1, projects[1].clone()));
    assert!(projects[0].read_with(cx, |workbench, _| workbench.quick_inputs.current().is_none()), "the picker hid");
    std::fs::remove_dir_all(alpha.parent().unwrap()).unwrap();
}

/// macOS: the title bar's button after the traffic lights names the project and shows the picker; the picker and the
/// project switching have their default keys.
#[cfg(target_os = "macos")]
#[gpui::test]
fn title_bar_shows_project_button(cx: &mut TestAppContext) {
    let alpha = folder("title", "alpha");
    let (workbench, vcx) = cx.add_window_view(|_, cx| new_workbench(Some(&alpha), cx));
    vcx.run_until_parked();
    assert_eq!(workbench.read_with(vcx, |workbench, _| workbench.project_name()), "alpha");
    let button = vcx.debug_bounds("project-picker-button").expect("the project button");
    assert!(f32::from(button.origin.x) >= 70., "after the traffic lights: {button:?}");
    let title_bar = vcx.debug_bounds("titlebar").unwrap();
    assert!(title_bar.contains(&button.center()), "in the title bar");
    vcx.simulate_click(button.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let placeholder = workbench.read_with(vcx, |workbench, _| workbench.quick_inputs.current().and_then(|input| input.placeholder.clone()));
    assert_eq!(placeholder.as_deref(), Some("Search Projects..."));
    let keys: Vec<(String, String)> = crate::keybindings::default_keybindings(&[])
        .into_iter()
        .filter(|item| item.command.starts_with("rscode.project."))
        .map(|item| (item.command.clone(), crate::keybindings::user_settings_label(&item.keybinding)))
        .collect();
    assert_eq!(keys, [("rscode.project.showPicker".into(), "ctrl+alt+p".into()), ("rscode.project.next".into(), "ctrl+alt+]".into()), ("rscode.project.previous".into(), "ctrl+alt+[".into())]);
    std::fs::remove_dir_all(alpha.parent().unwrap()).unwrap();
}
