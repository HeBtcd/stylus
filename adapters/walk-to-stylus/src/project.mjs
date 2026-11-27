
export const WALK_PROTOCOL = 'unity-editor-simulator.walk';
export const VALID_COORDS = Object.freeze(['pixels', 'normalized']);
export const VALID_REFUSED_POLICIES = Object.freeze(['skip', 'move_only']);
export const VALID_OFF_WINDOW_POLICIES = Object.freeze(['skip', 'clamp']);

const ADDRESS_RE = /^([0-9]+(\.[0-9]+)*)?$/;
const VALID_MODIFIERS = new Set(['ctrl', 'control', 'shift', 'alt', 'cmd', 'command']);
const VALID_REFUSAL_REASONS = new Set([
  'detached',
  'hidden',
  'outside',
  'disabled',
  'covered',
  'unfocused',
  'session_active',
  'invalid_address',
  'missing_item',
  'not_collection_view',
  'not_recording',
  'already_recording',
  'unresolved_object',
]);

const NON_POINTER_OPS = new Set([
  'find',
  'items',
  'repaint',
  'release',
  'snapshot',
  'record.start',
  'record.settle',
  'record.stop',
]);

const NON_POINTER_EVENT_TYPES = new Set(['key', 'text']);

const ALLOWED_OPTION_KEYS = new Set([
  'stepDuration',
  'coords',
  'refusedPolicy',
  'offWindowPolicy',
]);

const ALLOWED_TICK_KEYS = new Set([
  'protocol',
  'tick',
  'req',
  'answer',
  'frame',
  'geometry',
]);

const ALLOWED_FRAME_KEYS = new Set(['path', 'width', 'height']);
const ALLOWED_GEOMETRY_KEYS = new Set([
  'windowRect',
  'viewRect',
  'tabOffsetY',
  'pixelsPerPoint',
  'targetRect',
  'externalWindowRects',
]);
const ALLOWED_RECT_KEYS = new Set(['x', 'y', 'width', 'height']);
const ALLOWED_EXTERNAL_WINDOW_KEYS = new Set(['hierarchy', 'project']);
const ALLOWED_SESSION_KEYS = new Set(['drag', 'imgui', 'pointer', 'pointerTarget']);
const ALLOWED_REFUSAL_KEYS = new Set([
  'reason',
  'at',
  'hit',
  'hitType',
  'item',
  'activeSession',
  'detail',
]);
const ALLOWED_OK_RESPONSE_KEYS = new Set(['ok', 'status', 'data', 'session', 'tick']);
const ALLOWED_REFUSED_RESPONSE_KEYS = new Set(['ok', 'status', 'refused', 'session', 'tick']);
const ALLOWED_PARSE_ERROR_RESPONSE_KEYS = new Set(['ok', 'status', 'error']);
const ALLOWED_PARSE_ERROR_DETAIL_KEYS = new Set(['code', 'path', 'message']);
const ALLOWED_RUNTIME_ERROR_RESPONSE_KEYS = new Set(['ok', 'status', 'error', 'session']);
const ALLOWED_RUNTIME_ERROR_DETAIL_KEYS = new Set(['code', 'type', 'message']);

export class WalkProjectionError extends Error {
  constructor(code, path, detail) {
    super(`${code} at ${path}: ${detail}`);
    this.name = 'WalkProjectionError';
    this.code = code;
    this.path = path;
    this.detail = detail;
  }
}

function isPlainObject(value) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    return false;
  }
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function isFiniteNumber(value) {
  return typeof value === 'number' && Number.isFinite(value);
}

function isNonNegativeInt(value) {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function isPositiveInt(value) {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 1;
}

function isNonEmptyString(value) {
  return typeof value === 'string' && value.length > 0;
}

function normalizeZero(n) {
  return n === 0 ? 0 : n;
}

function assertAllowedKeys(obj, allowed, code, path) {
  for (const key of Object.keys(obj)) {
    if (!allowed.has(key)) {
      throw new WalkProjectionError(code, `${path}.${key}`, `Unknown property '${key}'.`);
    }
  }
}

function parsePoint2(raw, path) {
  if (!Array.isArray(raw) || raw.length !== 2 || !isFiniteNumber(raw[0]) || !isFiniteNumber(raw[1])) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Expected [finiteNumber, finiteNumber].');
  }
  return Object.freeze([normalizeZero(raw[0]), normalizeZero(raw[1])]);
}

function parseRect(raw, path) {
  if (!isPlainObject(raw)) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Expected Rect object.');
  }
  assertAllowedKeys(raw, ALLOWED_RECT_KEYS, 'INVALID_TICK', path);
  for (const field of ['x', 'y', 'width', 'height']) {
    if (!isFiniteNumber(raw[field])) {
      throw new WalkProjectionError('INVALID_TICK', `${path}.${field}`, `Expected finite number for '${field}'.`);
    }
  }
  return Object.freeze({
    x: normalizeZero(raw.x),
    y: normalizeZero(raw.y),
    width: normalizeZero(raw.width),
    height: normalizeZero(raw.height),
  });
}

function parseAddress(raw, path) {
  if (typeof raw !== 'string' || !ADDRESS_RE.test(raw)) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Expected valid element address.');
  }
  return raw;
}

