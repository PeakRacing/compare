export type ShortcutItem = {
  keys: string;
  description: string;
};

export type ShortcutGroup = {
  title: string;
  items: ShortcutItem[];
};

export function shortcutGroups(isMac: boolean): ShortcutGroup[] {
  const mod = isMac ? "⌘" : "Ctrl";
  const alt = isMac ? "⌥" : "Alt";
  return [
    {
      title: "General",
      items: [
        { keys: "F1", description: "Show this help" },
        { keys: `${mod}+S`, description: "Save every modified pane" },
        { keys: `${mod}+F`, description: "Find and replace in the active pane" },
        { keys: `${mod}+Shift+F`, description: "Find in every pane" },
        { keys: "F3 / Shift+F3", description: "Next / previous match" },
        { keys: `${mod}+I`, description: "Go to line in the active pane" },
        { keys: "Esc", description: "Close the find bar or dialog" },
      ],
    },
    {
      title: "Comparison",
      items: [
        {
          keys: `${alt}+↑ / ${mod}+E`,
          description: "Previous change",
        },
        {
          keys: `${alt}+↓ / ${mod}+D`,
          description: "Next change",
        },
        { keys: `${mod}+Shift+M`, description: "Auto-merge (three-way)" },
        { keys: `${alt}+\\`, description: "Swap the two file panes" },
        {
          keys: `${alt}+←`,
          description: "Copy the right file over the left one",
        },
        {
          keys: `${alt}+→`,
          description: "Copy the left file over the right one",
        },
        { keys: `${alt}+Delete`, description: "Move the active file to the trash" },
      ],
    },
  ];
}
