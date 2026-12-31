<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import {
  PictureInPicture2,
  Blocks,
  Layers,
  EyeOff,
  Settings,
  X,
  ArrowLeft,
} from 'lucide-vue-next';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type { WindowInfo, WorkspaceRecord } from '@/types/kodesk';
import { WIDGET_DEFINITIONS } from '@/widgets/registry';

type Mode = 'root' | 'pip' | 'widgets' | 'workspaces';

const mode = ref<Mode>('root');
const activeIndex = ref(0);
const windows = ref<WindowInfo[]>([]);
const workspaces = ref<WorkspaceRecord[]>([]);
const errorText = ref<string | null>(null);
let unlistenShown: UnlistenFn | null = null;

const rootItems = [
  { id: 'pip', label: 'Window PiP', icon: PictureInPicture2 },
  { id: 'widgets', label: 'Widgets', icon: Blocks },
  { id: 'workspaces', label: 'Workspaces', icon: Layers },
  { id: 'toggle-pip', label: 'Toggle PiP', icon: EyeOff },
  { id: 'settings', label: 'KoDesk', icon: Settings },
] as const;

const radius = 128;

function slicePosition(index: number, total: number) {
  const angle = (index / total) * Math.PI * 2 - Math.PI / 2;
  const x = Math.cos(angle) * radius;
  const y = Math.sin(angle) * radius;
  return {
    transform: `translate(${x}px, ${y}px)`,
  };
}

const subTitle = computed(() => {
  if (mode.value === 'pip') return 'Window PiP';
  if (mode.value === 'widgets') return 'Add Widget';
  if (mode.value === 'workspaces') return 'Workspaces';
  return '';
});

function resetState() {
  mode.value = 'root';
  activeIndex.value = 0;
  errorText.value = null;
}

async function dismiss() {
  resetState();
  if (isTauriRuntime()) {
    try {
      await ipc.closeLauncher();
    } catch (err) {
      errorText.value = err instanceof Error ? err.message : String(err);
    }
  }
}

async function selectRoot(id: string) {
  errorText.value = null;
  try {
    if (id === 'pip') {
      if (isTauriRuntime()) {
        windows.value = await ipc.listCapturableWindows();
      }
      mode.value = 'pip';
      return;
    }
    if (id === 'widgets') {
      mode.value = 'widgets';
      return;
    }
    if (id === 'workspaces') {
      if (isTauriRuntime()) {
        workspaces.value = await ipc.listWorkspaces();
      }
      mode.value = 'workspaces';
      return;
    }
    if (id === 'toggle-pip') {
      if (isTauriRuntime()) {
        await ipc.toggleAllPipVisibility();
      }
      await dismiss();
      return;
    }
    if (id === 'settings') {
      if (isTauriRuntime()) {
        await ipc.openMainWindow();
      }
      await dismiss();
    }
  } catch (err) {
    errorText.value = err instanceof Error ? err.message : String(err);
  }
}

async function launchPip(w: WindowInfo) {
  errorText.value = null;
  try {
    if (isTauriRuntime()) {
      await ipc.startPip({
        sourceHwnd: w.hwnd,
        processName: w.processName,
        title: w.title,
      });
    }
    await dismiss();
  } catch (err) {
    errorText.value = err instanceof Error ? err.message : String(err);
  }
}

async function quickAddWidget(widgetId: string) {
  const def = WIDGET_DEFINITIONS.find((d) => d.id === widgetId);
  if (!def) return;
  errorText.value = null;
  try {
    if (isTauriRuntime()) {
      await ipc.createWidgetInstance({
        widgetId: def.id,
        title: def.name,
        width: def.defaultWidth,
        height: def.defaultHeight,
        configJson: JSON.stringify(def.defaultConfig),
      });
    }
    await dismiss();
  } catch (err) {
    errorText.value = err instanceof Error ? err.message : String(err);
  }
}

async function pickWorkspace(id: string) {
  errorText.value = null;
  try {
    if (isTauriRuntime()) {
      await ipc.switchWorkspace(id);
    }
    await dismiss();
  } catch (err) {
    errorText.value = err instanceof Error ? err.message : String(err);
  }
}

