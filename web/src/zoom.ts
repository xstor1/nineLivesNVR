/** Enlarging a picture to see a part of it, without anything of a browser. */

/** `x` and `y` say how far the picture is moved, as a part of the size of the screen it is on. */
export interface Zoom {
  scale: number;
  x: number;
  y: number;
}

export const WHOLE: Zoom = { scale: 1, x: 0, y: 0 };
/** Beyond this there are only squares to see, even with 4K. */
export const LARGEST = 10;
/** What pressing twice does. */
export const CLOSER = 2.5;

export const isWhole = (z: Zoom): boolean => z.scale <= 1;

/** The edges of the picture never leave the edges of the screen. */
function inside({ scale, x, y }: Zoom): Zoom {
  // A little more than whole is only a finger that trembles.
  if (scale < 1.02) return WHOLE;
  const hold = (v: number) => Math.min(0, Math.max(v, 1 - scale));
  return { scale, x: hold(x), y: hold(y) };
}

/** Enlarges so that what is at the place (from 0 to 1) stays there. */
export function zoomAt(z: Zoom, factor: number, [px, py]: [number, number]): Zoom {
  const scale = Math.min(Math.max(z.scale * factor, 1), LARGEST);
  const grown = scale / z.scale;
  return inside({ scale, x: px - (px - z.x) * grown, y: py - (py - z.y) * grown });
}

export const moveBy = (z: Zoom, x: number, y: number): Zoom => inside({ ...z, x: z.x + x, y: z.y + y });

/** Pressing twice enlarges what is there, or shows everything again. */
export const toggleAt = (z: Zoom, place: [number, number]): Zoom => (isWhole(z) ? zoomAt(z, CLOSER, place) : WHOLE);

/** How much one turn of a wheel enlarges. Touchpads send many small ones, mice a few large ones. */
export const wheelFactor = (delta: number, lines: boolean): number =>
  Math.exp(-Math.min(Math.max(lines ? delta * 20 : delta, -80), 80) / 300);

export const zoomText = ({ scale }: Zoom): string => `${scale < 9.95 ? scale.toFixed(1) : Math.round(scale)}×`;
