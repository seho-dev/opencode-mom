import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { goto } from '$app/navigation';
import { page } from '$app/state';
import type { ConfigStore } from '$src/config/store.svelte.js';
import { toast } from '$src/shell/toast.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import type { McpProxyServerDto, McpProxyStateDto } from '$src/types/mcp-proxy.js';
import McpPage from '../+page.svelte';
import ProxyPanel from '../ProxyPanel.svelte';
import ProxyServerForm from '../ProxyServerForm.svelte';
import ProxyNewPage from '../proxy/new/+page.svelte';

vi.mock('$src/shell/toast.svelte.js', () => ({ toast: vi.fn() }));

vi.mock('$app/navigation', () => ({
  goto: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('$app/state', async () => {
  const { createSubscriber } = await import('svelte/reactivity');
  let notify: () => void = () => {};
  const track = createSubscriber((update) => {
    notify = update;
  });
  const state = {
    url: new URL('http://localhost/mcp'),
    params: {},
  };

  return {
    page: {
      get url() {
        track();
        return state.url;
      },
      set url(value: URL) {
        state.url = value;
        notify();
      },
      get params() {
        track();
        return state.params;
      },
      set params(value: Record<string, string>) {
        state.params = value;
        notify();
      },
    },
  };
});

const defaultProxyState: McpProxyStateDto = {
  actual: true,
  desired: true,
  actualState: 'running',
  desiredState: true,
  boundAddr: '127.0.0.1:23456',
  port: 23456,
  allowLan: false,
  totalServices: 1,
  enabledServices: 1,
  activeUnits: 2,
  activeSessions: 7,
  availableUnits: 30,
  maxUnits: 32,
  securityErrors: [],
  services: [
    {
      id: 'fs-server',
      name: 'Filesystem Server',
      enabled: true,
      protocol: 'legacy',
      activeSessions: 2,
    },
  ],
  revision: 3,
  generation: 1,
};

const fullServer: McpProxyServerDto = {
  id: 'fs-server',
  name: 'Filesystem Server',
  enabled: true,
  command: ['npx', '-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
  cwd: '/tmp',
  env: { DEBUG: '1' },
  protocol: 'legacy',
  startupTimeout: 30,
  executionTimeout: 300,
};

function makeConfig(overrides: Record<string, unknown> = {}) {
  return {
    preferences: { locale: 'en', theme: 'dark' },
    selectedProjectId: null,
    saving: false,
    listMcps: vi.fn().mockResolvedValue({ data: [], diagnostics: [] }),
    getMcpProxyState: vi.fn().mockResolvedValue(defaultProxyState),
    getMcpProxySettings: vi.fn().mockResolvedValue({
      enabled: true,
      idleTimeout: 300,
      maxUnits: 16,
      revision: 2,
    }),
    saveMcpProxySettings: vi.fn().mockResolvedValue(undefined),
    getMcpProxyServer: vi.fn().mockResolvedValue(fullServer),
    createMcpProxyServer: vi.fn().mockResolvedValue(fullServer),
    updateMcpProxyServer: vi.fn().mockResolvedValue(fullServer),
    deleteMcpProxyServer: vi.fn().mockResolvedValue(undefined),
    importMcpProxyServer: vi.fn().mockResolvedValue(fullServer),
    listMcpProxyProcesses: vi.fn().mockResolvedValue({
      generation: 1,
      processes: [{ id: 'unit-abc', serviceId: 'fs-server', pid: 123, uptime: 10 }],
    }),
    closeMcpProxyUnit: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ConfigStore;
}

beforeEach(() => {
  page.url.href = 'http://localhost/mcp';
  vi.mocked(goto).mockClear();
  vi.mocked(toast).mockClear();
});

afterEach(() => {
  vi.useRealTimers();
});

test.each(['edit', 'toggle'] as const)(
  '%s keeps its lookup revision across explicit refresh and ignores duplicate clicks',
  async (action) => {
    let resolve!: (value: McpProxyServerDto) => void;
    const pending = new Promise<McpProxyServerDto>((yes) => {
      resolve = yes;
    });
    const getMcpProxyServer = vi.fn().mockReturnValue(pending);
    const getMcpProxyState = vi
      .fn()
      .mockResolvedValueOnce(defaultProxyState)
      .mockResolvedValueOnce({ ...defaultProxyState, revision: 4 })
      .mockResolvedValue({ ...defaultProxyState, revision: 5 });
    const config = makeConfig({ getMcpProxyServer, getMcpProxyState });

    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });

    const view = render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });

    await vi.advanceTimersByTimeAsync(0);
    await tick();

    const button = screen.getByRole('button', { name: action === 'edit' ? 'Edit' : 'Disable Filesystem Server' });

    await fireEvent.click(button);
    await fireEvent.click(button);
    expect(getMcpProxyServer).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(60000);
    expect(getMcpProxyState).toHaveBeenCalledOnce();
    await view.component.refresh();
    await tick();
    expect(screen.getByText('Revision: 4')).toBeDefined();

    resolve(fullServer);
    await pending;
    await tick();

    if (action === 'edit') {
      const command = screen.getByRole('textbox', { name: 'Command & Arguments' }) as HTMLTextAreaElement;

      await fireEvent.input(command, { target: { value: 'node\ncustom-server' } });
      await view.component.refresh();
      await tick();
      expect(screen.getByText('Revision: 5')).toBeDefined();
      expect(command.value).toBe('node\ncustom-server');
      await fireEvent.click(screen.getByRole('button', { name: 'Save Server' }));
    }

    expect(config.updateMcpProxyServer).toHaveBeenCalledExactlyOnceWith(
      {
        ...fullServer,
        enabled: action === 'edit',
        ...(action === 'edit' && { command: ['node', 'custom-server'] }),
      },
      3,
    );
    await tick();

    const reads = getMcpProxyState.mock.calls.length;

    await vi.advanceTimersByTimeAsync(60000);
    expect(getMcpProxyState).toHaveBeenCalledTimes(reads);
  },
);

const mutations = [
  ['gateway', 'saveMcpProxySettings'],
  ['toggle', 'updateMcpProxyServer'],
  ['save', 'updateMcpProxyServer'],
  ['delete', 'deleteMcpProxyServer'],
  ['close', 'closeMcpProxyUnit'],
] as const;

async function startMutation(action: (typeof mutations)[number][0]) {
  if (action === 'gateway') {
    await fireEvent.click(screen.getByRole('checkbox', { name: 'MCP Proxy gateway' }));
  } else if (action === 'toggle') {
    await fireEvent.click(screen.getByRole('button', { name: 'Disable Filesystem Server' }));
  } else if (action === 'save') {
    await fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Save Server' }));
  } else {
    const name = action === 'delete' ? 'Delete' : 'Active Processes';
    await fireEvent.click(screen.getByRole('button', { name }));
    const dialog = within(screen.getByRole('dialog'));
    if (action === 'close') {
      await fireEvent.click(await dialog.findByRole('radio'));
    }
    await fireEvent.click(dialog.getByRole('button', { name: action === 'close' ? 'Terminate Process' : name }));
  }
}

test.each(mutations)('%s queues one successful readback behind an in-flight manual refresh', async (action, method) => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });

  let finishMutation!: () => void;
  const pendingMutation = new Promise<void>((resolve) => {
    finishMutation = resolve;
  });
  let finishRead!: (value: McpProxyStateDto) => void;
  const pendingRead = new Promise<McpProxyStateDto>((resolve) => {
    finishRead = resolve;
  });
  const mutation = vi.fn().mockReturnValue(pendingMutation);
  const getMcpProxyState = vi
    .fn()
    .mockResolvedValueOnce(defaultProxyState)
    .mockReturnValueOnce(pendingRead)
    .mockResolvedValue({ ...defaultProxyState, revision: 4, activeSessions: 8 });
  const config = makeConfig({ [method]: mutation, getMcpProxyState });
  const view = render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });

  await vi.advanceTimersByTimeAsync(0);
  await tick();
  await startMutation(action);

  if (action === 'gateway' || action === 'toggle') {
    await startMutation(action);
  } else if (action === 'save') {
    await fireEvent.click(screen.getByRole('button', { name: 'Saving…' }));
  } else {
    await fireEvent.click(
      within(screen.getByRole('dialog')).getByRole('button', { name: action === 'delete' ? 'Deleting…' : 'Updating…' }),
    );
  }

  expect(mutation).toHaveBeenCalledOnce();
  if (action === 'delete') expect(mutation).toHaveBeenCalledWith('fs-server', 3);
  if (action === 'close') expect(mutation).toHaveBeenCalledWith({ unitId: 'unit-abc', expectedGeneration: 1 });

  const refreshing = view.component.refresh();

  await view.component.refresh();
  await vi.advanceTimersByTimeAsync(60000);
  expect(getMcpProxyState).toHaveBeenCalledTimes(2);
  finishMutation();
  await pendingMutation;
  await tick();
  expect(getMcpProxyState).toHaveBeenCalledTimes(2);
  finishRead(defaultProxyState);
  await refreshing;
  await tick();
  expect(getMcpProxyState).toHaveBeenCalledTimes(3);
  expect(screen.getByText('Revision: 4')).toBeDefined();
  expect(screen.getByText('Active Sessions: 8')).toBeDefined();
  await vi.advanceTimersByTimeAsync(60000);
  expect(getMcpProxyState).toHaveBeenCalledTimes(3);
});

