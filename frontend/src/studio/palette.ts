// Bridge between the palette of the left panel and the canvas.

import type { Note, NodeType } from "../lib/types";

export type Item = NodeType | Note["kind"];

type At = { clientX: number; clientY: number };
export const palettePick = {
  /** Returns true while the pointer is over the canvas. */
  onMove: null as ((type: Item, at: At) => boolean | undefined) | null,
  onDrop: null as ((type: Item, at: At) => void) | null,
  onClick: null as ((type: Item) => void) | null,
};
