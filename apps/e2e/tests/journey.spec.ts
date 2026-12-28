// SPDX-License-Identifier: Apache-2.0
// The journey: every clause of the two exit demos, on Fire's own page, in a real browser
// (spec F20, D-F20-47).
//
// Three parts, in order, on one machine (`src/machine.ts`): a person completes setup; every page of
// the dashboard shows what Fire says and every act is carried out; the hardware changes and a new
// plan is offered. The whole runs once at each width of the demos, and every step and page is held
// to no sideways scroll and no accessibility violation (`src/scan.ts`).
//
// The journey names nothing of the knowledge base: which model, which class, which figure, it
// reads from the documents the page itself was sent, as a person reads them off the page.

import { writeFileSync } from 'node:fs';

import { expect, type Locator, type Page, type Response } from '@playwright/test';

import { run as runProgram } from '../src/process.ts';
import { held, stale } from '../src/scan.ts';
import { test } from '../src/test.ts';
import { board, frame, setup, step } from '../src/words.ts';

test.describe.configure({ mode: 'serial' });

// A test that failed leaves Fire's side beside the page's snapshot: the status, the setup's run and
// its newest journal records, and the server's last lines, with no credential (`src/fire-side.ts`).
// The page shows what the person saw; this, whether Fire had moved on or stalled.
test.afterEach(async ({ machine }, testInfo) => {
  if (testInfo.status === testInfo.expectedStatus) return;
  writeFileSync(testInfo.outputPath('fire-side.md'), await machine.fireSide());
});

/** A whole setup carried by the stand-ins ends well inside this, on a shared runner too. */
const RUN_BOUND = 10 * 60_000;
/** One act on a form that the page may draw again meanwhile: a few seconds, inside a longer bound. */
const STEP_BOUND = 5_000;

type Json = Record<string, unknown>;

/** An answer of Fire's control plane to the page: `method path`, with a status below 400. */
function answer(page: Page, method: 'GET' | 'POST', path: RegExp, holds: (document: Json) => boolean = () => true): Promise<Response> {
  return page.waitForResponse(async (response) => {
    const url = new URL(response.url());
    if (response.request().method() !== method || !path.test(url.pathname + url.search) || response.status() >= 400) return false;
    if (holds.length === 0) return true;
    try {
      return holds((await response.json()) as Json);
    } catch {
      return false;
    }
  });
}

/** A text as a pattern that matches it and nothing else. */
const literal = (text: string): string => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/** A sentence of the catalogue that takes a number, as a pattern for any number of one or more. */
function counted(sentence: (values: { n: string }) => string): RegExp {
  return new RegExp(literal(sentence({ n: '\u0000' })).replace('\u0000', '[1-9][0-9]*'));
}

/** The heading of the step shown, and of the dashboard's page shown. */
const stepHeading = (page: Page): Locator => page.locator('#step-heading');
const pageHeading = (page: Page): Locator => page.locator('#page-heading');
/** A step's button on the timeline. */
const onTimeline = (page: Page, name: Parameters<typeof step>[0]): Locator => page.locator(`nav [data-step="${name}"]`).getByRole('button');

/**
 * Several acts on one form — a choice and then its button, a box ticked and then "Approve…", a
 * confirmation opened and then confirmed — done as a person does them on a page that may draw the
 * form again in between.
 *
 * The page draws a part again each time it reads the part's document again, and it reads again
 * whenever Fire says something ended; a form drawn again has lost what was chosen on it, and a
 * confirmation that was open is closed. A person chooses again. So does this: each act has a few
 * seconds, the whole has the run's bound, and what is waited for is the form taking the acts.
 */
const asAPerson = (acts: () => Promise<void>): Promise<void> => expect(acts).toPass({ timeout: RUN_BOUND });

