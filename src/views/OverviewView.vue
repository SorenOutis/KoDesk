<script setup lang="ts">
import { computed } from 'vue';
import { useRouter } from 'vue-router';
import { PictureInPicture2, Blocks, Cpu, Layers, Command, EyeOff } from 'lucide-vue-next';
import { useAppStore } from '@/stores/appStore';
import { ipc, isTauriRuntime } from '@/services/ipc';

const store = useAppStore();
const router = useRouter();

const activeWorkspace = computed(
  () => store.workspaces.find((w) => w.isActive)?.name ?? 'Development',
);
const visibleWidgetsCount = computed(() => store.widgets.filter((w) => w.visible).length);

async function openLauncher() {
  if (isTauriRuntime()) await ipc.showLauncher();
}
async function togglePip() {
  if (isTauriRuntime()) await ipc.toggleAllPipVisibility();
}
</script>

<template>
  <div class="mx-auto max-w-4xl space-y-6">
    <header class="flex items-start justify-between">
      <div>
        <h1 class="text-xl font-semibold tracking-tight">Overview</h1>
        <p class="mt-1 text-xs" style="color: var(--text-secondary)">
          Everything important, within reach.
        </p>
      </div>
      <div class="flex items-center gap-2">
        <span v-if="store.paused" class="badge badge-warning">Background Paused</span>
        <span v-else class="badge badge-success">Active</span>
        <button class="btn btn-primary" @click="openLauncher">
          <Command :size="14" />
          <span>Summon Launcher</span>
        </button>
      </div>
    </header>

    <section class="grid grid-cols-2 gap-3 sm:grid-cols-4">
      <button class="card p-4 text-left transition-colors hover:opacity-90" @click="router.push('/pip')">
        <div class="flex items-center justify-between" style="color: var(--text-muted)">
          <span class="text-xs font-medium">Active PiP</span>
          <PictureInPicture2 :size="14" />
        </div>
        <div class="mt-2 text-2xl font-semibold">{{ store.pipSessions.length }}</div>
      </button>

      <button class="card p-4 text-left transition-colors hover:opacity-90" @click="router.push('/widgets')">
        <div class="flex items-center justify-between" style="color: var(--text-muted)">
          <span class="text-xs font-medium">Visible Widgets</span>
          <Blocks :size="14" />
        </div>
        <div class="mt-2 text-2xl font-semibold">{{ visibleWidgetsCount }}</div>
      </button>

      <button class="card p-4 text-left transition-colors hover:opacity-90" @click="router.push('/workspaces')">
        <div class="flex items-center justify-between" style="color: var(--text-muted)">
          <span class="text-xs font-medium">Workspace</span>
          <Layers :size="14" />
        </div>
        <div class="mt-2 truncate text-base font-semibold">{{ activeWorkspace }}</div>
      </button>

      <button class="card p-4 text-left transition-colors hover:opacity-90" @click="router.push('/integrations')">
        <div class="flex items-center justify-between" style="color: var(--text-muted)">
          <span class="text-xs font-medium">Detected Signals</span>
          <Cpu :size="14" />
        </div>
        <div class="mt-2 text-2xl font-semibold">{{ store.events.length }}</div>
      </button>
    </section>

    <section class="grid gap-4 md:grid-cols-2">
      <div class="card p-4">
        <div class="mb-3 flex items-center justify-between">
          <h2 class="text-sm font-semibold">Active PiP Sessions</h2>
          <button
            v-if="store.pipSessions.length"
            class="btn px-2 py-1 text-xs"
            @click="togglePip"
          >
            <EyeOff :size="12" />
            <span>Toggle Visibility</span>
          </button>
        </div>
        <div v-if="!store.pipSessions.length" class="py-6 text-center text-xs" style="color: var(--text-muted)">
          No active PiP windows. Open <strong>Window PiP</strong> or press
          <code class="rounded px-1 py-0.5" style="background: var(--bg-elevated)">
            {{ store.shortcutStatus?.accelerator ?? 'Ctrl+Shift+Space' }}
          </code>
          to mirror an app.
        </div>
        <ul v-else class="space-y-2">
          <li
            v-for="s in store.pipSessions"
            :key="s.id"
            class="flex items-center justify-between rounded-md border px-3 py-2 text-xs"
            style="border-color: var(--border-subtle)"
          >
            <div class="min-w-0">
              <div class="truncate font-medium">{{ s.title }}</div>
              <div style="color: var(--text-muted)">{{ s.processName }} · {{ s.width }}×{{ s.height }}</div>
            </div>
            <span class="badge">{{ s.engine.toUpperCase() }}</span>
          </li>
        </ul>
      </div>

      <div class="card p-4">
        <div class="mb-3 flex items-center justify-between">
          <h2 class="text-sm font-semibold">Recent Developer Signals</h2>
          <button class="btn px-2 py-1 text-xs" @click="store.refreshIntegrations()">Refresh</button>
        </div>
        <div v-if="!store.events.length" class="py-6 text-center text-xs" style="color: var(--text-muted)">
          No observable developer or agent signals right now.
        </div>
        <ul v-else class="space-y-2">
          <li
            v-for="ev in store.events.slice(0, 5)"
            :key="ev.id"
            class="rounded-md border px-3 py-2 text-xs"
            style="border-color: var(--border-subtle)"
          >
            <div class="flex items-center justify-between">
              <span class="font-medium">{{ ev.sourceName }}</span>
              <span class="badge" :class="ev.status === 'active' ? 'badge-success' : ''">
                Tier {{ ev.tier }} · {{ ev.status }}
              </span>
            </div>
            <div class="mt-0.5 truncate" style="color: var(--text-secondary)">{{ ev.summary }}</div>
          </li>
        </ul>
      </div>
    </section>
  </div>
</template>
