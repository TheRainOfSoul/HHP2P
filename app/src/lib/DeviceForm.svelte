<script lang="ts">
  import { onMount } from "svelte";
  import { api, type Device, type DeviceInput } from "$lib/api";

  let { device = null, onSaved, onCancel }: {
    device?: Device | null;
    onSaved: (d: Device) => void;
    onCancel: () => void;
  } = $props();

  // Снимок в const — компонент пересоздаётся при каждом открытии модалки ({#if showForm}).
  // svelte-ignore state_referenced_locally
  const d = device;
  let title = $state(d?.title ?? "");
  let serial = $state(d?.serial ?? "");
  let login = $state(d?.login ?? "admin");
  let password = $state("");
  let showPwd = $state(false);
  let note = $state(d?.note ?? "");
  let group = $state(d?.group ?? "");
  let existingGroups = $state<string[]>([]);
  let error = $state("");
  let busy = $state(false);
  let testing = $state(false);
  let testLog = $state("");

  async function diagnose() {
    if (!d?.id || testing) return;
    testing = true;
    testLog = "Делаю рукопожатие в обоих облаках (до 50 с)…";
    try {
      testLog = await api.testDevice(d.id);
    } catch (e) {
      testLog = String(e);
    } finally {
      testing = false;
    }
  }

  // Подгрузить текущий пароль из БД — чтобы было видно и чтобы случайно не стереть.
  // На бэке update тоже защищён: пустое поле = «не менять». Это двойная страховка.
  onMount(async () => {
    try { existingGroups = await api.listGroups(); } catch { /* пустой список — datalist без подсказок */ }
    if (d?.id) {
      try {
        const loaded = await api.devicePassword(d.id);
        // Если пользователь уже успел что-то ввести — не затираем его ввод
        if (!password) password = loaded;
      } catch { /* пустой — задаст вручную */ }
    }
  });

  async function save(e: Event) {
    e.preventDefault();
    if (busy) return;
    busy = true;
    error = "";
    try {
      const input: DeviceInput = { title, serial: serial.trim(), login, password, note, group: group.trim() };
      const saved = device ? await api.updateDevice(device.id, input) : await api.addDevice(input);
      onSaved(saved);
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="overlay" role="dialog" aria-modal="true">
  <form class="card" onsubmit={save}>
    <h2>{device ? "Изменить устройство" : "Добавить устройство"}</h2>

    <label>Название
      <input bind:value={title} required maxlength="80" placeholder="Например: Кафе ул. Абовян, вход" />
    </label>

    <label>Серийный номер (P2P)
      <input bind:value={serial} required maxlength="32" placeholder="4A05xxx..." autocapitalize="characters" autocomplete="off" />
    </label>

    <div class="row">
      <label style="flex:1">Логин
        <input bind:value={login} maxlength="32" autocomplete="off" />
      </label>
      <label style="flex:1">Пароль
        <div class="pwd">
          <input type={showPwd ? "text" : "password"} bind:value={password} maxlength="64" autocomplete="off" />
          <button type="button" class="eye" title={showPwd ? "Скрыть" : "Показать"} onclick={() => (showPwd = !showPwd)}>{showPwd ? "🙈" : "👁"}</button>
        </div>
      </label>
    </div>

    <label>Группа
      <input bind:value={group} maxlength="40" list="existing-groups" placeholder="Напр.: Кафе, Склад, Офис — объединяет устройства в фильтре" />
      <datalist id="existing-groups">
        {#each existingGroups as g (g)}<option value={g}></option>{/each}
      </datalist>
    </label>

    <label>Заметка
      <input bind:value={note} maxlength="200" placeholder="Необязательно" />
    </label>

    {#if error}<p class="err">{error}</p>{/if}

    {#if testLog}
      <pre class="log">{testLog}</pre>
    {/if}

    <div class="row end">
      {#if d?.id}
        <button type="button" onclick={diagnose} disabled={testing}>{testing ? "Проверяю…" : "Диагностика"}</button>
      {/if}
      <button type="button" onclick={onCancel}>Отмена</button>
      <button type="submit" class="primary" disabled={busy}>{busy ? "Сохраняю…" : "Сохранить"}</button>
    </div>
  </form>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.4);
    display: grid;
    place-items: center;
    z-index: 100;
  }
  .card {
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 20px;
    width: min(460px, 92vw);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  h2 { margin: 0 0 4px; font-size: 1.15rem; }
  label { display: flex; flex-direction: column; gap: 4px; font-size: .85rem; color: var(--muted); }
  label input, label select { font-size: 1rem; color: var(--fg); }
  .row { display: flex; gap: 10px; }
  .row.end { justify-content: flex-end; margin-top: 4px; }
  .err { color: var(--err); margin: 0; font-size: .9rem; }
  .pwd { display: flex; gap: 6px; align-items: center; }
  .pwd input { flex: 1; }
  .eye { padding: 4px 8px; }
  .log { background: #0a0a0a; color: #ddd; padding: 10px; border-radius: 6px; font-size: .78rem; max-height: 240px; overflow: auto; white-space: pre-wrap; word-break: break-word; }
</style>
