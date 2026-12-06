/**
 * Copies the lockfile-pinned `@scalar/api-reference` browser standalone bundle
 * into `crates/kinet-api/assets/scalar.js`, which `kinet-api` embeds and serves
 * at `GET /api-doc/scalar.js`.
 *
 * Serving Scalar from the application's own origin eliminates runtime CDN
 * dependencies (`cdn.jsdelivr.net`) and lets `/api-doc` enforce a strict
 * nonce-based `Content-Security-Policy` with zero external script origins.
 */
import { copyFileSync, mkdirSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const mainEntry = createRequire(import.meta.url).resolve('@scalar/api-reference');
const source = join(dirname(mainEntry), 'browser/standalone.js');
const outputPath = join(
  dirname(fileURLToPath(import.meta.url)),
  '../../crates/kinet-api/assets/scalar.js',
);

mkdirSync(dirname(outputPath), { recursive: true });
copyFileSync(source, outputPath);
console.log('Copied crates/kinet-api/assets/scalar.js');
