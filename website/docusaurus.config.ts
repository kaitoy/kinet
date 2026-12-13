import type * as Preset from '@docusaurus/preset-classic';
import type {Config} from '@docusaurus/types';
import {themes as prismThemes} from 'prism-react-renderer';

// This runs in Node.js - Don't use client-side code here (browser APIs, JSX...)

const config: Config = {
  title: 'kinet',
  tagline: 'Zero-latency, local-first ITSM ticket management',
  favicon: 'img/favicon.svg',

  future: {
    v4: true,
  },

  // Published by .github/workflows/pages.yml to GitHub Pages, which serves the
  // repository under /<projectName>/ rather than at the domain root.
  url: 'https://kaitoy.github.io',
  baseUrl: '/kinet/',
  organizationName: 'kaitoy',
  projectName: 'kinet',
  trailingSlash: false,

  onBrokenLinks: 'throw',
  onBrokenAnchors: 'throw',

  markdown: {
    // 'detect' keeps .md files on CommonMark (only .mdx is compiled as MDX), so
    // braces and angle brackets in technical prose stay literal.
    format: 'detect',
    mermaid: true,
    hooks: {
      onBrokenMarkdownLinks: 'throw',
    },
  },

  i18n: {
    defaultLocale: 'en',
    locales: ['en', 'ja'],
    localeConfigs: {
      en: {label: 'English'},
      ja: {label: '日本語'},
    },
  },

  // Inter (body/headings) and JetBrains Mono (ticket keys, code, metadata)
  // match DESIGN.md.
  headTags: [
    {
      tagName: 'link',
      attributes: {rel: 'preconnect', href: 'https://fonts.googleapis.com'},
    },
    {
      tagName: 'link',
      attributes: {
        rel: 'preconnect',
        href: 'https://fonts.gstatic.com',
        crossorigin: 'anonymous',
      },
    },
  ],

  stylesheets: [
    'https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700&family=JetBrains+Mono:wght@400;500;600;700&display=swap',
  ],

  presets: [
    [
      'classic',
      {
        docs: {
          sidebarPath: './sidebars.ts',
          editUrl: 'https://github.com/kaitoy/kinet/tree/main/website/',
        },
        blog: false,
        theme: {
          customCss: './src/css/custom.css',
        },
      } satisfies Preset.Options,
    ],
  ],

  themes: [
    '@docusaurus/theme-mermaid',
    [
      '@easyops-cn/docusaurus-search-local',
      {
        hashed: true,
        indexBlog: false,
        docsRouteBasePath: '/docs',
        language: ['en', 'ja'],
        highlightSearchTermsOnTargetPage: true,
      },
    ],
  ],

  themeConfig: {
    metadata: [
      {
        name: 'description',
        content:
          'kinet is a zero-latency, local-first ITSM ticket management platform with an OPFS SQLite Operator Workbench and a zero-WASM Requester Portal.',
      },
    ],
    colorMode: {
      respectPrefersColorScheme: true,
    },
    mermaid: {
      theme: {light: 'neutral', dark: 'dark'},
      options: {flowchart: {wrappingWidth: 340}},
    },
    navbar: {
      title: 'kinet',
      logo: {
        alt: 'kinet',
        src: 'img/favicon.svg',
      },
      items: [
        {
          type: 'docSidebar',
          sidebarId: 'manualSidebar',
          position: 'left',
          label: 'Docs',
        },
        {type: 'localeDropdown', position: 'right'},
        {
          href: 'https://github.com/kaitoy/kinet',
          label: 'GitHub',
          position: 'right',
        },
      ],
    },
    footer: {
      links: [
        {
          title: 'Manual',
          items: [
            {label: 'Introduction', to: '/docs/intro'},
            {label: 'Quick start', to: '/docs/getting-started/quick-start'},
            {label: 'Operator Workbench', to: '/docs/guides/operator-workbench'},
            {label: 'Deployment', to: '/docs/operations/deployment'},
          ],
        },
        {
          title: 'Project',
          items: [
            {label: 'GitHub', href: 'https://github.com/kaitoy/kinet'},
            {label: 'Issues', href: 'https://github.com/kaitoy/kinet/issues'},
          ],
        },
      ],
      copyright: `Copyright © ${new Date().getFullYear()} kinet. Built with Docusaurus.`,
    },
    prism: {
      theme: prismThemes.github,
      darkTheme: prismThemes.nightOwl,
      additionalLanguages: ['bash', 'json', 'yaml', 'sql', 'nginx', 'toml'],
    },
  } satisfies Preset.ThemeConfig,
};

export default config;
