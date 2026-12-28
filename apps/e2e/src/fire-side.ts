// SPDX-License-Identifier: Apache-2.0
// Fire's side of a failed test (spec F20, D-F20-56): what the server said of itself when the page
// stood as its snapshot shows — the status, the setup's run and the newest records of its journal
// as the API reports them, and the end of the server's own output.
//
// The page's snapshot says what the person saw; this says whether Fire had moved on or stalled. It
// is bounded — the newest lines only — and every credential is taken out before anything is
// written: the journal and the server's output may hold a key the test made, and the admin token
// is read here only to ask.

/** The prefixes of Fire's own credentials, each followed by at least 16 key characters (spec F01, D-F01-53). */
export const FIRE_TOKEN_PREFIXES = ['fire_adm_', 'fire_lch_', 'fire_ses_', 'fire_key_', 'fire_ctl_'] as const;

/** What the redactor writes in place of a credential, as Fire's own does (`fire_state::redact::MASK`). */
export const MASK = '[redacted]';

/** How many of the journal's newest records, and of the server's last lines, are written. */
export const JOURNAL_RECORDS = 25;
export const OUTPUT_LINES = 60;
/** The longest line written: a record longer than this is cut, and says so. */
export const LINE_CHARS = 600;
/** How long each question to the server may take: it may be the thing that stalled. */
const ASK_MS = 10_000;

/** `text` with every credential of Fire's shape, every `Bearer` value and every given secret taken out. */
export function redacted(text: string, secrets: readonly string[] = []): string {
  let out = text;
  for (const secret of secrets) if (secret.length >= 8) out = out.split(secret).join(MASK);
  for (const prefix of FIRE_TOKEN_PREFIXES) out = out.replace(new RegExp(`${prefix}[A-Za-z0-9_-]{16,}`, 'g'), MASK);
  return out.replace(/(Bearer\s+)[^\s"',;]+/gi, `$1${MASK}`);
}

/**
 * The last `count` lines of `text`, each redacted and then cut at `LINE_CHARS`: in that order, so that a cut through a
 * credential cannot leave a piece of it too short for the redactor to know.
 */
export function lastLines(text: string, count: number, secrets: readonly string[] = []): string[] {
  const lines = text.split(/\r?\n/).filter((line) => line.trim() !== '');
  return lines
    .slice(-count)
    .map((line) => redacted(line, secrets))
    .map((line) => (line.length > LINE_CHARS ? `${line.slice(0, LINE_CHARS)} … (cut)` : line));
}

type Json = Record<string, unknown>;

/** Asks the server one document; what went wrong instead, in words. */
async function ask(base: string, token: string, path: string): Promise<Json | string> {
  try {
    const answer = await fetch(`${base}${path}`, { headers: { authorization: `Bearer ${token}` }, signal: AbortSignal.timeout(ASK_MS) });
    const text = await answer.text();
    if (!answer.ok) return `answered ${String(answer.status)}: ${text.slice(0, LINE_CHARS)}`;
    return JSON.parse(text) as Json;
  } catch (error) {
    return `no answer: ${error instanceof Error ? error.message : String(error)}`;
  }
}

/** What `fireSide` is handed: the control plane, when a server runs; how to read the admin token; what the server printed. */
export interface Side {
  base: string | undefined;
  token: () => string;
  printed: string;
}

/** Fire's side, as Markdown, redacted and bounded. */
export async function fireSide(side: Side): Promise<string> {
  const parts: string[] = ['# Fire’s side, when the test failed', ''];
  let token = '';
  if (side.base === undefined) {
    parts.push('No server was running on this machine.', '');
  } else {
    try {
      token = side.token();
    } catch (error) {
      parts.push(`The admin token could not be read: ${error instanceof Error ? error.message : String(error)}`, '');
    }
  }
  if (side.base !== undefined && token !== '') {
    const status = await ask(side.base, token, '/status');
    const setup = typeof status === 'string' ? undefined : (status['setup'] as Json | undefined);
    parts.push('## The status (`GET /fire/v1/status`)', '');
    parts.push(
      typeof status === 'string'
        ? status
        : `state \`${String(status['state'])}\`, version \`${String(status['version'])}\`; setup: \`${JSON.stringify(setup ?? null)}\``,
      ''
    );
    const runId = typeof setup?.['run_id'] === 'string' ? setup['run_id'] : undefined;
    if (runId === undefined) {
      parts.push('The status names no run of a setup.', '');
    } else {
      const run = await ask(side.base, token, `/runs/${runId}`);
      parts.push(`## The run \`${runId}\` (\`GET /fire/v1/runs/${runId}\`)`, '', '```json', ...lastLines(typeof run === 'string' ? run : JSON.stringify(run), 1, [token]), '```', '');
      const journal = await ask(side.base, token, `/runs/${runId}/journal`);
      const records = typeof journal === 'string' ? undefined : (journal['records'] as unknown[] | undefined);
      parts.push(`## Its journal, the newest ${String(JOURNAL_RECORDS)} records`, '', '```json');
      parts.push(...(records === undefined ? [String(journal)] : lastLines(records.map((record) => JSON.stringify(record)).join('\n'), JOURNAL_RECORDS, [token])));
      parts.push('```', '');
    }
  }
  parts.push(`## The server’s output, its last ${String(OUTPUT_LINES)} lines`, '', '```text', ...lastLines(side.printed, OUTPUT_LINES, token === '' ? [] : [token]), '```', '');
  return redacted(parts.join('\n'), token === '' ? [] : [token]);
}
