<script lang="ts">
import { Button } from '$src/components/button/index.js';
import * as Dialog from '$src/components/dialog/index.js';
import { getI18n } from '$src/i18n/context.js';
import type { GroupType } from '$src/utils/constants.js';
import { GROUP_TYPE_LABELS } from '$src/utils/constants.js';

const i18n = getI18n();

let { pending, onResolve }: { pending: GroupType | null; onResolve: (choice: 'confirm' | 'cancel') => void } = $props();
</script>

<Dialog.Root
  open={pending !== null}
  onOpenChange={(open) => {
    if (!open) onResolve('cancel');
  }}
>
  <Dialog.Content class="max-h-[calc(100vh-64px)] max-w-[560px] overflow-y-auto">
    <Dialog.Header>
      <Dialog.Title>{i18n.t('groupForm.switchTitle')}</Dialog.Title>
      <Dialog.Description
        >{i18n.t('groupForm.switchDescription', {
          type: pending ? i18n.t(GROUP_TYPE_LABELS[pending]) : '',
        })}</Dialog.Description
      >
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="outline" onclick={() => onResolve('cancel')}>{i18n.t('common.cancel')}</Button
      ><Button onclick={() => onResolve('confirm')}>{i18n.t('common.confirm')}</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
