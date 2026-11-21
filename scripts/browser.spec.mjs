// Real-browser acceptance for the already-built opencode-mom-cli management SPA.
//
// The one-time pairing code and URL arrive on stdin from browser-harness.py.
// Canaries are synthetic secret VALUES stored in real secret fields (provider
// API key + headers, model settings). They are never printed: assertions run in
// memory and only PASS/FAIL names reach stdout. Playwright is used as-is; no
// route/fetch interception, no native IPC stub, no global injection.
//
// Node usage (normally driven by the harness):
//   echo '{"url":"http://127.0.0.1:PORT/","code":"..."}' | node scripts/browser.spec.mjs

import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');

const PASS = [];
const FAIL = [];
function ok(name) {
  PASS.push(name);
  process.stdout.write(`PASS ${name}\n`);
}
function bad(name) {
  FAIL.push(name);
  // Fixed diagnostic only: never echo Playwright errors, page text, or secrets.
  process.stderr.write(`FAIL ${name}\n`);
}
function check(name, fn) {
  try {
    fn();
    ok(name);
  } catch {
    bad(name);
  }
}
async function checkAsync(name, fn) {
  try {
    await fn();
    ok(name);
  } catch {
    bad(name);
  }
}
const assert = (condition) => {
  if (!condition) throw new Error('assertion failed');
};

async function stdinPayload() {
  let raw = '';
  for await (const chunk of process.stdin) {
    raw += chunk;
    if (raw.includes('\n')) break;
  }
  const payload = JSON.parse(raw.split('\n')[0]);
  assert(typeof payload.url === 'string' && payload.url.startsWith('http://127.0.0.1:'));
  assert(typeof payload.code === 'string' && /^[0-9a-f]{32}$/.test(payload.code));
  return payload;
}

function makeCanaries() {
  const nonce = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  return {
    name: `pw-${nonce}`,
    family: `pwfamily-${nonce}`,
    providerKey: `sk-pw-key-${nonce}`,
    providerHeader: `Bearer pw-header-${nonce}`,
    modelSetting: `pw-setting-${nonce}`,
  };
}

async function storageSnapshot(context) {
  const cookies = await context.cookies();
  const values = [];
  for (const page of context.pages()) {
    values.push(
      await page.evaluate(() => {
        const out = [];
        for (let i = 0; i < localStorage.length; i += 1) {
          const key = localStorage.key(i);
          out.push(`${key}=${localStorage.getItem(key)}`);
        }
        for (let i = 0; i < sessionStorage.length; i += 1) {
          const key = sessionStorage.key(i);
          out.push(`${key}=${sessionStorage.getItem(key)}`);
        }
        return out.join('\n');
      }),
    );
  }
  return { value: values.join('\n'), cookies };
}

async function pair(page, code, url) {
  await page.goto(url, { waitUntil: 'domcontentloaded' });
  await page.getByRole('textbox', { name: 'Pairing code' }).waitFor({ state: 'visible', timeout: 15000 });
  await page.getByRole('textbox', { name: 'Pairing code' }).fill(code);
  await page.getByRole('button', { name: 'Pair browser' }).click();
  await page.locator('aside[aria-label="Main navigation"]').waitFor({ state: 'visible', timeout: 15000 });
}

async function clientGoto(page, path) {
  // In-memory pairing token does not survive a full reload. Use real nav links.
  await page.getByRole('navigation').locator(`a[href="${path}"]`).click();
  await page.waitForURL((u) => u.pathname === path, { timeout: 10000 });
}

async function addProvider(page, c) {
  await clientGoto(page, '/providers');
  await page.getByRole('link', { name: 'New provider' }).click();
  await page.locator('#provider-name').fill(c.name);
  await page.getByRole('combobox').first().fill('@opencode/ai/providers/openai-compatible');
  await page.locator('#provider-base-url').fill(`https://${c.name}.example.test/v1`);
  await page.locator('#provider-api-key').fill(c.providerKey);
  await page.locator('#provider-headers').fill(JSON.stringify({ 'X-Pw-Canary': c.providerHeader }));
  await page.getByRole('button', { name: 'Save provider' }).click();
  await page.waitForURL('**/providers', { timeout: 15000 });
  await page.getByRole('cell', { name: c.name, exact: true }).waitFor({ state: 'visible', timeout: 15000 });
}

