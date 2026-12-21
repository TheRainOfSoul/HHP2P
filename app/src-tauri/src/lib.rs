//! HHP2P — лёгкий клиент устройств Dahua по P2P.

mod adhoc;
mod dahua_http;
mod db;
mod devices;
mod discover;
mod proxy;
mod smartpss;
mod status;
mod tunnel;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_os::init())
        .manage(status::Statuses::default())
        .manage(tunnel::Tunnels::default())
        .manage(adhoc::AdhocState::default())
        .setup(|app| {
            let handle = app.handle();
            let dbh = db::Db::open(handle)?;
            app.manage(dbh);
            status::spawn(handle.clone());
            // Путь к sidecar-бинарю dh-fwd для HHDahua (новое облако Dahua, DMSS).
            // Resolver в dahua_p2p::sidecar берёт HHDAHUA_SIDECAR в первую очередь.
            if std::env::var_os("HHDAHUA_SIDECAR").is_none() {
                if let Ok(res) = handle.path().resolve("resources/dh-fwd-windows-amd64.exe", tauri::path::BaseDirectory::Resource) {
                    if res.is_file() {
                        std::env::set_var("HHDAHUA_SIDECAR", res);
                    }
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            devices::list_devices,
            devices::add_device,
            devices::update_device,
            devices::delete_device,
            devices::export_devices,
            devices::list_groups,
            devices::discover_lan,
            status::status_all,
            tunnel::open_device,
            tunnel::open_device_web,
            tunnel::close_device,
            tunnel::device_password,
            tunnel::test_device,
            tunnel::config_export,
            tunnel::config_import,
            smartpss::import_smartpss,
            adhoc::register_adhoc,
            adhoc::adhoc_meta,
        ])
        .run(tauri::generate_context!())
        .expect("ошибка запуска приложения");
}
