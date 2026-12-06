import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { expect, test, vi } from 'vitest';
import type { IslandState } from '$src/types/island.js';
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

test('browser mode has no native reads/listeners and late listener registrations are disposed', async () => {
  native.isTauri.mockReturnValue(false);

  const browser = mount();

  await tick();
  expect(native.listen).not.toHaveBeenCalled();
  expect(browser.config.getIslandState).not.toHaveBeenCalled();
  browser.unmount();
  native.isTauri.mockReturnValue(true);

  const finish: (() => void)[] = [];

  native.listen.mockImplementation((name: string, handler: () => void) => {
    native.handlers.set(name, handler);
    return new Promise<() => void>((resolve) => {
      finish.push(() => resolve(() => native.unlisten(name)));
    });
  });

  const view = mount();

  await tick();
  view.unmount();
  native.handlers.get('island:pointer-enter')?.();
  native.handlers.get('island:pointer-leave')?.();
  for (const register of finish) register();
  await waitFor(() => expect(native.unlisten).toHaveBeenCalledTimes(5));
  expect(native.unlisten).toHaveBeenCalledWith('island:pointer-enter');
  expect(native.unlisten).toHaveBeenCalledWith('island:pointer-leave');
  expect(view.config.getIslandState).not.toHaveBeenCalled();
  expect(view.config.setIslandView).not.toHaveBeenCalled();
});
test('continuous invalidations flush on the first bounded deadline and serialize dirty reads without polling', async () => {
  const view = mount();

  await screen.findByText('1 pending');

  const previous = view.config.getIslandState.mock.calls.length;
  let finish!: (value: IslandState) => void;

  view.config.getIslandState.mockImplementationOnce(
    () =>
      new Promise<IslandState>((resolve) => {
        finish = resolve;
      }),
  );
  vi.useFakeTimers();

  try {
    for (let index = 0; index < 8; index += 1) {
      native.handlers.get('island:changed')?.();
      await vi.advanceTimersByTimeAsync(80);
      if (index === 2) expect(view.config.getIslandState).toHaveBeenCalledTimes(previous + 1);
    }

    expect(view.config.getIslandState).toHaveBeenCalledTimes(previous + 1);
    await vi.advanceTimersByTimeAsync(200);
    finish(state());
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(view.config.getIslandState).toHaveBeenCalledTimes(previous + 2);
    await vi.advanceTimersByTimeAsync(1000);
    expect(view.config.getIslandState).toHaveBeenCalledTimes(previous + 2);
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
test.each([
  { code: 'conflict', message: 'Message ID already exists' },
  {
    code: 'configuration_failed',
    message: 'opencode island: API HTTP 409; write may have been accepted; do not retry.',
  },
])(
  '409 is never success: keeps draft/ID and requires another explicit refresh after conflict ($code)',
  async (failure) => {
    const islandSend = vi.fn().mockRejectedValue(failure);
    const view = mount({ islandSend });

    await expand();
    await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), { target: { value: 'Original draft' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await screen.findByText(
      'Message ID conflict (409). Refresh and check the session before retrying. Your draft and message ID are kept.',
    );
    expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('Original draft');
    expect((screen.getByRole('button', { name: 'Retry same message' }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.click(screen.getByRole('button', { name: 'Retry same message' }));
    expect(islandSend).toHaveBeenCalledOnce();
    await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
    await waitFor(() =>
      expect((screen.getByRole('button', { name: 'Retry same message' }) as HTMLButtonElement).disabled).toBe(false),
    );
    expect(view.config.refreshIsland).toHaveBeenCalledOnce();
    expect(islandSend).toHaveBeenCalledOnce();
    await fireEvent.click(screen.getByRole('button', { name: 'Retry same message' }));
    await waitFor(() => expect(islandSend).toHaveBeenCalledTimes(2));
    expect(islandSend.mock.calls[1]).toEqual(islandSend.mock.calls[0]);
    await waitFor(() =>
      expect((screen.getByRole('button', { name: 'Retry same message' }) as HTMLButtonElement).disabled).toBe(true),
    );
    expect((screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('Original draft');
  },
);
test('compact activity animates only connected enabled running snapshots and questions stay a full-form hint', async () => {
  const initial = { ...state(), permissions: [] };
  const view = mount({}, initial);

  await screen.findByRole('button', { name: 'Show quick area' });
  await screen.findByText('1 running');
  expect(screen.queryByText('MOM')).toBeNull();

  const activity = view.container.querySelector('.activity');

  expect(activity?.getAttribute('data-running')).toBe('true');
  expect(view.container.querySelector('main')?.getAttribute('data-state')).toBe('running');
  view.setState({ ...initial, sessions: initial.sessions.map((session) => ({ ...session, status: 'idle' })) });
  native.handlers.get('island:changed')?.();
  await screen.findByText('0 running');
  expect(activity?.getAttribute('data-running')).toBe('false');
  expect(view.container.querySelector('main')?.getAttribute('data-state')).toBe('idle');
  view.setState({ ...initial, connection: 'error' });
  native.handlers.get('island:changed')?.();
  await screen.findByText('Connection unavailable');
  expect(activity?.getAttribute('data-running')).toBe('false');
  view.setState({ ...initial, enabled: false });
  native.handlers.get('island:changed')?.();
  await screen.findByText('Disabled');
  expect(activity?.getAttribute('data-running')).toBe('false');
  view.setState({
    ...initial,
    questions: [{ id: 'q_1', sessionId: 'child', title: 'Choose mode', answerable: true, fields: [] }],
  });
  native.handlers.get('island:changed')?.();
  await screen.findByText('1 pending');
  expect(screen.getByText('Open the island to answer pending questions.')).toBeTruthy();
  expect(screen.queryByText('Choose mode')).toBeNull();
  expect(view.container.querySelector('main')?.classList.contains('compact-attention')).toBe(false);
  expect(view.config.islandMessages).not.toHaveBeenCalled();
});
test('compact has no branding or extra right controls; hover peeks without chat and leave returns to compact', async () => {
  const initial = state();
  const view = mount({}, initial);
  const header = await screen.findByRole('button', { name: 'Show quick area' });

  await screen.findByText('1 pending');
  expect(screen.queryByText('MOM')).toBeNull();
  expect(screen.queryByText('OpenCode')).toBeNull();
  expect(screen.queryByRole('navigation', { name: 'Sessions' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Allow once' })).toBeNull();
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
  expect(view.container.querySelector('main')?.getAttribute('style')).toContain('--compact-width: 292px');

  const status = screen.getByRole('button', { name: 'Session status · Show quick area' });

  expect(status.getAttribute('aria-describedby')).toBe('compact-status-hint compact-counts-hint compact-pending-hint');
  expect(header.querySelector('.wing-label')?.textContent).toBe('Running');
  expect(header.querySelector('.wing-count')?.textContent).toBe('1');
  expect(view.container.querySelectorAll('.compact-lane button')).toHaveLength(1);
  expect(
    view.container.querySelectorAll('.compact-lane svg, .compact-lane .pending-badge, .question-badge'),
  ).toHaveLength(0);
  expect(view.container.querySelectorAll('.activity')).toHaveLength(1);
  expect(view.container.querySelector('#compact-pending-hint')?.textContent).toBe('1 pending');
  expect(view.config.setIslandView).not.toHaveBeenCalled();
  await peek();
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  expect(view.container.querySelector('main')?.getAttribute('style')).toContain('--compact-width: 400px');
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  await fireEvent.pointerLeave(screen.getByRole('main', { name: 'Sessions' }));
  await waitFor(() => expect(view.config.setIslandView).toHaveBeenLastCalledWith('compact'));
  expect(screen.queryByRole('button', { name: 'Allow once' })).toBeNull();
  expect(screen.getByText('1 pending')).toBeTruthy();
});
test('100+ pending requests reuse the single activity visual and retain accessible count without expansion', async () => {
  const initial = state();

  initial.permissions = Array.from({ length: 105 }, (_, index) => ({
    ...required(initial.permissions[0]),
    id: `perm_${index}`,
  }));

  const view = mount({}, initial);

  await screen.findByText('105 pending');
  expect(view.container.querySelector('.activity')?.classList.contains('pending')).toBe(true);
  expect(view.container.querySelectorAll('.activity')).toHaveLength(1);
  expect(view.container.querySelector('.compact-status .pending-badge')).toBeNull();
  expect(view.container.querySelector('#compact-pending-hint')?.textContent).toBe('105 pending');
  expect(view.config.setIslandView).not.toHaveBeenCalled();
  expect(view.config.islandMessages).not.toHaveBeenCalled();
});
test.each(['Show quick area', 'Session status · Show quick area'])(
  'compact click on %s requests only peek with a single four-bar visual and no chat',
  async (control) => {
    const view = mount({}, { ...state(), permissions: [] });

    await screen.findByText('1 running');
    expect(view.container.querySelector('.compact-left .wing-label')?.textContent).toBe('Running');
    expect(view.container.querySelector('.compact-left .wing-count')?.textContent).toBe('1');
    expect(screen.queryByText('MOM')).toBeNull();
    expect(view.container.querySelectorAll('.compact-lane button')).toHaveLength(1);
    expect(view.container.querySelectorAll('.compact-lane .activity')).toHaveLength(1);
    expect(view.container.querySelectorAll('.compact-lane .activity i')).toHaveLength(4);
    expect(view.container.querySelectorAll('.compact-header svg')).toHaveLength(0);
    await fireEvent.click(screen.getByRole('button', { name: control }));
    await screen.findByRole('region', { name: 'Quick area' });
    expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    expect(screen.getAllByRole('button', { name: 'Expand sessions' })).toHaveLength(1);
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  },
);
test.each([true, false])(
  'the exposed compact center receives pointer move with permissions=%s and peeks without reads or focus',
  async (pending) => {
    const initial = { ...state(), permissions: pending ? state().permissions : [] };
    const view = mount({}, initial);

    await screen.findByText('1 running');

    const main = screen.getByRole('main', { name: 'Sessions' });
    const active = document.activeElement;
    const reads = view.config.getIslandState.mock.calls.length;
    const gap = main.querySelector('.notch-gap') as HTMLElement;

    expect(gap.getAttribute('aria-hidden')).toBe('true');
    expect(gap.querySelector('button, input, textarea, [tabindex]')).toBeNull();
    vi.useFakeTimers();

    try {
      await fireEvent.pointerMove(main, { clientX: 146, clientY: 16 });
      await vi.advanceTimersByTimeAsync(60);
      await fireEvent.pointerMove(main, { clientX: 147, clientY: 16 });
      await vi.advanceTimersByTimeAsync(39);
      expect(view.config.setIslandView).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      await tick();
      expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
      expect(main.dataset['view']).toBe('peek');
      expect(document.activeElement).toBe(active);
      expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
      expect(view.config.islandMessages).not.toHaveBeenCalled();
      expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
      await fireEvent.pointerLeave(main);
      await vi.advanceTimersByTimeAsync(179);
      expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
      await vi.advanceTimersByTimeAsync(1);
      await tick();
      expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['compact']]);
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  },
);
test('center pointer activation opens only peek and internal wing crossings cannot cancel the main hover deadline', async () => {
  const view = mount();

  await screen.findByText('1 pending');

  const main = screen.getByRole('main', { name: 'Sessions' });
  const shell = main.querySelector('.compact-shell') as HTMLElement;
  const left = main.querySelector('.compact-left') as HTMLElement;

  await fireEvent.pointerUp(main.querySelector('.notch-gap') as HTMLElement, { pointerType: 'touch' });
  await screen.findByRole('button', { name: 'Expand sessions' });
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  native.handlers.get('island:collapsed')?.();
  await tick();
  view.config.setIslandView.mockClear();
  vi.useFakeTimers();

  try {
    await fireEvent.pointerEnter(main);
    await vi.advanceTimersByTimeAsync(50);
    await fireEvent.pointerLeave(left);
    await fireEvent.pointerLeave(shell);
    await fireEvent.pointerMove(main, { clientX: 146, clientY: 16 });
    await vi.advanceTimersByTimeAsync(50);
    await tick();
    expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
test.each(['Enter', ' '])(
  'native %s activation opens peek first and only its disclosure opens sessions',
  async (key) => {
    const view = mount();

    await screen.findByText('1 pending');

    const status = screen.getByRole('button', { name: 'Session status · Show quick area' });

    status.focus();
    await fireEvent.keyDown(status, { key });
    await fireEvent.keyUp(status, { key });
    // jsdom does not synthesize the native keyboard click; Chrome proof covers the default action.
    await fireEvent.click(status, { detail: 0 });
    await screen.findByRole('button', { name: 'Expand sessions' });
    expect(document.activeElement).toBe(status);
    expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    expect(view.config.islandMessages).not.toHaveBeenCalled();

    const disclosure = screen.getByRole('button', { name: 'Expand sessions' });

    disclosure.focus();
    await fireEvent.keyDown(disclosure, { key });
    await fireEvent.keyUp(disclosure, { key });
    expect(view.config.setIslandView).not.toHaveBeenCalledWith('expanded');
    await fireEvent.click(disclosure, { detail: 0 });
    await screen.findByRole('navigation', { name: 'Sessions' });
    expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['expanded']]);
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  },
);
test('keyboard focus and compact click reveal semantic sibling controls without selecting or authorizing', async () => {
  const view = mount();

  await screen.findByText('1 pending');

  const details = await screen.findByRole('button', { name: 'Show quick area' });

  expect(details.getAttribute('aria-expanded')).toBe('false');
  expect(details.getAttribute('aria-controls')).toBe('compact-permission-details');
  expect(screen.getByRole('button', { name: 'Show quick area' }).getAttribute('aria-controls')).toBe(
    'compact-permission-details',
  );
  details.focus();
  await screen.findByRole('button', { name: 'Allow once' });
  expect(document.activeElement).toBe(details);
  expect(details.getAttribute('aria-expanded')).toBe('true');

  const allow = screen.getByRole('button', { name: 'Allow once' });
  const reject = screen.getByRole('button', { name: 'Reject' });

  expect(allow.parentElement?.closest('button')).toBeNull();
  expect(reject.parentElement?.closest('button')).toBeNull();
  allow.focus();
  await tick();
  await fireEvent.pointerLeave(screen.getByRole('main', { name: 'Sessions' }));
  await new Promise((resolve) => setTimeout(resolve, 260));
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  allow.blur();
  await waitFor(() => expect(view.config.setIslandView).toHaveBeenLastCalledWith('compact'));
  await fireEvent.click(details);
  await screen.findByRole('button', { name: 'Allow once' });
  expect(details.getAttribute('aria-expanded')).toBe('true');
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
});
test('peek readback failure preserves compact and pending request; compact click can retry without writes', async () => {
  const view = mount({
    setIslandView: vi.fn().mockRejectedValueOnce(new Error('Resize failed')).mockResolvedValue(undefined),
  });
  const details = await screen.findByRole('button', { name: 'Show quick area' });

  await fireEvent.pointerEnter(screen.getByRole('main', { name: 'Sessions' }));
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'Session status · Show quick area' }).getAttribute('title')).toBe(
      'Resize failed',
    ),
  );
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
  expect(details.getAttribute('aria-expanded')).toBe('false');
  expect(screen.queryByRole('button', { name: 'Allow once' })).toBeNull();
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  await fireEvent.click(details);
  await screen.findByRole('button', { name: 'Allow once' });
  expect(view.config.setIslandView).toHaveBeenCalledTimes(2);
  expect(view.config.islandMessages).not.toHaveBeenCalled();
});
test('late peek readback after pointer leave returns native view to compact without reading messages', async () => {
  let finish!: () => void;
  const setIslandView = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue(undefined);
  const view = mount({ setIslandView });

  await screen.findByRole('button', { name: 'Show quick area' });

  const compact = screen.getByRole('main', { name: 'Sessions' });

  await fireEvent.pointerEnter(compact);
  await waitFor(() => expect(setIslandView).toHaveBeenCalledExactlyOnceWith('peek'));
  await fireEvent.pointerLeave(compact);
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
  finish();
  await waitFor(() => expect(setIslandView).toHaveBeenLastCalledWith('compact'));
  expect(setIslandView.mock.calls).toEqual([['peek'], ['compact']]);
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
});
test('resize pointer leave retains the 180 ms grace period so entering the new peek body does not collapse it', async () => {
  let finish!: () => void;
  const setIslandView = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue(undefined);
  const view = mount({ setIslandView });

  await screen.findByText('1 pending');

  const shell = screen.getByRole('main', { name: 'Sessions' });

  await fireEvent.pointerEnter(shell);
  await waitFor(() => expect(setIslandView).toHaveBeenCalledExactlyOnceWith('peek'));
  vi.useFakeTimers();

  try {
    await fireEvent.pointerLeave(shell);
    finish();
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('peek');
    await vi.advanceTimersByTimeAsync(179);
    expect(setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    await fireEvent.pointerEnter(shell);
    await vi.advanceTimersByTimeAsync(200);
    expect(setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
test('compact click during pending hover resize stays peek; only its explicit disclosure opens expanded', async () => {
  let finish!: () => void;
  const setIslandView = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue(undefined);
  const view = mount({ setIslandView });

  await screen.findByRole('button', { name: 'Show quick area' });
  await fireEvent.pointerEnter(screen.getByRole('main', { name: 'Sessions' }));
  await waitFor(() => expect(setIslandView).toHaveBeenCalledExactlyOnceWith('peek'));

  const header = screen.getByRole('button', { name: 'Show quick area' });

  expect(header.getAttribute('aria-busy')).toBe('true');
  await fireEvent.click(header);
  await fireEvent.focusIn(header);
  finish();
  await screen.findByRole('button', { name: 'Allow once' });
  expect(setIslandView.mock.calls).toEqual([['peek']]);
  expect(view.config.islandMessages).not.toHaveBeenCalled();

  const disclosure = screen.getByRole('button', { name: 'Expand sessions' });

  await fireEvent.pointerEnter(disclosure);
  await new Promise((resolve) => setTimeout(resolve, 140));
  expect(setIslandView.mock.calls).toEqual([['peek']]);
  await fireEvent.click(disclosure);
  await screen.findByRole('navigation', { name: 'Sessions' });
  expect(setIslandView.mock.calls).toEqual([['peek'], ['expanded']]);
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
});
test('late header hover/focus during explicit expanded resize cannot replace the expanded request', async () => {
  const view = mount();

  await peek();

  let finish!: () => void;

  view.config.setIslandView.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );

  const shell = screen.getByRole('main', { name: 'Sessions' });

  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));
  await fireEvent.pointerEnter(shell);
  await fireEvent.focusIn(screen.getByRole('button', { name: 'Show quick area' }));
  native.handlers.get('island:pointer-enter')?.();
  native.handlers.get('island:pointer-leave')?.();
  await new Promise((resolve) => setTimeout(resolve, 130));
  expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['expanded']]);
  finish();
  await screen.findByRole('navigation', { name: 'Sessions' });
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('expanded');
  expect(view.config.setIslandView).toHaveBeenLastCalledWith('expanded');
});
test.each([
  [0, 0, 320, 48],
  [180, 32, 292, 32],
  [300, 24, 412, 28],
  [40, 40, 200, 40],
])(
  'compact matches authoritative native geometry (%s notch / %s inset)',
  async (notchWidth, topInset, width, height) => {
    const view = mount({}, { ...state(), notchWidth, topInset });

    await screen.findByText('1 pending');

    const main = view.container.querySelector('main') as HTMLElement;

    expect(main.style.getPropertyValue('--compact-width')).toBe(`${width}px`);
    expect(main.style.getPropertyValue('--compact-height')).toBe(`${height}px`);
    expect(main.dataset['view']).toBe('compact');
    expect(view.config.setIslandView).not.toHaveBeenCalled();

    if (notchWidth && topInset) {
      expect(main.querySelector(':scope > .notch-gap')).toBeNull();

      const gap = main.querySelector('.notch-gap') as HTMLElement;

      expect(gap.previousElementSibling?.classList.contains('compact-left')).toBe(true);
      expect(gap.nextElementSibling?.classList.contains('compact-lane')).toBe(true);
      expect(gap.getAttribute('aria-hidden')).toBe('true');
      expect(gap.children).toHaveLength(0);
    }
  },
);
test('hover without permissions reveals only cached quick status, body Refresh and question hint; disclosure click reads chat', async () => {
  const initial = {
    ...state(),
    permissions: [],
    questions: [{ id: 'q_1', sessionId: 'child', title: 'Private full form', answerable: true, fields: [] }],
  };
  const view = mount({}, initial);

  await screen.findByText('1 pending');

  const active = document.activeElement;
  const reads = view.config.getIslandState.mock.calls.length;

  await fireEvent.pointerEnter(screen.getByRole('main', { name: 'Sessions' }));

  const quick = await screen.findByRole('region', { name: 'Quick area' });

  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  expect(within(quick).getByRole('status').textContent).toBe('1 running');
  expect(within(quick).getByText('Open the island to answer pending questions.')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Refresh' })).toBeTruthy();
  expect(screen.queryByText('Private full form')).toBeNull();
  expect(screen.queryByRole('textbox', { name: 'Message' })).toBeNull();
  expect(screen.queryByRole('navigation', { name: 'Sessions' })).toBeNull();
  expect(document.activeElement).toBe(active);
  expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(view.config.islandReplyQuestion).not.toHaveBeenCalled();

  const disclosure = screen.getByRole('button', { name: 'Expand sessions' });

  await fireEvent.pointerEnter(disclosure);
  await fireEvent.click(view.container.querySelector('.compact-header') as HTMLElement);
  await new Promise((resolve) => setTimeout(resolve, 140));
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(within(quick).getByRole('button', { name: 'Refresh' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Open sessions' })).toBeNull();
  await fireEvent.click(disclosure);
  await screen.findByRole('navigation', { name: 'Sessions' });
  await waitFor(() => expect(view.config.islandMessages).toHaveBeenCalledWith('child', 0));
  expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['expanded']]);
});
test('pending arrival stays compact; short hover and teardown cancel the 100 ms entry timer', async () => {
  const view = mount({}, { ...state(), permissions: [] });

  await screen.findByText('1 running');
  view.setState(state());
  native.handlers.get('island:changed')?.();
  await screen.findByText('1 pending');
  expect(view.config.setIslandView).not.toHaveBeenCalled();
  expect(screen.queryByRole('button', { name: 'Allow once' })).toBeNull();
  vi.useFakeTimers();

  try {
    const compact = screen.getByRole('main', { name: 'Sessions' });

    await fireEvent.pointerEnter(compact);
    await vi.advanceTimersByTimeAsync(99);
    expect(view.config.setIslandView).not.toHaveBeenCalled();
    await fireEvent.pointerLeave(compact);
    await vi.advanceTimersByTimeAsync(200);
    expect(view.config.setIslandView).not.toHaveBeenCalled();
    await fireEvent.pointerEnter(compact);
    view.unmount();
    await vi.advanceTimersByTimeAsync(200);
    expect(view.config.setIslandView).not.toHaveBeenCalled();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
  }
});
test('focus without permissions still opens general peek when pointer leaves during the entry delay', async () => {
  const view = mount({}, { ...state(), permissions: [] });
  const details = await screen.findByRole('button', { name: 'Show quick area' });

  details.focus();
  await fireEvent.pointerLeave(screen.getByRole('main', { name: 'Sessions' }));
  await screen.findByRole('region', { name: 'Quick area' });
  expect(document.activeElement).toBe(details);
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  details.blur();
  await waitFor(() => expect(view.config.setIslandView).toHaveBeenLastCalledWith('compact'));
});
test.each(['collapse', 'unmount'])('late peek cannot revive UI after authoritative %s', async (end) => {
  let finish!: () => void;
  const setIslandView = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue(undefined);
  const view = mount({ setIslandView });

  await screen.findByText('1 pending');
  await fireEvent.pointerEnter(screen.getByRole('main', { name: 'Sessions' }));
  await waitFor(() => expect(setIslandView).toHaveBeenCalledExactlyOnceWith('peek'));

  if (end === 'unmount') view.unmount();
  else native.handlers.get('island:collapsed')?.();

  finish();
  await tick();

  if (end === 'unmount') expect(setIslandView).toHaveBeenCalledOnce();
  else {
    expect(setIslandView.mock.calls).toEqual([['peek']]);
    expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
    expect(screen.queryByRole('button', { name: 'Allow once' })).toBeNull();
  }

  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
});
test('local blur/leave protects busy peek, but authoritative collapse wins and never retries or cancels its reply', async () => {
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
  await fireEvent.click(screen.getByRole('button', { name: 'Allow once' }));
  await fireEvent.pointerLeave(screen.getByRole('main', { name: 'Sessions' }));
  await fireEvent.blur(window);
  await new Promise((resolve) => setTimeout(resolve, 210));
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('peek');
  expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
  native.handlers.get('island:collapsed')?.();
  await tick();
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
  finish();
  await waitFor(() => expect(view.config.refreshIsland).toHaveBeenCalledOnce());
  expect(view.config.islandReplyPermission).toHaveBeenCalledExactlyOnceWith('pending', 'perm_1', 'once', 0);
  expect(view.config.islandCancelQuestion).not.toHaveBeenCalled();
  expect(view.config.islandInterrupt).not.toHaveBeenCalled();
  expect(view.config.islandMessages).not.toHaveBeenCalled();
});
test.each([true, false])(
  'native hover alone with permissions=%s opens at 100 ms and leaves at 180 ms without reads, writes or focus',
  async (pending) => {
    const view = mount({}, { ...state(), permissions: pending ? state().permissions : [] });

    await screen.findByText('1 running');

    const enter = native.handlers.get('island:pointer-enter');
    const leave = native.handlers.get('island:pointer-leave');

    expect(enter).toBeTypeOf('function');
    expect(leave).toBeTypeOf('function');

    const reads = view.config.getIslandState.mock.calls.length;
    const active = document.activeElement;
    const main = screen.getByRole('main', { name: 'Sessions' });

    await fireEvent.blur(window);
    vi.useFakeTimers();

    try {
      enter?.();
      await vi.advanceTimersByTimeAsync(60);
      enter?.();
      await vi.advanceTimersByTimeAsync(39);
      expect(view.config.setIslandView).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      await tick();
      expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
      expect(main.dataset['view']).toBe('peek');
      enter?.();
      await fireEvent.blur(window);
      await vi.advanceTimersByTimeAsync(500);
      expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
      leave?.();
      await vi.advanceTimersByTimeAsync(179);
      expect(main.dataset['view']).toBe('peek');
      expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
      await vi.advanceTimersByTimeAsync(1);
      await tick();
      expect(main.dataset['view']).toBe('compact');
      expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['compact']]);
      expect(document.activeElement).toBe(active);
      expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
      expect(view.config.refreshIsland).not.toHaveBeenCalled();
      expect(view.config.islandMessages).not.toHaveBeenCalled();

      for (const mutation of [
        view.config.islandSend,
        view.config.islandReplyPermission,
        view.config.islandReplyQuestion,
        view.config.islandCancelQuestion,
        view.config.islandInterrupt,
      ])
        expect(mutation).not.toHaveBeenCalled();
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  },
);
test.each(['native', 'dom'] as const)(
  '%s leave cannot cancel entry or compact while the other hover source remains inside',
  async (firstLeave) => {
    const view = mount();

    await screen.findByText('1 pending');

    const main = screen.getByRole('main', { name: 'Sessions' });

    vi.useFakeTimers();

    try {
      native.handlers.get('island:pointer-enter')?.();
      await vi.advanceTimersByTimeAsync(60);
      await fireEvent.pointerEnter(main);

      if (firstLeave === 'native') native.handlers.get('island:pointer-leave')?.();
      else await fireEvent.pointerLeave(main);

      await vi.advanceTimersByTimeAsync(39);
      expect(view.config.setIslandView).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      await tick();
      expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
      await vi.advanceTimersByTimeAsync(400);
      expect(main.dataset['view']).toBe('peek');

      if (firstLeave === 'native') await fireEvent.pointerLeave(main);
      else native.handlers.get('island:pointer-leave')?.();

      await vi.advanceTimersByTimeAsync(179);
      expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
      await vi.advanceTimersByTimeAsync(1);
      await tick();
      expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['compact']]);
      expect(view.config.getIslandState).toHaveBeenCalledOnce();
      expect(view.config.islandMessages).not.toHaveBeenCalled();
      expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  },
);
test('DOM leave during native peek resize cannot shrink the connected native hover surface', async () => {
  let finish!: () => void;
  const view = mount({
    setIslandView: vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise<void>((resolve) => {
            finish = resolve;
          }),
      )
      .mockResolvedValue(undefined),
  });

  await screen.findByText('1 pending');

  const main = screen.getByRole('main', { name: 'Sessions' });

  vi.useFakeTimers();

  try {
    native.handlers.get('island:pointer-enter')?.();
    await fireEvent.pointerEnter(main);
    await vi.advanceTimersByTimeAsync(100);
    await fireEvent.pointerLeave(main);
    await vi.advanceTimersByTimeAsync(250);
    finish();
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    await vi.advanceTimersByTimeAsync(400);
    expect(main.dataset['view']).toBe('peek');
    expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    native.handlers.get('island:pointer-leave')?.();
    await vi.advanceTimersByTimeAsync(180);
    expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['compact']]);
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
test.each(['menu', 'focus'] as const)('native leave retains %s protection until it is released', async (protection) => {
  const initial = state();

  required(initial.permissions[0]).save = ['git *'];

  const view = mount({}, initial);

  await screen.findByText('1 pending');

  const main = screen.getByRole('main', { name: 'Sessions' });

  vi.useFakeTimers();

  try {
    native.handlers.get('island:pointer-enter')?.();
    await vi.advanceTimersByTimeAsync(100);
    await tick();

    const control = screen.getByRole('button', {
      name: protection === 'menu' ? 'More approval options' : 'Show quick area',
    });

    if (protection === 'menu') await fireEvent.click(control);
    else {
      control.focus();
      await tick();
    }

    native.handlers.get('island:pointer-leave')?.();
    await vi.advanceTimersByTimeAsync(400);
    expect(main.dataset['view']).toBe('peek');
    expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');

    if (protection === 'menu') await fireEvent.click(control);
    else {
      control.blur();
      await tick();
    }

    await vi.advanceTimersByTimeAsync(179);
    expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    await vi.advanceTimersByTimeAsync(1);
    await tick();
    expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['compact']]);
    expect(view.config.getIslandState).toHaveBeenCalledOnce();
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
test('native leave preserves a busy reply and checking readback, then shrinks only after confirmation', async () => {
  let finishReply!: () => void;
  let finishRead!: (value: IslandState) => void;
  const view = mount({
    islandReplyPermission: vi.fn().mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          finishReply = resolve;
        }),
    ),
  });

  await screen.findByText('1 pending');
  view.config.getIslandState.mockImplementationOnce(
    () =>
      new Promise<IslandState>((resolve) => {
        finishRead = resolve;
      }),
  );

  const main = screen.getByRole('main', { name: 'Sessions' });

  vi.useFakeTimers();

  try {
    native.handlers.get('island:pointer-enter')?.();
    await vi.advanceTimersByTimeAsync(100);
    await tick();
    await fireEvent.click(screen.getByRole('button', { name: 'Allow once' }));
    native.handlers.get('island:pointer-leave')?.();
    await vi.advanceTimersByTimeAsync(400);
    expect(main.dataset['view']).toBe('peek');
    expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    finishReply();
    await vi.advanceTimersByTimeAsync(0);
    expect(view.config.refreshIsland).toHaveBeenCalledOnce();
    expect(view.config.getIslandState).toHaveBeenCalledTimes(2);
    expect(screen.getByRole('region', { name: 'Permission requested' }).getAttribute('aria-busy')).toBe('true');
    await vi.advanceTimersByTimeAsync(400);
    expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    finishRead({ ...state(), permissions: [] });
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    await vi.advanceTimersByTimeAsync(179);
    expect(main.dataset['view']).toBe('peek');
    await vi.advanceTimersByTimeAsync(1);
    await tick();
    expect(main.dataset['view']).toBe('compact');
    expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['compact']]);
    expect(view.config.islandReplyPermission).toHaveBeenCalledExactlyOnceWith('pending', 'perm_1', 'once', 0);
    expect(view.config.islandMessages).not.toHaveBeenCalled();
    expect(view.config.islandInterrupt).not.toHaveBeenCalled();
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
test.each(['timer', 'resize'] as const)(
  'authoritative collapse clears both hover sources and beats pending native %s',
  async (pending) => {
    let finish!: () => void;
    const setIslandView = vi.fn().mockResolvedValue(undefined);

    if (pending === 'resize')
      setIslandView.mockImplementationOnce(
        () =>
          new Promise<void>((resolve) => {
            finish = resolve;
          }),
      );

    const view = mount({ setIslandView });

    await screen.findByText('1 pending');

    const main = screen.getByRole('main', { name: 'Sessions' });

    vi.useFakeTimers();

    try {
      native.handlers.get('island:pointer-enter')?.();
      await fireEvent.pointerEnter(main);
      await vi.advanceTimersByTimeAsync(pending === 'timer' ? 99 : 100);
      native.handlers.get('island:collapsed')?.();
      await tick();
      expect(main.dataset['view']).toBe('compact');
      if (pending === 'resize') finish();
      await vi.advanceTimersByTimeAsync(500);
      await tick();
      expect(main.dataset['view']).toBe('compact');
      expect(view.config.setIslandView.mock.calls).toEqual(pending === 'timer' ? [] : [['peek']]);
      await fireEvent.pointerMove(main);
      await vi.advanceTimersByTimeAsync(100);
      expect(view.config.setIslandView).toHaveBeenLastCalledWith('peek');
      await fireEvent.pointerLeave(main);
      await vi.advanceTimersByTimeAsync(180);
      expect(view.config.setIslandView).toHaveBeenLastCalledWith('compact');
      native.handlers.get('island:pointer-enter')?.();
      await vi.advanceTimersByTimeAsync(100);
      expect(main.dataset['view']).toBe('peek');
      native.handlers.get('island:pointer-leave')?.();
      await vi.advanceTimersByTimeAsync(180);
      expect(main.dataset['view']).toBe('compact');
      expect(view.config.islandMessages).not.toHaveBeenCalled();
      expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  },
);
test('expanded ignores native hover without automatic view, reads, messages or focus changes', async () => {
  const view = mount();

  await expand();

  const reads = view.config.getIslandState.mock.calls.length;
  const messagesRead = view.config.islandMessages.mock.calls.length;
  const active = document.activeElement;

  vi.useFakeTimers();

  try {
    for (let index = 0; index < 3; index += 1) {
      native.handlers.get('island:pointer-enter')?.();
      native.handlers.get('island:pointer-leave')?.();
    }

    await vi.advanceTimersByTimeAsync(500);
    expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('expanded');
    expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['expanded']]);
    expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
    expect(view.config.islandMessages).toHaveBeenCalledTimes(messagesRead);
    expect(view.config.refreshIsland).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(active);
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
test.each(['timer', 'resize'] as const)(
  'disabled snapshot cancels pending %s and ignores both hover sources',
  async (pending) => {
    let finish!: () => void;
    const setIslandView = vi.fn().mockResolvedValue(undefined);

    if (pending === 'resize')
      setIslandView.mockImplementationOnce(
        () =>
          new Promise<void>((resolve) => {
            finish = resolve;
          }),
      );

    const view = mount({ setIslandView });

    await screen.findByText('1 pending');

    const main = screen.getByRole('main', { name: 'Sessions' });

    vi.useFakeTimers();

    try {
      view.setState({ ...state(), enabled: false });
      native.handlers.get('island:changed')?.();
      if (pending === 'timer') await vi.advanceTimersByTimeAsync(150);
      native.handlers.get('island:pointer-enter')?.();
      await fireEvent.pointerEnter(main);
      await vi.advanceTimersByTimeAsync(pending === 'timer' ? 50 : 200);
      if (pending === 'resize') finish();
      await vi.advanceTimersByTimeAsync(0);
      await tick();
      native.handlers.get('island:pointer-enter')?.();
      native.handlers.get('island:pointer-leave')?.();
      await fireEvent.pointerMove(main);
      await vi.advanceTimersByTimeAsync(300);
      expect(main.dataset['view']).toBe('compact');
      expect(view.config.setIslandView.mock.calls).toEqual(pending === 'timer' ? [] : [['peek']]);
      view.setState(state());
      native.handlers.get('island:changed')?.();
      await vi.advanceTimersByTimeAsync(200);
      await vi.advanceTimersByTimeAsync(300);
      expect(main.dataset['view']).toBe('compact');
      native.handlers.get('island:pointer-enter')?.();
      await vi.advanceTimersByTimeAsync(100);
      expect(main.dataset['view']).toBe('peek');
      expect(view.config.islandMessages).not.toHaveBeenCalled();
      expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  },
);
test.each(['timer', 'resize'] as const)('teardown ignores retained native callbacks and late %s', async (pending) => {
  let finish!: () => void;
  const view = mount({
    setIslandView: vi.fn().mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    ),
  });

  await screen.findByText('1 pending');

  const enter = native.handlers.get('island:pointer-enter');
  const leave = native.handlers.get('island:pointer-leave');
  const reads = view.config.getIslandState.mock.calls.length;

  vi.useFakeTimers();

  try {
    enter?.();
    await vi.advanceTimersByTimeAsync(pending === 'timer' ? 99 : 100);
    view.unmount();
    enter?.();
    leave?.();
    if (pending === 'resize') finish();
    await vi.advanceTimersByTimeAsync(500);
    expect(view.config.setIslandView).toHaveBeenCalledTimes(pending === 'timer' ? 0 : 1);
    expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
    expect(view.config.refreshIsland).not.toHaveBeenCalled();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
    expect(native.unlisten).toHaveBeenCalledTimes(5);
  } finally {
    vi.useRealTimers();
  }
});
test('pointer registrations finish before the initial snapshot read and pre-read native entry cannot revive a disabled island', async () => {
  const finish: (() => void)[] = [];

  native.listen.mockImplementation((name: string, handler: () => void) => {
    native.handlers.set(name, handler);
    return new Promise<() => void>((resolve) => {
      finish.push(() => resolve(() => native.unlisten(name)));
    });
  });

  const view = mount({}, { ...state(), enabled: false });

  await tick();
  expect(native.listen).toHaveBeenCalledTimes(5);
  expect(view.config.getIslandState).not.toHaveBeenCalled();
  vi.useFakeTimers();

  try {
    native.handlers.get('island:pointer-enter')?.();
    for (const register of finish.slice(0, -1)) register();
    await vi.advanceTimersByTimeAsync(0);
    expect(view.config.getIslandState).not.toHaveBeenCalled();
    finish.at(-1)?.();
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(view.config.getIslandState).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(300);
    expect(view.config.setIslandView).not.toHaveBeenCalled();
    expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
