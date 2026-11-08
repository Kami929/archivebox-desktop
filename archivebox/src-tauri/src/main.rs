#![windows_subsystem = "windows"]
mod ai;
mod archive;
mod extract;
mod safe_file;
use anyhow::Context;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, LogicalSize, Manager, PhysicalPosition, WebviewWindow,
};

struct Screen(Mutex<String>);
struct PendingDrop(Mutex<Option<(String, Vec<PathBuf>, std::time::Instant)>>);

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}
#[tauri::command]
async fn search_archive(
    app: tauri::AppHandle,
    query: String,
    by_time: bool,
) -> Result<archive::search::SearchPage, String> {
    blocking(move || {
        archive::Store::open(&app.path().app_local_data_dir()?)?.search(&query, by_time)
    })
    .await
}
#[derive(serde::Serialize)]
struct IndexStatus {
    counts: Vec<(String, i64)>,
    error: String,
}
#[tauri::command]
async fn index_status(app: tauri::AppHandle) -> Result<IndexStatus, String> {
    blocking(move || {
        let counts = archive::Store::open(&app.path().app_local_data_dir()?)?.index_status()?;
        let control = app.state::<Arc<archive::search::IndexControl>>();
        let error = control
            .error
            .lock()
            .map_err(|_| anyhow::anyhow!("索引状态不可用"))?
            .clone();
        Ok(IndexStatus { counts, error })
    })
    .await
}
#[tauri::command]
fn rebuild_index(control: tauri::State<'_, Arc<archive::search::IndexControl>>) {
    control
        .rebuild
        .store(true, std::sync::atomic::Ordering::SeqCst);
}
#[tauri::command]
async fn folder_entries(
    app: tauri::AppHandle,
    folder: String,
) -> Result<Vec<archive::manage::Entry>, String> {
    blocking(move || {
        let mut store = archive::Store::open(&app.path().app_local_data_dir()?)?;
        store.recover()?;
        store.entries(&folder)
    })
    .await
}
#[tauri::command]
async fn manage_archive(
    app: tauri::AppHandle,
    action: String,
    key: String,
    value: String,
) -> Result<(), String> {
    blocking(move || {
        archive::Store::open(&app.path().app_local_data_dir()?)?.manage(&action, &key, &value)
    })
    .await
}
#[tauri::command]
async fn archive_info(app: tauri::AppHandle) -> Result<archive::Info, String> {
    blocking(move || {
        let mut s = archive::Store::open(&app.path().app_local_data_dir()?)?;
        s.recover()?;
        s.info()
    })
    .await
}
#[tauri::command]
async fn choose_archive_root(app: tauri::AppHandle) -> Result<Option<archive::Info>, String> {
    blocking(move || {
        let mut dialog = rfd::FileDialog::new().set_title("选择专用归档根目录（确认后固定）");
        if let Ok(d) = app.path().document_dir() {
            dialog = dialog.set_directory(d);
        }
        let Some(path) = dialog.pick_folder() else {
            return Ok(None);
        };
        let data = app.path().app_local_data_dir()?;
        let s = archive::Store::open(&data)?;
        s.initialize(&path, &data)?;
        Ok(Some(s.info()?))
    })
    .await
}
#[tauri::command]
async fn copy_drop(
    app: tauri::AppHandle,
    token: String,
    folder: String,
) -> Result<Vec<archive::Outcome>, String> {
    let paths = {
        let state = app.state::<PendingDrop>();
        let mut slot = state.0.lock().map_err(|_| "投放状态不可用")?;
        if !slot
            .as_ref()
            .is_some_and(|(id, _, at)| id == &token && at.elapsed().as_secs() < 60)
        {
            return Err("投放已过期，请重新拖入".into());
        }
        slot.take().unwrap().1
    };
    blocking(move || {
        let mut s = archive::Store::open(&app.path().app_local_data_dir()?)?;
        s.recover()?;
        Ok(s.batch(paths, &folder))
    })
    .await
}

fn ai_gate(app: &tauri::AppHandle) -> Arc<ai::Gate> {
    app.state::<Arc<ai::Gate>>().inner().clone()
}

