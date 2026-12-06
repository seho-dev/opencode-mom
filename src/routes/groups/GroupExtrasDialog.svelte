<script lang="ts">
import { Button } from '$src/components/button/index.js';
import * as Dialog from '$src/components/dialog/index.js';
import { Textarea } from '$src/components/textarea/index.js';
import { getI18n } from '$src/i18n/context.js';

const i18n = getI18n();

let {
  open,
  agentName,
  text = $bindable(),
  error = $bindable(''),
  onApply,
  onDiscard,
}: {
  open: boolean;
  agentName: string;
  text: string;
  error: string;
  onApply: () => void;
  onDiscard: () => void;
} = $props();
</script>

<Dialog.Root
  {open}
  onOpenChange={(isOpen) => {
    if (!isOpen) onDiscard();
  }}
>
  <Dialog.Content class="max-w-[480px]">
    <Dialog.Header>
      <Dialog.Title>{i18n.t('groupForm.agentExtrasTitle', { name: agentName || '?' })}</Dialog.Title>
      <Dialog.Description>{i18n.t('groupForm.agentExtrasHint')}</Dialog.Description>
    </Dialog.Header>
    <div class="flex flex-col gap-2 px-1 py-2">
      {#if error}
        <p class="field-error" role="alert">{error}</p>
      {/if}
      <Textarea
        class="min-h-40 resize-y font-[var(--font-mono)] text-xs leading-6"
        bind:value={text}
        oninput={() => (error = '')}
        autocomplete="off"
        spellcheck={false}
      />
    </div>
    <Dialog.Footer>
      <Button type="button" variant="ghost" onclick={onDiscard}>{i18n.t('common.close')}</Button>
      <Button type="button" onclick={onApply}>{i18n.t('groupForm.agentExtrasApply')}</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
