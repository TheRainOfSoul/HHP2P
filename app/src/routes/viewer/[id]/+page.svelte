<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { onDestroy } from "svelte";
  import { open as shellOpen } from "@tauri-apps/plugin-shell";
  import { api, platform, type Device, type DeviceLink } from "$lib/api";
  import CameraGrid from "$lib/CameraGrid.svelte";

  const id = $derived(Number(page.params.id));

  let device = $state<Device | null>(null);
  let link = $state<DeviceLink | null>(null);
  let password = $state("");
  // Вкладка выбирается на главной (?tab=web|cams), переключатель внутри страницы не нужен
  const tab = $derived<"web" | "cams">(page.url.searchParams.get("tab") === "web" ? "web" : "cams");
  let loading = $state(true);
  let error = $state("");

  async function connect(forId: number) {
    loading = true;
    error = "";
    try {
      if (forId < 0) {
        // Одноразовое подключение — метаданные из AdhocState, в listDevices его нет.
        const [title, serial] = await api.adhocMeta(forId);
        device = { id: forId, title, serial, host: "", port: 0, login: "", cloud: "easy4ip", note: "", group: "", created_at: 0 };
      } else {
        const list = await api.listDevices();
        device = list.find((d) => d.id === forId) ?? null;
        if (!device) throw new Error("устройство не найдено");
      }
      [link, password] = await Promise.all([api.openDevice(forId), api.devicePassword(forId)]);
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  // Переподключение при смене id (SvelteKit может реюзать компонент между /viewer/1 и /viewer/2).
  // Старый туннель закрываем до открытия нового, и при уходе со страницы.
  let active = $state<number | null>(null);
  $effect(() => {
    const next = id;
    if (active === next) return;
    const prev = active;
    active = next;
    (async () => {
      if (prev !== null) { try { await api.closeDevice(prev); } catch { /* ignore */ } }
      if (next) await connect(next);
    })();
  });
  onDestroy(() => {
    if (active !== null) api.closeDevice(active).catch(() => {});
  });

  async function openExternal() {
    if (!link) return;
    // внешний браузер — через прокси тоже, чтобы заголовки XFO/CSP не мешали (на будущее;
    // обычно браузеру они не мешают, но URL один и тот же для простоты)
    await shellOpen(`http://${link.web_address}/`).catch((e) => (error = String(e)));
  }
</script>

<main>
  <header>
    <button onclick={() => goto("/")}>← Назад</button>
    <h1>{device?.title ?? "Устройство"}</h1>
    <span class="serial">{device?.serial ?? ""}</span>
    <span class="grow"></span>
    {#if !platform.mobile && link && tab === "web"}
      <button onclick={openExternal} title="Открыть веб-интерфейс в системном браузере">В браузере</button>
    {/if}
  </header>

  {#if loading}
    <div class="center muted">Подключаюсь к устройству… (до 45 с)</div>
  {:else if error}
    <div class="center">
      <p class="err">{error}</p>
      <button onclick={() => connect(id)}>Повторить</button>
    </div>
  {:else if link}
    <div class="body">
      {#if tab === "cams"}
        <CameraGrid address={link.address} login={link.login} {password} channels={link.channels} />
      {:else}
        <iframe
          title="Веб-интерфейс устройства"
          src="http://{link.web_address}/"
          sandbox="allow-scripts allow-forms allow-same-origin allow-popups allow-modals"
        ></iframe>
      {/if}
    </div>
  {/if}
</main>

<style>
  main {
    padding: max(12px, env(safe-area-inset-top)) max(12px, env(safe-area-inset-right)) max(12px, env(safe-area-inset-bottom)) max(12px, env(safe-area-inset-left));
    display: flex; flex-direction: column; gap: 10px; height: 100vh; box-sizing: border-box;
  }
  header { display: flex; align-items: center; gap: 12px; }
  h1 { margin: 0; font-size: 1.1rem; }
  .serial { font-family: ui-monospace, Consolas, monospace; color: var(--muted); font-size: .9rem; }
  .grow { flex: 1; }
  .body { flex: 1; min-height: 0; display: flex; }
  .body > :global(*) { flex: 1; min-height: 0; }
  iframe { width: 100%; height: 100%; border: 0; background: #fff; }
  .muted { color: var(--muted); }
  .err { color: var(--err); }
  .center { text-align: center; padding: 30px; }

  @media (max-width: 640px) {
    header { gap: 8px; }
    header :global(button) { padding: 10px 14px; font-size: .95rem; min-height: 44px; }
    h1 { font-size: 1rem; flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .serial { display: none; }
    .center :global(button) { padding: 12px 18px; font-size: 1rem; min-height: 48px; }
  }
</style>
