/**
 * T24/T26: дымовая проверка каркаса без Tauri — ровно то, что делает
 * `npm run dev:mock`: `connect({mock:true})` → `startApp` → дерево из 110 сессий.
 *
 * xterm здесь не открывается (клика по сессии нет), поэтому тест не требует
 * canvas: проверяется сборка окна, подписка на события и дерево.
 */

import { describe, expect, it } from 'vitest';

import { startApp } from '../src/shell/app';
import { createMockIpc } from '../src/mock/ipc-mock';

describe('каркас окна (mock)', () => {
  it('поднимается на фикстуре 110 сессий и рисует 4 папки', async () => {
    document.body.replaceChildren();
    const root = document.createElement('div');
    root.id = 'app';
    document.body.appendChild(root);

    const app = await startApp(root, createMockIpc());
    expect(root.querySelector('.sidebar__mode')?.textContent).toBe('mock');
    expect(root.querySelectorAll('.tree__project')).toHaveLength(4);
    expect(app.tree.model).toHaveLength(4);
    expect(app.tree.model.reduce((sum, node) => sum + node.counters.total, 0)).toBe(10);
    expect(root.querySelector('.workspace__placeholder')).not.toBeNull();
    expect(root.querySelector('.app__health')?.textContent).toContain('демон');
    app.dispose();
    expect(root.querySelector('.tree')).toBeNull();
  });
});
