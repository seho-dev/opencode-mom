<script lang="ts">
import { onMount, type Snippet } from 'svelte';
import { page } from '$app/state';
import { Button } from '$src/components/button/index.js';
import { type ConfigStore, createConfigStore } from '$src/config/store.svelte.js';
import { type BrowserCapabilities, createTransportBootstrap } from '$src/config/transport.js';
import { setI18n } from '$src/i18n/context.js';
import { createI18n } from '$src/i18n/i18n.svelte.js';
import PairingPanel from './PairingPanel.svelte';
import ReadyConsole from './ReadyConsole.svelte';

let { children }: { children: Snippet } = $props();
const bootstrap = createTransportBootstrap();
const i18n = createI18n(() => (navigator.language.startsWith('zh') ? 'zh' : 'en'));
setI18n(i18n);
let capabilities = $state<BrowserCapabilities | null>(null);
let store = $state.raw<ConfigStore | null>(null);
let loading = $state(true);
let error = $state(false);
let sessionExpired = $state(false);
let disposed = false;
let request = 0;
let logoutError = $state(false);
let loggingOut = false;

function authenticated(result: BrowserCapabilities) {
  if (store) {
    void store.reloadKeepingDraft().catch(() => {});
  } else {
    store = createConfigStore(
      bootstrap.adapter,
      page.url.pathname !== '/tray' && page.url.pathname !== '/island',
      page.url.pathname !== '/island',
    );
  }
  capabilities = result;
}

function unauthenticated(cause: unknown) {
  return cause !== null && typeof cause === 'object' && 'code' in cause && cause.code === 'unauthenticated';
}

async function logout() {
  if (loading || loggingOut) return;
  const seq = ++request;
  loggingOut = true;
  logoutError = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    await Promise.race([
      bootstrap.logout(),
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error('logout_unconfirmed')), 15_000);
      }),
    ]);
    if (!disposed && seq === request) {
      capabilities = null;
    }
  } catch (cause) {
    if (!disposed && seq === request) {
      if (unauthenticated(cause)) {
        capabilities = null;
      } else {
        logoutError = true;
      }
    }
  } finally {
    clearTimeout(timer);
    loggingOut = false;
  }
}

async function ready() {
  const seq = ++request;
  loading = true;
  error = false;
  sessionExpired = false;
  try {
    const result = await bootstrap.ready();
    if (!disposed && seq === request) authenticated(result);
  } catch (cause) {
    if (!disposed && seq === request) {
      capabilities = null;
      error = !unauthenticated(cause);
    }
  } finally {
    if (!disposed && seq === request) loading = false;
  }
}

async function pair(code: string) {
  const seq = ++request;
  const result = await bootstrap.pair(code);
  if (!disposed && seq === request) authenticated(result);
}

onMount(() => {
  const stop = bootstrap.onUnauthorized(() => {
    request += 1;
    capabilities = null;
    loading = false;
    error = false;
    logoutError = false;
    // A 401 mid-session means the existing session expired, not an initial auth failure.
    // Show the session-expired banner only in browser mode where the user was already active.
    sessionExpired = bootstrap.mode === 'browser';
  });
  void ready();
  return () => {
    disposed = true;
    request += 1;
    stop();
  };
});
</script>

{#if loading}
  <div class="flex min-h-screen items-center justify-center text-sm text-[var(--text-muted)]" role="status">
    {i18n.t('common.loading')}
  </div>
{:else if capabilities && store}
  <ReadyConsole
    {store}
    {capabilities}
    {logoutError}
    isNative={bootstrap.mode === 'native'}
    onLogout={bootstrap.mode === 'browser' ? logout : undefined}
    >{@render children()}</ReadyConsole
  >
{:else if bootstrap.mode === 'native'}
  <main class="mx-auto flex min-h-screen max-w-md items-center px-4 py-4">
    <section class="panel min-w-0 w-full rounded-[var(--radius)] p-5" aria-labelledby="native-connection-error">
      <div class="state-banner error" role="alert">
        <h1 id="native-connection-error" class="m-0 font-semibold">{i18n.t('transport.nativeConnectionFailed')}</h1>
      </div>
      <Button class="mt-3" variant="outline" size="sm" onclick={ready}>{i18n.t('configuration.retry')}</Button>
    </section>
  </main>
{:else}
  <PairingPanel {error} {sessionExpired} onPair={pair} onRetry={ready} />
{/if}
