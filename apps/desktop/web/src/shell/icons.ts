/**
 * Иконки и флаг (порт из макета: design/prototype/assets/logo.svg и инлайн-SVG экранов).
 *
 * Только `createElementNS`: никакого `innerHTML` и никаких внешних URL — CSP APP-слоя
 * (T23) не разрешает сторонние origin, а данные из `~/.vibe` в разметку не попадают
 * по построению. Геометрия флага снята с живого SVG mistral.ai: сетка 7×5 по 3 px,
 * 20 прямоугольников из 35, вертикальный «тепловой» градиент.
 */

const SVG_NS = 'http://www.w3.org/2000/svg';

function svgEl<K extends keyof SVGElementTagNameMap>(
  tag: K,
  attrs: Record<string, string | number>,
): SVGElementTagNameMap[K] {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [name, value] of Object.entries(attrs)) node.setAttribute(name, String(value));
  return node;
}

function icon(size: number, children: SVGElement[]): SVGSVGElement {
  const svg = svgEl('svg', {
    width: size,
    height: size,
    viewBox: `0 0 ${size} ${size}`,
    'aria-hidden': 'true',
    focusable: 'false',
  });
  svg.append(...children);
  return svg;
}

/** Флаг бренда: 21×15, роль `img` с подписью. */
export function brandLogo(): SVGSVGElement {
  const svg = svgEl('svg', {
    width: 21,
    height: 15,
    viewBox: '0 0 21 15',
    role: 'img',
    'aria-label': 'Флаг vibe-shell',
    class: 'brand__logo',
  });
  const rows: Array<[string, Array<[number, number]>]> = [
    ['#FFAF01', [[3, 0], [15, 0]]],
    ['#FF8204', [[3, 3], [6, 3], [12, 3], [15, 3]]],
    ['#FA500F', [[3, 6], [6, 6], [9, 6], [12, 6], [15, 6]]],
    ['#E61300', [[3, 9], [9, 9], [15, 9]]],
    ['#C4001D', [[0, 12], [3, 12], [6, 12], [12, 12], [15, 12], [18, 12]]],
  ];
  for (const [fill, cells] of rows) {
    const group = svgEl('g', { fill });
    for (const [x, y] of cells) group.appendChild(svgEl('rect', { x, y, width: 3, height: 3 }));
    svg.appendChild(group);
  }
  return svg;
}

/** Лупа: 12×12, штрих 1.4. */
export function searchIcon(): SVGSVGElement {
  const stroke = (tag: 'circle' | 'path', attrs: Record<string, string | number>) =>
    svgEl(tag, { fill: 'none', stroke: 'currentColor', 'stroke-width': 1.4, ...attrs });
  return icon(12, [stroke('circle', { cx: 5, cy: 5, r: 3.6 }), stroke('path', { d: 'M7.8 7.8 11 11' })]);
}

/** Солнце (тема тёмная → переключение на светлую). */
export function sunIcon(): SVGSVGElement {
  const rays = svgEl('path', {
    fill: 'currentColor',
    d: 'M6 0h1.2v2.2H6zM6 9.8h1.2V12H6zM0 6h2.2v1.2H0zM9.8 6H12v1.2H9.8zM2 2l.9-.9 1.5 1.5-.9.9zM7.6 7.6l.9-.9 1.5 1.5-.9.9zM2 10l1.5-1.5.9.9L2.9 11zM7.6 4.4l1.5-1.5.9.9L8.5 5.3z',
  });
  return icon(12, [rays, svgEl('rect', { x: 4, y: 4, width: 4, height: 4, fill: 'currentColor' })]);
}

/** Луна (тема светлая → переключение на тёмную). */
export function moonIcon(): SVGSVGElement {
  return icon(12, [
    svgEl('path', {
      fill: 'currentColor',
      d: 'M7.4 1.2A4.6 4.6 0 1 0 10.8 8 5.2 5.2 0 0 1 7.4 1.2z',
    }),
  ]);
}

/** «Приложения»: четыре квадрата. */
export function appsIcon(): SVGSVGElement {
  const stroke = (x: number, y: number) =>
    svgEl('rect', {
      x,
      y,
      width: 3.8,
      height: 3.8,
      fill: 'none',
      stroke: 'currentColor',
      'stroke-width': 1.2,
    });
  return icon(12, [stroke(1.2, 1.2), stroke(7, 1.2), stroke(1.2, 7), stroke(7, 7)]);
}

/** «Контекст»: документ с правилами. */
export function contextIcon(): SVGSVGElement {
  return icon(12, [
    svgEl('path', {
      d: 'M2.2 1.2h6.2l1.4 1.4v8.2H2.2zM4 4.2h4M4 6.2h4M4 8.2h2.4',
      fill: 'none',
      stroke: 'currentColor',
      'stroke-width': 1.2,
    }),
  ]);
}

/** «Расписание»: часы. */
export function clockIcon(): SVGSVGElement {
  return icon(12, [
    svgEl('circle', { cx: 6, cy: 6, r: 4.8, fill: 'none', stroke: 'currentColor', 'stroke-width': 1.2 }),
    svgEl('path', { d: 'M6 3.1v3.1l2.1 1.3', fill: 'none', stroke: 'currentColor', 'stroke-width': 1.2 }),
  ]);
}
