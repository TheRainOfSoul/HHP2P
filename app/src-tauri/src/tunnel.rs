//! P2P-туннели к устройствам. На устройство — один туннель на порт 80: через него и родной
//! веб-интерфейс, и H5-плеер (WS на `/rtspoverwebsocket`). Живой туннель переиспользуется;
//! параллельные запросы на одно устройство ждут общего рукопожатия через gate.
//!
//! ponytail: один общий порт (80) покрывает оба сценария — отдельный туннель на RTSP (554) не нужен.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use dahua_p2p::sidecar::{SidecarOptions, SidecarTunnel};
use dahua_p2p::{profile as dh_profile, Cloud, Error as P2pError, Options, ProfileChoice, Tunnel};
use rusqlite::params;
use serde::Serialize;
use std::sync::{Arc as StdArc, Mutex as StdMutex};
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex;

use crate::dahua_http;
use crate::db::{self, Db};
use crate::devices;

/// Один активный туннель: родной DHP2P (Easy4ip/Amcrest) или sidecar через dh-fwd
/// (новое облако DMSS, устройства 2024+). Прокладка нужна, чтобы оба варианта
/// лежали в одной сессии и закрывались единым путём.
pub enum ActiveTunnel {
    Dh(Tunnel),
    Sidecar(SidecarTunnel),
}

impl ActiveTunnel {
    fn local_addr(&self) -> SocketAddr {
        match self {
            Self::Dh(t) => t.local_addr(),
            Self::Sidecar(t) => t.local_addr(),
        }
    }
    fn is_closed(&self) -> bool {
        match self {
            Self::Dh(t) => t.is_closed(),
            Self::Sidecar(t) => *t.closed().borrow(),
        }
    }
    fn kind(&self) -> &'static str {
        match self { Self::Dh(_) => "DHP2P", Self::Sidecar(_) => "sidecar/dh-fwd" }
    }
    fn close(self) {
        if let Self::Dh(t) = self { t.close(); }
    }
}

/// Активная сессия устройства: туннель + лично его прокси перед ним.
/// При `close`/replace прокси абортится через `Drop` у `ProxyHandle`.
pub struct Session {
    pub tunnel: ActiveTunnel,
    pub proxy: crate::proxy::ProxyHandle,
}

#[derive(Default)]
pub struct Tunnels {
    live: Mutex<HashMap<i64, Session>>,
    gates: std::sync::Mutex<HashMap<i64, Arc<Mutex<()>>>>,
}

impl Tunnels {
    fn gate(&self, id: i64) -> Arc<Mutex<()>> {
        self.gates.lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone()
    }
    /// Возвращает (адрес туннеля, адрес прокси) если сессия жива.
    async fn alive(&self, id: i64) -> Option<(SocketAddr, SocketAddr)> {
        let map = self.live.lock().await;
        let s = map.get(&id)?;
        if s.tunnel.is_closed() { return None; }
        Some((s.tunnel.local_addr(), s.proxy.addr))
    }
}

fn parse_cloud(s: &str) -> Cloud {
    match s {
        "amcrest" => Cloud::Amcrest,
        _ => Cloud::Easy4ip,
    }
}

fn cloud_name(c: Cloud) -> &'static str {
    match c {
        Cloud::Easy4ip => "easy4ip",
        Cloud::Amcrest => "amcrest",
    }
}

/// Открыть sidecar-туннель через dh-fwd. Профиль не закрепляем — dh-fwd сам выберет через discovery.
async fn open_sidecar(serial: &str, login: &str, password: &str, port: u16) -> Result<SidecarTunnel, P2pError> {
    let opts = SidecarOptions {
        serial: serial.to_string(),
        username: login.to_string(),
        password: password.to_string(),
        remote_port: port,
        profile: None,
        ..Default::default()
    };
    SidecarTunnel::open(opts).await
}

