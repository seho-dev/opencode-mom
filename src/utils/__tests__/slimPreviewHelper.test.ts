import { expect, test } from 'vitest';
import { buildSlimPreview, serializeSlimPreview } from '../slimPreviewHelper.js';

test('no bindings, no extras → empty preview, no errors', () => {
  const r = buildSlimPreview({ bindings: [] });
  expect(r.agents).toEqual({});
  expect(r.flat).toEqual({});
  expect(r.errors).toEqual([]);
});

test('preset fields are ignored: group config is fully explicit, no inheritance', () => {
  const r = buildSlimPreview({ bindings: [] });
  expect(r.flat).toEqual({});
  expect(r.agents).toEqual({});
  expect(r.errors).toEqual([]);
});

test('binding sets model/variant baseline, extras win, source stays group', () => {
  const r = buildSlimPreview({
    bindings: [{ agentName: 'reviewer', modelRef: 'acme/fast', variant: 'fast-v' }],
    extras: { reviewer: { temperature: 0.7, mcps: ['codegraph'] } },
  });
  expect(r.agents['reviewer']).toEqual({
    source: 'group',
    config: { model: 'acme/fast', variant: 'fast-v', temperature: 0.7, mcps: ['codegraph'] },
  });
});

test('extras model/variant override the binding', () => {
  const r = buildSlimPreview({
    bindings: [{ agentName: 'reviewer', modelRef: 'group/model', variant: 'group-v' }],
    extras: { reviewer: { model: 'extra/model', variant: 'extra-v', temperature: 0.5 } },
  });
  expect(r.agents['reviewer']?.config).toEqual({
    model: 'extra/model',
    variant: 'extra-v',
    temperature: 0.5,
  });
});

test('extras-only agent with explicit model/variant is preserved', () => {
  const r = buildSlimPreview({
    bindings: [],
    extras: { reviewer: { model: 'anthropic/x', variant: 'fast', temperature: 0.5 } },
  });
  expect(r.agents['reviewer']?.config).toEqual({ model: 'anthropic/x', variant: 'fast', temperature: 0.5 });
});

test('binding for agent with no extras creates a group-sourced agent', () => {
  const r = buildSlimPreview({
    bindings: [{ agentName: 'custom', modelRef: 'openai/gpt', variant: 'slow' }],
    extras: {},
  });
  expect(r.agents['custom']).toEqual({
    source: 'group',
    config: { model: 'openai/gpt', variant: 'slow' },
  });
});

test('binding without modelRef still creates an extras-only group agent', () => {
  const r = buildSlimPreview({
    bindings: [{ agentName: 'custom', modelRef: '' as never }],
    extras: { custom: { description: 'custom agent' } },
  });
  expect(r.agents['custom']).toEqual({
    source: 'group',
    config: { description: 'custom agent' },
  });
});

test('serializeSlimPreview produces stable pretty JSON from bindings and extras', () => {
  const r = buildSlimPreview({
    bindings: [{ agentName: 'reviewer', modelRef: 'anthropic/sonnet' }],
    extras: { reviewer: { temperature: 0.5 } },
  });
  const json = JSON.parse(serializeSlimPreview(r)) as Record<string, unknown>;
  expect(json['agents']).toEqual({
    reviewer: { model: 'anthropic/sonnet', temperature: 0.5 },
  });
});

test('buildSlimPreview uses only bindings and extras', () => {
  const r = buildSlimPreview({
    bindings: [{ agentName: 'reviewer', modelRef: 'anthropic/sonnet' }],
    extras: { reviewer: { temperature: 0.5 } },
  });
  expect(r.agents['reviewer']).toEqual({
    source: 'group',
    config: { model: 'anthropic/sonnet', temperature: 0.5 },
  });
});
