//! HTTP CGI устройств Dahua через Digest-авторизацию (RFC 2617, MD5, qop=auth).
//! В HHP2P используем только `channels` — число и названия каналов NVR для мультиэкрана.
//! Снимки, диски и архив добавим по мере нужды.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use serde::Serialize;

/// Канал регистратора (камеры — с 1)
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Channel {
    pub number: u32,
    pub name: String,
}

/// Один общий HTTP-клиент на всё приложение: разогрев TLS/resolver только раз,
/// внутри — pool коннектов. Таймаут задаём per-request через `.timeout()`.
static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .pool_idle_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(4)
        .build()
        .expect("валидная конфигурация HTTP-клиента")
});

fn param(header: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let at = header.match_indices(&needle).find(|(i, _)| *i == 0 || header[..*i].ends_with([' ', ',']))?.0 + needle.len();
    let rest = &header[at..];
    if let Some(stripped) = rest.strip_prefix('"') {
        stripped.split('"').next().map(str::to_string)
    } else {
        rest.split([',', ' ']).next().map(str::to_string)
    }
}

fn digest(challenge: &str, user: &str, password: &str, method: &str, uri: &str, cnonce: &str) -> Option<String> {
    let realm = param(challenge, "realm")?;
    let nonce = param(challenge, "nonce")?;
    let md5 = |s: String| format!("{:x}", md5::compute(s.as_bytes()));
    let algo = param(challenge, "algorithm").unwrap_or_else(|| "MD5".into());
    // RFC 7616: MD5-sess пересчитывает HA1 с nonce+cnonce
    let ha1_base = md5(format!("{user}:{realm}:{password}"));
    let ha1 = if algo.eq_ignore_ascii_case("MD5-sess") {
        md5(format!("{ha1_base}:{nonce}:{cnonce}"))
    } else {
        ha1_base
    };
    let ha2 = md5(format!("{method}:{uri}"));
    let opaque = param(challenge, "opaque").map(|o| format!(", opaque=\"{o}\"")).unwrap_or_default();
    let algo_h = if algo.eq_ignore_ascii_case("MD5-sess") { ", algorithm=MD5-sess" } else { "" };
    Some(if param(challenge, "qop").is_some_and(|q| q.split(',').any(|q| q.trim() == "auth")) {
        let nc = "00000001";
        let response = md5(format!("{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}"));
        format!(r#"Digest username="{user}", realm="{realm}", nonce="{nonce}", uri="{uri}"{algo_h}, qop=auth, nc={nc}, cnonce="{cnonce}", response="{response}"{opaque}"#)
    } else {
        let response = md5(format!("{ha1}:{nonce}:{ha2}"));
        format!(r#"Digest username="{user}", realm="{realm}", nonce="{nonce}", uri="{uri}"{algo_h}, response="{response}"{opaque}"#)
    })
}

fn rand_hex16() -> String {
    format!("{:016x}", rand::random::<u64>())
}

async fn fetch(base: &str, path: &str, user: &str, password: &str) -> Result<Vec<u8>, String> {
    fetch_with_timeout(base, path, user, password, 8).await
}

async fn fetch_with_timeout(base: &str, path: &str, user: &str, password: &str, secs: u64) -> Result<Vec<u8>, String> {
    let url = format!("{base}{path}");
    let to = Duration::from_secs(secs);
    let first = HTTP.get(&url).timeout(to).send().await.map_err(|_| "устройство не отвечает".to_string())?;
    let resp = if first.status() == reqwest::StatusCode::UNAUTHORIZED {
        let challenge = first
            .headers()
            .get_all("www-authenticate")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.trim_start().starts_with("Digest"))
            .unwrap_or("")
            .to_string();
        let auth = digest(&challenge, user, password, "GET", path, &rand_hex16()).ok_or("устройство не приняло вход")?;
        HTTP.get(&url).timeout(to).header("Authorization", auth).send().await.map_err(|_| "устройство не отвечает".to_string())?
    } else {
        first
    };
    match resp.status().as_u16() {
        200 => resp.bytes().await.map(|b| b.to_vec()).map_err(|_| "устройство не ответило".to_string()),
        401 => Err("неверный логин или пароль устройства".into()),
        c => Err(format!("устройство ответило ошибкой {c}")),
    }
}

async fn get(base: &str, path: &str, user: &str, password: &str) -> Result<String, String> {
    let b = fetch(base, path, user, password).await?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// POST/PUT с телом и Digest: лёгкий GET за вызовом, потом один запрос с телом.
/// Тело в `Arc<Vec<u8>>` — повторы не копируют мегабайты.
async fn request(method: &str, base: &str, path: &str, user: &str, password: &str, body: (Vec<u8>, &str)) -> Result<(u16, Vec<u8>), String> {
    let (data, content_type) = body;
    let data = Arc::<Vec<u8>>::new(data);
    let long = data.len() > 1_000_000;
    let to = Duration::from_secs(if long { 900 } else { 30 });
    let url = format!("{base}{path}");
    let m = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| "неверный метод".to_string())?;
    // body строит новый RequestBuilder на каждый вызов, но тело берётся из Arc — без deep-copy
    let send = |auth: Option<String>| {
        let body = reqwest::Body::from(data.as_ref().clone());
        let mut req = HTTP.request(m.clone(), &url).timeout(to).header("Content-Type", content_type).body(body);
        if let Some(a) = auth {
            req = req.header("Authorization", a);
        }
        req.send()
    };
    let challenge_of = |r: &reqwest::Response| -> String {
        r.headers().get_all("www-authenticate").iter().filter_map(|v| v.to_str().ok()).find(|v| v.trim_start().starts_with("Digest")).unwrap_or("").to_string()
    };
    let with_auth = |challenge: &str| digest(challenge, user, password, method, path, &rand_hex16()).ok_or_else(|| "устройство не приняло вход".to_string());
    let probe = HTTP.get(&url).timeout(to).send().await.map_err(|_| "устройство не отвечает".to_string())?;
    let resp = if probe.status() == reqwest::StatusCode::UNAUTHORIZED {
        send(Some(with_auth(&challenge_of(&probe))?)).await.map_err(|_| "устройство не отвечает".to_string())?
    } else {
        let r = send(None).await.map_err(|_| "устройство не отвечает".to_string())?;
        if r.status() == reqwest::StatusCode::UNAUTHORIZED {
            send(Some(with_auth(&challenge_of(&r))?)).await.map_err(|_| "устройство не отвечает".to_string())?
        } else {
            r
        }
    };
    let code = resp.status().as_u16();
    if code == 401 {
        return Err("неверный пароль устройства".into());
    }
    Ok((code, resp.bytes().await.map(|b| b.to_vec()).unwrap_or_default()))
}

/// Бэкап конфигурации Dahua: `/cgi-bin/configFileExport.backup`. Проверяем, что не HTML-страница и объём разумный.
pub async fn config_export(base: &str, user: &str, password: &str) -> Result<Vec<u8>, String> {
    let bytes = fetch_with_timeout(base, "/cgi-bin/configFileExport.backup", user, password, 120).await?;
    if bytes.len() < 64 {
        return Err("устройство не отдало конфигурацию (возможно, другой формат на этой прошивке)".into());
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(64)]).to_lowercase();
    if head.contains("<html") || head.contains("<!doctype") {
        return Err("вместо конфигурации пришла веб-страница — проверьте логин/пароль и модель".into());
    }
    Ok(bytes)
}

