import type {SidebarsConfig} from '@docusaurus/plugin-content-docs';

/**
 * Hand-written manual sidebar so the reading order is explicit:
 * what kinet is, how to get it running, core concepts, feature guides,
 * architecture, and day-two operations.
 */
const sidebars: SidebarsConfig = {
  manualSidebar: [
    'intro',
    {
      type: 'category',
      label: 'Getting started',
      collapsed: false,
      items: [
        'getting-started/quick-start',
        'getting-started/docker-compose',
        'getting-started/initial-setup',
      ],
    },
    {
      type: 'category',
      label: 'Concepts',
      items: [
        'concepts/ticket-types',
        'concepts/tenants',
        'concepts/roles-and-permissions',
        'concepts/sync-and-conflicts',
      ],
    },
    {
      type: 'category',
      label: 'Guides',
      items: [
        'guides/operator-workbench',
        'guides/tickets',
        'guides/approvals',
        'guides/automation',
        'guides/archive-search',
        'guides/requester-portal',
        'guides/notifications',
        'guides/ai-agents',
        'guides/integrations',
        'guides/keyboard-shortcuts',
        'guides/administration',
        'guides/platform-administration',
      ],
    },
    {
      type: 'category',
      label: 'Architecture',
      items: [
        'architecture/overview',
        'architecture/cqrs-and-sync',
        'architecture/authentication',
        'architecture/database',
      ],
    },
    {
      type: 'category',
      label: 'Operations',
      items: [
        'operations/deployment',
        'operations/configuration',
        'operations/scaling',
        'operations/backup-and-recovery',
      ],
    },
  ],
};

export default sidebars;
