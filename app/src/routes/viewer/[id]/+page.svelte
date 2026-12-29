<script lang="ts">
  import { page } from "$app/state";
  import { openTab } from "$lib/openTabs.svelte";

  // Страница — просто URL-якорь: сами панели живут в layout и переживают переключения.
  const id = $derived(Number(page.params.id));
  const tab = $derived<"web" | "cams">(page.url.searchParams.get("tab") === "web" ? "web" : "cams");
  $effect(() => { if (id) openTab(id, tab); });
</script>
