# Реверс P2P-стека SmartPSS Lite

**Цель:** понять, как SmartPSS Lite строит P2P-туннель к устройству Dahua
по одному серийному номеру — чтобы повторить это в HHP2P (или сразу
использовать официальный dhnetsdk с теми же гарантиями).

**Объект реверса:** `C:\Program Files\SmartPSSLite\P2PDll.dll`
- SHA-256: `7ba28f08ef0e883fd31eecf40c945bf7793f9526dc8162de2808063b1e45af6b`
- PDB: `P2PDll.pdb`, GUID `192e492a-e42d-44eb-b235-6a5b28573728`
- Архитектура: x86_64 PE DLL
- Клиент: SmartPSS Lite V1.006.0000000.1 x64
- Инструмент: REA MCP + Ghidra 12.1.4 (headless)
- Правовой статус: реверс в рамках interoperability, HHJSC — официальный интегратор Dahua в Армении.

---

## 1. Облачные серверы

**P2P (вход по серийнику устройства)** — `Conf/System/P2PServer.xml`:
- `p2p.dolynkcloud.com`
- `www.easy4ipcloud.com`
- `www.dahuap2pcloud.com`

**Easy4IP (вход по пользовательскому аккаунту)** — `Conf/System/Easy4IPServer.xml`:
- `www.easy4ip.com`
- `www.dahuap2p.com`

Клиент перебирает список по порядку; работает первый ответивший.

---

## 2. Публичный ABI `P2PDll.dll`

| Экспорт | Сигнатура (восстановлена из декомпиляции) | Назначение |
|---|---|---|
| `P2P_Init` | `(int nType=0, const char* servers, uint nCount, const char* p2pVersion, const char* cfg, HANDLE* outH)` | Создаёт `Dahua::Tou::CProxyClientImpl`. Внутри жёстко прописана строка `"SmartPSS"` — это `clientid`. |
| `P2P_GetDeviceInfo` | `(int nType=0, HANDLE h, const char* serial, int serialLen, void* outBuf)` | Спрашивает брокера, онлайн ли устройство. Таймаут **6000 мс**. Внутри = `CP2PClientImpl::isDeviceOnline`. |
| `P2P_Connect` | `(int nType=0, HANDLE h, const char* serial, ushort remotePort, uint* pLocalPort, const char* user, const char* pass, const char* randsalt, const char* devP2PVersion)` | Регистрирует серийник, пробивает NAT, открывает локальный TCP-порт-мост. Внутри = `DHProxyClientAddPort`. |
| `P2P_Disconnect` | `(int nType, HANDLE h, uint nLocalPort)` | Закрывает локальный порт и туннель. |
| `P2P_UnInit` | `(int nType, HANDLE h)` | Останавливает клиент, освобождает ресурсы. |
| `P2P_DeviceStatus` | `(int nType, HANDLE h)` | Статус устройства. |
| `P2P_QueryServerStatus` | `(int nType, HANDLE h)` | Online/Offline/Forbidden/Unauthorized/Login/Config/Init к брокеру. |
| `P2P_QueryChannelStatus` | `(int nType, HANDLE h)` | NonExist/Active/Init канала. |

Коды ошибок (из декомпилированного тела):
- `0` — OK
- `1` — `P2P_ERROR_GET_DEVICE_INFO_FAIL`
- `5` — неверный `nType`
- `6` — `P2PDll:Failed initialization, hHandler = NULL`
- `0x11` — `P2P_ERROR_ADD_PORT_FAIL`

---

## 3. Протокол к брокеру — namespace `Dahua::Tou`

«Tou» (от 透 — «пронзать насквозь») — внутреннее имя Dahua для NAT-traversal-стека.

### 3.1 Формат на проводе

Текстовый HTTP/1.1-подобный запрос поверх **UDP** (fallback TCP), **со своими методами**:

```
NFGET /online/p2psrv/4K12345ABCDEF HTTP/1.1\r\n
X-ToUType: SmartPSS\r\n
X-TSVersion: 1\r\n
X-Sversion: V2.0\r\n
Content-Type: \r\n
Content-Length: 0\r\n
\r\n
```

