// SPDX-License-Identifier: Apache-2.0
import { For, Match, Show, Switch, createMemo, createSignal, onCleanup } from 'solid-js';
import { invoke, layout, size, type Drive, type Output, type Preview, type Progress } from './bridge';
import logo from '../../desktop/shell/icons/128x128.png';

type Stage = 'release' | 'configure' | 'review' | 'working' | 'done';
const label = (drive: Drive) =>
  drive.name + ' · ' + (drive.capacity / 1e9).toFixed(2) + ' GB · ' + drive.confirmation.slice(6);

export function Creator() {
  const [stage, setStage] = createSignal<Stage>('release');
  const [error, setError] = createSignal('');
  const [pending, setPending] = createSignal(false);
  const [preview, setPreview] = createSignal<Preview>();
  const [replacement, setReplacement] = createSignal(false);
  const [selected, setSelected] = createSignal<string[]>([]);
  const [query, setQuery] = createSignal('');
  const [filter, setFilter] = createSignal('all');
  const [offline, setOffline] = createSignal(false);
  const [drives, setDrives] = createSignal<Drive[]>([]);
  const [drive, setDrive] = createSignal<Drive>();
  const [file, setFile] = createSignal('');
  const [gb, setGb] = createSignal(16);
  const [confirmation, setConfirmation] = createSignal('');
  const [backup, setBackup] = createSignal(false);
  const [progress, setProgress] = createSignal<Progress | null>(null);
  const [free, setFree] = createSignal(0);
  const release = () => preview()?.release;
  const extras = createMemo(() => release()?.extras.filter(e => selected().includes(e.id)) ?? []);
  const matches = createMemo(() => {
    const text = query().trim().toLowerCase();
    const choices = filter() === 'selected' ? extras() : (release()?.extras ?? []);
    return choices.filter(item =>
      (filter() === 'all' || filter() === 'selected' || item.kind === filter()) &&
      (item.title.toLowerCase().includes(text) || item.id.toLowerCase().includes(text)));
  });
  const capacity = () => drive()?.capacity ?? gb() * 1e9;
  const plan = createMemo(() => layout(release()?.image.bytes ?? 0, extras(), capacity()));
  const destination = () => drive() ? label(drive()!) : file();
  const ready = () => !!destination() && plan().fits;
  const confirmed = () => !drive() || (backup() && confirmation() === drive()?.confirmation);
  let title!: HTMLHeadingElement;
  let timer: ReturnType<typeof setInterval> | undefined;
  onCleanup(() => clearInterval(timer));

  function go(next: Stage) {
    setStage(next);
    setError('');
    setConfirmation('');
    setBackup(false);
    title.focus();
  }

  async function act(work: () => Promise<void>) {
    if (pending()) return;
    setError('');
    setPending(true);
    try { await work(); }
    catch (e) { setError(String(e)); }
    finally { setPending(false); }
  }
  async function scan() {
    setDrive(undefined);
    setDrives([]);
    setDrives(await invoke('media'));
  }
  function chooseRelease(imageOnly = false) {
    void act(async () => {
      const result = await invoke('choose_release', { imageOnly });
      if (!result) return;
      setPreview(result);
      setReplacement(imageOnly);
      setDrive(undefined);
      setDrives([]);
      setSelected([]);
      setQuery('');
      setFilter('all');
      setFile('');
      setOffline(false);
      go('configure');
      if (!imageOnly) await scan();
    });
  }
  function chooseFile() {
    void act(async () => {
      const path = await invoke('choose_file');
      if (path) { setFile(path); setDrive(undefined); }
    });
  }
  function begin() {
    if (!ready() || !confirmed() || stage() !== 'review') return;
    const disk = drive();
    const output: Output = disk
      ? { kind: 'usb', id: disk.id, confirmation: confirmation(), backup: backup() }
      : { kind: 'image', capacity: capacity() };
    void act(async () => {
      setProgress(null);
      go('working');
      timer = setInterval(() => {
        void invoke('progress').then(p => setProgress(p)).catch(() => undefined);
      }, 350);
      try {
        const result = await invoke('run_creator', { output, extras: selected(), offline: offline() });
        setFree(result.data_bytes);
        go('done');
      } catch (e) {
        go('configure');
        setDrive(undefined);
        setDrives([]);
        setFile('');
        throw e;
      } finally { clearInterval(timer); }
    });
  }

  return <>
    <header>
      <img src={logo} width="32" height="32" alt="" />
      <strong>Ever Fire</strong><span>USB Creator</span>
      <Show when={release() && stage() !== 'release'}><span class="version">Live {release()?.version}</span></Show>
    </header>
    <h1 ref={title} tabIndex={-1}>{({
      release: 'Create a Fire Live drive',
      configure: replacement() ? 'Create a replacement image' : 'Choose a destination',
      review: 'Review your choices',
      working: 'Preparing Fire Live',
      done: 'Fire Live is ready',
    })[stage()]}</h1>
    <Show when={error()}><p role="alert">{error()}</p></Show>
    <Switch>
      <Match when={stage() === 'release'}>
        <p class="lead">Boot Fire from USB on a 64-bit UEFI PC. Fire checks that PC’s hardware and picks an engine for the built-in model.</p>
        <section>
          <h2>Before you start</h2>
          <ul>
            <li>Back up a USB drive of at least 16 GB. Writing to it erases all its files. You can also save a new disk image.</li>
            <li>Keep <code>live.json</code> and its signature, <code>live.json.sig</code>, together in the release folder.</li>
            <li>Choose any extra models or engines now, or download them on the target PC later.</li>
          </ul>
        </section>
        <footer>
          <button class="primary" disabled={pending()} onClick={() => chooseRelease()}>Open release file…</button>
          <button disabled={pending()} onClick={() => chooseRelease(true)}>Create a replacement image…</button>
        </footer>
        <p class="sub">Both options verify the release signature. To refresh an older image, open the new release and save a separate file.</p>
      </Match>
      <Match when={stage() === 'configure'}>
        <fieldset disabled={pending()}>
          <legend>{replacement() ? 'New disk image' : 'USB drive'}</legend>
          <Show when={!replacement()} fallback={
            <p class="sub">Check the release version above and choose a new file. Your original image and USB stay unchanged. Reselect any models and engines you need.</p>
          }>
          <button class="refresh" onClick={() => void act(scan)}>Refresh</button>
          <For each={drives()} fallback={
            <p class="sub">{pending() ? 'Checking for drives…' : 'No eligible drive found. Unmount its volumes and refresh, or save an image file.'}</p>
          }>{disk =>
            <label class="row"><input type="radio" name="target" checked={drive()?.id === disk.id}
              onChange={() => { setDrive(disk); setFile(''); }} />{label(disk)}</label>
          }</For>
          </Show>
          <div class="line">
            <button onClick={chooseFile}>{file() ? 'Change image file…' : 'Save as image file…'}</button>
            <Show when={file()}>
              <label>Image size <select value={gb()} onChange={e => setGb(Number(e.currentTarget.value))}>
                <For each={[16, 32, 64, 128, 256, 512, 1024]}>{n => <option value={n}>{n} GB</option>}</For>
              </select></label>
            </Show>
          </div>
          <Show when={file()}><p class="path">{file()}</p></Show>
        </fieldset>
        <fieldset disabled={pending()}>
          <legend>Optional downloads</legend>
          <p class="sub">The {size(release()!.image.bytes)} base already includes the local model. Fire can get more content after boot.</p>
          <Show when={release()?.extras.length}>
            <div class="catalog-tools">
              <input type="search" aria-label="Search optional downloads" placeholder="Search by name or ID"
                value={query()} onInput={e => setQuery(e.currentTarget.value)} />
              <select aria-label="Filter optional downloads" value={filter()} onChange={e => setFilter(e.currentTarget.value)}>
                <option value="all">All types</option>
                <option value="model">Models</option>
                <option value="engine">Engines</option>
                <option value="selected">Selected</option>
              </select>
              <span role="status">{selected().length} selected · {matches().length} shown</span>
            </div>
            <div class="catalog" role="group" aria-label="Matching downloads">
              <For each={matches()} fallback={<p class="sub">No matches. Change the search or filter.</p>}>{item =>
                <label class="row">
                  <input type="checkbox" checked={selected().includes(item.id)}
                    onChange={e => setSelected(ids => e.currentTarget.checked ? [...ids, item.id] : ids.filter(id => id !== item.id))} />
                  <span>{item.title}<small>{item.kind === 'engine' ? 'Engine' : 'Model'}</small></span>
                  <span class="size">{size(item.bytes)}</span>
                </label>
              }</For>
            </div>
          </Show>
          <label class="row"><input type="checkbox" checked={offline()} onChange={e => setOffline(e.currentTarget.checked)} />
            Use local files only</label>
        </fieldset>
        <Show when={destination()}>
          <div class="line figures">
            <span>{size(plan().used)} used</span>
            <progress aria-label="Space used on destination" max={capacity()} value={Math.min(plan().used, capacity())} />
            <span>{size(Math.max(0,plan().remaining))} for data</span>
          </div>
          <Show when={!plan().fits}><p role="alert">Choose fewer downloads or a larger destination to keep 4 GiB for data.</p></Show>
        </Show>
        <footer>
          <button class="primary" disabled={!ready() || pending()} onClick={() => go('review')}>Review</button>
          <button disabled={pending()} onClick={() => go('release')}>Back</button>
        </footer>
      </Match>
      <Match when={stage() === 'review'}>
        <dl>
          <dt>Release</dt><dd>Fire Live {release()?.version}</dd>
          <dt>Destination</dt><dd>{destination()}</dd>
          <dt>Optional content</dt><dd>{extras().map(e => e.title).join(', ') || 'None'}</dd>
          <dt>Downloads</dt><dd>{offline() ? 'Local files only' : 'Up to ' + size(plan().download) + ' if missing'}</dd>
          <dt>Data space</dt><dd>{size(plan().remaining)}</dd>
          <dt>Local files</dt><dd>Release folder, then <span class="path">{preview()?.cache}</span></dd>
        </dl>
        <Show when={drive()} fallback={<p>Fire creates a new image. An existing file is never replaced.</p>}>{disk =>
          <section class="warning">
            <h2>This erases every file on the selected USB drive.</h2>
            <label class="row"><input type="checkbox" checked={backup()} onChange={e => setBackup(e.currentTarget.checked)} />
              I’ve backed up the files I need.</label>
            <label>Type <code>{disk().confirmation}</code> to confirm
              <input type="text" autocomplete="off" spellcheck={false} value={confirmation()}
                onInput={e => setConfirmation(e.currentTarget.value)} />
            </label>
          </section>
        }</Show>
        <footer>
          <button class="primary" classList={{ erase: !!drive() }} disabled={!confirmed() || pending()} onClick={begin}>
            {drive() ? 'Erase and write USB…' : 'Create image'}
          </button>
          <button disabled={pending()} onClick={() => go('configure')}>Back</button>
        </footer>
      </Match>
      <Match when={stage() === 'working'}>
        <p>{destination()}</p>
        <p role="status">{progress()?.phase || 'Checking destination…'}</p>
        <Show when={progress()}>{p =>
          <div class="line figures">
            <progress aria-label={p().phase} max={p().total} value={p().done} />
            <span>{Math.floor(100 * p().done / p().total)}%</span>
          </div>
        }</Show>
        <p class="sub">{drive() ? 'Keep the drive connected until the readback check finishes.' : 'Wait for the new image to pass its readback check.'}</p>
      </Match>
      <Match when={stage() === 'done'}>
        <p role="status">Readback passed for {destination()}. Fire has {size(free())} for data.</p>
        <p>{replacement() ? 'Test this new image in a UEFI virtual machine or on a separate drive before retiring the old one.' : drive()
          ? 'Eject the drive, connect it to the target PC and choose the USB drive from the UEFI boot menu.'
          : 'The image is ready for a UEFI virtual machine or a drive with matching capacity.'}</p>
        <footer><button onClick={() => go('release')}>Create another</button></footer>
      </Match>
    </Switch>
  </>;
}
