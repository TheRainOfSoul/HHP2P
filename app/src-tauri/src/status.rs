//! Статус устройства в облаке Dahua — через `dahua_p2p::device_online` (без логина устройства,
//! только серийник + облако). Фоновый цикл: обход всех сохранённых устройств раз в интервал,
//! изменения отправляются на фронт событием `status_changed` (`{id, online}`).
//! Запоминаем последнее известное состояние, чтобы на старте и при `status_all` отдать его
//! сразу, без ожидания нового круга.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use dahua_p2p::Cloud;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::db::Db;
use crate::devices;

const PERIOD: Duration = Duration::from_secs(30);
/// На устройство — таймаут меньше периода, чтобы один медленный ответ не держал весь цикл.
const PER_DEVICE: Duration = Duration::from_secs(8);
/// Сколько устройств опрашиваем параллельно
const CONCURRENCY: usize = 6;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Status {
    pub online: Option<bool>,
    pub checked_at: i64,
}

#[derive(Default)]
pub struct Statuses(pub Mutex<HashMap<i64, Status>>);

fn parse_cloud(s: &str) -> Cloud {
    match s {
        "amcrest" => Cloud::Amcrest,
        _ => Cloud::Easy4ip,
    }
}

async fn probe(serial: String, cloud: Cloud) -> Option<bool> {
    tokio::time::timeout(PER_DEVICE, dahua_p2p::device_online(&serial, cloud)).await.ok()?.ok()
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let list = {
                let db = app.state::<Db>();
                devices::list_for_status(&db).unwrap_or_default()
            };
            // параллельно, с ограничением
            let mut i = 0;
            while i < list.len() {
                let chunk: Vec<_> = list.iter().skip(i).take(CONCURRENCY).cloned().collect();
                i += chunk.len();
                let futures = chunk.into_iter().map(|(id, serial, cloud)| {
                    let app = app.clone();
                    async move {
                        // DMSS-устройства живут на новом облаке — DHP2P probe их не видит и всегда вернёт false.
                        // Полный Tou probe пока не реализован, поэтому пока оставляем статус «неизвестно».
                        let online = if cloud == "dmss" { None } else { probe(serial, parse_cloud(&cloud)).await };
                        let now = crate::db::now_s();
                        let changed = match app.state::<Statuses>().0.lock() {
                            Ok(mut m) => {
                                let prev = m.get(&id).copied();
                                m.insert(id, Status { online, checked_at: now });
                                prev.map(|p| p.online != online).unwrap_or(true)
                            }
                            Err(_) => false,
                        };
                        if changed {
                            let _ = app.emit("status_changed", (id, online));
                        }
                    }
                });
                futures::future::join_all(futures).await;
            }
            tokio::time::sleep(PERIOD).await;
        }
    });
}

#[tauri::command]
pub fn status_all(st: State<'_, Statuses>) -> HashMap<i64, Status> {
    st.0.lock().map(|m| m.clone()).unwrap_or_default()
}