function parseRequestId(raw, path) {
  if (isNonEmptyString(raw)) return raw;
  if (typeof raw === 'number' && Number.isSafeInteger(raw)) return raw;
  throw new WalkProjectionError('INVALID_TICK', path, 'Expected non-empty string or integer request id.');
}

function parseModifierList(raw, path) {
  if (!Array.isArray(raw)) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Expected array of modifier strings.');
  }
  const out = [];
  for (let i = 0; i < raw.length; i++) {
    const mod = raw[i];
    if (typeof mod !== 'string' || !VALID_MODIFIERS.has(mod)) {
      throw new WalkProjectionError('INVALID_TICK', `${path}[${i}]`, `Invalid modifier '${String(mod)}'.`);
    }
    out.push(mod);
  }
  return Object.freeze(out);
}

function parseStringArray(raw, path, requireNonEmptyItems = false) {
  if (!Array.isArray(raw)) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Expected array of strings.');
  }
  const out = [];
  for (let i = 0; i < raw.length; i++) {
    const item = raw[i];
    if (typeof item !== 'string' || (requireNonEmptyItems && item.length === 0)) {
      throw new WalkProjectionError(
        'INVALID_TICK',
        `${path}[${i}]`,
        requireNonEmptyItems ? 'Expected non-empty string.' : 'Expected string.',
      );
    }
    out.push(item);
  }
  return Object.freeze(out);
}

function parseSessionState(raw, path) {
  if (!isPlainObject(raw)) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Expected SessionState object.');
  }
  assertAllowedKeys(raw, ALLOWED_SESSION_KEYS, 'INVALID_TICK', path);
  for (const field of ['drag', 'imgui', 'pointer']) {
    if (typeof raw[field] !== 'boolean') {
      throw new WalkProjectionError('INVALID_TICK', `${path}.${field}`, `Expected boolean for '${field}'.`);
    }
  }
  let pointerTarget = null;
  if (raw.pointerTarget === null) {
    pointerTarget = null;
  } else if (typeof raw.pointerTarget === 'string') {
    pointerTarget = parseAddress(raw.pointerTarget, `${path}.pointerTarget`);
  } else {
    throw new WalkProjectionError('INVALID_TICK', `${path}.pointerTarget`, 'Expected Address string or null.');
  }
  return Object.freeze({
    drag: raw.drag,
    imgui: raw.imgui,
    pointer: raw.pointer,
    pointerTarget,
  });
}

function parseGateRefusal(raw, path) {
  if (!isPlainObject(raw)) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Expected GateRefusal object.');
  }
  assertAllowedKeys(raw, ALLOWED_REFUSAL_KEYS, 'INVALID_TICK', path);
  if (typeof raw.reason !== 'string' || !VALID_REFUSAL_REASONS.has(raw.reason)) {
    throw new WalkProjectionError('INVALID_TICK', `${path}.reason`, `Invalid refusal reason '${String(raw.reason)}'.`);
  }
  const result = { reason: raw.reason };
  if (raw.at !== undefined) {
    result.at = parsePoint2(raw.at, `${path}.at`);
  }
  if (raw.hit !== undefined) {
    if (raw.hit === null) {
      result.hit = null;
    } else {
      result.hit = parseAddress(raw.hit, `${path}.hit`);
    }
  }
  if (raw.hitType !== undefined) {
    if (!isNonEmptyString(raw.hitType)) {
      throw new WalkProjectionError('INVALID_TICK', `${path}.hitType`, 'Expected non-empty string.');
    }
    result.hitType = raw.hitType;
  }
  if (raw.item !== undefined) {
    if (!isNonEmptyString(raw.item)) {
      throw new WalkProjectionError('INVALID_TICK', `${path}.item`, 'Expected non-empty string.');
    }
    result.item = raw.item;
  }
  if (raw.activeSession !== undefined) {
    result.activeSession = parseSessionState(raw.activeSession, `${path}.activeSession`);
  }
  if (raw.detail !== undefined) {
    if (typeof raw.detail !== 'string') {
      throw new WalkProjectionError('INVALID_TICK', `${path}.detail`, 'Expected string.');
    }
    result.detail = raw.detail;
  }
  return Object.freeze(result);
}

