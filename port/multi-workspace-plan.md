# Multi-project windows (fork-only): implementation plan

Several projects live inside one GPUI window, like Zed's `workspace::MultiWorkspace` (zed crates/workspace/src/multi_workspace.rs). Each project is a full `Workbench` (settings, storage, trust, exthost-session thread, Bun host, PTYs, webviews, editors). Only the active one renders; the others keep running. Paths are relative to `native/crates/app/src`.

## Core design

- Root view: new `workbench_root.rs`, `WindowRoot { projects: Vec<Entity<Workbench>>, active: usize, active_id: Rc<Cell<EntityId>>, _subs }`. `Render` draws only `projects[active]`, so background ones cost no frames (gpui-fast `App::notify` only redraws windows whose `tracked_entities` hold the entity). `PartView` keeps a `WeakEntity<Workbench>`.
- Active flag: as Zed's shared `active_workspace_id`, `Workbench.project_slot: Option<Rc<Cell<EntityId>>>` and `fn is_active_project(&self) -> bool`; no root (tests) counts as active.
- "The workbench of this window": extend `auxiliary_windows.rs::window_workbench` to try `window.root::<WindowRoot>()` and return the active project. The keystroke interceptor in `Workbench::new` and `menubar.rs` routing already use it.
- Window handles: `workbench_root.rs::WorkbenchWindow { handle: AnyWindowHandle, workbench: Entity<Workbench> }` mirroring the `WindowHandle<Workbench>` API (`update(cx, |wb, window, cx|)`, `read`, `window_id`, `entity`); helpers `workbench_windows(cx)` (active project of each window; accepts a `Workbench` root and a `WindowRoot` root) and `all_projects(cx)`. The ~55 `downcast::<Workbench>()` sites become one-line swaps.
- Window-level hooks belong to the root: `on_window_should_close`, `observe_window_activation`, `sync_window_title` (edited dot = any project dirty, represented file), `cx.set_menus`, `$onDidChangeWindowFocus`. Activation observers inside a workbench return early when `!is_active_project()`.
- `WindowRoot::activate(i)`: old project saves `window.focused(cx)` into `last_focus`, sends `$onDidChangeWindowFocus(false)`, `hide_native_views()`, stops blink timers; set `active`; new project restores focus (or `editor_focus`), syncs title, rebuilds menus, `notify`.
- Reload / open folder (`host.rs::relaunch_with`): with more than one project, replace only that project: shutdown vetoes, `window_closed`, `remove_auxiliary_windows`, take the entity out, await `session_ended` (releases the storage lock), `WindowRoot::replace_project(index, request)`. With one project keep today's path.
- Building a project: split `main.rs::open_window` into `prepare_project(request, cx) -> PreparedProject` (profile, storage, settings, trust, theme; no window) and `PreparedProject::build(window, cx) -> Entity<Workbench>` in new `project_open.rs`. `open_window` keeps the bounds logic and wraps the result in `WindowRoot`.

## Milestones

M1, root wrapper with one project, no behavior change. `WindowRoot`, `WorkbenchWindow`, `window_workbench` change, `open_window` split, call-site swaps in `lifecycle.rs` (`close_window`, `quit_all_windows`, `save_windows_state`), `host.rs` (`window_on`, `find_window_on_file`, `show_switch_window`, `start_open_window`), `url_handler.rs`, `menubar.rs::menu_window`, `user_data_profile.rs`, `activity_bar_menu.rs`, `unattended_restart.rs`, `backup_tracker.rs`, `workspace_editing.rs`, `text_files.rs`, `process_explorer.rs`, `main.rs` startup. Tests `window_root_wraps_one_workbench`, `window_workbench_resolves_root_and_bare`. Gate: `cargo test -p app` green.

