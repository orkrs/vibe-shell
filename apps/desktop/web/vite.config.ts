import { defineConfig } from 'vite';

// T24: сборка фронта. Плагинов нет намеренно — ни UI-фреймворка, ни CSS-препроцессора
// (план §3.3). `base: './'` нужен, чтобы Tauri-сборка (APP, T23) грузила ассеты из
// `tauri://localhost` без абсолютных путей.
export default defineConfig({
  base: './',
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2022',
    sourcemap: true,
  },
  server: {
    port: 5199,
    strictPort: true,
    host: '127.0.0.1',
  },
});
