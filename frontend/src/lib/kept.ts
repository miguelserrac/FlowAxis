// Forms that keep what was typed while another view is open.

import { createStore, useStore } from "./create";

const kept = createStore<{ values: Record<string, unknown> }>({ values: {} });

/** Fills a kept form from another place. */
export const keep = (key: string, value: unknown) => kept.set((s) => ({ values: { ...s.values, [key]: value } }));

/** Like `useState`, but the value survives until another project is opened. */
export function useKept<T>(key: string, initial: T): [T, (v: T) => void] {
  const values = useStore(kept, (s) => s.values);
  return [key in values ? (values[key] as T) : initial, (v) => keep(key, v)];
}
export const forgetForms = () => kept.set({ values: {} });
