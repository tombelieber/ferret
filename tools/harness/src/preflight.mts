import {spawnSync} from 'node:child_process';

export const DEFAULT_DOCKER_PROBE_TIMEOUT_MS = 3000;

export interface DockerProbeRunResult {
  status: number | null;
  stdout?: string;
  stderr?: string;
  error?: NodeJS.ErrnoException;
  signal?: NodeJS.Signals | null;
}

export type DockerProbeRunner = (
  file: string,
  args: readonly string[],
  options: {timeout: number},
) => DockerProbeRunResult;

export interface DockerProbeOptions {
  timeoutMs?: number;
  runner?: DockerProbeRunner;
}

export interface DockerProbeResult {
  ok: boolean;
  serverVersion?: string;
  reason?: string;
  fix?: string;
}

export interface PrerequisiteCheck {
  name: string;
  ok: boolean;
  detail?: string;
  reason?: string;
  fix?: string;
}

export interface PreflightReport {
  ok: boolean;
  checks: PrerequisiteCheck[];
}

export interface AssertPrerequisitesOptions {
  docker?: boolean;
  dockerTimeoutMs?: number;
  probeDocker?: (options?: DockerProbeOptions) => DockerProbeResult;
  runner?: DockerProbeRunner;
}

const dockerProbeArgs = ['info', '--format', '{{.ServerVersion}}'] as const;

const defaultDockerRunner: DockerProbeRunner = (file, args, {timeout}) =>
  spawnSync(file, [...args], {encoding: 'utf8', timeout, stdio: ['ignore', 'pipe', 'pipe']});

function dockerErrorResult(error: NodeJS.ErrnoException, timeoutMs: number): DockerProbeResult {
  if (error.code === 'ENOENT') {
    return {
      ok: false,
      reason: 'Docker CLI ("docker") was not found on PATH.',
      fix: 'Install Docker (OrbStack, Colima, or Docker Desktop) and ensure "docker" is on PATH.',
    };
  }
  if (error.code === 'ETIMEDOUT') {
    return {
      ok: false,
      reason: `Docker daemon probe timed out after ${timeoutMs}ms.`,
      fix: 'Start the Docker daemon and verify "docker info" responds.',
    };
  }
  return {
    ok: false,
    reason: `Docker daemon probe failed: ${error.message}`,
    fix: 'Verify Docker is installed and its daemon is running.',
  };
}

export function probeDockerDaemon(options: DockerProbeOptions = {}): DockerProbeResult {
  const rawTimeout = options.timeoutMs ?? DEFAULT_DOCKER_PROBE_TIMEOUT_MS;
  const timeoutMs = Number.isFinite(rawTimeout) && rawTimeout >= 1 ? Math.floor(rawTimeout) : DEFAULT_DOCKER_PROBE_TIMEOUT_MS;
  const runner = options.runner ?? defaultDockerRunner;
  let result: DockerProbeRunResult;
  try {
    result = runner('docker', dockerProbeArgs, {timeout: timeoutMs});
  } catch (error) {
    return dockerErrorResult(error as NodeJS.ErrnoException, timeoutMs);
  }
  if (result.error) return dockerErrorResult(result.error, timeoutMs);
  if (result.status !== 0) {
    const firstLine = (result.stderr || result.stdout || '').trim().split(/\r?\n/, 1)[0]?.trim();
    const reason = firstLine
      ? `Docker daemon is not reachable: ${firstLine}`
      : result.signal
        ? `Docker daemon probe terminated by ${result.signal}.`
        : `Docker daemon is not reachable (exit ${result.status ?? 'unknown'}).`;
    return {ok: false, reason, fix: 'Start the Docker daemon and verify "docker info" succeeds.'};
  }
  const serverVersion = (result.stdout ?? '').trim();
  if (!serverVersion) {
    return {
      ok: false,
      reason: 'Docker daemon returned an empty ServerVersion.',
      fix: 'Restart the Docker daemon and verify "docker info" reports a server version.',
    };
  }
  return {ok: true, serverVersion};
}

export function checkPrerequisites(options: AssertPrerequisitesOptions = {}): PreflightReport {
  const checks: PrerequisiteCheck[] = [];
  if (options.docker) {
    const probe = options.probeDocker
      ? options.probeDocker({timeoutMs: options.dockerTimeoutMs, runner: options.runner})
      : probeDockerDaemon({timeoutMs: options.dockerTimeoutMs, runner: options.runner});
    checks.push({
      name: 'docker',
      ok: probe.ok,
      ...(probe.serverVersion ? {detail: `Docker daemon ${probe.serverVersion}`} : {}),
      ...(probe.reason ? {reason: probe.reason} : {}),
      ...(probe.fix ? {fix: probe.fix} : {}),
    });
  }
  return {ok: checks.every(check => check.ok), checks};
}

export function assertPrerequisites(options: AssertPrerequisitesOptions = {}): PreflightReport {
  const report = checkPrerequisites(options);
  if (!report.ok) {
    const details = report.checks
      .filter(check => !check.ok)
      .map(check => `[preflight:${check.name}] ${check.reason ?? 'Prerequisite check failed.'}${check.fix ? ` (${check.fix})` : ''}`);
    throw new Error(`Prerequisite check failed:\n${details.join('\n')}`);
  }
  return report;
}
