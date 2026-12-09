import { LanguageDescription, LanguageSupport, StreamLanguage } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import type { Extension } from "@codemirror/state";

const languageLoads = new Map<string, Promise<Extension | null>>();

export function loadLanguageFor(path: string): Promise<Extension | null> {
  const base = path.split(/[\\/]/).pop() ?? path;
  const description = LanguageDescription.matchFilename(languages, path)
    ?? LanguageDescription.matchFilename(languages, base)
    ?? LanguageDescription.matchFilename(languages, base.toLowerCase());
  if (!description) return Promise.resolve(null);
  const cached = languageLoads.get(description.name);
  if (cached) return cached;
  const loading = description.name === "Yacas"
    ? import("@codemirror/legacy-modes/mode/yacas").then(({ yacas }) =>
      new LanguageSupport(StreamLanguage.define({
        ...yacas,
        token(stream, state) {
          const style = yacas.token(stream, state);
          // The legacy mode reports an error without consuming unknown input.
          if (stream.pos === stream.start) stream.next();
          return style;
        },
      })))
    : description.load();
  const promise = loading.then(support => {
    // The legacy JSON-LD stream parser publishes commentTokens: undefined.
    // CodeMirror's comment commands expect an object when the key exists.
    return description.name === "JSON-LD"
      ? [support.language.data.of({ commentTokens: {} }), support]
      : support;
  }).catch(() => null);
  languageLoads.set(description.name, promise);
  return promise;
}
