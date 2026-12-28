// SPDX-License-Identifier: Apache-2.0
export interface Extra {
  id: string;
  title: string;
  kind: 'model' | 'engine';
  bytes: number;
}
export interface Preview {
  release: { version: string; image: { bytes: number }; extras: Extra[] };
  cache: string;
}
export interface Drive {
  name: string;
  id: string;
  capacity: number;
  confirmation: string;
}
export interface Progress {
  phase: string;
  done: number;
  total: number;
}
export type Output =
  | { kind: 'image'; capacity: number }
  | { kind: 'usb'; id: string; confirmation: string; backup: boolean };

type Api = {
  choose_release: Preview | null;
  choose_file: string | null;
  media: Drive[];
  progress: Progress | null;
  run_creator: { data_bytes: number };
};
type Bridge = {
  invoke<T extends keyof Api>(command: T, params?: Record<string, unknown>): Promise<Api[T]>;
};

export function invoke<T extends keyof Api>(command: T, params?: Record<string, unknown>): Promise<Api[T]> {
  const ipc = (globalThis as { __TAURI_INTERNALS__?: Bridge }).__TAURI_INTERNALS__;
  return ipc ? ipc.invoke(command, params) : Promise.reject('Open this screen in Ever Fire USB Creator.');
}

const mib = 2 ** 20;
export const reserve = 4 * 2 ** 30;
const align = (n: number, boundary: number) => Math.ceil(n / boundary) * boundary;

// Preview only. The Rust writer checks geometry and the signed selection independently.
export function layout(base: number, selection: Extra[], capacity: number) {
  const payload = selection.reduce((sum, item) => sum + item.bytes, 0);
  const pack = selection.reduce((sum, item) => sum + align(item.bytes, 4096), mib);
  const used = base + align(pack, mib);
  const remaining = capacity - used;
  return { used, remaining, download: base + payload, fits: remaining >= reserve };
}

export function size(bytes: number) {
  if (bytes < 1024) return String(bytes) + ' B';
  if (bytes < mib) return (bytes / 1024).toFixed(1) + ' KiB';
  if (bytes < 2 ** 30) return (bytes / mib).toFixed(1) + ' MiB';
  return (bytes / 2 ** 30).toFixed(2) + ' GiB';
}
