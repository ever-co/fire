// SPDX-License-Identifier: Apache-2.0
// The knowledge base: what `GET /fire/v1/kb` says (spec F13, D-F13-5, D-F13-18).
//
// The channel this Fire was built for is drawn beside the server's answer, from `status`. The
// page does not decide from a channel's name what a build can do: it shows the two side by side.

import { For, Show, type JSX } from 'solid-js';

import type { Outcome } from '../../shared/api/client';
import type { KbStatus, Status } from '../../shared/api/fire-v1.gen';
import { count, short } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Moment, Shown, Term, Value, YesNo } from '../../shared/ui/pieces';
import { common, words } from '../../i18n/locale';
import { Section } from './Section';

const w = words.knowledge;

export function KnowledgeSection(props: {
  kb: Outcome<KbStatus> | undefined;
  status: Outcome<Status> | undefined;
}): JSX.Element {
  const builtFor = (): string | undefined =>
    props.status?.kind === 'document' ? props.status.document.channel : undefined;
  return (
    <Section id="knowledge" heading={w.heading} intro={w.intro}>
      <Show when={builtFor()}>
        {(channel) => (
          <p class="beside">
            {w.builtFor}: <Term name="Channel" word={channel()} />
          </p>
        )}
      </Show>
      <Shown outcome={props.kb} empty={(refusal) => (refusal.code === 'kb_not_synced' ? w.empty : undefined)}>
        {(kb) => (
          <Facts>
            <Fact label={w.release}>
              <Maybe value={kb.release}>{(release) => <>{count(release)}</>}</Maybe>
            </Fact>
            <Fact label={w.channel}>
              <Term name="Channel" word={kb.channel} />
            </Fact>
            <Fact label={w.posture}>
              <Term name="KbPosture" word={kb.posture} />
            </Fact>
            <Fact label={w.created}>
              <Moment at={kb.created} />
            </Fact>
            <Fact label={w.accepted}>
              <Moment at={kb.accepted} />
            </Fact>
            <Fact label={w.expires}>
              <Moment at={kb.expires} />
            </Fact>
            <Fact label={w.trust}>
              <Maybe value={kb.trust} />
            </Fact>
            <Fact label={w.roles}>{kb.roles.length === 0 ? common.none : <Value>{kb.roles.join(', ')}</Value>}</Fact>
            <Fact label={w.source}>
              <Maybe value={kb.source_repo}>{(repo) => <Id>{repo}</Id>}</Maybe>
              <Show when={kb.source_commit}>
                {(commit) => (
                  <>
                    {' '}
                    {w.atCommit} <Id>{short(commit())}</Id>
                  </>
                )}
              </Show>
            </Fact>
            <Fact label={w.systemSteps}>
              <YesNo value={kb.allows_system_steps} />
            </Fact>
            <Fact label={w.trustedKeys}>
              <Show when={kb.trusted_keys.length > 0} fallback={w.noTrustedKeys}>
                <ul class="plain">
                  <For each={kb.trusted_keys}>
                    {(key) => (
                      <li>
                        <Id>{key}</Id>
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
            </Fact>
            <Fact label={w.counts}>
              <ul class="plain columns">
                <For each={Object.entries(kb.counts)}>
                  {([name, held]) => (
                    <li>
                      {count(held)} <Value>{name}</Value>
                    </li>
                  )}
                </For>
              </ul>
            </Fact>
          </Facts>
        )}
      </Shown>
    </Section>
  );
}