function onKeyDown(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    if (mode.value !== 'root') {
      mode.value = 'root';
      errorText.value = null;
    } else {
      dismiss();
    }
    return;
  }
  if (mode.value !== 'root') return;
  if (e.key === 'ArrowRight' || e.key === 'ArrowDown' || e.key === 'Tab') {
    e.preventDefault();
    activeIndex.value = (activeIndex.value + 1) % rootItems.length;
  } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
    e.preventDefault();
    activeIndex.value = (activeIndex.value - 1 + rootItems.length) % rootItems.length;
  } else if (e.key === 'Enter') {
    e.preventDefault();
    selectRoot(rootItems[activeIndex.value].id);
  } else if (['1', '2', '3', '4', '5'].includes(e.key)) {
    const idx = Number(e.key) - 1;
    if (rootItems[idx]) selectRoot(rootItems[idx].id);
  }
}

onMounted(async () => {
  document.documentElement.dataset.theme = 'dark';
  window.addEventListener('keydown', onKeyDown);

  if (isTauriRuntime()) {
    try {
      await getCurrentWindow().setIgnoreCursorEvents(false);
    } catch {
      // ignore if window API unavailable
    }
    unlistenShown = await listen('launcher://shown', () => {
      resetState();
    });
  }
});

onUnmounted(() => {
  window.removeEventListener('keydown', onKeyDown);
  if (unlistenShown) {
    unlistenShown();
    unlistenShown = null;
  }
});
</script>

