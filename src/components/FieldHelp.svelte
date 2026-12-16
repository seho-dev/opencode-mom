<script lang="ts">
import { HelpCircle } from '@lucide/svelte';
// Help icon beside a field/section label; hover, keyboard focus, and touch (tap) open a tooltip.
import { Tooltip } from 'bits-ui';
import { getI18n } from '$src/i18n/context.js';

let { label, tip }: { label: string; tip: string } = $props();
const i18n = getI18n();
</script>

<Tooltip.Provider>
  <Tooltip.Root>
    <Tooltip.Trigger class="field-help-trigger" aria-label={i18n.t('common.helpAbout', { label })}>
      <HelpCircle size={13} aria-hidden="true" />
    </Tooltip.Trigger>
    <Tooltip.Portal>
      <Tooltip.Content side="top" class="field-help-content">
        <span class="field-help-title">{label}</span>
        <span class="field-help-text">{tip}</span>
      </Tooltip.Content>
    </Tooltip.Portal>
  </Tooltip.Root>
</Tooltip.Provider>
