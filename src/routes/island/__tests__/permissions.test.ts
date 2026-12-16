import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { expect, test, vi } from 'vitest';
import { createHarness, required, state } from './harness.svelte.js';

const native = vi.hoisted(() => ({
  isTauri: vi.fn(() => true),
  listen: vi.fn(),
  handlers: new Map<string, () => void>(),
  unlisten: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ isTauri: native.isTauri }));
vi.mock('@tauri-apps/api/event', () => ({ listen: native.listen }));

const { mount, peek, expand } = createHarness(native);

test.each([0, 180])(
  'partial pending state stays connected and restores exact counts after refresh (notch %s)',
  async (notchWidth) => {
    const initial = { ...state(), notchWidth, unavailablePermissions: ['running'], unavailableQuestions: ['running'] };
    const view = mount({}, initial);
    await screen.findByText('1 known pending');
    expect(view.container.querySelector('main')?.getAttribute('data-state')).toBe('running');
    expect(
      view.container.querySelector(notchWidth ? '.wing-pending-count' : '.compact-permission-total span')?.textContent,
    ).toBe('≥1');
    if (!notchWidth) expect(view.container.querySelector('.compact-question-total span')?.textContent).toBe('?');
    await peek();
    expect(screen.getByText('git status')).toBeTruthy();
    await expand();
    expect(screen.getByText('Some requests couldn’t load. Refresh to check.')).toBeTruthy();
    view.setState(state());
    await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
    await screen.findByText('1 pending');
    expect(screen.queryByText('Some requests couldn’t load. Refresh to check.')).toBeNull();
  },
);

test.each(['unavailable', 'omitted'])(
  'permission readback stays unresolved when its session is %s',
  async (readback) => {
    const initial = state();
    const other = { id: 'perm_other', sessionId: 'child', action: 'edit', resources: ['/child/file.ts'] };
    const omitted = { ...initial, sessions: initial.sessions.filter((session) => session.id !== 'pending') };
    const view = mount({}, initial);
    await peek();
    const partial = readback === 'omitted' ? omitted : { ...initial, unavailablePermissions: ['pending'] };
    view.setState({ ...partial, permissions: [other] });
    await fireEvent.click(await screen.findByRole('button', { name: 'Allow once' }));
    await screen.findByText('/child/file.ts');
    const allowOther = screen.getByRole<HTMLButtonElement>('button', { name: 'Allow once' });
    expect(allowOther.disabled).toBe(false);
    view.setState({ ...omitted, permissions: [] });
    await fireEvent.click(allowOther);
    await waitFor(() => expect(screen.queryByText('/child/file.ts')).toBeNull());
    view.setState(initial);
    native.handlers.get('island:changed')?.();
    await screen.findByText('git status');
    const recoveredAllow = screen.getByRole<HTMLButtonElement>('button', { name: 'Allow once' });
    expect(recoveredAllow.disabled).toBe(true);
    await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
    await waitFor(() => expect(recoveredAllow.disabled).toBe(false));
    expect(view.config.islandReplyPermission.mock.calls).toEqual([
      ['pending', 'perm_1', 'once', 0],
      ['child', 'perm_other', 'once', 0],
    ]);
  },
);