async fn try_open(serial: &str, login: &str, password: &str, cloud: Cloud, port: u16, log: Option<StdArc<StdMutex<Vec<String>>>>) -> Result<Tunnel, P2pError> {
    let opts = Options {
        serial: serial.to_string(),
        username: login.to_string(),
        password: password.to_string(),
        remote_port: port,
        bind: "127.0.0.1:0".parse().expect("валидный адрес"),
        cloud,
    };
    let trace: Option<dahua_p2p::Trace> = log.map(|buf| {
        let buf = buf.clone();
        StdArc::new(move |m: &str| {
            // в stderr — для dev-терминала, и в буфер — для возврата пользователю при ошибке
            eprintln!("[dh] {m}");
            if let Ok(mut b) = buf.lock() { b.push(m.to_string()); }
        }) as dahua_p2p::Trace
    });
    Tunnel::open_traced(opts, trace).await
}

/// Возвращает (адрес туннеля, адрес прокси), логин, пароль.
/// Прокси создаётся один раз на сессию устройства, при повторном вызове переиспользуется.
async fn ensure(app: &AppHandle, id: i64) -> Result<(SocketAddr, SocketAddr, String, String), String> {
    let tunnels = app.state::<Tunnels>();
    let gate = tunnels.gate(id);
    let _one = gate.lock().await;
    let (serial, login, password, cloud, port) = devices::credentials(app, id)?;
    if let Some((taddr, paddr)) = tunnels.alive(id).await {
        return Ok((taddr, paddr, login, password));
    }
    let serial = serial.trim().to_string();
    if serial.is_empty() {
        return Err("у устройства не задан серийный номер".into());
    }
    // Определяем профиль заранее (SmartPSS vs DMSS) и фиксируем в БД:
    // status.rs:61 пропускает probe при cloud=="dmss" (device_online идёт только по Easy4ip),
    // так что без этой записи DMSS-устройства висели бы в UI офлайн.
    // Параллельный опрос с общим бюджетом 4 с. Если detect_cloud упал — fallback на значение
    // из БД (ProfileChoice::Dmss для "dmss", иначе SmartPss), как было.
    let detected = dahua_p2p::auto::detect_cloud(&serial).await.ok();
    let profile = match detected.as_ref().map(|d| d.profile.name) {
        Some(n) if n == dh_profile::DMSS.name => ProfileChoice::Dmss,
        Some(_) => ProfileChoice::SmartPss,
        None if cloud == "dmss" => ProfileChoice::Dmss,
        None => ProfileChoice::SmartPss,
    };
    if id >= 0 {
        if let Some(d) = &detected {
            let want = if d.profile.name == dh_profile::DMSS.name { "dmss" } else { "easy4ip" };
            if want != cloud {
                let db = app.state::<Db>();
                if let Err(e) = db::with(&db, |c| c.execute("UPDATE devices SET cloud=? WHERE id=?", params![want, id]).map(|_| ())) {
                    eprintln!("[tunnel {id}] не удалось запомнить cloud={want}: {e}");
                }
            }
        }
    }
    // Нативный путь первым: open_with_profile с известным профилем (без повторного detect_cloud).
    // Sidecar/dh-fwd — только fallback на DeviceOffline (экзотический брокер, который Auto не знает).
    // AuthRequired/WrongCredentials и прочие — наружу как есть.
    // trace: лог рукопожатия в stderr — без него при обрыве виден только финальный Error.
    let trace: dahua_p2p::Trace = StdArc::new(move |m: &str| eprintln!("[tunnel {id} dh] {m}"));
    let active = match dahua_p2p::open_with_profile(profile, &serial, &login, &password, port, Some(trace)).await {
        Ok(t) => ActiveTunnel::Dh(t),
        Err(P2pError::DeviceOffline) => {
            eprintln!("[tunnel {id}] нативный профиль → DeviceOffline, пробую sidecar/dh-fwd");
            match open_sidecar(&serial, &login, &password, port).await {
                Ok(t) => ActiveTunnel::Sidecar(t),
                Err(se) => return Err(format!("устройство не в сети; dh-fwd тоже не поднялся: {se}")),
            }
        }
        Err(e) => return Err(e.to_string()),
    };
    let taddr = active.local_addr();
    eprintln!("[tunnel {id}] {} открыт на {taddr}", active.kind());
    // поднимаем прокси сразу — он нужен и для «Веб-интерфейса», и как iframe на мобилке
    let proxy = crate::proxy::spawn(taddr, login.clone(), password.clone()).await?;
    let paddr = proxy.addr;
    let session = Session { tunnel: active, proxy };
    let mut map = tunnels.live.lock().await;
    if let Some(old) = map.remove(&id) {
        old.tunnel.close(); // прокси сам абортнется через Drop
    }
    map.insert(id, session);
    Ok((taddr, paddr, login, password))
}

