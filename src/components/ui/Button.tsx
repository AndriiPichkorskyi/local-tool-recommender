/**
 * File overview: Defines the shared styled button component with variant and loading states.
 */

import type { ButtonHTMLAttributes, ReactNode } from "react";
import Spinner from "./Spinner";

type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
type ButtonSize = "small" | "medium";

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  children: ReactNode;
  fullWidth?: boolean;
  isLoading?: boolean;
  size?: ButtonSize;
  variant?: ButtonVariant;
};

/**
 * Reusable command button with MVP variants for palette actions and state controls.
 */
export default function Button({
  children,
  className = "",
  disabled,
  fullWidth = false,
  isLoading = false,
  size = "medium",
  type = "button",
  variant = "secondary",
  ...props
}: ButtonProps) {
  const classes = [
    "button",
    `button--${variant}`,
    `button--${size}`,
    fullWidth ? "button--full" : "",
    className,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <button className={classes} disabled={disabled || isLoading} type={type} {...props}>
      {isLoading ? <Spinner label="Working" size="small" /> : null}
      <span>{children}</span>
    </button>
  );
}
