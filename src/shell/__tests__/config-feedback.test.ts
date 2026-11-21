import { render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { SvelteMap } from 'svelte/reactivity';
import { expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import { en } from '$src/i18n/dictionaries/en.js';
import Harness from '$src/test-utils/harness.svelte';
import ConfigFeedback from '../ConfigFeedback.svelte';
import type { ToastOptions } from '../toast.svelte.js';

const { toast } = vi.hoisted(() => ({ toast: vi.fn() }));

vi.mock('../toast.svelte.js', () => ({ toast }));

test('offers the correct recovery action for conflict, busy, and blocked references', async () => {
  toast.mockClear();

  const state = new SvelteMap<string, { code: string; message: string } | null>([['error', null]]);
  const reloadKeepingDraft = vi.fn();
  const continueEditing = vi.fn();
  const discardDraftAndRefresh = vi.fn();
  const config = {
    preferences: { theme: 'dark', locale: 'en' },
    get error() {
      return state.get('error');
    },
    reloadKeepingDraft,
    continueEditing,
    discardDraftAndRefresh,
  } as unknown as ConfigStore;

  render(ConfigFeedback, {}, { wrapper: Harness, wrapperProps: { config } });

  state.set('error', { code: 'conflict', message: 'Outdated draft' });
  await tick();

  const conflict = toast.mock.lastCall?.[0] as ToastOptions;

  expect(conflict).toMatchObject({
    variant: 'error',
    title: 'Outdated draft',
    actions: [
      { label: 'Keep draft and reload' },
      { label: 'Review and merge manually' },
      { label: 'Discard draft and refresh' },
    ],
  });
  conflict.actions?.[0]?.onclick();
  conflict.actions?.[1]?.onclick();
  conflict.actions?.[2]?.onclick();
  expect(reloadKeepingDraft).toHaveBeenCalledOnce();
  expect(continueEditing).toHaveBeenCalledOnce();
  expect(discardDraftAndRefresh).toHaveBeenCalledOnce();

  state.set('error', { code: 'busy', message: 'Try later' });
  await tick();

  const busy = toast.mock.lastCall?.[0] as ToastOptions;

  expect(busy).toMatchObject({ variant: 'error', action: { label: 'Continue editing' } });
  expect(busy.actions).toBeUndefined();
  busy.action?.onclick();

  state.set('error', { code: 'references_blocked', message: 'Still in use' });
  await tick();

  const blocked = toast.mock.lastCall?.[0] as ToastOptions;

  expect(blocked).toMatchObject({ variant: 'error', action: { label: 'Back to draft' } });
  blocked.action?.onclick();
  expect(continueEditing).toHaveBeenCalledTimes(3);
  expect(toast).toHaveBeenCalledTimes(3);
});

type Disposition = 'not_dispatched' | 'not_applied' | 'applied' | 'partial' | 'unknown';
type FeedbackError = { code: string; message: string; outcome?: { disposition: Disposition } };

function mountFeedback(operation?: string, preferencesUncertain = false) {
  toast.mockClear();
  const state = new SvelteMap<string, FeedbackError | null>([['error', null]]);
  const notices = new SvelteMap<string, string | null>([['notice', null]]);
  const refresh = vi.fn();
  const refreshPreferences = vi.fn().mockResolvedValue(undefined);
  const continueEditing = vi.fn();
  const clearNotice = vi.fn(() => notices.set('notice', null));
  const config = {
    preferences: { theme: 'dark', locale: 'en' },
    get error() {
      return state.get('error');
    },
    get draftRecovery() {
      return operation ? { operation, payload: null, error: state.get('error'), conflict: false } : null;
    },
    get notice() {
      return notices.get('notice');
    },
    clearNotice,
    get preferencesUncertain() {
      return preferencesUncertain;
    },
    get preferencesBlocked() {
      return preferencesUncertain;
    },
    refresh,
    refreshPreferences,
    continueEditing,
    reloadKeepingDraft: vi.fn(),
    discardDraftAndRefresh: vi.fn(),
  } as unknown as ConfigStore;

  render(ConfigFeedback, {}, { wrapper: Harness, wrapperProps: { config } });
  return { state, notices, clearNotice, refresh, refreshPreferences, continueEditing };
}

const uncertainCases = [
  ['unknown', 'feedback.mutationUnknown'],
  ['partial', 'feedback.mutationPartial'],
  ['applied', 'feedback.mutationApplied'],
] as const;

for (const [disposition, key] of uncertainCases) {
  test(`generic ${disposition} outcome states the result and offers no ordinary retry`, async () => {
    const { state, continueEditing } = mountFeedback();

    state.set('error', {
      code: 'configuration_failed',
      message: 'Outcome message',
      outcome: { disposition },
    });
    await tick();

    const options = toast.mock.lastCall?.[0] as ToastOptions;
    expect(options).toMatchObject({ variant: 'error', title: en['feedback.mutationOutcomeTitle'] });
    expect(options.description).toBe(en[key]);
    expect(options.actions).toEqual([]);
    expect(options.action).toBeUndefined();
    expect(continueEditing).not.toHaveBeenCalled();
  });
}

test('group write with an outcome keeps only the refresh action and never retries', async () => {
  const { state, refresh, continueEditing } = mountFeedback('saveGroup');

  state.set('error', {
    code: 'configuration_failed',
    message: 'Group outcome',
    outcome: { disposition: 'partial' },
  });
  await tick();

  const options = toast.mock.lastCall?.[0] as ToastOptions;
  expect(options.description).toBe(en['feedback.mutationPartial']);
  expect(options.actions?.map((entry) => entry.label)).toEqual([en['groups.refreshConfiguration']]);
  options.actions?.[0]?.onclick();
  expect(refresh).toHaveBeenCalledExactlyOnceWith(true);
  expect(continueEditing).not.toHaveBeenCalled();
});

test('group write without a disposition keeps the dedicated legacy warning', async () => {
  const { state, refresh } = mountFeedback('switchGroup');

  state.set('error', { code: 'configuration_failed', message: 'Legacy group error' });
  await tick();

  const options = toast.mock.lastCall?.[0] as ToastOptions;
  expect(options).toMatchObject({ variant: 'error', title: 'Legacy group error' });
  expect(options.description).toContain(en['groups.unknownWarning']);
  expect(options.description).toContain(en['groups.verifyStateHint']);
  expect(options.action?.label).toBe(en['groups.refreshConfiguration']);
  options.action?.onclick();
  expect(refresh).toHaveBeenCalledExactlyOnceWith(true);
});

test('not_dispatched keeps the ordinary manual retry action without retrying automatically', async () => {
  const { state, continueEditing } = mountFeedback();

  state.set('error', {
    code: 'validation_failed',
    message: 'Nothing was sent',
    outcome: { disposition: 'not_dispatched' },
  });
  await tick();

  const options = toast.mock.lastCall?.[0] as ToastOptions;
  expect(options.description).toBe(en['feedback.retryDescription']);
  expect(options.action?.label).toBe(en['feedback.continueEditing']);
  expect(continueEditing).not.toHaveBeenCalled();
  options.action?.onclick();
  expect(continueEditing).toHaveBeenCalledOnce();
});

test('unknown outcome with uncertain preferences offers an explicit read-saved action', async () => {
  const { state, refreshPreferences } = mountFeedback(undefined, true);

  state.set('error', {
    code: 'configuration_failed',
    message: 'Preference outcome',
    outcome: { disposition: 'unknown' },
  });
  await tick();

  const options = toast.mock.lastCall?.[0] as ToastOptions;
  expect(options.description).toBe(en['feedback.mutationUnknown']);
  expect(options.actions?.map((entry) => entry.label)).toContain(en['feedback.refreshPreferences']);
  expect(refreshPreferences).not.toHaveBeenCalled();
  const read = options.actions?.find((entry) => entry.label === en['feedback.refreshPreferences']);
  await read?.onclick();
  expect(refreshPreferences).toHaveBeenCalledOnce();
});

test('a failed preference read shows a fixed error with a retry action until it succeeds', async () => {
  toast.mockClear();
  const refreshPreferences = vi
    .fn()
    .mockRejectedValueOnce(new Error('read failed'))
    .mockRejectedValueOnce(new Error('read failed again'))
    .mockResolvedValue(undefined);
  const state = new SvelteMap<string, FeedbackError | null>([['error', null]]);
  const config = {
    preferences: { theme: 'dark', locale: 'en' },
    get error() {
      return state.get('error');
    },
    get draftRecovery() {
      return null;
    },
    get preferencesUncertain() {
      return true;
    },
    get preferencesBlocked() {
      return true;
    },
    refreshPreferences,
    continueEditing: vi.fn(),
    refresh: vi.fn(),
    reloadKeepingDraft: vi.fn(),
    discardDraftAndRefresh: vi.fn(),
  } as unknown as ConfigStore;

  render(ConfigFeedback, {}, { wrapper: Harness, wrapperProps: { config } });
  state.set('error', { code: 'configuration_failed', message: 'Outcome', outcome: { disposition: 'partial' } });
  await tick();

  const outcome = toast.mock.lastCall?.[0] as ToastOptions;
  const read = outcome.actions?.find((entry) => entry.label === en['feedback.refreshPreferences']);
  expect(read).toBeTruthy();

  await read?.onclick();
  let failed = toast.mock.lastCall?.[0] as ToastOptions;
  expect(failed.description).toBe(en['feedback.preferencesReadFailed']);
  expect(failed.action?.label).toBe(en['feedback.refreshPreferences']);
  expect(refreshPreferences).toHaveBeenCalledTimes(1);

  await failed.action?.onclick();
  failed = toast.mock.lastCall?.[0] as ToastOptions;
  expect(failed.description).toBe(en['feedback.preferencesReadFailed']);
  expect(refreshPreferences).toHaveBeenCalledTimes(2);

  const callsBeforeSuccess = toast.mock.calls.length;
  await failed.action?.onclick();
  expect(refreshPreferences).toHaveBeenCalledTimes(3);
  await tick();
  expect(toast.mock.calls.length).toBe(callsBeforeSuccess);
});

test('deleteGroup outcome keeps the group refresh action and never retries', async () => {
  for (const disposition of ['unknown', 'partial', 'applied'] as Disposition[]) {
    const { state, refresh, continueEditing } = mountFeedback('deleteGroup');
    state.set('error', {
      code: 'configuration_failed',
      message: 'Delete outcome',
      outcome: { disposition },
    });
    await tick();

    const options = toast.mock.lastCall?.[0] as ToastOptions;
    expect(options.title).toBe(en['feedback.mutationOutcomeTitle']);
    expect(options.actions?.map((entry) => entry.label)).toEqual([en['groups.refreshConfiguration']]);
    expect(options.actions?.length).toBe(1);
    options.actions?.[0]?.onclick();
    expect(refresh).toHaveBeenCalledExactlyOnceWith(true);
    expect(continueEditing).not.toHaveBeenCalled();
  }
});

test('deleteGroup without a disposition keeps the dedicated group warning', async () => {
  const { state, refresh } = mountFeedback('deleteGroup');
  state.set('error', { code: 'configuration_failed', message: 'Legacy delete error' });
  await tick();

  const options = toast.mock.lastCall?.[0] as ToastOptions;
  expect(options.title).toBe('Legacy delete error');
  expect(options.description).toContain(en['groups.unknownWarning']);
  expect(options.description).toContain(en['groups.verifyStateHint']);
  expect(options.action?.label).toBe(en['groups.refreshConfiguration']);
  options.action?.onclick();
  expect(refresh).toHaveBeenCalledExactlyOnceWith(true);
});

test('a deleteGroup success notice surfaces the deleted toast once and clears the notice', async () => {
  const { notices, clearNotice } = mountFeedback('deleteGroup');
  toast.mockClear();
  notices.set('notice', 'deleteGroup');
  await tick();

  expect(toast).toHaveBeenCalledExactlyOnceWith({ variant: 'success', description: en['toast.deleted'] });
  expect(clearNotice).toHaveBeenCalledOnce();
});
