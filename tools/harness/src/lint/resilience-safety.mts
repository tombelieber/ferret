import {lstatSync, readFileSync} from 'node:fs';
import {extname, join} from 'node:path';
import {scriptExtensions} from './files.mts';
import {tokenize} from './source-tokens.mts';
import type {HarnessViolation, LintContext} from './types.mts';

const TEST_FILE_RE = /(?:^|\/)(?:__tests__\/|.*\.(?:test|spec)\.[^.]+$)/;
const ERR_IDENT_RE = /^(?:e|err|error|cause|raw)$/;

export function checkResilienceSafety({root, codeFiles}: LintContext): HarnessViolation[] {
  const files = codeFiles.filter(file => scriptExtensions.has(extname(file)) && !TEST_FILE_RE.test(file));
  const violations: HarnessViolation[] = [];
  const webauthnImporters: Array<{file: string; line: number}> = [];
  let hasPassthroughUnwrap = false;

  for (const file of files) {
    const path = join(root, file);
    if (!lstatSync(path).isFile()) continue;
    const source = readFileSync(path, 'utf8');
    if (source.includes('ERROR_PASSTHROUGH_SEE_CAUSE_PROPERTY')) hasPassthroughUnwrap = true;
    const checkCode = source.includes('.code') && source.includes('.name');
    const checkWebAuthn = source.includes('@simplewebauthn/browser');
    if (!checkCode && !checkWebAuthn) continue;

    const tokens = tokenize(source);
    if (checkWebAuthn && /\b(?:startRegistration|startAuthentication)\b/.test(source)) {
      const idx = tokens.findIndex(t => t.kind === 'string' && t.value.includes('@simplewebauthn/browser'));
      if (idx >= 0) {
        const line = source.slice(0, tokens[idx].offset).split('\n').length;
        webauthnImporters.push({file, line});
      }
    }

    if (!checkCode) continue;
    const readMember = (start: number): {ident: string; prop: string; next: number} | null => {
      const ident = tokens[start];
      if (!ident || ident.kind !== 'word' || !ERR_IDENT_RE.test(ident.value)) return null;
      let j = start + 1;
      if (tokens[j]?.kind === 'punct' && tokens[j].value === '?' && tokens[j + 1]?.kind === 'punct' && tokens[j + 1].value === '.') j += 2;
      else if (tokens[j]?.kind === 'punct' && (tokens[j].value === '.' || tokens[j].value === '?.')) j += 1;
      else return null;
      const prop = tokens[j];
      if (!prop || prop.kind !== 'word') return null;
      return {ident: ident.value, prop: prop.value, next: j + 1};
    };
    for (let i = 0; i < tokens.length - 4; i++) {
      const left = readMember(i);
      if (!left || left.prop !== 'code') continue;
      let k = left.next;
      if (tokens[k]?.kind === 'punct' && tokens[k].value === '|' && tokens[k + 1]?.kind === 'punct' && tokens[k + 1].value === '|') k += 2;
      else if (tokens[k]?.kind === 'punct' && tokens[k].value === '||') k += 1;
      else continue;
      const right = readMember(k);
      if (!right || right.prop !== 'name') continue;

      const line = source.slice(0, tokens[i].offset).split('\n').length;
      violations.push({
        rule: 'resilience-safety',
        file: `${file}:${line}`,
        message: 'Bare error?.code || error?.name lets numeric DOMException.code (e.g. 9) short-circuit .name and get stripped to null by analytics.',
        fix: "Check typeof error?.code === 'string' before preferring .code, or unwrap through a helper before logging or displaying error messages.",
      });
    }
  }

  if (webauthnImporters.length && !hasPassthroughUnwrap) {
    const first = webauthnImporters[0];
    violations.push({
      rule: 'resilience-safety',
      file: `${first.file}:${first.line}`,
      message: '@simplewebauthn/browser is used without handling ERROR_PASSTHROUGH_SEE_CAUSE_PROPERTY.',
      fix: 'Unwrap error.cause when error.code === ERROR_PASSTHROUGH_SEE_CAUSE_PROPERTY so cancelled/blocked Passkeys do not fall back to generic network error messages.',
    });
  }

  return violations;
}
