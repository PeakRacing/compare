type LaunchComparison = {
  paths: string[];
  labels: string[];
  output: string | null;
  autoMerge: boolean;
  autoCompare: boolean;
};

export type LaunchSpec = {
  comparisons: LaunchComparison[];
  blank: boolean;
  comparisonFile: string | null;
};

type LaunchItem =
  | { kind: "blank" }
  | { kind: "saved"; path: string }
  | { kind: "comparison"; group: LaunchComparison };

export function* launchItems(spec: LaunchSpec): Generator<LaunchItem> {
  if (spec.blank) yield { kind: "blank" };
  if (spec.comparisonFile) yield { kind: "saved", path: spec.comparisonFile };
  for (const group of spec.comparisons) {
    if (!group.paths.length) continue;
    if (group.paths.length === 1) {
      const path = group.paths[0];
      if (path === spec.comparisonFile) continue;
      if (path.toLowerCase().endsWith(".meldcmp")) {
        yield { kind: "saved", path };
        continue;
      }
    }
    yield { kind: "comparison", group };
  }
}
