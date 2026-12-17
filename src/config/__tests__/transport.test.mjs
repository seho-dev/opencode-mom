import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { withServer } from './vite-harness.mjs';

const ENDPOINT = 'http://127.0.0.1:18766';
const SESSION = 'SENTINEL_SESSION_TOKEN';
const SECRET = 'SENTINEL_PROVIDER_SECRET';

const json = (status, body) => ({ ok: status >= 200 && status < 300, status, json: async () => body });
const READ_EXEMPT_PATHS = [
  '/models/editor',
  '/models/section',
  '/plugins/removal-preview',
  '/logging/query',
  '/opencode/usage/snapshot',
  '/proxy/servers/import',
  '/notifications/settings',
  '/notifications/permission',
  '/island/state',
  '/island/refresh',
  '/island/messages',
];

test('frontend and server read-exempt path lists stay in sync', () => {
  const root = fileURLToPath(new URL('../../../', import.meta.url));
  const transport = readFileSync(`${root}src/config/transport.ts`, 'utf8');
  const server = readFileSync(`${root}crates/mom-http/src/server.rs`, 'utf8');
  for (const path of READ_EXEMPT_PATHS) {
    assert.ok(transport.includes(`'${path}'`), `transport missing ${path}`);
    assert.ok(server.includes(`"/api/v1${path}"`), `server.rs missing ${path}`);
  }
  // Match either the old array form or the new Set form.
  const transportList =
    transport.match(/new Set\(\[([\s\S]*?)\]\)/)?.[0] ??
    transport.match(/method !== 'GET'[\s\S]*?\.includes\(path\)/)?.[0] ??
    '';
  assert.deepEqual(
    (transportList.match(/'\/[a-z0-9-]+(?:\/[a-z0-9-]+)*'/g) ?? []).sort(),
    READ_EXEMPT_PATHS.map((p) => `'${p}'`).sort(),
    'transport.ts read-exempt list drifted',
  );
  // Match the const array form or the old inline guard form.
  const serverList =
    server.match(/READ_STYLE_POST_ROUTES:[^;]*;/s)?.[0] ??
    server.match(/request\.uri\(\)\.path\(\),[\s\S]*?\)\s*&&\s*!request/)?.[0] ??
    '';
  assert.deepEqual(
    (serverList.match(/"\/api\/v1\/[a-z0-9-]+(?:\/[a-z0-9-]+)*"/g) ?? []).sort(),
    READ_EXEMPT_PATHS.map((p) => `"/api/v1${p}"`).sort(),
    'server.rs read-exempt list drifted',
  );
});
const unreadable = (status) => ({
  ok: status >= 200 && status < 300,
  status,
  json: async () => {
    throw new Error('body unavailable');
  },
});

