// SPDX-License-Identifier: GPL-3.0-or-later

/** A block of the map, in percent of the whole. */
export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * A squarified treemap: one rectangle per value, its area in proportion, kept as square as it
 * goes. `values` are positive and sorted from big to small; `aspect` is the map's width divided
 * by its height.
 */
export function treemap(values: number[], aspect: number): Rect[] {
  const total = values.reduce((sum, v) => sum + v, 0);
  if (total <= 0) return [];
  // Laid out in a box of `aspect` × 1, then turned into percentages.
  const areas = values.map((v) => (v / total) * aspect);
  const rects: Rect[] = [];
  let [x, y, width, height] = [0, 0, aspect, 1];
  let start = 0;
  while (start < areas.length) {
    const side = Math.min(width, height);
    // A row along the short side takes blocks for as long as that makes its worst one squarer.
    let end = start;
    let sum = 0;
    let worst = Infinity;
    while (end < areas.length) {
      const next = sum + areas[end]!;
      const biggest = areas[start]!;
      const smallest = areas[end]!;
      const ratio = Math.max((side * side * biggest) / (next * next), (next * next) / (side * side * smallest));
      if (ratio > worst) break;
      worst = ratio;
      sum = next;
      end++;
    }
    const depth = sum / side;
    const across = width >= height;
    let at = 0;
    for (const area of areas.slice(start, end)) {
      const length = area / depth;
      const rect = across ? { x, y: y + at, width: depth, height: length } : { x: x + at, y, width: length, height: depth };
      rects.push({ x: (rect.x / aspect) * 100, y: rect.y * 100, width: (rect.width / aspect) * 100, height: rect.height * 100 });
      at += length;
    }
    if (across) {
      x += depth;
      width -= depth;
    } else {
      y += depth;
      height -= depth;
    }
    start = end;
  }
  return rects;
}
