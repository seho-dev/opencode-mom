<script lang="ts">
let {
  capabilities,
  store,
}: {
  capabilities?: Record<string, boolean>;
  store?: { id?: number };
} = $props();
</script>

<div
  data-testid="ready-console"
  data-has-adapter={Boolean(store)}
  data-capabilities={capabilities ? JSON.stringify(capabilities) : 'missing'}
  data-store-id={store?.id ?? 'missing'}
>
  ready console
</div>