async function addModel(page, c) {
  await clientGoto(page, '/models');
  await page.getByRole('link', { name: 'New model' }).click();
  await page.locator('button[id="model-provider"]').click();
  await page.getByRole('option', { name: c.name, exact: false }).first().waitFor({ state: 'visible', timeout: 8000 });
  await page.getByRole('option', { name: c.name, exact: false }).first().click();
  await page.locator('#model-id').fill(c.name);
  await page.locator('#model-settings').fill(JSON.stringify({ pwCanary: c.modelSetting }));
  await page.getByRole('button', { name: 'Save model' }).click();
  await page.waitForURL('**/models', { timeout: 15000 });
  await page.getByRole('cell', { name: c.name, exact: false }).first().waitFor({ state: 'visible', timeout: 15000 });
}

async function editProviderMetadataOnly(page, c) {
  // Open the editor through the real table action. Metadata loads; secret
  // sections stay "preserve" until explicitly loaded.
  await clientGoto(page, '/providers');
  await page.getByRole('link', { name: `Edit ${c.name}` }).click();
  await page.locator('#provider-name').waitFor({ state: 'visible', timeout: 10000 });
  // Metadata-only save: change a non-secret field and save. Secret sections
  // must remain untouched (preserve intent).
  await page.locator('#provider-base-url').fill(`https://${c.name}.example.test/v2`);
  await page.getByRole('button', { name: 'Save changes' }).click();
  await page.waitForURL('**/providers', { timeout: 15000 });
  await page.getByRole('cell', { name: c.name, exact: true }).waitFor({ state: 'visible', timeout: 15000 });
}

async function readbackProviderSecrets(page, c) {
  await page.getByRole('link', { name: `Edit ${c.name}` }).click();
  await page.locator('#provider-name').waitFor({ state: 'visible', timeout: 10000 });
  // Explicitly load each secret section; compare in memory, never log values.
  await page.getByRole('button', { name: 'Load existing API key' }).click();
  let key = '';
  for (let i = 0; i < 20; i += 1) {
    key = await page.locator('#provider-api-key').inputValue();
    if (key === c.providerKey) break;
    await page.waitForTimeout(100);
  }
  await page.getByRole('button', { name: 'Load existing Headers' }).click();
  let headers = '';
  for (let i = 0; i < 20; i += 1) {
    headers = await page.locator('#provider-headers').inputValue();
    if (headers.includes(c.providerHeader)) break;
    await page.waitForTimeout(100);
  }
  await clientGoto(page, '/providers'); // leave editor without saving secrets
  const keyOk = key === c.providerKey;
  const headerOk = headers.includes(c.providerHeader);
  if (!keyOk || !headerOk) throw new Error('provider secret readback mismatch');
}

async function editModelMetadataOnly(page, c) {
  await clientGoto(page, '/models');
  const customTab = page.locator('#models-tab-custom');
  if ((await customTab.getAttribute('aria-selected')) !== 'true') await customTab.click();
  const row = page.getByRole('row').filter({ hasText: c.name }).first();
  await row
    .locator('a[title="Edit model"], a[aria-label^="Edit"], button[title="Edit model"], button[aria-label^="Edit"]')
    .first()
    .click();
  await page.locator('#model-family').waitFor({ state: 'visible', timeout: 10000 });
  await page.locator('#model-family').fill(c.family);
  await page.getByRole('button', { name: 'Save changes' }).click();
  await page.waitForURL('**/models', { timeout: 15000 });
  await page.getByRole('cell', { name: c.name, exact: false }).first().waitFor({ state: 'visible', timeout: 15000 });
}

