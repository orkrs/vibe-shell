/**
 * Точка входа фронта (T24).
 *
 * `connect()` сам решает, куда идти: в webview Tauri — в реальные команды §4.9,
 * в браузере или при `VITE_VS_MOCK=1` — в mock на фикстуре 110 сессий.
 * `npm run dev:mock` — именно второй путь, без Tauri и без `~/.vibe`.
 */

import './shell/styles.css';
import { connect } from './ipc';
import { startApp } from './shell/app';

const root = document.getElementById('app');
if (root === null) {
  throw new Error('index.html: нет узла #app');
}

void (async () => {
  try {
    const ipc = await connect();
    // `VITE_VS_AUTOOPEN=1` (есть в `.env.mock`) открывает первую «спокойную» сессию —
    // удобно для `dev:mock` и скриншотов без мыши. В продакшене флага нет.
    const app = await startApp(root, ipc, {
      autoOpenFirstSession: import.meta.env.VITE_VS_AUTOOPEN === '1',
    });
    window.addEventListener('beforeunload', () => app.dispose(), { once: true });
  } catch (error) {
    const box = document.createElement('pre');
    box.className = 'workspace__placeholder';
    box.textContent = `vibe-shell: не удалось запустить фронт\n${String(error)}`;
    root.replaceChildren(box);
    throw error;
  }
})();
