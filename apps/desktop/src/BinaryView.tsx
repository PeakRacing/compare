import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "./i18n";
import { Icon } from "./ui/Icon";

export interface BinarySummary {
  sessionId: number;
  paths: [string, string];
  sizes: [number, number];
  rows: number;
  changedBytes: number;
  elapsedMs: number;
  protected: boolean;
  encodings?: (string | null)[];
}

interface HexRow {
  offset: number;
  left: number[];
  right: number[];
  mask: number;
}

const PAGE = 128;
const ROW_HEIGHT = 25;
const BYTE_OFFSETS = Array.from({ length: 16 }, (_, index) => index);
const BYTE_HEX = Array.from({ length: 256 }, (_, index) => index.toString(16).padStart(2, "0").toUpperCase());
const address = (number: number) => number.toString(16).toUpperCase().padStart(8, "0");

function HexBytes({ bytes, mask, column }: { bytes: number[]; mask: number; column: number | null }) {
  return <div className="hex-data">
    <code className="hex-bytes">{BYTE_OFFSETS.map((i) => {
      const changed = (mask & (1 << i)) !== 0;
      return <span key={i} data-cursor={i === column || undefined} className={changed ? "hex-changed" : undefined}>
        {bytes[i] === undefined ? changed ? "··" : "  " : BYTE_HEX[bytes[i]]}
      </span>;
    })}</code>
    <code className="hex-ascii">{BYTE_OFFSETS.map((i) => {
      const value = bytes[i];
      const char = value === undefined ? " " : value >= 32 && value <= 126 ? String.fromCharCode(value) : "·";
      return <span key={i} data-cursor={i === column || undefined} className={(mask & (1 << i)) ? "hex-changed" : undefined}>{char}</span>;
    })}</code>
  </div>;
}

export function BinaryView({ comparison, onText }: { comparison: BinarySummary; onText(): void }) {
  const { t } = useI18n();
  const [page, setPage] = useState(0);
  const [loaded, setLoaded] = useState<{ page: number; rows: HexRow[] } | null>(null);
  const [offset, setOffset] = useState("");
  const [selected, setSelected] = useState(-1);
  const [column, setColumn] = useState<number | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(650);
  const [error, setError] = useState("");
  const scroll = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let live = true;
    void invoke<HexRow[]>("binary_page", { sessionId: comparison.sessionId, start: page }).then((rows) => {
      if (live) setLoaded({ page, rows });
    }).catch((err) => { if (live) setError(String(err)); });
    return () => { live = false; };
  }, [comparison.sessionId, page]);

  useEffect(() => {
    if (!scroll.current) return;
    const observer = new ResizeObserver(([entry]) => setViewport(entry.contentRect.height));
    observer.observe(scroll.current);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (loaded?.page !== page || !scroll.current) return;
    scroll.current.scrollTop = selected >= page && selected < page + PAGE
      ? Math.max(0, (selected - page) * ROW_HEIGHT - viewport / 2) : 0;
  }, [loaded, page, selected, viewport]);

  function jump(index: number, byteColumn: number | null = null) {
    if (index < 0 || index >= comparison.rows) return;
    setError("");
    setPage(Math.floor(index / PAGE) * PAGE);
    setSelected(index);
    setColumn(byteColumn);
    setOffset(address(index * 16 + (byteColumn ?? 0)));
  }

  async function difference(previous: boolean) {
    if (!comparison.changedBytes) return;
    const from = selected >= 0 ? selected + (previous ? -1 : 1) : previous ? comparison.rows - 1 : page;
    try {
      const nearest = async (start: number) => invoke<number | null>("binary_nearest", { sessionId: comparison.sessionId, start, previous });
      const match = (from >= 0 && from < comparison.rows ? await nearest(from) : null)
        ?? await nearest(previous ? comparison.rows - 1 : 0);
      if (match !== null) jump(match);
    } catch (err) { setError(String(err)); }
  }

  const rows = loaded?.page === page ? loaded.rows : [];
  const start = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - 6);
  const end = Math.min(rows.length, Math.ceil((scrollTop + viewport) / ROW_HEIGHT) + 6);
  return <main className="binary-workspace">
    <div className="modebar binary-toolbar">
      <strong><Icon name="hash" size={16} /> {t("Hex comparison")}</strong>
      <button className="workspace-tool" onClick={onText}>{t("Open as text")}</button>
      <button className="workspace-tool" disabled={!comparison.changedBytes} onClick={() => void difference(true)}>{t("Previous change")}</button>
      <button className="workspace-tool" disabled={!comparison.changedBytes} onClick={() => void difference(false)}>{t("Next change")}</button>
      <form className="hex-jump" onSubmit={(event) => {
        event.preventDefault();
        const match = /^(?:0x)?([0-9a-f]+)$/i.exec(offset.trim());
        const byte = match ? Number.parseInt(match[1], 16) : -1;
        if (byte >= 0 && byte < Math.max(...comparison.sizes)) jump(Math.floor(byte / 16), byte % 16);
        else setError(t("Offset is outside the files"));
      }}>
        <input aria-label={t("Hex offset")} placeholder="0x00000000" value={offset} disabled={!comparison.rows} onChange={(event) => setOffset(event.target.value)} />
        <button className="workspace-tool" disabled={!comparison.rows}>{t("Go")}</button>
      </form>
    </div>
    {error && <div className="scan-notice" role="alert">{error}</div>}
    <div className="hex-head"><code>{t("Offset")}</code>
      {comparison.paths.map((path, i) => <div key={i} title={path}><strong>{i === 0 ? t("Left") : t("Right")}</strong> {path.split(/[\\/]/).at(-1)} · {comparison.sizes[i].toLocaleString()} B</div>)}
    </div>
    <div className="hex-scroll" ref={scroll} onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}>
      <div style={{ height: rows.length * ROW_HEIGHT, position: "relative" }}>
        {rows.slice(start, end).map((row, i) => <div key={row.offset} className={"hex-row" + (row.offset / 16 === selected ? " hex-selected" : "")}
          style={{ top: (start + i) * ROW_HEIGHT }}>
          <code className="hex-address">{row.mask !== 0 ? "± " : "  "}{address(row.offset)}</code>
          <HexBytes bytes={row.left} mask={row.mask} column={row.offset / 16 === selected ? column : null} />
          <HexBytes bytes={row.right} mask={row.mask} column={row.offset / 16 === selected ? column : null} />
        </div>)}
      </div>
      {comparison.rows === 0 && <p>{t("Both files are empty")}</p>}
    </div>
    <footer className="binary-footer">
      <span>{t("{count} differing bytes", { count: comparison.changedBytes.toLocaleString() })} · {comparison.elapsedMs} ms</span>
      <span>{t("Byte offsets")}</span>
      <div>
        <button disabled={page === 0} onClick={() => jump(Math.max(0, page - PAGE))}>{t("Previous page")}</button>
        <button disabled={page + PAGE >= comparison.rows} onClick={() => jump(page + PAGE)}>{t("Next page")}</button>
      </div>
    </footer>
  </main>;
}
