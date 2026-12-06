import { fireEvent, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { expect, test, vi } from 'vitest';
import type { IslandMessage, IslandState } from '$src/types/island.js';
import { createHarness, required, state } from './harness.svelte.js';

const native = vi.hoisted(() => ({
  isTauri: vi.fn(() => true),
  listen: vi.fn(),
  handlers: new Map<string, () => void>(),
  unlisten: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ isTauri: native.isTauri }));
vi.mock('@tauri-apps/api/event', () => ({ listen: native.listen }));

const { mount, peek, expand, backend, changeBackend } = createHarness(native);

test('connected-to-connected generation change clears same-ID drafts, selected session and QuestionForm without view or focus changes', async () => {
  const view = mount({}, backend(4, 'Backend A'));

  await expand();

  const composer = screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;

  await fireEvent.input(composer, { target: { value: 'Only for A' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Submit answers' }));
  await screen.findByText('Answer all required questions.');
  await fireEvent.click(screen.getByRole('radio', { name: 'Custom answer' }));
  await fireEvent.input(screen.getByRole('textbox', { name: 'Custom answer for Note' }), {
    target: { value: 'A answer' },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'More approval options' }));

  const oldAlways = screen.getByRole('button', { name: 'Always for this project' });
  const oldSubmit = screen.getByRole('button', { name: 'Submit answers' });
  const calls = view.config.setIslandView.mock.calls.length;
  const active = document.activeElement;

  view.config.islandMessages.mockResolvedValue([
    { id: 'msg_b', role: 'assistant', text: 'Backend B public', time: 1, truncated: false },
  ]);
  await changeBackend(view, backend(5, 'Backend B'));
  await screen.findByText('Backend B public');
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('expanded');
  expect(view.config.setIslandView).toHaveBeenCalledTimes(calls);
  expect(document.activeElement).toBe(active);
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
  expect(composer.value).toBe('');
  expect((screen.getByRole('textbox', { name: 'Custom answer for Note' }) as HTMLInputElement).value).toBe('');
  expect(screen.queryByText('Answer all required questions.')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Always for this project' })).toBeNull();
  expect(screen.queryByText('<b>ses_same</b> Public text')).toBeNull();
  await fireEvent.submit(composer.closest('form') as HTMLFormElement);
  await fireEvent.click(oldAlways);
  await fireEvent.click(oldSubmit);
  expect(view.config.islandSend).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  expect(view.config.islandReplyQuestion).not.toHaveBeenCalled();
  // An older cache result cannot roll back the accepted epoch or its new draft.
  await fireEvent.input(composer, { target: { value: 'Only for B' } });
  await changeBackend(view, backend(4, 'Stale A'));
  expect(screen.queryByText('Stale A')).toBeNull();
  expect(composer.value).toBe('Only for B');
  expect(screen.getByRole('button', { name: /Backend B/ }).getAttribute('aria-current')).toBe('true');

  const disconnected = {
    ...backend(6, 'Backend C'),
    connection: 'connecting' as const,
    sessions: [],
    permissions: [],
    questions: [],
  };

  await changeBackend(view, disconnected);
  expect(screen.queryByRole('textbox', { name: 'Message' })).toBeNull();
  expect(screen.queryByText('Backend B public')).toBeNull();
  await changeBackend(view, backend(6, 'Backend C'));
  expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('');
});
test.each(['resolve', 'reject'] as const)(
  'new generation is read while old same-ID messages are pending; late %s cannot repaint or hide current loading',
  async (completion) => {
    const oldMessages = Promise.withResolvers<IslandMessage[]>();
    const newMessages = Promise.withResolvers<IslandMessage[]>();
    const view = mount({}, backend(1, 'Backend A'));

    await expand();
    await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), { target: { value: 'Private A draft' } });
    view.config.islandMessages.mockReturnValueOnce(oldMessages.promise).mockReturnValueOnce(newMessages.promise);
    await changeBackend(view, backend(1, 'Backend A'));
    await waitFor(() => expect(view.config.islandMessages).toHaveBeenCalledTimes(2));
    expect(view.config.islandMessages).toHaveBeenLastCalledWith('ses_same', 1);
    await changeBackend(view, backend(2, 'Backend B'));
    expect(view.config.islandMessages).toHaveBeenCalledTimes(3);
    expect(view.config.islandMessages).toHaveBeenLastCalledWith('ses_same', 2);
    expect(screen.queryByText('<b>ses_same</b> Public text')).toBeNull();
    expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('');

    if (completion === 'resolve')
      oldMessages.resolve([{ id: 'msg_same', role: 'assistant', text: 'Late A private', time: 1, truncated: false }]);
    else oldMessages.reject(new Error('Late A message failure'));

    await tick();
    expect(screen.queryByText('Late A private')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('region', { name: 'Recent messages and pending requests' }).getAttribute('aria-busy')).toBe(
      'true',
    );
    newMessages.resolve([{ id: 'msg_same', role: 'assistant', text: 'Current B public', time: 1, truncated: false }]);
    await screen.findByText('Current B public');
    expect(screen.getByRole('region', { name: 'Recent messages and pending requests' }).getAttribute('aria-busy')).toBe(
      'false',
    );
    expect(view.config.islandSend).not.toHaveBeenCalled();
  },
);
test.each(['resolve', 'reject'] as const)(
  'late old send %s cannot clear the new same-ID draft, restore uncertainty or unlock a pending new send',
  async (completion) => {
    const oldSend = Promise.withResolvers<void>();
    const newSend = Promise.withResolvers<void>();
    const islandSend = vi.fn().mockReturnValueOnce(oldSend.promise).mockReturnValueOnce(newSend.promise);
    const view = mount({ islandSend }, backend(1, 'Backend A'));

    await expand();

    const composer = screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;

    await fireEvent.input(composer, { target: { value: 'Send to A' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    expect(islandSend).toHaveBeenCalledExactlyOnceWith('ses_same', 'Send to A', expect.any(String), 1);

    const oldId = required(islandSend.mock.calls[0])[2];

    await changeBackend(view, backend(2, 'Backend B'));
    expect(composer.value).toBe('');
    expect(composer.disabled).toBe(false);
    await fireEvent.input(composer, { target: { value: 'Send to B' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    expect(islandSend.mock.calls[1]).toEqual(['ses_same', 'Send to B', expect.any(String), 2]);
    expect(required(islandSend.mock.calls[1])[2]).not.toBe(oldId);

    const reads = view.config.getIslandState.mock.calls.length;

    if (completion === 'resolve') oldSend.resolve();
    else oldSend.reject(new Error('Late A send error'));

    await tick();
    expect(composer.value).toBe('Send to B');
    expect(composer.disabled).toBe(true);
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Retry same message' })).toBeNull();
    expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
    await fireEvent.submit(composer.closest('form') as HTMLFormElement);
    expect(islandSend).toHaveBeenCalledTimes(2);
    newSend.resolve();
    await waitFor(() => expect(composer.value).toBe(''));
  },
);
test.each([
  ['permission', 'resolve'],
  ['permission', 'reject'],
  ['question', 'resolve'],
  ['question', 'reject'],
  ['interrupt', 'resolve'],
  ['interrupt', 'reject'],
] as const)(
  'late old %s reply %s cannot restore errors, refresh or unlock a current same-ID action',
  async (action, completion) => {
    const oldReply = Promise.withResolvers<void>();
    const newReply = Promise.withResolvers<void>();
    const method =
      action === 'permission'
        ? 'islandReplyPermission'
        : action === 'question'
          ? 'islandCancelQuestion'
          : 'islandInterrupt';
    const reply = vi.fn().mockReturnValueOnce(oldReply.promise).mockReturnValueOnce(newReply.promise);
    const view = mount({ [method]: reply }, backend(1, 'Backend A'));

    await expand();

    const name = action === 'permission' ? 'Allow once' : action === 'question' ? 'Skip' : 'Stop';

    await fireEvent.click(screen.getByRole('button', { name }));
    expect(required(reply.mock.calls[0]).at(-1)).toBe(1);
    await changeBackend(view, backend(2, 'Backend B'));

    const control = screen.getByRole('button', { name }) as HTMLButtonElement;

    expect(control.disabled).toBe(false);
    await fireEvent.click(control);
    expect(required(reply.mock.calls[1]).at(-1)).toBe(2);

    const reads = view.config.getIslandState.mock.calls.length;

    if (completion === 'resolve') oldReply.resolve();
    else oldReply.reject(new Error('Late A action error'));

    await tick();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(control.disabled).toBe(true);
    expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
    expect(view.config.refreshIsland).not.toHaveBeenCalled();
    await fireEvent.click(control);
    expect(reply).toHaveBeenCalledTimes(2);
    newReply.resolve();
    await waitFor(() => expect(view.config.getIslandState).toHaveBeenCalledTimes(reads + 1));
  },
);
test.each(['send', 'permission', 'answer', 'skip', 'interrupt'] as const)(
  'stale displayed %s submits its own epoch before the new same-ID backend snapshot arrives; refresh never replays it',
  async (action) => {
    const method = {
      send: 'islandSend',
      permission: 'islandReplyPermission',
      answer: 'islandReplyQuestion',
      skip: 'islandCancelQuestion',
      interrupt: 'islandInterrupt',
    }[action];
    const mutation = vi
      .fn()
      .mockRejectedValueOnce({ code: 'conflict', message: 'Connection generation changed' })
      .mockResolvedValue(undefined);
    const view = mount({ [method]: mutation }, backend(11, 'Backend A'));

    await expand();

    const write = async (label: string) => {
      if (action === 'send') {
        await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), { target: { value: label } });
      } else if (action === 'answer') {
        await fireEvent.click(screen.getByRole('radio', { name: 'Custom answer' }));
        await fireEvent.input(screen.getByRole('textbox', { name: 'Custom answer for Note' }), {
          target: { value: label },
        });
      }

      const name = {
        send: 'Send',
        permission: 'Allow once',
        answer: 'Submit answers',
        skip: 'Skip',
        interrupt: 'Stop',
      }[action];

      await fireEvent.click(screen.getByRole('button', { name }));
    };

    // Native has changed, but the displayed snapshot still belongs to A.
    view.setState(backend(12, 'Backend B'));
    await write('Only A payload');
    expect(mutation).toHaveBeenCalledOnce();
    expect(required(mutation.mock.calls[0]).at(-1)).toBe(11);
    native.handlers.get('island:changed')?.();
    await screen.findByRole('button', { name: /Backend B/ });
    await waitFor(() =>
      expect((screen.getByRole('button', { name: 'Refresh' }) as HTMLButtonElement).disabled).toBe(false),
    );
    expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('');
    expect((screen.getByRole('textbox', { name: 'Custom answer for Note' }) as HTMLInputElement).value).toBe('');
    expect(mutation).toHaveBeenCalledOnce();
    await write('Only B payload');
    expect(mutation).toHaveBeenCalledTimes(2);
    expect(required(mutation.mock.calls[1]).at(-1)).toBe(12);

    if (action === 'send') {
      expect(required(mutation.mock.calls[1])[1]).toBe('Only B payload');
      expect(required(mutation.mock.calls[1])[2]).not.toBe(required(mutation.mock.calls[0])[2]);
    } else if (action === 'answer') {
      expect(required(mutation.mock.calls[1])[2]).toEqual({ note: 'Only B payload' });
    }
  },
);
test('a pending old snapshot starts messages with its own epoch, never the unseen backend generation', async () => {
  const oldSnapshot = Promise.withResolvers<IslandState>();
  const oldMessages = Promise.withResolvers<IslandMessage[]>();
  const view = mount({}, backend(21, 'Backend A'));

  await expand();
  view.config.getIslandState.mockReturnValueOnce(oldSnapshot.promise);
  view.config.islandMessages.mockReturnValueOnce(oldMessages.promise);

  const reads = view.config.getIslandState.mock.calls.length;

  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() => expect(view.config.getIslandState).toHaveBeenCalledTimes(reads + 1));
  view.setState(backend(22, 'Backend B'));
  oldSnapshot.resolve(backend(21, 'Backend A'));
  await waitFor(() => expect(view.config.islandMessages).toHaveBeenCalledTimes(2));
  expect(view.config.islandMessages).toHaveBeenLastCalledWith('ses_same', 21);
  await changeBackend(view, backend(22, 'Backend B'));
  expect(view.config.islandMessages).toHaveBeenLastCalledWith('ses_same', 22);
  oldMessages.reject({ code: 'conflict', message: 'Connection generation changed' });
  await tick();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(view.config.islandMessages).toHaveBeenCalledTimes(3);
});
test('generation change reselects from the current snapshot rather than retaining a reused session ID and rejects a pending older cache read', async () => {
  const view = mount({}, { ...state(), connectionGeneration: 3 });

  await expand();
  await fireEvent.click(screen.getByRole('button', { name: /Recent work/ }));
  await screen.findByText('<b>recent</b> Public text');
  await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), { target: { value: 'Old selected draft' } });
  await changeBackend(view, { ...state(), connectionGeneration: 4 });
  await screen.findByText('<b>pending</b> Public text');
  expect(screen.getByRole('button', { name: /Pending work/ }).getAttribute('aria-current')).toBe('true');
  await fireEvent.click(screen.getByRole('button', { name: /Recent work/ }));
  await screen.findByText('<b>recent</b> Public text');

  const composer = screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;

  expect(composer.value).toBe('');
  await fireEvent.input(composer, { target: { value: 'Current draft' } });

  const stale = Promise.withResolvers<IslandState>();

  view.config.getIslandState.mockReturnValueOnce(stale.promise);

  const reads = view.config.getIslandState.mock.calls.length;

  native.handlers.get('island:changed')?.();
  await waitFor(() => expect(view.config.getIslandState).toHaveBeenCalledTimes(reads + 1));
  stale.resolve({ ...backend(3, 'Stale old target'), enabled: false });
  await tick();
  expect(screen.queryByText('Stale old target')).toBeNull();
  expect(composer.value).toBe('Current draft');
  expect(screen.getByRole('button', { name: /Recent work/ }).getAttribute('aria-current')).toBe('true');
  expect(view.config.islandSend).not.toHaveBeenCalled();
});
test('generation switch preserves native hover and compact/peek nodes without auto-expansion, focus or message reads', async () => {
  const view = mount({}, backend(1, 'Backend A'));

  await peek();

  const header = screen.getByRole('button', { name: 'Show quick area' });
  const activity = view.container.querySelector('.activity');
  const active = document.activeElement;

  await changeBackend(view, backend(2, 'Backend B'));
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('peek');
  expect(screen.getByRole('button', { name: 'Show quick area' })).toBe(header);
  expect(view.container.querySelector('.activity')).toBe(activity);
  expect(document.activeElement).toBe(active);
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
});
test.each([
  ['peek', 'resolve'],
  ['peek', 'reject'],
  ['expanded', 'resolve'],
  ['expanded', 'reject'],
] as const)(
  'generation reset rejects old pending %s grow %s without changing committed view or hover',
  async (growing, completion) => {
    const view = mount({}, backend(31, 'Backend A'));
    const pending = Promise.withResolvers<void>();

    if (growing === 'expanded') await peek();
    else await screen.findByText('2 pending');

    const committed = growing === 'expanded' ? 'peek' : 'compact';

    view.config.setIslandView.mockReturnValueOnce(pending.promise);
    await fireEvent.click(
      screen.getByRole('button', { name: growing === 'expanded' ? 'Expand sessions' : 'Show quick area' }),
    );

    const calls = view.config.setIslandView.mock.calls.length;
    const active = document.activeElement;

    await changeBackend(view, backend(32, 'Backend B'));
    expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe(committed);

    if (completion === 'resolve') pending.resolve();
    else pending.reject(new Error('Old grow failure'));

    await tick();
    expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe(committed);
    expect(view.config.setIslandView).toHaveBeenCalledTimes(calls);
    expect(view.config.islandMessages).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(active);
    expect(screen.queryByText('Old grow failure')).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'Message' })).toBeNull();

    if (growing === 'peek') {
      await fireEvent.click(screen.getByRole('button', { name: 'Show quick area' }));
      await screen.findByRole('button', { name: 'Expand sessions' });
    }

    await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));
    await screen.findByRole('textbox', { name: 'Message' });
    expect(view.config.islandMessages).toHaveBeenCalledExactlyOnceWith('ses_same', 32);
  },
);
test('send generation rejection immediately rereads cache without Refresh, event notification or payload replay', async () => {
  const islandSend = vi.fn().mockRejectedValueOnce({
    code: 'validation_failed',
    message: 'Mini Island is disabled or its connection changed',
  });
  const view = mount({ islandSend }, backend(41, 'Backend A'));

  await expand();

  const composer = screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;

  await fireEvent.input(composer, { target: { value: 'Never replay this payload' } });
  view.setState(backend(42, 'Backend B'));
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  await screen.findByRole('button', { name: /Backend B/ });
  expect(composer.value).toBe('');
  expect(islandSend).toHaveBeenCalledExactlyOnceWith('ses_same', 'Never replay this payload', expect.any(String), 41);
  expect(view.config.refreshIsland).not.toHaveBeenCalled();
  expect(screen.queryByRole('alert')).toBeNull();
});
test('transient reads keep session drafts; Escape during expansion sends compact before grow readback', async () => {
  const view = mount();

  await expand();
  await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), {
    target: { value: 'Keep across read errors' },
  });
  view.config.refreshIsland.mockRejectedValueOnce(new Error('Temporary read failure'));
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await screen.findByText('Temporary read failure');
  expect(screen.queryByText('Idle')).toBeNull();
  expect(screen.getAllByText('Status unknown')).toHaveLength(3);
  expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe(
    'Keep across read errors',
  );
  await fireEvent.click(screen.getByRole('button', { name: 'Collapse island' }));
  await screen.findByRole('button', { name: 'Show quick area' });
  await fireEvent.click(screen.getByRole('button', { name: 'Show quick area' }));
  await screen.findByRole('button', { name: 'Expand sessions' });

  let finish!: () => void;

  view.config.setIslandView.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));

  const messagesRead = view.config.islandMessages.mock.calls.length;

  await fireEvent.keyDown(window, { key: 'Escape' });
  expect(view.config.setIslandView).toHaveBeenLastCalledWith('compact');
  await fireEvent.keyDown(window, { key: 'Escape' });

  const calls = view.config.setIslandView.mock.calls.length;

  finish();
  await tick();
  expect(view.config.setIslandView).toHaveBeenCalledTimes(calls);
  expect(view.config.islandMessages).toHaveBeenCalledTimes(messagesRead);
  await screen.findByRole('button', { name: 'Show quick area' });
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  expect(view.config.islandCancelQuestion).not.toHaveBeenCalled();
  expect(view.config.islandInterrupt).not.toHaveBeenCalled();
});
