import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from "react";
import { useI18n } from "./i18n";
import { zoomImagePane } from "./imageZoom";

export type ImageInfo = {
  path: string;
  name: string;
  width: number;
  height: number;
  size: number;
  mime: string;
  data_url: string;
};

export type ImageDiff = {
  width: number;
  height: number;
  different: number;
  total: number;
  ratio: number;
  data_url: string | null;
  message: string | null;
};

type Props = {
  difference: Promise<ImageDiff | null>;
  left: ImageInfo;
  right: ImageInfo;
  viewport: ImageViewport;
};

export function newImageViewport() {
  return {
    fit: true, levels: [100, 100] as [number, number], active: 0 as 0 | 1,
    synced: true, showDiff: false, offsets: [{ x: 0, y: 0 }, { x: 0, y: 0 }],
  };
}
type ImageViewport = ReturnType<typeof newImageViewport>;

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

function ImagePane({
  info,
  zoom,
  fit,
  onZoom,
  onActivate,
  offset,
}: {
  info: ImageInfo;
  zoom: number;
  fit: boolean;
  onZoom: (zoom: number) => void;
  onActivate: () => void;
  offset: { x: number; y: number };
}) {
  const scroller = useRef<HTMLDivElement | null>(null);
  const dragging = useRef<{ x: number; y: number; left: number; top: number } | null>(
    null,
  );
  useLayoutEffect(() => {
    scroller.current?.scrollTo(offset.x, offset.y);
  }, [offset]);

  const zoomFromWheel = useEffectEvent((delta: number) =>
    onZoom(zoom * (delta < 0 ? 1.1 : 0.9)));
  useEffect(() => {
    const element = scroller.current;
    if (!element) return;
    const handleWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      if (event.deltaY !== 0) zoomFromWheel(event.deltaY);
    };
    element.addEventListener("wheel", handleWheel, { passive: false });
    return () => element.removeEventListener("wheel", handleWheel);
  }, []);

  function handlePointerDown(event: React.PointerEvent) {
    onActivate();
    if (fit) return;
    const element = scroller.current;
    if (!element) return;
    dragging.current = {
      x: event.clientX,
      y: event.clientY,
      left: element.scrollLeft,
      top: element.scrollTop,
    };
    element.setPointerCapture(event.pointerId);
  }

  function handlePointerMove(event: React.PointerEvent) {
    const drag = dragging.current;
    const element = scroller.current;
    if (!drag || !element) return;
    element.scrollLeft = drag.left - (event.clientX - drag.x);
    element.scrollTop = drag.top - (event.clientY - drag.y);
  }

  function handlePointerUp() {
    dragging.current = null;
  }

  return (
    <section className="image-pane">
      <div className="image-head">
        <span className="pane-title" title={info.path}>
          {info.name}
        </span>
        <span className="pane-meta">
          {info.width} × {info.height} · {formatBytes(info.size)} ·{" "}
          {info.mime.replace("image/", "")}
        </span>
      </div>
      <div
        className={`image-scroll${fit ? " fit" : ""}`}
        ref={scroller}
        onScroll={event => {
          offset.x = event.currentTarget.scrollLeft;
          offset.y = event.currentTarget.scrollTop;
        }}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={handlePointerUp}
      >
        <img
          src={info.data_url}
          alt={info.name}
          draggable={false}
          style={
            fit
              ? undefined
              : {
                  width: `${(info.width * zoom) / 100}px`,
                  height: `${(info.height * zoom) / 100}px`,
                }
          }
        />
      </div>
    </section>
  );
}

export function ImagePairView({ left, right, difference, viewport }: Props) {
  const { t } = useI18n();
  const [fit, setFit] = useState(viewport.fit);
  const [levels, setLevels] = useState(viewport.levels);
  const [active, setActive] = useState(viewport.active);
  const [synced, setSynced] = useState(viewport.synced);
  const [diff, setDiff] = useState<ImageDiff | null>(null);
  const [diffBusy, setDiffBusy] = useState(false);
  const [showDiff, setShowDiff] = useState(viewport.showDiff);
  useLayoutEffect(() => {
    Object.assign(viewport, { fit, levels, active, synced, showDiff });
  }, [viewport, fit, levels, active, synced, showDiff]);

  useEffect(() => {
    let cancelled = false;
    setDiff(null);
    setDiffBusy(true);
    void difference
      .then((result) => {
        if (!cancelled) setDiff(result);
      })
      .finally(() => {
        if (!cancelled) setDiffBusy(false);
      });
    return () => {
      cancelled = true;
    };
  }, [difference]);

  const zoom = levels[active];
  const zoomPane = (side: 0 | 1, next: number) => {
    setActive(side);
    setFit(false);
    setLevels(current => zoomImagePane(current, side, next, synced));
  };

  return (
    <div className="image-view">
      <div className="image-toolbar">
        <button onClick={() => {
          for (const offset of viewport.offsets) {
            offset.x = 0;
            offset.y = 0;
          }
          setFit(true);
        }}>{t("Fit")}</button>
        <button onClick={() => zoomPane(active, 100)}>100%</button>
        <button onClick={() => zoomPane(active, zoom / 1.25)}>−</button>
        <span className="image-zoom">{fit ? t("fit") : `${Math.round(zoom)}%`}</span>
        <button onClick={() => zoomPane(active, zoom * 1.25)}>+</button>
        <button
          className={`text-button${synced ? " active" : ""}`}
          aria-pressed={synced}
          title={t("Apply zoom to both panes")}
          onClick={() => {
            if (!synced) setLevels([zoom, zoom]);
            setSynced(!synced);
          }}
        >
          {t("sync")}
        </button>
        <button
          className={`text-button${showDiff ? " active" : ""}`}
          aria-pressed={Boolean(showDiff && diff?.data_url)}
          disabled={diffBusy || !diff?.data_url}
          title={t("Show pixels that differ")}
          onClick={() => setShowDiff((value) => !value)}
        >
          {t("Difference")}
        </button>
        <span className="image-diff-stat">
          {diffBusy
            ? t("diffing…")
            : diff
              ? diff.message
                ? diff.message
                : t("{count} px differ ({percent}%)", {
                    count: diff.different,
                    percent: (diff.ratio * 100).toFixed(2),
                  })
              : t("difference unavailable")}
        </span>
      </div>
      {showDiff && diff?.data_url ? (
        <div className="image-diff-pane">
          <img src={diff.data_url} alt={t("pixel difference")} draggable={false} />
        </div>
      ) : (
        <div className="image-panes">
        <ImagePane
          info={left}
          offset={viewport.offsets[0]}
          zoom={levels[0]}
          fit={fit}
          onActivate={() => setActive(0)}
          onZoom={next => zoomPane(0, next)}
        />
        <ImagePane
          info={right}
          offset={viewport.offsets[1]}
          zoom={levels[1]}
          fit={fit}
          onActivate={() => setActive(1)}
          onZoom={next => zoomPane(1, next)}
        />
        </div>
      )}
    </div>
  );
}
