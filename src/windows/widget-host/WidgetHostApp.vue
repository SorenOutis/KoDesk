<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Pin, PinOff, X } from 'lucide-vue-next';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type { WidgetInstanceRecord } from '@/types/kodesk';
import QuickNotesWidget from '@/widgets/components/QuickNotesWidget.vue';
import SystemMonitorWidget from '@/widgets/components/SystemMonitorWidget.vue';
import FocusTimerWidget from '@/widgets/components/FocusTimerWidget.vue';
import AgentActivityWidget from '@/widgets/components/AgentActivityWidget.vue';

const instance = ref<WidgetInstanceRecord | null>(null);

const widgetComponent = computed(() => {
  switch (instance.value?.widgetId) {
    case 'quick-notes':
      return QuickNotesWidget;
    case 'system-monitor':
      return SystemMonitorWidget;
    case 'focus-timer':
      return FocusTimerWidget;
    case 'agent-activity':
      return AgentActivityWidget;
    default:
      return null;
  }
});

onMounted(async () => {
  document.documentElement.dataset.theme = 'dark';
  const params = new URLSearchParams(window.location.search);
  const id = params.get('id');
  if (id && isTauriRuntime()) {
    const s = await ipc.getSettings().catch(() => null);
    if (s) {
      const resolved = s.theme === 'system'
        ? (window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light')
        : s.theme;
      document.documentElement.dataset.theme = resolved;
    }
    instance.value = await ipc.getWidgetInstance(id);
  }
});

async function startDrag() {
  if (isTauriRuntime()) {
    await getCurrentWindow().startDragging();
  }
}

async function saveConfig(json: string) {
  if (!instance.value || !isTauriRuntime()) return;
  instance.value = { ...instance.value, configJson: json };
  await ipc.updateWidgetInstance(instance.value);
}

async function togglePin() {
  if (!instance.value || !isTauriRuntime()) return;
  instance.value = { ...instance.value, pinned: !instance.value.pinned };
  await ipc.updateWidgetInstance(instance.value);
}

async function hideWidget() {
  if (!instance.value || !isTauriRuntime()) return;
  instance.value = { ...instance.value, visible: false };
  await ipc.updateWidgetInstance(instance.value);
}
</script>

<template>
  <div
    v-if="instance"
    class="flex h-screen w-screen flex-col overflow-hidden rounded-[16px]"
    :style="{
      background: 'var(--bg-surface)',
      border: '0.5px solid var(--border-strong)',
      opacity: instance.opacity,
      boxShadow: 'var(--shadow-lg), var(--inner-highlight)',
      backdropFilter: 'blur(24px) saturate(150%)',
    }"
  >
    <div
      class="flex h-8 shrink-0 cursor-grab items-center justify-between px-3 text-[11px] font-semibold tracking-[-0.01em] active:cursor-grabbing"
      style="border-bottom: 0.5px solid var(--border-subtle); color: var(--text-secondary)"
      @mousedown.left="startDrag"
    >
      <span class="truncate">{{ instance.title }}</span>
      <div class="flex items-center gap-0.5" @mousedown.stop>
        <button class="rounded-md p-1 transition-colors hover:opacity-80" title="Pin always on top" @click="togglePin">
          <component :is="instance.pinned ? Pin : PinOff" :size="11" />
        </button>
        <button class="rounded-md p-1 transition-colors hover:opacity-80" title="Hide widget" @click="hideWidget">
          <X :size="11" />
        </button>
      </div>
    </div>

    <div class="min-h-0 flex-1 overflow-hidden">
      <component :is="widgetComponent" :instance="instance" @save-config="saveConfig" />
    </div>
  </div>
</template>
