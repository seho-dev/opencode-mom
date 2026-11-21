// Real-browser acceptance for the `unknown` reload outcome of opencode-mom-cli.
//
// URL, one-time pairing code and the fake-upstream port arrive on stdin from
// browser-unknown.py. The fake OpenCode upstream is a real loopback HTTP server
// owned by this process: GET /api/info returns a valid identity, POST
// /api/location/reload is counted then disconnected without an ACK. The browser
// drives the real restart button + confirmation dialog; the management HTTP
// response is observed with Playwright's response API. No route/fetch
// interception, no transport stubbing, no native IPC stub.
//
// Secrets (pairing code, bearer token) are never printed: only fixed PASS/FAIL
// counts and non-secret status/outcome fields reach stdout.
//
// Node usage (normally driven by the harness):
//   echo '{"url":"http://127.0.0.1:PORT/","code":"...","upstreamPort":N}' | node scripts/browser-unknown.spec.mjs

import http from 'node:http';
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
  // Fixed message only. Never echo assertion details, UI text, headers or tokens.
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
const assert = (condition, message) => {
  if (!condition) throw new Error(message);
};

async function stdinPayload() {
  let raw = '';
  for await (const chunk of process.stdin) {
    raw += chunk;
    if (raw.includes('\n')) break;
  }
  const payload = JSON.parse(raw.split('\n')[0]);
  assert(typeof payload.url === 'string' && payload.url.startsWith('http://127.0.0.1:'), 'invalid URL');
  assert(typeof payload.code === 'string' && /^[0-9a-f]{32}$/.test(payload.code), 'invalid pairing code');
  assert(Number.isInteger(payload.upstreamPort) && payload.upstreamPort > 0, 'invalid upstream port');
  return payload;
}

function startFakeUpstream(port) {
  const sockets = new Set();
  const state = { info: 0, reload: 0 };
  const server = http.createServer((req, res) => {
    if (req.method === 'GET' && req.url.startsWith('/api/info')) {
      state.info += 1;
      res.writeHead(200, { 'Content-Type': 'application/json', Connection: 'close' });
      res.end(JSON.stringify({ pid: 42, version: '2.0.22' }));
      return;
    }
    if (req.method === 'POST' && req.url.startsWith('/api/location/reload')) {
      state.reload += 1;
      // Received, never acknowledged: destroy the socket without a response.
      req.socket.destroy();
      return;
    }
    res.writeHead(500, { 'Content-Length': '0', Connection: 'close' });
    res.end();
  });
  server.on('connection', (socket) => {
    sockets.add(socket);
    socket.on('close', () => sockets.delete(socket));
  });
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', () =>
      resolve({
        state,
        async close() {
          for (const socket of sockets) socket.destroy();
          await new Promise((done) => {
            const timer = setTimeout(done, 3000);
            server.close(() => {
              clearTimeout(timer);
              done();
            });
          });
        },
      }),
    );
  });
}

async function pair(page, code, url) {
  await page.goto(url, { waitUntil: 'domcontentloaded' });
  const pairing = page.getByRole('textbox', { name: 'Pairing code' });
  await pairing.waitFor({ state: 'visible', timeout: 15000 });
  await pairing.fill(code);
  await page.getByRole('button', { name: 'Pair browser' }).click();
  await page.locator('aside[aria-label="Main navigation"]').waitFor({ state: 'visible', timeout: 15000 });
}

async function triggerReload(page) {
  const controls = page.getByRole('group', { name: 'Header controls' });
  await controls.getByRole('button', { name: 'Restart OpenCode service' }).click();
  const dialog = page.getByRole('dialog', { name: 'Restart OpenCode service?' });
  await dialog.waitFor({ state: 'visible', timeout: 10000 });
  await dialog.getByRole('button', { name: 'Restart OpenCode service' }).click();
  return dialog;
}

async function main() {
  const { url, code, upstreamPort } = await stdinPayload();
  const executablePath = process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE || undefined;
  const errors = [];
  let upstream;
  let browser;
  let context;
  try {
    upstream = await startFakeUpstream(upstreamPort);
    browser = await chromium.launch({ headless: true, executablePath });
    context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: 'en-US' });
    const page = await context.newPage();
    page.on('pageerror', (error) => errors.push(error.message));

    await pair(page, code, url);
    ok('pairing-ui-grants-console');

    // Fail-closed: any error driving the reload UI is a hard failure, never a limitation.
    try {
      // Observe the real management HTTP response the UI produces. Only
      // non-secret status/outcome fields are ever read; no headers or tokens.
      const responsePromise = page.waitForResponse(
        (response) => response.url().includes('/api/v1/opencode/reload') && response.request().method() === 'POST',
        { timeout: 20000 },
      );
      const dialog = await triggerReload(page);
      const response = await responsePromise;
      const status = response.status();
      const body = await response.json();

      check('mutation-http-500', () => assert(status === 500));
      check('mutation-error-code', () =>
        assert(
          body?.ok === false &&
            typeof body?.error?.code === 'string' &&
            body.error.code === 'configuration_failed' &&
            typeof body?.error?.message === 'string',
        ),
      );
      check('mutation-outcome-unknown', () => assert(body?.outcome?.disposition === 'unknown'));

      // Short observation window to catch any delayed automatic retry.
      await page.waitForTimeout(400);
      check('upstream-exactly-one-reload', () => assert(upstream.state.reload === 1));

      // Explicit unknown hint inside the dialog (reloadUnknownUI), not the generic
      // retry toast. Both the mutation-unknown text and the inspect-before-retry
      // guidance must be present in one role=alert.
      const hint = dialog.getByRole('alert');
      await hint.waitFor({ state: 'visible', timeout: 10000 });
      const hintText = await hint.innerText();
      check('ui-explicit-unknown-hint', () =>
        assert(/result of this operation is uncertain/i.test(hintText) && /do not retry blindly/i.test(hintText)),
      );
      check('ui-inspect-before-retry', () => assert(/check the OpenCode service status/i.test(hintText)));

      // The confirm button is disabled while the outcome is unknown: no blind retry.
      const confirm = dialog.getByRole('button', { name: 'Restart OpenCode service' });
      const confirmDisabled = await confirm.isDisabled();
      check('ui-confirm-disabled', () => assert(confirmDisabled));
      const dialogOpen = await dialog.isVisible();
      check('ui-confirmation-open', () => assert(dialogOpen));
    } catch {
      // A thrown error means a required UI step never completed. Record one fixed
      // FAIL; do not leak the error text (it may include secrets or UI content).
      bad('ui-reload-path');
    }

    check('no-page-errors', () => assert(errors.length === 0));
  } finally {
    if (context) await context.close();
    if (browser) await browser.close();
    if (upstream) await upstream.close();
  }

  process.stdout.write(
    'UNVERIFIED hardware-power-and-notch: out of scope for a browser lane; requires manual acceptance\n',
  );
  process.stdout.write(`summary: ${PASS.length} passed, ${FAIL.length} failed\n`);
  if (FAIL.length) process.exitCode = 1;
}

main().catch(() => {
  // Fixed message only: a top-level failure must never echo payload or UI text.
  process.stderr.write('FATAL browser-unknown spec\n');
  process.exitCode = 1;
});
