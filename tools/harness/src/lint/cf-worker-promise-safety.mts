import {lstatSync, readdirSync, readFileSync} from 'node:fs';
import {dirname, extname, join} from 'node:path';
import {walkFiles} from '../paths.mts';
import {scriptExtensions} from './files.mts';
import {tokenize, type SourceToken} from './source-tokens.mts';
import type {HarnessViolation, LintContext} from './types.mts';

const TEST_FILE_RE = /(?:^|\/)(?:__tests__|tests?|fixtures)\/|(?:^|\/).*\.(?:test|spec|d)\.[^.]+$/;
const WRANGLER_FILE_RE = /^(?:.*\.)?wrangler\.(?:toml|jsonc|json)$/i;
const FRONTEND_DIR_RE = /(?:^|\/)(?:web|client|frontend|ui|components|pages|hooks|stories|ui-review)\//;
const SUPABASE_FUNC_RE = /(?:^|\/)supabase\/functions\//;
const WORKER_DIR_RE = /(?:^|\/)(?:workers?|functions|edge|[^/]*worker[^/]*)\//i;
const WORKER_SIGNAL_RE = /\b(?:cloudflare:workers|@cloudflare\/workers-types|ExportedHandler|ExecutionContext|DurableObject|D1Database|KVNamespace|R2Bucket|Fetcher)\b|caches\.default\b/;
const UTIL_DIR_RE = /(?:^|\/)(?:scripts|tools|ui-review)\//;
const STMT_KW = new Set(['export', 'import', 'let', 'const', 'var', 'function', 'async', 'class', 'interface', 'type', 'declare', 'enum', 'if', 'for', 'while', 'do', 'try', 'switch', 'return', 'throw']);
const PROMISE_NAMES = new Set(['Promise', 'PromiseLike']);
const PROMISE_STATICS = new Set(['resolve', 'reject', 'all', 'allSettled', 'race', 'any', 'try', 'withResolvers']);
const PROMISE_METHODS = new Set(['then', 'catch', 'finally']);
const COLLECTIONS = new Set(['Map', 'WeakMap', 'Set']);
const OPEN_TO_CLOSE = new Map([['{', '}'], ['(', ')'], ['[', ']'], ['<', '>']]);
const CLOSE_SET = new Set(['}', ')', ']', '>']);

function lineOf(source: string, offset: number): number {
  let line = 1;
  for (let i = 0; i < offset; i++) if (source.charCodeAt(i) === 10) line++;
  return line;
}

function skipBalanced(tokens: SourceToken[], start: number, open: string, close: string): number {
  let depth = 0;
  for (let i = start; i < tokens.length; i++) {
    if (tokens[i].kind !== 'punct') continue;
    if (tokens[i].value === open) depth++;
    else if (tokens[i].value === close && --depth === 0) return i + 1;
  }
  return tokens.length;
}

function stepDepth(d: [number, number, number], tok: SourceToken): void {
  if (tok.kind !== 'punct') return;
  if (tok.value === '{') d[0]++;
  else if (tok.value === '}') d[0]--;
  else if (tok.value === '(') d[1]++;
  else if (tok.value === ')') d[1]--;
  else if (tok.value === '[') d[2]++;
  else if (tok.value === ']') d[2]--;
}

function findWranglerScopes(root: string, config: LintContext['config']): {hasRootWrangler: boolean; workerSubdirs: Set<string>} {
  let hasRootWrangler = readdirSync(root, {withFileTypes: true}).some(e => e.isFile() && WRANGLER_FILE_RE.test(e.name));
  const workerSubdirs = new Set<string>();
  for (const file of walkFiles(root, config.sourceRoots, config.excludeDirs)) {
    if (!WRANGLER_FILE_RE.test(file.slice(file.lastIndexOf('/') + 1)) || TEST_FILE_RE.test(file)) continue;
    const dir = dirname(file);
    if (dir === '.') hasRootWrangler = true;
    else workerSubdirs.add(dir);
  }
  return {hasRootWrangler, workerSubdirs};
}

