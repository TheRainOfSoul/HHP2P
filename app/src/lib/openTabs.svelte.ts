// Открытые вкладки устройств. P2P-туннель и смонтированная панель (iframe/CameraGrid)
// живут, пока запись есть в списке. «Назад» просто уходит со страницы, «✕» закрывает.
import { api, type DeviceLink } from "./api";

export type OpenTab = {
  id: number;
  title: string;
  serial: string;
  tab: "web" | "cams";
  link: DeviceLink | null;
  password: string;
  error: string;
  loading: boolean;
};

export const tabs = $state<{ list: OpenTab[] }>({ list: [] });

function find(id: number): OpenTab | undefined {
  return tabs.list.find((t) => t.id === id);
}

export async function openTab(id: number, tab: "web" | "cams"): Promise<void> {
  const existing = find(id);
  if (existing) {
    // Та же вкладка с рабочим линком — ничего не делаем.
    if (existing.tab === tab && existing.link && !existing.error) return;
    // Смена режима (web↔cams) для того же устройства — туннель переиспользуем.
    existing.tab = tab;
    if (existing.link && !existing.error) return;
    existing.error = "";
    existing.loading = true;
    await resolveConnection(existing);
    return;
  }
  const entry: OpenTab = {
    id,
    title: "…",
    serial: "",
    tab,
    link: null,
    password: "",
    error: "",
    loading: true,
  };
  tabs.list.push(entry);
  await resolveConnection(entry);
}

async function resolveConnection(entry: OpenTab) {
  try {
    if (entry.id < 0) {
      const [title, serial] = await api.adhocMeta(entry.id);
      entry.title = title;
      entry.serial = serial;
    } else {
      const list = await api.listDevices();
      const d = list.find((x) => x.id === entry.id);
      if (!d) throw new Error("устройство не найдено");
      entry.title = d.title;
      entry.serial = d.serial;
    }
    const [link, password] = await Promise.all([api.openDevice(entry.id), api.devicePassword(entry.id)]);
    entry.link = link;
    entry.password = password;
  } catch (e) {
    entry.error = String(e);
  } finally {
    entry.loading = false;
  }
}

export async function reconnectTab(id: number): Promise<void> {
  const t = find(id);
  if (!t) return;
  t.error = "";
  t.loading = true;
  t.link = null;
  await resolveConnection(t);
}

export async function closeTab(id: number): Promise<void> {
  tabs.list = tabs.list.filter((t) => t.id !== id);
  try { await api.closeDevice(id); } catch { /* уже закрыт — ок */ }
}
