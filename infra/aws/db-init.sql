-- Idempotent PostgreSQL 17 bootstrap for kinet + PowerSync on EC2 Docker Compose.
-- Executed as kinet_master (PostgreSQL superuser) before kinet-api migrations run.
-- Required psql variables:
--   -v app_password=...
--   -v repl_password=...
--   -v storage_password=...

\set ON_ERROR_STOP on

-- 1. Application role (owns database kinet, schema public, and powersync publication)
SELECT format(
  'CREATE ROLE kinet_app WITH LOGIN PASSWORD %L',
  :'app_password'
)
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'kinet_app')
\gexec

SELECT format('ALTER ROLE kinet_app WITH LOGIN PASSWORD %L', :'app_password')
\gexec

GRANT kinet_app TO kinet_master;

ALTER DATABASE kinet OWNER TO kinet_app;
ALTER SCHEMA public OWNER TO kinet_app;
GRANT ALL ON SCHEMA public TO kinet_app;
CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- 2. Logical replication publication (must exist and be owned by kinet_app before migrations)
DO $$
BEGIN
  IF NOT EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'powersync') THEN
    CREATE PUBLICATION powersync;
  END IF;
END
$$;

ALTER PUBLICATION powersync OWNER TO kinet_app;

-- 3. PowerSync replication role (read-only logical replication consumer)
SELECT format(
  'CREATE ROLE powersync_repl WITH LOGIN REPLICATION PASSWORD %L',
  :'repl_password'
)
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'powersync_repl')
\gexec

SELECT format('ALTER ROLE powersync_repl WITH LOGIN REPLICATION PASSWORD %L', :'repl_password')
\gexec

GRANT CONNECT ON DATABASE kinet TO powersync_repl;
GRANT USAGE ON SCHEMA public TO powersync_repl;
GRANT SELECT ON ALL TABLES IN SCHEMA public TO powersync_repl;
ALTER DEFAULT PRIVILEGES FOR ROLE kinet_app IN SCHEMA public
  GRANT SELECT ON TABLES TO powersync_repl;

-- 4. PowerSync bucket storage role & dedicated logical database on the same PostgreSQL container
SELECT format(
  'CREATE ROLE powersync_storage WITH LOGIN PASSWORD %L',
  :'storage_password'
)
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'powersync_storage')
\gexec

SELECT format('ALTER ROLE powersync_storage WITH LOGIN PASSWORD %L', :'storage_password')
\gexec

GRANT powersync_storage TO kinet_master;

SELECT 'CREATE DATABASE powersync_storage OWNER powersync_storage'
WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = 'powersync_storage')
\gexec

ALTER DATABASE powersync_storage OWNER TO powersync_storage;
