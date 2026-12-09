// Keep the list syntax in sync with ccmp-fs and the shared exclusion fixtures.
export function parseFolderExclusions(input: string): string[] {
  const trimPattern = (pattern: string) => pattern.replace(/^[\p{White_Space}\uFEFF]+|[\p{White_Space}\uFEFF]+$/gu, "");
  const tokens: [number, string][] = [];
  const lastBracket = input.lastIndexOf("]");
  for (let index = 0; index < input.length; index++) {
    const character = input[index];
    if (character === "\\") {
      index++;
    } else if (character === "[") {
      const first = input[index + 1];
      const afterFirst = index + (first === "!" || first === "^" ? 3 : 2);
      if (afterFirst <= lastBracket) index = input.indexOf("]", afterFirst);
    } else if (character === "{" || character === "}" || character === "," || character === "\r" || character === "\n") {
      tokens.push([index, character]);
    }
  }

  const opens: number[] = [];
  const ends = new Map<number, number>();
  tokens.forEach(([, character], index) => {
    if (character === "{") opens.push(index);
    else if (character === "}") {
      const open = opens.pop();
      if (open !== undefined) ends.set(open, index);
    }
  });

  const patterns: string[] = [];
  let start = 0;
  for (let index = 0; index < tokens.length; index++) {
    const end = ends.get(index);
    if (end !== undefined) {
      index = end;
      continue;
    }
    const [at, character] = tokens[index];
    if (character === "," || character === "\r" || character === "\n") {
      const pattern = trimPattern(input.slice(start, at));
      if (pattern) patterns.push(pattern);
      start = at + 1;
    }
  }
  const last = trimPattern(input.slice(start));
  if (last) patterns.push(last);
  return patterns;
}

export function sameFolderExclusions(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((pattern, index) => pattern === right[index]);
}
