//! Простой поиск Dahua в LAN по DHIP. Шлём broadcast на 5050 и 37810, multicast на 239.255.255.251:37810.
//! Ответы приходят на source-порт нашего sender'а — listener на :5050/:37810 не нужен (а :5050 на
//! Windows 10/11 уже держит системная служба CDPSvc). Работает в своей L2-подсети; через Tailscale/VPN
//! unicast-discovery молчит — это нормально, в HHP2P добавляют по серийнику.
//!
//! Возвращаемый список — кандидаты: поля serial / name / ip / mac. Пароль задаётся вручную в форме.

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Clone, Debug, Default)]
pub struct Found {
    pub serial: String,
    pub name: String,
    pub model: String,
    pub ip: String,
    pub mac: String,
    pub vendor: String,
    pub http_port: u16,
}

fn dhip_packet(body: &str) -> Vec<u8> {
    let len = (body.len() as u32).to_le_bytes();
    let mut p = Vec::with_capacity(32 + body.len());
    p.extend_from_slice(&[0x20, 0, 0, 0]);
    p.extend_from_slice(b"DHIP");
    p.extend_from_slice(&[0; 8]);
    p.extend_from_slice(&len);
    p.extend_from_slice(&[0; 4]);
    p.extend_from_slice(&len);
    p.extend_from_slice(&[0; 4]);
    p.extend_from_slice(body.as_bytes());
    p
}

/// Парс DHIP JSON (ответ на search или анонс notifyDevInfo). `from_ip` — источник пакета,
/// используется если в теле нет IPv4Address (анонс notifyDevInfo IP в теле не несёт).
fn parse(json: &str, from_ip: &str) -> Option<Found> {
    let mut de = serde_json::Deserializer::from_str(json);
    let v = serde_json::Value::deserialize(&mut de).ok()?;
    let d = &v["params"]["deviceInfo"];
    if !d.is_object() { return None; }
    let s = |x: &serde_json::Value| x.as_str().unwrap_or("").to_string();
    let ip = &d["IPv4Address"];
    let addr = ip["IPAddress"].as_str().filter(|x| !x.is_empty()).unwrap_or(from_ip);
    if addr.is_empty() { return None; }
    let first = |keys: &[&str]| keys.iter().map(|k| s(&d[*k])).find(|x| !x.is_empty()).unwrap_or_default();
    Some(Found {
        serial: s(&d["SerialNo"]),
        name: first(&["DeviceName", "MachineName"]),
        model: [s(&d["DeviceType"]), s(&d["DeviceClass"])].into_iter().find(|x| !x.is_empty()).unwrap_or_default(),
        ip: addr.to_string(),
        mac: [s(&d["mac"]), s(&v["mac"])].into_iter().find(|x| !x.is_empty()).unwrap_or_default(),
        vendor: first(&["Vendor", "Manufacturer"]),
        http_port: d["HttpPort"].as_u64().unwrap_or(80) as u16,
    })
}

/// Поиск ~5 секунд. Повторяем пробу раз в секунду против потерь UDP.
pub fn search() -> Vec<Found> {
    let probe = dhip_packet(r#"{"method":"DHDiscover.search","params":{"mac":"","uni":1}}"#);
    let dh_group = Ipv4Addr::new(239, 255, 255, 251);
    let mut socks: Vec<UdpSocket> = Vec::new();

    // Основной sender: bind 0.0.0.0:0, broadcast+multicast, ОС роутит сама.
    if let Ok(s) = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)) {
        let _ = s.set_broadcast(true);
        let _ = s.set_nonblocking(true);
        socks.push(s);
    }
    // Доп. sender на :37810 — часть прошивок отвечает только если source-порт тот же, что и в анонсе.
    if let Ok(s) = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 37810)) {
        let _ = s.set_broadcast(true);
        let _ = s.set_nonblocking(true);
        let _ = s.join_multicast_v4(&dh_group, &Ipv4Addr::UNSPECIFIED);
        socks.push(s);
    }
    if socks.is_empty() { return Vec::new(); }

    let dests = [
        SocketAddrV4::new(Ipv4Addr::BROADCAST, 5050),
        SocketAddrV4::new(Ipv4Addr::BROADCAST, 37810),
        SocketAddrV4::new(dh_group, 37810),
    ];
    let blast = |socks: &[UdpSocket]| {
        for s in socks {
            for to in &dests {
                let _ = s.send_to(&probe, *to);
            }
        }
    };
    blast(&socks);

    let mut found: Vec<Found> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut next_blast = Instant::now() + Duration::from_secs(1);
    let mut buf = vec![0u8; 65536];
    while Instant::now() < deadline {
        if Instant::now() >= next_blast {
            blast(&socks);
            next_blast += Duration::from_secs(1);
        }
        let mut got = false;
        for s in &socks {
            while let Ok((n, from)) = s.recv_from(&mut buf) {
                got = true;
                let std::net::SocketAddr::V4(from) = from else { continue };
                let data = String::from_utf8_lossy(&buf[..n]).into_owned();
                // DHIP = заголовок + JSON (+ возможный хвост \0); ищем начало JSON
                let Some(i) = data.find('{') else { continue };
                if let Some(f) = parse(&data[i..], &from.ip().to_string()) {
                    // уникальность по serial (без дублей из разных сокетов)
                    if !f.serial.is_empty() && !found.iter().any(|x| x.serial.eq_ignore_ascii_case(&f.serial)) {
                        found.push(f);
                    }
                }
            }
        }
        if !got {
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    found.sort_by(|a, b| a.ip.cmp(&b.ip));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_announce_with_ip() {
        let json = r#"{"method":"client.notifyDevInfo","params":{"deviceInfo":{"DeviceClass":"NVR","DeviceType":"DHI-NVR4108","SerialNo":"4A05ABCDE","HttpPort":80,"IPv4Address":{"IPAddress":"192.168.1.108"},"mac":"aa:bb:cc:dd:ee:ff","DeviceName":"Вход","Vendor":"General"}}}"#;
        let f = parse(json, "192.168.1.108").unwrap();
        assert_eq!((f.serial.as_str(), f.ip.as_str(), f.name.as_str()), ("4A05ABCDE", "192.168.1.108", "Вход"));
    }

    #[test]
    fn parse_announce_without_ip_uses_source() {
        // Реальный notifyDevInfo без IPv4Address: IP берём из источника пакета.
        let json = "{\"mac\":\"38:af:29:dd:c6:7f\",\"method\":\"client.notifyDevInfo\",\"params\":{\"deviceInfo\":{\"DeviceType\":\"DH-IPC-HFW1230S\",\"SerialNo\":\"X1\"}}}\0";
        let f = parse(json, "192.168.30.14").unwrap();
        assert_eq!(f.ip, "192.168.30.14");
        assert_eq!(f.mac, "38:af:29:dd:c6:7f");
    }

    #[test]
    fn dhip_packet_has_header() {
        let p = dhip_packet("{}");
        assert_eq!(&p[4..8], b"DHIP");
        assert_eq!(p.len(), 34);
    }
}
