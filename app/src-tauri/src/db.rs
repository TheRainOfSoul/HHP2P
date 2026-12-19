//! SQLite-хранилище HHP2P. Одна таблица `devices`. Миграция — самая прямолинейная: если
//! schema_version < CURRENT — применяем шаги по номеру версии. Пароль пока в открытом виде
//! (БД в профиле пользователя, папка защищена правами ОС); перевод на XChaCha20-Poly1305 с
//! мастер-PIN — отдельным шагом (`secrets.rs`).

use std::path::PathBuf;
use std::sync::Mutex;

use rusqlite::Connection;
use tauri::{AppHandle, Manager};

const CURRENT: i64 = 2;

pub struct Db(pub Mutex<Connection>);

impl Db {
    pub fn open(app: &AppHandle) -> Result<Db, String> {
        let dir: PathBuf = app.path().app_data_dir().map_err(|e| format!("нет папки данных приложения: {e}"))?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("не создать {}: {e}", dir.display()))?;
        let path = dir.join("devices.db");
        let conn = Connection::open(&path).map_err(|e| format!("не открыть БД {}: {e}", path.display()))?;
        conn.pragma_update(None, "journal_mode", "WAL").ok();
        conn.pragma_update(None, "foreign_keys", "ON").ok();
        migrate(&conn)?;
        Ok(Db(Mutex::new(conn)))
    }
}

fn migrate(conn: &Connection) -> Result<(), String> {
    let v: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(|e| e.to_string())?;
    if v >= CURRENT {
        return Ok(());
    }
    if v < 1 {
        conn.execute_batch(
            r#"
            CREATE TABLE devices (
              id         INTEGER PRIMARY KEY AUTOINCREMENT,
              title      TEXT    NOT NULL,
              serial     TEXT    NOT NULL DEFAULT '',
              host       TEXT    NOT NULL DEFAULT '',
              port       INTEGER NOT NULL DEFAULT 80,
              login      TEXT    NOT NULL DEFAULT 'admin',
              password   TEXT    NOT NULL DEFAULT '',
              cloud      TEXT    NOT NULL DEFAULT 'easy4ip',
              note       TEXT    NOT NULL DEFAULT '',
              created_at INTEGER NOT NULL
            );
            CREATE INDEX idx_devices_serial ON devices(serial);
            "#,
        )
        .map_err(|e| format!("миграция 1: {e}"))?;
    }
    if v < 2 {
        conn.execute_batch(
            r#"
            ALTER TABLE devices ADD COLUMN group_name TEXT NOT NULL DEFAULT '';
            CREATE INDEX idx_devices_group ON devices(group_name);
            "#,
        )
        .map_err(|e| format!("миграция 2: {e}"))?;
    }
    conn.pragma_update(None, "user_version", CURRENT).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn with<R>(db: &Db, f: impl FnOnce(&Connection) -> Result<R, rusqlite::Error>) -> Result<R, String> {
    let g = db.0.lock().map_err(|_| "БД занята".to_string())?;
    f(&g).map_err(|e| e.to_string())
}

#[allow(dead_code)] // понадобится для транзакций на шаге «импорт SmartPSS»
pub fn with_mut<R>(db: &Db, f: impl FnOnce(&mut Connection) -> Result<R, rusqlite::Error>) -> Result<R, String> {
    let mut g = db.0.lock().map_err(|_| "БД занята".to_string())?;
    f(&mut g).map_err(|e| e.to_string())
}

