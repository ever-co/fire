// SPDX-License-Identifier: Apache-2.0
// An alert the server raised (spec F14, D-F14-10, `AR-F12-F14-2`): its sentence, its code and the
// moment it was raised, and — where its code is one of the table below — a button that opens the
// place where it is dealt with. The table is presentation, like the setup view's step table: which
// page to open for which of the server's codes. A code the table does not hold opens nothing.

import { Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import type { Alert } from '../../shared/api/fire-v1.gen';
import { Moment, Prose, Term, Theirs } from '../../shared/ui/pieces';
import type { Page } from '../board';

export type { Alert };

/** Where an alert is dealt with: the setup area, or a page of the dashboard. */
export type Place = { area: 'setup' } | { page: Page };

/** The table of D-F14-10. */
const PLACES: Readonly<Record<string, Place>> = {
  PROFILE_CHANGED: { area: 'setup' },
  MODEL_DEGRADED: { page: 'services' },
  MODEL_NOT_SERVED: { page: 'services' },
  KB_EXPIRES_SOON: { page: 'settings' },
  KB_EXPIRED: { page: 'settings' },
  FIRE_UPDATE_AVAILABLE: { page: 'settings' },
  ENGINE_UPDATE_AVAILABLE: { area: 'setup' }
};

/** The place an alert's code opens, or `undefined` for a code the table does not hold. */
export function placeOf(code: string): Place | undefined {
  return Object.hasOwn(PLACES, code) ? PLACES[code] : undefined;
}

/** The codes that say a model stopped answering: announced in the assertive region (D-F14-22). */
export const URGENT: readonly string[] = ['MODEL_DEGRADED', 'MODEL_NOT_SERVED'];

export function AlertShown(props: { alert: Alert; onPlace: (place: Place) => void }): JSX.Element {
  return (
    <div class="notice" data-kind="alert" data-code={props.alert.code}>
      <p class="lead">
        <Theirs>
          <Prose text={props.alert.sentence} />
        </Theirs>
      </p>
      <p class="codes">
        {words.overview.alertCode} <Term name="AlertCode" word={props.alert.code} /> · {words.overview.raised} <Moment at={props.alert.since} />
      </p>
      <Show when={placeOf(props.alert.code)}>
        {(place) => (
          <p class="actions">
            <button type="button" onClick={() => props.onPlace(place())}>
              {words.overview.dealWith}
            </button>
          </p>
        )}
      </Show>
    </div>
  );
}
