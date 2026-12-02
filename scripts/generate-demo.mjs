import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const walkPath = join(root, 'examples', 'screen-studio', 'walk.jsonl');
const framesDir = join(root, 'examples', 'screen-studio', 'frames');
const adapterPath = join(root, 'adapters', 'walk-to-stylus', 'bin', 'walk-to-stylus.mjs');
const args = process.argv.slice(2);
if (!((args.length === 0) || (args.length === 2 && args[0] === '--out-dir' && args[1].length > 0))) {
  throw new Error('usage: generate-demo.mjs [--out-dir <directory>]');
}
const outDir = args.length === 2 ? resolve(args[1]) : join(root, 'assets');
mkdirSync(outDir, { recursive: true });
const mp4Path = join(outDir, 'stylus-screen-studio.mp4');
const gifPath = join(outDir, 'stylus-screen-studio.gif');
const stylusPath = process.env.STYLUS_BIN ?? join(root, 'target', 'release', process.platform === 'win32' ? 'stylus.exe' : 'stylus');

function run(cmd, args, options = {}) {
  const result = spawnSync(cmd, args, {
    cwd: root,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    ...options,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${cmd} ${args.join(' ')} failed with exit ${result.status}: ${result.stderr}`);
  }
  return result.stdout;
}

for (const required of [walkPath, adapterPath, stylusPath]) {
  if (!existsSync(required)) {
    throw new Error(`required input missing: ${required}`);
  }
}

const work = mkdtempSync(join(tmpdir(), 'stylus-demo-'));
try {
  const pointerPath = join(work, 'pointer.jsonl');
  const reportPath = join(work, 'report.json');
  run(process.execPath, [adapterPath, walkPath, '--coords', 'pixels', '--out', pointerPath, '--report', reportPath]);
  const report = JSON.parse(readFileSync(reportPath, 'utf8'));
  if (report.eventCount !== 5 || report.warnings.length !== 0) {
    throw new Error(`unexpected walk projection report: ${JSON.stringify(report)}`);
  }

  const renderOut = run(stylusPath, [
    'render',
    pointerPath,
    '--frames',
    framesDir,
    '--step-duration',
    '0.5',
    '--duration',
    '4',
    '--fps',
    '30',
    '--coords',
    'pixels',
    '--out',
    mp4Path,
  ]);
  const summary = JSON.parse(renderOut);
  if (summary.width !== 320 || summary.height !== 180 || summary.frames !== 120) {
    throw new Error(`unexpected render summary: ${renderOut}`);
  }

  const palettePath = join(work, 'palette.png');
  run('ffmpeg', [
    '-y',
    '-v',
    'error',
    '-i',
    mp4Path,
    '-vf',
    'fps=15,scale=320:-1:flags=lanczos,palettegen',
    palettePath,
  ]);
  run('ffmpeg', [
    '-y',
    '-v',
    'error',
    '-i',
    mp4Path,
    '-i',
    palettePath,
    '-lavfi',
    'fps=15,scale=320:-1:flags=lanczos[x];[x][1:v]paletteuse',
    gifPath,
  ]);

  const probe = JSON.parse(run('ffprobe', [
    '-v',
    'error',
    '-select_streams',
    'v:0',
    '-show_entries',
    'stream=width,height,nb_frames,duration',
    '-of',
    'json',
    mp4Path,
  ]));
  const stream = probe.streams?.[0];
  if (!stream || stream.width !== 320 || stream.height !== 180) {
    throw new Error(`unexpected mp4 probe: ${JSON.stringify(probe)}`);
  }

  process.stdout.write(`generated ${mp4Path}\ngenerated ${gifPath}\n`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
