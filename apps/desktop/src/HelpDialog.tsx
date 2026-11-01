import { useEffect } from "react";
import { useI18n } from "./i18n";
import { shortcutGroups } from "./shortcuts";

const isMac =
  typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);

export function HelpDialog({ onClose }: { onClose(): void }) {
  const { t } = useI18n();

  useEffect(() => {
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [onClose]);

  const groups = shortcutGroups(isMac);

  return (
    <div
      className="modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="help-dialog" role="dialog" aria-modal="true">
        <header className="prefs-head">
          <strong>{t("Help and about")}</strong>
          <button onClick={onClose}>{t("Close")}</button>
        </header>
        <div className="help-body">
          <section>
            <h4>{t("About")}</h4>
            <p className="help-about">
              <strong>CodeComparison</strong> {__APP_VERSION__}
            </p>
            <p className="prefs-hint">
              {t(
                "A fast, cross-platform file and folder comparison tool with three-way merge, built with Rust, Tauri and CodeMirror 6.",
              )}
            </p>
            <p className="prefs-hint">
              {t(
                "Licensed under MIT OR Apache-2.0. Meld 3.99 was used only as a behavioural reference.",
              )}
            </p>
          </section>
          {groups.map((group) => (
            <section key={group.title}>
              <h4>{t(group.title)}</h4>
              <dl className="help-keys">
                {group.items.map((item) => (
                  <div className="help-key-row" key={item.keys + item.description}>
                    <dt>
                      <kbd>{item.keys}</kbd>
                    </dt>
                    <dd>{t(item.description)}</dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
        </div>
      </div>
    </div>
  );
}