fn ai_settings(app: &tauri::AppHandle) -> anyhow::Result<(archive::Store, String)> {
    let store = archive::Store::open(&app.path().app_local_data_dir()?)?;
    let model = store
        .setting("ai_model")?
        .unwrap_or_else(|| ai::DEFAULT_MODEL.to_owned());
    Ok((store, model))
}

#[tauri::command]
async fn ai_status(app: tauri::AppHandle) -> Result<ai::Status, String> {
    blocking(move || {
        let (store, _) = ai_settings(&app)?;
        ai::status(&store)
    })
    .await
}

#[tauri::command]
async fn ai_save_config(
    app: tauri::AppHandle,
    enabled: bool,
    model: String,
) -> Result<ai::Status, String> {
    blocking(move || {
        let store = archive::Store::open(&app.path().app_local_data_dir()?)?;
        ai::save_config(&store, enabled, &model)
    })
    .await
}

#[tauri::command]
async fn ai_save_key(app: tauri::AppHandle, key: String) -> Result<ai::Status, String> {
    blocking(move || {
        let store = archive::Store::open(&app.path().app_local_data_dir()?)?;
        ai::save_key(&store, &key)
    })
    .await
}

#[tauri::command]
async fn ai_clear_key(app: tauri::AppHandle) -> Result<ai::Status, String> {
    blocking(move || {
        let store = archive::Store::open(&app.path().app_local_data_dir()?)?;
        ai::clear_key(&store)
    })
    .await
}

#[tauri::command]
async fn ai_test(app: tauri::AppHandle) -> Result<ai::TestResult, String> {
    let gate = ai_gate(&app);
    gate.begin().map_err(|e| format!("{e:#}"))?;
    let worker = gate.clone();
    let result = blocking(move || {
        let (_store, model) = ai_settings(&app)?;
        let key = ai::cred::load()?.context("请先保存 DeepSeek API Key")?;
        Ok(ai::test_connection(&key, &model, &worker.cancel))
    })
    .await;
    gate.end();
    result
}

#[tauri::command]
async fn ai_preview(app: tauri::AppHandle, ids: Vec<String>) -> Result<ai::Preview, String> {
    blocking(move || {
        let (mut store, _) = ai_settings(&app)?;
        ai::preview(&mut store, &ids)
    })
    .await
}

#[tauri::command]
async fn ai_suggest(
    app: tauri::AppHandle,
    ids: Vec<String>,
    include_body: bool,
    consent: bool,
) -> Result<ai::SuggestOutcome, String> {
    let gate = ai_gate(&app);
    gate.begin().map_err(|e| format!("{e:#}"))?;
    let worker = gate.clone();
    let result = blocking(move || {
        let key = ai::cred::load()?.context("请先在设置中保存 DeepSeek API Key")?;
        let (prepared, model) = {
            let (mut store, model) = ai_settings(&app)?;
            (ai::prepare(&mut store, &ids)?, model)
        };
        ai::suggest(&prepared, include_body, consent, &key, &model, &worker.cancel)
    })
    .await;
    gate.end();
    result
}

#[tauri::command]
fn ai_cancel(app: tauri::AppHandle) {
    ai_gate(&app).cancel();
}

#[tauri::command]
async fn ai_apply(
    app: tauri::AppHandle,
    items: Vec<ai::ApplyItem>,
) -> Result<Vec<ai::ApplyOutcome>, String> {
    blocking(move || {
        let (mut store, _) = ai_settings(&app)?;
        ai::apply(&mut store, items)
    })
    .await
}

fn bounded_axis(value: i32, origin: i32, available: u32, needed: u32) -> i32 {    value.clamp(
        origin,
        origin.saturating_add(available.saturating_sub(needed) as i32),
    )
}

#[tauri::command]
fn current_screen(window: WebviewWindow) -> Result<String, String> {
    let state = window.state::<Screen>();
    let value = state.0.lock().map_err(|_| "窗口状态读取失败")?.clone();
    Ok(value)
}

#[tauri::command]
fn open_screen(window: WebviewWindow, screen: String) -> Result<(), String> {
    show(&window, &screen).map_err(|e| e.to_string())
}

