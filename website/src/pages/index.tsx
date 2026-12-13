import type {ReactNode} from 'react';
import Link from '@docusaurus/Link';
import Translate, {translate} from '@docusaurus/Translate';
import useBaseUrl from '@docusaurus/useBaseUrl';
import Layout from '@theme/Layout';
import styles from './index.module.css';

interface FeatureItem {
  tag: string;
  title: ReactNode;
  description: ReactNode;
  to: string;
}

const FEATURES: FeatureItem[] = [
  {
    tag: 'OPS · 0ms',
    title: (
      <Translate id="home.feature.workbench.title">
        Local-first Operator Workbench
      </Translate>
    ),
    description: (
      <Translate id="home.feature.workbench.desc">
        Query, filter, sort, and update active tickets directly against an
        in-browser OPFS SQLite cache with zero network wait, keyboard
        navigation, and a Ctrl+K command palette.
      </Translate>
    ),
    to: '/docs/guides/operator-workbench',
  },
  {
    tag: 'ITSM · 6 TYPES',
    title: (
      <Translate id="home.feature.types.title">
        Six ITSM Ticket Types & Custom Fields
      </Translate>
    ),
    description: (
      <Translate id="home.feature.types.desc">
        Built-in workflows for Incident, Change Request, Inquiry, Problem,
        Release, and Request, with traceable cross-ticket links and
        admin-customizable statuses, priorities, and detail fields.
      </Translate>
    ),
    to: '/docs/concepts/ticket-types',
  },
  {
    tag: 'SYNC · 409',
    title: (
      <Translate id="home.feature.sync.title">
        Real-Time Sync & Field-Level Merge
      </Translate>
    ),
    description: (
      <Translate id="home.feature.sync.desc">
        Optimistic writes replicate across connected operators via PostgreSQL 17
        logical replication and PowerSync. Disjoint concurrent edits auto-merge;
        same-field collisions surface clearly with an immutable audit trail.
      </Translate>
    ),
    to: '/docs/concepts/sync-and-conflicts',
  },
  {
    tag: 'ARCHIVE · 90D',
    title: (
      <Translate id="home.feature.archive.title">
        100k+ Archive Search & Reopen
      </Translate>
    ),
    description: (
      <Translate id="home.feature.archive.desc">
        A daily job archives tickets closed for over 90 days to keep local
        databases fast and bounded. Full-history search queries PostgreSQL
        directly, and reopening brings any ticket back into active sync.
      </Translate>
    ),
    to: '/docs/guides/archive-search',
  },
  {
    tag: 'PORTAL · 0 WASM',
    title: (
      <Translate id="home.feature.portal.title">
        Zero-WASM Requester Portal
      </Translate>
    ),
    description: (
      <Translate id="home.feature.portal.desc">
        End-user requesters sign into a lightweight REST-only portal restricted
        to their own Inquiries and Requests and public comments—never
        downloading SQLite WASM or opening a sync stream.
      </Translate>
    ),
    to: '/docs/guides/requester-portal',
  },
  {
    tag: 'AUTH · HA',
    title: (
      <Translate id="home.feature.auth.title">
        JWKS Auth & HA-Ready Architecture
      </Translate>
    ),
    description: (
      <Translate id="home.feature.auth.desc">
        Stateless API nodes, short-lived RS256 JWTs with zero-downtime key
        rotation, isolated PowerSync bucket storage, and an auth boundary ready
        for external OIDC identity providers.
      </Translate>
    ),
    to: '/docs/architecture/authentication',
  },
];

/**
 * Landing page for the kinet user and operator manual.
 */
