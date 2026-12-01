<script setup>
import { computed, ref } from 'vue';
import Prism from 'prismjs';
import 'prismjs/components/prism-rust.js';
import game from '../../../guests/game/src/lib.rs?raw';
import board from '../../../guests/game/src/board.rs?raw';
import directory from '../../../guests/directory/src/lib.rs?raw';

const files = [
  { name: 'game/src/lib.rs', source: game },
  { name: 'game/src/board.rs', source: board },
  { name: 'directory/src/lib.rs', source: directory },
];
const selected = ref(0);
const expanded = ref(false);
const code = ref(null);
const copyLabel = ref('Copy');
const highlighted = computed(() => Prism.highlight(files[selected.value].source, Prism.languages.rust, 'rust'));

async function copySource() {
  try {
    await navigator.clipboard.writeText(files[selected.value].source);
    copyLabel.value = 'Copied';
  } catch {
    const range = document.createRange();
    range.selectNodeContents(code.value);
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
    copyLabel.value = 'Source selected';
  }
  window.setTimeout(() => { copyLabel.value = 'Copy'; }, 1400);
}

function navigateTabs(event) {
  const next = {
    ArrowLeft: (selected.value + files.length - 1) % files.length,
    ArrowRight: (selected.value + 1) % files.length,
    Home: 0,
    End: files.length - 1,
  }[event.key];
  if (next === undefined) return;
  event.preventDefault();
  selected.value = next;
  event.currentTarget.querySelectorAll('[role="tab"]')[next].focus();
}
</script>

<template>
  <div class="source-panel">
    <div class="source-toolbar">
      <div class="source-tabs" role="tablist" aria-label="Atom source files" @keydown="navigateTabs">
        <button
          v-for="(file, index) in files"
          :key="file.name"
          role="tab"
          :id="`source-tab-${index}`"
          aria-controls="source-code"
          :tabindex="selected === index ? 0 : -1"
          :aria-selected="selected === index"
          @click="selected = index"
        >{{ file.name }}</button>
      </div>
      <button class="copy-button" @click="copySource">{{ copyLabel }}</button>
    </div>
    <div id="source-code" class="code-window" :class="{ expanded }" role="tabpanel" :aria-labelledby="`source-tab-${selected}`" tabindex="0">
      <pre><code ref="code" class="language-rust" v-html="highlighted"></code></pre>
      <div v-if="!expanded" class="code-fade"></div>
    </div>
    <button class="expand-code" aria-controls="source-code" :aria-expanded="expanded" @click="expanded = !expanded">{{ expanded ? 'Collapse source ↑' : 'Expand source ↓' }}</button>
  </div>
</template>
