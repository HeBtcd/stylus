import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { deflateSync } from 'node:zlib';

const __dirname = dirname(fileURLToPath(import.meta.url));
const CLI_PATH = resolve(__dirname, '../bin/walk-to-stylus.mjs');
const STYLUS_EXE = resolve(__dirname, '../../../target/debug', process.platform === 'win32' ? 'stylus.exe' : 'stylus');

const EMPTY_SESSION = Object.freeze({
  drag: false,
  imgui: false,
  pointer: false,
  pointerTarget: null,
});

const ALLOWED_STYLUS_FIELDS = new Set(['t', 'x', 'y', 'kind', 'cursor', 'target_box', 'dx', 'dy']);
const ALLOWED_TARGET_BOX_FIELDS = new Set(['x', 'y', 'w', 'h']);

function makeGeometry(overrides = {}) {
  return {
    windowRect: { x: 100, y: 50, width: 400, height: 280 },
    viewRect: { x: 100, y: 30, width: 400, height: 300 },
    tabOffsetY: 20,
    pixelsPerPoint: 2,
    ...overrides,
  };
}

function makeTick({
  tick = 0,
  req,
  answer,
  frame = { path: `frames/${String(tick).padStart(6, '0')}.png`, width: 800, height: 600 },
  geometry = makeGeometry(),
}) {
  return {
    protocol: 'unity-editor-simulator.walk',
    tick,
    req,
    answer,
    frame,
    geometry,
  };
}

function okAnswer(data = {}, tick = undefined, session = EMPTY_SESSION) {
  const ans = { ok: true, status: 'ok', data, session };
  if (tick !== undefined) ans.tick = tick;
  return ans;
}

function refusedAnswer(refused, tick = undefined, session = EMPTY_SESSION) {
  const ans = { ok: false, status: 'refused', refused, session };
  if (tick !== undefined) ans.tick = tick;
  return ans;
}

function runCli(args, input = '') {
  return spawnSync(process.execPath, [CLI_PATH, ...args], { input, encoding: 'utf8' });
}

function runStylus(args, input = '') {
  return spawnSync(STYLUS_EXE, args, { input, encoding: 'utf8' });
}

function assertStrictStylusEvent(ev) {
  for (const key of Object.keys(ev)) {
    assert.ok(ALLOWED_STYLUS_FIELDS.has(key), `Unexpected PointerEvent field '${key}'`);
  }
  assert.equal(typeof ev.t, 'number');
  assert.ok(Number.isFinite(ev.t) && ev.t >= 0);
  assert.equal(typeof ev.x, 'number');
  assert.ok(Number.isFinite(ev.x));
  assert.equal(typeof ev.y, 'number');
  assert.ok(Number.isFinite(ev.y));
  assert.equal(typeof ev.kind, 'string');
  if (ev.target_box !== undefined) {
    for (const key of Object.keys(ev.target_box)) {
      assert.ok(ALLOWED_TARGET_BOX_FIELDS.has(key), `Unexpected target_box field '${key}'`);
    }
    assert.ok(ev.target_box.w > 0 && ev.target_box.h > 0);
  }
}

