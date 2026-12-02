import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const scriptPath = join(root, 'scripts', 'generate-demo.mjs');
const stylusPath = join(root, 'target', 'debug', process.platform === 'win32' ? 'stylus.exe' : 'stylus');

describe('generate-demo CLI E2E', () => {
  it('projects walk data and renders verified MP4 and GIF artifacts', () => {
    assert.equal(existsSync(stylusPath), true, `missing debug stylus binary: ${stylusPath}`);
    const outDir = mkdtempSync(join(tmpdir(), 'stylus-demo-e2e-'));
    try {
      const result = spawnSync(process.execPath, [scriptPath, '--out-dir', outDir], {
        cwd: root,
        encoding: 'utf8',
        env: { ...process.env, STYLUS_BIN: stylusPath },
      });
      assert.equal(result.status, 0, result.stderr);

      const mp4Path = join(outDir, 'stylus-screen-studio.mp4');
      const gifPath = join(outDir, 'stylus-screen-studio.gif');
      assert.equal(existsSync(mp4Path), true);
      assert.equal(existsSync(gifPath), true);
      assert.equal(readFileSync(gifPath).subarray(0, 6).toString('ascii'), 'GIF89a');

      const probe = spawnSync('ffprobe', [
        '-v',
        'error',
        '-select_streams',
        'v:0',
        '-show_entries',
        'stream=codec_name,width,height,nb_frames,duration',
        '-of',
        'json',
        mp4Path,
      ], { encoding: 'utf8' });
      assert.equal(probe.status, 0, probe.stderr);
      const stream = JSON.parse(probe.stdout).streams[0];
      assert.equal(stream.codec_name, 'h264');
      assert.equal(stream.width, 320);
      assert.equal(stream.height, 180);
      assert.equal(stream.nb_frames, '120');
      assert.equal(Number(stream.duration), 4);
    } finally {
      rmSync(outDir, { recursive: true, force: true });
    }
  });
});