async fn close_one(app: &AppHandle, id: i64) {
    let tunnels = app.state::<Tunnels>();
    let removed = tunnels.live.lock().await.remove(&id);
    if let Some(s) = removed {
        s.tunnel.close(); // proxy закроется через Drop у ProxyHandle
    }
}

#[derive(Serialize)]
pub struct DeviceLink {
    /// Прямой P2P-туннель на 80: WS-поток H5-плеера и все серверные CGI (digest работает прозрачно).
    pub address: String,
    /// HTTP-прокси перед туннелем: убирает X-Frame-Options/CSP в ответах, чтобы родная веб-страница
    /// Dahua открывалась в iframe. Не использовать для WS/API — только как `iframe src`.
    pub web_address: String,
    pub login: String,
    pub channels: Vec<dahua_http::Channel>,
}

/// Открыть (или переиспользовать) туннель и вернуть локальный `127.0.0.1:port` + вход + каналы NVR.
/// Таймаут всей операции — 25 с (dahua-p2p сам ограничивает рукопожатие 20 с + запрос каналов).
#[tauri::command]
pub async fn open_device(app: AppHandle, id: i64) -> Result<DeviceLink, String> {
    // Предпроверка пустых учётных данных — отдельный короткий SELECT, чтобы не тратить 45 с
    // на туннель, когда очевидно нечем авторизоваться.
    {
        let (_s, l, p, _c, _port) = devices::credentials(&app, id)?;
        if l.trim().is_empty() {
            return Err("У устройства не задан логин. Нажмите «Изменить» и введите учётные данные.".into());
        }
        if p.is_empty() {
            return Err("У устройства не задан пароль. Нажмите «Изменить» и введите учётные данные.".into());
        }
    }
    let (taddr, paddr, login, password) = match tokio::time::timeout(Duration::from_secs(45), ensure(&app, id)).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            eprintln!("[open_device {id}] ensure failed: {e}");
            return Err(e);
        }
        Err(_) => {
            eprintln!("[open_device {id}] timeout after 45s");
            return Err("Превышено время ожидания подключения. Устройство не отвечает в облаке.".into());
        }
    };
    // Каналы — по возможности. 401 на CGI не прерывает открытие: H5-плеер шлёт креды сам через WS.
    let base = format!("http://{taddr}");
    let channels = dahua_http::channels(&base, &login, &password)
        .await
        .unwrap_or_else(|_| vec![dahua_http::Channel { number: 1, name: "Канал 1".into() }]);
    Ok(DeviceLink { address: taddr.to_string(), web_address: paddr.to_string(), login, channels })
}

#[tauri::command]
pub async fn close_device(app: AppHandle, id: i64) {
    close_one(&app, id).await;
    if id < 0 {
        let st = app.state::<crate::adhoc::AdhocState>();
        crate::adhoc::drop_entry(&st, id);
    }
}

/// Пароль устройства — для того, чтобы передать в H5-плеер в веб-страницу (невидим снаружи приложения).
#[tauri::command]
pub fn device_password(app: AppHandle, id: i64) -> Result<String, String> {
    let (_s, _l, p, _c, _port) = devices::credentials(&app, id)?;
    Ok(p)
}

