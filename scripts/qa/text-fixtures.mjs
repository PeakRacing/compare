// Generate the same deterministic text pairs for either desktop backend.
// node scripts/qa/text-fixtures.mjs <output-directory>
import { mkdir, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

export async function textPair(root, lines, width = 32, create = true) {
  const paths = [join(root, `left-${lines}-${width}.txt`), join(root, `right-${lines}-${width}.txt`)];
  if (create) {
    const left = Array.from({ length: lines }, (_, index) => `line ${String(index).padStart(6, '0')} ${'x'.repeat(width - 13)}`);
    const right = left.map((line, index) => index > 0 && index % 97 === 0 ? `change ${line}` : line);
    await Promise.all([writeFile(paths[0], left.join('\n') + '\n'), writeFile(paths[1], right.join('\n') + '\n')]);
  }
  return paths;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const output = process.argv[2];
  if (!output) throw new Error('Pass a directory for disposable performance fixtures');
  const root = resolve(output);
  await mkdir(root, { recursive: true });
  const pairs = {
    fixtureRoot: root,
    tenThousand: await textPair(root, 10_000),
    hundredThousand: await textPair(root, 100_000),
    tenMiB: await textPair(root, 65_536, 160),
    empty: join(root, 'empty.txt'),
  };
  await writeFile(pairs.empty, '');
  const manifest = JSON.stringify(pairs, null, 2) + '\n';
  await writeFile(join(root, 'fixtures.json'), manifest);
  process.stdout.write(manifest);
}