/** Presses a button that opens a confirmation, and then the dialog's button that sends. */
async function confirmed(page: Page, within: Locator, trigger: string, heading: string, confirm: string): Promise<void> {
  const dialog = page.getByRole('dialog', { name: heading });
  const opened = async (): Promise<void> => {
    if (!(await dialog.isVisible())) await within.getByRole('button', { name: trigger, exact: true }).click({ timeout: STEP_BOUND });
    await expect(dialog).toBeVisible({ timeout: STEP_BOUND });
  };
  await asAPerson(opened);
  await held(page, `the confirmation "${heading}"`);
  await asAPerson(async () => {
    await opened();
    await dialog.getByRole('button', { name: confirm, exact: true }).click({ timeout: STEP_BOUND });
  });
  await expect(dialog).toBeHidden();
}

/** The model a review's first slot holds. */
const chosenBy = (review: Json): string | undefined => (review as { slots?: { chosen?: { candidate: { model: string } } | null }[] }).slots?.[0]?.chosen?.candidate.model;

/** Replaces the plan's choice by `model`, from the list of the other candidates that fit, and waits for the review written with it. */
async function choose(page: Page, model: string): Promise<void> {
  const section = page.locator('#review');
  // The other candidates are folded under the slot's choice; a person opens the list.
  await section.locator('summary').filter({ hasText: counted(setup.review.others) }).first().click();
  const written = answer(page, 'GET', /^\/fire\/v1\/runs\/run_[0-9A-Z]+\/review$/, (review) => chosenBy(review) === model);
  // The button is named in one sentence with its model, for someone who cannot see which candidate it is beside.
  await section.getByRole('button', { name: setup.reviewCard.pickNamed({ model }), exact: true }).first().click();
  await written;
  // The answer has arrived; the page then draws it. What a person goes on from is what they see:
  // the slot's choice is theirs now.
  const chosen = section.locator('.fact', { has: page.getByText(setup.review.chosenBy, { exact: true }) }).first();
  await expect(chosen.getByText('user', { exact: true })).toBeVisible();
}