test.each(mutations)('%s failure retains feedback without triggering another read', async (action, method) => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });

  const mutation = vi.fn().mockRejectedValue(new Error('Mutation failed'));
  const config = makeConfig({ [method]: mutation });

  render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });
  await vi.advanceTimersByTimeAsync(0);
  await tick();
  await startMutation(action);
  await tick();
  expect(mutation).toHaveBeenCalledOnce();

  if (action === 'gateway' || action === 'toggle') {
    expect(toast).toHaveBeenCalledWith({ variant: 'error', description: 'Mutation failed' });
  } else {
    expect(screen.getByRole('alert').textContent).toContain('Mutation failed');
    expect(screen.getByRole('dialog')).toBeDefined();
  }

  await vi.advanceTimersByTimeAsync(60000);
  expect(config.getMcpProxyState).toHaveBeenCalledOnce();
});

test.each(mutations)('%s completion after teardown starts no readback or feedback', async (action, method) => {
  let finishMutation!: () => void;
  const pending = new Promise<void>((resolve) => {
    finishMutation = resolve;
  });
  const mutation = vi.fn().mockReturnValue(pending);
  const config = makeConfig({ [method]: mutation });
  const view = render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });

  await screen.findByText('Filesystem Server');
  await startMutation(action);
  expect(mutation).toHaveBeenCalledOnce();
  view.unmount();
  finishMutation();
  await pending;
  await tick();
  expect(config.getMcpProxyState).toHaveBeenCalledOnce();
  expect(toast).not.toHaveBeenCalled();
});

