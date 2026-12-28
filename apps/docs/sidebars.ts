// SPDX-License-Identifier: Apache-2.0
import type { SidebarsConfig } from '@docusaurus/plugin-content-docs';

/**
 * Ever Fire™ docs sidebar.
 *
 * Pages are listed explicitly so the reading path stays deliberate: what Fire is -> how setup
 * works -> the brain that runs setup -> principles -> scope -> the knowledge base -> Fire with
 * Ever One -> privacy -> what the probe reads -> platforms -> models and estimates -> what works
 * today (the fire command and its reason codes, the local API, the model endpoint, the setup
 * view, the dashboard, the desktop app, state on disk, administrators and restarts, engines kept off the network) -> installing
 * -> releases and updates -> roadmap -> building from source -> security -> releasing -> open source. A new Markdown file in the repo-root `docs/`
 * folder must be added here to appear in the navigation.
 */
const sidebars: SidebarsConfig = {
	fireSidebar: [
		'index',
		'how-setup-works',
		'brains',
		'principles',
		'scope',
		'knowledge-base',
		'with-ever-one',
		'managed-mode',
		'privacy',
		'machine-probe',
		'platforms',
		'models-and-estimates',
		'cli',
		'reason-codes',
		'local-api',
		'model-endpoint',
		'setup-view',
		'dashboard',
		'desktop',
		'live-usb',
		'usb-creator',
		'live-brain',
		'state-on-disk',
		'approvals-and-restarts',
		'confinement',
		'installing',
		'updates',
		'roadmap',
		'building',
		'security',
		'releasing',
		'open-source',
		'warranty'
	]
};

export default sidebars;
