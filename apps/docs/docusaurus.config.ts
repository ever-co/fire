// SPDX-License-Identifier: Apache-2.0
import type { Config } from '@docusaurus/types';
import { themes as prismThemes } from 'prism-react-renderer';

const SENTRY_DNS = process.env.NEXT_PUBLIC_SENTRY_DNS || null;
const ALGOLIA_APP_ID = process.env.ALGOLIA_APP_ID || null;
const ALGOLIA_API_KEY = process.env.ALGOLIA_API_KEY || null;
const ALGOLIA_INDEX_NAME = process.env.ALGOLIA_INDEX_NAME || null;
const HAS_ALGOLIA_CREDENTIALS = ALGOLIA_APP_ID && ALGOLIA_API_KEY && ALGOLIA_INDEX_NAME;
require('dotenv').config();

const GITHUB_FIRE = 'https://github.com/ever-co/fire';

/** @type {import('@docusaurus/types').Config} */
const config: Config = {
	themes: [
		[
			'@easyops-cn/docusaurus-search-local',
			/** @type {import("@easyops-cn/docusaurus-search-local").PluginOptions} */
			{
				hashed: true,
				language: ['en'],
				highlightSearchTermsOnTargetPage: true,
				explicitSearchResultPath: true,
				docsRouteBasePath: '/',
				docsDir: '../../docs'
			}
		],
		'@docusaurus/theme-mermaid'
	],
	plugins: [
		SENTRY_DNS &&
			process.env.NODE_ENV === 'production' && [
				'docusaurus-plugin-sentry',
				{
					DSN: process.env.NEXT_PUBLIC_SENTRY_DNS
				}
			]
	],
	title: 'Ever Fire',
	tagline: 'Make this machine run AI the best possible way',
	favicon: 'img/favicon.svg',
	url: 'https://fire-docs.ever.co',
	baseUrl: '/',

	organizationName: 'ever-co',
	projectName: 'fire',

	// Fail the docs build on a broken internal link so a bad cross-reference is caught in CI
	// (the build smoke), not shipped. Markdown-link checking stays a warning (below).
	onBrokenLinks: 'throw',
	markdown: {
		format: 'detect',
		mermaid: true,
		hooks: {
			onBrokenMarkdownLinks: 'warn'
		}
	},
	staticDirectories: ['static'],
	i18n: {
		path: 'i18n',
		defaultLocale: 'en',
		locales: ['en']
	},
	presets: [
		[
			'classic',
			/** @type {import('@docusaurus/preset-classic').Options} */
			{
				blog: false,
				docs: {
					sidebarPath: './sidebars.ts',
					path: '../../docs/',
					routeBasePath: '/',
					// The content lives in the repo-root `docs/` folder, outside this app, so the
					// edit link is built from the doc's own path, not from the app folder.
					editUrl: ({ docPath }) => `${GITHUB_FIRE}/tree/develop/docs/${docPath}`
				},
				theme: {
					customCss: './src/css/custom.css'
				}
			}
		]
	],
	themeConfig:
		/** @type {import('@docusaurus/preset-classic').ThemeConfig} */
		{
			image: '/img/ever.svg',

			colorMode: {
				defaultMode: 'dark'
			},
			navbar: {
				style: 'dark',
				title: '',
				logo: {
					alt: 'Ever Fire',
					srcDark: '/img/ever.svg',
					src: 'img/ever-dark.svg'
				},
				items: [
					// Header nav menu intentionally empty (same as one-docs.ever.co and zero-docs.ever.co): the
					// header is logo · centered search · actions. GitHub stays (RightMenu reads it).
					{
						href: GITHUB_FIRE,
						label: 'GitHub',
						position: 'right',
						className: 'header-github-link'
					}
				]
			},
			footer: {
				style: 'dark',
				logo: {
					src: '/img/ever.svg',
					height: 40
				},
				links: [
					{
						title: 'Docs',
						items: [
							{ label: 'Introduction', to: '/' },
							{ label: 'How setup works', to: '/how-setup-works' },
							{ label: 'The brain', to: '/brains' },
							{ label: 'Principles', to: '/principles' },
							{ label: 'Scope', to: '/scope' }
						]
					},
					{
						title: 'Project',
						items: [
							{ label: 'Knowledge base', to: '/knowledge-base' },
							{ label: 'With Ever One', to: '/with-ever-one' },
							{ label: 'Privacy', to: '/privacy' },
							{ label: 'Roadmap', to: '/roadmap' },
							{ label: 'Open source', to: '/open-source' }
						]
					},
					{
						title: 'Ever',
						items: [
							{ label: 'Ever', href: 'https://ever.co' },
							{ label: 'Ever One™ docs', href: 'https://one-docs.ever.co' },
							{ label: 'Ever Zero™ docs', href: 'https://zero-docs.ever.co' }
						]
					}
				],
				copyright: `Copyright © 2026 Ever Co. LTD. Released under the Apache License 2.0.`
			},
			algolia: HAS_ALGOLIA_CREDENTIALS
				? {
						appId: process.env.ALGOLIA_APP_ID,
						// Public API key: it is safe to commit it
						apiKey: process.env.ALGOLIA_API_KEY,
						indexName: process.env.ALGOLIA_INDEX_NAME,
						contextualSearch: true,
						replaceSearchResultPathname: undefined,
						searchParameters: {},
						searchPagePath: 'search',
						insights: false
					}
				: undefined,
			prism: {
				theme: prismThemes.github,
				darkTheme: prismThemes.dracula
			}
		},
	customFields: {
		footerData: {
			description:
				'Ever Fire™ makes one machine run AI inference the best possible way. Apache-2.0. In development.',
			socialLinks: [
				{
					title: 'GitHub',
					href: GITHUB_FIRE,
					icon: 'github'
				},
				{
					title: 'Discord',
					href: 'https://discord.gg/Fb5YgzY',
					icon: 'discord'
				}
			],
			companyInfo: {
				copyright: '© 2026 Ever Co. LTD. All rights reserved.',
				disclaimer:
					'Ever™, Ever Labs™, Ever Zero™, Ever One™, Ever One™, Ever Fire™, Ever Apps™ and Ever Pay™ are trademarks of Ever Co. LTD',
				legalLinks: [
					{
						text: 'Apache License 2.0',
						href: `${GITHUB_FIRE}/blob/develop/LICENSE`
					},
					{
						text: 'Source',
						href: GITHUB_FIRE
					}
				]
			}
		}
	}
};

export default config;
