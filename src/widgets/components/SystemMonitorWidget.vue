<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type { SystemMetrics } from '@/types/kodesk';

const metrics = ref<SystemMetrics | null>(null);
let timer: ReturnType<typeof setInterval> | null = null;

async function poll() {
  if (!isTauriRuntime()) return;
  try {
    const paused = await ipc.getBackgroundPaused();
    if (paused) return;
    metrics.value = await ipc.getSystemMetrics();
  } catch {
    // keep last reading
  }
}

onMounted(() => {
  poll();
  timer = setInterval(poll, 2000);
});

onUnmounted(() => {
  if (timer) clearInterval(timer);
});
</script>

<template>
  <div class="space-y-2.5 p-3 text-xs">
    <div v-if="!metrics" class="py-4 text-center" style="color: var(--text-muted)">
      Sampling metrics...
    </div>
    <template v-else>
      <div class="space-y-1">
        <div class="flex justify-between">
          <span style="color: var(--text-secondary)">CPU</span>
          <span class="font-mono font-medium">{{ metrics.cpuPercent.toFixed(1) }}%</span>
        </div>
        <div class="h-1.5 w-full overflow-hidden rounded-full" style="background: var(--bg-elevated)">
          <div class="h-full rounded-full" :style="{ width: `${Math.min(metrics.cpuPercent, 100)}%`, background: 'var(--accent)' }" />
        </div>
      </div>

      <div class="space-y-1">
        <div class="flex justify-between">
          <span style="color: var(--text-secondary)">RAM</span>
          <span class="font-mono font-medium">
            {{ metrics.memoryUsedGb }} / {{ metrics.memoryTotalGb }} GB
          </span>
        </div>
        <div class="h-1.5 w-full overflow-hidden rounded-full" style="background: var(--bg-elevated)">
          <div class="h-full rounded-full" :style="{ width: `${Math.min(metrics.memoryPercent, 100)}%`, background: 'var(--success)' }" />
        </div>
      </div>

      <div class="flex items-center justify-between pt-1" style="color: var(--text-secondary)">
        <span>Disk {{ metrics.diskUsedPercent.toFixed(0) }}%</span>
        <span class="font-mono">↓{{ metrics.netRxKbps }} ↑{{ metrics.netTxKbps }} KB/s</span>
      </div>
    </template>
  </div>
</template>
