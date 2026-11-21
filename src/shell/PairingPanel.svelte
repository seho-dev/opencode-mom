<script lang="ts">
import { Button } from '$src/components/button/index.js';
import { Input } from '$src/components/input/index.js';
import { getI18n } from '$src/i18n/context.js';

let {
  error = false,
  sessionExpired = false,
  onPair,
  onRetry,
}: {
  error?: boolean;
  sessionExpired?: boolean;
  onPair: (code: string) => Promise<void>;
  onRetry: () => Promise<void>;
} = $props();
const i18n = getI18n();
let code = $state('');
let pending = $state(false);
let pairError = $state(false);

async function submit() {
  if (pending || !code.trim()) return;
  pending = true;
  pairError = false;
  try {
    await onPair(code.trim());
  } catch {
    pairError = true;
  } finally {
    pending = false;
  }
}
</script>

<main class="mx-auto flex min-h-screen max-w-md items-center px-4 py-8">
  <section class="panel min-w-0 w-full rounded-[var(--radius)] p-5" aria-labelledby="pairing-title">
    <h1 id="pairing-title" class="mt-0 text-lg font-semibold">{i18n.t('transport.pairingTitle')}</h1>
    <p class="field-hint mt-2">{i18n.t('transport.pairingDescription')}</p>
    <p class="state-banner warning mt-4 text-xs leading-5">{i18n.t('transport.pairingLimits')}</p>
    {#if sessionExpired}
      <p class="state-banner error mt-4" role="alert">{i18n.t('transport.sessionExpired')}</p>
    {/if}
    {#if error || pairError}
      <p class="state-banner error mt-4" role="alert">{i18n.t('transport.pairingFailed')}</p>
      <Button class="mt-3" variant="outline" size="sm" onclick={onRetry}>{i18n.t('configuration.retry')}</Button>
    {/if}
    <form class="mt-5 flex min-w-0 flex-wrap gap-2" onsubmit={(event) => { event.preventDefault(); void submit(); }}>
      <Input
        class="min-w-0 basis-40 grow"
        bind:value={code}
        aria-label={i18n.t('transport.pairingCode')}
        autocomplete="one-time-code"
        disabled={pending}
      />
      <Button type="submit" disabled={pending || !code.trim()}
        >{i18n.t(pending ? 'transport.pairingWorking' : 'transport.pair')}</Button
      >
    </form>
  </section>
</main>
