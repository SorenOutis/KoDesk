<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import {
  RefreshCw,
  PictureInPicture2,
  X,
  Lock,
  Unlock,
  ExternalLink,
  AlertTriangle,
  Search,
} from 'lucide-vue-next';
import { useAppStore } from '@/stores/appStore';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type { PipSessionInfo, WindowInfo } from '@/types/kodesk';

const store = useAppStore();
const query = ref('');
const actionError = ref<string | null>(null);
const actionNotice = ref<string | null>(null);
const confirmRelaunchHwnd = ref<number | null>(null);

function isChromiumBrowser(processName: string): boolean {
  const lower = processName.toLowerCase();
  return lower.includes('opera') || lower.includes('msedge') || lower.includes('chrome');
}

async function relaunchBrowser(win: WindowInfo) {
  confirmRelaunchHwnd.value = null;
  actionError.value = null;
  actionNotice.value = null;
  try {
    const msg = await ipc.relaunchBrowserPipReady(win.processName);
    actionNotice.value = msg;
    setTimeout(() => {
      store.refreshWindows();
    }, 1500);
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

const filteredWindows = computed(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return store.windows;
  return store.windows.filter(
    (w) => w.title.toLowerCase().includes(q) || w.processName.toLowerCase().includes(q),
  );
});

onMounted(() => {
  store.refreshWindows();
  store.refreshPip();
});

async function startPipFor(win: WindowInfo) {
  actionError.value = null;
  try {
    await ipc.startPip({
      sourceHwnd: win.hwnd,
      processName: win.processName,
      title: win.title,
    });
    await store.refreshPip();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function stopPip(id: string) {
  await ipc.stopPip(id);
  await store.refreshPip();
}

async function focusPip(id: string) {
  try {
    await ipc.focusPipSource(id);
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function restoreBehind(id: string) {
  try {
    await ipc.restorePipBehind(id);
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

async function toggleHiddenMode(s: PipSessionInfo) {
  actionError.value = null;
  try {
    await ipc.setPipHiddenMode(s.id, !s.hiddenMode);
    await store.refreshPip();
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err);
  }
}

function lifecycleLabel(s: PipSessionInfo): string | null {
  switch (s.lifecycleState) {
    case 'hiding':
      return 'Hiding source...';
    case 'hidden_passive':
      return 'Source hidden';
    case 'hidden_interactive':
      return 'Source hidden · Interactive mode';
    case 'compatibility_fallback':
      return s.hiddenFallbackReason
        ? `Capture unavailable while hidden: ${s.hiddenFallbackReason}`
        : 'Capture unavailable while hidden — running in background';
    case 'restoring':
      return 'Restoring source...';
    default:
      return null;
  }
}

async function toggleLock(s: PipSessionInfo) {
  await ipc.updatePipSession({ id: s.id, locked: !s.locked });
  await store.refreshPip();
}

async function toggleInteractive(s: PipSessionInfo) {
  await ipc.updatePipSession({ id: s.id, interactive: !s.interactive });
  await store.refreshPip();
}

async function setOpacity(s: PipSessionInfo, opacity: number) {
  await ipc.updatePipSession({ id: s.id, opacity });
  await store.refreshPip();
}

async function setWidth(s: PipSessionInfo, width: number) {
  await ipc.updatePipSession({ id: s.id, width });
  await store.refreshPip();
}

async function stopAll() {
  if (!isTauriRuntime()) return;
  await ipc.stopAllPip();
  await store.refreshPip();
}
</script>

<template>
  <div class="mx-auto max-w-4xl space-y-6">
    <header class="flex items-start justify-between">
      <div>
        <h1 class="text-xl font-semibold tracking-tight">Window PiP</h1>
        <p class="mt-1 text-xs" style="color: var(--text-secondary)">
          Mirror any supported open window into a floating always-on-top mini-player.
        </p>
      </div>
      <div class="flex items-center gap-2">
        <button v-if="store.pipSessions.length" class="btn btn-danger" @click="stopAll">
          Close All PiP
        </button>
        <button class="btn" @click="store.refreshWindows()">
          <RefreshCw :size="14" />
          <span>Refresh Windows</span>
        </button>
      </div>
    </header>

    <div
      v-if="store.pipCapabilities"
      class="card flex items-start gap-3 p-3 text-xs"
      style="color: var(--text-secondary)"
    >
      <PictureInPicture2 :size="16" class="mt-0.5 shrink-0" style="color: var(--accent)" />
      <div>
        <span class="font-medium" style="color: var(--text-primary)">
          Engine: {{ store.pipCapabilities.primaryEngine.toUpperCase() }} Thumbnail
        </span>
        — {{ store.pipCapabilities.notes }}
      </div>
    </div>

    <div
      v-if="actionNotice"
      class="rounded-md border px-3 py-2 text-xs"
      style="border-color: rgba(48, 209, 88, 0.3); color: var(--success); background: rgba(48, 209, 88, 0.08)"
    >
      {{ actionNotice }}
    </div>

    <div
      v-if="actionError"
      class="rounded-md border px-3 py-2 text-xs"
      style="border-color: rgba(220, 38, 38, 0.3); color: var(--danger); background: rgba(220, 38, 38, 0.06)"
    >
      {{ actionError }}
    </div>

    <section v-if="store.pipSessions.length" class="space-y-2.5">
      <h2 class="text-sm font-semibold">Active PiP Sessions ({{ store.pipSessions.length }})</h2>
      <div class="grid gap-3 md:grid-cols-2">
        <div v-for="s in store.pipSessions" :key="s.id" class="card p-3.5">
          <div class="flex items-start justify-between gap-2">
            <div class="min-w-0">
              <div class="flex items-center gap-1.5">
                <span class="truncate text-sm font-medium">{{ s.title }}</span>
                <span
                  v-if="s.isElevated"
                  class="badge badge-danger"
                  title="Elevated window (UIPI) — run KoDesk as Administrator to hide or inject input"
                >
                  Elevated (UIPI)
                </span>
              </div>
              <div class="text-xs" style="color: var(--text-muted)">
                {{ s.processName }} · {{ s.engine.toUpperCase() }} · {{ s.width }}×{{ s.height }} · {{ Math.round(s.opacity * 100) }}%
              </div>
            </div>
            <button class="btn px-2 py-1" title="Close PiP" @click="stopPip(s.id)">
              <X :size="13" />
            </button>
          </div>

          <div
            v-if="s.fallbackReason"
            class="mt-2 flex items-start gap-1.5 text-[11px]"
            style="color: var(--warning)"
          >
            <AlertTriangle :size="12" class="mt-0.5 shrink-0" />
            <span>WGC fallback to DWM: {{ s.fallbackReason }}</span>
          </div>

          <div
            v-if="s.isMinimized"
            class="mt-2 flex items-center justify-between gap-2 text-[11px]"
            style="color: var(--warning)"
          >
            <div class="flex items-center gap-1.5">
              <AlertTriangle :size="12" />
              <span>Restoring source in background...</span>
            </div>
            <button class="btn px-2 py-0.5 text-[11px]" @click="restoreBehind(s.id)">
              Restore Behind
            </button>
          </div>

          <div
            v-else-if="lifecycleLabel(s)"
            class="mt-2 flex items-center justify-between gap-2 text-[11px]"
            :style="{
              color:
                s.lifecycleState === 'compatibility_fallback'
                  ? 'var(--warning)'
                  : 'var(--text-secondary)',
            }"
          >
            <span>{{ lifecycleLabel(s) }}</span>
          </div>

          <div class="mt-3 flex flex-wrap items-center gap-1.5">
            <button
              class="btn px-2 py-1 text-xs"
              :class="s.hiddenMode ? 'btn-primary' : ''"
              :disabled="s.isElevated && !s.hiddenMode"
              :title="
                s.isElevated && !s.hiddenMode
                  ? 'Elevated window (UIPI) — run KoDesk as Administrator to hide'
                  : 'Hide source window off-screen and remove its taskbar button'
              "
              @click="toggleHiddenMode(s)"
            >
              <span>{{ s.hiddenMode ? 'Source Hidden' : 'Hide Source' }}</span>
            </button>
            <button
              class="btn px-2 py-1 text-xs"
              :class="s.interactive ? 'btn-primary' : ''"
              @click="toggleInteractive(s)"
            >
              <span>{{ s.interactive ? 'Interactive' : 'Interact' }}</span>
            </button>
            <button class="btn px-2 py-1 text-xs" @click="focusPip(s.id)">
              <ExternalLink :size="12" />
              <span>Focus</span>
            </button>
            <button class="btn px-2 py-1 text-xs" @click="toggleLock(s)">
              <component :is="s.locked ? Lock : Unlock" :size="12" />
              <span>{{ s.locked ? 'Locked' : 'Lock' }}</span>
            </button>
            <button class="btn px-2 py-1 text-xs" @click="setWidth(s, 320)">Compact</button>
            <button class="btn px-2 py-1 text-xs" @click="setWidth(s, 560)">Expand</button>
            <button
              class="btn px-2 py-1 text-xs"
              @click="setOpacity(s, s.opacity > 0.9 ? 0.8 : s.opacity > 0.7 ? 0.65 : 1)"
            >
              Opacity
            </button>
          </div>
        </div>
      </div>
    </section>

    <section class="space-y-3">
      <div class="flex items-center justify-between gap-3">
        <h2 class="text-sm font-semibold">Open Windows ({{ filteredWindows.length }})</h2>
        <div class="relative w-64">
          <Search
            :size="13"
            class="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2"
            style="color: var(--text-muted)"
          />
          <input v-model="query" class="input pl-8" placeholder="Filter windows..." />
        </div>
      </div>

      <div v-if="!filteredWindows.length" class="card p-6 text-center text-xs" style="color: var(--text-muted)">
        No matching capturable windows found.
      </div>
      <div v-else class="card divide-y" style="border-color: var(--border-subtle)">
        <div
          v-for="w in filteredWindows"
          :key="w.hwnd"
          class="flex items-center justify-between gap-3 px-4 py-3"
          style="border-color: var(--border-subtle)"
        >
          <div class="min-w-0">
            <div class="flex items-center gap-2">
              <span class="truncate text-sm font-medium">{{ w.title }}</span>
              <span v-if="w.isMinimized" class="badge badge-warning">Minimized</span>
              <span v-if="w.isElevated" class="badge badge-danger" title="Elevated window — Windows UIPI restricts focus/input">
                Elevated
              </span>
            </div>
            <div class="mt-0.5 text-xs" style="color: var(--text-muted)">
              {{ w.processName }} · PID {{ w.pid }} · {{ w.width }}×{{ w.height }}
            </div>
          </div>
          <div class="flex shrink-0 items-center gap-1.5">
            <template v-if="isChromiumBrowser(w.processName)">
              <template v-if="confirmRelaunchHwnd === w.hwnd">
                <span class="text-[11px]" style="color: var(--warning)">Force-restarts browser</span>
                <button
                  type="button"
                  class="btn btn-danger px-2.5 py-1.5 text-xs"
                  title="Close all instances of this browser and relaunch with occlusion-free flags"
                  @click="relaunchBrowser(w)"
                >
                  Confirm Relaunch
                </button>
                <button
                  type="button"
                  class="btn px-2 py-1.5 text-xs"
                  @click="confirmRelaunchHwnd = null"
                >
                  Cancel
                </button>
              </template>
              <button
                v-else
                type="button"
                class="btn px-2.5 py-1.5 text-xs"
                title="Relaunch browser with occlusion-free flags so occluded video stays live"
                @click="confirmRelaunchHwnd = w.hwnd"
              >
                Keep Video Live
              </button>
            </template>
            <button type="button" class="btn btn-primary px-3 py-1.5 text-xs" @click="startPipFor(w)">
              <PictureInPicture2 :size="13" />
              <span>Open PiP</span>
            </button>
          </div>
        </div>
      </div>
    </section>

    <section v-if="store.recentTargets.length" class="space-y-2">
      <h2 class="text-sm font-semibold">Recent Targets</h2>
      <div class="flex flex-wrap gap-2">
        <span v-for="r in store.recentTargets" :key="r.id" class="badge">
          {{ r.processName }} — {{ r.titleHint.slice(0, 32) }}
        </span>
      </div>
    </section>
  </div>
</template>
