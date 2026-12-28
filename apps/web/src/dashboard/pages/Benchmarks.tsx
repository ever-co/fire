// SPDX-License-Identifier: Apache-2.0
// Benchmarks (spec F14, D-F14-15): every record of `GET /fire/v1/benchmarks` in the document's order, drawn by the
// setup view's own component (D-F14-4), and how many the file holds as the document states it. Ticking records to
// compare them and "Run a benchmark" are not built yet: the second waits on a route that starts one
// (`benchmarks_write`), and is said not to be served until this Fire names it.

import { createResource, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import { Shown } from '../../shared/ui/pieces';
import { BenchFigures } from '../../setup/sections/Measured';
import { Section } from '../../setup/sections/Section';
import { useBoard } from '../board';
import { readable, Served } from '../parts/Served';

const w = words.benchmarks;

export function BenchmarksPage(): JSX.Element {
  const board = useBoard();
  const fire = board.fire;
  const [benchmarks] = createResource(
    () => readable(fire.serves, 'benchmarks', fire.reading),
    () => fire.read('/fire/v1/benchmarks')
  );
  return (
    <Section id="benchmarks" heading={w.heading}>
      <Served feature="benchmarks">
        <Shown outcome={benchmarks()}>
          {(document) => (
            <>
              <p class="quiet">{w.total({ n: String(document.total) })}</p>
              <Show when={document.records.length > 0} fallback={<p>{w.none}</p>}>
                <BenchFigures records={document.records} />
              </Show>
            </>
          )}
        </Shown>
      </Served>
      <Served feature="benchmarks_write">{null}</Served>
    </Section>
  );
}
