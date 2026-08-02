import Button from "../../components/ui/Button";

type PermissionDialogProps = {
  onCancel: () => void;
  onOpenSettings: () => void;
  permissionName?: string;
  reason?: string;
};

/**
 * Mock permission-required state for the optional explicit screen analysis flow.
 */
export default function PermissionDialog({
  onCancel,
  onOpenSettings,
  permissionName = "Screen Recording",
  reason = "Screen text can improve the task context after explicit approval.",
}: PermissionDialogProps) {
  return (
    <section
      aria-labelledby="permission-dialog-title"
      className="permission-dialog"
      role="dialog"
    >
      <div className="permission-dialog__icon" aria-hidden="true">
        lock
      </div>
      <div className="permission-dialog__content">
        <span className="permission-dialog__eyebrow">Permission required</span>
        <h2 id="permission-dialog-title">{permissionName}</h2>
        <p>{reason}</p>
      </div>
      <div className="permission-dialog__actions">
        <Button onClick={onCancel} variant="ghost">
          Cancel
        </Button>
        <Button onClick={onOpenSettings} variant="primary">
          Open settings
        </Button>
      </div>
    </section>
  );
}
