import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { platform as tauriPlatform } from "@tauri-apps/plugin-os";

export type Device = {
  id: number;
  title: string;
  serial: string;
  host: string;
  port: number;
  login: string;
  /** Внутренний memoize рабочего пути: 'easy4ip'/'amcrest' — родной DHP2P, 'dmss' — через sidecar. UI не показывает. */
  cloud: "easy4ip" | "amcrest" | "dmss";
  note: string;
  group: string;
  created_at: number;
};

export type DeviceInput = {
  title: string;
  serial: string;
  host?: string;
  port?: number;
  login?: string;
  password: string;
  note?: string;
  group?: string;
};

export type DiscoveredDevice = {
  serial: string;
  name: string;
  model: string;
  ip: string;
  mac: string;
  vendor: string;
  http_port: number;
};

export type Status = { online: boolean | null; checked_at: number };
export type StatusMap = Record<number, Status>;

// Платформа — для условного рендера (внешний браузер только на Windows)
let _mobile: boolean | null = null;
export const platform = {
  get mobile(): boolean {
    if (_mobile !== null) return _mobile;
    try {
      const p = tauriPlatform();
      _mobile = p === "android" || p === "ios";
    } catch {
      _mobile = false;
    }
    return _mobile;
  },
};

export type Channel = { number: number; name: string };
export type DeviceLink = { address: string; web_address: string; login: string; channels: Channel[] };

export type ImportReport = { created: string[]; updated: string[]; skipped: number; errors: string[] };

export type AdhocInput = { serial: string; login?: string; password: string; port?: number };
export type AdhocHandle = { id: number; title: string; serial: string };

export const api = {
  listDevices: () => invoke<Device[]>("list_devices"),
  addDevice: (input: DeviceInput) => invoke<Device>("add_device", { input }),
  updateDevice: (id: number, input: DeviceInput) => invoke<Device>("update_device", { id, input }),
  deleteDevice: (id: number) => invoke<void>("delete_device", { id }),
  statusAll: () => invoke<StatusMap>("status_all"),
  openDevice: (id: number) => invoke<DeviceLink>("open_device", { id }),
  openDeviceWeb: (id: number) => invoke<void>("open_device_web", { id }),
  closeDevice: (id: number) => invoke<void>("close_device", { id }),
  devicePassword: (id: number) => invoke<string>("device_password", { id }),
  testDevice: (id: number) => invoke<string>("test_device", { id }),
  configExport: (id: number, path: string) => invoke<void>("config_export", { id, path }),
  configImport: (id: number, path: string) => invoke<string>("config_import", { id, path }),
  importSmartPss: (path: string) => invoke<ImportReport>("import_smartpss", { path }),
  exportDevices: (path: string) => invoke<number>("export_devices", { path }),
  listGroups: () => invoke<string[]>("list_groups"),
  discoverLan: () => invoke<DiscoveredDevice[]>("discover_lan"),
  registerAdhoc: (input: AdhocInput) => invoke<AdhocHandle>("register_adhoc", { input }),
  adhocMeta: (id: number) => invoke<[string, string]>("adhoc_meta", { id }),
};

/** Подписка на изменения статуса. Возвращает функцию отписки. */
export async function onStatusChanged(cb: (id: number, online: boolean | null) => void): Promise<UnlistenFn> {
  return await listen<[number, boolean | null]>("status_changed", (e) => cb(e.payload[0], e.payload[1]));
}
