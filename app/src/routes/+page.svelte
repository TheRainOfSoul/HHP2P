<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { goto } from "$app/navigation";
  import type { UnlistenFn } from "@tauri-apps/api/event";
  import { open as openDialog, save as saveDialog, message as showMessage } from "@tauri-apps/plugin-dialog";
  import { api, platform, onStatusChanged, type Device, type StatusMap, type ImportReport } from "$lib/api";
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

  const visible = $derived.by(() => {
    const q = search.trim().toLowerCase();
    return devices.filter((d) => {
      if (filter === "online" && statuses[d.id]?.online !== true) return false;
      if (filter === "offline" && statuses[d.id]?.online !== false) return false;
      if (!q) return true;
      return d.title.toLowerCase().includes(q)
        || d.serial.toLowerCase().includes(q)
        || (d.note ?? "").toLowerCase().includes(q)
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
      <button onclick={importSmartPss} disabled={importBusy} title="Импорт списка устройств из device.xml SmartPSS Lite (пароли задаются вручную)">
        {importBusy ? "Импортирую…" : "Импорт SmartPSS"}
      </button>
      <button onclick={exportList} disabled={devices.length === 0} title="Сохранить список устройств в JSON (без паролей)">Экспорт списка</button>
    {/if}
    <button class="primary" onclick={openAdd}>+ Добавить устройство</button>
  </header>

  {#if loading}
    <p class="muted">Загрузка…</p>
  {:else if error}
    <p class="err">Ошибка: {error} <button onclick={reload}>Повторить</button></p>
  {:else if devices.length === 0}
    <p class="muted">Пока нет устройств. Нажмите «Добавить» и введите серийный номер.</p>
  {:else}
    <div class="toolbar">
      <input type="search" bind:value={search} placeholder="Поиск: название, серийный, адрес, заметка" class="search" />
      <div class="seg">
        {#each [["all", `Все (${devices.length})`], ["online", `В сети (${devices.filter((d) => statuses[d.id]?.online === true).length})`], ["offline", `Не в сети (${devices.filter((d) => statuses[d.id]?.online === false).length})`]] as [m, label] (m)}
          <button class:on={filter === m} onclick={() => (filter = m as "all" | "online" | "offline")}>{label}</button>
        {/each}
      </div>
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
    main { padding: 12px; }
    header { flex-wrap: wrap; gap: 8px; }
    h1 { font-size: 1.2rem; }
    header :global(button) { padding: 6px 10px; font-size: .9rem; }

    /* Карточки вместо таблицы */
    table, tbody, tr, td { display: block; width: 100%; }
    thead { display: none; }
    tr {
      border: 1px solid var(--border);
      border-radius: 10px;
      padding: 10px 12px;
      margin-bottom: 10px;
      background: var(--card);
    }
    td { border: 0; padding: 4px 0; }
    td:first-child { display: inline-block; width: auto; padding-right: 8px; vertical-align: middle; }
    td:nth-child(2) { display: inline-block; width: calc(100% - 24px); vertical-align: middle; }
    .mono { font-size: .85rem; word-break: break-all; color: var(--muted); }
    .pwd { display: flex; align-items: center; gap: 4px; margin-top: 6px; }
    .pwd-value { flex: 1; min-width: 0; }
    .actions {
      justify-content: flex-start;
      flex-wrap: wrap;
      gap: 6px;
      margin-top: 8px;
    }
    .actions > :global(button.primary),
    .actions > :global(button:not(.menu-btn):not(.danger)) {
      flex: 1 1 calc(50% - 3px);
      padding: 8px 10px;
      font-size: .9rem;
      min-width: 0;
    }
    .menu { flex: 0 0 auto; margin-left: auto; }
    .menu-btn { padding: 8px 14px; }
    .toolbar { gap: 6px; }
    .seg button { padding: 6px 10px; }
  }
</style>
