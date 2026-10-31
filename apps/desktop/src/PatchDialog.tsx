interface PatchDialogProps {
  text: string;
  reverse: boolean;
  busy: boolean;
  onReverse(reverse: boolean): void;
  onCopy(): void;
  onSave(): void;
  onClose(): void;
}

export function PatchDialog({
  text,
  reverse,
  busy,
  onReverse,
  onCopy,
  onSave,
  onClose,
}: PatchDialogProps) {
  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="patch-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Format as patch"
        onClick={(event) => event.stopPropagation()}
      >
        <header className="patch-head">
          <h2>Unified diff</h2>
          <label className="patch-reverse" title="Swap the two panes in the patch">
            <input
              type="checkbox"
              checked={reverse}
              disabled={busy}
              onChange={(event) => onReverse(event.target.checked)}
            />
            Reverse
          </label>
          <button className="patch-close" onClick={onClose} aria-label="Close">
            ✕
          </button>
        </header>
        <pre className="patch-body">{busy ? "Generating…" : text}</pre>
        <footer className="patch-actions">
          <button onClick={onCopy} disabled={busy || !text}>
            Copy
          </button>
          <button onClick={onSave} disabled={busy || !text}>
            Save as…
          </button>
          <button onClick={onClose}>Close</button>
        </footer>
      </div>
    </div>
  );
}
