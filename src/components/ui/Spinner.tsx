/**
 * File overview: Defines the shared loading spinner component used across the UI.
 */

type SpinnerSize = "small" | "medium";

type SpinnerProps = {
  label?: string;
  size?: SpinnerSize;
};

/**
 * Small accessible loading indicator used by asynchronous UI states.
 */
export default function Spinner({ label = "Loading", size = "medium" }: SpinnerProps) {
  return <span aria-label={label} className={`spinner spinner--${size}`} role="status" />;
}
