// Headless sign-in + screenshot for kinet. Copy next to an installed `playwright` and run:
//   node shot.mjs <email> <password> <path> <out.png> [base=http://localhost:3000]
// Prints the final URL, page console errors, and failed (>=400) API responses.
import { chromium } from 'playwright';

const [email, password, path = '/', out = 'shot.png', base = 'http://localhost:3000'] = process.argv.slice(2);
if (!email || !password) {
  console.error('usage: node shot.mjs <email> <password> <path> <out.png> [base]');
  process.exit(2);
}

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
page.on('console', (m) => m.type() === 'error' && console.log(`[console.error] ${m.text()}`));
page.on('pageerror', (e) => console.log(`[pageerror] ${e.message}`));
page.on('response', (r) => r.status() >= 400 && console.log(`[http ${r.status()}] ${r.request().method()} ${r.url()}`));

await page.goto(`${base}/login`);
await page.fill('#login-tenant', 'default');
await page.fill('#login-email', email);
await page.fill('#login-password', password);
await page.click('button[type=submit]');
await page.waitForURL(/\/(ops|portal)/, { timeout: 30_000 });
if (path !== '/') await page.goto(`${base}${path}`);
// Ops loads WASM SQLite and waits for the first PowerSync checkpoint; give it time to render rows.
await page.waitForLoadState('networkidle', { timeout: 5000 }).catch(() => {}); // the PowerSync stream never idles on /ops
await page.waitForTimeout(3000);
await page.screenshot({ path: out, fullPage: true });
console.log(`url=${page.url()} screenshot=${out}`);
await browser.close();
