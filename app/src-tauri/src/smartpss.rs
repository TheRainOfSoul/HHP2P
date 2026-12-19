//! Импорт устройств из `device.xml` SmartPSS Lite (формат `<DeviceManager version="2.0">`).
//! Разбор — регексп по плоскому формату (без XML-парсера); пароли из файла не импортируются
//! (их придётся задать вручную). Стабильный ключ — `domain` (серийник для P2P или IP для LAN).

use regex_lite::Regex;
use rusqlite::params;
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::db::{self, Db};

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub created: Vec<String>,  // названия
    pub updated: Vec<String>,
    pub skipped: usize,
    pub errors: Vec<String>,
}

struct Parsed {
    name: String,
    domain: String,
    p2p: bool,       // connect == 19 → P2P по серийнику
    username: String,
}

fn decode(s: &str) -> String {
    // в XML-атрибутах &amp; должен декодироваться последним, иначе двойное
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn parse_xml(xml: &str) -> Vec<Parsed> {
    let tag = Regex::new(r#"<Device\b[^>]*>"#).expect("ре");
    let attr = |t: &str, key: &str| -> String {
        let re = Regex::new(&format!(r#"\b{key}="([^"]*)""#)).ok();
        re.and_then(|r| r.captures(t).map(|c| decode(&c[1]))).unwrap_or_default()
    };
    tag.find_iter(xml)
        .map(|m| {
            let t = m.as_str();
            let connect: i64 = attr(t, "connect").parse().unwrap_or(0);
            Parsed {
                name: attr(t, "name"),
                domain: attr(t, "domain"),
                p2p: connect == 19,
                username: attr(t, "username"),
            }
        })
        .collect()
}

/// Прочитать файл и применить: новые устройства заводим с пустым паролем, уже знакомые — обновляем
/// серийник/IP/логин (пароль не трогаем). Ключ — `domain`.
#[tauri::command]
pub async fn import_smartpss(app: AppHandle, path: String) -> Result<ImportReport, String> {
    let bytes = tokio::fs::read(&path).await.map_err(|e| format!("не прочитать {path}: {e}"))?;
    let xml = String::from_utf8_lossy(&bytes).into_owned();
    let parsed = parse_xml(&xml);
    if parsed.is_empty() {
        return Err("в файле нет устройств (это точно device.xml из SmartPSS Lite?)".into());
    }
    let db = app.state::<Db>();
    apply(&db, parsed)
}

fn apply(db: &State<'_, Db>, parsed: Vec<Parsed>) -> Result<ImportReport, String> {
    let mut report = ImportReport { created: vec![], updated: vec![], skipped: 0, errors: vec![] };
    let now = db::now_s();
    db::with_mut(db, |c| {
        let tx = c.transaction()?;
        for p in &parsed {
            let domain = p.domain.trim();
            if domain.is_empty() {
                report.skipped += 1;
                continue;
            }
            // стабильный ключ: ищем по serial или host
            let found: Option<i64> = tx
                .query_row("SELECT id FROM devices WHERE serial=? OR host=? LIMIT 1", params![domain, domain], |r| r.get(0))
                .ok();
            let (serial, host, port) = if p.p2p { (domain.to_string(), String::new(), 80i64) } else { (String::new(), domain.to_string(), 80i64) };
            let login = if p.username.trim().is_empty() { "admin".to_string() } else { p.username.trim().to_string() };
            let title = if p.name.trim().is_empty() { domain.to_string() } else { p.name.trim().to_string() };
            if let Some(id) = found {
                tx.execute(
                    "UPDATE devices SET serial=?, host=?, port=?, login=? WHERE id=?",
                    params![serial, host, port, login, id],
                )?;
                report.updated.push(title);
            } else {
                tx.execute(
                    "INSERT INTO devices(title, serial, host, port, login, password, cloud, note, created_at)
                     VALUES(?,?,?,?,?,?,?,?,?)",
                    params![title, serial, host, port, login, "", "easy4ip", "", now],
                )?;
                report.created.push(p.name.clone());
            }
        }
        tx.commit()?;
        Ok(())
    })?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_smartpss_devices() {
        let xml = r#"<?xml version="1.0"?>
<DeviceManager version="2.0">
  <Device name="Кафе" domain="4A05ABCDE" connect="19" username="admin"/>
  <Device name="Склад" domain="192.168.1.108" connect="1" username="user1"/>
  <Device name="" domain="" connect="19" username=""/>
  <Device name="Со &amp; знаком" domain="4A05XYZ" connect="19" username="admin"/>
</DeviceManager>"#;
        let p = parse_xml(xml);
        assert_eq!(p.len(), 4);
        assert_eq!(p[0].name, "Кафе");
        assert_eq!(p[0].domain, "4A05ABCDE");
        assert!(p[0].p2p);
        assert!(!p[1].p2p);
        assert_eq!(p[3].name, "Со & знаком");
    }
}