/// Восстановление конфигурации: multipart POST. После импорта устройство перезагружается.
pub async fn config_import(base: &str, user: &str, password: &str, data: &[u8]) -> Result<String, String> {
    let boundary = format!("----hhp2p{}", rand_hex16());
    let mut body: Vec<u8> = Vec::with_capacity(data.len() + 256);
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"config\"; filename=\"config.backup\"\r\nContent-Type: application/octet-stream\r\n\r\n").as_bytes());
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let ct = format!("multipart/form-data; boundary={boundary}");
    let (code, resp) = request("POST", base, "/cgi-bin/configFileImport.backup", user, password, (body, &ct)).await?;
    let txt = String::from_utf8_lossy(&resp).to_lowercase();
    if (200..300).contains(&code) && !txt.contains("error") && !txt.contains("fail") {
        Ok("конфигурация загружена — устройство перезагрузится".into())
    } else {
        Err(format!("устройство отклонило конфиг (код {code}) — возможно, другой формат/прошивка"))
    }
}

fn value<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    body.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('=').map(str::trim))
}

/// `table.ChannelTitle[0].Name=Вход` → `(1, "Вход")` (номер — с 1)
fn titles(body: &str) -> Vec<(u32, String)> {
    body.lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("table.ChannelTitle[")?;
            let (idx, tail) = rest.split_once(']')?;
            let name = tail.strip_prefix(".Name=")?;
            Some((idx.parse::<u32>().ok()? + 1, name.trim().to_string()))
        })
        .collect()
}

/// Каналы устройства: число из `getProductDefinition` / `devVideoInput`, названия — `ChannelTitle`.
/// Не вышло — хотя бы по названиям; совсем ничего — один канал (это камера, а не NVR).
pub async fn channels(base: &str, user: &str, password: &str) -> Result<Vec<Channel>, String> {
    let count = match get(base, "/cgi-bin/magicBox.cgi?action=getProductDefinition&name=MaxRemoteInputChannels", user, password).await {
        Ok(b) => value(&b, "table.MaxRemoteInputChannels").and_then(|v| v.parse::<u32>().ok()).filter(|&n| n > 0),
        Err(e) if e.contains("логин") => return Err(e),
        Err(_) => None,
    };
    let count = match count {
        Some(n) => Some(n),
        None => get(base, "/cgi-bin/devVideoInput.cgi?action=getCollect", user, password)
            .await
            .ok()
            .and_then(|b| value(&b, "result").and_then(|v| v.parse::<u32>().ok()))
            .filter(|&n| n > 0),
    };
    let names = get(base, "/cgi-bin/configManager.cgi?action=getConfig&name=ChannelTitle", user, password).await.map(|b| titles(&b)).unwrap_or_default();
    let by_names = names.iter().map(|(n, _)| *n).max().unwrap_or(0);
    let count = count.unwrap_or(0).max(by_names).clamp(1, 64);
    Ok((1..=count)
        .map(|n| Channel {
            number: n,
            name: names
                .iter()
                .find(|(i, _)| *i == n)
                .map(|(_, s)| s.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Канал {n}")),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_parses_challenge() {
        let ch = r#"Digest realm="DH", nonce="abc", qop="auth""#;
        let h = digest(ch, "admin", "p@ss", "GET", "/x", "beef").unwrap();
        assert!(h.contains(r#"username="admin""#));
        assert!(h.contains(r#"realm="DH""#));
        assert!(h.contains(r#"nonce="abc""#));
        assert!(h.contains("qop=auth"));
        assert!(h.contains(r#"response=""#));
    }

    #[test]
    fn titles_parse_channeltitle_rows() {
        let body = "table.ChannelTitle[0].Name=Вход\ntable.ChannelTitle[2].Name=Склад\njunk\n";
        assert_eq!(titles(body), vec![(1, "Вход".into()), (3, "Склад".into())]);
    }
}
