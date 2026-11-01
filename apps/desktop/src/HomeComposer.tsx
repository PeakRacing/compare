import { useI18n } from "./i18n";
import { Icon, type IconName } from "./ui/Icon";

export type SlotKind = "file" | "folder" | "image" | "archive" | "comparison" | "missing";

export type SlotValue = {
  path: string;
  name: string;
  kind: SlotKind;
};

export type PickMode = "file" | "folder";

type Props = {
  slots: (SlotValue | null)[];
  dragSlot: number | null;
  error: string | null;
  busy: boolean;
  onPick(index: number, mode: PickMode): void;
  onRemove(index: number): void;
  onClear(): void;
  onOpen(): void;
};

const slotLabels = ["Left", "Middle", "Right"] as const;
const slotHints = ["Required", "Optional", "Three-way merge"] as const;

export function slotFamily(kind: SlotKind): "file" | "tree" | "image" | "comparison" {
  if (kind === "folder" || kind === "archive") return "tree";
  if (kind === "comparison") return "comparison";
  if (kind === "image") return "image";
  return "file";
}

export function kindIcon(kind: SlotKind): IconName {
  if (kind === "folder") return "folder";
  if (kind === "image") return "image";
  if (kind === "archive") return "archive";
  if (kind === "comparison") return "diff";
  return "file";
}

