//! CRUD по устройствам Dahua. Пароль пока в открытом виде (см. db.rs).
//! Облако: `easy4ip` (по умолчанию) | `amcrest`. Серийник — ASCII alnum, HHP2P идёт через P2P;
//! поле `host` оставлено на будущее для LAN-режима (пока не используется в туннеле).

use rusqlite::{params, Row};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::{self, Db};

#[derive(Debug, Clone, Serialize)]
pub struct Device {
    pub id: i64,
    pub title: String,
    pub serial: String,
    pub host: String,
    pub port: i64,
    pub login: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub password: String, // пустой при list, непустой только при get-one (пока не нужен)
    pub cloud: String,
    pub note: String,
    #[serde(rename = "group")]
    pub group_name: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceInput {
    pub title: String,
    pub serial: String,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: i64,
    #[serde(default = "default_login")]
    pub login: String,
    pub password: String,
    #[serde(default)]
    pub note: String,
    #[serde(default, rename = "group")]
    pub group_name: String,
}

fn default_port() -> i64 { 80 }
fn default_login() -> String { "admin".into() }

fn row_to_device(r: &Row) -> rusqlite::Result<Device> {
    Ok(Device {
        id: r.get(0)?,
        title: r.get(1)?,
        serial: r.get(2)?,
        host: r.get(3)?,
        port: r.get(4)?,
        login: r.get(5)?,
        password: String::new(), // наружу не отдаём
        cloud: r.get(6)?,
        note: r.get(7)?,
        group_name: r.get(8)?,
        created_at: r.get(9)?,
    })
}

const SELECT: &str = "SELECT id, title, serial, host, port, login, cloud, note, group_name, created_at FROM devices";

fn validate(i: &DeviceInput) -> Result<(), String> {
    let title = i.title.trim();
    if title.is_empty() { return Err("укажите название устройства".into()); }
    let serial = i.serial.trim();
    if serial.is_empty() { return Err("укажите серийный номер (P2P)".into()); }
    if !serial.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("серийный номер — только латинские буквы и цифры".into());
    }
    if i.port <= 0 || i.port > 65535 { return Err("порт должен быть от 1 до 65535".into()); }
    Ok(())
}