<template>
  <div
    class="relative flex h-screen w-screen items-center justify-center bg-transparent"
    @click.self="dismiss"
  >
    <!-- Inline error toast if an IPC call fails -->
    <div
      v-if="errorText"
      role="alert"
      class="absolute top-3 left-1/2 z-30 max-w-[360px] -translate-x-1/2 truncate rounded-lg px-3 py-1.5 text-[11px] font-medium"
      style="
        background: rgba(45, 16, 16, 0.92);
        border: 0.5px solid rgba(255, 69, 58, 0.45);
        color: #ff9f9a;
        backdrop-filter: blur(18px);
      "
    >
      {{ errorText }}
    </div>

    <!-- Transparent Apple HIG Radial Menu -->
    <template v-if="mode === 'root'">
      <!-- Subtle translucent orbital guide ring -->
      <div
        class="pointer-events-none absolute h-[258px] w-[258px] rounded-full"
        style="
          border: 1px solid rgba(255, 255, 255, 0.14);
          background: radial-gradient(circle, rgba(28, 28, 32, 0.34) 0%, rgba(28, 28, 32, 0.12) 68%, transparent 72%);
          backdrop-filter: blur(22px) saturate(140%);
        "
      />

      <!-- Center dismiss control -->
      <button
        type="button"
        class="z-10 flex h-12 w-12 cursor-pointer items-center justify-center rounded-full transition-transform hover:scale-105 active:scale-95"
        style="
          background: rgba(38, 38, 42, 0.82);
          border: 0.5px solid rgba(255, 255, 255, 0.22);
          box-shadow: inset 0 0.5px 0 rgba(255, 255, 255, 0.22), 0 8px 24px rgba(0, 0, 0, 0.4);
          backdrop-filter: blur(24px);
          color: #f5f5f7;
        "
        title="Close (Esc)"
        aria-label="Close launcher"
        @click.stop="dismiss"
      >
        <X :size="17" />
      </button>

      <!-- Apple squircle radial nodes -->
      <button
        v-for="(item, idx) in rootItems"
        :key="item.id"
        type="button"
        class="absolute z-10 flex h-[74px] w-[96px] cursor-pointer flex-col items-center justify-center gap-1.5 rounded-[16px] px-2 transition-all duration-150"
        :style="{
          ...slicePosition(idx, rootItems.length),
          background:
            activeIndex === idx ? 'rgba(10, 132, 255, 0.92)' : 'rgba(34, 34, 38, 0.78)',
          border:
            activeIndex === idx
              ? '0.5px solid rgba(255, 255, 255, 0.35)'
              : '0.5px solid rgba(255, 255, 255, 0.18)',
          boxShadow:
            activeIndex === idx
              ? 'inset 0 0.5px 0 rgba(255, 255, 255, 0.4), 0 10px 28px rgba(10, 132, 255, 0.38)'
              : 'inset 0 0.5px 0 rgba(255, 255, 255, 0.18), 0 8px 24px rgba(0, 0, 0, 0.36)',
          backdropFilter: 'blur(26px) saturate(160%)',
          color: '#f5f5f7',
          scale: activeIndex === idx ? '1.05' : '1',
        }"
        @mouseenter="activeIndex = idx"
        @click.stop="selectRoot(item.id)"
      >
        <component :is="item.icon" :size="19" :stroke-width="1.8" />
        <span class="whitespace-nowrap text-[11px] font-medium tracking-[-0.01em]">
          {{ item.label }}
        </span>
      </button>
    </template>

    <!-- Translucent macOS popover sub-panel -->
    <div
      v-else
      class="flex max-h-[360px] w-[328px] flex-col overflow-hidden rounded-[16px]"
      style="
        background: rgba(30, 30, 34, 0.88);
        border: 0.5px solid rgba(255, 255, 255, 0.2);
        box-shadow: inset 0 0.5px 0 rgba(255, 255, 255, 0.16), 0 20px 56px rgba(0, 0, 0, 0.52);
        backdrop-filter: blur(28px) saturate(160%);
      "
      @click.stop
    >
      <div
        class="flex items-center justify-between px-3 py-2.5"
        style="border-bottom: 0.5px solid rgba(255, 255, 255, 0.1)"
      >
        <button
          type="button"
          class="flex cursor-pointer items-center gap-1 rounded-md px-2 py-1 text-[11.5px] font-medium transition-colors hover:bg-white/10"
          style="color: #a1a1a6"
          @click="mode = 'root'; errorText = null"
        >
          <ArrowLeft :size="12" />
          <span>Back</span>
        </button>
        <span class="text-[12.5px] font-semibold" style="color: #f5f5f7">{{ subTitle }}</span>
        <button
          type="button"
          class="cursor-pointer rounded-md p-1 transition-colors hover:bg-white/10"
          style="color: #a1a1a6"
          aria-label="Close"
          @click="dismiss"
        >
          <X :size="14" />
        </button>
      </div>

      <div class="overflow-y-auto p-2">
        <template v-if="mode === 'pip'">
          <div v-if="!windows.length" class="p-6 text-center text-xs" style="color: #a1a1a6">
            No open windows found.
          </div>
          <button
            v-for="w in windows"
            :key="w.hwnd"
            type="button"
            class="mb-1 flex w-full cursor-pointer items-center justify-between gap-2 rounded-[10px] px-3 py-2 text-left text-xs transition-colors hover:bg-white/10"
            style="background: rgba(255, 255, 255, 0.05); color: #f5f5f7"
            @click="launchPip(w)"
          >
            <div class="min-w-0">
              <div class="truncate font-medium">{{ w.title }}</div>
              <div class="text-[10.5px]" style="color: #a1a1a6">{{ w.processName }}</div>
            </div>
            <span v-if="w.isMinimized" class="badge badge-warning text-[10px]">Min</span>
          </button>
        </template>

        <template v-else-if="mode === 'widgets'">
          <button
            v-for="d in WIDGET_DEFINITIONS"
            :key="d.id"
            type="button"
            class="mb-1 flex w-full cursor-pointer items-center justify-between rounded-[10px] px-3 py-2.5 text-left text-xs transition-colors hover:bg-white/10"
            style="background: rgba(255, 255, 255, 0.05); color: #f5f5f7"
            @click="quickAddWidget(d.id)"
          >
            <span class="font-medium">{{ d.name }}</span>
            <span class="badge text-[10px]">{{ d.category }}</span>
          </button>
        </template>

        <template v-else-if="mode === 'workspaces'">
          <div v-if="!workspaces.length" class="p-6 text-center text-xs" style="color: #a1a1a6">
            No workspaces loaded.
          </div>
          <button
            v-for="ws in workspaces"
            :key="ws.id"
            type="button"
            class="mb-1 flex w-full cursor-pointer items-center justify-between rounded-[10px] px-3 py-2.5 text-left text-xs transition-colors hover:bg-white/10"
            style="background: rgba(255, 255, 255, 0.05); color: #f5f5f7"
            @click="pickWorkspace(ws.id)"
          >
            <span class="font-medium">{{ ws.name }}</span>
            <span v-if="ws.isActive" class="badge badge-success text-[10px]">Active</span>
          </button>
        </template>
      </div>
    </div>
  </div>
</template>
