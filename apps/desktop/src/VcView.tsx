import { useMemo, useState } from "react";

export type VcEntry = {
  path: string;
  old_path: string | null;
  state: string;
};

export type VcStatus = {
  vcs: string;
  root: string;
  branch: string | null;
  entries: VcEntry[];
  elapsed_ms: number;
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
  const [selected, setSelected] = useState<string | null>(null);
  const [showModified, setShowModified] = useState(true);
  const [showNew, setShowNew] = useState(true);
  const [showConflicts, setShowConflicts] = useState(true);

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
          modified
        </label>
        <label className="folder-option">
          <input
            type="checkbox"
            checked={showNew}
            onChange={(event) => setShowNew(event.target.checked)}
          />
          new
        </label>
        <label className="folder-option">
          <input
            type="checkbox"
            checked={showConflicts}
            onChange={(event) => setShowConflicts(event.target.checked)}
          />
          conflicts
        </label>
        <span className="vc-count">
          {entries.length} of {status.entries.length} entries · {status.elapsed_ms} ms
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
                Compare
              </button>
              {entry.state === "conflict" ? (
                <button disabled={busy} onClick={() => onAction("add", entry)}>
                  Resolve
                </button>
              ) : entry.state === "new" || entry.state === "unversioned" ? (
                <button disabled={busy} onClick={() => onAction("add", entry)}>
                  Add
                </button>
              ) : entry.state === "missing" ? (
                <button disabled={busy} onClick={() => onAction("remove", entry)}>
                  Remove
                </button>
              ) : (
                <>
                  <button disabled={busy} onClick={() => onAction("discard", entry)}>
                    Discard
                  </button>
                  <button disabled={busy} onClick={() => onAction("remove", entry)}>
                    Remove
                  </button>
                </>
              )}
            </span>
          </div>
        ))}
        {entries.length === 0 && (
          <div className="vc-empty">No changes match the current filters.</div>
        )}
      </div>

      <div className="vc-commit">
        <textarea
          value={message}
          placeholder="Commit message"
          onChange={(event) => onMessage(event.target.value)}
        />
        <div className="vc-commit-actions">
          <span className="vc-selected">{selectedEntry?.path ?? "no file selected"}</span>
          <button disabled={busy} onClick={onRefresh}>
            Refresh
          </button>
          <button
            className="primary"
            disabled={busy || message.trim().length === 0}
            onClick={onCommit}
          >
            Commit
          </button>
        </div>
      </div>
    </div>
  );
}
