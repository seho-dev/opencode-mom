<script lang="ts">
import '../app.css';
import type { Snippet } from 'svelte';
import TransportGate from '$src/shell/TransportGate.svelte';

let { children }: { children: Snippet } = $props();
</script>

<TransportGate>{@render children()}</TransportGate>