### 3.2 Методы

| Метод | Назначение |
|---|---|
| `NFGET` | Запрос информации — `/p2p/stun/probe`, `/probe/p2psrv`, `/online/stun`, `/online/p2psrv/<SN>` |
| `NFPOST` | Установка состояния — `/device/`, `/setup/device/`, `/heartbeat/device/` |

### 3.3 Собственные заголовки (пул в `.rdata` 0x180148068)

`X-QuicVersion`, `X-HSPV`, `X-WSSE`, `X-ToUType`, `x-pcs-request-id`, `X-TSVersion`, `X-Sversion`.

- `X-ToUType: SmartPSS` — идентификатор клиента; устройство представляется как `Device`. Значение **не подписано** и может быть любым. Для HHP2P можно писать `HHP2P` без последствий.
- `X-WSSE` — ответ на 401 (см. §3.6).

### 3.4 Поля тела запроса/ответа

`p2pid`, `p2pver`, `p2pice`, `p2ptype`, `clientid`, `cseq`, `valueT`.

### 3.5 Диалекты

Таблицы метод/URL/заголовок разложены как stride-массивы в `.data`:
- `PTR_s_NFGET_1801aa918` — stride 3 × sizeof(ptr) — метод
- `PTR_s__p2p_stun_probe_1801aaa20` — stride 0x17 — URL
- `PTR_s_X_ToUType_1801aac78` — stride 9 — имя идентифицирующего заголовка

Индекс — поле server.type в структуре `CProxyClientImpl` (`+0xd0` в декомпиле). Четыре варианта:

| Тип | Строковый ID | Назначение |
|---|---|---|
| 0 | `DHP2P` | старый Dahua P2P |
| 1 | `PXP2P` | Dahua proxy P2P |
| 2 | `XPLATP2P` | кросс-платформенный (Imou/Easy4ip) |
| 3 | `rep2p` | reply-P2P, когда нет исходящего UDP |

### 3.6 WSSE-челлендж при 401

Ответ `401` несёт заголовок с `server time[%s]`. Клиент считает:

```
X-WSSE: UsernameToken Username="<clientid>",
        PasswordDigest="<Base64(SHA(nonce + server_time + secret))>",
        Nonce="<Base64(nonce)>",
        Created="<server_time>"
```

Точный алгоритм — в `CP2PSDKChannelClient::sendRequest` по адресу `0x18014ec38`.

---

## 4. Поток «серийный номер → поток от устройства»

### Шаг 1. Инициализация
`P2P_Init(0, servers, nServers, "SmartPSS", cfg, &h)` →
`new CProxyClientImpl("SmartPSS")`, парсит `P2PServer.xml`, поднимает
`CMultiStunClient`.

### Шаг 2. Онлайн-check
`P2P_GetDeviceInfo(0, h, SN, snLen, buf)` →
`CP2PClientImpl::isDeviceOnline`:

```
NFGET /online/p2psrv/<SN> HTTP/1.1
X-ToUType: SmartPSS
```

Шлётся на каждый из трёх брокеров.

- `200 OK` c `deviceonline:1` → в теле: `sVersion`, `clientNatValueT`,
  `deviceNatValueT`, кандидаты адресов устройства.
- `401` → WSSE-челлендж (`server time`), клиент пересылает запрос с `X-WSSE`.
- `0` = offline.

### Шаг 3. STUN-пробить NAT
`CMultiStunClient::startStun`:

```
for each stun_port in {список портов STUN-сервера}:
    поднять локальный UDP-сокет
    послать NFGET /p2p/stun/probe HTTP/1.1
    получить ответ с внешним mapping
```

По паре `(local_addr, mapped_addr)` × порты-варианты определяется тип NAT:

| `valueT` | NAT type |
|---|---|
| 1 | Full Cone |
| 2 | Restricted Cone |
| 3 | Port Restricted |
| 4 | Symmetric |

### Шаг 4. Выбор транспорта

`CP2PLinkThrough` подбирает способ по паре `(clientValueT × deviceValueT)`:

