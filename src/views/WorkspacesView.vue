<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { Plus, Save, Trash2, Check } from 'lucide-vue-next';
import { useAppStore } from '@/stores/appStore';
import { ipc, isTauriRuntime } from '@/services/ipc';

const store = useAppStore();
const newName = ref('');
const errorMsg = ref<string | null>(null);

onMounted(() => {
  store.refreshWorkspaces();
});

async function createWs() {
  const name = newName.value.trim();
  if (!name || !isTauriRuntime()) return;
  errorMsg.value = null;
  try {
    await ipc.createWorkspace(name);
    newName.value = '';
    await store.refreshWorkspaces();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function activateWs(id: string) {
  await ipc.switchWorkspace(id);
  await store.refreshWorkspaces();
  await store.refreshWidgets();
}

async function snapshotWs(id: string) {
  await ipc.snapshotWorkspace(id);
  await store.refreshWorkspaces();
}

async function deleteWs(id: string) {
  errorMsg.value = null;
  try {
    await ipc.deleteWorkspace(id);
    await store.refreshWorkspaces();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}
</script>

<template>
  <div class="mx-auto max-w-4xl space-y-6">
    <header>
      <h1 class="text-xl font-semibold tracking-tight">Workspaces</h1>
      <p class="mt-1 text-xs" style="color: var(--text-secondary)">
        Save and switch floating widget arrangements with monitor-safe coordinate clamping.
      </p>
    </header>

    <div class="flex gap-2">
      <input
        v-model="newName"
        class="input max-w-sm"
        placeholder="New workspace name..."
        @keyup.enter="createWs"
      />
      <button class="btn btn-primary" @click="createWs">
        <Plus :size="14" />
        <span>Create Workspace</span>
      </button>
    </div>

    <div
      v-if="errorMsg"
      class="rounded-md border px-3 py-2 text-xs"
      style="border-color: rgba(220, 38, 38, 0.3); color: var(--danger); background: rgba(220, 38, 38, 0.06)"
    >
      {{ errorMsg }}
    </div>

    <div class="grid gap-3 md:grid-cols-2">
      <div
        v-for="ws in store.workspaces"
        :key="ws.id"
        class="card flex flex-col justify-between p-4"
        :style="ws.isActive ? { borderColor: 'var(--accent)' } : {}"
      >
        <div>
          <div class="flex items-center justify-between">
            <h2 class="text-sm font-semibold">{{ ws.name }}</h2>
            <div class="flex gap-1">
              <span v-if="ws.isPreset" class="badge">Preset</span>
              <span v-if="ws.isActive" class="badge badge-success">
                <Check :size="11" /> Active
              </span>
            </div>
          </div>
          <p class="mt-1 text-xs" style="color: var(--text-muted)">
            {{ ws.itemCount }} saved item(s)
          </p>
        </div>
        <div class="mt-4 flex items-center gap-1.5">
          <button
            class="btn px-2.5 py-1 text-xs"
            :class="!ws.isActive ? 'btn-primary' : ''"
            :disabled="ws.isActive"
            @click="activateWs(ws.id)"
          >
            {{ ws.isActive ? 'Active' : 'Switch' }}
          </button>
          <button class="btn px-2.5 py-1 text-xs" @click="snapshotWs(ws.id)">
            <Save :size="12" />
            <span>Save Layout</span>
          </button>
          <button
            v-if="!ws.isPreset"
            class="btn btn-danger ml-auto px-2 py-1 text-xs"
            @click="deleteWs(ws.id)"
          >
            <Trash2 :size="12" />
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
