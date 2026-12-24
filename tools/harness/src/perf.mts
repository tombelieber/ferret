import {execFileSync} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {appendFileSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync} from 'node:fs';
import {basename, dirname, join, resolve} from 'node:path';

export const PERF_LOG_MAX_BYTES = 5 * 1024 * 1024;
export const PERF_LOG_MAX_LINES = 10_000;
export const PERF_LOG_KEEP_LINES = 5_000;
export const PERF_LOG_BLOAT_WARN_BYTES = 10 * 1024 * 1024;

export interface RotatePerfLogOptions {
  maxBytes?: number;
  maxLines?: number;
  keepLines?: number;
}

export interface RotatePerfLogResult {
  rotated: boolean;
  beforeBytes: number;
  afterBytes: number;
  keptLines: number;
}

export interface PerfSample {
  ts: string;
  repo: string;
  branch: string;
  head: string;
  cmd: string;
  durationSec: number;
  budgetSec?: number;
  ok: boolean;
  cached?: boolean;
}

export function resolveGitCommonDir(root: string): string {
  try {
    const out = execFileSync('git', ['rev-parse', '--git-common-dir'], {
      cwd: root,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    }).trim();
    if (out) return resolve(root, out);
  } catch {}
  return existsSync(join(root, '.git')) ? join(root, '.git') : join(root, '.artifacts');
}

export function perfLogPath(root: string): string {
  return join(resolveGitCommonDir(root), 'tom-harness-perf.jsonl');
}

export function rotatePerfLog(path: string, options: RotatePerfLogOptions = {}): RotatePerfLogResult {
  const maxBytes = Math.max(1, Math.floor(options.maxBytes ?? PERF_LOG_MAX_BYTES));
  const maxLines = Math.max(1, Math.floor(options.maxLines ?? PERF_LOG_MAX_LINES));
  const keepLines = Math.max(1, Math.min(maxLines, Math.floor(options.keepLines ?? PERF_LOG_KEEP_LINES)));
  const stat = statSync(path, {throwIfNoEntry: false});
  if (!stat?.isFile()) return {rotated: false, beforeBytes: 0, afterBytes: 0, keptLines: 0};
  const beforeBytes = stat.size;
  if (beforeBytes <= maxBytes && beforeBytes < maxLines * 2) {
    return {rotated: false, beforeBytes, afterBytes: beforeBytes, keptLines: 0};
  }
  const rawLines = readFileSync(path, 'utf8').split(/\r?\n/).filter(line => line.trim().length > 0);
  if (beforeBytes <= maxBytes && rawLines.length <= maxLines) {
    return {rotated: false, beforeBytes, afterBytes: beforeBytes, keptLines: rawLines.length};
  }
  const kept: string[] = [];
  let keptBytes = 0;
  for (let i = rawLines.length - 1; i >= 0 && kept.length < keepLines; i--) {
    const line = rawLines[i].trim();
    try {
      JSON.parse(line);
    } catch {
      continue;
    }
    const lineBytes = Buffer.byteLength(line, 'utf8') + 1;
    if (kept.length > 0 && keptBytes + lineBytes > maxBytes) break;
    kept.push(line);
    keptBytes += lineBytes;
  }
  kept.reverse();
  const payload = kept.length ? kept.join('\n') + '\n' : '';
  const tmp = join(dirname(path), `.${basename(path)}.${process.pid}.${randomUUID()}.tmp`);
  try {
    writeFileSync(tmp, payload, {encoding: 'utf8', mode: 0o600, flag: 'wx'});
    renameSync(tmp, path);
  } catch (error) {
    rmSync(tmp, {force: true});
    throw error;
  }
  return {rotated: true, beforeBytes, afterBytes: Buffer.byteLength(payload, 'utf8'), keptLines: kept.length};
}

export function recordPerfSample(
  sample: Omit<PerfSample, 'ts' | 'branch' | 'head'>,
  root: string,
  rotation?: RotatePerfLogOptions,
): void {
  try {
    const path = perfLogPath(root);
    if (!existsSync(dirname(path))) mkdirSync(dirname(path), {recursive: true});
    const read = (args: string[]) => {
      try {
        return execFileSync('git', args, {cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore']}).trim();
      } catch {
        return '';
      }
    };
    const entry: PerfSample = {
      ts: new Date().toISOString(),
      branch: read(['rev-parse', '--abbrev-ref', 'HEAD']) || 'unknown',
      head: read(['rev-parse', '--short', 'HEAD']) || 'uncommitted',
      ...sample,
      durationSec: Number(sample.durationSec.toFixed(2)),
    };
    appendFileSync(path, JSON.stringify(entry) + '\n', 'utf8');
    rotatePerfLog(path, rotation);
  } catch {}
}

function percentile(sorted: number[], p: number): number {
  if (!sorted.length) return 0;
  return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1))];
}

export function summarizePerf(root: string): {samples: number; rows: {cmd: string; runs: number; p50: number; p95: number; max: number; budget?: number}[]} {
  const path = perfLogPath(root);
  if (!existsSync(path)) return {samples: 0, rows: []};
  const parsed = readFileSync(path, 'utf8')
    .split('\n')
    .filter(Boolean)
    .flatMap(line => {
      try {
        return [JSON.parse(line) as PerfSample];
      } catch {
        return [];
      }
    });
  const byCmd = new Map<string, PerfSample[]>();
  for (const s of parsed) {
    const list = byCmd.get(s.cmd) ?? [];
    list.push(s);
    byCmd.set(s.cmd, list);
  }
  const rows = [...byCmd.entries()]
    .sort((a, b) => a[0].localeCompare(b[0]))
    .map(([cmd, list]) => {
      const vals = list.filter(s => !s.cached).map(s => s.durationSec).sort((a, b) => a - b);
      const sorted = vals.length ? vals : list.map(s => s.durationSec).sort((a, b) => a - b);
      return {
        cmd,
        runs: list.length,
        p50: percentile(sorted, 50),
        p95: percentile(sorted, 95),
        max: sorted.at(-1) ?? 0,
        budget: list.find(s => typeof s.budgetSec === 'number')?.budgetSec,
      };
    });
  return {samples: parsed.length, rows};
}
