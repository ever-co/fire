// SPDX-License-Identifier: Apache-2.0
// The entry of the page: the setup view, and nothing else (spec F13).

import { render } from 'solid-js/web';

import { speak } from './i18n/locale';
import { Page } from './setup/Page';
import { takeFragment } from './shared/api/session';
import './shared/styles.css';

// Before anything else: the launch token is read from the fragment and the fragment is removed
// from the address and the history entry (D-F13-32).
takeFragment(window);

const root = document.getElementById('root');
if (root === null) throw new Error('the page has no root element');
// The language the page speaks, and its direction, before anything is drawn (D-F13-50).
speak(document.documentElement);
render(() => <Page />, root);