function parseEventRequest(raw, path) {
  const type = raw.type;
  if (typeof type !== 'string') {
    throw new WalkProjectionError('INVALID_TICK', `${path}.type`, 'Expected string event type.');
  }

  const parsed = { op: 'event', type };
  if (raw.id !== undefined) parsed.id = parseRequestId(raw.id, `${path}.id`);
  parsed.at = parseAddress(raw.at, `${path}.at`);

  if (raw.point !== undefined && raw.localPoint !== undefined) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Cannot specify both point and localPoint.');
  }
  if (raw.point !== undefined) parsed.point = parsePoint2(raw.point, `${path}.point`);
  if (raw.localPoint !== undefined) parsed.localPoint = parsePoint2(raw.localPoint, `${path}.localPoint`);
  if (raw.mods !== undefined) parsed.mods = parseModifierList(raw.mods, `${path}.mods`);

  switch (type) {
    case 'click': {
      assertAllowedKeys(
        raw,
        new Set(['id', 'op', 'at', 'type', 'point', 'localPoint', 'mods', 'button', 'clickCount']),
        'INVALID_TICK',
        path,
      );
      if (raw.button !== undefined) {
        if (!Number.isSafeInteger(raw.button) || raw.button < 0 || raw.button > 4) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.button`, 'Expected integer button in [0, 4].');
        }
        parsed.button = raw.button;
      }
      if (raw.clickCount !== undefined) {
        if (!isPositiveInt(raw.clickCount)) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.clickCount`, 'Expected integer clickCount >= 1.');
        }
        parsed.clickCount = raw.clickCount;
      }
      return Object.freeze(parsed);
    }
    case 'down':
    case 'up': {
      assertAllowedKeys(
        raw,
        new Set(['id', 'op', 'at', 'type', 'point', 'localPoint', 'mods', 'button']),
        'INVALID_TICK',
        path,
      );
      if (raw.button !== undefined) {
        if (!Number.isSafeInteger(raw.button) || raw.button < 0 || raw.button > 4) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.button`, 'Expected integer button in [0, 4].');
        }
        parsed.button = raw.button;
      }
      return Object.freeze(parsed);
    }
    case 'hover':
    case 'move':
    case 'dragupdated':
    case 'dragperform': {
      assertAllowedKeys(
        raw,
        new Set(['id', 'op', 'at', 'type', 'point', 'localPoint', 'mods']),
        'INVALID_TICK',
        path,
      );
      return Object.freeze(parsed);
    }
    case 'wheel': {
      assertAllowedKeys(
        raw,
        new Set(['id', 'op', 'at', 'type', 'point', 'localPoint', 'mods', 'dx', 'dy']),
        'INVALID_TICK',
        path,
      );
      if (raw.dx === undefined && raw.dy === undefined) {
        throw new WalkProjectionError('INVALID_TICK', path, 'Wheel event requires dx and/or dy.');
      }
      if (raw.dx !== undefined) {
        if (!isFiniteNumber(raw.dx)) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.dx`, 'Expected finite number for dx.');
        }
        parsed.dx = normalizeZero(raw.dx);
      }
      if (raw.dy !== undefined) {
        if (!isFiniteNumber(raw.dy)) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.dy`, 'Expected finite number for dy.');
        }
        parsed.dy = normalizeZero(raw.dy);
      }
      const effDx = parsed.dx ?? 0;
      const effDy = parsed.dy ?? 0;
      if (effDx === 0 && effDy === 0) {
        throw new WalkProjectionError('INVALID_TICK', path, 'Wheel event delta cannot be (0, 0).');
      }
      return Object.freeze(parsed);
    }
    case 'key': {
      assertAllowedKeys(
        raw,
        new Set(['id', 'op', 'at', 'type', 'key', 'point', 'localPoint', 'mods']),
        'INVALID_TICK',
        path,
      );
      if (!isNonEmptyString(raw.key)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.key`, 'Expected non-empty key string.');
      }
      parsed.key = raw.key;
      return Object.freeze(parsed);
    }
    case 'text': {
      assertAllowedKeys(
        raw,
        new Set(['id', 'op', 'at', 'type', 'text', 'point', 'localPoint', 'mods']),
        'INVALID_TICK',
        path,
      );
      if (!isNonEmptyString(raw.text)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.text`, 'Expected non-empty text string.');
      }
      parsed.text = raw.text;
      return Object.freeze(parsed);
    }
    default:
      throw new WalkProjectionError('INVALID_TICK', `${path}.type`, `Unsupported event type '${type}'.`);
  }
}

function parseRequest(raw, path) {
  if (!isPlainObject(raw)) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Expected Request object.');
  }
  const op = raw.op;
  if (typeof op !== 'string') {
    throw new WalkProjectionError('INVALID_TICK', `${path}.op`, 'Expected string op.');
  }

  const parsed = { op };
  if (raw.id !== undefined) parsed.id = parseRequestId(raw.id, `${path}.id`);

  switch (op) {
    case 'find': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'cls', 'type', 'name', 'data', 'under']), 'INVALID_TICK', path);
      for (const field of ['cls', 'type', 'name']) {
        if (raw[field] !== undefined) {
          if (!isNonEmptyString(raw[field])) {
            throw new WalkProjectionError('INVALID_TICK', `${path}.${field}`, `Expected non-empty string for '${field}'.`);
          }
          parsed[field] = raw[field];
        }
      }
      if (raw.data !== undefined) {
        if (typeof raw.data !== 'string') {
          throw new WalkProjectionError('INVALID_TICK', `${path}.data`, 'Expected string for data.');
        }
        parsed.data = raw.data;
      }
      if (raw.under !== undefined) parsed.under = parseAddress(raw.under, `${path}.under`);
      return Object.freeze(parsed);
    }
    case 'items': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'at']), 'INVALID_TICK', path);
      parsed.at = parseAddress(raw.at, `${path}.at`);
      return Object.freeze(parsed);
    }
    case 'scroll':
    case 'pick': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'at', 'index']), 'INVALID_TICK', path);
      parsed.at = parseAddress(raw.at, `${path}.at`);
      if (!isNonNegativeInt(raw.index)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.index`, 'Expected non-negative integer index.');
      }
      parsed.index = raw.index;
      return Object.freeze(parsed);
    }
    case 'select': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'gid', 'at']), 'INVALID_TICK', path);
      if (!isNonEmptyString(raw.gid)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.gid`, 'Expected non-empty gid string.');
      }
      parsed.gid = raw.gid;
      if (raw.at !== undefined) parsed.at = parseAddress(raw.at, `${path}.at`);
      return Object.freeze(parsed);
    }
    case 'carry': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'data', 'gids', 'paths', 'at']), 'INVALID_TICK', path);
      let hasPayload = false;
      if (raw.data !== undefined) {
        parsed.data = parseStringArray(raw.data, `${path}.data`, false);
        if (parsed.data.length > 0) hasPayload = true;
      }
      if (raw.gids !== undefined) {
        parsed.gids = parseStringArray(raw.gids, `${path}.gids`, true);
        if (parsed.gids.length > 0) hasPayload = true;
      }
      if (raw.paths !== undefined) {
        parsed.paths = parseStringArray(raw.paths, `${path}.paths`, true);
        if (parsed.paths.length > 0) hasPayload = true;
      }
      if (!hasPayload) {
        throw new WalkProjectionError('INVALID_TICK', path, 'Carry request requires at least one non-empty data, gids, or paths array.');
      }
      if (raw.at !== undefined) parsed.at = parseAddress(raw.at, `${path}.at`);
      return Object.freeze(parsed);
    }
    case 'event':
      return parseEventRequest(raw, path);
    case 'menu': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'at', 'item', 'point', 'localPoint']), 'INVALID_TICK', path);
      parsed.at = parseAddress(raw.at, `${path}.at`);
      if (raw.item !== undefined) {
        if (!isNonEmptyString(raw.item)) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.item`, 'Expected non-empty item string.');
        }
        parsed.item = raw.item;
      }
      if (raw.point !== undefined && raw.localPoint !== undefined) {
        throw new WalkProjectionError('INVALID_TICK', path, 'Cannot specify both point and localPoint.');
      }
      if (raw.point !== undefined) parsed.point = parsePoint2(raw.point, `${path}.point`);
      if (raw.localPoint !== undefined) parsed.localPoint = parsePoint2(raw.localPoint, `${path}.localPoint`);
      return Object.freeze(parsed);
    }
    case 'hierarchy': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'gid', 'perform']), 'INVALID_TICK', path);
      if (typeof raw.perform !== 'boolean') {
        throw new WalkProjectionError('INVALID_TICK', `${path}.perform`, 'Expected boolean perform.');
      }
      parsed.perform = raw.perform;
      if (raw.gid !== undefined) {
        if (!isNonEmptyString(raw.gid)) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.gid`, 'Expected non-empty gid string.');
        }
        parsed.gid = raw.gid;
      }
      return Object.freeze(parsed);
    }
    case 'project': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'path', 'perform']), 'INVALID_TICK', path);
      if (!isNonEmptyString(raw.path)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.path`, 'Expected non-empty path string.');
      }
      if (typeof raw.perform !== 'boolean') {
        throw new WalkProjectionError('INVALID_TICK', `${path}.perform`, 'Expected boolean perform.');
      }
      parsed.path = raw.path;
      parsed.perform = raw.perform;
      return Object.freeze(parsed);
    }
    case 'release':
    case 'repaint':
    case 'record.settle':
    case 'record.stop': {
      assertAllowedKeys(raw, new Set(['id', 'op']), 'INVALID_TICK', path);
      return Object.freeze(parsed);
    }
    case 'record.start': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'dir']), 'INVALID_TICK', path);
      if (!isNonEmptyString(raw.dir)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.dir`, 'Expected non-empty dir string.');
      }
      parsed.dir = raw.dir;
      return Object.freeze(parsed);
    }
    case 'snapshot': {
      assertAllowedKeys(raw, new Set(['id', 'op', 'path', 'includeElements']), 'INVALID_TICK', path);
      if (raw.path !== undefined) {
        if (!isNonEmptyString(raw.path)) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.path`, 'Expected non-empty path string.');
        }
        parsed.path = raw.path;
      }
      if (raw.includeElements !== undefined) {
        if (typeof raw.includeElements !== 'boolean') {
          throw new WalkProjectionError('INVALID_TICK', `${path}.includeElements`, 'Expected boolean includeElements.');
        }
        parsed.includeElements = raw.includeElements;
      }
      return Object.freeze(parsed);
    }
    default:
      throw new WalkProjectionError('INVALID_TICK', `${path}.op`, `Unsupported request op '${op}'.`);
  }
}

