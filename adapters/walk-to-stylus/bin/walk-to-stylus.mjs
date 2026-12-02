#!/usr/bin/env node
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname } from 'node:path';
import {
  VALID_COORDS,
  VALID_OFF_WINDOW_POLICIES,
  VALID_REFUSED_POLICIES,
  WalkProjectionError,
  formatPointerEventsJsonl,
  parseWalkJsonl,
  projectWalk,
} from '../src/project.mjs';

const HELP_TEXT = `walk-to-stylus - Project unity-editor-simulator walk.jsonl ticks into stylus PointerEvent JSONL.

Usage:
  walk-to-stylus [OPTIONS] [INPUT]

Arguments:
  INPUT                         Path to walk.jsonl file, or '-' / omitted to read stdin.

Options:
  --step-duration <seconds>     Positive finite seconds per tick (default: 0.5)
  --coords <pixels|normalized>  Output coordinate space (default: pixels)
  --refused <skip|move_only>    Policy for refused pointer ticks (default: skip)
  --refused-policy <policy>     Alias for --refused
  --off-window <skip|clamp>     Policy for out-of-frame coordinates (default: skip)
  --off-window-policy <policy>  Alias for --off-window
  --out <path>                  Write PointerEvent JSONL to file instead of stdout
  --report <path>               Write JSON projection report ({ eventCount, skipped, warnings })
  -h, --help                    Show this help message and exit 0

Exit codes:
  0  Success
  1  Walk tick or projection validation error
  2  CLI argument or I/O error
`;

function parseCliArgs(argv) {
  let stepDuration = 0.5;
  let coords = 'pixels';
  let refusedPolicy = 'skip';
  let offWindowPolicy = 'skip';
  let inputPath = null;
  let outPath = null;
  let reportPath = null;
  let help = false;

  const takeValue = (idx, flag) => {
    if (idx + 1 >= argv.length) {
      throw new Error(`Missing value for flag '${flag}'.`);
    }
    return argv[idx + 1];
  };

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '-h' || arg === '--help') {
      help = true;
      continue;
    }
    if (arg === '--step-duration') {
      const raw = takeValue(i, arg);
      i++;
      const parsed = Number(raw);
      if (!Number.isFinite(parsed) || parsed <= 0) {
        throw new Error(`Invalid --step-duration '${raw}': expected positive finite number.`);
      }
      stepDuration = parsed;
      continue;
    }
    if (arg === '--coords') {
      const raw = takeValue(i, arg);
      i++;
      if (!VALID_COORDS.includes(raw)) {
        throw new Error(`Invalid --coords '${raw}': expected one of ${VALID_COORDS.join(', ')}.`);
      }
      coords = raw;
      continue;
    }
    if (arg === '--refused' || arg === '--refused-policy') {
      const raw = takeValue(i, arg);
      i++;
      if (!VALID_REFUSED_POLICIES.includes(raw)) {
        throw new Error(`Invalid ${arg} '${raw}': expected one of ${VALID_REFUSED_POLICIES.join(', ')}.`);
      }
      refusedPolicy = raw;
      continue;
    }
    if (arg === '--off-window' || arg === '--off-window-policy') {
      const raw = takeValue(i, arg);
      i++;
      if (!VALID_OFF_WINDOW_POLICIES.includes(raw)) {
        throw new Error(`Invalid ${arg} '${raw}': expected one of ${VALID_OFF_WINDOW_POLICIES.join(', ')}.`);
      }
      offWindowPolicy = raw;
      continue;
    }
    if (arg === '--out') {
      const raw = takeValue(i, arg);
      i++;
      if (raw.length === 0) {
        throw new Error('Invalid --out: path must be non-empty.');
      }
      outPath = raw;
      continue;
    }
    if (arg === '--report') {
      const raw = takeValue(i, arg);
      i++;
      if (raw.length === 0) {
        throw new Error('Invalid --report: path must be non-empty.');
      }
      reportPath = raw;
      continue;
    }
    if (arg === '-') {
      if (inputPath !== null) {
        throw new Error(`Unexpected extra positional argument '${arg}'.`);
      }
      inputPath = '-';
      continue;
    }
    if (arg.startsWith('-')) {
      throw new Error(`Unknown flag '${arg}'.`);
    }
    if (inputPath !== null) {
      throw new Error(`Unexpected extra positional argument '${arg}'.`);
    }
    inputPath = arg;
  }

  return {
    help,
    inputPath,
    outPath,
    reportPath,
    options: {
      stepDuration,
      coords,
      refusedPolicy,
      offWindowPolicy,
    },
  };
}

function readInput(inputPath) {
  if (inputPath === null || inputPath === '-') {
    return readFileSync(0, 'utf8');
  }
  return readFileSync(inputPath, 'utf8');
}

function writeTextFile(filePath, content) {
  const dir = dirname(filePath);
  if (dir && dir !== '.') {
    mkdirSync(dir, { recursive: true });
  }
  writeFileSync(filePath, content, 'utf8');
}

function main() {
  let cli;
  try {
    cli = parseCliArgs(process.argv.slice(2));
  } catch (err) {
    process.stderr.write(`walk-to-stylus: ${err instanceof Error ? err.message : String(err)}\n`);
    process.exitCode = 2;
    return;
  }

  if (cli.help) {
    process.stdout.write(HELP_TEXT);
    return;
  }

  let inputText;
  try {
    inputText = readInput(cli.inputPath);
  } catch (err) {
    process.stderr.write(`walk-to-stylus: failed to read input: ${err instanceof Error ? err.message : String(err)}\n`);
    process.exitCode = 2;
    return;
  }

  let result;
  try {
    const ticks = parseWalkJsonl(inputText);
    result = projectWalk(ticks, cli.options);
  } catch (err) {
    if (err instanceof WalkProjectionError) {
      process.stderr.write(`walk-to-stylus: ${err.message}\n`);
      process.exitCode = 1;
      return;
    }
    process.stderr.write(`walk-to-stylus: ${err instanceof Error ? err.message : String(err)}\n`);
    process.exitCode = 1;
    return;
  }

  const jsonl = formatPointerEventsJsonl(result.events);
  try {
    if (cli.outPath !== null) {
      writeTextFile(cli.outPath, jsonl);
    } else {
      process.stdout.write(jsonl);
    }
    if (cli.reportPath !== null) {
      const report = {
        eventCount: result.events.length,
        skipped: result.skipped,
        warnings: result.warnings,
      };
      writeTextFile(cli.reportPath, JSON.stringify(report, null, 2) + '\n');
    }
  } catch (err) {
    process.stderr.write(`walk-to-stylus: failed to write output: ${err instanceof Error ? err.message : String(err)}\n`);
    process.exitCode = 2;
  }
}

main();
