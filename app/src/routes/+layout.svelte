<script lang="ts">
  import { onMount } from "svelte";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import "$lib/app.css";
  import { initTheme } from "$lib/theme.svelte";
  import { update, checkOnStart, installAndRestart } from "$lib/updater.svelte";
  import { tabs, closeTab } from "$lib/openTabs.svelte";
  import ViewerPane from "$lib/ViewerPane.svelte";
  let { children } = $props();

  const activeId = $derived.by(() => {
    const m = page.url.pathname.match(/^\/viewer\/(-?\d+)/);
    return m ? Number(m[1]) : null;
  });

  function gotoTab(t: { id: number; tab: "web" | "cams" }) {
    goto(`/viewer/${t.id}?tab=${t.tab}`);
  }
  async function onClose(id: number, e: MouseEvent) {
    e.stopPropagation();
    const wasActive = activeId === id;
    const list = tabs.list;
    const idx = list.findIndex((t) => t.id === id);
    await closeTab(id);
    if (wasActive) {
      const remaining = tabs.list;
      if (remaining.length === 0) goto("/");
      else {
        const next = remaining[Math.min(idx, remaining.length - 1)];
        gotoTab(next);
      }
    }
  }

  onMount(() => { initTheme(); checkOnStart(); });
</script>

{#if tabs.list.length > 0}
  <nav class="tabs">
    <button class="home" onclick={() => goto("/")} title="Список устройств" class:on={activeId === null}>⌂</button>
    {#each tabs.list as t (t.id)}
      <button class="tab" class:on={activeId === t.id} onclick={() => gotoTab(t)} title="{t.id < 0 ? t.serial : t.title} — {t.tab === 'web' ? 'Веб' : 'Камеры'}">
        <span class="label">{t.id < 0 ? t.serial : t.title}</span>
        <span
          class="x"
          role="button"
          tabindex="0"
          aria-label="Закрыть {t.title}"
          onclick={(e) => onClose(t.id, e)}
          onkeydown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); onClose(t.id, e as unknown as MouseEvent); } }}
        >✕</span>
      </button>
    {/each}
  </nav>
{/if}

<!-- Главная рендерится через children при пути `/`; для путей /viewer/[id] children пустой. -->
<div class="route" class:hidden={activeId !== null}>
  {@render children()}
</div>

<!-- Открытые панели не размонтируются — iframe и CameraGrid переживают переключение вкладок. -->
{#each tabs.list as t (t.id)}
  <div class="pane" class:hidden={activeId !== t.id}>
    <ViewerPane {t} />
  </div>
{/each}

{#if update.version}
  <div class="update-banner">
    <span>Доступно обновление HHP2P {update.version}</span>
    <button onclick={installAndRestart} disabled={update.busy}>
      {update.busy
        ? (update.apk_url ? "Открываю…" : "Устанавливается…")
        : (update.apk_url ? "Скачать APK" : "Установить и перезапустить")}
    </button>
  </div>
{/if}

<style>
  .tabs {
    display: flex;
    gap: 2px;
    padding: max(6px, env(safe-area-inset-top)) 8px 0 8px;
    background: var(--border);
    overflow-x: auto;
    scrollbar-width: thin;
    position: sticky;
    top: 0;
    z-index: 50;
  }
  .tabs::-webkit-scrollbar { height: 4px; }
  .home {
    flex: 0 0 auto;
    padding: 6px 12px;
    border: 0;
    border-radius: 8px 8px 0 0;
    background: transparent;
    color: var(--muted);
    font-size: 1rem;
    cursor: pointer;
  }
  .home.on { background: var(--card); color: var(--fg); }
  .tab {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 4px 6px 10px;
    border: 0;
    border-radius: 8px 8px 0 0;
    background: var(--border);
    color: var(--muted);
    max-width: 220px;
    cursor: pointer;
    font-size: .9rem;
  }
  .tab.on { background: var(--card); color: var(--fg); }
  .tab .label { max-width: 170px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tab .x {
    padding: 2px 6px;
    border-radius: 4px;
    font-size: .9rem;
    user-select: none;
  }
  .tab .x:hover { background: var(--err); color: #fff; }

  .route, .pane { height: calc(100vh - var(--tabs-h, 0px)); }
  .pane { display: flex; flex-direction: column; height: 100vh; }
  .hidden { display: none !important; }

  @media (max-width: 640px) {
    .tabs { padding-top: max(6px, env(safe-area-inset-top)); }
    .home { padding: 10px 14px; min-height: 40px; font-size: 1.1rem; }
    .tab { padding: 10px 4px 10px 12px; font-size: .95rem; min-height: 40px; max-width: 170px; }
    .tab .x { padding: 6px 10px; font-size: 1rem; min-width: 32px; text-align: center; }
  }

  .update-banner {
    position: fixed;
    bottom: 12px;
    right: 12px;
    background: var(--c-surface, #222);
    color: var(--c-text, #fff);
    border: 1px solid var(--c-border, #444);
    border-radius: 8px;
    padding: 8px 12px;
    display: flex;
    gap: 10px;
    align-items: center;
    box-shadow: 0 4px 16px rgba(0,0,0,0.3);
    z-index: 9999;
    font-size: 13px;
  }
  .update-banner button {
    padding: 4px 10px;
    border-radius: 6px;
    cursor: pointer;
  }
  .update-banner button:disabled { opacity: 0.6; cursor: wait; }
</style>