function crc32(buf) {
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    crc ^= buf[i];
    for (let k = 0; k < 8; k++) {
      crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const typeBuf = Buffer.from(type, 'ascii');
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcInput = Buffer.concat([typeBuf, data]);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(crcInput), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

function encodeSolidRgbaPng(width, height, r, g, b, a = 255) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const stride = 1 + width * 4;
  const raw = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    const rowStart = y * stride;
    raw[rowStart] = 0;
    for (let x = 0; x < width; x++) {
      const px = rowStart + 1 + x * 4;
      raw[px] = r;
      raw[px + 1] = g;
      raw[px + 2] = b;
      raw[px + 3] = a;
    }
  }

  return Buffer.concat([
    sig,
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', deflateSync(raw)),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

describe('walk-to-stylus CLI E2E', () => {
  it('rejects bad CLI flags with exit 2 and malformed walk ticks with exit 1', () => {
    for (const args of [
      ['--unknown-flag'],
      ['--step-duration', '0'],
      ['--step-duration', '-1'],
      ['--coords', 'points'],
      ['--refused', 'click'],
      ['--off-window', 'allow'],
    ]) {
      const res = runCli(args);
      assert.equal(res.status, 2, `args=${args.join(' ')} stderr=${res.stderr}`);
    }

    const validTick = makeTick({
      tick: 0,
      req: { op: 'event', at: '0.1', type: 'click', button: 0, clickCount: 1 },
      answer: okAnswer({ at: [100, 80] }, 0),
    });

    for (const bad of [
      '{not json}',
      JSON.stringify({ ...validTick, protocol: 'wrong.protocol' }),
      JSON.stringify({ ...validTick, stylusHint: 'nope' }),
      JSON.stringify({ ...validTick, tick: -1 }),
      JSON.stringify(makeTick({ tick: 1, req: { op: 'event', at: '0', type: 'wheel', dx: 0, dy: 0 }, answer: okAnswer({ at: [50, 50] }, 1) })),
      JSON.stringify(makeTick({ tick: 1, req: { op: 'event', at: '0', type: 'click', point: [1, 2], localPoint: [3, 4] }, answer: okAnswer({ at: [50, 50] }, 1) })),
      JSON.stringify(makeTick({ tick: 1, req: { op: 'event', at: '0', type: 'hover' }, answer: okAnswer({ at: [50, 50] }, 1), geometry: makeGeometry({ viewRect: { x: 0, y: 0, width: 0, height: 300 } }) })),
    ]) {
      const res = runCli(['-'], bad + '\n');
      assert.equal(res.status, 1, `bad=${bad} stderr=${res.stderr}`);
    }
  });

  it('writes --out, --report, and enforces non-pointer / refused / off-window policies via CLI', () => {
    const workDir = mkdtempSync(join(tmpdir(), 'walk-to-stylus-cli-'));
    try {
      const outPath = join(workDir, 'out.jsonl');
      const reportPath = join(workDir, 'report.json');
      const ticks = [
        makeTick({ tick: 0, req: { op: 'find', cls: 'row' }, answer: okAnswer({ els: [] }, 0) }),
        makeTick({ tick: 1, req: { op: 'event', at: '0.2', type: 'key', key: 'Return' }, answer: okAnswer({ at: [120, 100] }, 1) }),
        makeTick({ tick: 2, req: { op: 'event', at: '0.2', type: 'text', text: 'hello' }, answer: okAnswer({ at: [120, 100] }, 2) }),
        makeTick({ tick: 3, req: { op: 'event', at: '0.3', type: 'click', button: 0, clickCount: 1 }, answer: refusedAnswer({ reason: 'covered', at: [150, 100], hit: '0.9' }, 3) }),
        makeTick({ tick: 4, req: { op: 'hierarchy', gid: 'GlobalObjectId_V1-42', perform: true }, answer: okAnswer({ mode: 'Copy' }, 4), geometry: makeGeometry({ externalWindowRects: { hierarchy: { x: 600, y: 50, width: 200, height: 300 } } }) }),
        makeTick({ tick: 5, req: { op: 'event', at: '0', type: 'click' }, answer: okAnswer({ at: [50, 50] }, 5) }),
      ];
      const input = ticks.map((t) => JSON.stringify(t)).join('\n') + '\n';

      const skipRun = runCli(['--step-duration', '0.25', '--out', outPath, '--report', reportPath, '-'], input);
      assert.equal(skipRun.status, 0, skipRun.stderr);
      assert.equal(skipRun.stdout, '');
      const written = JSON.parse(readFileSync(outPath, 'utf8').trim());
      assert.equal(written.kind, 'click');
      assert.equal(written.t, 1.25);
      const report = JSON.parse(readFileSync(reportPath, 'utf8'));
      assert.equal(report.eventCount, 1);
      assert.equal(report.skipped.length, 5);
      assert.equal(report.warnings.length, 1);

      const policyRun = runCli(['--step-duration', '0.5', '--coords', 'normalized', '--refused', 'move_only', '--off-window', 'clamp', '-'], input);
      assert.equal(policyRun.status, 0, policyRun.stderr);
      const events = policyRun.stdout.trim().split('\n').map((l) => JSON.parse(l));
      assert.deepEqual(events.map((e) => e.kind), ['move', 'drag_end', 'click']);
      assert.equal(events[1].x, 1);
      for (const ev of events) assertStrictStylusEvent(ev);

      const val = runStylus(['validate', '--coords', 'normalized', '-'], policyRun.stdout);
      assert.equal(val.status, 0, val.stderr);
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  });
});

describe('walk-to-stylus end-to-end integration with real stylus binary', () => {
  it('pipes synthetic walk.jsonl through CLI into real stylus validate, trace, and frame --frames', () => {
    assert.ok(existsSync(STYLUS_EXE), `Expected compiled stylus binary at ${STYLUS_EXE}`);

    const workDir = mkdtempSync(join(tmpdir(), 'walk-to-stylus-e2e-'));
    try {
      const framesDir = join(workDir, 'frames');
      mkdirSync(framesDir, { recursive: true });

      const frameW = 320;
      const frameH = 240;
      const baseGeom = {
        windowRect: { x: 100, y: 60, width: 160, height: 110 },
        viewRect: { x: 100, y: 50, width: 160, height: 120 },
        tabOffsetY: 10,
        pixelsPerPoint: 2,
      };

      const ticks = [
        makeTick({
          tick: 0,
          req: { op: 'event', at: '0.1', type: 'click', button: 0, clickCount: 1 },
          answer: okAnswer({ at: [40, 30] }, 0),
          frame: { path: 'frames/000000.png', width: frameW, height: frameH },
          geometry: { ...baseGeom, targetRect: { x: 20, y: 20, width: 40, height: 20 } },
        }),
        makeTick({
          tick: 1,
          req: { op: 'event', at: '0.1', type: 'click', button: 0, clickCount: 2 },
          answer: okAnswer({ at: [60, 40] }, 1),
          frame: { path: 'frames/000001.png', width: frameW, height: frameH },
          geometry: baseGeom,
        }),
        makeTick({
          tick: 2,
          req: { op: 'event', at: '0.2', type: 'wheel', dx: -1.25, dy: 2.5 },
          answer: okAnswer({ at: [80, 50] }, 2),
          frame: { path: 'frames/000002.png', width: frameW, height: frameH },
          geometry: baseGeom,
        }),
        makeTick({
          tick: 3,
          req: { op: 'event', at: '0.2', type: 'key', key: 'Return' },
          answer: okAnswer({ at: [80, 50] }, 3),
          frame: { path: 'frames/000003.png', width: frameW, height: frameH },
          geometry: baseGeom,
        }),
        makeTick({
          tick: 4,
          req: { op: 'event', at: '0.2', type: 'text', text: 'abc' },
          answer: okAnswer({ at: [80, 50] }, 4),
          frame: { path: 'frames/000004.png', width: frameW, height: frameH },
          geometry: baseGeom,
        }),
        makeTick({
          tick: 5,
          req: { op: 'event', at: '0.3', type: 'click', button: 0, clickCount: 1 },
          answer: refusedAnswer({ reason: 'disabled', at: [90, 60], hit: null }, 5),
          frame: { path: 'frames/000005.png', width: frameW, height: frameH },
          geometry: baseGeom,
        }),
        makeTick({
          tick: 6,
          req: { op: 'carry', data: ['asset', 'cube'], at: '0.4' },
          answer: okAnswer({ at: [50, 70] }, 6),
          frame: { path: 'frames/000006.png', width: frameW, height: frameH },
          geometry: baseGeom,
        }),
        makeTick({
          tick: 7,
          req: { op: 'event', at: '0.5', type: 'dragupdated' },
          answer: okAnswer({ at: [100, 75] }, 7),
          frame: { path: 'frames/000007.png', width: frameW, height: frameH },
          geometry: baseGeom,
        }),
        makeTick({
          tick: 8,
          req: { op: 'event', at: '0.5', type: 'dragperform' },
          answer: okAnswer({ at: [120, 80] }, 8),
          frame: { path: 'frames/000008.png', width: frameW, height: frameH },
          geometry: baseGeom,
        }),
        makeTick({
          tick: 9,
          req: { op: 'hierarchy', gid: 'GlobalObjectId_V1-9', perform: true },
          answer: okAnswer({ mode: 'Copy' }, 9),
          frame: { path: 'frames/000009.png', width: frameW, height: frameH },
          geometry: {
            ...baseGeom,
            externalWindowRects: {
              hierarchy: { x: 400, y: 60, width: 120, height: 110 },
            },
          },
        }),
      ];

      for (let i = 0; i < ticks.length; i++) {
        const png = encodeSolidRgbaPng(frameW, frameH, 24 + i * 12, 32 + i * 8, 48 + i * 10);
        writeFileSync(join(framesDir, `${String(i).padStart(6, '0')}.png`), png);
      }

      const walkPath = join(workDir, 'walk.jsonl');
      const walkText = ticks.map((t) => JSON.stringify(t)).join('\n') + '\n';
      writeFileSync(walkPath, walkText, 'utf8');

      const cliRunFile = runCli(['--step-duration', '0.5', '--coords', 'pixels', walkPath]);
      assert.equal(cliRunFile.status, 0, `CLI stderr: ${cliRunFile.stderr}`);
      assert.equal(cliRunFile.stderr, '');

      const cliRunStdin = runCli(['--step-duration', '0.5', '--coords', 'pixels', '-'], walkText);
      assert.equal(cliRunStdin.status, 0, `CLI stdin stderr: ${cliRunStdin.stderr}`);

      const sha1 = createHash('sha256').update(cliRunFile.stdout).digest('hex');
      const sha2 = createHash('sha256').update(cliRunStdin.stdout).digest('hex');
      assert.equal(sha1, sha2, 'Repeated runs must produce byte-identical output');

      const emitted = cliRunFile.stdout.trim().split('\n').map((l) => JSON.parse(l));
      assert.deepEqual(
        emitted.map((e) => e.kind),
        ['click', 'double_click', 'scroll', 'drag_start', 'drag_move', 'drag_end'],
      );
      for (const ev of emitted) assertStrictStylusEvent(ev);
      assert.equal(emitted[2].dx, -1.25);
      assert.equal(emitted[2].dy, 2.5);

      const valPx = runStylus(
        ['validate', '--coords', 'pixels', '--width', String(frameW), '--height', String(frameH), '-'],
        cliRunFile.stdout,
      );
      assert.equal(valPx.status, 0, `stylus validate (pixels) failed: ${valPx.stderr}`);

      const traceRes = runStylus(
        ['trace', '--coords', 'pixels', '--width', String(frameW), '--height', String(frameH), '--duration', '4.5', '--fps', '10', '-'],
        cliRunFile.stdout,
      );
      assert.equal(traceRes.status, 0, `stylus trace failed: ${traceRes.stderr}`);
      const traceLines = traceRes.stdout.trim().split('\n');
      assert.ok(traceLines.length >= 45);
      const firstSample = JSON.parse(traceLines[0]);
      assert.equal(firstSample.t, 0);
      assert.ok(firstSample.pointer !== null);
      assert.ok(firstSample.camera !== null);

      const outPng = join(workDir, 'out-grid.png');
      const frameRes = runStylus(
        ['frame', '--frames', framesDir, '--coords', 'pixels', '--step-duration', '0.5', '--at', '0.0,0.5', '--out', outPng, '-'],
        cliRunFile.stdout,
      );
      assert.equal(frameRes.status, 0, `stylus frame failed: ${frameRes.stderr}`);
      assert.ok(existsSync(outPng));
      const pngBytes = readFileSync(outPng);
      assert.ok(pngBytes.length > 64);
      assert.ok(pngBytes.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])));
      const frameSummary = JSON.parse(frameRes.stdout);
      assert.equal(frameSummary.frames.length, 2);
      assert.equal(frameSummary.frames[0].t, 0);
      assert.equal(frameSummary.frames[1].t, 0.5);
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  });
});
