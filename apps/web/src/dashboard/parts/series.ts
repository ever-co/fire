// SPDX-License-Identifier: Apache-2.0
// The ranges the readings are asked for, and a `sample` event read as the newest point of a series
// (spec F14, D-F14-13; F18, D-F18-7, D-F18-23 item 3). The page's own numbers live here, in its parts.

import type { Sample, SeriesMetric } from '../../shared/api/fire-v1.gen';

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;
const DAY_MS = 24 * HOUR_MS;

/** The three ranges of D-F14-13, each the server's to reduce at the step it chooses. */
export const RANGES = ['live', 'day', 'month'] as const;
export type Range = (typeof RANGES)[number];

/** A day, in seconds: the step of usage by day (F18 D-F18-23). */
export const DAY_S = DAY_MS / 1000;

const SPAN_MS: Record<Range, number> = { live: 15 * MINUTE_MS, day: DAY_MS, month: 30 * DAY_MS };

/** The query of one range as of `now`: `from` and `to`, as the contract's pattern writes a moment. */
export function windowOf(range: Range, now: Date): { from: string; to: string } {
  return { from: new Date(now.getTime() - SPAN_MS[range]).toISOString(), to: now.toISOString() };
}

/**
 * The figure a `sample` event carries for one series, or none: the processor's, the memory's and the
 * models volume's for the machine, a device's by its stable id. A figure the sample does not carry is
 * no point — a gap — never nought.
 */
export function figureOf(sample: Sample, metric: SeriesMetric, device?: string): number | undefined {
  const reading = device === undefined ? undefined : sample.devices?.find((one) => one.id === device);
  const value = ((): number | null | undefined => {
    switch (metric) {
      case 'cpu.busy_percent':
        return sample.cpu?.busy_percent;
      case 'memory.available_bytes':
        return sample.memory?.available_bytes;
      case 'memory.total_bytes':
        return sample.memory?.total_bytes;
      case 'storage.models_free_bytes':
        return sample.storage?.models_free_bytes;
      case 'device.utilization_percent':
        return reading?.utilization_percent;
      case 'device.memory_used_bytes':
        return reading?.memory_used_bytes;
      case 'device.memory_total_bytes':
        return reading?.memory_total_bytes;
      case 'device.temperature_celsius':
        return reading?.temperature_celsius;
      case 'device.power_watts':
        return reading?.power_watts;
      default:
        return undefined;
    }
  })();
  return value === null ? undefined : value;
}
