use std::path::Path;

use exthost::scan::scan_extension;
use gpui::{AnyWindowHandle, AppContext, Context, Entity, TestAppContext, WindowHandle, WindowOptions};

use super::{WindowRoot, WorkbenchWindow, all_projects, workbench_windows};
use crate::host_sync::HostSync;
use crate::languages::Languages;
use crate::theme::load_theme;
use crate::workbench::Workbench;
use crate::workbench::auxiliary_windows::window_workbench;

fn new_workbench(cx: &mut Context<Workbench>) -> Workbench {
    let app_root = Path::new(env!("VSCODE_SRC")).to_path_buf();
    let themes = scan_extension(&app_root.join("extensions/theme-defaults"), true).unwrap();
    let theme = load_theme(&[themes], "Dark Modern").unwrap();
    Workbench::new(theme, app_root, None, Languages::new(&[]), crate::default_settings(), HostSync::new(std::sync::mpsc::channel().0), cx)
}

/// A window the way `open_window` makes it: a `WindowRoot` over one workbench.
fn root_window(cx: &mut TestAppContext) -> (WindowHandle<WindowRoot>, Entity<Workbench>) {
    cx.update(|cx| {
        let workbench = cx.new(new_workbench);
        let window = cx.open_window(WindowOptions::default(), |_, cx| cx.new(|cx| WindowRoot::new(workbench.clone(), cx))).unwrap();
        (window, workbench)
    })
}

/// A window with a `Workbench` as its root, as the tests of the other modules open.
fn bare_window(cx: &mut TestAppContext) -> (WindowHandle<Workbench>, Entity<Workbench>) {
    let window = cx.update(|cx| cx.open_window(WindowOptions::default(), |_, cx| cx.new(new_workbench)).unwrap());
    let workbench = window.entity(cx).unwrap();
    (window, workbench)
}

/// The window root holds the one project it was made with, which is the active one, and the helpers find it.
#[gpui::test]
fn window_root_wraps_one_workbench(cx: &mut TestAppContext) {
    let (window, workbench) = root_window(cx);
    let (projects, active) = window.read_with(cx, |root, _| (root.projects().to_vec(), root.active_project().clone())).unwrap();
    assert_eq!(projects, [workbench.clone()]);
    assert_eq!(active, workbench);
    assert_eq!(cx.update(|cx| all_projects(cx)), [workbench.clone()]);
    let windows = cx.update(|cx| workbench_windows(cx));
    assert_eq!(windows, [WorkbenchWindow::from(window)]);
    assert_eq!(windows[0].entity(cx).unwrap(), workbench);
    let updated = windows[0].update(cx, |_, _, cx| cx.entity()).unwrap();
    assert_eq!(updated, workbench, "an update of the window runs on its workbench");
}

/// `window_workbench` gives the workbench of a window whose root is a `WindowRoot` and of one whose root is the
/// workbench itself.
#[gpui::test]
fn window_workbench_resolves_root_and_bare(cx: &mut TestAppContext) {
    let (root, rooted) = root_window(cx);
    let (bare, bared) = bare_window(cx);
    // Through the any-window handle, as the window's callbacks run: the root view is not borrowed meanwhile.
    let resolve = |window: AnyWindowHandle, cx: &mut TestAppContext| window.update(cx, |_, window, cx| window_workbench(window, cx)).unwrap();
    assert_eq!(resolve(root.into(), cx), Some(rooted.clone()));
    assert_eq!(resolve(bare.into(), cx), Some(bared.clone()));
    assert_eq!(cx.update(|cx| workbench_windows(cx)).len(), 2, "both kinds of root are workbench windows");
    assert_eq!(cx.update(|cx| all_projects(cx)), [rooted, bared]);
}
