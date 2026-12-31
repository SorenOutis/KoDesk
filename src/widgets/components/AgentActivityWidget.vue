<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type { IntegrationEvent } from '@/types/kodesk';

const events = ref<IntegrationEvent[]>([]);
let timer: ReturnType<typeof setInterval> | null = null;

async function poll() {
  if (!isTauriRuntime()) return;
  try {
    events.value = await ipc.listIntegrationEvents();
  } catch {
    // ignore transient read errors
  }
}

onMounted(() => {
  poll();
  timer = setInterval(poll, 4000);
});

onUnmounted(() => {
  if (timer) clearInterval(timer);
});
</script>

<template>
  <div class="h-full overflow-y-auto p-2.5 text-xs">
    <div v-if="!events.length" class="flex h-full items-center justify-center text-center" style="color: var(--text-muted)">
      No active integrations or developer signals detected.
    </div>
    <ul v-else class="space-y-1.5">
      <li
        v-for="ev in events"
        :key="ev.id"
        class="rounded-md border px-2.5 py-2"
        style="border-color: var(--border-subtle); background: var(--bg-elevated)"
      >
        <div class="flex items-center justify-between gap-2">
          <span class="truncate font-medium">{{ ev.sourceName }}</span>
          <span class="badge text-[10px]" :class="ev.status === 'active' ? 'badge-success' : ''">
            {{ ev.status }}
          </span>
        </div>
        <div class="mt-0.5 truncate text-[11px]" style="color: var(--text-secondary)">
          {{ ev.summary }}
        </div>
      </li>
    </ul>
  </div>
</template>
