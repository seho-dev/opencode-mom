<script lang="ts">
import { onMount, type Snippet } from 'svelte';
import { page } from '$app/state';
import { Button } from '$src/components/button/index.js';
import { type ConfigStore, createConfigStore } from '$src/config/store.svelte.js';
import { type BrowserCapabilities, createTransportBootstrap } from '$src/config/transport.js';
import { setI18n } from '$src/i18n/context.js';
import { createI18n } from '$src/i18n/i18n.svelte.js';
import ReadyConsole from './ReadyConsole.svelte';

let { children }: { children: Snippet } = $props();
const bootstrap = createTransportBootstrap();
const isNative = bootstrap.mode === 'native';
const i18n = createI18n(() => (navigator.language.startsWith('zh') ? 'zh' : 'en'));
setI18n(i18n);
let capabilities = $state<BrowserCapabilities | null>(null);
let store = $state.raw<ConfigStore | null>(null);
let browserProbeFailed = $state(false);
let connecting = false;
let disposed = false;

const NATIVE_RETRY_DELAYS = [1000, 2000, 4000, 8000] as const;
let retryTimer: ReturnType<typeof setTimeout> | undefined;
let retryAttempt = 0;

function scheduleNativeRetry() {
  if (disposed || retryTimer !== undefined) return;
  const delay = NATIVE_RETRY_DELAYS[Math.min(retryAttempt, NATIVE_RETRY_DELAYS.length - 1)];
  retryAttempt += 1;
  retryTimer = setTimeout(() => {
    retryTimer = undefined;
    void connect();
  }, delay);
}

function showConsole(result: BrowserCapabilities) {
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

async function connect() {
  if (disposed || connecting) return;
  connecting = true;
  browserProbeFailed = false;
  try {
    const result = await bootstrap.ready();
    if (disposed) return;
    retryAttempt = 0;
    showConsole(result);
  } catch {
    if (disposed) return;
    if (isNative) scheduleNativeRetry();
    else browserProbeFailed = true;
  } finally {
    connecting = false;
  }
}

onMount(() => {
  const stop = isNative ? bootstrap.onUnauthorized(scheduleNativeRetry) : undefined;
  void connect();
  return () => {
    disposed = true;
    clearTimeout(retryTimer);
    stop?.();
  };
});
</script>

{#if capabilities && store}
  <ReadyConsole {store} {capabilities} {isNative}>{@render children()}</ReadyConsole>
{:else if browserProbeFailed}
  <main class="mx-auto flex min-h-screen max-w-md items-center px-4 py-8">
    <div class="panel min-w-0 w-full rounded-[var(--radius)] p-5">
      <p class="state-banner error" role="alert">{i18n.t('dashboard.configFailed')}</p>
      <Button class="mt-3" variant="outline" size="sm" onclick={connect}>{i18n.t('configuration.retry')}</Button>
    </div>
  </main>
{:else}
  <div class="flex min-h-screen items-center justify-center text-sm text-[var(--text-muted)]" role="status">
    {i18n.t('common.loading')}
  </div>
{/if}
