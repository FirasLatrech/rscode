//! Opening a project: `prepare_project` reads everything that needs no window (profile, storage, settings, trust,
//! theme) and `PreparedProject::build` makes the workbench in the window the caller opened.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use config::configuration::Overrides;
use config::registry::Registry;
use config::service::Settings;
use config::workspace::Workspace;
use exthost::extension_development::{ExtensionDevelopment, ExtensionHostDebug};
use exthost::extension_management::{UserExtensions, add_user_extensions};
use exthost::main_thread_storage::MainThreadStorage;
use exthost::scan::ScannedExtension;
use exthost::session::SessionPaths;
use exthost::Runtime;
use gpui::{App, Entity, Keystroke, Window, prelude::*};
use serde_json::json;

use crate::extension_host_start::{HostLaunch, HostProcess, HostStart};
use crate::languages::Languages;
use crate::theme::load_theme;
use crate::workbench::Workbench;
use crate::workbench_root::ActiveProject;
use crate::{
    AppState, CliProfile, VERSION, WindowRequest, add_recently_opened, command_palette, extension_point_messages, file_icons, home_dir, keybindings, main_thread_status_bar,
    menus, output, perf, policy, product, product_icons, save_screenshot, screenshot_step, settings_file_icons, settings_theme, theme, user_data_profile, windows_state, workbench,
    workspace_trust,
};
use anyhow::Context as _;

/// A project's settings, storage, trust and theme, read before its window exists.
pub(crate) struct PreparedProject {
    pub(crate) workspace: Option<Workspace>,
    pub(crate) backup_folder: Option<PathBuf>,
    pub(crate) user_data: PathBuf,
    pub(crate) extension_tests: bool,
    pub(crate) new_window_dimensions: String,
    pub(crate) window_decorations: Option<gpui::WindowDecorations>,
    /// `window.nativeFullScreen` off on macOS: the window opens and restores full screen without a Space.
    pub(crate) simple_full_screen: bool,
    pub(crate) ui: Option<windows_state::UiState>,
    files: workbench::command_line::FilesToOpen,
    development: Option<ExtensionDevelopment>,
    host_debug: ExtensionHostDebug,
    open_url: Option<String>,
    screenshot: Option<PathBuf>,
    screenshot_keys: Vec<Keystroke>,
    screenshot_input: String,
    export_default_keybindings: Option<PathBuf>,
    cli_profile: CliProfile,
    args: Vec<String>,
    runtime: Runtime,
    app_root: PathBuf,
    builtins: Vec<ScannedExtension>,
    shared_storage: Arc<Mutex<storage::Storage>>,
    extensions: Vec<ScannedExtension>,
    developed: Vec<String>,
    user_extensions: UserExtensions,
    proposed_api: exthost::proposed_api::ProposedApi,
    storage: MainThreadStorage,
    application_storage: Arc<Mutex<storage::Storage>>,
    profile: user_data_profile::ProfileState,
    settings: Arc<Mutex<Settings>>,
    workspace_trust: workspace_trust::WorkspaceTrust,
    theme: theme::Theme,
    file_icons: Option<file_icons::FileIconTheme>,
    color_themes: Vec<theme::ColorThemeEntry>,
    keybindings_file: PathBuf,
}

