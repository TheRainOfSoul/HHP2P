//! Одноразовые подключения без записи в БД. Пользователь вводит серийник+логин+пароль,
//! получает отрицательный виртуальный id — остальные команды (`open_device`, `device_password`,
//! `close_device`) работают с ним как с обычным устройством благодаря ветке `id < 0` в
//! `devices::credentials`. При `close_device(id)` креды удаляются из памяти.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

use serde::Deserialize;
use tauri::State;

pub struct AdhocState {
    creds: Mutex<HashMap<i64, Entry>>,
    next: AtomicI64,
}

impl Default for AdhocState {
    fn default() -> Self {
        Self { creds: Mutex::new(HashMap::new()), next: AtomicI64::new(-1) }
    }
}

#[derive(Clone)]
pub struct Entry {
    pub serial: String,
    pub login: String,
    pub password: String,
    pub port: u16,
    pub title: String,
}

#[derive(Deserialize)]
pub struct AdhocInput {
    pub serial: String,
    #[serde(default = "default_login")]
    pub login: String,
    pub password: String,
    #[serde(default = "default_port")]
    pub port: u16,
}
fn default_login() -> String { "admin".into() }
fn default_port() -> u16 { 80 }

/// Регистрирует одноразовые креды и возвращает отрицательный виртуальный id.
#[tauri::command]
pub fn register_adhoc(input: AdhocInput, state: State<'_, AdhocState>) -> Result<AdhocHandle, String> {
    let serial = input.serial.trim();
    if serial.is_empty() { return Err("укажите серийный номер".into()); }
    if !serial.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("серийный номер — только латинские буквы и цифры".into());
    }
    let login = input.login.trim();
    if login.is_empty() { return Err("укажите логин".into()); }
    if input.password.is_empty() { return Err("укажите пароль".into()); }
    if input.port == 0 { return Err("порт должен быть от 1 до 65535".into()); }
    let id = state.next.fetch_sub(1, Ordering::Relaxed);
    let title = format!("Быстрое подключение · {serial}");
    state.creds.lock().unwrap_or_else(|e| e.into_inner()).insert(id, Entry {
        serial: serial.to_string(),
        login: login.to_string(),
        password: input.password.clone(),
        port: input.port,
        title: title.clone(),
    });
    Ok(AdhocHandle { id, title, serial: serial.to_string() })
}

#[derive(serde::Serialize)]
pub struct AdhocHandle {
    pub id: i64,
    pub title: String,
    pub serial: String,
}

/// Креды для открытия туннеля. Cloud всегда "easy4ip" — `ensure` всё равно уточнит через `detect_cloud`.
pub fn credentials(state: &State<'_, AdhocState>, id: i64) -> Option<(String, String, String, String, u16)> {
    let map = state.creds.lock().unwrap_or_else(|e| e.into_inner());
    let e = map.get(&id)?;
    Some((e.serial.clone(), e.login.clone(), e.password.clone(), "easy4ip".into(), e.port))
}

/// (title, serial) для отображения в viewer.
pub fn meta(state: &State<'_, AdhocState>, id: i64) -> Option<(String, String)> {
    let map = state.creds.lock().unwrap_or_else(|e| e.into_inner());
    let e = map.get(&id)?;
    Some((e.title.clone(), e.serial.clone()))
}

#[tauri::command]
pub fn adhoc_meta(state: State<'_, AdhocState>, id: i64) -> Result<(String, String), String> {
    meta(&state, id).ok_or_else(|| "одноразовое подключение истекло".into())
}

pub fn drop_entry(state: &State<'_, AdhocState>, id: i64) {
    state.creds.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
}