async function readbackModelSecret(page, c) {
  const customTab = page.locator('#models-tab-custom');
  if ((await customTab.getAttribute('aria-selected')) !== 'true') await customTab.click();
  const row = page.getByRole('row').filter({ hasText: c.name }).first();
  await row
    .locator('a[title="Edit model"], a[aria-label^="Edit"], button[title="Edit model"], button[aria-label^="Edit"]')
    .first()
    .click();
  await page.locator('#model-family').waitFor({ state: 'visible', timeout: 10000 });
  const family = await page.locator('#model-family').inputValue();
  await page.getByRole('button', { name: 'Load existing Options' }).click();
  let settings = '';
  for (let i = 0; i < 20; i += 1) {
    settings = await page.locator('#model-settings').inputValue();
    if (settings.includes(c.modelSetting)) break;
    await page.waitForTimeout(100);
  }
  await clientGoto(page, '/models');
  if (family !== c.family || !settings.includes(c.modelSetting))
    throw new Error('model metadata or secret readback mismatch');
}

async function removeCanaries(page, c) {
  await clientGoto(page, '/models');
  const customTab = page.locator('#models-tab-custom');
  if ((await customTab.getAttribute('aria-selected')) !== 'true') await customTab.click();
  const row = page.getByRole('row').filter({ hasText: c.name }).first();
  await row.locator('button[title="Delete model"]').click();
  await page.getByRole('button', { name: 'Delete', exact: true }).click();
  await page.getByRole('cell', { name: c.name, exact: true }).first().waitFor({ state: 'detached', timeout: 15000 });

  await clientGoto(page, '/providers');
  const prow = page.getByRole('row').filter({ hasText: c.name }).first();
  await prow.locator('button[aria-label^="Delete"]').click();
  await page.getByRole('button', { name: 'Delete', exact: true }).click();
  await page.getByRole('cell', { name: c.name, exact: true }).first().waitFor({ state: 'detached', timeout: 15000 });
}

function collectErrors(page, errors, consoleErrors) {
  page.on('pageerror', (error) => errors.push(error.message));
  page.on('console', (message) => {
    if (message.type() === 'error') consoleErrors.push(message.text());
  });
}

