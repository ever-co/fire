// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// What a plan's card says of a speed's basis and of how full a device is (spec F13, D-F13-98;
// F06, D-F06-92 to D-F06-94): each drawn from a member of the document, as text, and
// never an address. The figures below are the test's own: nothing here was measured.

import { describe, expect, it } from 'vitest';

import { words } from '../i18n/locale';
import type { MemoryPlan, SpeedEstimate } from '../shared/api/fire-v1.gen';
import { share } from '../shared/format';
import { draw, read } from '../test/dom';
import { MemoryShown, SpeedShown } from './sections/Candidate';

const w = words.candidate;

function speed(restsOn: SpeedEstimate['basis'][number]['rests_on']): SpeedEstimate {
  return {
    level: 'prior',
    tg_tps: { low: 30, mid: 40, high: 50 },
    depth: 0,
    basis: [
      {
        device: 'gpu:pci:0000:01:00.0',
        pool: 'vram',
        prior: 'prior.card.rated.fraction',
        prior_rows: 12,
        basis: 'derived',
        spread: 'p10-p90',
        of: 'summary.best_device_rated_bandwidth_gbps',
        bandwidth_gbps: 448,
        bytes_per_token: 2_000_000_000,
        rests_on: restsOn,
        overhead: { prior: 'prior.token-overhead', ms: 2.2, capped: true, reference_gb: 3.82 }
      }
    ]
  };
}

function plan(fill: MemoryPlan['devices'][number]['fill']): MemoryPlan {
  return {
    placement: 'full',
    context: 8192,
    context_native: 8192,
    devices: [
      {
        device: 'ram',
        pool: 'ram',
        budget_bytes: 120,
        headroom_bytes: 20,
        weights_bytes: 80,
        kv_bytes: 0,
        state_bytes: 0,
        planned_bytes: 80,
        spare_bytes: 20,
        fill
      }
    ],
    total_bytes: 80,
    notes: []
  };
}

describe("a speed's basis", () => {
  it('says it was derived from open community measurements, with its rows, and names no address', () => {
    const root = draw(() => (
      <SpeedShown
        speed={speed([
          { prior: 'prior.card.rated.fraction', kind: 'open-community-data', rows: 12 },
          { prior: 'prior.token-overhead', kind: 'open-community-data', rows: 7 }
        ])}
      />
    ));
    const text = read(root);
    expect(text).toContain(w.openCommunity({ n: '12', count: 12 }));
    expect(text).toContain(w.openCommunityOf({ n: '7', count: 7 }));
    expect(text).not.toContain(w.measuredRows({ rows: '12' }));
    expect(text).toContain(w.overhead({ ms: '2.2' }));
    expect(text).toContain(w.overheadCapped);
    expect(text).not.toContain('://');
  });

  it('gives a kind it has no sentence for no sentence, and the rows as before', () => {
    const text = read(draw(() => <SpeedShown speed={speed([{ prior: 'prior.card.rated.fraction', kind: 'a-later-kind', rows: 12 }])} />));
    expect(text).toContain(w.measuredRows({ rows: '12' }));
    expect(text).not.toContain(w.openCommunity({ n: '12', count: 12 }));
  });
});

describe('how full a device is', () => {
  it.each(['room', 'snug', 'tight'])('says the share and the word for %s', (label) => {
    const text = read(draw(() => <MemoryShown memory={plan({ share: 0.8, label })} />));
    expect(text).toContain(w.full({ share: share(0.8) }));
    expect(text).toContain(w.fillLabels[label] ?? '');
  });

  it('shows a label it has no word for as the share alone, and a plan without a fill as before', () => {
    const unknown = read(draw(() => <MemoryShown memory={plan({ share: 0.5, label: 'roomy' })} />));
    expect(unknown).toContain(w.full({ share: share(0.5) }));
    expect(unknown).not.toContain('roomy');
    // An id that names a member every object inherits is no word either, and draws nothing of it.
    for (const inherited of ['constructor', 'toString', '__proto__']) {
      const drawn = read(draw(() => <MemoryShown memory={plan({ share: 0.8, label: inherited })} />));
      expect(drawn).toContain(w.full({ share: share(0.8) }));
      expect(drawn).not.toContain('[object');
      expect(drawn).not.toContain('function');
      expect(drawn).not.toContain(`${w.full({ share: share(0.8) })},`);
    }
    const none = read(draw(() => <MemoryShown memory={plan(undefined)} />));
    expect(none).not.toContain(w.full({ share: share(0.5) }));
  });
});