fn show(window: &WebviewWindow, screen: &str) -> tauri::Result<()> {
    let (width, height) = match screen {
        "home" | "settings" | "search" => (400., 420.),
        "box" => (64., 64.),
        _ => return Err(std::io::Error::other("未知视图").into()),
    };
    let monitor = window.current_monitor()?.or(window.primary_monitor()?);
    window.set_size(LogicalSize::new(width, height))?;
    if let Some(monitor) = monitor {
        let area = monitor.work_area();
        let pos = window.outer_position()?;
        let size = window.outer_size()?;
        window.set_position(PhysicalPosition::new(
            bounded_axis(pos.x, area.position.x, area.size.width, size.width),
            bounded_axis(pos.y, area.position.y, area.size.height, size.height),
        ))?;
    }
    *window
        .state::<Screen>()
        .0
        .lock()
        .map_err(|_| std::io::Error::other("窗口状态更新失败"))? = screen.to_owned();
    window.emit("archivebox:view", screen)?;
    window.show()?;
    if screen != "box" {
        window.set_focus()?;
    }
    Ok(())
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--extract-document") {
        extract::worker_main();
        return;
    }
    tauri::Builder::default()
        .manage(Screen(Mutex::new("box".into())))
        .manage(PendingDrop(Mutex::new(None)))
        .manage(Arc::new(ai::Gate::default()))
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(tauri_plugin_window_state::StateFlags::POSITION)
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            search_archive,
            index_status,
            rebuild_index,
            open_screen,
            current_screen,
            archive_info,
            folder_entries,
            manage_archive,
            choose_archive_root,
            copy_drop,
            ai_status,
            ai_save_config,
            ai_save_key,
            ai_clear_key,
            ai_test,
            ai_preview,
            ai_suggest,
            ai_cancel,
            ai_apply
        ])
        .setup(|app| {
            let control = Arc::new(archive::search::IndexControl::default());
            archive::search::start(
                app.path().app_local_data_dir()?,
                app.path().resource_dir()?.join("native/pdfium.dll"),
                std::env::current_exe()?,
                control.clone(),
            );
            app.manage(control);

            let panel = MenuItem::with_id(app, "home", "打开归档面板", true, None::<&str>)?;
            let toggle = MenuItem::with_id(app, "toggle", "显示 / 隐藏悬浮盒", true, None::<&str>)?;
            let settings = MenuItem::with_id(app, "settings", "设置", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "退出归档盒", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&panel, &toggle, &settings, &quit])?;
            TrayIconBuilder::with_id("archivebox")
                .icon(
                    app.default_window_icon()
                        .expect("missing application icon")
                        .clone(),
                )
                .tooltip("归档盒 · 单击展开，右键菜单")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    if event.id.as_ref() == "quit" {
                        app.exit(0);
                        return;
                    }
                    if let Some(w) = app.get_webview_window("main") {
                        let result = match event.id.as_ref() {
                            "home" => show(&w, "home"),
                            "settings" => show(&w, "settings"),
                            "toggle" => match w.is_visible() {
                                Ok(true) => w.hide(),
                                Ok(false) => show(&w, "box"),
                                Err(e) => Err(e),
                            },
                            _ => Ok(()),
                        };
                        if let Err(e) = result {
                            let _ = w.emit("archivebox:error", e.to_string());
                        }
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(w) = tray.app_handle().get_webview_window("main") {
                            if let Err(e) = show(&w, "home") {
                                let _ = w.emit("archivebox:error", e.to_string());
                            }
                        }
                    }
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop {
                paths,
                position,
                ..
            }) = event
            {
                let id = uuid::Uuid::new_v4().to_string();
                let pending = window.state::<PendingDrop>();
                if let Ok(mut slot) = pending.0.lock() {
                    *slot = Some((id.clone(), paths.clone(), std::time::Instant::now()));
                    let _ = window.emit("archivebox:drop", (id, position.x, position.y));
                };
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.hide().is_ok() {
                    api.prevent_close();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("无法启动归档盒");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expansion_stays_inside_work_area() {
        assert_eq!(bounded_axis(1211, 0, 1400, 525), 875);
        assert_eq!(bounded_axis(-100, -1920, 1920, 500), -500);
        assert_eq!(bounded_axis(-1400, -1920, 1920, 500), -1400);
        assert_eq!(bounded_axis(0, 10, 300, 500), 10);
    }
}
