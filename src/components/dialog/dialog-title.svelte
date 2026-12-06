<script lang="ts">
import { Dialog as DialogPrimitive } from 'bits-ui';
import { cn } from '$src/utils/index.js';

let { ref = $bindable(null), class: className, ...restProps }: DialogPrimitive.TitleProps = $props();
</script>

<DialogPrimitive.Title
  bind:ref
  data-slot="dialog-title"
  class={cn('break-words font-[var(--font-heading)] text-[18px] font-semibold leading-6', className)}
  {...restProps}
/>
