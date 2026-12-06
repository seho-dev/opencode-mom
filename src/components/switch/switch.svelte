<script lang="ts">
import type { HTMLInputAttributes } from 'svelte/elements';
import { cn } from '$src/utils/index.js';

let {
  checked = $bindable(false),
  onCheckedChange,
  onchange,
  class: className,
  id,
  disabled = false,
  ...restProps
}: Omit<HTMLInputAttributes, 'type' | 'checked' | 'class' | 'id' | 'disabled'> & {
  checked?: boolean;
  onCheckedChange?: (checked: boolean) => void;
  class?: string;
  id?: string;
  disabled?: boolean;
} = $props();

function handleChange(event: Event & { currentTarget: EventTarget & HTMLInputElement }) {
  onchange?.(event);
  onCheckedChange?.(event.currentTarget.checked);
}
</script>

<!-- biome-ignore lint/a11y/noLabelWithoutControl: the checkbox is a child of this label; the accessible name comes from the consumer-provided external label/aria-label -->
<label
  class={cn(
    'relative inline-flex h-5 w-10 shrink-0 cursor-pointer items-center rounded-[var(--radius-sm)] outline-none has-[:focus-visible]:ring-1 has-[:focus-visible]:ring-[var(--focus-ring)] has-[:focus-visible]:ring-offset-2 has-[:focus-visible]:ring-offset-[var(--surface-app)] has-[:disabled]:cursor-not-allowed has-[:disabled]:opacity-[var(--disabled-opacity)]',
    className,
  )}
>
  <input {id} type="checkbox" class="peer sr-only" bind:checked {disabled} onchange={handleChange} {...restProps}>
  <span
    class="absolute inset-0 rounded-[var(--radius-sm)] border border-[var(--border-default)] bg-[var(--surface-input)] transition-colors peer-checked:border-[var(--accent-solid)] peer-checked:bg-[var(--surface-active)]"
  ></span>
  <span
    class="relative ml-0.5 size-4 rounded-[var(--radius-sm)] bg-[var(--text-muted)] transition-transform peer-checked:translate-x-5 peer-checked:bg-[var(--accent-solid)]"
  ></span>
</label>
