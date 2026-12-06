import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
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

const { mount, expand } = createHarness(native);

test('read → expand → select → messages → send → permission → collapse cleans up', async () => {
  const view = mount();

  await screen.findByText('1 pending');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(native.listen).toHaveBeenCalledTimes(5);

  for (const name of [
    'island:changed',
    'island:collapsed',
    'island:pointer-enter',
    'island:pointer-leave',
    'app:preferences-changed',
  ])
    expect(native.listen).toHaveBeenCalledWith(name, expect.any(Function), { target: 'island' });

  expect(view.container.querySelector('.notch-gap')?.children).toHaveLength(0);
  expect(view.container.querySelector('main')?.getAttribute('style')).toContain('--top-inset: 32px');
  await expand();
  expect(view.config.setIslandView).toHaveBeenCalledWith('expanded');

  const navigation = screen.getByRole('navigation', { name: 'Sessions' });

  expect(
    within(navigation)
      .getAllByRole('button')
      .map((button) => button.textContent),
  ).toEqual([
    expect.stringContaining('Pending work'),
    expect.stringContaining('Running work'),
    expect.stringContaining('Recent work'),
  ]);
  expect(screen.queryByText('Hidden child')).toBeNull();
  expect(screen.getByText('<b>pending</b> Public text').querySelector('b')).toBeNull();
  expect(view.config.islandMessages).toHaveBeenCalledWith('pending', 0);
  expect(document.activeElement).not.toBe(screen.getByRole('textbox', { name: 'Message' }));
  await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), { target: { value: 'Hello\nworld' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  await waitFor(() => expect(view.config.islandSend).toHaveBeenCalledOnce());
  expect(view.config.islandSend).toHaveBeenCalledWith(
    'pending',
    'Hello\nworld',
    expect.stringMatching(/^msg_[0-9a-f-]{36}$/),
    0,
  );
  await waitFor(() => expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe(''));
  await fireEvent.click(screen.getByRole('button', { name: 'Allow once' }));
  expect(view.config.islandReplyPermission).toHaveBeenCalledExactlyOnceWith('pending', 'perm_1', 'once', 0);
  view.setState({ ...state(), permissions: [] });
  native.handlers.get('island:changed')?.();
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Allow once' })).toBeNull());
  await fireEvent.click(within(navigation).getByRole('button', { name: /Running work/ }));
  await screen.findByText('<b>running</b> Public text');
  await fireEvent.click(screen.getByRole('button', { name: 'Stop' }));
  expect(view.config.islandInterrupt).toHaveBeenCalledExactlyOnceWith('running', 0);
  await fireEvent.keyDown(window, { key: 'Escape' });
  await screen.findByRole('button', { name: 'Show quick area' });
  expect(view.config.setIslandView).toHaveBeenLastCalledWith('compact');

  const messagesRead = view.config.islandMessages.mock.calls.length;
  const changed = native.handlers.get('island:changed');

  changed?.();

  const reads = view.config.getIslandState.mock.calls.length;

  view.unmount();
  await new Promise((resolve) => setTimeout(resolve, 250));
  expect(native.unlisten).toHaveBeenCalledTimes(5);
  changed?.();
  expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
  expect(view.config.islandMessages).toHaveBeenCalledTimes(messagesRead);
});
test('ambiguous sends keep draft and UUID, guard double submit, and require explicit refresh before retry', async () => {
  let fail!: (cause: Error) => void;
  const islandSend = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<void>((_resolve, reject) => {
          fail = reject;
        }),
    )
    .mockResolvedValueOnce(undefined);
  const view = mount({ islandSend });

  await expand();
  await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), { target: { value: 'Keep this draft' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  expect(islandSend).toHaveBeenCalledOnce();
  fail(new Error('Reply lost'));
  await screen.findByText('Message may have been accepted. Refresh before retrying.');

  const retry = screen.getByRole('button', { name: 'Retry same message' }) as HTMLButtonElement;

  expect(retry.disabled).toBe(true);
  expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('Keep this draft');
  await fireEvent.click(screen.getByRole('button', { name: /Running work/ }));
  await screen.findByText('<b>running</b> Public text');
  await fireEvent.click(screen.getByRole('button', { name: /Pending work/ }));
  await screen.findByText('<b>pending</b> Public text');
  expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('Keep this draft');
  expect((screen.getByRole('button', { name: 'Retry same message' }) as HTMLButtonElement).disabled).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() =>
    expect((screen.getByRole('button', { name: 'Retry same message' }) as HTMLButtonElement).disabled).toBe(false),
  );
  expect(view.config.refreshIsland).toHaveBeenCalledOnce();
  await fireEvent.click(screen.getByRole('button', { name: 'Retry same message' }));
  expect(islandSend.mock.calls[1]).toEqual(islandSend.mock.calls[0]);
  await waitFor(() => expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe(''));
});
test('only explicit Refresh with the same public user ID confirms acceptance and permits a new message without duplicate POST', async () => {
  const islandSend = vi.fn().mockRejectedValueOnce(new Error('Reply lost')).mockResolvedValueOnce(undefined);
  const view = mount({ islandSend });

  await expand();

  const textbox = screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;

  await fireEvent.input(textbox, { target: { value: 'Original text' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  await screen.findByText('Message may have been accepted. Refresh before retrying.');

  const messageId = required(islandSend.mock.calls[0])[2];

  view.config.islandMessages.mockResolvedValue([
    { id: messageId, role: 'assistant', text: 'Wrong role', time: 1, truncated: false },
    { id: 'msg_different', role: 'user', text: 'Original text', time: 1, truncated: false },
  ]);
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await screen.findByRole('button', { name: 'Discard this attempt' });
  expect(textbox.value).toBe('Original text');
  expect(textbox.disabled).toBe(true);
  expect(islandSend).toHaveBeenCalledOnce();
  view.config.islandMessages.mockResolvedValue([
    { id: messageId, role: 'user', text: 'Accepted public text', time: 1, truncated: false },
  ]);
  native.handlers.get('island:changed')?.();
  await screen.findByText('Accepted public text');
  expect(textbox.value).toBe('Original text');
  expect(textbox.disabled).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() => expect(textbox.value).toBe(''));
  expect(textbox.disabled).toBe(false);
  expect(screen.queryByRole('button', { name: 'Retry same message' })).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(islandSend).toHaveBeenCalledOnce();
  await fireEvent.input(textbox, { target: { value: 'Next message' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  await waitFor(() => expect(islandSend).toHaveBeenCalledTimes(2));
  expect(islandSend.mock.calls[1]).toEqual([
    'pending',
    'Next message',
    expect.stringMatching(/^msg_[0-9a-f-]{36}$/),
    0,
  ]);
  expect(required(islandSend.mock.calls[1])[2]).not.toBe(messageId);
});
test('explicit discard after 409 clears only the local attempt and allows a subsequent manual Send', async () => {
  const islandSend = vi
    .fn()
    .mockRejectedValueOnce({ code: 'conflict', message: 'HTTP 409' })
    .mockResolvedValueOnce(undefined);
  const view = mount({ islandSend });

  await expand();

  const textbox = screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;

  await fireEvent.input(textbox, { target: { value: 'Conflicted attempt' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  await screen.findByText(
    'Message ID conflict (409). Refresh and check the session before retrying. Your draft and message ID are kept.',
  );
  expect(screen.queryByRole('button', { name: 'Discard this attempt' })).toBeNull();
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await fireEvent.click(await screen.findByRole('button', { name: 'Discard this attempt' }));
  expect(textbox.value).toBe('');
  expect(textbox.disabled).toBe(false);
  expect((screen.getByRole('button', { name: 'Send' }) as HTMLButtonElement).disabled).toBe(true);
  expect(islandSend).toHaveBeenCalledOnce();
  expect(view.config.islandInterrupt).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  expect(view.config.islandReplyQuestion).not.toHaveBeenCalled();
  expect(view.config.islandCancelQuestion).not.toHaveBeenCalled();
  await fireEvent.input(textbox, { target: { value: 'New explicit attempt' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  await waitFor(() => expect(islandSend).toHaveBeenCalledTimes(2));
  expect(required(islandSend.mock.calls[1])[2]).not.toBe(required(islandSend.mock.calls[0])[2]);
  await waitFor(() => expect(textbox.value).toBe(''));
  native.handlers.get('island:collapsed')?.();
  await screen.findByRole('button', { name: 'Show quick area' });
  view.unmount();
  expect(islandSend).toHaveBeenCalledTimes(2);
  expect(view.config.islandInterrupt).not.toHaveBeenCalled();
  expect(view.config.islandCancelQuestion).not.toHaveBeenCalled();
});
test.each([
  { code: 'validation_failed', message: 'Invalid message' },
  { code: 'not_found', message: 'Session not found' },
  { code: 'configuration_failed', message: 'API HTTP 400' },
  { code: 'configuration_failed', message: 'API HTTP 401' },
  { code: 'configuration_failed', message: 'API HTTP 404' },
])(
  'definite rejection leaves draft editable, retains same-ID retry until editing, and never automatically posts ($message)',
  async (failure) => {
    const islandSend = vi.fn().mockRejectedValue(failure);

    mount({ islandSend });
    await expand();

    const textbox = screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;

    await fireEvent.input(textbox, { target: { value: 'Rejected text' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await screen.findByText(failure.message);
    expect(textbox.disabled).toBe(false);
    expect(textbox.value).toBe('Rejected text');
    expect(screen.queryByText('Message may have been accepted. Refresh before retrying.')).toBeNull();
    expect(islandSend).toHaveBeenCalledOnce();
    await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(islandSend).toHaveBeenCalledTimes(2));
    expect(islandSend.mock.calls[1]).toEqual(islandSend.mock.calls[0]);
    await waitFor(() => expect(textbox.disabled).toBe(false));
    await fireEvent.input(textbox, { target: { value: 'Edited text' } });
    expect(islandSend).toHaveBeenCalledTimes(2);
    await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(islandSend).toHaveBeenCalledTimes(3));
    expect(required(islandSend.mock.calls[2])[2]).not.toBe(required(islandSend.mock.calls[0])[2]);
  },
);
test.each([
  ['en', 'Session status · Show quick area', '2 running', '0 running', 'Connection unavailable'],
  ['zh', '会话状态 · 显示快捷区', '2 个运行中', '0 个运行中', '连接不可用'],
])(
  'compact shows connected running count including children, never stale/unknown zero (%s)',
  async (locale, expandName, running, zero, unavailable) => {
    const initial = state();

    initial.sessions = initial.sessions.map((session) =>
      session.id === 'child' ? { ...session, status: 'running' } : session,
    );

    const view = mount({ preferences: { theme: 'dark', locale } }, initial);

    await screen.findByText(running);

    const compact = screen.getByRole('button', { name: expandName });

    expect(compact.textContent).toContain(running);
    view.setState({ ...initial, sessions: initial.sessions.map((session) => ({ ...session, status: 'idle' })) });
    native.handlers.get('island:changed')?.();
    await screen.findByText(zero);
    view.setState({ ...initial, connection: 'error' });
    native.handlers.get('island:changed')?.();
    await screen.findByText(unavailable);
    expect(compact.textContent).not.toContain(running);
    expect(compact.textContent).not.toContain(zero);
  },
);
test('enabled=false blocks all session writes despite a malformed connected snapshot', async () => {
  const view = mount();

  await expand();

  const textbox = screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;

  await fireEvent.input(textbox, { target: { value: 'Do not send' } });
  view.setState({ ...state(), enabled: false });
  native.handlers.get('island:changed')?.();
  await screen.findByText('Disabled');
  expect((screen.getByRole('button', { name: 'Send' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Allow once' }) as HTMLButtonElement).disabled).toBe(true);
  await fireEvent.submit(textbox.closest('form') as HTMLFormElement);
  await fireEvent.click(screen.getByRole('button', { name: 'Allow once' }));
  await fireEvent.click(screen.getByRole('button', { name: /Running work/ }));
  expect((screen.getByRole('button', { name: 'Stop' }) as HTMLButtonElement).disabled).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Stop' }));
  expect(view.config.islandSend).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  expect(view.config.islandInterrupt).not.toHaveBeenCalled();
});
test('multiple question fields send keys and option values; custom/multiselect and read-only skip remain explicit', async () => {
  const question = {
    id: 'form_1',
    sessionId: 'pending',
    title: 'Choose settings',
    answerable: true,
    fields: [
      {
        key: 'mode_key',
        type: 'string' as const,
        title: 'Mode',
        options: [{ value: 'fast_value', label: 'Fast label' }],
        custom: true,
        required: true,
      },
      {
        key: 'targets_key',
        type: 'multiselect' as const,
        title: 'Targets',
        options: [
          { value: 'web_value', label: 'Web label' },
          { value: 'cli_value', label: 'CLI label' },
        ],
        custom: true,
        required: true,
      },
      { key: 'note_key', type: 'string' as const, title: 'Note', options: [], custom: true, required: true },
    ],
  };
  const initial = { ...state(), questions: [question] };
  const view = mount({}, initial);

  await screen.findByText('2 pending');
  await expand();
  await screen.findByText('Choose settings');
  await fireEvent.click(screen.getByRole('button', { name: 'Submit answers' }));
  await screen.findByText('Answer all required questions.');
  expect(view.config.islandReplyQuestion).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByRole('radio', { name: 'Fast label' }));
  await fireEvent.click(screen.getByRole('checkbox', { name: 'Web label' }));
  await fireEvent.click(screen.getByRole('checkbox', { name: 'CLI label' }));
  await fireEvent.input(screen.getByRole('textbox', { name: 'Custom answer for Targets' }), {
    target: { value: 'desktop_value' },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Add' }));

  const note = screen.getByRole('group', { name: 'Note · Required' });

  await fireEvent.click(within(note).getByRole('radio', { name: 'Custom answer' }));
  await fireEvent.input(screen.getByRole('textbox', { name: 'Custom answer for Note' }), {
    target: { value: 'My own text' },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Submit answers' }));
  expect(view.config.islandReplyQuestion).toHaveBeenCalledExactlyOnceWith(
    'pending',
    'form_1',
    {
      mode_key: 'fast_value',
      targets_key: ['web_value', 'cli_value', 'desktop_value'],
      note_key: 'My own text',
    },
    0,
  );
  view.setState({ ...initial, questions: [{ ...question, id: 'form_readonly', answerable: false }] });
  native.handlers.get('island:changed')?.();
  await screen.findByText('This question cannot be answered here. Use the OpenCode terminal, or skip it.');
  expect(screen.queryByRole('button', { name: 'Submit answers' })).toBeNull();
  expect(screen.getByRole('radio', { name: 'Fast label' }).closest('fieldset')?.hasAttribute('disabled')).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Skip' }));
  expect(view.config.islandCancelQuestion).toHaveBeenCalledExactlyOnceWith('pending', 'form_readonly', 0);
  view.setState({ ...initial, questions: [] });
  native.handlers.get('island:changed')?.();
  await waitFor(() => expect(screen.queryByText('Choose settings')).toBeNull());
});
test('non-question/unsupported form projection is read-only even when the backend exposes no fields', async () => {
  const initial: IslandState = {
    ...state(),
    questions: [
      { id: 'form_non_question', sessionId: 'pending', title: 'Terminal-only form', answerable: false, fields: [] },
    ],
  };
  const view = mount({}, initial);

  await screen.findByText('2 pending');
  await expand();
  await screen.findByText('This question cannot be answered here. Use the OpenCode terminal, or skip it.');
  expect(screen.queryByRole('button', { name: 'Submit answers' })).toBeNull();
  expect(view.config.islandReplyQuestion).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByRole('button', { name: 'Collapse island' }));
  await screen.findByRole('button', { name: 'Show quick area' });
  view.unmount();
  expect(view.config.islandCancelQuestion).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  expect(view.config.islandInterrupt).not.toHaveBeenCalled();
});
test.each(['connecting', 'error', 'disabled'] as const)(
  'service %s never displays cached Idle status or allows writes',
  async (connection) => {
    const view = mount();

    await expand();
    view.setState({ ...state(), connection });
    native.handlers.get('island:changed')?.();
    await waitFor(() => expect(screen.queryByText('Idle')).toBeNull());
    expect(screen.getAllByText('Status unknown')).toHaveLength(3);
    expect((screen.getByRole('button', { name: 'Allow once' }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.click(screen.getByRole('button', { name: 'Allow once' }));
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  },
);
test('invalidations coalesce cache reads independently of pending messages; selection/collapse reject stale messages and preserve drafts', async () => {
  const view = mount();

  await expand();
  await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), { target: { value: 'Unsent text' } });

  let finish!: (messages: IslandMessage[]) => void;

  view.config.islandMessages.mockImplementationOnce(
    () =>
      new Promise<IslandMessage[]>((resolve) => {
        finish = resolve;
      }),
  );

  const previous = view.config.getIslandState.mock.calls.length;

  for (let index = 0; index < 10; index += 1) native.handlers.get('island:changed')?.();
  await waitFor(() => expect(view.config.getIslandState).toHaveBeenCalledTimes(previous + 1));
  await fireEvent.click(screen.getByRole('button', { name: /Running work/ }));
  for (let index = 0; index < 10; index += 1) native.handlers.get('island:changed')?.();
  await new Promise((resolve) => setTimeout(resolve, 250));
  expect(view.config.getIslandState).toHaveBeenCalledTimes(previous + 3);
  finish([{ id: 'stale', role: 'assistant', text: 'Stale pending message', time: 1, truncated: false }]);
  await screen.findByText('<b>running</b> Public text');
  expect(screen.queryByText('Stale pending message')).toBeNull();
  await fireEvent.click(screen.getByRole('button', { name: /Pending work/ }));
  await screen.findByText('<b>pending</b> Public text');
  expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('Unsent text');
  native.handlers.get('island:collapsed')?.();
  await screen.findByRole('button', { name: 'Show quick area' });

  const reads = view.config.islandMessages.mock.calls.length;

  native.handlers.get('app:preferences-changed')?.();
  await waitFor(() => expect(view.config.applyPreferences).toHaveBeenCalled());
  await new Promise((resolve) => setTimeout(resolve, 250));
  expect(view.config.islandMessages).toHaveBeenCalledTimes(reads);
});
