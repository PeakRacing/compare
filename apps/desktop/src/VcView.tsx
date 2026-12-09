import { useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "./i18n";
import { Icon } from "./ui/Icon";
import { IconButton } from "./ui/IconButton";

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
  onAction: (action: VcAction, entry: VcEntry) => void;
  onCompare: (entry: VcEntry) => void;
  onCommit: () => void;
};

export type VcAction = "add" | "resolve" | "unstage" | "discard" | "remove";

const STATE_LABEL: Record<string, string> = {
  modified: "M",
  "needs-update": "↓",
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
      // An update can write conflict markers before returning a failure status.
      if (output.success || command === "update") onRefresh();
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
        <span className="folder-filter-label">{t("Show")}</span>
        {(
          [
            ["modified", showModified, setShowModified],
            ["new", showNew, setShowNew],
            ["conflicts", showConflicts, setShowConflicts],
          ] as const
        ).map(([label, value, setter]) => (
          <button
            key={label}
            type="button"
            className={`state-toggle${value ? " active" : ""}`}
            onClick={() => setter(!value)}
          >
            {t(label)}
          </button>
        ))}
        <span className="actionbar-spacer" />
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
            <span className={`vc-state state-${entry.state}`} title={entry.state === "needs-update" ? t("Needs update") : undefined}>
              {STATE_LABEL[entry.state] ?? "?"}
            </span>
            <span className="vc-path" title={entry.path}>
              {entry.path}
              {entry.old_path ? ` ← ${entry.old_path}` : ""}
            </span>
            <span className="vc-actions">
              <IconButton
                icon="diff"
                label={t("Compare")}
                title={t("Compare")}
                disabled={busy || entry.path === "." || entry.state === "error"}
                onClick={() => onCompare(entry)}
              />
              {entry.path === "." || entry.state === "error" || entry.state === "needs-update" ||
                (entry.state === "conflict" && status.vcs === "cvs") ? null : entry.state === "conflict" ? (
                <IconButton
                  icon="check"
                  label={t("Resolve")}
                  title={t("Resolve")}
                  disabled={busy || !status.capabilities.add}
                  onClick={() => onAction(status.vcs === "svn" ? "resolve" : "add", entry)}
                />
              ) : entry.state === "new" || entry.state === "unversioned" ? (
                <IconButton
                  icon="plus"
                  label={t("Add")}
                  title={t("Add")}
                  disabled={busy || !status.capabilities.add}
                  onClick={() => onAction("add", entry)}
                />
              ) : entry.state === "missing" ? (
                <IconButton
                  icon="trash"
                  label={t("Remove")}
                  title={t("Remove")}
                  disabled={busy || !status.capabilities.remove}
                  onClick={() => onAction("remove", entry)}
                />
              ) : (
                <>
                  {status.capabilities.unstage && entry.staged && (
                    <IconButton
                      icon="arrow-left"
                      label={t("Unstage")}
                      title={t("Unstage")}
                      disabled={busy}
                      onClick={() => onAction("unstage", entry)}
                    />
                  )}
                  <IconButton
                    icon="refresh"
                    label={t("Discard")}
                    title={t("Discard")}
                    disabled={busy || !status.capabilities.discard}
                    onClick={() => onAction("discard", entry)}
                  />
                  <IconButton
                    icon="trash"
                    label={t("Remove")}
                    title={t("Remove")}
                    disabled={busy || !status.capabilities.remove}
                    onClick={() => onAction("remove", entry)}
                  />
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
          rows={2}
          onChange={(event) => onMessage(event.target.value)}
        />
        <div className="vc-commit-actions">
          <span className="vc-selected">
            <Icon name={selectedEntry ? "file" : "file"} size={14} />
            {selectedEntry?.path ?? t("no file selected")}
          </span>
          <IconButton
            icon="refresh"
            label={t("Update…")}
            title={t("Update…")}
            disabled={busy || running || !status.capabilities.update}
            onClick={() => void runCommand("update")}
          />
          {status.capabilities.push && (
            <IconButton
              icon="arrow-right"
              label={t("Push…")}
              title={t("Push…")}
              disabled={busy || running}
              onClick={() => void runCommand("push")}
            />
          )}
          <button
            className="btn-primary"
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