test('teardown drops queued mutation readback and late state results', async () => {
  let finishRead!: (value: McpProxyStateDto) => void;
  const pending = new Promise<McpProxyStateDto>((resolve) => {
    finishRead = resolve;
  });
  const getMcpProxyState = vi.fn().mockResolvedValueOnce(defaultProxyState).mockReturnValueOnce(pending);
  const config = makeConfig({ getMcpProxyState });
  const view = render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });

  await screen.findByText('Filesystem Server');

  const refreshing = view.component.refresh();

  await startMutation('toggle');
  expect(config.updateMcpProxyServer).toHaveBeenCalledOnce();
  view.unmount();
  finishRead({ ...defaultProxyState, revision: 99 });
  await refreshing;
  await tick();
  expect(getMcpProxyState).toHaveBeenCalledTimes(2);
  expect(toast).not.toHaveBeenCalled();
});

test('Proxy tab reads on entry and header refresh only, and remounts on reentry', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });

  const config = makeConfig();

  render(McpPage, {}, { wrapper: Harness, wrapperProps: { config } });
  await vi.advanceTimersByTimeAsync(0);
  await tick();
  expect(config.getMcpProxyState).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByRole('tab', { name: 'MCP Proxy' }));
  await tick();
  expect(config.getMcpProxyState).toHaveBeenCalledOnce();
  await vi.advanceTimersByTimeAsync(60000);
  expect(config.getMcpProxyState).toHaveBeenCalledOnce();

  const configReads = vi.mocked(config.listMcps).mock.calls.length;

  await fireEvent.click(screen.getAllByRole('button', { name: 'Refresh' })[0] as HTMLButtonElement);
  await tick();
  expect(config.getMcpProxyState).toHaveBeenCalledTimes(2);
  expect(config.listMcps).toHaveBeenCalledTimes(configReads);
  await fireEvent.click(screen.getByRole('tab', { name: 'Configuration' }));
  await vi.advanceTimersByTimeAsync(60000);
  expect(config.getMcpProxyState).toHaveBeenCalledTimes(2);
  await fireEvent.click(screen.getByRole('tab', { name: 'MCP Proxy' }));
  await tick();
  expect(config.getMcpProxyState).toHaveBeenCalledTimes(3);
});

