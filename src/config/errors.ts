import type { CommandError } from '$src/types/app.js';

export const errorCodes = new Set<CommandError['code']>([
  'not_found',
  'references_blocked',
  'validation_failed',
  'configuration_failed',
  'busy',
  'service_unavailable',
  'conflict',
  'ipc_error',
]);

export const serializeError = (value: unknown): CommandError => {
  if (value && typeof value === 'object') {
    const record = value as {
      code?: unknown;
      message?: unknown;
      detail?: unknown;
      outcome?: { disposition?: unknown };
    };
    const code =
      typeof record.code === 'string' && errorCodes.has(record.code as CommandError['code'])
        ? (record.code as CommandError['code'])
        : 'ipc_error';
    const message =
      typeof record.message === 'string'
        ? record.message
        : value instanceof Error
          ? value.message
          : 'Configuration operation failed. Review the draft in the original form and retry.';

    const disposition = record.outcome?.disposition;
    const outcome: CommandError['outcome'] =
      disposition === 'not_dispatched' ||
      disposition === 'not_applied' ||
      disposition === 'applied' ||
      disposition === 'partial' ||
      disposition === 'unknown'
        ? { disposition }
        : undefined;
    return {
      code,
      message,
      detail: record.detail ?? (code === 'ipc_error' ? value : undefined),
      ...(outcome ? { outcome } : {}),
    };
  }

  return {
    code: 'ipc_error',
    message:
      typeof value === 'string'
        ? value
        : 'Configuration operation failed. Review the draft in the original form and retry.',
    detail: value,
  };
};

export async function readResource<T>(action: () => Promise<T>): Promise<T> {
  try {
    return await action();
  } catch (cause) {
    throw {
      code: serializeError(cause).code,
      message: 'Configuration could not be loaded. Refresh and retry.',
    } satisfies CommandError;
  }
}
