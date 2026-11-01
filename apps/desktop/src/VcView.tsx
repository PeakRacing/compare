import { useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "./i18n";

type CommandResult = {
  success: boolean;
  output: string;
};

export type VcEntry = {
  path: string;
  old_path: string | null;
  state: string;
  staged: boolean;
};

export type VcCapabilities = {
  add: boolean;
  unstage: boolean;
  discard: boolean;
  remove: boolean;
  commit: boolean;
  conflict: boolean;
  update: boolean;
  push: boolean;
};

export type VcStatus = {
  vcs: string;
  root: string;
  branch: string | null;
  entries: VcEntry[];
  elapsed_ms: number;
  capabilities: VcCapabilities;
};

type Props = {
  status: VcStatus;
  busy: boolean;
  message: string;
  onMessage: (message: string) => void;
  onRefresh: () => void;
  onAction: (action: "add" | "unstage" | "discard" | "remove", entry: VcEntry) => void;
  onCompare: (entry: VcEntry) => void;
  onCommit: () => void;
};

const STATE_LABEL: Record<string, string> = {
  modified: "M",
  new: "A",
  removed: "R",
  missing: "D",
  conflict: "!",
  unversioned: "?",
  ignored: "i",
  error: "E",
  same: " ",
};

export function VcView({
  status,
  busy,
  message,
  onMessage,
  onRefresh,
  onAction,
  onCompare,
  onCommit,
}: Props) {
  const { t } = useI18n();
  const [selected, setSelected] = useState<string | null>(null);
  const [showModified, setShowModified] = useState(true);
  const [showNew, setShowNew] = useState(true);
  const [showConflicts, setShowConflicts] = useState(true);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<
    { title: string; success: boolean; output: string } | null
  >(null);

  async function runCommand(command: "update" | "push") {
    if (running) return;
    setRunning(true);
    setResult(null);
    try {
      const output = await invoke<CommandResult>("vc_command", {
        root: status.root,
        command,
      });
      setResult({
        title: command === "update" ? t("Update") : t("Push"),
        success: output.success,
        output: output.output || t("(no output)"),
      });
      if (output.success) onRefresh();
    } catch (error) {
      setResult({
        title: command === "update" ? t("Update") : t("Push"),
        success: false,
        output: String(error),
      });
    } finally {
      setRunning(false);
    }
  }

  const entries = useMemo(
    () =>
      status.entries.filter((entry) => {
        if (entry.state === "ignored") return false;
        if (entry.state === "conflict") return showConflicts;
        if (entry.state === "new" || entry.state === "unversioned") return showNew;
        return showModified;
      }),
    [status.entries, showModified, showNew, showConflicts],
  );

  const selectedEntry = entries.find((entry) => entry.path === selected) ?? null;

  return (
    <div className="vc">
      <div className="vc-filters">
        <label className="folder-option">
          <input
            type="checkbox"
            checked={showModified}
            onChange={(event) => setShowModified(event.target.checked)}
          />
          {t("modified")}
        </label>
        <label className="folder-option">
          <input
            type="checkbox"
            checked={showNew}
            onChange={(event) => setShowNew(event.target.checked)}
          />
          {t("new")}
        </label>
        <label className="folder-option">
          <input
            type="checkbox"
            checked={showConflicts}
            onChange={(event) => setShowConflicts(event.target.checked)}
          />
          {t("conflicts")}
        </label>
        <span className="vc-count">
          {status.vcs} ·{" "}
          {t("{shown} of {total} entries", {
            shown: entries.length,
            total: status.entries.length,
          })}{" "}
          · {status.elapsed_ms} ms
        </span>
      </div>

      <div className="vc-list">
        {entries.map((entry) => (
          <div
            key={entry.path}
            className={`vc-row${entry.path === selected ? " selected" : ""}`}
            onDoubleClick={() => onCompare(entry)}
            onClick={() => setSelected(entry.path)}
          >
            <span className={`vc-state state-${entry.state}`}>
              {STATE_LABEL[entry.state] ?? "?"}
            </span>
            <span className="vc-path" title={entry.path}>
              {entry.path}
              {entry.old_path ? ` ← ${entry.old_path}` : ""}
            </span>
            <span className="vc-actions">
              <button disabled={busy} onClick={() => onCompare(entry)}>
                {t("Compare")}
              </button>
              {entry.state === "conflict" ? (
                <button
                  disabled={busy || !status.capabilities.add}
                  onClick={() => onAction("add", entry)}
                >
                  {t("Resolve")}
                </button>
              ) : entry.state === "new" || entry.state === "unversioned" ? (
                <button
                  disabled={busy || !status.capabilities.add}
                  onClick={() => onAction("add", entry)}
                >
                  {t("Add")}
                </button>
              ) : entry.state === "missing" ? (
                <button
                  disabled={busy || !status.capabilities.remove}
                  onClick={() => onAction("remove", entry)}
                >
                  {t("Remove")}
                </button>
              ) : (
                <>
                  {status.capabilities.unstage && entry.staged && (
                    <button
                      disabled={busy}
                      onClick={() => onAction("unstage", entry)}
                    >
                      {t("Unstage")}
                    </button>
                  )}
                  <button
                    disabled={busy || !status.capabilities.discard}
                    onClick={() => onAction("discard", entry)}
                  >
                    {t("Discard")}
                  </button>
                  <button
                    disabled={busy || !status.capabilities.remove}
                    onClick={() => onAction("remove", entry)}
                  >
                    {t("Remove")}
                  </button>
                </>
              )}
            </span>
          </div>
        ))}
        {entries.length === 0 && (
          <div className="vc-empty">{t("No changes match the current filters.")}</div>
        )}
      </div>

      <div className="vc-commit">
        <textarea
          value={message}
          placeholder={t("Commit message")}
          onChange={(event) => onMessage(event.target.value)}
        />
        <div className="vc-commit-actions">
          <span className="vc-selected">
            {selectedEntry?.path ?? t("no file selected")}
          </span>
          <button disabled={busy || running} onClick={onRefresh}>
            {t("Refresh")}
          </button>
          <button
            disabled={busy || running || !status.capabilities.update}
            onClick={() => void runCommand("update")}
          >
            {t("Update…")}
          </button>
          {status.capabilities.push && (
            <button
              disabled={busy || running}
              onClick={() => void runCommand("push")}
            >
              {t("Push…")}
            </button>
          )}
          <button
            className="primary"
            disabled={
              busy || !status.capabilities.commit || message.trim().length === 0
            }
            onClick={onCommit}
          >
            {t("Commit")}
          </button>
        </div>
      </div>
      {result && (
        <div className="modal-backdrop" onClick={() => setResult(null)}>
          <div
            className="prefs-dialog vc-command-dialog"
            role="dialog"
            aria-modal="true"
            onClick={(event) => event.stopPropagation()}
          >
            <header className="prefs-head">
              <strong>
                {result.title} {result.success ? t("succeeded") : t("failed")}
              </strong>
              <button onClick={() => setResult(null)}>{t("Close")}</button>
            </header>
            <div className="prefs-body">
              <pre className="vc-command-output">{result.output}</pre>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
