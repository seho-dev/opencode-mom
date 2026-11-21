<script lang="ts">
import Loader2Icon from '@lucide/svelte/icons/loader-2';
import type { ComponentProps } from 'svelte';
import { cn } from '$src/utils/index.js';

type SpinnerSize = 'sm' | 'default' | 'lg';

const spinnerSizes: Readonly<Record<SpinnerSize, string>> = {
  sm: 'size-[var(--icon-sm)]',
  default: 'size-[var(--icon-md)]',
  lg: 'size-6',
};

let {
  class: className,
  size = 'default',
  ...restProps
}: Omit<ComponentProps<typeof Loader2Icon>, 'size'> & { size?: SpinnerSize } = $props();
</script>

<Loader2Icon
  data-slot="spinner"
  aria-hidden="true"
  focusable="false"
  class={cn('animate-spin motion-reduce:animate-none', spinnerSizes[size], className)}
  {...restProps}
/>