test('status stays loading until readback and becomes unknown after a failed refresh', async () => {
  let resolve!: (value: McpProxyStateDto) => void;
  const pending = new Promise<McpProxyStateDto>((yes) => {
    resolve = yes;
  });
  const config = makeConfig({
    getMcpProxyState: vi.fn().mockReturnValueOnce(pending).mockRejectedValue(new Error('Read failed')),
  });

  render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });
  expect(screen.getAllByText('Loading configuration...').length).toBeGreaterThan(0);
  expect(screen.queryByText('Stopped')).toBeNull();
  resolve(defaultProxyState);
  await screen.findByText('Running');
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await screen.findByText('Read failed');
  expect(screen.getByText('Status unknown')).toBeDefined();
  expect(screen.queryByText('Running')).toBeNull();
  expect(screen.queryByText('Stopped')).toBeNull();
});

test('failed initial state read stays unknown rather than stopped', async () => {
  const config = makeConfig({ getMcpProxyState: vi.fn().mockRejectedValue(new Error('Read failed')) });

  render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });
  await screen.findByText('Read failed');
  expect(screen.getByText('Status unknown')).toBeDefined();
  expect(screen.queryByText('Stopped')).toBeNull();
});

test('gateway does not save settings read after unmount', async () => {
  const settings = { enabled: true, idleTimeout: 300, maxUnits: 16, revision: 2 };
  let resolve!: (value: typeof settings) => void;
  const pending = new Promise<typeof settings>((yes) => {
    resolve = yes;
  });
  const config = makeConfig({ getMcpProxySettings: vi.fn().mockReturnValue(pending) });
  const { unmount } = render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });

  await screen.findByText('Filesystem Server');
  await fireEvent.click(screen.getByRole('checkbox', { name: 'MCP Proxy gateway' }));
  unmount();
  resolve(settings);
  await pending;
  await tick();
  expect(config.saveMcpProxySettings).not.toHaveBeenCalled();
  expect(toast).not.toHaveBeenCalled();
});

test.each(['edit', 'toggle'] as const)('%s ignores a server lookup completed after unmount', async (action) => {
  let resolve!: (value: McpProxyServerDto) => void;
  const pending = new Promise<McpProxyServerDto>((yes) => {
    resolve = yes;
  });
  const getMcpProxyServer = vi.fn().mockReturnValue(pending);
  const config = makeConfig({ getMcpProxyServer });
  const { unmount } = render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });

  await screen.findByText('Filesystem Server');
  expect(screen.getByText('Active Units: 2 / 32')).toBeDefined();
  expect(screen.getByText('Active Sessions: 7')).toBeDefined();
  await fireEvent.click(screen.getByRole('button', { name: action === 'edit' ? 'Edit' : 'Disable Filesystem Server' }));
  expect(getMcpProxyServer).toHaveBeenCalledWith('fs-server');
  unmount();
  resolve(fullServer);
  await pending;
  await tick();
  expect(config.updateMcpProxyServer).not.toHaveBeenCalled();
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(toast).not.toHaveBeenCalled();
});

test('does not toast an edit lookup error after unmount', async () => {
  let reject!: (reason: unknown) => void;
  const pending = new Promise<McpProxyServerDto>((_, no) => {
    reject = no;
  });
  const config = makeConfig({ getMcpProxyServer: vi.fn().mockReturnValue(pending) });
  const { unmount } = render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });

  await screen.findByText('Filesystem Server');
  await fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
  unmount();
  reject(new Error('Lookup failed'));
  await pending.catch(() => {});
  await tick();
  expect(toast).not.toHaveBeenCalled();
});

test('server enabled switch binds its named checkbox to the saved draft', async () => {
  const config = makeConfig();

  render(
    ProxyServerForm,
    { dialog: false, server: fullServer, expectedRevision: 3 },
    { wrapper: Harness, wrapperProps: { config } },
  );

  const checkbox = screen.getByRole('checkbox', { name: 'Enabled' }) as HTMLInputElement;

  expect(checkbox.id).toBe('proxy-srv-enabled');
  expect(checkbox.name).toBe('proxy-srv-enabled');
  expect(checkbox.checked).toBe(true);
  await fireEvent.click(checkbox);
  expect(checkbox.checked).toBe(false);
  await fireEvent.click(screen.getByRole('button', { name: 'Save Server' }));
  expect(config.updateMcpProxyServer).toHaveBeenCalledExactlyOnceWith({ ...fullServer, enabled: false }, 3);
});

