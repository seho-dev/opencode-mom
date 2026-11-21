import { render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { expect, test } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import ConfigFeedback from '../ConfigFeedback.svelte';
import { getToasts } from '../toast.svelte.js';
import { createLoopConfig } from './loop-config.svelte.js';

test('config error produces one toast using the real reactive toast queue', async () => {
  const config = createLoopConfig();

  render(ConfigFeedback, {}, { wrapper: Harness, wrapperProps: { config: config as unknown as ConfigStore } });

  config.error = { code: 'conflict', message: 'Outdated draft' };
  await tick();

  expect(getToasts().length).toBe(1);
});