/// windowsMainService.ts `openInBrowserWindow` up to the window: the profile, the storage, the settings, the trust
/// and the theme of one project.
pub(crate) fn prepare_project(request: WindowRequest, cx: &mut App) -> anyhow::Result<PreparedProject> {
    let WindowRequest { workspace, files, development, host_debug, open_url, screenshot, screenshot_keys, screenshot_input, export_default_keybindings, backup_folder, ui, profile: cli_profile, no_recent_entry } = request;
    let app = cx.global::<AppState>();
    let (args, runtime, user_data, app_root, builtins, shared_storage) = (app.args.clone(), app.runtime, app.user_data.clone(), app.app_root.clone(), app.builtins.clone(), app.shared_storage.clone());
    let flag_value = |flag: &str| args.iter().position(|arg| arg == flag).and_then(|i| args.get(i + 1)).cloned();
    let user_extensions_folder = app.user_extensions_folder.clone();
    let (profile, default_profile, profiles_home) = cx.update_global(|service: &mut user_data_profile::UserDataProfilesService, _| {
        let profile = service.resolve(workspace.as_ref(), cli_profile.name.as_deref(), cli_profile.temp, development.is_some());
        (profile, service.profiles.default_profile().clone(), service.profiles.profiles_home.clone())
    });
    let user_extensions = UserExtensions { extensions_file: profile.current.extensions_resource.clone(), profiles_home: Some(profiles_home), ..UserExtensions::new(user_extensions_folder, &VERSION) };
    let mut extensions = builtins.clone();
    add_user_extensions(&mut extensions, user_extensions.scan()?);
    if let Some(development) = &development {
        development.add_extension(&mut extensions)?;
    }
    let proposed_api = exthost::proposed_api::ProposedApi::new(
        &exthost::proposed_api::Environment {
            is_built: product::is_bundled(&app_root),
            is_extension_development: development.is_some(),
            quality: product::quality(),
            enabled_proposed_api: exthost::proposed_api::enabled_proposed_api(&args),
        },
        product::get("extensionEnabledApiProposals"),
    );
    proposed_api.update_enabled_api_proposals(&mut extensions);
    let extension_tests = development.as_ref().is_some_and(|development| development.tests_path.is_some());
    perf::mark("code/willInitStorage");
    let storage = match extension_tests {
        true => MainThreadStorage::in_memory(),
        false => MainThreadStorage::open(&SessionPaths { app_root: &app_root, user_data: &user_data, workspace: workspace.as_ref() }, &profile.current.global_storage_home)?,
    };
    let application_storage = match extension_tests || profile.current.is_default {
        true => storage.profile.clone(),
        false => {
            let home = &default_profile.global_storage_home;
            std::fs::create_dir_all(home)?;
            Arc::new(Mutex::new(storage::Storage::open(&home.join("state.vscdb"))))
        }
    };
    perf::mark("code/didInitStorage");
    // The extensions the user disabled stay out of the host and the registries (extensionEnablementService.ts).
    let developed: Vec<String> = extensions.iter().filter(|extension| extension.description["isUnderDevelopment"] == true).map(|extension| extension.id.clone()).collect();
    let installed = extensions.clone();
    // Read before locking storage.profile: for the default profile application_storage is the same mutex.
    let bisect = workbench::extension_bisect::BisectState::read(&application_storage.lock().unwrap());
    let disabled = {
        let mut profile = storage.profile.lock().unwrap();
        let mut workspace_storage = storage.workspace.lock().unwrap();
        workbench::extensions_view::disabled_at_startup(&installed, &mut profile, workspace.is_some().then_some(&mut *workspace_storage), &developed, bisect.as_ref(), None)
    };
    extensions.retain(|extension| !disabled.contains(&extension.id));
    let load_settings = |extensions: &[ScannedExtension]| {
        let described: Vec<(&str, &serde_json::Value)> = extensions.iter().map(|extension| (extension.id.as_str(), &*extension.description)).collect();
        let mut settings = Settings::load_with_profile(Registry::with_extensions(&described), user_data.join("User"), user_data_profile::user_files(&profile.current, &default_profile), workspace.clone());
        settings.set_policy_values(policy::read_native_policies(&settings.registry, policy::BUNDLE_IDENTIFIER));
        settings
    };
    perf::mark("code/willInitWorkspaceService");
    let mut settings = load_settings(&extensions);
    perf::mark("code/didInitWorkspaceService");
    let setting = |key: &str| settings.get_value(Some(key), &Overrides::default());
    let new_window_dimensions = setting("window.newWindowDimensions").and_then(|value| value.as_str().map(str::to_owned)).unwrap_or_default();
    // Linux: `window.titleBarStyle` custom opens the window without the desktop's title bar (title_bar_style.rs).
    let window_decorations = workbench::title_bar_style::window_options_decorations(setting("window.titleBarStyle") == Some(json!("native")));
    let simple_full_screen = crate::full_screen::uses_simple_full_screen(&setting("window.nativeFullScreen").unwrap_or_default(), &setting("window.nativeTabs").unwrap_or_default());
    // windowsMainService.ts: `--skip-add-to-recently-opened` (cli.ts sets it for the stdin file) and an open's
    // `noRecentEntry` keep them out.
    if !no_recent_entry && !args.iter().any(|arg| arg == "--skip-add-to-recently-opened") {
        add_recently_opened(&mut shared_storage.lock().unwrap(), workspace.as_ref(), files.open.iter().map(|file| file.path.as_path()));
    }
    let workspace_trust = workspace_trust::WorkspaceTrust::new(shared_storage.clone(), workspace_trust::Startup {
        // workspaceTrust.ts isWorkspaceTrustEnabled: only an explicit false turns the setting off.
        enabled: !args.iter().any(|arg| arg == "--disable-workspace-trust") && setting("security.workspace.trust.enabled") != Some(json!(false)),
        workspace: workspace.as_ref(),
        empty_window_trusted: setting("security.workspace.trust.emptyWindow") == Some(json!(true)),
        workspace_storage: &mut storage.workspace.lock().unwrap(),
        user_data: &user_data,
    });
    let virtual_workspace = workspace.as_ref().filter(|workspace| workspace.is_virtual()).map(|_| setting("extensions.supportVirtualWorkspaces").unwrap_or_default());
    if !workspace_trust.is_trusted() {
        let configured = setting("extensions.supportUntrustedWorkspaces").unwrap_or_default();
        let count = extensions.len();
        extensions.retain(|extension| !workspace_trust::disabled_when_untrusted(extension, workspace.as_ref(), &configured));
        if extensions.len() != count {
            settings = load_settings(&extensions);
        }
        settings.update_workspace_trust(false);
    }
    // extensionEnablementService.ts `_isDisabledByVirtualWorkspace`, read once the settings hold the user's value.
    if let Some(configured) = &virtual_workspace {
        let disabled = {
            let mut profile = storage.profile.lock().unwrap();
            workbench::extensions_view::disabled_at_startup(&extensions, &mut profile, Some(&mut *storage.workspace.lock().unwrap()), &developed, bisect.as_ref(), Some(configured))
        };
        if !disabled.is_empty() {
            extensions.retain(|extension| !disabled.contains(&extension.id));
            settings = load_settings(&extensions);
        }
    }
    let theme = match flag_value("--theme") {
        Some(theme_id) => load_theme(&extensions, &theme_id)?,
        None => settings_theme(&extensions, &settings, cx)?,
    };
    let file_icons = settings_file_icons(&extensions, &settings)?;
    let color_themes = theme::color_themes(&extensions)?;
    let settings = Arc::new(Mutex::new(settings));
    let keybindings_file = profile.current.keybindings_resource.clone();
    Ok(PreparedProject { workspace, backup_folder, user_data, extension_tests, new_window_dimensions, window_decorations, simple_full_screen, ui, files, development, host_debug, open_url, screenshot, screenshot_keys, screenshot_input, export_default_keybindings, cli_profile, args, runtime, app_root, builtins, shared_storage, extensions, developed, user_extensions, proposed_api, storage, application_storage, profile, settings, workspace_trust, theme, file_icons, color_themes, keybindings_file })
}