test('a person completes setup in the browser (F13 §9)', async ({ open, machine }, info) => {
  test.setTimeout(RUN_BOUND * 2);
  const page = await open();
  const main = page.getByRole('main');
  // One width takes the page's own first button; the other goes step by step, as the demo did.
  const viaStart = info.project.name.startsWith('narrow');
  let servable = '';

  await test.step('the page opens with a session of its own, on a new root, at Welcome', async () => {
    await expect(stepHeading(page)).toHaveText(step('welcome'));
    await expect(main).toContainText(setup.welcome.what);
    // The launch token is taken out of the address before anything is drawn (F13 D-F13-32).
    expect(new URL(page.url()).hash).toBe('');
    await held(page, step('welcome'));
  });

  await test.step('the knowledge base is fetched from the page', async () => {
    if (viaStart) {
      // "Start": the knowledge base, then the machine measured (F13 D-F13-35).
      const measuring = answer(page, 'POST', /^\/fire\/v1\/machine\/profile$/);
      await main.getByRole('button', { name: setup.welcome.start, exact: true }).click();
      await measuring;
    } else {
      await onTimeline(page, 'knowledge').click();
      await expect(stepHeading(page)).toHaveText(step('knowledge'));
      await expect(main).toContainText(setup.knowledge.empty);
      await held(page, step('knowledge'));
      await main.getByRole('button', { name: setup.knowledgeCard.sync, exact: true }).click();
    }
    // No brain is named until one is chosen, so the brain's step opens (F12 D-F12-96).
    await expect(stepHeading(page)).toHaveText(step('brain'));
    await expect(page.locator('nav [data-step="knowledge"] .step-holds')).toHaveText(/\d+/);
  });

  await test.step('chooses a brain', async () => {
    await expect(main).toContainText(setup.brainCard.defaultNone);
    await held(page, step('brain'));
    await main.getByRole('button', { name: setup.brainCard.useNone, exact: true }).click();
    await expect(page.locator('body')).not.toContainText(setup.brainCard.defaultMark);
    await expect(stepHeading(page)).toHaveText(viaStart ? step('what-for') : step('machine'));
  });

  await test.step('reads the machine card', async () => {
    if (viaStart) {
      // Measured by "Start": the card shows what the probe measured, not a quick look.
      await onTimeline(page, 'machine').click();
      await expect(stepHeading(page)).toHaveText(step('machine'));
      await expect(main).not.toContainText(setup.machineCard.quickLook);
      await held(page, step('machine'));
      await onTimeline(page, 'what-for').click();
    } else {
      await expect(main).toContainText(setup.machineCard.quickLook);
      await held(page, `${step('machine')}, the quick look`);
      const saved = answer(page, 'GET', /^\/fire\/v1\/machine\/class$/, (found) => 'file' in ((found['profile'] as Json | undefined) ?? {}));
      await main.getByRole('button', { name: setup.machineCard.measure, exact: true }).click();
      const found = (await (await saved).json()) as Json;
      // The class of the recorded machine, as the timeline holds it beside the step.
      await expect(page.locator('nav [data-step="machine"] .step-holds')).toHaveText(String(found['hardware_class']));
    }
    await expect(stepHeading(page)).toHaveText(step('what-for'));
  });

  await test.step('picks an intent', async () => {
    const section = page.locator('#what-for');
    await expect(section).toContainText(setup.whatFor.pick);
    await held(page, step('what-for'));
    // What the fixture can serve is what a plan for `balanced` chooses: read off the ranking, as a person would.
    const forBalanced = answer(page, 'GET', /^\/fire\/v1\/catalog\/models\?.*intent=balanced/);
    await section.locator('input[name="intent"][value="balanced"]').check();
    const balanced = (await (await forBalanced).json()) as { ranked: { candidate: { model: string } }[] };
    servable = balanced.ranked[0]?.candidate.model ?? '';
    expect(servable, 'the ranking for balanced names a first model').not.toBe('');

    const forFastest = answer(page, 'GET', /^\/fire\/v1\/catalog\/models\?.*intent=fastest/);
    await section.locator('input[name="intent"][value="fastest"]').check();
    const fastest = (await (await forFastest).json()) as { ranked: unknown[]; filtered: { reasons?: { code: string }[] }[] };
    expect(fastest.ranked.length, 'something ranks for fastest').toBeGreaterThan(0);
    // The ranked list and what was kept out, each with its count; a model kept out says why, by its code.
    await expect(section).toContainText(setup.judged.ranked({ n: String(fastest.ranked.length) }));
    if (fastest.filtered.length > 0) {
      await expect(section).toContainText(setup.judged.keptOut({ n: String(fastest.filtered.length) }));
      const code = fastest.filtered[0]?.reasons?.[0]?.code;
      if (code !== undefined) await expect(section.getByText(code, { exact: true }).first()).toBeVisible();
    }
    await held(page, `${step('what-for')}, ranked`);
  });

  let firstEstimate = '';
  await test.step('replaces the recommended model and sees the estimate change', async () => {
    const reviewed = answer(page, 'GET', /^\/fire\/v1\/runs\/run_[0-9A-Z]+\/review$/);
    await page.locator('#what-for').getByRole('button', { name: setup.whatFor.plan, exact: true }).click();
    await expect(stepHeading(page)).toHaveText(step('review'));
    const review = (await (await reviewed).json()) as { slots: { chosen?: { candidate: { model: string } } | null }[] };
    const recommended = review.slots[0]?.chosen?.candidate.model ?? '';
    expect(recommended, 'the plan for fastest recommends a model').not.toBe('');
    const section = page.locator('#review');
    const estimate = section.locator('.estimate').first();
    await expect(estimate).toBeVisible();
    firstEstimate = await estimate.innerText();
    await held(page, `${step('review')}, the first plan`);

    expect(recommended, 'the model recommended for fastest is not the one the fixture serves, so there is one to replace').not.toBe(servable);
    await choose(page, servable);
    await expect(estimate).not.toHaveText(firstEstimate);
  });

  await test.step('approves a plan that holds a step needing an administrator', async () => {
    const section = page.locator('#review');
    // The review names the variant a wider permission would choose, and offers the plan again with it.
    const again = answer(page, 'POST', /^\/fire\/v1\/runs$/);
    // The plan made again is for the model the person chose on the plan before (F13 D-F13-101).
    const kept = answer(page, 'GET', /^\/fire\/v1\/runs\/run_[0-9A-Z]+\/review$/, (review) => review['grant'] === 'S4' && chosenBy(review) === servable);
    await section.getByRole('button', { name: setup.reviewCard.planWithGrant, exact: true }).first().click();
    expect(((await again).request().postDataJSON() as Json)['model'], 'the request for the plan names the chosen model').toBe(servable);
    await kept;
    // The new plan's review replaces the first: its first step is the variant that restarts the computer.
    await expect(section.locator('[data-kind="disrupts"]').first()).toBeVisible({ timeout: RUN_BOUND });
    await expect(section).toContainText(setup.reviewCard.disrupts);

    // Before a consent is ticked, the page says which one "Approve…" waits for (F13 D-F13-95).
    const form = section.locator('form.approval');
    const approve = form.getByRole('button', { name: setup.reviewCard.approve, exact: true });
    await expect(approve).toBeDisabled();
    await expect(form.locator('#approve-waits')).toBeVisible();
    await held(page, `${step('review')}, the plan with the permission`);

    // The consent is ticked and "Approve…" opens the confirmation — on the form that is there: the
    // review is read again as the last events of the choice above arrive, and a form drawn again
    // is unticked (`asAPerson`).
    const dialog = page.getByRole('dialog', { name: setup.reviewCard.confirmHeading });
    const opened = async (): Promise<void> => {
      if (await dialog.isVisible()) return;
      for (const box of await form.locator('input[name="consent"]').all()) await box.check({ timeout: STEP_BOUND });
      await approve.click({ timeout: STEP_BOUND });
      await expect(dialog).toBeVisible({ timeout: STEP_BOUND });
    };
    await asAPerson(async () => {
      await opened();
      // The download, the administrator's requests, the restarts, and that nothing is irreversible.
      await expect(dialog).toContainText(setup.reviewCard.confirmDownload, { timeout: STEP_BOUND });
      await expect(dialog).toContainText(counted(setup.reviewCard.confirmPrompts), { timeout: STEP_BOUND });
      await expect(dialog).toContainText(counted(setup.reviewCard.confirmRestarts), { timeout: STEP_BOUND });
      await expect(dialog).toContainText(setup.reviewCard.confirmIrreversible({ n: '0' }), { timeout: STEP_BOUND });
    });
    await held(page, 'the confirmation of the approval');
    const approved = answer(page, 'POST', /^\/fire\/v1\/runs\/run_[0-9A-Z]+\/approval$/);
    await asAPerson(async () => {
      await opened();
      await dialog.getByRole('button', { name: setup.reviewCard.approveAndSetUp, exact: true }).click({ timeout: STEP_BOUND });
    });
    await approved;

    // The stand-in answers the system's prompt, the action that needed it ends, and the run waits for a restart.
    await expect(stepHeading(page)).toHaveText(step('setting-up'));
    const carried = page.locator('#setting-up');
    await expect(carried.getByRole('heading', { name: setup.settingUp.restartHeading })).toBeVisible({ timeout: RUN_BOUND });
    // No administrator banner is left once its action has ended (the first demo's finding 6).
    await expect(carried.locator('[data-kind="elevated"]')).toHaveCount(0);
    await held(page, `${step('setting-up')}, waiting for a restart`);

    // "Restart now" is confirmed; the stand-in's helper carries it out as a new boot (F12 D-F12-81).
    const boot = machine.boot();
    const restarted = answer(page, 'POST', /^\/fire\/v1\/runs\/run_[0-9A-Z]+\/restart$/);
    await confirmed(page, carried, setup.settingUp.restartNow, setup.settingUp.restartConfirm, setup.settingUp.restartNow);
    await restarted;
    // The computer restarts — the stand-in's, which says so by its boot — and then the page offers to carry on.
    await expect.poll(() => machine.boot(), { message: 'the stand-in restarts as a new boot', timeout: RUN_BOUND }).not.toBe(boot);
    await carried.getByRole('button', { name: setup.settingUp.carryOn, exact: true }).click();

    // The run goes on by itself to its end, and the page opens Ready.
    await expect(stepHeading(page)).toHaveText(step('ready'), { timeout: RUN_BOUND });
  });

  await test.step('watches the benchmark and tuning charts', async () => {
    await onTimeline(page, 'measured').click();
    await expect(stepHeading(page)).toHaveText(step('measured'));
    const section = main;
    await expect(section.getByRole('heading', { name: setup.measured.tuningHeading, exact: true })).toBeVisible();
    await expect(section.getByRole('heading', { name: setup.measured.benchHeading, exact: true })).toBeVisible();
    // The run measured: the figures are drawn beside the plan's, and the model is being served.
    await expect(section).not.toContainText(setup.measured.noBench);
    await expect(section).not.toContainText(setup.measured.noRun);
    await expect(section.getByRole('columnheader', { name: setup.measured.measuredTg }).first()).toBeVisible();
    await expect(section).not.toContainText(setup.measured.noServices);
    await held(page, step('measured'));
    await onTimeline(page, 'ready').click();
    await expect(stepHeading(page)).toHaveText(step('ready'));
  });

  await test.step('copies a working test command from the endpoint card', async () => {
    const section = page.locator('#ready');
    await expect(section).toContainText(setup.readyCard.base);
    await expect(section.getByText(servable, { exact: true }).first()).toBeVisible();
    const command = section.locator('pre').first();
    await expect(command).toContainText('<key>');
    await held(page, `${step('ready')}, before a key`);

    const made = answer(page, 'POST', /^\/fire\/v1\/keys$/);
    await section.getByRole('button', { name: setup.readyCard.makeKey, exact: true }).click();
    await made;
    await expect(section).toContainText(setup.readyCard.keyOnce);
    await expect(command).not.toContainText('<key>');

    // The page reads its documents again once the key is made, and a card drawn again has forgotten
    // that it said "Copied." (`asAPerson`): on a busy runner the press lands in between.
    await asAPerson(async () => {
      await section.getByRole('button', { name: setup.readyCard.copy, exact: true }).first().click({ timeout: STEP_BOUND });
      await expect(section.getByText(setup.readyCard.copied, { exact: true })).toBeVisible({ timeout: STEP_BOUND });
    });
    const copied = await page.evaluate(() => navigator.clipboard.readText());
    expect(copied === (await command.innerText()), 'the clipboard holds the command as shown').toBe(true);
    await held(page, `${step('ready')}, with a key`);

    // The command is Fire's own text for this system's shell; run as given, it is answered.
    const ran =
      process.platform === 'win32'
        ? await runProgram('the endpoint’s command', 'powershell', ['-NoProfile', '-NonInteractive', '-Command', copied], 120_000)
        : await runProgram('the endpoint’s command', 'sh', ['-c', copied], 120_000);
    expect(ran.code, 'the command exits 0').toBe(0);
    // The answer is the engine's own, passed on by Fire: the stand-in's, which counts what it generated.
    const answered = JSON.parse(ran.stdout) as { usage?: { completion_tokens?: number } };
    expect(answered.usage?.completion_tokens ?? 0, 'the endpoint answers with what the engine generated').toBeGreaterThan(0);
  });

  expect(machine.baseUrl()).toMatch(/^http:\/\/127\.0\.0\.1:\d+\/fire\/v1$/);
});

