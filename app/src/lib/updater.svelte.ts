// Автообновление с GitHub Releases. ПК-only.
// В dev не беспокоим пользователя. В release проверяем раз при старте.
// ponytail: без расписания — Tauri перезапустит проверку при следующем запуске.
import { platform } from "@tauri-apps/plugin-os";

export const update = $state<{ version: string | null; busy: boolean; error: string | null }>({
  version: null,
  busy: false,
  error: null,
});

export async function checkOnStart() {
  // Android/iOS: нет updater плагина (Google Play запрещает)
  try { if (platform() !== "windows" && platform() !== "linux" && platform() !== "macos") return; } catch { return; }
  // dev-сборка: не проверять
  // @ts-expect-error vite инъектит
  if (import.meta.env.DEV) return;
  try {
    const { check } = await import("@tauri-apps/plugin-updater");
    const found = await check();
    if (found) update.version = found.version;
  } catch (e) {
    // GitHub может быть недоступен — молча
    update.error = String(e);
  }
}

export async function installAndRestart() {
  if (update.busy) return;
  update.busy = true;
  try {
    const { check } = await import("@tauri-apps/plugin-updater");
    const { relaunch } = await import("@tauri-apps/plugin-process");
    const found = await check();
    if (!found) { update.version = null; return; }
    await found.downloadAndInstall();
    await relaunch();
  } catch (e) {
    update.error = String(e);
  } finally {
    update.busy = false;
  }
}
