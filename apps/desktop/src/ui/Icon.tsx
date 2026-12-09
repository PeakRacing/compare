import type { ReactElement, SVGProps } from "react";

export type IconName =
  | "chevron-left"
  | "chevron-right"
  | "chevron-down"
  | "more"
  | "close"
  | "plus"
  | "copy"
  | "arrow-right"
  | "arrow-left"
  | "trash"
  | "swap"
  | "search"
  | "settings"
  | "help"
  | "sun"
  | "moon"
  | "monitor"
  | "file"
  | "file-code"
  | "folder"
  | "folder-open"
  | "link"
  | "archive"
  | "branch"
  | "image"
  | "wrap"
  | "hash"
  | "pilcrow"
  | "font-plus"
  | "font-minus"
  | "save"
  | "refresh"
  | "external"
  | "clipboard"
  | "lock"
  | "unlock"
  | "check"
  | "columns"
  | "tree"
  | "sliders"
  | "diff";

const paths: Record<IconName, ReactElement> = {
  "chevron-left": <path d="M15 18l-6-6 6-6" />,
  "chevron-right": <path d="M9 18l6-6-6-6" />,
  "chevron-down": <path d="M6 9l6 6 6-6" />,
  more: (
    <>
      <circle cx="5" cy="12" r="1.4" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="1.4" fill="currentColor" stroke="none" />
      <circle cx="19" cy="12" r="1.4" fill="currentColor" stroke="none" />
    </>
  ),
  close: <path d="M18 6L6 18M6 6l12 12" />,
  plus: <path d="M12 5v14M5 12h14" />,
  copy: (
    <>
      <rect x="9" y="9" width="12" height="12" rx="2" />
      <path d="M5 15H4a1 1 0 01-1-1V4a1 1 0 011-1h10a1 1 0 011 1v1" />
    </>
  ),
  "arrow-right": <path d="M4 12h16M14 6l6 6-6 6" />,
  "arrow-left": <path d="M20 12H4M10 6l-6 6 6 6" />,
  trash: <path d="M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14M10 10v6M14 10v6" />,
  swap: <path d="M7 4L3 8l4 4M3 8h12M17 20l4-4-4-4M21 16H9" />,
  search: (
    <>
      <circle cx="11" cy="11" r="7" />
      <path d="M20 20l-4-4" />
    </>
  ),
  settings: (
    <>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.7 1.7 0 00.3 1.9l.1.1a2 2 0 11-2.8 2.8l-.1-.1a1.7 1.7 0 00-1.9-.3 1.7 1.7 0 00-1 1.5V21a2 2 0 11-4 0v-.1a1.7 1.7 0 00-1.1-1.5 1.7 1.7 0 00-1.9.3l-.1.1a2 2 0 11-2.8-2.8l.1-.1a1.7 1.7 0 00.3-1.9 1.7 1.7 0 00-1.5-1H3a2 2 0 110-4h.1a1.7 1.7 0 001.5-1.1 1.7 1.7 0 00-.3-1.9l-.1-.1a2 2 0 112.8-2.8l.1.1a1.7 1.7 0 001.9.3H10a1.7 1.7 0 001-1.5V3a2 2 0 114 0v.1a1.7 1.7 0 001 1.5 1.7 1.7 0 001.9-.3l.1-.1a2 2 0 112.8 2.8l-.1.1a1.7 1.7 0 00-.3 1.9V10a1.7 1.7 0 001.5 1H21a2 2 0 110 4h-.1a1.7 1.7 0 00-1.5 1z" />
    </>
  ),
  help: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M9.2 9a2.9 2.9 0 015.6 1c0 1.9-2.8 2.3-2.8 4" />
      <circle cx="12" cy="17.4" r="1" fill="currentColor" stroke="none" />
    </>
  ),
  sun: (
    <>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />
    </>
  ),
  moon: <path d="M21 12.8A9 9 0 1111.2 3 7 7 0 0021 12.8z" />,
  monitor: (
    <>
      <rect x="3" y="4" width="18" height="12" rx="2" />
      <path d="M9 20h6M12 16v4" />
    </>
  ),
  file: (
    <>
      <path d="M14 3H7a2 2 0 00-2 2v14a2 2 0 002 2h10a2 2 0 002-2V8z" />
      <path d="M14 3v5h5" />
    </>
  ),
  folder: <path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z" />,
  "folder-open": <path d="M3 17V7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v1M3 17l2-6h17l-3 8H5a2 2 0 01-2-2z" />,
  "file-code": <><path d="M14 3H7a2 2 0 00-2 2v14a2 2 0 002 2h10a2 2 0 002-2V8zM14 3v5h5" /><path d="M10 12l-2 2 2 2M14 12l2 2-2 2" /></>,
  link: <><path d="M10 13a5 5 0 007 .1l3-3a5 5 0 00-7-7l-2 2M14 11a5 5 0 00-7-.1l-3 3a5 5 0 007 7l2-2" /></>,
  archive: (
    <>
      <rect x="3" y="4" width="18" height="5" rx="1.2" />
      <path d="M5 9v9a2 2 0 002 2h10a2 2 0 002-2V9M10 13h4" />
    </>
  ),
  branch: (
    <>
      <circle cx="6" cy="6" r="2.2" />
      <circle cx="6" cy="18" r="2.2" />
      <circle cx="18" cy="6" r="2.2" />
      <path d="M6 8.2v7.6M18 8.2v1.6a4 4 0 01-4 4h-3" />
    </>
  ),
  image: (
    <>
      <rect x="3" y="5" width="18" height="14" rx="2" />
      <circle cx="8.5" cy="10" r="1.4" />
      <path d="M21 15l-5-5-4 4-2-2-4 4" />
    </>
  ),
  wrap: <path d="M3 6h18M3 12h14a3 3 0 010 6h-4M7 18l-3-3M7 12l-3 3" />,
  hash: <path d="M4 9h16M4 15h16M10 3L8 21M16 3l-2 18" />,
  pilcrow: <path d="M13 4v16M9 4h8a4 4 0 010 8H9" />,
  "font-plus": <path d="M4 19L10 6l6 13M6.5 14.5h7M19 4v6M16 7h6" />,
  "font-minus": <path d="M4 19L10 6l6 13M6.5 14.5h7M16 7h6" />,
  save: (
    <>
      <path d="M19 21H5a2 2 0 01-2-2V5a2 2 0 012-2h11l5 5v11a2 2 0 01-2 2z" />
      <path d="M17 21v-8H7v8M7 3v5h8" />
    </>
  ),
  refresh: <path d="M21 12a9 9 0 11-3-6.7M21 3v6h-6" />,
  external: (
    <>
      <path d="M18 13v6a2 2 0 01-2 2H5a2 2 0 01-2-2V8a2 2 0 012-2h6" />
      <path d="M15 3h6v6M10 14L21 3" />
    </>
  ),
  clipboard: (
    <>
      <rect x="8" y="2" width="8" height="4" rx="1" />
      <path d="M16 4h2a2 2 0 012 2v14a2 2 0 01-2 2H6a2 2 0 01-2-2V6a2 2 0 012-2h2" />
    </>
  ),
  lock: (
    <>
      <rect x="4" y="11" width="16" height="10" rx="2" />
      <path d="M8 11V7a4 4 0 018 0v4" />
    </>
  ),
  unlock: (
    <>
      <rect x="4" y="11" width="16" height="10" rx="2" />
      <path d="M8 11V7a4 4 0 017.8-1.3" />
    </>
  ),
  check: <path d="M20 6L9 17l-5-5" />,
  columns: (
    <>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="M9 4v16M15 4v16" />
    </>
  ),
  tree: (
    <>
      <rect x="3" y="4" width="6" height="5" rx="1" />
      <rect x="15" y="4" width="6" height="5" rx="1" />
      <rect x="3" y="15" width="6" height="5" rx="1" />
      <path d="M6 9v3h12V9M18 12v3H6" />
    </>
  ),
  sliders: (
    <>
      <path d="M4 6h6M14 6h6M4 12h12M20 12h0M4 18h3M11 18h9" />
      <circle cx="12" cy="6" r="2" />
      <circle cx="18" cy="12" r="2" />
      <circle cx="9" cy="18" r="2" />
    </>
  ),
  diff: (
    <>
      <path d="M3 6h7M3 12h7M3 18h7" />
      <path d="M18 4v6M15 7h6M18 14v6" />
    </>
  ),
};

type IconProps = {
  name: IconName;
  size?: number;
} & Omit<SVGProps<SVGSVGElement>, "name" | "width" | "height">;

export function Icon({ name, size = 16, ...rest }: IconProps) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      {...rest}
    >
      {paths[name]}
    </svg>
  );
}
