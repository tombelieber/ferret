import {existsSync, readdirSync, statSync} from 'node:fs';
import {join} from 'node:path';
import {loadHarnessConfig} from './config.mts';
import {tryGit} from './git.mts';
import {runtimeInputs, version} from './inputs.mts';
import {PERF_LOG_BLOAT_WARN_BYTES, perfLogPath, resolveGitCommonDir} from './perf.mts';
import {
  checkPrerequisites,
  type DockerProbeOptions,
  type DockerProbeResult,
  type DockerProbeRunner,
  type PreflightReport,
} from './preflight.mts';
import {readValidReceipt} from './receipt.mts';

export interface DiagnoseOptions {
  perfLogWarnBytes?: number;
  probeDocker?: (options?: DockerProbeOptions) => DockerProbeResult;
  dockerRunner?: DockerProbeRunner;
}

function findBloatedPerfLogs(root: string, maxBytes: number): {path: string; bytes: number}[] {
  const primary = perfLogPath(root);
  const candidates = new Set<string>([primary]);
  const commonDir = resolveGitCommonDir(root);
  try {
    for (const name of readdirSync(commonDir)) {
      if (name.endsWith('-perf.jsonl') || name.endsWith('-perf-log.jsonl')) {
        candidates.add(join(commonDir, name));
      }
    }
  } catch {}
  const bloated: {path: string; bytes: number}[] = [];
  for (const file of [...candidates].sort()) {
    const stat = statSync(file, {throwIfNoEntry: false});
    if (stat?.isFile() && stat.size > maxBytes) bloated.push({path: file, bytes: stat.size});
  }
  return bloated;
}

export function diagnose(root: string, options: DiagnoseOptions = {}) {
  const config = loadHarnessConfig(root);
  const issues: string[] = [];
  const head = tryGit(root, ['rev-parse', '--verify', 'HEAD'])?.trim();
  if (!head) issues.push('Create an initial Git commit to enable verification receipts.');
  if (!config.commands.test && !config.commands.typecheck) {
    issues.push('Only lint is enabled. Add a test or typecheck script to package.json.');
  }
  try { runtimeInputs(root, config); } catch (error) {
    issues.push((error as Error).message + ' Check cache.files, cache.tools and PATH.');
  }
  const warnBytes = options.perfLogWarnBytes ?? PERF_LOG_BLOAT_WARN_BYTES;
  const logPath = perfLogPath(root);
  const logStat = statSync(logPath, {throwIfNoEntry: false});
  const logBytes = logStat?.isFile() ? logStat.size : 0;
  for (const bloated of findBloatedPerfLogs(root, warnBytes)) {
    const sizeMb = (bloated.bytes / (1024 * 1024)).toFixed(1);
    const limitMb = (warnBytes / (1024 * 1024)).toFixed(1);
    issues.push(`Perf log ${bloated.path} is ${sizeMb} MB (exceeds ${limitMb} MB threshold). Run a check or rotatePerfLog() to compact it.`);
  }
  let prerequisites: PreflightReport | undefined;
  if (config.prerequisites.docker) {
    prerequisites = checkPrerequisites({
      docker: true,
      dockerTimeoutMs: config.prerequisites.dockerTimeoutMs,
      probeDocker: options.probeDocker,
      runner: options.dockerRunner,
    });
    for (const check of prerequisites.checks) {
      if (!check.ok) {
        issues.push(`Prerequisite "${check.name}" failed: ${check.reason ?? 'unavailable.'}${check.fix ? ` ${check.fix}` : ''}`);
      }
    }
  }
  const receipt = readValidReceipt(root);
  return {
    version, head, packageManager: config.packageManager, configured: existsSync(join(root, 'harness.config.json')),
    checks: ['lint', ...(['typecheck', 'test'] as const).filter(key => config.commands[key])],
    receipt: receipt ? {head: receipt.head, checks: receipt.checks, createdAtMs: receipt.createdAtMs} : null,
    perfLog: {path: logPath, bytes: logBytes},
    ...(prerequisites ? {prerequisites} : {}),
    issues,
  };
}
