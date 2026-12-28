// SPDX-License-Identifier: Apache-2.0
// The shell's own pages (spec F16, D-F16-22) recover their state on every document load.

import { createSignal } from 'solid-js';
import { render } from 'solid-js/web';

import { Page } from './Pages';
import { bootstrap, type Shown } from './shell';
import './styles.css';

const [shown, setShown] = createSignal<Shown>();
void bootstrap(setShown);

const root = document.getElementById('root');
if (root === null) throw new Error('the page has no root element');
render(() => <Page shown={shown()} />, root);
