import type { ReactNode } from "react";

export type IconName =
  | "inbox"
  | "home"
  | "triage"
  | "check-circle"
  | "search"
  | "folder"
  | "files"
  | "activity"
  | "hard-drive"
  | "clock"
  | "graph"
  | "settings"
  | "command"
  | "chevron-down"
  | "chevron-right"
  | "chevron-left"
  | "x"
  | "plus"
  | "refresh"
  | "pin"
  | "archive"
  | "trash"
  | "copy"
  | "open"
  | "shield"
  | "alert"
  | "info"
  | "zap"
  | "file-text"
  | "terminal"
  | "bookmark"
  | "eye"
  | "filter"
  | "keyboard"
  | "rows"
  | "lock"
  | "check"
  | "merge"
  | "send"
  | "columns"
  | "edit";

const PATHS: Record<IconName, ReactNode> = {
  inbox: (
    <>
      <path d="M3 12l2.2-6.4A2 2 0 0 1 7.1 4.2h9.8a2 2 0 0 1 1.9 1.4L21 12" />
      <path d="M3 12v6a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-6h-5l-1.5 2.5h-5L8 12H3z" />
    </>
  ),
  home: (
    <>
      <path d="M3.5 10.5L12 3.5l8.5 7" />
      <path d="M5.5 9.5V19a1.5 1.5 0 0 0 1.5 1.5h10A1.5 1.5 0 0 0 18.5 19V9.5" />
      <path d="M10 20.5v-6h4v6" />
    </>
  ),
  triage: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M8.5 12.2l2.4 2.4 4.6-4.8" />
    </>
  ),
  "check-circle": (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M8 12.3l2.7 2.7L16.3 9" />
    </>
  ),
  search: (
    <>
      <circle cx="10.8" cy="10.8" r="6.5" />
      <path d="M15.6 15.6L20 20" />
    </>
  ),
  folder: (
    <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8.5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" />
  ),
  files: (
    <>
      <path d="M8 3.5h8l4 4V18a1.5 1.5 0 0 1-1.5 1.5H8A1.5 1.5 0 0 1 6.5 18V5A1.5 1.5 0 0 1 8 3.5z" />
      <path d="M16 3.5V8h4" />
      <path d="M4 7.5v12A1.5 1.5 0 0 0 5.5 21h11" />
    </>
  ),
  activity: (
    <>
      <path d="M3 12h4l2.2-6 3.6 12 2.2-6h6" />
    </>
  ),
  "hard-drive": (
    <>
      <path d="M4.5 5h15l2 7v5a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2v-5l2-7z" />
      <path d="M2.5 12h19" />
      <path d="M6.5 15.5h.01M10 15.5h.01" />
    </>
  ),
  clock: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 7.5V12l3 2" />
    </>
  ),
  graph: (
    <>
      <circle cx="12" cy="5" r="2.4" />
      <circle cx="5" cy="18" r="2.4" />
      <circle cx="19" cy="18" r="2.4" />
      <path d="M10.5 7L6.4 15.8M13.5 7l4.1 8.8M7.4 18h9.2" />
    </>
  ),
  settings: (
    <>
      <circle cx="12" cy="12" r="3" />
      <path d="M19 12a7 7 0 0 0-.1-1.2l2-1.6-2-3.4-2.4 1a7 7 0 0 0-2-1.2L14 3h-4l-.4 2.6a7 7 0 0 0-2 1.2l-2.4-1-2 3.4 2 1.6A7 7 0 0 0 5 12c0 .4 0 .8.1 1.2l-2 1.6 2 3.4 2.4-1a7 7 0 0 0 2 1.2L10 21h4l.4-2.6a7 7 0 0 0 2-1.2l2.4 1 2-3.4-2-1.6c.1-.4.1-.8.2-1.2z" />
    </>
  ),
  command: (
    <>
      <path d="M9 6a2.5 2.5 0 1 0-2.5 2.5H18A2.5 2.5 0 1 0 15.5 6v12a2.5 2.5 0 1 0 2.5-2.5H6A2.5 2.5 0 1 0 9 18V6z" />
    </>
  ),
  "chevron-down": <path d="M6.5 9.5L12 15l5.5-5.5" />,
  "chevron-right": <path d="M9.5 6.5L15 12l-5.5 5.5" />,
  "chevron-left": <path d="M14.5 6.5L9 12l5.5 5.5" />,
  x: <path d="M6 6l12 12M18 6L6 18" />,
  plus: <path d="M12 5v14M5 12h14" />,
  refresh: (
    <>
      <path d="M20 11a8 8 0 1 0-2.3 5.7" />
      <path d="M20 4.5V11h-6.5" />
    </>
  ),
  pin: (
    <>
      <path d="M9 4h6l-1 6 3 2.5V14H7v-1.5L10 10 9 4z" />
      <path d="M12 14v6.5" />
    </>
  ),
  archive: (
    <>
      <rect x="3.5" y="4" width="17" height="4.5" rx="1" />
      <path d="M5 8.5V19a1.5 1.5 0 0 0 1.5 1.5h11A1.5 1.5 0 0 0 19 19V8.5" />
      <path d="M10 12.5h4" />
    </>
  ),
  trash: (
    <>
      <path d="M4 6.5h16M9 6.5V4h6v2.5M6.5 6.5l.8 13a1.5 1.5 0 0 0 1.5 1.5h6.4a1.5 1.5 0 0 0 1.5-1.5l.8-13" />
      <path d="M10 10.5v6M14 10.5v6" />
    </>
  ),
  copy: (
    <>
      <rect x="8.5" y="8.5" width="11.5" height="11.5" rx="1.8" />
      <path d="M15.5 5.5v-1A1.5 1.5 0 0 0 14 3H5.5A1.5 1.5 0 0 0 4 4.5V13a1.5 1.5 0 0 0 1.5 1.5h1.5" />
    </>
  ),
  open: (
    <>
      <path d="M14 4h6v6M20 4l-9 9" />
      <path d="M18 13.5V18a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4.5" />
    </>
  ),
  shield: (
    <>
      <path d="M12 3l7.5 3v6c0 4.5-3.2 7.6-7.5 9-4.3-1.4-7.5-4.5-7.5-9V6L12 3z" />
      <path d="M9 12l2 2 4-4" />
    </>
  ),
  alert: (
    <>
      <path d="M10.7 4.3L2.8 18a1.5 1.5 0 0 0 1.3 2.2h15.8a1.5 1.5 0 0 0 1.3-2.2L13.3 4.3a1.5 1.5 0 0 0-2.6 0z" />
      <path d="M12 9.5v4.5M12 17.5h.01" />
    </>
  ),
  info: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 11v5M12 7.8h.01" />
    </>
  ),
  zap: <path d="M13 2.5L4 13.5h6.5L11 21.5l9-11h-6.5L13 2.5z" />,
  "file-text": (
    <>
      <path d="M6 3.5h8l4 4V19a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 6 19V5A1.5 1.5 0 0 1 7.5 3.5z" />
      <path d="M14 3.5V8h4M9 12h6M9 15.5h6" />
    </>
  ),
  terminal: (
    <>
      <rect x="3" y="4.5" width="18" height="15" rx="2" />
      <path d="M7 9.5l3 2.8-3 2.7M12.5 15h4.5" />
    </>
  ),
  bookmark: <path d="M6.5 4h11a1 1 0 0 1 1 1v15l-6.5-4-6.5 4V5a1 1 0 0 1 1-1z" />,
  eye: (
    <>
      <path d="M2.5 12S6 5.8 12 5.8 21.5 12 21.5 12 18 18.2 12 18.2 2.5 12 2.5 12z" />
      <circle cx="12" cy="12" r="2.8" />
    </>
  ),
  filter: <path d="M4 5h16l-6.2 7.2V18l-3.6 1.8v-7.6L4 5z" />,
  keyboard: (
    <>
      <rect x="2.5" y="6" width="19" height="12" rx="2" />
      <path d="M6 10h.5M10 10h.5M14 10h.5M18 10h.5M7.5 14h9" />
    </>
  ),
  rows: (
    <>
      <rect x="3.5" y="4.5" width="17" height="15" rx="2" />
      <path d="M3.5 9h17M3.5 13h17M3.5 16.5h17" />
    </>
  ),
  lock: (
    <>
      <rect x="5" y="10.5" width="14" height="10" rx="2" />
      <path d="M8 10.5V7.5a4 4 0 0 1 8 0v3" />
    </>
  ),
  check: <path d="M5 12.5l4.5 4.5L19 7.5" />,
  merge: (
    <>
      <circle cx="6" cy="6" r="2" />
      <circle cx="6" cy="18" r="2" />
      <circle cx="18" cy="12" r="2" />
      <path d="M6 8v8M6 10c0 2 4 2 10 2" />
    </>
  ),
  send: (
    <>
      <path d="M21 3L10.5 13.5M21 3l-6.5 18-4-7.5L3 9.5 21 3z" />
    </>
  ),
  columns: (
    <>
      <rect x="3.5" y="4.5" width="17" height="15" rx="2" />
      <path d="M12 4.5v15" />
    </>
  ),
  edit: (
    <>
      <path d="M16.5 3.5l4 4L8 20l-4.5.5L4 16 16.5 3.5z" />
    </>
  ),
};

export function Icon({
  name,
  size = 16,
  className,
}: {
  name: IconName;
  size?: number;
  className?: string;
}) {
  return (
    <svg
      className={className ? `qb-icon ${className}` : "qb-icon"}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {PATHS[name] ?? PATHS.info}
    </svg>
  );
}

/** 几何 Q 品牌标：赤陶圆角方盒 + 奶油色圆环与出锋短柄。 */
export function BrandMark({ size = 24 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="none"
      aria-hidden="true"
      focusable="false"
      className="brand-mark-svg"
    >
      <rect x="1" y="1" width="30" height="30" rx="8" fill="#c95732" />
      <circle cx="15" cy="15" r="8" stroke="#fdfcf9" strokeWidth="3" />
      <path d="M18.5 18.5L24.5 24.5" stroke="#fdfcf9" strokeWidth="3" strokeLinecap="round" />
    </svg>
  );
}
