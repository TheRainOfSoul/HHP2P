<script lang="ts">
  import { onMount } from "svelte";
  import "$lib/app.css";
  import { initTheme } from "$lib/theme.svelte";
  import { update, checkOnStart, installAndRestart } from "$lib/updater.svelte";
  let { children } = $props();
  onMount(() => { initTheme(); checkOnStart(); });
</script>

{@render children()}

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
