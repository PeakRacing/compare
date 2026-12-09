import type { DocMeta, ViewOptions } from "./diff";

export const defaultViewOptions: ViewOptions = {
  wrap: false, lineNumbers: true, activeLine: false, whitespace: false, fontSize: 13, tabSize: 4, theme: "system",
};

export const performanceMode = (doc: DocMeta | null) =>
  !!doc && (doc.byteLength >= 4 * 1024 * 1024 || doc.lineCount >= 100_000);
