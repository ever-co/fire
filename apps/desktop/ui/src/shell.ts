// SPDX-License-Identifier: Apache-2.0
// What the shell's pages are told, and the things they may ask (spec F16, D-F16-9,
// D-F16-22).
//
// A page takes the state it shows from the shell's own code, never from an address: the program
// hands it in with `show` or in response to `initial_state`. The page may ask
// for fixed commands, each without an argument. Nothing else of the program is reachable
// from here, and Fire's own page reaches none of them.

/** The six commands of D-F16-9, plus four gated first-boot commands of D-F21-10. */
export const COMMANDS = [
  'set_up_fire', 'start_fire', 'try_again', 'open_in_browser', 'about', 'initial_state',
  'live_status', 'live_connect', 'live_offline', 'live_continue'
] as const;
export type CommandName = (typeof COMMANDS)[number];

/** What `fire` said, where it said something: its sentence and its codes, drawn as they came. */
export interface FireSaid {
  message: string;
  code: string;
  exit_code: number;
  reason?: string | null;
}

/** The versions the about page shows. */
export interface About {
  shell: string;
  fire: string | null;
  older: boolean;
}

/** The state a page draws, as the program hands it in. */
export type Shown =
  | { page: 'live' }
  | { page: 'not-set-up'; child: boolean }
  | { page: 'stopped'; child: boolean }
  | { page: 'not-answering'; retry_in_s: number }
  | { page: 'problem'; state: string; fire?: FireSaid | null }
  | { page: 'about'; about: About };

/** The program's way in: the IPC the desktop framework injects into its own pages. */
interface Internals {
  invoke(command: string, args?: Record<string, unknown>): Promise<unknown>;
}

function internals(): Internals | undefined {
  return (globalThis as { __TAURI_INTERNALS__?: Internals }).__TAURI_INTERNALS__;
}

/** Ask the program for one of the local commands. No argument is ever sent. */
export async function ask(command: CommandName): Promise<unknown> {
  const ipc = internals();
  if (ipc === undefined) return undefined;
  return ipc.invoke(command);
}

/** Where the program hands the state in: `window.__everFireShell.show(state)`. */
export function listen(onShow: (shown: Shown) => void): void {
  (globalThis as { __everFireShell?: { show(shown: Shown): void } }).__everFireShell = { show: onShow };
}

/** A load callback can run before this module. Subscribe first, then recover any missed state.
 * A later push wins, and null means the shell is already navigating to the connected page. */
export async function bootstrap(onShow: (shown: Shown) => void): Promise<void> {
  let pushed = false;
  listen(shown => {
    pushed = true;
    onShow(shown);
  });
  for (const delay of [0, 100, 500, 1500]) {
    if (delay) await new Promise(resolve => setTimeout(resolve, delay));
    if (pushed) return;
    let timer: number | undefined;
    const timeout = new Promise<undefined>(resolve => { timer = window.setTimeout(resolve, 3000); });
    const initial = await Promise.race([ask('initial_state').catch(() => undefined), timeout]);
    clearTimeout(timer);
    if (pushed || initial === null) return;
    if (initial !== undefined) {
      onShow(initial as Shown);
      return;
    }
  }
  onShow({ page: 'problem', state: 'HANDSHAKE_FAILED' });
}