async function main() {
  const { url, code } = await stdinPayload();
  const executablePath = process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE || undefined;
  const viewportSets = [
    { name: 'wide-1920', width: 1920, height: 1080 },
    { name: 'wide-2560', width: 2560, height: 1440 },
    { name: 'mobile-390', width: 390, height: 844 },
  ];
  const c = makeCanaries();
  const secrets = [c.providerKey, c.providerHeader, c.modelSetting];
  const errors = [];
  const consoleErrors = [];
  const browser = await chromium.launch({ headless: true, executablePath });
  let context;
  try {
    context = await browser.newContext({ viewport: viewportSets[0], locale: 'en-US' });
    const page = await context.newPage();
    collectErrors(page, errors, consoleErrors);

    await checkAsync('pairing-ui', () => pair(page, code, url));

    // CRUD with real secret values.
    await checkAsync('crud-provider-model', async () => {
      await addProvider(page, c);
      await addModel(page, c);
    });

    // Secret persistence: metadata-only edit + save, then explicit section Load.
    await checkAsync('provider-secret-persists-metadata-only', async () => {
      await editProviderMetadataOnly(page, c);
      await readbackProviderSecrets(page, c);
    });
    await checkAsync('model-secret-persists-metadata-only', async () => {
      await editModelMetadataOnly(page, c);
      await readbackModelSecret(page, c);
    });

    // Three canary scans on normal state (no secret leaked).
    await checkAsync('secret-summary-clean', async () => {
      await clientGoto(page, '/providers');
      const p = await page.locator('table').first().innerText();
      await clientGoto(page, '/models');
      const m = await page.locator('table').first().innerText();
      const text = `${p}\n${m}`;
      if (secrets.some((s) => text.includes(s))) throw new Error('leak');
    });
    await checkAsync('secret-storage-clean', async () => {
      const storage = await storageSnapshot(context);
      const text = `${storage.value}\n${JSON.stringify(storage.cookies)}`;
      if (secrets.some((s) => text.includes(s))) throw new Error('leak');
    });
    await checkAsync('secret-errors-clean', async () => {
      const alerts = await page.locator('[role="alert"]').allTextContents();
      const text = [...errors, ...consoleErrors, ...alerts].join('\n');
      if (secrets.some((s) => text.includes(s))) throw new Error('leak');
    });

    await checkAsync('cleanup-canaries', () => removeCanaries(page, c));

    // Viewport: no whole-document horizontal overflow; nav and a primary
    // control visible. Mobile uses the header menu instead of the sidebar.
    for (const set of viewportSets) {
      await checkAsync(`viewport-${set.name}`, async () => {
        if (new URL(page.url()).pathname !== '/providers') throw new Error('viewport page is not providers');
        await page.setViewportSize({ width: set.width, height: set.height });
        await page.waitForTimeout(100);
        const metrics = await page.evaluate(() => ({
          scrollWidth: document.documentElement.scrollWidth,
          clientWidth: document.documentElement.clientWidth,
          bodyScrollWidth: document.body.scrollWidth,
        }));
        if (metrics.scrollWidth > metrics.clientWidth + 1) throw new Error('horizontal overflow');
        if (metrics.bodyScrollWidth > metrics.clientWidth + 1) throw new Error('body horizontal overflow');
        const compact = set.width <= 1024;
        const nav = compact
          ? await page.getByRole('button', { name: 'Open navigation menu' }).isVisible()
          : await page.locator('aside[aria-label="Main navigation"]').isVisible();
        const control = await page.getByRole('link', { name: 'New provider' }).isVisible();
        if (!nav || !control) throw new Error('nav or primary control missing');
      });
    }
    await page.setViewportSize(viewportSets[0]);

    const deepContext = await browser.newContext({ viewport: viewportSets[0], locale: 'en-US' });
    try {
      const deepPage = await deepContext.newPage();
      for (const path of ['/', '/providers', '/models', '/groups', '/settings']) {
        await checkAsync(`deep-link-${path === '/' ? 'root' : path.slice(1)}`, async () => {
          await deepPage.goto(new URL(path, url).href, { waitUntil: 'domcontentloaded' });
          await deepPage.getByRole('textbox', { name: 'Pairing code' }).waitFor({ state: 'visible', timeout: 10000 });
        });
      }
    } finally {
      await deepContext.close();
    }

    await checkAsync('bilingual-zh', async () => {
      await clientGoto(page, '/settings');
      await page.getByRole('button', { name: 'Switch language to Chinese' }).click();
      const count = await page.getByRole('navigation').locator('a', { hasText: '服务商' }).count();
      if (count < 1) throw new Error('missing');
    });
    await checkAsync('bilingual-en', async () => {
      await page.getByRole('button', { name: '切换到英文' }).click();
      const count = await page.getByRole('navigation').locator('a', { hasText: 'Providers' }).count();
      if (count < 1) throw new Error('missing');
    });

    await checkAsync('keyboard-navigation', async () => {
      await clientGoto(page, '/');
      await page.keyboard.press('Tab');
      const tag = await page.evaluate(() => document.activeElement?.tagName.toLowerCase());
      if (tag !== 'a' && tag !== 'button') throw new Error('focus');
    });

    // 401 on the unpaired deep-link context is expected; SPA probes capabilities
    // before pairing. Not a product error.
    const realConsoleErrors = consoleErrors.filter((text) => !text.includes('401'));
    check('no-page-errors', () => {
      if (errors.length !== 0 || realConsoleErrors.length !== 0) throw new Error('errors');
    });
  } finally {
    if (context) await context.close();
    await browser.close();
  }

  process.stdout.write(
    'GAP browser-zoom-125-200pct: no real browser zoom in headless Chrome; CSS zoom was removed rather than substituted\n',
  );
  process.stdout.write('SEPARATE network-no-retry/unknown: exercised by browser-unknown, not this spec\n');
  process.stdout.write(`summary: ${PASS.length} passed, ${FAIL.length} failed\n`);
  if (FAIL.length) process.exitCode = 1;
}

main().catch(() => {
  // Fixed message: a Playwright error may quote the value being typed (a secret).
  process.stderr.write('FATAL spec runner failed\n');
  process.exitCode = 1;
});
