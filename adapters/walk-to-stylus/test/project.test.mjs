import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { deflateSync } from 'node:zlib';
import {
  WALK_PROTOCOL,
  WalkProjectionError,
  formatPointerEventsJsonl,
  parseWalkJsonl,
  parseWalkTick,
  projectWalk,
} from '../src/project.mjs';

const __dirname = dirname(fileURLToPath(import.meta.url));
const CLI_PATH = resolve(__dirname, '../bin/walk-to-stylus.mjs');
const STYLUS_EXE = resolve(__dirname, '../../../target/debug/stylus.exe');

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
    protocol: WALK_PROTOCOL,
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

describe('walk-to-stylus pure core', () => {
  it('enforces explicit options and rejects invalid or unknown options', () => {
    assert.throws(() => projectWalk([], undefined), WalkProjectionError);
    assert.throws(() => projectWalk([], {}), WalkProjectionError);
    assert.throws(() => projectWalk([], { stepDuration: 0 }), WalkProjectionError);
    assert.throws(() => projectWalk([], { stepDuration: -0.5 }), WalkProjectionError);
    assert.throws(() => projectWalk([], { stepDuration: Number.NaN }), WalkProjectionError);
    assert.throws(() => projectWalk([], { stepDuration: 0.5, coords: 'points' }), WalkProjectionError);
    assert.throws(() => projectWalk([], { stepDuration: 0.5, refusedPolicy: 'click' }), WalkProjectionError);
    assert.throws(() => projectWalk([], { stepDuration: 0.5, offWindowPolicy: 'allow' }), WalkProjectionError);
    assert.throws(() => projectWalk([], { stepDuration: 0.5, extra: true }), WalkProjectionError);
  });

  it('rejects malformed ticks at the boundary (Parse, dont validate)', () => {
    const validTick = makeTick({
      tick: 0,
      req: { op: 'event', at: '0.1', type: 'click', button: 0, clickCount: 1 },
      answer: okAnswer({ at: [100, 80] }, 0),
    });
    assert.ok(parseWalkTick(validTick));

    assert.throws(
      () => projectWalk([{ ...validTick, protocol: 'wrong.protocol' }], { stepDuration: 0.5 }),
      WalkProjectionError,
    );
    assert.throws(
      () => projectWalk([{ ...validTick, stylusHint: 'nope' }], { stepDuration: 0.5 }),
      WalkProjectionError,
    );
    assert.throws(
      () => projectWalk([{ ...validTick, tick: -1 }], { stepDuration: 0.5 }),
      WalkProjectionError,
    );
    assert.throws(
      () =>
        projectWalk(
          [
            makeTick({
              tick: 1,
              req: { op: 'event', at: '0', type: 'wheel', dx: 0, dy: 0 },
              answer: okAnswer({ at: [50, 50] }, 1),
            }),
          ],
          { stepDuration: 0.5 },
        ),
      WalkProjectionError,
    );
    assert.throws(
      () =>
        projectWalk(
          [
            makeTick({
              tick: 1,
              req: { op: 'event', at: '0', type: 'click', point: [1, 2], localPoint: [3, 4] },
              answer: okAnswer({ at: [50, 50] }, 1),
            }),
          ],
          { stepDuration: 0.5 },
        ),
      WalkProjectionError,
    );
    assert.throws(
      () =>
        projectWalk(
          [
            makeTick({
              tick: 1,
              req: { op: 'event', at: '0', type: 'hover' },
              answer: okAnswer({ at: [50, 50] }, 1),
              geometry: makeGeometry({ viewRect: { x: 0, y: 0, width: 0, height: 300 } }),
            }),
          ],
          { stepDuration: 0.5 },
        ),
      WalkProjectionError,
    );
    assert.throws(() => parseWalkJsonl('{not json}\n'), WalkProjectionError);
  });

  it('is strictly deterministic and never mutates input ticks or options', () => {
    const ticks = [
      makeTick({
        tick: 0,
        req: { op: 'event', at: '0.1', type: 'click', button: 0, clickCount: 1 },
        answer: okAnswer({ at: [100, 80] }, 0),
        geometry: makeGeometry({ targetRect: { x: 80, y: 60, width: 40, height: 40 } }),
      }),
      makeTick({
        tick: 1,
        req: { op: 'event', at: '0.1', type: 'wheel', dx: -2.5, dy: 4.25 },
        answer: okAnswer({ at: [120, 90] }, 1),
      }),
    ];
    const options = {
      stepDuration: 0.5,
      coords: 'pixels',
      refusedPolicy: 'skip',
      offWindowPolicy: 'skip',
    };
    const ticksSnapshot = JSON.stringify(ticks);
    const optsSnapshot = JSON.stringify(options);

    const run1 = projectWalk(ticks, options);
    const run2 = projectWalk(ticks, options);

    assert.equal(JSON.stringify(ticks), ticksSnapshot, 'Input ticks were mutated');
    assert.equal(JSON.stringify(options), optsSnapshot, 'Input options were mutated');
    assert.deepEqual(run1, run2);
    assert.equal(formatPointerEventsJsonl(run1.events), formatPointerEventsJsonl(run2.events));
  });

  it('NEVER emits fake move events for key, text, find, items, repaint, release, snapshot', () => {
    const ticks = [
      makeTick({ tick: 0, req: { op: 'find', cls: 'row' }, answer: okAnswer({ els: [] }, 0) }),
      makeTick({ tick: 1, req: { op: 'items', at: '0' }, answer: okAnswer({ items: [] }, 1) }),
      makeTick({ tick: 2, req: { op: 'repaint' }, answer: okAnswer({}, 2) }),
      makeTick({ tick: 3, req: { op: 'release' }, answer: okAnswer({}, 3) }),
      makeTick({ tick: 4, req: { op: 'snapshot', includeElements: false }, answer: okAnswer({}, 4) }),
      makeTick({ tick: 5, req: { op: 'record.settle' }, answer: okAnswer({}, 5) }),
      makeTick({
        tick: 6,
        req: { op: 'event', at: '0.2', type: 'key', key: 'Return' },
        answer: okAnswer({ at: [120, 100] }, 6),
      }),
      makeTick({
        tick: 7,
        req: { op: 'event', at: '0.2', type: 'text', text: 'hello' },
        answer: okAnswer({ at: [120, 100] }, 7),
      }),
      makeTick({
        tick: 8,
        req: { op: 'event', at: '0.2', type: 'key', key: 'A' },
        answer: refusedAnswer({ reason: 'unfocused', at: [120, 100], hit: null }, 8),
      }),
    ];

    for (const refusedPolicy of ['skip', 'move_only']) {
      const res = projectWalk(ticks, { stepDuration: 0.5, refusedPolicy });
      assert.equal(res.events.length, 0, `Expected 0 pointer events under refusedPolicy=${refusedPolicy}`);
      assert.equal(res.skipped.length, ticks.length);
    }
  });

  it('NEVER turns a refused click into a click under either skip or move_only', () => {
    const refusedClick = makeTick({
      tick: 2,
      req: { op: 'event', at: '0.3', type: 'click', button: 0, clickCount: 1 },
      answer: refusedAnswer({ reason: 'covered', at: [150, 100], hit: '0.9' }, 2),
      geometry: makeGeometry({ targetRect: { x: 130, y: 80, width: 40, height: 40 } }),
    });

    const skippedRes = projectWalk([refusedClick], { stepDuration: 0.5, refusedPolicy: 'skip' });
    assert.equal(skippedRes.events.length, 0);
    assert.equal(skippedRes.skipped.length, 1);
    assert.equal(skippedRes.skipped[0].reason, 'refused');
    assert.equal(skippedRes.skipped[0].refusalReason, 'covered');

    const moveOnlyRes = projectWalk([refusedClick], { stepDuration: 0.5, refusedPolicy: 'move_only' });
    assert.equal(moveOnlyRes.events.length, 1);
    assertStrictStylusEvent(moveOnlyRes.events[0]);
    assert.equal(moveOnlyRes.events[0].kind, 'move');
    assert.equal(moveOnlyRes.events[0].t, 1.0);
    assert.equal(moveOnlyRes.events[0].x, 300);
    assert.equal(moveOnlyRes.events[0].y, 200);
  });

  it('maps every pointer op accurately and preserves wheel dx/dy', () => {
    const ticks = [
      makeTick({
        tick: 0,
        req: { op: 'pick', at: '0.1', index: 0 },
        answer: okAnswer({ at: [100, 50] }, 0),
        geometry: makeGeometry({ targetRect: { x: 80, y: 40, width: 40, height: 20 } }),
      }),
      makeTick({
        tick: 1,
        req: { op: 'menu', at: '0.1', item: 'Delete' },
        answer: okAnswer({ at: [100, 50] }, 1),
      }),
      makeTick({
        tick: 2,
        req: { op: 'scroll', at: '0.1', index: 5 },
        answer: okAnswer({ at: [200, 100] }, 2),
      }),
      makeTick({
        tick: 3,
        req: { op: 'carry', data: ['item', 'a'], at: '0.1' },
        answer: okAnswer({ at: [110, 60] }, 3),
      }),
      makeTick({
        tick: 4,
        req: { op: 'select', gid: 'GlobalObjectId_V1-1', at: '0.2' },
        answer: okAnswer({ at: [120, 70] }, 4),
      }),
      makeTick({
        tick: 5,
        req: { op: 'event', at: '0.2', type: 'click', button: 0, clickCount: 1 },
        answer: okAnswer({ at: [130, 80] }, 5),
      }),
      makeTick({
        tick: 6,
        req: { op: 'event', at: '0.2', type: 'click', button: 0, clickCount: 2 },
        answer: okAnswer({ at: [130, 80] }, 6),
      }),
      makeTick({
        tick: 7,
        req: { op: 'event', at: '0.2', type: 'click', button: 1, clickCount: 1 },
        answer: okAnswer({ at: [130, 80] }, 7),
      }),
      makeTick({
        tick: 8,
        req: { op: 'event', at: '0.2', type: 'down', button: 0 },
        answer: okAnswer({ at: [140, 80] }, 8),
      }),
      makeTick({
        tick: 9,
        req: { op: 'event', at: '0.2', type: 'up', button: 0 },
        answer: okAnswer({ at: [140, 80] }, 9),
      }),
      makeTick({
        tick: 10,
        req: { op: 'event', at: '0.2', type: 'wheel', dx: -1.5, dy: 3.25 },
        answer: okAnswer({ at: [150, 90] }, 10),
      }),
      makeTick({
        tick: 11,
        req: { op: 'event', at: '0.2', type: 'hover' },
        answer: okAnswer({ at: [160, 90] }, 11),
      }),
      makeTick({
        tick: 12,
        req: { op: 'event', at: '0.2', type: 'move' },
        answer: okAnswer({ at: [170, 90] }, 12),
      }),
      makeTick({
        tick: 13,
        req: { op: 'event', at: '0.2', type: 'dragupdated' },
        answer: okAnswer({ at: [180, 90] }, 13),
      }),
      makeTick({
        tick: 14,
        req: { op: 'event', at: '0.2', type: 'dragperform' },
        answer: okAnswer({ at: [190, 90] }, 14),
      }),
    ];

    const pxRes = projectWalk(ticks, { stepDuration: 0.5, coords: 'pixels' });
    assert.deepEqual(
      pxRes.events.map((e) => e.kind),
      [
        'click',
        'right_click',
        'scroll',
        'drag_start',
        'move',
        'click',
        'double_click',
        'right_click',
        'down',
        'up',
        'scroll',
        'move',
        'move',
        'drag_move',
        'drag_end',
      ],
    );
    for (const ev of pxRes.events) {
      assertStrictStylusEvent(ev);
    }
    assert.deepEqual(pxRes.events[0].target_box, { x: 160, y: 80, w: 80, h: 40 });
    assert.equal(pxRes.events[3].cursor, 'hand');
    assert.equal(pxRes.events[13].cursor, 'hand');
    assert.equal(pxRes.events[14].cursor, 'arrow');
    assert.equal(pxRes.events[10].dx, -1.5);
    assert.equal(pxRes.events[10].dy, 3.25);

    const normRes = projectWalk(ticks, { stepDuration: 0.5, coords: 'normalized' });
    assert.equal(normRes.events.length, pxRes.events.length);
    for (const ev of normRes.events) {
      assertStrictStylusEvent(ev);
      assert.ok(ev.x >= 0 && ev.x <= 1);
      assert.ok(ev.y >= 0 && ev.y <= 1);
    }
    assert.equal(normRes.events[0].x, 0.25);
    assert.ok(Math.abs(normRes.events[0].y - 50 / 300) < 1e-12);
    assert.equal(normRes.events[0].target_box.x, 0.2);
    assert.ok(Math.abs(normRes.events[0].target_box.y - 40 / 300) < 1e-12);
    assert.equal(normRes.events[0].target_box.w, 0.1);
    assert.ok(Math.abs(normRes.events[0].target_box.h - 20 / 300) < 1e-12);

    const fullWindowRes = projectWalk(
      [
        makeTick({
          tick: 0,
          req: { op: 'event', at: '0', type: 'click', button: 0, clickCount: 1 },
          answer: okAnswer({ at: [200, 160] }, 0),
          geometry: makeGeometry({ targetRect: { x: 0, y: 20, width: 400, height: 280 } }),
        }),
      ],
      { stepDuration: 0.5, coords: 'pixels' },
    );
    assert.deepEqual(fullWindowRes.events[0].target_box, { x: 0, y: 40, w: 800, h: 560 });
  });

  it('handles off-window hierarchy/project drops strictly via offWindowPolicy (skip vs clamp)', () => {
    const offWindowTick = makeTick({
      tick: 5,
      req: { op: 'hierarchy', gid: 'GlobalObjectId_V1-42', perform: true },
      answer: okAnswer({ mode: 'Copy' }, 5),
      geometry: makeGeometry({
        externalWindowRects: {
          hierarchy: { x: 600, y: 50, width: 200, height: 300 },
        },
      }),
    });

    const skipRes = projectWalk([offWindowTick], {
      stepDuration: 0.5,
      coords: 'pixels',
      offWindowPolicy: 'skip',
    });
    assert.equal(skipRes.events.length, 0);
    assert.equal(skipRes.skipped.length, 1);
    assert.equal(skipRes.skipped[0].reason, 'off_window');
    assert.equal(skipRes.warnings[0].code, 'OFF_WINDOW_SKIPPED');

    const clampPxRes = projectWalk([offWindowTick], {
      stepDuration: 0.5,
      coords: 'pixels',
      offWindowPolicy: 'clamp',
    });
    assert.equal(clampPxRes.events.length, 1);
    assertStrictStylusEvent(clampPxRes.events[0]);
    assert.equal(clampPxRes.events[0].kind, 'drag_end');
    assert.equal(clampPxRes.events[0].x, 800);
    assert.ok(clampPxRes.events[0].y >= 0 && clampPxRes.events[0].y <= 600);
    assert.equal(clampPxRes.warnings[0].code, 'OFF_WINDOW_CLAMPED');

    const clampNormRes = projectWalk([offWindowTick], {
      stepDuration: 0.5,
      coords: 'normalized',
      offWindowPolicy: 'clamp',
    });
    assert.equal(clampNormRes.events.length, 1);
    assert.equal(clampNormRes.events[0].x, 1);
    assert.ok(clampNormRes.events[0].y >= 0 && clampNormRes.events[0].y <= 1);
  });

  it('handles project drag_move/drag_end, missing points, error ticks, and off-window refused move_only', () => {
    const ticks = [
      makeTick({
        tick: 0,
        req: { op: 'project', path: 'Assets/Foo.asset', perform: false },
        answer: okAnswer({ mode: 'Copy' }, 0),
        geometry: makeGeometry({
          externalWindowRects: { project: { x: 150, y: 100, width: 100, height: 80 } },
        }),
      }),
      makeTick({
        tick: 1,
        req: { op: 'select', gid: 'GlobalObjectId_V1-1' },
        answer: okAnswer({}, 1),
      }),
      makeTick({
        tick: 2,
        req: { op: 'carry', paths: ['Assets/Foo.asset'] },
        answer: okAnswer({}, 2),
      }),
      makeTick({
        tick: 3,
        req: { op: 'event', at: '0.1', type: 'click' },
        answer: refusedAnswer({ reason: 'session_active', activeSession: { drag: true, imgui: false, pointer: false, pointerTarget: null } }, 3),
      }),
      makeTick({
        tick: 4,
        req: { op: 'event', at: '0.1', type: 'click' },
        answer: refusedAnswer({ reason: 'outside', at: [-25, 10], hit: null }, 4),
      }),
      makeTick({
        tick: 5,
        req: { op: 'event', at: '0.1', type: 'hover' },
        answer: { ok: false, status: 'parse_error', error: { code: 'bad', path: 'req', message: 'bad' } },
      }),
      makeTick({
        tick: 6,
        req: { op: 'event', at: '0.1', type: 'hover' },
        answer: { ok: false, status: 'runtime_error', error: { code: 'err', type: 'Exception', message: 'boom' } },
      }),
    ];

    const resSkip = projectWalk(ticks, { stepDuration: 0.5, refusedPolicy: 'move_only', offWindowPolicy: 'skip' });
    assert.equal(resSkip.events.length, 1);
    assert.equal(resSkip.events[0].kind, 'drag_move');
    assert.equal(resSkip.skipped.length, 6);

    const resClamp = projectWalk(ticks, { stepDuration: 0.5, refusedPolicy: 'move_only', offWindowPolicy: 'clamp' });
    assert.equal(resClamp.events.length, 2);
    assert.equal(resClamp.events[1].kind, 'move');
    assert.equal(resClamp.events[1].x, 0);
  });

  it('CLI handles --out, --report, and explicit exit codes on bad flags / bad ticks', () => {
    const workDir = mkdtempSync(join(tmpdir(), 'walk-to-stylus-cli-'));
    try {
      const badFlag = spawnSync(process.execPath, [CLI_PATH, '--unknown-flag'], { encoding: 'utf8' });
      assert.equal(badFlag.status, 2);
      assert.match(badFlag.stderr, /Unknown flag/);

      const badTick = spawnSync(process.execPath, [CLI_PATH, '-'], {
        input: JSON.stringify({ protocol: 'wrong', tick: 0 }) + '\n',
        encoding: 'utf8',
      });
      assert.equal(badTick.status, 1);
      assert.match(badTick.stderr, /INVALID_TICK/);

      const outPath = join(workDir, 'out.jsonl');
      const reportPath = join(workDir, 'report.json');
      const goodTick = makeTick({
        tick: 0,
        req: { op: 'event', at: '0', type: 'click' },
        answer: okAnswer({ at: [50, 50] }, 0),
      });
      const okRun = spawnSync(
        process.execPath,
        [CLI_PATH, '--step-duration', '0.25', '--out', outPath, '--report', reportPath, '-'],
        { input: JSON.stringify(goodTick) + '\n', encoding: 'utf8' },
      );
      assert.equal(okRun.status, 0, okRun.stderr);
      assert.equal(okRun.stdout, '');
      const written = JSON.parse(readFileSync(outPath, 'utf8').trim());
      assert.equal(written.kind, 'click');
      const report = JSON.parse(readFileSync(reportPath, 'utf8'));
      assert.equal(report.eventCount, 1);
      assert.deepEqual(report.skipped, []);
      assert.deepEqual(report.warnings, []);
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  });
});

describe('walk-to-stylus end-to-end integration with real stylus.exe', () => {
  it('pipes synthetic walk.jsonl through CLI into real stylus validate, trace, and frame --frames', () => {
    assert.ok(
      existsSync(STYLUS_EXE),
      `Expected compiled stylus.exe at ${STYLUS_EXE}`,
    );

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

      const cliRunFile = spawnSync(
        process.execPath,
        [CLI_PATH, '--step-duration', '0.5', '--coords', 'pixels', walkPath],
        { encoding: 'utf8' },
      );
      assert.equal(cliRunFile.status, 0, `CLI stderr: ${cliRunFile.stderr}`);
      assert.equal(cliRunFile.stderr, '');

      const cliRunStdin = spawnSync(
        process.execPath,
        [CLI_PATH, '--step-duration', '0.5', '--coords', 'pixels', '-'],
        { input: walkText, encoding: 'utf8' },
      );
      assert.equal(cliRunStdin.status, 0, `CLI stdin stderr: ${cliRunStdin.stderr}`);

      const sha1 = createHash('sha256').update(cliRunFile.stdout).digest('hex');
      const sha2 = createHash('sha256').update(cliRunStdin.stdout).digest('hex');
      assert.equal(sha1, sha2, 'Repeated runs must produce byte-identical output');

      const emitted = cliRunFile.stdout
        .trim()
        .split('\n')
        .map((l) => JSON.parse(l));
      assert.deepEqual(
        emitted.map((e) => e.kind),
        ['click', 'double_click', 'scroll', 'drag_start', 'drag_move', 'drag_end'],
      );
      assert.equal(emitted[2].dx, -1.25);
      assert.equal(emitted[2].dy, 2.5);
      const emittedTimes = new Set(emitted.map((e) => e.t));
      assert.equal(emittedTimes.has(1.5), false);
      assert.equal(emittedTimes.has(2.0), false);
      assert.equal(emittedTimes.has(2.5), false);
      assert.equal(emittedTimes.has(4.5), false);

      const valPx = spawnSync(
        STYLUS_EXE,
        ['validate', '--coords', 'pixels', '--width', String(frameW), '--height', String(frameH), '-'],
        { input: cliRunFile.stdout, encoding: 'utf8' },
      );
      assert.equal(valPx.status, 0, `stylus validate (pixels) failed: ${valPx.stderr}`);

      const cliClampNorm = spawnSync(
        process.execPath,
        [
          CLI_PATH,
          '--step-duration',
          '0.5',
          '--coords',
          'normalized',
          '--off-window',
          'clamp',
          '--refused',
          'move_only',
          walkPath,
        ],
        { encoding: 'utf8' },
      );
      assert.equal(cliClampNorm.status, 0, `CLI clamp/norm stderr: ${cliClampNorm.stderr}`);
      const clampedEvents = cliClampNorm.stdout
        .trim()
        .split('\n')
        .map((l) => JSON.parse(l));
      const refusedEv = clampedEvents.find((e) => e.t === 2.5);
      assert.equal(refusedEv?.kind, 'move');
      const hierarchyEv = clampedEvents.find((e) => e.t === 4.5);
      assert.equal(hierarchyEv?.kind, 'drag_end');
      assert.equal(hierarchyEv?.x, 1);

      const valNorm = spawnSync(
        STYLUS_EXE,
        ['validate', '--coords', 'normalized', '-'],
        { input: cliClampNorm.stdout, encoding: 'utf8' },
      );
      assert.equal(valNorm.status, 0, `stylus validate (normalized clamped) failed: ${valNorm.stderr}`);

      const traceRes = spawnSync(
        STYLUS_EXE,
        [
          'trace',
          '--coords',
          'pixels',
          '--width',
          String(frameW),
          '--height',
          String(frameH),
          '--duration',
          '4.5',
          '--fps',
          '10',
          '-',
        ],
        { input: cliRunFile.stdout, encoding: 'utf8' },
      );
      assert.equal(traceRes.status, 0, `stylus trace failed: ${traceRes.stderr}`);
      const traceLines = traceRes.stdout.trim().split('\n');
      assert.ok(traceLines.length >= 45, `Expected >= 45 trace samples, got ${traceLines.length}`);
      const firstSample = JSON.parse(traceLines[0]);
      assert.equal(firstSample.t, 0);
      assert.ok(firstSample.pointer !== null);
      assert.ok(firstSample.camera !== null);

      const outPng = join(workDir, 'out-grid.png');
      const frameRes = spawnSync(
        STYLUS_EXE,
        [
          'frame',
          '--frames',
          framesDir,
          '--coords',
          'pixels',
          '--step-duration',
          '0.5',
          '--at',
          '0.0,0.5',
          '--out',
          outPng,
          '-',
        ],
        { input: cliRunFile.stdout, encoding: 'utf8' },
      );
      assert.equal(frameRes.status, 0, `stylus frame failed: ${frameRes.stderr}`);
      assert.ok(existsSync(outPng), 'Expected stylus frame to create output PNG');
      const pngBytes = readFileSync(outPng);
      const PNG_SIG = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
      assert.ok(pngBytes.length > 64, 'Output PNG unexpectedly small');
      assert.ok(pngBytes.subarray(0, 8).equals(PNG_SIG), 'Output file must have valid PNG signature');
      const frameSummary = JSON.parse(frameRes.stdout);
      assert.equal(frameSummary.frames.length, 2);
      assert.equal(frameSummary.frames[0].t, 0);
      assert.equal(frameSummary.frames[1].t, 0.5);
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  });
});