test('create does not mutate or navigate when its revision read finishes after unmount', async () => {
  let resolve!: (value: McpProxyStateDto) => void;
  const pending = new Promise<McpProxyStateDto>((yes) => {
    resolve = yes;
  });
  const config = makeConfig({ getMcpProxyState: vi.fn().mockReturnValue(pending) });
  const { unmount } = render(ProxyNewPage, {}, { wrapper: Harness, wrapperProps: { config } });

  await fireEvent.input(screen.getByLabelText('Server ID'), { target: { value: 'custom-mcp' } });
  await fireEvent.input(screen.getByRole('textbox', { name: /Command/ }), { target: { value: 'npx' } });
  await fireEvent.submit(screen.getByRole('form'));
  await fireEvent.submit(screen.getByRole('form'));
  expect(config.getMcpProxyState).toHaveBeenCalledTimes(1);
  unmount();
  resolve(defaultProxyState);
  await pending;
  await tick();
  expect(config.createMcpProxyServer).not.toHaveBeenCalled();
  expect(goto).not.toHaveBeenCalled();
  expect(toast).not.toHaveBeenCalled();
});

test.each(['create', 'update'] as const)(
  '%s completion after unmount does not call onSaved or navigate',
  async (action) => {
    let resolve!: (value: McpProxyServerDto) => void;
    const pending = new Promise<McpProxyServerDto>((yes) => {
      resolve = yes;
    });
    const mutation = vi.fn().mockReturnValue(pending);
    const onSaved = vi.fn();
    const config = makeConfig({ [action === 'create' ? 'createMcpProxyServer' : 'updateMcpProxyServer']: mutation });
    const { unmount } =
      action === 'create'
        ? render(ProxyNewPage, {}, { wrapper: Harness, wrapperProps: { config } })
        : render(
            ProxyServerForm,
            { dialog: false, server: fullServer, expectedRevision: 3, onSaved },
            { wrapper: Harness, wrapperProps: { config } },
          );

    if (action === 'create') {
      await fireEvent.input(screen.getByLabelText('Server ID'), { target: { value: 'custom-mcp' } });
      await fireEvent.input(screen.getByRole('textbox', { name: /Command/ }), { target: { value: 'npx' } });
    }

    await fireEvent.submit(screen.getByRole('form'));
    await waitFor(() => expect(mutation).toHaveBeenCalledTimes(1));
    await fireEvent.submit(screen.getByRole('form'));
    expect(mutation).toHaveBeenCalledTimes(1);
    unmount();
    resolve(fullServer);
    await pending;
    await tick();
    expect(onSaved).not.toHaveBeenCalled();
    expect(goto).not.toHaveBeenCalled();
    expect(toast).not.toHaveBeenCalled();
  },
);

test('import ignores duplicate submissions and late completion after unmount', async () => {
  let resolve!: (value: McpProxyServerDto) => void;
  const pending = new Promise<McpProxyServerDto>((yes) => {
    resolve = yes;
  });
  const config = makeConfig({
    listMcps: vi.fn().mockResolvedValue({
      data: [{ name: 'local-fs', type: 'local', sourcePath: '/tmp/opencode.json' }],
      diagnostics: [],
    }),
    importMcpProxyServer: vi.fn().mockReturnValue(pending),
  });
  const { unmount } = render(ProxyNewPage, {}, { wrapper: Harness, wrapperProps: { config } });

  await fireEvent.click(screen.getByRole('button', { name: 'Import Server' }));
  await screen.findByRole('button', { name: 'local-fs (local)' });
  await fireEvent.submit(screen.getByRole('form'));
  await fireEvent.submit(screen.getByRole('form'));
  expect(config.importMcpProxyServer).toHaveBeenCalledExactlyOnceWith({
    sourceScope: 'global',
    serverName: 'local-fs',
    expectedSourcePath: '/tmp/opencode.json',
  });
  unmount();
  resolve(fullServer);
  await pending;
  await tick();
  expect(config.createMcpProxyServer).not.toHaveBeenCalled();
  expect(goto).not.toHaveBeenCalled();
  expect(toast).not.toHaveBeenCalled();
});

