<script lang="ts">
  import { goto } from "$app/navigation";
  import { open as shellOpen } from "@tauri-apps/plugin-shell";
  import { platform } from "./api";
  import CameraGrid from "./CameraGrid.svelte";
  import { tabs, closeTab, reconnectTab, type OpenTab } from "./openTabs.svelte";

  let { t }: { t: OpenTab } = $props();

  async function openExternal() {
    if (!t.link) return;
    await shellOpen(`http://${t.link.web_address}/`).catch((e) => (t.error = String(e)));
  }
  async function closeAndBack() {
    const idx = tabs.list.findIndex((x) => x.id === t.id);
    await closeTab(t.id);
    const rest = tabs.list;
    if (rest.length === 0) { goto("/"); return; }
    const next = rest[Math.min(idx, rest.length - 1)];
    goto(`/viewer/${next.id}?tab=${next.tab}`);
  }
</script>

<main>
  <header>
    <button onclick={() => goto("/")} title="К списку устройств (туннель остаётся открытым)">← Назад</button>
    <h1>{t.title}</h1>
    <span class="serial">{t.serial}</span>
    <span class="grow"></span>
    {#if !platform.mobile && t.link && t.tab === "web"}
      <button onclick={openExternal} title="Открыть веб-интерфейс в системном браузере">В браузере</button>
    {/if}
    <button class="close" onclick={closeAndBack} title="Закрыть соединение и вкладку">✕</button>
  </header>

  {#if t.loading}
    <div class="center muted">Подключаюсь к устройству… (до 45 с)</div>
  {:else if t.error}
    <div class="center">
      <p class="err">{t.error}</p>
      <button onclick={() => reconnectTab(t.id)}>Повторить</button>
    </div>
  {:else if t.link}
    <div class="body">
      {#if t.tab === "cams"}
        <CameraGrid address={t.link.address} login={t.link.login} password={t.password} channels={t.link.channels} />
      {:else}
        <iframe
          title="Веб-интерфейс устройства"
          src="http://{t.link.web_address}/"
          sandbox="allow-scripts allow-forms allow-same-origin allow-popups allow-modals"
        ></iframe>
      {/if}
    </div>
  {/if}
</main>

<style>
  main {
    display: flex; flex-direction: column; gap: 10px; height: 100%; box-sizing: border-box;
    padding: 12px max(12px, env(safe-area-inset-right)) max(12px, env(safe-area-inset-bottom)) max(12px, env(safe-area-inset-left));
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

  .close { background: var(--err); color: #fff; }
  .close:hover { opacity: .85; }

  @media (max-width: 640px) {
    header { gap: 8px; }
    header :global(button) { padding: 10px 14px; font-size: .95rem; min-height: 44px; }
    h1 { font-size: 1rem; flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .serial { display: none; }
    .close { min-width: 44px; padding: 10px 14px; font-size: 1.1rem; }
    .center :global(button) { padding: 12px 18px; font-size: 1rem; min-height: 48px; }
  }
</style>
