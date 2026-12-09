type Side = "left" | "right" | "local" | "merged" | "remote";
interface Request {
  query: string;
  regex: boolean;
  caseSensitive: boolean;
  inputs: { side: Side; text: string }[];
}
export interface SearchReply {
  hits: { side: Side; from: number; to: number }[];
  invalid?: boolean;
  truncated?: boolean;
}
self.onmessage = ({ data }: MessageEvent<Request>) => {
  const { query, regex, caseSensitive, inputs } = data;
  const response: SearchReply = { hits: [] };
  try {
    const pattern = new RegExp(regex ? query : query.replace(/[.*+?^$\{\}()|[\]\\]/g, "\\$&"), caseSensitive ? "gu" : "giu");
    for (const { side, text } of inputs) {
      pattern.lastIndex = 0;
      let match: RegExpExecArray | null;
      while ((match = pattern.exec(text)) !== null) {
        if (match[0].length === 0) {
          pattern.lastIndex = match.index + ((text.codePointAt(match.index) ?? 0) > 0xffff ? 2 : 1);
          continue;
        }
        if (response.hits.length >= 5000) {
          response.truncated = true;
          self.postMessage(response);
          return;
        }
        response.hits.push({ side, from: match.index, to: match.index + match[0].length });
      }
    }
  } catch { response.invalid = true; }
  self.postMessage(response);
};
