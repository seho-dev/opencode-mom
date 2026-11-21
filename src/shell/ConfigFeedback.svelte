<script lang="ts">
import { untrack } from 'svelte';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import type { MessageKey } from '$src/i18n/dictionaries/en.js';
import { toast } from './toast.svelte.js';

const i18n = getI18n();
const config = getConfig();
let refreshingPreferences = false;

async function refreshPreferences() {
  if (refreshingPreferences || !config.preferencesUncertain) return;
  refreshingPreferences = true;
  try {
    await config.refreshPreferences();
  } catch {
    toast({
      variant: 'error',
      description: i18n.t('feedback.preferencesReadFailed'),
      action: { label: i18n.t('feedback.refreshPreferences'), onclick: refreshPreferences },
    });
  } finally {
    refreshingPreferences = false;
  }
}

// Special-case operation strings; any "delete*" operation maps to `toast.deleted`,
// everything else to `toast.saved`.
const noticeKeys: Record<string, MessageKey> = {
  switchGroup: 'toast.groupSwitched',
};

function noticeKey(operation: string): MessageKey {
  return noticeKeys[operation] ?? (operation.startsWith('delete') ? 'toast.deleted' : 'toast.saved');
}

// Watch for command errors and surface them as error toasts, carrying the
// branch-specific recovery action(s). Mounted globally in AppShell.
$effect(() => {
  const err = config.error;

  if (!err) return;

  const base = { variant: 'error', title: err.message } as const;
  const recovery = config.draftRecovery;
  const groupWrite =
    recovery?.operation === 'saveGroup' ||
    recovery?.operation === 'switchGroup' ||
    recovery?.operation === 'deleteGroup';
  const disposition = err.outcome?.disposition;
  const preferencesUncertain = config.preferencesUncertain;

  untrack(() => {
    if (disposition === 'unknown' || disposition === 'partial' || disposition === 'applied') {
      toast({
        variant: 'error',
        title: i18n.t('feedback.mutationOutcomeTitle'),
        description: i18n.t(
          disposition === 'applied'
            ? 'feedback.mutationApplied'
            : disposition === 'partial'
              ? 'feedback.mutationPartial'
              : 'feedback.mutationUnknown',
        ),
        actions: [
          ...(preferencesUncertain
            ? [{ label: i18n.t('feedback.refreshPreferences'), onclick: refreshPreferences }]
            : []),
          ...(groupWrite
            ? [{ label: i18n.t('groups.refreshConfiguration'), onclick: () => config.refresh(true) }]
            : []),
        ],
      });
    } else if (groupWrite && !disposition) {
      toast({
        ...base,
        description: `${i18n.t('groups.unknownWarning')} ${i18n.t('groups.verifyStateHint')}`,
        action: { label: i18n.t('groups.refreshConfiguration'), onclick: () => config.refresh(true) },
      });
    } else if (err.code === 'conflict') {
      toast({
        ...base,
        description: i18n.t('feedback.conflictDescription'),
        actions: [
          { label: i18n.t('feedback.keepDraftReload'), onclick: () => config.reloadKeepingDraft() },
          { label: i18n.t('feedback.reviewMerge'), onclick: () => config.continueEditing() },
          { label: i18n.t('feedback.discardRefresh'), onclick: () => config.discardDraftAndRefresh() },
        ],
      });
    } else if (err.code === 'busy') {
      toast({
        ...base,
        description: i18n.t('feedback.busyDescription'),
        action: { label: i18n.t('feedback.continueEditing'), onclick: () => config.continueEditing() },
      });
    } else if (err.code === 'references_blocked') {
      toast({
        ...base,
        description: i18n.t('feedback.referencesDescription'),
        action: { label: i18n.t('feedback.backToDraft'), onclick: () => config.continueEditing() },
      });
    } else {
      toast({
        ...base,
        description: config.draftRecovery
          ? i18n.t('feedback.preservedDescription')
          : i18n.t('feedback.retryDescription'),
        action: { label: i18n.t('feedback.continueEditing'), onclick: () => config.continueEditing() },
      });
    }
  });
});

// Watch for success notices and surface them as success toasts.
$effect(() => {
  const notice = config.notice;

  if (!notice) return;

  untrack(() => {
    toast({ variant: 'success', description: i18n.t(noticeKey(notice)) });
    config.clearNotice();
  });
});
</script>
