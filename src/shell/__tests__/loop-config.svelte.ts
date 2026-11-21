export type LoopConfig = {
  preferences: { theme: 'dark' | 'light'; locale: 'en' | 'zh' };
  error: { code: string; message: string } | null;
  draftRecovery: undefined;
  notice: undefined;
  clearNotice: () => void;
  refresh: () => void;
  reloadKeepingDraft: () => void;
  continueEditing: () => void;
  discardDraftAndRefresh: () => void;
};

export function createLoopConfig(): LoopConfig {
  const config = $state<LoopConfig>({
    preferences: { theme: 'dark', locale: 'en' },
    error: null,
    draftRecovery: undefined,
    notice: undefined,
    clearNotice() {},
    refresh() {},
    reloadKeepingDraft() {},
    continueEditing() {},
    discardDraftAndRefresh() {},
  });
  return config;
}
