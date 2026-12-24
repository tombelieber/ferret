#!/usr/bin/env node
import {join} from 'node:path';
import {createWorktree} from './harness/src/worktree.mts';

try {
  const plan = createWorktree(process.argv.slice(2), process.cwd());
  if (plan.json) {
    console.log(JSON.stringify(plan, null, 2));
  } else {
    const prefix = plan.dryRun ? '[dry-run] ' : '';
    console.log(`${prefix}Worktree ${plan.branch}: ${plan.targetDir}`);
    console.log(`  CARGO_TARGET_DIR=${join(plan.targetDir, 'target')}`);
    console.log(`  Isolate logs with: --log-dir ${join(plan.targetDir, '.ferret-logs')}`);
  }
} catch (error) {
  console.error(`[worktree-new] ${(error as Error).message}`);
  process.exitCode = 1;
}
