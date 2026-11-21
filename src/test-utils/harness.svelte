<script lang="ts">
import type { Snippet } from 'svelte';
import { setCapabilities, setConfig, setHostMode } from '$src/config/context.js';
import type { ConfigStore } from '$src/config/store.svelte.js';
import type { BrowserCapabilities } from '$src/config/transport.js';
import { setI18n } from '$src/i18n/context.js';
import { createI18n } from '$src/i18n/i18n.svelte.js';

let {
  config,
  capabilities,
  isNative,
  children,
}: { config: ConfigStore; capabilities?: BrowserCapabilities; isNative?: boolean; children: Snippet } = $props();

// svelte-ignore state_referenced_locally
setConfig(config);
setI18n(createI18n(() => config.preferences.locale));
// Only install the capability context when supplied: absence must fail closed
// through getCapabilities()'s empty fallback.
// svelte-ignore state_referenced_locally
if (capabilities) setCapabilities(() => capabilities);
// Only install host mode context when supplied; absence falls back to browser defaults.
// svelte-ignore state_referenced_locally
if (isNative !== undefined) setHostMode(isNative);
</script>

{@render children()}
