<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { goto } from "$app/navigation";
  import type { UnlistenFn } from "@tauri-apps/api/event";
  import { open as openDialog, save as saveDialog, message as showMessage } from "@tauri-apps/plugin-dialog";
  import { api, platform, onStatusChanged, type Device, type StatusMap, type ImportReport, type DiscoveredDevice } from "$lib/api";
  import { theme, setTheme } from "$lib/theme.svelte";
  import DeviceForm from "$lib/DeviceForm.svelte";

  let devices = $state<Device[]>([]);
  let statuses = $state<StatusMap>({});
  let error = $state("");
  let loading = $state(true);

  let showForm = $state(false);
  let editing = $state<Device | null>(null);

  let search = $state("");
  let filter = $state<"all" | "online" | "offline">("all");
  let groupFilter = $state<string>("");  // пустая = «все группы»

  // Пароли подгружаются лениво: при первом раскрытии глаза или копировании.
  let passwords = $state<Record<number, string>>({});
  let revealed = $state<Record<number, boolean>>({});
  let copied = $state<number | null>(null);
  let openMenu = $state<number | null>(null);

  let unlisten: UnlistenFn | null = null;

  async function ensurePassword(id: number): Promise<string> {
    if (passwords[id] !== undefined) return passwords[id];
    const p = await api.devicePassword(id);
    passwords[id] = p;
    return p;
  }
  async function toggleReveal(id: number) {
    if (!revealed[id]) {
      try { await ensurePassword(id); } catch (e) { alert(String(e)); return; }
    }
    revealed[id] = !revealed[id];
  }
  async function copyPassword(id: number) {
    try {
      const p = await ensurePassword(id);
      if (!p) { alert("Пароль не задан"); return; }
      await navigator.clipboard.writeText(p);
      copied = id;
      setTimeout(() => { if (copied === id) copied = null; }, 1200);
    } catch (e) {
      alert(String(e));
    }
  }

  const groups = $derived.by(() => {
    const s = new Set<string>();
    for (const d of devices) {
      const g = (d.group ?? "").trim();
      if (g) s.add(g);
    }
    return Array.from(s).sort((a, b) => a.localeCompare(b, "ru"));
  });

  const visible = $derived.by(() => {
    const q = search.trim().toLowerCase();
    return devices.filter((d) => {
      if (filter === "online" && statuses[d.id]?.online !== true) return false;
      if (filter === "offline" && statuses[d.id]?.online !== false) return false;
      if (groupFilter && (d.group ?? "") !== groupFilter) return false;
      if (!q) return true;
      return d.title.toLowerCase().includes(q)
        || d.serial.toLowerCase().includes(q)
        || (d.note ?? "").toLowerCase().includes(q)
        || (d.group ?? "").toLowerCase().includes(q)
        || d.host.toLowerCase().includes(q);
    });
  });

  async function reload() {
    try {
      [devices, statuses] = await Promise.all([api.listDevices(), api.statusAll()]);
      error = "";
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  function closeMenuOnOutside(e: MouseEvent) {
    if (openMenu === null) return;
    const el = e.target as HTMLElement | null;
    if (!el?.closest(".menu")) openMenu = null;
  }

  onMount(async () => {
    await reload();
    unlisten = await onStatusChanged((id, online) => {
      statuses = { ...statuses, [id]: { online, checked_at: Math.floor(Date.now() / 1000) } };
    });
    window.addEventListener("click", closeMenuOnOutside);
  });
  onDestroy(() => {
    unlisten?.();
    window.removeEventListener("click", closeMenuOnOutside);
  });

  function openAdd() { editing = null; showForm = true; }
  function openEdit(d: Device) { editing = d; showForm = true; }

  function onSaved(d: Device) {
    const idx = devices.findIndex((x) => x.id === d.id);
    if (idx >= 0) devices[idx] = d;
    else devices = [d, ...devices];
    showForm = false;
  }

  async function del(d: Device) {
    if (!confirm(`Удалить «${d.title}»?`)) return;
    try {
      // Закрываем живой туннель — он больше не нужен, память и порты освободим.
      await api.closeDevice(d.id).catch(() => {});
      await api.deleteDevice(d.id);
      devices = devices.filter((x) => x.id !== d.id);
      delete passwords[d.id];
      delete revealed[d.id];
    } catch (e) {
      alert(String(e));
    }
  }

  let importBusy = $state(false);
  let importReport = $state<ImportReport | null>(null);

  // LAN-поиск: модалка + состояние запуска, список кандидатов, галочки выбора, целевая группа.
  let discoverOpen = $state(false);
  let discoverBusy = $state(false);
  let discoverResults = $state<DiscoveredDevice[]>([]);
  let discoverChosen = $state<Record<string, boolean>>({});
  let discoverGroup = $state("");
  let discoverError = $state("");

  // Одноразовое подключение: серийник+логин+пароль → отрицательный id в AdhocState → /viewer/<id>.
  // Ничего не пишется в БД; при уходе из viewer креды стираются в close_device.
  let adhocOpen = $state(false);
  let adhocSerial = $state("");
  let adhocLogin = $state("admin");
  let adhocPassword = $state("");
  let adhocShowPwd = $state(false);
  let adhocBusy = $state(false);
  let adhocError = $state("");

  function openAdhoc() {
    adhocSerial = "";
    adhocLogin = "admin";
    adhocPassword = "";
    adhocError = "";
    adhocOpen = true;
  }
  async function submitAdhoc(tab: "cams" | "web") {
    if (adhocBusy) return;
    adhocError = "";
    adhocBusy = true;
    try {
      const h = await api.registerAdhoc({ serial: adhocSerial.trim(), login: adhocLogin.trim(), password: adhocPassword });
      adhocOpen = false;
      await goto(`/viewer/${h.id}?tab=${tab}`);
    } catch (e) {
      adhocError = String(e);
    } finally {
      adhocBusy = false;
    }
  }

  async function startDiscover() {
    if (discoverBusy) return;
    discoverOpen = true;
    discoverBusy = true;
    discoverResults = [];
    discoverChosen = {};
    discoverError = "";
    try {
      const r = await api.discoverLan();
      // фильтруем уже заведённые серийники — не предлагаем дубли
      const known = new Set(devices.map((d) => d.serial.toUpperCase()));
      discoverResults = r.filter((x) => x.serial && !known.has(x.serial.toUpperCase()));
      for (const x of discoverResults) discoverChosen[x.serial] = true;
    } catch (e) {
      discoverError = String(e);
    } finally {
      discoverBusy = false;
    }
  }

  async function addChosen() {
    const picked = discoverResults.filter((x) => discoverChosen[x.serial]);
    if (picked.length === 0) { discoverOpen = false; return; }
    let added = 0;
    const errors: string[] = [];
    for (const x of picked) {
      try {
        const title = x.name || x.model || x.serial;
        await api.addDevice({ title, serial: x.serial, password: "", group: discoverGroup.trim(), note: x.ip ? `LAN: ${x.ip}` : "" });
        added++;
      } catch (e) {
        errors.push(`${x.serial}: ${String(e)}`);
      }
    }
    await reload();
    discoverOpen = false;
    if (errors.length) {
      await showMessage(`Добавлено: ${added}. Ошибки:\n${errors.join("\n")}`, { title: "Поиск в сети", kind: "warning" });
    } else {
      await showMessage(`Добавлено устройств: ${added}. Задайте пароль через «Изменить».`, { title: "Поиск в сети" });
    }
  }

  async function openWeb(d: Device) {
    // На ПК тоже открываем как вкладку в viewer через iframe+прокси — как в HHDesk.
    // WebView2 в отдельном окне ломается конфликтом data-dir (HRESULT 0x8007139F).
    await goto(`/viewer/${d.id}?tab=web`);
  }
  async function importSmartPss() {
    if (importBusy) return;
    const path = await openDialog({ title: "device.xml из SmartPSS Lite", filters: [{ name: "SmartPSS", extensions: ["xml"] }], multiple: false, directory: false });
    if (typeof path !== "string") return;
    importBusy = true;
    try {
      importReport = await api.importSmartPss(path);
      await reload();
    } catch (e) {
      await showMessage(String(e), { title: "Импорт не удался", kind: "error" });
    } finally {
      importBusy = false;
    }
  }

  async function backup(d: Device) {
    const path = await saveDialog({ title: `Бэкап конфига «${d.title}»`, defaultPath: `${d.title.replace(/[/\\?*:|"<>]/g, "_")}.backup`, filters: [{ name: "Dahua backup", extensions: ["backup"] }] });
    if (typeof path !== "string") return;
    try {
      await api.configExport(d.id, path);
      await showMessage(`Сохранено: ${path}`, { title: "Бэкап готов" });
    } catch (e) {
      await showMessage(String(e), { title: "Бэкап не удался", kind: "error" });
    }
  }

  async function exportList() {
    const path = await saveDialog({
      title: "Экспорт списка устройств",
      defaultPath: `HHP2P-devices-${new Date().toISOString().slice(0, 10)}.json`,
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    if (typeof path !== "string") return;
    try {
      const n = await api.exportDevices(path);
      await showMessage(`Сохранено устройств: ${n}. Пароли НЕ экспортированы — задайте вручную.`, { title: "Экспорт готов" });
    } catch (e) {
      await showMessage(String(e), { title: "Экспорт не удался", kind: "error" });
    }
  }

  async function restore(d: Device) {
    const path = await openDialog({ title: `Восстановить конфиг «${d.title}»`, filters: [{ name: "Dahua backup", extensions: ["backup"] }], multiple: false, directory: false });
    if (typeof path !== "string") return;
    if (!confirm(`Загрузить конфиг в «${d.title}»? Устройство перезагрузится.`)) return;
    try {
      const msg = await api.configImport(d.id, path);
      await showMessage(msg, { title: "Восстановление" });
    } catch (e) {
      await showMessage(String(e), { title: "Восстановление не удалось", kind: "error" });
    }
  }

  function dot(id: number): "ok" | "err" | "unknown" {
    const s = statuses[id]?.online;
    if (s === true) return "ok";
    if (s === false) return "err";
    return "unknown";
  }
  function dotTitle(id: number): string {
    const s = statuses[id];
    if (!s) return "статус ещё не проверен";
    const ago = Math.max(0, Math.floor(Date.now() / 1000 - s.checked_at));
    const base = s.online === true ? "в сети" : s.online === false ? "не в сети" : "нет ответа от облака";
    return `${base} (проверено ${ago} с назад)`;
  }
</script>

<main>
  <header>
    <h1>HHP2P</h1>
    <span class="grow"></span>
    <div class="seg" title="Тема">
      {#each [["auto", "Авто"], ["light", "Светлая"], ["dark", "Тёмная"]] as [m, label] (m)}
        <button class:on={theme.mode === m} onclick={() => setTheme(m as "auto" | "light" | "dark")}>{label}</button>
      {/each}
    </div>
    {#if !platform.mobile}
      <button onclick={startDiscover} disabled={discoverBusy} title="Найти устройства Dahua в локальной сети (DHIP, ~5 сек). Через Tailscale/VPN не работает.">
        {discoverBusy ? "Ищу…" : "Найти в сети"}
      </button>
      <button onclick={importSmartPss} disabled={importBusy} title="Импорт списка устройств из device.xml SmartPSS Lite (пароли задаются вручную)">
        {importBusy ? "Импортирую…" : "Импорт SmartPSS"}
      </button>
      <button onclick={exportList} disabled={devices.length === 0} title="Сохранить список устройств в JSON (без паролей)">Экспорт списка</button>
    {/if}
    <button onclick={openAdd}>+ Добавить устройство</button>
    <button class="primary" onclick={openAdhoc} title="Подключиться один раз без сохранения (серийник, логин, пароль)">Быстрый вход</button>
  </header>

  {#if loading}
    <p class="muted">Загрузка…</p>
  {:else if error}
    <p class="err">Ошибка: {error} <button onclick={reload}>Повторить</button></p>
  {:else if devices.length === 0}
    <p class="muted">Пока нет устройств. Нажмите «Добавить» и введите серийный номер.</p>
  {:else}
    <div class="toolbar">
      <input type="search" bind:value={search} placeholder="Поиск: название, серийный, адрес, заметка, группа" class="search" />
      <div class="seg">
        {#each [["all", `Все (${devices.length})`], ["online", `В сети (${devices.filter((d) => statuses[d.id]?.online === true).length})`], ["offline", `Не в сети (${devices.filter((d) => statuses[d.id]?.online === false).length})`]] as [m, label] (m)}
          <button class:on={filter === m} onclick={() => (filter = m as "all" | "online" | "offline")}>{label}</button>
        {/each}
      </div>
      {#if groups.length > 0}
        <select bind:value={groupFilter} class="group-select" title="Фильтр по группе">
          <option value="">Все группы</option>
          {#each groups as g (g)}<option value={g}>{g} ({devices.filter((d) => (d.group ?? "") === g).length})</option>{/each}
        </select>
      {/if}
    </div>
    {#if visible.length === 0}
      <p class="muted">Ничего не найдено по фильтру.</p>
    {:else}
    <table>
      <thead>
        <tr>
          <th style="width:22px"></th>
          <th>Название</th>
          <th>Серийный</th>
          <th style="width:180px">Пароль</th>
          <th style="width:200px"></th>
        </tr>
      </thead>
      <tbody>
        {#each visible as d (d.id)}
          <tr>
            <td><span class="dot {dot(d.id)}" title={dotTitle(d.id)}></span></td>
            <td>
              <div>{d.title}</div>
              {#if d.note}<div class="muted small">{d.note}</div>{/if}
            </td>
            <td class="mono">{d.serial}</td>
            <td class="pwd">
              <button
                class="pwd-value mono"
                onclick={() => copyPassword(d.id)}
                title={revealed[d.id] ? "Клик — скопировать" : "Клик — скопировать (пароль скрыт)"}
              >{copied === d.id ? "✓ скопировано" : (revealed[d.id] ? (passwords[d.id] ?? "…") : "••••••••")}</button>
              <button class="eye" onclick={() => toggleReveal(d.id)} title={revealed[d.id] ? "Скрыть пароль" : "Показать пароль"}>{revealed[d.id] ? "🙈" : "👁"}</button>
            </td>
            <td class="actions">
              <button class="primary" onclick={() => goto(`/viewer/${d.id}?tab=cams`)} title="Просмотр камер (H5-плеер)">Камеры</button>
              <button onclick={() => openWeb(d)} title="Открыть веб-интерфейс устройства">Веб</button>
              <div class="menu" class:open={openMenu === d.id}>
                <button class="menu-btn" onclick={() => (openMenu = openMenu === d.id ? null : d.id)} title="Ещё">⋯</button>
                {#if openMenu === d.id}
                  <div class="menu-items" role="menu">
                    <button onclick={() => { openMenu = null; openEdit(d); }}>Изменить</button>
                    {#if !platform.mobile}
                      <button onclick={() => { openMenu = null; backup(d); }}>Бэкап конфига</button>
                      <button onclick={() => { openMenu = null; restore(d); }}>Восстановить конфиг</button>
                    {/if}
                    <button class="danger" onclick={() => { openMenu = null; del(d); }}>Удалить</button>
                  </div>
                {/if}
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
    {/if}
  {/if}
</main>

{#if showForm}
  <DeviceForm device={editing} onSaved={onSaved} onCancel={() => (showForm = false)} />
{/if}

{#if adhocOpen}
  <div class="overlay" role="dialog" aria-modal="true">
    <form class="card" onsubmit={(e) => { e.preventDefault(); submitAdhoc("web"); }}>
      <h2>Быстрый вход</h2>
      <p class="muted small">Одноразовое подключение. Ничего не сохраняется — закрыл окно, креды стёрлись.</p>
      <label>Серийный номер (P2P)
        <!-- svelte-ignore a11y_autofocus -->
        <input bind:value={adhocSerial} required maxlength="32" placeholder="4A05xxx..." autocapitalize="characters" autocomplete="off" autofocus />
      </label>
      <div class="adhoc-row">
        <label style="flex:1">Логин
          <input bind:value={adhocLogin} maxlength="32" autocomplete="off" />
        </label>
        <label style="flex:1">Пароль
          <div class="adhoc-pwd">
            <input type={adhocShowPwd ? "text" : "password"} bind:value={adhocPassword} maxlength="64" autocomplete="off" required />
            <button type="button" class="eye" title={adhocShowPwd ? "Скрыть" : "Показать"} onclick={() => (adhocShowPwd = !adhocShowPwd)}>{adhocShowPwd ? "🙈" : "👁"}</button>
          </div>
        </label>
      </div>
      {#if adhocError}<p class="err">{adhocError}</p>{/if}
      <div class="actions">
        <button type="button" onclick={() => (adhocOpen = false)} disabled={adhocBusy}>Отмена</button>
        <button type="button" onclick={() => submitAdhoc("cams")} disabled={adhocBusy}>Камеры</button>
        <button type="submit" class="primary" disabled={adhocBusy}>{adhocBusy ? "Подключаюсь…" : "Веб"}</button>
      </div>
    </form>
  </div>
{/if}

{#if discoverOpen}
  <div class="overlay" role="dialog" aria-modal="true">
    <div class="card discover">
      <h2>Поиск устройств в локальной сети</h2>
      {#if discoverBusy}
        <p class="muted">Шлю DHIP broadcast по подсети… (~5 секунд)</p>
      {:else if discoverError}
        <p class="err">Ошибка: {discoverError}</p>
      {:else if discoverResults.length === 0}
        <p class="muted">Ничего не найдено. Проверь: ПК в той же подсети, что и устройства; broadcast не блокирован; через Tailscale/VPN поиск не работает.</p>
      {:else}
        <p class="muted small">Найдено новых устройств: <b>{discoverResults.length}</b>. Пароли задашь после добавления через «Изменить».</p>
        <label class="group-row">Добавить все в группу:
          <input bind:value={discoverGroup} maxlength="40" list="existing-groups-discover" placeholder="Необязательно" />
          <datalist id="existing-groups-discover">
            {#each groups as g (g)}<option value={g}></option>{/each}
          </datalist>
        </label>
        <div class="discover-list">
          {#each discoverResults as x (x.serial)}
            <label class="discover-row">
              <input type="checkbox" bind:checked={discoverChosen[x.serial]} />
              <span class="mono">{x.serial}</span>
              <span>{x.name || x.model || "—"}</span>
              <span class="muted small">{x.ip}{x.vendor ? ` · ${x.vendor}` : ""}</span>
            </label>
          {/each}
        </div>
      {/if}
      <div class="actions">
        <button onclick={() => (discoverOpen = false)} disabled={discoverBusy}>Отмена</button>
        {#if !discoverBusy && discoverResults.length > 0}
          <button class="primary" onclick={addChosen}>Добавить выбранные</button>
        {/if}
      </div>
    </div>
  </div>
{/if}

{#if importReport}
  <div class="overlay" role="dialog" aria-modal="true">
    <div class="card">
      <h2>Импорт SmartPSS</h2>
      <p>Добавлено: <b>{importReport.created.length}</b>, обновлено: <b>{importReport.updated.length}</b>, пропущено: <b>{importReport.skipped}</b></p>
      {#if importReport.created.length}
        <details open><summary>Новые устройства ({importReport.created.length})</summary>
          <ul>{#each importReport.created as n}<li>{n || "(без имени)"}</li>{/each}</ul>
        </details>
      {/if}
      {#if importReport.updated.length}
        <details><summary>Обновлены ({importReport.updated.length})</summary>
          <ul>{#each importReport.updated as n}<li>{n}</li>{/each}</ul>
        </details>
      {/if}
      <p class="muted small">Пароли из SmartPSS не переносятся — задайте вручную через «Изменить».</p>
      <div class="actions"><button class="primary" onclick={() => (importReport = null)}>Закрыть</button></div>
    </div>
  </div>
{/if}

<style>
  main { padding: 20px; max-width: 1100px; margin: 0 auto; }
  header { display: flex; align-items: center; gap: 10px; margin-bottom: 16px; }
  h1 { margin: 0; }
  .grow { flex: 1; }
  .overlay { position: fixed; inset: 0; background: rgba(0,0,0,.4); display: grid; place-items: center; z-index: 100; }
  .card { background: var(--card); border: 1px solid var(--border); border-radius: 10px; padding: 20px; width: min(500px, 92vw); display: flex; flex-direction: column; gap: 8px; }
  .card h2 { margin: 0 0 6px; }
  .card ul { margin: 6px 0; padding-left: 20px; }
  .card .actions { justify-content: flex-end; margin-top: 8px; display: flex; gap: 6px; }
  details summary { cursor: pointer; }
  .toolbar { display: flex; gap: 10px; align-items: center; margin-bottom: 10px; flex-wrap: wrap; }
  .search { flex: 1; min-width: 200px; padding: 6px 10px; border: 1px solid var(--border); border-radius: 6px; background: var(--card); color: var(--fg); }
  .seg { display: inline-flex; border: 1px solid var(--border); border-radius: 6px; overflow: hidden; }
  .seg button { border: 0; border-radius: 0; padding: 4px 10px; background: var(--card); color: var(--fg); font-size: .85rem; }
  .seg button.on { background: var(--accent); color: #fff; }
  .group-select { padding: 4px 8px; border: 1px solid var(--border); border-radius: 6px; background: var(--card); color: var(--fg); font-size: .85rem; }
  .card.discover { width: min(600px, 92vw); max-height: 80vh; overflow: auto; }
  .group-row { display: flex; align-items: center; gap: 8px; margin: 8px 0; font-size: .9rem; color: var(--muted); }
  .group-row input { flex: 1; padding: 4px 8px; border: 1px solid var(--border); border-radius: 6px; background: var(--card); color: var(--fg); }
  .discover-list { display: flex; flex-direction: column; gap: 4px; margin: 8px 0; }
  .discover-row { display: grid; grid-template-columns: auto 1fr 1fr 1fr; gap: 10px; align-items: center; padding: 6px 8px; border: 1px solid var(--border); border-radius: 6px; cursor: pointer; }
  .discover-row:hover { background: var(--border); }
  .adhoc-row { display: flex; gap: 10px; }
  .adhoc-row label { display: flex; flex-direction: column; gap: 4px; font-size: .85rem; color: var(--muted); }
  .adhoc-pwd { display: flex; gap: 6px; align-items: center; }
  .adhoc-pwd input { flex: 1; }
  .eye { padding: 4px 8px; }
  table { width: 100%; border-collapse: collapse; }
  th, td { padding: 10px 8px; text-align: left; border-bottom: 1px solid var(--border); vertical-align: middle; }
  th { font-size: .8rem; font-weight: 600; color: var(--muted); text-transform: uppercase; letter-spacing: .04em; }
  .mono { font-family: ui-monospace, Consolas, monospace; font-size: .95rem; }
  .muted { color: var(--muted); }
  .small { font-size: .85rem; }
  .err { color: var(--err); }
  .actions { display: flex; gap: 6px; justify-content: flex-end; }
  .badge {
    display: inline-block;
    padding: 2px 8px;
    font-size: .8rem;
    border: 1px solid var(--border);
    border-radius: 999px;
    color: var(--muted);
  }
  .dot { display: inline-block; width: 10px; height: 10px; border-radius: 50%; background: var(--muted); }
  .dot.ok { background: var(--ok); }
  .dot.err { background: var(--err); }
  .dot.unknown { background: var(--muted); opacity: .5; }

  .pwd { white-space: nowrap; }
  .pwd-value {
    border: 1px dashed var(--border);
    background: transparent;
    color: var(--fg);
    padding: 3px 8px;
    border-radius: 4px;
    cursor: pointer;
    font-size: .9rem;
    min-width: 110px;
    text-align: left;
  }
  .pwd-value:hover { border-color: var(--accent); }
  .eye { padding: 3px 6px; margin-left: 4px; }

  .menu { position: relative; display: inline-block; }
  .menu-btn { padding: 4px 10px; font-weight: 700; }
  .menu-items {
    position: absolute; right: 0; top: calc(100% + 4px);
    display: flex; flex-direction: column;
    background: var(--card); border: 1px solid var(--border); border-radius: 6px;
    box-shadow: 0 6px 20px rgba(0,0,0,.25);
    min-width: 180px; z-index: 50;
    padding: 4px;
  }
  .menu-items button {
    border: 0; background: transparent; color: var(--fg);
    text-align: left; padding: 8px 10px; border-radius: 4px; cursor: pointer;
  }
  .menu-items button:hover { background: var(--border); }
  .menu-items button.danger { color: var(--err); }

  @media (max-width: 640px) {
    /* iOS/Android: шапка не должна залезать за вырез/статус-бар */
    main {
      padding-top: max(12px, env(safe-area-inset-top));
      padding-right: max(12px, env(safe-area-inset-right));
      padding-bottom: max(12px, env(safe-area-inset-bottom));
      padding-left: max(12px, env(safe-area-inset-left));
    }
    header { flex-wrap: wrap; gap: 8px; }
    h1 { font-size: 1.2rem; }
    header :global(button) { padding: 10px 14px; font-size: .95rem; min-height: 44px; }
    /* Основные CTA занимают всю ширину — палец легко попадает */
    header :global(button.primary) { flex: 1 1 100%; order: 10; font-size: 1rem; }

    /* Карточки вместо таблицы */
    table, tbody, tr, td { display: block; width: 100%; }
    thead { display: none; }
    tr {
      border: 1px solid var(--border);
      border-radius: 10px;
      padding: 12px 14px;
      margin-bottom: 12px;
      background: var(--card);
    }
    td { border: 0; padding: 4px 0; }
    td:first-child { display: inline-block; width: auto; padding-right: 8px; vertical-align: middle; }
    td:nth-child(2) { display: inline-block; width: calc(100% - 24px); vertical-align: middle; }
    .mono { font-size: .85rem; word-break: break-all; color: var(--muted); }
    .pwd { display: flex; align-items: center; gap: 8px; margin-top: 8px; }
    .pwd-value { flex: 1; min-width: 0; padding: 10px 12px; font-size: .95rem; min-height: 44px; }
    .pwd .eye { padding: 10px 14px; min-height: 44px; min-width: 44px; margin-left: 0; font-size: 1.1rem; }
    .actions {
      justify-content: flex-start;
      flex-wrap: wrap;
      gap: 8px;
      margin-top: 10px;
    }
    .actions > :global(button.primary),
    .actions > :global(button:not(.menu-btn):not(.danger)) {
      flex: 1 1 calc(50% - 4px);
      padding: 12px 10px;
      font-size: 1rem;
      min-height: 48px;
      min-width: 0;
    }
    .menu { flex: 0 0 auto; margin-left: auto; }
    .menu-btn { padding: 12px 18px; min-height: 48px; font-size: 1.2rem; }
    .menu-items button { padding: 12px 14px; font-size: .95rem; min-height: 44px; }
    .toolbar { gap: 8px; }
    .search { padding: 10px 12px; font-size: 1rem; min-height: 44px; }
    .seg button { padding: 10px 14px; font-size: .9rem; min-height: 40px; }
    .group-select { padding: 10px 12px; font-size: .95rem; min-height: 44px; }

    /* Модалки: кнопки «Быстрого входа» и т.п. — удобнее пальцем */
    .card .actions > :global(button) { min-height: 48px; padding: 12px 16px; font-size: 1rem; }
    .adhoc-pwd .eye { min-height: 44px; min-width: 44px; padding: 10px 12px; }
  }
</style>