| Клиент \ Устройство | Full / RC | PR | Symmetric |
|---|---|---|---|
| **Full / RC** | `CP2PLinkThroughLocal` (одна LAN) или `LinkThroughClient` (hole-punch UDP) | `LinkThroughClient` | `LinkThroughRelay` (UDP TURN-like) |
| **PR** | `LinkThroughClient` | `LinkThroughClient` (реже) / `Relay` | `Relay` |
| **Symmetric** | `Relay` | `Relay` | `LinkThroughTcpRelay` (TCP, если UDP зарезан) |

Все варианты поверх **PTCP** — Dahua «proxy-TCP» (`.\Src\PTCP\P2pChannelMng.cpp`),
надёжный транспорт поверх UDP со своим ACK/retransmit, аналог KCP/QUIC-light.

### Шаг 5. Регистрация порта
`P2P_Connect(0, h, SN, remotePort=37777, &localPort, user, pass, randsalt, devP2PVersion)` →
`DHProxyClientAddPort`:

1. Отправляет брокеру `NFPOST /setup/device/` с `{serial, clientid, p2pver}`.
   В ответ приходят `p2pid`, `channelid`, `randsalt` (nonce устройства).
2. `calcDevPwdAuth` строит payload PTCP-handshake:
   ```
   auth = SHA256( SHA256(user:realm:pass) + randsalt + devP2PVersion )
   ```
   (точный хэш подтверждается ветвями `P2P calcDevPwdAuth fail,devVersion:`
   на 0x18014d670 и `P2PRelay/P2PLocal` на 0x18014be88/c4a8.)
3. Выбранный LinkThrough поднимает UDP-сокет и PTCP-поток.
4. В клиенте открывается **локальный TCP-слушатель** на `*pLocalPort`.
   Каждый приёмный TCP-пакет заворачивается в PTCP и уходит на устройство
   на `remotePort` через туннель; обратно так же.

### Шаг 6. Прикладной слой — как в LAN

Клиент ходит в стандартный `dhnetsdk.CLIENT_LoginWithHighLevelSecurity`:

```c
NET_IN_LOGIN_WITH_HIGHLEVEL_SECURITY in = {0};
strcpy(in.szIP,       "127.0.0.1");  // через туннель
in.nPort            = localPort;     // который вернул P2P_Connect
strcpy(in.szUserName, user);
strcpy(in.szPassword, pass);
NET_OUT_LOGIN_WITH_HIGHLEVEL_SECURITY out = {0};
CLIENT_LoginWithHighLevelSecurity(&in, &out);
```

Дальше всё через обычный Net SDK: `CLIENT_RealPlay`, `CLIENT_Snap`,
`CLIENT_PlaybackByTime` и т. п. Туннель прозрачен для них.

---

## 5. Таймауты, ограничения

- `P2P_GetDeviceInfo`: 6000 мс.
- STUN probe: внутренний цикл, пинг ~1000 мс, кол-во портов и интервал задаются полями `StunPort:%d, PortNum:%d, checkSpace:%u ms`.
- Response wait для p2p-channel: логируется `wait p2p-channel response timeout! seq[%d] localPort[%d]`.
- При падении `calcDevPwdAuth` более N раз — `p2p-channel auth fail over %d times`.

---

## 6. Карта ключевых классов (namespace `Dahua::Tou::*`)

