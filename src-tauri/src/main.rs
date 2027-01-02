#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod grants;
#[cfg(test)]
mod ipc_tests;
mod transactions;
use commands::*;
use tauri::Manager;

fn register<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder.invoke_handler(tauri::generate_handler![
        list_profiles,
        inspect_sql,
        save_profile,
        unlock_writes,
        lock_writes,
        write_status,
        delete_profile,
        test_profile,
        run_query,
        finish_transaction,
        transaction_status,
        monitoring::database_activity,
        monitoring::transaction_risk,
        cancel_query,
        list_objects,
        describe_relation,
        browse_table,
        preview_diff,
        apply_diff,
        query_history,
        clear_history
    ])
}

fn main() {
    register(tauri::Builder::default())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            // A second process must not silently retarget the active profile or
            // race SQLite and vault updates in the first window.
            let lock = std::fs::File::options()
                .create(true)
                .read(true)
                .write(true)
                .truncate(false)
                .open(dir.join("workbench.lock"))?;
            lock.try_lock().map_err(|_| {
                std::io::Error::other(
                    "PG Guard is already running or its data directory is locked.",
                )
            })?;
            app.manage(lock);
            let store = pg_core::Store::open(&dir.join("pg-guard.sqlite3"))
                .map_err(std::io::Error::other)?;
            app.manage(Desktop::new(store));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Could not start PG Guard");
}
