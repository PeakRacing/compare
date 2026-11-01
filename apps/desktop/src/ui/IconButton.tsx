import type { ButtonHTMLAttributes, ReactNode } from "react";
import { Icon, type IconName } from "./Icon";

type IconButtonProps = {
  icon: IconName;
  label: string;
  active?: boolean;
  size?: "sm" | "md";
  children?: ReactNode;
} & Omit<ButtonHTMLAttributes<HTMLButtonElement>, "children">;

export function IconButton({
  icon,
  label,
  active = false,
  size = "md",
  className = "",
  title,
  ...rest
}: IconButtonProps) {
  return (
    <button
      type="button"
      className={`icon-button icon-button-${size}${active ? " active" : ""}${className ? ` ${className}` : ""}`}
      title={title ?? label}
      aria-label={label}
      aria-pressed={active || undefined}
      {...rest}
    >
      <Icon name={icon} size={size === "sm" ? 14 : 16} />
    </button>
  );
}
