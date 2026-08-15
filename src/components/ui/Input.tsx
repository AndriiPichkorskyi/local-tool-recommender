/**
 * File overview: Defines the shared styled text input component with status styling.
 */

import type { InputHTMLAttributes } from "react";

type InputStatus = "default" | "error";

type InputProps = InputHTMLAttributes<HTMLInputElement> & {
  helperText?: string;
  label?: string;
  status?: InputStatus;
};

/**
 * Reusable text input wrapper for the command query and future form fields.
 */
export default function Input({
  className = "",
  helperText,
  id,
  label,
  status = "default",
  ...props
}: InputProps) {
  const inputId = id ?? "text-input";
  const helperId = helperText ? `${inputId}-helper` : undefined;
  const classes = ["input", status === "error" ? "input--error" : "", className]
    .filter(Boolean)
    .join(" ");

  return (
    <label className="input-field" htmlFor={inputId}>
      {label ? <span className="input-field__label">{label}</span> : null}
      <input
        aria-describedby={helperId}
        aria-invalid={status === "error"}
        className={classes}
        id={inputId}
        {...props}
      />
      {helperText ? (
        <span className="input-field__helper" id={helperId}>
          {helperText}
        </span>
      ) : null}
    </label>
  );
}
