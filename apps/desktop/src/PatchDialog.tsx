import { useI18n } from "./i18n";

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
  const { t } = useI18n();
  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="patch-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={t("Format as patch")}
        onClick={(event) => event.stopPropagation()}
      >
        <header className="patch-head">
          <h2>{t("Unified diff")}</h2>
          <label
            className="patch-reverse"
            title={t("Swap the two panes in the patch")}
          >
            <input
              type="checkbox"
              checked={reverse}
              disabled={busy}
              onChange={(event) => onReverse(event.target.checked)}
            />
            {t("Reverse")}
          </label>
          <button className="patch-close" onClick={onClose} aria-label={t("Close")}>
            ✕
          </button>
        </header>
        <pre className="patch-body">{busy ? t("Generating…") : text}</pre>
        <footer className="patch-actions">
          <button onClick={onCopy} disabled={busy || !text}>
            {t("Copy")}
          </button>
          <button onClick={onSave} disabled={busy || !text}>
            {t("Save as…")}
          </button>
          <button onClick={onClose}>{t("Close")}</button>
        </footer>
      </div>
    </div>
  );
}
