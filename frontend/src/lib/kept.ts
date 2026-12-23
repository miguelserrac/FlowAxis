// Forms that keep what was typed while another view is open.

import { useState } from "react";

const kept = new Map<string, unknown>();

/** Like `useState`, but the value survives until another project is opened. */
export function useKept<T>(key: string, initial: T): [T, (v: T) => void] {
  const [value, set] = useState<T>(() => (kept.has(key) ? (kept.get(key) as T) : initial));
  return [
    value,
    (v) => {
      kept.set(key, v);
      set(v);
    },
  ];
}
export const forgetForms = () => kept.clear();