test('transport auth lifecycle in browser and native modes', async (t) => {
  await withServer(async (vite) => {
    const { createTransportBootstrap } = await vite.ssrLoadModule('/src/config/transport.ts');

    const saved = {
      isTauri: globalThis.isTauri,
      window: globalThis.window,
      fetch: globalThis.fetch,
    };
    const setEnv = ({ native = false, invoke, fetch }) => {
      globalThis.isTauri = native;
      globalThis.window = native
        ? { __TAURI_INTERNALS__: { invoke: invoke ?? (async () => ({})) } }
        : { location: { origin: 'http://localhost:5173' } };
      globalThis.fetch = fetch;
    };
    const restore = () => {
      for (const key of ['isTauri', 'window', 'fetch']) {
        if (saved[key] === undefined) delete globalThis[key];
        else globalThis[key] = saved[key];
      }
    };

    try {
      await t.test('browser requests carry the local marker and no Bearer token', async () => {
        const calls = [];
        setEnv({
          fetch: async (url, init) => {
            calls.push({ url, init });
            if (url.endsWith('/capabilities')) return json(200, { ok: true, data: { read: true } });
            return json(200, { ok: true, data: {} });
          },
        });
        const transport = createTransportBootstrap();
        assert.equal(transport.mode, 'browser');
        assert.equal('token' in transport, false);
        assert.equal('pair' in transport, false);
        assert.equal('logout' in transport, false);

        assert.deepEqual(await transport.ready(), { read: true });
        const capabilities = calls.find((c) => c.url.includes('/capabilities'));
        assert.equal(capabilities.init.headers['x-mom-local'], '1');
        assert.equal(capabilities.init.headers.Authorization, undefined, 'browser mode must not send a Bearer token');
        assert.equal(capabilities.init.headers['x-mom-pairing'], undefined);
        assert.equal(capabilities.init.credentials, 'omit');
        assert.equal(capabilities.init.mode, 'same-origin');
        assert.equal(capabilities.init.cache, 'no-store');
        assert.equal(capabilities.init.redirect, 'error');
      });

      await t.test('native bootstrap credentials are paired through the closure, never exposed', async () => {
        let bootstrapCalls = 0;
        const calls = [];
        setEnv({
          native: true,
          invoke: async (command) => {
            assert.equal(command, 'management_bootstrap');
            bootstrapCalls += 1;
            return { endpoint: ENDPOINT, token: SESSION };
          },
          fetch: async (url, init) => {
            calls.push({ url, init });
            return json(200, { ok: true, data: { capable: true } });
          },
        });
        const transport = createTransportBootstrap();
        assert.equal(transport.mode, 'native');
        assert.deepEqual(await transport.ready(), { capable: true });
        assert.equal(bootstrapCalls, 1);
        assert.equal(calls[0].init.headers.Authorization, `Bearer ${SESSION}`);
        assert.equal(calls[0].init.headers['x-mom-local'], undefined, 'native mode must not send the local marker');
        assert.equal(calls[0].init.credentials, 'omit');
        assert.equal(calls[0].init.mode, undefined);
        assert.equal('token' in transport, false);
        assert.equal(
          Object.values(transport).some((v) => typeof v === 'string' && v.includes(SESSION)),
          false,
        );
      });

      await t.test('invalid native bootstrap is rejected before any request', async () => {
        let fetches = 0;
        setEnv({
          native: true,
          invoke: async () => ({ endpoint: 'http://example.com', token: SESSION }),
          fetch: async () => {
            fetches += 1;
            return json(200, { ok: true, data: {} });
          },
        });
        await assert.rejects(createTransportBootstrap().ready(), /Invalid management bootstrap/);
        assert.equal(fetches, 0);

        globalThis.window.__TAURI_INTERNALS__.invoke = async () => ({ endpoint: ENDPOINT, token: 123 });
        await assert.rejects(createTransportBootstrap().ready(), /Invalid management bootstrap/);
        assert.equal(fetches, 0);
      });

      await t.test('invalid capabilities clear the paired token', async () => {
        const calls = [];
        setEnv({
          native: true,
          invoke: async () => ({ endpoint: ENDPOINT, token: SESSION }),
          fetch: async (url, init) => {
            calls.push({ url, init });
            if (url.endsWith('/capabilities')) return json(200, { ok: true, data: { read: 'yes' } });
            return json(200, { ok: true, data: {} });
          },
        });
        const transport = createTransportBootstrap();
        await assert.rejects(transport.ready(), (cause) => cause.code === 'service_unavailable');
        await transport.adapter.getGlobalBehavior();
        assert.equal(calls.at(-1).init.headers.Authorization, undefined);
      });

      await t.test(
        'credential mutation with a lost HTTP 500 response keeps the outcome unknown and leaks no secret',
        async () => {
          setEnv({
            fetch: async (url, init) => {
              if (url.endsWith('/capabilities')) return json(200, { ok: true, data: {} });
              if (init.method === 'PUT') return unreadable(500);
              return json(200, { ok: true, data: {} });
            },
          });
          const transport = createTransportBootstrap();
          await transport.ready();
          await assert.rejects(
            () =>
              transport.adapter.updateProviderFields({ id: 'p', expectedRevision: 'r', fields: { apiKey: SECRET } }),
            (cause) => {
              assert.equal(cause.code, 'service_unavailable');
              assert.equal(cause.outcome?.disposition, 'unknown');
              assert.equal(JSON.stringify(cause).includes(SECRET), false);
              assert.equal(JSON.stringify(cause).includes(SESSION), false);
              return true;
            },
          );
        },
      );

      await t.test('HTTP 500 without an outcome stays unknown for writes and absent for reads', async () => {
        setEnv({
          fetch: async () => json(500, { ok: false, error: { code: 'internal', message: 'failed' } }),
        });
        const transport = createTransportBootstrap();
        await assert.rejects(transport.adapter.switchGroup('g'), (cause) => {
          assert.equal(cause.code, 'internal');
          assert.deepEqual(cause.outcome, { disposition: 'unknown' });
          return true;
        });
        await assert.rejects(transport.adapter.getGlobalBehavior(), (cause) => {
          assert.equal(cause.code, 'internal');
          assert.equal('outcome' in cause, false);
          return true;
        });
      });

      await t.test('POST-classified reads do not get an unknown outcome on HTTP 500', async () => {
        setEnv({
          fetch: async () => json(500, { ok: false, error: { code: 'internal', message: 'failed' } }),
        });
        const transport = createTransportBootstrap();
        const reads = [
          () => transport.adapter.getModelEditor('p/m'),
          () => transport.adapter.getModelSection('p/m', 'rev', 'settings'),
          () => transport.adapter.getProviderSection('p', 'rev', 'api_key'),
          () => transport.adapter.preparePluginRemoval({ type: 'package', target: 'pkg' }),
          () => transport.adapter.queryLogs({ limit: 1 }),
          () => transport.adapter.opencodeTokenUsageSnapshot(false, 'rev'),
        ];
        for (const read of reads) {
          await assert.rejects(read(), (cause) => {
            assert.equal('outcome' in cause, false, 'classified reads must not be tagged unknown');
            return true;
          });
        }
      });

      await t.test('non-2xx with ok:true cannot become a success', async () => {
        setEnv({
          fetch: async () => json(500, { ok: true, data: { bogus: true } }),
        });
        const transport = createTransportBootstrap();
        await assert.rejects(transport.adapter.getGlobalBehavior(), (cause) => {
          assert.equal(cause.code, 'service_unavailable');
          return true;
        });
      });

      await t.test('explicit server outcome survives an HTTP 500', async () => {
        setEnv({
          fetch: async () => json(500, { ok: false, error: { code: 'internal' }, outcome: { disposition: 'applied' } }),
        });
        await assert.rejects(createTransportBootstrap().adapter.opencodeReload(), (cause) => {
          assert.deepEqual(cause.outcome, { disposition: 'applied' });
          return true;
        });
      });

      await t.test('ready validates capabilities and leaves no Bearer behind', async () => {
        const calls = [];
        setEnv({
          fetch: async (url, init) => {
            calls.push({ url, init });
            if (url.endsWith('/capabilities')) return json(200, { ok: true, data: { read: 'yes' } });
            return json(200, { ok: true, data: {} });
          },
        });
        const transport = createTransportBootstrap();
        await assert.rejects(transport.ready(), (cause) => cause.code === 'service_unavailable');
        assert.ok(calls.some((c) => c.url.includes('/capabilities')));
        await transport.adapter.getGlobalBehavior().catch(() => {});
        assert.equal(calls.at(-1).init.headers.Authorization, undefined);
      });

      await t.test('updatePluginPackage POSTs {target} and keeps an HTTP 500 unknown without retrying', async () => {
        const calls = [];
        setEnv({
          fetch: async (url, init) => {
            calls.push({ url, init });
            return unreadable(500);
          },
        });
        const transport = createTransportBootstrap();
        const target = 'SENTINEL_PLUGIN_PACKAGE@1.2.3';
        await assert.rejects(transport.adapter.updatePluginPackage(target), (cause) => {
          assert.equal(cause.code, 'service_unavailable');
          assert.deepEqual(cause.outcome, { disposition: 'unknown' });
          assert.equal(JSON.stringify(cause).includes(target), false);
          return true;
        });
        assert.equal(calls.length, 1, 'a lost HTTP 500 response must not be retried');
        assert.equal(calls[0].url.endsWith('/api/v1/plugins/update'), true);
        assert.equal(calls[0].init.method, 'POST');
        assert.deepEqual(JSON.parse(calls[0].init.body), { target });
      });

      await t.test(
        'updatePluginPackage HTTP 500 with an outcome-less envelope stays unknown without retry',
        async () => {
          let fetches = 0;
          setEnv({
            fetch: async () => {
              fetches += 1;
              return json(500, { ok: false, error: { code: 'update_failed', message: 'plugin update failed' } });
            },
          });
          await assert.rejects(createTransportBootstrap().adapter.updatePluginPackage('pkg'), (cause) => {
            assert.equal(cause.code, 'update_failed');
            assert.deepEqual(cause.outcome, { disposition: 'unknown' });
            return true;
          });
          assert.equal(fetches, 1);
        },
      );

      await t.test('allowlisted plugin detail tokens survive the HTTP error boundary', async () => {
        const allowed = [
          'plugin_update_timeout',
          'plugin_update_connection',
          'plugin_update_verification',
          'plugin_update_runtime_http:100',
          'plugin_update_runtime_http:503',
          'plugin_update_runtime_http:599',
        ];
        const blocked = [
          'plugin_update_runtime_http:99',
          'plugin_update_runtime_http:600',
          'plugin_update_runtime_http:0',
          'internal_error_code_xyz',
          { code: 'secret' },
          42,
        ];
        for (const detail of [...allowed, ...blocked]) {
          setEnv({
            fetch: async () =>
              json(500, {
                ok: false,
                error: { code: 'configuration_failed', message: 'failed', detail },
                outcome: { disposition: 'unknown' },
              }),
          });
          await assert.rejects(createTransportBootstrap().adapter.updatePluginPackage('pkg'), (cause) => {
            assert.deepEqual(cause.outcome, { disposition: 'unknown' });
            if (allowed.includes(detail)) assert.equal(cause.detail, detail);
            else assert.equal('detail' in cause, false, `must not forward ${String(detail)}`);
            return true;
          });
        }
      });

      await t.test('notification HTTP envelopes are validated and fail closed', async () => {
        const settings = { enabled: true, agentCompleted: false, approvalRequired: true, agentError: false };
        setEnv({ fetch: async () => json(200, { ok: true, data: settings }) });
        assert.deepEqual(await createTransportBootstrap().adapter.getNotificationSettings(), settings);

        for (const bad of [undefined, null, {}, { ...settings, enabled: 'yes' }]) {
          setEnv({ fetch: async () => json(200, { ok: true, data: bad }) });
          await assert.rejects(createTransportBootstrap().adapter.getNotificationSettings(), (cause) => {
            assert.equal(cause.code, 'configuration_failed');
            assert.equal(cause.message, 'Notification settings could not be confirmed.');
            return true;
          });
        }
        for (const method of ['getNotificationPermission', 'requestNotificationPermission']) {
          for (const state of ['prompt', 'granted', 'denied', 'unavailable', 'unsupported']) {
            setEnv({ fetch: async () => json(200, { ok: true, data: state }) });
            assert.equal(await createTransportBootstrap().adapter[method](), state);
          }
          for (const bad of [undefined, null, 'grant', 'Granted', '', {}, [], 1, true]) {
            setEnv({ fetch: async () => json(200, { ok: true, data: bad }) });
            await assert.rejects(createTransportBootstrap().adapter[method](), (cause) => {
              assert.equal(cause.code, 'configuration_failed');
              assert.equal(cause.message, 'Notification permission could not be confirmed.');
              return true;
            });
          }
        }
      });

      await t.test(
        'a native 401 clears the token, notifies subscribers, and stops notifying after unsubscribe',
        async () => {
          let notified = 0;
          const calls = [];
          setEnv({
            native: true,
            invoke: async () => ({ endpoint: ENDPOINT, token: SESSION }),
            fetch: async (url, init) => {
              calls.push({ url, init });
              if (url.endsWith('/capabilities')) return json(200, { ok: true, data: {} });
              return json(401, { ok: false, error: { code: 'unauthenticated', message: 'no session' } });
            },
          });
          const transport = createTransportBootstrap();
          await transport.ready();
          const stop = transport.onUnauthorized(() => {
            notified += 1;
          });
          await assert.rejects(transport.adapter.getGlobalBehavior(), (cause) => cause.code === 'unauthenticated');
          assert.equal(notified, 1);
          await transport.adapter.getGlobalBehavior().catch(() => {});
          assert.equal(calls.at(-1).init.headers.Authorization, undefined);

          stop();
          await transport.adapter.getGlobalBehavior().catch(() => {});
          assert.equal(notified, 1, 'tokenless 401 and unsubscribed callbacks must not notify');
        },
      );

      await t.test('a browser 401 never notifies because no credential exists', async () => {
        let notified = 0;
        setEnv({
          fetch: async (url) => {
            if (url.endsWith('/capabilities')) return json(200, { ok: true, data: {} });
            return json(401, { ok: false, error: { code: 'unauthenticated', message: 'rejected' } });
          },
        });
        const transport = createTransportBootstrap();
        await transport.ready();
        const stop = transport.onUnauthorized(() => {
          notified += 1;
        });
        await assert.rejects(transport.adapter.getGlobalBehavior(), (cause) => cause.code === 'unauthenticated');
        assert.equal(notified, 0, 'the local browser session has no credential to invalidate');
        stop();
      });

      for (const native of [false, true]) {
        await t.test(
          `notification and island operations use HTTP in ${native ? 'native' : 'browser'} mode, never invoke`,
          async () => {
            const calls = [];
            let unexpectedInvokes = 0;
            setEnv({
              native,
              invoke: async (command) => {
                if (native && command === 'management_bootstrap') {
                  return { endpoint: ENDPOINT, token: SESSION };
                }
                unexpectedInvokes += 1;
                throw new Error(`unexpected invoke: ${command}`);
              },
              fetch: async (url, init) => {
                calls.push({ url, init });
                const settings = { enabled: true, agentCompleted: true, approvalRequired: true, agentError: true };
                return json(200, {
                  ok: true,
                  data: url.endsWith('/notifications/settings') ? settings : { done: true },
                });
              },
            });
            const transport = createTransportBootstrap();
            if (native) await transport.ready();
            calls.length = 0;
            await transport.adapter.getNotificationSettings();
            await transport.adapter.islandMessages('sess-9', 42);
            await transport.adapter.islandSend('sess-9', 'hello', 'msg-3', 42);
            await transport.adapter.islandReplyQuestion('sess-9', 'form-3', { choice: 'yes' }, 42);

            assert.equal(unexpectedInvokes, 0, 'management operations must never use invoke');
            const endpointBase = native ? ENDPOINT : 'http://localhost:5173';
            assert.deepEqual(
              calls.map((c) => [c.url.replace(endpointBase, ''), c.init.method]),
              [
                ['/api/v1/notifications/settings', 'POST'],
                ['/api/v1/island/messages', 'POST'],
                ['/api/v1/island/send', 'POST'],
                ['/api/v1/island/reply-question', 'POST'],
              ],
            );
            assert.deepEqual(JSON.parse(calls[1].init.body), {
              sessionId: 'sess-9',
              expectedConnectionGeneration: 42,
            });
            assert.deepEqual(JSON.parse(calls[2].init.body), {
              sessionId: 'sess-9',
              text: 'hello',
              messageId: 'msg-3',
              expectedConnectionGeneration: 42,
            });
            assert.deepEqual(JSON.parse(calls[3].init.body), {
              sessionId: 'sess-9',
              formId: 'form-3',
              answer: { choice: 'yes' },
              expectedConnectionGeneration: 42,
            });
          },
        );
      }

      await t.test('read-style notification/island POST disconnection carries no mutation outcome', async () => {
        setEnv({
          fetch: async () => {
            throw new Error('socket gone');
          },
        });
        const transport = createTransportBootstrap();
        const reads = [
          () => transport.adapter.getNotificationSettings(),
          () => transport.adapter.getNotificationPermission(),
          () => transport.adapter.getIslandState(),
          () => transport.adapter.refreshIsland(),
          () => transport.adapter.islandMessages('s', 1),
        ];
        for (const read of reads) {
          await assert.rejects(read(), (cause) => {
            assert.equal(cause.code, 'service_unavailable');
            assert.equal('outcome' in cause, false, 'classified reads must not be tagged unknown');
            return true;
          });
        }
      });

      await t.test('write-style notification/island POST stays unknown on HTTP 500 without retry', async () => {
        let fetches = 0;
        setEnv({
          fetch: async () => {
            fetches += 1;
            return unreadable(500);
          },
        });
        const transport = createTransportBootstrap();
        const writes = [
          () => transport.adapter.setNotificationSettings({ enabled: true }),
          () => transport.adapter.requestNotificationPermission(),
          () => transport.adapter.setIslandEnabled(true),
          () => transport.adapter.setIslandView('compact'),
          () => transport.adapter.islandSend('s', 'text', 'm', 1),
          () => transport.adapter.islandInterrupt(1),
        ];
        for (const write of writes) {
          await assert.rejects(write(), (cause) => {
            assert.equal(cause.code, 'service_unavailable');
            assert.deepEqual(cause.outcome, { disposition: 'unknown' });
            return true;
          });
        }
        assert.equal(fetches, writes.length, 'no write may be retried after a lost response');
      });

      for (const native of [false, true]) {
        await t.test(
          `preferences read/write use authenticated HTTP in ${native ? 'native' : 'browser'} mode, never invoke`,
          async () => {
            const calls = [];
            let unexpectedInvokes = 0;
            setEnv({
              native,
              invoke: async (command) => {
                if (native && command === 'management_bootstrap') {
                  return { endpoint: ENDPOINT, token: SESSION };
                }
                unexpectedInvokes += 1;
                throw new Error(`unexpected invoke: ${command}`);
              },
              fetch: async (url, init) => {
                calls.push({ url, init });
                if (url.endsWith('/capabilities')) return json(200, { ok: true, data: {} });
                if (init.method === 'PUT') return json(200, { ok: true, data: {} });
                return json(200, { ok: true, data: { theme: 'dark', locale: 'en', defaultPlugin: 'omo' } });
              },
            });
            const transport = createTransportBootstrap();
            await transport.ready();
            calls.length = 0;

            const preferences = await transport.adapter.readPreferences();
            assert.deepEqual(preferences, { theme: 'dark', locale: 'en', defaultPlugin: 'omo' });

            const endpointBase = native ? ENDPOINT : 'http://localhost:5173';
            assert.equal(unexpectedInvokes, 0, 'preferences must never use invoke');
            assert.deepEqual(
              calls.map((c) => [c.url.replace(endpointBase, ''), c.init.method]),
              [['/api/v1/preferences', 'GET']],
            );
            assert.equal(
              calls[0].init.headers.Authorization,
              native ? `Bearer ${SESSION}` : undefined,
              native ? 'native mode sends the bootstrap Bearer' : 'browser mode must not send a Bearer token',
            );
            if (!native) {
              assert.equal(calls[0].init.headers['x-mom-local'], '1');
              assert.equal(calls[0].init.credentials, 'omit');
              assert.equal(calls[0].init.mode, 'same-origin');
            }

            calls.length = 0;
            await transport.adapter.savePreferences({ theme: 'light', locale: 'zh', defaultPlugin: 'slim' });
            assert.equal(unexpectedInvokes, 0, 'preferences must never use invoke');
            assert.deepEqual(
              calls.map((c) => [c.url.replace(endpointBase, ''), c.init.method]),
              [['/api/v1/preferences', 'PUT']],
            );
            assert.equal(
              calls[0].init.headers.Authorization,
              native ? `Bearer ${SESSION}` : undefined,
              native ? 'native mode sends the bootstrap Bearer' : 'browser mode must not send a Bearer token',
            );
            if (!native) {
              assert.equal(calls[0].init.headers['x-mom-local'], '1');
              assert.equal(calls[0].init.credentials, 'omit');
              assert.equal(calls[0].init.mode, 'same-origin');
            }
            assert.deepEqual(JSON.parse(calls[0].init.body), {
              theme: 'light',
              locale: 'zh',
              defaultPlugin: 'slim',
            });
          },
        );
      }

      await t.test('preferences GET failure carries no mutation outcome', async () => {
        setEnv({
          fetch: async () => {
            throw new Error('socket gone');
          },
        });
        await assert.rejects(createTransportBootstrap().adapter.readPreferences(), (cause) => {
          assert.equal(cause.code, 'service_unavailable');
          assert.equal('outcome' in cause, false, 'GET must not be tagged unknown on connection loss');
          return true;
        });

        setEnv({
          fetch: async () => json(500, { ok: false, error: { code: 'internal', message: 'failed' } }),
        });
        await assert.rejects(createTransportBootstrap().adapter.readPreferences(), (cause) => {
          assert.equal(cause.code, 'internal');
          assert.equal('outcome' in cause, false, 'GET must not be tagged unknown on HTTP 500');
          return true;
        });
      });

      await t.test('savePreferences keeps unknown outcome on a lost PUT response without retry', async () => {
        let puts = 0;
        const calls = [];
        setEnv({
          fetch: async (url, init) => {
            if (url.endsWith('/capabilities')) return json(200, { ok: true, data: {} });
            calls.push({ url, init });
            puts += 1;
            return unreadable(500);
          },
        });
        const transport = createTransportBootstrap();
        await transport.ready();
        await assert.rejects(transport.adapter.savePreferences({ theme: 'dark' }), (cause) => {
          assert.equal(cause.code, 'service_unavailable');
          assert.deepEqual(cause.outcome, { disposition: 'unknown' });
          return true;
        });
        assert.equal(puts, 1, 'a lost PUT response must not be retried');
        assert.equal(calls.length, 1);
        assert.equal(calls[0].url.endsWith('/api/v1/preferences'), true);
        assert.equal(calls[0].init.method, 'PUT');
        assert.equal(calls[0].init.headers.Authorization, undefined, 'browser mode must not send a Bearer token');
        assert.equal(calls[0].init.headers['x-mom-local'], '1');
        assert.equal(calls[0].init.credentials, 'omit');
      });

      await t.test('transient GET connection failures retry, then recover without a mutation outcome', async () => {
        let fetches = 0;
        setEnv({
          fetch: async () => {
            fetches += 1;
            if (fetches < 3) throw new Error('socket gone');
            return json(200, { ok: true, data: { theme: 'dark', locale: 'en', defaultPlugin: 'omo' } });
          },
        });
        const preferences = await createTransportBootstrap().adapter.readPreferences();
        assert.deepEqual(preferences, { theme: 'dark', locale: 'en', defaultPlugin: 'omo' });
        assert.equal(fetches, 3, 'a GET may retry a lost connection on the bounded schedule');
      });

      await t.test('a GET that never reconnects stops after the bounded retry schedule', async () => {
        let fetches = 0;
        setEnv({
          fetch: async () => {
            fetches += 1;
            throw new Error('socket gone');
          },
        });
        await assert.rejects(createTransportBootstrap().adapter.readPreferences(), (cause) => {
          assert.equal(cause.code, 'service_unavailable');
          assert.equal('outcome' in cause, false, 'a retried GET must not be tagged unknown');
          return true;
        });
        assert.equal(fetches, 3, 'retries are bounded to the initial attempt plus two');
      });

      await t.test('a GET HTTP response is never retried, including 401 and 500', async () => {
        for (const status of [401, 500]) {
          let fetches = 0;
          setEnv({
            fetch: async () => {
              fetches += 1;
              return json(status, {
                ok: false,
                error: { code: status === 401 ? 'unauthenticated' : 'internal' },
              });
            },
          });
          await assert.rejects(createTransportBootstrap().adapter.readPreferences());
          assert.equal(fetches, 1, `an HTTP ${status} response must never be replayed`);
        }
      });

      await t.test('writes and read-exempt POSTs are never replayed on a lost connection', async () => {
        const cases = [
          ['PUT', (t) => t.adapter.savePreferences({ theme: 'dark' })],
          ['POST mutation', (t) => t.adapter.switchGroup('g')],
          ['POST read-exempt', (t) => t.adapter.getNotificationSettings()],
        ];
        const attempts = [];
        for (const [label, call] of cases) {
          let fetches = 0;
          setEnv({
            fetch: async () => {
              fetches += 1;
              throw new Error('socket gone');
            },
          });
          await assert.rejects(call(createTransportBootstrap()), (cause) => {
            assert.equal(cause.code, 'service_unavailable');
            return true;
          });
          attempts.push([label, fetches]);
        }
        assert.deepEqual(
          attempts,
          [
            ['PUT', 1],
            ['POST mutation', 1],
            ['POST read-exempt', 1],
          ],
          'no write may be replayed after a lost connection',
        );
      });

      await t.test('a hung native bootstrap invoke is bounded by the probe timeout', async () => {
        let fetches = 0;
        setEnv({
          native: true,
          invoke: () => new Promise(() => {}),
          fetch: async () => {
            fetches += 1;
            return json(200, { ok: true, data: {} });
          },
        });
        const saved = globalThis.setTimeout;
        // Fire every scheduled timer immediately so the 15s probe bound is observable.
        globalThis.setTimeout = (callback) => {
          void Promise.resolve().then(() => callback());
          return 0;
        };
        try {
          await assert.rejects(createTransportBootstrap().ready(), (cause) => {
            assert.equal(cause.code, 'service_unavailable');
            return true;
          });
        } finally {
          globalThis.setTimeout = saved;
        }
        assert.equal(fetches, 0, 'a hung bootstrap must not reach the HTTP layer');
      });

      await t.test('a hung native capabilities probe is bounded and clears the token', async () => {
        const calls = [];
        setEnv({
          native: true,
          invoke: async () => ({ endpoint: ENDPOINT, token: SESSION }),
          fetch: async (url, init) => {
            calls.push({ url, init });
            if (url.endsWith('/capabilities')) return new Promise(() => {});
            return json(200, { ok: true, data: { read: true } });
          },
        });
        const transport = createTransportBootstrap();
        const saved = globalThis.setTimeout;
        globalThis.setTimeout = (callback) => {
          void Promise.resolve().then(() => callback());
          return 0;
        };
        try {
          await assert.rejects(transport.ready(), (cause) => {
            assert.equal(cause.code, 'service_unavailable');
            return true;
          });
        } finally {
          globalThis.setTimeout = saved;
        }

        await transport.adapter.getGlobalBehavior();
        assert.equal(calls.at(-1).url.endsWith('/api/v1/behavior'), true);
        assert.equal(calls.at(-1).init.headers.Authorization, undefined, 'a timed-out probe must drop the token');
      });

      await t.test(
        'a stale native 401 does not notify after a newer bootstrap; the current one notifies once',
        async () => {
          const calls = [];
          let notified = 0;
          let behaviorGate;
          let token = SESSION;
          setEnv({
            native: true,
            invoke: async () => ({ endpoint: ENDPOINT, token }),
            fetch: async (url, init) => {
              calls.push({ url, init });
              if (url.endsWith('/capabilities')) return json(200, { ok: true, data: {} });
              if (url.endsWith('/behavior')) {
                const gate = behaviorGate;
                if (gate) {
                  behaviorGate = undefined;
                  return gate.promise;
                }
                return json(200, { ok: true, data: {} });
              }
              return json(200, { ok: true, data: {} });
            },
          });
          const transport = createTransportBootstrap();
          const stop = transport.onUnauthorized(() => {
            notified += 1;
          });
          await transport.ready();
          assert.equal(calls.at(-1).init.headers.Authorization, `Bearer ${SESSION}`);

          const gate = {};
          gate.promise = new Promise((resolve) => {
            gate.resolve = resolve;
          });
          behaviorGate = gate;
          const stale = transport.adapter.getGlobalBehavior();
          token = 'SENTINEL_REPLACED_TOKEN';
          await transport.ready();
          assert.equal(calls.at(-1).init.headers.Authorization, `Bearer ${token}`);
          gate.resolve(json(401, { ok: false, error: { code: 'unauthenticated', message: 'stale session' } }));
          await assert.rejects(stale, (cause) => cause.code === 'unauthenticated');

          assert.equal(notified, 0, 'a stale 401 must not notify after a newer bootstrap');
          await transport.adapter.getGlobalBehavior();
          assert.equal(calls.at(-1).init.headers.Authorization, `Bearer ${token}`);

          behaviorGate = {
            promise: Promise.resolve(json(401, { ok: false, error: { code: 'unauthenticated', message: 'expired' } })),
          };
          await assert.rejects(transport.adapter.getGlobalBehavior(), (cause) => cause.code === 'unauthenticated');
          assert.equal(notified, 1, 'the current 401 must notify exactly once');

          await transport.adapter.getGlobalBehavior();
          assert.equal(notified, 1, 'a tokenless 401 after the session clear must not notify again');
          stop();
        },
      );

      await t.test('tokenless capabilities 401 never notifies; unauthenticated mutations stay unknown', async () => {
        let notified = 0;
        const calls = [];
        setEnv({
          fetch: async (url, init) => {
            calls.push({ url, init });
            return json(401, { ok: false, error: { code: 'unauthenticated', message: 'no session' } });
          },
        });
        const transport = createTransportBootstrap();
        const stop = transport.onUnauthorized(() => {
          notified += 1;
        });

        // No token yet: the first capabilities 401 must not fire duplicate UI callbacks.
        await assert.rejects(transport.ready(), (cause) => cause.code === 'unauthenticated');
        assert.equal(notified, 0, 'tokenless capabilities 401 must not notify');

        // A mutation without a session keeps its unknown outcome and still never notifies.
        await assert.rejects(transport.adapter.switchGroup('g'), (cause) => {
          assert.equal(cause.code, 'unauthenticated');
          assert.deepEqual(cause.outcome, { disposition: 'unknown' });
          return true;
        });
        assert.equal(notified, 0, 'tokenless mutation 401 must not notify');
        stop();
      });
    } finally {
      restore();
    }
  });
});
