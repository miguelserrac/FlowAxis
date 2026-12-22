// Bridge between the palette of the left panel and the canvas.

import type { NodeType } from "../lib/types";

type At = { clientX: number; clientY: number };
export const palettePick = {
  /** Returns true while the pointer is over the canvas. */
  onMove: null as ((type: NodeType, at: At) => boolean | undefined) | null,
  onDrop: null as ((type: NodeType, at: At) => void) | null,
  onClick: null as ((type: NodeType) => void) | null,
};