#[tauri::command]
pub fn list_devices(db: State<'_, Db>) -> Result<Vec<Device>, String> {
    db::with(&db, |c| {
        let mut st = c.prepare(&format!("{SELECT} ORDER BY created_at DESC, id DESC"))?;
        let rows = st.query_map([], row_to_device)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

#[tauri::command]
pub fn add_device(db: State<'_, Db>, input: DeviceInput) -> Result<Device, String> {
    validate(&input)?;
    let now = db::now_s();
    let id = db::with(&db, |c| {
        c.execute(
            // cloud='easy4ip' по умолчанию; при первом успешном sidecar туннель сам перепишет на 'dmss'
            "INSERT INTO devices(title, serial, host, port, login, password, cloud, note, group_name, created_at)
             VALUES(?,?,?,?,?,?,'easy4ip',?,?,?)",
            params![
                input.title.trim(), input.serial.trim(), input.host.trim(),
                input.port, input.login.trim(), input.password, input.note, input.group_name.trim(), now
            ],
        )?;
        Ok(c.last_insert_rowid())
    })?;
    get(db, id)
}

#[tauri::command]
pub fn update_device(db: State<'_, Db>, id: i64, input: DeviceInput) -> Result<Device, String> {
    validate(&input)?;
    // пустое поле пароля в форме = «не менять»: иначе кнопка «Сохранить» затирает рабочий пароль
    // cloud в UPDATE не трогаем: memoize DMSS/sidecar живёт в этой колонке и правится из tunnel.rs
    db::with(&db, |c| {
        let n = if input.password.is_empty() {
            c.execute(
                "UPDATE devices SET title=?, serial=?, host=?, port=?, login=?, note=?, group_name=? WHERE id=?",
                params![
                    input.title.trim(), input.serial.trim(), input.host.trim(),
                    input.port, input.login.trim(), input.note, input.group_name.trim(), id
                ],
            )?
        } else {
            c.execute(
                "UPDATE devices SET title=?, serial=?, host=?, port=?, login=?, password=?, note=?, group_name=? WHERE id=?",
                params![
                    input.title.trim(), input.serial.trim(), input.host.trim(),
                    input.port, input.login.trim(), input.password, input.note, input.group_name.trim(), id
                ],
            )?
        };
        if n == 0 { return Err(rusqlite::Error::QueryReturnedNoRows); }
        Ok(())
    })?;
    get(db, id)
}

#[tauri::command]
pub fn delete_device(db: State<'_, Db>, id: i64) -> Result<(), String> {
    db::with(&db, |c| {
        c.execute("DELETE FROM devices WHERE id=?", params![id])?;
        Ok(())
    })
}

fn get(db: State<'_, Db>, id: i64) -> Result<Device, String> {
    db::with(&db, |c| c.query_row(&format!("{SELECT} WHERE id=?"), params![id], row_to_device))
        .map_err(|e| if e.contains("no rows") { "устройство не найдено".into() } else { e })
}

/// Экспорт списка устройств в JSON-файл. Пароли НЕ сохраняются — файл можно безопасно
/// отправлять коллеге или бэкапить. Для импорта обратно пароль задаётся вручную.
#[tauri::command]
pub async fn export_devices(db: State<'_, Db>, path: String) -> Result<usize, String> {
    let list = db::with(&db, |c| {
        let mut st = c.prepare(&format!("{SELECT} ORDER BY created_at DESC, id DESC"))?;
        let rows = st.query_map([], row_to_device)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })?;
    let json = serde_json::to_string_pretty(&serde_json::json!({
        "app": "HHP2P",
        "version": 1,
        "exported_at": db::now_s(),
        "devices": list,
    })).map_err(|e| format!("ошибка сериализации: {e}"))?;
    tokio::fs::write(&path, json).await.map_err(|e| format!("не записать {path}: {e}"))?;
    Ok(list.len())
}

/// Поиск Dahua в LAN: broadcast DHIP ~5 секунд. Возвращает кандидатов (serial/name/ip/mac).
/// Пароль задаётся вручную в форме — получать его по discovery нечем.
#[tauri::command]
pub async fn discover_lan() -> Result<Vec<crate::discover::Found>, String> {
    // блокирующий UDP-loop — в отдельный поток, чтобы не вешать async-рантайм
    tokio::task::spawn_blocking(crate::discover::search)
        .await
        .map_err(|e| format!("поток поиска упал: {e}"))
}

/// Список непустых групп из devices — для автокомплита в форме и фильтра в списке.
#[tauri::command]
pub fn list_groups(db: State<'_, Db>) -> Result<Vec<String>, String> {
    db::with(&db, |c| {
        let mut st = c.prepare("SELECT DISTINCT group_name FROM devices WHERE group_name != '' ORDER BY group_name")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

/// Серийник и облако всех сохранённых устройств — для цикла статуса.
pub fn list_for_status(db: &Db) -> Result<Vec<(i64, String, String)>, String> {
    db::with(db, |c| {
        let mut st = c.prepare("SELECT id, serial, cloud FROM devices WHERE serial != ''")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

/// Пароль устройства — только серверная сторона (для туннеля и CGI).
/// Логин и пароль триммятся: при copy-paste из менеджера паролей часто прилипает перевод строки
/// или пробел, и тогда MD5-ключ авторизации Dahua не сходится.
/// Возвращает (serial, login, password, cloud, port). Port — в `u16` для прямой
/// передачи в `dahua_p2p::open_with_profile`; значения из БД уже провалидированы в `validate`.
/// id < 0 = одноразовое подключение из `AdhocState` (БД не трогаем).
pub fn credentials(app: &tauri::AppHandle, id: i64) -> Result<(String, String, String, String, u16), String> {
    use tauri::Manager;
    if id < 0 {
        let st = app.state::<crate::adhoc::AdhocState>();
        return crate::adhoc::credentials(&st, id)
            .ok_or_else(|| "одноразовое подключение истекло, подключитесь заново".into());
    }
    let db = app.state::<Db>();
    db::with(&db, |c| {
        c.query_row(
            "SELECT serial, login, password, cloud, port FROM devices WHERE id=?",
            params![id],
            |r| Ok((
                r.get::<_, String>(0)?.trim().to_string(),
                r.get::<_, String>(1)?.trim().to_string(),
                r.get::<_, String>(2)?.trim().to_string(),
                r.get::<_, String>(3)?,
                // validate ограничивает 1..=65535, но на старых БД клампим на всякий случай
                r.get::<_, i64>(4)?.clamp(1, 65535) as u16,
            )),
        )
    })
    .map_err(|e| if e.contains("no rows") { "устройство не найдено".into() } else { e })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(title: &str, serial: &str) -> DeviceInput {
        DeviceInput {
            title: title.into(), serial: serial.into(),
            host: String::new(), port: 80, login: "admin".into(), password: "x".into(),
            note: String::new(), group_name: String::new(),
        }
    }

    #[test]
    fn validate_rejects_bad_inputs() {
        assert!(validate(&input("", "ABC123")).is_err(), "пустое имя");
        assert!(validate(&input("x", "")).is_err(), "пустой серийник");
        assert!(validate(&input("x", "ABC/../123")).is_err(), "серийник с символами");
        assert!(validate(&input("x", "русский")).is_err(), "кириллица в серийнике");
        let mut bad_port = input("x", "ABC123");
        bad_port.port = 0; assert!(validate(&bad_port).is_err(), "порт 0");
        bad_port.port = 70000; assert!(validate(&bad_port).is_err(), "порт > 65535");
    }

    #[test]
    fn validate_accepts_normal_input() {
        assert!(validate(&input("Склад", "4A05ABCDE")).is_ok());
    }
}
