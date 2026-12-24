import {existsSync, lstatSync, readdirSync, readFileSync} from 'node:fs';
import {join} from 'node:path';
import type {HarnessViolation, LintContext} from './types.mts';

const LEFTHOOK_FILES = [
  'lefthook.yml',
  'lefthook.yaml',
  '.lefthook.yml',
  '.lefthook.yaml',
  'lefthook-local.yml',
  'lefthook-local.yaml',
];

const HOOK_DIRS = ['.githooks', '.husky'];
const SKIP_HOOK_FILE_RE = /\.(?:sample|old)$/i;

const RISKY_COMMANDS: ReadonlyArray<{pattern: RegExp; label: string}> = [
  {pattern: /\bcargo(?:\s+|-)(?:deny|audit)\b/, label: 'cargo deny/audit'},
  {pattern: /\bcargo\s+(?:test|nextest)\b/, label: 'cargo test/nextest'},
  {pattern: /\bgit\s+(?:clone|init)\b/, label: 'git clone/init'},
  {pattern: /\bgit\s+-C\s+(?:["']?(?:\/tmp|\$TMPDIR|\$\{TMPDIR\}|~|\$HOME|\$\{HOME\}))/, label: 'git -C <external dir>'},
];

const UNSET_GIT_DIR_RE = /\bunset\b[^\n#]*\bGIT_DIR\b/;
const ENV_UNSET_GIT_DIR_RE = /\benv\b[^\n#]*-u\s+GIT_DIR\b/;

const FIX_MESSAGE = 'Add "unset GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_PREFIX" before this command in the hook (or wrap with env -u GIT_DIR ...).';

function makeViolation(relPath: string, line: number, label: string): HarnessViolation {
  return {
    rule: 'git-hook-env-safety',
    file: `${relPath}:${line}`,
    message: `Running ${label} inside a Git hook without unsetting GIT_DIR leaks the parent hook repository into external or temporary Git operations (risking corrupted caches like ~/.cargo/advisory-dbs/ or resetting linked worktree HEAD).`,
    fix: FIX_MESSAGE,
  };
}

function stripShellComment(line: string): string {
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (ch === '\\' && quote !== "'" && i + 1 < line.length) {
      i++;
      continue;
    }
    if (quote) {
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      continue;
    }
    if (ch === '#' && (i === 0 || /\s/.test(line[i - 1]))) {
      return line.slice(0, i);
    }
  }
  return line;
}

function leadingSpaces(line: string): number {
  let n = 0;
  while (n < line.length && line[n] === ' ') n++;
  return n;
}

function findRiskyMatch(code: string): {index: number; label: string} | null {
  for (const entry of RISKY_COMMANDS) {
    const match = entry.pattern.exec(code);
    if (match) return {index: match.index, label: entry.label};
  }
  return null;
}

function hasInlineEnvScrub(code: string, beforeIndex: number): boolean {
  const prefix = code.slice(0, beforeIndex);
  return ENV_UNSET_GIT_DIR_RE.test(prefix) || UNSET_GIT_DIR_RE.test(prefix);
}

function scanShellLines(relPath: string, entries: ReadonlyArray<{lineNo: number; text: string}>): HarnessViolation[] {
  const violations: HarnessViolation[] = [];
  let scrubbed = false;
  for (const {lineNo, text} of entries) {
    const code = stripShellComment(text).trim();
    if (!code) continue;
    if (UNSET_GIT_DIR_RE.test(code)) {
      const risky = findRiskyMatch(code);
      if (!risky) {
        scrubbed = true;
        continue;
      }
      if (hasInlineEnvScrub(code, risky.index)) {
        scrubbed = true;
        continue;
      }
      violations.push(makeViolation(relPath, lineNo, risky.label));
      scrubbed = true;
      continue;
    }
    const risky = findRiskyMatch(code);
    if (risky && !scrubbed && !hasInlineEnvScrub(code, risky.index)) {
      violations.push(makeViolation(relPath, lineNo, risky.label));
    }
  }
  return violations;
}

function parseLefthookYaml(relPath: string, source: string): HarnessViolation[] {
  const lines = source.split(/\r?\n/);
  const violations: HarnessViolation[] = [];

  let inCommands = false;
  let commandsIndent = -1;
  let commandIndent = -1;
  let currentRunLines: Array<{lineNo: number; text: string}> | null = null;
  let currentRunIndent = -1;

  const flushRun = () => {
    if (currentRunLines && currentRunLines.length > 0) {
      violations.push(...scanShellLines(relPath, currentRunLines));
    }
    currentRunLines = null;
    currentRunIndent = -1;
  };

  for (let idx = 0; idx < lines.length; idx++) {
    const raw = lines[idx];
    const trimmed = raw.trim();
    const indent = leadingSpaces(raw);

    if (currentRunLines !== null && currentRunIndent >= 0) {
      if (!trimmed || indent > currentRunIndent) {
        currentRunLines.push({lineNo: idx + 1, text: trimmed});
        continue;
      }
      flushRun();
    }

    if (!trimmed || trimmed.startsWith('#')) continue;

    if (indent === 0 && /^[A-Za-z0-9_.-]+\s*:/.test(trimmed)) {
      inCommands = false;
      commandsIndent = -1;
      commandIndent = -1;
      continue;
    }

    if (/^commands\s*:/.test(trimmed)) {
      inCommands = true;
      commandsIndent = indent;
      commandIndent = -1;
      continue;
    }

    if (!inCommands) continue;

    if (indent <= commandsIndent) {
      inCommands = false;
      commandsIndent = -1;
      commandIndent = -1;
      continue;
    }

    if (commandIndent < 0 || indent < commandIndent) {
      if (/^[A-Za-z0-9_.-]+\s*:/.test(trimmed)) {
        commandIndent = indent;
      }
      continue;
    }

    if (indent === commandIndent && /^[A-Za-z0-9_.-]+\s*:/.test(trimmed)) {
      continue;
    }

    const runMatch = /^run\s*:\s*(.*)$/.exec(trimmed);
    if (!runMatch) continue;
    const rhs = runMatch[1].trim();
    if (/^[|>][+-]?\d*$/.test(rhs)) {
      currentRunLines = [];
      currentRunIndent = indent;
    } else if (rhs) {
      const unquoted = (rhs.startsWith('"') && rhs.endsWith('"')) || (rhs.startsWith("'") && rhs.endsWith("'"))
        ? rhs.slice(1, -1)
        : rhs;
      violations.push(...scanShellLines(relPath, [{lineNo: idx + 1, text: unquoted}]));
    }
  }

  flushRun();
  return violations;
}

export function checkGitHookEnvSafety({root}: LintContext): HarnessViolation[] {
  const violations: HarnessViolation[] = [];

  for (const rel of LEFTHOOK_FILES) {
    const abs = join(root, rel);
    if (!existsSync(abs)) continue;
    const stat = lstatSync(abs, {throwIfNoEntry: false});
    if (!stat?.isFile()) continue;
    violations.push(...parseLefthookYaml(rel, readFileSync(abs, 'utf8')));
  }

  for (const dir of HOOK_DIRS) {
    const absDir = join(root, dir);
    if (!existsSync(absDir)) continue;
    const dirStat = lstatSync(absDir, {throwIfNoEntry: false});
    if (!dirStat?.isDirectory()) continue;
    for (const entry of readdirSync(absDir, {withFileTypes: true})) {
      if (entry.name === '_' || !entry.isFile() || SKIP_HOOK_FILE_RE.test(entry.name)) continue;
      const rel = `${dir}/${entry.name}`;
      const abs = join(absDir, entry.name);
      const source = readFileSync(abs, 'utf8');
      const lines = source.split(/\r?\n/).map((text, idx) => ({lineNo: idx + 1, text}));
      violations.push(...scanShellLines(rel, lines));
    }
  }

  return violations;
}
