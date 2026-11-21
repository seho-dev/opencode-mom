<script lang="ts">
let {
  capabilities,
  store,
  onLogout,
  logoutError = false,
}: {
  capabilities?: Record<string, boolean>;
  store?: { id?: number };
  onLogout?: () => Promise<void>;
  logoutError?: boolean;
} = $props();
</script>

<div
  data-testid="ready-console"
  data-has-adapter={Boolean(store)}
  data-capabilities={capabilities ? JSON.stringify(capabilities) : 'missing'}
  data-store-id={store?.id ?? 'missing'}
  data-logout-error={String(logoutError)}
>
  {#if onLogout}
    <button type="button" data-testid="browser-logout" onclick={() => void onLogout?.()}>logout</button>
  {/if}
</div>
