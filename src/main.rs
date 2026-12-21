#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc};
use std::thread;
use std::time::Duration;

use tokio::runtime::Builder as RuntimeBuilder;
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use spotty_playlist::config::{DpapiProtector, SecretProtector};
use spotty_playlist::db::{self, settings_repo};
use spotty_playlist::instance::{focus_existing_instance, SingleInstanceGuard};
use spotty_playlist::tray::{build_app_icon_rgba, SystemTray};
use spotty_playlist::types::{setting_keys, BootstrapPolicy, SensitivityPreset, UiCommand};
use spotty_playlist::ui::CommunityPlaylistApp;
use spotty_playlist::worker::BackgroundWorker;

fn main() {
    init_tracing();
    install_crash_logger();

    // Acquire the session-scoped single-instance mutex BEFORE creating the Tokio runtime,
    // SQLite/WAL connection, tray icon, or eframe window.
    let _instance_guard = match SingleInstanceGuard::acquire_default() {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            info!("SpottyPlaylist is already running; focusing existing window and exiting");
            focus_existing_instance();
            return;
        }
        Err(err) => {
            warn!(error = %err, "single-instance mutex check failed; continuing startup");
            SingleInstanceGuard::empty()
        }
    };

    let db_path = match db::default_db_path() {
        Ok(p) => p,
        Err(err) => {
            report_fatal_error(&format!(
                "Failed to resolve local application data directory: {err}"
            ));
            return;
        }
    };

    let cancel = CancellationToken::new();
    let force_quit = Arc::new(AtomicBool::new(false));
    let rt = match RuntimeBuilder::new_multi_thread().enable_all().build() {
        Ok(r) => r,
        Err(err) => {
            report_fatal_error(&format!("Failed to initialize Tokio runtime: {err}"));
            return;
        }
    };

    // Open SQLite, seed locked-in defaults, and enable Windows DPAPI secret protection by default.
    let init_res = rt.block_on(async {
        let pool = db::open_database(&db_path).await?;
        let dpapi_enabled = settings_repo::get_bool(
            &pool,
            setting_keys::SECRETS_DPAPI_ENABLED,
            cfg!(target_os = "windows"),
        )
        .await?;
        let protector = Arc::new(DpapiProtector::new(dpapi_enabled));

        if settings_repo::get_raw(&pool, setting_keys::SECRETS_DPAPI_ENABLED, protector.as_ref())
            .await?
            .is_none()
        {
            settings_repo::set_bool(
                &pool,
                setting_keys::SECRETS_DPAPI_ENABLED,
                cfg!(target_os = "windows"),
            )
            .await?;
        }
        if settings_repo::get_raw(&pool, setting_keys::CATCHUP_BOOTSTRAP_POLICY, protector.as_ref())
            .await?
            .is_none()
        {
            settings_repo::set_plain(
                &pool,
                setting_keys::CATCHUP_BOOTSTRAP_POLICY,
                BootstrapPolicy::StartFromNow.as_str(),
            )
            .await?;
        }
        if settings_repo::get_raw(&pool, setting_keys::DEDUP_SENSITIVITY, protector.as_ref())
            .await?
            .is_none()
        {
            settings_repo::set_plain(
                &pool,
                setting_keys::DEDUP_SENSITIVITY,
                SensitivityPreset::Balanced.as_str(),
            )
            .await?;
        }

        // Automatically upgrade any legacy plaintext secrets to DPAPI when enabled.
        match settings_repo::migrate_secret_protection(&pool, protector.as_ref()).await {
            Ok(0) => {}
            Ok(count) => info!(count, scheme = protector.scheme_name(), "migrated stored secrets"),
            Err(err) => warn!(error = %err, "secret protection migration skipped"),
        }

        Ok::<(sqlx::SqlitePool, Arc<dyn SecretProtector>), spotty_playlist::error::DbError>(
            (pool, protector),
        )
    });

    let (pool, protector) = match init_res {
        Ok(pair) => pair,
        Err(err) => {
            report_fatal_error(&format!("Failed to initialize SQLite database: {err}"));
            return;
        }
    };

    let (worker, channels) = BackgroundWorker::new(pool.clone(), protector, cancel.clone());
    let (ui_evt_tx, ui_evt_rx) = std_mpsc::channel();
    let (worker_done_tx, worker_done_rx) = std_mpsc::channel();
    let cmd_tx = channels.cmd_tx;
    let cmd_tx_for_shutdown = cmd_tx.clone();
    let cancel_for_shutdown = cancel.clone();
    let cancel_for_bridge = cancel.clone();
    let force_quit_for_app = force_quit.clone();
    let status_rx = channels.status_rx;
    let mut async_evt_rx = channels.event_rx;

    // Dedicated background thread hosting Tokio, Serenity Discord gateway, and Spotify REST client.
    let worker_pool = pool.clone();
    let worker_handle = match thread::Builder::new()
        .name("cpm-worker".to_string())
        .spawn(move || {
            rt.block_on(async move {
                // Cancel-aware event bridge so stray event_tx clones can never deadlock shutdown.
                let bridge = tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            _ = cancel_for_bridge.cancelled() => break,
                            maybe_evt = async_evt_rx.recv() => {
                                let Some(evt) = maybe_evt else { break; };
                                if ui_evt_tx.send(evt).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });

                worker.run().await;
                bridge.abort();

                // Safe, bounded passive WAL checkpoint and DB pool close on shutdown.
                match tokio::time::timeout(Duration::from_secs(2), db::checkpoint_wal(&worker_pool))
                    .await
                {
                    Ok(Ok(())) => info!("SQLite WAL checkpoint completed"),
                    Ok(Err(err)) => warn!(error = %err, "WAL checkpoint on shutdown failed"),
                    Err(_) => warn!("WAL checkpoint on shutdown timed out after 2s"),
                }
                let _ = tokio::time::timeout(Duration::from_secs(2), worker_pool.close()).await;
            });
            // Runtime teardown may wait indefinitely for blocking tasks. Include
            // it in the shutdown deadline before telling main it is safe to join.
            rt.shutdown_timeout(Duration::from_secs(1));
            let _ = worker_done_tx.send(());
        }) {
        Ok(h) => h,
        Err(err) => {
            error!(error = %err, "failed to spawn background worker thread");
            return;
        }
    };

    let tray = match SystemTray::new() {
        Ok(t) => Some(t),
        Err(err) => {
            warn!(error = %err, "system tray initialization failed; continuing without tray");
            None
        }
    };

    let window_icon = Arc::new(egui::IconData {
        rgba: build_app_icon_rgba(64, false),
        width: 64,
        height: 64,
    });

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SpottyPlaylist")
            .with_icon(window_icon)
            .with_inner_size([1160.0, 760.0])
            .with_min_inner_size([820.0, 540.0]),
        ..Default::default()
    };

    info!(db_path = %db_path.display(), "launching native eframe desktop UI");

    let run_res = eframe::run_native(
        "SpottyPlaylist",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(CommunityPlaylistApp::new(
                cc,
                cmd_tx,
                ui_evt_rx,
                status_rx,
                cancel,
                force_quit_for_app,
                tray,
            )))
        }),
    );

    if let Err(err) = run_res {
        report_fatal_error(&format!(
            "Desktop UI failed to start or exited with an error: {err}"
        ));
    }

    // Always signal clean shutdown even if the OS closed the window directly
    // (e.g. close_to_tray = false, Alt+F4, taskbar Close, or session shutdown).
    force_quit.store(true, Ordering::SeqCst);
    let _ = cmd_tx_for_shutdown.try_send(UiCommand::Shutdown);
    cancel_for_shutdown.cancel();

    // Bounded worker join so a stalled OS socket or DB lock can never leave a zombie process.
    match worker_done_rx.recv_timeout(Duration::from_secs(4)) {
        Ok(()) => {
            let _ = worker_handle.join();
            info!("SpottyPlaylist shut down cleanly");
        }
        Err(_) => {
            warn!("background worker exceeded 4s shutdown grace period; forcing process exit");
            std::process::exit(0);
        }
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("spotty_playlist=info,warn"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

fn append_crash_log(message: &str) {
    if let Ok(dir) = db::default_data_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("crash.log");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            use std::io::Write;
            let ts = chrono::Utc::now().to_rfc3339();
            let _ = writeln!(file, "[{ts}] {message}");
        }
    }
}

fn report_fatal_error(message: &str) {
    error!(error = %message, "fatal startup/runtime error");
    append_crash_log(message);
    show_error_dialog("SpottyPlaylist Error", message);
}

fn install_crash_logger() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("PANIC: {info}");
        append_crash_log(&msg);
        show_error_dialog(
            "SpottyPlaylist Crashed",
            &format!("{msg}\n\nDetails were saved to crash.log in your SpottyPlaylist data folder."),
        );
        default_hook(info);
    }));
}

#[cfg(target_os = "windows")]
fn show_error_dialog(title: &str, message: &str) {
    use core::ffi::c_void;
    const MB_ICONERROR: u32 = 0x0000_0010;
    const MB_OK: u32 = 0x0000_0000;

    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(
            hwnd: *mut c_void,
            lp_text: *const u16,
            lp_caption: *const u16,
            u_type: u32,
        ) -> i32;
    }

    let wide_msg: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Both strings are NUL-terminated UTF-16 buffers valid for the call duration.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide_msg.as_ptr(),
            wide_title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn show_error_dialog(_title: &str, _message: &str) {}
