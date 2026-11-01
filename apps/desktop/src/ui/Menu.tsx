import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Icon, type IconName } from "./Icon";

export type MenuEntry =
  | {
      id: string;
      label: string;
      icon?: IconName;
      shortcut?: string;
      disabled?: boolean;
      checked?: boolean;
      danger?: boolean;
      separatorBefore?: boolean;
    }
  | "separator";

export type MenuProps = {
  label?: string;
  icon?: IconName;
  title?: string;
  className?: string;
  align?: "left" | "right";
  width?: number;
  items: MenuEntry[];
  onSelect: (id: string) => void;
  disabled?: boolean;
  active?: boolean;
  showChevron?: boolean;
  children?: ReactNode;
};

type Position = { top: number; left: number };

export function Menu({
  label,
  icon,
  title,
  className = "",
  align = "left",
  width = 220,
  items,
  onSelect,
  disabled = false,
  active = false,
  showChevron = false,
  children,
}: MenuProps) {
  const [open, setOpen] = useState(false);
  const [position, setPosition] = useState<Position>({ top: 0, left: 0 });
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const panelId = useId();

  const close = useCallback((returnFocus = true) => {
    setOpen(false);
    if (returnFocus) triggerRef.current?.focus();
  }, []);

  const place = useCallback(() => {
    const trigger = triggerRef.current;
    const panel = panelRef.current;
    if (!trigger) return;
    const rect = trigger.getBoundingClientRect();
    const height = panel?.offsetHeight ?? 0;
    let left = align === "right" ? rect.right - width : rect.left;
    left = Math.max(8, Math.min(left, window.innerWidth - width - 8));
    let top = rect.bottom + 4;
    if (height > 0 && top + height > window.innerHeight - 8) {
      top = Math.max(8, rect.top - height - 4);
    }
    setPosition({ top, left });
  }, [align, width]);

  useLayoutEffect(() => {
    if (!open) return;
    place();
    const first = itemRefs.current.findIndex(Boolean);
    if (first >= 0) itemRefs.current[first]?.focus();
  }, [open, place]);

  useEffect(() => {
    if (!open) return;
    const onPointer = (event: MouseEvent) => {
      const target = event.target as Node;
      if (panelRef.current?.contains(target)) return;
      if (triggerRef.current?.contains(target)) return;
      setOpen(false);
    };
    const onResize = () => close(false);
    document.addEventListener("mousedown", onPointer);
    window.addEventListener("resize", onResize);
    return () => {
      document.removeEventListener("mousedown", onPointer);
      window.removeEventListener("resize", onResize);
    };
  }, [open, close]);

  const moveFocus = (direction: 1 | -1) => {
    const buttons = itemRefs.current.filter(
      (element): element is HTMLButtonElement => Boolean(element && !element.disabled),
    );
    if (buttons.length === 0) return;
    const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const next = (current + direction + buttons.length) % buttons.length;
    buttons[next]?.focus();
  };

  const run = (entry: Extract<MenuEntry, { id: string }>) => {
    if (entry.disabled) return;
    onSelect(entry.id);
    close();
  };

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        className={`menu-trigger${active || open ? " active" : ""}${className ? ` ${className}` : ""}`}
        title={title ?? label}
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? panelId : undefined}
        disabled={disabled}
        onClick={() => setOpen((value) => !value)}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            setOpen(true);
          }
        }}
      >
        {icon ? <Icon name={icon} size={15} /> : null}
        {label ? <span className="menu-label">{label}</span> : null}
        {showChevron ? <Icon name="chevron-down" size={13} className="menu-chevron" /> : null}
        {children}
      </button>
      {open && (
        <div
          ref={panelRef}
          id={panelId}
          className="menu-panel"
          role="menu"
          style={{ top: position.top, left: position.left, width }}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              close();
            } else if (event.key === "ArrowDown") {
              event.preventDefault();
              moveFocus(1);
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              moveFocus(-1);
            } else if (event.key === "Home") {
              event.preventDefault();
              itemRefs.current.find((element) => element && !element.disabled)?.focus();
            } else if (event.key === "End") {
              event.preventDefault();
              [...itemRefs.current]
                .reverse()
                .find((element) => element && !element.disabled)
                ?.focus();
            }
          }}
        >
          {items.map((entry, index) => {
            if (entry === "separator" || entry === null) {
              return <div className="menu-separator" key={`sep-${index}`} role="separator" />;
            }
            return (
              <button
                key={entry.id}
                ref={(element) => {
                  itemRefs.current[index] = element;
                }}
                type="button"
                role="menuitem"
                className={`menu-item${entry.danger ? " danger" : ""}`}
                disabled={entry.disabled}
                onClick={() => run(entry)}
              >
                <span className="menu-item-icon">
                  {entry.checked ? <Icon name="check" size={14} /> : entry.icon ? <Icon name={entry.icon} size={15} /> : null}
                </span>
                <span className="menu-item-label">{entry.label}</span>
                {entry.shortcut ? <span className="menu-item-shortcut">{entry.shortcut}</span> : null}
              </button>
            );
          })}
        </div>
      )}
    </>
  );
}
