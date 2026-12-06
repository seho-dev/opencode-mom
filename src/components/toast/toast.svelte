<script lang="ts" module>
import { tv, type VariantProps } from 'tailwind-variants';

export const toastVariants = tv({
  base: 'flex w-full max-w-sm flex-col gap-2 rounded-[var(--radius-sm)] border bg-[var(--surface-input)] p-3 text-[12px] leading-5',

  variants: {
    variant: {
      info: 'border-[var(--accent-primary)]/45 text-[var(--accent-primary)]',
      success: 'border-[var(--status-success)]/45 text-[var(--status-success)]',
      warning: 'border-[var(--status-warning)]/45 text-[var(--status-warning)]',
      error: 'border-[var(--status-error)]/50 text-[var(--status-error)]',
    },
  },

  defaultVariants: { variant: 'info' },
});

export type ToastVariant = VariantProps<typeof toastVariants>['variant'];

export type ToastAction = { label: string; onclick: () => void };
</script>

<script lang="ts">
import { X } from '@lucide/svelte';
import type { HTMLAttributes } from 'svelte/elements';
import { Button } from '$src/components/button/index.js';
import { cn, type WithElementRef } from '$src/utils/index.js';

let {
  ref = $bindable(null),
  class: className,
  variant = 'info',
  title,
  description,
  action,
  actions,
  onClose,
  ...restProps
}: WithElementRef<HTMLAttributes<HTMLDivElement>> & {
  variant?: ToastVariant;
  title?: string;
  description?: string;
  action?: ToastAction;
  actions?: ToastAction[];
  onClose?: () => void;
} = $props();

const buttons = $derived(actions ?? (action ? [action] : []));
</script>

<div
  bind:this={ref}
  data-slot="toast"
  role={variant === 'error' || variant === 'warning' ? 'alert' : 'status'}
  class={cn(toastVariants({ variant }), className)}
  {...restProps}
>
  <div class="flex items-start gap-2">
    <div class="min-w-0 flex-1">
      {#if title}
        <p class="break-words font-semibold text-[13px] leading-5 [overflow-wrap:anywhere]">{title}</p>
      {/if}
      {#if description}
        <p class="break-words [overflow-wrap:anywhere]">{description}</p>
      {/if}
    </div>
    {#if buttons.length === 1 && !title && buttons[0]}
      {@const button = buttons[0]}
      <div class="flex shrink-0 items-center gap-1">
        <Button size="sm" variant="outline" onclick={button.onclick}>{button.label}</Button>
        {#if onClose}
          <Button size="icon-sm" variant="ghost" aria-label="Dismiss" onclick={onClose}><X size={13} /></Button>
        {/if}
      </div>
    {:else if onClose}
      <Button size="icon-sm" variant="ghost" class="shrink-0" aria-label="Dismiss" onclick={onClose}
        ><X size={13} /></Button
      >
    {/if}
  </div>
  {#if buttons.length > 1 || (buttons.length === 1 && title)}
    <div class="flex flex-wrap items-center justify-end gap-1.5">
      {#each buttons as button (button.label)}
        <Button size="sm" variant="outline" onclick={button.onclick}>{button.label}</Button>
      {/each}
    </div>
  {/if}
</div>
