import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import GroupForm from '../GroupForm.svelte';

vi.mock('$app/navigation', () => ({ goto: vi.fn().mockResolvedValue(undefined) }));

const config = (saveGroup: ReturnType<typeof vi.fn>) =>
  ({
    preferences: { locale: 'en' },
    providers: [{ name: 'example', models: {} }],
    agents: [],
    saving: false,
    formResetVersion: 0,
    catalogLoading: false,
    catalogModels: () => [],
    models: () => [],
    saveGroup,
  }) as unknown as ConfigStore;

test.each(['applied', 'partial', 'unknown', undefined] as const)(
  'save outcome %s keeps the form and blocks replay',
  async (disposition) => {
    const saveGroup = vi.fn().mockRejectedValue({ outcome: disposition ? { disposition } : undefined });

    render(GroupForm, {}, { wrapper: Harness, wrapperProps: { config: config(saveGroup) } });
    await fireEvent.input(screen.getByRole('textbox', { name: 'Group name' }), { target: { value: 'Outcome group' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save group' }));

    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('writes are blocked'));
    const banner = screen.getByRole('alert').textContent ?? '';
    expect(banner).not.toContain('Do not submit it again');
    expect(banner).not.toContain('target configuration files');
    expect((screen.getByRole('button', { name: 'Save group' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('textbox', { name: 'Group name' }) as HTMLInputElement).value).toBe('Outcome group');
    await fireEvent.input(screen.getByRole('textbox', { name: 'Group name' }), { target: { value: 'Edited draft' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save group' }));
    expect(saveGroup).toHaveBeenCalledOnce();
  },
);

test.each(['not_applied', 'pre_dispatch'] as const)('save outcome %s remains retryable', async (disposition) => {
  const saveGroup = vi.fn().mockRejectedValueOnce({ outcome: { disposition } }).mockResolvedValueOnce(undefined);

  render(GroupForm, {}, { wrapper: Harness, wrapperProps: { config: config(saveGroup) } });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Group name' }), { target: { value: 'Retry group' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save group' }));
  await waitFor(() => expect(saveGroup).toHaveBeenCalledOnce());
  expect((screen.getByRole('button', { name: 'Save group' }) as HTMLButtonElement).disabled).toBe(false);
  await fireEvent.click(screen.getByRole('button', { name: 'Save group' }));
  await waitFor(() => expect(saveGroup).toHaveBeenCalledTimes(2));
});