function isWorkerFile(file: string, source: string, hasRootWrangler: boolean, workerSubdirs: Set<string>): boolean {
  const ext = extname(file);
  if ((ext === '.tsx' || ext === '.jsx') && !source.includes('cloudflare:workers')) return false;
  if (SUPABASE_FUNC_RE.test(file) && !source.includes('cloudflare:workers')) return false;
  if (UTIL_DIR_RE.test(file) && !WORKER_SIGNAL_RE.test(source)) return false;
  for (const dir of workerSubdirs) {
    if (!file.startsWith(dir + '/')) continue;
    const rel = file.slice(dir.length + 1);
    // A Wrangler config in a frontend dir (e.g. web/wrangler.jsonc) deploys a SPA; only its Worker subdirs run on CF Workers.
    if (FRONTEND_DIR_RE.test(dir + '/')) {
      if (WORKER_DIR_RE.test(rel)) return true;
      continue;
    }
    if (!FRONTEND_DIR_RE.test(rel)) return true;
  }
  if (hasRootWrangler && !FRONTEND_DIR_RE.test(file)) return true;
  if (WORKER_DIR_RE.test(file) && !/(?:^|\/)(?:components|hooks|stories)\//.test(file)) return true;
  return WORKER_SIGNAL_RE.test(source) && !FRONTEND_DIR_RE.test(file);
}

function hasModulePromiseType(tokens: SourceToken[]): boolean {
  const stack = [{afterArrow: false}];
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i];
    const top = stack[stack.length - 1];
    if (t.kind === 'punct') {
      if (OPEN_TO_CLOSE.has(t.value)) stack.push({afterArrow: false});
      else if (CLOSE_SET.has(t.value) && stack.length > 1) stack.pop();
      else if (t.value === '=>' || (t.value === ':' && tokens[i - 1]?.value === ')')) top.afterArrow = true;
      else if (t.value === ',' || t.value === ';') top.afterArrow = false;
      continue;
    }
    if (t.kind === 'word' && PROMISE_NAMES.has(t.value) && !top.afterArrow &&
        !['.', '?.'].includes(tokens[i - 1]?.value ?? '') && tokens[i + 1]?.value !== ':') return true;
  }
  return false;
}

function findStatementEnd(source: string, tokens: SourceToken[], start: number): number {
  const d: [number, number, number] = [0, 0, 0];
  for (let i = start; i < tokens.length; i++) {
    const t = tokens[i];
    if (!d[0] && !d[1] && !d[2]) {
      if (t.kind === 'punct' && t.value === ';') return i + 1;
      if (i > start && t.kind === 'word' && STMT_KW.has(t.value) && source.slice(tokens[i - 1].offset, t.offset).includes('\n')) return i;
    }
    stepDepth(d, t);
  }
  return tokens.length;
}

function startsWithFunction(init: SourceToken[]): boolean {
  const first = init[0];
  if (!first) return false;
  if (first.kind === 'word' && (first.value === 'async' || first.value === 'function' || init[1]?.value === '=>')) return true;
  if (first.kind === 'punct' && (first.value === '(' || first.value === '<')) {
    let paren = 0;
    let angle = 0;
    for (let i = 0; i < init.length; i++) {
      const t = init[i];
      if (t.kind === 'punct') {
        if (t.value === '(') paren++;
        else if (t.value === ')') paren--;
        else if (t.value === '<' && !paren) angle++;
        else if (t.value === '>' && !paren) angle--;
        else if (t.value === '=>' && !paren && !angle) return true;
        else if (t.value === ';' && !paren && !angle) return false;
      }
      if (i > 0 && !paren && !angle && init[i - 1].value !== ')' && first.value === '(' && t.value !== ':') return false;
    }
  }
  return false;
}

function skipArrowBody(tokens: SourceToken[], bodyIdx: number): number {
  if (tokens[bodyIdx]?.value === '{') return skipBalanced(tokens, bodyIdx, '{', '}') - 1;
  let k = bodyIdx;
  while (k < tokens.length && !([',', ';', '}'].includes(tokens[k].value))) k++;
  return k - 1;
}