test('every page of the dashboard shows what Fire says, and every act is carried out (F14 A-F14-17)', async ({ open }) => {
  test.setTimeout(RUN_BOUND);
  const page = await open();
  const main = page.getByRole('main');
  const pages = page.getByRole('navigation', { name: board.pagesLabel });
  const to = async (name: keyof typeof board.pages): Promise<void> => {
    await pages.getByRole('button', { name: board.pages[name], exact: true }).click();
    await expect(pageHeading(page)).toHaveText(board.pages[name]);
    await expect(main).not.toContainText('Reading…');
  };

  await test.step('a machine that is set up opens on the dashboard, live', async () => {
    await expect(page.getByRole('navigation', { name: frame.label }).getByRole('button', { name: frame.dashboard, exact: true })).toHaveAttribute('aria-current', 'true');
    await expect(pageHeading(page)).toHaveText(board.pages.overview);
    await expect(page.getByText(board.live.open, { exact: true })).toBeVisible();
  });

  await test.step('every page shows its documents', async () => {
    await expect(main).toContainText(board.overview.endpoint);
    await expect(main).not.toContainText(board.overview.noModels);
    await held(page, board.pages.overview);
    for (const name of ['models', 'services', 'system', 'usage', 'benchmarks', 'runs', 'connect', 'settings'] as const) {
      await to(name);
      await held(page, board.pages[name]);
    }
    await to('models');
    await expect(main).not.toContainText(board.models.noInstances);
    await to('services');
    await expect(main).not.toContainText(board.services.none);
    await to('benchmarks');
    await expect(main).not.toContainText(board.benchmarks.none);
    // No Fire starts a benchmark from the page yet, and the page says so (F14 D-F14-35). The day a
    // route is served this sentence goes, and this step with it becomes the act.
    await expect(main).toContainText(board.notServed.benchmarks_write);
  });

  await test.step('a service stopped and started, live, and its log', async () => {
    await to('services');
    const stopped = answer(page, 'POST', /^\/fire\/v1\/services\/svc_[0-9A-Z]+\/stop$/);
    await confirmed(page, main, board.acts.stop, board.acts.stop, board.acts.stop);
    await stopped;
    // Drawn from Fire's events, with no reload: Start is offered once Fire says the instance stopped.
    const start = main.getByRole('button', { name: board.acts.start, exact: true });
    await expect(start).toBeVisible();
    await held(page, `${board.pages.services}, stopped`);
    const started = answer(page, 'POST', /^\/fire\/v1\/services\/svc_[0-9A-Z]+\/start$/);
    await start.click();
    await started;
    // A `202` says "asked": that the instance is up again is Fire's event, drawn with no reload.
    await expect(main.getByRole('button', { name: board.acts.stop, exact: true })).toBeVisible();
    await main.getByRole('button', { name: board.services.showLog, exact: true }).first().click();
    await expect(main.locator('pre.log').or(main.getByText(board.services.logEmpty, { exact: true })).first()).toBeVisible();
    await held(page, `${board.pages.services}, with the log`);
  });

  await test.step('a model unloaded and loaded', async () => {
    await to('models');
    const unloaded = answer(page, 'POST', /^\/fire\/v1\/models\/[^/]+\/unload$/);
    await confirmed(page, main, board.acts.unload, board.acts.unload, board.acts.unload);
    await unloaded;
    const load = main.getByRole('button', { name: board.acts.load, exact: true });
    await expect(load).toBeVisible();
    await load.click();
    await expect(main.getByRole('button', { name: board.acts.unload, exact: true })).toBeVisible();
  });

  await test.step('a key made and revoked', async () => {
    await to('connect');
    const section = page.locator('#ready');
    const name = 'Made by the browser suite';
    const made = answer(page, 'POST', /^\/fire\/v1\/keys$/);
    await asAPerson(async () => {
      await section.getByLabel(setup.readyCard.keyNameLabel).fill(name, { timeout: STEP_BOUND });
      await section.getByRole('button', { name: setup.readyCard.makeKey, exact: true }).click({ timeout: STEP_BOUND });
    });
    await made;
    const row = section.getByRole('listitem').filter({ hasText: name });
    await expect(row).toBeVisible();
    const revoked = answer(page, 'POST', /^\/fire\/v1\/keys\/key_[0-9A-Z]+\/revoke$/);
    await confirmed(page, row, board.acts.revoke, board.acts.revoke, board.acts.revoke);
    await revoked;
    await expect(row).toContainText(setup.readyCard.revoked);
    await expect(row.getByRole('button', { name: board.acts.revoke, exact: true })).toHaveCount(0);
    await held(page, `${board.pages.connect}, a key revoked`);
  });

  await test.step('a setting changed and changed back', async () => {
    const keyless = page.locator('#connect-keyless');
    await expect(keyless).toContainText(board.connect.keylessOff);
    await confirmed(page, keyless, board.connect.turnOn, board.connect.keyless, board.connect.turnOn);
    await expect(keyless).toContainText(board.connect.keylessOn);
    await keyless.getByRole('button', { name: board.connect.turnOff, exact: true }).click();
    await expect(keyless).toContainText(board.connect.keylessOff);

    await to('settings');
    const mode = main.getByLabel(board.settings.modeLabel);
    const before = await mode.inputValue();
    const other = (await mode.locator('option').evaluateAll((options, now) => options.map((option) => (option as HTMLOptionElement).value).filter((value) => value !== now), before))[0];
    expect(other, 'the update mode has another value to change to').toBeDefined();
    for (const value of [other as string, before]) {
      const changed = answer(page, 'POST', /^\/fire\/v1\/settings$/);
      await asAPerson(async () => {
        await mode.selectOption(value, { timeout: STEP_BOUND });
        await main.getByRole('button', { name: board.settings.useMode, exact: true }).click({ timeout: STEP_BOUND });
      });
      await changed;
      await expect(mode).toHaveValue(value);
    }
  });

  await test.step('sharing turned off and on', async () => {
    await to('settings');
    const off = answer(page, 'POST', /^\/fire\/v1\/sharing$/);
    await main.getByRole('button', { name: setup.sharing.turnOff, exact: true }).click();
    await off;
    await expect(main).toContainText(setup.sharing.off);
    const on = answer(page, 'POST', /^\/fire\/v1\/sharing$/);
    await confirmed(page, main, setup.sharing.turnOn, setup.sharing.heading, setup.sharing.turnOn);
    await on;
    await expect(main).toContainText(setup.sharing.on);
    await held(page, `${board.pages.settings}, sharing on`);
  });

  await test.step('an update checked', async () => {
    await to('settings');
    const checked = answer(page, 'POST', /^\/fire\/v1\/update\/check$/);
    await main.getByRole('button', { name: board.settings.checkNow, exact: true }).click();
    await checked;
    // Fire's own sentence and code for what the check came to: this channel has no release.
    await expect(main).toContainText(board.settings.lastError);
    await held(page, `${board.pages.settings}, an update checked`);
  });
});

