// Открытые вкладки устройств. P2P-туннель остаётся живым, пока запись есть в списке;
// «Назад» просто уходит со страницы, «✕» в шапке или на вкладке — закрывает туннель.
import { api } from "./api";

export type OpenTab = { id: number; title: string; serial: string; tab: "web" | "cams" };

export const tabs = $state<{ list: OpenTab[] }>({ list: [] });

export function upsertTab(entry: OpenTab) {
  const i = tabs.list.findIndex((t) => t.id === entry.id);
  if (i >= 0) tabs.list[i] = entry;
  else tabs.list.push(entry);
}

export async function closeTab(id: number) {
  tabs.list = tabs.list.filter((t) => t.id !== id);
  try { await api.closeDevice(id); } catch { /* уже закрыт — ок */ }
}
