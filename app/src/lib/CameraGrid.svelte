<script lang="ts" module>
  // Проигрыватель Dahua H5PlayerWEBSDK: обычный скрипт с window.PlayerControl; пути /module/* зашиты внутри.
  let loading: Promise<void> | null = null;
  function loadPlayer(): Promise<void> {
    if ((window as unknown as { PlayerControl?: unknown }).PlayerControl) return Promise.resolve();
    loading ??= new Promise((resolve, reject) => {
      const s = document.createElement("script");
      s.src = "/module/PlayerControl.js";
      s.onload = () => resolve();
      s.onerror = () => {
        loading = null;
        reject(new Error("не загрузился проигрыватель видео"));
      };
      document.head.appendChild(s);
    });
    return loading;
  }
  type Player = { init(c: HTMLCanvasElement, v: HTMLVideoElement): void; connect(): void; stop(): void; close(): void; on(ev: string, f: (e: never) => void): void };
  type PlayerCtor = new (o: Record<string, unknown>) => Player;
</script>

<script lang="ts">
  import { onMount } from "svelte";
  import type { Channel } from "$lib/api";
  import { platform } from "$lib/api";

  // Мультиэкран (только live). Архив/диски/снимки — на следующих шагах.
  let { address, login, password, channels }: {
    address: string; login: string; password: string; channels: Channel[];
  } = $props();

  // На телефоне больше 4 камер одновременно декодировать тяжело
  const LAYOUTS = platform.mobile ? [1, 4] : [1, 4, 9, 16];
  // svelte-ignore state_referenced_locally
  let layout = $state<number>(channels.length <= 1 ? 1 : 4);
  let page = $state(0);
  let single = $state<number | null>(null);
  let ready = $state(false);
  let error = $state("");

  const pages = $derived(Math.max(1, Math.ceil(channels.length / layout)));
  const pageSafe = $derived(Math.min(Math.max(0, page), pages - 1));
  const shown = $derived(
    single !== null
      ? channels.filter((c) => c.number === single)
      : channels.slice(pageSafe * layout, pageSafe * layout + layout),
  );
  const cols = $derived(single !== null ? 1 : Math.ceil(Math.sqrt(layout)));
  // Если channels/layout изменились и page оказался за пределами — подтягиваем.
  $effect(() => { if (page !== pageSafe) page = pageSafe; });

  onMount(async () => {
    try {
      await loadPlayer();
      ready = true;
    } catch (e) {
      error = String(e);
    }
  });

  // Svelte-действие: проигрыватель на ячейке; смена канала/потока — пересоздание, ячейка ушла — закрытие
  type Params = { channel: number; subtype: number };
  function player(cell: HTMLElement, params: Params) {
    let p: Player | null = null;
    let noVideoTimer: ReturnType<typeof setTimeout> | null = null;
    const status = cell.querySelector<HTMLElement>(".status")!;
    const canvas = cell.querySelector("canvas")!;
    const video = cell.querySelector("video")!;
    function clearNoVideoTimer() {
      if (noVideoTimer !== null) { clearTimeout(noVideoTimer); noVideoTimer = null; }
    }
    function open(o: Params) {
      status.textContent = "Подключаюсь…";
      status.hidden = false;
      canvas.style.display = video.style.display = "none";
      cell.style.removeProperty("--ar");
      const Ctor = (window as unknown as { PlayerControl: PlayerCtor }).PlayerControl;
      p = new Ctor({
        wsURL: `ws://${address}/rtspoverwebsocket`,
        rtspURL: `rtsp://${address}/cam/realmonitor?channel=${o.channel}&subtype=${o.subtype}&proto=Private3`,
        username: login,
        password,
        playback: false,
        lessRateCanvas: true,
      });
      const playing = () => {
        status.hidden = true;
        clearNoVideoTimer(); // поток пошёл — таймер «нет видео» больше не нужен
      };
      p.on("WorkerReady", () => p?.connect());
      const updateAr = () => {
        const w = canvas.width || video.videoWidth || 0;
        const h = canvas.height || video.videoHeight || 0;
        if (w > 0 && h > 0) cell.style.setProperty("--ar", `${w} / ${h}`);
      };
      p.on("DecodeStart", (e: { decodeMode: string; width?: number; height?: number }) => {
        (e.decodeMode === "video" ? video : canvas).style.display = "";
        if (e.width && e.height) cell.style.setProperty("--ar", `${e.width} / ${e.height}`);
        else updateAr();
        playing();
      });
      p.on("PlayStart", () => { playing(); updateAr(); });
      p.on("UpdateCanvas", () => { playing(); updateAr(); });
      p.on("Error", (e: { errorCode?: number | string }) => {
        clearNoVideoTimer();
        status.hidden = false;
        status.textContent = e?.errorCode === 202 ? "Нет связи с устройством"
          : e?.errorCode === 404 ? "Канал недоступен"
          : `Ошибка видео ${e?.errorCode ?? ""}`;
        // Освобождаем ресурсы — WebSocket/worker не оставляем в фоне
        try { p?.stop(); p?.close(); } catch { /* ignore */ }
        p = null;
      });
      noVideoTimer = setTimeout(() => {
        if (!status.hidden && status.textContent === "Подключаюсь…") {
          status.textContent = "Нет видео — устройство не отдаёт поток";
        }
        noVideoTimer = null;
      }, 20000);
      p.init(canvas, video);
    }
    function close() {
      clearNoVideoTimer();
      try { p?.stop(); p?.close(); } catch { /* уже закрыт */ }
      p = null;
    }
    open(params);
    return {
      update(next: Params) { close(); open(next); },
      destroy: close,
    };
  }
