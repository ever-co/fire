// SPDX-License-Identifier: Apache-2.0
// Local controls only. All measurements and network operations come from the verified boot.
import { Show, createSignal, onMount } from 'solid-js';
import { words } from './i18n/en-GB';
import { ask } from './shell';

const w = words.live;
type Task = 'live_status' | 'live_connect' | 'live_offline' | 'live_continue';
interface Snapshot {
  network: keyof typeof w.status;
  space: [number, number] | null;
  extras: number | null;
  partials: number | null;
}

function size(n: number) {
  return n < 2 ** 30 ? Math.floor(n / 2 ** 20) + ' MiB' : (n / 2 ** 30).toFixed(1) + ' GiB';
}

export function Live() {
  const [snapshot, setSnapshot] = createSignal<Snapshot>();
  const [working, setWorking] = createSignal<Task>();
  const [error, setError] = createSignal('');
  const connected = () => snapshot()?.network === 'connected';

  async function run(task: Task) {
    if (working()) return;
    setWorking(task);
    setError('');
    try {
      const result = await ask(task);
      if (task === 'live_status' || task === 'live_connect') {
        if (!result) throw new Error();
        setSnapshot(result as Snapshot);
      }
    } catch (e) {
      const code = String(e);
      setError(Object.hasOwn(w.errors, code) ? w.errors[code as keyof typeof w.errors] : w.errors.other);
      // A cancelled picker or refused change may still leave a different adapter state.
      if (task !== 'live_status') {
        const updated = await ask('live_status').catch(() => undefined);
        setSnapshot(updated as Snapshot | undefined);
      }
    } finally { setWorking(undefined); }
  }
  onMount(() => void run('live_status'));

  return <div class="live">
    <h1>{w.title}</h1>
    <p>{w.intro}</p>
    <section>
      <div class="live-line">
        <h2>{w.storage}</h2>
        <Show when={snapshot()?.space} fallback={<Show when={!working()}>{w.unavailable}</Show>}>
          {space => <span>{w.space(size(space()[0]), size(space()[1]))}</span>}
        </Show>
      </div>
      <Show when={snapshot()?.space}>{space => <>
        <progress aria-label={w.storage} value={space()[1] - space()[0]} max={space()[1]} />
        <Show when={space()[0] < 2 ** 30}><p class="notice">{w.low}</p></Show>
      </>}</Show>
      <Show when={snapshot()?.extras != null}><p>{w.extra(snapshot()?.extras ?? 0)}</p></Show>
      <p class="quiet">{w.privacy}</p>
      <Show when={(snapshot()?.partials ?? 0) > 0}>
        <p class="notice"><strong>{w.partial(snapshot()?.partials ?? 0)}</strong> {w.resume}</p>
      </Show>
    </section>
    <section>
      <div class="live-line"><h2>{w.network}</h2><span>{w.status[snapshot()?.network ?? 'unknown']}</span></div>
      <div class="actions">
        <button type="button" disabled={!!working()} onClick={() => void run('live_connect')}>{w.picker}</button>
        <button type="button" disabled={!!working()} onClick={() => void run('live_status')}>{w.check}</button>
      </div>
      <p class="quiet">{w.pickerHelp}</p>
    </section>
    <Show when={working()}>{task =>
      <p role="status">{task() === 'live_connect' ? w.pickerOpen : task() === 'live_status' ? w.waiting : w.opening}</p>
    }</Show>
    <Show when={error()}><p class="notice" role="alert">{error()}</p></Show>
    <p>{w.choice}</p>
    <div class="actions">
      <button type="button" class="primary" disabled={!!working()} onClick={() => void run('live_offline')}>{w.offline}</button>
      <button type="button" disabled={!!working()} onClick={() => void run('live_continue')}>{connected() ? w.online : w.unchanged}</button>
    </div>
    <p class="quiet">{w.consent}</p>
    <details><summary>{w.recovery}</summary><p>{w.resume} {w.help}</p></details>
  </div>;
}
