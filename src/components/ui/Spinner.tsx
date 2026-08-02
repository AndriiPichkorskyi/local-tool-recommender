type SpinnerSize = "small" | "medium";

type SpinnerProps = {
  label?: string;
  size?: SpinnerSize;
};

/**
 * Small accessible loading indicator used by async-looking mock UI states.
 */
export default function Spinner({ label = "Loading", size = "medium" }: SpinnerProps) {
  return (
    <span
      aria-label={label}
      className={`spinner spinner--${size}`}
      role="status"
    />
  );
}