function findInitPromiseIssue(init: SourceToken[]): string | null {
  if (startsWithFunction(init)) return null;
  for (let i = 0; i < init.length; i++) {
    const t = init[i];
    if (t.kind === 'word' && (t.value === 'function' || t.value === 'async')) {
      let j = i + 1;
      if (init[j]?.value === 'function') j++;
      if (init[j]?.value === '*') j++;
      if (init[j]?.kind === 'word') j++;
      if (init[j]?.value === '<') j = skipBalanced(init, j, '<', '>');
      if (init[j]?.value === '(') j = skipBalanced(init, j, '(', ')');
      if (init[j]?.value === ':') while (j < init.length && init[j].value !== '{' && init[j].value !== '=>') j++;
      if (init[j]?.value === '=>') j++;
      if (init[j]?.value === '{') { i = skipBalanced(init, j, '{', '}') - 1; continue; }
    }
    if (t.kind === 'punct' && t.value === '(') {
      let j = skipBalanced(init, i, '(', ')');
      if (init[j]?.value === ':') while (j < init.length && !(['=>', '{', ';', ','].includes(init[j].value))) j++;
      if (init[j]?.value === '=>') { i = skipArrowBody(init, j + 1); continue; }
    }
    if (t.kind === 'word' && init[i + 1]?.value === '=>') { i = skipArrowBody(init, i + 2); continue; }
    if (t.kind === 'word' && t.value === 'new') {
      const ctor = init[i + 1];
      if (ctor?.kind === 'word' && ctor.value === 'Promise') {
        const after = init[i + 2]?.value === '<' ? skipBalanced(init, i + 2, '<', '>') : i + 2;
        if (init[after]?.value === '(') return 'new Promise(...) at module scope';
      }
      if (ctor?.kind === 'word' && COLLECTIONS.has(ctor.value) && init[i + 2]?.value === '<') {
        const end = skipBalanced(init, i + 2, '<', '>');
        if (hasModulePromiseType(init.slice(i + 3, end - 1))) return `new ${ctor.value}<..., Promise<...>> at module scope`;
        i = end - 1;
      }
      continue;
    }
    if (t.kind === 'word' && t.value === 'Promise' && init[i + 1]?.value === '.' && PROMISE_STATICS.has(init[i + 2]?.value ?? '')) {
      return `Promise.${init[i + 2].value}(...) at module scope`;
    }
    if (t.kind === 'word' && t.value === 'fetch' && init[i + 1]?.value === '(' && !['.', '?.'].includes(init[i - 1]?.value ?? '')) {
      return 'fetch(...) called at module scope';
    }
  }
  return null;
}

function collectParamNames(tokens: SourceToken[], openParen: number): string[] {
  const names: string[] = [];
  const end = skipBalanced(tokens, openParen, '(', ')');
  let depth = 0;
  for (let i = openParen + 1; i < end - 1; i++) {
    const t = tokens[i];
    if (t.kind === 'punct') {
      if (OPEN_TO_CLOSE.has(t.value)) depth++;
      else if (CLOSE_SET.has(t.value)) depth--;
      continue;
    }
    if (!depth && t.kind === 'word' && (!tokens[i - 1] || [',', '(', '...'].includes(tokens[i - 1].value)) &&
        (!tokens[i + 1] || [':', ',', '=', ')', '?'].includes(tokens[i + 1].value))) names.push(t.value);
  }
  return names;
}

function findUntypedPromiseUsages(tokens: SourceToken[], candidates: Map<string, number>): Map<string, string> {
  const hits = new Map<string, string>();
  if (!candidates.size) return hits;
  const scopeStack: Set<string>[] = [];
  let pending = new Set<string>();
  const shadowed = (name: string) => scopeStack.some(s => s.has(name));
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i];
    if (t.kind === 'punct' && t.value === '{') { scopeStack.push(pending); pending = new Set(); continue; }
    if (t.kind === 'punct' && t.value === '}') { scopeStack.pop(); continue; }
    if (scopeStack.length && t.kind === 'word') {
      if (['let', 'const', 'var', 'function'].includes(t.value) && tokens[i + 1]?.kind === 'word') scopeStack.at(-1)!.add(tokens[i + 1].value);
      if (t.value === 'catch' && tokens[i + 1]?.value === '(' && tokens[i + 2]?.kind === 'word') pending.add(tokens[i + 2].value);
    }
    if (t.kind === 'punct' && t.value === '(') {
      const after = skipBalanced(tokens, i, '(', ')');
      if (tokens[i - 1]?.value === 'function' || tokens[i - 2]?.value === 'function' || tokens[after]?.value === '=>' || tokens[after]?.value === '{') {
        for (const p of collectParamNames(tokens, i)) pending.add(p);
      }
    }
    if (t.kind === 'word' && t.value === 'await' && tokens[i + 1]?.kind === 'word') {
      const name = tokens[i + 1].value;
      if (candidates.has(name) && !shadowed(name) && (!tokens[i + 2] || !['.', '?.', '('].includes(tokens[i + 2].value))) hits.set(name, `await ${name}`);
    }
    if (t.kind === 'word' && candidates.has(t.value) && !shadowed(t.value) &&
        ['.', '?.'].includes(tokens[i + 1]?.value ?? '') && PROMISE_METHODS.has(tokens[i + 2]?.value ?? '') && tokens[i + 3]?.value === '(') {
      hits.set(t.value, `${t.value}${tokens[i + 1].value}${tokens[i + 2].value}(...)`);
    }
  }
  return hits;
}