test.each([false, true])('server form dialog=%s preserves textarea borders and literal values', async (dialog) => {
  const server: McpProxyServerDto = {
    ...fullServer,
    command: ['node', '', '""', "''", '  spaced  ', '', ''],
    env: Object.fromEntries([
      ['SPACED', '  value  '],
      ['EMPTY', ''],
      ['EQUALS', 'a=b=c'],
      ['QUOTED', '"literal value"'],
      ['app.config-key', 'ok'],
      ['__proto__', 'literal'],
    ]),
  };
  const config = makeConfig();

  render(
    ProxyServerForm,
    {
      open: true,
      dialog,
      server,
      expectedRevision: 3,
      onSaved: vi.fn(),
    },
    { wrapper: Harness, wrapperProps: { config } },
  );
  await screen.findByRole(dialog ? 'dialog' : 'form');

  const command = screen.getByLabelText('Command & Arguments') as HTMLTextAreaElement;
  const env = screen.getByLabelText('Environment Variables') as HTMLTextAreaElement;

  for (const [field, height] of [
    [command, 'min-h-20'],
    [env, 'min-h-16'],
  ] as const) {
    expect(field.getAttribute('data-slot')).toBe('textarea');

    for (const name of ['border', 'border-[var(--border-default)]', 'font-mono', 'text-xs', height]) {
      expect(field.classList.contains(name)).toBe(true);
    }

    expect(field.classList.contains('min-h-24')).toBe(false);
  }

  await fireEvent.input(env, { target: { value: `${env.value}\n  # comment\n  MORE =  more  ` } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save Server' }));
  await waitFor(() =>
    expect(config.updateMcpProxyServer).toHaveBeenCalledWith(
      {
        ...server,
        env: { ...server.env, MORE: '  more  ' },
      },
      3,
    ),
  );
});

test.each([false, true])('server form dialog=%s rejects invalid env and timeout boundaries', async (dialog) => {
  const config = makeConfig();
  const server: McpProxyServerDto = {
    id: 'srv-validation',
    name: 'Server',
    enabled: true,
    command: ['node', 'srv.js'],
    cwd: '/workspace',
    env: {},
    protocol: 'auto',
    startupTimeout: 45,
    executionTimeout: 450,
  };

  render(
    ProxyServerForm,
    {
      dialog,
      open: true,
      server,
      expectedRevision: 1,
      onSaved: vi.fn(),
    },
    { wrapper: Harness, wrapperProps: { config } },
  );

  const env = screen.getByLabelText('Environment Variables') as HTMLTextAreaElement;
  const startupTimeout = screen.getByLabelText(/Startup Timeout/i) as HTMLInputElement;
  const executionTimeout = screen.getByLabelText(/Execution Timeout/i) as HTMLInputElement;

  // Preserves existing server values on edit instead of forcing default 30/300
  expect(startupTimeout.value).toBe('45');
  expect(executionTimeout.value).toBe('450');

  // Missing '=' in non-comment/non-blank line shows error banner and rejects
  await fireEvent.input(env, { target: { value: 'TOKEN_NO_EQUALS' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save Server' }));
  expect(config.updateMcpProxyServer).not.toHaveBeenCalled();
  expect(env.value).toBe('TOKEN_NO_EQUALS');
  expect(screen.getByRole('alert')).toBeDefined();

  // Empty key before '=' rejects
  await fireEvent.input(env, { target: { value: '=value' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save Server' }));
  expect(config.updateMcpProxyServer).not.toHaveBeenCalled();

  // Valid env with literal and comment
  await fireEvent.input(env, { target: { value: '# comment\nVALID_KEY=literal_val' } });

  // Invalid timeout: 0 rejects
  await fireEvent.input(startupTimeout, { target: { value: '0' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save Server' }));
  expect(config.updateMcpProxyServer).not.toHaveBeenCalled();

  // Invalid timeout: exceed backend boundary (startup > 3600)
  await fireEvent.input(startupTimeout, { target: { value: '3601' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save Server' }));
  expect(config.updateMcpProxyServer).not.toHaveBeenCalled();

  // Valid positive integer timeouts
  await fireEvent.input(startupTimeout, { target: { value: '15' } });
  await fireEvent.input(executionTimeout, { target: { value: '300' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save Server' }));
  expect(config.updateMcpProxyServer).toHaveBeenCalledOnce();
});

test('MCP page displays tabs and switches between config and proxy', async () => {
  const config = makeConfig();

  render(McpPage, {}, { wrapper: Harness, wrapperProps: { config } });

  expect(screen.getByRole('tab', { name: 'Configuration' })).toBeDefined();
  expect(screen.getByRole('tab', { name: 'MCP Proxy' })).toBeDefined();

  // Click MCP Proxy tab
  const proxyTab = screen.getByRole('tab', { name: 'MCP Proxy' });

  await fireEvent.click(proxyTab);

  expect(vi.mocked(goto)).toHaveBeenCalled();

  const calledUrl = vi.mocked(goto).mock.calls[0]?.[0] as string;

  expect(calledUrl).toContain('tab=proxy');
});

test('ProxyPanel renders running status, server list and supports close unit', async () => {
  page.url.href = 'http://localhost/mcp?tab=proxy';

  const closeMcpProxyUnit = vi.fn().mockResolvedValue(undefined);
  const config = makeConfig({ closeMcpProxyUnit });

  render(McpPage, {}, { wrapper: Harness, wrapperProps: { config } });

  await waitFor(() => {
    expect(config.getMcpProxyState).toHaveBeenCalled();
  });

  expect(await screen.findByText('127.0.0.1:23456')).toBeDefined();
  expect(screen.getByText('Filesystem Server')).toBeDefined();
  expect(screen.getByText('fs-server')).toBeDefined();

  // Click Close Unit button
  const buttons = screen.getAllByRole('button', { name: /Active Processes/i });
  const triggerBtn = buttons[0];

  if (!triggerBtn) throw new Error('Trigger button not found');

  await fireEvent.click(triggerBtn);

  // Modal appears with input
  await fireEvent.click(await screen.findByRole('radio'));

  const confirmBtn = screen.getByRole('button', { name: 'Terminate Process' });

  if (!confirmBtn) throw new Error('Confirm button not found');

  await fireEvent.click(confirmBtn);

  await waitFor(() => {
    expect(closeMcpProxyUnit).toHaveBeenCalledWith({
      unitId: 'unit-abc',
      expectedGeneration: 1,
    });
  });
});

test('process search matches service IDs, process IDs and PIDs without retaining a hidden selection', async () => {
  const config = makeConfig({
    listMcpProxyProcesses: vi.fn().mockResolvedValue({
      generation: 1,
      processes: [
        { id: 'unit-abc', serviceId: 'fs-server', pid: 123, uptime: 10 },
        { id: 'unit-other', serviceId: 'db-server', pid: null, uptime: 20 },
      ],
    }),
  });

  render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });
  await screen.findByText('Filesystem Server');
  await fireEvent.click(screen.getByRole('button', { name: 'Active Processes' }));

  let dialog = within(screen.getByRole('dialog'));
  const search = dialog.getByRole('searchbox', { name: 'Search processes' });

  expect(await dialog.findAllByRole('radio')).toHaveLength(2);
  expect(dialog.getByRole('status').textContent).toBe('2 of 2 processes');

  for (const value of [' FS-SERVER ', ' UNIT-ABC ', ' 123 ']) {
    await fireEvent.input(search, { target: { value } });
    expect(dialog.getAllByRole('radio')).toHaveLength(1);
    expect(dialog.getByRole('radio').getAttribute('value')).toBe('unit-abc');
    expect(dialog.getByRole('status').textContent).toBe('1 of 2 processes');
  }

  await fireEvent.click(dialog.getByRole('radio'));
  expect((dialog.getByRole('button', { name: 'Terminate Process' }) as HTMLButtonElement).disabled).toBe(false);
  await fireEvent.input(search, { target: { value: 'null' } });
  expect(dialog.queryByRole('radio')).toBeNull();
  expect(dialog.getByText('No matches')).toBeDefined();
  expect(dialog.getByRole('status').textContent).toBe('0 of 2 processes');
  expect((dialog.getByRole('button', { name: 'Terminate Process' }) as HTMLButtonElement).disabled).toBe(true);

  await fireEvent.input(search, { target: { value: '' } });
  expect(dialog.getAllByRole('radio')).toHaveLength(2);
  expect(dialog.getAllByRole('radio').every((radio) => !(radio as HTMLInputElement).checked)).toBe(true);
  expect(config.listMcpProxyProcesses).toHaveBeenCalledOnce();
  expect(config.closeMcpProxyUnit).not.toHaveBeenCalled();

  await fireEvent.input(search, { target: { value: 'not-found' } });
  await fireEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
  await fireEvent.click(screen.getByRole('button', { name: 'Active Processes' }));
  dialog = within(screen.getByRole('dialog'));
  expect((dialog.getByRole('searchbox', { name: 'Search processes' }) as HTMLInputElement).value).toBe('');
  expect(await dialog.findAllByRole('radio')).toHaveLength(2);
  await fireEvent.input(dialog.getByRole('searchbox', { name: 'Search processes' }), {
    target: { value: 'unit-other' },
  });
  await fireEvent.click(dialog.getByRole('radio'));
  await fireEvent.click(dialog.getByRole('button', { name: 'Terminate Process' }));
  expect(config.closeMcpProxyUnit).toHaveBeenCalledExactlyOnceWith({ unitId: 'unit-other', expectedGeneration: 1 });
});

test('process search keeps the empty-process state and translated labels', async () => {
  const config = makeConfig({
    preferences: { locale: 'zh', theme: 'dark' },
    listMcpProxyProcesses: vi.fn().mockResolvedValue({ generation: 1, processes: [] }),
  });

  render(ProxyPanel, {}, { wrapper: Harness, wrapperProps: { config } });
  await screen.findByText('Filesystem Server');
  await fireEvent.click(screen.getByRole('button', { name: '活动进程' }));

  const dialog = within(screen.getByRole('dialog'));

  expect(dialog.getByRole('searchbox', { name: '搜索进程' })).toBeDefined();
  expect(await dialog.findByText('没有活动代理进程。')).toBeDefined();
  expect(dialog.getByRole('status').textContent).toBe('显示 0 / 0 个进程');
  expect((dialog.getByRole('button', { name: '终止进程' }) as HTMLButtonElement).disabled).toBe(true);
});

test('ProxyPanel master switch toggles gateway enablement', async () => {
  page.url.href = 'http://localhost/mcp?tab=proxy';

  const getMcpProxySettings = vi.fn().mockResolvedValue({
    enabled: true,
    idleTimeout: 300,
    maxUnits: 16,
    revision: 2,
  });
  const saveMcpProxySettings = vi.fn().mockResolvedValue(undefined);
  const config = makeConfig({ getMcpProxySettings, saveMcpProxySettings });

  render(McpPage, {}, { wrapper: Harness, wrapperProps: { config } });
  await waitFor(() => expect(config.getMcpProxyState).toHaveBeenCalled());

  const masterSwitch = screen.getByRole('checkbox', { name: 'MCP Proxy gateway' });

  expect((masterSwitch as HTMLInputElement).checked).toBe(true);

  await fireEvent.click(masterSwitch);
  await waitFor(() => {
    expect(saveMcpProxySettings).toHaveBeenCalledWith(expect.objectContaining({ enabled: false, revision: 2 }), 2);
  });
});

test('Add Server button links to /mcp/proxy/new', async () => {
  page.url.href = 'http://localhost/mcp?tab=proxy';

  const config = makeConfig();

  render(McpPage, {}, { wrapper: Harness, wrapperProps: { config } });
  await waitFor(() => expect(config.getMcpProxyState).toHaveBeenCalled());

  const addLink = screen.getByRole('link', { name: 'Add Server' });

  expect(addLink.getAttribute('href')).toBe('/mcp/proxy/new');
});

test('ProxyNewPage creates proxy server and navigates on save', async () => {
  const createMcpProxyServer = vi.fn().mockResolvedValue(fullServer);
  const config = makeConfig({ createMcpProxyServer });

  render(ProxyNewPage, {}, { wrapper: Harness, wrapperProps: { config } });

  await screen.findByRole('heading', { name: 'Add Proxy Server' });

  const idInput = screen.getByLabelText('Server ID');
  const cmdInput = screen.getByLabelText('Command & Arguments');

  await fireEvent.input(idInput, { target: { value: 'custom-mcp' } });
  await fireEvent.input(cmdInput, { target: { value: 'npx\n-y\ncustom-pkg' } });

  const saveBtn = screen.getByRole('button', { name: 'Save Server' });

  await fireEvent.click(saveBtn);

  await waitFor(() => {
    expect(createMcpProxyServer).toHaveBeenCalledWith(
      expect.objectContaining({
        id: 'custom-mcp',
        command: ['npx', '-y', 'custom-pkg'],
      }),
      3,
    );
  });
  expect(goto).toHaveBeenCalledWith('/mcp?tab=proxy');
});
