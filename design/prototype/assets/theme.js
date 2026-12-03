/*
 * theme.js — единственный скрипт макета (~150 строк, 0 зависимостей).
 * 1) переключатель тем (localStorage, data-default-theme на <html>);
 * 2) палитра Mod+K: открытие, закрытие, стрелки по списку;
 * 3) клавиатурная навигация по дереву (roving tabindex, как в рабочем UI).
 * Демонстрационные обработчики не меняют данные: макет статичен.
 */
(function () {
  'use strict';

  var root = document.documentElement;
  var STORE = 'vs-mock-theme';

  /* ─── 1. Тема ─────────────────────────────────────────── */
  function applyTheme(theme) {
    root.classList.toggle('dark', theme === 'dark');
    root.dataset.theme = theme;
    document.querySelectorAll('[data-theme-toggle]').forEach(function (btn) {
      btn.setAttribute('aria-pressed', String(theme === 'dark'));
      btn.setAttribute('aria-label', theme === 'dark' ? 'Светлая тема' : 'Тёмная тема');
      btn.title = theme === 'dark' ? 'Светлая тема' : 'Тёмная тема';
      var on = btn.querySelector('[data-icon-dark]');
      var off = btn.querySelector('[data-icon-light]');
      if (on && off) {
        on.hidden = theme !== 'dark';
        off.hidden = theme === 'dark';
      }
    });
  }

  function initialTheme() {
    try {
      var saved = window.localStorage.getItem(STORE);
      if (saved === 'dark' || saved === 'light') return saved;
    } catch (e) { /* localStorage может быть недоступен при file:// */ }
    return root.dataset.defaultTheme === 'light' ? 'light' : 'dark';
  }

  function toggleTheme() {
    var next = root.classList.contains('dark') ? 'light' : 'dark';
    try { window.localStorage.setItem(STORE, next); } catch (e) {}
    applyTheme(next);
  }

  /* ─── 1б. Поиск: свёрнут в иконку шапки ───────────────── */
  function searchBox() { return document.querySelector('.sidebar__search'); }

  function setSearch(open) {
    var box = searchBox();
    var btn = document.querySelector('[data-search-toggle]');
    if (!box) return;
    if (btn) btn.setAttribute('aria-expanded', String(open));
    box.hidden = !open;
    if (open) {
      var input = box.querySelector('.search__input');
      if (input) input.focus();
    } else if (btn) {
      btn.focus();
    }
  }

  /* ─── 2. Палитра Mod+K ────────────────────────────────── */
  var lastFocus = null;

  function palette() { return document.querySelector('[data-palette]'); }
  function appRoot() { return document.querySelector('.app'); }

  /* aria-modal без inert — ложь для клавиатуры: гасим фон и возвращаем фокус */
  function setBackgroundInert(value) {
    var app = appRoot();
    if (app) app.inert = value;
  }

  function paletteItems(ov) {
    return Array.prototype.slice.call(ov.querySelectorAll('.palette__item'));
  }

  function selectItem(ov, index) {
    var items = paletteItems(ov);
    if (!items.length) return;
    var next = (index + items.length) % items.length;
    items.forEach(function (item, i) {
      item.classList.toggle('palette__item--selected', i === next);
    });
    items[next].scrollIntoView({ block: 'nearest' });
  }

  function openPalette() {
    var ov = palette();
    if (!ov || !ov.hidden) return; /* уже открыта */
    lastFocus = document.activeElement;
    setBackgroundInert(true);
    ov.hidden = false;
    var input = ov.querySelector('.palette__input');
    if (input) input.focus();
    selectItem(ov, 0);
  }

  function closePalette() {
    var ov = palette();
    if (!ov || ov.hidden) return;
    ov.hidden = true;
    setBackgroundInert(false);
    if (lastFocus && typeof lastFocus.focus === 'function') lastFocus.focus();
    lastFocus = null;
  }

  /* ─── 3. Дерево: стрелки, Enter, roving tabindex ──────── */
  function nodes(tree) {
    return Array.prototype.slice
      .call(tree.querySelectorAll('.node'))
      .filter(function (node) { return !node.closest('[hidden]'); });
  }

  function groupOf(node) {
    var id = node.getAttribute('data-for');
    return id ? document.getElementById(id) : null;
  }

  function expand(node, open) {
    var group = groupOf(node);
    if (!group) return;
    node.setAttribute('aria-expanded', String(open));
    group.hidden = !open;
  }

  function focusNode(node) {
    if (!node) return;
    nodes(node.closest('.tree')).forEach(function (n) { n.tabIndex = -1; });
    node.tabIndex = 0;
    node.focus();
  }

  function openSession(node) {
    if (!node.classList.contains('node--session')) return;
    node.closest('.tree').querySelectorAll('.node--session').forEach(function (n) {
      n.classList.remove('is-open', 'is-selected');
    });
    node.classList.add('is-open', 'is-selected');
  }

  document.addEventListener('click', function (event) {
    var target = event.target;

    var themeBtn = target.closest('[data-theme-toggle]');
    if (themeBtn) { toggleTheme(); return; }

    var searchBtn = target.closest('[data-search-toggle]');
    if (searchBtn) {
      setSearch(searchBox() ? searchBox().hidden : true);
      return;
    }

    var openBtn = target.closest('[data-palette-open]');
    if (openBtn) { event.preventDefault(); openPalette(); return; }

    var ov = palette();
    if (ov && !ov.hidden) {
      if (target.classList.contains('overlay') || target.closest('[data-palette-close]')) {
        closePalette();
        return;
      }
      var item = target.closest('.palette__item');
      if (item) {
        var items = paletteItems(ov);
        selectItem(ov, items.indexOf(item));
        return;
      }
    }

    var node = target.closest('.tree .node');
    if (node) {
      focusNode(node);
      if (node.hasAttribute('data-for')) {
        expand(node, node.getAttribute('aria-expanded') !== 'true');
      } else {
        openSession(node);
      }
    }
  });

  document.addEventListener('keydown', function (event) {
    var mod = event.metaKey || event.ctrlKey;

    if (mod && event.key.toLowerCase() === 'k') {
      event.preventDefault();
      var ov = palette();
      if (ov) { ov.hidden ? openPalette() : closePalette(); }
      return;
    }

    if (mod && event.key.toLowerCase() === 'f') {
      event.preventDefault();
      setSearch(true);
      return;
    }

    var box = searchBox();
    if (box && !box.hidden && event.key === 'Escape') {
      event.preventDefault();
      setSearch(false);
      return;
    }

    var current = palette();
    if (current && !current.hidden) {
      var items = paletteItems(current);
      if (event.key === 'Escape') { event.preventDefault(); closePalette(); return; }
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        var index = items.findIndex(function (item) {
          return item.classList.contains('palette__item--selected');
        });
        selectItem(current, index + (event.key === 'ArrowDown' ? 1 : -1));
        return;
      }
    }

    var focused = document.activeElement;
    if (!focused || !focused.classList || !focused.classList.contains('node')) return;

    var list = nodes(focused.closest('.tree'));
    var at = list.indexOf(focused);
    var project = focused.hasAttribute('data-for');

    if (event.key === 'ArrowDown') { event.preventDefault(); focusNode(list[at + 1]); }
    else if (event.key === 'ArrowUp') { event.preventDefault(); focusNode(list[at - 1]); }
    else if (event.key === 'ArrowRight' && project) { event.preventDefault(); expand(focused, true); }
    else if (event.key === 'ArrowLeft' && project) { event.preventDefault(); expand(focused, false); }
    else if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      if (project) expand(focused, focused.getAttribute('aria-expanded') !== 'true');
      else openSession(focused);
    }
  });

  document.addEventListener('DOMContentLoaded', function () {
    applyTheme(initialTheme());
    var tree = document.querySelector('.tree');
    if (tree) {
      var list = nodes(tree);
      list.forEach(function (node, i) { node.tabIndex = i === 0 ? 0 : -1; });
    }
    var ov = palette();
    if (ov) selectItem(ov, 0);
  });
})();
