import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import PairingPanel from '../PairingPanel.svelte';

const config = { preferences: { locale: 'en', theme: 'dark' } } as unknown as ConfigStore;

function mount(error: boolean, onRetry = vi.fn().mockResolvedValue(undefined)) {
  return render(
    PairingPanel,
    { error, onPair: vi.fn().mockResolvedValue(undefined), onRetry },
    { wrapper: Harness, wrapperProps: { config } },
  );
}

test('a gate error renders fixed, secret-free copy with an explicit retry action', async () => {
  const onRetry = vi.fn().mockResolvedValue(undefined);
  mount(true, onRetry);

  const alert = screen.getByRole('alert');
  expect(alert.textContent).toBe('Pairing is unavailable or the code was rejected.');
  expect(alert.textContent).not.toContain('unauthenticated');

  await fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
  expect(onRetry).toHaveBeenCalledOnce();
});

test('the pairing form guards a pending submission and restores the code after failure', async () => {
  let fail!: () => void;
  const onPair = vi.fn(
    () =>
      new Promise<void>((_resolve, reject) => {
        fail = () => reject(new Error('secret token from wire'));
      }),
  );
  render(PairingPanel, { onPair, onRetry: vi.fn() }, { wrapper: Harness, wrapperProps: { config } });

  const input = screen.getByRole('textbox', { name: 'Pairing code' }) as HTMLInputElement;
  const submit = screen.getByRole('button', { name: 'Pair browser' }) as HTMLButtonElement;
  await fireEvent.input(input, { target: { value: '  CODE  ' } });
  expect(submit.disabled).toBe(false);

  await fireEvent.click(submit);
  expect(onPair).toHaveBeenCalledExactlyOnceWith('CODE');
  expect(input.disabled).toBe(true);
  expect(submit.disabled).toBe(true);
  expect(screen.getByRole('button', { name: 'Pairing…' })).toBe(submit);

  fail();
  await waitFor(() => expect(input.disabled).toBe(false));
  expect(submit.disabled).toBe(false);
  expect(screen.getByRole('alert').textContent).toBe('Pairing is unavailable or the code was rejected.');
  expect(document.body.textContent).not.toContain('secret token from wire');

  await fireEvent.input(input, { target: { value: 'AGAIN' } });
  expect(submit.disabled).toBe(false);
});

test('without an error the panel shows no error banner or retry action', () => {
  mount(false);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull();
});
