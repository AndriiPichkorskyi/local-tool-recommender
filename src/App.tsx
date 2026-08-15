/**
 * File overview: Composes the main frontend shell around the command palette experience.
 */

import { useEffect, useState } from "react";
import "./App.css";
import CommandPalette from "./features/command-palette/CommandPalette";
import { runIpcSmokeCheck, type IpcSmokeCheckResult } from "./services/ipcSmokeCheck";
import { formatTauriError } from "./services/tauri";

type IpcDevStatus =
  | { state: "checking" }
  | { state: "ok"; result: IpcSmokeCheckResult }
  | { state: "failed"; message: string };

/**
 * Root application shell for the compact Local Tool Recommender palette.
 */
function App() {
  const [ipcDevStatus, setIpcDevStatus] = useState<IpcDevStatus | null>(
    import.meta.env.DEV ? { state: "checking" } : null,
  );

  useEffect(() => {
    if (!import.meta.env.DEV) {
      return;
    }

    runIpcSmokeCheck()
      .then((result) => {
        if (result) {
          setIpcDevStatus({ state: "ok", result });
        }
      })
      .catch((error: unknown) => {
        console.error("[ipc smoke check] failed", error);
        setIpcDevStatus({
          state: "failed",
          message: formatTauriError(error),
        });
      });
  }, []);

  return (
    <main className="app-shell">
      <CommandPalette />
      {ipcDevStatus ? <IpcDevStatusBadge status={ipcDevStatus} /> : null}
    </main>
  );
}

/**
 * Development-only IPC status badge used to verify command/invoke wiring.
 */
function IpcDevStatusBadge({ status }: { status: IpcDevStatus }) {
  if (status.state === "checking") {
    return <p className="ipc-dev-status">IPC checking...</p>;
  }

  if (status.state === "failed") {
    return <p className="ipc-dev-status ipc-dev-status--failed">IPC failed: {status.message}</p>;
  }

  return (
    <p className="ipc-dev-status ipc-dev-status--ok">
      IPC OK: {status.result.osInfo.platform}/{status.result.osInfo.architecture},{" "}
      {status.result.persistedDetectedApplicationsCount} detected,{" "}
      {status.result.diagnosticDetectedApplicationsCount} diagnostics
    </p>
  );
}

export default App;
