import { defineConfig } from 'vitest/config';

// Тесты без окна (план §8.2): DOM — happy-dom, xterm.js в тестах не поднимается
// (terminal/ принимает инъекцию терминала), время — инъекция `now`.
export default defineConfig({
  test: {
    environment: 'happy-dom',
    include: ['tests/**/*.test.ts'],
    css: false,
    globals: false,
    restoreMocks: true,
    clearMocks: true,
  },
});
