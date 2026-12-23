// Line icons on a 16 px grid.

const PATHS = {
  studio: "M2.5 4.5h4v3h-4zM9.5 2.5h4v3h-4zM9.5 10.5h4v3h-4zM6.5 6c1.8 0 1.2-2 3-2M6.5 6c2 0 1 6 3 6",
  monte_carlo: "M2 13.5h12M3.5 13.5V10M6 13.5V6.5M8.5 13.5V3M11 13.5V7.5M13 13.5V11",
  compare: "M8 2v12M3 5h2.5M3 8h2.5M3 11h2.5M10.5 5H13M10.5 8h1.5M10.5 11H13",
  optimize: "M2.5 2.5v11h11M4.5 5c.5 4 3 6 8 6.2M6 4.2h.01M9.5 5.5h.01M12 4h.01M10.5 8h.01",
  analysis: "M8 2v12M8 4.200h5.500M8 4.200H4M8 8h3.500M8 8H5.500M8 11.800h1.800M8 11.800H6.500",
  fit_curve: "M2.500 13.500h11M4 13.500V10M6.700 13.500V6M9.400 13.500V7.500M12 13.500v-2.500M2.500 9.500C4.500 9 5 3 7 3s3 6 6.500 7",
  resources: "M2.5 3.5h11v10h-11zM2.5 6.5h11M5.5 2v2.5M10.5 2v2.5M5 9h1.5M8.5 9H11M5 11.3h3",
  settings: "M2.5 4.5h7M12.5 4.5h1M2.5 11.5h1M6.5 11.5h7M11 3a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3zM5 10a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3z",
  source: "M2.5 8h7M7 5l3 3-3 3M13 3v10",
  sink: "M3 3v10M5.5 8h7M10 5l3 3-3 3",
  queue: "M2.5 5.5h2v5h-2zM7 5.5h2v5H7zM11.5 5.5h2v5h-2z",
  server: "M3 3.5h10v9H3zM8 5.5v5M5.5 8h5",
  router: "M2.5 8h3.5M6 8l4-4h3.5M6 8l4 4h3.5M12 2.5L13.5 4 12 5.5M12 10.5l1.5 1.5-1.5 1.5",
  resource_pool: "M5.5 3a2 2 0 1 1 0 4 2 2 0 0 1 0-4zM2 13c0-2.5 1.3-4 3.5-4S9 10.5 9 13M10.5 4a1.6 1.6 0 1 1 0 3.2M11 9.2c1.9.2 3 1.6 3 3.8",
  delay: "M8 2.5a5.5 5.5 0 1 1 0 11 5.5 5.5 0 0 1 0-11zM8 5v3l2.200 1.500",
  seize: "M5.500 7.500V5.300a2.500 2.500 0 0 1 5 0v2.200M3.500 7.500h9v6h-9zM8 9.500v2M6.900 10.500h2.200",
  release: "M5.500 7.500V5.300a2.500 2.500 0 0 1 4.800-1M3.500 7.500h9v6h-9zM6.900 10.500h2.200",
  assign: "M8.500 2.500h5v5l-6 6-5-5zM11 5h.01M5.500 8.500l2 2",
  batch: "M2.500 2.500h11v11h-11zM5 5h2v2H5zM9 5h2v2H9zM5 9h2v2H5zM9 9h2v2H9z",
  separate: "M2 6h4v4H2zM10 2.500h4v4h-4zM10 9.500h4v4h-4zM6 8h1.500M7.500 8l2.500-3.500M7.500 8l2.500 3.500",
  assembly: "M2 2.500h4v4H2zM2 9.500h4v4H2zM10 6h4v4h-4zM6 4.500L8.500 8M6 11.500L8.500 8M8.500 8H10",
  gate: "M3 3v10M13 3v10M3 5.500h4v5H3M13 5.500H9v5h4",
  frame: "M2.500 5.500V13h11V3h-11zM2.500 6h11",
  note: "M3 2.500h10v7.500L9.500 13.500H3zM9.500 13.500V10H13M5.500 5.500h5M5.500 8h3.500",
  align_left: "M2.500 2v12M5 4h8v2.500H5zM5 9.500h5V12H5z",
  align_center: "M8 2v12M3.500 4h9v2.500h-9zM5.500 9.500h5V12h-5z",
  align_right: "M13.500 2v12M3 4h8v2.500H3zM6 9.500h5V12H6z",
  align_top: "M2 2.500h12M4 5v8h2.500V5zM9.500 5v5H12V5z",
  align_middle: "M2 8h12M4 3.500v9h2.500v-9zM9.500 5.500v5H12v-5z",
  align_bottom: "M2 13.500h12M4 3v8h2.500V3zM9.500 6v5H12V6z",
  spread_horizontal: "M2.500 2v12M13.500 2v12M6.500 4.500h3v7h-3z",
  spread_vertical: "M2 2.500h12M2 13.500h12M4.500 6.500h7v3h-7z",
  guide: "M8 4.500C6.500 3.300 4.500 3 2.500 3v9.500c2 0 4 .3 5.500 1.500 1.500-1.200 3.500-1.500 5.500-1.500V3c-2 0-4 .3-5.500 1.500zM8 4.500V14",
  clock: "M8 2.500a5.500 5.500 0 1 1 0 11 5.500 5.500 0 0 1 0-11zM8 5v3h2.500",
  play: "M5 3.2v9.6L12.5 8z",
  pause: "M5 3.5v9M11 3.5v9",
  step: "M4 3.5v9L10 8zM12 3.5v9",
  reset: "M3.2 6A5.2 5.2 0 1 1 2.8 9M3 2.8V6h3.2",
  open: "M2 12.5v-9h4l1.5 1.8H13v2M2 12.5L4 7.3h10.5l-2 5.2z",
  save: "M3 3h8l2 2v8H3zM5.5 3v3.5h5V3M5.5 13V9.5h5V13",
  save_as: "M8 13H3V3h8l2 2v2.5M5.5 3v3h4.5V3M9.5 13.5l.4-1.8 3.3-3.3 1.4 1.4-3.3 3.3z",
  lock: "M4 7.5h8v6H4zM5.5 7.5V5.3a2.5 2.5 0 0 1 5 0v2.2",
  unlock: "M4 7.5h8v6H4zM5.5 7.5V5.3a2.5 2.5 0 0 1 4.8-.9",
  clone: "M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3",
  edit: "M3 13l.6-2.7 7.2-7.2 2.1 2.1-7.2 7.2z",
  trash: "M3 4.5h10M6 4.5V3h4v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5M6.8 7v3.8M9.2 7v3.8",
  plus: "M8 3v10M3 8h10",
  minus: "M3 8h10",
  close: "M4 4l8 8M12 4l-8 8",
  check: "M3 8.5l3.2 3.2L13 5",
  chevron: "M5 6.5l3 3 3-3",
  left: "M9.5 4.5L6 8l3.5 3.5",
  right: "M6.5 4.5L10 8l-3.5 3.5",
  undo: "M5.5 3L2.5 6l3 3M2.8 6h6.4a3.8 3.8 0 0 1 0 7.5H6",
  redo: "M10.5 3l3 3-3 3M13.2 6H6.8a3.8 3.8 0 0 0 0 7.5H10",
  fit: "M2.5 6V2.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10",
  layout: "M2.5 6.5h3v3h-3zM10.5 2.5h3v3h-3zM10.5 10.5h3v3h-3zM5.5 8H8M8 4v8M8 4h2.5M8 12h2.5",
  heat: "M8 2c.5 2.5 3.5 3.8 3.5 7a3.5 3.5 0 0 1-7 0c0-1.3.6-2.2 1.4-3 .2 1 .7 1.6 1.3 1.8C7 5.5 7.2 3.5 8 2z",
  mcp: "M5.5 2.500v3M10.5 2.500v3M3.5 5.500h9V8a4.5 4.5 0 0 1-9 0zM8 12.500v2",
  copy: "M5.5 5.500h8v8h-8zM10.5 5.500v-3h-8v8h3",
  warning: "M8 2.500l6 11H2zM8 6.500v3.200M8 11.600v.1",
  error: "M8 2a6 6 0 1 1 0 12A6 6 0 0 1 8 2zM8 5v3.800M8 10.800v.1",
  info: "M8 2a6 6 0 1 1 0 12A6 6 0 0 1 8 2zM8 7.300v3.700M8 5v.1",
  up: "M8 13V3.500M4 7l4-4 4 4",
  down: "M8 3v9.500M4 9l4 4 4-4",
  star: "M8 2.300l1.7 3.6 3.9.5-2.9 2.7.8 3.900L8 11.1 4.5 13l.8-3.900L2.4 6.400l3.9-.5z",
  table: "M2.5 3h11v10h-11zM2.5 6.300h11M2.5 9.600h11M6.5 3v10",
  home: "M2.500 7.500L8 3l5.500 4.500M4 6.500v6.500h3V9.500h2V13h3V6.500",
  search: "M7 2.500a4.500 4.500 0 1 1 0 9 4.500 4.500 0 0 1 0-9zM10.300 10.300l3.200 3.200",
  history: "M3 5.500A5.500 5.500 0 1 1 2.500 8M2.800 2.800v3h3M8 5v3.200l2.200 1.300",
  pin: "M6 2.500h4M6.500 2.500v4L4.500 9h7l-2-2.500v-4M8 9v4.500",
  more: "M3 7.400h1.200v1.200H3zM7.400 7.400h1.200v1.200H7.400zM11.800 7.400h1.200v1.200h-1.200z",
  keyboard: "M2 4.500h12v7H2zM4.500 7h.01M7 7h.01M9.500 7h.01M12 7h.01M5.500 9.300h5",
  export: "M8 9.500V2.500M5 5.200l3-2.700 3 2.700M3 8.500v5h10v-5",
  external: "M9.500 2.500h4v4M13.500 2.500l-6 6M11.500 9v4h-9V4h4.500",
  folder: "M2 12.500v-9h4l1.500 1.800H14v7.200z",
  file: "M4 2h5l3 3v9H4zM9 2v3h3",
} as const;

export type IconName = keyof typeof PATHS;

export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg
      className="icon"
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={name === "pause" ? 2 : 1.3}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={PATHS[name]} fill={name === "play" ? "currentColor" : undefined} />
    </svg>
  );
}

export const iconPath = (name: IconName): string => PATHS[name];

export function Logo({ size = 18 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <path d="M8 12c5 0 4-6 9-6" stroke="currentColor" strokeWidth="2.6" />
      <path d="M8 12c5 0 4 6 9 6" stroke="currentColor" strokeWidth="2.6" opacity=".5" />
      <circle cx="6" cy="12" r="3" stroke="currentColor" strokeWidth="2.6" />
      <rect x="16" y="3.5" width="5" height="5" rx="1.2" fill="currentColor" />
      <rect x="16" y="15.5" width="5" height="5" rx="1.2" fill="currentColor" opacity=".55" />
    </svg>
  );
}