impl PreparedProject {
    /// The workbench of the project, made in `window` (the body of `openInBrowserWindow`'s window callback) as a
    /// project of the window whose active project `active` names. The window's first project starts the hooks one
    /// window needs once and becomes the active one; a later one starts in the background.
    pub(crate) fn build(self, active: ActiveProject, window: &mut Window, cx: &mut App) -> Entity<Workbench> {
        let PreparedProject { files, development, host_debug, open_url, screenshot, screenshot_keys, screenshot_input, export_default_keybindings, cli_profile, args, runtime, app_root, builtins, shared_storage, extensions, developed, user_extensions, proposed_api, storage, application_storage, profile, settings, workspace_trust, theme, file_icons, color_themes, keybindings_file, user_data, workspace, backup_folder, .. } = self;
        perf::mark("code/willStartWorkbench");
        cx.new(|cx| {
            let languages = Languages::new(&extensions);
            let (host_start, mut host) = HostStart::new(theme.kind, &languages);
            host.configuration_scopes = development.is_some();
            perf::mark("code/willCreateWorkbenchContributions/1");
            let mut workbench = Workbench::new(theme, app_root.clone(), workspace.clone(), languages, settings.clone(), host, cx);
            perf::mark("code/didCreateWorkbench");
            perf::mark("code/didCreateWorkbenchContributions/2");
            let first = active.get().is_none();
            if first {
                active.set(Some(cx.entity_id()));
            }
            workbench.project.attach(active, cx.entity_id());
            // A project added in the background starts without taking the window's focus (project_switch.rs).
            let focused = (!first).then(|| window.focused(cx));
            workbench.sync_app_icon();
            workbench.apply_proxy_settings();
            let window_logs = exthost::session::window_logs_path(&user_data);
            workbench.register_window_log(window_logs.join("renderer.log"));
            let home = home_dir().unwrap_or_default();
            workbench.start_logs(output::log_levels::argv_file(&home), window_logs.parent().expect("a session folder").to_path_buf(), cx);
            workbench.skip_dialogs = development.as_ref().is_some_and(|development| development.tests_path.is_some());
            workbench.refresh_keyboard_mapper();
            workbench.extension_development = development.is_some();
            workbench.development = development.clone();
            workbench.extension_host_debug = host_debug.clone();
            workbench.proposed_api = proposed_api.clone();
            workbench.cli_profile = cli_profile.clone();
            workbench.load_keybindings(keybindings::default_keybindings(&extensions), keybindings_file.clone());
            // The watchers' errors prompt on a later turn (workspace_watcher.rs `watch_errors`), after
            // `restore_workspace_state` below.
            workbench.watch_settings_files(window, cx);
            workbench.migrate_configurations(cx);
            workbench.watch_policies(cx);
            workbench.start_file_watcher(cx);
            workbench.start_keybindings_watcher(cx);
            // The OS hotkeys are registered once per window, by its first project.
            if first {
                workbench.start_system_wide_keybindings(window, cx);
            }
            workbench.register_update_actions(window, cx);
            workbench.set_command_palette_menu(command_palette::menu(&extensions));
            workbench.menus.extend(menus::extension_menus(&extensions));
            workbench.command_icons = menus::command_icons(&extensions);
            workbench.submenu_icons = menus::submenu_icons(&extensions);
            workbench.status_entries = main_thread_status_bar::static_entries(&extensions);
            workbench.file_icons = file_icons;
            workbench.product_icons = product_icons::settings_product_icons(&extensions, &settings.lock().unwrap());
            workbench.color_themes = color_themes;
            workbench.set_tree_views(&extensions, cx);
            extension_point_messages::report(&extensions);
            workbench.host.set_running_extensions(&extensions);
            workbench.extensions = extensions.clone();
            workbench.start_tasks();
            if let Some(folder) = &export_default_keybindings {
                match workbench.export_default_keybindings(folder) {
                    Ok(path) => eprintln!("[workbench.contrib.keybindingsExport] Wrote {}", path.display()),
                    Err(error) => eprintln!("[workbench.contrib.keybindingsExport] Failed to generate default keybindings {error}"),
                }
                cx.quit();
            }
            workbench.restore_profile_state(storage.profile.clone(), application_storage);
            workbench.restore_workspace_state(storage.workspace.clone());
            workbench.workspace_trust = workspace_trust;
            workbench.shared_storage = shared_storage;
            workbench.watch_recently_opened(window, cx);
            workbench.watch_window_focus(window, cx);
            workbench.watch_window_close(window, cx);
            workbench.set_installed_extensions(builtins.clone(), user_extensions.clone_for_profile(), developed.clone(), cx);
            workbench.start_extensions_watcher(cx);
            workbench.set_user_data_profiles(profile, cx);
            workbench.install_template_extensions(window, cx);
            workbench.offer_settings_import(window, cx);
            workbench.start_terminal_host();
            workbench.watch_editor_focus(window, cx);
            workbench.watch_comment_reply_blur(window, cx);
            workbench.show_trust_modal_on_start(window, cx);
            workbench.restore_notebook_editors(window, cx);
            workbench.start_backups(&user_data, backup_folder, window, cx);
            perf::mark("code/willRestoreEditors");
            let resolver_cache = workbench.take_editor_resolver_cache();
            let editors_known = workbench.restore_custom_editors_memento();
            if !editors_known {
                workbench.set_restored_editor_type_controls();
            }
            let restores_parts = files.is_empty();
            workbench.open_command_line_files(files, Some((&resolver_cache, editors_known)), window, cx);
            if restores_parts && first && workbench.editors.active().is_some() && window.focused(cx).is_none() {
                // editorGroupView.ts `restoreEditors`: the active group's restored editor takes the focus unless
                // something else took it meanwhile.
                window.focus(&workbench.editor_focus, cx);
            }
            // editorParts.ts `restoreParts`: the editor windows come back when the main part restored its state.
            if restores_parts {
                workbench.restore_auxiliary_windows(cx);
            }
            workbench.revive_terminals(window, cx);
            workbench.run_startup_page(args.iter().any(|arg| arg == "--skip-welcome"), window, cx);
            workbench.show_release_notes_after_update(args.iter().any(|arg| arg == "--skip-release-notes"), window, cx);
            perf::set_startup_editors(workbench.visible_editor_ids());
            perf::mark("code/didRestoreEditors");
            if let Some(url) = &open_url {
                workbench.open_protocol_url(url, window, cx);
            }
            if let Some(focused) = focused {
                workbench.give_focus_back(focused, window, cx);
            }
            let launch = HostLaunch { process: HostProcess::Runtime(runtime), user_data: user_data.clone() };
            workbench.host_launch = Some(launch.clone());
            let activated = workbench.spawn_extension_host(host_start, launch, development, window, cx);
            if let Some(path) = screenshot {
                cx.spawn_in(window, async move |workbench, cx| {
                    if activated.await.is_err() {
                        return;
                    }
                    // Captured once eager extensions are up, so the frame shows the workbench as the host left it.
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                    if !screenshot_keys.is_empty() {
                        cx.update(|window, cx| {
                            for keystroke in &screenshot_keys {
                                window.dispatch_keystroke(keystroke.clone(), cx);
                            }
                        })
                        .ok();
                    }
                    for step in screenshot_input.split(';').filter(|step| !step.trim().is_empty()) {
                        let input = screenshot_step(step).with_context(|| format!("--screenshot-input step {step:?}"));
                        let dispatched = input.and_then(|input| cx.update(|window, cx| window.dispatch_event(input, cx)));
                        if let Err(error) = dispatched {
                            eprintln!("{error:#}");
                            std::process::exit(1);
                        }
                        cx.background_executor().timer(Duration::from_millis(300)).await;
                    }
                    // The editor's scrollbars show at open and after a scroll, hide 500ms later and fade out
                    // over 800ms; ref-screenshot waits the same.
                    cx.background_executor().timer(Duration::from_millis(1500)).await;
                    // The capture reads the last frame: draw one now without the input carets.
                    workbench.update(cx, |workbench, _| workbench.input_carets_hidden = true).ok();
                    cx.update(|window, _| window.refresh()).ok();
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    let saved = cx.update(|window, _| save_screenshot(window, &path)).and_then(|result| result);
                    if let Err(error) = saved {
                        eprintln!("screenshot failed: {error:#}");
                        std::process::exit(1);
                    }
                    cx.update(|_, cx| cx.quit()).ok();
                })
                .detach();
            }
            perf::mark("code/didStartWorkbench");
            workbench.restored_at = Some(std::time::Instant::now());
            workbench
        })
    }
}