function parseResponse(raw, path) {
  if (!isPlainObject(raw)) {
    throw new WalkProjectionError('INVALID_TICK', path, 'Expected Response object.');
  }
  const status = raw.status;
  switch (status) {
    case 'ok': {
      assertAllowedKeys(raw, ALLOWED_OK_RESPONSE_KEYS, 'INVALID_TICK', path);
      if (raw.ok !== true) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.ok`, 'OkResponse requires ok === true.');
      }
      if (!isPlainObject(raw.data)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.data`, 'OkResponse requires data object.');
      }
      const session = parseSessionState(raw.session, `${path}.session`);
      const dataCopy = { ...raw.data };
      if (raw.data.at !== undefined) {
        dataCopy.at = parsePoint2(raw.data.at, `${path}.data.at`);
      }
      const out = {
        ok: true,
        status: 'ok',
        data: Object.freeze(dataCopy),
        session,
      };
      if (raw.tick !== undefined) {
        if (!isNonNegativeInt(raw.tick)) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.tick`, 'Expected non-negative integer tick.');
        }
        out.tick = raw.tick;
      }
      return Object.freeze(out);
    }
    case 'refused': {
      assertAllowedKeys(raw, ALLOWED_REFUSED_RESPONSE_KEYS, 'INVALID_TICK', path);
      if (raw.ok !== false) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.ok`, 'RefusedResponse requires ok === false.');
      }
      const refused = parseGateRefusal(raw.refused, `${path}.refused`);
      const session = parseSessionState(raw.session, `${path}.session`);
      const out = {
        ok: false,
        status: 'refused',
        refused,
        session,
      };
      if (raw.tick !== undefined) {
        if (!isNonNegativeInt(raw.tick)) {
          throw new WalkProjectionError('INVALID_TICK', `${path}.tick`, 'Expected non-negative integer tick.');
        }
        out.tick = raw.tick;
      }
      return Object.freeze(out);
    }
    case 'parse_error': {
      assertAllowedKeys(raw, ALLOWED_PARSE_ERROR_RESPONSE_KEYS, 'INVALID_TICK', path);
      if (raw.ok !== false) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.ok`, 'ParseErrorResponse requires ok === false.');
      }
      if (!isPlainObject(raw.error)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.error`, 'Expected error object.');
      }
      assertAllowedKeys(raw.error, ALLOWED_PARSE_ERROR_DETAIL_KEYS, 'INVALID_TICK', `${path}.error`);
      if (!isNonEmptyString(raw.error.code) || typeof raw.error.path !== 'string' || !isNonEmptyString(raw.error.message)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.error`, 'ParseError requires code, path, and message strings.');
      }
      return Object.freeze({
        ok: false,
        status: 'parse_error',
        error: Object.freeze({
          code: raw.error.code,
          path: raw.error.path,
          message: raw.error.message,
        }),
      });
    }
    case 'runtime_error': {
      assertAllowedKeys(raw, ALLOWED_RUNTIME_ERROR_RESPONSE_KEYS, 'INVALID_TICK', path);
      if (raw.ok !== false) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.ok`, 'RuntimeErrorResponse requires ok === false.');
      }
      if (!isPlainObject(raw.error)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.error`, 'Expected error object.');
      }
      assertAllowedKeys(raw.error, ALLOWED_RUNTIME_ERROR_DETAIL_KEYS, 'INVALID_TICK', `${path}.error`);
      if (!isNonEmptyString(raw.error.code) || !isNonEmptyString(raw.error.type) || !isNonEmptyString(raw.error.message)) {
        throw new WalkProjectionError('INVALID_TICK', `${path}.error`, 'RuntimeError requires code, type, and message strings.');
      }
      const out = {
        ok: false,
        status: 'runtime_error',
        error: Object.freeze({
          code: raw.error.code,
          type: raw.error.type,
          message: raw.error.message,
        }),
      };
      if (raw.session !== undefined) {
        out.session = parseSessionState(raw.session, `${path}.session`);
      }
      return Object.freeze(out);
    }
    default:
      throw new WalkProjectionError('INVALID_TICK', `${path}.status`, `Unsupported response status '${String(status)}'.`);
  }
}

export function parseWalkTick(raw, pathPrefix = 'tick') {
  if (!isPlainObject(raw)) {
    throw new WalkProjectionError('INVALID_TICK', pathPrefix, 'Expected walk tick object.');
  }
  assertAllowedKeys(raw, ALLOWED_TICK_KEYS, 'INVALID_TICK', pathPrefix);

  if (raw.protocol !== WALK_PROTOCOL) {
    throw new WalkProjectionError(
      'INVALID_TICK',
      `${pathPrefix}.protocol`,
      `Expected protocol '${WALK_PROTOCOL}', got '${String(raw.protocol)}'.`,
    );
  }
  if (!isNonNegativeInt(raw.tick)) {
    throw new WalkProjectionError('INVALID_TICK', `${pathPrefix}.tick`, 'Expected non-negative integer tick.');
  }

  const req = parseRequest(raw.req, `${pathPrefix}.req`);
  const answer = parseResponse(raw.answer, `${pathPrefix}.answer`);

  if (!isPlainObject(raw.frame)) {
    throw new WalkProjectionError('INVALID_TICK', `${pathPrefix}.frame`, 'Expected frame object.');
  }
  assertAllowedKeys(raw.frame, ALLOWED_FRAME_KEYS, 'INVALID_TICK', `${pathPrefix}.frame`);
  if (!isNonEmptyString(raw.frame.path)) {
    throw new WalkProjectionError('INVALID_TICK', `${pathPrefix}.frame.path`, 'Expected non-empty frame.path.');
  }
  if (!isPositiveInt(raw.frame.width)) {
    throw new WalkProjectionError('INVALID_TICK', `${pathPrefix}.frame.width`, 'Expected positive integer frame.width.');
  }
  if (!isPositiveInt(raw.frame.height)) {
    throw new WalkProjectionError('INVALID_TICK', `${pathPrefix}.frame.height`, 'Expected positive integer frame.height.');
  }
  const frame = Object.freeze({
    path: raw.frame.path,
    width: raw.frame.width,
    height: raw.frame.height,
  });

  if (!isPlainObject(raw.geometry)) {
    throw new WalkProjectionError('INVALID_TICK', `${pathPrefix}.geometry`, 'Expected geometry object.');
  }
  assertAllowedKeys(raw.geometry, ALLOWED_GEOMETRY_KEYS, 'INVALID_TICK', `${pathPrefix}.geometry`);
  const windowRect = parseRect(raw.geometry.windowRect, `${pathPrefix}.geometry.windowRect`);
  const viewRect = parseRect(raw.geometry.viewRect, `${pathPrefix}.geometry.viewRect`);
  if (viewRect.width <= 0 || viewRect.height <= 0) {
    throw new WalkProjectionError(
      'INVALID_TICK',
      `${pathPrefix}.geometry.viewRect`,
      'Expected viewRect.width > 0 and viewRect.height > 0.',
    );
  }
  if (!isFiniteNumber(raw.geometry.tabOffsetY) || raw.geometry.tabOffsetY < 0) {
    throw new WalkProjectionError(
      'INVALID_TICK',
      `${pathPrefix}.geometry.tabOffsetY`,
      'Expected finite number >= 0 for tabOffsetY.',
    );
  }
  if (!isFiniteNumber(raw.geometry.pixelsPerPoint) || raw.geometry.pixelsPerPoint <= 0) {
    throw new WalkProjectionError(
      'INVALID_TICK',
      `${pathPrefix}.geometry.pixelsPerPoint`,
      'Expected finite number > 0 for pixelsPerPoint.',
    );
  }

  const geometry = {
    windowRect,
    viewRect,
    tabOffsetY: normalizeZero(raw.geometry.tabOffsetY),
    pixelsPerPoint: normalizeZero(raw.geometry.pixelsPerPoint),
  };

  if (raw.geometry.targetRect !== undefined) {
    geometry.targetRect = parseRect(raw.geometry.targetRect, `${pathPrefix}.geometry.targetRect`);
  }
  if (raw.geometry.externalWindowRects !== undefined) {
    const ext = raw.geometry.externalWindowRects;
    if (!isPlainObject(ext)) {
      throw new WalkProjectionError(
        'INVALID_TICK',
        `${pathPrefix}.geometry.externalWindowRects`,
        'Expected externalWindowRects object.',
      );
    }
    assertAllowedKeys(
      ext,
      ALLOWED_EXTERNAL_WINDOW_KEYS,
      'INVALID_TICK',
      `${pathPrefix}.geometry.externalWindowRects`,
    );
    const parsedExt = {};
    if (ext.hierarchy !== undefined) {
      parsedExt.hierarchy = parseRect(ext.hierarchy, `${pathPrefix}.geometry.externalWindowRects.hierarchy`);
    }
    if (ext.project !== undefined) {
      parsedExt.project = parseRect(ext.project, `${pathPrefix}.geometry.externalWindowRects.project`);
    }
    geometry.externalWindowRects = Object.freeze(parsedExt);
  }

  return Object.freeze({
    protocol: WALK_PROTOCOL,
    tick: raw.tick,
    req,
    answer,
    frame,
    geometry: Object.freeze(geometry),
  });
}

export function parseWalkJsonl(text) {
  if (typeof text !== 'string') {
    throw new WalkProjectionError('INVALID_INPUT', 'input', 'Expected walk JSONL string.');
  }
  const lines = text.split(/\r?\n/);
  const ticks = [];
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (line.length === 0) continue;
    let parsed;
    try {
      parsed = JSON.parse(line);
    } catch (err) {
      throw new WalkProjectionError('INVALID_JSON', `line[${i + 1}]`, err instanceof Error ? err.message : String(err));
    }
    ticks.push(parseWalkTick(parsed, `line[${i + 1}]`));
  }
  return Object.freeze(ticks);
}

export function parseOptions(options) {
  if (!isPlainObject(options)) {
    throw new WalkProjectionError(
      'INVALID_OPTIONS',
      'options',
      'Options object is required with explicit stepDuration.',
    );
  }
  assertAllowedKeys(options, ALLOWED_OPTION_KEYS, 'INVALID_OPTIONS', 'options');

  if (!isFiniteNumber(options.stepDuration) || options.stepDuration <= 0) {
    throw new WalkProjectionError(
      'INVALID_OPTIONS',
      'options.stepDuration',
      'Explicit positive finite number stepDuration is required.',
    );
  }

  const coords = options.coords === undefined ? 'pixels' : options.coords;
  if (typeof coords !== 'string' || !VALID_COORDS.includes(coords)) {
    throw new WalkProjectionError(
      'INVALID_OPTIONS',
      'options.coords',
      `Expected one of ${VALID_COORDS.join(', ')}.`,
    );
  }

  const refusedPolicy = options.refusedPolicy === undefined ? 'skip' : options.refusedPolicy;
  if (typeof refusedPolicy !== 'string' || !VALID_REFUSED_POLICIES.includes(refusedPolicy)) {
    throw new WalkProjectionError(
      'INVALID_OPTIONS',
      'options.refusedPolicy',
      `Expected one of ${VALID_REFUSED_POLICIES.join(', ')}.`,
    );
  }

  const offWindowPolicy = options.offWindowPolicy === undefined ? 'skip' : options.offWindowPolicy;
  if (typeof offWindowPolicy !== 'string' || !VALID_OFF_WINDOW_POLICIES.includes(offWindowPolicy)) {
    throw new WalkProjectionError(
      'INVALID_OPTIONS',
      'options.offWindowPolicy',
      `Expected one of ${VALID_OFF_WINDOW_POLICIES.join(', ')}.`,
    );
  }

  return Object.freeze({
    stepDuration: normalizeZero(options.stepDuration),
    coords,
    refusedPolicy,
    offWindowPolicy,
  });
}

function resolvePointerKindForOk(req) {
  switch (req.op) {
    case 'pick':
      return 'click';
    case 'menu':
      return 'right_click';
    case 'scroll':
      return 'scroll';
    case 'carry':
      return 'drag_start';
    case 'select':
      return 'move';
    case 'hierarchy':
    case 'project':
      return req.perform ? 'drag_end' : 'drag_move';
    case 'event':
      switch (req.type) {
        case 'click':
          if ((req.clickCount ?? 1) >= 2) return 'double_click';
          if (req.button === 1) return 'right_click';
          return 'click';
        case 'down':
          return 'down';
        case 'up':
          return 'up';
        case 'wheel':
          return 'scroll';
        case 'hover':
        case 'move':
          return 'move';
        case 'dragupdated':
          return 'drag_move';
        case 'dragperform':
          return 'drag_end';
        default:
          return null;
      }
    default:
      return null;
  }
}

function clamp(value, min, max) {
  if (value < min) return min;
  if (value > max) return max;
  return value;
}

function projectPointAndBox(viewX, viewY, viewBox, tick, opts) {
  const { width: frameW, height: frameH } = tick.frame;
  const { width: viewW, height: viewH } = tick.geometry.viewRect;

  const rawPx = normalizeZero((viewX * frameW) / viewW);
  const rawPy = normalizeZero((viewY * frameH) / viewH);
  const rawNx = normalizeZero(viewX / viewW);
  const rawNy = normalizeZero(viewY / viewH);

  const normFromPxX = rawPx / frameW;
  const normFromPxY = rawPy / frameH;
  const inBounds =
    rawPx >= 0 &&
    rawPx <= frameW &&
    rawPy >= 0 &&
    rawPy <= frameH &&
    normFromPxX >= 0 &&
    normFromPxX <= 1 &&
    normFromPxY >= 0 &&
    normFromPxY <= 1 &&
    rawNx >= 0 &&
    rawNx <= 1 &&
    rawNy >= 0 &&
    rawNy <= 1;

  if (!inBounds && opts.offWindowPolicy === 'skip') {
    return {
      status: 'off_window_skipped',
      rawPixels: Object.freeze([rawPx, rawPy]),
      rawNormalized: Object.freeze([rawNx, rawNy]),
    };
  }

  let x;
  let y;
  let clamped = false;
  if (opts.coords === 'pixels') {
    if (inBounds) {
      x = rawPx;
      y = rawPy;
    } else {
      x = normalizeZero(clamp(rawPx, 0, frameW));
      y = normalizeZero(clamp(rawPy, 0, frameH));
      clamped = true;
    }
  } else {
    if (inBounds) {
      x = rawNx;
      y = rawNy;
    } else {
      x = normalizeZero(clamp(rawNx, 0, 1));
      y = normalizeZero(clamp(rawNy, 0, 1));
      clamped = true;
    }
  }

  let targetBox = undefined;
  if (viewBox !== undefined && viewBox.w > 0 && viewBox.h > 0) {
    if (opts.coords === 'pixels') {
      const w = normalizeZero((viewBox.w * frameW) / viewW);
      const h = normalizeZero((viewBox.h * frameH) / viewH);
      if (w > 0 && h > 0) {
        targetBox = Object.freeze({
          x: normalizeZero((viewBox.x * frameW) / viewW),
          y: normalizeZero((viewBox.y * frameH) / viewH),
          w,
          h,
        });
      }
    } else {
      const w = normalizeZero(viewBox.w / viewW);
      const h = normalizeZero(viewBox.h / viewH);
      if (w > 0 && h > 0) {
        targetBox = Object.freeze({
          x: normalizeZero(viewBox.x / viewW),
          y: normalizeZero(viewBox.y / viewH),
          w,
          h,
        });
      }
    }
  }

  return {
    status: 'ok',
    x,
    y,
    targetBox,
    clamped,
    rawPixels: Object.freeze([rawPx, rawPy]),
    rawNormalized: Object.freeze([rawNx, rawNy]),
  };
}

function resolveCursorForKind(kind) {
  if (kind === 'drag_start' || kind === 'drag_move') return 'hand';
  if (kind === 'drag_end') return 'arrow';
  return undefined;
}

function buildPointerEvent({ t, x, y, kind, cursor, targetBox, dx, dy }) {
  const ev = {
    t: normalizeZero(t),
    x: normalizeZero(x),
    y: normalizeZero(y),
    kind,
  };
  if (cursor !== undefined) {
    ev.cursor = cursor;
  }
  if (targetBox !== undefined) {
    ev.target_box = targetBox;
  }
  if (dx !== undefined) {
    ev.dx = normalizeZero(dx);
  }
  if (dy !== undefined) {
    ev.dy = normalizeZero(dy);
  }
  return Object.freeze(ev);
}

function skipEntry(tick, req, reason, extra = undefined) {
  const entry = {
    tick: tick.tick,
    op: req.op,
  };
  if (req.op === 'event') {
    entry.eventType = req.type;
  }
  entry.reason = reason;
  if (extra !== undefined) {
    Object.assign(entry, extra);
  }
  return Object.freeze(entry);
}

export function projectWalk(rawTicks, options) {
  if (!Array.isArray(rawTicks)) {
    throw new WalkProjectionError('INVALID_INPUT', 'ticks', 'Expected an array of walk ticks.');
  }
  const opts = parseOptions(options);

  const ticks = rawTicks.map((raw, idx) => parseWalkTick(raw, `ticks[${idx}]`));

  const events = [];
  const skipped = [];
  const warnings = [];

  for (const tick of ticks) {
    const { req, answer, geometry } = tick;

    if (NON_POINTER_OPS.has(req.op)) {
      skipped.push(skipEntry(tick, req, 'non_pointer_op'));
      continue;
    }
    if (req.op === 'event' && NON_POINTER_EVENT_TYPES.has(req.type)) {
      skipped.push(skipEntry(tick, req, 'non_pointer_event'));
      continue;
    }

    if (answer.status === 'parse_error' || answer.status === 'runtime_error') {
      skipped.push(skipEntry(tick, req, answer.status));
      warnings.push(
        Object.freeze({
          tick: tick.tick,
          code: answer.status === 'parse_error' ? 'PARSE_ERROR_TICK' : 'RUNTIME_ERROR_TICK',
          message: `Tick ${tick.tick} (${req.op}) skipped due to ${answer.status}.`,
        }),
      );
      continue;
    }

    let kind;
    let isRefused = false;
    if (answer.status === 'refused') {
      isRefused = true;
      if (opts.refusedPolicy === 'skip') {
        skipped.push(
          skipEntry(tick, req, 'refused', { refusalReason: answer.refused.reason }),
        );
        continue;
      }
      kind = 'move';
    } else {
      kind = resolvePointerKindForOk(req);
      if (kind === null) {
        skipped.push(skipEntry(tick, req, 'non_pointer_op'));
        continue;
      }
    }

    const t = normalizeZero(tick.tick * opts.stepDuration);

    let viewX;
    let viewY;
    let viewBox;

    if (req.op === 'hierarchy' || req.op === 'project') {
      const extRect = geometry.externalWindowRects?.[req.op];
      if (!extRect) {
        skipped.push(skipEntry(tick, req, 'missing_external_window_rect'));
        warnings.push(
          Object.freeze({
            tick: tick.tick,
            code: 'MISSING_EXTERNAL_WINDOW_RECT',
            message: `Tick ${tick.tick} (${req.op}) has no geometry.externalWindowRects.${req.op}.`,
          }),
        );
        continue;
      }
      const relX = extRect.x - geometry.windowRect.x;
      const relY = extRect.y - geometry.windowRect.y + geometry.tabOffsetY;
      viewX = relX + extRect.width * 0.5;
      viewY = relY + extRect.height * 0.5;
      if (extRect.width > 0 && extRect.height > 0) {
        viewBox = { x: relX, y: relY, w: extRect.width, h: extRect.height };
      }
    } else {
      const pt = isRefused ? answer.refused.at : answer.data.at;
      if (!pt) {
        skipped.push(
          skipEntry(
            tick,
            req,
            isRefused ? 'refused_missing_point' : 'missing_point',
            isRefused ? { refusalReason: answer.refused.reason } : undefined,
          ),
        );
        continue;
      }
      viewX = pt[0];
      viewY = pt[1];
      if (geometry.targetRect && geometry.targetRect.width > 0 && geometry.targetRect.height > 0) {
        viewBox = {
          x: geometry.targetRect.x,
          y: geometry.targetRect.y,
          w: geometry.targetRect.width,
          h: geometry.targetRect.height,
        };
      }
    }

    const projected = projectPointAndBox(viewX, viewY, viewBox, tick, opts);
    if (projected.status === 'off_window_skipped') {
      skipped.push(
        skipEntry(tick, req, 'off_window', {
          rawPixels: projected.rawPixels,
          rawNormalized: projected.rawNormalized,
        }),
      );
      warnings.push(
        Object.freeze({
          tick: tick.tick,
          code: 'OFF_WINDOW_SKIPPED',
          message: `Tick ${tick.tick} (${req.op}) fell outside frame bounds and was skipped under offWindowPolicy='skip'.`,
        }),
      );
      continue;
    }

    if (projected.clamped) {
      warnings.push(
        Object.freeze({
          tick: tick.tick,
          code: 'OFF_WINDOW_CLAMPED',
          message: `Tick ${tick.tick} (${req.op}) fell outside frame bounds and was clamped under offWindowPolicy='clamp'.`,
        }),
      );
    }

    let dx;
    let dy;
    if (!isRefused && req.op === 'event' && req.type === 'wheel') {
      if (req.dx !== undefined) dx = req.dx;
      if (req.dy !== undefined) dy = req.dy;
    }

    events.push(
      buildPointerEvent({
        t,
        x: projected.x,
        y: projected.y,
        kind,
        cursor: resolveCursorForKind(kind),
        targetBox: projected.targetBox,
        dx,
        dy,
      }),
    );
  }

  return Object.freeze({
    events: Object.freeze(events),
    skipped: Object.freeze(skipped),
    warnings: Object.freeze(warnings),
  });
}

export function formatPointerEventsJsonl(events) {
  if (!Array.isArray(events)) {
    throw new WalkProjectionError('INVALID_INPUT', 'events', 'Expected array of PointerEvent objects.');
  }
  if (events.length === 0) return '';
  return events.map((ev) => JSON.stringify(ev)).join('\n') + '\n';
}