export function HomeComposer({
  slots,
  dragSlot,
  error,
  busy,
  onPick,
  onRemove,
  onClear,
  onOpen,
}: Props) {
  const { t } = useI18n();
  const first = slots.find((slot): slot is SlotValue => slot !== null);
  const family = first ? slotFamily(first.kind) : null;
  const filled = slots.filter((slot): slot is SlotValue => slot !== null);
  const count = filled.length;
  const imageLocked = family === "image";

  function kindLabel(kind: SlotKind) {
    if (kind === "folder") return t("Folder");
    if (kind === "image") return t("Image");
    if (kind === "archive") return t("Archive");
    if (kind === "comparison") return t("Comparison file");
    return t("File");
  }

  function lockLabel() {
    if (family === "tree") return t("Folder or archive");
    if (family === "image") return t("Image");
    if (family === "comparison") return t("Comparison file");
    return t("File");
  }

  function openLabel() {
    if (imageLocked) return t("Compare images");
    if (count === 3) return t("Merge three panes");
    return t("Compare");
  }

  function openDisabledReason() {
    if (count < 2) return t("Select {count} more item", { count: 2 - count });
    if (count > 3) return t("At most three items");
    if (imageLocked && count !== 2) return t("Image comparisons need exactly two images");
    return null;
  }

  const disabledReason = openDisabledReason();

  return (
    <section className="home" aria-label={t("Compare anything.")}>
      <header className="home-head">
        <span className="home-mark">
          <Icon name="diff" size={26} />
        </span>
        <div>
          <h1>{busy ? t("Comparing…") : t("Compare anything.")}</h1>
          <p>
            {t(
              "Drop files or folders into a slot. Types are detected automatically and the other slots accept the same kind.",
            )}
          </p>
        </div>
      </header>

      <div className="home-slots">
        {slots.map((slot, index) => {
          const slotDisabled = imageLocked && index === 2;
          const classes = [
            "home-slot",
            slot ? "filled" : "",
            dragSlot === index ? "drag" : "",
            slotDisabled ? "disabled" : "",
          ]
            .filter(Boolean)
            .join(" ");
          return (
            <div
              className={classes}
              data-home-slot={index}
              key={index}
              onClick={(event) => {
                if ((event.target as HTMLElement).closest("button")) return;
                if (!slot && !slotDisabled) {
                  onPick(index, family === "tree" ? "folder" : "file");
                }
              }}
            >
              <div className="slot-top">
                <span className="slot-index">
                  <span className="slot-number">{index + 1}</span>
                  {t(slotLabels[index])}
                </span>
                <span className="slot-hint">{t(slotHints[index])}</span>
              </div>

              {slot ? (
                <div className="slot-body">
                  <span className={`slot-icon kind-${slot.kind}`}>
                    <Icon name={kindIcon(slot.kind)} size={22} />
                  </span>
                  <strong className="slot-name" title={slot.path}>
                    {slot.name}
                  </strong>
                  <span className="slot-kind-badge">{kindLabel(slot.kind)}</span>
                  <span className="slot-path" title={slot.path}>
                    {slot.path}
                  </span>
                  <div className="slot-actions">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => onPick(index, family === "tree" ? "folder" : "file")}
                    >
                      {t("Replace")}
                    </button>
                    <button
                      type="button"
                      className="slot-remove"
                      aria-label={t("Remove")}
                      title={t("Remove")}
                      onClick={() => onRemove(index)}
                    >
                      <Icon name="close" size={13} />
                    </button>
                  </div>
                </div>
              ) : slotDisabled ? (
                <div className="slot-body slot-disabled">
                  <span className="slot-empty-icon">
                    <Icon name="image" size={22} />
                  </span>
                  <span className="slot-title">{t("Image comparisons use two slots")}</span>
                  <span className="slot-sub">{t("Images compare exactly two at a time.")}</span>
                </div>
              ) : (
                <div className="slot-body">
                  <span className="slot-empty-icon">
                    <Icon name="plus" size={22} />
                  </span>
                  <span className="slot-title">
                    {family === "tree"
                      ? t("Drop a folder or archive here")
                      : family === "image"
                        ? t("Drop an image here")
                        : family === "file"
                          ? t("Drop a file here")
                          : t("Drop a file or folder here")}
                  </span>
                  <span className="slot-sub">{t("or choose with the buttons below")}</span>
                  <div className="slot-buttons">
                    {(!family || family === "file" || family === "image") && (
                      <button
                        type="button"
                        className="btn-primary"
                        disabled={busy}
                        onClick={() => onPick(index, "file")}
                      >
                        <Icon name={family === "image" ? "image" : "file"} size={14} />
                        {family === "image"
                          ? t("Choose image…")
                          : family === "file"
                            ? t("Choose file…")
                            : t("File…")}
                      </button>
                    )}
                    {(!family || family === "tree") && (
                      <button
                        type="button"
                        className={family === "tree" ? "btn-primary" : "text-button"}
                        disabled={busy}
                        onClick={() => onPick(index, "folder")}
                      >
                        <Icon name="folder" size={14} />
                        {family === "tree" ? t("Choose folder…") : t("Folder…")}
                      </button>
                    )}
                  </div>
                </div>
              )}
            </div>
          );
        })}
      </div>

      <div className="home-typebar">
        {family ? (
          <span className="home-lock">
            <Icon name="check" size={13} />
            {t("Type locked: {kind} — the other slots accept the same kind", {
              kind: lockLabel(),
            })}
          </span>
        ) : (
          <span className="home-lock home-lock-empty">
            {t("Pick or drop the first item; its type locks the remaining slots.")}
          </span>
        )}
        {error && <span className="home-error">{error}</span>}
      </div>

      <div className="home-actions">
        <button
          type="button"
          className="btn-primary home-open"
          disabled={busy || disabledReason !== null}
          onClick={onOpen}
        >
          {busy ? t("Comparing…") : openLabel()}
        </button>
        <span className="home-count">
          {count >= 2
            ? imageLocked
              ? t("Will compare two images")
              : count === 3
                ? t("Will open a three-way merge")
                : t("Will compare two items side by side")
            : (disabledReason ?? t("{count} of 3 selected", { count }))}
        </span>
        <span className="home-spacer" />
        <button
          type="button"
          className="text-button"
          disabled={count === 0 || busy}
          onClick={onClear}
        >
          {t("Clear")}
        </button>
      </div>
    </section>
  );
}
