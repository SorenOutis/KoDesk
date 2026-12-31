<script setup lang="ts">
import { ref, watch } from 'vue';
import type { WidgetInstanceRecord } from '@/types/kodesk';

const props = defineProps<{ instance: WidgetInstanceRecord }>();
const emit = defineEmits<{ (e: 'save-config', json: string): void }>();

function parseText(json: string): string {
  try {
    const parsed = JSON.parse(json);
    return typeof parsed.text === 'string' ? parsed.text : '';
  } catch {
    return '';
  }
}

const text = ref(parseText(props.instance.configJson));
let timer: ReturnType<typeof setTimeout> | null = null;

watch(
  () => props.instance.configJson,
  (val) => {
    const next = parseText(val);
    if (next !== text.value) text.value = next;
  },
);

function onInput() {
  if (timer) clearTimeout(timer);
  timer = setTimeout(() => {
    emit('save-config', JSON.stringify({ text: text.value }));
  }, 350);
}
</script>

<template>
  <textarea
    v-model="text"
    class="h-full w-full resize-none border-0 bg-transparent p-2.5 text-xs leading-relaxed outline-none"
    style="color: var(--text-primary)"
    placeholder="Jot something down..."
    @input="onInput"
  />
</template>
