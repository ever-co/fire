// SPDX-License-Identifier: Apache-2.0
// The catalogue: what `GET /fire/v1/catalog` says (spec F13, D-F13-5).
//
// It is the catalogue as the knowledge base wrote it, in the order the server lists it. Nothing
// here says whether a model fits this machine: that is worked out by Fire, and this page does
// not rank (D-F13-4). A build of a model nobody has run, that a person took, comes after the
// curated ones with `untested` on its file (spec F12, D-F12-144), and is drawn as the review
// draws one (D-F13-99): "Not yet tested" first, then what is known of it and its licence.

import { For, Show, type JSX } from 'solid-js';

import type { Outcome } from '../../shared/api/client';
import type { Catalog, CatalogArtifact, CatalogEntry } from '../../shared/api/fire-v1.gen';
import { count, figure } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Shown, Size, Term, Theirs, YesNo } from '../../shared/ui/pieces';
import { words } from '../../i18n/locale';
import { UntestedShown } from './Candidate';
import { Group, Heading, Section } from './Section';

const w = words.catalogue;
const wu = words.candidate.untested;

function File(props: { file: CatalogArtifact }): JSX.Element {
  return (
    <li>
      <Heading under={1}>
        <Id>{props.file.artifact}</Id>
      </Heading>
      <Show when={props.file.untested}>{(untested) => <UntestedShown untested={untested()} />}</Show>
      <Facts>
        <Fact label={w.quantisation}>
          <Maybe value={props.file.quant} />
          <Show when={props.file.bpw}>
            {(bpw) => (
              <>
                {', '}
                {figure(bpw())} {w.bitsPerWeight}
              </>
            )}
          </Show>
        </Fact>
        <Fact label={w.fileSize}>
          <Show when={props.file.bytes !== null && props.file.bytes !== undefined} fallback={w.noPin}>
            <Size bytes={props.file.bytes} />
          </Show>
        </Fact>
        <Fact label={w.format}>
          <Term name="KbModelFormat" word={props.file.format} />
        </Fact>
        <Fact label={w.trust}>
          <Term name="ArtifactTrust" word={props.file.trust} />
        </Fact>
        <Fact label={w.engines}>
          <ul class="plain">
            <For each={props.file.engines}>
              {(engine) => (
                <li>
                  <Id>{engine}</Id>
                </li>
              )}
            </For>
          </ul>
        </Fact>
        <Fact label={w.acceptance}>
          <YesNo value={props.file.requires_acceptance} />
        </Fact>
      </Facts>
    </li>
  );
}

function Entry(props: { entry: CatalogEntry }): JSX.Element {
  const model = (): CatalogEntry['model'] => props.entry.model;
  const untested = (): boolean => props.entry.artifacts.some((file) => file.untested);
  return (
    <li>
      <details>
        <summary>
          {/* A tier candidate's first words, in the weight of the model's name: never a badge (D-F13-99). */}
          <Show when={untested()}>
            <span class="title">{wu.notYetTested}</span>
            {' · '}
          </Show>
          <span class="title" lang="en">
            {model().title}
          </span> <Id>{model().id}</Id>
        </summary>
        <p lang="en">{model().brief}</p>
        <Facts>
          <Fact label={w.slot}>
            <Term name="Slot" word={model().slot} />
          </Fact>
          <Fact label={w.status}>
            <Term name="ArticleStatus" word={model().status} />
          </Fact>
          <Fact label={w.parameters}>
            {figure(model().params.total_b)} {w.billion}, {figure(model().params.active_b)} {w.activePerToken}
          </Fact>
          <Fact label={w.context}>
            <Maybe value={model().context}>
              {(context) => (
                <>
                  {count(context.native)} {w.tokens}
                </>
              )}
            </Maybe>
          </Fact>
          <Fact label={w.licence}>
            <Maybe value={model().licence.spdx ?? model().licence.custom} />
          </Fact>
          <Fact label={w.licenceClass}>
            <Term name="LicenceClass" word={props.entry.licence_class} />
          </Fact>
          <Fact label={w.commercial}>
            <Term name="Commercial" word={model().licence.commercial} />
          </Fact>
          <Fact label={w.restricted}>
            <Term name="Restriction" word={model().licence.restricted} />
          </Fact>
          <Fact label={w.licenceText}>
            <Maybe value={model().licence.url}>{(url) => <Id>{url}</Id>}</Maybe>
          </Fact>
          <Fact label={w.gated}>
            <YesNo value={model().gated} />
          </Fact>
        </Facts>
        <Heading under={0}>{w.files}</Heading>
        <ul class="cards">
          <For each={props.entry.artifacts}>{(file) => <File file={file} />}</For>
        </ul>
      </details>
    </li>
  );
}

export function CatalogueSection(props: { catalogue: Outcome<Catalog> | undefined }): JSX.Element {
  return (
    <Section id="catalogue" heading={w.heading} intro={w.intro}>
      <Shown outcome={props.catalogue} empty={(refusal) => (refusal.code === 'kb_not_synced' ? w.empty : undefined)}>
        {(catalogue) => (
          <>
            <p>{w.count({ n: count(catalogue.entries.length) })}</p>
            <ul class="entries">
              <For each={catalogue.entries}>{(entry) => <Entry entry={entry} />}</For>
            </ul>
            <Show when={catalogue.problems.length > 0}>
              <Group heading={w.problems}>
                <ul>
                  <For each={catalogue.problems}>
                    {(problem) => (
                      <li>
                        <Id>{problem.subject}</Id>: <Theirs>{problem.detail}</Theirs> (<Term name="CatalogProblemCode" word={problem.code} />)
                      </li>
                    )}
                  </For>
                </ul>
              </Group>
            </Show>
          </>
        )}
      </Shown>
    </Section>
  );
}
