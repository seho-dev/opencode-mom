<script lang="ts">
let {
  error = false,
  onPair,
  onRetry,
}: { error?: boolean; onPair: (code: string) => Promise<void>; onRetry: () => Promise<void> } = $props();

async function pair() {
  try {
    await onPair('CODE');
  } catch {
    // PairingPanel owns its own failure state; the gate contract is "no automatic retry".
  }
}
</script>

<div data-testid="pairing-panel" data-error={String(error)}>
  <button type="button" data-testid="pair" onclick={() => void pair()}>pair</button>
  <button type="button" data-testid="retry" onclick={() => void onRetry()}>retry</button>
</div>
