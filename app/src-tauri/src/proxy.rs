//! Локальный HTTP-прокси перед P2P-туннелем. Задачи:
//! 1. Вырезает из ответа устройства `X-Frame-Options`, `Content-Security-Policy`,
//!    `Strict-Transport-Security` и форсирует `Connection: close` — иначе родная веб-страница
//!    Dahua не показывается в iframe. HSTS особенно опасен: WebView2 его кэширует для
//!    127.0.0.1 и после первого открытия апгрейдит http → https на всех портах localhost.
//! 2. Если ответ `Content-Type: text/html` и не слишком большой — внедряет перед `</head>`
//!    скрипт автоподстановки логина/пароля в форму входа.
//!
//! Видео/WS идёт по прямому туннелю (не через прокси), поэтому здесь можно спокойно читать
//! и модифицировать HTML целиком.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tauri::async_runtime::JoinHandle;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;

const HEADER_LIMIT: usize = 64 * 1024;
/// Больше — не инжектим (слишком жирный HTML, лучше отдать как есть)
const HTML_INJECT_LIMIT: usize = 2 * 1024 * 1024;
/// Макс параллельных HTTP-соединений. Dahua 2024+ грузит ~20 файлов параллельно;
/// при 16 часть страниц упирается в очередь и загружается рывками. 32 даёт запас.
const MAX_CONNS: usize = 32;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Handle живого прокси: при drop/abort задача прекращается, listener закрывается.
pub struct ProxyHandle {
    pub addr: SocketAddr,
    task: JoinHandle<()>,
}
impl Drop for ProxyHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub async fn spawn(upstream: SocketAddr, login: String, password: String) -> Result<ProxyHandle, String> {
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| format!("прокси: не открыть порт: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let sem = Arc::new(Semaphore::new(MAX_CONNS));
    let task = tauri::async_runtime::spawn(async move {
        let mut err_streak = 0u32;
        loop {
            match listener.accept().await {
                Ok((client, _)) => {
                    err_streak = 0;
                    let login = login.clone();
                    let password = password.clone();
                    let sem = sem.clone();
                    tauri::async_runtime::spawn(async move {
                        let Ok(_permit) = sem.acquire_owned().await else { return };
                        let _ = handle(client, upstream, &login, &password).await;
                    });
                }
                Err(_) => {
                    err_streak += 1;
                    if err_streak >= 10 { break; } // listener мёртв — выходим
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    });
    Ok(ProxyHandle { addr, task })
}

async fn handle(mut client: TcpStream, upstream: SocketAddr, login: &str, password: &str) -> Result<(), std::io::Error> {
    let _ = client.set_nodelay(true);
    let mut up = timeout(CONNECT_TIMEOUT, TcpStream::connect(upstream))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "connect timeout"))??;
    let _ = up.set_nodelay(true);

    let (mut cr, mut cw) = client.split();
    let (mut ur, mut uw) = up.split();

    let request_task = async {
        let _ = tokio::io::copy(&mut cr, &mut uw).await;
        let _ = uw.shutdown().await;
    };

    let response_task = async {
        // читаем заголовки ответа с таймаутом
        let mut head = Vec::with_capacity(4096);
        loop {
            let mut tmp = [0u8; 4096];
            let n = match timeout(HEADER_TIMEOUT, ur.read(&mut tmp)).await {
                Ok(Ok(0)) => return,
                Ok(Ok(n)) => n,
                Ok(Err(_)) | Err(_) => return,
            };
            head.extend_from_slice(&tmp[..n]);
            if find_double_crlf(&head).is_some() {
                break;
            }
            if head.len() > HEADER_LIMIT {
                let _ = cw.write_all(&head).await;
                let _ = timeout(IDLE_TIMEOUT, tokio::io::copy(&mut ur, &mut cw)).await;
                return;
            }
        }
        let body_start = find_double_crlf(&head).expect("проверено выше") + 4;
        let (headers_bytes, body_prefix) = head.split_at(body_start);
        let headers_text = String::from_utf8_lossy(headers_bytes).into_owned();

        let is_html = is_content_type(&headers_text, "text/html");
        let content_length = get_content_length(&headers_text);

        // тело инжектим, только если HTML и длина известна и влазит в лимит
        if is_html {
            if let Some(len) = content_length {
                if len <= HTML_INJECT_LIMIT {
                    let mut body = Vec::with_capacity(len);
                    body.extend_from_slice(body_prefix);
                    while body.len() < len {
                        let mut tmp = [0u8; 8192];
                        let n = match ur.read(&mut tmp).await {
                            Ok(0) => break,
                            Ok(n) => n,
                            Err(_) => break,
                        };
                        body.extend_from_slice(&tmp[..n]);
                    }
                    body.truncate(len);
                    let injected = inject_autofill(&body, login, password);
                    let cleaned = clean_headers(&headers_text, Some(injected.len()));
                    let _ = cw.write_all(cleaned.as_bytes()).await;
                    let _ = cw.write_all(&injected).await;
                    let _ = cw.shutdown().await;
                    return;
                }
            }
        }
        // всё остальное — стримим без изменения тела (только чистим заголовки)
        let cleaned = clean_headers(&headers_text, None);
        if cw.write_all(cleaned.as_bytes()).await.is_err() {
            return;
        }
        if !body_prefix.is_empty() && cw.write_all(body_prefix).await.is_err() {
            return;
        }
        let _ = timeout(IDLE_TIMEOUT, tokio::io::copy(&mut ur, &mut cw)).await;
        let _ = cw.shutdown().await;
    };

    tokio::join!(request_task, response_task);
    Ok(())
}

fn find_double_crlf(b: &[u8]) -> Option<usize> {
    b.windows(4).position(|w| w == b"\r\n\r\n")
}

fn header_value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("\n{}:", name.to_ascii_lowercase());
    let lower = text.to_ascii_lowercase();
    let at = lower.find(&needle)? + needle.len();
    let line_end = text[at..].find('\r').map(|e| at + e)?;
    Some(text[at..line_end].trim())
}

fn is_content_type(text: &str, want: &str) -> bool {
    header_value(text, "content-type").map(|v| v.to_ascii_lowercase().contains(want)).unwrap_or(false)
}

fn get_content_length(text: &str) -> Option<usize> {
    header_value(text, "content-length").and_then(|v| v.parse().ok())
}

/// Заменяет status-line + заголовки: убирает XFO/CSP/Keep-Alive, форсирует `Connection: close`,
/// при `new_len` — выставляет новый `Content-Length` (и удаляет старый).
fn clean_headers(text: &str, new_content_length: Option<usize>) -> String {
    let mut lines = text.split("\r\n");
    let status = lines.next().unwrap_or("HTTP/1.1 200 OK");
    let mut out = String::with_capacity(text.len());
    out.push_str(status);
    out.push_str("\r\n");
    let mut had_connection = false;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("x-frame-options:")
            || lower.starts_with("content-security-policy:")
            || lower.starts_with("content-security-policy-report-only:")
            || lower.starts_with("strict-transport-security:")
            || lower.starts_with("keep-alive:")
        {
            continue;
        }
        if lower.starts_with("connection:") {
            had_connection = true;
            out.push_str("Connection: close\r\n");
            continue;
        }
        if new_content_length.is_some() && lower.starts_with("content-length:") {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    if !had_connection {
        out.push_str("Connection: close\r\n");
    }
    if let Some(len) = new_content_length {
        out.push_str(&format!("Content-Length: {len}\r\n"));
    }
    out.push_str("\r\n");
    out
}

/// Внедряет перед `</head>` (или в начало, если тега нет) скрипт автоподстановки входа.
fn inject_autofill(body: &[u8], login: &str, password: &str) -> Vec<u8> {
    let text = String::from_utf8_lossy(body);
    let script = autofill_script(login, password);
    let lower = text.to_ascii_lowercase();
    let at = lower.find("</head>").or_else(|| lower.find("</body>"));
    let mut out = Vec::with_capacity(body.len() + script.len());
    if let Some(pos) = at {
        out.extend_from_slice(&body[..pos]);
        out.extend_from_slice(script.as_bytes());
        out.extend_from_slice(&body[pos..]);
    } else {
        out.extend_from_slice(&script.as_bytes());
        out.extend_from_slice(body);
    }
    out
}

fn js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' => out.push_str("\\u003c"), // чтобы </script> внутри строки не ломал тег
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn autofill_script(login: &str, password: &str) -> String {
    let l = js_string(login);
    let p = js_string(password);
    format!(
        r#"<script>(function(){{
try {{
  var login = {l}, password = {p};
  var KEY = "__hhp2p_tried__";
  var set = function(el, v) {{
    var proto = Object.getPrototypeOf(el);
    var desc = Object.getOwnPropertyDescriptor(proto, "value");
    if (desc && desc.set) desc.set.call(el, v);
    else el.value = v;
    el.dispatchEvent(new Event("input", {{bubbles:true}}));
    el.dispatchEvent(new Event("change", {{bubbles:true}}));
  }};
  // Кнопки, которые НИКОГДА не нажимаем автоматически
  var BAD = /(сброс|сброс?ить|забыл|забыли|forgot|reset|помощь|help|register|регистрац|отмена|cancel|клос|закрыт|close)/i;
  // Текст точно = один из этих
  var GOOD_TEXT = /^(вход|войти|войти в систему|логин|login|log\s*in|sign\s*in|ok|ок|готово|принять|отправить|submit|enter)$/i;
  var fill = function() {{
    var pw = Array.prototype.find.call(document.querySelectorAll("input[type=password]"), function(i){{return i.offsetParent !== null;}});
    if (!pw) return false;
    var others = Array.prototype.filter.call(document.querySelectorAll("input:not([type=password]):not([type=hidden]):not([type=checkbox]):not([type=radio])"), function(i){{return i.offsetParent !== null;}});
    var user = null;
    for (var j = others.length - 1; j >= 0; j--) {{
      if (pw.compareDocumentPosition(others[j]) & Node.DOCUMENT_POSITION_PRECEDING) {{ user = others[j]; break; }}
    }}
    if (user && !user.value) set(user, login);
    if (!pw.value && password) set(pw, password);
    // pw.focus() блокируется WebView2 (focus-without-user-activation) и ломает цепочку submit;
    // клик по кнопке «Войти» работает и без фокуса на поле.
    try {{
      if (sessionStorage.getItem(KEY)) return true;
      sessionStorage.setItem(KEY, "1");
    }} catch(e) {{}}
    setTimeout(function(){{
      var isBad = function(b) {{
        var tag = (b.innerText || b.value || b.textContent || "").trim();
        var meta = (b.id || "") + " " + (b.className || "") + " " + (b.getAttribute("aria-label") || "") + " " + (b.getAttribute("title") || "");
        return BAD.test(tag) || BAD.test(meta);
      }};
      // Dahua часто использует <div class="btn-login"> — включаем всё что выглядит как кнопка
      var clickable = Array.prototype.slice.call(document.querySelectorAll(
        'button, input[type=submit], input[type=button], [role=button], a, [class*="btn"], [class*="button"], [class*="login"]'
      )).filter(function(b){{
        if (b.offsetParent === null || b.disabled) return false;
        if (b.tagName === "INPUT" && b.type === "password") return false;
        return !isBad(b);
      }});
      // 1. Явный submit в форме с полем пароля
      if (pw.form) {{
        var sub = Array.prototype.find.call(pw.form.querySelectorAll("button[type=submit], input[type=submit]"), function(b){{
          return b.offsetParent !== null && !b.disabled && !isBad(b);
        }});
        if (sub) {{ sub.click(); return; }}
      }}
      // 2. Кнопка с хорошим текстом или с login/btn в классе — не в чёрном списке
      var byText = clickable.find(function(b){{
        var t = (b.innerText || b.value || b.textContent || "").trim();
        return GOOD_TEXT.test(t);
      }});
      if (byText) {{ byText.click(); return; }}
      // 3. Кнопка с классом *login* или *btn-primary* — не в чёрном списке
      var byClass = clickable.find(function(b){{
        var cn = (b.className || "") + " " + (b.id || "");
        return /btn.?login|login.?btn|btn.?primary|primary.?btn|btn.?submit|submit.?btn|login.?submit/i.test(cn);
      }});
      if (byClass) {{ byClass.click(); return; }}
      // 4. requestSubmit как fallback
      if (pw.form && pw.form.requestSubmit) {{ try {{ pw.form.requestSubmit(); return; }} catch(e) {{}} }}
      // 5. Enter — на поле, форму и document, одно из трёх обычно слушается
      var targets = [pw, pw.form, document, document.body].filter(Boolean);
      ["keydown","keypress","keyup"].forEach(function(t){{
        targets.forEach(function(tg){{
          try {{ tg.dispatchEvent(new KeyboardEvent(t, {{key:"Enter", code:"Enter", keyCode:13, which:13, bubbles:true}})); }} catch(e) {{}}
        }});
      }});
    }}, 400);
    return true;
  }};
  var tries = 0;
  var tick = setInterval(function(){{ if (fill() || ++tries > 30) clearInterval(tick); }}, 500);
}} catch(e) {{}}
}})();</script>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_x_frame_options_and_csp() {
        let h = "HTTP/1.1 200 OK\r\nServer: Dahua\r\nX-Frame-Options: sameorigin\r\nContent-Security-Policy: default-src 'self'\r\nStrict-Transport-Security: max-age=604800\r\nContent-Length: 10\r\nConnection: keep-alive\r\n";
        let out = clean_headers(h, None);
        assert!(!out.to_lowercase().contains("x-frame-options"));
        assert!(!out.to_lowercase().contains("content-security-policy"));
        assert!(!out.to_lowercase().contains("strict-transport-security"));
        assert!(out.contains("Server: Dahua"));
        assert!(out.contains("Content-Length: 10"));
        assert!(out.contains("Connection: close"));
        assert!(!out.contains("keep-alive"));
        assert!(out.ends_with("\r\n\r\n"));
    }

    #[test]
    fn new_content_length_replaces_old() {
        let h = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 10\r\n";
        let out = clean_headers(h, Some(123));
        assert!(out.contains("Content-Length: 123"));
        assert_eq!(out.matches("Content-Length").count(), 1);
    }

    #[test]
    fn inject_before_head_close() {
        let body = b"<html><head><title>x</title></head><body>hi</body></html>";
        let out = inject_autofill(body, "admin", "p@s");
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("<script>"));
        assert!(s.contains("admin"));
        let head_close = s.find("</head>").unwrap();
        let script = s.find("<script>").unwrap();
        assert!(script < head_close);
    }

    #[test]
    fn js_string_escapes_specials() {
        assert_eq!(js_string("a\"b\\c"), r#""a\"b\\c""#);
        assert!(js_string("</script>").contains("\\u003c"));
    }
}