test('compact child approval captures exact IDs, locks double clicks and queue, and never expands or loads messages', async () => {
  const initial = state();

  initial.notchWidth = 300;
  initial.permissions.push({
    id: 'perm_1',
    sessionId: 'child',
    action: 'edit',
    resources: ['/code/recent-project/src/<unsafe>.ts'],
  });

  let finish!: () => void;
  const islandReplyPermission = vi.fn().mockImplementation(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  const view = mount({ islandReplyPermission }, initial);

  await peek();
  await screen.findByText('2 pending');
  expect(view.container.querySelector('main')?.getAttribute('style')).toContain('--compact-width: 400px');
  expect(view.container.querySelector('main')?.getAttribute('data-state')).toBe('attention');
  await fireEvent.click(screen.getByRole('button', { name: 'Next permission request' }));

  const preview = screen.getByText('/code/recent-project/src/<unsafe>.ts');

  expect(preview.closest('[title]')?.getAttribute('title')).toContain('/code/recent-project/src/<unsafe>.ts');
  expect(preview.querySelector('unsafe')).toBeNull();

  const allow = screen.getByRole('button', { name: 'Allow once' }) as HTMLButtonElement;

  await fireEvent.click(allow);
  await fireEvent.click(allow);
  await fireEvent.click(screen.getByRole('button', { name: 'Reject' }));
  expect(islandReplyPermission).toHaveBeenCalledExactlyOnceWith('child', 'perm_1', 'once', 0);
  expect(allow.disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Next permission request' }) as HTMLButtonElement).disabled).toBe(true);
  await fireEvent.blur(window);
  await fireEvent.keyDown(window, { key: 'Escape' });
  expect(view.container.querySelector('#compact-permission-details')).toBeTruthy();
  expect(view.config.setIslandView).not.toHaveBeenCalledWith('expanded');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  finish();
  await waitFor(() => expect(view.config.refreshIsland).toHaveBeenCalledOnce());
  await screen.findByText('Awaiting confirmation · Refresh to check');
  expect(allow.disabled).toBe(true);
  expect(islandReplyPermission).toHaveBeenCalledOnce();
  view.setState({
    ...initial,
    permissions: initial.permissions.filter((permission) => permission.sessionId !== 'child'),
  });
  native.handlers.get('island:changed')?.();
  await peek();
  await screen.findByText('git status');
  expect((screen.getByRole('button', { name: 'Allow once' }) as HTMLButtonElement).disabled).toBe(false);
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(view.config.islandInterrupt).not.toHaveBeenCalled();
});
test('compact queue identity survives incoming reorder; external replies advance and removed controls cannot write', async () => {
  const view = mount();

  await peek();

  const staleAllow = await screen.findByRole('button', { name: 'Allow once' });
  const newcomer = { id: 'perm_1', sessionId: 'child', action: 'edit', resources: ['/child/file.ts'] };

  view.setState({ ...state(), permissions: [newcomer, ...state().permissions] });
  native.handlers.get('island:changed')?.();
  await screen.findByText('Permission 2 of 2');
  expect(screen.getByText('git status')).toBeTruthy();
  expect(screen.queryByText('/child/file.ts')).toBeNull();
  view.setState({ ...state(), permissions: [newcomer] });
  native.handlers.get('island:changed')?.();
  await screen.findByText('/child/file.ts');
  await fireEvent.click(staleAllow);
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByRole('button', { name: 'Reject' }));
  expect(view.config.islandReplyPermission).toHaveBeenCalledExactlyOnceWith('child', 'perm_1', 'reject', 0);
  view.setState({ ...state(), permissions: [] });
  native.handlers.get('island:changed')?.();
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Allow once' })).toBeNull());
  await screen.findByRole('region', { name: 'Quick area' });
  await fireEvent.pointerLeave(screen.getByRole('main', { name: 'Sessions' }));
  await waitFor(() =>
    expect(view.container.querySelector('main')?.getAttribute('style')).toContain('--compact-width: 292px'),
  );
  expect(view.config.setIslandView).not.toHaveBeenCalledWith('expanded');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
});
test.each([{ enabled: false }, { connection: 'error' as const }, { connection: 'connecting' as const }])(
  'compact hides stale attention and blocks detached permission controls when unavailable ($enabled/$connection)',
  async (unavailable) => {
    const view = mount();

    await peek();

    const staleAllow = await screen.findByRole('button', { name: 'Allow once' });

    view.setState({ ...state(), ...unavailable });
    native.handlers.get('island:changed')?.();
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Permission requested' })).toBeNull());
    await fireEvent.click(staleAllow);
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
    expect(screen.getByRole('region', { name: 'Quick area' })).toBeTruthy();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  },
);
test('uncertain compact permission decisions require explicit Refresh, never blind or automatic retry', async () => {
  const view = mount({ islandReplyPermission: vi.fn().mockRejectedValue(new Error('Decision reply lost')) });

  await peek();
  await fireEvent.click(await screen.findByRole('button', { name: 'Allow once' }));
  await screen.findByRole('alert');
  expect(screen.getByRole('alert').textContent).toBe('Decision reply lost');
  expect((screen.getByRole('button', { name: 'Allow once' }) as HTMLButtonElement).disabled).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Reject' }));
  native.handlers.get('island:changed')?.();
  await new Promise((resolve) => setTimeout(resolve, 250));
  expect(view.config.islandReplyPermission).toHaveBeenCalledOnce();
  expect((screen.getByRole('button', { name: 'Allow once' }) as HTMLButtonElement).disabled).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() =>
    expect((screen.getByRole('button', { name: 'Allow once' }) as HTMLButtonElement).disabled).toBe(false),
  );
  expect(screen.queryByRole('alert')).toBeNull();
  expect(view.config.islandReplyPermission).toHaveBeenCalledOnce();
  expect(view.config.refreshIsland).toHaveBeenCalledOnce();
  expect(view.config.islandMessages).not.toHaveBeenCalled();
});
test('compact cross-session reply preserves selection and uncertain draft; automatic readback cannot confirm a send', async () => {
  const view = mount({ islandSend: vi.fn().mockRejectedValue(new Error('Send reply lost')) });

  await expand();
  await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), { target: { value: 'Keep exact draft' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
  await screen.findByText('Message may have been accepted. Refresh before retrying.');

  const messageId = required(view.config.islandSend.mock.calls[0])[2];

  await fireEvent.click(screen.getByRole('button', { name: 'Collapse island' }));
  await screen.findByRole('button', { name: 'Show quick area' });

  const permission = { id: 'perm_other', sessionId: 'child', action: 'read', resources: ['/child/resource'] };

  view.setState({ ...state(), permissions: [permission] });
  native.handlers.get('island:changed')?.();
  await peek();
  await screen.findByText('/child/resource');

  const previousReads = view.config.islandMessages.mock.calls.length;

  view.config.islandMessages.mockResolvedValue([
    { id: messageId, role: 'user', text: 'Keep exact draft', time: 1, truncated: false },
  ]);
  await fireEvent.click(screen.getByRole('button', { name: 'Allow once' }));
  await waitFor(() => expect(view.config.refreshIsland).toHaveBeenCalledOnce());
  expect(view.config.islandReplyPermission).toHaveBeenCalledExactlyOnceWith('child', 'perm_other', 'once', 0);
  expect(view.config.islandMessages).toHaveBeenCalledTimes(previousReads);
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));

  const textbox = await screen.findByRole('textbox', { name: 'Message' });

  expect((textbox as HTMLTextAreaElement).value).toBe('Keep exact draft');
  expect((textbox as HTMLTextAreaElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Retry same message' }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByRole('button', { name: /Pending work/ }).getAttribute('aria-current')).toBe('true');
});
test('teardown ignores a late compact permission result without refresh, expansion, or further writes', async () => {
  let finish!: () => void;
  const view = mount({
    islandReplyPermission: vi.fn().mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    ),
  });

  await peek();
  await fireEvent.click(await screen.findByRole('button', { name: 'Allow once' }));

  const reads = view.config.getIslandState.mock.calls.length;

  view.unmount();
  finish();
  await tick();
  expect(view.config.islandReplyPermission).toHaveBeenCalledExactlyOnceWith('pending', 'perm_1', 'once', 0);
  expect(view.config.refreshIsland).not.toHaveBeenCalled();
  expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
  expect(view.config.setIslandView).not.toHaveBeenCalledWith('expanded');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
});
test('unavailable Refresh cannot unlock an ambiguous permission retry, even after an automatic reconnect', async () => {
  const view = mount({ islandReplyPermission: vi.fn().mockRejectedValue(new Error('Decision reply lost')) });

  await peek();
  await fireEvent.click(await screen.findByRole('button', { name: 'Allow once' }));
  await screen.findByRole('alert');
  view.setState({ ...state(), connection: 'error', permissions: [] });
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() =>
    expect(
      screen.getAllByRole('status').some((element) => element.textContent?.includes('Connection unavailable')),
    ).toBe(true),
  );
  view.setState(state());
  native.handlers.get('island:changed')?.();
  await peek();

  const allow = (await screen.findByRole('button', { name: 'Allow once' })) as HTMLButtonElement;

  expect(allow.disabled).toBe(true);
  await fireEvent.click(allow);
  expect(view.config.islandReplyPermission).toHaveBeenCalledOnce();
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() => expect(allow.disabled).toBe(false));
  expect(view.config.islandReplyPermission).toHaveBeenCalledOnce();
});
test.each([undefined, []])('Always is absent without server save rules (%s)', async (save) => {
  const initial = state();

  initial.permissions = initial.permissions.map((permission) => ({ ...permission, save }));

  const view = mount({}, initial);

  await peek();
  expect(screen.queryByRole('button', { name: 'More approval options' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Always for this project', hidden: true })).toBeNull();
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));
  await screen.findByRole('navigation', { name: 'Sessions' });
  expect(screen.queryByRole('button', { name: 'More approval options' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Always for this project', hidden: true })).toBeNull();
  await fireEvent.click(screen.getByRole('button', { name: 'Allow once' }));
  expect(view.config.islandReplyPermission).toHaveBeenCalledExactlyOnceWith('pending', 'perm_1', 'once', 0);
});
test('hover opens Always dropdown without approval; explicit click captures exact child IDs and guards duplicates', async () => {
  const initial = state();

  initial.permissions.push({
    id: 'perm_1',
    sessionId: 'child',
    action: 'edit',
    resources: ['/child/file'],
    save: ['/child/*'],
  });

  let finish!: () => void;
  const islandReplyPermission = vi.fn().mockImplementation(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  const view = mount({ islandReplyPermission }, initial);

  await peek();
  await fireEvent.click(screen.getByRole('button', { name: 'Next permission request' }));

  const options = screen.getByRole('button', { name: 'More approval options' });

  expect(options.getAttribute('aria-expanded')).toBe('false');

  const dropdown = options.closest('.approval-options') as HTMLElement;

  await fireEvent.pointerEnter(dropdown);

  let always = await screen.findByRole('button', { name: 'Always for this project' });

  expect(options.getAttribute('aria-expanded')).toBe('true');
  expect(always.getAttribute('aria-describedby')).toBe('approval-scope-child/perm_1 approval-patterns-child/perm_1');

  const scope = dropdown.querySelector('.approval-scope') as HTMLElement;

  expect(scope.textContent).toContain('Save edit rules in this OpenCode Project');
  expect((within(scope).getByRole('textbox') as HTMLTextAreaElement).value).toBe('/child/*');
  expect(document.getElementById('approval-patterns-child/perm_1')?.textContent).toBe('/child/*');
  expect(scope.textContent).toContain('May also approve this Project’s matching pending requests.');
  expect(within(scope).getByRole('textbox').getAttribute('readonly')).not.toBeNull();
  expect(scope.textContent).not.toContain('/child/file');
  expect(scope.classList.contains('sr-only')).toBe(false);
  expect(islandReplyPermission).not.toHaveBeenCalled();
  await fireEvent.keyDown(window, { key: 'Escape' });
  expect(options.getAttribute('aria-expanded')).toBe('false');
  await waitFor(() => expect(document.activeElement).toBe(options));
  expect(view.config.setIslandView).not.toHaveBeenCalledWith('expanded');
  await fireEvent.click(options);
  always = await screen.findByRole('button', { name: 'Always for this project' });
  await fireEvent.click(always);
  await fireEvent.click(always);
  await fireEvent.click(screen.getByRole('button', { name: 'Allow once' }));
  expect(islandReplyPermission).toHaveBeenCalledExactlyOnceWith('child', 'perm_1', 'always', 0);
  await fireEvent.pointerLeave(screen.getByRole('main', { name: 'Sessions' }));
  await new Promise((resolve) => setTimeout(resolve, 260));
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  finish();
  await waitFor(() => expect(view.config.refreshIsland).toHaveBeenCalledOnce());
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(view.config.setIslandView).not.toHaveBeenCalledWith('expanded');
});
test('updated save rules remove Always controls and detached menu items cannot authorize', async () => {
  const initial = state();

  initial.permissions = initial.permissions.map((permission) => ({ ...permission, save: ['git *'] }));

  const view = mount({}, initial);

  await peek();
  await fireEvent.click(screen.getByRole('button', { name: 'More approval options' }));

  const staleAlways = await screen.findByRole('button', { name: 'Always for this project' });

  view.setState({ ...initial, permissions: initial.permissions.map((permission) => ({ ...permission, save: [] })) });
  native.handlers.get('island:changed')?.();
  await waitFor(() => expect(screen.queryByRole('button', { name: 'More approval options' })).toBeNull());
  await fireEvent.click(staleAlways);
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
});
test('open Always menu prevents hover-leave shrink; click toggles, Escape returns focus before compact', async () => {
  const initial = state();

  required(initial.permissions[0]).save = ['git *'];

  const view = mount({}, initial);

  await peek();

  const options = screen.getByRole('button', { name: 'More approval options' });

  await fireEvent.click(options);
  await screen.findByRole('button', { name: 'Always for this project' });
  await fireEvent.pointerLeave(screen.getByRole('main', { name: 'Sessions' }));
  await new Promise((resolve) => setTimeout(resolve, 210));
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  await fireEvent.click(options);
  expect(screen.queryByRole('button', { name: 'Always for this project' })).toBeNull();
  await fireEvent.click(options);
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(document.activeElement).toBe(options));
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(view.config.setIslandView).toHaveBeenLastCalledWith('compact'));
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
});
test('expanded permission has the same explicit Always menu, visible patterns and live removal guard', async () => {
  const initial = state();

  required(initial.permissions[0]).save = ['git *', '/very/long/project/path/**'];

  const view = mount({}, initial);

  await expand();

  const options = screen.getByRole('button', { name: 'More approval options' });

  await fireEvent.pointerEnter(options.closest('.approval-options') as HTMLElement);

  const staleAlways = await screen.findByRole('button', { name: 'Always for this project' });

  expect(
    (screen.getByRole('textbox', { name: 'Save bash rules in this OpenCode Project' }) as HTMLTextAreaElement).value,
  ).toBe('git * · /very/long/project/path/**');
  expect(screen.getByText('Save bash rules in this OpenCode Project')).toBeTruthy();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(document.activeElement).toBe(options));
  expect(screen.getByRole('navigation', { name: 'Sessions' })).toBeTruthy();
  await fireEvent.click(options);
  view.setState({ ...initial, permissions: [] });
  native.handlers.get('island:changed')?.();
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Allow once' })).toBeNull());
  await fireEvent.click(staleAlways);
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  view.setState(initial);
  native.handlers.get('island:changed')?.();
  await fireEvent.click(await screen.findByRole('button', { name: 'More approval options' }));
  await fireEvent.click(screen.getByRole('button', { name: 'Always for this project' }));
  expect(view.config.islandReplyPermission).toHaveBeenCalledExactlyOnceWith('pending', 'perm_1', 'always', 0);
});
