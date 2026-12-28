// SPDX-License-Identifier: Apache-2.0
// This Fire: what `GET /fire/v1/status` says (spec F13, D-F13-5).

import type { JSX } from 'solid-js';

import type { Outcome } from '../../shared/api/client';
import type { Status } from '../../shared/api/fire-v1.gen';
import { Fact, Facts, Id, Shown, Term, Value } from '../../shared/ui/pieces';
import { words } from '../../i18n/locale';
import { Section } from './Section';

export function StatusSection(props: { status: Outcome<Status> | undefined }): JSX.Element {
  const w = words.fire;
  return (
    <Section id="fire" heading={w.heading}>
      <Shown outcome={props.status}>
        {(status) => (
          <Facts>
            <Fact label={w.version}>
              <Value>{status.version}</Value>
            </Fact>
            <Fact label={w.commit}>
              <Id>{status.commit}</Id>
            </Fact>
            <Fact label={w.target}>
              <Id>{status.target}</Id>
            </Fact>
            <Fact label={w.profile}>
              <Value>{status.profile}</Value>
            </Fact>
            <Fact label={w.channel}>
              <Term name="Channel" word={status.channel} />
            </Fact>
            <Fact label={w.state}>
              <Term name="FireState" word={status.state} />
            </Fact>
            <Fact label={w.changes}>{status.read_only ? w.readOnly : w.canWrite}</Fact>
            <Fact label={w.scope}>
              <Term name="InstallScope" word={status.scope} />
            </Fact>
            <Fact label={w.machineId}>
              <Id>{status.machine_id}</Id>
            </Fact>
            <Fact label={w.apiVersion}>
              <Value>{status.api_version}</Value>
            </Fact>
            <Fact label={w.serves}>
              <Value>{status.api_features.join(', ')}</Value>
            </Fact>
          </Facts>
        )}
      </Shown>
    </Section>
  );
}
