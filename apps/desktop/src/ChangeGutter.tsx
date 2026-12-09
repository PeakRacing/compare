import { useId, useLayoutEffect, useRef, useState } from "react";
import type { EditorView } from "@codemirror/view";
import { Icon } from "./ui/Icon";
import { useI18n } from "./i18n";
import { placeChangeButtons, visibleChangeIndices, type GutterChange, type LineRange } from "./changeLayout";

export type CopyDirection = "leftToRight" | "rightToLeft";
interface Props {
  sides: string;
  left: EditorView | null;
  right: EditorView | null;
  changes: readonly GutterChange[];
  leftLabel: string;
  rightLabel: string;
  directions: readonly CopyDirection[];
  disabled: boolean;
  leftReadonly: boolean;
  rightReadonly: boolean;
  active: number;
  geometryVersion: number;
  onCopy(index: number, direction: CopyDirection): void;
}
interface Band {
  index: number;
  kind: string;
  left: [number, number];
  right: [number, number];
}
interface Layout {
  changes: readonly GutterChange[] | null;
  leftView: EditorView | null;
  rightView: EditorView | null;
  leftScroll: number;
  rightScroll: number;
  width: number;
  height: number;
  top: number;
  bottom: number;
  bands: Band[];
  leftButtons: { index: number; y: number }[];
  rightButtons: { index: number; y: number }[];
}
const emptyLayout: Layout = { changes: null, leftView: null, rightView: null, leftScroll: 0, rightScroll: 0,
  width: 56, height: 0, top: 0, bottom: 0, bands: [], leftButtons: [], rightButtons: [] };

function rangeBounds(view: EditorView, range: LineRange, offset: number): [number, number] {
  const doc = view.state.doc;
  const top = range[0] >= doc.lines
    ? view.contentHeight - view.documentPadding.bottom
    : view.lineBlockAt(doc.line(range[0] + 1).from).top;
  const bottom = range[1] <= range[0] ? top
    : view.lineBlockAt(doc.line(Math.min(range[1], doc.lines)).from).bottom;
  return [offset + top, offset + Math.max(top, bottom)];
}

