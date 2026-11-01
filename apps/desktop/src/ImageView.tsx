import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "./i18n";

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
  left: ImageInfo;
  right: ImageInfo;
  elapsedMs: number;
};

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
}: {
  info: ImageInfo;
  zoom: number;
  fit: boolean;
  onZoom: (zoom: number) => void;
}) {
  const scroller = useRef<HTMLDivElement | null>(null);
  const dragging = useRef<{ x: number; y: number; left: number; top: number } | null>(
    null,
  );

  function handleWheel(event: React.WheelEvent) {
    if (event.ctrlKey || event.metaKey) {
      event.preventDefault();
      onZoom(Math.min(800, Math.max(10, zoom * (event.deltaY < 0 ? 1.1 : 0.9))));
    }
  }

  function handlePointerDown(event: React.PointerEvent) {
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
        onWheel={handleWheel}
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
                  height: "auto",
                }
          }
        />
      </div>
    </section>
  );
}

export function ImagePairView({ left, right, elapsedMs }: Props) {
  const { t } = useI18n();
  const [fit, setFit] = useState(true);
  const [zoom, setZoom] = useState(100);
  const [rightZoom, setRightZoom] = useState(100);
  const [synced, setSynced] = useState(true);
  const [diff, setDiff] = useState<ImageDiff | null>(null);
  const [diffBusy, setDiffBusy] = useState(false);
  const [showDiff, setShowDiff] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setDiff(null);
    setShowDiff(false);
    setDiffBusy(true);
    void invoke<ImageDiff>("image_diff", {
      left: left.path,
      right: right.path,
    })
      .then((result) => {
        if (!cancelled) setDiff(result);
      })
      .catch(() => {
        if (!cancelled) setDiff(null);
      })
      .finally(() => {
        if (!cancelled) setDiffBusy(false);
      });
    return () => {
      cancelled = true;
    };
  }, [left.path, right.path]);

  const setBoth = (next: number) => {
    setFit(false);
    setZoom(next);
  };

  return (
    <div className="image-view">
      <div className="image-toolbar">
        <button onClick={() => setFit(true)}>{t("Fit")}</button>
        <button onClick={() => setBoth(100)}>100%</button>
        <button onClick={() => setBoth(Math.max(10, zoom / 1.25))}>−</button>
        <span className="image-zoom">{fit ? t("fit") : `${Math.round(zoom)}%`}</span>
        <button onClick={() => setBoth(Math.min(800, zoom * 1.25))}>+</button>
        <label className="folder-option" title={t("Apply zoom to both panes")}>
          <input
            type="checkbox"
            checked={synced}
            onChange={(event) => setSynced(event.target.checked)}
          />
          {t("sync")}
        </label>
        <button
          disabled={diffBusy || !diff?.data_url}
          className={showDiff ? "active" : ""}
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
        <span className="image-timing">{elapsedMs} ms</span>
      </div>
      {showDiff && diff?.data_url ? (
        <div className="image-diff-pane">
          <img src={diff.data_url} alt={t("pixel difference")} draggable={false} />
        </div>
      ) : (
        <div className="image-panes">
        <ImagePane
          info={left}
          zoom={synced ? zoom : 100}
          fit={fit}
          onZoom={setBoth}
        />
        <ImagePane
          info={right}
          zoom={synced ? zoom : rightZoom}
          fit={fit}
          onZoom={(next) => {
            setFit(false);
            if (synced) {
              setZoom(next);
              setRightZoom(next);
            } else {
              setRightZoom(next);
            }
          }}
        />
        </div>
      )}
    </div>
  );
}