test('after the hardware changes, a new plan is offered (F13 §9)', async ({ open, machine }, info) => {
  test.setTimeout(RUN_BOUND);
  await machine.changeHardware();
  const page = await open();
  const main = page.getByRole('main');

  await test.step('the page says the machine changed, and where', async () => {
    // The machine is set up, so the dashboard opens; it raises the change as an alert that leads to Setup.
    await page.getByRole('navigation', { name: frame.label }).getByRole('button', { name: frame.setup, exact: true }).click();
    await expect(stepHeading(page)).toHaveText(step('plan-again'));
    await expect(main).toContainText(setup.planAgainCard.changed);
    await expect(main.getByText('PROFILE_CHANGED', { exact: true }).first()).toBeVisible();
    await held(page, step('plan-again'));
  });

  await test.step('"Plan again for this machine" plans for the machine as it is now', async () => {
    const before = await page.locator('nav [data-step="machine"] .step-holds').innerText();
    const again = answer(page, 'POST', /^\/fire\/v1\/runs$/);
    await main.getByRole('button', { name: setup.planAgainCard.plan, exact: true }).click();
    await again;
    await expect(stepHeading(page)).toHaveText(step('review'), { timeout: RUN_BOUND });
    // Another class than the one it was set up for.
    await expect(page.locator('nav [data-step="machine"] .step-holds')).not.toHaveText(before);
    await held(page, `${step('review')}, the plan for the changed machine`);
  });

  // The list of known findings excuses only what is still found.
  expect(stale(info.project.use.viewport?.width), 'entries of src/a11y-known.ts that excused nothing: remove them').toEqual([]);
});
