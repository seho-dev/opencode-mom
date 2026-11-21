import { assert } from 'vitest';

export function required<T>(value: T): NonNullable<T> {
  assert.exists(value);
  return value;
}