| Класс | Файл (из PDB-пути) | Роль |
|---|---|---|
| `IP2PClient` / `CP2PClientImpl` | `.\Src\P2PSDK\P2PClient.cpp` | фасад SDK |
| `CProxyClientImpl` | `.\Src\Proxy\ProxyClientImpl.cpp` | клиент брокера |
| `CProxyChannelClient` | `.\Src\Proxy\` | канал к устройству |
| `CProxyP2PClient` | `.\Src\Proxy\ProxyP2PClient.cpp` | обёртка выбора режима |
| `CMultiStunClient` | `.\Src\LinkThrough\MultiStunClient.cpp` | STUN valueT |
| `CP2PLinkThrough` | `.\Src\LinkThrough\P2PLinkThrough.cpp` | базовый класс |
| `CP2PLinkThroughClient` | `.\Src\Client\P2PLinkThroughClient.cpp` | прямой UDP hole-punch |
| `CP2PLinkThroughLocal` | `.\Src\Client\P2PLinkThroughLocal.cpp` | same-LAN |
| `CP2PLinkThroughRelay` | `.\Src\Client\P2PLinkThroughRelay.cpp` | UDP relay (TURN) |
| `CP2PLinkThroughTcpRelay` | `.\Src\LinkThrough\P2PLinkThroughTcpRelay.cpp` | TCP relay |
| `CP2PSDKChannelClient` | `.\Src\P2PSDK\P2PSDKChannelClient.cpp` | HTTP-подобный транспорт |
| `CP2PMessageParser` | `.\Src\Proxy\P2PMessageParser.cpp` | парсер NFGET/NFPOST |
| `CP2pChannelMng` | `.\Src\PTCP\P2pChannelMng.cpp` | reliable layer PTCP |

---

## 7. Выводы для HHP2P

### Вариант A — использовать dhnetsdk (рекомендую)

Официальный `dhnetsdk.dll` уже содержит тот же `P2PDll` и всю описанную
логику. Для логина по серийнику:

```rust
let mut in_ = NET_IN_LOGIN_WITH_HIGHLEVEL_SECURITY::default();
copy_cstr(&mut in_.szIP,       serial_number);            // серийник вместо IP
in_.nPort            = 0;                                 // или DHCONFIG_P2P_LOGIN_PORT
in_.emSpecCap        = EM_LOGIN_SPEC_CAP_P2P;            // включает P2P-ресолвер
copy_cstr(&mut in_.szUserName, username);
copy_cstr(&mut in_.szPassword, password);
let mut out = NET_OUT_LOGIN_WITH_HIGHLEVEL_SECURITY::default();
let handle = unsafe { CLIENT_LoginWithHighLevelSecurity(&in_, &mut out) };
```

Под капотом dhnetsdk сам выполнит шаги 1–6 выше.

**Плюсы:** официальный путь, нулевой риск протокольных несоответствий,
автоматически обновляется под новые прошивки.

**Минусы:** dhnetsdk есть под Windows x86/x64, Linux x86_64/aarch64,
Android aarch64/armv7. Под iOS / Linux armv6 / WebAssembly — нет.

### Вариант B — свой стек

Имеет смысл только там, где dhnetsdk недоступен. Повторять по шагам из §4:

1. Парсить XML со списком брокеров (hardcoded список = запасной план).
2. `NFGET /online/p2psrv/<SN>` с WSSE-401-повтором → получить
   `sVersion`, `clientNatValueT`, `deviceNatValueT`, кандидаты.
3. STUN probe → свой `valueT`.
4. По паре `(cValueT, dValueT)` выбрать линк: Local / UDP-ICE / UDP-Relay / TCP-Relay.
5. Поднять PTCP (reliable over UDP, Dahua-специфично — своё окно/ACK).
6. `calcDevPwdAuth(user, pass, randsalt, devP2PVersion)` → handshake-кадр.
7. Открыть локальный TCP-порт, проксировать через PTCP.

Это работа на 2-3 недели. Не стоит, если dhnetsdk закрывает платформы.

### Детали, важные при повторе

- `"SmartPSS"` в `X-ToUType` — свободное значение, можно `"HHP2P"`.
- Пароль устройства **не** передаётся в открытом виде даже внутри PTCP —
  только через `calcDevPwdAuth`.
- Если только TCP-443 наружу (корпоративный firewall) — работает
  `CP2PLinkThroughTcpRelay` через брокер.
- `dolynkcloud.com` — новый домен Dahua Cloud (с 2023), `easy4ipcloud.com` —
  старый, оба активны. Нужно иметь оба в fallback-списке.

---

## 8. Ссылки на карточки памяти

- Проект HHP2P: `TOP-34B64B7B`, `TOP-4E6C8E08` (Android).
- OEM-портал: `dahua-asmp-gasp`.
- Карточка-резюме этого отчёта: `memory/dahua-p2p-smartpss-lite-reverse.md`.