export default function Home(): ReactNode {
  const archLight = useBaseUrl('/img/readme-architecture.svg');
  const archDark = useBaseUrl('/img/readme-architecture-dark.svg');

  return (
    <Layout
      title={translate({
        id: 'home.meta.title',
        message: 'Zero-latency, local-first ITSM ticket management',
      })}
      description={translate({
        id: 'home.meta.description',
        message:
          'User and operator manual for kinet: local-first Operator Workbench, zero-WASM Requester Portal, PowerSync replication, and day-two operations.',
      })}
    >
      <div className={styles.page}>
        <header className={styles.hero}>
          <div className={styles.heroInner}>
            <div>
              <div className={styles.heroBadge}>
                <Translate id="home.hero.badge">
                  LOCAL-FIRST ITSM · OPERATOR WORKBENCH + REQUESTER PORTAL
                </Translate>
              </div>
              <h1 className={styles.heroTitle}>
                <Translate id="home.hero.title">
                  Zero-latency ticket management for IT operations.
                </Translate>
              </h1>
              <p className={styles.heroSubtitle}>
                <Translate id="home.hero.subtitle">
                  kinet gives operators an instant, in-browser SQLite workbench
                  synced in real time over PostgreSQL logical replication, while
                  serving requesters a calm, zero-WASM portal from the same
                  origin.
                </Translate>
              </p>
              <div className={styles.heroActions}>
                <Link className={styles.primaryButton} to="/docs/intro">
                  <Translate id="home.hero.cta.manual">
                    Read the manual
                  </Translate>
                </Link>
                <Link
                  className={styles.secondaryButton}
                  to="/docs/getting-started/quick-start"
                >
                  <Translate id="home.hero.cta.quickstart">
                    Quick start
                  </Translate>
                </Link>
              </div>
            </div>
          </div>
        </header>

        <main>
          <section className={styles.section}>
            <div className={styles.sectionHeader}>
              <h2 className={styles.sectionTitle}>
                <Translate id="home.features.heading">
                  Built for two distinct workspaces
                </Translate>
              </h2>
              <p className={styles.sectionLead}>
                <Translate id="home.features.lead">
                  High-throughput incident triage for operators and clear
                  self-service for requesters, united by a single authoritative
                  PostgreSQL backend.
                </Translate>
              </p>
            </div>
            <div className={styles.featureGrid}>
              {FEATURES.map((feature) => (
                <Link
                  key={feature.to}
                  to={feature.to}
                  className={styles.featureCard}
                >
                  <span className={styles.featureTag}>{feature.tag}</span>
                  <h3 className={styles.featureTitle}>{feature.title}</h3>
                  <p className={styles.featureDesc}>{feature.description}</p>
                </Link>
              ))}
            </div>
          </section>

          <section className={styles.section}>
            <div className={styles.sectionHeader}>
              <h2 className={styles.sectionTitle}>
                <Translate id="home.arch.heading">
                  Single-origin CQRS architecture
                </Translate>
              </h2>
              <p className={styles.sectionLead}>
                <Translate id="home.arch.lead">
                  Active operator data streams to local OPFS SQLite through
                  PowerSync while writes, archive search, and the Requester
                  Portal go through the stateless API.
                </Translate>
              </p>
            </div>
            <div className={styles.diagramPanel}>
              <img
                src={`${archLight}#gh-light-mode-only`}
                alt={translate({
                  id: 'home.arch.alt',
                  message: 'kinet system architecture diagram',
                })}
                className={styles.diagramImg}
              />
              <img
                src={`${archDark}#gh-dark-mode-only`}
                alt={translate({
                  id: 'home.arch.alt',
                  message: 'kinet system architecture diagram',
                })}
                className={styles.diagramImg}
              />
            </div>
          </section>

          <section className={styles.section}>
            <div className={styles.quickStartPanel}>
              <h2 className={styles.sectionTitle}>
                <Translate id="home.quickstart.heading">
                  Start the full stack in two commands
                </Translate>
              </h2>
              <p className={styles.sectionLead}>
                <Translate id="home.quickstart.lead">
                  Launch PostgreSQL 17, PowerSync, the API server, and the web
                  app with Docker Compose, then seed your first administrator
                  account.
                </Translate>
              </p>
              <pre className={styles.quickStartCode}>
                <code>{`docker compose up --build -d
docker compose exec kinet-api kinet-api seed-admin \\
  --email admin@kinet.local \\
  --name "Kinet Admin" \\
  --password "change-me-local-pw"`}</code>
              </pre>
            </div>
          </section>
        </main>
      </div>
    </Layout>
  );
}
