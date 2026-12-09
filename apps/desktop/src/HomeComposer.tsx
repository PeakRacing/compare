import { useI18n } from "./i18n";
import { Icon, type IconName } from "./ui/Icon";
import { slotFamily } from "./homeInputs";

export type SlotKind = "file" | "folder" | "image" | "archive" | "comparison" | "missing";
export type SlotValue = { path: string; name: string; kind: SlotKind; sourceDocId?: number };
export type PickMode = "file" | "folder";
export type StartMode = "auto" | "text" | "merge" | "tree" | "image" | "hex";

export function kindIcon(kind: SlotKind): IconName {
  if (kind === "folder") return "folder";
  if (kind === "image") return "image";
  if (kind === "archive") return "archive";
  if (kind === "comparison") return "diff";
  return "file";
}

const MODES: { mode: StartMode; icon: IconName; title: string }[] = [
  { mode: "auto", icon: "diff", title: "Auto" },
  { mode: "text", icon: "file", title: "Text" },
  { mode: "tree", icon: "folder", title: "Folders & archives" },
  { mode: "image", icon: "image", title: "Images" },
  { mode: "hex", icon: "hash", title: "Hex" },
];

interface Props {
  slots: (SlotValue | null)[];
  mode: StartMode;
  dragSlot: number | null;
  dragging: boolean;
  error: string | null;
  busy: boolean;
  recent: { key: string; label: string; icon: IconName; open(): void }[];
  onMode(mode: StartMode): void;
  onPick(index: number, mode: PickMode): void;
  onRemove(index: number): void;
  onClear(): void;
  onRepository(): void;
  onOpen(): void;
}

export function HomeComposer(props: Props) {
  const { t } = useI18n();
  const { slots, mode, dragSlot, dragging, error, busy, recent } = props;
  const input = slots.filter((slot): slot is SlotValue => slot !== null);
  const family = input[0] ? slotFamily(input[0].kind, mode) : null;
  const pairOnly = mode === "hex" || mode === "image" || family === "image";
  const required = mode === "merge" || input.length === 3 ? 3 : 2;
  const ready = input.length >= required && (!pairOnly || input.length === 2);
  const roles = mode === "merge" || (input.length === 3 && family === "file")
    ? ["Local", "Result", "Remote"] : ["Left", "Middle", "Right"];

  return (
    <section className="start-surface" aria-label={t("Start a comparison")}>
      <header className="start-header">
        <div className="start-emblem" aria-hidden="true"><Icon name="diff" size={30} /></div>
        <div><span className="start-kicker">CodeComparison</span>
          <h1>{t("Start a comparison")}</h1>
          <p>{t("Drop two or three items to start a comparison.")}</p></div>
      </header>
      <div className="start-modes" aria-label={t("Comparison mode")}>
        {MODES.map((item) => <button type="button" key={item.mode} aria-pressed={mode === item.mode}
          disabled={busy} onClick={() => props.onMode(item.mode)}>
          <Icon name={item.icon} size={16} />{t(item.title)}
        </button>)}
        <button type="button" disabled={busy} onClick={props.onRepository}><Icon name="branch" size={16} />{t("Version control")}</button>
      </div>
      <div className={"start-drop" + (dragging ? " drop-on" : "")}>
        <div className="start-drop-title">
          <strong>{t("Comparison inputs")}</strong>

        </div>
        <div className="start-inputs" style={{ gridTemplateColumns: "repeat(3, minmax(0, 1fr))" }}>
          {[0, 1, 2].map((index) => {
            const slot = slots[index];
            const retained = slots.find((item, i) => i !== index && item);
            const locked = retained && slotFamily(retained.kind, mode);
            return <div key={index} data-home-slot={index} className={"start-slot" + (dragSlot === index ? " slot-over" : "")}>
              <div className="start-slot-role"><span>{index + 1}</span>{t(roles[index])}</div>
              {slot ? <>
                <strong className="start-slot-name" title={slot.path}><Icon name={kindIcon(slot.kind)} size={16} />{slot.name}</strong>
                <div className="start-path" title={slot.path}>{slot.path}</div>
              </> : <span className="start-slot-empty">{t("Drop an item here")}</span>}
              <div className="start-pickers">
                <button type="button" disabled={busy || locked === "folder"} onClick={() => props.onPick(index, "file")}>{t(slot && slot.kind !== "folder" ? "Replace" : "File…")}</button>
                {(mode === "auto" || mode === "tree" || family === "tree") && <button type="button" disabled={busy || Boolean(locked && locked !== "tree" && locked !== "folder")}
                  onClick={() => props.onPick(index, "folder")}>{t("Folder…")}</button>}
                {slot && <button className="start-remove" type="button" disabled={busy} aria-label={t("Remove")} onClick={() => props.onRemove(index)}>
                  <Icon name="close" size={13} />
                </button>}
              </div>
            </div>;
          })}
        </div>
        <footer className="start-actions">
          <button type="button" className="btn-primary start-compare" disabled={!ready || busy} onClick={props.onOpen}>
            <Icon name={mode === "hex" ? "hash" : "diff"} size={16} />
            {t(busy ? "Comparing…" : mode === "merge" ? "Merge three panes" : "Compare")}
          </button>
          <span role="status">{error ? <strong className="home-error">{error}</strong>
            : t("{count} of {total} inputs ready", { count: input.length, total: required })}</span>
          {input.length > 0 && <button className="workspace-tool" disabled={busy} onClick={props.onClear}>{t("Clear")}</button>}
        </footer>
      </div>
      {recent.length > 0 && <section className="start-recent" aria-label={t("Recent comparisons")}>
        <h2>{t("Recent comparisons")}</h2>
        {recent.slice(0, 6).map((item) => <button type="button" key={item.key} disabled={busy} title={item.label} onClick={item.open}>
          <Icon name={item.icon} size={15} /><span>{item.label}</span><Icon name="chevron-right" size={13} />
        </button>)}
      </section>}
    </section>
  );
}
