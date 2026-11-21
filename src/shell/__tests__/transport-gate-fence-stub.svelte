<script module lang="ts">
import type { ConfigStore } from '$src/config/store.svelte.js';

// Test-only capture so the spec can assert store reuse across a 401 unmount/re-pair.
export const captured: { current: ConfigStore | null } = { current: null };
</script>

<script lang="ts">
import type { Group } from '$src/types/groups.js';
import { GROUP_TYPE_NATIVE, GROUP_TYPE_OMO, GROUP_TYPE_SLIM, type GroupType } from '$src/utils/constants.js';

let { store }: { store: ConfigStore } = $props();
// svelte-ignore state_referenced_locally
captured.current = store;

let writeResult = $state('idle');
let refreshResult = $state('idle');

async function attemptWrite(plugin: GroupType) {
  writeResult = 'pending';
  try {
    await store.setDefaultPlugin(plugin);
    writeResult = 'dispatched';
  } catch (cause) {
    const error = cause as { code?: string; outcome?: { disposition?: string } };
    writeResult = `${error.code ?? 'error'}:${error.outcome?.disposition ?? 'none'}`;
  }
}

async function refresh() {
  refreshResult = 'pending';
  try {
    await store.refreshPreferences();
    refreshResult = 'done';
  } catch {
    refreshResult = 'failed';
  }
}

async function seedDraft() {
  const draft: Group = {
    id: 'g1',
    name: 'Draft',
    description: '',
    type: GROUP_TYPE_NATIVE,
    openCodeAgentOverrides: [],
    slimAgentOverrides: null,
    omoAgentOverrides: null,
    omoCategoryMappings: null,
    isEnabled: true,
    updatedAt: '2026-01-01T00:00:00Z',
  };
  try {
    await store.saveGroup(draft);
  } catch {
    // A rejected tracked write stores its recovery draft.
  }
}
</script>

<div
  data-testid="ready-console"
  data-blocked={String(store.preferencesBlocked)}
  data-uncertain={String(store.preferencesUncertain)}
  data-error-disposition={store.error?.outcome?.disposition ?? 'none'}
  data-groups-count={store.groups.length}
  data-draft={store.draftRecovery?.operation ?? ''}
  data-pref-plugin={store.preferences.defaultPlugin ?? ''}
>
  <button type="button" data-testid="save-theme" onclick={() => void store.setTheme('light')}>save theme</button>
  <button type="button" data-testid="write-slim" onclick={() => void attemptWrite(GROUP_TYPE_SLIM)}>write slim</button>
  <button type="button" data-testid="write-omo" onclick={() => void attemptWrite(GROUP_TYPE_OMO)}>write omo</button>
  <button type="button" data-testid="refresh-prefs" onclick={() => void refresh()}>refresh</button>
  <button type="button" data-testid="seed-draft" onclick={() => void seedDraft()}>seed draft</button>
</div>
<output data-testid="write-result">{writeResult}</output>
<output data-testid="refresh-result">{refreshResult}</output>
