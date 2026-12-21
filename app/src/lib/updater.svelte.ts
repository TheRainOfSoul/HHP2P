// Автообновление HHP2P.
// ПК: родной tauri-plugin-updater + latest.json на GitHub Releases.
// Android: plugin-updater не работает (Google Play запрещает in-app install без REQUEST_INSTALL_PACKAGES
// и JNI-прослойки). Ponytail-путь — проверяем GitHub API, при новой версии показываем баннер
// с кнопкой «Скачать APK», которая открывает URL в системном браузере; дальше Android сам
// предложит установить (пользователь один раз разрешает «неизвестные источники» для HHP2P).
import { platform } from "@tauri-apps/plugin-os";
import { getVersion } from "@tauri-apps/api/app";
import { open as shellOpen } from "@tauri-apps/plugin-shell";

export const update = $state<{ version: string | null; busy: boolean; error: string | null; apk_url: string | null }>({
  version: null,
  busy: false,
  error: null,
  apk_url: null,
});

const REPO = "TheRainOfSoul/HHP2P";

function cmpSemver(a: string, b: string): number {
  const pa = a.replace(/^v/, "").split(".").map((x) => parseInt(x, 10) || 0);
  const pb = b.replace(/^v/, "").split(".").map((x) => parseInt(x, 10) || 0);
  for (let i = 0; i < 3; i++) if (pa[i] !== pb[i]) return pa[i] - pb[i];
  return 0;
}

async function checkAndroid() {
  try {
    const resp = await fetch(`https://api.github.com/repos/${REPO}/releases/latest`);
    if (!resp.ok) return;
    const rel = await resp.json();
    const latest = String(rel.tag_name ?? "").replace(/^v/, "");
    if (!latest) return;
    const current = await getVersion();
    if (cmpSemver(latest, current) <= 0) return;
    const apk = (rel.assets as Array<{ name: string; browser_download_url: string }> | undefined)
      ?.find((a) => a.name?.toLowerCase().endsWith(".apk"));
    if (!apk) return;
    update.version = latest;
    update.apk_url = apk.browser_download_url;
  } catch (e) {
    update.error = String(e);
  }
}

export async function checkOnStart() {
  // dev-сборка: не беспокоим
  if (import.meta.env.DEV) return;
  let plat: string;
  try { plat = platform(); } catch { return; }
  if (plat === "android" || plat === "ios") {
    await checkAndroid();
    return;
  }
  if (plat !== "windows" && plat !== "linux" && plat !== "macos") return;
  try {
    const { check } = await import("@tauri-apps/plugin-updater");
    const found = await check();
    if (found) update.version = found.version;
  } catch (e) {
    update.error = String(e);
  }
}

export async function installAndRestart() {
  if (update.busy) return;
  update.busy = true;
  try {
    if (update.apk_url) {
      // Android: открываем URL APK в системном браузере, дальше ОС спросит «установить?»
      await shellOpen(update.apk_url);
      return;
    }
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
