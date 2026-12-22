//! Oniri - A tool that automatically maximizes the only window of a niri workspace.
//!
//! It relies on the niri IPC to verify if a window is the only one of a workspace,
//! whether it's the first one opened or the last remaining ones after all the other windows got closed,
//! and maximize it if so.

use clap::{CommandFactory, Parser};
use log::{debug, error, info};
use niri_ipc::{Event, state::EventStreamState, state::EventStreamStatePart};
use std::process;

mod args;
mod lockfile;
mod outputs_map; // https://github.com/Antiz96/oniri/issues/3
mod reclaim_space;
mod size_compare; // https://github.com/Antiz96/oniri/issues/3
mod socket_connections;
mod window;
mod windows_map;

fn main() {
    // Parse arguments
    let args = args::Args::parse();

    // Generate shell completions if the `completion` subcommand is passed
    if let Some(args::Commands::Completion { shell }) = args.command {
        args::print_completions(shell, &mut args::Args::command());
        return;
    }

    // Generate the man page if the `manual` subcommand is passed
    if let Some(args::Commands::Manual) = args.command {
        args::print_manual().unwrap_or_else(|error| {
            eprintln!("Error: {error:?}");
            process::exit(99);
        });
        return;
    }

    // Initialize logger
    env_logger::init();

    // Create (if needed) and acquire lockfile
    // Exit if there's already an instance running
    // or if there was an issue creating or acquiring the lockfile (e.g. permission issue)
    let _lockfile = lockfile::acquire_lockfile().unwrap_or_else(|error| {
        error!("{error:?}");
        process::exit(3);
    });

    // Run in "first-only" mode if the -F / --first-only arg is passed
    let first_only = args.first_only;
    if first_only {
        info!("Running in first-only mode: only acting on the first window");
    }

    // Run in "tiling-layout" mode if the -T / --tiling-layout arg is passed
    let tiling_layout = args.tiling_layout;
    if tiling_layout {
        info!(
            "Running in tiling-layout mode: Opening a second window will collapse the first window"
        );
    }

    // Run in "edges-maximizing" mode if the -E / --edges-maximizing arg is passed
    let edges_maximizing = args.edges_maximizing;
    if edges_maximizing {
        info!("Running in edges-maximizing mode: Maximize windows to edges");
    }

    // Run in "reclaim-space" mode if the -R / --reclaim-space arg is passed
    let reclaim_space = args.reclaim_space;
    if reclaim_space {
        info!("Running in reclaim-space mode: Reclaim empty screen space left by closed windows");
    }

    // Set pixel tolerances for window/output size comparison
    // This can be dropped once https://github.com/Antiz96/oniri/issues/3 is resolved
    let tol_h = args.height_tolerance;
    let tol_w = args.width_tolerance;
    info!("Using tolerances: height={tol_h}, width={tol_w}");

    // Initialize connections to niri IPC socket, start the event stream and gather events
    let (event_socket, mut action_socket) = socket_connections::init_socket_connections()
        .unwrap_or_else(|error| {
            error!("{error:?}");
            process::exit(4);
        });

    // Gather state and create an outputs map
    // This can be dropped once https://github.com/Antiz96/oniri/issues/3 is resolved
    let mut state = EventStreamState::default();
    let outputs = outputs_map::init_outputs_map(&mut action_socket).unwrap_or_else(|error| {
        error!("{error:?}");
        process::exit(7);
    });

    // Create a workspace/window(s) map and initialize it
    let mut workspace_windows =
        windows_map::init_windows_map(&mut action_socket).unwrap_or_else(|error| {
            error!("{error:?}");
            process::exit(5);
        });

    // Read events gathered from the IPC socket
    let mut read_event = event_socket.read_events();

    // Loop over events
    while let Ok(event) = read_event().inspect_err(|error| {
        error!("Failed to read Niri IPC event: {error:?}");
        process::exit(6);
    }) {
        // Check whether a previously tracked window was maximized before being moved
        // This is used by the tiling layout to determine if the moved window should be unmaximized
        // when entering a workspace containing another window
        // This can be dropped once https://github.com/Antiz96/niri/issues/3 is resolved
        let moved_window_was_maximized = if let Event::WindowOpenedOrChanged { window } = &event {
            let was_tracked = workspace_windows
                .values()
                .any(|windows| windows.contains(&window.id));

            was_tracked && size_compare::is_maximized(&state, &outputs, window.id, tol_h, tol_w)
        } else {
            false
        };

        // Update state
        // This can be dropped once https://github.com/Antiz96/oniri/issues/3 is resolved
        state.apply(event.clone());

        // Filter events
        match event {
            // Window being opened
            Event::WindowOpenedOrChanged { window } => {
                debug!("Trigger Event: Window Opened Or Changed");

                let id = window.id;

                // Workaround IPC limitation by checking if the window that triggered the event is
                // in the same workspace.
                //
                // If not, track the previous workspace to act on it (if needed), for instance if the current
                // window is moved to another workspace and there's only one window remaining on the
                // previous one (which should therefore be maximized).
                //
                // This will differentiate between WindowOpened and WindowChanged.
                let previous_ws = workspace_windows
                    .iter()
                    .find_map(|(&tracked_ws, windows)| windows.contains(&id).then_some(tracked_ws));

                // Floating windows cannot/should not be maximized.
                // If the window was tracked (i.e. it became floating), remove it from the map
                // and maximize the window remaining (if it's the only one left)
                if window.is_floating {
                    let Some(old_ws) = previous_ws else {
                        continue;
                    };

                    // Update the workspace/window(s) map
                    for windows in workspace_windows.values_mut() {
                        windows.retain(|&wid| wid != id);
                    }

                    if let Some(old_windows) = workspace_windows.get(&old_ws)
                        && !first_only
                        && old_windows.len() == 1
                        && !size_compare::is_maximized(
                            &state,
                            &outputs,
                            old_windows[0],
                            tol_h,
                            tol_w,
                        )
                    {
                        window::maximize_window(
                            &mut action_socket,
                            &state,
                            old_windows[0],
                            edges_maximizing,
                        )
                        .unwrap_or_else(|error| {
                            error!("{error:?}");
                        });
                    }

                    continue;
                }

                let Some(ws) = window.workspace_id else {
                    continue;
                };

                if previous_ws == Some(ws) {
                    continue;
                }

                // Update the workspace/window(s) map
                for windows in workspace_windows.values_mut() {
                    windows.retain(|&wid| wid != id);
                }

                let windows = workspace_windows.entry(ws).or_default();
                windows.push(id);

                // Check if there's only one window in the current workspace & maximize it if so
                match windows.len() {
                    1 => {
                        let first_window = windows[0];
                        if !size_compare::is_maximized(&state, &outputs, first_window, tol_h, tol_w)
                        {
                            window::maximize_window(
                                &mut action_socket,
                                &state,
                                first_window,
                                edges_maximizing,
                            )
                            .unwrap_or_else(|error| {
                                error!("{error:?}");
                            });
                        }
                    }

                    // If running in tiling layout mode, un-maximize the first window when a second
                    // one is opened or added to the workspace
                    // Also, un-maximize a moved window if it was maximized before being moved to a workspace
                    // that already contains windows
                    2.. if tiling_layout => {
                        // Un-maximize the first window
                        let first_window = windows[0];

                        if size_compare::is_maximized(&state, &outputs, first_window, tol_h, tol_w)
                        {
                            window::maximize_window(
                                &mut action_socket,
                                &state,
                                first_window,
                                edges_maximizing,
                            )
                            .unwrap_or_else(|error| {
                                error!("{error:?}");
                            });
                        }

                        // Un-maximize a window moved to a different workspace if it was maximized before the move
                        // and the destination workspace already contains windows
                        if previous_ws.is_some() && moved_window_was_maximized {
                            window::maximize_window(
                                &mut action_socket,
                                &state,
                                id,
                                edges_maximizing,
                            )
                            .unwrap_or_else(|error| {
                                error!("{error:?}");
                            });
                        }

                        // If running in "reclaim space" mode, wait for Niri to settle the workspace layout
                        // before reclaiming space
                        // This is hacky but avoids a fair amount of additional and complex logic
                        if reclaim_space && previous_ws.is_some() {
                            std::thread::sleep(std::time::Duration::from_millis(50));

                            reclaim_space::nudge_focus(&mut action_socket)
                                .unwrap_or_else(|error| error!("{error:?}"));
                        }
                    }
                    _ => {}
                }

                // If the window that triggered the event has been moved to another workspace:
                if let Some(old_ws) = previous_ws
                    && old_ws != ws
                {
                    // If there's one window left in the previous workspace, maximize it
                    // (unless we're running in "first-only" mode).
                    if !first_only
                        && let Some(old_windows) = workspace_windows.get(&old_ws)
                        && old_windows.len() == 1
                    {
                        let remaining = old_windows[0];

                        if !size_compare::is_maximized(&state, &outputs, remaining, tol_h, tol_w) {
                            window::maximize_window(
                                &mut action_socket,
                                &state,
                                remaining,
                                edges_maximizing,
                            )
                            .unwrap_or_else(|error| {
                                error!("{error:?}");
                            });
                        }
                    }
                }
            }

            // Window being closed
            Event::WindowClosed { id } => {
                debug!("Trigger Event: Window Closed");

                let Some((_, windows)) = workspace_windows
                    .iter_mut()
                    .find(|(_, windows)| windows.contains(&id))
                else {
                    continue;
                };

                // Update the workspace vector
                windows.retain(|&wid| wid != id);

                // If running in "reclaim-space" mode, nudge the focus to close any empty space
                // left by the closed windows (if needed)
                if reclaim_space && windows.len() > 1 {
                    // Get the ID of the newly focused window
                    let Some(focused_id) = state
                        .windows
                        .windows
                        .values()
                        .find_map(|window| window.is_focused.then_some(window.id))
                    // Logging this scenario in case it ever happens but, given we execute this only
                    // if we have more than a single window, this should technically be impossible
                    //
                    // An `.expect()` could be safely used here technically but, in the eventuality where
                    // the state is somehow inconsistent, this isn't worth a panic in my opinion
                    else {
                        error!("No focused window found after closing window");
                        continue;
                    };

                    // If it is last in the viewport, nudge focus left / right to re-center it
                    if reclaim_space::is_last(&state, focused_id) {
                        reclaim_space::nudge_focus(&mut action_socket).unwrap_or_else(|error| {
                            error!("{error:?}");
                        });
                    }
                }

                // Skip if running in "first only" mode
                if first_only {
                    continue;
                }

                // Check if there's only one window in the workspace/window(s) map & maximize it if so
                if windows.len() != 1 {
                    continue;
                }

                let id = windows[0];
                if !size_compare::is_maximized(&state, &outputs, id, tol_h, tol_w) {
                    window::maximize_window(&mut action_socket, &state, id, edges_maximizing)
                        .unwrap_or_else(|error| {
                            error!("{error:?}");
                        });
                }
            }
            // Ignore other events
            _ => {}
        }
    }
}
