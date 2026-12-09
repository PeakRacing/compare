import { useEffect, useRef, useState } from "react";
import type { ChangeKind, Chunk } from "./diff";
import { useI18n } from "./i18n";
import { IconButton } from "./ui/IconButton";

type Change = { kind: ChangeKind; merged_start: number } | Chunk;
const HEIGHT = 34;
const SYMBOLS: Record<ChangeKind, string> = { equal: "=", insert: "+", delete: "−", replace: "±", conflict: "!" };

export function ChangesNavigator({ changes, active, pending, onSelect, onClose }: {
  changes: Change[]; active: number; pending: boolean; onSelect(index: number): void; onClose(): void;
}) {
  const { t } = useI18n();
  const list = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  const [height, setHeight] = useState(500);
  useEffect(() => {
    const node = list.current;
    if (!node) return;
    const resize = new ResizeObserver(() => setHeight(node.clientHeight));
    resize.observe(node);
    return () => resize.disconnect();
  }, []);
  useEffect(() => {
    const node = list.current;
    if (!node || active < 0) return;
    if (active * HEIGHT < node.scrollTop || (active + 1) * HEIGHT > node.scrollTop + node.clientHeight) {
      node.scrollTop = Math.max(0, active * HEIGHT - node.clientHeight / 2);
    }
  }, [active]);
  const start = Math.max(0, Math.floor(top / HEIGHT) - 5);
  const end = Math.min(changes.length, Math.ceil((top + height) / HEIGHT) + 5);
  return (
    <aside className="changes-navigator" aria-label={t("Differences")}>
      <header><strong>{t("Differences")}</strong><span>{changes.length}</span>
        <IconButton icon="close" label={t("Close")} onClick={onClose} /></header>
      {pending && <p role="status">{t("Updating differences…")}</p>}
      {!pending && !changes.length && <p>{t("No differences")}</p>}
      <div className="change-items" ref={list} onScroll={(event) => setTop(event.currentTarget.scrollTop)}>
        <div style={{ height: changes.length * HEIGHT, position: "relative" }}>
          {changes.slice(start, end).map((chunk, offset) => {
            const index = start + offset;
            const line = "merged_start" in chunk ? chunk.merged_start : chunk.base_start;
            return <button type="button" key={index} className="change-item" disabled={pending}
              aria-current={index === active ? "true" : undefined}
              style={{ top: index * HEIGHT }} onClick={() => onSelect(index)}>
              <span className={"change-symbol change-" + chunk.kind}>{SYMBOLS[chunk.kind]}</span>
              <span>{t(chunk.kind)}</span><code>L{line + 1}</code>
            </button>;
          })}
        </div>
      </div>
    </aside>
  );
}
