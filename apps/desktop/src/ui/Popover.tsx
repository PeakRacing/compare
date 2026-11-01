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

export type PopoverProps = {
  label?: string;
  icon?: IconName;
  title?: string;
  className?: string;
  panelClassName?: string;
  align?: "left" | "right";
  width?: number;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  active?: boolean;
  children: ReactNode;
};

export function Popover({
  label,
  icon,
  title,
  className = "",
  panelClassName = "",
  align = "left",
  width = 380,
  open,
  onOpenChange,
  active = false,
  children,
}: PopoverProps) {
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ top: 0, left: 0 });
  const panelId = useId();

  const close = useCallback(
    (returnFocus = true) => {
      onOpenChange(false);
      if (returnFocus) triggerRef.current?.focus();
    },
    [onOpenChange],
  );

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
    const focusable = panelRef.current?.querySelector<HTMLElement>(
      "input, select, textarea, button:not([disabled])",
    );
    focusable?.focus();
    if (focusable instanceof HTMLInputElement) focusable.select();
  }, [open, place]);

  useEffect(() => {
    if (!open) return;
    const onPointer = (event: MouseEvent) => {
      const target = event.target as Node;
      if (panelRef.current?.contains(target)) return;
      if (triggerRef.current?.contains(target)) return;
      close(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        close();
      }
    };
    const onResize = () => close(false);
    document.addEventListener("mousedown", onPointer);
    document.addEventListener("keydown", onKey);
    window.addEventListener("resize", onResize);
    return () => {
      document.removeEventListener("mousedown", onPointer);
      document.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", onResize);
    };
  }, [open, close]);

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        className={`menu-trigger${active || open ? " active" : ""}${className ? ` ${className}` : ""}`}
        title={title ?? label}
        aria-label={label ?? title}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? panelId : undefined}
        onClick={() => onOpenChange(!open)}
      >
        {icon ? <Icon name={icon} size={15} /> : null}
        {label ? <span className="menu-label">{label}</span> : null}
      </button>
      {open && (
        <div
          ref={panelRef}
          id={panelId}
          role="dialog"
          className={`popover-panel${panelClassName ? ` ${panelClassName}` : ""}`}
          style={{ top: position.top, left: position.left, width }}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              close();
            }
          }}
        >
          {children}
        </div>
      )}
    </>
  );
}
