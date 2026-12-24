import {lstatSync, readFileSync} from 'node:fs';
import {basename, dirname, extname, join} from 'node:path';
import {walkFiles} from '../paths.mts';
import {scriptExtensions} from './files.mts';
import {tokenize} from './source-tokens.mts';
import type {HarnessViolation, LintContext} from './types.mts';

const TEST_FILE_RE = /(?:^|\/)(?:__tests__\/|test\/|tests\/|fixtures?\/|.*\.(?:test|spec)\.[^.]+$)/;
const SQLITE_SIGNAL_RE = /\b(?:sql\.exec|DurableObject|D1Database|DatabaseSync|better-sqlite3)\b|\.prepare\s*\(/;
const NOT_IN_SELECT_RE = /\b(?:SELECT|DELETE|UPDATE|INSERT)\b[\s\S]*?\bNOT\s+IN\s*\(\s*SELECT\b/i;
const WRANGLER_FILE_RE = /^(?:wrangler\.(?:toml|jsonc|json)|.*\.wrangler\.jsonc)$/;

interface SqlFragment {
  text: string;
  offset: number;
}

function extractSqlFragments(source: string): SqlFragment[] {
  const tokens = tokenize(source);
  const fragments: SqlFragment[] = [];

  for (let i = 0; i < tokens.length; i++) {
    const tok = tokens[i];
    if (tok.kind === 'string') {
      let text = tok.value;
      const offset = tok.offset;
      while (tokens[i + 1]?.kind === 'punct' && tokens[i + 1].value === '+' && tokens[i + 2]?.kind === 'string') {
        text += tokens[i + 2].value;
        i += 2;
      }
      if (/\b(?:SELECT|DELETE|INSERT|UPDATE|CREATE|ALTER|DROP)\b/i.test(text)) {
        fragments.push({text, offset});
      }
    } else if (tok.kind === 'punct' && tok.value === '`') {
      let j = i + 1;
      let braces = 0;
      while (j < tokens.length) {
        const cur = tokens[j];
        if (cur.kind === 'punct' && cur.value === '{') braces++;
        else if (cur.kind === 'punct' && cur.value === '}' && braces > 0) braces--;
        else if (cur.kind === 'punct' && cur.value === '`' && braces === 0) break;
        j++;
      }
      if (j < tokens.length) {
        const raw = source.slice(tok.offset + 1, tokens[j].offset).replace(/\$\{[^}]*\}/g, ' ');
        if (/\b(?:SELECT|DELETE|INSERT|UPDATE|CREATE|ALTER|DROP)\b/i.test(raw)) {
          fragments.push({text: raw, offset: tok.offset});
        }
        i = j;
      }
    }
  }

  return fragments;
}

function addSchemaIndexes(text: string, indexed: Map<string, Set<string>>): void {
  const clean = text.replace(/--[^\n]*/g, ' ').replace(/\/\*[\s\S]*?\*\//g, ' ');
  const ensureTable = (name: string): Set<string> => {
    const key = name.toLowerCase();
    let cols = indexed.get(key);
    if (!cols) {
      cols = new Set(['rowid', '_rowid_', 'oid']);
      indexed.set(key, cols);
    }
    return cols;
  };

  const createTableRe = /CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:["'`]?\w+["'`]?\.)?["'`]?([a-zA-Z_][a-zA-Z0-9_]*)["'`]?\s*\(/gi;
  let m: RegExpExecArray | null;
  while ((m = createTableRe.exec(clean)) !== null) {
    const cols = ensureTable(m[1]);
    let depth = 1;
    let pos = m.index + m[0].length;
    while (pos < clean.length && depth > 0) {
      const ch = clean[pos++];
      if (ch === '(') depth++;
      else if (ch === ')') depth--;
    }
    const body = clean.slice(m.index + m[0].length, pos - 1);
    const defs: string[] = [];
    let d = 0;
    let start = 0;
    for (let k = 0; k < body.length; k++) {
      if (body[k] === '(') d++;
      else if (body[k] === ')') d--;
      else if (body[k] === ',' && d === 0) {
        defs.push(body.slice(start, k).trim());
        start = k + 1;
      }
    }
    defs.push(body.slice(start).trim());

    for (const def of defs) {
      const tableConstraint = /^(?:PRIMARY\s+KEY|UNIQUE)\s*\(\s*["'`]?([a-zA-Z_][a-zA-Z0-9_]*)["'`]?/i.exec(def);
      if (tableConstraint) {
        cols.add(tableConstraint[1].toLowerCase());
        continue;
      }
      const colConstraint = /^["'`]?([a-zA-Z_][a-zA-Z0-9_]*)["'`]?\s+[^,]*\b(?:PRIMARY\s+KEY|UNIQUE)\b/i.exec(def);
      if (colConstraint) {
        cols.add(colConstraint[1].toLowerCase());
      }
    }
  }

  const createIndexRe = /CREATE\s+(?:UNIQUE\s+)?INDEX\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:["'`]?\w+["'`]?\.)?["'`]?[a-zA-Z_][a-zA-Z0-9_]*["'`]?\s+ON\s+(?:["'`]?\w+["'`]?\.)?["'`]?([a-zA-Z_][a-zA-Z0-9_]*)["'`]?\s*\(\s*["'`]?([a-zA-Z_][a-zA-Z0-9_]*)["'`]?/gi;
  while ((m = createIndexRe.exec(clean)) !== null) {
    const cols = ensureTable(m[1]);
    cols.add(m[2].toLowerCase());
  }
}

function lineOf(source: string, offset: number): number {
  return source.slice(0, offset).split('\n').length;
}

function stripTopLevelOnly(source: string, isToml: boolean): string {
  if (isToml) {
    const envIdx = source.search(/^\s*\[env\./m);
    return envIdx >= 0 ? source.slice(0, envIdx) : source;
  }
  const envIdx = source.search(/"env"\s*:\s*\{/);
  return envIdx >= 0 ? source.slice(0, envIdx) : source;
}

function checkWranglerExposure(root: string, allFiles: string[]): HarnessViolation[] {
  const violations: HarnessViolation[] = [];
  for (const file of allFiles) {
    if (TEST_FILE_RE.test(file) || !WRANGLER_FILE_RE.test(basename(file))) continue;
    const filePath = join(root, file);
    if (!lstatSync(filePath).isFile()) continue;
    const source = readFileSync(filePath, 'utf8');
    const isToml = file.endsWith('.toml');
    const top = stripTopLevelOnly(source, isToml);
    const hasCustomDomain = isToml
      ? /custom_domain\s*=\s*true/.test(top)
      : /"custom_domain"\s*:\s*true/.test(top);
    const workersDevTrue = isToml
      ? /^\s*workers_dev\s*=\s*true\b/m.test(top)
      : /"workers_dev"\s*:\s*true\b/.test(top);
    const workersDevExplicit = isToml
      ? /^\s*workers_dev\s*=\s*(?:true|false)\b/m.test(top)
      : /"workers_dev"\s*:\s*(?:true|false)\b/.test(top);
    const hasNonEmptyCron = isToml
      ? /crons\s*=\s*\[\s*["'][^"']+["']/.test(top)
      : /"crons"\s*:\s*\[\s*"[^"]+"/.test(top);
    const hasRoutes = isToml
      ? /^\s*(?:routes\s*=|\[\[routes\]\])/m.test(top)
      : /"routes"\s*:\s*\[/.test(top);

    if (hasCustomDomain && workersDevTrue) {
      violations.push({
        rule: 'do-sqlite-safety',
        file: `${file}:1`,
        message: 'Production Worker has a custom_domain route yet leaves workers_dev = true, exposing a bypassable workers.dev endpoint.',
        fix: 'Set workers_dev = false and preview_urls = false at the top level (keep workers_dev = true only under [env.dev] / env.preview).',
      });
    } else if (hasNonEmptyCron && !hasRoutes && !workersDevExplicit) {
      violations.push({
        rule: 'do-sqlite-safety',
        file: `${file}:1`,
        message: 'Scheduled cron Worker omits workers_dev, leaving its public *.workers.dev URL enabled by default.',
        fix: 'Explicitly set workers_dev = false and preview_urls = false (or set workers_dev = true only when fetch() is auth-gated).',
      });
    }
  }
  return violations;
}

export function checkDoSqliteSafety({root, config, codeFiles}: LintContext): HarnessViolation[] {
  const allFiles = walkFiles(root, config.sourceRoots, config.excludeDirs);
  const violations: HarnessViolation[] = [...checkWranglerExposure(root, allFiles)];

  // Collect schema indexes from SQL migration files scoped by nearest service root (parent of migrations/).
  const scopedSqlSchemas = new Map<string, Map<string, Set<string>>>();
  for (const file of allFiles) {
    if (!file.endsWith('.sql') || TEST_FILE_RE.test(file)) continue;
    // Ignore Supabase/Postgres migrations when checking D1/DO SQLite delete plans unless in a worker directory.
    if (/(?:^|\/)supabase\//.test(file)) continue;
    const filePath = join(root, file);
    if (!lstatSync(filePath).isFile()) continue;
    const sqlText = readFileSync(filePath, 'utf8');
    const dir = dirname(file);
    const scope = basename(dir) === 'migrations' ? dirname(dir) : dir;
    let map = scopedSqlSchemas.get(scope);
    if (!map) {
      map = new Map();
      scopedSqlSchemas.set(scope, map);
    }
    addSchemaIndexes(sqlText, map);
  }

  const schemaForFile = (file: string, local: Map<string, Set<string>>): Map<string, Set<string>> => {
    const merged = new Map<string, Set<string>>();
    const copyFrom = (src: Map<string, Set<string>>) => {
      for (const [table, cols] of src) {
        let target = merged.get(table);
        if (!target) {
          target = new Set();
          merged.set(table, target);
        }
        for (const col of cols) target.add(col);
      }
    };
    let cur = dirname(file);
    while (true) {
      const hit = scopedSqlSchemas.get(cur);
      if (hit) copyFrom(hit);
      const parent = dirname(cur);
      if (parent === cur) break;
      cur = parent;
    }
    copyFrom(local);
    return merged;
  };

  const files = codeFiles.filter(file => scriptExtensions.has(extname(file)) && !TEST_FILE_RE.test(file));
  for (const file of files) {
    const filePath = join(root, file);
    if (!lstatSync(filePath).isFile()) continue;
    const source = readFileSync(filePath, 'utf8');
    if (!SQLITE_SIGNAL_RE.test(source)) continue;

    const fragments = extractSqlFragments(source);
    if (!fragments.length) continue;

    const localIndexes = new Map<string, Set<string>>();
    for (const frag of fragments) addSchemaIndexes(frag.text, localIndexes);
    const schemaIndexes = schemaForFile(file, localIndexes);
    const seen = new Set<string>();

    for (const frag of fragments) {
      if (NOT_IN_SELECT_RE.test(frag.text)) {
        const line = lineOf(source, frag.offset);
        const key = `not-in:${file}:${line}`;
        if (!seen.has(key)) {
          seen.add(key);
          violations.push({
            rule: 'do-sqlite-safety',
            file: `${file}:${line}`,
            message: 'SQLite NOT IN (SELECT ...) executes a full-table anti-join scan and explodes Durable Object / D1 rowsRead.',
            fix: 'Use an indexed primary-key range predicate (e.g. WHERE id <= ?), RETURNING cleanup, or correlated NOT EXISTS backed by an index.',
          });
        }
      }

      const deleteRe = /\bDELETE\s+FROM\s+["'`]?([a-zA-Z_][a-zA-Z0-9_]*)["'`]?\s+WHERE\s+([^;]+)/gi;
      let dm: RegExpExecArray | null;
      while ((dm = deleteRe.exec(frag.text)) !== null) {
        const table = dm[1].toLowerCase();
        const indexedCols = schemaIndexes.get(table);
        if (!indexedCols) continue;
        const where = dm[2].replace(/\bRETURNING\b[\s\S]*$/i, '').trim();
        if (/\b(?:SELECT|EXISTS|OR)\b/i.test(where)) continue;

        const comparedCols: string[] = [];
        const cmpRe = /\b([a-zA-Z_][a-zA-Z0-9_]*)\s*(?:<=|>=|<>|!=|=|<|>)/g;
        let cm: RegExpExecArray | null;
        while ((cm = cmpRe.exec(where)) !== null) {
          const col = cm[1].toLowerCase();
          if (!['and', 'not', 'null', 'is', 'true', 'false'].includes(col)) comparedCols.push(col);
        }
        if (!comparedCols.length) continue;
        if (comparedCols.some(col => indexedCols.has(col))) continue;

        const line = lineOf(source, frag.offset);
        const colList = [...new Set(comparedCols)].join(', ');
        const key = `unindexed-delete:${file}:${line}:${table}:${colList}`;
        if (!seen.has(key)) {
          seen.add(key);
          violations.push({
            rule: 'do-sqlite-safety',
            file: `${file}:${line}`,
            message: `DELETE FROM ${table} filters on unindexed column(s) (${colList}), causing a full-table SQLite scan on every execution.`,
            fix: `Add CREATE INDEX IF NOT EXISTS ${table}_${comparedCols[0]} ON ${table}(${comparedCols[0]}) (or a partial index) and amortize cleanup.`,
          });
        }
      }
    }
  }

  return violations;
}