/// Диагностика подключения: делает рукопожатие в обоих облаках, возвращает лог шагов и исход.
/// Не меняет состояние туннелей — всегда закрывает временные.
#[tauri::command]
pub async fn test_device(app: AppHandle, id: i64) -> Result<String, String> {
    let (serial, login, password, cloud_s, port) = devices::credentials(&app, id)?;
    let serial = serial.trim().to_string();
    if serial.is_empty() { return Err("не задан серийный номер".into()); }
    if login.trim().is_empty() { return Err("не задан логин".into()); }
    if password.is_empty() { return Err("не задан пароль".into()); }
    let primary = parse_cloud(&cloud_s);
    let secondary = match primary { Cloud::Easy4ip => Cloud::Amcrest, Cloud::Amcrest => Cloud::Easy4ip };
    let mut out = String::new();
    // диагностика «мусорных» символов в полях: пробелы, табы, перевод строк, не-ASCII
    let analyze = |label: &str, s: &str| {
        let non_ascii = s.chars().any(|c| !c.is_ascii());
        let has_ws_edges = s != s.trim();
        let hex_head: String = s.as_bytes().iter().take(2).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
        let hex_tail: String = s.as_bytes().iter().rev().take(2).rev().collect::<Vec<_>>().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
        format!("{label}: длина {}, нач.байты [{hex_head}], кон.байты [{hex_tail}]{}{}\n",
            s.len(),
            if has_ws_edges { " ⚠ есть пробелы по краям" } else { "" },
            if non_ascii { " ⚠ не-ASCII символы" } else { "" })
    };
    out.push_str(&format!("серийный: {serial}\n"));
    out.push_str(&analyze("логин", &login));
    out.push_str(&analyze("пароль", &password));
    out.push_str("\n");
    for cloud in [primary, secondary] {
        out.push_str(&format!("=== облако: {} ===\n", cloud_name(cloud)));
        let log = StdArc::new(StdMutex::new(Vec::<String>::new()));
        let r = tokio::time::timeout(Duration::from_secs(25), try_open(&serial, &login, &password, cloud, port, Some(log.clone()))).await;
        for line in log.lock().map(|b| b.clone()).unwrap_or_default() {
            out.push_str(&format!("  {line}\n"));
        }
        match r {
            Ok(Ok(t)) => { out.push_str("  ИТОГ: туннель открыт ✓\n\n"); t.close(); }
            Ok(Err(e)) => out.push_str(&format!("  ИТОГ: {e}\n\n")),
            Err(_) => out.push_str("  ИТОГ: таймаут 25 с\n\n"),
        }
    }
    Ok(out)
}

/// Веб-интерфейс теперь всегда открывается как вкладка в viewer через iframe+прокси
/// (одинаково для ПК и мобилки). Отдельного окна WebView2 нет (ломался HRESULT 0x8007139F).
/// Команда оставлена для обратной совместимости фронта.
#[tauri::command]
pub async fn open_device_web(_app: AppHandle, _id: i64) -> Result<(), String> {
    Err("веб-интерфейс открывается во вкладке Viewer".into())
}

/// Бэкап конфига устройства в файл `path`. Туннель и прокси переиспользуются.
#[tauri::command]
pub async fn config_export(app: AppHandle, id: i64, path: String) -> Result<(), String> {
    let (taddr, _p, login, password) = ensure(&app, id).await?;
    let base = format!("http://{taddr}");
    let bytes = dahua_http::config_export(&base, &login, &password).await?;
    tokio::fs::write(&path, &bytes).await.map_err(|e| format!("не записать {path}: {e}"))?;
    Ok(())
}

/// Восстановить конфиг из файла `path`. Устройство перезагрузится.
#[tauri::command]
pub async fn config_import(app: AppHandle, id: i64, path: String) -> Result<String, String> {
    let bytes = tokio::fs::read(&path).await.map_err(|e| format!("не прочитать {path}: {e}"))?;
    if bytes.len() < 64 {
        return Err("файл конфига слишком маленький".into());
    }
    let (taddr, _p, login, password) = ensure(&app, id).await?;
    let base = format!("http://{taddr}");
    dahua_http::config_import(&base, &login, &password, &bytes).await
}
