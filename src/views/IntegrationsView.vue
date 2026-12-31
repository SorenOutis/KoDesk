<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { RefreshCw, Plus, Trash2, PictureInPicture2 } from 'lucide-vue-next';
import { useAppStore } from '@/stores/appStore';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type { AdapterInfo, IntegrationEvent } from '@/types/kodesk';

const store = useAppStore();
const newRepoPath = ref('');
const errorMsg = ref<string | null>(null);

onMounted(() => {
  store.refreshIntegrations();
});

function parseRepos(cfgJson: string): string[] {
  try {
    const parsed = JSON.parse(cfgJson);
    return Array.isArray(parsed.repos) ? parsed.repos : [];
  } catch {
    return [];
  }
}

async function toggleAdapter(ad: AdapterInfo) {
  errorMsg.value = null;
  await ipc.updateIntegrationConfig({
    adapterId: ad.id,
    enabled: !ad.enabled,
    configJson: ad.configJson,
  });
  await store.refreshIntegrations();
}

async function addRepo(ad: AdapterInfo) {
  const path = newRepoPath.value.trim();
  if (!path) return;
  errorMsg.value = null;
  const repos = [...parseRepos(ad.configJson), path];
  try {
    await ipc.updateIntegrationConfig({
      adapterId: ad.id,
      enabled: ad.enabled,
      configJson: JSON.stringify({ repos }),
    });
    newRepoPath.value = '';
    await store.refreshIntegrations();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function removeRepo(ad: AdapterInfo, repo: string) {
  const repos = parseRepos(ad.configJson).filter((r) => r !== repo);
  await ipc.updateIntegrationConfig({
    adapterId: ad.id,
    enabled: ad.enabled,
    configJson: JSON.stringify({ repos }),
  });
  await store.refreshIntegrations();
}

async function openPipForEvent(ev: IntegrationEvent) {
  if (!ev.hwnd || !isTauriRuntime()) return;
  await ipc.startPip({
    sourceHwnd: ev.hwnd,
    processName: ev.sourceName,
    title: ev.summary,
  });
}
</script>

<template>
  <div class="mx-auto max-w-4xl space-y-6">
    <header class="flex items-start justify-between">
      <div>
        <h1 class="text-xl font-semibold tracking-tight">Integrations</h1>
        <p class="mt-1 text-xs" style="color: var(--text-secondary)">
          Honest, observable local signals only. KoDesk never fabricates AI agent progress.
        </p>
      </div>
      <button class="btn" @click="store.refreshIntegrations()">
        <RefreshCw :size="14" />
        <span>Refresh</span>
      </button>
    </header>

    <div
      v-if="errorMsg"
      class="rounded-md border px-3 py-2 text-xs"
      style="border-color: rgba(220, 38, 38, 0.3); color: var(--danger); background: rgba(220, 38, 38, 0.06)"
    >
      {{ errorMsg }}
    </div>

    <section class="space-y-3">
      <div v-for="ad in store.adapters" :key="ad.id" class="card p-4">
        <div class="flex items-start justify-between gap-3">
          <div>
            <div class="flex items-center gap-2">
              <h2 class="text-sm font-semibold">{{ ad.name }}</h2>
              <span class="badge">Tier {{ ad.tier }}</span>
              <span class="badge" :class="ad.enabled ? 'badge-success' : ''">
                {{ ad.status }}
              </span>
            </div>
            <p class="mt-1 text-xs" style="color: var(--text-secondary)">{{ ad.description }}</p>
          </div>
          <button class="btn px-2.5 py-1 text-xs" @click="toggleAdapter(ad)">
            {{ ad.enabled ? 'Disable' : 'Enable' }}
          </button>
        </div>

        <div v-if="ad.id === 'git-watcher'" class="mt-3 space-y-2 border-t pt-3" style="border-color: var(--border-subtle)">
          <div class="flex gap-2">
            <input
              v-model="newRepoPath"
              class="input"
              placeholder="Absolute path to Git repository (e.g. D:\KoDesk)"
              @keyup.enter="addRepo(ad)"
            />
            <button class="btn btn-primary shrink-0" @click="addRepo(ad)">
              <Plus :size="13" />
              <span>Watch</span>
            </button>
          </div>
          <ul v-if="parseRepos(ad.configJson).length" class="space-y-1">
            <li
              v-for="repo in parseRepos(ad.configJson)"
              :key="repo"
              class="flex items-center justify-between rounded px-2 py-1 text-xs"
              style="background: var(--bg-elevated)"
            >
              <span class="truncate font-mono">{{ repo }}</span>
              <button class="btn btn-danger px-1.5 py-0.5 text-[11px]" @click="removeRepo(ad, repo)">
                <Trash2 :size="11" />
              </button>
            </li>
          </ul>
        </div>
      </div>
    </section>

    <section class="space-y-2.5">
      <h2 class="text-sm font-semibold">Live Observable Events ({{ store.events.length }})</h2>
      <div v-if="!store.events.length" class="card p-6 text-center text-xs" style="color: var(--text-muted)">
        No active developer apps, watched Git changes, or local agent sessions detected.
      </div>
      <div v-else class="card divide-y" style="border-color: var(--border-subtle)">
        <div
          v-for="ev in store.events"
          :key="ev.id"
          class="flex items-center justify-between gap-3 px-4 py-3 text-xs"
          style="border-color: var(--border-subtle)"
        >
          <div class="min-w-0">
            <div class="flex items-center gap-2">
              <span class="font-medium">{{ ev.sourceName }}</span>
              <span class="badge" :class="ev.status === 'active' ? 'badge-success' : ev.status === 'error' ? 'badge-danger' : ''">
                {{ ev.status }}
              </span>
            </div>
            <div class="mt-0.5 truncate" style="color: var(--text-secondary)">{{ ev.summary }}</div>
            <div v-if="ev.changedFiles.length" class="mt-1 flex flex-wrap gap-1">
              <span v-for="f in ev.changedFiles" :key="f" class="badge font-mono text-[10px]">
                {{ f }}
              </span>
            </div>
          </div>
          <button v-if="ev.hwnd" class="btn shrink-0 px-2.5 py-1 text-xs" @click="openPipForEvent(ev)">
            <PictureInPicture2 :size="12" />
            <span>PiP</span>
          </button>
        </div>
      </div>
    </section>
  </div>
</template>