export function ChangeGutter(props: Props) {
  const { t } = useI18n();
  const host = useRef<HTMLDivElement>(null);
  const measureKey = useRef({});
  const [layout, setLayout] = useState<Layout>(emptyLayout);
  const clipId = "changes-" + useId().replace(/:/g, "");
  const { left, right, changes, geometryVersion } = props;

  useLayoutEffect(() => {
    const element = host.current;
    if (!left || !right || !element) { setLayout(emptyLayout); return; }
    let alive = true;
    let frame = 0;
    const read = (): Layout => {
      if (!alive || !element.isConnected) return emptyLayout;
      const started = document.documentElement.dataset.qaTiming === "1" ? performance.now() : null;
      const rect = element.getBoundingClientRect();
      const leftRect = left.scrollDOM.getBoundingClientRect();
      const rightRect = right.scrollDOM.getBoundingClientRect();
      const top = Math.max(0, leftRect.top - rect.top, rightRect.top - rect.top);
      const bottom = Math.min(rect.height, leftRect.bottom - rect.top, rightRect.bottom - rect.top);
      const candidates = new Set([
        ...visibleChangeIndices(changes, "left", left.state.doc.lineAt(left.viewport.from).number - 1, left.state.doc.lineAt(left.viewport.to).number),
        ...visibleChangeIndices(changes, "right", right.state.doc.lineAt(right.viewport.from).number - 1, right.state.doc.lineAt(right.viewport.to).number),
      ]);
      const bands: Band[] = [];
      const leftAnchors: { index: number; y: number }[] = [];
      const rightAnchors: { index: number; y: number }[] = [];
      const touches = (bounds: LineRange) => bounds[1] >= top && bounds[0] <= bottom;
      for (const i of [...candidates].sort((a, b) => a - b)) {
        const change = changes[i];
        const leftBounds = rangeBounds(left, change.left, left.documentTop - rect.top);
        const rightBounds = rangeBounds(right, change.right, right.documentTop - rect.top);
        if (!touches(leftBounds) && !touches(rightBounds)) continue;
        bands.push({ index: change.index, kind: change.kind, left: leftBounds, right: rightBounds });
        const anchor = (range: LineRange) => Math.max(top + 12, Math.min(bottom - 12, (range[0] + range[1]) / 2));
        if (touches(leftBounds)) leftAnchors.push({ index: change.index, y: anchor(leftBounds) });
        if (touches(rightBounds)) rightAnchors.push({ index: change.index, y: anchor(rightBounds) });
      }
      if (started !== null) {
        performance.measure("ccmp:change-gutter", { start: started, end: performance.now() });
        performance.clearMeasures("ccmp:change-gutter");
      }
      return { changes, leftView: left, rightView: right, leftScroll: left.scrollDOM.scrollTop, rightScroll: right.scrollDOM.scrollTop,
        width: rect.width, height: rect.height, top, bottom, bands,
        leftButtons: placeChangeButtons(leftAnchors, top + 1, bottom - 1),
        rightButtons: placeChangeButtons(rightAnchors, top + 1, bottom - 1) };
    };
    const schedule = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        if (!alive) return;
        left.requestMeasure({ key: measureKey.current, read, write: (next) => { if (alive) setLayout(next); } });
      });
    };
    const observer = new ResizeObserver(schedule);
    for (const node of [element, left.scrollDOM, right.scrollDOM]) observer.observe(node);
    left.scrollDOM.addEventListener("scroll", schedule, { passive: true });
    right.scrollDOM.addEventListener("scroll", schedule, { passive: true });
    schedule();
    return () => {
      alive = false;
      cancelAnimationFrame(frame);
      observer.disconnect();
      left.scrollDOM.removeEventListener("scroll", schedule);
      right.scrollDOM.removeEventListener("scroll", schedule);
    };
  }, [left, right, changes, geometryVersion]);

  const positioned = layout.changes === changes && layout.leftView === left && layout.rightView === right;
  const changeByIndex = new Map(layout.bands.map((band) => [band.index, band]));
  function button(index: number, y: number, direction: CopyDirection) {
    const band = changeByIndex.get(index);
    if (!band) return null;
    const forward = direction === "leftToRight";
    const source = forward ? props.leftLabel : props.rightLabel;
    const target = forward ? props.rightLabel : props.leftLabel;
    const title = t("Copy change {number} from {source} to {target}", { number: index + 1, source, target });
    return <button type="button" key={direction + index} className={"change-copy copy-" + direction}
      data-change-index={index} data-direction={direction} style={{ top: y }}
      title={title} aria-label={title}
      disabled={!positioned || props.disabled || (forward ? props.rightReadonly : props.leftReadonly)}
      onClick={() => {
        if (left?.scrollDOM.scrollTop !== layout.leftScroll || right?.scrollDOM.scrollTop !== layout.rightScroll) return;
        props.onCopy(index, direction);
      }}>
      <svg className="change-copy-glyph" width="16" height="16" viewBox="0 0 20 20" aria-hidden="true">
        <path d="M3 8.75h8V5l5 5-5 5v-3.75H3Z" fill="currentColor"
          transform={forward ? undefined : "translate(20 0) scale(-1 1)"} />
      </svg>
    </button>;
  }

  return <div className={"change-gutter" + (props.directions.length === 1 ? " gutter-merge" : "")}
    ref={host} data-between={props.sides} role="group" aria-label={t("Change block actions")} aria-busy={props.disabled || !positioned || undefined}>
    <div className="change-gutter-head" style={{ height: layout.top }} title={t("Click an arrow to copy a change block")}>
      <Icon name="diff" size={14} />
    </div>
    <svg className="change-connectors" width="100%" height="100%" aria-hidden="true">
      <defs><clipPath id={clipId}><rect x="0" y={layout.top} width={layout.width} height={Math.max(0, layout.bottom - layout.top)} /></clipPath></defs>
      <g clipPath={"url(#" + clipId + ")"}>
        {layout.bands.map((band) => {
          const limit = (y: number) => Math.max(layout.top - 40, Math.min(layout.bottom + 40, y));
          const [lt, lb] = band.left.map(limit);
          const [rt, rb] = band.right.map(limit);
          const mid = layout.width / 2;
          return <path key={band.index} className={"change-band band-" + band.kind + (props.active === band.index ? " band-active" : "")}
            d={`M 0 ${lt} C ${mid} ${lt} ${mid} ${rt} ${layout.width} ${rt} L ${layout.width} ${Math.max(rt + 1, rb)} C ${mid} ${Math.max(rt + 1, rb)} ${mid} ${Math.max(lt + 1, lb)} 0 ${Math.max(lt + 1, lb)} Z`} />;
        })}
      </g>
    </svg>
    {props.directions.includes("leftToRight") && layout.leftButtons.map(({ index, y }) => button(index, y, "leftToRight"))}
    {props.directions.includes("rightToLeft") && layout.rightButtons.map(({ index, y }) => button(index, y, "rightToLeft"))}
  </div>;
}