</script>

<div class="cams">
  <div class="bar">
    {#if single !== null}
      <button onclick={() => (single = null)}>← Все камеры</button>
      <span class="muted">{channels.find((c) => c.number === single)?.name} — основной поток</span>
    {:else}
      <div class="seg">
        {#each LAYOUTS as n (n)}
          <button class:on={layout === n} onclick={() => { layout = n; page = 0; }}>{n}</button>
        {/each}
      </div>
      {#if pages > 1}
        <button disabled={page === 0} onclick={() => page--}>←</button>
        <span class="muted">{page + 1} / {pages}</span>
        <button disabled={page >= pages - 1} onclick={() => page++}>→</button>
      {/if}
      <span class="muted hint">Двойной щелчок — камера на весь экран</span>
    {/if}
  </div>

  {#if error}
    <div class="err">Проигрыватель: {error}</div>
  {:else if !ready}
    <div class="muted center">Загружаю проигрыватель…</div>
  {:else}
    <div class="grid" class:single={shown.length === 1} style="grid-template-columns:repeat({cols}, 1fr)">
      {#each shown as c (c.number)}
        {@const subtype = single === c.number ? 0 : 1}
        <div
          class="cell"
          role="button"
          tabindex="0"
          ondblclick={() => (single = single === c.number ? null : c.number)}
          onkeydown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); single = single === c.number ? null : c.number; } }}
          use:player={{ channel: c.number, subtype }}
        >
          <canvas style="display:none"></canvas>
          <!-- svelte-ignore a11y_media_has_caption -->
          <video style="display:none" muted autoplay playsinline></video>
          <div class="label">{c.number}. {c.name}</div>
          <div class="status">Подключаюсь…</div>
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .cams { display: flex; flex-direction: column; height: 100%; min-height: 0; gap: 8px; }
  .bar { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .seg { display: inline-flex; border: 1px solid var(--border); border-radius: 6px; overflow: hidden; }
  .seg button { border: 0; border-radius: 0; padding: 4px 10px; background: var(--card); }
  .seg button.on { background: var(--accent); color: #fff; }
  .muted { color: var(--muted); }
  .hint { font-size: .85rem; }
  .err { color: var(--err); padding: 10px; }
  .center { text-align: center; padding: 30px; }
  .grid { flex: 1; display: grid; gap: 4px; min-height: 0; grid-auto-rows: 1fr; }
  .cell {
    position: relative;
    background: #000;
    border-radius: 4px;
    overflow: hidden;
    display: grid; place-items: center;
    min-height: 120px;
  }
  .grid.single .cell { width: 100%; height: 100%; min-height: 0; }
  /* Пропорции сохраняются — object-fit: contain, как в HHDesk. */
  .cell canvas,
  .cell video { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; display: block; }
  .label {
    position: absolute; top: 4px; left: 6px;
    background: rgba(0,0,0,.5); color: #fff;
    padding: 2px 6px; border-radius: 3px; font-size: .8rem; z-index: 2;
    pointer-events: none;
  }
  .status { color: #fff; font-size: .9rem; z-index: 1; }

  @media (max-width: 640px) {
    .bar { gap: 6px; }
    .bar :global(button) { padding: 10px 14px; font-size: .95rem; min-height: 44px; min-width: 44px; }
    .seg button { padding: 10px 14px; min-height: 44px; min-width: 44px; font-size: .95rem; }
  }
</style>