M2, two projects, switching, background hidden. `WindowRoot::add_project`, `activate`; commands `rscode.project.next`, `rscode.project.previous`, `rscode.project.switch`; guard activation observers in `opener.rs::watch_window_focus`, `keyboard.rs`, `context_menu.rs`, `editor_view.rs`, `workspace_actions.rs`, `unattended_restart.rs`. Tests `background_project_does_not_render` (render counts as in `part_view/tests.rs`), `keys_reach_only_active_project`, `menu_actions_reach_active_project`. By hand: `--add-project` test flag.

M3, webviews, terminals, focus. `Workbench::hide_native_views` (macOS `editor_insets.rs`, notebook `ClipView`, `welcome_page.rs`, `extension_editor.rs`; every webview on Linux/Windows; `webview/macos.rs::Native::element` views hide when not painted). Defer webview creation in background. Gate `terminal_view.rs::start_cursor_blink` on `is_active_project`. Host calls for a background project (`main_thread_commands.rs::handle_host_request`, `main_thread.rs` blocking path) keep the window focus; a modal from a background project (`dialog::show_message_box`) brings it to the front. Tests `switch_hides_inset_webviews`, `switch_restores_terminal_focus`, `background_host_request_keeps_focus`.

M4, picker. Button after the traffic lights in `workbench.rs::title_bar` (macOS) with the folder name, runs `rscode.project.showPicker`: a quick pick via `quick_input_view.rs::show_quick_input`, placeholder "Search Projects...", separators "Open Projects", "Recent Projects" (entries from `workspace_actions.rs::show_open_recent`), "Open Local Folders" with "Open Folder..."; new `Owner::ProjectPicker`. Keys Ctrl+Alt+P plus next/previous. Tests `picker_lists_open_and_recent`, `picker_accept_switches`.

M5, Open Folder / Recent into this window. `workspace_actions.rs::open_window_with` and `pick_and_open` get "Add to This Window" beside Reuse and New Window; setting `window.openFoldersAsProject`. `host.rs::window_on` searches every project and activates a match. Tests `open_folder_adds_project`, `reopening_open_folder_activates_project`.

M6, close project, dirty prompts, quit. `rscode.project.close` runs that project's `shutdown(Close)` vetoes, removes it, drops it, host gets Terminate. Window close and `quit_all_windows` go through every project. `backup_tracker.rs` counts projects for the "last window" rule. Tests `closing_project_releases_workbench`, `dirty_background_project_vetoes_quit`, `close_window_asks_every_project`.

M7, persistence. `windows_state.rs::WindowState` gets `projects: Vec<WindowState>` and `active_project` with serde defaults; `lifecycle.rs::save_windows_state` and the restore loop in `main.rs` (`windows_state::to_restore`). Tests `windows_state_round_trips_projects`, `restore_opens_projects_in_one_window`.

M8, performance gate. `port/tools/bench` with two projects: idle CPU at most 0.5%, RSS per extra project; `part_view` render counts and scroll gates before/after; sample the main thread for wake-ups from background timers. Numbers in `port/notes.md` "Multi-project windows", naming Zed as the source.

## Invariants and risks

- `Workbench` stays the only owner of its state; the root owns only the list. No waiting on the main thread for a host or pty during a switch. One ordered host queue per project (`HostSync`). Short settings/storage locks. Every user action goes through `execute_command`.
- Per-window registrations in `open_window` must be root-only: `start_system_wide_keybindings`, `register_update_actions`, `refresh_on_decorations_change`, `observe_window_appearance`.
- A strong reference to a workbench held by a `cx.spawn_in(window)` task can leak a Bun host.
- Keep logic in new files (`workbench_root.rs`, `project_open.rs`, `workbench/project_picker.rs`); in upstream-shaped files leave one-line calls and guards, to keep rebases small.

Not verified: focusing an undrawn `FocusHandle` in gpui-fast; whether every background `observe_window_activation` can be guarded; Zed's title_bar and recent_projects crates; Claude Code's reaction to `$onDidChangeWindowFocus(false)`; real RSS per project.