const violation = (file: string, line: number, detail: string): HarnessViolation => ({
  rule: 'cf-worker-promise-safety',
  file: `${file}:${line}`,
  message: `Module-scope Promise in Cloudflare Worker (${detail}) breaks under handle_cross_request_promise_resolution and triggers HTTP 500.`,
  fix: 'Store only plain serializable data in module-level caches; use caches.default, KV, or a Durable Object instead of sharing a Promise across requests.',
});

export function checkCfWorkerPromiseSafety({root, config, codeFiles}: LintContext): HarnessViolation[] {
  const {hasRootWrangler, workerSubdirs} = findWranglerScopes(root, config);
  const violations: HarnessViolation[] = [];
  for (const file of codeFiles) {
    if (!scriptExtensions.has(extname(file)) || TEST_FILE_RE.test(file)) continue;
    const abs = join(root, file);
    if (!lstatSync(abs).isFile()) continue;
    const source = readFileSync(abs, 'utf8');
    if (!isWorkerFile(file, source, hasRootWrangler, workerSubdirs)) continue;

    const tokens = tokenize(source);
    const untypedLets = new Map<string, number>();
    const d: [number, number, number] = [0, 0, 0];
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];
      if (!d[0] && !d[1] && !d[2] && t.kind === 'word' && ['let', 'const', 'var'].includes(t.value) &&
          tokens[i - 1]?.value !== 'declare' && !['.', '?.'].includes(tokens[i - 1]?.value ?? '')) {
        const end = findStatementEnd(source, tokens, i + 1);
        const nameTok = tokens[i + 1];
        if (!nameTok) continue;
        let colon = -1;
        let eq = -1;
        const inner: [number, number, number] = [0, 0, 0];
        for (let j = i + 1; j < end; j++) {
          const cur = tokens[j];
          if (!inner[0] && !inner[1] && !inner[2] && cur.kind === 'punct') {
            if (cur.value === ':' && colon < 0 && eq < 0) colon = j;
            else if (cur.value === '=' && eq < 0) eq = j;
          }
          stepDepth(inner, cur);
        }
        const label = nameTok.kind === 'word' ? nameTok.value : 'declaration';
        const line = lineOf(source, nameTok.offset);
        if (colon >= 0 && hasModulePromiseType(tokens.slice(colon + 1, eq >= 0 ? eq : end))) {
          violations.push(violation(file, line, `${label} typed with Promise`));
        } else if (eq >= 0) {
          const init = tokens.slice(eq + 1, end);
          const issue = findInitPromiseIssue(init);
          if (issue) violations.push(violation(file, line, `${label}: ${issue}`));
          else if (colon < 0 && t.value !== 'const' && nameTok.kind === 'word' &&
              (init.length === 1 || (init.length === 2 && init[1].value === ';')) &&
              init[0]?.kind === 'word' && ['null', 'undefined'].includes(init[0].value)) untypedLets.set(nameTok.value, nameTok.offset);
        } else if (colon < 0 && t.value !== 'const' && nameTok.kind === 'word') untypedLets.set(nameTok.value, nameTok.offset);
        i = end - 1;
        continue;
      }
      stepDepth(d, t);
    }
    for (const [name, usage] of findUntypedPromiseUsages(tokens, untypedLets)) {
      violations.push(violation(file, lineOf(source, untypedLets.get(name)!), `${name} used as Promise via ${usage}`));
    }
  }
  return violations;
}
