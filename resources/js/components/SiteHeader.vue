<script setup>
import AtomsMark from './AtomsMark.vue';
</script>

<template>
  <header class="site-header">
    <AtomsMark />
    <div class="header-actions">
      <slot />
      <a class="quiet-link github-link" href="https://github.com/AtomsPHP/atoms" target="_blank" rel="noopener noreferrer">
        GitHub
        <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M14 3h7v7m0-7L10 14" />
          <path d="M10 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-5" />
        </svg>
      </a>
    </div>
  </header>
</template>
