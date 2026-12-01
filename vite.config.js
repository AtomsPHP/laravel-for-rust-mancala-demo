import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';

export default defineConfig({
  plugins: [vue()],
  publicDir: false,
  build: {
    outDir: 'public/build',
    rollupOptions: {
      input: 'resources/js/app.js',
      output: { entryFileNames: 'app.js', assetFileNames: '[name][extname]' },
    },
  },
  test: { environment: 'happy-dom', include: ['resources/js/**/*.test.js'] },
});
